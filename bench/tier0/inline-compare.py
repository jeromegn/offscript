#!/usr/bin/env python3
"""Compare source preparation and preparation+execution in persistent realms.

Build examples/tier0_inline.rs with http-quickjs, then run under a quiet CPU lock:
  flock /data/ferro-agents/tools/.measure-cpu-15.lock \
    python3 bench/tier0/inline-compare.py --cpu 15 --work target/inline-compare

Both engines run the same inert DOM setup and regex warmup, outside all measured windows. Each
process owns one runtime and one realm; compilation warmups do not execute the
input. Report the first execution separately because repeated library startup
can take different paths after globals have been installed. No pending jobs or
timers are drained: the measurement covers synchronous script evaluation only.
All temporary compilation handles/results are released within the window.
Offscript keeps the linked source/bytecode needed by its lazy functions.
The execute mode prepares and links each script before the timed window,
isolating execution (and result release) from preparation in both engines.
--prewarm-bytecode is a diagnostic control: Offscript executes the source once in a
disposable realm on the same engine, then measures a fresh realm. It warms the
bounded emitted-body cache and engine caches without installing source globals
in the measured realm. Priming does not open or toggle perf counter windows.
Use --modes run execute; this control is not a cold first-execution result.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import statistics
import subprocess


def fixtures(work, youtube):
    """Keep literal bytes of real inline0 fields; only repair the outer wrapper."""
    directory = work / "fixtures"
    directory.mkdir(exist_ok=True)
    result = {}

    def add(name, source):
        path = directory / name
        path.write_text(source)
        result[name] = path

    add("print.js", "print(0);\n")
    # The synthetic sources used by the preceding lane session.
    for name, count in (("inline-2k.js", 25), ("inline-5k.js", 60)):
        add(name, "var inlineConfig = {enabled: true, retries: 3};\n" + "".join(
            f"function inlineHandler{i}(value) {{ return value + {i} + inlineConfig.retries; }}\n"
            for i in range(count)) + "inlineHandler0(1);\n")
    for name in ("inline1.js", "spf.js", "scheduler.js", "network.js"):
        add(name, (youtube / name).read_text())
    source = (youtube / "inline0.js").read_text()
    at = source.index("ytcfg.set(") + len("ytcfg.set(")
    decoder = json.JSONDecoder()
    # Record raw spans of top-level JSON fields without decoding/re-encoding
    # the selected literal, preserving escaped strings and property order.
    fields = {}
    pos = at + 1
    while True:
        start = pos
        key, pos = decoder.raw_decode(source, pos)
        assert source[pos] == ":"
        _, pos = decoder.raw_decode(source, pos + 1)
        fields[key] = (start, pos)
        if source[pos] == "}":
            break
        assert source[pos] == ","
        pos += 1
    for key in ("INNERTUBE_CONTEXT", "PLAYER_CONFIG"):
        if key not in fields:
            continue
        start, end = fields[key]
        add("inline0-" + key.lower() + ".js", "ytcfg.set({" + source[start:end] + "});\n")
    tail = source.index('ytcfg.set("initialInnerWidth"')
    add("inline0-window.js", source[tail:source.index("\n", tail)] + "\n")
    setup = directory / "setup.js"
    # The shared regex engine is fixed engine work, matching tier0_prepare's
    # engine seed. Do not charge its first instantiation to one inline script.
    setup.write_text("/a/.test('a');\n" + (youtube / "dom-shim.js").read_text()
                     + "\nfunction setTimeout() { return 1; } function clearTimeout() {}\n"
                     + "function setInterval() { return 1; } function clearInterval() {}\n")
    manifest = {name: {"bytes": path.stat().st_size,
                       "sha256": hashlib.sha256(path.read_bytes()).hexdigest()}
                for name, path in result.items()}
    (work / "fixtures.json").write_text(json.dumps(manifest, indent=2) + "\n")
    return setup, result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--probe", type=Path, default=Path("target/test262/examples/tier0_inline"))
    parser.add_argument("--reference", type=Path, help="also interleave a baseline Offscript probe")
    parser.add_argument("--youtube", type=Path, default=Path("/data/ferro-agents/bench/youtube"))
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--cpu", default="15")
    parser.add_argument("--batches", type=int, default=9)
    parser.add_argument("--repeat", type=int, default=64)
    parser.add_argument("--warmup", type=int, default=3)
    parser.add_argument("--filter", default="")
    parser.add_argument("--modes", nargs="+", choices=("prepare", "run", "execute"),
                        default=["prepare", "run", "execute"])
    parser.add_argument("--fixtures-only", action="store_true")
    parser.add_argument("--prewarm-bytecode", action="store_true",
                        help="prime Offscript emitted bodies in a disposable realm before measuring a fresh realm")
    args = parser.parse_args()
    if args.prewarm_bytecode and "prepare" in args.modes:
        parser.error("--prewarm-bytecode requires --modes run and/or execute")
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    (work / "tmp").mkdir(exist_ok=True)
    setup, sources = fixtures(work, args.youtube)
    if args.fixtures_only:
        return
    probe = args.probe.resolve()
    binaries = {"offscript": probe, "quickjs": probe}
    if args.reference:
        binaries["reference"] = args.reference.resolve()
    env = dict(os.environ, TMPDIR=str(work / "tmp"), OFFSCRIPT_QUICK_UNITS="1",
               OFFSCRIPT_COMPILER_THREADS="1", RAYON_NUM_THREADS="1",
               OFFSCRIPT_CACHE_DIR=str(work / "cache"))
    env.pop("OFFSCRIPT_TIMINGS", None)
    env.pop("INLINE_PROFILE", None)  # Use the probe directly for diagnostic phase capture.
    env.pop("OFFSCRIPT_TIER_THRESHOLD", None)
    result = {"binaries": {label: str(path) for label, path in binaries.items()}, "cpu": args.cpu, "repeat": args.repeat,
              "batches": args.batches, "warmup": args.warmup, "prewarm_bytecode": args.prewarm_bytecode, "sources": {}}
    labels = ["reference", "offscript", "quickjs"] if args.reference else ["offscript", "quickjs"]
    columns = [(mode, "median_us") for mode in args.modes]
    columns += [(mode, "first_us") for mode in args.modes if mode != "prepare"]
    print("source bytes | " + " | ".join(f"{mode} {stat}"
          for mode, stat in columns) + "; order=" + "/".join(labels)
          + f"; prewarm_bytecode={args.prewarm_bytecode}", flush=True)
    for name, path in sources.items():
        if args.filter and args.filter not in name:
            continue
        rows = {mode: {engine: [] for engine in binaries}
                for mode in args.modes}
        for batch in range(args.batches):
            # Alternate the engine and mode orders; keep each process pinned.
            order = [(mode, engine) for mode in rows for engine in rows[mode]]
            if batch % 2:
                order.reverse()
            for mode, engine in order:
                command = ["taskset", "-c", args.cpu, str(binaries[engine]),
                           "offscript" if engine == "reference" else engine, mode,
                           str(args.repeat), str(args.warmup), str(setup), str(path)]
                if args.prewarm_bytecode and engine != "quickjs":
                    command.append("prewarm-bytecode")
                run = subprocess.run(command, env=env, text=True, capture_output=True)
                if run.returncode:
                    raise RuntimeError(f"{engine} {mode} {name}: {run.stderr[-2500:]}")
                sample = json.loads(run.stdout.splitlines()[-1])
                if args.prewarm_bytecode and engine != "quickjs" and sample.get("prewarm_bytecode") is not True:
                    raise RuntimeError(f"{engine} probe did not acknowledge bytecode prewarming")
                rows[mode][engine].append(sample)
        summary = {}
        for mode, engines in rows.items():
            summary[mode] = {}
            for engine, batches in engines.items():
                summary[mode][engine] = {
                    "median_us": statistics.median(t * 1e6 for b in batches for t in b["seconds"]),
                    "first_us": statistics.median(b["seconds"][0] * 1e6 for b in batches),
                    "batch_medians_us": [statistics.median(b["seconds"]) * 1e6 for b in batches],
                }
        result["sources"][name] = {"bytes": path.stat().st_size, "summary": summary, "raw": rows}
        (work / "results.json").write_text(json.dumps(result, indent=2) + "\n")
        values = ["/".join(f'{summary[m][label][s]:.2f}' for label in labels)
                  for m, s in columns]
        print(f'{name} {path.stat().st_size} | ' + " | ".join(values), flush=True)


if __name__ == "__main__":
    main()
