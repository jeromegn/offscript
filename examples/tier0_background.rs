//! Bowser-shaped worker/install harness and per-turn latency probe.
//! source.js sync|background threshold [turn.js ...]
#[path = "tier0/support.rs"]
mod support;
use anyhow::{Context, Result, ensure};
use ferroscript::{
    embedding,
    lazy::LazyOptions,
    units::{self, Variant},
};
use std::time::Instant;
use support::{Host, error, linker};
use wasmtime::{Engine, Module, Store};

fn main() -> Result<()> {
    ferroscript::target::on_compiler_thread("tier0-background", |_| run())
}
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let source = std::fs::read_to_string(
        args.get(1)
            .context("source.js sync|background threshold [turn.js ...]")?,
    )?;
    let background = args.get(2).context("mode")? == "background";
    let threshold = args.get(3).context("threshold")?.parse()?;
    ferroscript::set_wat_text(false);
    let mut config = ferroscript::runtime_config();
    config
        .consume_fuel(false)
        .epoch_interruption(true)
        .compiler_inlining(wasmtime::Inlining::No)
        .gc_heap_initial_size(1 << 20)
        .async_stack_size(8 << 20)
        .max_wasm_stack(4 << 20)
        .ferroscript_quick_compiler(Some((
            wasmtime::OptLevel::None,
            wasmtime::RegallocAlgorithm::Backtracking,
        )));
    let engine = Engine::new(&config).map_err(error)?;
    let runtime = units::runtime(Variant::Script, Default::default())?;
    let base = units::runtime_module(
        &engine,
        Variant::Script,
        Default::default(),
        &runtime.manifest.id,
        || Ok(runtime.wasm.clone()),
    )?;
    let started = Instant::now();
    let artifact = runtime.compile_lazy_program(
        &[&source, "__fsDrain();"],
        &LazyOptions {
            tier_threshold: Some(threshold),
            batch_bytes: 1,
            ..Default::default()
        },
    )?;
    let module = units::quick_module(&engine, &artifact.wasm)?;
    let prepare_ms = started.elapsed().as_secs_f64() * 1e3;
    let mut host = Host::default();
    host.state.enable_lazy_profiling(true);
    let mut store = Store::new(&engine, host);
    store.set_epoch_deadline(1);
    ferroscript::configure_gc_heap(&mut store);
    let (instance, unit) =
        units::instantiate(&mut store, &linker(&engine)?, &base, &module).map_err(error)?;
    embedding::enable_dynamic(&mut store, instance, Variant::Script, Default::default())?;
    if background {
        embedding::enable_background_tier_up(&mut store, 64)?;
    }
    let mut turns = Vec::new();
    let mut entries = vec![
        unit.get_func(&mut store, "wasi:cli/run@0.2.1#run")
            .context("entry")?,
    ];
    // Additional turns are compiled before execution; changing the arena/tables
    // while a worker runs is also covered by the library harness.
    for path in args.iter().skip(4) {
        let text = std::fs::read_to_string(path)?;
        let script = embedding::compile_script_unit(&mut store, &text)?;
        let native = units::quick_module(&engine, &script.wasm)?;
        entries.push(embedding::link_script_unit(&mut store, &script, &native)?);
    }
    let mut initial = true;
    for entry in entries {
        let started = Instant::now();
        let mut result = [if initial {
            wasmtime::Val::I32(0)
        } else {
            wasmtime::Val::AnyRef(None)
        }];
        entry.call(&mut store, &[], &mut result).map_err(error)?;
        if initial {
            ensure!(result[0].i32() == Some(0), "script failed");
            initial = false;
        }
        let execute_ms = started.elapsed().as_secs_f64() * 1e3;
        let profiles = store.data_mut().state.take_lazy_profiles();
        let started = Instant::now();
        let requests = if background {
            embedding::take_tier_up_requests(&mut store)?
        } else {
            Vec::new()
        };
        let snapshot_ms = started.elapsed().as_secs_f64() * 1e3;
        let functions: usize = requests.iter().map(|r| r.functions()).sum();
        let batches = requests.len();
        let worker_engine = engine.clone();
        let worker = std::thread::spawn(move || -> Result<_> {
            let started = Instant::now();
            let compiled = requests
                .into_iter()
                .map(|r| {
                    r.compile(&worker_engine, |e, wasm, _| {
                        Module::new(e, wasm).map_err(error)
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            Ok((compiled, started.elapsed().as_secs_f64() * 1e3))
        });
        // A real host runs its event loop here and receives results later. This
        // probe joins outside the timed page-thread work to finish each sample.
        let (compiled, worker_ms) = worker.join().unwrap()?;
        let started = Instant::now();
        for result in compiled {
            ensure!(
                embedding::install_tier_up(&mut store, result)?,
                "stale result"
            );
        }
        let install_ms = started.elapsed().as_secs_f64() * 1e3;
        turns.push(serde_json::json!({"execute_ms":execute_ms,"snapshot_ms":snapshot_ms,"install_ms":install_ms,
            "worker_ms":worker_ms,"functions":functions,"modules":batches,"page_thread":embedding::take_tier_up_totals(&mut store),
            "sync_tierups":profiles.len(),"sync_wait_ms":profiles.iter().map(|p|p.total_ms).sum::<f64>()}));
    }
    println!(
        "{}",
        serde_json::json!({"background":background,"prepare_ms":prepare_ms,"turns":turns,
        "output":String::from_utf8_lossy(&store.data().output)})
    );
    Ok(())
}
