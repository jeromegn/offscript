//! Phase RSS attribution for independently linked page scripts (Linux).
//! Diagnostic I/O is intentionally excluded from performance comparisons.
#[path = "tier0/support.rs"]
mod support;
use anyhow::{Context, Result, ensure};
use offscript::{
    embedding,
    lazy::LazyOptions,
    timings,
    units::{self, Variant},
};
use std::sync::{Arc, Mutex};
use support::{Host, error, linker};
use wasmtime::{Engine, Store, Val};

#[path = "../../src/bin/shared/allocator.rs"]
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
            kind = if path.ends_with(".cwasm") || path.ends_with(".tier") { "native-artifact" }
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
    serde_json::json!({"rss_kib_by_mapping": totals, "rollup_kib": rollup, "allocator": allocator_stats()})
}

fn allocator_stats() -> serde_json::Value {
    #[cfg(all(feature = "jemalloc", target_os = "linux"))]
    {
        use std::ffi::c_void;
        // Refresh jemalloc's diagnostic counters. These reads and smaps are
        // deliberately outside any performance comparison.
        unsafe {
            let mut epoch = 1u64;
            let mut size = std::mem::size_of_val(&epoch);
            let _ = tikv_jemalloc_sys::mallctl(c"epoch".as_ptr(), (&mut epoch as *mut u64).cast::<c_void>(),
                &mut size, (&mut epoch as *mut u64).cast::<c_void>(), size);
            let mut stats = std::collections::BTreeMap::new();
            for name in [c"stats.allocated", c"stats.active", c"stats.resident", c"stats.metadata", c"stats.retained"] {
                let mut value = 0usize;
                let mut size = std::mem::size_of_val(&value);
                if tikv_jemalloc_sys::mallctl(name.as_ptr(), (&mut value as *mut usize).cast::<c_void>(),
                    &mut size, std::ptr::null_mut(), 0) == 0 {
                    stats.insert(name.to_string_lossy().into_owned(), value);
                }
            }
            return serde_json::json!(stats);
        }
    }
    #[cfg(not(all(feature = "jemalloc", target_os = "linux")))]
    { serde_json::Value::Null }
}

fn sample(phase: &str) {
    // Diagnostic only. Keep raw per-mapping evidence as well as the summary;
    // addresses can be matched with the GC/linear-memory ranges below and
    // /proc task maps to distinguish reservations from touched pages.
    if let Some(directory) = std::env::var_os("OFFSCRIPT_MEMORY_SMAPS_DIR") {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static SAMPLE: AtomicUsize = AtomicUsize::new(0);
        let directory = std::path::PathBuf::from(directory);
        let index = SAMPLE.fetch_add(1, Ordering::Relaxed);
        let snapshot = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(&directory)?;
            std::fs::write(directory.join(format!("{index:03}.smaps")), std::fs::read("/proc/self/smaps")?)?;
            std::fs::write(directory.join(format!("{index:03}.phase")), phase)?;
            // Present file-code pages attribute resident executable text to
            // symbols without reading (and thereby faulting) that text.
            use std::io::{Read, Seek, SeekFrom};
            let executable = std::env::current_exe()?;
            let mut pagemap = std::fs::File::open("/proc/self/pagemap")?;
            let mut resident = Vec::new();
            for line in std::fs::read_to_string("/proc/self/maps")?.lines() {
                let fields: Vec<_> = line.split_whitespace().collect();
                if fields.get(1).is_none_or(|p| !p.contains('x'))
                    || fields.get(5).is_none_or(|p| std::path::Path::new(p) != executable) { continue; }
                let Some((start, end)) = fields[0].split_once('-') else { continue; };
                let (Ok(start), Ok(end), Ok(offset)) = (u64::from_str_radix(start, 16), u64::from_str_radix(end, 16), u64::from_str_radix(fields[2], 16)) else { continue; };
                // This Linux host uses 4 KiB base pages.
                let mut entries = vec![0u8; ((end - start) / 4096 * 8) as usize];
                pagemap.seek(SeekFrom::Start(start / 4096 * 8))?;
                pagemap.read_exact(&mut entries)?;
                for (page, entry) in entries.chunks_exact(8).enumerate() {
                    if u64::from_le_bytes(entry.try_into().unwrap()) >> 63 != 0 {
                        resident.push(offset + page as u64 * 4096);
                    }
                }
            }
            std::fs::write(directory.join(format!("{index:03}.code-pages.json")), serde_json::to_vec(&resident)?)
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
        "mappings": std::env::var_os("OFFSCRIPT_MEMORY_DETAILS").map(|_| mappings())})
    );
}
fn main() -> Result<()> {
    offscript::target::on_compiler_thread("page-memory", |_| run())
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
    offscript::set_wat_text(false);
    sample("start");
    if std::env::var_os("PROBE_STANDALONE").is_some() {
        timings::set_phase_completion_observer(Some(Arc::new(|name| {
            if matches!(name, "compile" | "load runtime and instantiate" | "run") {
                sample(name);
            }
        })));
        for path in paths {
            let source = std::fs::read_to_string(path)?;
            let output = offscript::run_lazy_program(&source, &LazyOptions {
                tier_threshold: Some(u32::MAX), batch_bytes: 1, ..Default::default()
            }, Default::default())?;
            print!("{output}");
            sample("standalone completed");
        }
        timings::set_phase_completion_observer(None);
        return Ok(());
    }
    let mut config = offscript::runtime_config();
    config.gc_heap_initial_size(8 << 20);
    let quick = std::env::var("PROBE_CONFIG").as_deref() == Ok("bowser");
    if quick {
        config.consume_fuel(false).epoch_interruption(true).compiler_inlining(wasmtime::Inlining::No)
            .gc_heap_initial_size(1 << 20).async_stack_size(8 << 20).max_wasm_stack(4 << 20)
            .offscript_quick_compiler(Some((wasmtime::OptLevel::None, wasmtime::RegallocAlgorithm::Backtracking)));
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
    offscript::configure_gc_heap(&mut store);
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
    let allocation_phases = std::env::var_os("PROBE_ALLOCATIONS").is_some();
    let allocation_phase = |name| matches!(name,
        "tier0 reachable emission" | "tier0 direct preparation" | "tier0 direct setup"
        | "tier0 direct placement" | "tier0 pack final data" | "tier0 encode link records"
        | "script link: names" | "script link: data and registration");
    let seen = Arc::new(Mutex::new(std::collections::HashSet::new()));
    timings::set_phase_observer(Some(Arc::new(move |name| {
        if allocation_phases && allocation_phase(name) {
            sample(&format!("allocation begin {name}"));
        } else if matches!(name, "runtime view" | "lazy batch") && seen.lock().unwrap().insert(name) {
            sample(&format!("first begin {name}"));
        }
    })));
    let seen = Arc::new(Mutex::new(std::collections::HashSet::new()));
    timings::set_phase_completion_observer(Some(Arc::new(move |name| {
        if allocation_phases && allocation_phase(name) {
            sample(&format!("allocation end {name}"));
        } else if matches!(name, "runtime view" | "lazy batch") && seen.lock().unwrap().insert(name) {
            sample(&format!("first end {name}"));
        }
    })));
    for path in paths {
        let source = std::fs::read_to_string(&path).with_context(|| path.clone())?;
        let source_bytes = source.len();
        sample(&format!("{path}: before prepare"));
        let snapshot = embedding::LazyScriptSnapshot::independent(
            Variant::Script,
            Default::default(),
            source,
            0,
            policy.clone(),
        );
        let unit = embedding::compile_lazy_script_snapshot(&snapshot)?;
        eprintln!("page-memory transport {}", serde_json::json!({
            "source": path, "source_bytes": source_bytes,
            "wasm_capacity": unit.unit.wasm.capacity(), "data_capacity": unit.unit.data.capacity(),
            "names_capacity": unit.unit.names.capacity() * std::mem::size_of::<(u32, Vec<u8>)>()
                + unit.unit.names.iter().map(|(_, name)| name.capacity()).sum::<usize>(),
            "functions": unit.program.functions(), "batches": unit.program.batches(),
        }));
        sample(&format!("{path}: prepared"));
        if std::env::var_os("PROBE_RELEASE_PREPARATION").is_some() {
            offscript::target::release_preparation_memory();
            sample(&format!("{path}: preparation pool released"));
        }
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
        sample(&format!("{path}: transport released"));
        entry
            .call(&mut store, &[], &mut [Val::AnyRef(None)])
            .map_err(error)?;
        sample(&format!("{path}: executed"));
        guest(&mut store, instance);
    }
    offscript::target::release_preparation_memory();
    sample("preparation pool released");
    if std::env::var_os("PROBE_IDLE_RELEASE").is_some() {
        std::thread::sleep(std::time::Duration::from_secs(3));
        sample("idle after release");
        let purged = offscript::native_allocator::release_unused_memory();
        sample(if purged { "allocator purged" } else { "allocator release unavailable" });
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
