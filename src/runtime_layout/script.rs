//! Training for the shared Script runtime of ordinary CLI runs: `script.js`,
//! first interpreted (Tier 0), then as native code, each in a fresh Store.
//!
//! It works for any Script runtime other than an HTTP guest's, with or without
//! `node_compat` and `host_fetch`. The Node.js layer adds one step of its own
//! to the script. Nothing fetches: the training host has no network or files.
use crate::{
    JavascriptOptions,
    host::{self, Host},
    lazy::LazyOptions,
    units,
};
use anyhow::{Context, Result, ensure};
use wasmtime::{Engine, Linker, Module, Store};

const SOURCE: &str = include_str!("script.js");
/// As in `script.js`. Wasmtime keeps the ordinary order of functions in which
/// no block ran 32 times.
const ROUNDS: usize = 50;

/// Run the workload on `runtime`, compiled for the Script
/// variant with `options`. Block counters are not atomic: nothing else may run
/// this module meanwhile. Call on a thread with the guest's stack.
pub(super) fn exercise(runtime: &Module, options: JavascriptOptions) -> Result<()> {
    let engine = runtime.engine();
    ensure!(!options.http_guest, "HTTP guests need their own training");
    // This threshold never compiles an interpreted function, so the counts do
    // not depend on when a compilation finishes.
    let interpreted = LazyOptions {
        tier_threshold: Some(u32::MAX),
        batch_bytes: 1,
        ..Default::default()
    };
    let unit = units::compile_program_lazy(SOURCE, options, &interpreted)?;
    let entries = run(engine, runtime, options, &unit.wasm).context("interpreted training")?;
    ensure!(entries > 0, "the training script was not interpreted");
    let unit = units::compile_script(SOURCE, options)?;
    run(engine, runtime, options, &unit.wasm).context("native training")?;
    Ok(())
}

/// Run one unit of `script.js` and check its output. Returns how many times
/// the interpreter was entered.
fn run(engine: &Engine, runtime: &Module, options: JavascriptOptions, unit: &[u8]) -> Result<i32> {
    let convert = |error: wasmtime::Error| anyhow::anyhow!("{error:#}");
    let unit = Module::new(engine, unit).map_err(convert)?;
    let mut linker = host::linker(engine).map_err(convert)?;
    fix_host_inputs(&mut linker).map_err(convert)?;
    // The default host keeps the output and denies files and network.
    let mut store = Store::new(engine, Host::default());
    host::configure_gc_heap(&mut store);
    // The caller can stop a hung training by incrementing the epoch, if its
    // engine checks epochs.
    store.set_epoch_deadline(1);
    let (instance, entry) =
        units::instantiate(&mut store, &linker, runtime, &unit).map_err(convert)?;
    crate::shared_memory::enable(&mut store, &instance)?;
    crate::dynamic::enable(&mut store, instance, units::Variant::Script, options)?;
    let result = entry
        .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
        .and_then(|run| run.call(&mut store, ()))
        .map_err(convert);
    let output = String::from_utf8_lossy(&store.data().stdout).into_owned();
    let code = result.with_context(|| format!("output: {output}"))?;
    ensure!(code == 0, "exit code {code}; output: {output}");
    // Each round makes five shapes, and checks its other results itself.
    let expected: String = (1..=ROUNDS)
        .map(|round| format!("round {round} made {} true\n", round * 5))
        .collect();
    ensure!(output == expected, "unexpected output: {output}");
    instance
        .get_global(&mut store, "global/fs_tier0_entries")
        .and_then(|entries| entries.get(&mut store).i32())
        .context("the runtime does not count interpreter entries")
}

/// Every training must count the same, so the guest's clocks stand still.
fn fix_host_inputs(linker: &mut Linker<Host>) -> wasmtime::Result<()> {
    linker.allow_shadowing(true);
    linker.func_wrap("offscript:js", "now", || -> f64 { 1_700_000_000_000.0 })?;
    linker.func_wrap("offscript:node", "hrtime", || -> i64 { 0 })?;
    linker.func_wrap("offscript:js", "random", || -> wasmtime::Result<f64> {
        wasmtime::bail!("the training script must not use Math.random")
    })?;
    Ok(())
}
