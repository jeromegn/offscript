//! Warm a real linked tiered program before an acknowledged perf instruction
//! window. Input defines __tier0Run(); use bench/tier0/steady.py's Zoo drivers.
#[path = "../bench/tier0/counters.rs"]
mod counters;
#[path = "tier0/support.rs"]
mod support;
use anyhow::{Context, Result, ensure};
use ferroscript::{
    embedding,
    lazy::LazyOptions,
    units::{self, Variant},
};
use support::{Host, error, linker};
use wasmtime::{Engine, Module, Store, Val};

fn main() -> Result<()> {
    ferroscript::target::on_compiler_thread("tier0-steady", |_| run())
}
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let source = std::fs::read_to_string(args.get(1).context("source.js eager|2 repetitions")?)?;
    let policy = match args.get(2).map(String::as_str) {
        Some("eager") => None,
        Some(value) => Some(LazyOptions {
            tier_threshold: Some(value.parse()?),
            batch_bytes: 1,
            ..Default::default()
        }),
        None => anyhow::bail!("missing policy"),
    };
    let repetitions: usize = args.get(3).context("repetitions")?.parse()?;
    ferroscript::set_wat_text(false);
    let mut config = ferroscript::runtime_config();
    config.gc_heap_initial_size(8 << 20);
    let engine = Engine::new(&config).map_err(error)?;
    let runtime = units::runtime(Variant::Script, Default::default())?;
    // Reuse the same trusted private runtime cache as CLI units. Compilation
    // and deserialization both stay outside the acknowledged perf window.
    let base = units::runtime_module(
        &engine,
        Variant::Script,
        Default::default(),
        &runtime.manifest.id,
        || Ok(runtime.wasm.clone()),
    )?;
    let sources = [&*source, "__fsDrain();"];
    let artifact = match policy {
        Some(ref policy) => runtime.compile_lazy_program(&sources, policy)?,
        None => runtime.compile(&sources, |_, _| {})?,
    };
    let module = Module::new(&engine, &artifact.wasm).map_err(error)?;
    let mut host = Host::default();
    host.state.enable_lazy_profiling(true);
    let mut store = Store::new(&engine, host);
    store.set_epoch_deadline(1);
    ferroscript::configure_gc_heap(&mut store);
    let (instance, unit) =
        units::instantiate(&mut store, &linker(&engine)?, &base, &module).map_err(error)?;
    embedding::enable_dynamic(&mut store, instance, Variant::Script, Default::default())?;
    let background = std::env::var("TIER0_STEADY_BACKGROUND").as_deref() == Ok("1");
    if background { embedding::enable_background_tier_up(&mut store, 64)?; }
    let entry = unit
        .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
        .map_err(error)?;
    ensure!(
        entry.call(&mut store, ()).map_err(error)? == 0,
        "setup failed"
    );
    let command = embedding::compile_script_unit(&mut store, "__tier0Run();")?;
    let command_module = Module::new(&engine, &command.wasm).map_err(error)?;
    let entry = embedding::link_script_unit(&mut store, &command, &command_module)?;
    let mut results = [Val::AnyRef(None)];
    let warmups: usize = std::env::var("TIER0_STEADY_WARMUPS").ok().map(|s| s.parse()).transpose()?.unwrap_or(2);
    ensure!((2..=8).contains(&warmups), "warmups must be 2..=8");
    for _ in 0..warmups {
        entry.call(&mut store, &[], &mut results).map_err(error)?;
        if background {
            for request in embedding::take_tier_up_requests(&mut store)? {
                let engine = engine.clone();
                let compiled = std::thread::spawn(move || request.compile(&engine,
                    |engine, wasm, _| Module::new(engine, wasm).map_err(error))).join().unwrap()?;
                ensure!(embedding::install_tier_up(&mut store, compiled)?, "stale tier-up");
            }
        }
    }
    let warm_compiles = store.data_mut().state.take_lazy_profiles().len()
        + embedding::take_tier_up_totals(&mut store).requests as usize;
    let entries = instance
        .get_global(&mut store, "global/fs_tier0_entries")
        .unwrap();
    let before = entries.get(&mut store).i32().unwrap();
    let mut counters = counters::Counters::open()?;
    counters.set(true)?;
    let start = std::time::Instant::now();
    for _ in 0..repetitions {
        entry.call(&mut store, &[], &mut results).map_err(error)?;
    }
    let elapsed = start.elapsed().as_secs_f64();
    counters.set(false)?;
    let cold_compiles = store.data_mut().state.take_lazy_profiles().len()
        + embedding::take_tier_up_totals(&mut store).requests as usize;
    let cold_entries = entries.get(&mut store).i32().unwrap() - before;
    ensure!(
        cold_compiles == 0,
        "{cold_compiles} compilations inside the steady window"
    );
    let top = instance
        .get_global(&mut store, "global/fs_tier0_top")
        .unwrap()
        .get(&mut store)
        .i32()
        .unwrap();
    ensure!(top == 0, "register window leaked");
    println!(
        "{}",
        serde_json::json!({"seconds":elapsed, "repetitions":repetitions, "warmups":warmups, "warm_compiles":warm_compiles,
        "warm_interpreter_entries":before, "steady_interpreter_entries":cold_entries, "steady_compiles":cold_compiles,
        "output":String::from_utf8(store.data().output.clone())?})
    );
    Ok(())
}
