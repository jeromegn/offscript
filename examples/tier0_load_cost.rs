//! Isolated cold-load phase windows. See bench/tier0/load-cost.py.
#[path = "../src/bin/shared/allocator.rs"]
mod native_allocator;
#[path = "../bench/tier0/counters.rs"]
mod counters;
#[path = "tier0/support.rs"]
mod support;
#[path = "tier0/helper_counts.rs"]
mod helper_counts;
use anyhow::{Context, Result, ensure};
use ferroscript::{embedding, lazy::LazyOptions, timings, units::{self, Variant}};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use support::{Host, error, linker};
use wasmtime::{Engine, Module, Store};
fn main() -> Result<()> {
    ferroscript::target::on_compiler_thread("tier0-load-cost", |_| run())
}
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let source = std::fs::read_to_string(args.get(1).context("source.js PHASE")?)?;
    let phase = args.get(2).context("phase")?.clone();
    let counters = Arc::new(Mutex::new(counters::Counters::open()?));
    let samples = Arc::new(Mutex::new(Vec::new()));
    let active = Arc::new(Mutex::new(Vec::new()));
    let (c, a, p) = (counters.clone(), active.clone(), phase.clone());
    timings::set_phase_observer(Some(Arc::new(move |name| {
        if name == p {
            c.lock().unwrap().set(true).unwrap();
            a.lock().unwrap().push(Instant::now());
        }
    })));
    let (c, a, p, s) = (counters, active, phase.clone(), samples.clone());
    timings::set_phase_completion_observer(Some(Arc::new(move |name| {
        if name == p {
            let elapsed = a.lock().unwrap().pop().expect("phase paired").elapsed().as_secs_f64();
            c.lock().unwrap().set(false).unwrap();
            s.lock().unwrap().push(elapsed);
        }
    })));
    ferroscript::set_wat_text(false);
    let total = timings::phase("total");
    let bowser = std::env::var("PROBE_CONFIG").is_ok_and(|value| value == "bowser");
    if std::env::var("PROBE_HOST").is_ok_and(|value| value == "cli") {
        ensure!(!bowser, "Bowser configuration uses the embedding probe");
        let policy = LazyOptions { tier_threshold: Some(ferroscript::tier0::threshold()?.unwrap_or(1000)), batch_bytes: 1, ..Default::default() };
        let output = ferroscript::run_lazy_program(&source, &policy, Default::default())?;
        drop(total);
        timings::set_phase_observer(None);
        timings::set_phase_completion_observer(None);
        println!("{}", serde_json::json!({"phase":phase, "configuration":"cli", "host":"cli",
            "seconds":*samples.lock().unwrap(), "output":output}));
        return Ok(());
    }
    let (engine, runtime, base) = timings::time("runtime", || -> Result<_> {
        let mut config = ferroscript::runtime_config();
        config.gc_heap_initial_size(8 << 20);
        if bowser {
            config.consume_fuel(false).epoch_interruption(true)
                .compiler_inlining(wasmtime::Inlining::No)
                .gc_heap_initial_size(1 << 20).async_stack_size(8 << 20).max_wasm_stack(4 << 20)
                .ferroscript_quick_compiler(Some((wasmtime::OptLevel::None, wasmtime::RegallocAlgorithm::Backtracking)));
        }
        let engine = Engine::new(&config).map_err(error)?;
        let runtime = units::runtime(Variant::Script, Default::default())?;
        let base = units::runtime_module(&engine, Variant::Script, Default::default(), &runtime.manifest.id, || Ok(runtime.wasm.clone()))?;
        Ok((engine, runtime, base))
    })?;
    let threshold = ferroscript::tier0::threshold()?.unwrap_or(1000);
    let policy = LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
    let (artifact, frontend) = timings::capture(|| timings::time("frontend", || runtime.compile_lazy_program(&[&source, "__fsDrain();"], &policy)));
    let artifact = artifact?;
    // Match the CLI's default lazy bootstrap: Full is independent of
    // FERROSCRIPT_QUICK_UNITS, which applies to ordinary program units.
    let counted = std::env::var_os("PROBE_HELPER_COUNTS").map(|_| helper_counts::instrument(&artifact.wasm)).transpose()?;
    let wasm = counted.as_ref().map_or(artifact.wasm.as_slice(), |counted| counted.wasm.as_slice());
    let module = timings::time("native", || {
        if bowser { units::quick_module(&engine, wasm) }
        else { Module::new(&engine, wasm).map_err(error) }
    })?;
    if let Some(path) = std::env::var_os("PROBE_ARTIFACT") {
        let path = std::path::PathBuf::from(path);
        std::fs::write(path.with_extension("wasm"), wasm)?;
        std::fs::write(path.with_extension("cwasm"), module.serialize().map_err(error)?)?;
    }
    let (mut store, instance, unit) = timings::time("instantiate", || -> Result<_> {
        let mut host = Host::default();
        host.state.enable_lazy_profiling(true);
        let mut store = Store::new(&engine, host);
        store.set_epoch_deadline(1);
        ferroscript::configure_gc_heap(&mut store);
        let (instance, unit) = units::instantiate(&mut store, &linker(&engine)?, &base, &module).map_err(error)?;
        embedding::enable_dynamic(&mut store, instance, Variant::Script, Default::default())?;
        Ok((store, instance, unit))
    })?;
    let entry = unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").map_err(error)?;
    let status = timings::time("execute", || entry.call(&mut store, ()).map_err(error))?;
    ensure!(status == 0, "load status {status}");
    if let (Some(counted), Some(path)) = (&counted, std::env::var_os("PROBE_HELPER_COUNTS")) {
        std::fs::write(path, serde_json::to_vec_pretty(&counted.report(&mut store, &unit)?)?)?;
    }
    drop(total);
    timings::set_phase_observer(None);
    timings::set_phase_completion_observer(None);
    let entries = instance.get_global(&mut store, "global/fs_tier0_entries").unwrap().get(&mut store).i32().unwrap();
    let constant_slots = instance.get_table(&mut store, "table/fs_tier0_constants").map(|table| table.size(&store));
    let register_capacity = instance.get_table(&mut store, "table/fs_tier0_registers").map(|table| table.size(&store));
    println!("{}", serde_json::json!({"phase":phase, "configuration":if bowser { "bowser" } else { "cli" }, "seconds":*samples.lock().unwrap(), "entries":entries,
        "constant_reference_slots":constant_slots, "register_reference_capacity":register_capacity,
        "tierups":store.data_mut().state.take_lazy_profiles().len(), "output":String::from_utf8_lossy(&store.data().output),
        "frontend":frontend.iter().map(|r|serde_json::json!({"name":r.name,"ms":r.duration_ms,"depth":r.depth})).collect::<Vec<_>>()}));
    Ok(())
}
