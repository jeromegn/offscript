#!/usr/bin/env python3
"""Pinned WasmEdge C-API comparison; no change to Ferroscript's default engine."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shlex
import shutil
import statistics
import struct
import subprocess
import tarfile
import time
import urllib.request

ROOT = Path(__file__).resolve().parent.parent
VERSION = "0.18.1"
ARCHIVE = f"WasmEdge-{VERSION}-manylinux_2_28_x86_64.tar.xz"
SHA256 = "f1883eebd023bec656125659142bd4edfe930d67faf79eeb17c6692dc2a632fd"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run(command, *, env=None, log=None, timeout=180):
    print("Running:", shlex.join(map(str, command)), flush=True)
    result = subprocess.run(list(map(str, command)), cwd=ROOT, env=env,
                            capture_output=True, text=True, timeout=timeout)
    if log:
        log.write_text(result.stdout + result.stderr)
    if result.returncode:
        raise RuntimeError(f"Command failed ({result.returncode}):\n{result.stdout}{result.stderr}")
    return result.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, default=ROOT / "target/navier")
    parser.add_argument("--output", type=Path, default=ROOT / "target/wasmedge")
    parser.add_argument("--sdk", type=Path, default=ROOT / f"target/tools/wasmedge-{VERSION}")
    parser.add_argument("--repetitions", type=int, default=3)
    parser.add_argument("--warmup", type=int, default=200)
    parser.add_argument("--samples", type=int, default=9)
    parser.add_argument("--batch", type=int, default=25)
    parser.add_argument("--skip-build", action="store_true", help="reuse the Wasmtime host binary")
    args = parser.parse_args()
    if platform.system() != "Linux" or platform.machine() != "x86_64":
        parser.error("this pinned SDK runner currently supports Linux x86_64")
    if min(args.repetitions, args.samples, args.batch) < 1 or args.warmup < 0:
        parser.error("positive repetition/sample/batch counts and nonnegative warmup required")
    source, out, sdk = args.input.resolve(), args.output.resolve(), args.sdk.resolve()
    out.mkdir(parents=True, exist_ok=True)
    sdk.mkdir(parents=True, exist_ok=True)
    archive = sdk / ARCHIVE
    if not archive.exists():
        urllib.request.urlretrieve(
            f"https://github.com/WasmEdge/WasmEdge/releases/download/{VERSION}/{ARCHIVE}", archive)
    if digest(archive) != SHA256:
        raise RuntimeError("SDK archive checksum mismatch")
    if not (sdk / "bin/wasmedge").exists():
        with tarfile.open(archive) as tar:
            tar.extractall(sdk, filter="data")
    env = os.environ.copy()
    libraries = [str(sdk / "lib64")]
    nix_libraries = Path("/run/current-system/sw/share/nix-ld/lib")
    if nix_libraries.exists():
        libraries.append(str(nix_libraries))
    if env.get("LD_LIBRARY_PATH"):
        libraries.append(env["LD_LIBRARY_PATH"])
    env["LD_LIBRARY_PATH"] = os.pathsep.join(libraries)
    cli = sdk / "bin/wasmedge"
    version = run([cli, "--version"], env=env)
    if f"version {VERSION}" not in version:
        raise RuntimeError("Unexpected SDK version")
    (out / "version.txt").write_text(version)
    host = out / "navier-wasmedge"
    cc = shlex.split(env.get("CC", "cc"))
    command = cc + ["-O3", "-std=c11", "-Wall", "-Wextra", "-Werror",
                    "-I", sdk / "include", ROOT / "scripts/navier-wasmedge.c",
                    "-L", sdk / "lib64", f"-Wl,-rpath,{sdk / 'lib64'}"]
    if nix_libraries.exists():
        command += [f"-Wl,-rpath-link,{nix_libraries}"]
    command += ["-lwasmedge", "-o", host]
    run(command, env=env, log=out / "host-build.log")
    wasmtime = ROOT / "target/release/wasm-bench"
    if not args.skip_build:
        run([ROOT / "scripts/cargo.sh", "build", "--release", "--locked", "--bin", "wasm-bench"],
            log=out / "wasmtime-build.log", timeout=600)
    if not wasmtime.exists():
        raise RuntimeError("Build the Wasmtime wasm-bench binary first")

    wasm = source / "scalar.wasm"
    snapshots = json.loads((source / "snapshots.json").read_text())
    if [s["frame"] for s in snapshots] != [1, 15, 30] or any(len(s["values"]) != 101404 for s in snapshots):
        raise RuntimeError("Incomplete snapshots")
    packed = out / "snapshots.bin"
    with packed.open("wb") as stream:
        stream.write(b"NSSTATE1" + struct.pack("<II", 3, 101404))
        for snapshot in snapshots:
            stream.write(struct.pack("<I", snapshot["frame"]))
            stream.write(b"".join(struct.pack("<Q", int(bits, 16)) for bits in snapshot["values"]))
    compilation = {}
    for opt in (2, 3):
        start = time.perf_counter()
        run([cli, "compile", "--optimize", opt, wasm, out / f"navier-o{opt}.wasm"],
            env=env, log=out / f"compile-o{opt}.log")
        compilation[f"wasmedge_o{opt}"] = (time.perf_counter() - start) * 1000

    counts = [args.warmup, args.samples, args.batch]
    commands = {
        "wasmtime": [wasmtime, wasm, source / "snapshots.json", *counts],
        "wasmedge_o2": [host, out / "navier-o2.wasm", packed, "aot", *counts],
        "wasmedge_o3": [host, out / "navier-o3.wasm", packed, "aot", *counts],
    }
    runs = {name: [] for name in commands}
    order = list(commands)
    for repetition in range(args.repetitions):
        # Rotate order between fresh processes. No builds overlap these timings.
        for name in order[repetition % 3:] + order[:repetition % 3]:
            text = run(commands[name], env=env, log=out / f"{name}-{repetition}.log")
            result = json.loads(text)
            if result["validation"] != {"frames": [1, 15, 30], "cells": 304212,
                                         "exact_bits": True, "checksum": 77}:
                raise RuntimeError("Missing validation")
            runs[name].append(result)
            (out / f"{name}-{repetition}.json").write_text(json.dumps(result, indent=2) + "\n")
            print(f"{name}: {result['median_ms']:.6f} ms/frame", flush=True)

    sizes = {}
    for name, path in {"wasmtime_host": wasmtime, "wasmedge_host": host,
                       "wasmedge_library": sdk / "lib64/libwasmedge.so.0.1.1"}.items():
        copy = out / f"{name}.stripped"
        shutil.copy2(path, copy)
        run(["strip", "--strip-unneeded", copy])
        sizes[name] = {"original_bytes": path.stat().st_size, "stripped_bytes": copy.stat().st_size}
    report = {
        "input_wasm_sha256": digest(wasm), "input_wasm_bytes": wasm.stat().st_size,
        "sdk_archive": ARCHIVE, "sdk_archive_sha256": SHA256,
        "sdk_version": VERSION, "host_compiler": run([*cc, "--version"]).splitlines()[0],
        "warmup_runs": args.warmup, "samples": args.samples, "calls_per_sample": args.batch,
        "repetitions": args.repetitions, "sequential_rotated_order": True,
        "median_of_run_medians_ms": {name: statistics.median(r['median_ms'] for r in rows)
                                     for name, rows in runs.items()},
        "aot_compile_wall_ms": compilation,
        "aot_bytes": {f"o{opt}": (out / f"navier-o{opt}.wasm").stat().st_size for opt in (2, 3)},
        "sizes": sizes,
        "size_note": "Stripped execution hosts and prebuilt WasmEdge shared library; system shared libraries excluded. Wasmtime includes Cranelift, WasmEdge library includes LLVM. No custom minimal WasmEdge build measured.",
        "runs": runs,
    }
    (out / "comparison.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report["median_of_run_medians_ms"], indent=2))


if __name__ == "__main__":
    main()
