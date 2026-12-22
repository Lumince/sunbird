//! Jump straight to a blocked or ignored person's message for the
//! `no-unblock-to-jump` tweak ([`phoenix_sigs::locate::jump_gate`]).
//!
//! Before Discord's threads run, the predicate's `mov rax, reason`, `neg rax`,
//! `jno`, where `reason` is `r15` on Windows and `rbp` on Linux, is replaced by a jump to an island of Sunbird's own, within reach of
//! the image, that runs the same three instructions and jumps back to the
//! same two places. While a plugin holds the tweak, the island first turns a
//! blocked or ignored reason (bit 63 set) into the no-prompt reason
//! (`1 << 63`) in that register, so the predicate takes its no-prompt path,
//! answers yes at its end, where it tests the same register again, and the caller jumps, as it does
//! for anyone else. Spam (bit 63 clear) keeps its prompt. Taking the tweak only
//! flips a flag the island reads, so no code is written while Discord runs.

use std::sync::atomic::{
   AtomicU8,
   AtomicUsize,
   Ordering,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::jump_gate::{
   self,
   DECIDE_LEN,
   Gate,
   Reason,
};

/// Where the flag sits in the island's block, and where its code starts.
const FLAG: usize = 0;
const CODE: usize = 0x10;

/// The flag, or 0 before [`install`] points the decision at the island.
static FLAG_AT: AtomicUsize = AtomicUsize::new(0);

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let gate = match crate::located::get("jump_gate::gate", || jump_gate::gate(ix)) {
      Ok(gate) => gate,
      Err(err) => {
         log::warn!("jump gate: {err}, blocked and ignored people keep the prompt");
         return;
      },
   };
   let len = CODE + island(gate, 0).len();
   let Some(block) = image.alloc_in_reach(len, |block| reaches(gate, block)) else {
      log::warn!("jump gate: no memory within reach of the decision");
      return;
   };
   let code = island(gate, block);
   // SAFETY: `block` is `len` fresh writable bytes that nothing runs or reads
   // before the decision is pointed at it below, and the flag starts off.
   unsafe {
      (block as *mut u8).add(FLAG).write(0);
      std::ptr::copy_nonoverlapping(code.as_ptr(), (block + CODE) as *mut u8, code.len());
   }
   let Some(rel) = rel32(gate.at + 5, block + CODE) else {
      return;
   };
   let mut patch = [0x90; DECIDE_LEN];
   patch[0] = 0xE9;
   patch[1..5].copy_from_slice(&rel.to_le_bytes());
   // SAFETY: runs before Discord's threads, and with the flag off the island
   // does what the 8 bytes it replaces did.
   if let Err(err) = unsafe { image.write_code(gate.at, &patch) } {
      log::error!("jump gate: {err}");
      return;
   }
   FLAG_AT.store(block + FLAG, Ordering::Release);
   log::info!(
      "jump gate: the decision @ {:#x} runs through {block:#x}",
      gate.at
   );
}

/// Whether the decision, and the island's jumps back, reach a block at
/// `block`.
fn reaches(gate: Gate, block: usize) -> bool {
   let end = block + CODE + island(gate, block).len();
   // The `jno` ends 5 bytes before the `jmp` does.
   rel32(gate.at + 5, block + CODE).is_some()
      && rel32(end - 5, gate.prompt).is_some()
      && rel32(end, gate.allow).is_some()
}

/// The island's code for a block at `block`, `0` when only its length is
/// wanted.
fn island(gate: Gate, block: usize) -> Vec<u8> {
   let code_at = block + CODE;
   // mov rax, reason
   let load = match gate.reason {
      Reason::R15 => [0x4C, 0x89, 0xF8],
      Reason::Rbp => [0x48, 0x89, 0xE8],
   };
   let mut code = Vec::with_capacity(48);
   // cmp byte [rip + flag], 0
   code.extend([0x80, 0x3D]);
   let rel = rel32(code_at + 7, block + FLAG).unwrap_or(0);
   code.extend(rel.to_le_bytes());
   code.push(0x00);
   // je original (past the next 18 bytes)
   code.extend([0x74, 0x12]);
   // mov rax, reason; test rax, rax; jns original (past the movabs)
   code.extend(load);
   code.extend([0x48, 0x85, 0xC0, 0x79, 0x0A]);
   // movabs reason, 1 << 63
   code.extend(match gate.reason {
      Reason::R15 => [0x49, 0xBF],
      Reason::Rbp => [0x48, 0xBD],
   });
   code.extend((1_u64 << 63).to_le_bytes());
   // original: mov rax, reason; neg rax
   code.extend(load);
   code.extend([0x48, 0xF7, 0xD8]);
   // jno prompt
   code.extend([0x0F, 0x81]);
   let at = code_at + code.len() + 4;
   code.extend(rel32(at, gate.prompt).unwrap_or(0).to_le_bytes());
   // jmp allow
   code.push(0xE9);
   let at = code_at + code.len() + 4;
   code.extend(rel32(at, gate.allow).unwrap_or(0).to_le_bytes());
   code
}

/// The displacement from the end of an instruction at `end` to `to`, when it
/// fits.
fn rel32(end: usize, to: usize) -> Option<i32> {
   i32::try_from(i64::try_from(to).ok()? - i64::try_from(end).ok()?).ok()
}

pub fn ready() -> bool {
   FLAG_AT.load(Ordering::Acquire) != 0
}

/// Lets Jump skip the unblock and unignore prompts while `on`.
pub fn enable(on: bool) {
   let at = FLAG_AT.load(Ordering::Acquire);
   if at == 0 {
      return;
   }
   // SAFETY: the flag's byte lives as long as the process, and the island only
   // reads it.
   let flag = unsafe { AtomicU8::from_ptr(at as *mut u8) };
   flag.store(u8::from(on), Ordering::Release);
}

#[cfg(test)]
mod tests {
   use super::*;

   const GATE: Gate = Gate {
      at:     0x1_4000_1000,
      reason: Reason::R15,
      allow:  0x1_4000_1008,
      prompt: 0x1_4000_101F,
   };
   const BLOCK: usize = 0x1_3FF0_0000;

   fn target(code: &[u8], end: usize) -> usize {
      let rel = i32::from_le_bytes(code[end - 4..end].try_into().unwrap());
      (BLOCK + CODE + end)
         .checked_add_signed(rel as isize)
         .unwrap()
   }

   #[test]
   fn the_island_returns_to_both_paths() {
      let code = island(GATE, BLOCK);
      assert_eq!(code.len(), 44);
      // The flag's displacement sits before the compare's immediate byte.
      let rel = i32::from_le_bytes(code[2..6].try_into().unwrap());
      assert_eq!(
         (BLOCK + CODE + 7).checked_add_signed(rel as isize),
         Some(BLOCK + FLAG)
      );
      // Both short jumps skip to the original three instructions.
      assert_eq!(9 + usize::from(code[8]), 27);
      assert_eq!(17 + usize::from(code[16]), 27);
      assert_eq!(code[27..33], [0x4C, 0x89, 0xF8, 0x48, 0xF7, 0xD8]);
      assert_eq!(target(&code, 39), GATE.prompt);
      assert_eq!(target(&code, 44), GATE.allow);
      assert!(reaches(GATE, BLOCK));
   }

   #[test]
   fn the_reason_register_only_changes_its_own_instructions() {
      let gate = Gate {
         reason: Reason::Rbp,
         ..GATE
      };
      let (linux, windows) = (island(gate, BLOCK), island(GATE, BLOCK));
      assert_eq!(linux.len(), windows.len());
      assert_eq!(linux[9..12], [0x48, 0x89, 0xE8]);
      assert_eq!(linux[17..19], [0x48, 0xBD]);
      assert_eq!(linux[27..33], [0x48, 0x89, 0xE8, 0x48, 0xF7, 0xD8]);
      assert_eq!(linux[33..], windows[33..]);
   }
}
