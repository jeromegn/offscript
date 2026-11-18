//! Measure the two DOM benchmark controls without a DOM. Linux, current-thread PMU.
#[path = "tier0/support.rs"]
mod support;
use anyhow::{Result, ensure};
use ferroscript::{
    embedding,
    lazy::LazyOptions,
    units::{self, Variant},
};
use std::time::Instant;
#[path = "tier0/instructions.rs"]
mod instructions;
use instructions::Instructions;
use support::{Host, error, linker};
use wasmtime::{Engine, ExternType, Instance, Linker, Module, Store, Val};

fn runtime(engine: &Engine, variant: Variant) -> Result<(Module, Linker<Host>)> {
    let runtime = units::runtime(variant, Default::default())?;
    let module = units::runtime_module(
        engine,
        variant,
        Default::default(),
        &runtime.manifest.id,
        || Ok(runtime.wasm.clone()),
    )?;
    let mut linker = linker(engine)?;
    linker
        .alias(
            "wasi_snapshot_preview1",
            "fd_write",
            "bowser_console_v1",
            "fd_write",
        )
        .map_err(error)?;
    for import in module.imports() {
        if !matches!(import.module(), "bowser_document_v1" | "bowser_page_io_v1") {
            continue;
        }
        let name = import.name();
        let ExternType::Func(ty) = import.ty() else {
            anyhow::bail!("unexpected Browser import {name}")
        };
        let value = if name == "trusted_script_next" { -1 } else { 0 };
        linker
            .func_new(import.module(), name, ty, move |_, _, results| {
                if let Some(result) = results.first_mut() {
                    *result = Val::I32(value);
                }
                Ok(())
            })
            .map_err(error)?;
    }

    Ok((module, linker))
}

fn enter_child(store: &mut Store<Host>, runtime: Instance) -> Result<()> {
    let child = embedding::create_realm(&mut *store, runtime, 7)?;
    let alloc = runtime
        .get_typed_func::<i32, i32>(&mut *store, "page_alloc")
        .map_err(error)?;
    let ptr = alloc.call(&mut *store, 6).map_err(error)?;
    runtime.get_memory(&mut *store, "memory").unwrap().write(
        &mut *store,
        ptr as usize,
        b"Object",
    )?;
    let mut key = [Val::null_any_ref()];
    runtime
        .get_func(&mut *store, "func/br_decode")
        .unwrap()
        .call(&mut *store, &[Val::I32(ptr), Val::I32(6)], &mut key)
        .map_err(error)?;
    let mut object = [Val::null_any_ref()];
    runtime
        .get_func(&mut *store, "func/get_property_value_str")
        .unwrap()
        .call(&mut *store, &[Val::AnyRef(child), key[0]], &mut object)
        .map_err(error)?;
    runtime
        .get_func(&mut *store, "func/fs_realm_enter_probe")
        .unwrap()
        .call(&mut *store, &object, &mut key)
        .map_err(error)?;
    ensure!(embedding::current_realm_id(&mut *store, runtime)? == 7);
    Ok(())
}
fn command(store: &mut Store<Host>, source: &str) -> Result<wasmtime::Func> {
    let unit = embedding::compile_script_unit(&mut *store, source)?;
    let module = units::script_module(store.engine(), &unit.wasm, true)?;
    embedding::link_script_unit(store, &unit, &module)
}
fn main() -> Result<()> {
    ferroscript::target::on_compiler_thread("page-tiers", |_| run())
}
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let realm = args.get(1).map_or("child", String::as_str);
    ensure!(
        matches!(realm, "script" | "first" | "child"),
        "use script, first or child"
    );
    ensure!(
        args.get(2).is_none_or(|s| matches!(
            s.as_str(),
            "all" | "inf" | "bg10000" | "bg1000" | "sync" | "native" | "managed"
        )),
        "unknown policy"
    );
    ensure!(
        args.get(3)
            .is_none_or(|s| matches!(s.as_str(), "all" | "empty" | "call" | "store")),
        "unknown row"
    );
    let variant = if realm == "script" {
        Variant::Script
    } else {
        Variant::Browser
    };
    let engine = Engine::new(&ferroscript::runtime_config()).map_err(error)?;
    let (module, linker) = runtime(&engine, variant)?;
    let pmu = Instructions::open()?;
    for mode in ["inf", "bg10000", "bg1000", "sync", "native", "managed"] {
        if args.get(2).is_some_and(|arg| arg != mode && arg != "all") {
            continue;
        }
        for (row, body) in [
            ("empty", ";"),
            ("call", "sink = trivial(i);"),
            ("store", "sink = i;"),
        ] {
            if args.get(3).is_some_and(|arg| arg != row && arg != "all") {
                continue;
            }
            let mut store = Store::new(&engine, Host::default());
            store.set_epoch_deadline(1);
            ferroscript::configure_gc_heap(&mut store);
            let rt = linker.instantiate(&mut store, &module).map_err(error)?;
            embedding::enable_dynamic(&mut store, rt, variant, Default::default())?;
            store.data_mut().state.enable_lazy_profiling(true);
            rt.get_typed_func::<(), ()>(&mut store, "func/fs_runtime_start")
                .map_err(error)?
                .call(&mut store, ())
                .map_err(error)?;
            if variant == Variant::Browser {
                rt.get_typed_func::<(), i32>(&mut store, "page_init")
                    .map_err(error)?
                    .call(&mut store, ())
                    .map_err(error)?;
            }
            if realm == "child" {
                enter_child(&mut store, rt)?;
            }
            if mode.starts_with("bg") {
                embedding::enable_background_tier_up(&mut store, 64)?;
            }
            if mode == "managed" {
                embedding::enable_background_tier_up_workers(
                    &mut store,
                    64,
                    2,
                    false,
                    units::script_module,
                )?;
            }
            let source = format!(
                "var sink; function trivial(n){{return n;}} var row=[function(n){{for(var i=0;i<n;i++){{{body}}}}}];"
            );
            let setup = if mode == "native" {
                command(&mut store, &source)?
            } else {
                let threshold = match mode {
                    "inf" => u32::MAX,
                    "bg1000" => 1000,
                    _ => 10000,
                };
                let options = LazyOptions {
                    tier_threshold: Some(threshold),
                    batch_bytes: 1,
                    ..Default::default()
                };
                let unit = embedding::compile_lazy_script_unit(&mut store, &source, 0, &options)?;
                let module = units::quick_module(&engine, &unit.unit.wasm)?;
                embedding::link_lazy_script_unit(&mut store, &unit, &module)?
            };
            let mut out = [Val::null_any_ref()];
            setup.call(&mut store, &[], &mut out).map_err(error)?;
            let sizes = [128u32, 512, 2048, 8192, 32768, 131072, 524288, 1000000];
            let drivers = sizes
                .iter()
                .map(|n| command(&mut store, &format!("row[0]({n});")))
                .collect::<Result<Vec<_>>>()?;
            let entries = rt
                .get_global(&mut store, "global/fs_tier0_entries")
                .unwrap();
            let mut sample = |i: usize, phase: &str, store: &mut Store<Host>| -> Result<f64> {
                let before = entries.get(&mut *store).i32().unwrap();
                let start = Instant::now();
                let instr = pmu.read();
                drivers[i].call(&mut *store, &[], &mut out).map_err(error)?;
                let instructions = pmu.read() - instr;
                let ns = start.elapsed().as_nanos();
                let delta = entries.get(&mut *store).i32().unwrap().wrapping_sub(before);
                println!(
                    "{realm},{mode},{row},{phase},{},{ns},{instructions},{delta}",
                    sizes[i]
                );
                Ok(ns as f64 / 1e6)
            };
            let mut i = 0;
            while sample(i, "warm", &mut store)? < 12.0 && i + 1 < sizes.len() {
                i += 1;
            }
            for _ in 0..7 {
                sample(i, "turn", &mut store)?;
            }
            if mode.starts_with("bg") {
                for request in embedding::take_tier_up_requests(&mut store)? {
                    let start = Instant::now();
                    let compiled = std::thread::scope(|scope| {
                        scope
                            .spawn(|| {
                                request.compile(&engine, |engine, wasm, full| {
                                    let m = units::script_module(engine, wasm, full)?;
                                    eprintln!(
                                        "module,{realm},{mode},{row},{},{},{}",
                                        wasm.len(),
                                        m.text().len(),
                                        m.image_range().end.addr() - m.image_range().start.addr()
                                    );
                                    Ok(m)
                                })
                            })
                            .join()
                            .unwrap()
                    })?;
                    let compile = start.elapsed();
                    let start = Instant::now();
                    ensure!(embedding::install_tier_up(&mut store, compiled)?);
                    eprintln!(
                        "checkpoint,{realm},{mode},{row},{compile:?},{:?}",
                        start.elapsed()
                    );
                }
            }
            if mode == "managed" {
                embedding::finish_tier_up(&mut store)?;
            }
            for _ in 0..3 {
                sample(i, "next", &mut store)?;
            }
            eprintln!(
                "totals,{realm},{mode},{row},{:?}",
                embedding::take_tier_up_totals(&mut store)
            );
            if row != "empty" {
                let check = command(
                    &mut store,
                    &format!("if(sink!=={})throw Error('sink');", sizes[i] - 1),
                )?;
                check.call(&mut store, &[], &mut out).map_err(error)?;
            }
        }
    }
    Ok(())
}
