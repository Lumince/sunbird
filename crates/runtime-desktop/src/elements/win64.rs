//! A hook's way in and out on Win64, which gives each argument the next place,
//! whatever its kind: the first four in `rcx`, `rdx`, `r8` and `r9` or in
//! `xmm0` to `xmm3`, the rest on the stack above 32 bytes of home space. A
//! detour that is one Rust function cannot take both kinds in a place, so
//! [`enter`] reads every place into a [`Call`] and [`forward`] puts them back,
//! each with unwind info, since Discord's Rust unwinds through them.
//!
//! [`Call::x`] holds the eight places, the first four from the integer
//! registers, [`Call::d`] the four float registers, and [`Call::more`] the
//! next two places, which 2.0.102043's `paint_svg` takes.

use super::Call;

unsafe extern "C-unwind" {
   /// Entered by a hook's detour with its `fn(&Call) -> usize` in `rax`.
   #[link_name = "sunbird_elements_enter"]
   pub fn enter();
   #[link_name = "sunbird_elements_forward"]
   fn sunbird_elements_forward(target: unsafe extern "C" fn(), call: &Call) -> usize;
}

/// Calls `target` with the places of `call`.
///
/// # Safety
/// `target` takes what `call` holds, in at most eight places.
pub unsafe fn forward(target: unsafe extern "C" fn(), call: &Call) -> usize {
   // SAFETY: forwarded from the caller.
   unsafe { sunbird_elements_forward(target, call) }
}

// `Call` is `#[repr(C)]`: `x` at 0, `d` at 0x40, `more` (places eight and
// nine) at 0x60. A caller's place `n` is at `rsp + 8 + 8 * n` on entry, under
// the return address, so `rsp + 0xA0 + 8 * n` once `enter` has made its room.
// Reading two places a function may not take reads its caller's frame.
std::arch::global_asm!(
   ".text",
   ".globl sunbird_elements_enter",
   ".def sunbird_elements_enter; .scl 2; .type 32; .endef",
   ".p2align 4",
   ".seh_proc sunbird_elements_enter",
   "sunbird_elements_enter:",
   // Home space, then the `Call`, keeping `rsp` 16-byte aligned for the call.
   "sub rsp, 0x98",
   ".seh_stackalloc 0x98",
   ".seh_endprologue",
   "mov [rsp + 0x20], rcx",
   "mov [rsp + 0x28], rdx",
   "mov [rsp + 0x30], r8",
   "mov [rsp + 0x38], r9",
   "mov rcx, [rsp + 0xC0]",
   "mov [rsp + 0x40], rcx",
   "mov rcx, [rsp + 0xC8]",
   "mov [rsp + 0x48], rcx",
   "mov rcx, [rsp + 0xD0]",
   "mov [rsp + 0x50], rcx",
   "mov rcx, [rsp + 0xD8]",
   "mov [rsp + 0x58], rcx",
   "movsd qword ptr [rsp + 0x60], xmm0",
   "movsd qword ptr [rsp + 0x68], xmm1",
   "movsd qword ptr [rsp + 0x70], xmm2",
   "movsd qword ptr [rsp + 0x78], xmm3",
   "mov rcx, [rsp + 0xE0]",
   "mov [rsp + 0x80], rcx",
   "mov rcx, [rsp + 0xE8]",
   "mov [rsp + 0x88], rcx",
   "lea rcx, [rsp + 0x20]",
   "call rax",
   "add rsp, 0x98",
   "ret",
   ".seh_endproc",
   "",
   ".globl sunbird_elements_forward",
   ".def sunbird_elements_forward; .scl 2; .type 32; .endef",
   ".p2align 4",
   ".seh_proc sunbird_elements_forward",
   "sunbird_elements_forward:",
   // Home space and places four to nine, aligned for the call.
   "sub rsp, 0x58",
   ".seh_stackalloc 0x58",
   ".seh_endprologue",
   "mov rax, rcx",
   "mov rcx, [rdx + 0x20]",
   "mov [rsp + 0x20], rcx",
   "mov rcx, [rdx + 0x28]",
   "mov [rsp + 0x28], rcx",
   "mov rcx, [rdx + 0x30]",
   "mov [rsp + 0x30], rcx",
   "mov rcx, [rdx + 0x38]",
   "mov [rsp + 0x38], rcx",
   "mov rcx, [rdx + 0x60]",
   "mov [rsp + 0x40], rcx",
   "mov rcx, [rdx + 0x68]",
   "mov [rsp + 0x48], rcx",
   "movsd xmm0, qword ptr [rdx + 0x40]",
   "movsd xmm1, qword ptr [rdx + 0x48]",
   "movsd xmm2, qword ptr [rdx + 0x50]",
   "movsd xmm3, qword ptr [rdx + 0x58]",
   "mov rcx, [rdx]",
   "mov r8, [rdx + 0x10]",
   "mov r9, [rdx + 0x18]",
   "mov rdx, [rdx + 0x08]",
   "call rax",
   "add rsp, 0x58",
   "ret",
   ".seh_endproc",
);
