#!/usr/bin/env python3
"""Measure the actual Cranelift stages and aggregate work by Wasm body size."""
import argparse
import collections
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import tempfile

TIMING = re.compile(r"^\x60wasm\[0\]::function\[(\d+)\][^`]*\x60 "
                    r"(compiled|translated to CLIF) in ([0-9.]+)(ns|µs|ms|s)$")
UNITS_MS = {"ns": 1e-6, "µs": 1e-3, "ms": 1, "s": 1000}


def size_class(size):
    if size < 64:
        return "<64"
    if size < 256:
        return "64–255"
    if size < 1024:
        return "256–1023"
    if size < 4096:
        return "1024–4095"
    return ">=4096"


def sample(probe, wasm, flags, env, profile):
    command = [str(probe), str(wasm), "compile", *flags]
    if profile:
        command.append("--classes")
    if "--serial" in flags:
        command[:0] = ["taskset", "-c", "2"]
    r = subprocess.run(command, env=env, capture_output=True, text=True, check=True, timeout=180)
    lines = dict(line.split(" ", 1) for line in r.stdout.splitlines())
    sizes = json.loads(lines["bodies"]) if profile else []
    offset = int(lines.get("imported_functions", 0))
    classes = collections.defaultdict(collections.Counter)
    for size in sizes:
        classes[size_class(size)]["functions"] += 1
    phases = {}
    for line in r.stderr.splitlines():
        if line.startswith("ferroscript-wasm-phase "):
            _, stage, ns = line.split()
            phases[stage] = int(ns[3:]) / 1e6
        match = TIMING.fullmatch(line)
        if match:
            index, stage, amount, unit = match.groups()
            bucket = classes[size_class(sizes[int(index) - offset])]
            key = "codegen" if stage == "compiled" else "body_translate"
            bucket[key + "_worker_ms"] += float(amount) * UNITS_MS[unit]
            bucket[key + "_samples"] += 1
    if profile:
        assert sum(v["codegen_samples"] for v in classes.values()) == len(sizes)
        assert "function-compilation" in phases
    return {
        "wasm_bytes": wasm.stat().st_size,
        "validate_ms": float(lines["validate_ms"]),
        "compile_ms": float(lines["compile_ms"]),
        "native_bytes": int(lines["native_bytes"]),
        "phases_ms": phases,
        "classes": classes,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe", type=Path)
    parser.add_argument("--before", type=Path, required=True)
    parser.add_argument("--after", type=Path, required=True)
    parser.add_argument("--batched", action="store_true",
                        help="measure the number and full first-use batches")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    env = {**os.environ, "FERROSCRIPT_WASM_PHASES": "1"}
    env.pop("RAYON_NUM_THREADS", None)
    env.pop("WASMTIME_FUNCTION_CACHE_PROFILE", None)
    env.pop("FERROSCRIPT_TEST262_CACHE_DIR", None)
    env["WASMTIME_PRETRANSLATION_CACHE"] = "0"
    result = {}
    with tempfile.TemporaryDirectory(prefix="intl-split-phase-") as tmp:
        parts = Path(tmp)
        if args.batched:
            number = parts / "IntlNumberBatch.wasm"
            subprocess.run([args.probe, args.after, "batch", "002", number], check=True, timeout=180)
            modules = {"monolith": args.before, "number_batch": number, "full_batch": args.after}
        else:
            subprocess.run([args.probe, args.after, "split", parts], check=True, timeout=180)
            modules = {"monolith": args.before, **{p.stem: p for p in sorted(parts.glob("*.wasm"))}}
        for mode, flags in (("serial", ["--serial"]), ("default", [])):
            result[mode] = {}
            for name, wasm in modules.items():
                profiled = sample(args.probe, wasm, flags, env, True)
                plain = [sample(args.probe, wasm, flags, env, False) for _ in range(3)]
                result[mode][name] = {"profiled": profiled, "plain": plain}
                print(mode, name, "compile ms", statistics.median(p["compile_ms"] for p in plain), flush=True)
                args.out.write_text(json.dumps(result, indent=2) + "\n")
        result["settings"] = {}
        for mode, flags in (
            ("inlining", ["--serial"]), ("no_inline", ["--serial", "--no-inline"]),
            ("none", ["--serial", "--no-inline", "--unoptimized"]),
            ("size", ["--serial", "--size"]),
        ):
            result["settings"][mode] = [
                sample(args.probe, args.before, flags, env, False) for _ in range(3)
            ]
        args.out.write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    main()
