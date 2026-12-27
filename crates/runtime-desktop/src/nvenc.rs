//! The `nvenc-*` tweaks: how much work Discord's NVIDIA encoder does for each
//! frame of a stream ([`phoenix_sigs::locate::nvenc_options`]).
//!
//! Discord picks the slowest preset it thinks the card keeps up with and
//! encodes each frame twice, which its estimate leaves out. On a card with one
//! encoder that is too much for 1440p at 60 fps. Its media engine takes a
//! preset of ours in place of its guess, in the options it is started with.
//! That is as Discord starts, before plugins load, so the choice last held is
//! kept in a file for the next start, as [`crate::encoders`] does.

use std::{
   ffi::c_void,
   io::ErrorKind,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      OnceLock,
      atomic::{
         AtomicBool,
         AtomicU8,
         Ordering,
      },
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::NvencEffort;
use phoenix_sigs::locate::nvenc_options::{
   MULTI_PASS,
   PIN_PRESET,
   SIZE,
   nvenc_options,
};

const PLUGIN: &str = "stream-encoder-filter";
const FILE: &str = "nvenc-effort";
/// No effort held.
const DISCORDS: u8 = 0;

/// `serialize(out, &options, serializer) -> out`.
type WriteFn = unsafe extern "C" fn(*mut u8, *const [u8; SIZE], *mut c_void) -> *mut u8;

static WRITE: OnceLock<WriteFn> = OnceLock::new();
static HELD: AtomicU8 = AtomicU8::new(DISCORDS);
/// Whether a plugin held one since Discord started.
static CLAIMED: AtomicBool = AtomicBool::new(false);
static SAVED: OnceLock<PathBuf> = OnceLock::new();

/// The preset and the second pass for `effort`.
const fn options(effort: NvencEffort) -> (u8, u8) {
   const QUARTER: u8 = 1;
   const NEVER: u8 = 2;
   match effort {
      NvencEffort::Balanced => (4, QUARTER),
      NvencEffort::Fast => (3, NEVER),
      NvencEffort::Fastest => (1, NEVER),
   }
}

const fn changed(mut from: [u8; SIZE], (preset, pass): (u8, u8)) -> [u8; SIZE] {
   from[PIN_PRESET] = 1;
   from[PIN_PRESET + 1] = preset;
   from[MULTI_PASS] = pass;
   from
}

const fn number(effort: NvencEffort) -> u8 {
   effort as u8 + 1
}

fn held() -> Option<NvencEffort> {
   let held = HELD.load(Ordering::Acquire);
   NvencEffort::ALL
      .into_iter()
      .find(|&effort| number(effort) == held)
}

/// Finds the options, and takes the effort the last run held unless its plugin
/// was turned off since or this start has plugins off.
pub fn install(home: &Path, image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let path = SAVED.get_or_init(|| home.join(FILE));
   let func = match crate::located::get("nvenc_options::nvenc_options", || nvenc_options(ix)) {
      Ok(func) => func,
      Err(err) => {
         log::warn!("NVIDIA encoder: {err}");
         return;
      },
   };
   // SAFETY: runs before Discord's threads, and the detour has the function's
   // ABI.
   let Some(orig) = (unsafe {
      crate::hook_sret::<WriteFn>(image, func, write as *const () as usize, "NVIDIA encoder")
   }) else {
      return;
   };
   let _ = WRITE.set(orig);
   if crate::safe_mode::pending(home) || !phoenix_runtime::wasm::opted_in(home, PLUGIN) {
      return;
   }
   match std::fs::read_to_string(path) {
      Ok(name) => {
         match name.trim().parse::<NvencEffort>() {
            Ok(effort) => HELD.store(number(effort), Ordering::Release),
            Err(()) => log::warn!("NVIDIA encoder: {FILE} names no effort, ignoring it"),
         }
      },
      Err(err) if err.kind() == ErrorKind::NotFound => {},
      Err(err) => log::warn!("NVIDIA encoder: {FILE}: {err}"),
   }
}

pub fn ready() -> bool {
   WRITE.get().is_some()
}

/// Takes `effort`, or Discord's own choice for none, from the media engine's
/// next start.
pub fn hold(effort: Option<NvencEffort>) {
   // Other plugins' holds come and go before this one's plugin has loaded,
   // which says nothing about the choice from the last run.
   if effort.is_some() {
      CLAIMED.store(true, Ordering::Release);
   } else if !CLAIMED.load(Ordering::Acquire) {
      return;
   }
   let number = effort.map_or(DISCORDS, number);
   if HELD.swap(number, Ordering::AcqRel) == number {
      return;
   }
   let Some(path) = SAVED.get() else { return };
   let saved = effort.map_or_else(
      || std::fs::remove_file(path),
      |effort| std::fs::write(path, effort.name()),
   );
   if let Err(err) = saved
      && err.kind() != ErrorKind::NotFound
   {
      log::warn!("NVIDIA encoder: {FILE}: {err}");
   }
}

unsafe extern "C" fn write(
   out: *mut u8,
   from: *const [u8; SIZE],
   serializer: *mut c_void,
) -> *mut u8 {
   let write = *WRITE.wait();
   let Some(effort) = held().filter(|_| !from.is_null()) else {
      // SAFETY: forwards Discord's own arguments.
      return unsafe { write(out, from, serializer) };
   };
   // SAFETY: Discord's live options, which are this many bytes.
   let ours = changed(unsafe { from.read() }, options(effort));
   log::info!("NVIDIA encoder: starting the media engine with {}", effort.name());
   // SAFETY: as above, with a copy that outlives the call.
   unsafe { write(out, &raw const ours, serializer) }
}

#[cfg(test)]
mod tests {
   use super::{
      NvencEffort,
      changed,
      options,
   };

   #[test]
   fn only_the_preset_and_the_second_pass_change() {
      let from = [1, 0, 2, 0, 9, 3, 0, 1];
      assert_eq!(changed(from, options(NvencEffort::Balanced)), [1, 0, 2, 1, 4, 3, 1, 1]);
      assert_eq!(changed(from, options(NvencEffort::Fast)), [1, 0, 2, 1, 3, 3, 2, 1]);
   }
}
