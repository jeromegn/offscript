//! Measure paired .src and .driver files in a linked Browser child or Script runtime. Linux current-thread PMU.
#[path = "tier0/support.rs"]
mod support;
use anyhow::{Result, ensure};
use ferroscript::{
    embedding,
    lazy::LazyOptions,
    units::{self, Variant},
};
use std::time::Instant;
#[allow(dead_code)]
#[path = "runtime_helpers/counts.rs"]
mod counts;
#[path = "tier0/instructions.rs"]
mod instructions;
use instructions::Instructions;
use support::{Host, error};
use wasmtime::{Engine, Store, Val};

#[path = "tier0/page.rs"]
mod page;
use page::{enter_child, runtime};

fn command(store: &mut Store<Host>, source: &str) -> Result<wasmtime::Func> {
    let snapshot = embedding::snapshot_independent_script_unit(&mut *store, source)?;
    let unit = embedding::compile_script_snapshot(&snapshot)?;
    let module = units::script_module(store.engine(), &unit.wasm, true)?;
    embedding::link_script_unit(store, &unit, &module)
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    ensure!(
        args.len() >= 4 && matches!(args[1].as_str(), "child" | "script") && matches!(args[2].as_str(), "inf" | "native"),
        "usage: interp_props child|script inf|native FIXTURE_DIR [ROW]"
    );
    let realm = args[1].as_str();
    let mode = &args[2];
    let input = std::path::Path::new(&args[3]);
    let mut config = ferroscript::runtime_config();
    config.epoch_interruption(std::env::var_os("FERROSCRIPT_PROP_EPOCH").is_some());
    let engine = Engine::new(&config).map_err(error)?;
    let variant = if realm == "script" { Variant::Script } else { Variant::Browser };
    let (module, linker) = runtime(&engine, variant)?;
    let census = std::env::var_os("FERROSCRIPT_ARGUMENTS_CENSUS").is_some();
    let (module, counted_names) = if census {
        let artifact = units::runtime(variant, Default::default())?;
        let counted = counts::instrument_selected(&artifact.wasm, true, |name|
            matches!(name, "fs_arguments_object" | "fs_forward_apply" | "fs_init_mapped_arguments" | "fs_arguments_properties"))?;
        (wasmtime::Module::new(&engine, &counted.wasm).map_err(error)?, counted.names)
    } else {
        (module, Vec::new())
    };
    let pmu = Instructions::open()?;
    let mut files = Vec::new();
    for entry in std::fs::read_dir(input)? {
        let path = entry?.path();
        if path.extension().is_some_and(|s| s == "src") {
            files.push(path);
        }
    }
    files.sort();
    for path in files {
        let row = path.file_stem().unwrap().to_str().unwrap();
        if args.get(4).is_some_and(|r| row != r) {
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
            enter_child(&mut store, rt)?;
            rt.get_func(&mut store, "func/bp_install")
                .unwrap()
                .call(&mut store, &[], &mut [])
                .map_err(error)?;
        }
        let source = std::fs::read_to_string(&path)?;
        let setup = if mode == "native" {
            if std::env::var_os("FERROSCRIPT_PROP_UNIT_COST").is_some() {
                let snapshot = embedding::snapshot_independent_script_unit(&mut store, &source)?;
                let unit = embedding::compile_script_snapshot(&snapshot)?;
                let start = Instant::now();
                let module = units::script_module(&engine, &unit.wasm, true)?;
                eprintln!("unit,{row},{},{}", unit.wasm.len(), start.elapsed().as_nanos());
                embedding::link_script_unit(&mut store, &unit, &module)?
            } else {
                command(&mut store, &source)?
            }
        } else {
            let options = LazyOptions {
                tier_threshold: Some(u32::MAX),
                batch_bytes: 1,
                ..Default::default()
            };
            let unit = embedding::compile_lazy_script_unit(&mut store, &source, 0, &options)?;
            let module = units::quick_module(&engine, &unit.unit.wasm)?;
            embedding::link_lazy_script_unit(&mut store, &unit, &module)?
        };
        let mut out = [Val::null_any_ref()];
        setup.call(&mut store, &[], &mut out).map_err(error)?;
        let driver_source = std::fs::read_to_string(path.with_extension("driver"))?;
        let driver = if mode == "inf" && path.with_extension("top").exists() {
            let options = LazyOptions { tier_threshold: Some(u32::MAX), batch_bytes: 1, ..Default::default() };
            let unit = embedding::compile_lazy_script_unit(&mut store, &driver_source, 0, &options)?;
            let module = units::quick_module(&engine, &unit.unit.wasm)?;
            embedding::link_lazy_script_unit(&mut store, &unit, &module)?
        } else {
            command(&mut store, &driver_source)?
        };
        let warm = command(
            &mut store,
            &std::fs::read_to_string(path.with_extension("warm")).unwrap_or_default(),
        )?;
        warm.call(&mut store, &[], &mut out).map_err(error)?;
        let entries = rt
            .get_global(&mut store, "global/fs_tier0_entries")
            .unwrap();
        let reps = std::env::var("FERROSCRIPT_PROP_SAMPLES")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(3);
        if std::env::var_os("FERROSCRIPT_PROP_TRACE").is_some() {
            use std::io::Write;
            println!("READY {}", std::process::id());
            std::io::stdout().flush()?;
            std::io::stdin().read_line(&mut String::new())?;
        }
        let counters = counted_names.iter().enumerate().map(|(i, name)| {
            (name, rt.get_global(&mut store, &format!("probe-helper-{i}")).unwrap())
        }).collect::<Vec<_>>();
        for rep in 0..reps {
            let before_counts = counters.iter().map(|(_, g)| g.get(&mut store).unwrap_i64()).collect::<Vec<_>>();
            let heap = if std::env::var_os("FERROSCRIPT_PROP_HEAP").is_some() {
                store.gc(None).map_err(error)?;
                Some(store.gc_heap_allocated_bytes())
            } else { None };
            let count = entries.get(&mut store).i32().unwrap();
            let now = Instant::now();
            let before = pmu.read();
            driver.call(&mut store, &[], &mut out).map_err(error)?;
            let ins = pmu.read() - before;
            let ns = now.elapsed().as_nanos();
            let delta = entries.get(&mut store).i32().unwrap().wrapping_sub(count);
            println!("{realm},{mode},{row},{rep},{ins},{ns},{delta}");
            if let Some(bytes) = heap {
                store.gc(None).map_err(error)?;
                eprintln!("live,{mode},{row},{}", store.gc_heap_allocated_bytes() as i64 - bytes as i64);
            }
            for ((name, g), before) in counters.iter().zip(before_counts) {
                eprintln!("helper,{mode},{row},{name},{}", g.get(&mut store).unwrap_i64() - before);
            }
        }
        if std::env::var_os("FERROSCRIPT_TIER0_OPCODE_COUNTS").is_some() {
            for (name, count) in ferroscript::tier0::opcode_counts(&mut store, rt) {
                if count != 0 { eprintln!("dispatch {row} {name} {count}"); }
            }
        }
        if let Ok(check) = std::fs::read_to_string(path.with_extension("check")) {
            command(&mut store, &check)?
                .call(&mut store, &[], &mut out)
                .map_err(error)?;
        }
        if std::env::var_os("FERROSCRIPT_PROP_STDOUT").is_some() {
            eprint!("{}", String::from_utf8_lossy(&store.data().output));
        }
    }
    Ok(())
}
