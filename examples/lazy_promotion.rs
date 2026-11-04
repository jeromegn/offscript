//! Release measurement aid: source.js -> three unpromoted and promoted fresh realms.
//! Use scripts/bench.py's assembled workloads. Runtime preparation is reported
//! separately. The bounded native cache models an embedding host, not CLI disk
//! caching; no native artifact is deserialized and no guest state is shared.
use anyhow::{Context, Result, ensure};
use ferroscript::{
    embedding,
    lazy::{EagerProfile, LazyOptions},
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
fn main() -> Result<()> {
    ferroscript::with_guest_stack(measure)
}
fn measure() -> Result<()> {
    let path = std::env::args()
        .nth(1)
        .context("usage: lazy_promotion SOURCE.js")?;
    let source = std::fs::read_to_string(&path)?;
    ferroscript::set_wat_text(false);
    let mut config = ferroscript::runtime_config();
    config.compiler_inlining(wasmtime::Inlining::No);
    let engine = Engine::new(&config).map_err(error)?;
    let start = Instant::now();
    let runtime = units::runtime(Variant::Script, Default::default())?;
    let base = Module::new(&engine, &runtime.wasm).map_err(error)?;
    println!(
        "{}",
        json!({"runtime_ready_ms":start.elapsed().as_secs_f64()*1e3})
    );
    let linker = linker(&engine)?;
    let sources = [&*source, "__fsDrain();"];
    let mut learned = EagerProfile::default();
    let mut expected = None;
    for promoted in [false, true] {
        let options = LazyOptions {
            batch_bytes: 1024,
            eager_profile: promoted.then(|| Arc::new(learned.clone())),
            ..Default::default()
        };
        let start = Instant::now();
        let artifact = runtime.compile_lazy_program(&sources, &options)?;
        let frontend_ms = start.elapsed().as_secs_f64() * 1e3;
        let start = Instant::now();
        let module = units::quick_module(&engine, &artifact.wasm)?;
        let initial_native_ms = start.elapsed().as_secs_f64() * 1e3;
        let cache = Arc::new(Mutex::new(NativeCache::default()));
        println!(
            "{}",
            json!({"promoted":promoted, "frontend_ms":frontend_ms, "initial_native_ms":initial_native_ms,
            "wasm_bytes":artifact.wasm.len(), "deferred_functions":artifact.lazy_program.as_ref().unwrap().functions(),
            "batches":artifact.lazy_program.as_ref().unwrap().batches(), "profile_bytes":serde_json::to_vec(&learned)?.len()})
        );
        for visit in 0..3 {
            let start = Instant::now();
            let mut host = Host {
                cache: cache.clone(),
                ..Default::default()
            };
            host.state.enable_lazy_promotion(true);
            // Telemetry is diagnostic only; its 128 entries are explicitly a lower bound.
            host.state.enable_lazy_profiling(true);
            let mut store = Store::new(&engine, host);
            let (instance, unit) =
                units::instantiate(&mut store, &linker, &base, &module).map_err(error)?;
            embedding::enable_dynamic(&mut store, instance, Variant::Script, Default::default())?;
            let inst_ms = start.elapsed().as_secs_f64() * 1e3;
            let run = unit
                .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
                .map_err(error)?;
            ensure!(
                run.call(&mut store, ()).map_err(error)? == 0,
                "guest failure"
            );
            let visit_ms = start.elapsed().as_secs_f64() * 1e3;
            let host = store.data_mut();
            let output = String::from_utf8(host.output.clone())?;
            // BENCH timing fields vary; the digest and other output must agree.
            let check = output
                .lines()
                .find_map(|line| line.strip_prefix("BENCH "))
                .map(|line| {
                    serde_json::from_str::<serde_json::Value>(line).map(|v| v["digest"].clone())
                })
                .transpose()?;
            if let Some(old) = &expected {
                ensure!(old == &check, "digest mismatch");
            } else {
                expected = Some(check.clone());
            }
            let phases = host.state.take_lazy_profiles();
            let translation_ms: f64 = phases.iter().map(|p| p.translation_ms).sum();
            let profile = host.state.take_lazy_eager_profile();
            learned.merge(&profile);
            let cache = cache.lock().unwrap();
            println!(
                "{}",
                json!({"promoted":promoted, "visit":visit, "visit_ms":visit_ms, "instantiate_ms":inst_ms,
                "native_ms":host.native_ms, "native_hits":host.hits, "native_misses":host.misses,
                "translation_ms_first128":translation_ms, "telemetry_entries":phases.len(),
                "cache_entries":cache.modules.len(), "cache_code_bytes":cache.bytes, "digest":check,
                "output":output, "profile_bytes":serde_json::to_vec(&learned)?.len()})
            );
        }
    }
    Ok(())
}
