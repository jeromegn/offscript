//! Imports for the fixed interpreter. Never fill missing imports from the
//! general host or WASI. A change to the runtime ABI must be reviewed here.

use super::{ExecutionLimits, limits::Budget};
use crate::host::{Sentinel, WeakDeaths};
use rand::{Rng, SeedableRng, rngs::StdRng};
use std::sync::Arc;
use wasmtime::{AnyRef, Caller, Engine, ExternRef, Linker, Memory, Result, Rooted};

pub(in crate::sandbox) struct Host {
    pub(in crate::sandbox) program_slot: Option<Arc<super::Permit>>,
    pub(in crate::sandbox) dynamic: Option<Box<crate::sandbox::published::Dynamic>>,
    pub(in crate::sandbox) budget: Budget,
    pub(super) output: Vec<u8>,
    pub(super) message_units: usize,
    console_bytes: usize,
    source: Arc<str>,
    identity: u64,
    units: Option<SourceUnits>,
    random: Option<Box<StdRng>>,
    weak: Option<Arc<WeakDeaths>>,
    weak_limit: usize,
}

enum SourceUnits {
    Ascii,
    Wide(Vec<u16>),
}

impl Host {
    pub(in crate::sandbox) fn new(
        limits: &ExecutionLimits,
        source: Arc<str>,
        identity: u64,
    ) -> Self {
        Self {
            program_slot: None,
            dynamic: None,
            budget: Budget::new(limits),
            output: Vec::new(),
            message_units: limits.message_units,
            console_bytes: limits.console_bytes,
            source,
            identity,
            units: None,
            random: None,
            weak: None,
            weak_limit: limits.weak_records,
        }
    }

    pub(super) fn begin_turn(&mut self) {
        self.budget.begin_turn();
        self.output.clear();
        if let Some(dynamic) = &mut self.dynamic {
            dynamic.begin_turn();
        }
    }

    // A sentinel releases its slot on delivery. Wasmtime provides no drop
    // callback for WeakRef guards or weak-table publications, so count both
    // conservatively until store teardown. This also bounds queued notices
    // independently of guest GC and the per-turn host work limit.
    fn reserve_weak(&mut self) -> Result<&Arc<WeakDeaths>> {
        let weak = self.weak.get_or_insert_with(Arc::default);
        if !weak.reserve(self.weak_limit) {
            return Err(self.budget.deny_weak_records());
        }
        Ok(weak)
    }

    // Function.prototype.toString may ask for a function in several chunks.
    // Never consult a process-wide source registry. Scan only on the first
    // request and keep the shared UTF-8 representation for ASCII programs.
    fn copy_source(
        &mut self,
        identity: u64,
        length: usize,
        start: usize,
        out: &mut [u8],
    ) -> Result<bool> {
        self.budget.charge(out.len())?;
        let Some(end) = start.checked_add(out.len() / 2) else {
            return Ok(false);
        };
        if identity != self.identity {
            let Some(units) = self
                .dynamic
                .as_ref()
                .and_then(|d| d.source(identity, length))
                .and_then(|u| u.get(start..end))
            else {
                return Ok(false);
            };
            for (pair, unit) in out.chunks_exact_mut(2).zip(units) {
                pair.copy_from_slice(&unit.to_le_bytes());
            }
            return Ok(true);
        }
        if end > length || length > self.source.len() {
            return Ok(false);
        }
        if self.units.is_none() {
            self.budget.charge(self.source.len())?;
            self.units = Some(if self.source.is_ascii() {
                SourceUnits::Ascii
            } else {
                // Every UTF-8 byte contributes at most one UTF-16 unit.
                self.budget.charge(self.source.len().saturating_mul(2))?;
                let mut wide = Vec::new();
                wide.try_reserve_exact(self.source.len())
                    .map_err(|_| wasmtime::format_err!("source allocation failed"))?;
                wide.extend(self.source.encode_utf16());
                SourceUnits::Wide(wide)
            });
        }
        let pairs = out.chunks_exact_mut(2);
        match &self.units {
            Some(SourceUnits::Ascii) if length == self.source.len() => {
                for (pair, &b) in pairs.zip(&self.source.as_bytes()[start..end]) {
                    pair.copy_from_slice(&[b, 0]);
                }
            }
            Some(SourceUnits::Wide(units)) if length == units.len() => {
                for (pair, unit) in pairs.zip(&units[start..end]) {
                    pair.copy_from_slice(&unit.to_le_bytes());
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    // Only the two console descriptors exist. Bill the complete request even
    // after capture fills up, and report all bytes consumed to the guest.
    fn write(
        &mut self,
        data: &mut [u8],
        fd: i32,
        iovs: u32,
        count: u32,
        written: u32,
    ) -> Result<()> {
        wasmtime::ensure!(
            matches!(fd, 1 | 2) && count <= 1024,
            "invalid console write"
        );
        let size = count as usize * 8;
        self.budget.charge(size + 4)?;
        let vectors = data
            .get(iovs as usize..)
            .and_then(|v| v.get(..size))
            .ok_or_else(|| wasmtime::format_err!("invalid console vectors"))?;
        let mut total = 0u32;
        for entry in vectors.chunks_exact(8) {
            let at = u32::from_le_bytes(entry[..4].try_into().unwrap()) as usize;
            let n = u32::from_le_bytes(entry[4..].try_into().unwrap());
            total = total
                .checked_add(n)
                .ok_or_else(|| wasmtime::format_err!("console write overflow"))?;
            let bytes = data
                .get(at..)
                .and_then(|v| v.get(..n as usize))
                .ok_or_else(|| wasmtime::format_err!("invalid console buffer"))?;
            self.budget.charge(bytes.len())?;
            let len = self.output.len();
            let keep = bytes.len().min(self.console_bytes - len);
            if len + keep > self.output.capacity() {
                let capacity = self
                    .output
                    .capacity()
                    .saturating_mul(2)
                    .max(64)
                    .max(len + keep)
                    .min(self.console_bytes);
                self.output
                    .try_reserve_exact(capacity - len)
                    .map_err(|_| wasmtime::format_err!("console allocation failed"))?;
            }
            self.output.extend_from_slice(&bytes[..keep]);
        }
        data.get_mut(written as usize..)
            .and_then(|v| v.get_mut(..4))
            .ok_or_else(|| wasmtime::format_err!("invalid console result"))?
            .copy_from_slice(&total.to_le_bytes());
        Ok(())
    }
}

fn memory(caller: &mut Caller<'_, Host>) -> Result<Memory> {
    caller
        .get_cached_export(export_key!("memory"))
        .and_then(|e| e.into_memory())
        .ok_or_else(|| wasmtime::format_err!("missing interpreter memory"))
}

fn script_source(
    mut caller: Caller<'_, Host>,
    low: u32,
    high: u32,
    length: u32,
    start: u32,
    at: u32,
    count: u32,
) -> Result<i32> {
    let identity = u64::from(low) | (u64::from(high) << 32);
    let (data, host) = memory(&mut caller)?.data_and_store_mut(&mut caller);
    let Some(out) = (count as usize)
        .checked_mul(2)
        .and_then(|n| data.get_mut(at as usize..)?.get_mut(..n))
    else {
        return Ok(-1);
    };
    Ok(
        if host.copy_source(identity, length as usize, start as usize, out)? {
            count as i32
        } else {
            -1
        },
    )
}

fn fd_write(
    mut caller: Caller<'_, Host>,
    fd: i32,
    iovs: u32,
    count: u32,
    written: u32,
) -> Result<i32> {
    let (data, host) = memory(&mut caller)?.data_and_store_mut(&mut caller);
    host.write(data, fd, iovs, count, written)?;
    Ok(0)
}

fn weak_ref(
    mut caller: Caller<'_, Host>,
    op: i32,
    value: Option<Rooted<AnyRef>>,
) -> Result<Option<Rooted<AnyRef>>> {
    use wasmtime::offscript;
    caller.data_mut().budget.charge(1)?;
    match op {
        0 | 3 => {
            let target = value.ok_or_else(|| wasmtime::format_err!("missing WeakRef target"))?;
            caller.data_mut().reserve_weak()?;
            Ok(Some(offscript::weak_ref_new(&mut caller, target, op == 3)?))
        }
        1 => {
            let guard = value.ok_or_else(|| wasmtime::format_err!("missing WeakRef guard"))?;
            offscript::weak_ref_get(&mut caller, guard)
        }
        2 => {
            offscript::clear_kept_objects(&mut caller);
            Ok(None)
        }
        _ => wasmtime::bail!("unknown WeakRef operation"),
    }
}

fn sentinel(
    mut caller: Caller<'_, Host>,
    kind: i32,
    id: f64,
    order: f64,
) -> Result<Option<Rooted<AnyRef>>> {
    // Single realm. Bound the map of death queues independently of input.
    wasmtime::ensure!((-3..=1).contains(&kind), "unknown weak record kind");
    caller.data_mut().budget.charge(size_of::<Sentinel>())?;
    let deaths = caller.data_mut().reserve_weak()?.clone();
    let record = Sentinel {
        kind,
        id: id as u64,
        order: order as u64,
        deaths,
    };
    let reference = ExternRef::new(&mut caller, record)?;
    Ok(Some(AnyRef::convert_extern(&mut caller, reference)?))
}

fn link_weak(linker: &mut Linker<Host>) -> Result<()> {
    linker.func_wrap("offscript:weak", "ref", weak_ref)?;
    linker.func_wrap("offscript:weak", "sentinel", sentinel)?;
    wasmtime::offscript::link_weak_table_publisher(linker, false, |host| {
        host.budget.charge(1)?;
        host.reserve_weak()?;
        Ok(())
    })?;
    linker.func_wrap(
        "offscript:weak",
        "pop_slot",
        |mut caller: Caller<'_, Host>| -> Result<i32> {
            caller.data_mut().budget.charge(1)?;
            Ok(caller
                .data()
                .weak
                .as_ref()
                .and_then(|w| w.pop_slot())
                .map_or(-1, |v| v as i32))
        },
    )?;
    linker.func_wrap(
        "offscript:weak",
        "pop_cell",
        |mut caller: Caller<'_, Host>, kind: i32| -> Result<f64> {
            caller.data_mut().budget.charge(1)?;
            // Return linear runs unchanged so the guest zeroes them before reuse.
            Ok(caller
                .data()
                .weak
                .as_ref()
                .and_then(|w| w.pop_cell(kind))
                .map_or(-1.0, |v| v as f64))
        },
    )?;
    linker.func_wrap(
        "offscript:weak",
        "collect",
        |mut caller: Caller<'_, Host>| -> Result<()> {
            let bytes = caller.gc_heap_capacity();
            caller.data_mut().budget.charge(bytes)?;
            caller.gc(None)
        },
    )?;
    Ok(())
}

pub(in crate::sandbox) fn linker(engine: &Engine) -> anyhow::Result<Linker<Host>> {
    let mut linker = Linker::new(engine);
    install(&mut linker).map_err(super::error)?;
    Ok(linker)
}

fn install(linker: &mut Linker<Host>) -> Result<()> {
    linker.func_wrap("wasi_snapshot_preview1", "fd_write", fd_write)?;
    linker.func_wrap("offscript:js", "script_source", script_source)?;
    link_weak(linker)?;

    // Fixed-cost calls also consume one unit of host work. No host stack,
    // clock, time zone database or entropy source is exposed to the guest.
    macro_rules! fixed {
        ($name:literal, ($($arg:ident : $ty:ty),*) -> $result:ty, $value:expr) => {
            linker.func_wrap("offscript:js", $name,
                |mut caller: Caller<'_, Host>, $($arg: $ty),*| -> Result<$result> {
                    caller.data_mut().budget.charge(1)?;
                    Ok($value)
                })?;
        };
    }
    fixed!("stack_capture", (_a:i32, _b:i32, _c:i32, _d:i32) -> i32, -1);
    fixed!("stack_format", (_a:i32, _b:i32, _c:i32) -> i32, 0);
    fixed!("now", () -> f64, 0.0);
    fixed!("local_offset", (_t:f64) -> f64, 0.0);
    fixed!("local_period_start", (_t:f64) -> f64, f64::NEG_INFINITY);
    fixed!("local_period_end", (_t:f64) -> f64, f64::INFINITY);
    fixed!("local_abbreviation", (_t:f64) -> i64, 0x0300_0000_0043_5455); // UTC
    linker.func_wrap(
        "offscript:js",
        "random",
        |mut caller: Caller<'_, Host>| -> Result<f64> {
            let host = caller.data_mut();
            host.budget.charge(1)?;
            let seed = host.identity;
            Ok(host
                .random
                .get_or_insert_with(|| Box::new(StdRng::seed_from_u64(seed)))
                .r#gen())
        },
    )?;

    use crate::{javascript, musl_math};
    fixed!("log", (x:f64) -> f64, musl_math::log(x));
    fixed!("log2", (x:f64) -> f64, musl_math::log2(x));
    fixed!("log10", (x:f64) -> f64, libm::log10(x));
    fixed!("exp", (x:f64) -> f64, musl_math::exp(x));
    fixed!("cbrt", (x:f64) -> f64, musl_math::cbrt(x));
    fixed!("atan2", (y:f64, x:f64) -> f64, javascript::ecmascript_atan2(y, x));
    fixed!("sin", (x:f64) -> f64, libm::sin(x));
    fixed!("cos", (x:f64) -> f64, libm::cos(x));
    fixed!("tan", (x:f64) -> f64, libm::tan(x));
    fixed!("asin", (x:f64) -> f64, libm::asin(x));
    fixed!("acos", (x:f64) -> f64, libm::acos(x));
    fixed!("atan", (x:f64) -> f64, libm::atan(x));
    fixed!("expm1", (x:f64) -> f64, libm::expm1(x));
    fixed!("log1p", (x:f64) -> f64, libm::log1p(x));
    fixed!("sinh", (x:f64) -> f64, musl_math::sinh(x));
    fixed!("cosh", (x:f64) -> f64, musl_math::cosh(x));
    fixed!("tanh", (x:f64) -> f64, libm::tanh(x));
    fixed!("asinh", (x:f64) -> f64, musl_math::asinh(x));
    fixed!("acosh", (x:f64) -> f64, musl_math::acosh(x));
    fixed!("atanh", (x:f64) -> f64, libm::atanh(x));
    fixed!("pow", (x:f64, y:f64) -> f64, javascript::ecma_number_exponentiate(x, y));
    fixed!("hypot", (x:f64, y:f64) -> f64, musl_math::hypot(x, y));

    // These signatures are present even with web and dynamic engines off.
    // Trap if reached. There is deliberately no wildcard fallback.
    macro_rules! deny {
        ($module:literal, $name:literal, ($($ty:ty),*) -> $result:ty) => {
            linker.func_wrap($module, $name, |$(_: $ty),*| -> Result<$result> {
                wasmtime::bail!(concat!("unavailable in restricted sandbox: ", $module, ".", $name))
            })?;
        };
    }
    deny!("wasi_snapshot_preview1", "proc_exit", (i32) -> ());
    // The script entry point probes the empty task queue after draining
    // microtasks. No timer, handle or blocking poll is available.
    linker.func_wrap(
        "wasi:io/poll@0.2.1",
        "poll",
        |mut caller: Caller<'_, Host>, _: i32, count: i32, _: i32| -> Result<()> {
            wasmtime::ensure!(
                caller.data().budget.published && count == 0,
                "poll unsupported"
            );
            caller.data_mut().budget.charge(1)
        },
    )?;
    deny!("wasi:clocks/monotonic-clock@0.2.1", "subscribe-duration", (i64) -> i32);
    deny!("offscript:js", "local_zone_push", (f64) -> f64);
    deny!("offscript:js", "local_zone_select", () -> f64);
    deny!("offscript:temporal", "tz_get", (i32, i32) -> i32);
    deny!("offscript:temporal", "tz_name", (i32, i32, i32) -> i32);
    deny!("offscript:temporal", "tz_primary", (i32) -> i32);
    deny!("offscript:temporal", "tz_offset", (i32, i64) -> i32);
    deny!("offscript:temporal", "tz_candidates", (i32, i64, i32) -> i32);
    deny!("offscript:temporal", "tz_transition", (i32, i64, i32, i32) -> i32);
    deny!("offscript:temporal", "now_ns", () -> i64);
    deny!("offscript:temporal", "system_time_zone", (i32, i32) -> i32);
    deny!("offscript:intl", "data_len", (i32, i32, i32, i32) -> i32);
    deny!("offscript:intl", "data_read", (i32) -> ());
    deny!("offscript:intl", "data_checksum", (i32) -> i32);
    deny!("offscript:intl", "locale_op", (i32, i32, i32, i32, i32) -> i32);
    deny!("offscript:engines", "load", (i32) -> i32);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::restricted::LimitError;

    #[test]
    fn linker_has_no_ambient_fallback() {
        let engine = Engine::new(&crate::runtime_config()).unwrap();
        let linker = linker(&engine).unwrap();
        let host = Host::new(&ExecutionLimits::default(), "".into(), 0);
        let mut store = wasmtime::Store::new(&engine, host);
        // Adding an import requires an explicit review of this surface.
        assert_eq!(linker.iter(&mut store).count(), 56);
        for (module, name) in [
            ("wasi_snapshot_preview1", "path_open"),
            ("wasi_snapshot_preview1", "environ_get"),
            ("wasi_snapshot_preview1", "random_get"),
            ("offscript:fetch", "integrity"),
            ("offscript:js", "unknown"),
        ] {
            assert!(linker.get(&mut store, module, name).is_err());
        }
        let load = linker
            .get(&mut store, "offscript:engines", "load")
            .unwrap()
            .into_func()
            .unwrap()
            .typed::<i32, i32>(&store)
            .unwrap();
        let err = load.call(&mut store, 0).unwrap_err();
        assert!(format!("{err:#}").contains("offscript:engines.load"));
    }

    #[test]
    fn source_ranges_are_private_and_use_utf16_offsets() {
        let mut host = Host::new(&ExecutionLimits::default(), "A🌌B".into(), 42);
        let mut out = [0xff; 4];
        assert!(!host.copy_source(41, 4, 1, &mut out).unwrap());
        assert!(host.units.is_none());
        assert!(!host.copy_source(42, 4, usize::MAX, &mut out).unwrap());
        assert!(!host.copy_source(42, 6, 1, &mut out).unwrap());
        assert_eq!(out, [0xff; 4]);
        let before = host.budget.charged();
        assert!(host.copy_source(42, 4, 1, &mut out).unwrap());
        assert_eq!(out, [0x3c, 0xd8, 0x0c, 0xdf]);
        assert!(host.copy_source(42, 4, 3, &mut out[..2]).unwrap());
        assert_eq!(&out[..2], &[b'B', 0]);
        assert_eq!(host.budget.charged() - before, 6);
    }

    #[test]
    fn console_validates_vectors_and_charges_even_when_discarded() {
        let limits = ExecutionLimits {
            console_bytes: 3,
            host_bytes: 25,
            ..Default::default()
        };
        let mut host = Host::new(&limits, "".into(), 0);
        let mut data = [0; 25];
        for (i, field) in [20_u32, 2, 22, 3].into_iter().enumerate() {
            data[i * 4..][..4].copy_from_slice(&field.to_le_bytes());
        }
        data[20..].copy_from_slice(b"hello");
        host.write(&mut data, 2, 0, 2, 16).unwrap();
        assert_eq!(host.output, b"hel");
        assert_eq!(&data[16..20], &5u32.to_le_bytes());
        assert_eq!(host.budget.charged(), 25);
        assert!(host.write(&mut data, 1, 0, 1, 16).is_err());
        assert_eq!(host.budget.denied(), Some(LimitError::HostWork));

        host.budget.begin_turn();
        assert!(host.write(&mut data, 3, 0, 1, 16).is_err());
        assert!(host.write(&mut data, 1, u32::MAX, 1, 16).is_err());
        data[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(host.write(&mut data, 1, 0, 1, 16).is_err());
        assert_eq!(host.budget.denied(), None);
    }

    #[test]
    fn pending_deaths_keep_their_slot_across_turns_until_delivery() {
        let limits = ExecutionLimits {
            weak_records: 1,
            ..Default::default()
        };
        let mut host = Host::new(&limits, "".into(), 0);
        let deaths = host.reserve_weak().unwrap().clone();
        drop(Sentinel {
            kind: 0,
            id: 7,
            order: 0,
            deaths: deaths.clone(),
        });
        host.budget.begin_turn();
        assert!(host.reserve_weak().is_err());
        assert_eq!(host.budget.denied(), Some(LimitError::WeakRecords));
        assert_eq!(deaths.pop_slot(), Some(7));
        host.budget.begin_turn();
        assert!(host.reserve_weak().is_ok());
    }
}
