//! Measurement aid: compile a Wasm unit with Wasmtime as a host would, and
//! report the compile's CPU time, peak memory, native size and, optionally,
//! where the time went per function (docs/compile-time.md).
//!
//! ```sh
//! cargo run --release --example native_probe -- unit.wasm [native.cwasm]
//! ```
//!
//! `PROBE_CONFIG=bowser` (the default) matches Bowser's page engine
//! (`wasm_compiler::page_compiler`): epoch interruption without fuel, the quick
//! tier (`OptLevel::None`, backtracking allocator) through
//! `units::quick_module`. `PROBE_CONFIG=cli` is the CLI's program-unit
//! compile: `runtime_config()`, full optimization with inlining.
//! `PROBE_OPT=none|speed`, `PROBE_REGALLOC=backtracking|single_pass`,
//! `PROBE_FUEL=0|1`, `PROBE_EPOCH=0|1` and `PROBE_INLINING=0|1` override
//! single settings. `PROBE_GC_INITIAL_BYTES` matches the host heap configuration;
//! `PROBE_NATIVE_INPUT` inspects a trusted same-build serialized module instead
//! of recompiling the input Wasm. `PROBE_FUNCS=N` reports the N slowest functions and how
//! compile time is spread over function sizes, from Wasmtime's per-function
//! debug log.
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

struct Collector {
    rows: Mutex<Vec<(u32, Duration, bool)>>,
}

impl log::Log for Collector {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Debug
            && metadata.target().starts_with("wasmtime_internal_cranelift::compiler")
    }
    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let text = record.args().to_string();
        let (translated, marker) = if text.contains("` translated to CLIF in ") {
            (true, "` translated to CLIF in ")
        } else if text.contains("` compiled in ") {
            (false, "` compiled in ")
        } else {
            return;
        };
        let Some((symbol, time)) = text.split_once(marker) else { return };
        let Some(index) = symbol
            .split("::function[")
            .nth(1)
            .and_then(|rest| rest.split(']').next())
            .and_then(|n| n.parse::<u32>().ok())
        else {
            return;
        };
        let Some(duration) = parse_duration(time) else { return };
        self.rows.lock().unwrap().push((index, duration, translated));
    }
    fn flush(&self) {}
}

fn parse_duration(text: &str) -> Option<Duration> {
    let text = text.trim();
    let (number, scale) = if let Some(n) = text.strip_suffix("ns") {
        (n, 1e-9)
    } else if let Some(n) = text.strip_suffix("µs") {
        (n, 1e-6)
    } else if let Some(n) = text.strip_suffix("ms") {
        (n, 1e-3)
    } else if let Some(n) = text.strip_suffix('s') {
        (n, 1.0)
    } else {
        return None;
    };
    Some(Duration::from_secs_f64(number.parse::<f64>().ok()? * scale))
}

fn cpu_seconds() -> f64 {
    let mut usage = std::mem::MaybeUninit::<libc_rusage>::uninit();
    // SAFETY: getrusage fills the struct.
    unsafe { getrusage(0, usage.as_mut_ptr()) };
    let usage = unsafe { usage.assume_init() };
    let tv = |s: i64, us: i64| s as f64 + us as f64 * 1e-6;
    tv(usage.utime_sec, usage.utime_usec) + tv(usage.stime_sec, usage.stime_usec)
}

fn peak_mib() -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())
        })
        .map_or(0.0, |kib| kib / 1024.0)
}

#[repr(C)]
struct libc_rusage {
    utime_sec: i64,
    utime_usec: i64,
    stime_sec: i64,
    stime_usec: i64,
    rest: [i64; 14],
}

unsafe extern "C" {
    fn getrusage(who: i32, usage: *mut libc_rusage) -> i32;
}

fn flag(name: &str, default: bool) -> bool {
    std::env::var(name).map_or(default, |v| v != "0")
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let input = args.next().context("usage: native_probe unit.wasm [native.cwasm]")?;
    let output = args.next();
    let wasm = std::fs::read(&input)?;
    if let Ok(which) = std::env::var("PROBE_DUMP") {
        if which == "probes" {
            return probes(&wasm);
        }
        if which == "names" {
            for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
                if let wasmparser::Payload::CustomSection(section) = payload? {
                    if let wasmparser::KnownCustom::Name(reader) = section.as_known() {
                        for name in reader {
                            if let wasmparser::Name::Function(map) = name? {
                                for naming in map {
                                    let naming = naming?;
                                    println!("{} {}", naming.index, naming.name);
                                }
                            }
                        }
                    }
                }
            }
            return Ok(());
        }
        return dump(&wasm, &which);
    }
    let report_functions: usize = std::env::var("PROBE_FUNCS").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    static COLLECTOR: std::sync::OnceLock<Collector> = std::sync::OnceLock::new();
    if report_functions > 0 {
        let collector = COLLECTOR.get_or_init(|| Collector { rows: Mutex::new(Vec::new()) });
        log::set_logger(collector).ok();
        log::set_max_level(log::LevelFilter::Debug);
    }
    let bowser = std::env::var("PROBE_CONFIG").map_or(true, |v| v != "cli");
    let opt = match std::env::var("PROBE_OPT").as_deref() {
        Ok("none") => Some(wasmtime::OptLevel::None),
        Ok("speed") => Some(wasmtime::OptLevel::Speed),
        _ => None,
    };
    let regalloc = match std::env::var("PROBE_REGALLOC").as_deref() {
        Ok("single_pass") => wasmtime::RegallocAlgorithm::SinglePass,
        _ => wasmtime::RegallocAlgorithm::Backtracking,
    };
    let mut config = ferroscript::runtime_config();
    config
        .ferroscript_non_collecting_calls(flag("PROBE_NON_COLLECTING", true))
        .ferroscript_non_collecting_max_live(std::env::var("PROBE_NON_COLLECTING_MAX_LIVE").ok().and_then(|v| v.parse().ok()).unwrap_or(8))
        .consume_fuel(flag("PROBE_FUEL", false))
        .epoch_interruption(flag("PROBE_EPOCH", bowser))
        .compiler_inlining(if flag("PROBE_INLINING", !bowser) {
            wasmtime::Inlining::Yes
        } else {
            wasmtime::Inlining::No
        });
    if bowser {
        // Bowser's page engine (src/wasm_compiler.rs `config`, `page_compiler`).
        config
            .gc_heap_initial_size(1024 * 1024)
            .async_stack_size(8 * 1024 * 1024)
            .max_wasm_stack(4 * 1024 * 1024)
            .ferroscript_quick_compiler(Some((opt.unwrap_or(wasmtime::OptLevel::None), regalloc)));
    } else {
        config.cranelift_opt_level(opt.unwrap_or(wasmtime::OptLevel::Speed));
        config.cranelift_regalloc_algorithm(regalloc);
    }
    if let Ok(bytes) = std::env::var("PROBE_GC_INITIAL_BYTES") {
        config.gc_heap_initial_size(bytes.parse().context("PROBE_GC_INITIAL_BYTES")?);
    }
    if let Ok(dir) = std::env::var("PROBE_CLIF") {
        config.emit_clif(std::path::Path::new(&dir));
    }
    let engine = wasmtime::Engine::new(&config).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    let (cpu, wall, peak) = (cpu_seconds(), Instant::now(), peak_mib());
    let module = if let Some(path) = std::env::var_os("PROBE_NATIVE_INPUT") {
        // Measurement only: this must be an artifact produced by this same
        // trusted build, never an untrusted serialized module.
        unsafe { wasmtime::Module::deserialize_file(&engine, path) }
            .map_err(|e| anyhow::anyhow!("{e:#}"))?
    } else if bowser {
        ferroscript::units::quick_module(&engine, &wasm)?
    } else {
        wasmtime::Module::new(&engine, &wasm).map_err(|e| anyhow::anyhow!("{e:#}"))?
    };
    let (cpu, wall, peak_after) = (cpu_seconds() - cpu, wall.elapsed(), peak_mib());
    let native = module.serialize().map_err(|e| anyhow::anyhow!("{e:#}"))?;
    println!(
        "config={} wasm_bytes={} native_bytes={} ratio={:.2} wall_s={:.3} cpu_s={:.3} peak_mib_before={:.0} peak_mib={:.0}",
        if bowser { "bowser" } else { "cli" },
        wasm.len(),
        native.len(),
        native.len() as f64 / wasm.len() as f64,
        wall.as_secs_f64(),
        cpu,
        peak,
        peak_after
    );
    if let Some(output) = output {
        std::fs::write(output, &native)?;
    }
    if let Some(path) = std::env::var_os("PROBE_NATIVE_ROWS") {
        let mut sizes = Vec::new();
        let mut imported = 0;
        for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
            match payload? {
                wasmparser::Payload::ImportSection(reader) => {
                    for import in reader.into_imports() {
                        if matches!(import?.ty, wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)) { imported += 1; }
                    }
                }
                wasmparser::Payload::CodeSectionEntry(body) => sizes.push(body.get_binary_reader().bytes_remaining()),
                _ => {}
            }
        }
        let rows: Vec<_> = module.functions().map(|function| serde_json::json!({
            "index":function.index.as_u32(), "name":function.name, "native_bytes":function.len,
            "wasm_bytes":sizes[function.index.as_u32() as usize - imported],
        })).collect();
        std::fs::write(path, serde_json::to_vec(&serde_json::json!({"text_bytes":module.text().len(), "rows":rows}))?)?;
    }
    if report_functions > 0 {
        report(&wasm, &COLLECTOR.get().unwrap().rows.lock().unwrap(), report_functions)?;
    }
    Ok(())
}

fn report(wasm: &[u8], rows: &[(u32, Duration, bool)], top: usize) -> Result<()> {
    // Body sizes by module-wide function index.
    let mut imported = 0u32;
    let mut sizes = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload? {
            wasmparser::Payload::ImportSection(reader) => {
                for import in reader.into_imports() {
                    if matches!(import?.ty, wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)) {
                        imported += 1;
                    }
                }
            }
            wasmparser::Payload::CodeSectionEntry(body) => sizes.push((body.range().end - body.range().start) as usize),
            _ => {}
        }
    }
    let mut per: HashMap<u32, (Duration, Duration)> = HashMap::new();
    for &(index, time, translated) in rows {
        let entry = per.entry(index).or_default();
        if translated { entry.0 += time } else { entry.1 += time }
    }
    let size_of = |index: u32| sizes.get((index - imported.min(index)) as usize).copied().unwrap_or(0);
    let mut all: Vec<_> = per.iter().map(|(&i, &(t, c))| (i, t + c, t, size_of(i))).collect();
    all.sort_by(|a, b| b.1.cmp(&a.1));
    if let Ok(path) = std::env::var("PROBE_ROWS") {
        let text: String = all.iter().map(|(i, t, tr, size)| format!("{i} {size} {} {}\n", t.as_nanos(), tr.as_nanos())).collect();
        std::fs::write(path, text)?;
    }
    let total: Duration = all.iter().map(|r| r.1).sum();
    let translate: Duration = all.iter().map(|r| r.2).sum();
    println!(
        "functions={} total_compile_s={:.3} translate_s={:.3} (thread time, all workers)",
        all.len(),
        total.as_secs_f64(),
        translate.as_secs_f64()
    );
    println!("slowest:");
    for (index, time, translate, size) in all.iter().take(top) {
        println!(
            "  function[{index}] {:.1} ms (translate {:.1}) body {size} B, {:.2} us/B",
            time.as_secs_f64() * 1e3,
            translate.as_secs_f64() * 1e3,
            time.as_secs_f64() * 1e6 / (*size).max(1) as f64
        );
    }
    // By body size class.
    let classes = [0usize, 256, 1024, 4096, 16384, 65536, 262144, usize::MAX];
    println!("by body size: class, functions, bytes, seconds, share, us/B");
    for pair in classes.windows(2) {
        let rows: Vec<_> = all.iter().filter(|r| r.3 >= pair[0] && r.3 < pair[1]).collect();
        let bytes: usize = rows.iter().map(|r| r.3).sum();
        let time: Duration = rows.iter().map(|r| r.1).sum();
        println!(
            "  [{}, {}) {} {} {:.3} {:.1}% {:.2}",
            pair[0],
            if pair[1] == usize::MAX { "inf".to_string() } else { pair[1].to_string() },
            rows.len(),
            bytes,
            time.as_secs_f64(),
            100.0 * time.as_secs_f64() / total.as_secs_f64().max(1e-9),
            time.as_secs_f64() * 1e6 / bytes.max(1) as f64
        );
    }
    Ok(())
}

/// `PROBE_DUMP=ops` prints the module's operator histogram; `PROBE_DUMP=N`
/// prints function N's locals and operators (module-wide index).
fn dump(wasm: &[u8], which: &str) -> Result<()> {
    let mut imported = 0u32;
    let mut defined = 0u32;
    let mut histogram: HashMap<String, (u64, u64)> = HashMap::new();
    let mut ops_total = 0u64;
    let mut import_names: Vec<String> = Vec::new();
    let mut callees: HashMap<u32, u64> = HashMap::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload? {
            wasmparser::Payload::ImportSection(reader) => {
                for import in reader.into_imports() {
                    let import = import?;
                    if matches!(import.ty, wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)) {
                        imported += 1;
                        import_names.push(format!("{}::{}", import.module, import.name));
                    }
                }
            }
            wasmparser::Payload::CodeSectionEntry(body) => {
                let index = imported + defined;
                defined += 1;
                if which == "shapes" {
                    let mut reader = body.get_operators_reader()?;
                    let mut ops = Vec::new();
                    while !reader.eof() {
                        ops.push(reader.read()?);
                    }
                    let n = ops.len();
                    let key = if n >= 3 && matches!(ops[n - 2], wasmparser::Operator::CallIndirect { .. }) && matches!(ops[n - 3], wasmparser::Operator::I32Const { .. }) {
                        "ends-const-call_indirect"
                    } else if n >= 2 && matches!(ops[n - 2], wasmparser::Operator::Call { .. } | wasmparser::Operator::ReturnCall { .. }) && n < 12 {
                        "short-ends-call"
                    } else { "other" };
                    let size = (body.range().end - body.range().start) as u64;
                    let entry = histogram.entry(key.to_string()).or_default();
                    entry.0 += 1;
                    entry.1 += size;
                    ops_total += 1;
                } else if which == "ops" {
                    let mut reader = body.get_operators_reader()?;
                    while !reader.eof() {
                        let start = reader.original_position();
                        let op = reader.read()?;
                        if let wasmparser::Operator::Call { function_index } | wasmparser::Operator::ReturnCall { function_index } = op {
                            *callees.entry(function_index).or_default() += 1;
                        }
                        let len = (reader.original_position() - start) as u64;
                        let text = format!("{op:?}");
                        let name = text.split(|c: char| c == ' ' || c == '{' || c == '(').next().unwrap_or("").to_string();
                        let entry = histogram.entry(name).or_default();
                        entry.0 += 1;
                        entry.1 += len;
                        ops_total += 1;
                    }
                } else if which.parse::<u32>().ok() == Some(index)
                    || (which.starts_with("small") && body.range().end - body.range().start < 120 && index % 997 == 0)
                {
                    println!(";; function {index}, {} bytes", body.range().end - body.range().start);
                    for local in body.get_locals_reader()? {
                        let (count, ty) = local?;
                        println!("(local x{count} {ty:?})");
                    }
                    let mut reader = body.get_operators_reader()?;
                    while !reader.eof() {
                        println!("{:?}", reader.read()?);
                    }
                }
            }
            _ => {}
        }
    }
    if which == "shapes" {
        for (k, (n, b)) in &histogram { println!("{k} functions={n} bytes={b}"); }
    }
    if which == "ops" {
        let mut rows: Vec<_> = histogram.into_iter().collect();
        rows.sort_by(|a, b| b.1.1.cmp(&a.1.1));
        let bytes: u64 = rows.iter().map(|r| r.1.1).sum();
        println!("operators={ops_total} operator_bytes={bytes} functions={defined} imported_functions={imported}");
        let mut calls: Vec<_> = callees.into_iter().collect();
        calls.sort_by(|a, b| b.1.cmp(&a.1));
        let to_imports: u64 = calls.iter().filter(|c| c.0 < imported).map(|c| c.1).sum();
        let all: u64 = calls.iter().map(|c| c.1).sum();
        println!("direct calls={all} to imports={to_imports}; most called:");
        for (callee, count) in calls.iter().take(40) {
            let name = import_names.get(*callee as usize).map_or("(defined)", |s| s.as_str());
            println!("  {callee:>6} {count:>8} {name}");
        }
        for (name, (count, len)) in rows.iter().take(60) {
            println!("  {name:32} {count:>10} {:5.1}% ops {len:>10} B {:5.1}% bytes", 100.0 * *count as f64 / ops_total as f64, 100.0 * *len as f64 / bytes as f64);
        }
    }
    Ok(())
}

/// `PROBE_DUMP=probes`, for a unit compiled with FERROSCRIPT_PROBE_FUNCTIONS
/// (src/function_probe.rs): for each defined function (module-wide index)
/// and body size, the ids of the `probe N` strings it references, found as
/// `i32.const` data offsets.
fn probes(wasm: &[u8]) -> Result<()> {
    let mut imported = 0u32;
    let mut functions: Vec<(u32, usize, Vec<i32>)> = Vec::new();
    let mut strings: HashMap<i32, u32> = HashMap::new();
    let mut passive_base: Option<i32> = None;
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload? {
            wasmparser::Payload::ImportSection(reader) => {
                for import in reader.into_imports() {
                    if matches!(import?.ty, wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)) {
                        imported += 1;
                    }
                }
            }
            wasmparser::Payload::CodeSectionEntry(body) => {
                let index = imported + functions.len() as u32;
                let mut consts = Vec::new();
                let mut reader = body.get_operators_reader()?;
                let mut recent = [None; 3];
                while !reader.eof() {
                    match reader.read()? {
                        wasmparser::Operator::I32Const { value } => {
                            consts.push(value);
                            recent = [recent[1], recent[2], Some(value)];
                        }
                        wasmparser::Operator::MemoryInit { .. } => {
                            if let [Some(dest), Some(0), Some(_)] = recent {
                                passive_base.get_or_insert(dest);
                            }
                            recent = [None; 3];
                        }
                        _ => recent = [None; 3],
                    }
                }
                functions.push((index, (body.range().end - body.range().start) as usize, consts));
            }
            wasmparser::Payload::DataSection(reader) => {
                for data in reader {
                    let data = data?;
                    let base = match data.kind {
                        wasmparser::DataKind::Active { offset_expr, .. } => {
                            let mut ops = offset_expr.get_operators_reader();
                            let Ok(wasmparser::Operator::I32Const { value }) = ops.read() else { continue };
                            value
                        }
                        // A unit's data, copied by memory.init to a fixed offset.
                        wasmparser::DataKind::Passive => {
                            eprintln!("passive segment at {passive_base:?}");
                            passive_base.unwrap_or(0)
                        }
                    };
                    // Segments may pack many strings; scan for UTF-16 "probe ".
                    let bytes = data.data;
                    let needle: Vec<u8> = "probe ".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
                    let mut at = 0;
                    while at + needle.len() <= bytes.len() {
                        if bytes[at] == b'p' && bytes[at..at + needle.len()] == needle[..] {
                            let mut end = at + needle.len();
                            let mut id = 0u32;
                            let mut digits = 0;
                            while end + 1 < bytes.len() && bytes[end + 1] == 0 && bytes[end].is_ascii_digit() {
                                id = id * 10 + u32::from(bytes[end] - b'0');
                                end += 2;
                                digits += 1;
                            }
                            if digits > 0 {
                                strings.insert(base + at as i32, id);
                            }
                            at = end;
                        } else {
                            at += 1;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    eprintln!("probe strings: {}", strings.len());
    for (index, size, consts) in functions {
        let ids: Vec<String> = consts.iter().filter_map(|c| strings.get(c)).map(|id| id.to_string()).collect();
        println!("{index} {size} {}", ids.join(","));
    }
    Ok(())
}
