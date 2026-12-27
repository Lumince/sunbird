//! Locates what writes a Windows notification, for the
//! `hide-notification-*` tweaks.
//!
//! `os_notifications/toast.rs` builds the notification's XML from what Discord
//! wants to show: `toast_xml(out, toast, launch, launch_len) -> out`, with the
//! text as a `String` through the return slot.

use crate::{
   Found,
   index::{
      Index,
      Isa,
   },
   locate::abi::{
      Abi,
      Arg,
   },
};

const HEADER: &[u8] = b"<header id=\"";
const BINDING: &[u8] = b"<binding template=\"ToastGeneric\">";
const SILENT: &[u8] = b"<audio silent=\"true\"/></toast>";

/// `toast_xml`, the one function that writes all three.
pub fn toast_xml(ix: &Index<'_>) -> Found<usize> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let binding = ix.literal(BINDING);
   let silent = ix.literal(SILENT);
   let func = ix
      .literal(HEADER)
      .filter(|func| {
         let same = |other: &crate::index::Func<'_>| other.start == func.start;
         binding.iter().any(same) && silent.iter().any(same)
      })
      .one("notification XML")?
      .start;
   Abi::sret(&[Arg::Ptr, Arg::Ptr, Arg::Scalar]).check(ix, "notification XML", func)?;
   Ok(func)
}

/// Whether the build writes Windows notifications at all.
#[must_use]
pub fn windows(ix: &Index<'_>) -> bool {
   !ix.text(BINDING).is_empty()
}
