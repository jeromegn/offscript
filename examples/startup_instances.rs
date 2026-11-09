//! Shared-engine empty-page costs. N PHASE [cli|bowser].
//! PHASE: all, instantiate, run; globals/prelude split runtime-start diagnostically.
//! Precompile the matching runtime before measuring; retain every Store.
#[path = "../src/bin/shared/allocator.rs"]
mod native_allocator;
#[path = "tier0/support.rs"]
mod support;
#[path = "../bench/tier0/counters.rs"]
mod counters;
use anyhow::{Context, Result, ensure};
use ferroscript::{Profile, units::{self, Variant}};
use std::time::Instant;
use wasmtime::{Engine, Store};

fn faults() -> i64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: getrusage writes the complete rusage on success.
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } == 0 {
        unsafe { usage.assume_init() }.ru_minflt as i64
    } else { 0 }
}

fn main() -> Result<()> {
    ferroscript::target::on_compiler_thread("startup-instances", |_| run())
}

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let pages: usize = args.get(1).context("N PHASE [cli|bowser]")?.parse()?;
    ensure!(pages > 0, "at least one page");
    let phase = args.get(2).map_or("all", String::as_str);
    ensure!(matches!(phase, "all" | "instantiate" | "run" | "globals" | "prelude"), "unknown phase");
    let profile = if args.get(3).is_some_and(|s| s == "bowser") { Profile::Browser } else { Profile::Cli };
    ferroscript::set_wat_text(false);
    let engine = Engine::new(&ferroscript::engine_profile(profile)).map_err(support::error)?;
    let (module, unit) = match (std::env::var_os("STARTUP_RUNTIME"), std::env::var_os("STARTUP_UNIT")) {
        (Some(runtime), Some(unit)) => {
            // Diagnostic comparison of trusted local artifacts produced by a
            // baseline build with the same Wasmtime ABI/configuration. Do not
            // deserialize externally supplied native code.
            let module = unsafe { wasmtime::Module::deserialize_file(&engine, runtime) }.map_err(support::error)?;
            let unit = wasmtime::Module::from_file(&engine, unit).map_err(support::error)?;
            (module, unit)
        }
        (None, None) => {
            let runtime = units::runtime_preparation(Variant::Script, Default::default())?;
            let module = runtime.module(&engine)?;
            let artifact = runtime.compile(&[""], |_, _| {})?;
            let unit = units::script_module(&engine, &artifact.wasm, true)?;
            (module, unit)
        }
        _ => anyhow::bail!("set STARTUP_RUNTIME and STARTUP_UNIT together"),
    };
    let fixture = std::env::var_os("STARTUP_RUNTIME").is_some();
    let globals = module.exports().filter(|e| matches!(e.ty(), wasmtime::ExternType::Global(_))).count();
    let functions = module.functions().len();
    let linker = support::linker(&engine)?;
    let mut counters = counters::Counters::open()?;
    let mut stores = Vec::with_capacity(pages);
    let before = ferroscript::load_timings::resident().0;
    let faults_before = faults();
    let started = Instant::now();
    let mut measured = std::time::Duration::ZERO;
    if phase == "all" { counters.set(true)?; }
    for _ in 0..pages {
        if phase == "instantiate" { counters.set(true)?; }
        let begin = Instant::now();
        let mut store = Store::new(&engine, support::Host::default());
        store.set_epoch_deadline(1);
        ferroscript::configure_gc_heap(&mut store);
        let (instance, unit) = units::instantiate(&mut store, &linker, &module, &unit).map_err(support::error)?;
        ferroscript::embedding::enable_dynamic(&mut store, instance, Variant::Script, Default::default())?;
        if phase == "instantiate" { measured += begin.elapsed(); counters.set(false)?; }
        if phase == "globals" || phase == "prelude" {
            if phase == "globals" { counters.set(true)?; }
            let begin = Instant::now();
            instance.get_typed_func::<(), ()>(&mut store, "func/install_globals").map_err(support::error)?
                .call(&mut store, ()).map_err(support::error)?;
            if phase == "globals" { measured += begin.elapsed(); counters.set(false)?; }
            instance.get_global(&mut store, "global/fs_intrinsic_registry_ready").context("registry global")?
                .set(&mut store, wasmtime::Val::I32(1)).map_err(support::error)?;
            if phase == "prelude" { counters.set(true)?; }
            let begin = Instant::now();
            for function in ["func/init", "func/fs_register_js_intrinsics"] {
                instance.get_typed_func::<(), ()>(&mut store, function).map_err(support::error)?
                    .call(&mut store, ()).map_err(support::error)?;
            }
            if phase == "prelude" { measured += begin.elapsed(); counters.set(false)?; }
            stores.push(store);
            continue;
        }
        if phase == "run" { counters.set(true)?; }
        let begin = Instant::now();
        let code = unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
            .map_err(support::error)?.call(&mut store, ()).map_err(support::error)?;
        if phase == "run" { measured += begin.elapsed(); counters.set(false)?; }
        ensure!(code == 0, "empty page failed");
        stores.push(store);
    }
    if phase == "all" { measured = started.elapsed(); counters.set(false)?; }
    let faults = faults() - faults_before;
    let after = ferroscript::load_timings::resident().0;
    println!("{}", serde_json::json!({"pages":pages,"phase":phase,"seconds":measured.as_secs_f64(),
        "runtime_globals":globals,"runtime_functions":functions,
        "fixture":fixture,
        "anon_kib":after.saturating_sub(before),"minor_faults":faults}));
    Ok(())
}
