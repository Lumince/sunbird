//! Discord's Streamer Mode for the `streamer-mode` tweak, through the function
//! its keybind calls ([`phoenix_sigs::locate::streamer_mode`]).
//!
//! It is turned on only where it is off, and back off only where this turned
//! it on, so someone who always has it on keeps it. Discord saves the switch,
//! so a file next to the plugins says it is ours, for a Discord that closed
//! during a stream to turn it off at the next start.

use std::{
   ffi::c_void,
   fs,
   path::PathBuf,
   sync::{
      OnceLock,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
   time::Duration,
};

use phoenix_sigs::locate::streamer_mode::StreamerMode;

static FOUND: OnceLock<StreamerMode> = OnceLock::new();
/// Whether a plugin holds the tweak.
static WANTED: AtomicBool = AtomicBool::new(false);
/// Whether a task for the UI thread is on its way.
static QUEUED: AtomicBool = AtomicBool::new(false);

const MARKER: &str = "streamer-mode-on";
/// How often, and how many times, [`started`] looks for an account.
const LOOK_EVERY: Duration = Duration::from_secs(3);
const LOOKS: u32 = 200;

type EnabledFn = unsafe extern "C" fn(*const c_void) -> bool;
type SetFn = unsafe extern "C" fn(bool, bool, *mut c_void);

pub fn install(ix: &crate::located::LazyIndex<'_>) {
   match crate::located::get("streamer_mode::streamer_mode", || {
      phoenix_sigs::locate::streamer_mode::streamer_mode(ix)
   }) {
      Ok(found) => drop(FOUND.set(found)),
      Err(err) => log::warn!("streamer mode: {err}"),
   }
}

pub fn ready() -> bool {
   FOUND.get().is_some()
}

/// Turns off what an earlier run left on, once an account is signed in, since
/// the switch is each account's own.
pub fn started() {
   if !ready() || !marker().is_some_and(|marker| marker.exists()) {
      return;
   }
   std::thread::spawn(|| {
      for _ in 0..LOOKS {
         std::thread::sleep(LOOK_EVERY);
         if crate::clients::for_front().is_some() {
            queue();
            return;
         }
      }
   });
}

pub fn enable(on: bool) {
   if WANTED.swap(on, Ordering::AcqRel) != on {
      queue();
   }
}

fn marker() -> Option<PathBuf> {
   phoenix_runtime::state().map(|state| state.home.join(MARKER))
}

fn queue() {
   if !ready() || QUEUED.swap(true, Ordering::AcqRel) {
      return;
   }
   if !crate::redraw::with_app(Box::new(sync)) {
      QUEUED.store(false, Ordering::Release);
      log::warn!("streamer mode: no window to change it in");
   }
}

/// What to do about Streamer Mode, from whether it is wanted, on, and on
/// because of us.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
   TurnOn,
   TurnOff,
   /// The user turned it off since.
   Forget,
   Nothing,
}

const fn change(wanted: bool, on: bool, ours: bool) -> Change {
   match (wanted, on, ours) {
      (true, false, false) => Change::TurnOn,
      (false, true, true) => Change::TurnOff,
      (false, false, true) => Change::Forget,
      _ => Change::Nothing,
   }
}

fn sync(app: *mut c_void) {
   QUEUED.store(false, Ordering::Release);
   let (Some(found), Some(marker)) = (FOUND.get(), marker()) else {
      return;
   };
   // SAFETY: the located getter, called with the live App on its own thread.
   let on = unsafe { std::mem::transmute::<usize, EnabledFn>(found.enabled)(app) };
   let set = |on| {
      // SAFETY: the located setter, called as Discord's keybind does.
      unsafe { std::mem::transmute::<usize, SetFn>(found.set)(on, false, app) }
   };
   match change(WANTED.load(Ordering::Acquire), on, marker.exists()) {
      Change::TurnOn => {
         // Without the file nothing would turn it off again.
         match fs::write(&marker, []) {
            Ok(()) => set(true),
            Err(err) => log::warn!("streamer mode: {}: {err}", marker.display()),
         }
      },
      Change::TurnOff => {
         set(false);
         let _ = fs::remove_file(&marker);
      },
      Change::Forget => drop(fs::remove_file(&marker)),
      Change::Nothing => {},
   }
}

#[cfg(test)]
mod tests {
   use super::{
      Change,
      change,
   };

   #[test]
   fn only_turns_off_what_it_turned_on() {
      assert_eq!(change(true, false, false), Change::TurnOn);
      assert_eq!(change(true, true, false), Change::Nothing);
      assert_eq!(change(false, true, false), Change::Nothing);
      assert_eq!(change(false, true, true), Change::TurnOff);
   }

   #[test]
   fn leaves_it_off_where_the_user_turned_it_off() {
      assert_eq!(change(true, false, true), Change::Nothing);
      assert_eq!(change(false, false, true), Change::Forget);
   }
}
