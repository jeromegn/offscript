//! Repeated independent scripts in one warm realm, compared with QuickJS-NG.
//! Build with --features http-quickjs. See bench/tier0/inline-compare.py.
#[path = "tier0/support.rs"]
mod support;
#[path = "../bench/tier0/counters.rs"]
mod counters;

use anyhow::{Context, Result, ensure};
use offscript::{embedding, lazy::LazyOptions, units::{self, Variant}};
use std::time::Instant;
use support::{Host, error, linker};
use wasmtime::{Engine, Store};

struct Options {
    engine: String,
    execute: bool,
    execute_only: bool,
    repeat: usize,
    warmup: usize,
    source: String,
    setup: String,
    path: String,
}

struct Samples {
    seconds: Vec<f64>,
    linear_memory: Option<[usize; 2]>,
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let options = Options {
        engine: args.get(1).context("ENGINE (offscript|quickjs) MODE (prepare|run|execute) REPEAT WARMUP SETUP.js SOURCE.js")?.clone(),
        execute: match args.get(2).map(String::as_str) {
            Some("prepare") => false,
            Some("run" | "execute") => true,
            _ => anyhow::bail!("mode must be prepare, run or execute"),
        },
        execute_only: args.get(2).is_some_and(|mode| mode == "execute"),
        repeat: args.get(3).context("repeat")?.parse()?,
        warmup: args.get(4).context("warmup")?.parse()?,
        setup: std::fs::read_to_string(args.get(5).context("setup.js")?)?,
        path: args.get(6).context("source.js")?.clone(),
        source: std::fs::read_to_string(args.get(6).context("source.js")?)?,
    };
    ensure!(options.repeat > 0, "repeat must be positive");
    ensure!(std::env::var_os("OFFSCRIPT_TIMINGS").is_none(), "unset OFFSCRIPT_TIMINGS for microbenchmarks");
    let prewarm_bytecode = match args.get(7).map(String::as_str) {
        None => false,
        Some("prewarm-bytecode") => true,
        Some(_) => anyhow::bail!("optional argument must be prewarm-bytecode"),
    };
    ensure!(!prewarm_bytecode || options.engine == "offscript" && options.execute,
        "bytecode prewarming requires offscript run or execute mode");
    let samples = match options.engine.as_str() {
        "offscript" => offscript::target::on_compiler_thread("inline-compare", |_| {
            let engine = offscript_engine()?;
            if prewarm_bytecode {
                // Prime the process-wide emitted-body cache in a disposable
                // realm on the same engine. The measured realm executes this source
                // for the first time, with only the common setup installed.
                run_offscript(&engine, &options, false, 1)?;
            }
            run_offscript(&engine, &options, true, options.repeat)
        })?,
        "quickjs" => quickjs(&options)?,
        _ => anyhow::bail!("engine must be offscript or quickjs"),
    };
    println!("{}", serde_json::json!({"engine":options.engine, "execute":options.execute, "execute_only":options.execute_only,
        "prewarm_bytecode":prewarm_bytecode, "source_bytes":options.source.len(), "repeat":options.repeat, "warmup":options.warmup,
        "seconds":samples.seconds, "linear_memory_bytes":samples.linear_memory}));
    Ok(())
}

fn offscript_prepare(engine: &Engine, store: &mut Store<Host>, policy: &LazyOptions, source: &str) -> Result<wasmtime::Func> {
    // Include the owned source copy required by the embedding API, plus
    // release of temporary compiler/module handles, in the timed window.
    let snapshot = embedding::LazyScriptSnapshot::independent(Variant::Script, Default::default(), source.to_owned(), 0, policy.clone());
    let compiled = embedding::compile_lazy_script_snapshot(&snapshot)?;
    let module = units::script_module(engine, &compiled.unit.wasm, false)?;
    embedding::link_lazy_script_unit(store, &compiled, &module)
}

fn offscript_execute(store: &mut Store<Host>, entry: wasmtime::Func) -> Result<()> {
    // Completion values are temporary, like the JS_FreeValue below.
    // Rooting directly in Store would retain returned objects forever.
    let mut scope = wasmtime::RootScope::new(store);
    entry.call(&mut scope, &[], &mut [wasmtime::Val::AnyRef(None)]).map_err(error)?;
    Ok(())
}

fn offscript_script(engine: &Engine, store: &mut Store<Host>, policy: &LazyOptions, source: &str, execute: bool) -> Result<()> {
    let entry = offscript_prepare(engine, store, policy, source)?;
    if execute {
        offscript_execute(store, entry)?;
    }
    Ok(())
}

fn offscript_engine() -> Result<Engine> {
    offscript::set_wat_text(false);
    let mut config = offscript::runtime_config();
    config.consume_fuel(false).epoch_interruption(true).compiler_inlining(wasmtime::Inlining::No)
        .gc_heap_initial_size(1 << 20).async_stack_size(8 << 20).max_wasm_stack(4 << 20)
        .offscript_quick_compiler(Some((wasmtime::OptLevel::None, wasmtime::RegallocAlgorithm::Backtracking)));
    Engine::new(&config).map_err(error)
}

fn run_offscript(engine: &Engine, options: &Options, measured: bool, repeat: usize) -> Result<Samples> {
    let runtime = units::runtime(Variant::Script, Default::default())?;
    let base = units::runtime_module(engine, Variant::Script, Default::default(), &runtime.manifest.id, || Ok(runtime.wasm.clone()))?;
    // A page executes each script once: do not promote repeated functions.
    let policy = LazyOptions { tier_threshold: Some(u32::MAX), batch_bytes: 1, ..Default::default() };
    let shell = runtime.compile_lazy_program(&["", "__fsDrain();"], &policy)?;
    let shell = units::script_module(engine, &shell.wasm, false)?;
    let mut store = Store::new(engine, Host::default());
    store.set_epoch_deadline(1);
    offscript::configure_gc_heap(&mut store);
    let (instance, unit) = units::instantiate(&mut store, &linker(engine)?, &base, &shell).map_err(error)?;
    embedding::enable_dynamic(&mut store, instance, Variant::Script, Default::default())?;
    ensure!(unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").map_err(error)?.call(&mut store, ()).map_err(error)? == 0, "shell failed");
    let entry_module = units::prepare_tier0_entry(engine, &runtime, false)?;
    if let Some(path) = std::env::var_os("INLINE_SYMBOLS") {
        // Keep profiler scratch in the worktree rather than /tmp/perf-PID.map.
        use std::io::Write;
        let mut output = std::io::BufWriter::new(std::fs::File::create(path)?);
        for module in [&base, &shell, &entry_module] {
            for function in module.functions() {
                writeln!(output, "{:x} {:x} {}", module.text().as_ptr() as usize + function.offset,
                    function.len, function.name.as_deref().unwrap_or("<unnamed>"))?;
            }
        }
        output.flush()?;
    }
    drop(entry_module);
    let memory = instance.get_memory(&mut store, "memory").context("runtime memory")?;
    offscript_script(engine, &mut store, &policy, &options.setup, true).context("setup")?;
    // Warm the compiler without executing the measured script. The first
    // sample in run mode therefore includes its first top-level execution.
    for _ in 0..options.warmup { offscript_script(engine, &mut store, &policy, &options.source, false).context("warmup")?; }
    let before = memory.data_size(&store);
    let profile = measured && std::env::var_os("INLINE_PROFILE").is_some();
    store.data_mut().state.enable_lazy_profiling(profile);
    let mut counters = if measured { Some(counters::Counters::open()?) } else { None };
    let mut samples = Vec::with_capacity(repeat);
    if !options.execute_only && let Some(counters) = &mut counters { counters.set(true)?; }
    for _ in 0..repeat {
        if options.execute_only {
            let entry = offscript_prepare(engine, &mut store, &policy, &options.source)?;
            if let Some(counters) = &mut counters { counters.set(true)?; }
            let start = Instant::now();
            let phases = if profile {
                let (result, phases) = offscript::timings::capture(|| offscript_execute(&mut store, entry));
                result?;
                phases
            } else { offscript_execute(&mut store, entry)?; Vec::new() };
            samples.push(start.elapsed().as_secs_f64());
            if let Some(counters) = &mut counters { counters.set(false)?; }
            for phase in phases { eprintln!("PHASE {} {:.6}", phase.name, phase.duration_ms); }
        } else {
            let start = Instant::now();
            offscript_script(engine, &mut store, &policy, &options.source, options.execute)?;
            samples.push(start.elapsed().as_secs_f64());
        }
    }
    if !options.execute_only && let Some(counters) = &mut counters { counters.set(false)?; }
    if profile {
        eprintln!("lazy totals: {:?}\nlazy compilations: {:#?}", store.data_mut().state.take_lazy_totals(), store.data_mut().state.take_lazy_profiles());
    }
    Ok(Samples { seconds: samples, linear_memory: Some([before, memory.data_size(&store)]) })
}

#[cfg(feature = "http-quickjs")]
fn quickjs(options: &Options) -> Result<Samples> {
    use rquickjs::qjs;
    use std::ffi::{CStr, CString};

    struct Realm(*mut qjs::JSRuntime, *mut qjs::JSContext);
    impl Drop for Realm {
        fn drop(&mut self) {
            // SAFETY: the runtime/context belong to this thread; all values
            // are released before this owner leaves scope, including on error.
            unsafe { qjs::JS_FreeContext(self.1); qjs::JS_FreeRuntime(self.0); }
        }
    }
    // SAFETY: all pointers/values are owned by this thread. JS_Eval's buffers
    // are NUL-terminated and live through the call. EvalFunction consumes its
    // compiled input; every other returned JSValue is explicitly released.
    unsafe {
        let runtime = qjs::JS_NewRuntime();
        ensure!(!runtime.is_null(), "QuickJS runtime allocation");
        let context = qjs::JS_NewContext(runtime);
        if context.is_null() { qjs::JS_FreeRuntime(runtime); anyhow::bail!("QuickJS context allocation"); }
        let realm = Realm(runtime, context);
        let name = CString::new(options.path.as_str())?;
        let source = CString::new(options.source.as_str())?;
        let setup = CString::new(format!("globalThis.__out = []; globalThis.print = (...a) => {{ __out.push(a.join(' ')); }};\n{}", options.setup))?;
        let compile = |source: &CString| qjs::JS_Eval(realm.1, source.as_ptr(), source.as_bytes().len() as _, name.as_ptr(),
                (qjs::JS_EVAL_TYPE_GLOBAL | qjs::JS_EVAL_FLAG_COMPILE_ONLY) as _);
        let finish = |mut value, execute: bool| -> Result<()> {
            if execute && !qjs::JS_IsException(value) { value = qjs::JS_EvalFunction(realm.1, value); }
            let failed = qjs::JS_IsException(value);
            qjs::JS_FreeValue(realm.1, value);
            if failed {
                let exception = qjs::JS_GetException(realm.1);
                let text = qjs::JS_ToCString(realm.1, exception);
                let message = if text.is_null() { "exception".into() } else { CStr::from_ptr(text).to_string_lossy().into_owned() };
                if !text.is_null() { qjs::JS_FreeCString(realm.1, text); }
                qjs::JS_FreeValue(realm.1, exception);
                anyhow::bail!("QuickJS: {message}");
            }
            Ok(())
        };
        let eval = |source: &CString, execute: bool| finish(compile(source), execute);
        eval(&setup, true).context("setup")?;
        for _ in 0..options.warmup { eval(&source, false).context("warmup")?; }
        let mut counters = counters::Counters::open()?;
        let mut samples = Vec::with_capacity(options.repeat);
        if !options.execute_only { counters.set(true)?; }
        for _ in 0..options.repeat {
            if options.execute_only {
                let value = compile(&source);
                if let Err(error) = counters.set(true) {
                    qjs::JS_FreeValue(realm.1, value);
                    return Err(error.into());
                }
                let start = Instant::now();
                finish(value, true)?;
                samples.push(start.elapsed().as_secs_f64());
                counters.set(false)?;
            } else {
                let start = Instant::now();
                eval(&source, options.execute)?;
                samples.push(start.elapsed().as_secs_f64());
            }
        }
        if !options.execute_only { counters.set(false)?; }
        Ok(Samples { seconds: samples, linear_memory: None })
    }
}

#[cfg(not(feature = "http-quickjs"))]
fn quickjs(_: &Options) -> Result<Samples> {
    anyhow::bail!("build with --features http-quickjs")
}
