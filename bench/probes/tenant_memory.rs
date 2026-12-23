//! Host for bench/tenants/run.py. Hold all warmed Stores until the sampler exits.
#[path = "../../src/bin/shared/allocator.rs"]
mod native_allocator;
#[path = "tier0/support.rs"]
mod support;

use anyhow::{Context, Result, ensure};
use offscript::{
    GcHeapPolicy, Profile, embedding,
    units::{self, Variant},
};
use std::{env, fs, io};
use wasmtime::{Engine, Store};

fn main() -> Result<()> {
    offscript::target::on_compiler_thread("tenant-memory", |_| run())
}

fn run() -> Result<()> {
    let mut args = env::args().skip(1);
    let path = args.next().context("expected unit.wasm [source.js]")?;
    offscript::set_wat_text(false);
    let runtime = units::runtime_preparation(Variant::Script, Default::default())?;
    if let Some(source) = args.next() {
        let script = fs::read_to_string(source)?;
        fs::write(
            &path,
            runtime.compile(&[&script, "__fsDrain();"], |_, _| {})?.wasm,
        )?;
    }
    let cap = 2 << 20;
    let mut config = offscript::engine_profile(Profile::Cli);
    config.gc_heap_initial_size(cap);
    let engine = Engine::new(&config).map_err(support::error)?;
    let module = runtime.module(&engine)?;
    let unit = units::cached_module(&engine, &fs::read(path)?)?;
    let linker = support::linker(&engine)?;
    let mut stores = Vec::with_capacity(100);
    for n in 1..=100 {
        let mut store = Store::new(&engine, support::Host::default());
        store.set_epoch_deadline(1);
        offscript::configure_gc_heap_policy(
            &mut store,
            GcHeapPolicy {
                max_capacity_bytes: Some(cap as usize),
                ..Default::default()
            },
        )
        .map_err(support::error)?;
        let (instance, guest) =
            units::instantiate(&mut store, &linker, &module, &unit).map_err(support::error)?;
        embedding::enable_dynamic(&mut store, instance, Variant::Script, Default::default())?;
        let code = guest
            .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
            .map_err(support::error)?
            .call(&mut store, ())
            .map_err(support::error)?;
        let output = String::from_utf8_lossy(&store.data().output);
        ensure!(
            code == 0 && output.trim() == "ready",
            "tenant {n} returned {code}: {output}"
        );
        stores.push(store);
        if n == 1 || n == 100 {
            println!("ready {n}");
            if io::stdin().read_line(&mut String::new())? == 0 {
                break;
            }
        }
    }
    Ok(())
}
