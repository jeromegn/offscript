#!/usr/bin/env python3
"""Short fixed-frame Navier comparison for iteration; this is not a Zoo score.

Each --variant NAME=PATH accepts a js CLI executable or a saved program.wasm.
Saved modules must have input.js beside them matching this exact driver. Use
--prepare-only to write the driver, then js --compile-only to build candidates.
"""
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


def driver(source, warmups, samples, batch):
    marker = "BenchmarkSuite.RunSuites({ NotifyResult: PrintResult,"
    assert source.count(marker) == 1
    return source[:source.index(marker)] + f'''
setupNavierStokes();
for (var warmup = 0; warmup < {warmups}; warmup++) runNavierStokes();
for (var sample = 0; sample < {samples}; sample++) {{
    var start = Date.now();
    for (var frame = 0; frame < {batch}; frame++) runNavierStokes();
    var elapsed = Date.now() - start;
    print("sample: " + elapsed / {batch});
}}
if (nsFrameCounter !== {warmups + samples * batch}) throw new Error("Wrong frame count");
var density = solver.getDens(), total = 0, weighted = 0;
for (var cell = 0; cell < 16900; cell++) {{
    total += density[cell];
    weighted += density[cell] * (cell + 1);
}}
print("state: " + nsFrameCounter + ":" + total.toPrecision(17) + ":" + weighted.toPrecision(17));
'''


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "target/navier-short")
    parser.add_argument("--variant", action="append", default=[], metavar="NAME=PATH")
    parser.add_argument("--runner", type=Path, default=ROOT / "target/release/js",
                        help="host for saved Wasm variants")
    parser.add_argument("--quickjs", type=Path, default=Path(os.environ.get(
        "FERROSCRIPT_QJS", ROOT / "target/tools/quickjs/quickjs-2026-06-04/qjs")))
    parser.add_argument("--warmups", type=int, default=1)
    parser.add_argument("--samples", type=int, default=3)
    parser.add_argument("--batch", type=int, default=1)
    parser.add_argument("--repetitions", type=int, default=1)
    parser.add_argument("--timeout", type=float, default=300)
    parser.add_argument("--prepare-only", action="store_true")
    args = parser.parse_args()
    if args.warmups < 0 or min(args.samples, args.batch, args.repetitions) < 1 or args.timeout <= 0:
        parser.error("invalid measurement counts or timeout")
    assert digest(SOURCE) == SHA256, "Pinned source changed"
    text = driver(SOURCE.read_text(), args.warmups, args.samples, args.batch)
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    input_path = output / "input.js"
    input_path.write_text(text)
    if args.prepare_only:
        print(input_path)
        return
    variants = {}
    for variant in args.variant or [f"ferroscript={args.runner}"]:
        name, path = variant.split("=", 1)
        if not re.fullmatch(r"[a-zA-Z0-9_-]+", name) or name == "quickjs" or name in variants:
            parser.error("variant names must be unique simple names, excluding quickjs")
        variants[name] = Path(path).resolve()
    variants["quickjs"] = args.quickjs.resolve()
    report = {
        "workload": "fixed-frame original Navier kernel; derived driver, not a Zoo score",
        "source_sha256": SHA256, "driver_sha256": digest(input_path),
        "warmups": args.warmups, "samples": args.samples, "batch": args.batch,
        "repetitions": args.repetitions, "clock": "guest Date.now, milliseconds",
        "timing": "setup, compilation and state checks excluded; continuous state",
        "validation": "frame count and two density sums compared with QuickJS; full checksum audit is separate",
        "runner_sha256": digest(args.runner),
        "variant_sha256": {name: digest(path) for name, path in variants.items()},
        "runs": [],
    }
    order = list(variants)
    expected_state = None
    for repetition in range(args.repetitions):
        offset = repetition % len(order)
        for name in order[offset:] + order[:offset]:
            path = variants[name]
            if name == "quickjs":
                command = [str(path), str(input_path)]
            elif path.suffix in (".wasm", ".wat"):
                assert path.with_name("input.js").read_text() == text, "Saved module uses a different driver"
                command = [str(args.runner.resolve()), "--run-wasm", str(path)]
            else:
                command = [str(path), str(input_path), str(output / name)]
            print(f"Running {name}-{repetition}...", flush=True)
            start = time.monotonic()
            result = subprocess.run(command, capture_output=True, text=True, timeout=args.timeout)
            seconds = time.monotonic() - start
            stem = output / f"{name}-{repetition}"
            stem.with_suffix(".stdout").write_text(result.stdout)
            stem.with_suffix(".stderr").write_text(result.stderr)
            if result.returncode or result.stderr:
                raise RuntimeError(f"{name} failed; inspect {stem}.stderr")
            lines = result.stdout.splitlines()
            assert len(lines) == args.samples + 1 and lines[-1].startswith("state: "), lines
            assert all(line.startswith("sample: ") for line in lines[:-1]), lines
            values = [float(line.removeprefix("sample: ")) for line in lines[:-1]]
            assert all(math.isfinite(v) and v > 0 for v in values), values
            assert all(math.isfinite(float(v)) for v in lines[-1].split(":")[2:]), lines[-1]
            if expected_state is None:
                expected_state = lines[-1]
            assert expected_state == lines[-1], f"State mismatch: {name}: {lines[-1]} vs {expected_state}"
            report["runs"].append({"variant": name, "repetition": repetition,
                "command": command, "exit_code": result.returncode,
                "samples_ms": values, "state": lines[-1], "process_seconds": seconds})
            (output / "comparison.json").write_text(json.dumps(report, indent=2) + "\n")
            print(f"  {statistics.median(values):.3f} ms/frame", flush=True)
    report["median_ms"] = {name: statistics.median(v for r in report["runs"]
        if r["variant"] == name for v in r["samples_ms"]) for name in variants}
    assert digest(args.runner) == report["runner_sha256"], "Host binary changed"
    assert all(digest(path) == report["variant_sha256"][name] for name, path in variants.items())
    (output / "comparison.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report["median_ms"], indent=2))


if __name__ == "__main__":
    main()
