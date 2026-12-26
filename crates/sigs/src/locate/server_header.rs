//! The open server's header above its channels, where it adds the server's
//! name.
//!
//! The header wraps the name and then its arrow in a drop shadow through one
//! function, and adds each to its row through the same two:
//!
//! ```text
//! name = shadow("guild-header-name-shadow", ..); left = left.child(name); row = row.child(left);
//! arrow = shadow("guild-header-chevron-shadow", ..); right = right.child(arrow); row = row.child(right);
//! ```

use crate::{
   Found,
   index::{
      Index,
      Op,
   },
};

const NAME: &[u8] = b"guild-header-name-shadow";
const ARROW: &[u8] = b"guild-header-chevron-shadow";
/// The bytes a call the hook can redirect takes, direct or through a pointer.
const CALLS: [u8; 2] = [5, 6];

/// The call `row.child(left)` in the header, `(out, row, left: &mut Div)`,
/// where `left` ends with the server's name. `into_any` is `Div::into_any`.
pub fn name_append(ix: &Index<'_>, into_any: usize) -> Found<usize> {
   let loading = |text: &[u8]| {
      ix.funcs(
         ix.text(text)
            .into_iter()
            .flat_map(|hit| ix.loads_of(hit..hit + 1))
            .map(|(site, _)| site),
      )
   };
   let header = loading(NAME)
      .and(&loading(ARROW))
      .one("the server header")?;
   let steps = header.steps();
   let calls_after = |text: &[u8]| {
      let hits = ix.text(text);
      let at = steps
         .iter()
         .position(|step| matches!(step.op, Op::Addr { target, .. } if hits.contains(&target)))
         .ok_or("the server header loads neither shadow's name")?;
      Ok::<_, String>(
         steps[at..]
            .iter()
            .filter_map(|step| match step.op {
               Op::Call(target) => Some((step.at, step.len, target)),
               _ => None,
            })
            .collect::<Vec<_>>(),
      )
   };
   let name = calls_after(NAME)?;
   let arrow = calls_after(ARROW)?;
   let [(_, _, shadow), (_, _, child), (site, len, append), ..] = name[..] else {
      return Err("the server header adds no name".to_owned());
   };
   let again = |callee: usize| arrow.iter().filter(|call| call.2 == callee).count() == 1;
   if ![shadow, child, append].into_iter().all(again) {
      return Err("the server header adds its name and arrow differently".to_owned());
   }
   if !ix.func(append)?.calls().contains(&into_any) {
      return Err(format!("{append:#x}, which adds the server's name, takes no Div"));
   }
   if !CALLS.contains(&len) {
      return Err(format!("the call at {site:#x} is {len} bytes"));
   }
   Ok(site)
}
