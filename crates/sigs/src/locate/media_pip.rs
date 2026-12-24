//! Discord's own floating player for chat's videos and audio, which `media-pip`
//! turns on. Two things keep it off: an experiment, and a "Sticky media
//! playback" setting that is off by default and only shown on a developer page.
//!
//! Discord keeps each experiment as a static of the values that count as on,
//! its name, its variants, its id and, last, the answer for an account in no
//! variant that counts. The runtime writes that last byte. The setting is a
//! value it reads by its name each time.

use crate::{
   Found,
   index::Index,
   one,
};

const NAME: &[u8] = b"2026-11-media-picture-in-picture";
/// Where the static keeps its name, id and answer.
const NAME_AT: usize = 0x10;
const ID_AT: usize = 0x30;
const ANSWER_AT: usize = 0x38;
const SETTING: &[u8] = b"desktop.media_pip";
/// `lea` of a 64-bit register, which ends where its address starts, a byte
/// for the register later.
const LEA: [u8; 2] = [0x48, 0x8d];

/// What keeps the floating player off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MediaPip {
   /// The aligned word whose lowest byte is the experiment's answer, 0 as
   /// Discord ships it.
   pub answer:  usize,
   /// `fn(cx: &App) -> u64`, the setting, packed. Bit 40 is whether it is on.
   pub setting: usize,
}

pub fn media_pip(ix: &Index<'_>) -> Found<MediaPip> {
   Ok(MediaPip {
      answer:  answer(ix)?,
      setting: setting(ix)?,
   })
}

fn answer(ix: &Index<'_>) -> Found<usize> {
   let words = ix
      .text(NAME)
      .into_iter()
      .flat_map(|name| ix.image.pointers_to(name))
      .filter_map(|slot| slot.checked_sub(NAME_AT))
      .filter(|&at| {
         let word = |offset| ix.image.read_usize(at + offset);
         word(NAME_AT + 8) == Some(NAME.len())
            && word(8) == Some(1)
            && word(0).and_then(|values| ix.image.read(values, 1)) == Some(&[1])
            && word(ID_AT).is_some_and(|id| id != 0 && u32::try_from(id).is_ok())
            && word(ANSWER_AT) == Some(0)
      })
      .map(|at| at + ANSWER_AT)
      .collect::<Vec<_>>();
   one("picture in picture experiment", &words)
}

/// The setting's name is a static that its writers copy whole, and that its
/// one reader takes by reference.
fn setting(ix: &Index<'_>) -> Found<usize> {
   let readers = ix
      .text(SETTING)
      .into_iter()
      .flat_map(|name| ix.image.pointers_to(name))
      .filter(|slot| ix.image.read_usize(slot + 8) == Some(SETTING.len()))
      .flat_map(|slot| ix.image.rip_refs(slot..slot + 1))
      .filter(|&(field, _)| ix.image.read(field - 3, 2) == Some(&LEA))
      .map(|(field, _)| field);
   Ok(ix.funcs(readers).one("sticky media playback setting")?.start)
}
