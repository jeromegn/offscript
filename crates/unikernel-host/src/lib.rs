//! `#![no_std]` Offscript runtime host bridge for Ring-0 Wasmtime AoT unikernels.
//!
//! Links Offscript's core host imports without `std`:
//! - `wasi_snapshot_preview1` (`fd_write`, `proc_exit`)
//! - `wasi:io/poll@0.2.1` (`poll`) and `wasi:clocks/monotonic-clock@0.2.1` (`subscribe-duration`)
//! - `offscript:js` (zero-`VMEXIT` `RDTSC` clock, `xoshiro256**` PRNG, `libm` ECMAScript
//!   `Math.*`, UTC local-time queries, `script_source`, `stack_capture`/`stack_format`)
//! - `offscript:weak` (`ref`, `sentinel`, `publish` via `wasmtime::offscript`, `pop_slot`,
//!   `pop_cell`, `collect`)
//! - `offscript:engines` (`load` — supports lazy `.cwasm` engine instantiation from Slot 0)
//! - `console` (`print_f64`, `print_i32`, `fd_write`) for lightweight native Wasm tests.

#![no_std]

extern crate alloc;

pub mod math;
pub mod weak;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt::Write as _;
use core::ptr::{NonNull, read_volatile};
use offscript_unikernel_abi::{ControlPage, SLOT2_GPA};
use wasmtime::{
    AnyRef, Caller, Extern, ExternRef, Instance, Linker, Module, Result, Rooted, bail, ensure,
    format_err,
};
use weak::{DEFAULT_WEAK_LIMIT, Sentinel, WeakDeaths};

/// Precompiled lazy engine image located in read-only Slot 0 memory.
#[derive(Copy, Clone, Default)]
pub struct PrecompiledEngineImage {
    pub gpa: u64,
    pub len: u64,
}

/// Callback interface from the `#![no_std]` host bridge into the unikernel platform.
pub struct PlatformCallbacks {
    pub write_console: fn(&[u8]),
    pub read_tsc: fn() -> u64,
    pub yield_async: fn(u32),
}

/// Per-store Ring-0 guest host state for Offscript modules.
pub struct UnikernelHostState {
    boot_tsc: u64,
    tsc_khz: u64,
    wall_clock_ns: u64,
    rng: [u64; 4],
    seen_resume_gen: u64,
    callbacks: PlatformCallbacks,
    weak: Arc<WeakDeaths>,
    weak_limit: usize,
    zone_pending: String,
    /// Optional precompiled engine images indexed by `offscript:engines` ID:
    /// `[0] = RegExp`, `[1] = Normalizer`, `[2] = Temporal`.
    pub engine_images: [PrecompiledEngineImage; 3],
    /// Lazily instantiated engine instances (kept alive for the lifetime of the Store).
    loaded_engines: [Option<Instance>; 3],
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
        Self {
            boot_tsc: (callbacks.read_tsc)(),
            tsc_khz: unsafe { read_volatile(&raw const ctrl.tsc_khz) }.max(1_000_000),
            wall_clock_ns: unsafe { read_volatile(&raw const ctrl.wall_clock_ns) },
            rng,
            seen_resume_gen: unsafe { read_volatile(&raw const ctrl.resume_generation) },
            callbacks,
            weak: Arc::new(WeakDeaths::default()),
            weak_limit: DEFAULT_WEAK_LIMIT,
            zone_pending: String::new(),
            engine_images: [PrecompiledEngineImage::default(); 3],
            loaded_engines: [None, None, None],
        }
    }

    /// Lazily reseed RNG & refresh wall-clock anchor if the host bumped
    /// `ControlPage::resume_generation` across a snapshot restore or clone fork.
    #[inline(always)]
    fn sync_resume_generation(&mut self) {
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
        if seed != [0; 4] {
            // Mix fresh host entropy with existing state + generation so forked clones
            // immediately diverge even if they had identical pre-suspend PRNG state.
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
        self.seen_resume_gen = generation;
    }

    #[inline(always)]
    pub fn write_console(&self, bytes: &[u8]) {
        (self.callbacks.write_console)(bytes);
    }

    #[inline(always)]
    pub fn now_ns(&mut self) -> i64 {
        self.sync_resume_generation();
        let delta_cycles = (self.callbacks.read_tsc)().saturating_sub(self.boot_tsc);
        let elapsed_ns = (delta_cycles as u128 * 1_000_000u128) / (self.tsc_khz as u128);
        self.wall_clock_ns.saturating_add(elapsed_ns as u64) as i64
    }

    #[inline(always)]
    pub fn now_ms(&mut self) -> f64 {
        self.sync_resume_generation();
        let delta_cycles = (self.callbacks.read_tsc)().saturating_sub(self.boot_tsc);
        let elapsed_ms = (delta_cycles as f64) / (self.tsc_khz as f64);
        (self.wall_clock_ns as f64) / 1_000_000.0 + elapsed_ms
    }

    #[inline(always)]
    pub fn next_random_f64(&mut self) -> f64 {
        self.sync_resume_generation();
        // xoshiro256** — 0 VMEXITs, seeded per-instance & lazily reseeded on snapshot fork.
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

const ENGINE_KEYS: [&str; 3] = ["regex", "normalizer", "Temporal"];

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
    })?;
    // For shared `--link runtime` images that declare optional Phase 4 async/web
    // capabilities (`offscript:fetch`, `offscript:compression`, `offscript:node`),
    // bind clean trap-on-call stubs matching each declared signature so tenants
    // that never invoke those APIs instantiate without error.
    let mut seen_stubs: Vec<(&str, &str)> = Vec::new();
    for m in modules {
        for imp in m.imports() {
            let mod_name = imp.module();
            if !matches!(
                mod_name,
                "offscript:fetch" | "offscript:compression" | "offscript:node"
            ) {
                continue;
            }
            let name = imp.name();
            if seen_stubs.contains(&(mod_name, name)) {
                continue;
            }
            if let wasmtime::ExternType::Func(func_ty) = imp.ty() {
                seen_stubs.push((mod_name, name));
                let is_probe = matches!(
                    (mod_name, name),
                    ("offscript:compression", "create")
                        | ("offscript:fetch", "registry")
                        | ("offscript:fetch", "blob")
                        | ("offscript:fetch", "allow_scheme")
                );
                if is_probe {
                    let result_tys: Vec<wasmtime::ValType> = func_ty.results().collect();
                    linker.func_new(mod_name, name, func_ty, move |_, _, results| {
                        for (slot, ty) in results.iter_mut().zip(&result_tys) {
                            *slot = wasmtime::Val::default_for_ty(ty)
                                .ok_or_else(|| format_err!("no default value for {ty}"))?;
                        }
                        Ok(())
                    })?;
                } else {
                    let err_msg = alloc::format!(
                        "optional host capability `{mod_name}::{name}` is not enabled in this unikernel"
                    );
                    linker.func_new(mod_name, name, func_ty, move |_, _, _| {
                        bail!("{err_msg}")
                    })?;
                }
            }
        }
    }
    Ok(())
}

fn link_matching(
    linker: &mut Linker<UnikernelHostState>,
    mut wanted: impl FnMut(&str, &str) -> bool,
) -> Result<()> {
    // -----------------------------------------------------------------------
    // WASI minimal I/O & timers
    // -----------------------------------------------------------------------
    if wanted("wasi_snapshot_preview1", "fd_write") {
        linker.func_wrap(
            "wasi_snapshot_preview1",
            "fd_write",
            |caller: Caller<'_, UnikernelHostState>,
             fd: i32,
             iovs: i32,
             count: i32,
             written: i32|
             -> Result<i32> { write_iovs(caller, fd, iovs, count, written, true) },
        )?;
    }
    if wanted("wasi_snapshot_preview1", "proc_exit") {
        linker.func_wrap(
            "wasi_snapshot_preview1",
            "proc_exit",
            |code: i32| -> Result<()> {
                bail!("unexpected proc_exit({code}); the host calls the run export")
            },
        )?;
    }
    if wanted("wasi:io/poll@0.2.1", "poll") {
        linker.func_wrap(
            "wasi:io/poll@0.2.1",
            "poll",
            |_ptr: i32, len: i32, _out: i32| -> Result<()> {
                ensure!(
                    len == 0,
                    "asynchronous polling unsupported in sync unikernel host"
                );
                Ok(())
            },
        )?;
    }
    if wanted("wasi:clocks/monotonic-clock@0.2.1", "subscribe-duration") {
        linker.func_wrap(
            "wasi:clocks/monotonic-clock@0.2.1",
            "subscribe-duration",
            |_duration: i64| -> Result<i32> {
                bail!("timers unsupported in sync unikernel host")
            },
        )?;
    }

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
    // `offscript:js` (Zero-VMEXIT clock + PRNG + Math.* + UTC Date + stubs)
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

    macro_rules! link_unary_math {
        ($name:literal, $func:path) => {
            if wanted("offscript:js", $name) {
                linker.func_wrap("offscript:js", $name, |v: f64| -> f64 { $func(v) })?;
            }
        };
    }
    link_unary_math!("log", libm::log);
    link_unary_math!("log2", libm::log2);
    link_unary_math!("log10", libm::log10);
    link_unary_math!("exp", libm::exp);
    link_unary_math!("cbrt", libm::cbrt);
    link_unary_math!("sin", libm::sin);
    link_unary_math!("cos", libm::cos);
    link_unary_math!("tan", libm::tan);
    link_unary_math!("asin", libm::asin);
    link_unary_math!("acos", libm::acos);
    link_unary_math!("atan", libm::atan);
    link_unary_math!("expm1", libm::expm1);
    link_unary_math!("log1p", libm::log1p);
    link_unary_math!("sinh", libm::sinh);
    link_unary_math!("cosh", libm::cosh);
    link_unary_math!("tanh", libm::tanh);
    link_unary_math!("asinh", libm::asinh);
    link_unary_math!("acosh", libm::acosh);
    link_unary_math!("atanh", libm::atanh);
    link_unary_math!("sqrt", libm::sqrt);

    if wanted("offscript:js", "atan2") {
        linker.func_wrap("offscript:js", "atan2", |y: f64, x: f64| -> f64 {
            math::ecmascript_atan2(y, x)
        })?;
    }
    if wanted("offscript:js", "hypot") {
        linker.func_wrap("offscript:js", "hypot", |x: f64, y: f64| -> f64 {
            libm::hypot(x, y)
        })?;
    }
    if wanted("offscript:js", "pow") {
        linker.func_wrap("offscript:js", "pow", |b: f64, e: f64| -> f64 {
            math::ecma_number_exponentiate(b, e)
        })?;
    }

    // UTC local-time defaults (0 VMEXITs).
    const UTC_ABBREV: i64 =
        (3i64 << 56) | (b'U' as i64) | ((b'T' as i64) << 8) | ((b'C' as i64) << 16);
    if wanted("offscript:js", "local_offset") {
        linker.func_wrap("offscript:js", "local_offset", |_time: f64| -> f64 { 0.0 })?;
    }
    if wanted("offscript:js", "local_period_start") {
        linker.func_wrap("offscript:js", "local_period_start", |_time: f64| -> f64 {
            f64::NEG_INFINITY
        })?;
    }
    if wanted("offscript:js", "local_period_end") {
        linker.func_wrap("offscript:js", "local_period_end", |_time: f64| -> f64 {
            f64::INFINITY
        })?;
    }
    if wanted("offscript:js", "local_abbreviation") {
        linker.func_wrap(
            "offscript:js",
            "local_abbreviation",
            |_time: f64| -> i64 { UTC_ABBREV },
        )?;
    }
    if wanted("offscript:js", "local_zone_push") {
        linker.func_wrap(
            "offscript:js",
            "local_zone_push",
            |mut caller: Caller<'_, UnikernelHostState>, code: f64| -> f64 {
                let pending = &mut caller.data_mut().zone_pending;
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
                let name = core::mem::take(&mut caller.data_mut().zone_pending);
                if name.eq_ignore_ascii_case("UTC") {
                    1.0
                } else {
                    0.0
                }
            },
        )?;
    }

    // Standalone source & stack-trace stubs (matching `src/embedding.rs` & `src/stack_traces.rs`).
    if wanted("offscript:js", "script_source") {
        linker.func_wrap(
            "offscript:js",
            "script_source",
            |_: i32, _: i32, _: i32, _: i32, _: i32, _: i32| -> i32 { -1 },
        )?;
    }
    if wanted("offscript:js", "stack_capture") {
        linker.func_wrap(
            "offscript:js",
            "stack_capture",
            |_: i32, _: i32, _: i32, _: i32| -> i32 { -1 },
        )?;
    }
    if wanted("offscript:js", "stack_format") {
        linker.func_wrap(
            "offscript:js",
            "stack_format",
            |_: i32, _: i32, _: i32| -> i32 { 0 },
        )?;
    }

    // -----------------------------------------------------------------------
    // `offscript:engines` lazy `.cwasm` loader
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
    // `offscript:temporal` & `offscript:intl` minimal UTC stubs
    // -----------------------------------------------------------------------
    if wanted("offscript:temporal", "tz_get") {
        linker.func_wrap("offscript:temporal", "tz_get", |_: i32, _: i32| -> i32 {
            -1
        })?;
    }
    if wanted("offscript:temporal", "tz_name") {
        linker.func_wrap(
            "offscript:temporal",
            "tz_name",
            |_: i32, _: i32, _: i32| -> i32 { -1 },
        )?;
    }
    if wanted("offscript:temporal", "tz_primary") {
        linker.func_wrap("offscript:temporal", "tz_primary", |_: i32| -> i32 { -1 })?;
    }
    if wanted("offscript:temporal", "tz_offset") {
        linker.func_wrap("offscript:temporal", "tz_offset", |_: i32, _: i64| -> i32 {
            0
        })?;
    }
    if wanted("offscript:temporal", "tz_candidates") {
        linker.func_wrap(
            "offscript:temporal",
            "tz_candidates",
            |_: i32, _: i64, _: i32| -> i32 { 0 },
        )?;
    }
    if wanted("offscript:temporal", "tz_transition") {
        linker.func_wrap(
            "offscript:temporal",
            "tz_transition",
            |_: i32, _: i64, _: i32, _: i32| -> i32 { 0 },
        )?;
    }
    if wanted("offscript:temporal", "now_ns") {
        linker.func_wrap(
            "offscript:temporal",
            "now_ns",
            |mut caller: Caller<'_, UnikernelHostState>| -> i64 { caller.data_mut().now_ns() },
        )?;
    }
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
    if wanted("offscript:temporal", "system_time_zone") {
        linker.func_wrap(
            "offscript:temporal",
            "system_time_zone",
            |mut caller: Caller<'_, UnikernelHostState>, out: i32, capacity: i32| -> Result<i32> {
                let utc = b"UTC";
                if capacity >= utc.len() as i32
                    && let Some(mem) = caller.get_export("memory").and_then(Extern::into_memory)
                {
                    mem.write(&mut caller, out as u32 as usize, utc)?;
                }
                Ok(utc.len() as i32)
            },
        )?;
    }

    if wanted("offscript:intl", "data_len") {
        linker.func_wrap(
            "offscript:intl",
            "data_len",
            |_: i32, _: i32, _: i32, _: i32| -> i32 { -1 },
        )?;
    }
    if wanted("offscript:intl", "data_read") {
        linker.func_wrap("offscript:intl", "data_read", |_: i32| {})?;
    }
    if wanted("offscript:intl", "data_checksum") {
        linker.func_wrap("offscript:intl", "data_checksum", |_: i32| -> i32 { 0 })?;
    }
    if wanted("offscript:intl", "locale_op") {
        linker.func_wrap(
            "offscript:intl",
            "locale_op",
            |_: i32, _: i32, _: i32, _: i32, _: i32| -> i32 { -1 },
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
        Ok(Some(Self {
            make_string,
            units_pre,
            module_host,
            str_len,
            str_code,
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
        let req_str = match made[0] {
            wasmtime::Val::AnyRef(Some(s)) => s,
            _ => bail!("fs_string_from_units returned null"),
        };
        let resp = self.module_host.call(&mut scope, (100, Some(req_str)))?;
        if let Some(val) = resp {
            let len = self.str_len.call(&mut scope, Some(val))?.max(0) as usize;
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
