//! Measures how much of a unit's native compilation an earlier version of the
//! same script can save (docs/compile-reuse.md).
//!
//! ```sh
//! # Wasmtime's incremental cache, kept in memory across the modules in order:
//! cargo run --release --features test262-cache --example unit_reuse_probe -- \
//!     cache [--quick] [--bowser] [--serial] OLD.wasm NEW.wasm ...
//! # Which immediates make otherwise equal function bodies differ:
//! cargo run --release --example unit_reuse_probe -- diff OLD.wasm NEW.wasm
//! ```
//!
//! `cache` compiles each module with `ferroscript::runtime_config()` (or its
//! quick tier) and one in-memory `CacheStore`, and prints per module the
//! lookups, hits, the bytes stored and the compile time. It needs Wasmtime's
//! `incremental-cache` feature, which `test262-cache` enables.
//!
//! `diff` compares the defined functions of two modules. Each function is
//! reduced to its operators with some immediates abstracted, cumulatively:
//! calls to defined functions (Cranelift's cache key already abstracts them),
//! then calls to imports, global indices, type indices, `i32.const` values,
//! and other indices (functions referenced as values, tables, tags, data and
//! element segments). For each level it prints how many of NEW's functions
//! and body bytes have an equal function in OLD.

use anyhow::{Context, Result, bail};
use std::collections::HashMap;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("cache") => cache(args.collect()),
        Some("types") => {
            let args: Vec<String> = args.collect();
            let [old, new] = args.as_slice() else { bail!("types OLD.wasm NEW.wasm") };
            let read = |path: &str| -> Result<Vec<String>> {
                let wasm = std::fs::read(path)?;
                let mut out = Vec::new();
                for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
                    if let wasmparser::Payload::TypeSection(reader) = payload? {
                        for group in reader {
                            let group = group?;
                            let size = group.types().len();
                            for ty in group.into_types() {
                                out.push(format!("[group of {size}] {:?}", ty.composite_type));
                            }
                        }
                    }
                }
                Ok(out)
            };
            let (a, b) = (read(old)?, read(new)?);
            println!("{} -> {} types", a.len(), b.len());
            if let Ok(from) = std::env::var("PROBE_TYPES_FROM") {
                let from: usize = from.parse().unwrap_or(0);
                for (index, (x, y)) in a.iter().zip(&b).enumerate().skip(from).take(40) {
                    println!("{index}: {}\n    {}", &x[..x.len().min(160)], &y[..y.len().min(160)]);
                }
            }
            if let Some(at) = a.iter().zip(&b).position(|(x, y)| x != y) {
                println!("first difference at {at}:\n  {}\n  {}", &a[at][..a[at].len().min(300)], &b[at][..b[at].len().min(300)]);
            }
            Ok(())
        }
        Some("sections") => {
            let args: Vec<String> = args.collect();
            let [old, new] = args.as_slice() else { bail!("sections OLD.wasm NEW.wasm") };
            sections(old, new)
        }
        Some("explain") => {
            let args: Vec<String> = args.collect();
            let [old, new, level, count] = args.as_slice() else { bail!("explain OLD.wasm NEW.wasm LEVEL COUNT") };
            explain(old, new, level.parse()?, count.parse()?)
        }
        Some("reuse") => {
            let paths: Vec<String> = args.collect();
            let [old, new] = paths.as_slice() else { bail!("reuse OLD.wasm NEW.wasm") };
            reuse(old, new)
        }
        Some("diff") => {
            let paths: Vec<String> = args.collect();
            let [old, new] = paths.as_slice() else { bail!("diff OLD.wasm NEW.wasm") };
            diff(old, new)
        }
        _ => bail!("usage: unit_reuse_probe cache|diff ..."),
    }
}

/// Optional perf-stat FIFO control limits instruction counting to one module,
/// excluding cache priming and process startup. Use perf stat --delay=-1.
#[cfg(feature = "test262-cache")]
struct PerfControl {
    command: std::fs::File,
    ack: std::io::BufReader<std::fs::File>,
}
#[cfg(feature = "test262-cache")]
impl PerfControl {
    fn start(index: usize) -> Result<Option<Self>> {
        let Some(wanted) = std::env::var("PROBE_PERF_INDEX").ok().and_then(|s| s.parse::<usize>().ok()) else { return Ok(None) };
        if index != wanted { return Ok(None); }
        let mut control = Self {
            command: std::fs::OpenOptions::new().write(true).open(std::env::var("PROBE_PERF_CONTROL")?)?,
            ack: std::io::BufReader::new(std::fs::File::open(std::env::var("PROBE_PERF_ACK")?)?),
        };
        control.send("enable\n")?;
        Ok(Some(control))
    }
    fn send(&mut self, command: &str) -> Result<()> {
        use std::io::{Write, BufRead};
        self.command.write_all(command.as_bytes())?;
        self.command.flush()?;
        let mut response = String::new();
        self.ack.read_line(&mut response)?;
        anyhow::ensure!(response.trim_matches(['\0', '\n', '\r']) == "ack", "perf control: {response:?}");
        Ok(())
    }
    fn stop(&mut self) -> Result<()> { self.send("disable\n") }
}

#[cfg(feature = "test262-cache")]
mod store {
    use std::borrow::Cow;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    #[derive(Debug, Default)]
    pub struct Memory {
        pub map: Mutex<HashMap<Vec<u8>, Vec<u8>>>,
        pub gets: AtomicUsize,
        pub hits: AtomicUsize,
        pub inserts: AtomicUsize,
        pub inserted_bytes: AtomicUsize,
    }

    impl wasmtime::CacheStore for Memory {
        fn get(&self, key: &[u8]) -> Option<Cow<'_, [u8]>> {
            self.gets.fetch_add(1, Relaxed);
            let value = self.map.lock().unwrap().get(key).cloned()?;
            self.hits.fetch_add(1, Relaxed);
            Some(Cow::Owned(value))
        }
        fn insert(&self, key: &[u8], value: Vec<u8>) -> bool {
            self.inserts.fetch_add(1, Relaxed);
            self.inserted_bytes.fetch_add(key.len() + value.len(), Relaxed);
            self.map.lock().unwrap().insert(key.to_vec(), value);
            true
        }
    }

    impl Memory {
        pub fn counts(&self) -> [usize; 4] {
            [self.gets.load(Relaxed), self.hits.load(Relaxed), self.inserts.load(Relaxed), self.inserted_bytes.load(Relaxed)]
        }
        pub fn bytes(&self) -> usize {
            self.map.lock().unwrap().iter().map(|(k, v)| k.len() + v.len()).sum()
        }
    }
}

#[cfg(feature = "test262-cache")]
fn cache(args: Vec<String>) -> Result<()> {
    use std::sync::Arc;
    let quick = args.iter().any(|a| a == "--quick");
    let bowser = args.iter().any(|a| a == "--bowser");
    let serial = args.iter().any(|a| a == "--serial");
    let clif = args.iter().find_map(|a| a.strip_prefix("--clif=")).map(std::path::PathBuf::from);
    let store = Arc::new(store::Memory::default());
    let new_engine = |index: usize| -> Result<wasmtime::Engine> {
        let mut config = ferroscript::runtime_config();
        config.parallel_compilation(!serial);
        if args.iter().any(|a| a == "--page") {
            config.consume_fuel(false).epoch_interruption(true).compiler_inlining(wasmtime::Inlining::No);
        }
        if bowser {
            config.consume_fuel(true).epoch_interruption(true)
                .compiler_inlining(wasmtime::Inlining::No)
                .gc_heap_initial_size(1024 * 1024)
                .async_stack_size(8 * 1024 * 1024)
                .max_wasm_stack(4 * 1024 * 1024);
        }
        config.enable_incremental_compilation(store.clone()).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        if let Some(clif) = &clif {
            let directory = clif.join(index.to_string());
            std::fs::create_dir_all(&directory)?;
            config.emit_clif(&directory);
        }
        wasmtime::Engine::new(&config).map_err(|e| anyhow::anyhow!("{e:#}"))
    };
    let mut engine = new_engine(0)?;
    println!("module\tlookups\thits\thit%\tstored\tstored MB\twall ms\tcpu ms\tcache MB");
    for (index, path) in args.iter().filter(|a| !a.starts_with("--")).enumerate() {
        if clif.is_some() && index > 0 {
            engine = new_engine(index)?;
        }
        let wasm = std::fs::read(path).with_context(|| path.clone())?;
        let before = store.counts();
        let profile_before = wasmtime::function_cache_stats::snapshot();
        let mut perf = PerfControl::start(index)?;
        let cpu = cpu_ms();
        let start = std::time::Instant::now();
        let module = if quick {
            ferroscript::units::quick_module(&engine, &wasm)?
        } else {
            wasmtime::Module::new(&engine, &wasm).map_err(|e| anyhow::anyhow!("{e:#}"))?
        };
        let wall = start.elapsed().as_secs_f64() * 1000.0;
        let cpu = cpu_ms() - cpu;
        if let Some(perf) = &mut perf { perf.stop()?; }
        drop(module);
        let after = store.counts();
        let profile_after = wasmtime::function_cache_stats::snapshot();
        if std::env::var_os("WASMTIME_FUNCTION_CACHE_PROFILE").is_some() {
            eprintln!("profile {path}: {}", wasmtime::function_cache_stats::NAMES.iter().enumerate().map(|(i, name)| format!("{name}={}", profile_after[i] - profile_before[i])).collect::<Vec<_>>().join(" "));
        }
        let [gets, hits, inserts, bytes] = [0, 1, 2, 3].map(|i| after[i] - before[i]);
        println!(
            "{path}\t{gets}\t{hits}\t{:.1}\t{inserts}\t{:.1}\t{wall:.0}\t{cpu:.0}\t{:.1}",
            100.0 * hits as f64 / gets.max(1) as f64,
            bytes as f64 / 1e6,
            store.bytes() as f64 / 1e6
        );
    }
    Ok(())
}

#[cfg(not(feature = "test262-cache"))]
fn cache(_: Vec<String>) -> Result<()> {
    bail!("build with --features test262-cache (Wasmtime's incremental-cache)")
}

#[cfg(feature = "test262-cache")]
fn cpu_ms() -> f64 {
    let mut time = std::mem::MaybeUninit::<[i64; 2]>::uninit();
    // CLOCK_PROCESS_CPUTIME_ID = 2
    unsafe extern "C" {
        fn clock_gettime(clock: i32, time: *mut [i64; 2]) -> i32;
    }
    unsafe {
        clock_gettime(2, time.as_mut_ptr());
        let [s, ns] = time.assume_init();
        s as f64 * 1000.0 + ns as f64 / 1e6
    }
}

const LEVELS: [&str; 12] = [
    "exact",
    "defined callees (Cranelift)",
    "+ imported callees",
    "+ globals",
    "+ types",
    "+ unit data addresses by content",
    "+ read-site addresses",
    "+ every i32.const (an upper bound)",
    "+ funcs/tables/tags/segments",
    "+ local indices",
    "+ struct field indices",
    "+ every other immediate",
];

struct Function {
    keys: [u64; LEVELS.len()],
    bytes: usize,
    ops: Vec<String>,
    name: String,
}

/// The module's layout facts the levels need.
#[derive(Default)]
struct Layout {
    imported_functions: u32,
    /// The unit's data: where its entry copies it, and its bytes.
    data_start: u64,
    data: Vec<u8>,
    /// Addresses the unit's data refers to, sorted: an entry's bytes run to
    /// the next one.
    entries: Vec<u64>,
    /// Read-site slots after the data (`memory.fill` in the entry).
    sites: std::ops::Range<u64>,
}

impl Layout {
    fn content(&self, address: u64) -> Option<u64> {
        let end = self.data_start + self.data.len() as u64;
        if address < self.data_start || address >= end {
            return None;
        }
        let next = self.entries.partition_point(|&a| a <= address);
        let stop = self.entries.get(next).copied().unwrap_or(end).min(end);
        let bytes = &self.data[(address - self.data_start) as usize..(stop - self.data_start) as usize];
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut hasher);
        Some(hasher.finish())
    }
}

fn functions(path: &str) -> Result<Vec<Function>> {
    Ok(functions_and_layout(path)?.0)
}

fn functions_and_layout(path: &str) -> Result<(Vec<Function>, Layout)> {
    use wasmparser::{Operator, Parser, Payload};
    let wasm = std::fs::read(path).with_context(|| path.to_string())?;
    let mut layout = Layout::default();
    let mut function_types: Vec<u32> = Vec::new();
    let mut types: Vec<String> = Vec::new();
    let mut bodies: Vec<(String, Vec<String>, usize)> = Vec::new();
    let mut consts: Vec<u64> = Vec::new();
    let mut segments: Vec<Vec<u8>> = Vec::new();
    let mut init_segment = None;
    let mut function_names: HashMap<u32, String> = HashMap::new();
    for payload in Parser::new(0).parse_all(&wasm) {
        match payload? {
            Payload::TypeSection(reader) => {
                for group in reader {
                    for ty in group?.into_types() {
                        types.push(format!("{:?}", ty.composite_type));
                    }
                }
            }
            Payload::ImportSection(reader) => {
                for import in reader.into_imports() {
                    if matches!(import?.ty, wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)) {
                        layout.imported_functions += 1;
                    }
                }
            }
            Payload::FunctionSection(reader) => {
                for ty in reader {
                    function_types.push(ty?);
                }
            }
            Payload::CodeSectionEntry(body) => {
                let ty = function_types[bodies.len()];
                let signature = types.get(ty as usize).cloned().unwrap_or_default();
                let range = body.range();
                let mut text = Vec::new();
                for local in body.get_locals_reader()? {
                    let (count, ty) = local?;
                    text.push(format!("local {count} {ty:?}"));
                }
                let mut recent: [u64; 3] = [0; 3];
                for op in body.get_operators_reader()? {
                    let op = op?;
                    match &op {
                        Operator::I32Const { value } => {
                            recent = [recent[1], recent[2], *value as u32 as u64];
                            consts.push(*value as u32 as u64);
                        }
                        Operator::MemoryInit { data_index, .. } if recent[1] == 0 => {
                            layout.data_start = recent[0];
                            init_segment = Some(*data_index);
                        }
                        Operator::MemoryFill { .. } if recent[1] == 0 => {
                            layout.sites = recent[0]..recent[0] + recent[2];
                        }
                        _ => {}
                    }
                    text.push(format!("{op:?}"));
                }
                bodies.push((signature, text, (range.end - range.start) as usize));
            }
            Payload::DataSection(reader) => {
                for segment in reader {
                    segments.push(segment?.data.to_vec());
                }
            }
            Payload::CustomSection(reader) => {
                if let wasmparser::KnownCustom::Name(names) = reader.as_known() {
                    for name in names {
                        if let Ok(wasmparser::Name::Function(map)) = name {
                            for naming in map {
                                let naming = naming?;
                                function_names.insert(naming.index, naming.name.to_string());
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(index) = init_segment {
        layout.data = segments.get(index as usize).cloned().unwrap_or_default();
    }
    let end = layout.data_start + layout.data.len() as u64;
    layout.entries = consts.into_iter().filter(|&c| c >= layout.data_start && c < end).collect();
    layout.entries.sort_unstable();
    layout.entries.dedup();
    eprintln!(
        "{path}: data {}..{} ({} addresses), sites {:?}",
        layout.data_start,
        end,
        layout.entries.len(),
        layout.sites
    );
    let imported = layout.imported_functions;
    let functions = bodies
        .into_iter()
        .enumerate()
        .map(|(index, (signature, text, bytes))| {
            let mut keys = [0u64; LEVELS.len()];
            for (level, key) in keys.iter_mut().enumerate() {
                *key = abstracted(&signature, &text, level, &layout);
            }
            let name = function_names.get(&(imported + index as u32)).cloned().unwrap_or_default();
            Function { keys, bytes, ops: text, name }
        })
        .collect();
    Ok((functions, layout))
}

/// Hash of the operator texts with the immediates of `level` and the levels
/// below it renumbered by first occurrence (or replaced by content).
fn abstracted(signature: &str, ops: &[String], level: usize, layout: &Layout) -> u64 {
    use std::hash::Hasher;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut numbering: HashMap<(u8, u64), usize> = HashMap::new();
    let mut renumber = |kind: u8, value: u64| -> String {
        let next = numbering.len();
        format!("#{}", numbering.entry((kind, value)).or_insert(next))
    };
    let types = level >= 4;
    hash_line(&mut hasher, &abstract_types(signature, types, &mut renumber));
    for op in ops {
        let mut line = op.clone();
        if level >= 1 {
            line = replace_field(&line, &["function_index"], |text, value| {
                let defined = value >= layout.imported_functions as u64;
                let call = text.starts_with("Call ") || text.starts_with("ReturnCall ");
                if call && (defined || level >= 2) { Some(renumber(if defined { 1 } else { 2 }, value)) } else { None }
            });
        }
        if level >= 3 {
            line = replace_field(&line, &["global_index"], |_, value| Some(renumber(3, value)));
        }
        line = abstract_types(&line, types, &mut renumber);
        if level >= 5 && line.starts_with("I32Const ") {
            line = replace_field(&line, &["value"], |_, value| {
                let value = value as u32 as u64;
                if level >= 7 {
                    // Every address and number alike: an upper bound.
                    return Some(renumber(7, value));
                }
                if let Some(content) = layout.content(value) {
                    return Some(format!("data:{content:x}"));
                }
                if level >= 6 && layout.sites.contains(&value) {
                    return Some(format!("site{}", renumber(6, value)));
                }
                if level >= 7 { Some(renumber(7, value)) } else { None }
            });
        }
        if level >= 8 {
            line = replace_field(
                &line,
                &["function_index", "table", "table_index", "dst_table", "src_table", "tag_index", "data_index", "elem_index", "segment", "mem"],
                |_, value| Some(renumber(8, value)),
            );
        }
        if level >= 9 {
            line = replace_field(&line, &["local_index"], |_, value| Some(renumber(9, value)));
        }
        if level >= 10 {
            line = replace_field(&line, &["field_index"], |_, value| Some(renumber(10, value)));
        }
        if level >= 11 {
            let mut out = String::with_capacity(line.len());
            for c in line.chars() {
                if !c.is_ascii_digit() {
                    out.push(c);
                } else if !out.ends_with('#') {
                    out.push('#');
                }
            }
            line = out;
        }
        hash_line(&mut hasher, &line);
    }
    hasher.finish()
}

fn hash_line(hasher: &mut impl std::hash::Hasher, line: &str) {
    use std::hash::Hash;
    line.hash(hasher);
}

fn abstract_types(line: &str, on: bool, renumber: &mut impl FnMut(u8, u64) -> String) -> String {
    if !on {
        return line.to_string();
    }
    let line = replace_after(line, "Module(", |value| renumber(4, value));
    replace_field(
        &line,
        &["type_index", "struct_type_index", "array_type_index", "array_type_index_dst", "array_type_index_src", "cont_type_index"],
        |_, value| Some(renumber(4, value)),
    )
}

/// Replaces the number after each `field: ` in `line` by `f`'s result.
fn replace_field(line: &str, fields: &[&str], mut f: impl FnMut(&str, u64) -> Option<String>) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    'outer: while !rest.is_empty() {
        for field in fields {
            let pattern_len = field.len() + 2;
            if rest.starts_with(field) && rest[field.len()..].starts_with(": ") {
                let preceded = out.chars().last().is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
                let digits: String = rest[pattern_len..].chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect();
                if preceded && !digits.is_empty() {
                    let value = digits.parse::<i64>().map(|v| v as u64).unwrap_or(0);
                    if let Some(replacement) = f(line, value) {
                        out.push_str(&rest[..pattern_len]);
                        out.push_str(&replacement);
                        rest = &rest[pattern_len + digits.len()..];
                        continue 'outer;
                    }
                }
            }
        }
        let c = rest.chars().next().unwrap();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

fn replace_after(line: &str, prefix: &str, mut f: impl FnMut(u64) -> String) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find(prefix) {
        out.push_str(&rest[..at + prefix.len()]);
        rest = &rest[at + prefix.len()..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            out.push_str(&f(digits.parse().unwrap_or(0)));
            rest = &rest[digits.len()..];
        }
    }
    out.push_str(rest);
    out
}

fn diff(old: &str, new: &str) -> Result<()> {
    let old = functions(old)?;
    let new = functions(new)?;
    let total_bytes: usize = new.iter().map(|f| f.bytes).sum();
    println!("old: {} functions; new: {} functions, {} body bytes", old.len(), new.len(), total_bytes);
    println!("level\tfunctions equal\t%\tbody bytes %");
    for (level, name) in LEVELS.iter().enumerate() {
        let mut available: HashMap<u64, usize> = HashMap::new();
        for f in &old {
            *available.entry(f.keys[level]).or_default() += 1;
        }
        let (mut count, mut bytes) = (0, 0);
        for f in &new {
            if let Some(n) = available.get_mut(&f.keys[level]).filter(|n| **n > 0) {
                *n -= 1;
                count += 1;
                bytes += f.bytes;
            }
        }
        println!(
            "{name}\t{count}\t{:.1}\t{:.1}",
            100.0 * count as f64 / new.len().max(1) as f64,
            100.0 * bytes as f64 / total_bytes.max(1) as f64
        );
    }
    if std::env::var_os("PROBE_BY_NAME").is_some() {
        let old_by_name: HashMap<&str, &Function> = old.iter().map(|f| (f.name.as_str(), f)).collect();
        let mut differing = Vec::new();
        for f in &new {
            if let Some(o) = old_by_name.get(f.name.as_str()) {
                if o.keys[0] != f.keys[0] {
                    differing.push(f);
                }
            }
        }
        println!("same name, different code: {}", differing.len());
        for f in differing.iter().take(8) {
            let o = old_by_name[f.name.as_str()];
            println!("  {} ({} ops)", f.name, f.ops.len());
            for (i, (x, y)) in o.ops.iter().zip(&f.ops).enumerate().filter(|(_, (x, y))| x != y).take(4) {
                println!("      {i}: {x}  |  {y}");
            }
        }
    }
    if let Some(wanted) = std::env::var_os("PROBE_NAME") {
        let wanted = wanted.to_string_lossy().to_string();
        let a = old.iter().find(|f| f.name == wanted);
        let b = new.iter().find(|f| f.name == wanted);
        if let (Some(a), Some(b)) = (a, b) {
            println!("{wanted}: {} -> {} ops", a.ops.len(), b.ops.len());
            let mut shown = 0;
            for (i, (x, y)) in a.ops.iter().zip(&b.ops).enumerate() {
                if x != y && shown < 25 {
                    println!("  {i}: {x}  |  {y}");
                    shown += 1;
                }
            }
        }
    }
    if std::env::var_os("PROBE_UNMATCHED").is_some() {
        let level = LEVELS.len() - 1;
        let mut available: HashMap<u64, usize> = HashMap::new();
        for f in &old {
            *available.entry(f.keys[level]).or_default() += 1;
        }
        let mut unmatched: Vec<&Function> = Vec::new();
        for f in &new {
            match available.get_mut(&f.keys[level]).filter(|n| **n > 0) {
                Some(n) => *n -= 1,
                None => unmatched.push(f),
            }
        }
        unmatched.sort_by(|a, b| b.bytes.cmp(&a.bytes));
        if let Some(top) = std::env::var_os("PROBE_PAIR_TOP") {
            let top: usize = top.to_string_lossy().parse().unwrap_or(3);
            let skip: usize = std::env::var("PROBE_PAIR_SKIP").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
            for f in unmatched.iter().skip(skip).take(top) {
                let mut best: Option<(usize, &Function)> = None;
                for o in old.iter().filter(|o| o.ops.len() == f.ops.len()) {
                    let differing = o.ops.iter().zip(&f.ops).filter(|(x, y)| x != y).count();
                    if best.is_none_or(|(d, _)| differing < d) {
                        best = Some((differing, o));
                    }
                }
                match best {
                    None => println!("{} ({} ops): no old function with as many ops", f.name, f.ops.len()),
                    Some((differing, o)) => {
                        println!("{} ~ old {} ({} ops, {} differ)", f.name, o.name, f.ops.len(), differing);
                        for (i, (x, y)) in o.ops.iter().zip(&f.ops).enumerate().filter(|(_, (x, y))| x != y).take(12) {
                            println!("    {i}: {x}  |  {y}");
                        }
                    }
                }
            }
        }
        let mut by_prefix: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
        for f in &unmatched {
            let prefix: String = f.name.split(|c: char| c == '-' || c.is_ascii_digit()).next().unwrap_or("").chars().take(24).collect();
            let entry = by_prefix.entry(prefix).or_default();
            entry.0 += 1;
            entry.1 += f.bytes;
        }
        let mut prefixes: Vec<_> = by_prefix.into_iter().collect();
        prefixes.sort_by(|a, b| b.1.1.cmp(&a.1.1));
        println!("unmatched at the last level: {} functions, {} bytes", unmatched.len(), unmatched.iter().map(|f| f.bytes).sum::<usize>());
        for (prefix, (count, bytes)) in prefixes.iter().take(15) {
            println!("  {prefix:24} {count:6} functions {bytes:9} bytes");
        }
        for f in unmatched.iter().take(15) {
            println!("  {:40} {:8} bytes", f.name, f.bytes);
        }
    }
    Ok(())
}

/// Pairs of functions equal at `level` but not at `level - 1`, with the
/// operator lines that differ.
fn explain(old: &str, new: &str, level: usize, count: usize) -> Result<()> {
    let (old, old_layout) = functions_and_layout(old)?;
    let (new, new_layout) = functions_and_layout(new)?;
    let peek = |layout: &Layout, line: &str| -> String {
        let digits: String = line.chars().filter(|c| c.is_ascii_digit()).collect();
        let Ok(address) = digits.parse::<u64>() else { return String::new() };
        if address < layout.data_start || address >= layout.data_start + layout.data.len() as u64 {
            return String::new();
        }
        let at = (address - layout.data_start) as usize;
        let bytes = &layout.data[at..(at + 48).min(layout.data.len())];
        bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join("")
    };
    let mut lower: HashMap<u64, usize> = HashMap::new();
    for f in &old {
        *lower.entry(f.keys[level - 1]).or_default() += 1;
    }
    let mut by_key: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, f) in old.iter().enumerate() {
        by_key.entry(f.keys[level]).or_default().push(i);
    }
    let mut shown = 0;
    let mut tally: HashMap<String, usize> = HashMap::new();
    for f in &new {
        if lower.contains_key(&f.keys[level - 1]) {
            continue;
        }
        let Some(&i) = by_key.get(&f.keys[level]).and_then(|v| v.first()) else { continue };
        let o = &old[i];
        let mut differing = Vec::new();
        for (a, b) in o.ops.iter().zip(&f.ops) {
            if a != b {
                let kind: String = a.chars().take_while(|c| c.is_alphanumeric()).collect();
                *tally.entry(kind).or_default() += 1;
                differing.push(format!("    {a}  ->  {b}  {}  {}", peek(&old_layout, a), peek(&new_layout, b)));
            }
        }
        if shown < count {
            println!("function of {} ops, {} differ:", f.ops.len(), differing.len());
            for line in differing.iter().take(8) {
                println!("{line}");
            }
            shown += 1;
        }
    }
    let mut tally: Vec<_> = tally.into_iter().collect();
    tally.sort_by(|a, b| b.1.cmp(&a.1));
    println!("differing operators by kind: {tally:?}");
    Ok(())
}

/// Index spaces of two modules: how many entries each has and, for imports,
/// how many keep their index.
fn sections(old: &str, new: &str) -> Result<()> {
    fn read(path: &str) -> Result<(Vec<String>, [usize; 6], Vec<String>)> {
        use wasmparser::{Parser, Payload};
        let wasm = std::fs::read(path)?;
        let mut imports = Vec::new();
        let mut counts = [0usize; 6];
        let mut names = Vec::new();
        for payload in Parser::new(0).parse_all(&wasm) {
            match payload? {
                Payload::ImportSection(reader) => {
                    for import in reader.into_imports() {
                        let import = import?;
                        imports.push(format!("{}", import.name));
                    }
                }
                Payload::TypeSection(reader) => counts[0] = reader.count() as usize,
                Payload::FunctionSection(reader) => counts[1] = reader.count() as usize,
                Payload::GlobalSection(reader) => counts[2] = reader.count() as usize,
                Payload::ElementSection(reader) => counts[3] = reader.count() as usize,
                Payload::DataSection(reader) => counts[4] = reader.count() as usize,
                Payload::TagSection(reader) => counts[5] = reader.count() as usize,
                Payload::CustomSection(reader) => names.push(reader.name().to_string()),
                _ => {}
            }
        }
        Ok((imports, counts, names))
    }
    let (a, ca, na) = read(old)?;
    let (b, cb, nb) = read(new)?;
    let kinds = |list: &[String]| {
        let mut k: std::collections::BTreeMap<String, usize> = Default::default();
        for name in list {
            *k.entry(name.split('/').next().unwrap_or("").to_string()).or_default() += 1;
        }
        k
    };
    println!("imports: {} -> {} ({:?} -> {:?})", a.len(), b.len(), kinds(&a), kinds(&b));
    let same_index = a.iter().zip(&b).filter(|(x, y)| x == y).count();
    let set_a: std::collections::HashSet<_> = a.iter().collect();
    let set_b: std::collections::HashSet<_> = b.iter().collect();
    println!(
        "  same index: {same_index}; only old: {}; only new: {}",
        set_a.difference(&set_b).count(),
        set_b.difference(&set_a).count()
    );
    for name in set_b.difference(&set_a).take(10) {
        println!("  new import {name}");
    }
    println!("types, functions, globals, elements, data, tags: {ca:?} -> {cb:?}");
    println!("custom sections: {na:?} -> {nb:?}");
    Ok(())
}

/// Fast, streaming comparison for release matrices: actual function bytes and
/// the same bytes with relocatable calls to defined functions abstracted. The
/// function type is included; module indices other than calls stay exact.
fn reuse(old: &str, new: &str) -> Result<()> {
    use std::hash::{Hash, Hasher};
    fn read(path: &str) -> Result<Vec<([u64; 2], usize)>> {
        use wasmparser::{Operator, Parser, Payload, TypeRef};
        let wasm = std::fs::read(path)?;
        let mut imports = 0;
        let mut signatures = Vec::new();
        let mut types = Vec::new();
        let mut out = Vec::new();
        for payload in Parser::new(0).parse_all(&wasm) {
            match payload? {
                Payload::ImportSection(reader) => {
                    for import in reader.into_imports() {
                        if matches!(import?.ty, TypeRef::Func(_) | TypeRef::FuncExact(_)) { imports += 1; }
                    }
                }
                Payload::TypeSection(reader) => {
                    for group in reader {
                        for ty in group?.into_types() { types.push(format!("{ty:?}")); }
                    }
                }
                Payload::FunctionSection(reader) => {
                    for ty in reader { signatures.push(ty?); }
                }
                Payload::CodeSectionEntry(body) => {
                    let raw_range = body.range();
                    let range = raw_range.start as usize..raw_range.end as usize;
                    let mut exact = std::collections::hash_map::DefaultHasher::new();
                    let mut calls = std::collections::hash_map::DefaultHasher::new();
                    let signature = &types[signatures[out.len()] as usize];
                    signature.hash(&mut exact); signature.hash(&mut calls);
                    exact.write(&wasm[range.clone()]);
                    let mut reader = body.get_operators_reader()?;
                    calls.write(&wasm[range.start..reader.original_position() as usize]);
                    while !reader.eof() {
                        let start = reader.original_position() as usize;
                        let op = reader.read()?;
                        match op {
                            Operator::Call { function_index } if function_index >= imports => calls.write_u8(1),
                            Operator::ReturnCall { function_index } if function_index >= imports => calls.write_u8(2),
                            _ => { calls.write_u8(0); wasm[start..reader.original_position() as usize].hash(&mut calls); },
                        }
                    }
                    out.push(([exact.finish(), calls.finish()], range.len()));
                }
                _ => {}
            }
        }
        Ok(out)
    }
    let old = read(old)?;
    let new = read(new)?;
    let bytes: usize = new.iter().map(|(_, n)| n).sum();
    println!("level\tfunctions\tfunction%\tbody bytes%");
    for (level, label) in ["exact", "defined calls"].iter().enumerate() {
        let mut available = HashMap::<u64, usize>::new();
        for (keys, _) in &old { *available.entry(keys[level]).or_default() += 1; }
        let (mut count, mut matched) = (0, 0);
        for (keys, size) in &new {
            if let Some(left) = available.get_mut(&keys[level]).filter(|left| **left > 0) {
                *left -= 1; count += 1; matched += size;
            }
        }
        println!("{label}\t{count}\t{:.2}\t{:.2}", 100. * count as f64 / new.len().max(1) as f64, 100. * matched as f64 / bytes.max(1) as f64);
    }
    Ok(())
}
