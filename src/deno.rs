//! Optional Deno/V8 reference using the exact checked, tsrs-emitted JavaScript.
use std::{fs, path::Path, process::Command};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use crate::BenchmarkOptions;

#[derive(Debug, Deserialize)]
pub struct DenoBenchmark {
    pub deno: String,
    pub v8: String,
    pub bundled_typescript: String,
    pub result_bits: String,
    pub warmup_runs: usize,
    pub calls_per_sample: usize,
    pub samples_ms: Vec<f64>,
}

impl DenoBenchmark {
    pub fn median_ms(&self) -> f64 {
        let mut samples = self.samples_ms.clone();
        samples.sort_by(f64::total_cmp);
        samples[samples.len() / 2]
    }
}

/// Writes the runner and raw results beside the existing baseline.js artifact.
/// `deno` is resolved through PATH; no network or write permission is granted.
pub fn benchmark_deno(
    output: &Path,
    function: &str,
    options: BenchmarkOptions,
    expected: f64,
    expected_stdout: &str,
) -> Result<DenoBenchmark> {
    ensure!(options.samples > 0, "Deno benchmark requires samples");
    ensure!(
        options.calls_per_sample > 0,
        "Deno benchmark batch must be positive"
    );
    let source = output.join("baseline.js").canonicalize()?;
    let runner = output.join("deno-bench.mjs");
    fs::write(&runner, include_str!("../scripts/deno-bench.mjs"))?;
    let process = Command::new("deno")
        .arg("run")
        .arg("--quiet")
        .arg("--no-config")
        .arg("--no-check")
        .arg("--no-prompt")
        .arg(format!("--allow-read={}", source.display()))
        .arg(runner)
        .arg(source)
        .arg(function)
        .arg(options.argument.to_string())
        .arg(format!("{:016x}", expected.to_bits()))
        .arg(options.warmup_runs.to_string())
        .arg(options.samples.to_string())
        .arg(options.calls_per_sample.to_string())
        .output()
        .context("starting Deno; install deno and make it available on PATH")?;
    ensure!(
        process.status.success(),
        "Deno benchmark failed: {}",
        String::from_utf8_lossy(&process.stderr)
    );
    let stdout = String::from_utf8(process.stdout)?;
    ensure!(
        stdout == expected_stdout,
        "Deno startup output differs: expected {expected_stdout:?}, got {stdout:?}"
    );
    let result: DenoBenchmark =
        serde_json::from_slice(&process.stderr).context("parsing Deno benchmark measurements")?;
    let observed = f64::from_bits(u64::from_str_radix(&result.result_bits, 16)?);
    ensure!(
        observed.to_bits() == expected.to_bits() || (observed.is_nan() && expected.is_nan()),
        "Deno benchmark result differs"
    );
    ensure!(
        result.warmup_runs == options.warmup_runs
            && result.calls_per_sample == options.calls_per_sample
            && result.samples_ms.len() == options.samples
            && result
                .samples_ms
                .iter()
                .all(|ms| ms.is_finite() && *ms >= 0.0),
        "invalid Deno benchmark measurements"
    );
    fs::write(output.join("deno-benchmark.json"), &process.stderr)?;
    Ok(result)
}
