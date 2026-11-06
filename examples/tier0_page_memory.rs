//! Phase RSS attribution for independently linked page scripts (Linux).
//! Diagnostic I/O is intentionally excluded from performance comparisons.
#[path = "tier0/support.rs"]
mod support;
use anyhow::{Context, Result, ensure};
use ferroscript::{
    embedding,
    lazy::LazyOptions,
    timings,
    units::{self, Variant},
};
use std::sync::{Arc, Mutex};
use support::{Host, error, linker};
use wasmtime::{Engine, Module, Store, Val};

#[path = "../src/bin/shared/allocator.rs"]
mod allocator;

fn sample(phase: &str) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |key: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|s| s.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or(0)
    };
    eprintln!(
        "page-memory {}",
        serde_json::json!({"phase": phase,
        "rss_kib": field("VmRSS:"), "peak_kib": field("VmHWM:"),
        "anon_kib": field("RssAnon:"), "file_kib": field("RssFile:")})
    );
}
fn main() -> Result<()> {
    ferroscript::target::on_compiler_thread("page-memory", |_| run())
}
fn run() -> Result<()> {
    let mut paths: Vec<_> = std::env::args().skip(1).collect();
    let warming = paths.first().is_some_and(|arg| arg == "--warm");
    if warming {
        paths.remove(0);
    }
    ensure!(
        warming || !paths.is_empty(),
        "[--warm] source.js... required"
    );
    ferroscript::set_wat_text(false);
    let mut config = ferroscript::runtime_config();
    config.gc_heap_initial_size(8 << 20);
    let engine = Engine::new(&config).map_err(error)?;
    let runtime = units::runtime(Variant::Script, Default::default())?;
    let base = units::runtime_module(
        &engine,
        Variant::Script,
        Default::default(),
        &runtime.manifest.id,
        || Ok(runtime.wasm.clone()),
    )?;
    let policy = LazyOptions {
        tier_threshold: Some(1000),
        batch_bytes: 1,
        ..Default::default()
    };
    let seed = if warming {
        "/a/.test('a'); new Intl.NumberFormat('en').format(1); Temporal.Now.instant(); 'a'.normalize();"
    } else {
        ""
    };
    let empty = runtime.compile_lazy_program(&[seed, "__fsDrain();"], &policy)?;
    let module = units::script_module(&engine, &empty.wasm, true)?;
    let mut store = Store::new(&engine, Host::default());
    ferroscript::configure_gc_heap(&mut store);
    let (instance, unit) =
        units::instantiate(&mut store, &linker(&engine)?, &base, &module).map_err(error)?;
    embedding::enable_dynamic(&mut store, instance, Variant::Script, Default::default())?;
    ensure!(
        unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
            .map_err(error)?
            .call(&mut store, ())
            .map_err(error)?
            == 0,
        "bootstrap failed"
    );
    sample("bootstrap");
    if warming {
        return Ok(());
    }
    let seen = Arc::new(Mutex::new(std::collections::HashSet::new()));
    timings::set_phase_observer(Some(Arc::new(move |name| {
        if matches!(name, "runtime view" | "lazy batch") && seen.lock().unwrap().insert(name) {
            sample(&format!("first begin {name}"));
        }
    })));
    let seen = Arc::new(Mutex::new(std::collections::HashSet::new()));
    timings::set_phase_completion_observer(Some(Arc::new(move |name| {
        if matches!(name, "runtime view" | "lazy batch") && seen.lock().unwrap().insert(name) {
            sample(&format!("first end {name}"));
        }
    })));
    for path in paths {
        let source = std::fs::read_to_string(&path).with_context(|| path.clone())?;
        sample(&format!("{path}: before prepare"));
        let snapshot = embedding::LazyScriptSnapshot::independent(
            Variant::Script,
            Default::default(),
            source,
            0,
            policy.clone(),
        );
        let unit = embedding::compile_lazy_script_snapshot(&snapshot)?;
        sample(&format!("{path}: prepared"));
        let module = if unit.uses_shared_entry()? {
            units::prepare_tier0_entry(&engine, &runtime, true)?
        } else {
            Module::new(&engine, &unit.unit.wasm).map_err(error)?
        };
        sample(&format!("{path}: native"));
        let entry = embedding::link_lazy_script_unit(&mut store, &unit, &module)?;
        sample(&format!("{path}: linked"));
        drop(unit);
        drop(snapshot);
        entry
            .call(&mut store, &[], &mut [Val::AnyRef(None)])
            .map_err(error)?;
        sample(&format!("{path}: executed"));
    }
    timings::set_phase_observer(None);
    timings::set_phase_completion_observer(None);
    print!("{}", String::from_utf8_lossy(&store.data().output));
    Ok(())
}
