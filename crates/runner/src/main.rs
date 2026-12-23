//! Native-image host used as the prefix of a standalone executable.
//! Build separately from the compiler so Wasmtime can omit code generation.
use anyhow::{Context, Result};
use wasmtime::{Collector, Config, Engine, Inlining};

extern crate self as offscript;

macro_rules! export_key {
    ($name:expr) => {
        const { wasmtime::ExportKey::new($name) }
    };
}

mod host;
pub(crate) use host::{embedding, musl_math, musl_math_tables};
#[cfg(feature = "http")]
mod http;

// Share the file format, validated native loader, cache and HTTP CLI with
// Offscript. Only the compiler uses the writing and fallback paths.
#[path = "../../../src/cli/allocator.rs"]
mod allocator;
#[path = "../../../src/cache_dir.rs"]
mod cache_dir;
#[path = "../../../src/load_timings.rs"]
#[allow(dead_code)]
mod load_timings;
#[path = "../../../src/native_allocator.rs"]
pub mod native_allocator;
#[path = "../../../src/runtime_cache.rs"]
#[allow(dead_code)]
mod runtime_cache;
#[path = "../../../src/script_sources.rs"]
#[allow(dead_code)]
mod script_sources;
#[path = "../../../src/standalone.rs"]
#[allow(dead_code)]
mod standalone;

const GUEST_THREAD_STACK_BYTES: usize = 16 * 1024 * 1024;

fn intl_use_system_locale() {
    #[cfg(feature = "intl")]
    offscript_intl_host::use_system_locale();
}

// Match the settings used when precompiling a standalone image. Wasmtime
// validates the CPU and engine settings before accepting its native code.
fn engine(http: bool, heap: u64) -> Result<Engine> {
    let mut config = Config::new();
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .wasm_exceptions(true)
        .collector(Collector::Generational)
        .max_wasm_stack(2 << 20)
        .shared_memory(true)
        .offscript_host_entries_for_exports_only(true)
        .compiler_inlining(Inlining::Yes)
        .epoch_interruption(http)
        .gc_heap_initial_size(heap);
    Engine::new(&config).map_err(|e| anyhow::anyhow!("{e:#}"))
}

fn run() -> Result<()> {
    let bundle = standalone::detect_current_exe()
        .context("this runner needs an application built by offscript compile")??;
    bundle.run()
}

fn start() -> Result<()> {
    allocator::release_loader_metadata();
    allocator::apply_background_thread_setting();
    load_timings::start();
    host::guest_thread_builder()
        .spawn(run)?
        .join()
        .map_err(|_| anyhow::anyhow!("guest thread panicked"))?
}

fn main() -> std::process::ExitCode {
    match start() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
