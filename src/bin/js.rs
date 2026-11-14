//! Run an unchanged classic JavaScript script through JAWSM and Wasmtime.
use anyhow::{Context, Result, ensure};
use std::{fs, path::PathBuf};

fn main() -> Result<()> {
    // The guest runs on the thread that calls into it; the main thread's stack
    // is the process limit, so use one with the stack Wasmtime's limit assumes
    // (docs/stack-overflow.md).
    ferroscript::with_guest_stack(run)
}

fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let mut input = PathBuf::from(args.next().context(
        "usage: js [--no-bindings] [--no-numbers] [--no-additions] [--no-lookups] [--no-forwarding] [--no-constants] [--no-empty-args] [--no-strings] [--no-call-table] [--compile-only] [--web-fetch-browser-rules] input.js [artifact-directory]",
    )?);
    let mut options = ferroscript::JavascriptOptions::default();
    let mut compile_only = false;
    while input.as_os_str() == "--no-bindings"
        || input.as_os_str() == "--no-numbers"
        || input.as_os_str() == "--no-additions"
        || input.as_os_str() == "--no-lookups"
        || input.as_os_str() == "--no-forwarding"
        || input.as_os_str() == "--no-constants"
        || input.as_os_str() == "--no-empty-args"
        || input.as_os_str() == "--no-strings"
        || input.as_os_str() == "--no-call-table"
        || input.as_os_str() == "--compile-only"
        || input.as_os_str() == "--web-fetch-browser-rules"
    {
        if input.as_os_str() == "--web-fetch-browser-rules" {
            options.web_fetch_browser_rules = true;
        } else if input.as_os_str() == "--no-bindings" {
            options.optimize_bindings = false;
        } else if input.as_os_str() == "--no-numbers" {
            options.optimize_numbers = false;
        } else if input.as_os_str() == "--no-additions" {
            options.optimize_additions = false;
        } else if input.as_os_str() == "--no-lookups" {
            options.optimize_lookups = false;
        } else if input.as_os_str() == "--no-forwarding" {
            options.optimize_forwarding = false;
        } else if input.as_os_str() == "--no-constants" {
            options.optimize_constants = false;
        } else if input.as_os_str() == "--no-empty-args" {
            options.optimize_empty_arguments = false;
        } else if input.as_os_str() == "--no-strings" {
            options.optimize_strings = false;
        } else if input.as_os_str() == "--no-call-table" {
            options.optimize_function_tables = false;
        } else {
            compile_only = true;
        }
        input = PathBuf::from(
            args.next()
                .context("compiler options require an input script")?,
        );
    }
    if input.as_os_str() == "--run-wasm-gc-heap" {
        ensure!(!compile_only, "--compile-only requires a source script");
        let bytes = args
            .next()
            .context("expected initial GC heap size in bytes")?;
        let bytes: u64 = bytes
            .to_str()
            .context("GC heap size must be UTF-8")?
            .parse()
            .context("GC heap size must be an unsigned integer")?;
        let path = args.next().context("expected a Wasm module")?;
        ensure!(
            args.next().is_none(),
            "usage: js --run-wasm-gc-heap BYTES module.wasm"
        );
        let mut config = ferroscript::runtime_config();
        config.gc_heap_initial_size(bytes);
        let engine =
            wasmtime::Engine::new(&config).map_err(|error| anyhow::anyhow!("{error:#}"))?;
        let module = wasmtime::Module::from_file(&engine, path)
            .map_err(|error| anyhow::anyhow!("{error:#}"))?;
        print!("{}", ferroscript::execute_javascript_module(&module)?);
        return Ok(());
    }
    if input.as_os_str() == "--run-wasm-inlining" || input.as_os_str() == "--inspect-wasm-inlining"
    {
        ensure!(!compile_only, "--compile-only requires a source script");
        let mode = args
            .next()
            .context("expected inlining mode: no, intrinsics, yes")?;
        let mode = mode.to_str().context("inlining mode must be UTF-8")?;
        let inlining = match mode {
            "no" => wasmtime::Inlining::No,
            "intrinsics" => wasmtime::Inlining::Intrinsics,
            "yes" => wasmtime::Inlining::Yes,
            _ => anyhow::bail!("expected inlining mode: no, intrinsics, yes"),
        };
        let wasm = fs::read(args.next().context("expected a Wasm module")?)?;
        ensure!(
            args.next().is_none(),
            "usage: js --run-wasm-inlining MODE module.wasm"
        );
        let inspect = input.as_os_str() == "--inspect-wasm-inlining";
        let rss_before = inspect.then(resident_kib).flatten();
        let mut config = ferroscript::runtime_config();
        config.compiler_inlining(inlining);
        let engine =
            wasmtime::Engine::new(&config).map_err(|error| anyhow::anyhow!("{error:#}"))?;
        let start = std::time::Instant::now();
        let module =
            wasmtime::Module::new(&engine, wasm).map_err(|error| anyhow::anyhow!("{error:#}"))?;
        let compile_ms = start.elapsed().as_secs_f64() * 1000.0;
        let rss_compiled = inspect.then(resident_kib).flatten();
        let start = std::time::Instant::now();
        let stdout = ferroscript::execute_javascript_module(&module)?;
        let execute_ms = start.elapsed().as_secs_f64() * 1000.0;
        if inspect {
            let rss_after_store_drop = resident_kib();
            let serialized_bytes = module
                .serialize()
                .map_err(|error| anyhow::anyhow!("{error:#}"))?
                .len();
            println!(
                "{}",
                serde_json::json!({
                    "inlining": mode, "compile_ms": compile_ms, "execute_ms": execute_ms,
                    "serialized_module_bytes": serialized_bytes, "stdout": stdout,
                    "rss_kib": {"before_engine": rss_before, "after_compile": rss_compiled,
                        "after_store_drop_module_retained": rss_after_store_drop},
                })
            );
        } else {
            print!("{stdout}");
        }
        return Ok(());
    }
    if input.as_os_str() == "--run-wasm" || input.as_os_str() == "--run-wasm-metered" {
        ensure!(!compile_only, "--compile-only requires a source script");
        let wasm = fs::read(args.next().context("--run-wasm requires a module")?)?;
        ensure!(args.next().is_none(), "usage: js --run-wasm module.wasm");
        if input.as_os_str() == "--run-wasm-metered" {
            // Diagnostic execution uses the existing 100-million-fuel limit.
            // Guest-timed benchmarks must continue to use --run-wasm.
            print!("{}", ferroscript::execute(&wasm)?.stdout);
        } else {
            print!("{}", ferroscript::execute_javascript(&wasm)?);
        }
        return Ok(());
    }
    let output = args.next().map(PathBuf::from);
    ensure!(
        args.next().is_none(),
        "usage: js [--no-bindings] [--no-numbers] [--no-additions] [--no-lookups] [--no-forwarding] [--no-constants] [--no-empty-args] [--no-strings] [--compile-only] [--web-fetch-browser-rules] input.js [artifact-directory]"
    );
    ensure!(
        !compile_only || output.is_some(),
        "--compile-only requires an artifact directory"
    );
    let source = fs::read_to_string(&input)?;
    let artifact = ferroscript::compile_javascript_with_options(&source, options)?;
    if let Some(output) = output {
        fs::create_dir_all(&output)?;
        fs::write(output.join("input.js"), &source)?;
        fs::write(output.join("program.wat"), &artifact.wat)?;
        fs::write(output.join("program.wasm"), &artifact.wasm)?;
    }
    if !compile_only {
        print!("{}", ferroscript::execute_javascript(&artifact.wasm)?);
    }
    Ok(())
}

// Linux diagnostic only. Resident pages include allocator-retained memory and
// generated code, not just live Rust objects or the guest heap.
fn resident_kib() -> Option<u64> {
    fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| {
            line.strip_prefix("VmRSS:")?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
}
