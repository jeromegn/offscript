//! Compile once, then move the checked module into an HTTP server.
use anyhow::Result;
use std::time::Instant;

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct CompilationMetrics {
    pub frontend_ms: f64,
    pub machine_code_ms: f64,
    pub wasm_bytes: usize,
    pub peak_rss_kib: Option<u64>,
}

pub struct CompiledApplication {
    pub module: wasmtime::Module,
    pub wasm: Vec<u8>,
    pub metrics: CompilationMetrics,
}

/// The HTTP engine must enable epochs so request deadlines remain effective.
pub fn engine() -> Result<wasmtime::Engine> {
    engine_with_gc_heap(None)
}

/// Override the initial per-store heap capacity; this is not a growth limit.
pub fn engine_with_gc_heap(initial_bytes: Option<u64>) -> Result<wasmtime::Engine> {
    configured_engine(initial_bytes, true)
}

/// Load trusted precompiled modules without initializing a compiler in the
/// serving process. Raw Wasm and source compilation still use the normal engine.
pub fn engine_for_precompiled(initial_bytes: Option<u64>) -> Result<wasmtime::Engine> {
    configured_engine(initial_bytes, false)
}

fn configured_engine(initial_bytes: Option<u64>, compilation: bool) -> Result<wasmtime::Engine> {
    let mut config = crate::runtime_config();
    config.epoch_interruption(true);
    if std::env::var_os("OFFSCRIPT_HTTP_PROFILE").is_some() {
        config.profiler(wasmtime::ProfilingStrategy::PerfMap);
    }
    if let Some(bytes) = initial_bytes {
        config.gc_heap_initial_size(bytes);
    }
    // Compiler-related configuration must be applied before disabling it.
    config.enable_compiler(compilation);
    wasmtime::Engine::new(&config).map_err(|e| anyhow::anyhow!("{e:#}"))
}

pub fn compile_application(source: &str, count_allocations: bool) -> Result<CompiledApplication> {
    compile_application_with_gc_heap(source, count_allocations, None)
}

pub fn compile_application_with_gc_heap(
    source: &str,
    count_allocations: bool,
    initial_bytes: Option<u64>,
) -> Result<CompiledApplication> {
    let start = Instant::now();
    let _tier2 = crate::tier2::CompileScope::enter();
    let artifact = super::guest::compile(source)?;
    let wasm = if count_allocations {
        crate::regex_engine::link(wat::parse_str(super::allocation_profile::instrument(
            &crate::benchmark::instrument_allocations(&artifact.wat),
        )?)?)?
    } else {
        artifact.wasm
    };
    drop(artifact.wat);
    drop(artifact.legacy_wat);
    let frontend_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let module = wasmtime::Module::new(&engine_with_gc_heap(initial_bytes)?, &wasm)
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    let machine_code_ms = start.elapsed().as_secs_f64() * 1000.0;
    let metrics = CompilationMetrics {
        frontend_ms,
        machine_code_ms,
        wasm_bytes: wasm.len(),
        peak_rss_kib: process_peak_rss_kib(),
    };
    Ok(CompiledApplication {
        module,
        wasm,
        metrics,
    })
}

/// Linux process RSS high-water mark; absent on other platforms.
pub fn process_peak_rss_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status.lines().find_map(|line| {
        line.strip_prefix("VmHWM:")?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn precompiled_engine_runs_gc_code_and_preserves_epoch_deadlines() {
        let compiler = super::engine_with_gc_heap(Some(256 * 1024)).unwrap();
        let wasm = r#"(module
            (type $cell (struct (field i32)))
            (func (export "run") (result i32)
                i32.const 42 struct.new $cell struct.get $cell 0))"#;
        let module = wasmtime::Module::new(&compiler, wasm).unwrap();
        let bytes = module.serialize().unwrap();
        drop(module);
        drop(compiler);
        let runtime = super::engine_for_precompiled(Some(256 * 1024)).unwrap();
        assert!(wasmtime::Module::new(&runtime, wasm).is_err());
        // SAFETY: these bytes came directly from our own Module::serialize.
        let module = unsafe { wasmtime::Module::deserialize(&runtime, &bytes) }.unwrap();
        let mut store = wasmtime::Store::new(&runtime, ());
        store.set_epoch_deadline(1);
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
        let run = instance
            .get_typed_func::<(), i32>(&mut store, "run")
            .unwrap();
        assert_eq!(run.call(&mut store, ()).unwrap(), 42);
        store.gc(None).unwrap();
        assert_eq!(run.call(&mut store, ()).unwrap(), 42);
        runtime.increment_epoch();
        assert!(run.call(&mut store, ()).is_err());
    }
}
