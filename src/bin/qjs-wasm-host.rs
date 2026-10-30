//! Runs a script on QuickJS-NG compiled to Wasm (bench/qjs-wasm) inside Wasmtime,
//! the way Bowser runs page scripts, for scripts/bench.py.
//!
//!     qjs-wasm-host quickjs.wasm script.js
//!
//! The engine is Ferroscript's `runtime_config()` (the one `ferroscript run`
//! uses), so both sides share Wasmtime's code generation settings; set
//! `QJS_WASM_FUEL=1` to add fuel metering as Bowser does. The module's native
//! code is cached beside it (`quickjs.wasm.cwasm`), standing in for Bowser's
//! native module cache, so a run pays for deserialization, not compilation.
//! `FERROSCRIPT_TIMINGS=1` prints phases in the format of the Ferroscript CLI.
use anyhow::{Context, Result};
use std::io::Write;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use wasmtime::{Caller, Engine, Linker, Module, Store};

fn memory_mib() -> (u64, u64) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
            .unwrap_or(0)
            / 1024
    };
    (field("VmRSS:"), field("VmHWM:"))
}

fn phase(enabled: bool, name: &str, start: Instant) {
    if enabled {
        let (rss, peak) = memory_mib();
        eprintln!(
            "[timings] {name}  {:.1} ms  rss {rss} MiB  peak {peak} MiB",
            start.elapsed().as_secs_f64() * 1000.0
        );
    }
}

fn load_module(engine: &Engine, path: &PathBuf, timings: bool) -> Result<Module> {
    let cached = PathBuf::from(format!("{}.cwasm", path.display()));
    let start = Instant::now();
    let fresh = match (std::fs::metadata(path), std::fs::metadata(&cached)) {
        (Ok(source), Ok(native)) => native.modified()? >= source.modified()?,
        _ => false,
    };
    if fresh {
        // SAFETY: the file was written by this program from a module we trust.
        if let Ok(module) = unsafe { Module::deserialize_file(engine, &cached) } {
            phase(timings, "load module (cached native code)", start);
            return Ok(module);
        }
    }
    let module = Module::from_file(engine, path).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    phase(timings, "Wasmtime compile", start);
    let temporary = cached.with_extension(format!(
        "cwasm.{}",
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    std::fs::write(&temporary, module.serialize().map_err(|e| anyhow::anyhow!("{e:#}"))?)?;
    std::fs::rename(&temporary, &cached)?;
    Ok(module)
}

fn main() -> Result<()> {
    let timings = std::env::var_os("FERROSCRIPT_TIMINGS").is_some_and(|v| v != "0");
    let mut args = std::env::args_os().skip(1);
    let module_path = PathBuf::from(args.next().context("usage: qjs-wasm-host quickjs.wasm script.js")?);
    let script = std::fs::read(args.next().context("usage: qjs-wasm-host quickjs.wasm script.js")?)?;
    let mut config = ferroscript::runtime_config();
    let fuel = std::env::var_os("QJS_WASM_FUEL").is_some_and(|v| v != "0");
    config.consume_fuel(fuel);
    let engine = Engine::new(&config).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    let module = load_module(&engine, &module_path, timings)?;

    let started = Instant::now();
    let mut store = Store::new(&engine, Vec::<u8>::new());
    if fuel {
        store.set_fuel(u64::MAX / 2).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    }
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap("env", "__rquickjs_host_now_us", || -> f64 {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |d| d.as_micros() as f64)
        })
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    linker
        .func_wrap(
            "env",
            "bench_print",
            |mut caller: Caller<'_, Vec<u8>>, pointer: i32, length: i32| {
                let memory = caller.get_export("memory").and_then(|e| e.into_memory()).unwrap();
                let data = memory.data(&caller)[pointer as usize..(pointer + length) as usize].to_vec();
                caller.data_mut().extend_from_slice(&data);
            },
        )
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    let instance = linker
        .instantiate(&mut store, &module)
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    phase(timings, "load runtime and instantiate", started);

    let started = Instant::now();
    let alloc = instance
        .get_typed_func::<i32, i32>(&mut store, "bench_alloc")
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    let run = instance
        .get_typed_func::<(i32, i32), i32>(&mut store, "bench_run")
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    let memory = instance.get_memory(&mut store, "memory").context("no memory export")?;
    let pointer = alloc
        .call(&mut store, script.len() as i32 + 1)
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    memory.write(&mut store, pointer as usize, &script)?;
    memory.write(&mut store, pointer as usize + script.len(), &[0])?;
    let status = run
        .call(&mut store, (pointer, script.len() as i32))
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    phase(timings, "run", started);
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(store.data())?;
    stdout.flush()?;
    std::process::exit(status);
}
