//! Optional QuickJS reference using checked, tsrs-emitted JavaScript.
use std::{fs, path::Path, process::Command};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::BenchmarkOptions;

#[derive(Debug, Deserialize, Serialize)]
pub struct QuickJsBenchmark {
    pub engine: String,
    pub executable: String,
    pub result_bits: String,
    pub warmup_runs: usize,
    pub calls_per_sample: usize,
    pub samples_ms: Vec<f64>,
}

impl QuickJsBenchmark {
    pub fn median_ms(&self) -> f64 {
        let mut samples = self.samples_ms.clone();
        samples.sort_by(f64::total_cmp);
        samples[samples.len() / 2]
    }
}

/// Writes the runner, module, and measurements beside baseline.js. Uses `qjs`
/// from PATH unless FERROSCRIPT_QJS specifies an executable. Unlike Deno, the
/// QuickJS CLI has no permission sandbox; this runner is for trusted benchmarks.
pub fn benchmark_quickjs(
    output: &Path,
    function: &str,
    options: BenchmarkOptions,
    expected: f64,
    expected_stdout: &str,
) -> Result<QuickJsBenchmark> {
    ensure!(options.samples > 0, "QuickJS benchmark requires samples");
    ensure!(
        options.calls_per_sample > 0,
        "QuickJS benchmark batch must be positive"
    );
    let executable = std::env::var_os("FERROSCRIPT_QJS").unwrap_or_else(|| "qjs".into());
    let help = Command::new(&executable)
        .arg("--help")
        .output()
        .context("starting QuickJS; put qjs on PATH or set FERROSCRIPT_QJS")?;
    let help_text = String::from_utf8(help.stdout)?;
    let engine = help_text.lines().next().unwrap_or_default();
    ensure!(
        // Upstream qjs returns status 1 even for --help.
        matches!(help.status.code(), Some(0 | 1)) && engine.starts_with("QuickJS"),
        "cannot identify QuickJS: {help_text}"
    );
    // The runner validates the identifier before importing this module. Its only
    // addition to the emitted source is the same export used by the Deno runner.
    let source = fs::read_to_string(output.join("baseline.js"))?;
    let module = output.join("quickjs-source.mjs");
    fs::write(
        &module,
        format!("{source}\nexport {{ {function} as __ferroscript_benchmark }};\n"),
    )?;
    let runner = output.join("quickjs-bench.mjs");
    fs::write(&runner, include_str!("../scripts/quickjs-bench.mjs"))?;
    let process = Command::new(&executable)
        .arg(runner)
        .arg(module.canonicalize()?)
        .arg(function)
        .arg(options.argument.to_string())
        .arg(format!("{:016x}", expected.to_bits()))
        .arg(options.warmup_runs.to_string())
        .arg(options.samples.to_string())
        .arg(options.calls_per_sample.to_string())
        .output()
        .context("running QuickJS benchmark")?;
    ensure!(
        process.status.success(),
        "QuickJS benchmark failed: {}",
        String::from_utf8_lossy(&process.stderr)
    );
    let stdout = String::from_utf8(process.stdout)?;
    ensure!(
        stdout == expected_stdout,
        "QuickJS startup output differs: expected {expected_stdout:?}, got {stdout:?}"
    );
    let mut result: QuickJsBenchmark = serde_json::from_slice(&process.stderr)
        .context("parsing QuickJS benchmark measurements")?;
    let observed = f64::from_bits(u64::from_str_radix(&result.result_bits, 16)?);
    ensure!(
        observed.to_bits() == expected.to_bits() || (observed.is_nan() && expected.is_nan()),
        "QuickJS benchmark result differs"
    );
    ensure!(
        result.warmup_runs == options.warmup_runs
            && result.calls_per_sample == options.calls_per_sample
            && result.samples_ms.len() == options.samples
            && result
                .samples_ms
                .iter()
                .all(|ms| ms.is_finite() && *ms >= 0.0),
        "invalid QuickJS benchmark measurements"
    );
    result.engine = engine.into();
    result.executable = executable.to_string_lossy().into_owned();
    fs::write(
        output.join("quickjs-benchmark.json"),
        serde_json::to_vec_pretty(&result)?,
    )?;
    Ok(result)
}
