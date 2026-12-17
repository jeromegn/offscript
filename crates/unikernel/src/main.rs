#![no_std]
#![no_main]

extern crate alloc;

mod bare_metal;
mod idt;
mod mem;
mod ring;
mod ring0_net;
mod vm_traps;

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::arch::{asm, global_asm};
use core::cell::UnsafeCell;
use core::fmt::Write as _;
use core::panic::PanicInfo;
use core::ptr::{self, NonNull};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use dlmalloc::Dlmalloc;
use offscript_unikernel_abi::*;
use offscript_unikernel_host::http_bridge::{DispatchOutcome, HttpEgress};
use offscript_unikernel_host::{
    JsRequestBridge, PlatformCallbacks, UnikernelHostState,
};
use wasmtime::{
    Caller, Collector, Config, CustomCodeMemory, Engine, Inlining, Instance, Linker, Module,
    Result, Store, bail, ensure, format_err,
};

// ---------------------------------------------------------------------------
// Direct 64-bit Ring-0 Entry Point
// ---------------------------------------------------------------------------

global_asm!(
    ".section .text.boot,\"ax\",@progbits",
    ".global _unikernel_start64",
    "_unikernel_start64:",
    "cld",
    "xor ebp, ebp",
    "and rsp, -16",
    "call {entry}",
    "2:",
    "cli",
    "hlt",
    "jmp 2b",
    entry = sym unikernel_entry,
);

// ---------------------------------------------------------------------------
// Synchronous Hypercall Gate (`OUT dx, eax` -> `kvm_run.io`, 0 extra ioctls)
// ---------------------------------------------------------------------------

/// Synchronous `OUT dx, eax` hypercall. Deliberately omits `nomem` so LLVM
/// treats every host exit as a compiler memory barrier over Slot 2 (`ControlPage`
/// + `SLOT2_INGRESS_GPA`), which the host VMM may update before resuming the vCPU.
/// At CPL3 under `/dev/offscript-ring` (`FLAG_CPL3_RING`, where `out` is
/// privileged) the same exit is a ring `syscall`.
#[inline(always)]
pub(crate) fn hypercall(opcode: u16, arg: u32) {
    // One `ControlPage::flags` load selects the backend on every call, so a
    // snapshot resumes correctly on whichever backend restores it.
    let flags = unsafe { ptr::read_volatile(&raw const control_page().flags) };
    if (flags & (FLAG_CPL3_RING | FLAG_BARE_METAL)) != 0 {
        return hypercall_without_kvm(flags, opcode, arg);
    }
    unsafe {
        asm!(
            "out dx, eax",
            in("dx") opcode,
            in("eax") arg,
            options(nostack, preserves_flags),
        );
    }
}

/// The hypercall when no KVM VMM is attached: a `syscall` into the CPL3 ring
/// module, or (`FLAG_BARE_METAL`) COM1 + shutdown. Out of line so every
/// inlined [`hypercall`] keeps the old size: one flags test and a call.
#[cold]
#[inline(never)]
#[unsafe(link_section = ".ring_text")]
fn hypercall_without_kvm(flags: u32, opcode: u16, arg: u32) {
    if (flags & FLAG_CPL3_RING) != 0 {
        ring::hypercall(opcode, arg);
    } else {
        bare_metal::hypercall(opcode, arg);
    }
}

fn yield_async_hypercall(arg: u32) {
    hypercall(HC_YIELD_ASYNC, arg);
}

fn host_call_hypercall(req: &HostCallRequest) -> (HostCallResponse, &'static [u8]) {
    hypercall(HC_HOST_CALL, (req as *const HostCallRequest) as u32);
    let resp = unsafe { core::ptr::read_volatile(SLOT2_HOST_RESP_GPA as *const HostCallResponse) };
    let hdr_size = core::mem::size_of::<HostCallResponse>();
    let max_payload = (SLOT2_HOST_RESP_LEN as usize).saturating_sub(hdr_size);
    let len = (resp.resp_len as usize).min(max_payload);
    let payload = if len > 0 {
        unsafe {
            core::slice::from_raw_parts(
                (SLOT2_HOST_RESP_GPA as usize + hdr_size) as *const u8,
                len,
            )
        }
    } else {
        &[]
    };
    (resp, payload)
}

#[inline(always)]
fn rdtsc() -> u64 {
    let lo: u32;
    let hi: u32;
    unsafe {
        asm!(
            "rdtsc",
            out("eax") lo,
            out("edx") hi,
            options(nomem, nostack, preserves_flags),
        );
    }
    ((hi as u64) << 32) | (lo as u64)
}

#[inline(always)]
fn control_page() -> &'static ControlPage {
    unsafe { &*(SLOT2_GPA as *const ControlPage) }
}

#[inline(always)]
pub(crate) fn output_page_mut() -> &'static mut OutputPage {
    unsafe { &mut *(OUTPUT_PAGE_GPA as *mut OutputPage) }
}

// ---------------------------------------------------------------------------
// Single-Instruction Per-vCPU TLS (`IA32_GS_BASE` -> `TLS_GPA`)
// ---------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn wasmtime_tls_get(slot: usize) -> *mut u8 {
    let val: usize;
    unsafe {
        match slot {
            0 => asm!("mov {}, gs:[0]", out(reg) val, options(nostack, preserves_flags, readonly)),
            1 => asm!("mov {}, gs:[8]", out(reg) val, options(nostack, preserves_flags, readonly)),
            _ => val = 0,
        }
    }
    val as *mut u8
}

#[unsafe(no_mangle)]
pub extern "C" fn wasmtime_tls_set(slot: usize, ptr: *mut u8) {
    let val = ptr as usize;
    unsafe {
        match slot {
            0 => asm!("mov gs:[0], {}", in(reg) val, options(nostack, preserves_flags)),
            1 => asm!("mov gs:[8], {}", in(reg) val, options(nostack, preserves_flags)),
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// High-Watermark Single-Zeroing Physical Allocator (`Slot 3` + `dlmalloc`)
// ---------------------------------------------------------------------------

static HEAP_BASE: AtomicU64 = AtomicU64::new(0);
static HEAP_NEXT: AtomicU64 = AtomicU64::new(0);
static HEAP_LIMIT: AtomicU64 = AtomicU64::new(0);

fn init_heap(start_gpa: u64, end_gpa: u64) {
    let aligned = (start_gpa + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
    HEAP_BASE.store(aligned, Ordering::Release);
    HEAP_NEXT.store(aligned, Ordering::Release);
    HEAP_LIMIT.store(end_gpa & !(PAGE_SIZE - 1), Ordering::Release);
}

/// Untouched, host-zeroed Slot 3 spans skipped below a 2 MiB boundary by
/// [`alloc_huge_frame_zeroed`]. Small allocations take from them before
/// bumping `HEAP_NEXT`, so aligning 2 MiB frames wastes no Slot 3 and never
/// writes to (dirties) the skipped pages. 64 B in `.bss`, no heap allocation.
const MAX_GAP_SPANS: usize = 4;

struct GapSpans(UnsafeCell<[(u64, u64); MAX_GAP_SPANS]>);
unsafe impl Sync for GapSpans {}

static GAP_SPANS: GapSpans = GapSpans(UnsafeCell::new([(0, 0); MAX_GAP_SPANS]));
/// Try-lock only: a contended (re-entrant) caller skips the gap pool instead
/// of spinning, so an allocation from an exception handler cannot deadlock.
static GAP_LOCK: AtomicBool = AtomicBool::new(false);

#[inline]
fn with_gap_spans<R>(f: impl FnOnce(&mut [(u64, u64); MAX_GAP_SPANS]) -> R) -> Option<R> {
    if GAP_LOCK
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        return None;
    }
    let res = f(unsafe { &mut *GAP_SPANS.0.get() });
    GAP_LOCK.store(false, Ordering::Release);
    Some(res)
}

/// Best-fit `bytes` from the gap pool (lowest address of the smallest span).
fn take_gap(bytes: u64) -> Option<u64> {
    with_gap_spans(|spans| {
        let mut best: Option<usize> = None;
        for (i, &(s, e)) in spans.iter().enumerate() {
            if e - s >= bytes && best.is_none_or(|b| e - s < spans[b].1 - spans[b].0) {
                best = Some(i);
            }
        }
        let i = best?;
        let addr = spans[i].0;
        spans[i].0 += bytes;
        if spans[i].0 == spans[i].1 {
            spans[i] = (0, 0);
        }
        Some(addr)
    })
    .flatten()
}

/// Record `[start, end)` in the gap pool, evicting the smallest span when full.
fn stash_gap(start: u64, end: u64) {
    if start >= end {
        return;
    }
    let _ = with_gap_spans(|spans| {
        let mut smallest = 0usize;
        for i in 0..MAX_GAP_SPANS {
            if spans[i].0 >= spans[i].1 {
                spans[i] = (start, end);
                return;
            }
            if spans[i].1 - spans[i].0 < spans[smallest].1 - spans[smallest].0 {
                smallest = i;
            }
        }
        if end - start > spans[smallest].1 - spans[smallest].0 {
            spans[smallest] = (start, end);
        }
    });
}

/// Free Slot 3 that must remain after a 2 MiB frame is carved, so promoting a
/// fault to a hugepage never starves `dlmalloc` / page tables on small VMs.
const HUGE_FRAME_HEADROOM: u64 = HUGE_PAGE_SIZE;

/// Carve one 2 MiB-aligned, host-zeroed Slot 3 frame for a stage-1 `PTE_PS`
/// mapping. `SLOT3_GPA` and the host's 2 MiB-aligned Slot 3 mappings make the
/// frame 2 MiB-aligned in host virtual memory as well. The skipped pages below
/// the boundary go to the gap pool. `None` when fewer than
/// [`HUGE_FRAME_HEADROOM`] bytes would remain.
pub(crate) fn alloc_huge_frame_zeroed() -> Option<u64> {
    let limit = HEAP_LIMIT.load(Ordering::Acquire);
    let base = HEAP_BASE.load(Ordering::Acquire);
    let mut cur = HEAP_NEXT.load(Ordering::Relaxed);
    loop {
        let aligned = cur.checked_add(HUGE_PAGE_SIZE - 1)? & !(HUGE_PAGE_SIZE - 1);
        let next = aligned.checked_add(HUGE_PAGE_SIZE)?;
        if next.checked_add(HUGE_FRAME_HEADROOM)? > limit {
            return None;
        }
        match HEAP_NEXT.compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Relaxed) {
            Ok(_) => {
                output_page_mut().heap_hwm_bytes = next - base;
                stash_gap(cur, aligned);
                bare_metal::scrub_fresh(aligned, HUGE_PAGE_SIZE);
                return Some(aligned);
            }
            Err(actual) => cur = actual,
        }
    }
}

/// Carve `size` bytes (rounded up to 4 KiB) from pre-mapped, host-zeroed Slot 3 RAM.
pub(crate) fn alloc_pages_zeroed(size: usize) -> Option<*mut u8> {
    let bytes = (size.max(PAGE_SIZE as usize) as u64 + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
    if let Some(addr) = take_gap(bytes) {
        bare_metal::scrub_fresh(addr, bytes);
        return Some(addr as *mut u8);
    }
    let limit = HEAP_LIMIT.load(Ordering::Acquire);
    let base = HEAP_BASE.load(Ordering::Acquire);
    let mut cur = HEAP_NEXT.load(Ordering::Relaxed);
    loop {
        let next = cur.checked_add(bytes)?;
        if next > limit {
            return None;
        }
        match HEAP_NEXT.compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Relaxed) {
            Ok(_) => {
                output_page_mut().heap_hwm_bytes = next - base;
                bare_metal::scrub_fresh(cur, bytes);
                return Some(cur as *mut u8);
            }
            Err(actual) => cur = actual,
        }
    }
}

struct Slot3Backend;

unsafe impl dlmalloc::Allocator for Slot3Backend {
    fn alloc(&self, size: usize) -> (*mut u8, usize, u32) {
        // Grow in 16 KiB minimum chunks to keep dlmalloc segment metadata tight
        // while avoiding 48+ KiB tail over-allocation on sub-512 KiB microVMs.
        let chunk = size.max(16 * 1024).next_multiple_of(PAGE_SIZE as usize);
        match alloc_pages_zeroed(chunk) {
            Some(ptr) => (ptr, chunk, 0),
            None => (ptr::null_mut(), 0, 0),
        }
    }

    fn remap(&self, _ptr: *mut u8, _old: usize, _new: usize, _can_move: bool) -> *mut u8 {
        ptr::null_mut()
    }

    fn free_part(&self, _ptr: *mut u8, _old: usize, _new: usize) -> bool {
        false
    }

    fn free(&self, _ptr: *mut u8, _size: usize) -> bool {
        false
    }

    fn can_release_part(&self, _flags: u32) -> bool {
        false
    }

    fn allocates_zeros(&self) -> bool {
        // Fresh Slot 3 anonymous pages are already zeroed by the Linux host;
        // returning true eliminates redundant guest-side `calloc` zeroing.
        true
    }

    fn page_size(&self) -> usize {
        PAGE_SIZE as usize
    }
}

struct GlobalDlmalloc {
    locked: AtomicBool,
    inner: UnsafeCell<Dlmalloc<Slot3Backend>>,
}

unsafe impl Sync for GlobalDlmalloc {}

#[global_allocator]
static GLOBAL_ALLOC: GlobalDlmalloc = GlobalDlmalloc {
    locked: AtomicBool::new(false),
    inner: UnsafeCell::new(Dlmalloc::new_with_allocator(Slot3Backend)),
};

impl GlobalDlmalloc {
    #[inline]
    unsafe fn with<R>(&self, f: impl FnOnce(&mut Dlmalloc<Slot3Backend>) -> R) -> R {
        while self
            .locked
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            core::hint::spin_loop();
        }
        let res = f(unsafe { &mut *self.inner.get() });
        self.locked.store(false, Ordering::Release);
        res
    }
}

unsafe impl GlobalAlloc for GlobalDlmalloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { self.with(|d| d.malloc(layout.size(), layout.align())) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        unsafe { self.with(|d| d.calloc(layout.size(), layout.align())) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        unsafe { self.with(|d| d.realloc(ptr, layout.size(), layout.align(), new_size)) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { self.with(|d| d.free(ptr, layout.size(), layout.align())) }
    }
}

// ---------------------------------------------------------------------------
// Ring-0 Hardware `W^X` Code Publisher (`CustomCodeMemory`)
// ---------------------------------------------------------------------------

const PTE_P: u64 = 1 << 0;
const PTE_RW: u64 = 1 << 1;
const PTE_PS: u64 = 1 << 7;
const PTE_NX: u64 = 1 << 63;
const ADDR_MASK: u64 = 0x000f_ffff_ffff_f000;

/// Ensure `PD0[pd_idx]` points to a 4 KiB page table, splitting a 2 MiB hugepage
/// on demand if Slot 1 `.cwasm` extends past the 16 MiB pre-allocated PT pool.
unsafe fn ensure_slot1_pt(pd_idx: usize, tlb: &mut ring::TlbBatch) -> Result<*mut u64> {
    let pde_ptr = unsafe { (PD0_GPA as *mut u64).add(pd_idx) };
    let pde = unsafe { core::ptr::read_volatile(pde_ptr) };
    if (pde & PTE_P) == 0 {
        bail!("Slot 1 PDE[{pd_idx}] not present");
    }
    if (pde & PTE_PS) == 0 {
        return Ok((pde & ADDR_MASK) as *mut u64);
    }
    let pt_gpa = vm_traps::alloc_frame_zeroed()
        .ok_or_else(|| format_err!("OOM splitting 2 MiB Slot 1 PDE[{pd_idx}]"))?;
    let base_2m = pde & !((HUGE_PAGE_SIZE - 1) | PTE_NX);
    let flags = pde & (PTE_P | PTE_RW | PTE_NX);
    let pt = pt_gpa as *mut u64;
    for i in 0..512usize {
        unsafe {
            core::ptr::write_volatile(pt.add(i), (base_2m + (i as u64) * PAGE_SIZE) | flags);
        }
    }
    unsafe {
        core::ptr::write_volatile(pde_ptr, pt_gpa | PTE_P);
    }
    // Flush the stale 2 MiB TLB entry before mutating 4 KiB PTEs (on the ring
    // module: re-sync the whole window when the batch drops).
    tlb.leaf(base_2m, HUGE_PAGE_SIZE);
    Ok(pt)
}

pub(crate) fn set_slot1_executable(ptr: *const u8, len: usize, executable: bool) -> Result<()> {
    let start = ptr as u64;
    let end = start
        .checked_add(len as u64)
        .ok_or_else(|| format_err!("code range overflow"))?;
    // Slot 0 (unikernel + shared `runtime.cwasm` + lazy engines) is mapped
    // `KVM_MEM_READONLY` and 2 MiB `RX` (`PTE_P | PTE_PS`, no `PTE_RW`): W^X
    // holds strictly without splitting 2 MiB hugepages.
    if start >= SLOT0_GPA && end <= SLOT0_GPA + SLOT0_MAX_LEN {
        return Ok(());
    }
    // Dynamically compiled `.cwasm` units live in `PML4[2..256]` (`0x102_0000_0000+`),
    // backed by 4 KiB PTEs so `W^X` transitions never split `PD1` 2 MiB heap hugepages.
    if start >= vm_traps::VIRT_ARENA_BASE && end <= vm_traps::VIRT_ARENA_END {
        ensure!(
            (start & (PAGE_SIZE - 1)) == 0,
            "dynamic code range {start:#x}..{end:#x} not 4 KiB-aligned"
        );
        let prot = if executable {
            vm_traps::WASMTIME_PROT_READ | vm_traps::WASMTIME_PROT_EXEC
        } else {
            vm_traps::WASMTIME_PROT_READ
        };
        let rc = unsafe { vm_traps::wasmtime_mprotect(ptr as *mut u8, len, prot) };
        ensure!(
            rc == 0,
            "mprotect(exec={executable}) failed for dynamic code range {start:#x}..{end:#x}"
        );
        return Ok(());
    }
    let slot1_end = SLOT1_GPA + SLOT1_MAX_LEN;
    if start < SLOT1_GPA || end > slot1_end || (start & (PAGE_SIZE - 1)) != 0 {
        bail!("code range {start:#x}..{end:#x} outside Slot 0/1 window");
    }
    // In Ring 0 each PTE is flushed with `invlpg` as it changes; on the ring
    // module the range is re-synced with one syscall after the loop.
    let mut tlb = ring::TlbBatch::new();
    let mut addr = start;
    while addr < end {
        let pd_idx = (addr >> 21) as usize;
        // Whole 2 MiB-aligned windows completely inside `.text` (large whole-program
        // `.cwasm` images in Slot 1) use a 2 MiB `PTE_PS` RX leaf instead of 512 ×
        // 4 KiB PTEs, matching Slot 0's iTLB reach while keeping W^X strictly intact.
        if (addr & (HUGE_PAGE_SIZE - 1)) == 0 && end - addr >= HUGE_PAGE_SIZE {
            let pde_ptr = unsafe { (PD0_GPA as *mut u64).add(pd_idx) };
            let pde = unsafe { core::ptr::read_volatile(pde_ptr) };
            ensure!((pde & PTE_P) != 0, "Slot 1 PDE[{pd_idx}] not present");
            let updated = if executable {
                addr | PTE_P | PTE_PS
            } else {
                addr | PTE_P | PTE_PS | PTE_NX
            };
            unsafe {
                core::ptr::write_volatile(pde_ptr, updated);
            }
            tlb.leaf(addr, HUGE_PAGE_SIZE);
            addr += HUGE_PAGE_SIZE;
            continue;
        }
        let pt_idx = ((addr >> 12) & 0x1ff) as usize;
        unsafe {
            let pt = ensure_slot1_pt(pd_idx, &mut tlb)?;
            let pte = pt.add(pt_idx);
            let cur = core::ptr::read_volatile(pte);
            let updated = if executable {
                (cur | PTE_P) & !(PTE_RW | PTE_NX)
            } else {
                (cur | PTE_P | PTE_NX) & !PTE_RW
            };
            core::ptr::write_volatile(pte, updated);
        }
        tlb.leaf(addr, PAGE_SIZE);
        addr += PAGE_SIZE;
    }
    Ok(())
}

struct Ring0CodeMemory;

impl CustomCodeMemory for Ring0CodeMemory {
    fn required_alignment(&self) -> usize {
        PAGE_SIZE as usize
    }

    fn publish_executable(&self, ptr: *const u8, len: usize) -> Result<()> {
        set_slot1_executable(ptr, len, true)
    }

    fn unpublish_executable(&self, ptr: *const u8, len: usize) -> Result<()> {
        set_slot1_executable(ptr, len, false)
    }
}

// ---------------------------------------------------------------------------
// Batched Console Buffer + Zero-`VMEXIT` Clock & PRNG
// ---------------------------------------------------------------------------

pub(crate) struct ConsoleWriter;

impl ConsoleWriter {
    fn push_bytes(mut bytes: &[u8]) {
        if bare_metal::active() {
            bare_metal::uart_write(bytes);
        }
        let out = output_page_mut();
        let mut cursor = out.console_len as usize;
        while !bytes.is_empty() {
            if cursor >= CONSOLE_BUF_CAP {
                out.console_len = cursor as u32;
                hypercall(HC_CONSOLE_FLUSH, cursor as u32);
                cursor = 0;
            }
            let take = (CONSOLE_BUF_CAP - cursor).min(bytes.len());
            out.console[cursor..cursor + take].copy_from_slice(&bytes[..take]);
            cursor += take;
            bytes = &bytes[take..];
        }
        out.console_len = cursor as u32;
    }
}

#[inline(always)]
fn slot4_enabled(ctrl: &ControlPage) -> bool {
    (read_ctrl(&raw const ctrl.flags) & FLAG_SLOT4_EGRESS) != 0
}

#[inline]
fn ensure_slot4_mapped() {
    const PTE_P: u64 = 1 << 0;
    const PTE_RW: u64 = 1 << 1;
    const PTE_PS: u64 = 1 << 7;
    const PTE_NX: u64 = 1 << 63;
    let pd0 = PD0_GPA as *mut u64;
    let idx = (SLOT4_EGRESS_GPA >> 21) as usize;
    unsafe {
        let pde_ptr = pd0.add(idx);
        if (ptr::read_volatile(pde_ptr) & PTE_P) == 0 {
            ptr::write_volatile(
                pde_ptr,
                SLOT4_EGRESS_GPA | PTE_P | PTE_RW | PTE_PS | PTE_NX,
            );
        }
    }
}

#[inline]
fn slot4_egress_mut(ctrl: &ControlPage) -> Option<&'static mut [u8]> {
    if !slot4_enabled(ctrl) {
        return None;
    }
    ensure_slot4_mapped();
    Some(unsafe {
        core::slice::from_raw_parts_mut(SLOT4_EGRESS_GPA as *mut u8, SLOT4_EGRESS_LEN as usize)
    })
}

impl core::fmt::Write for ConsoleWriter {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        Self::push_bytes(s.as_bytes());
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Wasmtime Engine Configuration & Execution
// ---------------------------------------------------------------------------

fn build_engine(ctrl: &ControlPage) -> Result<Engine> {
    let mut config = Config::new();
    let initial_gc = if ctrl.gc_heap_initial_bytes != 0 {
        ctrl.gc_heap_initial_bytes
    } else {
        512 << 10
    };
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .wasm_exceptions(true)
        .collector(Collector::Generational)
        .gc_heap_initial_size(initial_gc)
        .offscript_host_entries_for_exports_only(true)
        // As the host `runtime_config`: Cranelift inlines the runtime's small
        // property, shape and box helpers into their callers. Only a tunable
        // here (the guest has no compiler), but every `.cwasm` must match.
        .compiler_inlining(
            if (read_ctrl(&raw const ctrl.flags) & FLAG_NO_INLINING) != 0 {
                Inlining::No
            } else {
                Inlining::Yes
            },
        )
        .with_custom_code_memory(Some(Arc::new(Ring0CodeMemory)));

    if cfg!(feature = "vm-traps") {
        config
            .memory_init_cow(false)
            .memory_reservation(4 << 30)
            .memory_guard_size(2 << 30)
            .memory_reservation_for_growth(2 << 20)
            .gc_heap_reservation(4 << 30)
            .gc_heap_guard_size(2 << 30)
            .gc_heap_reservation_for_growth(2 << 20)
            // GC heap at 0x0100_0000_0000 + card table at 0x8000_0000, and
            // primary linear memory 0 at 0x0200_0000_0000
            // (`vm_traps::wasmtime_mmap_new_at`): constant bases and zero-bias
            // card marks in compiled code.
            .unikernel_fixed_gc_heap(
                (read_ctrl(&raw const ctrl.flags) & FLAG_LEGACY_GC_LAYOUT) == 0,
            )
            .unikernel_fixed_linear_memory(
                (read_ctrl(&raw const ctrl.flags) & FLAG_LEGACY_LINEAR_MEMORY) == 0,
            )
            .signals_based_traps(true);
    } else {
        config
            .gc_heap_reservation(64 << 20)
            .gc_heap_guard_size(0)
            .gc_heap_reservation_for_growth(1 << 20)
            .memory_init_cow(false)
            .memory_reservation(0)
            .memory_guard_size(0)
            .memory_reservation_for_growth(64 << 10)
            .signals_based_traps(false);
    }

    unsafe {
        config.x86_float_abi_ok(true);
        config.detect_host_feature(|feature| {
            let id = raw_cpuid::CpuId::new();
            let info = id.get_feature_info()?;
            match feature {
                "sse3" => Some(info.has_sse3()),
                "ssse3" => Some(info.has_ssse3()),
                "sse4.1" => Some(info.has_sse41()),
                "sse4.2" => Some(info.has_sse42()),
                "popcnt" => Some(info.has_popcnt()),
                "cmpxchg16b" => Some(info.has_cmpxchg16b()),
                "avx" => Some(info.has_avx()),
                "fma" => Some(info.has_fma()),
                "avx2" => Some(id.get_extended_feature_info()?.has_avx2()),
                "bmi1" => Some(id.get_extended_feature_info()?.has_bmi1()),
                "bmi2" => Some(id.get_extended_feature_info()?.has_bmi2()),
                "lzcnt" => Some(
                    id.get_extended_processor_and_feature_identifiers()?
                        .has_lzcnt(),
                ),
                _ => None,
            }
        });
    }

    Engine::new(&config)
}

/// The host's GC heap policy (`offscript::configure_gc_heap`, docs/gc-heap.md):
/// grow the heap to three times the last live set (33%) rather than doubling,
/// and grow rather than collect once the live set fills 40% of it (Wasmtime's
/// default is 50%). Only `Store` state: an `L0` snapshot carries it to every
/// restored VM, and an idle heap commits nothing more.
fn configure_gc_heap<T>(store: &mut Store<T>) -> Result<()> {
    const GROWTH_TARGET_PERCENT: u8 = 33;
    const TARGET_UTILIZATION_PERCENT: u8 = 40;
    store.set_gc_heap_growth_target(Some(GROWTH_TARGET_PERCENT))?;
    store.set_gc_heap_target_utilization(TARGET_UTILIZATION_PERCENT)
}

fn link_host(linker: &mut Linker<UnikernelHostState>, modules: &[&Module]) -> Result<()> {
    offscript_unikernel_host::link_for_modules(linker, modules)?;
    let wants_catch_trap = modules
        .iter()
        .any(|m| m.imports().any(|i| i.module() == "unikernel" && i.name() == "catch_trap"));
    if wants_catch_trap {
        // Re-entrant trap recovery test hook: invokes exported `() -> ()` function named
        // by index (`0`="trap_oob", `1`="trap_div0", `2`="trap_unreachable", `3`="trap_stack",
        // `4`="trap_div_overflow") and returns the caught `wasmtime::Trap` code (or -1 if no trap).
        linker.func_wrap(
            "unikernel",
            "catch_trap",
            |mut caller: Caller<'_, UnikernelHostState>, which: i32| -> i32 {
                let name = match which {
                    0 => "trap_oob",
                    1 => "trap_div0",
                    2 => "trap_unreachable",
                    3 => "trap_stack",
                    4 => "trap_div_overflow",
                    _ => return -2,
                };
                let Some(func) = caller
                    .get_export(name)
                    .and_then(wasmtime::Extern::into_func)
                else {
                    return -3;
                };
                let Ok(typed) = func.typed::<(), ()>(&caller) else {
                    return -4;
                };
                match typed.call(&mut caller, ()) {
                    Ok(()) => -1,
                    Err(err) => match err.downcast_ref::<wasmtime::Trap>() {
                        Some(wasmtime::Trap::MemoryOutOfBounds) => 1,
                        Some(wasmtime::Trap::IntegerDivisionByZero) => 2,
                        Some(wasmtime::Trap::UnreachableCodeReached) => 3,
                        Some(wasmtime::Trap::StackOverflow) => 4,
                        Some(wasmtime::Trap::IntegerOverflow) => 5,
                        Some(_) => 99,
                        None => 98,
                    },
                }
            },
        )?;
    }
    Ok(())
}

#[inline(always)]
fn read_ctrl<T: Copy>(ptr: *const T) -> T {
    unsafe { core::ptr::read_volatile(ptr) }
}

fn read_ctrl_export_name<'a>(ctrl: &ControlPage, buf: &'a mut [u8; 64]) -> Result<&'a str> {
    let name_len = (read_ctrl(&raw const ctrl.export_name_len) as usize).min(buf.len());
    for i in 0..name_len {
        buf[i] = read_ctrl(&raw const ctrl.export_name[i]);
    }
    core::str::from_utf8(&buf[..name_len]).map_err(|_| format_err!("invalid UTF-8 export name"))
}

enum RequestDispatcher {
    HttpPacket {
        dispatch: wasmtime::TypedFunc<i32, i32>,
        dispatch_ref: Option<(
            wasmtime::TypedFunc<Option<wasmtime::Rooted<wasmtime::AnyRef>>, i32>,
            wasmtime::ArrayRefPre,
        )>,
        mem: wasmtime::Memory,
        in_global: wasmtime::Global,
        out_global: wasmtime::Global,
        out_len_global: wasmtime::Global,
    },
    JsBridge(JsRequestBridge),
    F64Pair(wasmtime::TypedFunc<(f64, f64), f64>),
}

/// Frame capacity for `Variant::Http` modules (`src/http/guest.rs::FRAME_CAPACITY`).
const HTTP_PACKET_FRAME_CAPACITY: usize = 2 * 1024 * 1024;

impl RequestDispatcher {
    fn build(
        store: &mut Store<UnikernelHostState>,
        instance: &Instance,
        rt_inst: Option<&Instance>,
        export_name: &str,
    ) -> Result<Self> {
        if let (Some(disp), Some(mem), Some(in_g), Some(out_g), Some(len_g)) = (
            instance.get_func(&mut *store, "offscript.http.dispatch"),
            instance.get_memory(&mut *store, "memory"),
            instance.get_global(&mut *store, "fs_http_in"),
            instance.get_global(&mut *store, "fs_http_out"),
            instance.get_global(&mut *store, "fs_http_out_len"),
        ) {
            // Compiled `Variant::Http` modules start with mutable `fs_http_in = 0`,
            // `fs_http_out = 0` and expect the host to grow linear memory by
            // `2 * FRAME_CAPACITY` and initialize both globals (while hand-written
            // WAT tests define immutable non-zero buffer offsets).
            if in_g.get(&mut *store).i32() == Some(0)
                && out_g.get(&mut *store).i32() == Some(0)
                && matches!(in_g.ty(&*store).mutability(), wasmtime::Mutability::Var)
                && matches!(out_g.ty(&*store).mutability(), wasmtime::Mutability::Var)
            {
                let input = mem.data_size(&*store);
                let output = input + HTTP_PACKET_FRAME_CAPACITY;
                mem.grow(&mut *store, (2 * HTTP_PACKET_FRAME_CAPACITY / 65536) as u64)?;
                in_g.set(&mut *store, wasmtime::Val::I32(input as i32))?;
                out_g.set(&mut *store, wasmtime::Val::I32(output as i32))?;
            }
            let dispatch_ref = instance
                .get_func(&mut *store, "offscript.http.dispatch_ref")
                .and_then(|f| {
                    let arr_ty = f
                        .ty(&*store)
                        .param(0)?
                        .as_ref()?
                        .heap_type()
                        .as_concrete_array()?
                        .clone();
                    if !arr_ty.element_type().is_i8() {
                        return None;
                    }
                    let typed = f.typed(&*store).ok()?;
                    let pre = wasmtime::ArrayRefPre::new(&mut *store, arr_ty);
                    Some((typed, pre))
                });
            return Ok(Self::HttpPacket {
                dispatch: disp.typed(&*store)?,
                dispatch_ref,
                mem,
                in_global: in_g,
                out_global: out_g,
                out_len_global: len_g,
            });
        }
        let bridge_target = rt_inst.unwrap_or(instance);
        if let Some(bridge) = JsRequestBridge::try_new(&mut *store, bridge_target)? {
            return Ok(Self::JsBridge(bridge));
        }
        let func = instance.get_typed_func::<(f64, f64), f64>(&mut *store, export_name)?;
        Ok(Self::F64Pair(func))
    }

    fn handle(
        &self,
        store: &mut Store<UnikernelHostState>,
        ctrl: &ControlPage,
        ingress: &[u8],
        resp_buf: &mut Vec<u8>,
    ) -> Result<()> {
        resp_buf.clear();
        match self {
            Self::HttpPacket {
                dispatch,
                dispatch_ref,
                mem,
                in_global,
                out_global,
                out_len_global,
            } => {
                if let Some((disp_ref, pre)) = dispatch_ref {
                    let mut scope = wasmtime::RootScope::new(&mut *store);
                    let arr = wasmtime::ArrayRef::new_from_i8_slice(&mut scope, pre, ingress)?;
                    let _rc = disp_ref.call(&mut scope, Some(arr.to_anyref()))?;
                } else {
                    let in_off = in_global.get(&mut *store).i32().unwrap_or(0) as u32 as usize;
                    if !ingress.is_empty() {
                        mem.write(&mut *store, in_off, ingress)?;
                    }
                    let _rc = dispatch.call(&mut *store, ingress.len() as i32)?;
                }
                let out_off = out_global.get(&mut *store).i32().unwrap_or(0) as u32 as usize;
                let out_len = out_len_global.get(&mut *store).i32().unwrap_or(0).max(0) as usize;
                if out_len > 0 {
                    let data = mem.data(&*store);
                    let end = out_off
                        .checked_add(out_len)
                        .ok_or_else(|| format_err!("fs_http_out overflow"))?;
                    let slice = data
                        .get(out_off..end)
                        .ok_or_else(|| format_err!("fs_http_out out of bounds"))?;
                    resp_buf.extend_from_slice(slice);
                }
                Ok(())
            }
            Self::JsBridge(bridge) => {
                // Buffered (`FLAG_RING0_NET`): classic egress, raw body bytes.
                bridge.dispatch_ingress(
                    store,
                    ingress,
                    resp_buf,
                    &mut offscript_unikernel_host::http_bridge::BufferedEgress,
                )?;
                Ok(())
            }
            Self::F64Pair(func) => {
                let a = read_ctrl(&raw const ctrl.args_f64[0]);
                let b = read_ctrl(&raw const ctrl.args_f64[1]);
                let ans = func.call(&mut *store, (a, b))?;
                output_page_mut().result_bits = ans.to_bits();
                Ok(())
            }
        }
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum TurnEgress {
    /// Bytes live in `resp_buf` (classic text egress).
    ClassicText,
    /// Bytes live in `resp_buf` (`B`-framed binary egress).
    ClassicBinary,
    /// Raw bytes already written straight into `Slot 4[0..len]`.
    Slot4Raw(usize),
    /// `FSB1` binary response frame(s) already written straight into `Slot 4[0..len]`.
    Slot4Binary(usize),
    /// Already streamed via `HC_HTTP_STREAM_CHUNK` or dropped on SPSC.
    None,
}

impl RequestDispatcher {
    /// [`Self::handle`] for the VMM request loop: `\0FSQ` binary turns write
    /// `FSB1` frames straight into Slot 4, `Variant::Http` copies large output
    /// frames straight into Slot 4, byte/live streams go out through
    /// `HC_HTTP_STREAM_CHUNK`, and pending handlers pump the async event loop.
    fn handle_streaming(
        &self,
        store: &mut Store<UnikernelHostState>,
        ctrl: &ControlPage,
        ingress: &[u8],
        resp_buf: &mut Vec<u8>,
        egress: &mut KernelEgress,
    ) -> Result<TurnEgress> {
        resp_buf.clear();
        match self {
            Self::JsBridge(bridge) => Ok(match bridge.dispatch_ingress(store, ingress, resp_buf, egress)? {
                DispatchOutcome::Egress => TurnEgress::ClassicText,
                DispatchOutcome::BinaryEgress => TurnEgress::ClassicBinary,
                DispatchOutcome::Slot4Binary(len) => TurnEgress::Slot4Binary(len),
                DispatchOutcome::Streamed | DispatchOutcome::Dropped => TurnEgress::None,
            }),
            Self::HttpPacket {
                dispatch,
                dispatch_ref,
                mem,
                in_global,
                out_global,
                out_len_global,
            } => {
                if let Some((disp_ref, pre)) = dispatch_ref {
                    let mut scope = wasmtime::RootScope::new(&mut *store);
                    let arr = wasmtime::ArrayRef::new_from_i8_slice(&mut scope, pre, ingress)?;
                    let _rc = disp_ref.call(&mut scope, Some(arr.to_anyref()))?;
                } else {
                    let in_off = in_global.get(&mut *store).i32().unwrap_or(0) as u32 as usize;
                    if !ingress.is_empty() {
                        mem.write(&mut *store, in_off, ingress)?;
                    }
                    let _rc = dispatch.call(&mut *store, ingress.len() as i32)?;
                }
                let out_off = out_global.get(&mut *store).i32().unwrap_or(0) as u32 as usize;
                let out_len = out_len_global.get(&mut *store).i32().unwrap_or(0).max(0) as usize;
                if out_len == 0 {
                    return Ok(TurnEgress::None);
                }
                let data = mem.data(&*store);
                let end = out_off
                    .checked_add(out_len)
                    .ok_or_else(|| format_err!("fs_http_out overflow"))?;
                let slice = data
                    .get(out_off..end)
                    .ok_or_else(|| format_err!("fs_http_out out of bounds"))?;
                if out_len > CONSOLE_BUF_CAP
                    && out_len <= SLOT4_EGRESS_LEN as usize
                    && let Some(s4) = egress.slot4_egress_mut()
                {
                    s4[..out_len].copy_from_slice(slice);
                    return Ok(TurnEgress::Slot4Raw(out_len));
                }
                resp_buf.extend_from_slice(slice);
                Ok(TurnEgress::ClassicText)
            }
            Self::F64Pair(_) => {
                self.handle(store, ctrl, ingress, resp_buf)?;
                Ok(TurnEgress::ClassicText)
            }
        }
    }
}

/// Request-loop egress: `HC_HTTP_STREAM_CHUNK` for byte bodies, and an SPSC
/// handoff before the first exit the `0-VMEXIT` ring cannot carry.
struct KernelEgress {
    seq: u32,
    handed_off: bool,
    /// The SPSC producer posted a new request instead of detaching.
    dropped: bool,
}

impl KernelEgress {
    #[inline]
    fn spsc(&self) -> bool {
        (read_ctrl(&raw const control_page().flags) & FLAG_SPSC_RING) != 0
    }

    /// Deliver an oversized classic text egress (`> CONSOLE_BUF_CAP`) as one
    /// zero-copy `HEAD | BODY | EOF` chunk straight out of `resp_buf`.
    fn large_text(&mut self, egress: &[u8]) {
        let (status_line, rest) = match egress.iter().position(|&b| b == b'\n') {
            Some(nl) => (&egress[..nl], &egress[nl + 1..]),
            None => (egress, &[][..]),
        };
        let status = core::str::from_utf8(status_line)
            .ok()
            .and_then(|s| s.parse::<u32>().ok());
        let Some(status) = status else {
            // Not HTTP egress (raw handler): console flushes keep it intact.
            ConsoleWriter::push_bytes(egress);
            return;
        };
        let mut pos = 0usize;
        while pos < rest.len() {
            let eol = rest[pos..].iter().position(|&b| b == b'\n').map_or(rest.len(), |e| pos + e);
            if eol == pos {
                break;
            }
            pos = eol + 1;
        }
        let headers = &rest[..pos.min(rest.len())];
        let body = rest.get(pos + 1..).unwrap_or(&[]);
        if !self.before_exit() {
            return;
        }
        stream_chunk_hypercall(
            HTTP_STREAM_FLAG_HEAD | HTTP_STREAM_FLAG_BODY | HTTP_STREAM_FLAG_EOF,
            status,
            headers,
            body,
        );
    }
}

impl HttpEgress for KernelEgress {
    fn streaming(&self) -> bool {
        true
    }

    fn inline_binary_limit(&self) -> usize {
        // The SPSC ring's host side reads the console as UTF-8 text.
        if self.spsc() {
            0
        } else if slot4_enabled(control_page()) {
            offscript_unikernel_host::http_bridge::HTTP_STREAM_STAGE_MAX
        } else {
            CONSOLE_BUF_CAP
        }
    }

    fn utf8_bytes_as_text(&self) -> bool {
        self.spsc()
    }

    /// While `FLAG_SPSC_RING` is set the host only handles console flushes,
    /// host calls and parks. Hand the in-flight request to the classic
    /// protocol: publish a `\0H` marker reply, then park until the host has
    /// detached the ring (cleared `FLAG_SPSC_RING`) and resumes this turn.
    /// A producer that posts its next request instead never resumes the
    /// turn: drop it (`false`) and serve the new request.
    fn before_exit(&mut self) -> bool {
        if self.dropped {
            return false;
        }
        if self.handed_off || !self.spsc() {
            return true;
        }
        self.handed_off = true;
        let out = output_page_mut();
        out.console[0] = 0;
        out.console[1] = b'H';
        out.console_len = 2;
        out.spsc.resp_len = 2;
        spsc_publish(self.seq);
        let detached = loop {
            hypercall(HC_HTTP_RESPONSE, 2);
            let flags = read_ctrl(&raw const control_page().flags);
            if (flags & (FLAG_SPSC_RING | FLAG_SHUTDOWN)) != FLAG_SPSC_RING {
                break true;
            }
            if spsc_request_seq(control_page()) != self.seq {
                break false;
            }
        };
        output_page_mut().console_len = 0;
        self.dropped = !detached;
        detached
    }

    fn dropped(&self) -> bool {
        self.dropped
    }

    fn chunk(&mut self, flags: u32, status: u32, headers: &[u8], body: &[u8]) -> Result<()> {
        stream_chunk_hypercall(flags, status, headers, body);
        Ok(())
    }

    fn slot4_egress_mut(&mut self) -> Option<&mut [u8]> {
        slot4_egress_mut(control_page())
    }
}

/// `HC_HTTP_STREAM_CHUNK` with a stack [`HttpStreamChunkDesc`]; `headers` and
/// `body` must be identity-mapped Slot 3 memory (Rust heap/stack).
fn stream_chunk_hypercall(flags: u32, status: u32, headers: &[u8], body: &[u8]) {
    let desc = HttpStreamChunkDesc {
        magic: HTTP_STREAM_MAGIC,
        flags,
        status,
        headers_len: headers.len() as u32,
        headers_gpa: headers.as_ptr() as u64,
        body_gpa: body.as_ptr() as u64,
        body_len: body.len() as u32,
        _pad: 0,
    };
    hypercall(HC_HTTP_STREAM_CHUNK, (&raw const desc) as u32);
    // Keep `desc` and the slices alive (and written) across the exit.
    core::hint::black_box(&desc);
}

#[inline]
fn publish_gc_telemetry(store: &Store<UnikernelHostState>) {
    let (nursery_used, nursery_cap, old_used, cap, minors, fulls) = store.gc_heap_quick_stats();
    let spsc = &mut output_page_mut().spsc;
    spsc.gc_nursery_used = nursery_used;
    spsc.gc_nursery_capacity = nursery_cap;
    spsc.gc_old_used = old_used;
    spsc.gc_capacity = cap;
    spsc.gc_minor_collections = minors.min(u32::MAX as u64) as u32;
    spsc.gc_full_collections = fulls.min(u32::MAX as u64) as u32;
}

/// Pre-commit guest page tables for the GC heap (and fixed card table) with
/// read-only touches so 2 MiB `PTE_PS` PDEs are frozen in `L1` without
/// dirtying the zero backing pages.
fn precommit_gc_heap_ptes(store: &Store<UnikernelHostState>, ctrl: &ControlPage) {
    let base = store.gc_heap_base_address() as u64;
    let cap = store.gc_heap_capacity() as u64;
    if base == 0 || cap == 0 {
        return;
    }
    let flags = read_ctrl(&raw const ctrl.flags);
    let step = if (flags & FLAG_DISABLE_STAGE1_2M) == 0 {
        HUGE_PAGE_SIZE
    } else {
        PAGE_SIZE
    };
    let mut off = 0u64;
    while off < cap {
        unsafe {
            let _ = ptr::read_volatile((base + off) as *const u8);
        }
        off += step;
    }
    if (flags & FLAG_LEGACY_GC_LAYOUT) == 0 {
        let card_base = base >> 9;
        let card_bytes = ((cap >> 9) + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
        let mut c_off = 0u64;
        while c_off < card_bytes {
            unsafe {
                let _ = ptr::read_volatile((card_base + c_off) as *const u8);
            }
            c_off += PAGE_SIZE;
        }
    }
}

/// Apply host-configured GC heap target, nursery override, and optional pre-L1
/// compaction / page-table pre-commit.
fn apply_gc_runtime_config(
    store: &mut Store<UnikernelHostState>,
    ctrl: &ControlPage,
    at_l1_checkpoint: bool,
) -> Result<()> {
    let target = read_ctrl(&raw const ctrl.gc_heap_target_bytes);
    let nursery = read_ctrl(&raw const ctrl.gc_nursery_bytes);
    let gc_opts = read_ctrl(&raw const ctrl.gc_opt_flags);

    if at_l1_checkpoint
        && ((gc_opts & GC_OPT_COMPACT_BEFORE_L1) != 0 || target != 0 || nursery != 0)
    {
        store.gc(None)?;
    }
    if nursery != 0 {
        store.set_gc_nursery_size(Some(nursery));
    }
    if target != 0 {
        let max_safe = read_ctrl(&raw const ctrl.slot3_len).saturating_sub(16 << 20);
        let effective_target = target.min(max_safe);
        let cur = store.gc_heap_capacity() as u64;
        if effective_target > cur {
            let _ = store.gc_heap_grow(effective_target - cur);
        }
    }
    if at_l1_checkpoint && (gc_opts & GC_OPT_PRECOMMIT_L1_NURSERY) != 0 {
        precommit_gc_heap_ptes(store, ctrl);
    }
    Ok(())
}

fn serve_request_loop(
    store: &mut Store<UnikernelHostState>,
    ctrl: &ControlPage,
    instance: &Instance,
    rt_inst: Option<&Instance>,
    export_name: &str,
) -> Result<()> {
    if (read_ctrl(&raw const ctrl.flags) & FLAG_RING0_NET) != 0 {
        return ring0_net::serve(store, ctrl, instance, rt_inst, export_name);
    }
    let dispatcher = RequestDispatcher::build(store, instance, rt_inst, export_name)?;
    let mut resp_buf: Vec<u8> = Vec::with_capacity(256);
    let max_ingress = SLOT2_INGRESS_MAX_LEN as usize;
    let mut spin_budget = 0u64;

    // Initial Post-$init L1 checkpoint: host captures L1 snapshot here before request #1.
    offscript_unikernel_host::dynamic::prepare_tier2_before_l1(store, instance, rt_inst);
    apply_gc_runtime_config(store, ctrl, true)?;
    offscript_unikernel_host::wasi::nvme_writeback(store.data_mut());
    output_page_mut().trap_count = idt::wasm_trap_count() as u32;
    output_page_mut().demand_commits = vm_traps::demand_commit_count() as u32;
    publish_gc_telemetry(store);
    hypercall(HC_READY_FOR_REQUEST, 0);
    ring::rearm_after_wake();

    loop {
        let flags = read_ctrl(&raw const ctrl.flags);
        if (flags & FLAG_SHUTDOWN) != 0 {
            break;
        }
        let seq = spsc_request_seq(ctrl);
        if store.data_mut().sync_resume_generation() {
            if ring::active() {
                let pages = read_ctrl(&raw const ctrl.ring_inval_pages) as u64;
                if pages != 0 {
                    let gva = read_ctrl(&raw const ctrl.ring_inval_gva);
                    ring::invlpg(gva, pages);
                }
            }
            apply_gc_runtime_config(store, ctrl, false)?;
        }

        let t0 = rdtsc();
        output_page_mut().console_len = 0;
        let ingress_len = (read_ctrl(&raw const ctrl.ingress_len) as usize).min(max_ingress);
        let ingress =
            unsafe { core::slice::from_raw_parts(SLOT2_INGRESS_GPA as *const u8, ingress_len) };

        let mut egress = KernelEgress {
            seq,
            handed_off: false,
            dropped: false,
        };
        let turn_egress = dispatcher.handle_streaming(store, ctrl, ingress, &mut resp_buf, &mut egress)?;
        offscript_unikernel_host::fetch::pump_pending_fetches(
            store,
            rt_inst.unwrap_or(instance),
        )?;

        let resp_word: u32 = match turn_egress {
            TurnEgress::Slot4Binary(len) => {
                HTTP_RESP_FLAG_SLOT4 | HTTP_RESP_FLAG_BINARY_FRAME | (len as u32)
            }
            TurnEgress::Slot4Raw(len) => HTTP_RESP_FLAG_SLOT4 | (len as u32),
            TurnEgress::ClassicBinary => {
                if resp_buf.len() <= CONSOLE_BUF_CAP {
                    ConsoleWriter::push_bytes(&resp_buf);
                    output_page_mut().console_len
                } else if resp_buf.len() <= SLOT4_EGRESS_LEN as usize
                    && let Some(s4) = slot4_egress_mut(ctrl)
                {
                    s4[..resp_buf.len()].copy_from_slice(&resp_buf);
                    HTTP_RESP_FLAG_SLOT4 | (resp_buf.len() as u32)
                } else {
                    ConsoleWriter::push_bytes(&resp_buf);
                    output_page_mut().console_len
                }
            }
            TurnEgress::ClassicText => {
                if resp_buf.is_empty() {
                    output_page_mut().console_len
                } else if resp_buf.len() <= CONSOLE_BUF_CAP {
                    ConsoleWriter::push_bytes(&resp_buf);
                    output_page_mut().console_len
                } else if resp_buf.len() <= SLOT4_EGRESS_LEN as usize
                    && let Some(s4) = slot4_egress_mut(ctrl)
                {
                    s4[..resp_buf.len()].copy_from_slice(&resp_buf);
                    HTTP_RESP_FLAG_SLOT4 | (resp_buf.len() as u32)
                } else if egress.spsc() {
                    ConsoleWriter::push_bytes(&resp_buf);
                    output_page_mut().console_len
                } else {
                    egress.large_text(&resp_buf);
                    output_page_mut().console_len
                }
            }
            TurnEgress::None => output_page_mut().console_len,
        };
        // Bound retained scratch buffer capacity after any spike payload.
        if resp_buf.capacity() > 16 * 1024 {
            resp_buf.clear();
            resp_buf.shrink_to(1024);
        }
        // Optional proactive turn-boundary minor GC when the Wasm stack is empty:
        // reclaims per-request nursery garbage with ~0 promotion before the next
        // batch turn can overflow mid-request, while keeping the working nursery
        // bounded inside L3 alongside the shared runtime.
        if (read_ctrl(&raw const ctrl.gc_opt_flags) & GC_OPT_TURN_BOUNDARY_MINOR) != 0 {
            let (nursery_used, nursery_cap, old_used, cap, _, _) = store.gc_heap_quick_stats();
            let old_headroom = cap.saturating_sub(nursery_cap).saturating_sub(old_used);
            let max_used = if nursery_cap >= (7 << 20) {
                nursery_cap
                    .saturating_sub((4 << 20) + (512 << 10))
                    .min(4 << 20)
            } else {
                nursery_cap / 3
            };
            if nursery_cap > 0 && nursery_used >= max_used && nursery_used <= old_headroom {
                let _ = store.gc_minor();
            }
        }
        // The turn's file writes reach the disk before the host sees its end.
        offscript_unikernel_host::wasi::nvme_writeback(store.data_mut());
        offscript_unikernel_host::dynamic::poll_live_tier2(store, ctrl, instance, rt_inst);
        let t1 = rdtsc();
        let out = output_page_mut();
        out.call_cycles = t1.saturating_sub(t0);
        out.trap_count = idt::wasm_trap_count() as u32;
        out.demand_commits = vm_traps::demand_commit_count() as u32;
        publish_gc_telemetry(store);
        // Publish the completed response into the SPSC mailbox (Release after bytes).
        out.spsc.resp_len = resp_word;
        spsc_publish(seq);
        if (read_ctrl(&raw const ctrl.flags) & FLAG_SPSC_RING) != 0 {
            spsc_wait_next(ctrl, seq, &mut spin_budget, resp_word);
        } else {
            // Single VMEXIT delivers this response and blocks for the next request turn.
            hypercall(HC_HTTP_RESPONSE, resp_word);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Ring-0 Network Stack (`FLAG_RING0_NET`, Track BM-3)
// ---------------------------------------------------------------------------

/// In-guest `virtio-net` + `smoltcp` + `rustls` networking: outbound
/// `fetch()` and inbound HTTP/1.1 `serve()` without host networking exits.
/// All state is a single lazily allocated `Box` behind a `.bss` pointer, so
/// VMs without `FLAG_RING0_NET` never touch the device or allocate.
// ---------------------------------------------------------------------------
// Adaptive `0-VMEXIT` SPSC Request Ring (`FLAG_SPSC_RING`)
// ---------------------------------------------------------------------------

#[inline(always)]
fn spsc_request_seq(ctrl: &ControlPage) -> u32 {
    // Acquire: observing a new `request_id` implies its ingress bytes are visible.
    unsafe { &*(&raw const ctrl.request_id as *const core::sync::atomic::AtomicU32) }
        .load(Ordering::Acquire)
}

#[inline(always)]
fn spsc_publish(seq: u32) {
    let mailbox = &raw mut output_page_mut().spsc;
    unsafe { &*(&raw mut (*mailbox).resp_seq as *const core::sync::atomic::AtomicU32) }
        .store(seq, Ordering::Release);
}

/// Spin (`pause`) for the next request while the host producer is active.
/// The window adapts between `max/4` and `max`: it doubles after a hit and
/// halves after each park, bounding wasted spinning under sparse traffic.
#[inline(never)]
fn spsc_wait_next(ctrl: &ControlPage, done: u32, budget: &mut u64, resp_word: u32) {
    let khz = match read_ctrl(&raw const ctrl.tsc_khz) {
        0 => 2_000_000,
        k => k,
    };
    let max_us = read_ctrl(&raw const ctrl.spsc_spin_us).clamp(1, SPSC_MAX_SPIN_US) as u64;
    let max = max_us * khz / 1000;
    if *budget == 0 || *budget > max {
        *budget = max;
    }
    let mut start = rdtsc();
    loop {
        if spsc_request_seq(ctrl) != done {
            *budget = (*budget * 2).min(max);
            output_page_mut().spsc.spin_hits += 1;
            return;
        }
        let flags = read_ctrl(&raw const ctrl.flags);
        if (flags & FLAG_SHUTDOWN) != 0 {
            return;
        }
        if (flags & FLAG_SPSC_RING) == 0 || rdtsc().wrapping_sub(start) >= *budget {
            *budget = (*budget / 2).max(max / 4);
            let out = output_page_mut();
            out.spsc.parks += 1;
            // Park: one VMEXIT; the host resumes us for a new request, shutdown, or detach.
            hypercall(HC_HTTP_RESPONSE, resp_word);
            if (read_ctrl(&raw const ctrl.flags) & (FLAG_SPSC_RING | FLAG_SHUTDOWN)) != FLAG_SPSC_RING
                || spsc_request_seq(ctrl) != done
            {
                return;
            }
            start = rdtsc();
        }
        core::hint::spin_loop();
    }
}

/// At or above the runtime's `RUNTIME_NAME_LIMIT` (32 768, src/dynamic.rs):
/// `fs_runtime_name` then registers nothing and callers keep their fallback
/// (uncompacted) property keys.
const RUNTIME_NAMES_FULL: i32 = 1 << 30;

/// Run the `L0` runtime's `fs_runtime_start` before any unit exists, leaving
/// its linear memory past the runtime's data as `units::instantiate` would
/// find it on the host.
///
/// On the host a linked unit's `fs_unit_run` lays out its data first
/// (`memory.init` at the runtime's data end, then its own name table) and
/// only then starts the runtime. At `L0` the runtime starts first. A
/// canonical name it registered there (`fs_runtime_name`, an optimization of
/// property admission) puts a name table, index and text in arena pages that
/// the tenant unit's data later overwrites. The arena cursor, index size and
/// table capacity it leaves behind then point into that data: dynamic units
/// compiled during `$init` (a linked ES module graph's modules and `node:`
/// built-ins) are placed over the unit ("dynamic unit names out of order"),
/// and later names are appended in place over its static table. So keep
/// registration off while `L0` boots, then restore it for the tenant.
fn start_runtime_without_unit(
    store: &mut Store<UnikernelHostState>,
    rt_inst: &Instance,
    start: wasmtime::TypedFunc<(), ()>,
) -> Result<()> {
    let count = rt_inst.get_global(&mut *store, "global/fs_runtime_name_count");
    let saved = match count {
        Some(global) => {
            let saved = global.get(&mut *store);
            global.set(&mut *store, wasmtime::Val::I32(RUNTIME_NAMES_FULL))?;
            Some((global, saved))
        }
        None => None,
    };
    start.call(&mut *store, ())?;
    if let Some((global, saved)) = saved {
        global.set(&mut *store, saved)?;
    }
    // Nothing else may claim memory a unit will own: fail the `L0` boot
    // rather than corrupt every tenant.
    let arena = rt_inst
        .get_global(&mut *store, "global/fs_arena_start")
        .and_then(|g| g.get(&mut *store).i32());
    let names = rt_inst
        .get_global(&mut *store, "global/fs_unit_names")
        .and_then(|g| g.get(&mut *store).i32());
    ensure!(
        arena.unwrap_or(0) == 0 && names.unwrap_or(0) == 0,
        "L0 runtime start allocated unit memory"
    );
    Ok(())
}

fn run_guest(ctrl: &ControlPage) -> Result<()> {
    let initial_flags = read_ctrl(&raw const ctrl.flags);
    let t0 = rdtsc();
    let engine = build_engine(ctrl)?;

    let host_state = UnikernelHostState::from_control(
        ctrl,
        PlatformCallbacks {
            write_console: ConsoleWriter::push_bytes,
            read_tsc: rdtsc,
            yield_async: yield_async_hypercall,
            host_call: host_call_hypercall,
            alloc_code_buf: vm_traps::alloc_code_buf,
            free_code_buf: vm_traps::free_code_buf,
            map_mmio_uc: vm_traps::map_mmio_uc,
            ensure_dma_phys: vm_traps::ensure_dma_phys,
            sleep_until_tsc: bare_metal::sleep_until_tsc,
        },
    );
    let mut store = Store::new(&engine, host_state);
    // `FLAG_RING0_NET`: a `fn` pointer only (no allocation, no device access);
    // the NIC is brought up on first use, and only while the flag is set.
    offscript_unikernel_host::fetch::set_ring0_fetch(Some(ring0_net::fetch));
    offscript_unikernel_host::net_sockets::set_ring0_sockets(Some(&ring0_net::SOCKET_OPS));
    if (initial_flags & FLAG_STOCK_GC_POLICY) == 0 {
        configure_gc_heap(&mut store)?;
    }

    let mut latched_name_buf = [0u8; 64];
    let mut latched_call_kind = read_ctrl(&raw const ctrl.call_kind);
    let mut latched_export_len = read_ctrl_export_name(ctrl, &mut latched_name_buf)?.len();
    let mut latched_repeats = read_ctrl(&raw const ctrl.repeat_calls).max(1);
    let mut latched_args_f64 = [
        read_ctrl(&raw const ctrl.args_f64[0]),
        read_ctrl(&raw const ctrl.args_f64[1]),
    ];

    let (rt_inst, instance) = if (initial_flags & FLAG_CHECKPOINT_L0) != 0 {
        // Layer 0 (L0): pre-initialize the generic shared ES2025+ runtime from Slot 0
        // WITHOUT any tenant `unit.cwasm` in Slot 1 yet.
        let rt_gpa = read_ctrl(&raw const ctrl.runtime_cwasm_gpa);
        let rt_len = read_ctrl(&raw const ctrl.runtime_cwasm_len);
        ensure!(rt_gpa != 0 && rt_len != 0, "L0 boot requires Slot 0 runtime.cwasm");
        let rt_slice = unsafe { core::slice::from_raw_parts(rt_gpa as *const u8, rt_len as usize) };
        let rt_mod = unsafe { Module::deserialize_raw(&engine, NonNull::from(rt_slice))? };
        let t1 = rdtsc();
        output_page_mut().deserialize_cycles = t1.saturating_sub(t0);

        let mut linker = Linker::new(&engine);
        link_host(&mut linker, &[&rt_mod])?;
        let rt_inst = linker.instantiate(&mut store, &rt_mod)?;
        // Install Web Crypto, SharedArrayBuffer, & Dynamic Compiler callbacks before `fs_runtime_start`
        // so `crypto`, `SharedArrayBuffer`, `eval`, `Function`, `import()`, and tier-up JIT are active in L0.
        offscript_unikernel_host::crypto_compression::enable_web_crypto(&mut store, &rt_inst)?;
        offscript_unikernel_host::offscript_shims::enable_shared_memory(&mut store, &rt_inst)?;
        offscript_unikernel_host::dynamic::enable_dynamic(&mut store, &rt_inst)?;
        // Run `$install_globals` + runtime JS preludes + `$fs_register_js_intrinsics`
        // ONCE inside L0 so every tenant waking from L0 skips realm bootstrap completely!
        let start = rt_inst
            .get_typed_func::<(), ()>(&mut store, "func/fs_runtime_start")
            .map_err(|e| format_err!("L0 runtime missing func/fs_runtime_start: {e:?}"))?;
        start_runtime_without_unit(&mut store, &rt_inst, start)?;
        let t2 = rdtsc();
        let out = output_page_mut();
        out.instantiate_cycles = t2.saturating_sub(t1);
        out.demand_commits = vm_traps::demand_commit_count() as u32;
        out.trap_count = idt::wasm_trap_count() as u32;

        // L0 snapshot capture point! Host saves vCPU state + Slot 3 pages here,
        // and future tenant VMs wake up right after this `out dx, eax` with their
        // `unit.cwasm` mapped into Slot 1 and fresh ControlPage fields in Slot 2.
        hypercall(HC_SNAPSHOT_L0_READY, 0);
        // The waking backend may differ from the one that took the snapshot
        // (KVM <-> `/dev/offscript-ring`): fault delivery first.
        ring::rearm_after_wake();

        let wake_flags = read_ctrl(&raw const ctrl.flags);
        if (wake_flags & FLAG_SHUTDOWN) != 0 {
            return Ok(());
        }
        vm_traps::set_stage1_2m_enabled((wake_flags & FLAG_DISABLE_STAGE1_2M) == 0);
        store.data_mut().sync_resume_generation();
        // Immediately latch execution target onto the Slot 3 guest stack on the very
        // first instructions after `HC_SNAPSHOT_L0_READY` so preemptive `L2` suspend
        // during `deserialize_raw` or `Instance::new` preserves `call_kind` & `export_name`!
        latched_call_kind = read_ctrl(&raw const ctrl.call_kind);
        latched_export_len = read_ctrl_export_name(ctrl, &mut latched_name_buf)?.len();
        latched_repeats = read_ctrl(&raw const ctrl.repeat_calls).max(1);
        latched_args_f64 = [
            read_ctrl(&raw const ctrl.args_f64[0]),
            read_ctrl(&raw const ctrl.args_f64[1]),
        ];

        // Tenant wakeup from L0: deserialize ONLY the tiny tenant `unit.cwasm` in Slot 1
        // and link it against the already-initialized `rt_inst`.
        let tw0 = rdtsc();
        let cwasm_gpa = read_ctrl(&raw const ctrl.cwasm_gpa);
        let cwasm_len = read_ctrl(&raw const ctrl.cwasm_len);
        ensure!(cwasm_gpa != 0 && cwasm_len != 0, "L0 wakeup missing tenant unit.cwasm in Slot 1");
        let cwasm =
            unsafe { core::slice::from_raw_parts(cwasm_gpa as *const u8, cwasm_len as usize) };
        let module = unsafe { Module::deserialize_raw(&engine, NonNull::from(cwasm))? };
        let tw1 = rdtsc();
        output_page_mut().deserialize_cycles = tw1.saturating_sub(tw0);

        let mut imports = Vec::new();
        for import in module.imports() {
            let ext = rt_inst
                .get_export(&mut store, import.name())
                .ok_or_else(|| format_err!("runtime lacks {}", import.name()))?;
            imports.push(ext);
        }
        let unit_inst = Instance::new(&mut store, &module, &imports)?;
        let tw2 = rdtsc();
        output_page_mut().instantiate_cycles = tw2.saturating_sub(tw1);
        (Some(rt_inst), unit_inst)
    } else {
        let cwasm_gpa = read_ctrl(&raw const ctrl.cwasm_gpa);
        let cwasm_len = read_ctrl(&raw const ctrl.cwasm_len);
        let cwasm =
            unsafe { core::slice::from_raw_parts(cwasm_gpa as *const u8, cwasm_len as usize) };
        let module = unsafe { Module::deserialize_raw(&engine, NonNull::from(cwasm))? };
        let rt_gpa = read_ctrl(&raw const ctrl.runtime_cwasm_gpa);
        let rt_len = read_ctrl(&raw const ctrl.runtime_cwasm_len);
        let runtime_module = if rt_gpa != 0 && rt_len != 0 {
            let rt_slice =
                unsafe { core::slice::from_raw_parts(rt_gpa as *const u8, rt_len as usize) };
            Some(unsafe { Module::deserialize_raw(&engine, NonNull::from(rt_slice))? })
        } else {
            None
        };
        let t1 = rdtsc();
        output_page_mut().deserialize_cycles = t1.saturating_sub(t0);

        let mut linker = Linker::new(&engine);
        if let Some(rt_mod) = &runtime_module {
            link_host(&mut linker, &[rt_mod, &module])?;
        } else {
            link_host(&mut linker, &[&module])?;
        }

        let pair = if let Some(rt_mod) = &runtime_module {
            let rt_inst = linker.instantiate(&mut store, rt_mod)?;
            offscript_unikernel_host::crypto_compression::enable_web_crypto(&mut store, &rt_inst)?;
            offscript_unikernel_host::offscript_shims::enable_shared_memory(&mut store, &rt_inst)?;
            offscript_unikernel_host::dynamic::enable_dynamic(&mut store, &rt_inst)?;
            let mut imports = Vec::new();
            for import in module.imports() {
                let ext = rt_inst
                    .get_export(&mut store, import.name())
                    .ok_or_else(|| format_err!("runtime lacks {}", import.name()))?;
                imports.push(ext);
            }
            let unit_inst = Instance::new(&mut store, &module, &imports)?;
            (Some(rt_inst), unit_inst)
        } else {
            let inst = linker.instantiate(&mut store, &module)?;
            offscript_unikernel_host::crypto_compression::enable_web_crypto(&mut store, &inst)?;
            offscript_unikernel_host::offscript_shims::enable_shared_memory(&mut store, &inst)?;
            offscript_unikernel_host::dynamic::enable_dynamic(&mut store, &inst)?;
            (None, inst)
        };
        let t2 = rdtsc();
        output_page_mut().instantiate_cycles = t2.saturating_sub(t1);
        pair
    };
    offscript_unikernel_host::dynamic::register_tier2_unit(&mut store, instance);

    let flags = read_ctrl(&raw const ctrl.flags);
    let call_kind = latched_call_kind;

    // Non-Offscript modules checkpoint L1 right after instantiation (before `export_name`).
    if call_kind != CALL_OFFSCRIPT_RUN
        && (flags & FLAG_CHECKPOINT_L1) != 0
        && (flags & FLAG_REQUEST_LOOP) == 0
    {
        hypercall(HC_READY_FOR_REQUEST, 0);
        // Re-latch export target after waking from non-Offscript L1 checkpoint.
        latched_export_len = read_ctrl_export_name(ctrl, &mut latched_name_buf)?.len();
        latched_repeats = read_ctrl(&raw const ctrl.repeat_calls).max(1);
        latched_args_f64 = [
            read_ctrl(&raw const ctrl.args_f64[0]),
            read_ctrl(&raw const ctrl.args_f64[1]),
        ];
    }

    let export_name =
        core::str::from_utf8(&latched_name_buf[..latched_export_len]).unwrap_or("");
    let repeats = latched_repeats;

    if call_kind != CALL_OFFSCRIPT_RUN && (flags & FLAG_REQUEST_LOOP) != 0 {
        return serve_request_loop(&mut store, ctrl, &instance, rt_inst.as_ref(), export_name);
    }

    let t3 = rdtsc();
    let call_res: Result<()> = (|| -> Result<()> {
        match call_kind {
            CALL_UNIT_TO_UNIT => {
                let func = instance.get_typed_func::<(), ()>(&mut store, export_name)?;
                for _ in 0..repeats {
                    func.call(&mut store, ())?;
                }
            }
            CALL_UNIT_TO_F64 => {
                let func = instance.get_typed_func::<(), f64>(&mut store, export_name)?;
                let mut last = 0.0f64;
                for _ in 0..repeats {
                    last = func.call(&mut store, ())?;
                }
                output_page_mut().result_bits = last.to_bits();
            }
            CALL_F64_PAIR_TO_F64 => {
                let func = instance.get_typed_func::<(f64, f64), f64>(&mut store, export_name)?;
                let a = latched_args_f64[0];
                let b = latched_args_f64[1];
                let mut last = 0.0f64;
                for _ in 0..repeats {
                    last = func.call(&mut store, (a, b))?;
                }
                output_page_mut().result_bits = last.to_bits();
            }
            CALL_UNIT_TO_I32 => {
                let func = instance.get_typed_func::<(), i32>(&mut store, export_name)?;
                let mut last = 0i32;
                for _ in 0..repeats {
                    last = func.call(&mut store, ())?;
                }
                output_page_mut().result_bits = last as i64 as u64;
            }
            CALL_OFFSCRIPT_RUN => {
                if let Some(run_fn) = instance.get_func(&mut store, "wasi:cli/run@0.2.1#run") {
                    let run = run_fn.typed::<(), i32>(&store)?;
                    let code = run.call(&mut store, ())?;
                    ensure!(code == 0, "guest returned exit code {code}");
                    // Pump any pending outbound `fetch()` calls started during top-level execution.
                    offscript_unikernel_host::fetch::pump_pending_fetches(
                        &mut store,
                        rt_inst.as_ref().unwrap_or(&instance),
                    )?;
                    while offscript_unikernel_host::timers::step_async_event_loop(&mut store, rt_inst.as_ref().unwrap_or(&instance))? {}
                    if let Some(setup) = instance.get_func(&mut store, "offscript.setup") {
                        let setup = setup.typed::<(), ()>(&store)?;
                        setup.call(&mut store, ())?;
                    }
                    let t_init_done = rdtsc();
                    output_page_mut().call_cycles = t_init_done.saturating_sub(t3);

                    // Multi-turn request serving loop (also acts as the Post-$init L1 checkpoint!).
                    if (read_ctrl(&raw const ctrl.flags) & FLAG_REQUEST_LOOP) != 0 {
                        return serve_request_loop(
                            &mut store,
                            ctrl,
                            &instance,
                            rt_inst.as_ref(),
                            export_name,
                        );
                    }
                    if (read_ctrl(&raw const ctrl.flags) & FLAG_CHECKPOINT_L1) != 0 {
                        offscript_unikernel_host::wasi::nvme_writeback(store.data_mut());
                        hypercall(HC_READY_FOR_REQUEST, 0);
                    }
                    if !export_name.is_empty() && export_name != "wasi:cli/run@0.2.1#run" {
                        let func = instance.get_typed_func::<f64, f64>(&mut store, export_name)?;
                        let mut last = 0.0f64;
                        let arg = read_ctrl(&raw const ctrl.args_f64[0]);
                        for _ in 0..repeats {
                            last = func.call(&mut store, arg)?;
                        }
                        output_page_mut().result_bits = last.to_bits();
                    } else {
                        output_page_mut().result_bits = code as i64 as u64;
                    }
                } else if let Some(start_fn) = instance.get_func(&mut store, "_start") {
                    let start = start_fn.typed::<(), ()>(&store)?;
                    start.call(&mut store, ())?;
                    output_page_mut().result_bits = 0;
                } else if let Some(main_fn) = instance.get_func(&mut store, "main") {
                    if let Ok(main_i32) = main_fn.typed::<(), i32>(&store) {
                        let code = main_i32.call(&mut store, ())?;
                        output_page_mut().result_bits = code as i64 as u64;
                        ensure!(code == 0, "guest main returned exit code {code}");
                    } else {
                        let main_unit = main_fn.typed::<(), ()>(&store)?;
                        main_unit.call(&mut store, ())?;
                        output_page_mut().result_bits = 0;
                    }
                } else {
                    bail!("guest module exports neither wasi:cli/run@0.2.1#run, _start, nor main");
                }
            }
            other => bail!("unsupported call_kind {other}"),
        }
        Ok(())
    })();
    // Exit (`HC_DONE`, also after `proc_exit` or a trap) ends the run.
    offscript_unikernel_host::wasi::nvme_writeback(store.data_mut());
    let t4 = rdtsc();
    output_page_mut().call_cycles = t4.saturating_sub(t3);
    // The host VMM unmaps Slot 3 immediately on `HC_DONE`; skipping Drop of
    // `Store`/`Engine` avoids CoW-dirtying hundreds of shared `L0` heap/GC
    // pages via `dlmalloc::free` and intrusive `free_frame` writes at exit.
    core::mem::forget((instance, rt_inst, store, engine));
    call_res
}

unsafe extern "C" {
    static __unikernel_bss_end: u8;
}

extern "C" fn unikernel_entry() -> ! {
    idt::init();

    let out = output_page_mut();
    out.magic = OUTPUT_MAGIC;
    out.status = STATUS_RUNNING;
    out.console_len = 0;
    out.trap_count = 0;
    out.demand_commits = 0;
    if bare_metal::active() {
        bare_metal::init_platform();
    }

    let ctrl = control_page();
    if ctrl.magic != CONTROL_MAGIC {
        let _ = writeln!(ConsoleWriter, "bad ControlPage magic: {:#x}", ctrl.magic);
        out.status = STATUS_ERR;
        hypercall(HC_PANIC, out.console_len);
        loop {
            unsafe { asm!("hlt", options(nomem, nostack)) };
        }
    }

    // The guest CSPRNG's one seed source: `rng_seed`, re-read whenever it
    // or `resume_generation` changes (restore, reset, clone).
    // SAFETY: the `ControlPage` is mapped for the life of the guest.
    unsafe {
        offscript_unikernel_host::csprng::install_seed_source(
            &raw const ctrl.resume_generation,
            &raw const ctrl.rng_seed,
        );
    }

    let bss_end = (&raw const __unikernel_bss_end) as u64;
    let heap_start = ctrl.heap_start_gpa.max(bss_end);
    let slot3_end = ctrl.slot3_gpa + ctrl.slot3_len;
    init_heap(heap_start, slot3_end);
    vm_traps::set_stage1_2m_enabled((ctrl.flags & FLAG_DISABLE_STAGE1_2M) == 0);

    if ctrl.call_kind == CALL_VM_SELFTEST {
        let step = vm_traps::self_test();
        out.result_bits = u64::from(step);
        out.demand_commits = vm_traps::demand_commit_count() as u32;
        out.status = if step == 0 { STATUS_OK } else { STATUS_ERR };
        hypercall(HC_DONE, step);
        loop {
            unsafe { asm!("hlt", options(nomem, nostack)) };
        }
    }

    match run_guest(ctrl) {
        Ok(()) => {
            out.trap_count = idt::wasm_trap_count() as u32;
            out.demand_commits = vm_traps::demand_commit_count() as u32;
            out.status = STATUS_OK;
            hypercall(HC_DONE, 0);
        }
        Err(err) => {
            out.trap_count = idt::wasm_trap_count() as u32;
            out.demand_commits = vm_traps::demand_commit_count() as u32;
            if let Some(exit) = err.downcast_ref::<offscript_unikernel_host::wasi::WasiProcExit>() {
                out.result_bits = exit.0 as i64 as u64;
                if exit.0 == 0 {
                    out.status = STATUS_OK;
                    hypercall(HC_DONE, 0);
                } else {
                    out.status = STATUS_ERR;
                    hypercall(HC_DONE, exit.0 as u32);
                }
            } else {
                let _ = writeln!(ConsoleWriter, "guest error: {err:?}");
                out.status = STATUS_ERR;
                hypercall(HC_DONE, 1);
            }
        }
    }

    loop {
        unsafe { asm!("hlt", options(nomem, nostack)) };
    }
}

#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    let _ = writeln!(ConsoleWriter, "unikernel panic: {info}");
    let out = output_page_mut();
    out.status = STATUS_PANIC;
    hypercall(HC_PANIC, out.console_len);
    loop {
        unsafe { asm!("hlt", options(nomem, nostack)) };
    }
}
