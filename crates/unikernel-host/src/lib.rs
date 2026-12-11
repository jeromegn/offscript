//! `#![no_std]` Offscript runtime host bridge for Ring-0 Wasmtime AoT unikernels.
//!
//! Links Offscript's full Ring-0 host capabilities without `std`:
//! - `wasi_snapshot_preview1` (`fd_write`, `proc_exit`)
//! - `wasi:io/poll@0.2.1` (`poll`) and `wasi:clocks/monotonic-clock@0.2.1` (`subscribe-duration`)
//! - `offscript:js` (zero-`VMEXIT` `RDTSC` clock, `xoshiro256**` PRNG, bit-exact musl 1.2.3
//!   `Math.*`, Slot 0 IANA `TZif` local-time queries, `script_source`, `stack_capture`/`stack_format`)
//! - `offscript:weak` (`ref`, `sentinel`, `publish` via `wasmtime::offscript`, `pop_slot`,
//!   `pop_cell`, `collect`)
//! - `offscript:engines` (`load` — lazy `.cwasm` engine instantiation from Slot 0 for
//!   `RegExp`, `Normalizer`, `Temporal`, and `Intl`)
//! - `offscript:temporal` (Slot 0 IANA `TZif` + POSIX rules + host `jiff` fallback)
//! - `offscript:intl` (Slot 0 `FSI1` ICU4X payload reader + host `offscript-intl-host` fallback)
//! - `offscript:compression` (streaming `deflate`, `deflate-raw`, `gzip`, `brotli`)
//! - `offscript.crypto.host` (`crypto.getRandomValues`, `randomUUID`, `crypto.subtle.*`,
//!   stateless host ops so `CryptoKey`s survive `L2` hibernation)
//! - `offscript:fetch` (async outbound `fetch()` over `HC_YIELD_ASYNC` with `L2` suspend/resume)
//! - `console` (`print_f64`, `print_i32`, `fd_write`) for lightweight native Wasm tests.

#![no_std]

extern crate alloc;

pub mod crypto_compression;
pub mod dynamic;
pub mod fetch;
pub use offscript_unikernel_crypto::{deflate, hw_crypto};
pub use offscript_unikernel_nvme as nvme;
pub mod intl;
pub mod math;
mod math_tables;
pub mod offscript_shims;
pub mod tz;
pub mod wasi;
pub mod weak;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt::Write as _;
use core::ptr::{NonNull, read_volatile};
use offscript_unikernel_abi::{ControlPage, SLOT2_GPA};
use wasmtime::{
    AnyRef, Caller, Extern, ExternRef, Instance, Linker, Memory, Module, Result, Rooted, bail,
    ensure, format_err,
};
use weak::{DEFAULT_WEAK_LIMIT, Sentinel, WeakDeaths};

/// Precompiled lazy engine image located in read-only Slot 0 memory.
#[derive(Copy, Clone, Default)]
pub struct PrecompiledEngineImage {
    pub gpa: u64,
    pub len: u64,
}

/// Callback interface from the `#![no_std]` host bridge into the unikernel platform.
#[derive(Copy, Clone)]
pub struct PlatformCallbacks {
    pub write_console: fn(&[u8]),
    pub read_tsc: fn() -> u64,
    pub yield_async: fn(u32),
    pub host_call: tz::HostCallFn,
    pub alloc_code_buf: fn(usize) -> Option<*mut u8>,
    pub free_code_buf: fn(*mut u8, usize),
    /// Ring-0 NVMe (`FLAG_RING0_NVME`): map a PCIe BAR uncacheable.
    pub map_mmio_uc: fn(u64, usize) -> Option<*mut u8>,
    /// Ring-0 NVMe: virtual -> physical DMA address (`true` = device writes).
    pub ensure_dma_phys: fn(u64, bool) -> Option<u64>,
}

/// Per-store Ring-0 guest host state for Offscript modules.
pub struct UnikernelHostState {
    boot_tsc: u64,
    tsc_khz: u64,
    wall_clock_ns: u64,
    rng: [u64; 4],
    seen_resume_gen: u64,
    pub host_cap_flags: u32,
    crypto_store_token: u64,
    pub callbacks: PlatformCallbacks,
    weak: Arc<WeakDeaths>,
    weak_limit: usize,
    /// Optional precompiled engine images indexed by `offscript:engines` ID:
    /// `[0] = RegExp`, `[1] = Normalizer`, `[2] = Temporal`, `[3] = Intl`.
    pub engine_images: [PrecompiledEngineImage; 4],
    /// Lazily instantiated engine instances (kept alive for the lifetime of the Store).
    loaded_engines: [Option<Instance>; 4],
    pub zones: tz::ZoneStore,
    pub intl: intl::IntlStore,
    pub fetch: fetch::FetchState,
    pub dynamic: dynamic::DynamicGuestState,
    pub wasi: wasi::WasiState,
    pub node: offscript_shims::NodeHostState,
    pub shared: offscript_shims::SharedMemState,
    /// Ring-0 `CompressionStream` codec budget + output scratch.
    pub compression: crypto_compression::CompressionState,
}

impl UnikernelHostState {
    pub fn from_control(ctrl: &ControlPage, callbacks: PlatformCallbacks) -> Self {
        let mut rng = unsafe { read_volatile(&raw const ctrl.rng_seed) };
        if rng == [0; 4] {
            rng = [
                0x9e37_79b9_7f4a_7c15,
                0xd1b5_4a32_d192_ed03,
                0x94d0_49bb_1331_11eb,
                0xbf58_476d_1ce4_e5b9,
            ];
        }
        let boot_tsc = (callbacks.read_tsc)();
        let host_cap_flags = unsafe { read_volatile(&raw const ctrl.host_cap_flags) };
        let intl_data_gpa = unsafe { read_volatile(&raw const ctrl.intl_data_gpa) };
        let intl_data_len = unsafe { read_volatile(&raw const ctrl.intl_data_len) };
        let tz_data_gpa = unsafe { read_volatile(&raw const ctrl.tz_data_gpa) };
        let tz_data_len = unsafe { read_volatile(&raw const ctrl.tz_data_len) };
        let host_call = callbacks.host_call;

        let zones = tz::ZoneStore::new(tz_data_gpa, tz_data_len, host_cap_flags, host_call);
        let intl_index_gpa = unsafe { read_volatile(&raw const ctrl.intl_canonical_gpa) };
        let intl_index_len = unsafe { read_volatile(&raw const ctrl.intl_canonical_len) };
        let intl = intl::IntlStore::new(
            intl_data_gpa,
            intl_data_len,
            intl_index_gpa,
            intl_index_len,
            host_cap_flags,
            host_call,
        );

        let mut engine_images = [PrecompiledEngineImage::default(); 4];
        for i in 0..3 {
            engine_images[i] = PrecompiledEngineImage {
                gpa: unsafe { read_volatile(&raw const ctrl.engine_cwasm_gpa[i]) },
                len: unsafe { read_volatile(&raw const ctrl.engine_cwasm_len[i]) },
            };
        }
        engine_images[3] = PrecompiledEngineImage {
            gpa: unsafe { read_volatile(&raw const ctrl.intl_cwasm_gpa) },
            len: unsafe { read_volatile(&raw const ctrl.intl_cwasm_len) },
        };

        Self {
            boot_tsc,
            tsc_khz: unsafe { read_volatile(&raw const ctrl.tsc_khz) }.max(1_000_000),
            wall_clock_ns: unsafe { read_volatile(&raw const ctrl.wall_clock_ns) },
            rng,
            seen_resume_gen: unsafe { read_volatile(&raw const ctrl.resume_generation) },
            host_cap_flags,
            crypto_store_token: (rng[0] ^ boot_tsc) | 1,
            callbacks,
            weak: Arc::new(WeakDeaths::default()),
            weak_limit: DEFAULT_WEAK_LIMIT,
            engine_images,
            loaded_engines: [None, None, None, None],
            zones,
            intl,
            fetch: fetch::FetchState::default(),
            dynamic: dynamic::DynamicGuestState::default(),
            wasi: wasi::WasiState::new(),
            node: offscript_shims::NodeHostState::default(),
            shared: offscript_shims::SharedMemState::new(),
            compression: crypto_compression::CompressionState::default(),
        }
    }

    #[inline]
    pub fn crypto_store_token(&self) -> u64 {
        self.crypto_store_token
    }

    /// Lazily reseed RNG & refresh wall-clock anchor if the host bumped
    /// `ControlPage::resume_generation` across a snapshot restore or clone fork.
    #[inline(always)]
    pub fn sync_resume_generation(&mut self) {
        let ctrl = SLOT2_GPA as *const ControlPage;
        let generation = unsafe { read_volatile(&raw const (*ctrl).resume_generation) };
        if generation != self.seen_resume_gen {
            self.refresh_from_control(ctrl, generation);
        }
    }

    #[cold]
    fn refresh_from_control(&mut self, ctrl: *const ControlPage, generation: u64) {
        let seed = unsafe { read_volatile(&raw const (*ctrl).rng_seed) };
        let wall = unsafe { read_volatile(&raw const (*ctrl).wall_clock_ns) };
        let khz = unsafe { read_volatile(&raw const (*ctrl).tsc_khz) };
        let caps = unsafe { read_volatile(&raw const (*ctrl).host_cap_flags) };
        if seed != [0; 4] {
            let mix = generation.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            for i in 0..4 {
                self.rng[i] = seed[i] ^ self.rng[i].rotate_left((i as u32) * 13 + 7) ^ mix;
            }
            if self.rng == [0; 4] {
                self.rng = seed;
            }
        }
        if wall != 0 {
            self.wall_clock_ns = wall;
            self.boot_tsc = (self.callbacks.read_tsc)();
        }
        if khz != 0 {
            self.tsc_khz = khz.max(1_000_000);
        }
        if caps != 0 {
            self.host_cap_flags = caps;
        }
        self.wasi.invalidate_for_resume();
        self.node.invalidate_for_resume();
        self.shared.invalidate_for_resume();
        // The restored guest may run on a CPU with different crypto extensions.
        hw_crypto::invalidate_features();
        self.seen_resume_gen = generation;
    }

    #[inline(always)]
    pub fn write_console(&self, bytes: &[u8]) {
        (self.callbacks.write_console)(bytes);
    }

    #[inline(always)]
    pub fn monotonic_ns(&mut self) -> u64 {
        self.sync_resume_generation();
        let delta_cycles = (self.callbacks.read_tsc)().saturating_sub(self.boot_tsc);
        ((delta_cycles as u128 * 1_000_000u128) / (self.tsc_khz as u128)) as u64
    }

    #[inline(always)]
    pub fn now_ns(&mut self) -> i64 {
        let elapsed_ns = self.monotonic_ns();
        self.wall_clock_ns.saturating_add(elapsed_ns) as i64
    }

    #[inline(always)]
    pub fn now_ms(&mut self) -> f64 {
        self.sync_resume_generation();
        let delta_cycles = (self.callbacks.read_tsc)().saturating_sub(self.boot_tsc);
        let elapsed_ms = (delta_cycles as f64) / (self.tsc_khz as f64);
        (self.wall_clock_ns as f64) / 1_000_000.0 + elapsed_ms
    }

    #[inline(always)]
    pub fn next_random_u64(&mut self) -> u64 {
        self.sync_resume_generation();
        let s = &mut self.rng;
        let result = (s[1].wrapping_mul(5)).rotate_left(7).wrapping_mul(9);
        let t = s[1] << 17;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(45);
        result
    }

    pub fn fill_random_bytes(&mut self, out: &mut [u8]) {
        let mut i = 0usize;
        while i < out.len() {
            let word = self.next_random_u64().to_le_bytes();
            let take = (out.len() - i).min(8);
            out[i..i + take].copy_from_slice(&word[..take]);
            i += take;
        }
    }

    #[inline(always)]
    pub fn next_random_f64(&mut self) -> f64 {
        let result = self.next_random_u64();
        ((result >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }

    #[inline(always)]
    pub fn yield_async(&self, arg: u32) {
        (self.callbacks.yield_async)(arg);
    }

    #[inline]
    pub fn weak(&self) -> &Arc<WeakDeaths> {
        &self.weak
    }
}

struct CallbackWriter(fn(&[u8]));

impl core::fmt::Write for CallbackWriter {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        (self.0)(s.as_bytes());
        Ok(())
    }
}

fn write_iovs(
    mut caller: Caller<'_, UnikernelHostState>,
    fd: i32,
    iovs: i32,
    count: i32,
    written: i32,
    strict_fd: bool,
) -> Result<i32> {
    if strict_fd {
        ensure!(fd == 1 || fd == 2, "unsupported file descriptor {fd}");
    }
    ensure!(
        iovs >= 0 && count >= 0 && written >= 0,
        "invalid fd_write arguments"
    );
    let Some(mem) = caller.get_export("memory").and_then(Extern::into_memory) else {
        if strict_fd {
            bail!("missing guest memory");
        }
        return Ok(8);
    };
    let write_fn = caller.data().callbacks.write_console;
    let data = mem.data(&caller);
    let mut total = 0usize;
    for index in 0..(count as usize) {
        let base = (iovs as usize)
            .checked_add(
                index
                    .checked_mul(8)
                    .ok_or_else(|| format_err!("iovec overflow"))?,
            )
            .ok_or_else(|| format_err!("iovec overflow"))?;
        let Some(entry) = data.get(base..base + 8) else {
            if strict_fd {
                bail!("out-of-bounds iovec");
            }
            return Ok(21);
        };
        let ptr = u32::from_le_bytes(entry[0..4].try_into().unwrap()) as usize;
        let len = u32::from_le_bytes(entry[4..8].try_into().unwrap()) as usize;
        let end = ptr
            .checked_add(len)
            .ok_or_else(|| format_err!("buffer overflow"))?;
        let Some(slice) = data.get(ptr..end) else {
            if strict_fd {
                bail!("out-of-bounds write");
            }
            return Ok(21);
        };
        if !slice.is_empty() {
            write_fn(slice);
        }
        total += len;
    }
    let written_u32 = u32::try_from(total).map_err(|_| format_err!("write length overflow"))?;
    mem.write(&mut caller, written as usize, &written_u32.to_le_bytes())?;
    Ok(0)
}

const ENGINE_KEYS: [&str; 4] = ["regex", "normalizer", "Temporal", "Intl"];

fn load_lazy_engine(caller: &mut Caller<'_, UnikernelHostState>, index: i32) -> Result<i32> {
    let Ok(slot_idx) = usize::try_from(index) else {
        return Ok(0);
    };
    if slot_idx >= ENGINE_KEYS.len() {
        return Ok(0);
    }
    if caller.data().loaded_engines[slot_idx].is_some() {
        return Ok(1);
    }
    let image = caller.data().engine_images[slot_idx];
    if image.gpa == 0 || image.len == 0 {
        return Ok(0);
    }

    let key = ENGINE_KEYS[slot_idx];
    let mut mem_export = String::from("fs-engine:");
    mem_export.push_str(key);
    mem_export.push_str(":memory");
    let Some(memory) = caller
        .get_export(&mem_export)
        .and_then(Extern::into_memory)
    else {
        return Ok(0);
    };
    let Some(table) = caller
        .get_export("fs-engine:table")
        .and_then(Extern::into_table)
    else {
        return Ok(0);
    };

    let engine = caller.engine().clone();
    let bytes = unsafe { core::slice::from_raw_parts(image.gpa as *const u8, image.len as usize) };
    let module = unsafe { Module::deserialize_raw(&engine, NonNull::from(bytes))? };

    let mut sub_linker = Linker::<UnikernelHostState>::new(&engine);
    link_for_modules(&mut sub_linker, &[&module])?;
    for import in module.imports() {
        if let wasmtime::ExternType::Memory(ty) = import.ty() {
            let current = memory.size(&*caller);
            if current < ty.minimum() {
                memory.grow(&mut *caller, ty.minimum() - current)?;
            }
            sub_linker.define(&mut *caller, import.module(), import.name(), memory)?;
        }
    }
    let instance = sub_linker.instantiate(&mut *caller, &module)?;

    // Collect exports first to avoid overlapping borrows of `caller`.
    let exports: Vec<(String, wasmtime::Func)> = module
        .exports()
        .filter_map(|e| {
            let name = e.name();
            let func = instance.get_func(&mut *caller, name)?;
            Some((String::from(name), func))
        })
        .collect();

    let mut slot_prefix = String::from("fs-engine-slot:");
    slot_prefix.push_str(key);
    slot_prefix.push(':');

    for (name, func) in exports {
        let mut slot_name = slot_prefix.clone();
        slot_name.push_str(&name);
        if let Some(global) = caller
            .get_export(&slot_name)
            .and_then(Extern::into_global)
            && let Some(slot) = global.get(&mut *caller).i32()
            && let Ok(slot_u64) = u64::try_from(slot)
        {
            table.set(&mut *caller, slot_u64, wasmtime::Ref::Func(Some(func)))?;
        }
    }

    caller.data_mut().loaded_engines[slot_idx] = Some(instance);
    Ok(1)
}

fn temporal_memory(caller: &mut Caller<'_, UnikernelHostState>) -> Result<Memory> {
    caller
        .get_export("offscript.temporal.memory")
        .or_else(|| caller.get_export("fs-engine:Temporal:memory"))
        .or_else(|| caller.get_export("memory"))
        .and_then(Extern::into_memory)
        .ok_or_else(|| format_err!("missing Temporal engine memory"))
}

fn intl_memory(caller: &mut Caller<'_, UnikernelHostState>) -> Result<Memory> {
    caller
        .get_export("offscript.intl.memory")
        .or_else(|| caller.get_export("fs-engine:Intl:memory"))
        .or_else(|| caller.get_export("memory"))
        .and_then(Extern::into_memory)
        .ok_or_else(|| format_err!("missing Intl engine memory"))
}

fn read_utf8_from_memory(
    caller: &Caller<'_, UnikernelHostState>,
    memory: Memory,
    pointer: i32,
    length: i32,
    max_len: usize,
) -> Result<String> {
    let len = usize::try_from(length).map_err(|_| format_err!("negative string length"))?;
    let start = pointer as u32 as usize;
    let end = start
        .checked_add(len)
        .filter(|&e| len <= max_len && e <= memory.data_size(caller))
        .ok_or_else(|| format_err!("guest string exceeds memory bounds"))?;
    let slice = &memory.data(caller)[start..end];
    Ok(String::from(String::from_utf8_lossy(slice)))
}

/// Register all `#![no_std]` Offscript host imports on `linker`.
pub fn link_all(linker: &mut Linker<UnikernelHostState>) -> Result<()> {
    link_matching(linker, |_, _| true)
}

/// Register only the `#![no_std]` Offscript host imports actually referenced by
/// `modules`, avoiding per-import `Linker` heap allocations on minimal guests.
pub fn link_for_modules(
    linker: &mut Linker<UnikernelHostState>,
    modules: &[&Module],
) -> Result<()> {
    link_matching(linker, |module, name| {
        modules
            .iter()
            .any(|m| m.imports().any(|imp| imp.module() == module && imp.name() == name))
    })
}

fn link_matching(
    linker: &mut Linker<UnikernelHostState>,
    mut wanted: impl FnMut(&str, &str) -> bool,
) -> Result<()> {
    // -----------------------------------------------------------------------
    // Full WASI Preview 1 & WASI 0.2 Core Shims + Capability VFS
    // -----------------------------------------------------------------------
    wasi::link_wasi(linker, &mut wanted)?;

    // -----------------------------------------------------------------------
    // Lightweight console hooks (used by native WAT/Phase 1-2 tests)
    // -----------------------------------------------------------------------
    if wanted("console", "print_f64") {
        linker.func_wrap(
            "console",
            "print_f64",
            |caller: Caller<'_, UnikernelHostState>, val: f64| {
                let mut w = CallbackWriter(caller.data().callbacks.write_console);
                let _ = writeln!(w, "{val}");
            },
        )?;
    }
    if wanted("console", "print_i32") {
        linker.func_wrap(
            "console",
            "print_i32",
            |caller: Caller<'_, UnikernelHostState>, val: i32| {
                let mut w = CallbackWriter(caller.data().callbacks.write_console);
                let _ = writeln!(w, "{val}");
            },
        )?;
    }
    if wanted("console", "fd_write") {
        linker.func_wrap(
            "console",
            "fd_write",
            |caller: Caller<'_, UnikernelHostState>,
             fd: i32,
             iovs: i32,
             count: i32,
             written: i32|
             -> Result<i32> { write_iovs(caller, fd, iovs, count, written, false) },
        )?;
    }

    // -----------------------------------------------------------------------
    // `offscript:weak` (WeakRef, WeakMap, WeakSet, FinalizationRegistry)
    // -----------------------------------------------------------------------
    if wanted("offscript:weak", "ref") {
        linker.func_wrap(
            "offscript:weak",
            "ref",
            |mut caller: Caller<'_, UnikernelHostState>,
             operation: i32,
             value: Option<Rooted<AnyRef>>|
             -> Result<Option<Rooted<AnyRef>>> {
                match operation {
                    0 | 3 => {
                        let target = value.ok_or_else(|| format_err!("missing WeakRef target"))?;
                        Ok(Some(wasmtime::offscript::weak_ref_new(
                            &mut caller,
                            target,
                            operation == 3,
                        )?))
                    }
                    1 => {
                        let guard = value.ok_or_else(|| format_err!("missing WeakRef guard"))?;
                        wasmtime::offscript::weak_ref_get(&mut caller, guard)
                    }
                    2 => {
                        wasmtime::offscript::clear_kept_objects(&mut caller);
                        Ok(None)
                    }
                    _ => bail!("unknown WeakRef operation {operation}"),
                }
            },
        )?;
    }
    if wanted("offscript:weak", "sentinel") {
        linker.func_wrap(
            "offscript:weak",
            "sentinel",
            |mut caller: Caller<'_, UnikernelHostState>,
             kind: i32,
             id: f64,
             order: f64|
             -> Result<Option<Rooted<AnyRef>>> {
                let limit = caller.data().weak_limit;
                ensure!(
                    caller.data().weak().reserve(limit),
                    "Weak-reference host quota exceeded"
                );
                let sentinel = Sentinel {
                    kind,
                    id: id as u64,
                    order: order as u64,
                    deaths: caller.data().weak().clone(),
                };
                let extern_ref = ExternRef::new(&mut caller, sentinel)?;
                Ok(Some(AnyRef::convert_extern(&mut caller, extern_ref)?))
            },
        )?;
    }
    if wanted("offscript:weak", "publish") {
        wasmtime::offscript::link_weak_table_publisher(linker, |_| Ok(()))?;
    }
    if wanted("offscript:weak", "pop_slot") {
        linker.func_wrap(
            "offscript:weak",
            "pop_slot",
            |caller: Caller<'_, UnikernelHostState>| -> i32 {
                caller.data().weak().pop_slot().map_or(-1, |slot| slot as i32)
            },
        )?;
    }
    if wanted("offscript:weak", "pop_cell") {
        linker.func_wrap(
            "offscript:weak",
            "pop_cell",
            |caller: Caller<'_, UnikernelHostState>, kind: i32| -> f64 {
                caller
                    .data()
                    .weak()
                    .pop_cell(kind)
                    .map_or(-1.0, |cell| cell as f64)
            },
        )?;
    }
    if wanted("offscript:weak", "collect") {
        linker.func_wrap(
            "offscript:weak",
            "collect",
            |mut caller: Caller<'_, UnikernelHostState>| -> Result<()> { caller.gc(None) },
        )?;
    }

    // -----------------------------------------------------------------------
    // `offscript:js` (Zero-VMEXIT clock + PRNG + bit-exact musl Math.* + TZif Date)
    // -----------------------------------------------------------------------
    if wanted("offscript:js", "now") {
        linker.func_wrap(
            "offscript:js",
            "now",
            |mut caller: Caller<'_, UnikernelHostState>| -> f64 { caller.data_mut().now_ms() },
        )?;
    }
    if wanted("offscript:js", "random") {
        linker.func_wrap(
            "offscript:js",
            "random",
            |mut caller: Caller<'_, UnikernelHostState>| -> f64 {
                caller.data_mut().next_random_f64()
            },
        )?;
    }

    // One `fn(f64) -> f64` pointer type: Wasmtime's `IntoFunc` trampoline is
    // instantiated once for all unary `Math.*` imports instead of once per
    // closure type (keeps the Ring-0 ELF inside its single 2 MiB hugepage).
    macro_rules! link_unary_math {
        ($name:literal, $func:path) => {
            if wanted("offscript:js", $name) {
                let f: fn(f64) -> f64 = $func;
                linker.func_wrap("offscript:js", $name, f)?;
            }
        };
    }
    // Bit-exact musl 1.2.3 ports (matching src/javascript.rs & src/musl_math.rs)
    link_unary_math!("log", math::log);
    link_unary_math!("log2", math::log2);
    link_unary_math!("exp", math::exp);
    link_unary_math!("cbrt", math::cbrt);
    link_unary_math!("sinh", math::sinh);
    link_unary_math!("cosh", math::cosh);
    link_unary_math!("asinh", math::asinh);
    link_unary_math!("acosh", math::acosh);
    // Remaining Math.* functions supplied by pinned libm =0.2.16
    link_unary_math!("log10", libm::log10);
    link_unary_math!("sin", libm::sin);
    link_unary_math!("cos", libm::cos);
    link_unary_math!("tan", libm::tan);
    link_unary_math!("asin", libm::asin);
    link_unary_math!("acos", libm::acos);
    link_unary_math!("atan", libm::atan);
    link_unary_math!("expm1", libm::expm1);
    link_unary_math!("log1p", libm::log1p);
    link_unary_math!("tanh", libm::tanh);
    link_unary_math!("atanh", libm::atanh);
    link_unary_math!("sqrt", libm::sqrt);

    if wanted("offscript:js", "atan2") {
        linker.func_wrap("offscript:js", "atan2", |y: f64, x: f64| -> f64 {
            math::ecmascript_atan2(y, x)
        })?;
    }
    if wanted("offscript:js", "hypot") {
        linker.func_wrap("offscript:js", "hypot", |x: f64, y: f64| -> f64 {
            math::hypot(x, y)
        })?;
    }
    if wanted("offscript:js", "pow") {
        linker.func_wrap("offscript:js", "pow", |b: f64, e: f64| -> f64 {
            math::ecma_number_exponentiate(b, e)
        })?;
    }

    // Slot 0 IANA TZif local-time queries for `Date` (0 VMEXITs for bundled zones!).
    if wanted("offscript:js", "local_offset") {
        linker.func_wrap(
            "offscript:js",
            "local_offset",
            |mut caller: Caller<'_, UnikernelHostState>, time: f64| -> f64 {
                caller.data_mut().zones.local_period(time).0
            },
        )?;
    }
    if wanted("offscript:js", "local_period_start") {
        linker.func_wrap(
            "offscript:js",
            "local_period_start",
            |mut caller: Caller<'_, UnikernelHostState>, time: f64| -> f64 {
                caller.data_mut().zones.local_period(time).1
            },
        )?;
    }
    if wanted("offscript:js", "local_period_end") {
        linker.func_wrap(
            "offscript:js",
            "local_period_end",
            |mut caller: Caller<'_, UnikernelHostState>, time: f64| -> f64 {
                caller.data_mut().zones.local_period(time).2
            },
        )?;
    }
    if wanted("offscript:js", "local_abbreviation") {
        linker.func_wrap(
            "offscript:js",
            "local_abbreviation",
            |mut caller: Caller<'_, UnikernelHostState>, time: f64| -> i64 {
                let seconds = if time.is_finite() {
                    libm::floor(time / 1000.0) as i64
                } else {
                    0
                };
                let zones = &mut caller.data_mut().zones;
                let id = zones.local_id();
                zones.abbreviation_packed(id, seconds)
            },
        )?;
    }
    if wanted("offscript:js", "local_zone_push") {
        linker.func_wrap(
            "offscript:js",
            "local_zone_push",
            |mut caller: Caller<'_, UnikernelHostState>, code: f64| -> f64 {
                let pending = &mut caller.data_mut().zones.pending_local_name;
                if pending.len() < 256 {
                    pending.push(char::from_u32(code as u32).unwrap_or('?'));
                }
                0.0
            },
        )?;
    }
    if wanted("offscript:js", "local_zone_select") {
        linker.func_wrap(
            "offscript:js",
            "local_zone_select",
            |mut caller: Caller<'_, UnikernelHostState>| -> f64 {
                let zones = &mut caller.data_mut().zones;
                let name = core::mem::take(&mut zones.pending_local_name);
                if zones.select_local(&name) { 1.0 } else { 0.0 }
            },
        )?;
    }

    // Source text, stack traces, Tier-0 profiling, and `--node-compat` shims.
    offscript_shims::link_offscript_js_extras(linker, &mut wanted)?;
    offscript_shims::link_node_compat(linker, &mut wanted)?;

    // -----------------------------------------------------------------------
    // `offscript:engines` lazy `.cwasm` loader (RegExp, Normalizer, Temporal, Intl)
    // -----------------------------------------------------------------------
    if wanted("offscript:engines", "load") {
        linker.func_wrap(
            "offscript:engines",
            "load",
            |mut caller: Caller<'_, UnikernelHostState>, index: i32| -> Result<i32> {
                load_lazy_engine(&mut caller, index)
            },
        )?;
    }

    // -----------------------------------------------------------------------
    // `offscript:temporal` (Slot 0 IANA TZif + POSIX + host fallback)
    // -----------------------------------------------------------------------
    if wanted("offscript:temporal", "tz_get") {
        linker.func_wrap(
            "offscript:temporal",
            "tz_get",
            |mut caller: Caller<'_, UnikernelHostState>, name: i32, length: i32| -> Result<i32> {
                let mem = temporal_memory(&mut caller)?;
                let len = length.clamp(0, 1024) as usize;
                let mut bytes = vec![0u8; len];
                mem.read(&caller, name as u32 as usize, &mut bytes)?;
                let Ok(name_str) = core::str::from_utf8(&bytes) else {
                    return Ok(-1);
                };
                Ok(caller.data_mut().zones.get(name_str).unwrap_or(-1))
            },
        )?;
    }
    if wanted("offscript:temporal", "tz_name") {
        linker.func_wrap(
            "offscript:temporal",
            "tz_name",
            |mut caller: Caller<'_, UnikernelHostState>,
             id: i32,
             out: i32,
             capacity: i32|
             -> Result<i32> {
                let Some(name) = caller.data().zones.name(id).map(String::from) else {
                    return Ok(-1);
                };
                let bytes = name.as_bytes();
                if bytes.len() <= capacity.max(0) as usize {
                    let mem = temporal_memory(&mut caller)?;
                    mem.write(&mut caller, out as u32 as usize, bytes)?;
                }
                Ok(bytes.len() as i32)
            },
        )?;
    }
    if wanted("offscript:temporal", "tz_primary") {
        linker.func_wrap(
            "offscript:temporal",
            "tz_primary",
            |caller: Caller<'_, UnikernelHostState>, id: i32| -> i32 {
                caller.data().zones.primary(id).unwrap_or(-1)
            },
        )?;
    }
    if wanted("offscript:temporal", "tz_offset") {
        linker.func_wrap(
            "offscript:temporal",
            "tz_offset",
            |caller: Caller<'_, UnikernelHostState>, id: i32, seconds: i64| -> i32 {
                caller.data().zones.offset(id, seconds).unwrap_or(i32::MIN)
            },
        )?;
    }
    if wanted("offscript:temporal", "tz_candidates") {
        linker.func_wrap(
            "offscript:temporal",
            "tz_candidates",
            |mut caller: Caller<'_, UnikernelHostState>,
             id: i32,
             local: i64,
             out: i32|
             -> Result<i32> {
                let Some((count, words)) = caller.data().zones.candidates(id, local) else {
                    return Ok(-1);
                };
                let mut raw = [0u8; 24];
                for (i, w) in words.iter().enumerate() {
                    raw[i * 8..(i + 1) * 8].copy_from_slice(&w.to_le_bytes());
                }
                let mem = temporal_memory(&mut caller)?;
                mem.write(&mut caller, out as u32 as usize, &raw)?;
                Ok(count)
            },
        )?;
    }
    if wanted("offscript:temporal", "tz_transition") {
        linker.func_wrap(
            "offscript:temporal",
            "tz_transition",
            |mut caller: Caller<'_, UnikernelHostState>,
             id: i32,
             seconds: i64,
             direction: i32,
             out: i32|
             -> Result<i32> {
                let found = caller.data().zones.transition(id, seconds, direction == 0);
                match found {
                    Some(sec) => {
                        let mem = temporal_memory(&mut caller)?;
                        mem.write(&mut caller, out as u32 as usize, &sec.to_le_bytes())?;
                        Ok(1)
                    }
                    None => Ok(0),
                }
            },
        )?;
    }
    if wanted("offscript:temporal", "now_ns") {
        linker.func_wrap(
            "offscript:temporal",
            "now_ns",
            |mut caller: Caller<'_, UnikernelHostState>| -> i64 { caller.data_mut().now_ns() },
        )?;
    }
    if wanted("offscript:temporal", "system_time_zone") {
        linker.func_wrap(
            "offscript:temporal",
            "system_time_zone",
            |mut caller: Caller<'_, UnikernelHostState>,
             out: i32,
             capacity: i32|
             -> Result<i32> {
                let name = {
                    let zones = &mut caller.data_mut().zones;
                    let id = zones.local_id();
                    String::from(zones.name(id).unwrap_or("UTC"))
                };
                let bytes = name.as_bytes();
                if bytes.len() <= capacity.max(0) as usize {
                    let mem = temporal_memory(&mut caller)?;
                    mem.write(&mut caller, out as u32 as usize, bytes)?;
                }
                Ok(bytes.len() as i32)
            },
        )?;
    }

    // -----------------------------------------------------------------------
    // `offscript:intl` (Slot 0 FSI1 payload reader + host fallback)
    // -----------------------------------------------------------------------
    if wanted("offscript:intl", "data_len") {
        linker.func_wrap(
            "offscript:intl",
            "data_len",
            |mut caller: Caller<'_, UnikernelHostState>,
             marker: i32,
             id: i32,
             length: i32,
             flags: i32|
             -> Result<i32> {
                let mem = intl_memory(&mut caller)?;
                let id_str = read_utf8_from_memory(&caller, mem, id, length, 65536)?;
                Ok(caller
                    .data_mut()
                    .intl
                    .data_len(marker as u32, &id_str, (flags & 1) != 0))
            },
        )?;
    }
    if wanted("offscript:intl", "data_read") {
        linker.func_wrap(
            "offscript:intl",
            "data_read",
            |mut caller: Caller<'_, UnikernelHostState>, out: i32| -> Result<()> {
                let mem = intl_memory(&mut caller)?;
                let (mem_bytes, state) = mem.data_and_store_mut(&mut caller);
                if let Some(bytes) = state.intl.staged_bytes() {
                    let start = out as u32 as usize;
                    let end = start
                        .checked_add(bytes.len())
                        .ok_or_else(|| format_err!("intl data_read overflow"))?;
                    let dst = mem_bytes
                        .get_mut(start..end)
                        .ok_or_else(|| format_err!("intl data_read out of bounds"))?;
                    dst.copy_from_slice(bytes);
                }
                state.intl.clear_staged_bytes();
                Ok(())
            },
        )?;
    }
    if wanted("offscript:intl", "data_checksum") {
        linker.func_wrap(
            "offscript:intl",
            "data_checksum",
            |mut caller: Caller<'_, UnikernelHostState>, out: i32| -> Result<i32> {
                let mem = intl_memory(&mut caller)?;
                let Some(checksum) = caller.data_mut().intl.take_checksum() else {
                    return Ok(0);
                };
                mem.write(&mut caller, out as u32 as usize, &checksum.to_le_bytes())?;
                Ok(1)
            },
        )?;
    }
    if wanted("offscript:intl", "locale_op") {
        linker.func_wrap(
            "offscript:intl",
            "locale_op",
            |mut caller: Caller<'_, UnikernelHostState>,
             op: i32,
             input: i32,
             length: i32,
             out: i32,
             capacity: i32|
             -> Result<i32> {
                let mem = intl_memory(&mut caller)?;
                let input_str = read_utf8_from_memory(&caller, mem, input, length, 65536)?;
                let result = {
                    let state = caller.data_mut();
                    state.intl.locale_op(op, &input_str, &state.zones)
                };
                let Some(res) = result else {
                    return Ok(-1);
                };
                if res.len() <= capacity.max(0) as usize {
                    mem.write(&mut caller, out as u32 as usize, res.as_bytes())?;
                }
                Ok(res.len() as i32)
            },
        )?;
    }

    // -----------------------------------------------------------------------
    // Web Compression & Async Outbound `fetch()`
    // -----------------------------------------------------------------------
    crypto_compression::link_compression(linker, &mut wanted)?;
    fetch::link_fetch(linker, &mut wanted)?;

    // -----------------------------------------------------------------------
    // Cooperative `HC_YIELD_ASYNC` test hook
    // -----------------------------------------------------------------------
    if wanted("unikernel", "yield_async") {
        linker.func_wrap(
            "unikernel",
            "yield_async",
            |caller: Caller<'_, UnikernelHostState>, arg: i32| -> i32 {
                caller.data().yield_async(arg as u32);
                0
            },
        )?;
    }

    Ok(())
}

/// Cached Wasmtime handle set for zero-lookup multi-turn JS request dispatch
/// through `rt_inst`'s `func/fs_module_host` (`__es.module_host(100, reqStr)`).
pub struct JsRequestBridge {
    make_string: wasmtime::Func,
    units_pre: wasmtime::ArrayRefPre,
    module_host: wasmtime::TypedFunc<(i32, Option<Rooted<AnyRef>>), Option<Rooted<AnyRef>>>,
    str_len: wasmtime::TypedFunc<Option<Rooted<AnyRef>>, i32>,
    str_code: wasmtime::TypedFunc<(Option<Rooted<AnyRef>>, i32), i32>,
    bulk: Option<BulkStrings>,
}

/// Bulk (one-`memcpy`) string crossings via the runtime's host-crossing
/// helpers (`fs_string_from_ascii_bytes`, `fs_string_flat`, `fs_string_start`),
/// replacing one Wasm call per UTF-16 unit on each request and response.
struct BulkStrings {
    from_ascii: wasmtime::Func,
    bytes_pre: wasmtime::ArrayRefPre,
    flat: wasmtime::Func,
    start: wasmtime::Func,
    string_ty: wasmtime::HeapType,
}

impl BulkStrings {
    fn try_new(store: &mut wasmtime::Store<UnikernelHostState>, runtime: &Instance) -> Option<Self> {
        let from_ascii = runtime.get_func(&mut *store, "func/fs_string_from_ascii_bytes")?;
        let flat = runtime.get_func(&mut *store, "func/fs_string_flat")?;
        let start = runtime.get_func(&mut *store, "func/fs_string_start")?;
        let ty = from_ascii.ty(&*store);
        let bytes_ty = ty.param(0)?.as_ref()?.heap_type().as_concrete_array()?.clone();
        if !bytes_ty.element_type().is_i8() {
            return None;
        }
        let string_ty = ty.result(0)?.as_ref()?.heap_type().clone();
        if !string_ty.is_concrete() {
            return None;
        }
        let bytes_pre = wasmtime::ArrayRefPre::new(&mut *store, bytes_ty);
        Some(Self {
            from_ascii,
            bytes_pre,
            flat,
            start,
            string_ty,
        })
    }

    /// Wrap ASCII `text` as a runtime string with one allocation + `memcpy`.
    fn ascii_string(
        &self,
        store: &mut wasmtime::RootScope<&mut wasmtime::Store<UnikernelHostState>>,
        text: &[u8],
    ) -> Result<Rooted<AnyRef>> {
        let bytes = wasmtime::ArrayRef::new_from_i8_slice(&mut *store, &self.bytes_pre, text)?;
        let mut made = [wasmtime::Val::AnyRef(None)];
        self.from_ascii.call(
            &mut *store,
            &[
                wasmtime::Val::AnyRef(Some(bytes.to_anyref())),
                wasmtime::Val::I32(text.len() as i32),
            ],
            &mut made,
        )?;
        match made[0] {
            wasmtime::Val::AnyRef(Some(s)) => Ok(s),
            _ => bail!("fs_string_from_ascii_bytes returned null"),
        }
    }

    /// Append a flat/rope `$String` as UTF-8 with one bulk range borrow.
    /// Returns `false` (nothing written) for other values (e.g. static literals).
    fn append_utf8(
        &self,
        store: &mut wasmtime::RootScope<&mut wasmtime::Store<UnikernelHostState>>,
        val: Rooted<AnyRef>,
        len: usize,
        out: &mut Vec<u8>,
    ) -> Result<bool> {
        if !val.matches_ty(&*store, &self.string_ty)? {
            return Ok(false);
        }
        let arg = [wasmtime::Val::AnyRef(Some(val))];
        let mut res = [wasmtime::Val::I32(0)];
        self.start.call(&mut *store, &arg, &mut res)?;
        let start = res[0].unwrap_i32().max(0) as u32;
        let mut data = [wasmtime::Val::AnyRef(None)];
        self.flat.call(&mut *store, &arg, &mut data)?;
        let Some(arr) = data[0].unwrap_anyref().and_then(|a| a.as_array(&*store).ok().flatten()) else {
            return Ok(false);
        };
        let end = start
            .checked_add(len as u32)
            .ok_or_else(|| format_err!("string range overflow"))?;
        if arr.ty(&*store)?.element_type().is_i8() {
            arr.with_i8_range(&mut *store, start..end, |b| {
                if b.is_ascii() {
                    out.extend_from_slice(b);
                } else {
                    // One-byte (Latin-1) units: widen to UTF-8.
                    out.reserve(b.len() + b.len() / 2);
                    for &c in b {
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(char::from(c).encode_utf8(&mut buf).as_bytes());
                    }
                }
            })?;
        } else {
            arr.with_i16_le_range(&mut *store, start..end, |b| {
                out.reserve(b.len());
                let units = b.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]]));
                for ch in core::char::decode_utf16(units) {
                    let c = ch.unwrap_or(core::char::REPLACEMENT_CHARACTER);
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
            })?;
        }
        Ok(true)
    }
}

impl JsRequestBridge {
    pub fn try_new(
        store: &mut wasmtime::Store<UnikernelHostState>,
        runtime: &Instance,
    ) -> Result<Option<Self>> {
        let Some(make_string) = runtime.get_func(&mut *store, "func/fs_string_from_units") else {
            return Ok(None);
        };
        let Some(units_type) = make_string
            .ty(&*store)
            .param(0)
            .and_then(|ty| ty.as_ref()?.heap_type().as_concrete_array().cloned())
        else {
            return Ok(None);
        };
        let Some(mh_func) = runtime.get_func(&mut *store, "func/fs_module_host") else {
            return Ok(None);
        };
        let Some(len_func) = runtime.get_func(&mut *store, "func/fs_regex_string_length") else {
            return Ok(None);
        };
        let Some(code_func) = runtime.get_func(&mut *store, "func/fs_regex_string_code") else {
            return Ok(None);
        };
        let units_pre = wasmtime::ArrayRefPre::new(&mut *store, units_type);
        let module_host = mh_func.typed(&*store)?;
        let str_len = len_func.typed(&*store)?;
        let str_code = code_func.typed(&*store)?;
        let bulk = BulkStrings::try_new(&mut *store, runtime);
        Ok(Some(Self {
            make_string,
            units_pre,
            module_host,
            str_len,
            str_code,
            bulk,
        }))
    }

    /// Invoke `__es.module_host(100, req_utf8)` inside a bounded `RootScope` and
    /// write the UTF-8 response bytes into `out`.
    pub fn dispatch(
        &self,
        store: &mut wasmtime::Store<UnikernelHostState>,
        req_utf8: &str,
        out: &mut Vec<u8>,
    ) -> Result<()> {
        out.clear();
        let mut scope = wasmtime::RootScope::new(store);
        let req_str = match &self.bulk {
            Some(bulk) if req_utf8.is_ascii() => bulk.ascii_string(&mut scope, req_utf8.as_bytes())?,
            _ => {
                let units_vals: Vec<wasmtime::Val> = req_utf8
                    .encode_utf16()
                    .map(|u| wasmtime::Val::I32(u as i32))
                    .collect();
                let arr = wasmtime::ArrayRef::new_fixed(&mut scope, &self.units_pre, &units_vals)?;
                let mut made = [wasmtime::Val::AnyRef(None)];
                self.make_string.call(
                    &mut scope,
                    &[wasmtime::Val::AnyRef(Some(arr.to_anyref()))],
                    &mut made,
                )?;
                match made[0] {
                    wasmtime::Val::AnyRef(Some(s)) => s,
                    _ => bail!("fs_string_from_units returned null"),
                }
            }
        };
        let resp = self.module_host.call(&mut scope, (100, Some(req_str)))?;
        if let Some(val) = resp {
            let len = self.str_len.call(&mut scope, Some(val))?.max(0) as usize;
            if let Some(bulk) = &self.bulk
                && bulk.append_utf8(&mut scope, val, len, out)?
            {
                return Ok(());
            }
            let mut utf16 = Vec::with_capacity(len);
            for i in 0..len {
                utf16.push(self.str_code.call(&mut scope, (Some(val), i as i32))? as u16);
            }
            for ch in core::char::decode_utf16(utf16) {
                let c = ch.unwrap_or(core::char::REPLACEMENT_CHARACTER);
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
        Ok(())
    }
}
