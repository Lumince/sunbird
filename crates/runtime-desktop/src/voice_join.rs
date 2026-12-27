//! Voice channel join requests for `ui.hook-voice-join-requests`.
//!
//! Hooks the functions a sidebar voice channel click reaches before Discord
//! connects. They return `()` and own nothing, so skipping one cancels the
//! join, and they carry the channel id at `arg1` from 2.0 and at `arg4` before.

use std::sync::{
   OnceLock,
   atomic::{
      AtomicBool,
      AtomicU32,
      AtomicUsize,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::voice_join;

/// Detour slots; builds have one join function from 2.0 and two before.
const MAX_SLOTS: usize = 4;
/// Argument words each detour forwards.
const ARGS: usize = 6;

/// A join function, five or six arguments with the channel id at
/// [`CHANNEL_ARG`]. Forwarding six words to a five-argument join is safe.
type JoinFn = unsafe extern "C" fn(usize, usize, usize, usize, usize, usize);

static WASM_ACTIVE: AtomicBool = AtomicBool::new(false);
static READY: AtomicBool = AtomicBool::new(false);
static CHANNEL_ARG: AtomicUsize = AtomicUsize::new(1);
static ORIG_JOINS: [OnceLock<JoinFn>; MAX_SLOTS] = [const { OnceLock::new() }; MAX_SLOTS];

/// Hooks the join functions from [`crate::prepare`], before Discord's threads
/// run.
pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::get("voice_join::voice_join", || voice_join::voice_join(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("voice join: {err}");
         return;
      },
   };
   if found.channel_arg >= ARGS || found.joins.len() > MAX_SLOTS {
      log::warn!(
         "voice join: {} joins with the channel at argument {} do not fit the detours",
         found.joins.len(),
         found.channel_arg
      );
      return;
   }
   CHANNEL_ARG.store(found.channel_arg, Ordering::Relaxed);

   let mut hooked = 0;
   for (slot, &addr) in found.joins.iter().enumerate() {
      // SAFETY: runs before Discord's threads, and each detour forwards six
      // argument words, at least as many as the join reads.
      if let Some(orig) =
         unsafe { crate::hook::<JoinFn>(image, addr, DETOURS[slot] as usize, "voice join") }
      {
         let _ = ORIG_JOINS[slot].set(orig);
         hooked += 1;
      }
   }
   if hooked != found.joins.len() {
      log::warn!(
         "voice join: hooked {hooked}/{} joins, leaving it off",
         found.joins.len()
      );
      return;
   }
   READY.store(true, Ordering::Release);
   log::info!("voice join: hooked {hooked} joins");
}

pub fn ready() -> bool {
   READY.load(Ordering::Acquire)
}

pub fn set_wasm_active(active: bool) {
   WASM_ACTIVE.store(active, Ordering::Release);
}

/// Where the last left press was, in pixels from the window's left edge, as
/// `f32` bits, or [`NOWHERE`].
static PRESSED_AT: AtomicU32 = AtomicU32::new(NOWHERE);
const NOWHERE: u32 = f32::NAN.to_bits();
/// Whether the press before it was a right one, which opens a menu.
static FROM_MENU: AtomicBool = AtomicBool::new(false);
static RIGHT_BEFORE: AtomicBool = AtomicBool::new(false);

/// Notes where a mouse press is.
///
/// # Safety
///
/// `event` is the live `PlatformInput` GPUI is about to dispatch.
#[cfg(any(x86_desktop, target_os = "macos", test))]
pub unsafe fn input(event: *const u8) {
   use phoenix_sigs::locate::gpui::POINTER_INPUT;

   // SAFETY: every `PlatformInput` starts with its `u32` tag.
   if event.is_null() || unsafe { event.cast::<u32>().read_unaligned() } != POINTER_INPUT.down {
      return;
   }
   // SAFETY: a mouse down holds its position and button here.
   let (x, button) = unsafe {
      (
         event
            .add(POINTER_INPUT.press_position)
            .cast::<f32>()
            .read_unaligned(),
         event.add(POINTER_INPUT.button).read(),
      )
   };
   let right = button == crate::double_click::RIGHT;
   let right_before = RIGHT_BEFORE.swap(right, Ordering::Relaxed);
   if button == crate::double_click::LEFT {
      PRESSED_AT.store(x.to_bits(), Ordering::Relaxed);
      FROM_MENU.store(right_before, Ordering::Relaxed);
   }
}

/// Whether the last press can have been on a channel in the channel list. A
/// join button elsewhere, like the one in Active Now, or in a menu closes on
/// the first click, so nothing could answer a second.
fn on_channel_list(pressed: f32, from_menu: bool, list_end: Option<f32>) -> bool {
   // Not known here, so every join counts as one from the list.
   if pressed.is_nan() {
      return true;
   }
   !from_menu && list_end.is_none_or(|end| pressed <= end)
}

fn allow(channel_id: u64) -> bool {
   if !WASM_ACTIVE.load(Ordering::Acquire) {
      return true;
   }
   let list_end = crate::sidebar::last_width()
      .map(|width| width + crate::sidebar::rail_width().unwrap_or_default());
   if !on_channel_list(
      f32::from_bits(PRESSED_AT.load(Ordering::Relaxed)),
      FROM_MENU.load(Ordering::Relaxed),
      list_end,
   ) {
      return true;
   }
   std::panic::catch_unwind(|| phoenix_runtime::wasm_voice_join(channel_id)).unwrap_or(true)
}

fn run_join(slot: usize, args: [usize; ARGS]) {
   let original = *ORIG_JOINS[slot].wait();
   let channel_id = args[CHANNEL_ARG.load(Ordering::Relaxed)] as u64;
   if !allow(channel_id) {
      return;
   }
   let [a0, a1, a2, a3, a4, a5] = args;
   // SAFETY: the trampoline runs the join with Phoenix's arguments.
   unsafe { original(a0, a1, a2, a3, a4, a5) }
}

macro_rules! detours {
   ($($join:ident => $slot:expr),+ $(,)?) => {
      $(
         extern "C" fn $join(a0: usize, a1: usize, a2: usize, a3: usize, a4: usize, a5: usize) {
            run_join($slot, [a0, a1, a2, a3, a4, a5]);
         }
      )+

      const DETOURS: [*const (); MAX_SLOTS] = [$($join as *const (),)+];
   };
}

detours! {
   join_0 => 0,
   join_1 => 1,
   join_2 => 2,
   join_3 => 3,
}

#[cfg(test)]
mod tests {
   use phoenix_sigs::locate::gpui::POINTER_INPUT;

   use super::{
      FROM_MENU,
      Ordering,
      PRESSED_AT,
      on_channel_list,
   };

   #[test]
   fn only_a_press_on_the_channel_list_waits_for_a_second_click() {
      let press = |x: f32, button: u8| {
         let mut event = [0u8; 0x20];
         event[..4].copy_from_slice(&POINTER_INPUT.down.to_ne_bytes());
         event[POINTER_INPUT.press_position..][..4].copy_from_slice(&x.to_ne_bytes());
         event[POINTER_INPUT.button] = button;
         // SAFETY: an event with the mouse down's tag, position and button.
         unsafe { super::input(event.as_ptr()) };
         on_channel_list(
            f32::from_bits(PRESSED_AT.load(Ordering::Relaxed)),
            FROM_MENU.load(Ordering::Relaxed),
            Some(312.0),
         )
      };
      let (left, right) = (crate::double_click::LEFT, crate::double_click::RIGHT);
      assert!(press(200.0, left));
      assert!(!press(900.0, left), "Active Now's Join Channel");
      assert!(press(200.0, left));
      press(200.0, right);
      assert!(!press(220.0, left), "the channel's own menu");
      assert!(press(200.0, left));
      assert!(on_channel_list(f32::NAN, false, Some(312.0)));
      assert!(on_channel_list(900.0, false, None));
   }
}
