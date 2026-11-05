//! Guest-heap retention after a linked suspension fixture and full collection.
//! Input is an ordinary script; policy is eager, inf or a numeric threshold.
#[path = "tier0/support.rs"]
mod support;
use anyhow::{Context, Result, ensure};
use ferroscript::{
    JavascriptOptions, embedding,
    lazy::LazyOptions,
    units::{self, Variant},
};
use support::{Host, error, linker};
use wasmtime::{Engine, Module, Store};

fn main() -> Result<()> {
    ferroscript::target::on_compiler_thread("tier0-steady", |_| run())
}
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--corpus") {
        return corpus(&args);
    }
    let source = std::fs::read_to_string(args.get(1).context("source.js eager|2 repetitions")?)?;
    let policy = match args.get(2).map(String::as_str) {
        Some("eager") => None,
        Some(value) => Some(LazyOptions {
            tier_threshold: Some(if value == "inf" {
                u32::MAX
            } else {
                value.parse()?
            }),
            batch_bytes: 1,
            ..Default::default()
        }),
        None => anyhow::bail!("missing policy"),
    };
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
    let entry = unit
        .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
        .map_err(error)?;
    ensure!(
        entry.call(&mut store, ()).map_err(error)? == 0,
        "setup failed"
    );
    store.gc(None).map_err(error)?;
    let live = store.gc_heap_allocated_bytes();
    let statistics = store.gc_heap_object_statistics().map_err(error)?;
    let compiles = store.data_mut().state.take_lazy_profiles().len();
    let entries = instance
        .get_global(&mut store, "global/fs_tier0_entries")
        .unwrap()
        .get(&mut store)
        .i32()
        .unwrap();
    let top = instance
        .get_global(&mut store, "global/fs_tier0_top")
        .unwrap()
        .get(&mut store)
        .i32()
        .unwrap();
    ensure!(top == 0, "register window leaked");
    println!(
        "{}",
        serde_json::json!({"live_guest_bytes":live, "guest_capacity_bytes":store.gc_heap_capacity(),
            "guest_object_statistics":statistics, "interpreter_entries":entries, "compiles":compiles,
            "output":String::from_utf8(store.data().output.clone())?})
    );
    Ok(())
}

/// The corpus needs exact source bytes (including CRLF) and unbounded per-case
/// stdout. The conformance batch adapter deliberately caps its retained output.
fn corpus(args: &[String]) -> Result<()> {
    let threshold = match args.get(2).map(String::as_str) {
        Some("inf") => u32::MAX,
        Some(value) => value.parse()?,
        None => anyhow::bail!("--corpus inf|2 default|unoptimized [filter]"),
    };
    let options = match args.get(3).map(String::as_str) {
        Some("unoptimized") => JavascriptOptions::UNOPTIMIZED,
        _ => Default::default(),
    };
    let mut files: Vec<_> = std::fs::read_dir("tests/js")?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<_>>()?;
    files.retain(|path| {
        path.extension().is_some_and(|ext| ext == "js")
            && args
                .get(4)
                .is_none_or(|filter| path.file_name().unwrap().to_string_lossy().contains(filter))
    });
    files.sort();
    ferroscript::set_wat_text(false);
    let mut config = ferroscript::runtime_config();
    config.compiler_inlining(wasmtime::Inlining::No);
    let engine = Engine::new(&config).map_err(error)?;
    let runtime = units::runtime(Variant::Script, options)?;
    let base = units::runtime_module(
        &engine,
        Variant::Script,
        options,
        &runtime.manifest.id,
        || Ok(runtime.wasm.clone()),
    )?;
    let policy = LazyOptions {
        tier_threshold: Some(threshold),
        batch_bytes: 1,
        ..Default::default()
    };
    let mut failures = Vec::new();
    let mut entries = 0u64;
    let mut compiles = 0;
    for path in &files {
        let result = (|| -> Result<()> {
            let source = std::fs::read_to_string(path)?;
            let artifact = runtime.compile_lazy_program(&[&source, "__fsDrain();"], &policy)?;
            let module = Module::new(&engine, &artifact.wasm).map_err(error)?;
            let mut host = Host::default();
            host.state.enable_lazy_profiling(true);
            let mut store = Store::new(&engine, host);
            store.set_epoch_deadline(1);
            ferroscript::configure_gc_heap(&mut store);
            let (instance, unit) =
                units::instantiate(&mut store, &linker(&engine)?, &base, &module).map_err(error)?;
            embedding::enable_dynamic(&mut store, instance, Variant::Script, options)?;
            let entry = unit
                .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
                .map_err(error)?;
            let code = entry.call(&mut store, ()).map_err(error)?;
            entries += instance
                .get_global(&mut store, "global/fs_tier0_entries")
                .unwrap()
                .get(&mut store)
                .i32()
                .unwrap() as u64;
            compiles += store.data_mut().state.take_lazy_profiles().len();
            let output = String::from_utf8(store.data().output.clone())?;
            ensure!(code == 0, "exit {code}: {output}");
            if path.with_extension("stdout").exists() {
                let expected = std::fs::read_to_string(path.with_extension("stdout"))?;
                ensure!(output == expected, "output mismatch: {output:?}");
            }
            let top = instance
                .get_global(&mut store, "global/fs_tier0_top")
                .unwrap()
                .get(&mut store)
                .i32()
                .unwrap();
            ensure!(top == 0, "register stack leaked: {top}");
            Ok(())
        })();
        if let Err(error) = result {
            failures.push(serde_json::json!({"file":path, "error":format!("{error:#}")}));
        }
    }
    println!(
        "{}",
        serde_json::json!({"cases":files.len(), "passed":files.len()-failures.len(), "failures":failures, "interpreter_entries":entries,"compiles":compiles})
    );
    ensure!(failures.is_empty(), "corpus failures");
    Ok(())
}
