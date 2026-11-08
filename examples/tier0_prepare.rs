//! Source-cold independent-unit preparation, with fixed runtime/engines excluded.
#[cfg(all(feature = "probe-native-allocator", not(feature = "probe-allocation-accounting")))]
#[path = "../src/bin/shared/allocator.rs"]
mod native_allocator;
#[path = "../bench/tier0/counters.rs"]
mod counters;
#[cfg(feature = "probe-allocation-accounting")]
#[path = "tier0/allocation_accounting.rs"]
mod allocation_accounting;
#[cfg(not(feature = "probe-allocation-accounting"))]
mod allocation_accounting {
    pub fn enable() {}
    pub fn checkpoint(_: &'static str, _: bool) {}
    pub fn report() -> serde_json::Value { serde_json::Value::Null }
}
#[path = "tier0/support.rs"]
mod support;
#[path = "tier0/entry_template.rs"]
mod entry_template;
use anyhow::{Context, Result, ensure};
use ferroscript::{embedding, lazy::LazyOptions, timings, units::{self, Variant}};
use std::{sync::{Arc, Mutex}, time::Instant};
use support::{Host, error, linker};
use wasmtime::{Engine, Module, Store};

fn native(engine: &Engine, wasm: &[u8], quick: bool) -> Result<Module> {
    units::script_module(engine, wasm, !quick)
}
fn start(engine: &Engine, base: &Module, module: &Module) -> Result<(Store<Host>, wasmtime::Instance)> {
    let mut store = Store::new(engine, Host::default());
    store.set_epoch_deadline(1);
    ferroscript::configure_gc_heap(&mut store);
    let (instance, unit) = units::instantiate(&mut store, &linker(engine)?, base, module).map_err(error)?;
    embedding::enable_dynamic(&mut store, instance, Variant::Script, Default::default())?;
    ensure!(unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").map_err(error)?.call(&mut store, ()).map_err(error)? == 0, "shell failed");
    Ok((store, instance))
}
fn main() -> Result<()> {
    #[cfg(all(feature = "probe-glibc-allocator", not(feature = "probe-native-allocator")))]
    // SAFETY: this executable has not spawned its compiler worker yet.
    unsafe { ferroscript::native_allocator::configure_system_allocator_for_preparation(); }
    allocation_accounting::enable();
    ferroscript::target::on_compiler_thread("tier0-prepare", |_| run())
}
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let source = std::fs::read_to_string(args.get(1).context("source.js PHASE")?)?;
    let source_bytes = source.len();
    if std::env::var_os("PROBE_SCOPE_STATS").is_some() {
        let arena = oxc_allocator::Allocator::default();
        let parsed = oxc_parser::Parser::new(&arena, &source, oxc_span::SourceType::script()).parse();
        ensure!(parsed.diagnostics.is_empty(), "scope probe parse diagnostics");
        let checked = oxc_semantic::SemanticBuilder::new_compiler().build(&parsed.program);
        ensure!(checked.diagnostics.is_empty(), "scope probe semantic diagnostics");
        let scopes = checked.semantic.scoping();
        println!("{}", serde_json::json!({"source_bytes":source_bytes,"arena_bytes":arena.used_bytes(),
            "scopes":scopes.scopes_len(),"symbols":scopes.symbols_len(),"references":scopes.references_len()}));
        return Ok(());
    }
    let phase = args.get(2).context("phase")?.clone();
    let quick = std::env::var("PROBE_CONFIG").as_deref() == Ok("bowser");
    ferroscript::set_wat_text(false);
    let mut config = ferroscript::runtime_config();
    config.gc_heap_initial_size(8 << 20);
    if quick {
        config.consume_fuel(false).epoch_interruption(true).compiler_inlining(wasmtime::Inlining::No)
            .gc_heap_initial_size(1 << 20).async_stack_size(8 << 20).max_wasm_stack(4 << 20)
            .ferroscript_quick_compiler(Some((wasmtime::OptLevel::None, wasmtime::RegallocAlgorithm::Backtracking)));
    }
    let engine = Engine::new(&config).map_err(error)?;
    let runtime = units::runtime(Variant::Script, Default::default())?;
    let base = units::runtime_module(&engine, Variant::Script, Default::default(), &runtime.manifest.id, || Ok(runtime.wasm.clone()))?;
    let policy = LazyOptions { tier_threshold: Some(1000), batch_bytes: 1, ..Default::default() };
    let seed = runtime.compile_lazy_program(&["/a/.test('a'); new Intl.NumberFormat('en').format(1); Temporal.Now.instant(); 'a'.normalize();", "__fsDrain();"], &policy)?;
    drop(start(&engine, &base, &native(&engine, &seed.wasm, quick)?)?);
    let empty = runtime.compile_lazy_program(&["", "__fsDrain();"], &policy)?;
    let empty_module = native(&engine, &empty.wasm, quick)?;
    let (mut store, mut instance) = start(&engine, &base, &empty_module)?;
    // Fixed entry code is shared runtime work; leave the compiler worker cold.
    drop(units::prepare_tier0_entry(&engine, &runtime, !quick)?);
    // Optional page/worker prefix. Compile on this same thread before the
    // measured source, without keeping its prepared artifact alive.
    if let Some(prefix) = std::env::var_os("PROBE_PREPARE_PREFIX") {
        let source = std::fs::read_to_string(prefix)?;
        let snapshot = embedding::LazyScriptSnapshot::independent(Variant::Script, Default::default(), source, 0, policy.clone());
        drop(embedding::compile_lazy_script_snapshot(&snapshot)?);
    }
    // Optional steady compiler-worker comparison; default remains source-cold.
    let warmups = if std::env::var_os("PROBE_WARM_PREPARE").is_some() {
        std::env::var("PROBE_PREPARE_WARMUPS").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(1)
    } else { 0 };
    for _ in 0..warmups {
        let snapshot = embedding::LazyScriptSnapshot::independent(Variant::Script, Default::default(), source.clone(), 0, policy.clone());
        drop(embedding::compile_lazy_script_snapshot(&snapshot)?);
    }
    let counters = Arc::new(Mutex::new(counters::Counters::open()?));
    let samples = Arc::new(Mutex::new(Vec::new()));
    let active = Arc::new(Mutex::new(Vec::new()));
    allocation_accounting::checkpoint("measurement", true);
    let (c, a, p) = (counters.clone(), active.clone(), phase.clone());
    timings::set_phase_observer(Some(Arc::new(move |name| {
        allocation_accounting::checkpoint(name, true);
        if name == p { c.lock().unwrap().set(true).unwrap(); a.lock().unwrap().push(Instant::now()); }
    })));
    let (c, a, p, s) = (counters, active, phase.clone(), samples.clone());
    // Isolate a frontend phase's process high-water mark without letting later
    // AST/catalog/emission work overwrite it. Seed runs have no matching phase.
    let stop_after_phase = std::env::var_os("PROBE_STOP_AFTER_PHASE").is_some();
    timings::set_phase_completion_observer(Some(Arc::new(move |name| {
        allocation_accounting::checkpoint(name, false);
        if name == p {
            let elapsed = a.lock().unwrap().pop().unwrap().elapsed().as_secs_f64();
            c.lock().unwrap().set(false).unwrap(); s.lock().unwrap().push(elapsed);
            if stop_after_phase {
                println!("{}", serde_json::json!({"phase":p,"seconds":[elapsed],"partial":true}));
                std::process::exit(0);
            }
        }
    })));
    let repeats: usize = std::env::var("PROBE_REPEAT").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    // Browser inline scripts share a running realm. Keep the default isolated
    // placement for the cold-source benchmark, and opt in to cumulative links.
    let same_realm = std::env::var_os("PROBE_REPEAT_SAME_REALM").is_some();
    let link_timings = std::env::var_os("PROBE_LINK_TIMINGS").is_some();
    let run_each = std::env::var_os("PROBE_RUN_EACH").is_some();
    let mut iteration = 0;
    let (unit, module, entry, frontend, linking, physical_start) = loop {
        let source = source.clone();
        let policy = policy.clone();
        let total = timings::phase("total");
        let (unit, frontend) = timings::capture(|| timings::time("frontend", || -> Result<_> {
            let snapshot = embedding::LazyScriptSnapshot::independent(Variant::Script, Default::default(), source, 0, policy);
            let key = snapshot.cache_key_material()?;
            ensure!(!key.is_empty(), "cache key missing");
            embedding::compile_lazy_script_snapshot(&snapshot)
        }));
        let unit = unit?;
        if std::env::var_os("PROBE_RELEASE_PREPARATION").is_some() {
            ferroscript::target::release_preparation_memory();
        }
        let mut link = || -> Result<_> {
            let module = timings::time("native", || native(&engine, &unit.unit.wasm, quick))?;
            let physical_start = instance.get_memory(&mut store, "memory").context("runtime memory")?.data_size(&store) as u32;
            let entry = timings::time("link", || embedding::link_lazy_script_unit(&mut store, &unit, &module))?;
            Ok((module, physical_start, entry))
        };
        let (linked, linking) = if link_timings { timings::capture(link) } else { (link(), Vec::new()) };
        let (module, physical_start, entry) = linked?;
        drop(total);
        // Execution affects subsequent scripts' realm state, but stays outside
        // the preparation counters, just like the existing PROBE_RUN path.
        if run_each { entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).map_err(error)?; }
        iteration += 1;
        if iteration >= repeats { break (unit, module, entry, frontend, linking, physical_start); }
        // Keep each repeated preparation in a fresh realm; startup is unmeasured.
        if !same_realm { (store, instance) = start(&engine, &base, &empty_module)?; }
    };
    if std::env::var_os("PROBE_RUN").is_some() {
        entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).map_err(error)?;
        let revisits: usize = std::env::var("PROBE_REVISITS").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
        for _ in 0..revisits {
            let (mut store, _) = start(&engine, &base, &empty_module)?;
            let entry = embedding::link_lazy_script_unit(&mut store, &unit, &module)?;
            entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).map_err(error)?;
        }
    }
    let template = if std::env::var_os("PROBE_ENTRY_TEMPLATE").is_some() {
        let record = entry_template::record(&unit.unit.wasm)?;
        let physical = physical_start.checked_add(record.checked_sub(unit.unit.data_start).context("template record precedes data")?).context("template record overflow")?;
        Some(entry_template::run(&engine, &runtime, &module, &mut store, instance, physical, quick)?)
    } else { None };
    timings::set_phase_observer(None);
    timings::set_phase_completion_observer(None);
    let _ = entry;
    println!("{}", serde_json::json!({"phase":phase, "configuration":if quick {"bowser"} else {"cli"}, "source_bytes":source_bytes,
        "seconds":*samples.lock().unwrap(), "compile_only":template.is_none(), "shared_entry":unit.uses_shared_entry()?, "template":template, "wasm_bytes":unit.unit.wasm.len(), "native_text_bytes":module.text().len(),
        "same_realm":same_realm, "linking":linking.iter().map(|r|serde_json::json!({"name":r.name,"ms":r.duration_ms,"depth":r.depth})).collect::<Vec<_>>(),
        "allocations":allocation_accounting::report(), "frontend":frontend.iter().map(|r|serde_json::json!({"name":r.name,"ms":r.duration_ms,"depth":r.depth})).collect::<Vec<_>>()}));
    Ok(())
}
