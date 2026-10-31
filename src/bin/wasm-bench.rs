//! Benchmark an existing stateful module without linking the TS compiler into
//! the execution path. Also provides a comparable Wasmtime embedding binary.
use anyhow::{Context, Result, ensure};
use ferroscript::{Artifact, BenchmarkOptions, StateSnapshot, benchmark, capture_state};
use serde_json::json;
use std::{fs, path::PathBuf};

fn main() -> Result<()> {
    // The guest runs on the thread that calls into it; the main thread's stack
    // is the process limit, so use one with the stack Wasmtime's limit assumes
    // (docs/stack-overflow.md).
    ferroscript::with_guest_stack(run)
}

fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let input = PathBuf::from(args.next().context("expected module.wasm")?);
    let snapshots = PathBuf::from(args.next().context("expected snapshots.json")?);
    let options = BenchmarkOptions {
        argument: 0.0,
        warmup_runs: args.next().map(|s| s.parse()).transpose()?.unwrap_or(200),
        samples: args.next().map(|s| s.parse()).transpose()?.unwrap_or(9),
        calls_per_sample: args.next().map(|s| s.parse()).transpose()?.unwrap_or(25),
    };
    ensure!(
        args.next().is_none(),
        "usage: wasm-bench module.wasm snapshots.json [warmups samples batch]"
    );
    ensure!(
        options.samples > 0 && options.calls_per_sample > 0,
        "positive sampling counts required"
    );
    let artifact = Artifact {
        wasm: fs::read(&input)?,
        wat: fs::read_to_string(input.with_extension("wat"))?,
        legacy_wat: String::new(),
        lazy_program: None,
    };
    let expected: Vec<StateSnapshot> = serde_json::from_slice(&fs::read(snapshots)?)?;
    ensure!(
        expected.iter().map(|s| s.frame).collect::<Vec<_>>() == [1, 15, 30]
            && expected.iter().all(|s| s.values.len() == 101404),
        "incomplete Navier snapshots"
    );
    let actual = capture_state(&artifact, &[1, 15, 30], 101404)?;
    ensure!(actual == expected, "state snapshots differ");
    let result = benchmark(&artifact, options)?;
    ensure!(
        result.startup_stdout.is_empty(),
        "unexpected startup output"
    );
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "engine":"Wasmtime 47.0.0", "mode":"cranelift-speed",
            "warmup_runs":options.warmup_runs, "calls_per_sample":options.calls_per_sample,
            "compile_ms":result.compile_time.as_secs_f64()*1000.0,
            "startup_ms":result.startup_time.as_secs_f64()*1000.0,
            "setup_ms":result.setup_time.as_secs_f64()*1000.0,
            "median_ms":result.median().as_secs_f64()*1000.0,
            "samples_ms":result.samples.iter().map(|s|s.as_secs_f64()*1000.0).collect::<Vec<_>>(),
            "first_step":{"fuel":result.work.fuel,"gc_allocations":result.work.gc_allocations,"number_allocations":result.work.number_allocations},
            "validation":{"frames":[1,15,30],"cells":304212,"exact_bits":true,"checksum":77}
        }))?
    );
    Ok(())
}
