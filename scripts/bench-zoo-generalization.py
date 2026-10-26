#!/usr/bin/env python3
"""Measure generic JS optimizations on unchanged pinned Zoo scripts, serially."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import time

ROOT = Path(__file__).resolve().parent.parent
REVISION = "a17d4e0aabe52719fab1074f4b566d16d08a563c"
BENCHMARKS = {
    "raytrace": ("RayTrace", "5a6110dddc78de04c9782ceb5047d3a23178fab23e7e50d38c4b8767128ace7d"),
    "richards": ("Richards", "98872e3ef6a399a7e783e90b6e8ba9ec39ee8be2af330142d2c83396881cbc80"),
    "navier-stokes": ("NavierStokes", "f6788c96f00aa61f9dbdca113e1e57b08572a643b281d3a7b940f8f974179d47"),
    "deltablue": ("DeltaBlue", "c56b4042b3ce16073483333ae3e0432bd4ef94089f357dd71e8cc8a50c76ca73"),
    "splay": ("Splay", "339edcfb34d7eecbe2d8c84d9263df7dd003955e33e726bbe3ac18f5fe0ceb74"),
    "crypto": ("Crypto", "f54860a994aa6a8664b97938d5f592b048e7fbcf37f7811f734c0473bcf9b090"),
}
EXTRA_SCORES = {"splay": ["SplayLatency"]}
VARIANTS = {
    "numbers-off": ["--no-numbers"],
    "additions-off": ["--no-additions"],
    "optimized": [],
}


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--benchmarks", nargs="+", choices=BENCHMARKS,
                        default=["raytrace", "richards"])
    parser.add_argument("--repetitions", type=int, default=3)
    parser.add_argument("--timeout", type=float, default=600)
    parser.add_argument("--output", type=Path, default=ROOT / "target/zoo-generalization")
    parser.add_argument("--wasmtime-version", default="unknown", help="version of the execution host, especially when using a frozen binary")
    parser.add_argument("--runner", type=Path, default=ROOT / "target/release/js")
    parser.add_argument("--compiler", type=Path,
                        help="compile current variants with this binary; execute all modules with --runner")
    parser.add_argument("--quickjs", type=Path, default=Path(os.environ.get(
        "FERROSCRIPT_QJS", ROOT / "target/tools/quickjs/quickjs-2026-06-04/qjs")))
    parser.add_argument("--skip-build", action="store_true")
    parser.add_argument("--process-metrics", action="store_true",
                        help="record whole-process peak RSS and CPU time using GNU time")
    comparison = parser.add_mutually_exclusive_group()
    comparison.add_argument("--compare-lookups", action="store_true",
                            help="compare lookup acceleration instead of numeric passes")
    comparison.add_argument("--compare-args-strings", action="store_true",
                            help="compare empty argument sharing, then string concatenation, with the same correctness fixes")
    comparison.add_argument("--compare-baseline", action="store_true",
                            help="compare only the current default with a saved compiler and QuickJS")
    comparison.add_argument("--current-only", action="store_true",
                            help="measure current defaults and QuickJS without optimization ablations")
    parser.add_argument("--baseline-runner", type=Path,
                        help="saved compiler for --compare-baseline or --compare-lookups")
    parser.add_argument("--baseline-flag", action="append", default=[],
                        help="repeatable compiler flag for before, e.g. --baseline-flag=--no-call-table")
    parser.add_argument("--intermediate-compiler", type=Path,
                        help="also measure an intermediate compiler with --compare-baseline")
    parser.add_argument("--baseline-host", type=Path,
                        help="execute the before variant with this host to compare runtime changes")
    args = parser.parse_args()
    time_tool = shutil.which("time") if args.process_metrics else None
    if args.process_metrics and not time_tool:
        parser.error("--process-metrics requires GNU time")
    if args.repetitions < 1 or args.timeout <= 0:
        parser.error("repetitions and timeout must be positive")
    if args.baseline_runner and not (args.compare_lookups or args.compare_baseline):
        parser.error("--baseline-runner requires --compare-lookups or --compare-baseline")
    if args.compare_baseline and not args.baseline_runner:
        parser.error("--compare-baseline requires --baseline-runner")
    if args.baseline_host and not args.baseline_runner:
        parser.error("--baseline-host requires --baseline-runner")
    if args.intermediate_compiler and not args.compare_baseline:
        parser.error("--intermediate-compiler requires --compare-baseline")
    if args.baseline_flag and not args.baseline_runner:
        parser.error("--baseline-flag requires --baseline-runner")
    variants = ({"optimized": []} if args.compare_baseline or args.current_only else
                {"both-off": ["--no-empty-args", "--no-strings"],
                 "empty-args-only": ["--no-strings"], "optimized": []} if args.compare_args_strings else
                {"lookups-off": ["--no-lookups"], "optimized": []} if args.compare_lookups else dict(VARIANTS))
    baseline = args.baseline_runner.resolve() if args.baseline_runner else None
    intermediate = args.intermediate_compiler.resolve() if args.intermediate_compiler else None
    baseline_host = args.baseline_host.resolve() if args.baseline_host else None
    if intermediate:
        variants = {"intermediate": [], **variants}
    if baseline:
        variants = {"before": args.baseline_flag, **variants}
    runner, quickjs = args.runner.resolve(), args.quickjs.resolve()
    current_compiler = args.compiler.resolve() if args.compiler else runner
    if not args.skip_build:
        if runner != ROOT / "target/release/js" or args.compiler:
            parser.error("a custom runner or compiler requires --skip-build")
        subprocess.run([str(ROOT / "scripts/cargo.sh"), "build", "--release", "--locked",
                        "--bin", "js", "-j", "2"], cwd=ROOT, check=True)
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    if (output / "comparison.json").exists():
        parser.error("use a fresh output directory to preserve earlier measurements")
    version = subprocess.run([str(quickjs), "--help"], capture_output=True, text=True)
    quickjs_version = version.stdout.splitlines()[0]
    if not quickjs_version.startswith("QuickJS"):
        raise RuntimeError("Unexpected QuickJS version output")
    report = {
        "zoo_revision": REVISION, "protocol": "unchanged Zoo/Octane scripts",
        "timing": "guest scores; fresh processes, rotated serial order; compile before timing",
        "wasmtime_version": args.wasmtime_version, "quickjs_version": quickjs_version,
        "runner_sha256": sha(runner), "quickjs_sha256": sha(quickjs),
        "compiler_sha256": sha(current_compiler),
        "repetitions": args.repetitions,
        "variants": variants,
        "comparison": "baseline" if args.compare_baseline else "current" if args.current_only else "args-strings" if args.compare_args_strings else "lookups" if args.compare_lookups else "numbers",
        "scope": "generic JS only; bindings and earlier runtime fast paths enabled in all variants; "
                 + ("separate before/current execution hosts" if baseline_host else "same execution host"),
        "baseline_compiler_sha256": sha(baseline) if baseline else None,
        "intermediate_compiler_sha256": sha(intermediate) if intermediate else None,
        "baseline_host_sha256": sha(baseline_host) if baseline_host else None,
        "machine": {key: getattr(os.uname(), key) for key in ("sysname", "release", "machine")},
        "environment": "shared development machine; no CPU isolation; load averages recorded per run",
        "process_metrics": "GNU time; peak RSS includes JIT compilation and setup, not just the guest heap" if time_tool else None,
        "benchmarks": {},
    }

    def save():
        (output / "comparison.json").write_text(json.dumps(report, indent=2) + "\n")

    # Compile every variant before collecting any performance samples.
    for name in args.benchmarks:
        label, source_sha = BENCHMARKS[name]
        source = ROOT / f"vendor/javascript-zoo/bench/{name}.js"
        if sha(source) != source_sha:
            raise RuntimeError(f"Pinned source changed: {source}")
        directory = output / name
        directory.mkdir(parents=True, exist_ok=True)
        input_path = directory / "input.js"
        input_path.write_bytes(source.read_bytes())
        entry = {"label": label, "source_sha256": source_sha,
                 "source_bytes": source.stat().st_size, "artifacts": {}, "runs": []}
        report["benchmarks"][name] = entry
        save()
        compiled = {}
        for variant, flags in variants.items():
            artifacts = directory / variant
            compiler = (baseline if variant == "before" else
                        intermediate if variant == "intermediate" else current_compiler)
            command = [str(compiler), *flags, "--compile-only", str(input_path), str(artifacts)]
            compilation_key = (compiler, tuple(flags))
            if compilation_key in compiled:
                # Reuse the identical module when comparing execution hosts.
                # The upstream serializer currently emits globals in hash-map
                # order, so separate compilations can differ byte-for-byte.
                shutil.copytree(compiled[compilation_key], artifacts)
                result = subprocess.CompletedProcess(command, 0, "", "")
            else:
                result = subprocess.run(command, capture_output=True, text=True, timeout=args.timeout)
            (directory / f"{variant}-compile.stdout").write_text(result.stdout)
            (directory / f"{variant}-compile.stderr").write_text(result.stderr)
            if result.returncode or result.stderr:
                raise RuntimeError(f"Compilation failed: {name}/{variant}; inspect logs")
            compiled[compilation_key] = artifacts
            if sha(artifacts / "input.js") != source_sha:
                raise RuntimeError("Compiler input changed")
            module = artifacts / "program.wasm"
            entry["artifacts"][variant] = {
                "wasm_sha256": sha(module), "wasm_bytes": module.stat().st_size,
                "compiler_stats": [line for line in (artifacts / "program.wat").read_text().splitlines()
                                   if line.startswith(";; JS ") or line.startswith(";; Numeric helper")],
            }
            save()

    engines = [*variants, "quickjs"]
    for repetition in range(args.repetitions):
        for name in args.benchmarks:
            directory = output / name
            entry = report["benchmarks"][name]
            offset = repetition % len(engines)
            for engine in engines[offset:] + engines[:offset]:
                execution_host = baseline_host if engine == "before" and baseline_host else runner
                command = ([str(quickjs), str(directory / "input.js")] if engine == "quickjs"
                           else [str(execution_host), "--run-wasm", str(directory / engine / "program.wasm")])
                stem = f"{engine}-{repetition}"
                metrics_path = directory / f"{stem}.process.json"
                if time_tool:
                    command = [time_tool, "--format",
                               '{"max_rss_kib":%M,"user_seconds":%U,"system_seconds":%S,"wall_seconds":%e}',
                               "--output", str(metrics_path), "--", *command]
                print(f"Running {name}/{stem}...", flush=True)
                load_before = os.getloadavg()
                start = time.monotonic()
                try:
                    result = subprocess.run(command, capture_output=True, text=True, timeout=args.timeout)
                except subprocess.TimeoutExpired as error:
                    entry["runs"].append({"engine": engine, "repetition": repetition,
                                          "error": "timeout", "timeout_seconds": args.timeout})
                    save()
                    raise RuntimeError(f"Timed out: {name}/{stem}") from error
                elapsed = time.monotonic() - start
                (directory / f"{stem}.stdout").write_text(result.stdout)
                (directory / f"{stem}.stderr").write_text(result.stderr)
                labels = [entry["label"], *EXTRA_SCORES.get(name, [])]
                lines = result.stdout.splitlines()
                values = {}
                for label, line in zip(labels, lines):
                    match = re.fullmatch(re.escape(label) + r": ([0-9]+(?:\.[0-9]+)?(?:e[+-]?[0-9]+)?)", line)
                    if match:
                        values[label] = float(match[1])
                valid = (len(lines) == len(labels) and len(values) == len(labels)
                         and all(math.isfinite(v) and v > 0 for v in values.values()))
                score = values.get(entry["label"]) if valid else None
                process_metrics = json.loads(metrics_path.read_text()) if time_tool and result.returncode == 0 else None
                entry["runs"].append({"engine": engine, "repetition": repetition, "command": command,
                                      "exit_code": result.returncode, "score": score, "process_seconds": elapsed,
                                      "process_metrics": process_metrics,
                                      "extra_scores": {label: values[label] for label in EXTRA_SCORES.get(name, []) if label in values},
                                      "load_before": load_before, "load_after": os.getloadavg()})
                save()
                if result.returncode or result.stderr or score is None or not math.isfinite(score) or score <= 0:
                    raise RuntimeError(f"Failed: {name}/{stem}; inspect stdout/stderr")
                print(f"  score {score:g}; process {elapsed:.2f}s", flush=True)

    for name, entry in report["benchmarks"].items():
        scores = {engine: statistics.median(run["score"] for run in entry["runs"] if run["engine"] == engine)
                  for engine in engines}
        entry["median_scores"] = scores
        entry["median_extra_scores"] = {
            label: {engine: statistics.median(run["extra_scores"][label] for run in entry["runs"] if run["engine"] == engine)
                    for engine in engines} for label in EXTRA_SCORES.get(name, [])}
        if args.compare_baseline:
            entry["baseline_speedup"] = scores["optimized"] / scores["before"]
            if intermediate:
                entry["intermediate_speedup"] = scores["intermediate"] / scores["before"]
                entry["optimized_over_intermediate"] = scores["optimized"] / scores["intermediate"]
        elif args.compare_lookups:
            entry["lookup_speedup"] = scores["optimized"] / scores["lookups-off"]
            if baseline:
                entry["baseline_speedup"] = scores["optimized"] / scores["before"]
        elif args.compare_args_strings:
            entry["empty_arguments_speedup"] = scores["empty-args-only"] / scores["both-off"]
            entry["string_concat_speedup"] = scores["optimized"] / scores["empty-args-only"]
            entry["combined_speedup"] = scores["optimized"] / scores["both-off"]
        elif not args.current_only:
            entry["numeric_optimization_speedup"] = scores["optimized"] / scores["numbers-off"]
            entry["addition_pair_speedup"] = scores["optimized"] / scores["additions-off"]
        entry["quickjs_over_optimized"] = scores["quickjs"] / scores["optimized"]
        if sha(output / name / "input.js") != entry["source_sha256"]:
            raise RuntimeError("Benchmark source changed during measurements")
        for variant, artifact in entry["artifacts"].items():
            if sha(output / name / variant / "program.wasm") != artifact["wasm_sha256"]:
                raise RuntimeError("Benchmark module changed during measurements")
        print(f"{name}: {json.dumps(scores)}", flush=True)
    if sha(runner) != report["runner_sha256"] or sha(quickjs) != report["quickjs_sha256"]:
        raise RuntimeError("Engine binary changed during measurements")
    if baseline and sha(baseline) != report["baseline_compiler_sha256"]:
        raise RuntimeError("Baseline compiler changed during measurements")
    if intermediate and sha(intermediate) != report["intermediate_compiler_sha256"]:
        raise RuntimeError("Intermediate compiler changed during measurements")
    if sha(current_compiler) != report["compiler_sha256"]:
        raise RuntimeError("Current compiler changed during measurements")
    if baseline_host and sha(baseline_host) != report["baseline_host_sha256"]:
        raise RuntimeError("Baseline execution host changed during measurements")
    save()


if __name__ == "__main__":
    main()
