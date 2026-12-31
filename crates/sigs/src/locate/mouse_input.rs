//! Where `PlatformInput` keeps what the mouse events after a press hold.
//!
//! Read off the input dispatcher: its table by event has each mouse event's
//! case copy the event's position into `Window::mouse_position`, and its
//! modifiers, five bytes, into `Window::modifiers`. x86-64 only.

use std::ops::Range;

use super::paint::{
   Float,
   float,
};
use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Op,
      Reg,
      Step,
   },
};

/// Cases of GPUI's `PlatformInput` past its first, `KeyDown`.
const DOWN: usize = 3;
const UP: usize = 4;
const MOVE: usize = 6;
const WHEEL: usize = 8;

/// How far into a case it copies the position and the modifiers.
const CASE: usize = 24;

/// One event of `PlatformInput`, as offsets from the enum's tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MouseEvent {
   pub tag:       u32,
   /// `position: Point<Pixels>`, two floats.
   pub position:  usize,
   /// `modifiers`: control, alt, shift, platform and function, a byte each.
   pub modifiers: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MouseInput {
   /// `Window::mouse_position`, which the next hit test reads.
   pub pointer:        usize,
   pub up:             MouseEvent,
   pub moved:          MouseEvent,
   /// `MouseMoveEvent::pressed_button`, the byte before its modifiers.
   pub pressed_button: usize,
   pub wheel:          MouseEvent,
   /// `ScrollWheelEvent::delta`: a `u32` tag, 1 for lines and 0 for pixels,
   /// then `x` and `y`.
   pub delta:          usize,
}

/// What one case copies: the event's position and modifiers, the window's
/// position, and every word it reads of the event.
#[derive(PartialEq, Eq)]
struct Case {
   position:  usize,
   modifiers: usize,
   pointer:   usize,
   reads:     Vec<(usize, u8)>,
}

/// Locates [`MouseInput`] in `dispatch`, GPUI's input dispatcher, whose
/// key-down tag is `first`.
pub fn mouse_input(ix: &Index<'_>, dispatch: usize, first: u32) -> Found<MouseInput> {
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("mouse events are read off x86-64 copies only".to_owned());
   }
   let func = ix.func(dispatch)?;
   let steps = func.steps();
   // Linux 2.0.102204 has a copy of the jump through one table at eight sites.
   let mut tables = tables(&steps).collect::<Vec<_>>();
   tables.sort_unstable();
   tables.dedup();
   let mut found = tables
      .into_iter()
      .filter_map(|table| {
         let case = |index: usize| {
            target(ix, &func, table, index)
               .and_then(|start| case(ix, &steps, start))
               .or_else(|| chained(ix, &func, &steps, index))
         };
         Some([case(DOWN)?, case(UP)?, case(MOVE)?, case(WHEEL)?])
      })
      .collect::<Vec<_>>();
   // Where the dispatcher tests every mouse event ahead of its tables, as on
   // 2.0.102043 for Linux, `chained` reads the same cases for each table.
   found.dedup();
   if found.len() != 1 {
      return Err(format!("{} tables copy the mouse's position", found.len()));
   }
   let [down, up, moved, wheel] = found.remove(0);
   let pointer = up.pointer;
   // A press and a release hold the same, a move its button before its
   // modifiers, and the wheel its distance before its position.
   let same = (down.position, down.modifiers) == (up.position, up.modifiers);
   let pressed_button = moved.position + 8;
   let delta = wheel.position.checked_sub(12);
   let delta = delta.filter(|delta| {
      let covered = |range: Range<usize>| {
         range.into_iter().all(|byte| {
            wheel
               .reads
               .iter()
               .any(|&(at, size)| (at..at + usize::from(size)).contains(&byte))
         })
      };
      covered(*delta..*delta + 12) && wheel.modifiers == wheel.position + 8
   });
   let (true, true, Some(delta)) = (
      same && [down.pointer, moved.pointer, wheel.pointer] == [pointer; 3],
      moved.modifiers == pressed_button + 1,
      delta,
   ) else {
      return Err("the mouse events are not laid out as GPUI's".to_owned());
   };
   let event = |case: &Case, index: usize| {
      Ok::<_, String>(MouseEvent {
         tag:       first + u32::try_from(index).map_err(|err| err.to_string())?,
         position:  case.position,
         modifiers: case.modifiers,
      })
   };
   Ok(MouseInput {
      pointer,
      up: event(&up, UP)?,
      moved: event(&moved, MOVE)?,
      pressed_button,
      wheel: event(&wheel, WHEEL)?,
      delta,
   })
}

/// The jump tables `steps` read, by address.
fn tables(steps: &[Step]) -> impl Iterator<Item = usize> + '_ {
   steps.iter().enumerate().filter_map(|(at, step)| {
      let Op::Addr { reg, target } = step.op else {
         return None;
      };
      steps[at + 1..]
         .iter()
         .take(3)
         .any(|step| {
            matches!(step.op, Op::LoadIndexed { base, scale: 4, size: 4, .. } if base == reg)
         })
         .then_some(target)
   })
}

/// The case for `index` where the dispatcher tests it ahead of its table:
/// since 2.0.101991, `cmp ecx, index` branches to a small table by mouse button
/// whose cases each copy the event, so any of them tells the layout.
fn chained(ix: &Index<'_>, func: &Func<'_>, steps: &[Step], index: usize) -> Option<Case> {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      Mnemonic,
   };

   const REACH: usize = 24;
   const BUTTONS: usize = 6;
   let index = u64::try_from(index).ok()?;
   steps.windows(3).find_map(|window| {
      let [cmp, branch, next] = window else {
         return None;
      };
      let (Op::Cmp { value, .. }, Op::Branch(taken)) = (cmp.op, branch.op) else {
         return None;
      };
      if value != index {
         return None;
      }
      let code = ix.image.read(branch.at, usize::from(branch.len))?;
      let start = match Decoder::with_ip(64, code, branch.at as u64, DecoderOptions::NONE)
         .decode()
         .mnemonic()
      {
         Mnemonic::Je => taken,
         Mnemonic::Jne => next.at,
         _ => return None,
      };
      let from = steps.iter().position(|step| step.at == start)?;
      let near = &steps[from..steps.len().min(from + REACH)];
      let table = tables(near).next()?;
      (0..BUTTONS).find_map(|button| case(ix, steps, target(ix, func, table, button)?))
   })
}

fn target(ix: &Index<'_>, func: &Func<'_>, table: usize, index: usize) -> Option<usize> {
   let offset = ix.image.read_u32(table + 4 * index)?.cast_signed();
   let target = table.checked_add_signed(isize::try_from(offset).ok()?)?;
   (func.start..func.end).contains(&target).then_some(target)
}

/// What the case at `start` copies, if it copies a position from one pointer
/// to another and modifiers from the first.
fn case(ix: &Index<'_>, steps: &[Step], start: usize) -> Option<Case> {
   let at = steps.iter().position(|step| step.at == start)?;
   let steps = &steps[at..steps.len().min(at + CASE)];
   let (event, position, pointer) = steps.iter().enumerate().find_map(|(i, step)| {
      let Float::Load(load) = float(ix, step)? else {
         return None;
      };
      // Linux 2.0.100825 reloads the window from the stack between the two moves.
      let next = steps.get(i + 1)?;
      let (store, window) = match next.op {
         Op::Load {
            reg, base, size: 8, ..
         } if base == ix.isa.sp() => (steps.get(i + 2)?, Some(reg)),
         _ => (next, None),
      };
      let Float::Spill { reg, base, offset } = float(ix, store)? else {
         return None;
      };
      let whole = load.size == 8
         && load.regs == [reg]
         && base != load.base
         && window.is_none_or(|reg| reg == base);
      whole.then_some((load.base, load.offset, offset))
   })?;
   let reads = steps
      .iter()
      .take_while(|step| !matches!(step.op, Op::Jump(_) | Op::Branch(_)))
      .filter_map(|step| read_of(step, event))
      .collect::<Vec<_>>();
   let mut modifiers = reads
      .iter()
      .filter(|&&(at, size)| size == 4 && reads.contains(&(at + 4, 1)))
      .map(|&(at, _)| at)
      .collect::<Vec<_>>();
   modifiers.dedup();
   let [modifiers] = modifiers[..] else {
      return None;
   };
   Some(Case {
      position: usize::try_from(position).ok()?,
      modifiers,
      pointer: usize::try_from(pointer).ok()?,
      reads,
   })
}

fn read_of(step: &Step, event: Reg) -> Option<(usize, u8)> {
   match step.op {
      Op::Load {
         base, offset, size, ..
      } if base == event => Some((usize::try_from(offset).ok()?, size)),
      _ => None,
   }
}
