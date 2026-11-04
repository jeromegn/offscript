//! Release probe for independent eager/lazy linked classic scripts.
//! Use scripts/bench.py's assembled workloads. Runtime preparation is reported
//! separately. The bounded native cache models an embedding host, not CLI disk
//! caching; no native artifact is deserialized and no guest state is shared.
use anyhow::{Result, ensure};
use ferroscript::{
    embedding,
    lazy::LazyOptions,
    units::{self, Variant},
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::Instant,
};
use wasmtime::{Caller, Engine, Linker, Module, Store};

#[derive(Default)]
struct NativeCache {
    modules: HashMap<([u8; 32], bool), (Module, usize)>,
    order: VecDeque<([u8; 32], bool)>,
    bytes: usize,
}
#[derive(Default)]
struct Host {
    state: embedding::State,
    cache: Arc<Mutex<NativeCache>>,
    output: Vec<u8>,
    hits: usize,
    misses: usize,
    native_ms: f64,
}
impl embedding::Host for Host {
    fn ferroscript(&self) -> &embedding::State {
        &self.state
    }
    fn ferroscript_mut(&mut self) -> &mut embedding::State {
        &mut self.state
    }
    fn runtime_charge(&mut self, _: usize) -> wasmtime::Result<()> {
        Ok(())
    }
    fn dynamic_disk_cache(&self) -> bool {
        false
    }
    fn compile_native(&mut self, engine: &Engine, wasm: &[u8], full: bool) -> Result<Module> {
        let start = Instant::now();
        let key = (Sha256::digest(wasm).into(), full);
        let mut cache = self.cache.lock().unwrap();
        let result = if let Some((module, _)) = cache.modules.get(&key) {
            self.hits += 1;
            module.clone()
        } else {
            self.misses += 1;
            let module = if full {
                Module::new(engine, wasm).map_err(error)?
            } else {
                units::quick_module(engine, wasm)?
            };
            let image = module.image_range();
            let bytes = image.end as usize - image.start as usize;
            const LIMIT: usize = 128 << 20;
            if bytes <= LIMIT {
                while cache.bytes + bytes > LIMIT || cache.modules.len() >= 1024 {
                    let old = cache.order.pop_front().unwrap();
                    let (_, bytes) = cache.modules.remove(&old).unwrap();
                    cache.bytes -= bytes;
                }
                cache.bytes += bytes;
                cache.order.push_back(key);
                cache.modules.insert(key, (module.clone(), bytes));
            }
            module
        };
        self.native_ms += start.elapsed().as_secs_f64() * 1e3;
        Ok(result)
    }
}
fn error(e: wasmtime::Error) -> anyhow::Error {
    anyhow::anyhow!("{e:#}")
}
fn linker(engine: &Engine) -> Result<Linker<Host>> {
    let mut linker = Linker::new(engine);
    embedding::link_page(&mut linker).map_err(error)?;
    linker
        .func_wrap(
            "wasi_snapshot_preview1",
            "fd_write",
            |mut caller: Caller<'_, Host>,
             _: i32,
             iovs: i32,
             n: i32,
             written: i32|
             -> wasmtime::Result<i32> {
                let memory = caller
                    .get_export("memory")
                    .and_then(|e| e.into_memory())
                    .ok_or_else(|| wasmtime::format_err!("memory"))?;
                let mut output = Vec::new();
                let data = memory.data(&caller);
                for index in 0..n as usize {
                    let at = iovs as usize + index * 8;
                    let start = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
                    let len = u32::from_le_bytes(data[at + 4..at + 8].try_into().unwrap()) as usize;
                    output.extend_from_slice(&data[start..start + len]);
                }
                memory.write(
                    &mut caller,
                    written as usize,
                    &(output.len() as u32).to_le_bytes(),
                )?;
                caller.data_mut().output.extend(output);
                Ok(0)
            },
        )
        .map_err(error)?;
    linker
        .func_wrap(
            "wasi_snapshot_preview1",
            "proc_exit",
            |code: i32| -> wasmtime::Result<()> { wasmtime::bail!("proc_exit {code}") },
        )
        .map_err(error)?;
    linker
        .func_wrap(
            "wasi:io/poll@0.2.1",
            "poll",
            |_: i32, n: i32, _: i32| -> wasmtime::Result<()> {
                wasmtime::ensure!(n == 0, "poll");
                Ok(())
            },
        )
        .map_err(error)?;
    linker
        .func_wrap(
            "wasi:clocks/monotonic-clock@0.2.1",
            "subscribe-duration",
            |_: i64| -> wasmtime::Result<i32> {
                wasmtime::bail!("timers unsupported in this probe")
            },
        )
        .map_err(error)?;
    Ok(linker)
}
fn main() -> Result<()> { ferroscript::with_guest_stack(measure) }
fn cpu_ms() -> f64 {
    let mut time = std::mem::MaybeUninit::<[i64; 2]>::uninit();
    unsafe extern "C" { fn clock_gettime(clock: i32, time: *mut [i64; 2]) -> i32; }
    unsafe { clock_gettime(2, time.as_mut_ptr()); let [s, ns] = time.assume_init(); s as f64 * 1000.0 + ns as f64 / 1e6 }
}
fn measure() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    ensure!(args.len() >= 3, "usage: lazy_linked PARTS.json eager|source|adaptive [visits]");
    let paths: Vec<String> = serde_json::from_str(&std::fs::read_to_string(&args[1])?)?;
    let sources: Vec<_> = paths.iter().map(std::fs::read_to_string).collect::<std::io::Result<_>>()?;
    let visits: usize = args.get(3).map(|s| s.parse()).transpose()?.unwrap_or(1);
    ferroscript::set_wat_text(false);
    let mut config = ferroscript::runtime_config();
    config.compiler_inlining(wasmtime::Inlining::No);
    let engine = Engine::new(&config).map_err(error)?;
    let ready = Instant::now();
    let runtime = units::runtime(Variant::Script, Default::default())?;
    let base = Module::new(&engine, &runtime.wasm).map_err(error)?;
    let initial = runtime.compile_page(&[])?;
    let initial_native = units::quick_module(&engine, &initial.wasm)?;
    let linker = linker(&engine)?;
    println!("{}", json!({"runtime_ready_ms":ready.elapsed().as_secs_f64()*1e3}));
    if args[2] == "probe" {
        let source_refs: Vec<_> = sources.iter().map(String::as_str).collect();
        let artifact = runtime.compile_page(&source_refs)?;
        let module = units::quick_module(&engine, &artifact.wasm)?;
        let mut store = Store::new(&engine, Host::default());
        let (instance, unit) = units::instantiate(&mut store, &linker, &base, &module).map_err(error)?;
        embedding::enable_dynamic(&mut store, instance, Variant::Script, Default::default())?;
        let result = unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").map_err(error)?.call(&mut store, ());
        println!("{}", json!({"probe_output":String::from_utf8_lossy(&store.data().output),"error":result.as_ref().err().map(|e|format!("{e:#}"))}));
        return Ok(());
    }
    let mut options = LazyOptions { batch_bytes: 1024, ..Default::default() };
    if args[2] == "adaptive" { options.batch_policy = ferroscript::lazy::BatchPolicy::Adaptive { target_batches: 64, max_bytes: 128*1024 }; }
    if args[2] == "profiled" {
        options.batch_policy = ferroscript::lazy::BatchPolicy::Profiled { hot_bytes: 32*1024 };
        options.batch_profile = Some(Arc::new(serde_json::from_slice(&std::fs::read(std::env::var("FERROSCRIPT_BATCH_PROFILE")?)?)?));
    }
    let mut learned = ferroscript::lazy::EagerProfile::default();
    let native_cache = Arc::new(Mutex::new(NativeCache::default()));
    let mut prepared = Vec::new();
    let mut expected = None;
    for visit in 0..visits {
        let mut host = Host { cache: native_cache.clone(), ..Default::default() };
        host.state.enable_lazy_profiling(true);
        host.state.enable_lazy_promotion(true);
        let mut store = Store::new(&engine, host);
        let (instance, boot) = units::instantiate(&mut store, &linker, &base, &initial_native).map_err(error)?;
        embedding::enable_dynamic(&mut store, instance, Variant::Script, Default::default())?;
        boot.get_typed_func::<(), ()>(&mut store, units::PAGE_START).map_err(error)?.call(&mut store, ()).map_err(error)?;
        let start = Instant::now(); let cpu = cpu_ms();
        for (index, source) in sources.iter().enumerate() {
            let frontend = Instant::now(); let front_cpu = cpu_ms();
            if visit == 0 {
                let (eager, lazy) = if args[2] == "eager" {
                    let snapshot = embedding::snapshot_independent_script_unit(&mut store, source)?;
                    (Some(embedding::compile_script_snapshot(&snapshot)?), None)
                } else {
                    let snapshot = embedding::snapshot_independent_lazy_script_unit(&mut store, source, index, &options)?;
                    (None, Some(embedding::compile_lazy_script_snapshot(&snapshot)?))
                };
                let front_cpu = cpu_ms() - front_cpu;
                let frontend_ms = frontend.elapsed().as_secs_f64()*1e3;
                let unit = eager.as_ref().or_else(|| lazy.as_ref().map(|l| &l.unit)).unwrap();
                let native = Instant::now(); let native_cpu = cpu_ms();
                let module = units::quick_module(&engine, &unit.wasm)?;
                println!("{}", json!({"prepare":index,"path":paths[index],"source_bytes":source.len(),"frontend_ms":frontend_ms,
                    "frontend_cpu_ms":front_cpu,"native_ms":native.elapsed().as_secs_f64()*1e3,"native_cpu_ms":cpu_ms()-native_cpu,
                    "wasm_bytes":unit.wasm.len(),"data_bytes":unit.data.len(),"deferred":lazy.as_ref().map(|l|l.program.functions()),
                    "batches":lazy.as_ref().map(|l|l.program.batches())}));
                // Exercise native link metadata, just as the worker/cache path does.
                let lazy = if let Some(lazy) = lazy { Some(embedding::LazyScriptUnit::restore(lazy.unit.wasm.clone(), &lazy.link_metadata()?, source)?) } else { None };
                prepared.push((eager, lazy, module));
            }
            let (eager, lazy, module) = &prepared[index];
            let entry = if let Some(lazy) = lazy { embedding::link_lazy_script_unit(&mut store, lazy, module)? }
                else { embedding::link_script_unit(&mut store, eager.as_ref().unwrap(), module)? };
            let before_run = start.elapsed().as_secs_f64()*1e3;
            let ready_ms = frontend.elapsed().as_secs_f64()*1e3;
            let run_cpu = cpu_ms(); let run = Instant::now();
            let result = boot.get_typed_func::<Option<wasmtime::Func>, i32>(&mut store, units::PAGE_LINKED)
                .map_err(error)?.call(&mut store, Some(entry)).and_then(|status| {
                    if status == 0 { Ok(()) } else { Err(wasmtime::format_err!("script or microtask checkpoint failed")) }
                });
            let totals = store.data_mut().state.take_lazy_totals();
            if result.is_err() {
                if let Some(exception) = store.take_pending_exception()
                    && let Ok(wasmtime::Val::AnyRef(value)) = exception.field(&mut store, 0) {
                    let args = instance.get_typed_func::<Option<wasmtime::Rooted<wasmtime::AnyRef>>, wasmtime::Rooted<wasmtime::ArrayRef>>(&mut store, "func/create_arguments_1").map_err(error)?.call(&mut store, value).map_err(error)?;
                    instance.get_typed_func::<(i32, wasmtime::Rooted<wasmtime::ArrayRef>), ()>(&mut store, "func/fs_write_values").map_err(error)?.call(&mut store, (1,args)).map_err(error)?;
                }
            }
            let profiles = store.data_mut().state.take_lazy_profiles();
            let locations: Vec<_> = profiles.iter().map(|p|json!({"function":p.function,"batch":p.batch,
                "functions":p.functions,"bytes":p.source_bytes,"translation_ms":p.translation_ms,"native_ms":p.native_ms})).collect();
            println!("{}",json!({"visit":visit,"script":index,"first_statement_ms":before_run,
                "compile_to_statement_ms":ready_ms,
                "run_ms":run.elapsed().as_secs_f64()*1e3,"run_cpu_ms":cpu_ms()-run_cpu,"profiles_first128":locations,"lazy_totals":totals,
                "output":String::from_utf8_lossy(&store.data().output),"error":result.as_ref().err().map(|e|format!("{e:#}"))}));
            // HTML continues with subsequent classic scripts after reporting
            // an uncaught exception. Keep the partial failures in the record.
        }
        let host = store.data_mut();
        let output = String::from_utf8(host.output.clone())?;
        let digest = output.lines().find_map(|line|line.strip_prefix("BENCH ")).map(|line|
            serde_json::from_str::<serde_json::Value>(line).map(|v|v["digest"].clone())).transpose()?;
        if let Some(expected) = &expected { ensure!(expected == &digest, "digest changed"); } else { expected = Some(digest.clone()); }
        let cache = native_cache.lock().unwrap();
        let profile = host.state.take_lazy_eager_profile();
        learned.merge(&profile);
        if let Ok(path) = std::env::var("FERROSCRIPT_BATCH_PROFILE_OUT") { std::fs::write(path, serde_json::to_vec(&learned)?)?; }
        println!("{}", json!({"complete":visit,"elapsed_ms":start.elapsed().as_secs_f64()*1e3,"cpu_ms":cpu_ms()-cpu,
            "native_hits":host.hits,"native_misses":host.misses,"native_ms":host.native_ms,"digest":digest,
            "cache_entries":cache.modules.len(),"cache_bytes":cache.bytes,
            "profile_bytes":serde_json::to_vec(&profile)?.len()}));
    }
    Ok(())
}
