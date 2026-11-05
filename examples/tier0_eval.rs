//! Time a source's __evalRun(n) through an eager caller, outside runtime/setup
//! compilation. Records native callback work separately from the complete turn.
use anyhow::{Context, Result, ensure};
use ferroscript::{embedding, lazy::LazyOptions, units::{self, Variant}};
use std::time::Instant;
use wasmtime::{Engine, Module, Store, Val};

fn main() -> Result<()> {
    ferroscript::target::on_compiler_thread("tier0-eval-probe", |_| run())
}
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let source = std::fs::read_to_string(args.get(1).context("source.js off|inf|0|2 iterations")?)?;
    let threshold = match args.get(2).map(String::as_str) {
        Some("off") => None, Some("inf") => Some(u32::MAX),
        Some(value) => Some(value.parse()?), None => anyhow::bail!("missing threshold"),
    };
    let iterations: usize = args.get(3).context("iterations")?.parse()?;
    let background = args.get(4).is_some_and(|value| value == "background");
    ferroscript::set_wat_text(false);
    let mut config = ferroscript::runtime_config();
    config.consume_fuel(false).epoch_interruption(true)
        .compiler_inlining(wasmtime::Inlining::No)
        .ferroscript_quick_compiler(Some((wasmtime::OptLevel::None, wasmtime::RegallocAlgorithm::Backtracking)));
    let engine = Engine::new(&config).map_err(error)?;
    let runtime = units::runtime(Variant::Script, Default::default())?;
    let runtime_wasm_bytes = runtime.wasm.len();
    let base = units::runtime_module(&engine, Variant::Script, Default::default(),
        &runtime.manifest.id, || Ok(runtime.wasm.clone()))?;
    if let Ok(path) = std::env::var("TIER0_EVAL_RUNTIME_IMAGE") {
        std::fs::write(path, base.serialize().map_err(error)?)?;
    }
    let sources = [source.as_str(), "__fsDrain();"];
    let artifact = match threshold {
        Some(threshold) => runtime.compile_lazy_program(&sources, &LazyOptions {
            tier_threshold: Some(threshold), batch_bytes: 1, eager_prefix: 1, ..Default::default()
        })?,
        None => runtime.compile(&sources, |_, _| {})?,
    };
    let module = units::quick_module(&engine, &artifact.wasm)?;
    let mut store = Store::new(&engine, Host::default());
    store.set_epoch_deadline(1);
    ferroscript::configure_gc_heap(&mut store);
    let (instance, unit) = units::instantiate(&mut store, &linker(&engine)?, &base, &module).map_err(error)?;
    embedding::enable_dynamic(&mut store, instance, Variant::Script, Default::default())?;
    ensure!(unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
        .map_err(error)?.call(&mut store, ()).map_err(error)? == 0, "setup failed");
    if background { embedding::enable_background_tier_up(&mut store, 64)?; }
    let mut entries = Vec::new();
    for count in [1, iterations] {
        let driver = embedding::compile_script_unit(&mut store, &format!("__evalRun({count});"))?;
        let module = units::quick_module(&engine, &driver.wasm)?;
        entries.push(embedding::link_script_unit(&mut store, &driver, &module)?);
    }
    let mut rows = Vec::new();
    let mut workers = Vec::new();
    for (index, entry) in [entries[0], entries[1], entries[1], entries[1]].into_iter().enumerate() {
        let before = (store.data().native_calls, store.data().native_ms, store.data().native_bytes);
        let started = Instant::now();
        entry.call(&mut store, &[], &mut [Val::AnyRef(None)]).map_err(error)?;
        rows.push(serde_json::json!({"kind":if index == 0 {"cold"} else {"warm"},
            "calls":if index == 0 {1} else {iterations}, "ms":started.elapsed().as_secs_f64()*1e3,
            "native_calls":store.data().native_calls-before.0, "native_ms":store.data().native_ms-before.1,
            "native_wasm_bytes":store.data().native_bytes-before.2}));
        if background {
            let requests = embedding::take_tier_up_requests(&mut store)?;
            let count = requests.len();
            let functions: usize = requests.iter().map(|request| request.functions()).sum();
            let started = Instant::now();
            let engine = engine.clone();
            let compiled = std::thread::spawn(move || requests.into_iter().map(|request| {
                request.compile(&engine, |engine, wasm, _| Module::new(engine, wasm).map_err(error))
            }).collect::<Result<Vec<_>>>()).join().map_err(|_| anyhow::anyhow!("tier-up worker panicked"))??;
            let worker_ms = started.elapsed().as_secs_f64() * 1e3;
            let started = Instant::now();
            for compiled in compiled { ensure!(embedding::install_tier_up(&mut store, compiled)?, "stale tier-up"); }
            workers.push(serde_json::json!({"requests":count, "functions":functions, "worker_ms":worker_ms,
                "install_ms":started.elapsed().as_secs_f64()*1e3}));
        }
    }
    let memory = instance.get_memory(&mut store, "memory").context("memory")?.data_size(&store);
    println!("{}", serde_json::json!({"threshold":args[2],"background":background,"rows":rows,"workers":workers,"memory_bytes":memory,"runtime_wasm_bytes":runtime_wasm_bytes,
        "stdout":String::from_utf8_lossy(&store.data().output)}));
    Ok(())
}

#[derive(Default)]
struct Host {
    state: embedding::State,
    output: Vec<u8>,
    native_calls: usize,
    native_ms: f64,
    native_bytes: usize,
}
impl embedding::Host for Host {
    fn ferroscript(&self) -> &embedding::State { &self.state }
    fn ferroscript_mut(&mut self) -> &mut embedding::State { &mut self.state }
    fn runtime_charge(&mut self, _: usize) -> wasmtime::Result<()> { Ok(()) }
    fn dynamic_disk_cache(&self) -> bool { false }
    fn compile_native(&mut self, engine: &Engine, wasm: &[u8], full: bool) -> Result<Module> {
        let started = Instant::now();
        let result = if full { Module::new(engine, wasm).map_err(error) } else { units::quick_module(engine, wasm) };
        self.native_calls += 1;
        self.native_bytes += wasm.len();
        self.native_ms += started.elapsed().as_secs_f64() * 1e3;
        result
    }
}
fn error(error: wasmtime::Error) -> anyhow::Error { anyhow::anyhow!("{error:#}") }
fn linker(engine: &Engine) -> Result<wasmtime::Linker<Host>> {
    let mut linker = wasmtime::Linker::new(engine);
    embedding::link_page(&mut linker).map_err(error)?;
    linker.func_wrap("wasi_snapshot_preview1", "fd_write",
        |mut caller: wasmtime::Caller<'_, Host>, _: i32, iovs: i32, count: i32, written: i32| -> wasmtime::Result<i32> {
            let memory = caller.get_export("memory").and_then(|e| e.into_memory())
                .ok_or_else(|| wasmtime::format_err!("memory"))?;
            let mut output = Vec::new();
            let data = memory.data(&caller);
            for index in 0..count as usize {
                let at = iovs as usize + index * 8;
                let start = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
                let len = u32::from_le_bytes(data[at + 4..at + 8].try_into().unwrap()) as usize;
                output.extend_from_slice(&data[start..start + len]);
            }
            memory.write(&mut caller, written as usize, &(output.len() as u32).to_le_bytes())?;
            caller.data_mut().output.extend(output);
            Ok(0)
        }).map_err(error)?;
    linker.func_wrap("wasi_snapshot_preview1", "proc_exit", |code: i32| -> wasmtime::Result<()> {
        wasmtime::bail!("proc_exit {code}")
    }).map_err(error)?;
    linker.func_wrap("wasi:io/poll@0.2.1", "poll", |_: i32, count: i32, _: i32| -> wasmtime::Result<()> {
        wasmtime::ensure!(count == 0, "poll"); Ok(())
    }).map_err(error)?;
    linker.func_wrap("wasi:clocks/monotonic-clock@0.2.1", "subscribe-duration", |_: i64| -> wasmtime::Result<i32> {
        wasmtime::bail!("timers unsupported in this probe")
    }).map_err(error)?;
    Ok(linker)
}
