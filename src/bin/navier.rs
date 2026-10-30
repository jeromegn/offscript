//! Fixed-work, stateful Navier–Stokes comparison with the upstream Zoo kernel.
use anyhow::{Context, Result, ensure};
use ferroscript::{
    BenchmarkOptions, StatefulEntrypoints, benchmark, capture_state, compile_stateful,
};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, process::Command};

fn measurements(result: ferroscript::Benchmark, bytes: usize) -> Value {
    json!({
        "median_ms": result.median().as_secs_f64() * 1000.0,
        "samples_ms": result.samples.iter().map(|s| s.as_secs_f64()*1000.0).collect::<Vec<_>>(),
        "compile_ms": result.compile_time.as_secs_f64()*1000.0,
        "startup_ms": result.startup_time.as_secs_f64()*1000.0,
        "setup_ms": result.setup_time.as_secs_f64()*1000.0,
        "wasm_bytes": bytes,
        "first_step": {"fuel":result.work.fuel, "gc_allocations":result.work.gc_allocations, "number_allocations":result.work.number_allocations, "result":result.work.result}
    })
}

fn main() -> Result<()> {
    // The guest runs on the thread that calls into it; the main thread's stack
    // is the process limit, so use one with the stack Wasmtime's limit assumes
    // (docs/stack-overflow.md).
    ferroscript::with_guest_stack(run)
}

fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let output = PathBuf::from(args.next().unwrap_or_else(|| "target/navier".into()));
    let original = PathBuf::from(
        args.next()
            .unwrap_or_else(|| "target/tools/javascript-zoo/bench/navier-stokes.js".into()),
    );
    let options = BenchmarkOptions {
        argument: 0.0,
        warmup_runs: args.next().map(|s| s.parse()).transpose()?.unwrap_or(200),
        samples: args.next().map(|s| s.parse()).transpose()?.unwrap_or(9),
        calls_per_sample: args.next().map(|s| s.parse()).transpose()?.unwrap_or(25),
    };
    let source_path = args.next().map(PathBuf::from);
    ensure!(
        args.next().is_none(),
        "usage: navier [output] [original.js] [warmups] [samples] [batch] [source.ts]"
    );
    ensure!(
        options.samples > 0 && options.calls_per_sample > 0,
        "samples/batch must be positive"
    );
    let original = original
        .canonicalize()
        .context("obtain the pinned javascript-zoo checkout first (see README)")?;
    let qjs = std::env::var_os("FERROSCRIPT_QJS").unwrap_or_else(|| "qjs".into());
    let help = Command::new(&qjs)
        .arg("--help")
        .output()
        .context("set FERROSCRIPT_QJS to the QuickJS executable")?;
    let help_text = String::from_utf8(help.stdout)?;
    let version = help_text.lines().next().unwrap_or_default();
    ensure!(
        matches!(help.status.code(), Some(0 | 1)) && version.starts_with("QuickJS"),
        "unexpected QuickJS version output"
    );
    println!(
        "Checking TypeScript {} and building native artifacts",
        ferroscript::typescript_version()
    );
    let source = if let Some(path) = &source_path {
        fs::read_to_string(path)?
    } else {
        include_str!("../../examples/navier-stokes.ts").into()
    };
    let program = compile_stateful(
        &source,
        StatefulEntrypoints {
            setup: "setup",
            step: "step",
            inspect: "inspect",
        },
    )?;
    fs::create_dir_all(&output)?;
    fs::write(output.join("input.ts"), &source)?;
    // Keep the precise reference input alongside the measurements.
    fs::copy(&original, output.join("original-input.js"))?;
    fs::write(output.join("baseline.js"), &program.javascript)?;
    fs::write(
        output.join("port.mjs"),
        format!(
            "{}\nexport {{ setup, step, inspect }};\n",
            program.javascript
        ),
    )?;
    fs::write(output.join("program.ir.txt"), &program.ir)?;
    fs::write(output.join("scalar.ir.txt"), &program.scalar_ir)?;
    fs::write(output.join("record-plan.txt"), &program.record_plan)?;
    fs::write(output.join("scalar-plan.txt"), &program.scalar_plan)?;
    for (name, artifact) in [("typed", &program.typed), ("scalar", &program.scalar)] {
        fs::write(output.join(format!("{name}.wat")), &artifact.wat)?;
        fs::write(output.join(format!("{name}.wasm")), &artifact.wasm)?;
    }
    println!("Validating both native variants at frames 1, 15, 30");
    let typed = capture_state(&program.typed, &[1, 15, 30], 101404)?;
    let scalar = capture_state(&program.scalar, &[1, 15, 30], 101404)?;
    ensure!(typed == scalar, "native lowering variants disagree");
    fs::write(output.join("snapshots.json"), serde_json::to_vec(&scalar)?)?;
    fs::write(
        output.join("navier-bench.mjs"),
        include_str!("../../scripts/navier-bench.mjs"),
    )?;
    println!("Validating original JS and TS7-emitted port, then timing QuickJS");
    let reference = Command::new(&qjs)
        .arg(output.join("navier-bench.mjs"))
        .arg(output.join("port.mjs").canonicalize()?)
        .arg(&original)
        .arg(output.join("snapshots.json").canonicalize()?)
        .arg(options.warmup_runs.to_string())
        .arg(options.samples.to_string())
        .arg(options.calls_per_sample.to_string())
        .output()?;
    ensure!(
        reference.status.success(),
        "QuickJS comparison failed: {}",
        String::from_utf8_lossy(&reference.stderr)
    );
    ensure!(reference.stdout.is_empty(), "unexpected reference stdout");
    let reference: Value = serde_json::from_slice(&reference.stderr)?;
    println!("Timing native Wasmtime variants (fuel and allocation counting are separate)");
    let typed = measurements(
        benchmark(&program.typed, options)?,
        program.typed.wasm.len(),
    );
    let scalar = measurements(
        benchmark(&program.scalar, options)?,
        program.scalar.wasm.len(),
    );
    let report = json!({
        "workload": "Navier–Stokes derived from Zoo/Octane; not an official Zoo score",
        "typescript":ferroscript::typescript_version(), "quickjs":version, "quickjs_executable":qjs.to_string_lossy(),
        "original_path":original, "grid":[128,128], "solver_iterations":20,
        "source_path":source_path,
        "warmup_runs":options.warmup_runs, "samples":options.samples, "calls_per_sample":options.calls_per_sample,
        "setup_and_compilation_excluded":true, "continuous_state":true,
        "validation":reference["validation"], "quickjs_original":reference["original_js"], "quickjs_port":reference["typed_js"],
        "native_typed":typed, "native_scalar":scalar,
    });
    fs::write(
        output.join("benchmark.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    let mut summary = format!(
        "TypeScript {}; {version}\nValidation: {}\n",
        ferroscript::typescript_version(),
        report["validation"]
    );
    for name in [
        "quickjs_original",
        "quickjs_port",
        "native_typed",
        "native_scalar",
    ] {
        summary.push_str(&format!(
            "{name}: {:.6} ms/frame (median)\n",
            report[name]["median_ms"]
                .as_f64()
                .context("missing median")?
        ));
    }
    fs::write(output.join("benchmark.txt"), &summary)?;
    print!("{summary}");
    Ok(())
}
