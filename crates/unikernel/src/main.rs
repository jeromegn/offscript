#![no_std]
#![no_main]

extern crate alloc;

mod bare_metal;
mod idt;
mod mem;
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
#[inline(always)]
pub(crate) fn hypercall(opcode: u16, arg: u32) {
    if bare_metal::active() {
        // `FLAG_BARE_METAL`: no VMM; console/done/panic go to COM1 + shutdown.
        return bare_metal::hypercall(opcode, arg);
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
unsafe fn ensure_slot1_pt(pd_idx: usize) -> Result<*mut u64> {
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
        // Flush stale 2 MiB TLB entry before mutating 4 KiB PTEs.
        asm!("invlpg [{}]", in(reg) base_2m, options(nostack, preserves_flags));
    }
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
    let mut addr = start;
    while addr < end {
        let pd_idx = (addr >> 21) as usize;
        let pt_idx = ((addr >> 12) & 0x1ff) as usize;
        unsafe {
            let pt = ensure_slot1_pt(pd_idx)?;
            let pte = pt.add(pt_idx);
            let cur = core::ptr::read_volatile(pte);
            let updated = if executable {
                (cur | PTE_P) & !(PTE_RW | PTE_NX)
            } else {
                (cur | PTE_P | PTE_NX) & !PTE_RW
            };
            core::ptr::write_volatile(pte, updated);
            asm!("invlpg [{}]", in(reg) addr, options(nostack, preserves_flags));
        }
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
    fn push_bytes(bytes: &[u8]) {
        if bare_metal::active() {
            bare_metal::uart_write(bytes);
        }
        let out = output_page_mut();
        let mut cursor = out.console_len as usize;
        for &b in bytes {
            if cursor >= CONSOLE_BUF_CAP {
                out.console_len = cursor as u32;
                hypercall(HC_CONSOLE_FLUSH, cursor as u32);
                cursor = 0;
            }
            out.console[cursor] = b;
            cursor += 1;
        }
        out.console_len = cursor as u32;
    }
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
            // GC heap at 0x0100_0000_0000 + card table at 0x8000_0000
            // (`vm_traps::wasmtime_mmap_new_at`): constant heap base and
            // zero-bias card marks in compiled code.
            .unikernel_fixed_gc_heap(
                (read_ctrl(&raw const ctrl.flags) & FLAG_LEGACY_GC_LAYOUT) == 0,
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
        mem: wasmtime::Memory,
        in_global: wasmtime::Global,
        out_global: wasmtime::Global,
        out_len_global: wasmtime::Global,
    },
    JsBridge(JsRequestBridge),
    F64Pair(wasmtime::TypedFunc<(f64, f64), f64>),
}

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
            return Ok(Self::HttpPacket {
                dispatch: disp.typed(&*store)?,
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
                mem,
                in_global,
                out_global,
                out_len_global,
            } => {
                let in_off = in_global.get(&mut *store).i32().unwrap_or(0) as u32 as usize;
                if !ingress.is_empty() {
                    mem.write(&mut *store, in_off, ingress)?;
                }
                let _rc = dispatch.call(&mut *store, ingress.len() as i32)?;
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
                let req_str = core::str::from_utf8(ingress)
                    .map_err(|_| format_err!("non-UTF-8 JS request ingress"))?;
                bridge.dispatch(store, req_str, resp_buf)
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
    output_page_mut().trap_count = idt::wasm_trap_count() as u32;
    output_page_mut().demand_commits = vm_traps::demand_commit_count() as u32;
    hypercall(HC_READY_FOR_REQUEST, 0);

    loop {
        let flags = read_ctrl(&raw const ctrl.flags);
        if (flags & FLAG_SHUTDOWN) != 0 {
            break;
        }
        let seq = spsc_request_seq(ctrl);
        store.data_mut().sync_resume_generation();

        let t0 = rdtsc();
        output_page_mut().console_len = 0;
        let ingress_len = (read_ctrl(&raw const ctrl.ingress_len) as usize).min(max_ingress);
        let ingress =
            unsafe { core::slice::from_raw_parts(SLOT2_INGRESS_GPA as *const u8, ingress_len) };

        dispatcher.handle(store, ctrl, ingress, &mut resp_buf)?;
        offscript_unikernel_host::fetch::pump_pending_fetches(
            store,
            rt_inst.unwrap_or(instance),
        )?;

        if !resp_buf.is_empty() {
            ConsoleWriter::push_bytes(&resp_buf);
        }
        // Bound retained scratch buffer capacity after any spike payload.
        if resp_buf.capacity() > 16 * 1024 {
            resp_buf.clear();
            resp_buf.shrink_to(1024);
        }
        let t1 = rdtsc();
        let out = output_page_mut();
        out.call_cycles = t1.saturating_sub(t0);
        out.trap_count = idt::wasm_trap_count() as u32;
        out.demand_commits = vm_traps::demand_commit_count() as u32;
        // Publish the completed response into the SPSC mailbox (Release after bytes).
        out.spsc.resp_len = out.console_len;
        spsc_publish(seq);
        if (read_ctrl(&raw const ctrl.flags) & FLAG_SPSC_RING) != 0 {
            spsc_wait_next(ctrl, seq, &mut spin_budget);
        } else {
            // Single VMEXIT delivers this response and blocks for the next request turn.
            hypercall(HC_HTTP_RESPONSE, out.console_len);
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
mod ring0_net {
    use super::{
        ControlPage, FLAG_SHUTDOWN, Instance, RequestDispatcher, Result, Store, UnikernelHostState,
        control_page, format_err, idt, output_page_mut, rdtsc, read_ctrl, vm_traps,
    };
    use alloc::borrow::Cow;
    use alloc::boxed::Box;
    use alloc::string::String;
    use alloc::vec::Vec;
    use core::cell::UnsafeCell;
    use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use offscript_unikernel_host::fetch::{OutboundFetch, Ring0FetchResponse};
    use offscript_unikernel_net::http_client::DEFAULT_TIMEOUT_US;
    use offscript_unikernel_net::{
        FetchTimings, NetConfig, Platform, Request, Ring0Net, tls_provider,
    };

    struct NetCell(UnsafeCell<Option<Box<Ring0Net>>>);
    // SAFETY: single vCPU; `BUSY` serializes every access.
    unsafe impl Sync for NetCell {}

    static NET: NetCell = NetCell(UnsafeCell::new(None));
    static INIT_FAILED: AtomicBool = AtomicBool::new(false);
    static BUSY: AtomicBool = AtomicBool::new(false);
    static BOOT_TSC: AtomicU64 = AtomicU64::new(0);
    static BOOT_WALL_NS: AtomicU64 = AtomicU64::new(0);

    /// Maximum device idle per serve-loop iteration (bounded so
    /// `FLAG_SHUTDOWN` is observed promptly).
    const SERVE_IDLE_MAX_US: u64 = 10_000;

    fn tsc_khz() -> u64 {
        match read_ctrl(&raw const control_page().tsc_khz) {
            0 => 1_000_000,
            k => k,
        }
    }

    fn clock_us() -> u64 {
        ((rdtsc() as u128 * 1000) / tsc_khz() as u128) as u64
    }

    fn unix_time_secs() -> u64 {
        let tsc = rdtsc();
        // Latch the (wall, TSC) pair the first time; later calls extrapolate.
        if BOOT_TSC.load(Ordering::Relaxed) == 0 {
            BOOT_WALL_NS.store(
                read_ctrl(&raw const control_page().wall_clock_ns),
                Ordering::Relaxed,
            );
            BOOT_TSC.store(tsc.max(1), Ordering::Relaxed);
        }
        let elapsed_ns = ((tsc.saturating_sub(BOOT_TSC.load(Ordering::Relaxed)) as u128
            * 1_000_000)
            / tsc_khz() as u128) as u64;
        BOOT_WALL_NS
            .load(Ordering::Relaxed)
            .saturating_add(elapsed_ns)
            / 1_000_000_000
    }

    fn dma_phys(vaddr: u64) -> Option<u64> {
        vm_traps::ensure_dma_phys(vaddr, true)
    }

    fn init(ctrl: &ControlPage) -> Option<Box<Ring0Net>> {
        let cfg = NetConfig::from_control(
            read_ctrl(&raw const ctrl.net_ipv4_be),
            read_ctrl(&raw const ctrl.net_gateway_ipv4_be),
            read_ctrl(&raw const ctrl.net_dns_ipv4_be),
            read_ctrl(&raw const ctrl.net_prefix_len),
            read_ctrl(&raw const ctrl.net_use_dhcp),
            read_ctrl(&raw const ctrl.net_listen_port),
        );
        let mut seed = rdtsc().to_le_bytes();
        let _ = tls_provider::fill_random(&mut seed);
        let platform = Platform {
            virt_to_phys: dma_phys,
            clock_us,
            unix_time_secs,
        };
        // SAFETY: Ring 0; the VMM / QEMU emulates PCI configuration mechanism #1.
        unsafe { Ring0Net::probe(8, cfg, platform, u64::from_le_bytes(seed)) }.map(Box::new)
    }

    /// Run `f` on the (lazily initialized) stack; `None` if there is no
    /// device or the stack is already borrowed further up the call chain.
    fn with_net<R>(f: impl FnOnce(&mut Ring0Net) -> R) -> Option<R> {
        if BUSY.swap(true, Ordering::Acquire) {
            return None;
        }
        // SAFETY: `BUSY` grants exclusive access to `NET`.
        let slot = unsafe { &mut *NET.0.get() };
        if slot.is_none() && !INIT_FAILED.load(Ordering::Relaxed) {
            *slot = init(control_page());
            INIT_FAILED.store(slot.is_none(), Ordering::Relaxed);
        }
        let r = slot.as_deref_mut().map(f);
        BUSY.store(false, Ordering::Release);
        r
    }

    /// [`offscript_unikernel_host::fetch::Ring0FetchFn`]: one blocking request.
    pub fn fetch(req: &OutboundFetch) -> Option<Ring0FetchResponse> {
        let headers: Vec<(&str, &str)> = req
            .headers
            .chunks_exact(2)
            .map(|kv| (kv[0].as_str(), kv[1].as_str()))
            .collect();
        let request = Request {
            method: &req.method,
            url: &req.url,
            headers: &headers,
            body: req.body.as_deref(),
        };
        let mut timings = FetchTimings::default();
        let resp = with_net(|net| net.fetch(&request, DEFAULT_TIMEOUT_US, &mut timings))?.ok()?;
        Some(Ring0FetchResponse {
            status: resp.status,
            status_text: resp.status_text,
            url: resp.url,
            redirected: resp.redirected,
            headers: resp.headers,
            body: resp.body,
        })
    }

    /// Inbound HTTP/1.1 request loop over TCP (replaces the
    /// `HC_READY_FOR_REQUEST` / `HC_HTTP_RESPONSE` mailbox).
    pub fn serve(
        store: &mut Store<UnikernelHostState>,
        ctrl: &ControlPage,
        instance: &Instance,
        rt_inst: Option<&Instance>,
        export_name: &str,
    ) -> Result<()> {
        let dispatcher = RequestDispatcher::build(store, instance, rt_inst, export_name)?;
        with_net(Ring0Net::listen)
            .ok_or_else(|| format_err!("FLAG_RING0_NET: no virtio-net device"))?
            .map_err(|e| format_err!("FLAG_RING0_NET: listen failed: {e}"))?;
        let mut ingress: Vec<u8> = Vec::with_capacity(1024);
        let mut egress: Vec<u8> = Vec::with_capacity(256);

        while (read_ctrl(&raw const ctrl.flags) & FLAG_SHUTDOWN) == 0 {
            let Some(tok) =
                with_net(|net| net.poll_request(&mut ingress, SERVE_IDLE_MAX_US)).flatten()
            else {
                continue;
            };
            let t0 = rdtsc();
            store.data_mut().sync_resume_generation();
            let req: Cow<'_, [u8]> = match core::str::from_utf8(&ingress) {
                Ok(_) => Cow::Borrowed(&ingress),
                Err(_) => Cow::Owned(String::from_utf8_lossy(&ingress).into_owned().into_bytes()),
            };
            let ok = dispatcher.handle(store, ctrl, &req, &mut egress).is_ok()
                && offscript_unikernel_host::fetch::pump_pending_fetches(
                    store,
                    rt_inst.unwrap_or(instance),
                )
                .is_ok();
            drop(req);
            if !ok {
                egress.clear();
                egress.extend_from_slice(
                    b"500\ncontent-type\ttext/plain;charset=UTF-8\n\nInternal Server Error",
                );
            }
            with_net(|net| net.respond(tok, &egress));
            // Bound retained scratch capacity after a spike payload.
            for buf in [&mut ingress, &mut egress] {
                if buf.capacity() > 64 * 1024 {
                    buf.clear();
                    buf.shrink_to(1024);
                }
            }
            let out = output_page_mut();
            out.call_cycles = rdtsc().saturating_sub(t0);
            out.trap_count = idt::wasm_trap_count() as u32;
            out.demand_commits = vm_traps::demand_commit_count() as u32;
        }
        // Graceful close: flush queued responses for a bounded time.
        let _ = with_net(|net| net.drain(100_000));
        Ok(())
    }
}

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
fn spsc_wait_next(ctrl: &ControlPage, done: u32, budget: &mut u64) {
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
            hypercall(HC_HTTP_RESPONSE, out.console_len);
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
        },
    );
    let mut store = Store::new(&engine, host_state);
    // `FLAG_RING0_NET`: a `fn` pointer only (no allocation, no device access);
    // the NIC is brought up on first use, and only while the flag is set.
    offscript_unikernel_host::fetch::set_ring0_fetch(Some(ring0_net::fetch));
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
        start.call(&mut store, ())?;
        let t2 = rdtsc();
        let out = output_page_mut();
        out.instantiate_cycles = t2.saturating_sub(t1);
        out.demand_commits = vm_traps::demand_commit_count() as u32;
        out.trap_count = idt::wasm_trap_count() as u32;

        // L0 snapshot capture point! Host saves vCPU state + Slot 3 pages here,
        // and future tenant VMs wake up right after this `out dx, eax` with their
        // `unit.cwasm` mapped into Slot 1 and fresh ControlPage fields in Slot 2.
        hypercall(HC_SNAPSHOT_L0_READY, 0);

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
