//! The check that stops Jump on a blocked or ignored person's message, which
//! `no-unblock-to-jump` lets through.
//!
//! Before a jump, a predicate in `nav\chat_jump.rs` decodes why the jump might
//! need a prompt: none, the author is blocked, the author is ignored, or spam.
//! The first three are niche values with bit 63 set, and only the first is
//! exactly `1 << 63`. The predicate tells them apart with `mov rax, r15`,
//! `neg rax`, `jno`: only `1 << 63` overflows, and it falls through to the
//! path that shows no prompt and makes the predicate answer yes, so the caller
//! jumps. Every other value branches to the path that shows a prompt, and the
//! predicate answers no. At its end the answer comes from `neg r15`,
//! `seto al`, so it is yes for `1 << 63` alone.
//!
//! Linux decides the same way with the reason in `rbp`, and answers with `cmp
//! rbp, r13`, `sete al`, where `r13` was set to `1 << 63` right before the
//! decision.
//!
//! Found by a byte pattern from 2.0.101686 for Windows and one from 2.0.102043
//! for Linux. It must match once, its function's answer must come from `neg
//! r15`, `seto al`, or Linux's compare, past the predicate's jump table, and no
//! short or near jump nearby may land inside the 8 bytes
//! that the tweak rewrites. A build that moved any of that reports the miss
//! instead of patching something else.

use phoenix_hook::{
   image::Format,
   pattern::Pattern,
};

use crate::{
   Found,
   index::{
      Index,
      Isa,
   },
};

/// Why a macOS build reports no gate: no pattern was taken from its code.
pub const NOT_ON_MAC: &str = "Windows and Linux only";
/// Why an arm64 build reports none.
pub const X86_ONLY: &str = "arm64 not supported yet";

/// `mov rax, r15`, `neg rax`, `jno +0x17`.
const DECIDE: Pattern = Pattern::new("4C 89 F8 48 F7 D8 71 17");
/// `movabs r13, 1 << 63`, `mov rbp, [rsi]`, then `mov rax, rbp`, `neg rax`,
/// `jno +0x17`.
const DECIDE_LINUX: Pattern =
   Pattern::new("49 BD 00 00 00 00 00 00 00 80 48 8B 2E 48 89 E8 48 F7 D8 71 17");
/// Where the decision starts in [`DECIDE_LINUX`].
const DECIDE_LINUX_AT: usize = 13;
/// How many bytes [`DECIDE`] covers, all of which the tweak rewrites.
pub const DECIDE_LEN: usize = 8;
/// `lea rax, [table]`, `movsxd rcx, [rax + rdx*4]`: the predicate's jump table
/// over the four reasons.
const TABLE: Pattern = Pattern::new("48 8D 05 ?? ?? ?? ?? 48 63 0C 90");
/// How far past the decision the table may be.
const TABLE_WITHIN: usize = 0x200;
/// `neg r15`, `seto al`: the predicate's answer.
const ANSWER: [u8; 6] = [0x49, 0xF7, 0xDF, 0x0F, 0x90, 0xC0];
/// Where the answer sits past the table on 2.0.101686.
const ANSWER_PAST_TABLE: usize = 0x164;

/// `cmp rbp, r13`, `sete al`: the predicate's answer on Linux.
const ANSWER_LINUX: [u8; 6] = [0x4C, 0x39, 0xED, 0x0F, 0x94, 0xC0];
/// Where that answer sits past the table on 2.0.102043.
const ANSWER_PAST_TABLE_LINUX: usize = 0x10A;

/// The register that holds why the jump might need a prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Reason {
   R15,
   Rbp,
}

/// The decision and where its two paths go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Gate {
   /// The `mov rax, reason` that starts the decision.
   pub at:     usize,
   /// Which register `reason` is.
   pub reason: Reason,
   /// Where `1 << 63` goes: no prompt, and the caller jumps.
   pub allow:  usize,
   /// Where every other reason goes: a prompt, and no jump.
   pub prompt: usize,
}

/// The predicate's decision between jumping and prompting.
pub fn gate(ix: &Index<'_>) -> Found<Gate> {
   let (decide, skip, reason, answer, past_table) = match ix.image.format {
      Format::Pe => (DECIDE, 0, Reason::R15, ANSWER, ANSWER_PAST_TABLE),
      Format::Elf => (
         DECIDE_LINUX,
         DECIDE_LINUX_AT,
         Reason::Rbp,
         ANSWER_LINUX,
         ANSWER_PAST_TABLE_LINUX,
      ),
      Format::MachO => return Err(NOT_ON_MAC.to_owned()),
   };
   if ix.isa == Isa::Aarch64 {
      return Err(X86_ONLY.to_owned());
   }
   let at = crate::only(ix.image.scan(decide), "jump prompt decision")? + skip;
   let allow = at + DECIDE_LEN;
   let prompt = allow + 0x17;

   let after = ix
      .image
      .read(at, TABLE_WITHIN)
      .ok_or_else(|| format!("jump gate: {at:#x} is unmapped"))?;
   let table = match TABLE.find_in(after).as_slice() {
      [offset] => at + offset,
      [] => return Err(format!("jump gate: no reason table after {at:#x}")),
      _ => return Err(format!("jump gate: more than one table after {at:#x}")),
   };
   let answered = table + past_table;
   if ix.image.read(answered, answer.len()) != Some(&answer[..]) {
      return Err(format!(
         "jump gate: the answer is not made at {answered:#x}"
      ));
   }

   if let Some(from) = lands_inside(ix, at) {
      return Err(format!(
         "jump gate: a jump at {from:#x} lands inside {at:#x}"
      ));
   }
   Ok(Gate {
      at,
      reason,
      allow,
      prompt,
   })
}

/// A short or near jump within reach that lands past the first byte of the
/// decision and inside it, which rewriting the decision would break. Every
/// offset is tried, so a hit can be noise, and noise only turns the tweak off.
fn lands_inside(ix: &Index<'_>, at: usize) -> Option<usize> {
   /// How far a near jump is looked for on either side.
   const NEAR: usize = 0x2000;
   let inside = at + 1..at + DECIDE_LEN;
   let start = at.saturating_sub(NEAR);
   let bytes = ix.image.read(start, 2 * NEAR)?;
   for (offset, window) in bytes.windows(6).enumerate() {
      let from = start + offset;
      if (at..at + DECIDE_LEN).contains(&from) {
         continue;
      }
      let short = |len: usize, rel: u8| {
         (from + len).checked_add_signed(isize::from(i8::from_le_bytes([rel])))
      };
      let near = |len: usize, rel: &[u8]| {
         let rel = i32::from_le_bytes(rel.try_into().ok()?);
         (from + len).checked_add_signed(rel as isize)
      };
      let target = match window {
         [0x70..=0x7F | 0xEB, rel, ..] => short(2, *rel),
         [0x0F, 0x80..=0x8F, rel @ ..] => near(6, &rel[..4]),
         [0xE9, rel @ ..] => near(5, &rel[..4]),
         _ => None,
      };
      if target.is_some_and(|target| inside.contains(&target)) {
         return Some(from);
      }
   }
   None
}
