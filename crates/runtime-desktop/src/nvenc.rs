//! The `nvenc-*` tweaks: how much work Discord's NVIDIA encoder does for each
//! frame of a stream ([`phoenix_sigs::locate::nvenc_options`]).
//!
//! Discord picks the slowest preset it thinks the card keeps up with and
//! encodes each frame twice, which its estimate leaves out. On a card with one
//! encoder that is too much for 1440p at 60 fps. Its media engine takes a
//! preset of ours in place of its guess, in the options it is started with,
//! which Discord leaves out unless its servers send some. That is as Discord starts, before plugins load, so the choice last held is
//! kept in a file for the next start, as [`crate::encoders`] does.

#![cfg_attr(not(windows), allow(dead_code, unused_imports, reason = "tests build only the text"))]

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
   EncoderOptions,
   FAILED,
   NAME,
   NONE,
   WRITTEN,
   encoder_options,
};

const PLUGIN: &str = "stream-encoder-filter";
const FILE: &str = "nvenc-effort";
/// No effort held.
const DISCORDS: u8 = 0;

/// `field(out, &serializer, &options) -> out`.
type FieldFn = unsafe extern "C" fn(*mut u64, *const *mut c_void, *const u32) -> *mut u64;
/// `write(serializer, bytes, len) -> error`.
type WriteFn = unsafe extern "C" fn(*mut c_void, *const u8, usize) -> u64;

static FIELD: OnceLock<(FieldFn, WriteFn)> = OnceLock::new();
static HELD: AtomicU8 = AtomicU8::new(DISCORDS);
/// Whether a plugin held one since Discord started.
static CLAIMED: AtomicBool = AtomicBool::new(false);
static SAVED: OnceLock<PathBuf> = OnceLock::new();

/// NVENC's preset number and the engine's name for the second pass.
const fn options(effort: NvencEffort) -> (u8, &'static str) {
   match effort {
      NvencEffort::Balanced => (4, "quarter"),
      NvencEffort::Fast => (3, "off"),
      NvencEffort::Fastest => (1, "off"),
   }
}

/// The options field with `effort`, as CBOR:
/// `"encoder_options": {"all": {"nvenc": {"pinPreset": 4, "multiPass":
/// "quarter"}}, "vendors": {}}`.
fn field(effort: NvencEffort) -> Vec<u8> {
   const TEXT: u8 = 0x60;
   const MAP: u8 = 0xA0;
   let (preset, pass) = options(effort);
   let mut bytes = Vec::new();
   // Every length and number here is below 24, which goes in the first byte.
   let text = |bytes: &mut Vec<u8>, text: &str| {
      bytes.push(TEXT | text.len() as u8);
      bytes.extend_from_slice(text.as_bytes());
   };
   text(&mut bytes, NAME);
   bytes.push(MAP | 2);
   text(&mut bytes, "all");
   bytes.push(MAP | 1);
   text(&mut bytes, "nvenc");
   bytes.push(MAP | 2);
   text(&mut bytes, "pinPreset");
   bytes.push(preset);
   text(&mut bytes, "multiPass");
   text(&mut bytes, pass);
   text(&mut bytes, "vendors");
   bytes.push(MAP);
   bytes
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
#[cfg(windows)]
pub fn install(home: &Path, image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let path = SAVED.get_or_init(|| home.join(FILE));
   let found = match crate::located::get("nvenc_options::encoder_options", || encoder_options(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("NVIDIA encoder: {err}");
         return;
      },
   };
   let EncoderOptions { field, write } = found;
   // SAFETY: runs before Discord's threads, and the detour has the function's
   // ABI.
   let Some(orig) = (unsafe {
      crate::hook_sret::<FieldFn>(image, field, detour as *const () as usize, "NVIDIA encoder")
   }) else {
      return;
   };
   // SAFETY: the locator checked how the function takes its arguments.
   let write = unsafe { std::mem::transmute::<usize, WriteFn>(write) };
   let _ = FIELD.set((orig, write));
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
   FIELD.get().is_some()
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

unsafe extern "C" fn detour(
   out: *mut u64,
   serializer: *const *mut c_void,
   from: *const u32,
) -> *mut u64 {
   let &(original, write) = FIELD.wait();
   // Options from Discord's servers win over ours.
   // SAFETY: Discord's live options, which start with which kind they are.
   let none = !from.is_null() && unsafe { from.read() } == NONE;
   let Some(effort) = held().filter(|_| none && !out.is_null() && !serializer.is_null()) else {
      // SAFETY: forwards Discord's own arguments.
      return unsafe { original(out, serializer, from) };
   };
   log::info!("NVIDIA encoder: starting the media engine with {}", effort.name());
   let bytes = field(effort);
   // SAFETY: Discord's own serializer, which copies the bytes, and the return
   // slot, filled as the original does.
   unsafe {
      let error = write(serializer.read(), bytes.as_ptr(), bytes.len());
      out.write(if error == 0 { WRITTEN } else { FAILED });
      out.add(1).write(error);
   }
   out
}

#[cfg(test)]
mod tests {
   use super::{
      NvencEffort,
      field,
   };

   #[test]
   fn the_field_is_the_cbor_the_engine_reads() {
      assert_eq!(
         field(NvencEffort::Balanced),
         b"\x6Fencoder_options\xA2\x63all\xA1\x65nvenc\xA2\x69pinPreset\x04\x69multiPass\x67quarter\x67vendors\xA0"
      );
      assert_eq!(
         field(NvencEffort::Fastest),
         b"\x6Fencoder_options\xA2\x63all\xA1\x65nvenc\xA2\x69pinPreset\x01\x69multiPass\x63off\x67vendors\xA0"
      );
   }
}
