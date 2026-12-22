//! The avatar crop tool's zoom range, which `avatar-zoom-<n>` widens.
//!
//! `discord-desktop-app-api`'s image crop builds its "Image scale" slider with
//! a range of 1.0 to 2.0 written as one `movabs rax` immediate, which it then
//! stores to the slider's frame. There is no other clamp on the crop's scale,
//! so the slider's range is what stops it at 2 times.
//!
//! Found by a byte pattern from 2.0.101686 for Windows and one from 2.0.102043
//! for Linux, which keeps the slider under `rsp`. It must match once and the
//! slider's 0.025 step must follow it, so a build that moved either reports the
//! miss instead of patching something else.

use phoenix_hook::{
   image::Format,
   pattern::Pattern,
};

use crate::{
   Found,
   index::{
      Index,
      Isa,
   },
};

/// Why a macOS build reports no range: no pattern was taken from its code.
pub const NOT_ON_MAC: &str = "Windows and Linux only";
/// Why an arm64 build reports none.
pub const X86_ONLY: &str = "arm64 not supported yet";

/// The slider's lowest and highest scale.
pub const RANGE: [f32; 2] = [1.0, 2.0];

/// `movabs rax, {1.0, 2.0}`, then `mov [rbp+0x88], rax`.
const RANGE_LOAD: Pattern = Pattern::new("48 B8 00 00 80 3F 00 00 00 40 48 89 85 88 00 00 00");
/// `mov dword [rbp+0x90], 0.025`, the slider's step.
const STEP: Pattern = Pattern::new("C7 85 90 00 00 00 CD CC CC 3C");
/// `movabs rax, {1.0, 2.0}`, then `mov [rsp+0x130], rax`.
const RANGE_LOAD_LINUX: Pattern =
   Pattern::new("48 B8 00 00 80 3F 00 00 00 40 48 89 84 24 30 01 00 00");
/// `mov dword [rsp+0x138], 0.025`, the slider's step.
const STEP_LINUX: Pattern = Pattern::new("C7 84 24 38 01 00 00 CD CC CC 3C");
/// How far past the range the step may be stored.
const STEP_WITHIN: usize = 0x100;

/// The `movabs` that loads the range, 10 bytes long.
pub fn range_load(ix: &Index<'_>) -> Found<usize> {
   let (load, step) = match ix.image.format {
      Format::Pe => (RANGE_LOAD, STEP),
      Format::Elf => (RANGE_LOAD_LINUX, STEP_LINUX),
      Format::MachO => return Err(NOT_ON_MAC.to_owned()),
   };
   if ix.isa == Isa::Aarch64 {
      return Err(X86_ONLY.to_owned());
   }
   let at = crate::only(ix.image.scan(load), "avatar crop zoom range")?;
   let after = ix
      .image
      .read(at, STEP_WITHIN)
      .ok_or_else(|| format!("avatar zoom: {at:#x} is unmapped"))?;
   if step.find_in(after).is_empty() {
      return Err(format!("avatar zoom: no 0.025 step after {at:#x}"));
   }
   Ok(at)
}
