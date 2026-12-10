#![no_std]
#![no_main]

extern crate alloc;

mod mem;
mod vm_traps;

use alloc::sync::Arc;
use core::alloc::{GlobalAlloc, Layout};
use core::arch::{asm, global_asm};
use core::cell::UnsafeCell;
use core::fmt::Write as _;
use core::panic::PanicInfo;
use core::ptr::{self, NonNull};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use dlmalloc::Dlmalloc;
use offscript_unikernel_abi::*;
use wasmtime::{
    Caller, Collector, Config, CustomCodeMemory, Engine, Linker, Module, Result, Store, bail,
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

#[inline(always)]
fn hypercall(opcode: u16, arg: u32) {
    unsafe {
        asm!(
            "out dx, eax",
            in("dx") opcode,
            in("eax") arg,
            options(nomem, nostack, preserves_flags),
        );
    }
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
fn output_page_mut() -> &'static mut OutputPage {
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

/// Carve `size` bytes (rounded up to 4 KiB) from pre-mapped, host-zeroed Slot 3 RAM.
pub(crate) fn alloc_pages_zeroed(size: usize) -> Option<*mut u8> {
    let bytes = (size.max(PAGE_SIZE as usize) as u64 + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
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
                return Some(cur as *mut u8);
            }
            Err(actual) => cur = actual,
        }
    }
}

struct Slot3Backend;

unsafe impl dlmalloc::Allocator for Slot3Backend {
    fn alloc(&self, size: usize) -> (*mut u8, usize, u32) {
        // Grow in 64 KiB minimum chunks to bound dlmalloc segment metadata while
        // keeping committed guest pages tight for sub-MiB microVMs.
        let chunk = size.max(64 * 1024).next_multiple_of(PAGE_SIZE as usize);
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
const PTE_NX: u64 = 1 << 63;

pub(crate) fn set_slot1_executable(ptr: *const u8, len: usize, executable: bool) -> Result<()> {
    let start = ptr as u64;
    let end = start
        .checked_add(len as u64)
        .ok_or_else(|| wasmtime::format_err!("code range overflow"))?;
    let slot1_mapped_end = SLOT1_GPA + PT_SLOT1_COUNT * HUGE_PAGE_SIZE;
    if start < SLOT1_GPA || end > slot1_mapped_end || (start & (PAGE_SIZE - 1)) != 0 {
        bail!("code range {start:#x}..{end:#x} outside 4K-mapped Slot 1 window");
    }
    let pt_base = PT_SLOT1_POOL_GPA as *mut u64;
    let mut addr = start;
    while addr < end {
        let pte_idx = ((addr - SLOT1_GPA) >> 12) as usize;
        unsafe {
            let pte = pt_base.add(pte_idx);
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

struct ConsoleWriter;

impl ConsoleWriter {
    fn push_bytes(bytes: &[u8]) {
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

struct GuestHostState {
    boot_tsc: u64,
    tsc_khz: u64,
    wall_clock_ns: u64,
    rng: [u64; 4],
}

impl GuestHostState {
    fn from_control(ctrl: &ControlPage) -> Self {
        let mut rng = ctrl.rng_seed;
        if rng == [0; 4] {
            rng = [
                0x9e37_79b9_7f4a_7c15,
                0xd1b5_4a32_d192_ed03,
                0x94d0_49bb_1331_11eb,
                0xbf58_476d_1ce4_e5b9,
            ];
        }
        Self {
            boot_tsc: rdtsc(),
            tsc_khz: ctrl.tsc_khz.max(1_000_000),
            wall_clock_ns: ctrl.wall_clock_ns,
            rng,
        }
    }

    #[inline(always)]
    fn now_ms(&self) -> f64 {
        let delta_cycles = rdtsc().saturating_sub(self.boot_tsc);
        // cycles / (tsc_khz) == milliseconds
        let elapsed_ms = (delta_cycles as f64) / (self.tsc_khz as f64);
        (self.wall_clock_ns as f64) / 1_000_000.0 + elapsed_ms
    }

    #[inline(always)]
    fn next_random_f64(&mut self) -> f64 {
        // xoshiro256** — 0 VMEXITs, seeded per-instance via Slot 2 ControlPage.
        let s = &mut self.rng;
        let result = (s[1].wrapping_mul(5)).rotate_left(7).wrapping_mul(9);
        let t = s[1] << 17;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(45);
        ((result >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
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
        .gc_heap_reservation(64 << 20)
        .gc_heap_guard_size(0)
        .gc_heap_reservation_for_growth(1 << 20)
        .with_custom_code_memory(Some(Arc::new(Ring0CodeMemory)));

    if !cfg!(feature = "vm-traps") {
        config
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

fn link_minimal_host(linker: &mut Linker<GuestHostState>) -> Result<()> {
    linker.func_wrap("console", "print_f64", |val: f64| {
        let _ = writeln!(ConsoleWriter, "{val}");
    })?;
    linker.func_wrap("console", "print_i32", |val: i32| {
        let _ = writeln!(ConsoleWriter, "{val}");
    })?;
    linker.func_wrap(
        "console",
        "fd_write",
        |mut caller: Caller<'_, GuestHostState>,
         _fd: i32,
         iovs: i32,
         iovs_len: i32,
         nwritten_ptr: i32|
         -> i32 {
            let Some(mem) = caller
                .get_export("memory")
                .and_then(wasmtime::Extern::into_memory)
            else {
                return 8;
            };
            let data = mem.data(&caller);
            let mut total = 0usize;
            for i in 0..(iovs_len.max(0) as usize) {
                let base = (iovs as usize).saturating_add(i * 8);
                let Some(entry) = data.get(base..base + 8) else {
                    return 21;
                };
                let ptr = u32::from_le_bytes(entry[0..4].try_into().unwrap()) as usize;
                let len = u32::from_le_bytes(entry[4..8].try_into().unwrap()) as usize;
                let Some(slice) = data.get(ptr..ptr.saturating_add(len)) else {
                    return 21;
                };
                ConsoleWriter::push_bytes(slice);
                total += len;
            }
            if let Some(dst) = mem
                .data_mut(&mut caller)
                .get_mut(nwritten_ptr as usize..(nwritten_ptr as usize).saturating_add(4))
            {
                dst.copy_from_slice(&(total as u32).to_le_bytes());
            }
            0
        },
    )?;
    linker.func_wrap(
        "offscript:js",
        "now",
        |caller: Caller<'_, GuestHostState>| -> f64 { caller.data().now_ms() },
    )?;
    linker.func_wrap(
        "offscript:js",
        "random",
        |mut caller: Caller<'_, GuestHostState>| -> f64 { caller.data_mut().next_random_f64() },
    )?;
    Ok(())
}

fn run_guest(ctrl: &ControlPage) -> Result<()> {
    let t0 = rdtsc();
    let engine = build_engine(ctrl)?;
    let cwasm =
        unsafe { core::slice::from_raw_parts(ctrl.cwasm_gpa as *const u8, ctrl.cwasm_len as usize) };
    let cwasm_ptr = NonNull::from(cwasm);
    let module = unsafe { Module::deserialize_raw(&engine, cwasm_ptr)? };
    let t1 = rdtsc();
    output_page_mut().deserialize_cycles = t1.saturating_sub(t0);

    let mut linker = Linker::new(&engine);
    link_minimal_host(&mut linker)?;
    let mut store = Store::new(&engine, GuestHostState::from_control(ctrl));
    let instance = linker.instantiate(&mut store, &module)?;
    let t2 = rdtsc();
    output_page_mut().instantiate_cycles = t2.saturating_sub(t1);

    // Checkpoint ready for Post-$init Zygote snapshot if requested (`flags & 1 != 0`).
    if ctrl.flags & 1 != 0 {
        hypercall(HC_READY_FOR_REQUEST, 0);
    }

    let name_len = (ctrl.export_name_len as usize).min(ctrl.export_name.len());
    let export_name = core::str::from_utf8(&ctrl.export_name[..name_len])
        .map_err(|_| wasmtime::format_err!("invalid UTF-8 export name"))?;
    let repeats = ctrl.repeat_calls.max(1);

    let t3 = rdtsc();
    match ctrl.call_kind {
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
            let a = ctrl.args_f64[0];
            let b = ctrl.args_f64[1];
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
        other => bail!("unsupported call_kind {other}"),
    }
    let t4 = rdtsc();
    output_page_mut().call_cycles = t4.saturating_sub(t3);
    Ok(())
}

unsafe extern "C" {
    static __unikernel_bss_end: u8;
}

extern "C" fn unikernel_entry() -> ! {
    let out = output_page_mut();
    out.magic = OUTPUT_MAGIC;
    out.status = STATUS_RUNNING;
    out.console_len = 0;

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

    match run_guest(ctrl) {
        Ok(()) => {
            out.status = STATUS_OK;
            hypercall(HC_DONE, 0);
        }
        Err(err) => {
            let _ = writeln!(ConsoleWriter, "guest error: {err:?}");
            out.status = STATUS_ERR;
            hypercall(HC_DONE, 1);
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
