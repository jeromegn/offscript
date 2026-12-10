#![no_std]

/// Magic value stored in [`ControlPage::magic`] (`"OFFSUNI1"`).
pub const CONTROL_MAGIC: u64 = 0x4f46_4653_554e_4931;

/// Magic value stored in [`OutputPage::magic`] (`"OFFSOUT1"`).
pub const OUTPUT_MAGIC: u64 = 0x4f46_4653_4f55_5431;

pub const PAGE_SIZE: u64 = 4096;
pub const HUGE_PAGE_SIZE: u64 = 2 << 20;

// ---------------------------------------------------------------------------
// 4-Slot Guest Physical Address (GPA) Layout (all < 2 GiB for small code model)
// ---------------------------------------------------------------------------

/// Slot 0 (RO/RX, 2 MiB-aligned): Unikernel `.text` + `.rodata` + `.eh_frame`.
/// `0x0000_0000 .. 0x0020_0000` is left unmapped as a 2 MiB NULL-pointer guard.
pub const SLOT0_GPA: u64 = 0x0020_0000;
pub const SLOT0_MAX_LEN: u64 = 0x1fe0_0000;

/// Slot 1 (RO/RX): Precompiled `.cwasm` image executed in-place (`deserialize_raw`).
pub const SLOT1_GPA: u64 = 0x2000_0000;
pub const SLOT1_MAX_LEN: u64 = 0x1000_0000;

/// Slot 2 (Guest RO / Host RW): [`ControlPage`] at offset 0 + `fs_http_in` ingress.
pub const SLOT2_GPA: u64 = 0x3000_0000;
pub const SLOT2_INGRESS_GPA: u64 = SLOT2_GPA + PAGE_SIZE;

/// Slot 3 (Guest RW / NX): Output page, page tables, stack, `.data`/`.bss`, and heaps.
pub const SLOT3_GPA: u64 = 0x4000_0000;
pub const OUTPUT_PAGE_GPA: u64 = SLOT3_GPA;
pub const PML4_GPA: u64 = SLOT3_GPA + 0x1000;
pub const PDPT_GPA: u64 = SLOT3_GPA + 0x2000;
pub const PD0_GPA: u64 = SLOT3_GPA + 0x3000;
pub const PD1_GPA: u64 = SLOT3_GPA + 0x4000;
pub const PT_SLOT3_LOW_GPA: u64 = SLOT3_GPA + 0x5000;
pub const GDT_GPA: u64 = SLOT3_GPA + 0x6000;
pub const TLS_GPA: u64 = SLOT3_GPA + 0x7000;
/// Pool of eight 4 KiB page tables (`0x4000_8000 .. 0x4001_0000`) covering the
/// first 16 MiB of Slot 1 (`0x2000_0000 .. 0x2100_0000`) for 4 KiB `W^X` splits.
pub const PT_SLOT1_POOL_GPA: u64 = SLOT3_GPA + 0x8000;
pub const PT_SLOT1_COUNT: u64 = 8;

/// Unmapped 4 KiB guard page below the Ring-0 + Wasm execution stack.
pub const STACK_GUARD_GPA: u64 = SLOT3_GPA + 0x1_0000;
pub const STACK_BASE_GPA: u64 = SLOT3_GPA + 0x1_1000;
pub const STACK_TOP_GPA: u64 = SLOT3_GPA + 0x20_0000;

/// Start of the unikernel's writable `.data` / `.bss` segment in Slot 3.
pub const KERNEL_RW_GPA: u64 = SLOT3_GPA + 0x20_0000;

// GDT segment selectors.
pub const GDT_KERNEL_CS: u16 = 0x08;
pub const GDT_KERNEL_DS: u16 = 0x10;

// ---------------------------------------------------------------------------
// Synchronous `OUT dx, eax` Hypercall Opcodes (`kvm_run.io`, 0 extra ioctls)
// ---------------------------------------------------------------------------

/// Post-`$init` Zygote snapshot checkpoint (`L1`); blocks for next request.
pub const HC_READY_FOR_REQUEST: u16 = 0x0100;
/// Execution completed (`eax` = status code: 0 = ok).
pub const HC_DONE: u16 = 0x0101;
/// Guest yielded awaiting async host completion (`fetch`, timer) — cooperative `L2` suspend point.
pub const HC_YIELD_ASYNC: u16 = 0x0102;
/// Batched console flush (`eax` = byte count currently in `OutputPage::console`).
pub const HC_CONSOLE_FLUSH: u16 = 0x0103;
/// Generic base runtime (`L0`) snapshot checkpoint right after `fs_runtime_start`, before reading Slot 1.
pub const HC_SNAPSHOT_L0_READY: u16 = 0x0104;
/// Multi-turn request response ready (`eax` = response byte count in `OutputPage::console`).
pub const HC_HTTP_RESPONSE: u16 = 0x0105;
/// Unrecoverable guest panic or trap (`eax` = message length in `OutputPage::console`).
pub const HC_PANIC: u16 = 0x01ff;

// ---------------------------------------------------------------------------
// ControlPage Flags
// ---------------------------------------------------------------------------

/// Emit `HC_READY_FOR_REQUEST` after `$init` (`L1` snapshot checkpoint).
pub const FLAG_CHECKPOINT_L1: u32 = 1 << 0;
/// Boot generic `L0` runtime from Slot 0, call `fs_runtime_start`, and emit `HC_SNAPSHOT_L0_READY`
/// before reading Slot 1 (`cwasm_gpa`/`cwasm_len`).
pub const FLAG_CHECKPOINT_L0: u32 = 1 << 1;
/// After `$init` / `HC_READY_FOR_REQUEST`, serve requests in a loop from `SLOT2_INGRESS_GPA`
/// until `FLAG_SHUTDOWN` is set by the host.
pub const FLAG_REQUEST_LOOP: u32 = 1 << 2;
/// Host-set flag instructing a waiting `FLAG_REQUEST_LOOP` guest to exit cleanly with `HC_DONE(0)`.
pub const FLAG_SHUTDOWN: u32 = 1 << 3;

// ---------------------------------------------------------------------------
// Entry Call Kinds
// ---------------------------------------------------------------------------

/// Call `() -> ()` export (e.g. script `run` / `_start`).
pub const CALL_UNIT_TO_UNIT: u32 = 0;
/// Call `() -> f64` export and store IEEE-754 bits in [`OutputPage::result_bits`].
pub const CALL_UNIT_TO_F64: u32 = 1;
/// Call `(f64, f64) -> f64` export with `args_f64[0..2]`.
pub const CALL_F64_PAIR_TO_F64: u32 = 2;
/// Call `() -> i32` export and store sign-extended bits in [`OutputPage::result_bits`].
pub const CALL_UNIT_TO_I32: u32 = 3;
/// Call Offscript's `"wasi:cli/run@0.2.1#run"` (`() -> i32`) export (plus optional
/// `"offscript.setup"` / named follow-up export).
pub const CALL_OFFSCRIPT_RUN: u32 = 4;

pub const STATUS_RUNNING: u32 = 0;
pub const STATUS_OK: u32 = 1;
pub const STATUS_ERR: u32 = 2;
pub const STATUS_PANIC: u32 = 3;

/// Host-populated, Guest-Read-Only control page at [`SLOT2_GPA`].
#[repr(C, align(4096))]
pub struct ControlPage {
    pub magic: u64,
    pub cwasm_gpa: u64,
    pub cwasm_len: u64,
    pub slot3_gpa: u64,
    pub slot3_len: u64,
    /// First free 4 KiB-aligned GPA in Slot 3 above `.bss`.
    pub heap_start_gpa: u64,
    /// Initial Wasmtime GC heap size in bytes (e.g. `512 << 10` or `2 << 20`).
    pub gc_heap_initial_bytes: u64,
    pub tsc_khz: u64,
    pub wall_clock_ns: u64,
    pub rng_seed: [u64; 4],
    pub args_f64: [f64; 4],
    pub call_kind: u32,
    pub export_name_len: u32,
    pub export_name: [u8; 64],
    /// Loop count inside the guest before exiting (for zero-exit throughput & GC stress checks).
    pub repeat_calls: u32,
    pub flags: u32,
    /// Optional shared `runtime.cwasm` in Slot 0 for `--link runtime` split mode.
    pub runtime_cwasm_gpa: u64,
    pub runtime_cwasm_len: u64,
    /// Optional shared precompiled lazy engines in Slot 0 (`[0]=regex, [1]=normalizer, [2]=temporal`).
    pub engine_cwasm_gpa: [u64; 3],
    pub engine_cwasm_len: [u64; 3],
    /// Monotonic counter bumped by host on every snapshot restore/fork to trigger lazy RNG & clock refresh.
    pub resume_generation: u64,
    /// Byte length of the active zero-copy request payload at [`SLOT2_INGRESS_GPA`].
    pub ingress_len: u32,
    /// Host-assigned request sequence ID for multi-turn serving.
    pub request_id: u32,
    pub _reserved: [u8; 4096 - 296],
}

const _: () = assert!(core::mem::size_of::<ControlPage>() == 4096);

pub const CONSOLE_BUF_CAP: usize = 4096 - 64;

/// Guest-writable status, result, telemetry, and batched console buffer at [`OUTPUT_PAGE_GPA`].
#[repr(C, align(4096))]
pub struct OutputPage {
    pub magic: u64,
    pub status: u32,
    pub console_len: u32,
    /// Return value bits (`f64::to_bits()` or `i32 as i64 as u64`).
    pub result_bits: u64,
    /// Peak monotonic physical high-watermark offset allocated above `heap_start_gpa`.
    pub heap_hwm_bytes: u64,
    /// Guest `RDTSC` delta measured around `Engine::new` + `deserialize_raw`.
    pub deserialize_cycles: u64,
    /// Guest `RDTSC` delta measured around `Instance::new` / `Linker::instantiate`.
    pub instantiate_cycles: u64,
    /// Guest `RDTSC` delta measured around the exported Wasm call(s).
    pub call_cycles: u64,
    /// Number of Ring-0 hardware exceptions forwarded to Wasmtime's trap handler.
    pub trap_count: u32,
    /// Number of 4 KiB pages lazily demand-committed via `#PF`.
    pub demand_commits: u32,
    pub console: [u8; CONSOLE_BUF_CAP],
}

const _: () = assert!(core::mem::size_of::<OutputPage>() == 4096);
