use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use offscript::{BenchmarkOptions, benchmark_quickjs, compile_for_benchmark};

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "offscript-quickjs-{}-{}",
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
#[ignore = "requires qjs on PATH or OFFSCRIPT_QJS; run with --test quickjs -- --ignored"]
fn quickjs_runs_tsrs_output_and_rejects_result_or_stdout_mismatches() {
    let directory = Directory::new();
    let comparison =
        compile_for_benchmark(include_str!("../../bench/native-typescript/retained.ts"), "workload").unwrap();
    fs::write(directory.0.join("baseline.js"), comparison.javascript).unwrap();
    let options = BenchmarkOptions {
        argument: 33.0,
        warmup_runs: 2,
        samples: 3,
        calls_per_sample: 5,
    };
    let result =
        benchmark_quickjs(&directory.0, "workload", options, 3234.0, "retained: 290\n").unwrap();
    assert_eq!(result.samples_ms.len(), 3);
    assert_eq!(result.calls_per_sample, 5);
    assert!(result.median_ms() >= 0.0);
    assert!(result.engine.starts_with("QuickJS"));
    assert!(directory.0.join("quickjs-benchmark.json").is_file());
    assert!(
        benchmark_quickjs(&directory.0, "workload", options, 3235.0, "retained: 290\n").is_err()
    );
    assert!(benchmark_quickjs(&directory.0, "workload", options, 3234.0, "wrong\n").is_err());
}

#[test]
#[ignore = "requires qjs on PATH or OFFSCRIPT_QJS; run with --test quickjs -- --ignored"]
fn quickjs_preserves_special_numbers_and_rejects_invalid_workloads() {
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
        benchmark_quickjs(&directory.0, "workload", options, expected, "").unwrap();
    }
    for body in ["console.log('unexpected'); return 1;", "return '1';"] {
        fs::write(
            directory.0.join("baseline.js"),
            format!("function workload(n) {{ {body} }}"),
        )
        .unwrap();
        assert!(benchmark_quickjs(&directory.0, "workload", options, 1.0, "").is_err());
    }
    assert!(benchmark_quickjs(&directory.0, "workload; bad", options, 1.0, "").is_err());
    for invalid in [
        BenchmarkOptions {
            samples: 0,
            ..options
        },
        BenchmarkOptions {
            calls_per_sample: 0,
            ..options
        },
    ] {
        assert!(benchmark_quickjs(&directory.0, "workload", invalid, 1.0, "").is_err());
    }
}
