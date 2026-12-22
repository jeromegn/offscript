#!/usr/bin/env python3
"""Measure fixed work inside prepared Wasm programs and fresh process startup."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
import bench
sys.path.insert(0, str(ROOT / "bench"))
from report import wasm_engines

WIT = """package test:bench;
world benchmark {
    export execute: func();
}
"""
WARMUP = 4
MEASURED = 6
ROUNDS = 5


def run(command, folder, timeout=180):
    proc = subprocess.run(command, cwd=folder, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                          text=True, timeout=timeout)
    if proc.returncode:
        raise RuntimeError(f"{command} exited {proc.returncode}\n{proc.stdout[-1200:]}")
    return proc.stdout


def prepare(args):
    root, workload = args
    directory = root / (workload.id if workload else "startup")
    directory.mkdir()
    body = bench.assemble(workload, WARMUP + MEASURED) if workload else 'console.log("ready");'
    # The component snapshots module initialization, so put all work inside the export.
    function = 'function execute() {\n"use strict";\n' + body + '\n}\n'
    (directory / "main.mjs").write_text("export " + function)
    (directory / "main.js").write_text(function + "execute();\n")
    (directory / "run.wit").write_text(WIT)
    run(["offscript", "compile", "main.js", "-o", "app"], directory)
    flags = ["-J", "event-loop=y"] if workload and workload.is_async else []
    run(["javy", "build", *flags, "main.js", "-o", "javy.wasm"], directory)
    for name, flags in [("starling", []), ("nightmonkey", ["--nightmonkey"])]:
        run(["componentize-js", *flags, "main.mjs", "--wit", "run.wit",
             "-o", name + ".wasm"], directory)
    for name in ["javy", "starling", "nightmonkey"]:
        run(["wasmtime", "compile", name + ".wasm", "-o", name + ".cwasm"], directory)
    print(f"Prepared {directory.name}", flush=True)
    return directory


def commands():
    wasm = ["wasmtime", "run", "--allow-precompiled"]
    component = wasm + ["-S", "http", "--invoke", "execute()"]
    return {
        "compiled": ["./app"],
        "javy": wasm + ["javy.cwasm"],
        "starling": component + ["starling.cwasm"],
        "nightmonkey": component + ["nightmonkey.cwasm"],
        "run": ["offscript", "run", "main.js"],
    }


def rotated(items, rounds):
    for n in range(rounds):
        i = n % len(items)
        yield from items[i:] + items[:i]


def startup(directory, cpu):
    os.sched_setaffinity(0, {cpu})
    samples = {key: [] for key in commands()}
    for key, command in rotated(list(commands().items()), 41):
        start = time.perf_counter_ns()
        output = run(command, directory)
        elapsed = (time.perf_counter_ns() - start) / 1e6
        if "ready" not in output.splitlines():
            raise ValueError(output[-500:])
        samples[key].append(elapsed)
    return {key: times[1:] for key, times in samples.items()}


def measure(directory, cpu):
    os.sched_setaffinity(0, {cpu})
    samples = {key: [] for key in commands()}
    errors = {}
    for key, command in rotated(list(commands().items()), ROUNDS):
        if key in errors:
            continue
        try:
            out = run(["../rsswrap", "usage", *command], directory)
            lines = [s for s in out.splitlines() if s.startswith("BENCH ")]
            if len(lines) != 1:
                raise ValueError(out[-500:])
            data = json.loads(lines[0][6:])
            if len(data["iters"]) != WARMUP + MEASURED or min(data["iters"]) <= 0:
                raise ValueError(data["iters"])
            data["rss_kib"] = int((directory / "usage").read_text().split()[0])
            samples[key].append(data)
        except (ValueError, RuntimeError, subprocess.TimeoutExpired) as error:
            errors[key] = str(error)
    digests = {s["digest"] for rows in samples.values() for s in rows}
    if len(digests) != 1:
        errors["digest"] = "Results differ"
    result = dict(cpu=cpu, samples=samples, errors=errors)
    print(directory.name, cpu, errors or "ok", flush=True)
    return result


def compare(root, cpus, directories):
    run(["cc", "-O2", str(ROOT / "bench/rsswrap.c"), "-o", "rsswrap"], root)
    def batch(cpu, paths):
        return {d.name: measure(d, cpu) for d in paths}

    with ThreadPoolExecutor(len(cpus)) as pool:
        launches = pool.submit(startup, root / "startup", cpus[0]).result()
        paths = [d for d in directories if d.name != "startup"]
        jobs = [pool.submit(batch, cpu, paths[i::len(cpus)]) for i, cpu in enumerate(cpus)]
        workloads = {k: v for job in jobs for k, v in job.result().items()}
    return dict(startup_ms=launches, startup_cpu=cpus[0], workloads=workloads,
                warmup=WARMUP, measured=MEASURED, rounds=ROUNDS)


def metadata():
    tools = ["offscript", "javy", "wasmtime", "componentize-js", "node"]
    cpu = next(line.split(":", 1)[1].strip() for line in Path("/proc/cpuinfo").read_text().splitlines()
               if line.startswith("model name"))
    versions = {tool: run([tool, "--version"], ROOT).strip() for tool in tools}
    hashes = {tool: bench.sha256_file(shutil.which(tool)) for tool in tools[:3]}
    return dict(cpu=cpu, kernel=os.uname().release, versions=versions, sha256=hashes,
                revision=run(["git", "rev-parse", "HEAD"], ROOT).strip())


def load_samples(paths):
    result = json.loads(paths[0].read_text())
    for path in paths[1:]:
        other = json.loads(path.read_text())
        if (any(result[k] != other[k] for k in ("info", "warmup", "measured"))
                or result["workloads"].keys() != other["workloads"].keys()
                or result["startup_ms"].keys() != other["startup_ms"].keys()):
            raise ValueError(f"Incompatible measurements in {path}")
        result["rounds"] += other["rounds"]
        for key, timings in result["startup_ms"].items():
            timings.extend(other["startup_ms"][key])
        for name, row in result["workloads"].items():
            extra = other["workloads"][name]
            row["errors"].update(extra["errors"])
            for key, samples in row["samples"].items():
                samples.extend(extra["samples"][key])
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path, nargs="+", help="Pool matching runs and print results")
    parser.add_argument("--output", type=Path, default=ROOT / "target/wasm-engines.json")
    parser.add_argument("--cpus", type=int, nargs="+", help="One logical CPU per physical core")
    args = parser.parse_args()
    if args.report:
        wasm_engines(load_samples(args.report))
        return
    allowed = os.sched_getaffinity(0)
    cpus = args.cpus or [min(allowed)]
    if not set(cpus) <= allowed:
        parser.error(f"Choose CPUs from {sorted(allowed)}")
    cores = {Path(f"/sys/devices/system/cpu/cpu{cpu}/topology/thread_siblings_list").read_text()
             for cpu in cpus}
    if len(cores) != len(cpus):
        parser.error("Choose CPUs on distinct physical cores")
    info = metadata()
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.output.parent.resolve()) as tmp:
        root = Path(tmp)
        for key in ("OFFSCRIPT_TEST262_CACHE_DIR", "OFFSCRIPT_JS_THREADS", "RAYON_NUM_THREADS"):
            os.environ.pop(key, None)
        os.environ["OFFSCRIPT_CACHE_DIR"] = str(root / "cache")
        (root / "cache").mkdir(mode=0o700)
        tasks = [None] + [w for w in bench.load_workloads() if w.group == "app"]
        with ThreadPoolExecutor(min(len(cpus), 4)) as pool:
            directories = list(pool.map(prepare, [(root, w) for w in tasks]))
        result = compare(root, cpus, directories)
    args.output.write_text(json.dumps(dict(info=info, **result), indent=2) + "\n")
    wasm_engines(result)


if __name__ == "__main__":
    main()
