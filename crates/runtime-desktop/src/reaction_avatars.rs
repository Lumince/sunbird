//! Avatars in the reaction buttons under a message, after the count, which
//! `reaction-avatars` decorators name.
//!
//! The count is an element of its own that Discord measures, so a detour of
//! its render puts it in a row with the avatars and the button grows with it.
//! It knows no more than its element id. The button's own render, which runs
//! first, has the message and the emoji too, so a detour there notes whose id
//! it is.
//!
//! Discord draws a button anew only when a hash it keeps for it changes, so a
//! detour of what compares them mixes the avatars into one. When Discord's own
//! change, a reaction did, and only now does the message plugins read tell it,
//! so they are asked again.

use std::{
   cell::RefCell,
   ffi::c_void,
   panic::{
      self,
      AssertUnwindSafe,
   },
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_runtime::Rendered;
use phoenix_sigs::locate::reaction_avatars::{
   self,
   CAPTURED,
   COUNT_ID,
   ReactionButton,
};

use crate::{
   accessories,
   cache::BoundedCache,
   gpui::{
      self,
      RawAnyElement,
      zoomed,
   },
   mana_theme::{
      color_to_hsla,
      sunbird_palette,
   },
   voice_preview,
};

/// As in Vencord's `WhoReacted`, at 100% zoom like the rest.
const SIZE: f32 = 22.0;
/// Asked for at twice the size, for zoom and sharp screens. GPUI draws a
/// larger one grainy.
const PIXELS: u32 = 44;
/// Tells overlapping avatars apart.
const RIM: f32 = 1.0;
const OVERLAP: f32 = 6.0;
const GAP: f32 = 4.0;
/// Avatars one button holds at most.
const MOST: usize = 10;
const KEPT: usize = 1024;
/// Longer than any unicode emoji.
const LONGEST_EMOJI: usize = 64;

/// `fn(out, captured or count, window, cx) -> out`.
type DrawFn = unsafe extern "C" fn(
   *mut RawAnyElement,
   *const u64,
   *mut c_void,
   *mut c_void,
) -> *mut RawAnyElement;

/// `fn(out, window, key, hash, hash, content, cx) -> out`.
type KeepFn =
   unsafe extern "C" fn(usize, usize, *const u64, u64, u64, usize, usize) -> usize;

struct Hooked {
   found: ReactionButton,
   draw:  DrawFn,
}

static HOOKED: OnceLock<Hooked> = OnceLock::new();
static KEEP: OnceLock<KeepFn> = OnceLock::new();
static COUNT: OnceLock<DrawFn> = OnceLock::new();

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Emoji {
   Custom(u64),
   Unicode(String),
}

/// Who a decorator draws on one reaction.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Reactors {
   pub emoji: Emoji,
   /// Avatar URLs.
   pub faces: Vec<String>,
   /// How many people are left out.
   pub more:  u32,
}

impl Reactors {
   /// Reads a piece: the emoji, then `user:avatar` for each person, then
   /// `+n`, with a space between.
   fn parse(text: &str) -> Option<Self> {
      let mut words = text.split_ascii_whitespace();
      let emoji = words.next()?;
      let emoji = emoji
         .parse::<u64>()
         .ok()
         .filter(|&id| id >= crate::members::MIN_SNOWFLAKE)
         .map_or_else(|| Emoji::Unicode(emoji.to_owned()), Emoji::Custom);
      let mut faces = Vec::new();
      let mut more = 0;
      for word in words {
         if let Some(left) = word.strip_prefix('+') {
            more = left.parse().unwrap_or(0);
         } else if faces.len() < MOST
            && let Some((user, hash)) = word.split_once(':')
            && let Ok(user) = user.parse()
         {
            faces.push(voice_preview::avatar_sized(user, Some(hash), PIXELS));
         }
      }
      (!faces.is_empty()).then_some(Self { emoji, faces, more })
   }

   pub fn of(rendered: &Rendered) -> Vec<Self> {
      rendered
         .pieces
         .iter()
         .filter_map(|piece| Self::parse(&piece.text))
         .collect()
   }
}

thread_local! {
   /// The message and emoji behind each count's id.
   static BUTTONS: RefCell<BoundedCache<(u64, Emoji)>> = RefCell::new(BoundedCache::new(KEPT));
   /// The hashes Discord last gave for a message's reaction, and ours.
   static DRAWN: RefCell<BoundedCache<([u64; 2], u64)>> = RefCell::new(BoundedCache::new(KEPT));
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   if !gpui::supports_accessories() {
      return;
   }
   let found = match crate::located::get("reaction_avatars::reaction_button", || {
      reaction_avatars::reaction_button(ix)
   }) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("reaction avatars: {err}");
         return;
      },
   };
   // The builders `image_any` draws with.
   gpui::locate_img(ix);
   // SAFETY: runs before Discord's threads, and `reaction_button` found both
   // renders, which take what `DrawFn` lists.
   let count = unsafe {
      crate::hook_sret::<DrawFn>(
         image,
         found.count,
         count_detour as *const () as usize,
         "reaction count",
      )
   };
   let Some(count) = count else {
      return;
   };
   let _ = COUNT.set(count);
   // SAFETY: as above, for `KeepFn`.
   let keep = unsafe {
      crate::hook_sret::<KeepFn>(
         image,
         found.keep,
         keep_detour as *const () as usize,
         "reaction button keeper",
      )
   };
   let Some(keep) = keep else {
      return;
   };
   let _ = KEEP.set(keep);
   // SAFETY: as above.
   let draw = unsafe {
      crate::hook_sret::<DrawFn>(
         image,
         found.draw,
         draw_detour as *const () as usize,
         "reaction button",
      )
   };
   if let Some(draw) = draw {
      let _ = HOOKED.set(Hooked { found, draw });
   }
}

pub fn ready() -> bool {
   HOOKED.get().is_some()
}

/// The hash in the element id at `words`, when it is one of [`COUNT_ID`]:
/// a tag, the hash, the text's own tag, its address and its length.
fn hash_of(words: &[u64], text: usize) -> Option<u64> {
   let &[_, hash, _, at, len, ..] = words else {
      return None;
   };
   (at == text as u64 && len == COUNT_ID.len() as u64).then_some(hash)
}

/// The emoji `captured` starts with: 1 and the id of a custom one, or 0 and
/// the text of a unicode one from its fourth word.
fn emoji_of(captured: &[u64]) -> Option<Emoji> {
   match *captured {
      [1, id, ..] => Some(Emoji::Custom(id)),
      [0, _, _, at, len, ..] => {
         let len = usize::try_from(len).ok()?;
         if at == 0 || !(1..=LONGEST_EMOJI).contains(&len) {
            return None;
         }
         // SAFETY: the emoji's `String`, which the button owns.
         let bytes = unsafe { std::slice::from_raw_parts(at as *const u8, len) };
         str::from_utf8(bytes).ok().map(|text| Emoji::Unicode(text.to_owned()))
      },
      _ => None,
   }
}

fn note(found: &ReactionButton, captured: *const u64) {
   // SAFETY: the locator takes only a closure that captures this much.
   let words = unsafe { std::slice::from_raw_parts(captured, CAPTURED / 8) };
   let (Some(&message), Some(emoji)) = (words.get(found.message / 8), emoji_of(words)) else {
      return;
   };
   if let Some(hash) = words.windows(5).find_map(|id| hash_of(id, found.id)) {
      BUTTONS.with_borrow_mut(|buttons| buttons.insert(hash, (message, emoji)));
   }
}

unsafe extern "C" fn draw_detour(
   out: *mut RawAnyElement,
   captured: *const u64,
   window: *mut c_void,
   cx: *mut c_void,
) -> *mut RawAnyElement {
   let hooked = HOOKED.wait();
   if !captured.is_null() {
      let _ = panic::catch_unwind(AssertUnwindSafe(|| note(&hooked.found, captured)));
   }
   // SAFETY: Discord's own arguments.
   unsafe { (hooked.draw)(out, captured, window, cx) }
}

/// Has plugins look again at a message whose reaction changed or is new, and
/// Discord draw another frame where the avatars did: a button is told apart
/// while a frame is drawn, and drawn anew in the next.
///
/// # Safety
/// `key` is a message's id and an emoji's `String`.
unsafe fn noticed(key: *const u64, hashes: [u64; 2], ours: u64) {
   use std::hash::{
      DefaultHasher,
      Hash as _,
      Hasher as _,
   };
   if !phoenix_runtime::wasm_decorates(phoenix_runtime::Decoration::ReactionAvatars) {
      return;
   }
   // SAFETY: the caller's key, whose string follows the id as its capacity,
   // address and length.
   let [message, _, at, len] = unsafe { key.cast::<[u64; 4]>().read() };
   let Some(len) = usize::try_from(len).ok().filter(|&len| at != 0 && len <= LONGEST_EMOJI) else {
      return;
   };
   // SAFETY: as above.
   let emoji = unsafe { std::slice::from_raw_parts(at as *const u8, len) };
   let mut hasher = DefaultHasher::new();
   (message, emoji).hash(&mut hasher);
   let id = hasher.finish();
   let last = DRAWN.with_borrow_mut(|drawn| drawn.insert(id, (hashes, ours)));
   if last.is_none_or(|(last, _)| last != hashes) {
      accessories::ask_again(message);
   }
   if last.is_some_and(|(_, last)| last != ours) {
      accessories::redraw();
   }
}

unsafe extern "C" fn keep_detour(
   out: usize,
   window: usize,
   key: *const u64,
   hash: u64,
   other: u64,
   content: usize,
   cx: usize,
) -> usize {
   let ours = if key.is_null() {
      0
   } else {
      // SAFETY: the key starts with the message's id.
      let message = unsafe { *key };
      panic::catch_unwind(|| {
         let ours = accessories::reactors_hash(message);
         // SAFETY: the locator found a key of the message and the emoji.
         unsafe { noticed(key, [hash, other], ours) };
         ours
      })
      .unwrap_or_default()
   };
   // SAFETY: Discord's own arguments. It only compares the hashes.
   unsafe { KEEP.wait()(out, window, key, hash ^ ours, other, content, cx) }
}

/// The people to draw after `count`.
fn reactors(found: &ReactionButton, count: *const u64) -> Option<Reactors> {
   if !phoenix_runtime::wasm_decorates(phoenix_runtime::Decoration::ReactionAvatars) {
      return None;
   }
   // SAFETY: a `Count` holds this much, and starts with its id.
   let words = unsafe { std::slice::from_raw_parts(count, found.component / 8) };
   let hash = hash_of(words, found.id)?;
   let (message, emoji) = BUTTONS.with_borrow(|buttons| buttons.get(hash).cloned())?;
   accessories::reactors(message, &emoji)
}

/// What shows through an avatar with a transparent background, which would not
/// read as a circle without: between the theme's surface and its dim text, so
/// it stands out from the button on any theme.
fn backing() -> [f32; 4] {
   let palette = sunbird_palette();
   let (under, over) = (palette.bg_surface, palette.text_muted);
   let mix = |under: u8, over: u8| ((u16::from(under) * 3 + u16::from(over) * 2) / 5) as u8;
   let color = phoenix_themes::Color::rgb(
      mix(under.r, over.r),
      mix(under.g, over.g),
      mix(under.b, over.b),
   );
   color_to_hsla(color, None)
}

fn disc(div: &mut gpui::RawDiv, side: f32, color: [f32; 4]) {
   gpui::style_div(div, |s| {
      s.lengths(&s.at.size, zoomed(side));
      s.lengths(&s.at.corner_radii, zoomed(side / 2.0));
      s.solid_background(color);
      s.float(s.at.flex_shrink, 0.0);
   });
}

/// The avatars, each over the edge of the one before, and how many are left.
fn faces(row: &mut gpui::RawDiv, people: &Reactors) {
   let backing = backing();
   let ring = color_to_hsla(sunbird_palette().bg_surface, None);
   for (index, url) in people.faces.iter().enumerate() {
      let (Some(mut image), Some(mut face), Some(mut rim)) = (
         gpui::image_zoomed(url, SIZE, SIZE / 2.0),
         gpui::h_row(0.0, false),
         gpui::h_row(0.0, false),
      ) else {
         return;
      };
      disc(&mut face, SIZE, backing);
      gpui::push_any(&mut face, &mut image);
      disc(&mut rim, SIZE + 2.0 * RIM, ring);
      let left = if index == 0 { GAP } else { -OVERLAP };
      gpui::style_div(&mut rim, |s| {
         s.lengths(&s.at.padding, zoomed(RIM));
         s.length(s.at.margin[3], zoomed(left));
      });
      if let Some(mut rim) = gpui::div_any(gpui::push_div(rim, face)) {
         gpui::push_any(row, &mut rim);
      }
   }
   if people.more > 0
      && let Some(mut left) = gpui::text_line_zoomed(
         &format!("+{}", people.more),
         color_to_hsla(sunbird_palette().text_muted, None),
         12.0,
         Some(600.0),
      )
   {
      gpui::style_div(&mut left, |s| s.length(s.at.margin[3], zoomed(GAP)));
      if let Some(mut left) = gpui::div_any(left) {
         gpui::push_any(row, &mut left);
      }
   }
}

unsafe extern "C" fn count_detour(
   out: *mut RawAnyElement,
   count: *const u64,
   window: *mut c_void,
   cx: *mut c_void,
) -> *mut RawAnyElement {
   // Read first, since drawing can consume it.
   let people = HOOKED.get().filter(|_| !count.is_null()).and_then(|hooked| {
      panic::catch_unwind(AssertUnwindSafe(|| reactors(&hooked.found, count)))
         .ok()
         .flatten()
   });
   // SAFETY: Discord's own arguments.
   let out = unsafe { COUNT.wait()(out, count, window, cx) };
   if let Some(people) = people
      && let Some(mut row) = gpui::h_row(0.0, false)
   {
      gpui::with_app(cx, || {
         // SAFETY: Discord just wrote its element to `out`. It moves into the
         // row, and the row's element takes its place.
         unsafe {
            if gpui::push_any(&mut row, &mut *out) {
               faces(&mut row, &people);
               if let Some(row) = gpui::div_any(row) {
                  out.write(row);
               }
            }
         }
      });
   }
   out
}

#[cfg(test)]
mod tests {
   use super::*;

   const HASH: &str = "a9dea4cf4fee7e2b7143e568e0022f26";

   #[test]
   fn reads_who_reacted() {
      let read = Reactors::parse(&format!("🔥 80351110224678912:{HASH} 80351110224678913: +3"))
         .unwrap();
      assert_eq!(read.emoji, Emoji::Unicode("🔥".to_owned()));
      assert_eq!(read.faces, [
         format!("https://cdn.discordapp.com/avatars/80351110224678912/{HASH}.png?size=44"),
         voice_preview::avatar_sized(80351110224678913, None, PIXELS),
      ]);
      assert_eq!(read.more, 3);
      let custom = Reactors::parse("1585138118086885376 80351110224678912:").unwrap();
      assert_eq!(custom.emoji, Emoji::Custom(1585138118086885376));
      assert_eq!(Reactors::parse("🔥"), None);
      assert_eq!(Reactors::parse(""), None);
   }

   #[test]
   fn reads_a_buttons_emoji() {
      let text = "❤️".to_owned();
      let words = [0, 0, 0, text.as_ptr() as u64, text.len() as u64, 0];
      assert_eq!(emoji_of(&words), Some(Emoji::Unicode(text.clone())));
      assert_eq!(emoji_of(&[1, 7, 0, 0, 0]), Some(Emoji::Custom(7)));
      assert_eq!(emoji_of(&[0, 0, 0, text.as_ptr() as u64, 4096]), None);
      assert_eq!(emoji_of(&[2, 0, 0, 0, 0]), None);
   }

   #[test]
   fn tells_a_counts_id() {
      let len = COUNT_ID.len() as u64;
      assert_eq!(hash_of(&[5, 9, 0x18, 0x1000, len], 0x1000), Some(9));
      assert_eq!(hash_of(&[5, 9, 0x18, 0x1008, len], 0x1000), None);
      assert_eq!(hash_of(&[5, 9, 0x18, 0x1000, 4], 0x1000), None);
   }
}
