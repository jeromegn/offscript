//! Run a saved script unit at Bowser's quick-tier settings. With
//! `perf stat -D -1`, count only execution: the probe enables/disables the
//! counters through PROBE_PERF_CTL / PROBE_PERF_ACK FIFOs around guest entries. Compilation and
//! instantiation happen before the counter window. PROBE_RUNS defaults to 1.
use anyhow::{Context, Result, ensure};
use ferroscript::{embedding, units};
use wasmtime::{Caller, Engine, Linker, Module, Store};

#[derive(Default)]
struct Host { state: embedding::State, output: Vec<u8> }
impl embedding::Host for Host {
    fn ferroscript(&self) -> &embedding::State { &self.state }
    fn ferroscript_mut(&mut self) -> &mut embedding::State { &mut self.state }
    fn runtime_charge(&mut self, _: usize) -> wasmtime::Result<()> { Ok(()) }
    fn dynamic_disk_cache(&self) -> bool { false }
}
fn error(e: wasmtime::Error) -> anyhow::Error { anyhow::anyhow!("{e:#}") }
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

struct Counters(Option<(std::fs::File, std::io::BufReader<std::fs::File>)>);
impl Counters {
    fn open() -> Result<Self> {
        let Some(ctl) = std::env::var_os("PROBE_PERF_CTL") else { return Ok(Self(None)); };
        let ack = std::env::var_os("PROBE_PERF_ACK").context("PROBE_PERF_ACK")?;
        Ok(Self(Some((std::fs::OpenOptions::new().write(true).open(ctl)?,
            std::io::BufReader::new(std::fs::File::open(ack)?)))))
    }
    fn set(&mut self, enabled: bool) -> Result<()> {
        use std::io::{BufRead, Write};
        if let Some((ctl, ack)) = &mut self.0 {
            ctl.write_all(if enabled { b"enable\n" } else { b"disable\n" })?;
            let mut message = String::new();
            ack.read_line(&mut message)?;
            ensure!(message.trim_matches(|c: char| c == '\0' || c.is_whitespace()) == "ack", "perf acknowledgement: {message:?}");
        }
        Ok(())
    }
}
fn main() -> Result<()> { ferroscript::with_guest_stack(run) }
fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let unit = args.next().context("usage: call_run_probe unit.wasm runtime.wasm [unit.cwasm]")?;
    let runtime = args.next().context("runtime.wasm")?;
    let native = args.next();
    let runs: usize = std::env::var("PROBE_RUNS").ok().and_then(|v|v.parse().ok()).unwrap_or(1);
    ensure!(runs <= 16, "at most 16 fresh stores");
    let mut config = ferroscript::runtime_config();
    config.consume_fuel(false).epoch_interruption(true)
        .compiler_inlining(wasmtime::Inlining::No)
        .gc_heap_initial_size(1024 * 1024).async_stack_size(8 * 1024 * 1024)
        .max_wasm_stack(4 * 1024 * 1024)
        .ferroscript_non_collecting_max_live(std::env::var("PROBE_NON_COLLECTING_MAX_LIVE").ok().and_then(|v| v.parse().ok()).unwrap_or(8))
        .ferroscript_non_collecting_calls(std::env::var("PROBE_NON_COLLECTING").as_deref() != Ok("0"))
        .ferroscript_quick_compiler(Some((wasmtime::OptLevel::None, wasmtime::RegallocAlgorithm::Backtracking)));
    let engine = Engine::new(&config).map_err(error)?;
    let wasm = std::fs::read(unit)?;
    let module = if let Some(native) = native {
        // The optional artifact must be emitted by this build and configuration
        // from the supplied Wasm. It is a local measurement artifact, not input
        // accepted from an untrusted source.
        unsafe { Module::deserialize_file(&engine, native) }.map_err(error)?
    } else { units::quick_module(&engine, &wasm)? };
    let runtime_wasm = std::fs::read(runtime)?;
    let id = runtime_wasm.iter().fold(0xcbf29ce484222325u64, |hash, b| (hash ^ u64::from(*b)).wrapping_mul(0x100000001b3));
    ensure!(units::runtime_id(&module).as_deref() == Some(&format!("{id:016x}")), "runtime identity mismatch");
    let runtime = Module::new(&engine, &runtime_wasm).map_err(error)?;
    let linker = linker(&engine)?;
    // Warm first-use engine modules and dynamic compiler metadata outside the
    // execution window. Every measured visit still gets its own fresh store.
    let mut prepared = Vec::with_capacity(runs);
    for visit in 0..=runs {
        let mut store = Store::new(&engine, Host::default());
        ferroscript::configure_gc_heap_policy(&mut store, ferroscript::GcHeapPolicy {
            large_ratio_percent: 200, max_capacity_bytes: Some(512 << 20), ..Default::default()
        }).map_err(error)?;
        store.set_epoch_deadline(1);
        let (instance, unit) = units::instantiate(&mut store, &linker, &runtime, &module).map_err(error)?;
        embedding::enable_dynamic(&mut store, instance, units::Variant::Script, Default::default())?;
        let run = unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").map_err(error)?;
        if visit == 0 {
            ensure!(run.call(&mut store, ()).map_err(error)? == 0, "warm guest failure");
        } else { prepared.push((store, run)); }
    }
    let mut counters = Counters::open()?;
    let start = std::time::Instant::now();
    counters.set(true)?;
    let result = (|| -> Result<()> {
        for (store, run) in &mut prepared { ensure!(run.call(store, ()).map_err(error)? == 0, "guest failure"); }
        Ok(())
    })();
    counters.set(false)?;
    result?;
    println!("runs={runs} wall_s={:.6}", start.elapsed().as_secs_f64());
    for (store, _) in &prepared { print!("{}", String::from_utf8_lossy(&store.data().output)); }
    Ok(())
}
