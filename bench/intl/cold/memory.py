#!/usr/bin/env python3
"""Read RssAnon from the CLI child before the call and after it returns."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import statistics
import tempfile
from importlib.util import module_from_spec, spec_from_file_location

spec = spec_from_file_location("first_use", Path(__file__).with_name("first-use.py"))
first_use = module_from_spec(spec)
spec.loader.exec_module(first_use)


def observe(binary, script, env, cpu):
    command = [binary, "run", script]
    if cpu:
        command[:0] = ["taskset", "-c", cpu]
    p = subprocess.Popen(command, env=env, text=True, stdout=subprocess.PIPE)
    samples = {}
    for line in p.stdout:
        phase = line.strip()
        if phase not in ("before", "after"):
            continue
        status = Path(f"/proc/{p.pid}/status").read_text()
        samples[phase] = int(next(line.split()[1] for line in status.splitlines()
                                  if line.startswith("RssAnon:")))
    if p.wait() or len(samples) != 2:
        raise RuntimeError(f"memory probe failed: {command}")
    return {**samples, "increase": samples["after"] - samples["before"]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("offscript", type=Path)
    parser.add_argument("--reference", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--probes", default="decimal,locale,values,displayNames,segmenter,duration,dateTime,mixed")
    parser.add_argument("--repeats", type=int, default=5)
    parser.add_argument("--threads", default="1,default")
    parser.add_argument("--warm-only", action="store_true",
                        help="sample cache hits without compiling between samples")
    parser.add_argument("--embedded-index", type=Path,
                        help="producer index used to evict extracted Intl code between cold trials")
    parser.add_argument("--precompiled-dir", type=Path,
                        help="exact-target external package used by the candidate")
    args = parser.parse_args()
    embedded_names = first_use.embedded_intl_names(args.embedded_index)
    binaries = {"before": args.reference.resolve(), "after": args.offscript.resolve()}
    results = {}
    with tempfile.TemporaryDirectory(prefix="intl-cold-rss-") as temporary:
        directory = Path(temporary)
        for threads in args.threads.split(","):
            results[threads] = {}
            envs = {}
            for key in binaries:
                cache = directory / f"{threads}-{key}"
                cache.mkdir(mode=0o700)
                env = {**os.environ, "OFFSCRIPT_CACHE_DIR": str(cache)}
                env.pop("OFFSCRIPT_PRECOMPILED_DIR", None)
                if args.precompiled_dir and key == "after":
                    env["OFFSCRIPT_PRECOMPILED_DIR"] = str(args.precompiled_dir.resolve())
                env.pop("RAYON_NUM_THREADS", None)
                if threads != "default":
                    env["RAYON_NUM_THREADS"] = threads
                envs[key] = env
            cpu = "2" if threads == "1" else None
            for name in args.probes.split(","):
                script = directory / f"{name}.js"
                script.write_text(
                    'async function main(){print("before");'
                    'await new Promise(r=>setTimeout(r,100));'
                    f'const output={first_use.PROBES[name]};'
                    'print("after");await new Promise(r=>setTimeout(r,100));'
                    'print(JSON.stringify(output));}main();'
                )
                modes = ("warm",) if args.warm_only else ("cold", "warm")
                rows = {key: {mode: [] for mode in modes} for key in binaries}
                for key, binary in binaries.items():
                    observe(binary, script, envs[key], cpu)
                for repeat in range(args.repeats):
                    for key in (binaries if repeat % 2 == 0 else reversed(binaries)):
                        cache = Path(envs[key]["OFFSCRIPT_CACHE_DIR"])
                        if not args.warm_only:
                            first_use.evict_intl(cache, embedded_names)
                        for mode in modes:
                            rows[key][mode].append(observe(binaries[key], script, envs[key], cpu))
                results[threads][name] = {
                    key: {mode: {"samples": samples,
                                 "median_increase_kib": statistics.median(s["increase"] for s in samples)}
                          for mode, samples in phases.items()}
                    for key, phases in rows.items()
                }
                print(threads, name, {k: {m: s["median_increase_kib"] for m, s in v.items()}
                                     for k, v in results[threads][name].items()}, flush=True)
                args.out.write_text(json.dumps(results, indent=2) + "\n")


if __name__ == "__main__":
    main()
