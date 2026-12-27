//! Locates what decides whether the tiles of a call slide, for
//! `no-animation-call-tiles`.
//!
//! `voice/tile_flip.rs` keeps where each tile was under the element id
//! `call-tile-flip`, and moves it from there when the call goes from its grid
//! to one large tile or back. Before each layout one function asks whether the
//! window is active (`fn(&Window) -> bool`) and moves nothing when it isn't.
//! Redirecting only that call leaves every other caller of the check alone.

use iced_x86::Mnemonic;

use crate::{
   Found,
   index::{
      Index,
      Isa,
      Op,
      op::Native,
   },
};

const ID: &[u8] = b"call-tile-flip";
const FILE: &str = "voice/tile_flip.rs";
/// The answer is flipped right after the call, which no other call's is.
const REACH: usize = 4;

/// The call that asks whether the window is active.
pub fn active(ix: &Index<'_>) -> Found<usize> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let state = ix.literal(ID).one("call tile state")?.start;
   let begin = ix
      .source(FILE)
      .filter(|func| func.calls().contains(&state))
      .one("call tile layout")?;
   let steps = begin.steps();
   let sites = steps
      .iter()
      .enumerate()
      .filter(|(at, step)| {
         matches!(step.op, Op::Call(target) if target != state)
            && super::rows::hookable(ix, step)
            && steps[at + 1..]
               .iter()
               .take(REACH)
               .any(|next| matches!(next.native, Native::X86(Mnemonic::Xor)))
      })
      .map(|(_, step)| step.at)
      .collect();
   crate::only(sites, "call tile window check")
}
