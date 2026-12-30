//! Discord's Streamer Mode switch, which `streamer-mode` turns on and off.
//!
//! The function its keybind calls for no account in particular takes the new
//! state, whether Discord turned it on by itself (for OBS) and `&mut App`. It
//! hands an account's switch to a second function, and both report the change
//! as a `streamer_mode_toggle` event, so they are found from that event: the
//! getter of its name sits in the event's vtable, one function loads that
//! vtable, and those two are the only ones to call it.

use crate::{
   Found,
   index::{
      Func,
      Index,
   },
   only,
};

const EVENT: &[u8] = b"streamer_mode_toggle";
/// The name's getter comes after `[drop, size, align]` and one more method.
const NAME_SLOT: usize = 32;
/// The getter is a `lea` of the name, too small for Windows to list among its
/// functions, and its address comes this long after it starts.
const LEA: usize = 3;
/// `xor al, 1`.
const FLIP: [u8; 2] = [0x34, 0x01];

/// The switch's getter and setter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StreamerMode {
   /// `fn(cx: &App) -> bool`, whether it is on.
   pub enabled: usize,
   /// `fn(on: bool, automatic: bool, cx: &mut App)`.
   pub set:     usize,
}

pub fn streamer_mode(ix: &Index<'_>) -> Found<StreamerMode> {
   let vtables = ix
      .text(EVENT)
      .into_iter()
      .flat_map(|text| ix.image.rip_refs(text..text + 1))
      .filter_map(|(field, _)| field.checked_sub(LEA))
      .flat_map(|getter| ix.image.pointers_to(getter))
      .filter_map(|slot| slot.checked_sub(NAME_SLOT))
      // A relocation can name the getter outside a vtable.
      .filter(|&vtable| {
         let align = ix.image.read_usize(vtable + 16);
         ix.image
            .read_usize(vtable)
            .is_some_and(|dropped| ix.image.is_code(dropped))
            && align.is_some_and(|align| align.is_power_of_two() && align <= 64)
      })
      .collect::<Vec<_>>();
   let vtable = only(vtables, "streamer mode event")?;
   let report = ix
      .loaders(vtable..vtable + 1)
      .one("streamer mode event's sender")?;
   let reporters = report.callers();
   let calls = |func: &Func<'_>, callee: usize| func.calls().contains(&callee);
   let (set, for_account) = {
      let pairs = reporters
         .iter()
         .flat_map(|set| reporters.iter().map(move |account| (set, account)))
         .filter(|(set, account)| set.start != account.start && calls(set, account.start))
         .map(|(set, account)| (set.start, account.start))
         .collect::<Vec<_>>();
      match pairs[..] {
         [pair] => pair,
         _ => return Err(format!("streamer mode: {} setter pairs", pairs.len())),
      }
   };
   // The keybind flips what the getter answers, right before it calls the
   // setter with it.
   let toggle = ix
      .func(set)?
      .callers()
      .filter(|func| func.start != for_account && calls(func, for_account))
      .iter()
      .filter_map(|func| {
         let calls = func.calls_at();
         let at = calls.iter().rposition(|&(_, callee)| callee == set)?;
         let &(site, getter) = calls.get(at.checked_sub(1)?)?;
         // The call is 5 bytes long, or 6 through a slot.
         let after = ix.image.read(site, 6 + FLIP.len())?;
         (after[5..].starts_with(&FLIP) || after[6..].starts_with(&FLIP)).then_some(getter)
      })
      .collect::<Vec<_>>();
   Ok(StreamerMode {
      enabled: only(toggle, "streamer mode getter")?,
      set,
   })
}
