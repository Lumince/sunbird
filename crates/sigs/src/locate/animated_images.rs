//! What draws a picture still or moving, for `animate-images`.
//!
//! Avatars, icons and the like move only under the pointer, in two ways. Some
//! keep a still and a moving address and ask one function which to draw. It
//! starts a `hover-delay` timer, as tooltips do, but a tooltip also makes its
//! own `hover-since` state for when the pointer came, where a picture brings
//! one. In a message the row knows about the pointer, so a picture there is
//! handed one address and whether it moves, which its render reads.

use crate::{
   Found,
   index::{
      Index,
      Op,
   },
};

const TIMER: &[u8] = b"hover-delay";
const TOOLTIP_STATE: &[u8] = b"hover-since";
/// A name only the picture's render gives, for a part of one with a tint.
const TINT: &[u8] = b"{}.tint_mask";

/// The picture's address, a `SharedString`.
pub const ADDRESS_AT: usize = 0x68;
/// Whether it moves, a bool.
pub const MOVES_AT: usize = 0x9b;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AnimatedImages {
   /// `fn(state, delay, played by: u8, window, app) -> bool`.
   pub hover_plays: usize,
   /// `fn(out, &picture, bool, 5 words)`.
   pub render:      usize,
}

pub fn animated_images(ix: &Index<'_>) -> Found<AnimatedImages> {
   Ok(AnimatedImages {
      hover_plays: hover_plays(ix)?,
      render:      render(ix)?,
   })
}

fn hover_plays(ix: &Index<'_>) -> Found<usize> {
   let func = loaders_of(ix, TIMER)
      .filter(|func| {
         !func
            .loads()
            .iter()
            .any(|&at| ix.image.read(at, TOOLTIP_STATE.len()) == Some(TOOLTIP_STATE))
      })
      .one("hovered picture check")?;
   Ok(func.start)
}

fn render(ix: &Index<'_>) -> Found<usize> {
   let func = loaders_of(ix, TINT).one("picture render")?;
   let steps = func.steps();
   let reads = |wanted: usize, taken: bool| {
      steps.iter().any(|step| {
         match step.op {
            Op::Offset { offset, .. } => taken && offset == wanted.cast_signed(),
            Op::Load {
               offset, size: 1, ..
            } => !taken && offset == wanted.cast_signed(),
            _ => false,
         }
      })
   };
   if reads(ADDRESS_AT, true) && reads(MOVES_AT, false) {
      Ok(func.start)
   } else {
      Err("the picture's render reads other fields".to_owned())
   }
}

fn loaders_of<'ix>(ix: &'ix Index<'_>, text: &[u8]) -> crate::index::Funcs<'ix> {
   let sites = ix
      .text(text)
      .into_iter()
      .flat_map(|at| ix.loads_of(at..at + 1))
      .map(|(site, _)| site);
   ix.funcs(sites)
}
