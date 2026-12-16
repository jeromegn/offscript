//! CPL3 execution under `/dev/offscript-ring` (`FLAG_CPL3_RING`).
//!
//! The same ELF runs in Ring 0 of a KVM guest, on bare metal, and at CPL3
//! under the `offscript_ring.ko` Linux module. In the last mode the
//! privileged instructions the kernel uses become `syscall`s into the module
//! (`offscript_unikernel_abi::ring`):
//!
//! - [`hypercall`]: `RING_SYSCALL_HYPERCALL` instead of `out dx, eax`;
//! - [`TlbBatch`] / [`flush_one`]: `RING_SYSCALL_INVLPG` instead of
//!   `invlpg`. The guest still edits its own tables at `PML4_GPA`; the module
//!   mirrors them into its kernel-owned `CR3`, filling missing entries on its
//!   own faults, so only changes to present entries need a sync;
//! - no GDT/TSS/IDT: [`install_fault_handler`] registers
//!   [`offscript_ring_fault_entry`], which the module enters at CPL3 with a
//!   [`RingFaultFrame`] for a `#PF` it cannot resolve from the guest tables,
//!   `#UD` or `#DE`. A demand commit resumes with one
//!   `RING_SYSCALL_FAULT_RETURN` that also installs the new leaf; any other
//!   fault resumes, through the same syscall, in a trampoline that calls
//!   Wasmtime's trap handler, so every vectored fault is matched by exactly
//!   one `FAULT_RETURN`.
//!
//! `FLAG_CPL3_RING` is read from the `ControlPage` on every use (one load
//! from Slot 2), never latched, so a snapshot taken on one backend resumes on
//! the other; [`rearm_after_wake`] re-registers the fault entry (or reloads
//! the IDT) after an `L0` wake.

use core::arch::{asm, global_asm};
use core::fmt::Write as _;
use core::ptr;
use core::sync::atomic::{AtomicBool, Ordering};
use offscript_unikernel_abi::{
    ControlPage, FLAG_CPL3_RING, HC_PANIC, PAGE_SIZE, RING_SYSCALL_FAULT_RETURN,
    RING_SYSCALL_HYPERCALL, RING_SYSCALL_INVLPG, RING_SYSCALL_SET_FAULT_HANDLER, RingFaultFrame,
    SLOT2_GPA, STATUS_PANIC,
};

/// `true` when the host runs this guest at CPL3 under `/dev/offscript-ring`.
#[inline(always)]
pub(crate) fn active() -> bool {
    // SAFETY: the `ControlPage` (Slot 2) is mapped for the life of the guest.
    let flags =
        unsafe { ptr::read_volatile(&raw const (*(SLOT2_GPA as *const ControlPage)).flags) };
    (flags & FLAG_CPL3_RING) != 0
}

/// Ring hypercall: leaves `OFFSCRIPT_RING_RUN` with `EXIT_HYPERCALL`
/// (`hypercall_port = opcode`, `hypercall_arg = arg`). Like the `out`
/// hypercall it omits `nomem`, so it is a compiler memory barrier over the
/// Slot 2 / Slot 3 state the host reads and writes during the exit.
#[inline(always)]
pub(crate) fn hypercall(opcode: u16, arg: u32) {
    // SAFETY: the module saves and restores every register except the
    // `syscall` clobbers (RCX, R11) and RAX.
    unsafe {
        asm!(
            "syscall",
            inlateout("eax") RING_SYSCALL_HYPERCALL => _,
            in("edi") u32::from(opcode),
            in("esi") arg,
            out("rcx") _,
            out("r11") _,
            options(nostack),
        );
    }
}

/// Re-sync the module's mapping of `[start, start + pages * 4 KiB)` from the
/// guest tables and flush it from the TLB. Ordered after the preceding page
/// table stores (no `nomem`).
#[inline]
pub(crate) fn invlpg(start: u64, pages: u64) {
    // SAFETY: as in `hypercall`.
    unsafe {
        asm!(
            "syscall",
            inlateout("eax") RING_SYSCALL_INVLPG => _,
            in("rdi") start,
            in("rsi") pages,
            out("rcx") _,
            out("r11") _,
            options(nostack),
        );
    }
}

/// Flush the leaf mapping `vaddr` of `leaf_bytes` (4 KiB or 2 MiB) right away.
#[inline]
pub(crate) fn flush_one(vaddr: u64, leaf_bytes: u64) {
    if active() {
        flush_one_ring(vaddr, leaf_bytes);
    } else {
        // SAFETY: `invlpg` has no memory effects visible to Rust.
        unsafe { asm!("invlpg [{}]", in(reg) vaddr, options(nostack, preserves_flags)) };
    }
}

#[cold]
#[inline(never)]
#[unsafe(link_section = ".ring_text")]
fn flush_one_ring(vaddr: u64, leaf_bytes: u64) {
    let start = vaddr & !(leaf_bytes - 1);
    invlpg(start, leaf_bytes / PAGE_SIZE);
}

/// Coalesces leaf flushes of one page-table update. In Ring 0 every leaf is
/// flushed with `invlpg` at once, as before; under the ring module the leaves
/// are merged into address ranges and synced with one `RING_SYSCALL_INVLPG`
/// per range when the batch drops (or a gap over [`TlbBatch::MAX_GAP`] would
/// make the module walk too many untouched pages). Callers must not use the
/// changed virtual addresses until the batch is dropped.
pub(crate) struct TlbBatch {
    ring: bool,
    lo: u64,
    hi: u64,
}

impl TlbBatch {
    /// Largest run of untouched bytes merged into one range.
    const MAX_GAP: u64 = 2 << 20;

    #[inline]
    pub(crate) fn new() -> Self {
        Self {
            ring: active(),
            lo: 0,
            hi: 0,
        }
    }

    /// A leaf of `leaf_bytes` (4 KiB or 2 MiB) mapping `vaddr` changed.
    #[inline]
    pub(crate) fn leaf(&mut self, vaddr: u64, leaf_bytes: u64) {
        if !self.ring {
            // SAFETY: as in `flush_one`.
            unsafe { asm!("invlpg [{}]", in(reg) vaddr, options(nostack, preserves_flags)) };
            return;
        }
        self.leaf_ring(vaddr, leaf_bytes);
    }

    #[cold]
    #[inline(never)]
    #[unsafe(link_section = ".ring_text")]
    fn leaf_ring(&mut self, vaddr: u64, leaf_bytes: u64) {
        let start = vaddr & !(leaf_bytes - 1);
        let end = start + leaf_bytes;
        if self.hi == self.lo {
            self.lo = start;
            self.hi = end;
        } else if start <= self.hi.saturating_add(Self::MAX_GAP)
            && end.saturating_add(Self::MAX_GAP) >= self.lo
        {
            self.lo = self.lo.min(start);
            self.hi = self.hi.max(end);
        } else {
            self.flush();
            self.lo = start;
            self.hi = end;
        }
    }

    /// Sync the pending range now (ring only).
    #[inline]
    pub(crate) fn flush(&mut self) {
        if self.hi > self.lo {
            self.flush_ring();
        }
    }

    #[cold]
    #[inline(never)]
    #[unsafe(link_section = ".ring_text")]
    fn flush_ring(&mut self) {
        invlpg(self.lo, (self.hi - self.lo) / PAGE_SIZE);
        self.lo = 0;
        self.hi = 0;
    }
}

impl Drop for TlbBatch {
    #[inline]
    fn drop(&mut self) {
        self.flush();
    }
}

// ---------------------------------------------------------------------------
// CPL3 fault entry
// ---------------------------------------------------------------------------

/// Set once this guest has run on the ring module, so a later `L0` wake on
/// KVM reloads the IDT the ring boot skipped (stored only on change: a
/// same-value store would still dirty the page).
static RAN_ON_RING: AtomicBool = AtomicBool::new(false);

global_asm!(
    ".section .ring_text,\"ax\",@progbits",
    // Entered at CPL3 by the module with RDI = &RingFaultFrame (below the
    // interrupted RSP and its red zone). Every interrupted GPR, RSP, RIP and
    // RFLAGS is in the frame and comes back through FAULT_RETURN, so this
    // stub may clobber GPRs; it preserves XMM0-15 (live in Cranelift code;
    // the soft-float kernel never touches them, nor any YMM upper half).
    ".global offscript_ring_fault_entry",
    ".type offscript_ring_fault_entry,@function",
    ".align 16",
    "offscript_ring_fault_entry:",
    "    mov rbx, rdi",
    "    mov rsp, rdi",
    "    and rsp, -16",
    "    sub rsp, 256",
    "    movaps [rsp +   0], xmm0",
    "    movaps [rsp +  16], xmm1",
    "    movaps [rsp +  32], xmm2",
    "    movaps [rsp +  48], xmm3",
    "    movaps [rsp +  64], xmm4",
    "    movaps [rsp +  80], xmm5",
    "    movaps [rsp +  96], xmm6",
    "    movaps [rsp + 112], xmm7",
    "    movaps [rsp + 128], xmm8",
    "    movaps [rsp + 144], xmm9",
    "    movaps [rsp + 160], xmm10",
    "    movaps [rsp + 176], xmm11",
    "    movaps [rsp + 192], xmm12",
    "    movaps [rsp + 208], xmm13",
    "    movaps [rsp + 224], xmm14",
    "    movaps [rsp + 240], xmm15",
    "    cld",
    "    call {handle}",
    "    movaps xmm0,  [rsp +   0]",
    "    movaps xmm1,  [rsp +  16]",
    "    movaps xmm2,  [rsp +  32]",
    "    movaps xmm3,  [rsp +  48]",
    "    movaps xmm4,  [rsp +  64]",
    "    movaps xmm5,  [rsp +  80]",
    "    movaps xmm6,  [rsp +  96]",
    "    movaps xmm7,  [rsp + 112]",
    "    movaps xmm8,  [rsp + 128]",
    "    movaps xmm9,  [rsp + 144]",
    "    movaps xmm10, [rsp + 160]",
    "    movaps xmm11, [rsp + 176]",
    "    movaps xmm12, [rsp + 192]",
    "    movaps xmm13, [rsp + 208]",
    "    movaps xmm14, [rsp + 224]",
    "    movaps xmm15, [rsp + 240]",
    // FAULT_RETURN(frame, sync_gva = handler result): restores the frame's
    // registers (possibly redirected by the handler) and never returns.
    "    mov rsi, rax",
    "    mov rdi, rbx",
    "    mov eax, {fault_return}",
    "    syscall",
    "    ud2",
    ".size offscript_ring_fault_entry, . - offscript_ring_fault_entry",
    // Resumed into by FAULT_RETURN for a fault that is not a demand commit,
    // on the stack below the consumed frame, with the trap's arguments in
    // RDI..R9: hands the fault to Wasmtime, which never returns for a Wasm
    // trap.
    ".global offscript_ring_trap_trampoline",
    ".type offscript_ring_trap_trampoline,@function",
    ".align 16",
    "offscript_ring_trap_trampoline:",
    "    and rsp, -16",
    "    cld",
    "    call {trap}",
    "    ud2",
    ".size offscript_ring_trap_trampoline, . - offscript_ring_trap_trampoline",
    handle = sym ring_handle_fault,
    trap = sym ring_trap,
    fault_return = const RING_SYSCALL_FAULT_RETURN,
);

unsafe extern "C" {
    fn offscript_ring_fault_entry();
    fn offscript_ring_trap_trampoline();
}

/// Register [`offscript_ring_fault_entry`] with the module (boot and wake).
#[inline(never)]
#[unsafe(link_section = ".ring_text")]
pub(crate) fn install_fault_handler() {
    // SAFETY: as in `hypercall`.
    unsafe {
        asm!(
            "syscall",
            inlateout("eax") RING_SYSCALL_SET_FAULT_HANDLER => _,
            in("rdi") offscript_ring_fault_entry as *const () as u64,
            out("rcx") _,
            out("r11") _,
            options(nostack),
        );
    }
    if !RAN_ON_RING.load(Ordering::Relaxed) {
        RAN_ON_RING.store(true, Ordering::Relaxed);
    }
}

/// After an `L0` wake the backend may differ from the one that took the
/// snapshot: register the fault entry with a fresh ring context, or reload
/// the GDT/TSS/IDT on KVM when the snapshot was taken on the ring (which
/// never loaded them). A KVM-to-KVM wake restores them with the vCPU state.
#[unsafe(link_section = ".ring_text")]
pub(crate) fn rearm_after_wake() {
    if active() {
        install_fault_handler();
    } else if RAN_ON_RING.load(Ordering::Relaxed) {
        crate::idt::init_ring0();
    }
}

/// Handle one vectored fault; returns the address whose leaf the module
/// should install before resuming (0: none).
#[unsafe(link_section = ".ring_text")]
extern "C" fn ring_handle_fault(frame: &mut RingFaultFrame) -> u64 {
    match frame.vector {
        14 => {
            if crate::vm_traps::try_demand_commit(frame.cr2, frame.error_code) {
                return frame.cr2;
            }
            redirect_to_trap(frame, true);
        }
        _ => redirect_to_trap(frame, false),
    }
    0
}

/// Resume in [`offscript_ring_trap_trampoline`] with
/// `ring_trap(rip, rbp, has_addr, cr2, vector, error_code)`.
#[unsafe(link_section = ".ring_text")]
fn redirect_to_trap(frame: &mut RingFaultFrame, has_addr: bool) {
    let frame_addr = frame as *mut RingFaultFrame as u64;
    let regs = &mut frame.regs;
    let (rip, rbp) = (regs.rip, regs.rbp);
    regs.rdi = rip;
    regs.rsi = rbp;
    regs.rdx = u64::from(has_addr);
    regs.rcx = frame.cr2;
    regs.r8 = frame.vector;
    regs.r9 = frame.error_code;
    // Below the interrupted stack and its red zone: the frame is consumed
    // by FAULT_RETURN before the trampoline runs.
    regs.rsp = frame_addr & !15;
    regs.rip = offscript_ring_trap_trampoline as *const () as u64;
}

#[unsafe(link_section = ".ring_text")]
extern "C" fn ring_trap(
    rip: u64,
    rbp: u64,
    has_addr: u64,
    cr2: u64,
    vector: u64,
    error_code: u64,
) -> ! {
    let wasm = matches!(vector, 0 | 6 | 14);
    if wasm {
        crate::idt::count_wasm_trap();
        // Never returns when `rip` is a Wasm trap site.
        crate::vm_traps::dispatch_wasm_trap(
            rip as usize,
            rbp as usize,
            has_addr != 0,
            cr2 as usize,
        );
    }
    let _ = writeln!(
        crate::ConsoleWriter,
        "unhandled CPL3 ring exception vec={vector} err={error_code:#x} rip={rip:#x} rbp={rbp:#x} cr2={cr2:#x}",
    );
    let out = crate::output_page_mut();
    out.status = STATUS_PANIC;
    crate::hypercall(HC_PANIC, out.console_len);
    loop {
        core::hint::spin_loop();
    }
}
