#!/usr/bin/env python3
"""Measure the first Intl call with warm JS code and cold/warm Intl native code."""

import argparse
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import tempfile

PROBES = {
    "decimal": 'new Intl.NumberFormat("en-US").format(1234.5)',
    "locale": 'new Intl.Locale("en-US").getWeekInfo().firstDay',
    "values": 'Intl.supportedValuesOf("currency")[0]',
    "displayNames": 'new Intl.DisplayNames("en",{type:"language"}).of("fr-CA")',
    "segmenter": 'new Intl.Segmenter("en").segment("Café").containing(1).segment',
    "duration": 'new Intl.DurationFormat("en",{style:"digital"}).format({hours:1,seconds:2})',
    "dateTime": 'new Intl.DateTimeFormat("en",{timeZone:"UTC"}).format(0)',
    "pluralRules": 'new Intl.PluralRules("en").select(2)',
    "collator": 'new Intl.Collator("en").compare("a","b")',
    "list": 'new Intl.ListFormat("en").format(["a","b","c"])',
    "relative": 'new Intl.RelativeTimeFormat("en").format(2,"day")',
    "mixed": '''[
      new Intl.NumberFormat("en-US").format(1234.5),
      new Intl.DateTimeFormat("en",{timeZone:"UTC"}).format(0),
      new Intl.PluralRules("en").select(2),new Intl.Collator("en").compare("a","b"),
      new Intl.ListFormat("en").format(["a","b","c"]),
      new Intl.RelativeTimeFormat("en").format(2,"day"),
      new Intl.Locale("en-US").getWeekInfo().firstDay,Intl.supportedValuesOf("currency")[0],
      new Intl.DisplayNames("en",{type:"language"}).of("fr-CA"),
      new Intl.Segmenter("en").segment("Café").containing(1).segment,
      new Intl.DurationFormat("en",{style:"digital"}).format({hours:1,seconds:2})
    ]''',
}


STRUCTURE_PROBES = {
    "decimalConstruct": 'typeof new Intl.NumberFormat("en-US")',
    "localeFactory": 'typeof Intl.Locale',
    "valuesFactory": 'typeof Intl.supportedValuesOf',
    "displayNamesFactory": 'typeof Intl.DisplayNames',
    "segmenterFactory": 'typeof Intl.Segmenter',
    "durationFactory": 'typeof Intl.DurationFormat',
    "computedMixed": re.sub(
        r"Intl\.(\w+)", lambda name: f'Intl["{name[1][:2]}" + "{name[1][2:]}"]',
        PROBES["mixed"],
    ),
}


def run(binary, script, env, cpu, measured):
    command = ["taskset", "-c", cpu] if cpu else []
    if measured:
        command += ["perf", "stat", "-x,", "-e", "instructions:u", "--"]
    command += [binary, "run", script]
    result = subprocess.run(command, env=env, text=True, capture_output=True, timeout=240)
    if result.returncode:
        raise RuntimeError(result.stdout + result.stderr)
    if not measured:
        return
    samples = result.stdout.splitlines()
    count = re.search(r"(?m)^(\d+),,instructions:u,", result.stderr)
    if not count or len(samples) != 2:
        raise RuntimeError(result.stdout + result.stderr)
    return {
        "ms": float(samples[0]), "instructions": int(count[1]), "output": samples[1],
        "diagnostics": [line for line in result.stderr.splitlines()
                        if line.startswith(("ferroscript", "[timings]"))],
    }


def summarize(samples):
    return {key: statistics.median(row[key] for row in samples)
            for key in ("ms", "instructions")}


def embedded_intl_names(index):
    if index is None:
        return []
    names = {
        name for key, files in json.loads(index.read_text()).items()
        if key.startswith("engine-Intl")
        for name in files
    }
    if not all(Path(name).name == name and name.startswith("runtime-package-")
               and name.endswith(".cwasm") for name in names):
        raise ValueError("invalid runtime package native file name")
    return sorted(names)


def evict_intl(cache, embedded_names):
    for entry in cache.rglob("runtime-engine-Intl*.cwasm"):
        entry.unlink()
    for name in embedded_names:
        (cache / "runtimes" / name).unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ferro", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--probes", default=",".join(PROBES))
    parser.add_argument("--repeats", type=int, default=5)
    parser.add_argument("--threads", default="1,default")
    parser.add_argument("--cpu", help="override process affinity for every thread setting")
    parser.add_argument("--breakdown", action="store_true")
    parser.add_argument("--warm-only", action="store_true",
                        help="sample cache hits without compiling between samples")
    parser.add_argument("--reference", type=Path)
    parser.add_argument("--precompiled-dir", type=Path)
    parser.add_argument("--embedded-index", type=Path,
                        help="producer index used to evict extracted Intl code between cold trials")
    args = parser.parse_args()
    embedded_names = embedded_intl_names(args.embedded_index)
    binaries = {"after": args.ferro.resolve()}
    if args.reference:
        binaries = {"before": args.reference.resolve(), **binaries}
    results = {}
    with tempfile.TemporaryDirectory(prefix="intl-first-use-") as temporary:
        directory = Path(temporary)
        for threads in args.threads.split(","):
            envs = {}
            for label in binaries:
                cache = directory / f"cache-{threads}-{label}"
                cache.mkdir(mode=0o700)
                env = {**os.environ, "FERROSCRIPT_CACHE_DIR": str(cache)}
                env.pop("FERROSCRIPT_PRECOMPILED_DIR", None)
                env.pop("FERROSCRIPT_ENGINES_DEBUG", None)
                env.pop("FERROSCRIPT_TIMINGS", None)
                env.pop("FERROSCRIPT_WASM_PHASES", None)
                if args.precompiled_dir and label == "after":
                    env["FERROSCRIPT_PRECOMPILED_DIR"] = str(args.precompiled_dir.resolve())
                if args.breakdown:
                    env["FERROSCRIPT_ENGINES_DEBUG"] = "1"
                    env["FERROSCRIPT_TIMINGS"] = "1"
                    env["FERROSCRIPT_WASM_PHASES"] = "1"
                env.pop("RAYON_NUM_THREADS", None)
                if threads != "default":
                    env["RAYON_NUM_THREADS"] = threads
                envs[label] = env
            cpu = args.cpu or ("2" if threads == "1" else None)
            results[threads] = {label: {} for label in binaries}
            probes = {**PROBES, **STRUCTURE_PROBES}
            scripts = [(name, probes[name]) for name in args.probes.split(",")]
            for name, probe in [("control", '"control"'), *scripts]:
                script = directory / (name + ".js")
                script.write_text(
                    "const start=performance.now();\n"
                    f"const output={probe};\n"
                    "const elapsed=performance.now()-start;\n"
                    "print(elapsed);print(JSON.stringify(output));\n"
                )
                modes = ("warm",) if args.warm_only else ("cold", "warm")
                samples = {label: {mode: [] for mode in modes} for label in binaries}
                for label, binary in binaries.items():
                    run(binary, script, envs[label], cpu, False)
                for i in range(args.repeats):
                    for label in (binaries if i % 2 == 0 else reversed(binaries)):
                        env = envs[label]
                        if not args.warm_only:
                            evict_intl(Path(env["FERROSCRIPT_CACHE_DIR"]), embedded_names)
                        for mode in samples[label]:
                            samples[label][mode].append(run(binaries[label], script, env, cpu, True))
                        if not args.warm_only:
                            assert samples[label]["cold"][-1]["output"] == samples[label]["warm"][-1]["output"]
                assert len({runs["warm"][-1]["output"] for runs in samples.values()}) == 1
                for label, runs in samples.items():
                    row = {key: summarize(values) for key, values in runs.items()}
                    row["samples"] = runs
                    if name != "control":
                        control = results[threads][label]["control"]
                        for mode in runs:
                            row[mode]["instructions_over_control"] = (
                                row[mode]["instructions"] - control[mode]["instructions"]
                            )
                    results[threads][label][name] = row
                    print(threads, label, name, *(row[mode] for mode in modes), flush=True)
                if args.reference:
                    report = results
                else:
                    report = {t: rows["after"] for t, rows in results.items()}
                args.out.write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
