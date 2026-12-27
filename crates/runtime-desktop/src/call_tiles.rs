//! Keeps the tiles of a call from sliding between its grid and one large tile,
//! for the `no-animation-call-tiles` tweak
//! ([`phoenix_sigs::locate::call_tiles`]).
//!
//! While enabled the tiles' layout is told the window is inactive, where
//! Discord puts each at its place at once.

use std::sync::{
   OnceLock,
   atomic::{
      AtomicBool,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::call_tiles;

/// `fn(&Window) -> bool`.
type ActiveFn = unsafe extern "C" fn(*mut u8) -> bool;

static ACTIVE: OnceLock<ActiveFn> = OnceLock::new();
static STILL: AtomicBool = AtomicBool::new(false);

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let site = match crate::located::get("call_tiles::active", || call_tiles::active(ix)) {
      Ok(site) => site,
      Err(err) => {
         log::warn!("call tiles: {err}");
         return;
      },
   };
   // SAFETY: runs before Discord's threads; the detour matches the check's ABI.
   if let Some(orig) = unsafe {
      crate::hook_call::<ActiveFn>(image, site, active as *const () as usize, "call tiles")
   } {
      let _ = ACTIVE.set(orig);
      log::info!("call tiles: hooked the window check @ {site:#x}");
   }
}

pub fn ready() -> bool {
   ACTIVE.get().is_some()
}

pub fn enable(still: bool) {
   STILL.store(still, Ordering::Release);
}

extern "C" fn active(window: *mut u8) -> bool {
   // SAFETY: forwards Discord's own argument.
   !STILL.load(Ordering::Acquire) && unsafe { ACTIVE.wait()(window) }
}
