//! Turns on Discord's own floating player for the `media-pip` tweak, which keeps
//! a chat video or sound playing once it is scrolled away or its channel left
//! ([`phoenix_sigs::locate::media_pip`]).
//!
//! What Discord answers for an account its experiment leaves out is changed, a
//! constant in its data, and the setting that comes with it reads as on.
//! Discord looks at both each time it draws.

use std::sync::{
   OnceLock,
   atomic::{
      AtomicBool,
      Ordering,
   },
};

use phoenix_hook::image::Image;

/// `fn(cx: &App) -> u64`.
type SettingFn = unsafe extern "C" fn(usize) -> u64;

/// The bit of the packed setting that says it is on.
const ENABLED: u64 = 1 << 40;

static SETTING: OnceLock<SettingFn> = OnceLock::new();
static ANSWER_AT: OnceLock<usize> = OnceLock::new();
static ON: AtomicBool = AtomicBool::new(false);

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::get("media_pip::media_pip", || {
      phoenix_sigs::locate::media_pip::media_pip(ix)
   }) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("media picture in picture: {err}");
         return;
      },
   };
   // SAFETY: runs before Discord's threads; the detour has the reader's ABI
   // and forwards its argument.
   if let Some(setting) = unsafe {
      crate::hook::<SettingFn>(
         image,
         found.setting,
         setting_detour as *const () as usize,
         "media picture in picture: hook failed",
      )
   } {
      let _ = SETTING.set(setting);
      let _ = ANSWER_AT.set(found.answer);
   }
}

pub fn ready() -> bool {
   ANSWER_AT.get().is_some()
}

pub fn enable(on: bool) {
   let Some(&at) = ANSWER_AT.get() else {
      return;
   };
   if ON.swap(on, Ordering::AcqRel) == on {
      return;
   }
   // SAFETY: the located word is aligned and mapped for the process's life,
   // and Discord reads its lowest byte as a bool, which both values are.
   if let Err(err) = unsafe { phoenix_hook::image::swap_words(&[(at, usize::from(on))]) } {
      ON.store(!on, Ordering::Release);
      log::error!("media picture in picture: {err}");
   }
}

unsafe extern "C" fn setting_detour(app: usize) -> u64 {
   // SAFETY: forwards the reader's own argument.
   let setting = unsafe { SETTING.wait()(app) };
   if ON.load(Ordering::Relaxed) {
      setting | ENABLED
   } else {
      setting
   }
}
