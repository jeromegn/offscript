//! Phase RSS attribution for independently linked page scripts (Linux).
//! Diagnostic I/O is intentionally excluded from performance comparisons.
#[path = "tier0/support.rs"]
mod support;
use anyhow::{Context, Result, ensure};
use ferroscript::{
    embedding,
    lazy::LazyOptions,
    timings,
    units::{self, Variant},
};
use std::sync::{Arc, Mutex};
use support::{Host, error, linker};
use wasmtime::{Engine, Store, Val};

#[path = "../src/bin/shared/allocator.rs"]
mod allocator;

/// Diagnostic only: distinguish resident file/code pages from anonymous
/// capacity. smaps_rollup supplies totals; smaps identifies the mappings.
fn mappings() -> serde_json::Value {
    let mut totals = std::collections::BTreeMap::<String, u64>::new();
    let executable = std::env::current_exe().unwrap_or_default();
    let executable = executable.to_string_lossy();
    let mut kind = "anonymous";
    for line in std::fs::read_to_string("/proc/self/smaps").unwrap_or_default().lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.first().is_some_and(|s| s.contains('-')) {
            let path = fields.get(5).copied().unwrap_or("");
            kind = if path.ends_with(".cwasm") { "native-artifact" }
                else if path == executable { if fields.get(1).is_some_and(|s| s.contains('x')) { "host-code" } else { "host-data" } }
                else if path.starts_with('/') { "other-file" }
                else if path.starts_with("[stack") { "stack" }
                else { "anonymous" };
        } else if let Some(rss) = line.strip_prefix("Rss:") {
            *totals.entry(kind.to_owned()).or_default() += rss.split_whitespace().next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        }
    }
    let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    let rollup: std::collections::BTreeMap<_, _> = rollup.lines().filter_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.contains(' ') { return None; }
        let value = value.split_whitespace().next()?.parse::<u64>().ok()?;
        Some((key, value))
    }).collect();
    serde_json::json!({"rss_kib_by_mapping": totals, "rollup_kib": rollup})
}

fn sample(phase: &str) {
    // Diagnostic only. Keep raw per-mapping evidence as well as the summary;
    // addresses can be matched with the GC/linear-memory ranges below and
    // /proc task maps to distinguish reservations from touched pages.
    if let Some(directory) = std::env::var_os("FERROSCRIPT_MEMORY_SMAPS_DIR") {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static SAMPLE: AtomicUsize = AtomicUsize::new(0);
        let directory = std::path::PathBuf::from(directory);
        let index = SAMPLE.fetch_add(1, Ordering::Relaxed);
        let snapshot = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(&directory)?;
            std::fs::write(directory.join(format!("{index:03}.smaps")), std::fs::read("/proc/self/smaps")?)?;
            std::fs::write(directory.join(format!("{index:03}.phase")), phase)
        })();
        if let Err(error) = snapshot { eprintln!("page-memory smaps: {error}"); }
    }
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |key: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|s| s.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or(0)
    };
    eprintln!(
        "page-memory {}",
        serde_json::json!({"phase": phase,
        "rss_kib": field("VmRSS:"), "peak_kib": field("VmHWM:"),
        "anon_kib": field("RssAnon:"), "file_kib": field("RssFile:"),
        "mappings": std::env::var_os("FERROSCRIPT_MEMORY_DETAILS").map(|_| mappings())})
    );
}
fn main() -> Result<()> {
    ferroscript::target::on_compiler_thread("page-memory", |_| run())
}
fn run() -> Result<()> {
    let mut paths: Vec<_> = std::env::args().skip(1).collect();
    let warming = paths.first().is_some_and(|arg| arg == "--warm");
    if warming {
        paths.remove(0);
    }
    ensure!(
        warming || !paths.is_empty(),
        "[--warm] source.js... required"
    );
    ferroscript::set_wat_text(false);
    sample("start");
    let mut config = ferroscript::runtime_config();
    config.gc_heap_initial_size(8 << 20);
    let quick = std::env::var("PROBE_CONFIG").as_deref() == Ok("bowser");
    if quick {
        config.consume_fuel(false).epoch_interruption(true).compiler_inlining(wasmtime::Inlining::No)
            .gc_heap_initial_size(1 << 20).async_stack_size(8 << 20).max_wasm_stack(4 << 20)
            .ferroscript_quick_compiler(Some((wasmtime::OptLevel::None, wasmtime::RegallocAlgorithm::Backtracking)));
    }
    let engine = Engine::new(&config).map_err(error)?;
    sample("engine");
    let runtime = units::runtime(Variant::Script, Default::default())?;
    sample("runtime bytes and manifest");
    let base = units::runtime_module(
        &engine,
        Variant::Script,
        Default::default(),
        &runtime.manifest.id,
        || Ok(runtime.wasm.clone()),
    )?;
    sample("runtime native");
    let policy = LazyOptions {
        tier_threshold: Some(1000),
        batch_bytes: 1,
        ..Default::default()
    };
    let seed = if warming {
        "/a/.test('a'); new Intl.NumberFormat('en').format(1); Temporal.Now.instant(); 'a'.normalize();"
    } else {
        ""
    };
    let empty = runtime.compile_lazy_program(&[seed, "__fsDrain();"], &policy)?;
    let module = units::script_module(&engine, &empty.wasm, !quick)?;
    let mut store = Store::new(&engine, Host::default());
    store.set_epoch_deadline(1);
    ferroscript::configure_gc_heap(&mut store);
    let (instance, unit) =
        units::instantiate(&mut store, &linker(&engine)?, &base, &module).map_err(error)?;
    embedding::enable_dynamic(&mut store, instance, Variant::Script, Default::default())?;
    ensure!(
        unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
            .map_err(error)?
            .call(&mut store, ())
            .map_err(error)?
            == 0,
        "bootstrap failed"
    );
    sample("bootstrap");
    guest(&mut store, instance);
    if warming {
        return Ok(());
    }
    let seen = Arc::new(Mutex::new(std::collections::HashSet::new()));
    timings::set_phase_observer(Some(Arc::new(move |name| {
        if matches!(name, "runtime view" | "lazy batch") && seen.lock().unwrap().insert(name) {
            sample(&format!("first begin {name}"));
        }
    })));
    let seen = Arc::new(Mutex::new(std::collections::HashSet::new()));
    timings::set_phase_completion_observer(Some(Arc::new(move |name| {
        if matches!(name, "runtime view" | "lazy batch") && seen.lock().unwrap().insert(name) {
            sample(&format!("first end {name}"));
        }
    })));
    for path in paths {
        let source = std::fs::read_to_string(&path).with_context(|| path.clone())?;
        sample(&format!("{path}: before prepare"));
        let snapshot = embedding::LazyScriptSnapshot::independent(
            Variant::Script,
            Default::default(),
            source,
            0,
            policy.clone(),
        );
        let unit = embedding::compile_lazy_script_snapshot(&snapshot)?;
        sample(&format!("{path}: prepared"));
        let module = if unit.uses_shared_entry()? {
            units::prepare_tier0_entry(&engine, &runtime, !quick)?
        } else {
            units::script_module(&engine, &unit.unit.wasm, !quick)?
        };
        sample(&format!("{path}: native"));
        let entry = embedding::link_lazy_script_unit(&mut store, &unit, &module)?;
        sample(&format!("{path}: linked"));
        drop(unit);
        drop(snapshot);
        entry
            .call(&mut store, &[], &mut [Val::AnyRef(None)])
            .map_err(error)?;
        sample(&format!("{path}: executed"));
        guest(&mut store, instance);
    }
    timings::set_phase_observer(None);
    timings::set_phase_completion_observer(None);
    print!("{}", String::from_utf8_lossy(&store.data().output));
    Ok(())
}

fn guest(store: &mut Store<Host>, instance: wasmtime::Instance) {
    let exports: Vec<_> = instance.exports(&mut *store).map(|e| (e.name().to_owned(), e.into_extern())).collect();
    let mut memories = std::collections::BTreeMap::new();
    let mut memory_ranges = std::collections::BTreeMap::new();
    let mut tables = std::collections::BTreeMap::new();
    for (name, export) in exports {
        match export {
            wasmtime::Extern::Memory(memory) => {
                memory_ranges.insert(name.clone(), (memory.data_ptr(&*store) as usize, memory.data_size(&*store)));
                memories.insert(name, memory.data_size(&*store));
            }
            wasmtime::Extern::Table(table) => { tables.insert(name, table.size(&*store)); }
            _ => {}
        }
    }
    eprintln!("page-memory guest {}", serde_json::json!({
        "gc_capacity_bytes": store.gc_heap_capacity(), "gc_occupied_bytes": store.gc_heap_allocated_bytes(),
        "gc_base_address": store.gc_heap_base_address(), "gc_space_ranges": store.gc_heap_space_ranges(),
        "linear_ranges": memory_ranges,
        "linear_capacity_bytes": memories, "table_entries": tables,
    }));
}
