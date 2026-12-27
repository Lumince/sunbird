//! Windows notifications without some of their parts, for the
//! `hide-notification-*` tweaks ([`phoenix_sigs::locate::toast`]).
//!
//! Discord writes each notification as XML. The detour takes the unwanted
//! elements out of the text it wrote, which only ever makes it shorter, so the
//! string stays Discord's own allocation. Everything else stays as it was,
//! like the buttons that answer a call.

use std::ops::Range;

use phoenix_runtime::ToastPart;

/// Which parts to leave out, a bit per [`ToastPart`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Parts(u8);

impl Parts {
   #[must_use]
   pub const fn with(self, part: ToastPart) -> Self {
      Self(self.0 | 1 << part as u8)
   }

   const fn has(self, part: ToastPart) -> bool {
      self.0 & 1 << part as u8 != 0
   }
}

/// Takes `parts` out of the notification `xml`.
fn trim(xml: &mut Vec<u8>, parts: Parts) {
   let text = xml.as_slice();
   let mut gone = Vec::<Range<usize>>::new();
   let mut kept = 0;
   let mut actions = None;
   let mut title = None;
   let mut header = None;
   let mut at = 0;
   while let Some(open) = find(text, at, b"<") {
      let Some(end) = tag_end(text, open) else {
         return;
      };
      let tag = &text[open..end];
      if is(tag, b"<header") {
         header = Some(open..end);
      } else if tag == b"<text>" && title.is_none() {
         title = find(text, end, b"<").map(|close| &text[end..close]);
      } else if tag == b"<actions>" {
         actions = Some(open);
      } else if tag == b"</actions>" {
         if kept == 0
            && let Some(start) = actions
         {
            gone.retain(|range| range.start < start);
            gone.push(start..end);
         }
      } else if is(tag, b"<input") {
         if parts.has(ToastPart::Reply) {
            gone.push(open..end);
         } else {
            kept += 1;
         }
      } else if is(tag, b"<action") {
         if hidden(tag, parts) {
            gone.push(open..end);
         } else {
            kept += 1;
         }
      }
      at = end;
   }
   // The header says who or where the message is from. It stays when the title
   // doesn't say it too.
   if parts.has(ToastPart::Header)
      && let Some(range) = header
      && let (Some(name), Some(title)) = (attribute(&text[range.clone()], b" title=\""), title)
      && !name.is_empty()
      && find(title, 0, name).is_some()
   {
      gone.push(range);
   }
   gone.sort_unstable_by_key(|range| range.start);
   for range in gone.into_iter().rev() {
      xml.drain(range);
   }
}

/// Whether an `<action>` is one of the buttons to leave out. Its arguments are
/// `<notification>|<what it does>|<link>`.
fn hidden(tag: &[u8], parts: Parts) -> bool {
   let Some(does) = attribute(tag, b" arguments=\"")
      .and_then(|arguments| arguments.split(|&byte| byte == b'|').nth(1))
   else {
      return false;
   };
   [
      (ToastPart::Reply, &b"reply"[..]),
      (ToastPart::MarkRead, b"read"),
      (ToastPart::Reactions, b"react"),
   ]
   .into_iter()
   .any(|(part, name)| {
      parts.has(part)
         && does
            .strip_prefix(name)
            .is_some_and(|rest| rest.is_empty() || rest[0] == b':')
   })
}

/// Whether `tag` opens an element called `name`, which starts with `<`.
fn is(tag: &[u8], name: &[u8]) -> bool {
   tag
      .strip_prefix(name)
      .is_some_and(|rest| matches!(rest.first(), Some(b' ' | b'>' | b'/')))
}

fn attribute<'a>(tag: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
   let start = find(tag, 0, name)? + name.len();
   Some(&tag[start..find(tag, start, b"\"")?])
}

/// The end of the tag that opens at `open`, past any `>` in quotes.
fn tag_end(text: &[u8], open: usize) -> Option<usize> {
   let mut quoted = false;
   text[open..].iter().position(|&byte| {
      quoted ^= byte == b'"';
      byte == b'>' && !quoted
   })
   .map(|len| open + len + 1)
}

fn find(text: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
   text
      .get(from..)?
      .windows(needle.len())
      .position(|window| window == needle)
      .map(|at| from + at)
}

#[cfg(windows)]
pub use hook::{
   enable,
   install,
   ready,
};

#[cfg(windows)]
mod hook {
   use std::{
      ffi::c_void,
      sync::{
         OnceLock,
         atomic::{
            AtomicU8,
            Ordering,
         },
      },
   };

   use phoenix_hook::image::Image;
   use phoenix_sigs::locate::toast;

   use super::{
      Parts,
      trim,
   };

   /// `toast_xml(out, toast, launch, launch_len) -> out`.
   type XmlFn = unsafe extern "C" fn(*mut Text, *const c_void, *const u8, usize) -> *mut Text;

   /// A `String` as Discord's compiler lays it out.
   #[repr(C)]
   struct Text {
      capacity: usize,
      ptr:      *mut u8,
      len:      usize,
   }

   /// Longer than any notification Windows takes.
   const MAX: usize = 0x1_0000;

   static XML: OnceLock<XmlFn> = OnceLock::new();
   static HIDDEN: AtomicU8 = AtomicU8::new(0);

   pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
      let func = match crate::located::get("toast::toast_xml", || toast::toast_xml(ix)) {
         Ok(func) => func,
         Err(err) => {
            log::warn!("notification parts: {err}");
            return;
         },
      };
      // SAFETY: runs before Discord's threads, and the detour has the
      // function's ABI.
      if let Some(orig) = unsafe {
         crate::hook_sret::<XmlFn>(image, func, xml as *const () as usize, "notification parts")
      } {
         let _ = XML.set(orig);
         log::info!("notification parts: hooked @ {func:#x}");
      }
   }

   pub fn ready() -> bool {
      XML.get().is_some()
   }

   pub fn enable(parts: Parts) {
      HIDDEN.store(parts.0, Ordering::Release);
   }

   unsafe extern "C" fn xml(
      out: *mut Text,
      toast: *const c_void,
      launch: *const u8,
      launch_len: usize,
   ) -> *mut Text {
      // SAFETY: forwards Discord's own arguments.
      let out = unsafe { XML.wait()(out, toast, launch, launch_len) };
      let parts = Parts(HIDDEN.load(Ordering::Acquire));
      // SAFETY: the return slot Discord just wrote.
      let Some(text) = (unsafe { out.as_mut() }) else {
         return out;
      };
      if parts == Parts::default()
         || text.ptr.is_null()
         || text.len > MAX
         || text.len > text.capacity
      {
         return out;
      }
      // SAFETY: the string's own `len` bytes, which nothing else holds yet.
      let bytes = unsafe { std::slice::from_raw_parts_mut(text.ptr, text.len) };
      let mut short = bytes.to_vec();
      trim(&mut short, parts);
      if short.starts_with(b"<toast") && short.len() <= bytes.len() {
         bytes[..short.len()].copy_from_slice(&short);
         text.len = short.len();
      }
      out
   }
}

#[cfg(test)]
mod tests {
   use super::{
      Parts,
      ToastPart,
      trim,
   };

   const HEAD: &str = r#"<toast launch="m|open|discord://-/channels/@me/1">"#;
   const HEADER: &str = r#"<header id="1" title="Lumi &gt;" arguments="m|open|x"/>"#;
   const VISUAL: &str = r#"<visual><binding template="ToastGeneric"><text>Lumi &gt;</text><text>hi</text></binding></visual>"#;
   const INPUT: &str = r#"<input id="reply" type="text" placeHolderContent="Send Message"/>"#;
   const READ: &str = r#"<action content="Mark As Read" arguments="m|read:1:2|x"/>"#;
   const REACT: &str = r#"<action content="+1 />" arguments="m|react:1:2|x"/>"#;
   const SEND: &str = r#"<action content="Send" arguments="m|reply:1|x" hint-inputId="reply"/>"#;
   const TAIL: &str = r#"<audio silent="true"/></toast>"#;

   fn message() -> String {
      format!("{HEAD}{HEADER}{VISUAL}<actions>{INPUT}{READ}{REACT}{SEND}</actions>{TAIL}")
   }

   fn trimmed(xml: &str, parts: &[ToastPart]) -> String {
      let mut bytes = xml.as_bytes().to_vec();
      trim(
         &mut bytes,
         parts
            .iter()
            .fold(Parts::default(), |all, &part| all.with(part)),
      );
      String::from_utf8(bytes).unwrap()
   }

   #[test]
   fn each_part_goes_alone() {
      let all = message();
      assert_eq!(trimmed(&all, &[]), all);
      assert_eq!(trimmed(&all, &[ToastPart::Header]), all.replace(HEADER, ""));
      assert_eq!(
         trimmed(&all, &[ToastPart::Reply]),
         all.replace(INPUT, "").replace(SEND, "")
      );
      assert_eq!(trimmed(&all, &[ToastPart::MarkRead]), all.replace(READ, ""));
      assert_eq!(trimmed(&all, &[ToastPart::Reactions]), all.replace(REACT, ""));
   }

   #[test]
   fn nothing_is_left_of_an_empty_row_of_buttons() {
      let parts = [
         ToastPart::Header,
         ToastPart::Reply,
         ToastPart::MarkRead,
         ToastPart::Reactions,
      ];
      assert_eq!(trimmed(&message(), &parts), format!("{HEAD}{VISUAL}{TAIL}"));
   }

   #[test]
   fn a_header_that_adds_something_stays() {
      let xml = message().replace(r#"title="Lumi &gt;""#, r##"title="#general""##);
      assert_eq!(trimmed(&xml, &[ToastPart::Header]), xml);
   }

   #[test]
   fn a_calls_buttons_stay() {
      let xml = format!(
         r#"{HEAD}{VISUAL}<actions><action content="Accept" arguments="m|call-accept|x"/></actions>{TAIL}"#
      );
      let parts = [
         ToastPart::Reply,
         ToastPart::MarkRead,
         ToastPart::Reactions,
      ];
      assert_eq!(trimmed(&xml, &parts), xml);
   }

   #[test]
   fn a_cut_off_text_is_left_alone() {
      let xml = r#"<toast launch="m"><header id="1"#;
      assert_eq!(trimmed(xml, &[ToastPart::Header]), xml);
   }
}
