//! Plugin buttons in the channel header toolbar, for
//! `phoenix.ui.addHeaderButton`.
//!
//! The toolbar's member list button is built by Discord's own icon button
//! builder and added with `append`. Building the member list button hands
//! [`button_detour`] the `App`, and the next `append` on that thread adds it,
//! after which [`append_detour`] builds each plugin button the same way, with
//! a click handler of ours, and adds it after. The toolbar has no member list
//! button where Discord shows no member list, and plugin buttons follow it
//! there.
//!
//! In a DM the same function adds the last button, profile or a group's member
//! list, with another `append`. On Windows x64 [`dm_append`] adds the plugin
//! buttons after it once the function has returned the toolbar.

use std::{
   cell::Cell,
   ffi::c_void,
   ptr,
   sync::{
      OnceLock,
      PoisonError,
      RwLock,
      atomic::{
         AtomicBool,
         AtomicUsize,
         Ordering,
      },
      mpsc,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::{
   layout,
   locate::channel,
};

use crate::gpui::{
   self,
   RcFnVtbl,
   Scratch,
   SharedString,
};

/// `button(out, id, id_len, icon, tooltip, selected, _, cx) -> out` up to
/// 101652, and `button(out, id, id_len, icon, tooltip, selected, cx)` from
/// 101686. The last three are passed at full width, so `cx` survives in
/// either place, and the 101686 builder never reads the eighth.
type ButtonFn = unsafe extern "C" fn(
   *mut u8,
   *const u8,
   usize,
   u32,
   *mut SharedString,
   usize,
   usize,
   usize,
) -> *mut u8;
/// `append(out, &mut toolbar, &mut button) -> out`.
type AppendFn = unsafe extern "C" fn(*mut u8, *mut u8, *mut u8) -> *mut u8;

/// A plugin's header button, as drawn.
#[derive(Clone)]
pub struct HeaderButton {
   pub id:       u64,
   pub icon:     u16,
   pub label:    String,
   pub priority: i32,
   /// Element id, `sunbird-header-{id}`.
   element:      &'static str,
   /// Element id in a DM, `sunbird-header-dm-{id}`, so a theme can place the
   /// button among a DM's own.
   #[cfg(all(windows, target_arch = "x86_64"))]
   dm_element:   &'static str,
}

static BUTTON: OnceLock<ButtonFn> = OnceLock::new();
static APPEND: OnceLock<AppendFn> = OnceLock::new();
#[cfg(all(windows, target_arch = "x86_64"))]
static DM_APPEND: OnceLock<AppendFn> = OnceLock::new();
static MEMBERS_ID: AtomicUsize = AtomicUsize::new(0);
static ON_CLICK: AtomicUsize = AtomicUsize::new(0);
static TOOLBAR_SIZE: AtomicUsize = AtomicUsize::new(0);
/// Which builder argument is `cx`, the return slot counted as 0: 6 or 7.
static CX_ARG: AtomicUsize = AtomicUsize::new(0);
static READY: AtomicBool = AtomicBool::new(false);
static BUTTONS: RwLock<Vec<HeaderButton>> = RwLock::new(Vec::new());
static WORKER: OnceLock<mpsc::Sender<u64>> = OnceLock::new();

thread_local! {
   /// The `App` the member list button was built with, until it is added.
   static APP: Cell<usize> = const { Cell::new(0) };
}

static CLICK_VTBL: RcFnVtbl = RcFnVtbl {
   drop_in_place: ptr::null(),
   size:          size_of::<u64>(),
   align:         align_of::<u64>(),
   call_once:     on_click as *const c_void,
   call_mut:      on_click as *const c_void,
   call:          on_click as *const c_void,
   extra:         ptr::null(),
};

/// Hooks the toolbar icon button builder and `append` from
/// [`crate::prepare`], before Discord's threads run.
pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found =
      match crate::located::get("channel::channel_toolbar", || channel::channel_toolbar(ix)) {
         Ok(found) => found,
         Err(err) => {
            log::warn!("header buttons: {err}, none are drawn");
            return;
         },
      };
   MEMBERS_ID.store(found.members_id, Ordering::Release);
   ON_CLICK.store(found.on_click, Ordering::Release);
   TOOLBAR_SIZE.store(found.toolbar_size, Ordering::Release);
   if !matches!(found.cx_arg, 6 | 7) {
      log::warn!("header buttons: cx is argument {}, none are drawn", found.cx_arg);
      return;
   }
   CX_ARG.store(found.cx_arg, Ordering::Release);
   let hooked = hook(
      image,
      &BUTTON,
      found.button,
      button_detour as *const () as usize,
   ) && hook(
      image,
      &APPEND,
      found.append,
      append_detour as *const () as usize,
   );
   READY.store(hooked, Ordering::Release);
   #[cfg(all(windows, target_arch = "x86_64"))]
   if hooked {
      match crate::located::get("channel::dm_appends", || channel::dm_appends(ix, &found)) {
         Ok(Some(sites)) => {
            for site in sites {
               // SAFETY: both calls move the same toolbar from the second argument
               // into the return slot, with the button in the third argument.
               if let Some(append) = unsafe {
                  crate::hook_call::<AppendFn>(
                     image,
                     site,
                     dm_append as *const () as usize,
                     "DM header",
                  )
               } {
                  let _ = DM_APPEND.set(append);
               }
            }
         },
         Ok(None) => log::warn!("header buttons: no separate DM buttons on this build"),
         Err(err) => log::warn!("header buttons: {err}, none are drawn in DMs"),
      }
   }
}

/// Hooks `target` with `detour` and stores its original in `slot`.
fn hook<F: Copy>(image: &Image<'static>, slot: &OnceLock<F>, target: usize, detour: usize) -> bool {
   // SAFETY: runs from `prepare` before Discord's threads; each detour has its
   // target's signature as `F`, the return slot first, and waits for `slot`
   // before it calls the original.
   let Some(original) = (unsafe { crate::hook_sret::<F>(image, target, detour, "header buttons") })
   else {
      return false;
   };
   let _ = slot.set(original);
   log::info!("header buttons: hooked @ {target:#x}");
   true
}

/// Whether header buttons can be drawn on this build.
pub fn ready() -> bool {
   READY.load(Ordering::Acquire)
}

/// Draws `id`'s button with `icon` and `label`, or changes it.
pub fn set(id: u64, icon: u16, label: String, priority: i32) {
   let mut buttons = BUTTONS.write().unwrap_or_else(PoisonError::into_inner);
   match buttons.iter_mut().find(|button| button.id == id) {
      Some(button) => {
         button.icon = icon;
         button.label = label;
         button.priority = priority;
      },
      None => {
         buttons.push(HeaderButton {
            id,
            icon,
            label,
            priority,
            element: gpui::intern_str(&format!("sunbird-header-{id}")),
            #[cfg(all(windows, target_arch = "x86_64"))]
            dm_element: gpui::intern_str(&format!("sunbird-header-dm-{id}")),
         });
      },
   }
   buttons.sort_by_key(|button| button.priority);
   drop(buttons);
   crate::accessories::invalidate_discord_windows();
}

/// The button `id` draws, if any.
pub fn get(id: u64) -> Option<HeaderButton> {
   BUTTONS
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .find(|button| button.id == id)
      .cloned()
}

/// Stops drawing `id`'s button.
pub fn remove(id: u64) {
   BUTTONS
      .write()
      .unwrap_or_else(PoisonError::into_inner)
      .retain(|button| button.id != id);
   crate::accessories::invalidate_discord_windows();
}

unsafe extern "C" fn button_detour(
   out: *mut u8,
   id: *const u8,
   id_len: usize,
   icon: u32,
   tooltip: *mut SharedString,
   a5: usize,
   a6: usize,
   a7: usize,
) -> *mut u8 {
   if id as usize == MEMBERS_ID.load(Ordering::Acquire) {
      let cx = if CX_ARG.load(Ordering::Acquire) == 6 { a6 } else { a7 };
      APP.set(cx);
   }
   let button = *BUTTON.wait();
   // SAFETY: forwards the builder's own arguments, each at full width.
   unsafe { button(out, id, id_len, icon, tooltip, a5, a6, a7) }
}

unsafe extern "C" fn append_detour(out: *mut u8, toolbar: *mut u8, button: *mut u8) -> *mut u8 {
   let append = *APPEND.wait();
   // SAFETY: forwards the append's own arguments.
   let toolbar = unsafe { append(out, toolbar, button) };
   let cx = APP.replace(0);
   if cx == 0 || toolbar.is_null() || !ready() {
      return toolbar;
   }
   add_all(toolbar, cx as *mut c_void, |button| button.element);
   toolbar
}

#[cfg(all(windows, target_arch = "x86_64"))]
unsafe extern "C" fn dm_append(out: *mut u8, toolbar: *mut u8, button: *mut u8) -> *mut u8 {
   // SAFETY: forwards the original arguments at this DM-only call site.
   let toolbar = unsafe { DM_APPEND.wait()(out, toolbar, button) };
   if !toolbar.is_null()
      && let Some(cx) = crate::redraw::rendering_app()
   {
      add_all(toolbar, cx, |button| button.dm_element);
   }
   toolbar
}

/// Adds every plugin button to `toolbar`, named by `element`.
fn add_all(toolbar: *mut u8, cx: *mut c_void, element: fn(&HeaderButton) -> &'static str) {
   let buttons = BUTTONS
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .clone();
   if buttons.is_empty() {
      return;
   }
   for button in &buttons {
      let _ = std::panic::catch_unwind(|| add(toolbar, button, element(button), cx));
   }
   crate::health::slot_drawn(phoenix_runtime::MountSlot::HeaderActions);
}

/// Builds `button` like the member list button and adds it to `toolbar`,
/// which `append` pushes into in place before moving it to a separate return
/// slot.
fn add(toolbar: *mut u8, button: &HeaderButton, element: &'static str, cx: *mut c_void) {
   let (Some(build), Some(append)) = (BUTTON.get(), APPEND.get()) else {
      return;
   };
   let on_click = ON_CLICK.load(Ordering::Acquire);
   let mut raw = Scratch::<{ layout::SCRATCH_CAP }>::zeroed();
   let mut out = Scratch::<{ layout::SCRATCH_CAP }>::zeroed();
   let mut tooltip = SharedString::from_str(&button.label);
   // Not selected, the unused byte 0 where the builder has one, then `cx`.
   let (a6, a7) = if CX_ARG.load(Ordering::Acquire) == 6 {
      (cx as usize, 0)
   } else {
      (0, cx as usize)
   };
   // SAFETY: Discord's builder with the member list button's argument
   // shapes; it moves `tooltip` into the button and writes at most the
   // decoded button size, which fits `raw`.
   unsafe {
      build(
         raw.as_mut_ptr(),
         element.as_ptr(),
         element.len(),
         u32::from(button.icon),
         &raw mut tooltip,
         0,
         a6,
         a7,
      );
   }
   // `tooltip` now belongs to the button, which has no Drop of ours to run.
   // SAFETY: `on_click` is inside the decoded button, which `raw` holds.
   let handler = unsafe {
      raw.as_mut_ptr()
         .add(on_click)
         .cast::<usize>()
         .read_unaligned()
   };
   // Leave ownership with the native button if it already has a handler.
   if handler == 0
      && let Some(rc) = gpui::alloc_rc_u64(button.id)
   {
      raw.put(on_click, [rc as usize, ptr::from_ref(&CLICK_VTBL) as usize]);
   }
   // SAFETY: `toolbar` is the live toolbar Discord just returned, and `raw`
   // holds a whole button, which `append` moves out of.
   unsafe {
      append(out.as_mut_ptr(), toolbar, raw.as_mut_ptr());
      ptr::copy_nonoverlapping(
         out.as_mut_ptr(),
         toolbar,
         TOOLBAR_SIZE.load(Ordering::Acquire),
      );
   }
}

/// The `Fn::call` slot of the click handler, shaped like Sunbird's own
/// buttons' (`gpui::button_callback`).
unsafe extern "C" fn on_click(
   data: *const u64,
   _event: *const c_void,
   _window: *mut c_void,
   _app: *mut c_void,
) {
   if data.is_null() {
      return;
   }
   // SAFETY: `data` is the `u64` in the `RcBox` `add` made.
   let id = unsafe { data.read() };
   let _ = worker().send(id);
}

fn worker() -> &'static mpsc::Sender<u64> {
   WORKER.get_or_init(|| {
      let (tx, rx) = mpsc::channel::<u64>();
      let _ = std::thread::Builder::new()
         .name("sunbird-header".to_owned())
         .spawn(move || {
            while let Ok(id) = rx.recv() {
               if id & phoenix_runtime::wasm::OWNED != 0 {
                  phoenix_runtime::wasm_button_pressed(id);
               } else if let Some(engine) = phoenix_runtime::engine() {
                  crate::js::ui::press_header_button(&engine, id);
               }
            }
         });
      tx
   })
}
