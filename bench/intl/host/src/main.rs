//! Prototype of host-provided Intl data (docs/intl.md, "Host-provided data").
//!
//! `intl-host --compile MODULE...` reports Wasmtime compile times instead,
//! and `intl-host --datetime MODULE` runs a `baked,datetime` probe.
//!
//! `intl-host BUFFER.wasm [BAKED.wasm]` loads the probe built with
//! `buffer,decimal` (and optionally with `baked,decimal` for comparison),
//! formats numbers in several locales, and prints JSON with the outputs, the
//! data requests, timings and memory.
//!
//! The host answers `ferroscript:intl.data_len(marker, id, len, flags)` and
//! `data_read(dst)` from ICU4X compiled data linked into this binary. Locale
//! fallback happens here, so the guest links neither fallback code nor
//! fallback data. A payload is encoded once per (marker, identifier) and kept
//! (a production host would serve the slices of a postcard blob instead,
//! which needs no encoding; see the doc), so later requests cost a hash
//! lookup and one copy into the guest's memory.

use anyhow::{Context, Result, anyhow};
use icu_decimal::provider::{Baked, DecimalDigitsV1, DecimalSymbolsV1};
use icu_provider::prelude::*;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};
use wasmtime::{Caller, Engine, Instance, Linker, Memory, Module, Store, TypedFunc};

fn hash(info: DataMarkerInfo) -> u32 {
    u32::from_le_bytes(info.id.hashed().to_bytes())
}

fn varint(out: &mut Vec<u8>, mut value: usize) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// The postcard encodings of the two markers `DecimalFormatter` loads, written
/// by hand because ICU4X derives `Serialize` only with its `datagen` feature,
/// whose `databake` dependency is not in the offline cache. Zero-copy fields
/// (`VarZeroCow`) are their bytes with a length prefix.
fn encode_symbols(symbols: &icu_decimal::provider::DecimalSymbols) -> Vec<u8> {
    let strings = symbols.strings.as_bytes();
    let mut out = Vec::with_capacity(strings.len() + 5);
    varint(&mut out, strings.len());
    out.extend_from_slice(strings);
    let g = symbols.grouping_sizes;
    out.extend_from_slice(&[g.primary, g.secondary, g.min_grouping]);
    out
}

fn encode_digits(digits: &[char; 10]) -> Vec<u8> {
    let mut out = Vec::with_capacity(40);
    for c in digits {
        let mut buf = [0; 4];
        let s = c.encode_utf8(&mut buf);
        varint(&mut out, s.len());
        out.extend_from_slice(s.as_bytes());
    }
    out
}

#[derive(Default, Debug, Clone)]
struct Stats {
    requests: u64,
    encoded: u64,
    not_found: u64,
    bytes: u64,
    lookup: Duration,
    read: Duration,
    encode: Duration,
}

#[derive(Default)]
struct Host {
    /// Encoded payloads by (marker, identifier); `None` remembers a miss.
    payloads: HashMap<(u32, Box<str>), Option<Rc<[u8]>>>,
    pending: Option<Rc<[u8]>>,
    stats: Stats,
    log: Vec<(String, String, usize)>,
    logging: bool,
}

impl Host {
    fn lookup(&mut self, marker: u32, id: &str, prefix: bool) -> i32 {
        self.stats.requests += 1;
        let key = (marker, Box::<str>::from(id));
        let entry = match self.payloads.get(&key) {
            Some(entry) => entry.clone(),
            None => {
                let start = Instant::now();
                let encoded = match encode(marker, id, prefix) {
                    Ok(bytes) => Some(Rc::<[u8]>::from(bytes)),
                    Err(-1) => {
                        self.pending = None;
                        return -1;
                    }
                    Err(_) => None,
                };
                self.stats.encode += start.elapsed();
                self.stats.encoded += 1;
                self.payloads.insert(key, encoded.clone());
                encoded
            }
        };
        if self.logging {
            let name = if marker == hash(DecimalSymbolsV1::INFO) { "DecimalSymbolsV1" } else { "DecimalDigitsV1" };
            self.log.push((name.into(), id.replace('\x1e', "/"), entry.as_ref().map_or(0, |b| b.len())));
        }
        match entry {
            Some(bytes) => {
                let len = bytes.len() as i32;
                self.stats.bytes += bytes.len() as u64;
                self.pending = Some(bytes);
                len
            }
            None => {
                self.stats.not_found += 1;
                self.pending = None;
                -2
            }
        }
    }
}

/// Look up one payload in the compiled data, with ICU4X's locale fallback.
fn encode(marker: u32, id: &str, prefix: bool) -> Result<Vec<u8>, i32> {
    let (locale, attributes) = id.split_once('\x1e').unwrap_or((id, ""));
    let locale: DataLocale = locale.parse().map_err(|_| -2)?;
    let attributes = DataMarkerAttributes::try_from_str(attributes).map_err(|_| -2)?;
    let mut metadata = DataRequestMetadata::default();
    metadata.attributes_prefix_match = prefix;
    metadata.silent = true;
    let req = DataRequest {
        id: DataIdentifierBorrowed::for_marker_attributes_and_locale(attributes, &locale),
        metadata,
    };
    if marker == hash(DecimalSymbolsV1::INFO) {
        let response: DataResponse<DecimalSymbolsV1> = Baked.load(req).map_err(|_| -2)?;
        Ok(encode_symbols(response.payload.get()))
    } else if marker == hash(DecimalDigitsV1::INFO) {
        let response: DataResponse<DecimalDigitsV1> = Baked.load(req).map_err(|_| -2)?;
        Ok(encode_digits(response.payload.get()))
    } else {
        Err(-1)
    }
}

fn memory(caller: &mut Caller<'_, Host>) -> Memory {
    caller.get_export("memory").and_then(|e| e.into_memory()).expect("guest memory")
}

struct Guest {
    store: Store<Host>,
    memory: Memory,
    input: TypedFunc<i32, i32>,
    output: TypedFunc<(), i32>,
    decimal: TypedFunc<(i32, i32), i32>,
    cached: TypedFunc<(i32, i32), i32>,
    clear: TypedFunc<(), ()>,
}

impl Guest {
    fn new(engine: &Engine, module: &Module) -> Result<(Self, Duration)> {
        let mut linker = Linker::new(engine);
        linker.func_wrap(
            "ferroscript:intl",
            "data_len",
            |mut caller: Caller<'_, Host>, marker: i32, id: i32, len: i32, flags: i32| -> i32 {
                let start = Instant::now();
                let memory = memory(&mut caller);
                let (data, host) = memory.data_and_store_mut(&mut caller);
                let id = &data[id as u32 as usize..][..len as u32 as usize];
                let id = std::str::from_utf8(id).unwrap_or("");
                let result = host.lookup(marker as u32, id, flags & 1 != 0);
                host.stats.lookup += start.elapsed();
                result
            },
        )?;
        linker.func_wrap("ferroscript:intl", "data_read", |mut caller: Caller<'_, Host>, dst: i32| {
            let start = Instant::now();
            let memory = memory(&mut caller);
            let (data, host) = memory.data_and_store_mut(&mut caller);
            if let Some(bytes) = host.pending.take() {
                data[dst as u32 as usize..][..bytes.len()].copy_from_slice(&bytes);
            }
            host.stats.read += start.elapsed();
        })?;
        let mut store = Store::new(engine, Host::default());
        let start = Instant::now();
        let instance: Instance = linker.instantiate(&mut store, module)?;
        let instantiate = start.elapsed();
        let memory = instance.get_memory(&mut store, "memory").context("memory export")?;
        let input = instance.get_typed_func(&mut store, "intl_input")?;
        let output = instance.get_typed_func(&mut store, "intl_output")?;
        let decimal = instance.get_typed_func(&mut store, "intl_decimal")?;
        let cached = instance.get_typed_func(&mut store, "intl_decimal_cached")?;
        let clear = instance.get_typed_func(&mut store, "intl_cache_clear")?;
        Ok((Guest { store, memory, input, output, decimal, cached, clear }, instantiate))
    }

    fn put(&mut self, locale: &str, digits: &str) -> Result<(i32, i32)> {
        let total = locale.len() + digits.len();
        let ptr = self.input.call(&mut self.store, total as i32)? as u32 as usize;
        let data = self.memory.data_mut(&mut self.store);
        data[ptr..ptr + locale.len()].copy_from_slice(locale.as_bytes());
        data[ptr + locale.len()..ptr + total].copy_from_slice(digits.as_bytes());
        Ok((locale.len() as i32, total as i32))
    }

    fn result(&mut self, len: i32) -> Result<String> {
        if len < 0 {
            return Err(anyhow!("guest error {len}"));
        }
        let ptr = self.output.call(&mut self.store, ())? as u32 as usize;
        let data = self.memory.data(&self.store);
        Ok(String::from_utf8_lossy(&data[ptr..ptr + len as usize]).into_owned())
    }

    fn format(&mut self, locale: &str, digits: &str, cached: bool) -> Result<String> {
        let (l, t) = self.put(locale, digits)?;
        let f = if cached { self.cached.clone() } else { self.decimal.clone() };
        let len = f.call(&mut self.store, (l, t))?;
        self.result(len)
    }

    fn memory_bytes(&self) -> usize {
        self.memory.data_size(&self.store)
    }
}

/// Best of `rounds` runs of `iterations` calls, in nanoseconds per call.
fn time(rounds: usize, iterations: usize, mut f: impl FnMut() -> Result<()>) -> Result<f64> {
    let mut best = f64::MAX;
    for _ in 0..rounds {
        let start = Instant::now();
        for _ in 0..iterations {
            f()?;
        }
        best = best.min(start.elapsed().as_nanos() as f64 / iterations as f64);
    }
    Ok(best)
}

fn stats_json(stats: &Stats) -> serde_json::Value {
    let per = |d: Duration, n: u64| if n == 0 { 0.0 } else { d.as_nanos() as f64 / n as f64 };
    serde_json::json!({
        "requests": stats.requests,
        "encoded": stats.encoded,
        "not_found": stats.not_found,
        "bytes_copied": stats.bytes,
        "data_len_ns_per_request": per(stats.lookup, stats.requests),
        "data_read_ns_per_request": per(stats.read, stats.requests - stats.not_found),
        "encode_ns_per_first_request": per(stats.encode, stats.encoded),
    })
}

const LOCALES: &[&str] = &["en-US", "ja", "pl", "de", "fr", "ar", "ar-EG", "hi-IN", "en-u-nu-thai", "xx"];
const NUMBER: &str = "-1234567.891";

/// Locales to cycle through for the cache-bound check (more than the guest's
/// eight cached formatters and 32 cached payloads).
const MANY: &[&str] = &[
    "en", "en-GB", "es", "fr", "de", "it", "pt", "nl", "sv", "da", "nb", "fi", "pl", "cs", "ru", "uk", "tr",
    "el", "he", "ar", "fa", "hi", "bn", "th", "vi", "id", "ja", "ko", "zh", "zh-Hant", "sk", "hu", "ro",
    "bg", "hr", "sr", "ms", "ta", "te", "mr",
];

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().map(String::as_str) == Some("--compile") {
        // `intl-host --compile MODULE...`: best of five Module::new times.
        let engine = Engine::default();
        let mut report = serde_json::Map::new();
        for path in args.skip(1) {
            let bytes = std::fs::read(&path)?;
            let mut best = f64::MAX;
            for _ in 0..5 {
                let start = Instant::now();
                Module::new(&engine, &bytes)?;
                best = best.min(start.elapsed().as_secs_f64() * 1e3);
            }
            report.insert(path, serde_json::json!({"bytes": bytes.len(), "compile_ms": best}));
        }
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    if args.peek().map(String::as_str) == Some("--datetime") {
        // `intl-host --datetime MODULE`: a probe built with `baked,datetime`
        // formats a date and time in several locales (a new formatter per
        // call, as the probe's entry point constructs one).
        args.next();
        let path = args.next().context("--datetime MODULE")?;
        return datetime(&path);
    }
    let buffer_path = args.next().context("usage: intl-host BUFFER.wasm [BAKED.wasm] | --compile MODULE... | --datetime MODULE")?;
    let baked_path = args.next();
    let engine = Engine::default();
    let mut report = serde_json::Map::new();

    // --- Host-provided data -------------------------------------------------
    let bytes = std::fs::read(&buffer_path)?;
    let start = Instant::now();
    let module = Module::new(&engine, &bytes)?;
    let compile = start.elapsed();
    let (mut guest, instantiate) = Guest::new(&engine, &module)?;
    let memory_initial = guest.memory_bytes();

    guest.store.data_mut().logging = true;
    let mut outputs = serde_json::Map::new();
    for locale in LOCALES {
        let value = guest.format(locale, NUMBER, true).unwrap_or_else(|e| e.to_string());
        outputs.insert(locale.to_string(), value.into());
    }
    guest.store.data_mut().logging = false;
    let log: Vec<_> = guest
        .store
        .data()
        .log
        .iter()
        .map(|(m, id, n)| serde_json::json!([m, id, n]))
        .collect();
    let memory_after_locales = guest.memory_bytes();

    // Cold: no cached formatter and no cached payload, so each call makes two
    // host requests (served from the host's encoded payloads after the first),
    // deserializes both payloads and formats.
    guest.store.data_mut().stats = Stats::default();
    let cold = time(5, 2000, || {
        guest.clear.call(&mut guest.store, ())?;
        guest.format("ja", NUMBER, true).map(drop)
    })?;
    let cold_stats = guest.store.data().stats.clone();
    // A new formatter from payloads the guest has cached: deserialization only.
    let new_formatter = time(5, 20000, || guest.format("ja", NUMBER, false).map(drop))?;
    // A cached formatter: formatting only.
    let cached = time(5, 100000, || guest.format("ja", NUMBER, true).map(drop))?;
    let clear_only = time(5, 20000, || Ok(guest.clear.call(&mut guest.store, ())?))?;

    // Cycle through more locales than the caches hold.
    guest.store.data_mut().stats = Stats::default();
    for _ in 0..3 {
        for locale in MANY {
            guest.format(locale, NUMBER, true)?;
        }
    }
    let cycle_stats = guest.store.data().stats.clone();
    let host_payloads: usize = guest.store.data().payloads.values().flatten().map(|b| b.len()).sum();
    report.insert(
        "buffer".into(),
        serde_json::json!({
            "module_bytes": bytes.len(),
            "module_compile_ms": compile.as_secs_f64() * 1e3,
            "instantiate_us": instantiate.as_secs_f64() * 1e6,
            "memory_initial_bytes": memory_initial,
            "memory_after_locales_bytes": memory_after_locales,
            "memory_after_cycling_40_locales_bytes": guest.memory_bytes(),
            "outputs": outputs,
            "requests": log,
            "ns_cold_construct_and_format": cold,
            "ns_cache_clear_only": clear_only,
            "ns_new_formatter_cached_payloads": new_formatter,
            "ns_cached_formatter": cached,
            "cold_stats": stats_json(&cold_stats),
            "cycle_stats": stats_json(&cycle_stats),
            "host_encoded_payload_bytes": host_payloads,
            "host_encoded_payloads": guest.store.data().payloads.len(),
        }),
    );

    // --- Compiled data inside the guest, for comparison ----------------------
    if let Some(path) = baked_path {
        let bytes = std::fs::read(&path)?;
        let start = Instant::now();
        let module = Module::new(&engine, &bytes)?;
        let compile = start.elapsed();
        let (mut guest, instantiate) = Guest::new(&engine, &module)?;
        let memory_initial = guest.memory_bytes();
        let mut outputs = serde_json::Map::new();
        for locale in LOCALES {
            let value = guest.format(locale, NUMBER, true).unwrap_or_else(|e| e.to_string());
            outputs.insert(locale.to_string(), value.into());
        }
        let new_formatter = time(5, 20000, || guest.format("ja", NUMBER, false).map(drop))?;
        let cached = time(5, 100000, || guest.format("ja", NUMBER, true).map(drop))?;
        report.insert(
            "baked".into(),
            serde_json::json!({
                "module_bytes": bytes.len(),
                "module_compile_ms": compile.as_secs_f64() * 1e3,
                "instantiate_us": instantiate.as_secs_f64() * 1e6,
                "memory_initial_bytes": memory_initial,
                "memory_after_locales_bytes": guest.memory_bytes(),
                "outputs": outputs,
                "ns_new_formatter": new_formatter,
                "ns_cached_formatter": cached,
            }),
        );
    }
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn datetime(path: &str) -> Result<()> {
    let engine = Engine::default();
    let module = Module::new(&engine, std::fs::read(path)?)?;
    let mut linker: Linker<()> = Linker::new(&engine);
    linker.func_wrap("ferroscript:intl", "data_len", |_: i32, _: i32, _: i32, _: i32| -> i32 { -1 })?;
    linker.func_wrap("ferroscript:intl", "data_read", |_: i32| {})?;
    let mut store = Store::new(&engine, ());
    let instance = linker.instantiate(&mut store, &module)?;
    let memory = instance.get_memory(&mut store, "memory").context("memory")?;
    let input: TypedFunc<i32, i32> = instance.get_typed_func(&mut store, "intl_input")?;
    let output: TypedFunc<(), i32> = instance.get_typed_func(&mut store, "intl_output")?;
    let format: TypedFunc<(i32, i32, u32, u32, u32, u32, u32), i32> =
        instance.get_typed_func(&mut store, "intl_datetime")?;
    let initial = memory.data_size(&store);
    let call = |store: &mut Store<()>, locale: &str| -> Result<String> {
        let ptr = input.call(&mut *store, locale.len() as i32)? as u32 as usize;
        memory.data_mut(&mut *store)[ptr..ptr + locale.len()].copy_from_slice(locale.as_bytes());
        // Medium length, year-month-day, with hour and minute.
        let len = format.call(&mut *store, (locale.len() as i32, 2025, 10, 30, 14, 5, 1 | 16))?;
        if len < 0 {
            return Ok(format!("error {len}"));
        }
        let ptr = output.call(&mut *store, ())? as u32 as usize;
        Ok(String::from_utf8_lossy(&memory.data(&*store)[ptr..ptr + len as usize]).into_owned())
    };
    let mut outputs = serde_json::Map::new();
    for locale in ["en-US", "ja-JP", "pl-PL", "ar-EG", "ru-RU", "th-TH", "ja-JP-u-ca-japanese", "de-DE"] {
        outputs.insert(locale.into(), call(&mut store, locale)?.into());
    }
    let ns = time(5, 2000, || call(&mut store, "ja-JP").map(drop))?;
    let report = serde_json::json!({
        "outputs": outputs,
        "ns_construct_and_format": ns,
        "memory_initial_bytes": initial,
        "memory_after_bytes": memory.data_size(&store),
    });
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
