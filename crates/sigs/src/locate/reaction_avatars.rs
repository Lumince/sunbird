//! The reaction buttons under a message, for drawing in one after its count.
//!
//! The reaction bar keeps a closure per button, which draws it from what it
//! captured. The count is a component of its own, which returns a GPUI
//! element that Discord measures, so what is added to it widens the button.
//! Both carry the element id the bar made for the button with [`COUNT_ID`],
//! which tells whose count is drawn.
//!
//! Discord keeps each button drawn until one of two hashes the bar passes for
//! it changes, so what is added has to change one with it.

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Op,
   },
   locate::gateway::vtable_words,
   only,
};

/// Names the count's element after a hash of the message's and the emoji's.
pub const COUNT_ID: &[u8] = b"reaction-count-in-{}-{}";
/// Only a super reaction's button flies its emoji in.
const SUPER: &[u8] = b"flight";
/// The file of what keeps a button drawn, among smaller functions.
const KEEPER: &str = "chat/burst.rs";
const SMALL: usize = 0x400;
/// The bar makes plain buttons and those of super reactions.
const BUTTONS: usize = 2;
/// What a button captures, which has held the same since 2.0.102043.
pub const CAPTURED: usize = 0x320;
const COMPONENT: std::ops::RangeInclusive<usize> = 0x40..=0x100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReactionButton {
   /// `fn(out: &mut AnyElement, captured: &Captured, window, cx) -> out`, of
   /// a button that isn't a super reaction's. `Captured` is [`CAPTURED`]
   /// bytes and starts with the emoji.
   pub draw:      usize,
   /// Where `Captured` keeps the message's id.
   pub message:   usize,
   /// `fn(out: &mut AnyElement, count: &Count, window, cx) -> out`. `Count`
   /// starts with the element id.
   pub count:     usize,
   /// Bytes in a `Count`.
   pub component: usize,
   /// `fn(out, window, key: &(u64, String), hash: u64, hash: u64, content, cx)
   /// -> out`, which draws a button's content anew where a hash is not the
   /// one it was last given for `key`, a message's id and an emoji.
   pub keep:      usize,
   /// [`COUNT_ID`], which the ids point at.
   pub id:        usize,
}

/// The size and `call` of the `dyn Fn` or component vtable at `vtable`, whose
/// two last slots are the same method.
fn method(ix: &Index<'_>, vtable: usize) -> Option<(usize, usize)> {
   let [_, size, align, _, by_mut, by_ref] = vtable_words(ix, vtable)?;
   (align == 8 && by_mut == by_ref && ix.func(by_ref).is_ok()).then_some((size, by_ref))
}

pub fn reaction_button(ix: &Index<'_>) -> Found<ReactionButton> {
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("only read on x86-64".to_owned());
   }
   let bar = ix.literal(COUNT_ID).one("reaction bar")?;
   let id = only(
      ix.text(COUNT_ID)
         .into_iter()
         .filter(|at| bar.loads().contains(at))
         .collect(),
      "reaction count id",
   )?;
   let calls = bar.calls();
   let keep = ix
      .source(KEEPER)
      .filter(|func| {
         func.size() > SMALL && calls.iter().filter(|&&call| call == func.start).count() == BUTTONS
      })
      .one("reaction button keeper")?
      .start;
   let supers = ix.literal(SUPER);
   let mut closures = bar
      .loads()
      .into_iter()
      .filter_map(|vtable| method(ix, vtable))
      .filter(|&(size, _)| size == CAPTURED)
      .map(|(_, draw)| draw)
      .collect::<Vec<_>>();
   closures.sort_unstable();
   closures.dedup();
   let mut pills = closures
      .into_iter()
      .filter_map(|draw| ix.func(draw).ok())
      .filter(|func| supers.iter().all(|found| found.start != func.start))
      .filter_map(|func| {
         let (count, component, message) = parts(ix, &func)?;
         Some(ReactionButton {
            draw: func.start,
            message,
            count,
            component,
            keep,
            id,
         })
      })
      .collect::<Vec<_>>();
   if pills.len() == 1
      && let Some(pill) = pills.pop()
   {
      return Ok(pill);
   }
   Err(format!("reaction button matched {} times", pills.len()))
}

/// The count's `render`, its size, and where the message's id is read right
/// after the count is made.
fn parts(ix: &Index<'_>, func: &Func<'_>) -> Option<(usize, usize, usize)> {
   let steps = func.steps();
   let length = ix.isa.arg(2)?;
   let made = steps.iter().enumerate().filter_map(|(at, step)| {
      let Op::Call(ctor) = step.op else {
         return None;
      };
      let named = steps[at.saturating_sub(6)..at]
         .iter()
         .any(|step| matches!(step.op, Op::Imm { reg, value: 5 } if reg == length))
         && steps[at.saturating_sub(6)..at].iter().any(|step| {
            matches!(step.op, Op::Addr { target, .. }
               if ix.image.read(target, 5) == Some(b"count"))
         });
      if !named {
         return None;
      }
      let ctor = ix.func(ctor).ok()?;
      let (component, count) = ctor
         .loads()
         .into_iter()
         .filter_map(|vtable| method(ix, vtable))
         .find(|(size, _)| COMPONENT.contains(size))?;
      let message = steps[at + 1..].iter().take(8).find_map(|step| {
         match step.op {
            Op::Load {
               base,
               offset,
               size: 8,
               ..
            } if base != ix.isa.sp() => usize::try_from(offset).ok(),
            _ => None,
         }
      })?;
      (message + 8 <= CAPTURED).then_some((count, component, message))
   });
   let mut made = made.collect::<Vec<_>>();
   (made.len() == 1).then(|| made.pop()).flatten()
}
