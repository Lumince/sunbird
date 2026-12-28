//! Locates what hands Discord's media engine its video encoder options, for
//! the `nvenc-*` tweaks.
//!
//! `field(out, &serializer, &options) -> out` writes the `encoder_options`
//! field of the message that starts the engine, as CBOR: its name, then the
//! options, or null for none. Discord has none unless its servers send some,
//! and the engine then goes by its defaults, as it does for each field some
//! options leave out.

use serde::{
   Deserialize,
   Serialize,
};

use crate::{
   Found,
   index::{
      Index,
      Isa,
      Op,
      Value,
   },
   locate::abi::{
      Abi,
      Arg,
   },
};

const FIELD: &[u8] = b"encoder_optionsprobe_optionsencoder_session";
/// The field's name.
pub const NAME: &str = "encoder_options";
/// What `out` starts with when the field was written, and when it wasn't,
/// with the error after it.
pub const WRITTEN: u64 = u64::MAX - 1;
pub const FAILED: u64 = u64::MAX;
/// What `options` starts with when there are none.
pub const NONE: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncoderOptions {
   pub field: usize,
   /// `write(serializer, bytes, len) -> error`, null when it worked. It adds
   /// the bytes as they are.
   pub write: usize,
}

pub fn encoder_options(ix: &Index<'_>) -> Found<EncoderOptions> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let func = ix
      .literal(FIELD)
      .filter(|func| {
         let steps = func.steps();
         let stores = |value: u64| {
            steps.iter().any(|step| {
               matches!(step.op, Op::Store { value: Value::Imm(imm), offset: 0, size: 8, .. }
                  if imm == value)
            })
         };
         stores(WRITTEN)
            && stores(FAILED)
            && steps.iter().any(|step| {
               matches!(step.op, Op::CmpMem { offset: 0, size: 4, value, .. }
                  if i64::try_from(value) == Ok(i64::from(NONE)))
            })
      })
      .one("encoder options field")?;
   Abi::sret(&[Arg::Ptr, Arg::Ptr]).check(ix, "encoder options field", func.start)?;
   // The name's text is loaded for the call that writes it.
   let steps = func.steps();
   let named = ix.text(FIELD);
   let at = steps
      .iter()
      .position(|step| matches!(step.op, Op::Addr { target, .. } if named.contains(&target)))
      .ok_or("the encoder options field's name isn't loaded")?;
   let write = steps[at..]
      .iter()
      .take(6)
      .find_map(|step| {
         match step.op {
            Op::Call(target) => Some(target),
            _ => None,
         }
      })
      .ok_or("nothing writes the encoder options field's name")?;
   Abi::plain(&[Arg::Ptr, Arg::Ptr, Arg::Scalar]).check(ix, "encoder options text", write)?;
   Ok(EncoderOptions {
      field: func.start,
      write,
   })
}
