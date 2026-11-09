//! Timing uses the original binary with fuel and allocation counters disabled.
//! Fuel and allocations are measured in separate initialized instances.
use std::time::{Duration, Instant};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Result, ensure};
use wasmtime::{Instance, Module, Store};

use crate::{Artifact, host};

/// Profile a saved module using 1ms epoch-triggered guest stack samples. This
/// samples Wasm entry/loop safe points, not native GC frames, and is separate
/// from the uninstrumented comparison harness.
/// Wasmtime may omit inlined frames from the captured stack.
pub fn profile_workload(wasm: &[u8], argument: f64, repeats: usize) -> Result<()> {
    ensure!(repeats > 0, "profile requires at least one repeat");
    profile_inner(wasm, argument, repeats).map_err(|error| anyhow::anyhow!("{error:#}"))
}

fn profile_inner(wasm: &[u8], argument: f64, repeats: usize) -> wasmtime::Result<()> {
    let mut config = host::runtime_config();
    config
        .epoch_interruption(true)
        .profiler(wasmtime::ProfilingStrategy::PerfMap);
    let engine = wasmtime::Engine::new(&config)?;
    let module = Module::new(&engine, wasm)?;
    let (mut store, instance) = host::initialize(&engine, &module, false)?;
    store.data_mut().stdout.clear();
    let function = instance.get_typed_func::<f64, f64>(&mut store, "ferroscript.benchmark")?;
    let expected = function.call(&mut store, argument)?;
    let counts = Arc::new(Mutex::new(BTreeMap::<String, u64>::new()));
    let callback_counts = counts.clone();
    store.epoch_deadline_callback(move |context| {
        let trace = wasmtime::WasmBacktrace::force_capture(&context);
        let name = trace
            .frames()
            .first()
            .and_then(|frame| frame.func_name())
            .unwrap_or("<unknown>");
        *callback_counts
            .lock()
            .unwrap()
            .entry(name.into())
            .or_default() += 1;
        Ok(wasmtime::UpdateDeadline::Continue(1))
    });
    let ticker = EpochTicker::new(engine);
    eprintln!("Profile workload ready: {repeats} calls, result {expected}");
    let start = Instant::now();
    for _ in 0..repeats {
        let result = function.call(&mut store, argument)?;
        wasmtime::ensure!(same_number(result, expected), "profiled result changed");
    }
    wasmtime::ensure!(
        store.data().stdout.is_empty(),
        "profiled function must not print"
    );
    eprintln!(
        "Profile workload completed in {:.3}s",
        start.elapsed().as_secs_f64()
    );
    drop(ticker);
    let counts = counts.lock().unwrap();
    let total: u64 = counts.values().sum();
    let mut rows: Vec<_> = counts.iter().collect();
    rows.sort_by_key(|(_, count)| std::cmp::Reverse(**count));
    eprintln!(
        "{total} guest samples; function-entry/loop safe-point bias; native GC is not sampled"
    );
    for (name, count) in rows.iter().take(25) {
        eprintln!(
            "{:>6.2}% {:>6} {name}",
            **count as f64 * 100.0 / total.max(1) as f64,
            count
        );
    }
    Ok(())
}

struct EpochTicker {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl EpochTicker {
    fn new(engine: wasmtime::Engine) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let thread = std::thread::spawn(move || {
            while !thread_stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(1));
                engine.increment_epoch();
            }
        });
        Self {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for EpochTicker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.thread.take().unwrap().join();
    }
}

#[derive(Clone, Copy)]
pub struct BenchmarkOptions {
    pub argument: f64,
    pub warmup_runs: usize,
    pub samples: usize,
    /// Batch short calls to reduce timer overhead; samples report time per call.
    pub calls_per_sample: usize,
}

impl Default for BenchmarkOptions {
    fn default() -> Self {
        Self {
            argument: 10_000.0,
            warmup_runs: 2,
            samples: 9,
            calls_per_sample: 1,
        }
    }
}

#[derive(Debug)]
pub struct WorkMetrics {
    pub result: f64,
    pub fuel: u64,
    /// Executed GC allocation instructions, not bytes or peak live objects.
    pub gc_allocations: u64,
    pub number_allocations: u64,
}

#[derive(Debug)]
pub struct Benchmark {
    pub compile_time: Duration,
    /// Instantiation plus the original program's complete top-level execution.
    pub startup_time: Duration,
    /// Stateful setup is included in startup_time, excluded from samples.
    pub setup_time: Duration,
    pub startup_stdout: String,
    pub samples: Vec<Duration>,
    pub work: WorkMetrics,
}

impl Benchmark {
    pub fn median(&self) -> Duration {
        let mut samples = self.samples.clone();
        samples.sort();
        samples[samples.len() / 2]
    }
}

pub fn benchmark(artifact: &Artifact, options: BenchmarkOptions) -> Result<Benchmark> {
    ensure!(
        options.samples > 0,
        "benchmark requires at least one sample"
    );
    ensure!(
        options.calls_per_sample > 0,
        "benchmark batch must be positive"
    );
    // Validate that the selected workload terminates within the fuel budget
    // before running it with fuel disabled. Do not include counting overhead
    // in the reported fuel or execution time.
    let work = measure_work(artifact, options.argument)?;
    benchmark_timing(artifact, options, work).map_err(|error| anyhow::anyhow!("{error:#}"))
}

fn benchmark_timing(
    artifact: &Artifact,
    options: BenchmarkOptions,
    work: WorkMetrics,
) -> wasmtime::Result<Benchmark> {
    let engine = host::engine(false)?;
    let start = Instant::now();
    let module = Module::new(&engine, &artifact.wasm)?;
    let compile_time = start.elapsed();
    let start = Instant::now();
    let (mut store, instance) = host::initialize(&engine, &module, false)?;
    let startup_time = start.elapsed();
    let startup_stdout = String::from_utf8(std::mem::take(&mut store.data_mut().stdout))?;
    let function = instance.get_typed_func::<f64, f64>(&mut store, "ferroscript.benchmark")?;
    for _ in 0..options.warmup_runs {
        let result = function.call(&mut store, options.argument)?;
        wasmtime::ensure!(
            same_number(result, work.result),
            "benchmark result changed during warmup"
        );
    }
    let mut samples = Vec::new();
    let mut results = vec![0.0; options.calls_per_sample];
    for _ in 0..options.samples {
        // No forced GC between samples: collections during normal repeated
        // execution belong in the workload's elapsed time.
        let start = Instant::now();
        for result in &mut results {
            *result = function.call(&mut store, options.argument)?;
        }
        samples.push(start.elapsed().div_f64(options.calls_per_sample as f64));
        for &result in &results {
            wasmtime::ensure!(
                same_number(result, work.result),
                "benchmark result changed between runs"
            );
        }
    }
    wasmtime::ensure!(
        store.data().stdout.is_empty(),
        "benchmark function must not print"
    );
    Ok(Benchmark {
        compile_time,
        startup_time,
        setup_time: store.data().setup_time,
        startup_stdout,
        samples,
        work,
    })
}

fn measure_work(artifact: &Artifact, argument: f64) -> Result<WorkMetrics> {
    measure_work_inner(artifact, argument).map_err(|error| anyhow::anyhow!("{error:#}"))
}

fn measure_work_inner(artifact: &Artifact, argument: f64) -> wasmtime::Result<WorkMetrics> {
    let engine = host::engine(true)?;
    let module = Module::new(&engine, &artifact.wasm)?;
    let (mut store, instance) = host::initialize(&engine, &module, true)?;
    store.data_mut().stdout.clear();
    store.set_fuel(host::FUEL_LIMIT)?;
    let function = instance.get_typed_func::<f64, f64>(&mut store, "ferroscript.benchmark")?;
    let result = function.call(&mut store, argument)?;
    let fuel = host::FUEL_LIMIT - store.get_fuel()?;
    wasmtime::ensure!(
        store.data().stdout.is_empty(),
        "benchmark function must not print"
    );

    let counted = instrument_allocations(&artifact.wat);
    let counted = crate::regex_engine::link(wat::parse_str(counted)?)
        .map_err(|error| wasmtime::Error::msg(format!("{error:#}")))?;
    let module = Module::new(&engine, counted)?;
    let (mut store, instance) = host::initialize(&engine, &module, true)?;
    let allocations_before = counter(&instance, &mut store, "ferroscript.allocations")?;
    let numbers_before = counter(&instance, &mut store, "ferroscript.number_allocations")?;
    store.set_fuel(host::FUEL_LIMIT)?;
    let function = instance.get_typed_func::<f64, f64>(&mut store, "ferroscript.benchmark")?;
    let counted_result = function.call(&mut store, argument)?;
    wasmtime::ensure!(
        same_number(counted_result, result),
        "allocation instrumentation changed the result"
    );
    let gc_allocations =
        counter(&instance, &mut store, "ferroscript.allocations")? - allocations_before;
    let number_allocations =
        counter(&instance, &mut store, "ferroscript.number_allocations")? - numbers_before;
    Ok(WorkMetrics {
        result,
        fuel,
        gc_allocations,
        number_allocations,
    })
}

fn counter(
    instance: &Instance,
    store: &mut Store<host::Host>,
    name: &str,
) -> wasmtime::Result<u64> {
    let global = instance
        .get_global(&mut *store, name)
        .ok_or_else(|| wasmtime::format_err!("missing counter {name}"))?;
    let value = global
        .get(store)
        .i64()
        .ok_or_else(|| wasmtime::format_err!("counter {name} is not i64"))?;
    u64::try_from(value).map_err(Into::into)
}

fn same_number(left: f64, right: f64) -> bool {
    left.to_bits() == right.to_bits() || (left.is_nan() && right.is_nan())
}

/// The pinned emitter uses flat instructions, so count every executed GC
/// allocation site, including Number allocations outside $new_number. Stack
/// operands remain underneath the counter increment. Only the counting copy
/// gains these instructions; timed and fuel-measured binaries stay unchanged.
pub(crate) fn instrument_allocations(wat: &str) -> String {
    let mut output = String::new();
    let mut function_indent = None;
    for line in wat.lines() {
        let indent = line.len() - line.trim_start().len();
        if line.trim_start().starts_with("(func ") {
            function_indent = Some(indent);
        } else if line.trim() == ")" && function_indent == Some(indent) {
            function_indent = None;
        }
        let mut words = line.split_whitespace();
        let op = words.next().unwrap_or("");
        if function_indent.is_some()
            && matches!(
                op,
                "struct.new"
                    | "struct.new_default"
                    | "array.new"
                    | "array.new_default"
                    | "array.new_fixed"
                    | "array.new_data"
                    | "array.new_elem"
            )
        {
            output.push_str("global.get $fs_allocation_count\ni64.const 1\ni64.add\nglobal.set $fs_allocation_count\n");
            if op.starts_with("struct.") && words.next() == Some("$Number") {
                output.push_str("global.get $fs_number_count\ni64.const 1\ni64.add\nglobal.set $fs_number_count\n");
            }
        }
        output.push_str(line);
        output.push('\n');
    }
    // Definitions must follow imports; append before the module's final ')'.
    let close = output
        .rfind(')')
        .expect("validated module has a closing parenthesis");
    output.insert_str(close, "(global $fs_allocation_count (export \"ferroscript.allocations\") (mut i64) (i64.const 0))\n\
        (global $fs_number_count (export \"ferroscript.number_allocations\") (mut i64) (i64.const 0))\n");
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_string_append_reuses_padding_without_more_live_storage() {
        for optimize_strings in [false, true] {
            let artifact = crate::compile_javascript_with_options("", crate::JavascriptOptions {
                optimize_strings, ..Default::default()
            }).unwrap();
            let mut wat = artifact.wat;
            wat.insert_str(wat.rfind(')').unwrap(), r#"
                (global $test_text (mut (ref null $String)) (ref.null $String))
                (func (export "append") (param $code i32) (param $length i32)
                    (local $unit (ref null $String)) (local $i i32)
                    local.get $code call $fs_char_string local.tee $unit global.set $test_text
                    i32.const 1 local.set $i
                    loop $again
                        global.get $test_text local.get $unit call $fs_string_concat global.set $test_text
                        local.get $i i32.const 1 i32.add local.tee $i local.get $length i32.lt_u br_if $again
                    end)
                (func (export "exact") (param $wide i32) (param $length i32)
                    local.get $length local.get $wide call $fs_string_alloc
                    local.get $length i32.const 0 call $fs_string_wrap global.set $test_text)
            "#);
            let wat = wasmprinter::print_bytes(wat::parse_str(wat).unwrap()).unwrap();
            let engine = host::engine(false).unwrap();
            let module = Module::new(&engine, instrument_allocations(&wat)).unwrap();
            let (mut store, instance) = host::initialize(&engine, &module, false).unwrap();
            let append = instance.get_typed_func::<(i32, i32), ()>(&mut store, "append").unwrap();
            let exact = instance.get_typed_func::<(i32, i32), ()>(&mut store, "exact").unwrap();
            let counter = instance.get_global(&mut store, "ferroscript.allocations").unwrap();
            let before = counter.get(&mut store).i64().unwrap();
            append.call(&mut store, (65, 64)).unwrap();
            let allocations = counter.get(&mut store).i64().unwrap() - before;
            assert!(allocations < 80, "64-unit builder: {allocations} allocations");
            println!("64-unit append strings={optimize_strings}: {allocations} allocations");
            // The bounded character pool materializes Latin-1 on first use.
            // Compare append backing after that permanent cache entry exists.
            append.call(&mut store, (233, 2)).unwrap();
            for length in [2, 3, 4, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64] {
                for code in [65, 233, 256, 0xd800] {
                    exact.call(&mut store, ((code >= 256) as i32, length)).unwrap();
                    store.gc(None).unwrap();
                    let exact_bytes = store.gc_heap_allocated_bytes();
                    append.call(&mut store, (code, length)).unwrap();
                    store.gc(None).unwrap();
                    assert!(store.gc_heap_allocated_bytes() <= exact_bytes,
                        "strings={optimize_strings}, length={length}, code={code}");
                }
            }
        }
    }

    #[test]
    fn freezing_dense_arrays_has_constant_gc_allocation_count() {
        let artifact = crate::compile_javascript("").unwrap();
        let mut wat = artifact.wat;
        wat.insert_str(
            wat.rfind(')').unwrap(),
            r#"
    (global $test_freeze_array (mut (ref null $Array)) (ref.null $Array))
    (func (export "test_prepare_freeze") (param $size i32)
      local.get $size call $create_array global.set $test_freeze_array
      global.get $test_freeze_array ref.as_non_null struct.get $Array $array
      i32.const 0 i32.const 1 ref.i31 local.get $size array.fill $AnyrefArray)
    (func (export "test_freeze")
      global.get $global_scope ref.as_non_null ref.null any
      global.get $test_freeze_array ref.as_non_null call $create_arguments_1
      ref.null any call $Object_freeze drop)
    (func (export "test_seal")
      global.get $global_scope ref.as_non_null ref.null any
      global.get $test_freeze_array ref.as_non_null call $create_arguments_1
      ref.null any call $Object_seal drop)
    (global $test_view_buffer (mut (ref null $Object)) (ref.null $Object))
    (func (export "test_prepare_view_buffer")
      call $create_object global.set $test_view_buffer)
    (func (export "test_view_records") (param $size i32) (param $kind i32) (local $i i32)
      block $done loop $again
        local.get $i local.get $size i32.ge_u br_if $done
        local.get $kind
        if (result anyref)
          global.get $test_view_buffer ref.as_non_null
          i32.const 0 i32.const 0 i32.const 8 ref.null $ArrayBufferRecord struct.new $DataViewRecord
        else
          global.get $test_view_buffer ref.as_non_null
          i32.const 0 i32.const 0 i32.const 0 ref.null $ArrayBufferRecord struct.new $Uint8ArrayRecord
        end
        drop local.get $i i32.const 1 i32.add local.set $i br $again
      end end)
    "#,
        );
        let engine = host::engine(false).unwrap();
        let module = Module::new(&engine, instrument_allocations(&wat)).unwrap();
        let (mut store, instance) = host::initialize(&engine, &module, false).unwrap();
        let prepare = instance
            .get_typed_func::<i32, ()>(&mut store, "test_prepare_freeze")
            .unwrap();
        let freeze = instance
            .get_typed_func::<(), ()>(&mut store, "test_freeze")
            .unwrap();
        let mut counts = Vec::new();
        for size in [1, 100_000] {
            prepare.call(&mut store, size).unwrap();
            store.gc(None).unwrap();
            let count_before = counter(&instance, &mut store, "ferroscript.allocations").unwrap();
            let bytes_before = store.gc_heap_allocated_bytes();
            freeze.call(&mut store, ()).unwrap();
            let count =
                counter(&instance, &mut store, "ferroscript.allocations").unwrap() - count_before;
            let bytes = store.gc_heap_allocated_bytes() - bytes_before;
            eprintln!(
                "dense freeze size={size} gc_allocation_operations={count} gc_heap_allocated_bytes={bytes}"
            );
            counts.push(count);
        }
        assert_eq!(
            counts[0], counts[1],
            "freezing must not allocate per dense element"
        );
        let seal = instance.get_typed_func::<(), ()>(&mut store, "test_seal").unwrap();
        for transition in [false, true] {
            let mut seal_counts = Vec::new();
            for size in [1, 100_000] {
                prepare.call(&mut store, size).unwrap();
                if transition { seal.call(&mut store, ()).unwrap(); }
                store.gc(None).unwrap();
                let count_before = counter(&instance, &mut store, "ferroscript.allocations").unwrap();
                let bytes_before = store.gc_heap_allocated_bytes();
                if transition { freeze.call(&mut store, ()).unwrap(); }
                else { seal.call(&mut store, ()).unwrap(); }
                let count = counter(&instance, &mut store, "ferroscript.allocations").unwrap() - count_before;
                let bytes = store.gc_heap_allocated_bytes() - bytes_before;
                eprintln!("dense transition={transition} size={size} gc_allocation_operations={count} gc_heap_allocated_bytes={bytes}");
                seal_counts.push(count);
            }
            assert_eq!(seal_counts[0], seal_counts[1], "integrity transitions must not allocate per dense element");
        }
        instance
            .get_typed_func::<(), ()>(&mut store, "test_prepare_view_buffer")
            .unwrap()
            .call(&mut store, ())
            .unwrap();
        let views = instance
            .get_typed_func::<(i32, i32), ()>(&mut store, "test_view_records")
            .unwrap();
        let mut view_sizes = Vec::new();
        for kind in [0, 1] {
            store.gc(None).unwrap();
            let bytes_before = store.gc_heap_allocated_bytes();
            views.call(&mut store, (1_000, kind)).unwrap();
            let bytes = store.gc_heap_allocated_bytes() - bytes_before;
            eprintln!("view kind={kind} records=1000 gc_heap_allocated_bytes={bytes}");
            view_sizes.push(bytes);
        }
        assert_eq!(
            view_sizes[0], view_sizes[1],
            "view branding must not change record size"
        );
    }

    #[test]
    fn counts_executed_allocations_including_direct_number_construction() {
        let wat = r#"(module
  (type $Number (struct (field $value f64)))
  (type $Items (array (mut anyref)))
  (global $initial (ref $Number)
    f64.const 0
    struct.new $Number
  )
  (func (export "run") (param $take i32)
    local.get $take
    if
      f64.const 7
      struct.new $Number
      drop
      ref.null any
      i32.const 2
      array.new $Items
      drop
    end
  )
)"#;
        let engine = host::engine(false).unwrap();
        let module = Module::new(&engine, instrument_allocations(wat)).unwrap();
        let mut store = Store::new(&engine, host::Host::default());
        let instance = Instance::new(&mut store, &module, &[]).unwrap();
        let run = instance
            .get_typed_func::<i32, ()>(&mut store, "run")
            .unwrap();
        run.call(&mut store, 0).unwrap();
        assert_eq!(
            counter(&instance, &mut store, "ferroscript.allocations").unwrap(),
            0
        );
        run.call(&mut store, 1).unwrap();
        assert_eq!(
            counter(&instance, &mut store, "ferroscript.allocations").unwrap(),
            2
        );
        assert_eq!(
            counter(&instance, &mut store, "ferroscript.number_allocations").unwrap(),
            1
        );
    }
}

#[cfg(test)]
mod string_memory_probe {
    /// Live GC heap after running `FERROSCRIPT_PROBE_JS` (shipping options)
    /// and collecting, minus the same for an empty program: the program's
    /// retained data, independent of compile-time and Wasmtime memory.
    #[test]
    #[ignore = "manual live-memory profile; set FERROSCRIPT_PROBE_JS"]
    fn measure() {
        let path = std::env::var("FERROSCRIPT_PROBE_JS").expect("FERROSCRIPT_PROBE_JS");
        let source = std::fs::read_to_string(&path).unwrap();
        let live = |source: &str| {
            let artifact = crate::compile_javascript(source).unwrap();
            let engine = crate::host::engine(false).unwrap();
            let module = wasmtime::Module::new(&engine, &artifact.wasm).unwrap();
            let (mut store, _instance) = crate::host::initialize(&engine, &module, false).unwrap();
            store.gc(None).unwrap();
            store.gc_heap_allocated_bytes()
        };
        let base = live("");
        let bytes = live(&source);
        println!("string-memory-probe {path}: live={} bytes over an empty program", bytes - base);
    }
}
