use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use ferroscript::{BenchmarkOptions, benchmark_deno, compile_for_benchmark};

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ferroscript-deno-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "requires Deno on PATH; run with --test deno -- --ignored"]
fn deno_runs_tsrs_output_and_rejects_result_or_stdout_mismatches() {
    let directory = Directory::new();
    let comparison = compile_for_benchmark(
        "function workload(n: number): number { return ({ value: n / 2 }).value; }\n\
         console.log('startup');",
        "workload",
    )
    .unwrap();
    fs::write(directory.0.join("baseline.js"), comparison.javascript).unwrap();
    let options = BenchmarkOptions {
        argument: 7.0,
        warmup_runs: 2,
        samples: 3,
        calls_per_sample: 5,
    };
    let result = benchmark_deno(&directory.0, "workload", options, 3.5, "startup\n").unwrap();
    assert_eq!(result.samples_ms.len(), 3);
    assert_eq!(result.calls_per_sample, 5);
    assert!(result.median_ms() >= 0.0);
    assert!(!result.deno.is_empty());
    assert!(directory.0.join("deno-benchmark.json").is_file());
    assert!(benchmark_deno(&directory.0, "workload", options, 4.0, "startup\n").is_err());
    assert!(benchmark_deno(&directory.0, "workload", options, 3.5, "wrong\n").is_err());
}

#[test]
#[ignore = "requires Deno on PATH; run with --test deno -- --ignored"]
fn deno_preserves_special_numbers_and_rejects_workload_output() {
    let directory = Directory::new();
    let options = BenchmarkOptions {
        argument: 1.0,
        warmup_runs: 0,
        samples: 1,
        calls_per_sample: 2,
    };
    for (body, expected) in [
        ("return -0;", -0.0),
        ("return NaN;", f64::NAN),
        ("return Infinity;", f64::INFINITY),
    ] {
        fs::write(
            directory.0.join("baseline.js"),
            format!("function workload(n) {{ {body} }}"),
        )
        .unwrap();
        benchmark_deno(&directory.0, "workload", options, expected, "").unwrap();
    }
    for body in ["console.log('unexpected'); return 1;", "return '1';"] {
        fs::write(
            directory.0.join("baseline.js"),
            format!("function workload(n) {{ {body} }}"),
        )
        .unwrap();
        assert!(benchmark_deno(&directory.0, "workload", options, 1.0, "").is_err());
    }
}
