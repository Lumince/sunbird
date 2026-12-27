//! Locates what hands Discord's media engine its NVIDIA encoder options, for
//! the `nvenc-*` tweaks.
//!
//! `serialize(out, &options, serializer) -> out` writes the options' fields by
//! name into the message that starts the engine. The options are a handful of
//! bytes, so a caller can pass a changed copy.

use crate::{
   Found,
   index::{
      Index,
      Isa,
      Op,
   },
   locate::abi::{
      Abi,
      Arg,
   },
};

/// A field only the NVIDIA options have.
const FIELD: &[u8] = b"modernPresetsFromApi10vulkanInputRingmultiPassnoTemporalAq";
/// `Option<u8>`, the preset to use whatever the load: whether there is one,
/// then the number after NVENC's `P`.
pub const PIN_PRESET: usize = 3;
/// How the second pass is chosen: 0 by table, 1 at a quarter of the size, 2
/// never.
pub const MULTI_PASS: usize = 6;
/// How big the options are.
pub const SIZE: usize = 8;

pub fn nvenc_options(ix: &Index<'_>) -> Found<usize> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let func = ix
      .literal(FIELD)
      .filter(|func| {
         let steps = func.steps();
         let field = |at: usize| {
            steps.iter().any(|step| {
               matches!(step.op, Op::Offset { offset, .. }
                  if usize::try_from(offset) == Ok(at))
            })
         };
         field(PIN_PRESET) && field(MULTI_PASS) && field(SIZE - 1)
      })
      .one("NVIDIA encoder options")?
      .start;
   Abi::sret(&[Arg::Ptr, Arg::Ptr]).check(ix, "NVIDIA encoder options", func)?;
   Ok(func)
}
