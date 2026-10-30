use anyhow::{Context, Result, bail};
#[path = "shared/allocator.rs"]
mod native_allocator;
use ferroscript::http::{EngineKind, ServerConfig};
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    time::Instant,
};

fn compile_worker(
    source: &str,
    count_allocations: bool,
    initial_heap: Option<u64>,
    output: Option<&std::path::Path>,
) -> Result<()> {
    let mut compiled = ferroscript::http::prepared::compile_application_with_gc_heap(
        source,
        count_allocations,
        initial_heap,
    )?;
    let serialized = compiled
        .module
        .serialize()
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    let serialized_bytes = serialized.len();
    if let Some(prefix) = output {
        std::fs::write(prefix.with_extension("wasm"), &compiled.wasm)?;
        std::fs::write(prefix.with_extension("cwasm"), &serialized)?;
    } else {
        std::io::stdout().lock().write_all(&serialized)?;
    }
    compiled.metrics.peak_rss_kib = ferroscript::http::prepared::process_peak_rss_kib();
    let metadata = serde_json::json!({"compiler_pid":std::process::id(), "compiler":compiled.metrics,
        "serialized_bytes":serialized_bytes});
    if output.is_some() {
        println!("{metadata}");
    } else {
        eprintln!("{metadata}");
    }
    Ok(())
}

fn isolated_compile(
    source: String,
    count_allocations: bool,
    initial_heap: Option<u64>,
) -> Result<(wasmtime::Module, serde_json::Value)> {
    let start = Instant::now();
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg("--internal-compile-http")
        .stdin(Stdio::piped())
        .stderr(Stdio::piped());
    // The child writes directly into a private file. No serving-process Vec
    // duplicates the compiled image, and untouched code/data pages stay cold.
    #[cfg(target_os = "linux")]
    let compiled_file = private_compiler_output()?;
    #[cfg(target_os = "linux")]
    command.stdout(Stdio::from(compiled_file.try_clone()?));
    #[cfg(not(target_os = "linux"))]
    command.stdout(Stdio::piped());
    if count_allocations {
        command.arg("--count-allocations");
    }
    if let Some(bytes) = initial_heap {
        command
            .arg("--gc-heap-mib")
            .arg((bytes / (1024 * 1024)).to_string());
    }
    let mut child = command.spawn().context("start isolated compiler")?;
    // Only our own compiler can populate the private output channel.
    let written = child.stdin.take().unwrap().write_all(source.as_bytes());
    let output = child
        .wait_with_output()
        .context("wait for isolated compiler")?;
    anyhow::ensure!(
        output.status.success(),
        "isolated compiler: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    written.context("send application to isolated compiler")?;
    let mut metadata: serde_json::Value =
        serde_json::from_slice(&output.stderr).context("compiler metadata")?;
    #[cfg(target_os = "linux")]
    let output_bytes = compiled_file.metadata()?.len();
    #[cfg(not(target_os = "linux"))]
    let output_bytes = output.stdout.len() as u64;
    anyhow::ensure!(
        metadata["serialized_bytes"].as_u64() == Some(output_bytes),
        "unexpected output from isolated compiler"
    );
    metadata["wall_ms"] = (start.elapsed().as_secs_f64() * 1000.0).into();
    let start = Instant::now();
    let engine = ferroscript::http::prepared::engine_for_precompiled(initial_heap)?;
    #[cfg(target_os = "linux")]
    let module = {
        seal_compiler_output(&compiled_file)?;
        metadata["module_transport"] = "sealed-file".into();
        // SAFETY: the successful child is this executable's compiler and never
        // runs guest code. Size is checked above. The private memfd is sealed
        // against writes, resizing and removal of seals for the module lifetime.
        unsafe { wasmtime::Module::deserialize_open_file(&engine, compiled_file) }
    };
    #[cfg(not(target_os = "linux"))]
    let module = {
        metadata["module_transport"] = "owned-bytes".into();
        // SAFETY: only our successful compiler child supplies this private pipe.
        unsafe { wasmtime::Module::deserialize(&engine, &output.stdout) }
    };
    let module = module.map_err(|e| anyhow::anyhow!("load isolated compiler output: {e:#}"))?;
    metadata["module_load_ms"] = (start.elapsed().as_secs_f64() * 1000.0).into();
    Ok((module, metadata))
}

#[cfg(target_os = "linux")]
fn private_compiler_output() -> Result<std::fs::File> {
    use rustix::fs::{MemfdFlags, memfd_create};
    Ok(memfd_create(
        "ferroscript-compiled",
        MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
    )
    .context("create private compiler output")?
    .into())
}

#[cfg(target_os = "linux")]
fn seal_compiler_output(file: &std::fs::File) -> Result<()> {
    use rustix::fs::{SealFlags, fcntl_add_seals};
    fcntl_add_seals(
        file,
        SealFlags::WRITE | SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL,
    )
    .context("make compiler output permanently immutable")?;
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    #[test]
    fn sealed_compiler_output_rejects_mutation_and_executes() {
        let engine = wasmtime::Engine::default();
        let module = wasmtime::Module::new(
            &engine,
            "(module (func (export \"run\") (result i32) i32.const 42))",
        )
        .unwrap();
        let mut file = private_compiler_output().unwrap();
        file.write_all(&module.serialize().unwrap()).unwrap();
        let mut other = file.try_clone().unwrap();
        seal_compiler_output(&file).unwrap();
        assert!(other.write_all(b"corrupt").is_err());
        assert!(other.set_len(0).is_err());
        // SAFETY: these bytes are our serialized module, now permanently sealed.
        let loaded = unsafe { wasmtime::Module::deserialize_open_file(&engine, file) }.unwrap();
        drop(module);
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &loaded, &[]).unwrap();
        assert_eq!(
            instance
                .get_typed_func::<(), i32>(&mut store, "run")
                .unwrap()
                .call(&mut store, ())
                .unwrap(),
            42
        );
    }
}

fn main() -> Result<()> {
    // Tokio's workers and blocking pool compile modules; give them the stack
    // Wasmtime's limit assumes instead of 2 MiB (docs/stack-overflow.md).
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(ferroscript::GUEST_THREAD_STACK_BYTES)
        .enable_all()
        .build()?
        .block_on(run())
}

async fn run() -> Result<()> {
    let mut config = ServerConfig {
        metrics_endpoint: true,
        ..Default::default()
    };
    let mut args = std::env::args().skip(1);
    let mut source = None;
    let mut isolate = false;
    let mut internal_compile = false;
    let mut compile_output = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--isolate-compilation" => isolate = true,
            "--quickjs-native-json" => config.quickjs_native_json = true,
            "--internal-compile-http" => internal_compile = true,
            "--compile-only" => {
                compile_output = Some(std::path::PathBuf::from(
                    args.next().context("--compile-only output prefix")?,
                ))
            }
            "--count-allocations" => config.count_allocations = true,
            "--memory-diagnostics" => config.memory_diagnostics = true,
            "--memory-details" => config.memory_details = true,
            "--gc-target-percent" => {
                config.gc_target_percent = Some(args.next().context("GC target percent")?.parse()?)
            }
            "--gc-idle-ms" => {
                let ms: u64 = args.next().context("GC idle milliseconds")?.parse()?;
                config.gc_idle_after = (ms != 0).then(|| std::time::Duration::from_millis(ms));
            }
            "--native-heap-idle-ms" => {
                let ms: u64 = args
                    .next()
                    .context("Native heap idle milliseconds")?
                    .parse()?;
                config.native_heap_idle_after =
                    (ms != 0).then(|| std::time::Duration::from_millis(ms));
            }
            "--gc-heap-mib" => {
                let mib = args.next().context("--gc-heap-mib size")?.parse::<u64>()?;
                anyhow::ensure!(mib > 0, "--gc-heap-mib must be positive");
                config.gc_heap_initial_bytes = Some(
                    mib.checked_mul(1024 * 1024)
                        .context("GC heap size overflow")?,
                );
            }
            "--listen" => config.listen = args.next().context("--listen address")?.parse()?,
            "--workers" => config.workers = args.next().context("--workers count")?.parse()?,
            "--timeout-ms" => {
                config.timeout =
                    std::time::Duration::from_millis(args.next().context("timeout")?.parse()?)
            }
            "--max-requests" => {
                config.max_requests = args.next().context("concurrency")?.parse()?
            }
            "--engine" => {
                config.engine = match args.next().context("--engine name")?.as_str() {
                    "wasm" => EngineKind::Wasm,
                    "native" => EngineKind::Native,
                    #[cfg(feature = "http-quickjs")]
                    "quickjs" => EngineKind::QuickJs,
                    other => bail!(
                        "Unsupported engine {other}; QuickJS requires --features http-quickjs"
                    ),
                }
            }
            "--help" => {
                println!(
                    "ferroscript-http [--engine wasm|native|quickjs] [--listen IP:PORT] [--workers N] [--timeout-ms N] [--max-requests N] [--isolate-compilation | --compile-only OUTPUT_PREFIX] [app.js]\n\
                     --isolate-compilation: compile in a child that exits before serving; report compiler peak RSS separately.\n\
                     --compile-only: write OUTPUT_PREFIX.wasm and .cwasm, print compilation metrics, and exit.\n\
                     --quickjs-native-json: use built-in JSON in the optional QuickJS reference engine."
                );
                println!(
                    "--gc-heap-mib N: initial GC heap MiB per Wasm worker (default 8); permits subsequent growth.\n\
                     --gc-target-percent N: override automatic GC target (50% below 8 MiB/worker, 65% above); accepts 1..99.\n\
                     --gc-idle-ms N: collect and discard unused GC pages after idle (default 1000, 0 disables).\n\
                     --native-heap-idle-ms N: opt-in glibc trimming after idle and GC (default 0; requires --no-default-features)."
                );
                println!(
                    "--memory-diagnostics: enable idle-only POST /__ferroscript/diagnostics/gc; Rust allocation counters require --features http-memory-diagnostics at build time."
                );
                println!(
                    "--memory-details: enable GET /__ferroscript/diagnostics/memory (addresses, capacities, GC counters; no forced GC)."
                );
                return Ok(());
            }
            _ if !arg.starts_with('-') && source.is_none() => source = Some(arg),
            _ => bail!("Unexpected argument {arg}"),
        }
    }
    if let Some(path) = source {
        config.source = std::fs::read_to_string(path)?;
    }
    anyhow::ensure!(
        !(isolate && (internal_compile || compile_output.is_some())),
        "conflicting compilation modes"
    );
    anyhow::ensure!(
        !(internal_compile && compile_output.is_some()),
        "conflicting compilation modes"
    );
    anyhow::ensure!(
        !(isolate || internal_compile || compile_output.is_some())
            || matches!(config.engine, EngineKind::Wasm),
        "compilation options require the Wasm engine"
    );
    anyhow::ensure!(
        config.gc_heap_initial_bytes.is_none() || matches!(config.engine, EngineKind::Wasm),
        "--gc-heap-mib requires the Wasm engine"
    );
    let initial_heap = config.gc_heap_initial_bytes;
    if internal_compile {
        let mut source = String::new();
        std::io::stdin().read_to_string(&mut source)?;
        return compile_worker(&source, config.count_allocations, initial_heap, None);
    }
    if let Some(prefix) = compile_output {
        return compile_worker(
            &config.source,
            config.count_allocations,
            initial_heap,
            Some(&prefix),
        );
    }
    let compiler = if isolate {
        let source = config.source.clone();
        let count = config.count_allocations;
        let (module, metadata) =
            tokio::task::spawn_blocking(move || isolated_compile(source, count, initial_heap))
                .await??;
        config.prepared_module = Some(module);
        config.gc_heap_initial_bytes = None;
        Some(metadata)
    } else {
        None
    };
    let mode = if isolate {
        "isolated"
    } else if matches!(config.engine, EngineKind::Wasm) {
        "in-process"
    } else {
        "none"
    };
    let native_json = config.quickjs_native_json;
    let native_heap_idle_ms = config.native_heap_idle_after.map(|d| d.as_millis());
    let heap_setting = matches!(config.engine, EngineKind::Wasm)
        .then_some(initial_heap.unwrap_or(8 * 1024 * 1024));
    let server = ferroscript::http::start(config).await?;
    println!(
        "{}",
        serde_json::json!({"address":server.address.to_string(),"compile_ms":server.compile_milliseconds,
            "startup_ms":server.startup_milliseconds,"wasmtime":"50.0.0", "compilation_mode":mode,
            "isolated_compilation":compiler, "quickjs_native_json":native_json,
            "gc_heap_initial_bytes":heap_setting,
            "native_heap_idle_ms":native_heap_idle_ms,
            "serving_peak_rss_kib_at_startup":ferroscript::http::prepared::process_peak_rss_kib()})
    );
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {_=tokio::signal::ctrl_c()=>{},_=term.recv()=>{}}
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await?;
    println!("{}", server.shutdown().await?);
    Ok(())
}
