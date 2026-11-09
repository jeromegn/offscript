//! Diagnostic entry counters for the fixed-work runtime profile matrix.
//! Prepare the counted runtime once, then run each script against it. Normal
//! runtime/unit caches are never populated with the instrumented modules.
#[path = "runtime_helpers/counts.rs"]
mod counts;
#[path = "tier0/support.rs"]
mod support;
use anyhow::{Context, Result, ensure};
use ferroscript::{
    embedding,
    units::{self, Variant},
};
use std::{collections::BTreeMap, path::Path};
use support::{Host, error};
use wasmtime::{Engine, Module, Store};

fn main() -> Result<()> {
    ferroscript::target::on_compiler_thread("helper-counts", |_| run())
}
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let mode = args
        .get(1)
        .context("prepare DIR | run DIR SOURCE [tiered]")?;
    let directory = Path::new(args.get(2).context("runtime directory")?);
    let engine = Engine::new(&ferroscript::runtime_config()).map_err(error)?;
    let runtime = units::runtime(Variant::Script, Default::default())?;
    if mode == "prepare" {
        std::fs::create_dir_all(directory)?;
        let counted = counts::instrument(&runtime.wasm, true)?;
        let module = Module::new(&engine, &counted.wasm).map_err(error)?;
        std::fs::write(
            directory.join("runtime.cwasm"),
            module.serialize().map_err(error)?,
        )?;
        std::fs::write(directory.join("original.wasm"), &runtime.wasm)?;
        std::fs::write(
            directory.join("names.json"),
            serde_json::to_vec(&counted.names)?,
        )?;
        return Ok(());
    }
    ensure!(mode == "run", "expected prepare or run");
    let source = std::fs::read_to_string(args.get(3).context("source.js")?)?;
    // SAFETY: this diagnostic only reads its own prepare-mode artifact. Do not
    // point it at serialized modules supplied by untrusted sources.
    let base = unsafe { Module::deserialize_file(&engine, directory.join("runtime.cwasm")) }
        .map_err(error)?;
    let names = serde_json::from_slice(&std::fs::read(directory.join("names.json"))?)?;
    let counted_runtime = counts::Counted {
        wasm: Vec::new(),
        names,
    };
    let artifact = if args.get(4).is_some_and(|arg| arg == "tiered") {
        runtime.compile_lazy_program(
            &[&source, "__fsDrain();"],
            &ferroscript::lazy::LazyOptions {
                tier_threshold: Some(1000),
                ..Default::default()
            },
        )?
    } else {
        runtime.compile(&[&source, "__fsDrain();"], |_, _| {})?
    };
    let counted = counts::instrument(&artifact.wasm, false)?;
    let module = Module::new(&engine, &counted.wasm).map_err(error)?;
    let mut store = Store::new(&engine, Host::default());
    ferroscript::configure_gc_heap(&mut store);
    let (instance, unit) =
        units::instantiate(&mut store, &support::linker(&engine)?, &base, &module)
            .map_err(error)?;
    embedding::enable_dynamic(&mut store, instance, Variant::Script, Default::default())?;
    let run = unit
        .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
        .map_err(error)?;
    ensure!(
        run.call(&mut store, ()).map_err(error)? == 0,
        "script failed"
    );
    let mut entries = BTreeMap::<String, i64>::new();
    for (code, owner) in [(&counted_runtime, &instance), (&counted, &unit)] {
        let report = code.report(&mut store, owner)?;
        for row in report["rows"].as_array().unwrap() {
            *entries
                .entry(row["name"].as_str().unwrap().to_owned())
                .or_default() += row["entries"].as_i64().unwrap();
        }
    }
    println!(
        "{}",
        serde_json::json!({"entries":entries,
        "stdout":String::from_utf8_lossy(&store.data().output),
        "unit_helpers":"initial unit only; dynamic-unit-local entries are not instrumented"})
    );
    Ok(())
}
