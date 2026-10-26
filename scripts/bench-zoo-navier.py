#!/usr/bin/env python3
"""Compare the identical, pinned Zoo NavierStokes script on Ferroscript and QuickJS."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import statistics
import subprocess
import time

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "vendor/javascript-zoo/bench/navier-stokes.js"
SHA256 = "f6788c96f00aa61f9dbdca113e1e57b08572a643b281d3a7b940f8f974179d47"
REVISION = "a17d4e0aabe52719fab1074f4b566d16d08a563c"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--wasmtime-version", default="unknown", help="version of the execution host, especially when using a frozen binary")
    parser.add_argument("--repetitions", type=int, default=3)
    parser.add_argument("--timeout", type=float, default=600)
    parser.add_argument("--output", type=Path, default=ROOT / "target/zoo-navier-stock")
    parser.add_argument("--quickjs", type=Path, default=Path(os.environ.get(
        "FERROSCRIPT_QJS", ROOT / "target/tools/quickjs/quickjs-2026-06-04/qjs")))
    parser.add_argument("--skip-build", action="store_true")
    parser.add_argument("--no-bindings", action="store_true",
                        help="disable the generic JS binding optimization for A/B comparisons")
    parser.add_argument("--compare-bindings", action="store_true",
                        help="also time the same binary with binding optimization disabled")
    parser.add_argument("--baseline-runner", type=Path,
                        help="also compare a saved pre-change js executable")
    args = parser.parse_args()
    if args.repetitions < 1 or args.timeout <= 0:
        parser.error("repetitions and timeout must be positive")
    if args.no_bindings and args.compare_bindings:
        parser.error("--no-bindings and --compare-bindings are mutually exclusive")
    source = SOURCE.read_bytes()
    if hashlib.sha256(source).hexdigest() != SHA256:
        raise RuntimeError("Pinned Zoo source has changed")
    if not args.skip_build:
        subprocess.run([str(ROOT / "scripts/cargo.sh"), "build", "--release", "--locked", "--bin", "js", "-j", "2"], cwd=ROOT, check=True)
    runner = ROOT / "target/release/js"
    quickjs = args.quickjs.resolve()
    version = subprocess.run([str(quickjs), "--help"], capture_output=True, text=True)
    quickjs_version = version.stdout.splitlines()[0]
    if not quickjs_version.startswith("QuickJS"):
        raise RuntimeError("Unexpected QuickJS version output")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    input_path = output / "navier-stokes.js"
    input_path.write_bytes(source)
    report = {
        "benchmark": "NavierStokes", "protocol": "unchanged Zoo/Octane script",
        "zoo_revision": REVISION, "source_sha256": SHA256,
        "source_bytes": len(source), "repetitions": args.repetitions,
        "quickjs_version": quickjs_version, "wasmtime_version": args.wasmtime_version,
        "ferroscript_path": "generic JavaScript through patched JAWSM; native TS lowering disabled",
        "optimize_bindings": not args.no_bindings,
        "compare_bindings": args.compare_bindings,
        "timing": "guest harness; compilation/setup excluded from score, included in process_seconds",
        "suite_completed": 0, "suite_total": 8, "runs": [],
        "ferroscript_binary_sha256": hashlib.sha256(runner.read_bytes()).hexdigest(),
        "quickjs_binary_sha256": hashlib.sha256(quickjs.read_bytes()).hexdigest(),
        "wasm_sha256_by_variant": {},
    }
    if args.baseline_runner:
        args.baseline_runner = args.baseline_runner.resolve()
        report["baseline_binary_sha256"] = hashlib.sha256(args.baseline_runner.read_bytes()).hexdigest()
    engines = ["ferroscript", "quickjs"]
    if args.compare_bindings:
        engines.append("ferroscript-no-bindings")
    if args.baseline_runner:
        engines.append("ferroscript-before")
    for repetition in range(args.repetitions):
        offset = repetition % len(engines)
        order = engines[offset:] + engines[:offset]
        for engine in order:
            stem = f"{engine}-{repetition}"
            disable = args.no_bindings or engine == "ferroscript-no-bindings"
            active_runner = args.baseline_runner if engine == "ferroscript-before" else runner
            ferroscript = [str(active_runner)] + (["--no-bindings"] if disable else [])
            artifact_name = {"ferroscript-no-bindings": "artifacts-no-bindings", "ferroscript-before": "artifacts-before"}.get(engine, "artifacts")
            artifacts = output / artifact_name
            command = [str(quickjs), str(input_path)] if engine == "quickjs" else ferroscript + [str(input_path), str(artifacts)]
            print(f"Running {stem}...", flush=True)
            start = time.monotonic()
            result = subprocess.run(command, capture_output=True, text=True, timeout=args.timeout)
            elapsed = time.monotonic() - start
            (output / f"{stem}.stdout").write_text(result.stdout)
            (output / f"{stem}.stderr").write_text(result.stderr)
            match = re.fullmatch(r"NavierStokes: ([0-9]+(?:\.[0-9]+)?(?:e[+-]?[0-9]+)?)\s*", result.stdout)
            score = float(match[1]) if match else None
            record = {"engine": engine, "repetition": repetition, "command": command,
                      "exit_code": result.returncode, "score": score, "process_seconds": elapsed}
            report["runs"].append(record)
            (output / "comparison.json").write_text(json.dumps(report, indent=2) + "\n")
            if result.returncode or result.stderr or score is None or not math.isfinite(score) or score <= 0:
                raise RuntimeError(f"{stem} failed; inspect {output / (stem + '.stdout')} and .stderr")
            if input_path.read_bytes() != source:
                raise RuntimeError("Benchmark input was modified")
            if engine != "quickjs" and (artifacts / "input.js").read_bytes() != source:
                raise RuntimeError("Ferroscript compiled a different input")
            if engine != "quickjs":
                report["suite_completed"] = 1
                wasm_hash = hashlib.sha256((artifacts / "program.wasm").read_bytes()).hexdigest()
                report["wasm_sha256_by_variant"][engine] = wasm_hash
                if engine == "ferroscript":
                    report["wasm_sha256"] = wasm_hash
            print(f"  score {score:g}; process {elapsed:.2f}s", flush=True)
    report["median_scores"] = {engine: statistics.median(
        run["score"] for run in report["runs"] if run["engine"] == engine)
        for engine in engines}
    report["quickjs_over_ferroscript"] = report["median_scores"]["quickjs"] / report["median_scores"]["ferroscript"]
    if args.compare_bindings:
        report["binding_speedup"] = report["median_scores"]["ferroscript"] / report["median_scores"]["ferroscript-no-bindings"]
    if args.baseline_runner:
        report["baseline_speedup"] = report["median_scores"]["ferroscript"] / report["median_scores"]["ferroscript-before"]
        if hashlib.sha256(args.baseline_runner.read_bytes()).hexdigest() != report["baseline_binary_sha256"]:
            raise RuntimeError("Baseline executable changed during the comparison")
    if hashlib.sha256(runner.read_bytes()).hexdigest() != report["ferroscript_binary_sha256"]:
        raise RuntimeError("Ferroscript binary changed during the comparison")
    (output / "comparison.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report["median_scores"], indent=2), flush=True)


if __name__ == "__main__":
    main()
