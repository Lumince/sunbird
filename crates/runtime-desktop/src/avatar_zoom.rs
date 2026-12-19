//! Avatar crop zoom past 200% for the `avatar-zoom-<n>` tweak
//! ([`phoenix_sigs::locate::avatar_zoom`]).
//!
//! The crop tool's "Image scale" slider gets its 1.0 to 2.0 range from a
//! `movabs rax` immediate. Before Discord's threads run, that instruction is
//! turned into a RIP-relative load of the same two floats from fresh memory
//! within reach of the image, padded with a `nop` to the same length, so the
//! store after it is untouched. The block holds 1.0 and 2.0 until a plugin
//! takes the tweak. Taking it only stores a new maximum there, so no code is
//! written while Discord runs. The highest maximum any plugin holds wins, and
//! after the last hold goes it is 2.0 again.

use std::sync::atomic::{
   AtomicU32,
   AtomicUsize,
   Ordering,
};

use phoenix_hook::image::Image;
use phoenix_runtime::Tweak;
use phoenix_sigs::locate::avatar_zoom::{
   self,
   RANGE,
};

/// The `movabs rax, imm64` being replaced, and the `mov rax, [rip+disp32]`
/// with a 3-byte `nop` that replaces it.
const MOVABS_LEN: usize = 10;
const LOAD_LEN: usize = 7;
const LOAD: [u8; 3] = [0x48, 0x8B, 0x05];
const NOP3: [u8; 3] = [0x0F, 0x1F, 0x00];

/// Where the range is, or 0 before [`install`] rewrites the load.
static RANGE_AT: AtomicUsize = AtomicUsize::new(0);

/// Rewrites the range's load from [`crate::prepare`], before Discord's
/// threads run.
pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let at = match crate::located::get("avatar_zoom::range_load", || avatar_zoom::range_load(ix)) {
      Ok(at) => at,
      Err(err) => {
         log::warn!("avatar zoom: {err}, the crop stops at 2 times");
         return;
      },
   };
   let Some(block) = image.alloc_in_reach(size_of::<[f32; 2]>(), |block| rel(at, block).is_some())
   else {
      log::warn!("avatar zoom: no memory within reach of the range's load");
      return;
   };
   let Some(rel) = rel(at, block) else {
      return;
   };
   // SAFETY: `block` is fresh writable memory, aligned to a page, that nothing
   // reads before the load is rewritten below.
   unsafe { (block as *mut [f32; 2]).write(RANGE) };
   let mut code = [0; MOVABS_LEN];
   code[..3].copy_from_slice(&LOAD);
   code[3..LOAD_LEN].copy_from_slice(&rel.to_le_bytes());
   code[LOAD_LEN..].copy_from_slice(&NOP3);
   // SAFETY: runs before Discord's threads, and the new load reads the same
   // two floats into `rax` that the immediate held.
   if let Err(err) = unsafe { image.write_code(at, &code) } {
      log::error!("avatar zoom: {err}");
      return;
   }
   RANGE_AT.store(block, Ordering::Release);
   log::info!("avatar zoom: the crop range is read from {block:#x}");
}

/// The displacement from the load at `at` to `to`, when it fits.
fn rel(at: usize, to: usize) -> Option<i32> {
   let to = i64::try_from(to).ok()?;
   let end = i64::try_from(at + LOAD_LEN).ok()?;
   i32::try_from(to - end).ok()
}

pub fn ready() -> bool {
   RANGE_AT.load(Ordering::Acquire) != 0
}

/// Lets the crop zoom up to the highest of `held`, each a percentage, or to
/// 200 when it is empty.
pub fn set(held: impl IntoIterator<Item = u16>) {
   let block = RANGE_AT.load(Ordering::Acquire);
   if block == 0 {
      return;
   }
   let max = held.into_iter().max().map_or(RANGE[1], |percent| {
      f32::from(percent.clamp(Tweak::MIN_AVATAR_ZOOM, Tweak::MAX_AVATAR_ZOOM)) / 100.0
   });
   // SAFETY: the block lives as long as the process and holds two aligned
   // `f32`s that Discord's load only reads.
   let at = unsafe { AtomicU32::from_ptr((block as *mut u32).add(1)) };
   at.store(max.to_bits(), Ordering::Release);
}
