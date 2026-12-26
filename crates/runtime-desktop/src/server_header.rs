//! Plugin buttons beside the open server's name, above its channels.
//!
//! The header adds a row that ends with the name through one call, which a
//! detour takes to put the buttons in that row first.

use std::{
   ffi::c_void,
   panic::{
      self,
      AssertUnwindSafe,
   },
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
   },
};

use phoenix_hook::image::Image;

use crate::{
   double_click::primary_press,
   gpui::{
      self,
      RawDiv,
      RcFnVtbl,
      gpui_px,
      h_row,
      push_any,
      push_div,
      raw_div,
      str_to_any,
      style_div,
   },
   mana_theme::{
      color_to_hsla,
      sunbird_palette,
   },
   modal,
};

/// A plugin's button, as drawn.
pub struct Button {
   pub id:    u64,
   pub label: String,
   /// The color of a button that warns.
   pub tint:  Option<u32>,
}

/// `row.child(left)`, writing the row to `out`.
type AppendFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut RawDiv) -> *mut c_void;

const FONT_PX: f32 = 12.0;
const SEMIBOLD: f32 = 600.0;

static ORIGINAL: OnceLock<AppendFn> = OnceLock::new();
static BUTTONS: Mutex<Vec<Button>> = Mutex::new(Vec::new());

/// Hooks where the header adds the server's name, from [`crate::prepare`].
pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let site = match crate::located::SERVER_HEADER.get(ix) {
      Ok(site) => site,
      Err(err) => {
         log::warn!("server header: {err}, no plugin buttons beside the name");
         return;
      },
   };
   // SAFETY: runs before Discord's threads, and `append` has the call's
   // arguments, which the locator checked to end in a `Div`.
   if let Some(original) = unsafe {
      crate::hook_call::<AppendFn>(image, site, append as *const () as usize, "server header")
   } {
      let _ = ORIGINAL.set(original);
      log::info!("server header: hooked the name @ {site:#x}");
   }
}

/// Whether buttons can be drawn.
pub fn ready() -> bool {
   ORIGINAL.get().is_some()
}

/// Adds or replaces the button with `button.id` and redraws.
pub fn set(button: Button) {
   let mut buttons = BUTTONS.lock().unwrap_or_else(PoisonError::into_inner);
   match buttons.iter_mut().find(|known| known.id == button.id) {
      Some(known) => *known = button,
      None => buttons.push(button),
   }
   drop(buttons);
   crate::accessories::invalidate_discord_windows();
}

pub fn remove(id: u64) {
   BUTTONS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .retain(|button| button.id != id);
   crate::accessories::invalidate_discord_windows();
}

unsafe extern "C" fn append(
   out: *mut c_void,
   row: *mut c_void,
   left: *mut RawDiv,
) -> *mut c_void {
   if !left.is_null() {
      let _ = panic::catch_unwind(AssertUnwindSafe(|| {
         let buttons = BUTTONS.lock().unwrap_or_else(PoisonError::into_inner);
         for button in buttons.iter() {
            let Some(mut pill) = pill(button).and_then(gpui::div_any) else {
               continue;
            };
            // SAFETY: Discord hands over the row it just built, which only
            // this call reads.
            if push_any(unsafe { &mut *left }, &mut pill) {
               crate::health::slot_drawn(phoenix_runtime::MountSlot::ServerHeader);
            }
         }
      }));
   }
   let original = *ORIGINAL.wait();
   // SAFETY: forwards the call's own arguments.
   unsafe { original(out, row, left) }
}

fn pill(button: &Button) -> Option<RawDiv> {
   const ALIGN_CENTER: u8 = 4;
   /// `CursorStyle::PointingHand`.
   const CURSOR_POINTING_HAND: u8 = 5;
   let palette = sunbird_palette();
   let color = button
      .tint
      .map_or_else(|| color_to_hsla(palette.text_muted, None), gpui::argb_to_hsla);
   let mut pill = h_row(0.0, false)?;
   style_div(&mut pill, |s| {
      s.lengths(&[s.at.padding[1], s.at.padding[3]], gpui_px(6.0));
      s.lengths(&[s.at.padding[0], s.at.padding[2]], gpui_px(1.0));
      s.length(s.at.margin[3], gpui_px(6.0));
      s.lengths(&s.at.corner_radii, gpui_px(6.0));
      s.set(s.at.align_items, ALIGN_CENTER);
      s.set(s.at.mouse_cursor, CURSOR_POINTING_HAND);
      s.float(s.at.flex_shrink, 0.0);
      s.solid_background(color_to_hsla(palette.bg_surface, None));
   });
   let mut label = raw_div()?;
   style_div(&mut label, |s| {
      s.length(s.at.font_size, gpui_px(FONT_PX));
      s.length(s.at.line_height, gpui_px(FONT_PX + 4.0));
      s.hsla(s.at.text_color, color);
      if let Some(field) = s.at.font_weight {
         s.float(field, SEMIBOLD);
      }
   });
   let mut text = str_to_any(&button.label)?;
   if !push_any(&mut label, &mut text) {
      return None;
   }
   pill = push_div(pill, label);
   // The id is never 0, so the data pointer is never null.
   modal::listen_mouse_down(&mut pill, button.id as *mut u8, &PRESS_VTBL);
   Some(pill)
}

/// Zero-sized, so the button's id rides in its data pointer, which GPUI never
/// reads or frees.
static PRESS_VTBL: RcFnVtbl = RcFnVtbl::zst(press as *const c_void);

/// Rust ABI like the `Fn::call` slot it fills, see `modal::scrim_press`.
unsafe fn press(
   data: *const u8,
   event: *mut u8,
   phase: u8,
   hitbox: *const c_void,
   window: *const c_void,
   app: *mut u8,
) {
   let _ = panic::catch_unwind(|| {
      if phase == modal::PHASE_BUBBLE
         && modal::hovered(hitbox, window)
         && primary_press(event.cast_const().cast())
      {
         crate::server_list::pressed(data as u64);
         // The header around it opens the server's menu on a click.
         // SAFETY: GPUI lends the live App to the listener.
         unsafe { modal::stop_propagation(app) };
      }
   });
}
