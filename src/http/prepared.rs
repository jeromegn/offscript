//! Compile once, then move the checked module into an HTTP server.
use anyhow::{Context, Result};
use std::{path::Path, sync::Arc, time::Instant};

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

/// Code and read-only link inputs shared during worker startup. Each worker
/// creates its own store and executes the application exactly once.
pub struct TieredApplication {
    pub(crate) runtime: wasmtime::Module,
    pub(crate) shell: wasmtime::Module,
    pub(crate) lazy: Arc<crate::lazy::LazyOptions>,
    pub(crate) entry: TieredEntry,
    pub(crate) intl_parts: crate::intl_partition::Parts,
}

pub(crate) enum TieredEntry {
    Script(crate::embedding::LazyScriptUnit, wasmtime::Module),
    Modules(Arc<super::tiered_modules::Modules>),
}

impl TieredApplication {
    /// Prepare without running any user code. An unsupported graph can still
    /// use the whole-program compiler at this point, before any side effects.
    pub fn from_path(
        path: &Path,
        language: crate::modules::Language,
        explicit_module: bool,
        initial_heap: u64,
    ) -> Result<Option<Self>> {
        use super::tiered_modules::Modules;
        use crate::modules::{self, Language};
        anyhow::ensure!(
            !explicit_module || language == Language::JavaScript,
            "modules are JavaScript scripts for the HTTP runtime"
        );
        let mut lazy = crate::lazy::LazyOptions::from_env()?;
        if lazy.tier_threshold == Some(0) {
            return Ok(None);
        }
        lazy.tier_threshold.get_or_insert(64);
        lazy.batch_bytes = 1;
        let options = super::guest::runtime_options();
        let engine = tiered_server_engine(initial_heap)?;
        let mut script = None;
        let modules = if explicit_module {
            Modules::from_entry(path)?
        } else {
            if language == Language::JavaScript {
                let text = std::fs::read_to_string(path)
                    .with_context(|| format!("reading {}", path.display()))?;
                if !modules::has_module_syntax(&text) {
                    script = Some(text);
                }
            }
            if script.is_some() {
                None
            } else if let Some((graph, _)) = modules::bundle_native_http(path, language)? {
                Modules::from_graph(graph)?
            } else {
                script = Some(modules::bundle_file(path, language, true)?.javascript);
                None
            }
        };
        // The shared shell does not carry application-specific Intl hints.
        // Inspect a script once before handing its buffer to the compiler.
        let intl_parts = script.as_deref().map_or(0, |text| crate::engines::intl_names(&[text]));
        let entry = if let Some(modules) = modules {
            TieredEntry::Modules(Arc::new(modules))
        } else if let Some(text) = script {
            crate::script_sources::name_file(path);
            let (unit, native, _) = crate::units::tier0_program_script(
                &engine, text.into(), options, &lazy,
            )?;
            TieredEntry::Script(unit, native)
        } else {
            return Ok(None);
        };
        let shell = crate::units::tier0_program_shell(&engine, options)?;
        let id = crate::units::runtime_id(&shell).context("HTTP shell has no runtime import")?;
        let runtime = crate::units::http_runtime_module(&engine, &id)?;
        anyhow::ensure!(
            runtime.exports().any(|e| e.name() == "offscript.http.dispatch"),
            "linked runtime lacks HTTP dispatch"
        );
        // Reserve near-code address space right after loading the runtime so
        // later tier units can bind direct `call rel32` into the runtime.
        if near_units_enabled() {
            engine.offscript_reserve_near(&runtime);
        }
        if let TieredEntry::Modules(modules) = &entry {
            modules.prepare_startup(&engine, &lazy);
        }
        crate::preparation_memory::release();
        Ok(Some(Self { runtime, shell, lazy: Arc::new(lazy), entry, intl_parts }))
    }
}

/// The HTTP engine must enable epochs so request deadlines remain effective.
pub fn engine() -> Result<wasmtime::Engine> {
    engine_with_gc_heap(None)
}

/// Override the initial per-store heap capacity; this is not a growth limit.
pub fn engine_with_gc_heap(initial_bytes: Option<u64>) -> Result<wasmtime::Engine> {
    configured_engine(initial_bytes, true, false, false)
}

/// Load trusted precompiled modules without initializing a compiler in the
/// serving process. Raw Wasm and source compilation still use the normal engine.
pub fn engine_for_precompiled(initial_bytes: Option<u64>) -> Result<wasmtime::Engine> {
    configured_engine(initial_bytes, false, false, false)
}

/// Only a source server with between-request installation points can learn.
/// The distribution compiler and precompiled-only engines never opt in.
pub(crate) fn tiered_server_engine(heap: u64) -> Result<wasmtime::Engine> {
    let learn = cfg!(feature = "adaptive-codegen")
        && std::env::var_os("OFFSCRIPT_ADAPTIVE").as_deref() != Some(std::ffi::OsStr::new("0"));
    configured_engine(Some(heap), true, learn, true)
}

/// Default budget (in MiB) for private pages created by direct unit->runtime
/// `call rel32` linking on Linux x86-64. `OFFSCRIPT_UNIT_LINK=0` disables it.
const DEFAULT_UNIT_LINK_MIB: usize = 32;

/// `OFFSCRIPT_NEAR_UNITS=0` disables reserving a recyclable 256 MiB near-code
/// virtual address window beside the shared runtime on Linux x86-64.
pub(crate) fn near_units_enabled() -> bool {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return false;
    }
    std::env::var_os("OFFSCRIPT_NEAR_UNITS").is_none_or(|v| v != "0")
}

/// `OFFSCRIPT_UNIT_LINK=N`: tiered units call the shared runtime directly via
/// `call rel32` up to `N` MiB of private code pages per engine. Defaults to 32
/// MiB on Linux x86-64 (`0` disables); always disabled on other targets.
fn unit_link_limit() -> Option<usize> {
    // An unsupported target must also keep the ordinary cache key and avoid
    // retaining the runtime for a binding step that would do nothing.
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return None;
    }
    let mib: usize = match std::env::var("OFFSCRIPT_UNIT_LINK") {
        Ok(raw) => raw.parse().ok()?,
        Err(_) => DEFAULT_UNIT_LINK_MIB,
    };
    mib.checked_mul(1 << 20).filter(|&limit| limit != 0)
}

fn configured_engine(
    initial_bytes: Option<u64>,
    compilation: bool,
    learn: bool,
    link_imports: bool,
) -> Result<wasmtime::Engine> {
    let mut config = crate::runtime_config();
    config.offscript_accept_block_counters(learn);
    if link_imports && let Some(limit) = unit_link_limit() {
        config.offscript_link_imports(crate::units::IMPORT_NAMESPACE, limit);
    }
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
                ;; A loop checks the deadline when it repeats.
                (local $again i32)
                (loop $twice (br_if $twice (local.tee $again (i32.eqz (local.get $again)))))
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
