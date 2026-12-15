#!/usr/bin/env python3
"""Compare all 17 Zoo/Octane scores using exact Zoo reference binaries.

Downloads, prepared scripts, private caches and raw results stay under target/.
No compilation is removed from timed fresh-process runs; the scores themselves
are the unmodified Octane harness's throughput/latency scores, not process time.
"""
from __future__ import annotations

import argparse
from contextlib import ExitStack
from datetime import datetime, timezone
import fcntl
import errno
import hashlib
import importlib.util
import json
import math
import os
from pathlib import Path
import platform
import re
import shutil
import signal
import statistics
import subprocess
import tarfile
import time
import urllib.request

ROOT = Path(__file__).resolve().parent.parent
# Shared bench inputs, probes and tools; override with $OFFSCRIPT_AGENT_ROOT.
AGENT_ROOT = Path(os.environ.get('OFFSCRIPT_AGENT_ROOT') or '/data/ferro-agents')
CACHE = ROOT / "target/bench/zoo"
# Reuse the existing vendored benchmark pin and checksum implementation.
_spec = importlib.util.spec_from_file_location("zoo_generalization", ROOT / "scripts/bench-zoo-generalization.py")
_general = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_general)
REVISION, sha = _general.REVISION, _general.sha
VENDORED = ["Richards", "DeltaBlue", "Crypto", "RayTrace", "NavierStokes", "Splay"]
EXTRA = {
    "earley-boyer": ("EarleyBoyer", "5af40115948d48fdc30d404708bcfabe41437af1a66c9714cedc8b017ca56272"),
    "regexp": ("RegExp", "e369ccb1bc95519c847c32b0cf0a66ccd82a055280dfed2b48678e1c1f8cff2f"),
    "pdfjs": ("PdfJS", "f8a4ad16ccd53959b4fc807991afe2d3c5c190cc38d5f3a2725d4ba9bd478807"),
    "mandreel": ("Mandreel", "e44d4c50d11448f4d8a0ec624e8915a93b8449f094fd9da9ce7b319ba7aa465a"),
    "gbemu": ("Gameboy", "2aa896e17ae5ae324bdf65d0bf5077f5322f2f32a0cd5314191a7544c3476f86"),
    "code-load": ("CodeLoad", "e9a0668fd13eb20d9303587f92f6d7d350125726f323a936ba2e0953a29ff430"),
    "box2d": ("Box2D", "5861c95848d670f97d4c4e32e71c43f8abf8a5b9bca29f9b6854166b25fa6211"),
    "zlib": ("zlib", "661926572b2fdff05c66039ab9726c22d6f67a092fa4ea68c7df5cb112d7fb2e"),
    "typescript": ("Typescript", "63828b58ce93751cf9ce4d49d0ccebb8c3310228f81b08a8c1b667d875033918"),
}
ORDER = ["richards", "deltablue", "crypto", "raytrace", "earley-boyer", "regexp", "splay",
         "navier-stokes", "pdfjs", "mandreel", "gbemu", "code-load", "box2d", "zlib", "typescript"]
SOURCES = {key: {**_general.BENCHMARKS, **EXTRA}[key] for key in ORDER}
SCORES = [label for key, (name, _) in SOURCES.items()
          for label in ([name, name + "Latency"] if key in ("splay", "mandreel") else [name])]
ZOO_ARCHIVE_SHA = "1cd3d8c3ebe9825b58ef840aeb899790945af1c432f0eb8c323acc2bb0ddaad8"
PRELUDE_SHA = "c51c097526a3c2768d99f3ad4124a4999051ed1786a66a69b46a61c67b088a75"
RELEASE = "20260303"
RECIPE_REVISION = "056b628e1ab0ba8d7fcd112023b0c7c2407461fa"
REFERENCES = {
    "quickjs-ng": {
        "package": "quickjs-ng", "binary": "quickjs-ng", "engine": "quickjs-ng", "variant": None,
        "revision": "610f849f1090e548c126516ae23dd3edc24c4cb5", "flags": ["--script"],
        "archive_sha256": "37ade6c6245ed1bc0f01e1c816764b864cc6d2fa05d9cb6ec5176fa2e28d85b7",
        "binary_sha256": "5cf4a19adfe25e85072f1f52b495415c742e0932ea66835e236c4e15f0d4eda7",
    },
    "hermes-v1": {
        "package": "hermes-v1", "binary": "hermes-v1", "engine": "hermes-v1", "variant": None,
        "revision": "b616636cbba0047aa77d417858ebb07b83000329", "flags": ["-O", "-w"],
        "archive_sha256": "bf7b36d915c6d32414073400051a674fc65ee73ad7f18243a9ed44d1373af95e",
        "binary_sha256": "658c59ea38b303eb28499fd58c87026505b165197dae9bdb0468245b62744e13",
    },
    "v8-jitless": {
        "package": "v8", "binary": "v8_jitless", "engine": "v8", "variant": "jitless",
        "revision": "7b1520bec222a4e10a330c181e814e3a6a293846", "flags": ["--jitless"],
        "archive_sha256": "dd97dace84c40719a9a04d2bed8ddfc3e65326e401c23db6d95f4d31d96d2767",
        "binary_sha256": "2b0f3c8d6acd68f2b605e306792ffa4590013be139d6ca1a0dbfaca091eff1f2",
    },
}
OFFSCRIPT = ["offscript-default-cold", "offscript-default-warm", "offscript-tiered-cold", "offscript-tiered-warm"]
PUBLISHED_URL = "https://zoo.js.org/engines.json"
NUMBER = r"(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?"


def write_json(path, value):
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps(value, indent=2) + "\n")
    temporary.replace(path)


def download(url, digest, destination):
    if destination.exists() and sha(destination) == digest:
        return destination
    destination.parent.mkdir(parents=True, exist_ok=True)
    partial = destination.with_suffix(".part")
    try:
        with urllib.request.urlopen(url, timeout=120) as response, partial.open("wb") as output:
            shutil.copyfileobj(response, output)
        actual = sha(partial)
        if actual != digest:
            raise ValueError(f"{url}: SHA-256 {actual}, expected {digest}")
        partial.replace(destination)
    finally:
        partial.unlink(missing_ok=True)
    return destination


def unpack(archive, destination, zstd=False):
    destination.mkdir(parents=True, exist_ok=True)
    # tarfile's data filter rejects links escaping the destination. Python 3.11+
    # is required; zstd is external so this also works before Python 3.14.
    if zstd:
        process = subprocess.Popen(["zstd", "-dc", str(archive)], stdout=subprocess.PIPE)
        try:
            with tarfile.open(fileobj=process.stdout, mode="r|") as tar:
                tar.extractall(destination, filter="data")
        finally:
            process.stdout.close()
            code = process.wait()
        if code:
            raise RuntimeError(f"zstd failed: {archive}")
    else:
        with tarfile.open(archive) as tar:
            tar.extractall(destination, filter="data")


def libraries(binary):
    """Resolve missing dependencies on Nix without changing exact Zoo binaries."""
    paths = []
    env = dict(os.environ)
    loaded = subprocess.run(["ldd", str(binary)], text=True, capture_output=True)
    missing = re.findall(r"^\s*(\S+) => not found", loaded.stdout, re.M)
    for name in missing:
        candidates = sorted(Path("/nix/store").glob("*/lib/" + name))
        # Hermes was built with GCC 16. Avoid selecting an older libstdc++.
        if name == "libstdc++.so.6":
            candidates.sort(key=lambda p: ("gcc-16" not in str(p), str(p)))
        if candidates:
            paths.append(str(candidates[0].parent))
    if paths:
        env["LD_LIBRARY_PATH"] = ":".join(dict.fromkeys(p for p in paths + [env.get("LD_LIBRARY_PATH", "")] if p))
    # Dependencies of newly found libraries can need their own search path.
    for _ in range(3):
        loaded = subprocess.run(["ldd", str(binary)], env=env, text=True, capture_output=True)
        missing = re.findall(r"^\s*(\S+) => not found", loaded.stdout, re.M)
        if not missing:
            break
        for name in missing:
            candidates = sorted(Path("/nix/store").glob("*/lib/" + name))
            if candidates:
                paths.append(str(candidates[0].parent))
        env["LD_LIBRARY_PATH"] = ":".join(dict.fromkeys(p for p in paths + [os.environ.get("LD_LIBRARY_PATH", "")] if p))
    return {"LD_LIBRARY_PATH": env["LD_LIBRARY_PATH"]} if "LD_LIBRARY_PATH" in env else {}


def tools(args):
    cache = args.cache.resolve()
    if platform.machine() not in ("x86_64", "amd64") or platform.system() != "Linux":
        raise RuntimeError("Pinned Zoo release tools require Linux amd64")
    archive = download(f"https://codeload.github.com/ivankra/javascript-zoo/tar.gz/{REVISION}",
                       ZOO_ARCHIVE_SHA, cache / "cache" / "zoo-sources.tar.gz")
    upstream = cache / "upstream" / f"javascript-zoo-{REVISION}"
    if not upstream.exists():
        unpack(archive, upstream.parent)
    for name, (_, digest) in SOURCES.items():
        source = source_path(cache, name)
        if sha(source) != digest:
            raise ValueError(f"Changed benchmark source: {source}")
    manifest = {"zoo_revision": REVISION, "recipe_revision": RECIPE_REVISION, "engines": {}}
    for name, spec in REFERENCES.items():
        package = spec["package"]
        archive = download(f"https://github.com/ivankra/javascript-zoo/releases/download/{RELEASE}/{package}.amd64.tar.zst",
                           spec["archive_sha256"], cache / "cache" / f"{package}.amd64.tar.zst")
        directory = cache / "tools" / package
        binary = directory / spec["binary"]
        if not binary.exists() or sha(binary) != spec["binary_sha256"]:
            unpack(archive, directory, zstd=True)
        if sha(binary) != spec["binary_sha256"]:
            raise ValueError(f"Changed reference binary: {binary}")
        metadata = json.loads(binary.with_suffix(".json").read_text())
        if metadata["revision"] != spec["revision"] or metadata.get("variant") != spec["variant"]:
            raise ValueError(f"Wrong build metadata: {binary}")
        env = libraries(binary)
        smoke_path = cache / "smoke.js"
        smoke_path.write_text("print(42);\n")
        smoke = subprocess.run([str(binary), *spec["flags"], str(smoke_path)],
                               env={**os.environ, **env}, text=True, capture_output=True, timeout=30)
        if smoke.returncode or smoke.stdout.strip() != "42":
            raise RuntimeError(f"{name} cannot run: {smoke.stderr[-2000:]}")
        manifest["engines"][name] = {**spec, "command": [str(binary), *spec["flags"]],
                                    "metadata": metadata, "environment": env,
                                    "ldd": subprocess.run(["ldd", str(binary)], env={**os.environ, **env},
                                                          capture_output=True, text=True).stdout}
        print(f"{name}: exact published binary {spec['binary_sha256'][:12]}", flush=True)
    write_json(cache / "tools.json", manifest)


def source_path(cache, name):
    if name in _general.BENCHMARKS:
        return ROOT / "vendor/javascript-zoo/bench" / (name + ".js")
    return cache / "upstream" / f"javascript-zoo-{REVISION}" / "bench" / (name + ".js")


def prepare(cache, destination, names):
    # bench/bench.py apply_transforms applies named transforms and then preludes.
    # None of these three engines require octal/hex transforms. The March
    # recipes use PRINT_PF for all three: now harness/prelude-print.js, byte-for-
    # byte equivalent after stripping indentation. Test262 $262/agent preludes
    # from the newer harness are unrelated to a plain benchmark shell.
    upstream = cache / "upstream" / f"javascript-zoo-{REVISION}"
    prelude_path = upstream / "harness/prelude-print.js"
    if sha(prelude_path) != PRELUDE_SHA:
        raise ValueError(f"Changed benchmark prelude: {prelude_path}")
    prelude = prelude_path.read_text().strip()
    prepared = {}
    for name in names:
        source = source_path(cache, name)
        digest = sha(source)
        if digest != SOURCES[name][1]:
            raise ValueError(f"Changed benchmark source: {source}")
        path = destination / (name + ".js")
        with path.open("w") as output, source.open() as original:
            output.write(prelude + "\n")
            shutil.copyfileobj(original, output)
        prepared[name] = {"path": str(path), "source_sha256": digest, "prepared_sha256": sha(path),
                          "transforms": [], "prelude_sha256": hashlib.sha256(prelude.encode()).hexdigest()}
    return prepared


def published(data):
    selected = {}
    for name, spec in REFERENCES.items():
        engine = next(e for e in data if e["id"] == spec["engine"])
        matches = [b for b in engine["bench"] if b.get("arch") == "amd64"
                   and ("variant" not in b if spec["variant"] is None else b.get("variant") == spec["variant"])
                   and b.get("revision") == spec["revision"]]
        if len(matches) != 1:
            raise ValueError(f"Published data no longer has exactly one pinned amd64 entry: {name}")
        if matches[0].get("binary_sha256") != spec["binary_sha256"]:
            raise ValueError(f"Published {name} binary differs from pinned tools")
        if any(not isinstance(matches[0].get(k), (int, float)) or
               not math.isfinite(matches[0][k]) or matches[0][k] <= 0 for k in SCORES):
            raise ValueError(f"Published {name} has missing/non-positive scores")
        selected[name] = matches[0]
    return selected


def parse_scores(output, expected):
    scores, errors = {}, []
    for key in expected:
        lines = re.findall(r"^" + re.escape(key) + r":\s*(.*?)\s*$", output, re.M)
        if len(lines) != 1 or not re.fullmatch(NUMBER, lines[0]):
            errors.append(f"{key}: {lines[-1] if lines else 'missing score'}")
            continue
        value = float(lines[0])
        if not math.isfinite(value) or value <= 0:
            errors.append(f"{key}: non-positive/non-finite score {value}")
        else:
            scores[key] = value
    return scores, errors


def execute(command, env, log, timeout, cpu):
    start = time.monotonic()
    with log.with_suffix(".stdout").open("wb") as out, log.with_suffix(".stderr").open("wb") as err:
        process = subprocess.Popen(["taskset", "-c", str(cpu), *command], env=env, stdout=out, stderr=err,
                                   cwd=log.parent, start_new_session=True)
        timed_out = False
        try:
            code = process.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            timed_out = True
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            code = process.wait()
        except BaseException:
            # An interrupted harness must not release its CPU lock while its
            # isolated engine process continues running in the background.
            if process.poll() is None:
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
            process.wait()
            raise
    return {"command": command, "exit_code": code, "timeout": timed_out,
            "wall_seconds": time.monotonic() - start, "load": list(os.getloadavg()),
            "stdout": str(log.with_suffix(".stdout")), "stderr": str(log.with_suffix(".stderr"))}


def seed_cache(seed, destination):
    store = destination / "runtimes"
    store.mkdir(parents=True, exist_ok=True, mode=0o700)
    store.chmod(0o700)
    for path in (seed / "runtimes").iterdir():
        if path.name.startswith("runtime-") and path.is_file():
            try:
                os.link(path, store / path.name)
            except OSError as error:
                if error.errno != errno.EXDEV:
                    raise
                shutil.copy2(path, store / path.name)


def clear_units(cache):
    # Every non-runtime artifact is removed; no assumptions about unit format.
    for path in cache.iterdir():
        if path.name != "runtimes":
            shutil.rmtree(path) if path.is_dir() else path.unlink()
    for path in (cache / "runtimes").iterdir():
        if not path.name.startswith("runtime-"):
            shutil.rmtree(path) if path.is_dir() else path.unlink()


def cache_inventory(cache):
    names = [p.name for p in (cache / "runtimes").iterdir()]
    return {"runtime_artifacts": sum(n.startswith("runtime-") for n in names),
            "script_artifacts": sum(not n.startswith("runtime-") for n in names)
            + sum(p.name != "runtimes" for p in cache.iterdir())}


def measurement_locks(cache, cpu, custom=None):
    if custom:
        return [Path(custom)]
    shared = AGENT_ROOT
    if shared.is_dir():
        # Both paths have been used by measurement lanes; lock both so an older
        # recipe cannot measure simultaneously on this CPU.
        return [shared / f".measure-cpu-{cpu}.lock", shared / "tools" / f".measure-cpu-{cpu}.lock"]
    return [cache / f".measure-cpu-{cpu}.lock"]


def run(args):
    cache, output, cli = args.cache.resolve(), args.output.resolve(), args.cli.resolve()
    if args.cpu not in os.sched_getaffinity(0):
        raise ValueError(f"CPU {args.cpu} is outside this process's allowed affinity")
    if output.exists():
        raise ValueError("Use a new --output directory to preserve prior measurements")
    manifest = json.loads((cache / "tools.json").read_text())
    for name, spec in REFERENCES.items():
        command = manifest["engines"][name]["command"]
        if sha(Path(command[0])) != spec["binary_sha256"] or command[1:] != spec["flags"]:
            raise ValueError(f"Changed tool command: {name}; rerun tools")
    output.mkdir(parents=True)
    # Fetch at run time, then freeze the exact snapshot for reproducible reports.
    with urllib.request.urlopen(PUBLISHED_URL, timeout=120) as response:
        snapshot = response.read()
    (output / "engines.json").write_bytes(snapshot)
    pub = published(json.loads(snapshot))
    scripts_dir = output / "scripts"
    scripts_dir.mkdir()
    prepared = prepare(cache, scripts_dir, args.benchmarks)
    engines = [*REFERENCES, *OFFSCRIPT] if args.engines is None else args.engines
    result = {"schema": 1, "started": datetime.now(timezone.utc).isoformat(), "complete": False,
              "cpu": args.cpu, "repetitions": args.repetitions, "timeout_seconds": args.timeout,
              "host": platform.platform(), "cpu_model": cpu_model(), "load_start": list(os.getloadavg()),
              "uptime_start": subprocess.check_output(["uptime"], text=True).strip(),
              "git_head": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
              "cli": str(cli), "cli_sha256": sha(cli), "reference_tools": manifest,
              "published_url": PUBLISHED_URL, "published_sha256": sha(output / "engines.json"),
              "published": pub, "sources": prepared, "engines": engines, "runs": [],
              "protocol": "original Octane scores; fresh process; cold=runtime present, script cache empty; "
                          "warm=script primed in a separate process; rotated engine order; stop a pair after first failure"}
    save = lambda: write_json(output / "results.json", result)
    save()
    with ExitStack() as stack:
        for path in sorted(measurement_locks(cache, args.cpu, args.lock_file)):
            path.parent.mkdir(parents=True, exist_ok=True)
            lock = stack.enter_context(path.open("a"))
            print(f"Waiting for measurement lock {path}", flush=True)
            fcntl.flock(lock, fcntl.LOCK_EX)
        result["load_locked"] = list(os.getloadavg())
        seed = output / "runtime-seed"
        tiny = scripts_dir / "seed.js"
        tiny.write_text("print(0);\n")
        offscript_env = {**os.environ, "OFFSCRIPT_CACHE_DIR": str(seed)}
        # Remove tuning inherited from a developer shell. Record the environment
        # below; default and --tiered must mean the shipping defaults.
        for key in list(offscript_env):
            if key.startswith("OFFSCRIPT_") and key != "OFFSCRIPT_CACHE_DIR":
                del offscript_env[key]
        result["offscript_environment"] = {k: v for k, v in offscript_env.items() if k.startswith("OFFSCRIPT_")}
        if any(e in OFFSCRIPT for e in engines):
            for mode in ([], ["--tiered"]):
                priming = execute([str(cli), "run", *mode, str(tiny)], offscript_env,
                                  output / ("seed-tiered" if mode else "seed-default"), args.timeout, args.cpu)
                if priming["exit_code"]:
                    raise RuntimeError(f"Runtime priming failed; see {priming['stderr']}")
            if not list((seed / "runtimes").glob("runtime-*.cwasm")):
                raise RuntimeError("Priming did not create the precompiled runtime")
        for name in args.benchmarks:
            expected = [SOURCES[name][0]] + ([SOURCES[name][0] + "Latency"] if name in ("splay", "mandreel") else [])
            directory = output / name
            directory.mkdir()
            caches = {}
            for engine in engines:
                if engine in OFFSCRIPT:
                    private = directory / engine
                    seed_cache(seed, private)
                    caches[engine] = private
            failed, primed = set(), set()
            for repetition in range(args.repetitions):
                rotated = engines[repetition % len(engines):] + engines[:repetition % len(engines)]
                for engine in rotated:
                    if engine in failed:
                        continue
                    env = dict(os.environ)
                    if engine in OFFSCRIPT:
                        command = [str(cli), "run", *(["--tiered"] if "tiered" in engine else []), prepared[name]["path"]]
                        env = {**offscript_env, "OFFSCRIPT_CACHE_DIR": str(caches[engine])}
                        if engine.endswith("cold"):
                            clear_units(caches[engine])
                        elif engine not in primed:
                            prime = execute(command, env, directory / (engine + "-prime"), args.timeout, args.cpu)
                            prime["scores"], prime["errors"] = parse_scores(Path(prime["stdout"]).read_text(errors="replace"), expected)
                            if not cache_inventory(caches[engine])["script_artifacts"]:
                                prime["errors"].append("warm priming did not populate the script cache")
                            if prime["exit_code"] or prime["errors"]:
                                prime.update(engine=engine, benchmark=name, repetition=None, phase="warm-prime")
                                if prime["exit_code"]:
                                    prime["errors"].append("priming timed out" if prime["timeout"] else f"priming exit {prime['exit_code']}")
                                prime["error_tail"] = Path(prime["stderr"]).read_text(errors="replace")[-3000:]
                                result["runs"].append(prime)
                                failed.add(engine)
                                save()
                                print(f"{name}/{engine}: FAIL in warm priming", flush=True)
                                continue
                            primed.add(engine)
                    else:
                        tool = manifest["engines"][engine]
                        command = [*tool["command"], prepared[name]["path"]]
                        env.update(tool["environment"])
                    inventory = cache_inventory(caches[engine]) if engine in OFFSCRIPT else None
                    if engine.endswith("cold") and inventory["script_artifacts"]:
                        raise RuntimeError("Cold script cache is not empty")
                    sample = execute(command, env, directory / f"{engine}-{repetition}", args.timeout, args.cpu)
                    sample.update(engine=engine, benchmark=name, repetition=repetition, phase="measurement")
                    if inventory is not None:
                        sample["cache_before"] = inventory
                    sample["scores"], sample["errors"] = parse_scores(Path(sample["stdout"]).read_text(errors="replace"), expected)
                    if sample["exit_code"]:
                        sample["errors"].append("timeout" if sample["timeout"] else f"exit {sample['exit_code']}")
                    if sample["errors"]:
                        sample["error_tail"] = Path(sample["stderr"]).read_text(errors="replace")[-3000:]
                        failed.add(engine)
                    result["runs"].append(sample)
                    save()
                    print(f"{name}/{engine} {repetition + 1}/{args.repetitions}: "
                          + ("FAIL " + "; ".join(sample["errors"]) if sample["errors"] else str(sample["scores"])), flush=True)
            # Caches are bounded by one benchmark, not retained for the corpus.
            for private in caches.values():
                shutil.rmtree(private)
        shutil.rmtree(seed, ignore_errors=True)
    result.update(complete=True, finished=datetime.now(timezone.utc).isoformat(), load_end=list(os.getloadavg()))
    save()
    report_data(result)


def cpu_model():
    for line in Path("/proc/cpuinfo").read_text().splitlines():
        if line.startswith("model name"):
            return line.split(":", 1)[1].strip()
    return platform.processor()


def medians(result):
    values = {engine: {} for engine in result["engines"]}
    for engine in values:
        for score in SCORES:
            samples = [r for r in result["runs"] if r["engine"] == engine and score in r.get("scores", {})
                       and r.get("phase") == "measurement" and not r["errors"]]
            failed = any(r["engine"] == engine and r["errors"] and
                         score in expected_scores(r["benchmark"]) for r in result["runs"])
            if len(samples) == result["repetitions"] and not failed:
                values[engine][score] = statistics.median(r["scores"][score] for r in samples)
    return values


def expected_scores(name):
    label = SOURCES[name][0]
    return [label, label + "Latency"] if name in ("splay", "mandreel") else [label]


def geomean(values, keys):
    # Missing scores invalidate the requested mean; never silently shrink it.
    if any(not values.get(k) or not math.isfinite(values[k]) for k in keys):
        return None
    return math.exp(statistics.mean(math.log(values[k]) for k in keys))


def fmt(value):
    return "N/A" if value is None else f"{value:.3g}"


def estimates(local, pub, engine):
    qjs = local.get("quickjs-ng", {})
    return {key: pub["quickjs-ng"][key] * value / qjs[key]
            for key, value in local.get(engine, {}).items() if key in qjs and key in pub["quickjs-ng"]}


def report_data(result):
    local, pub = medians(result), result["published"]
    print(f"\nHost: {result['cpu_model']}; CPU {result['cpu']}; {result['uptime_start']}")
    print(f"Complete: {result['complete']}; {result['repetitions']} repetitions; median harness scores.")
    print(f"Offscript release CLI: {result['cli']}; SHA-256 {result['cli_sha256']}")
    for engine, tool in result["reference_tools"]["engines"].items():
        metadata = tool["metadata"]
        print(f"{engine}: {metadata.get('version') or 'Hermes V1'}; revision {tool['revision']}; "
              f"{metadata.get('cc', 'unknown compiler')}")
    print("Cold: precompiled runtime present, script cache empty; warm: separately primed script cache.")
    print("N/A means missing, failed or incomplete measurements; means never omit missing scores.")
    print("\nReference cells: published / local / local-to-QuickJS ratio")
    print("| Benchmark | QuickJS-NG | Hermes V1 | V8 jitless |\n|---|---:|---:|---:|")
    for key in SCORES:
        cells = []
        qjs = local.get("quickjs-ng", {}).get(key)
        for engine in REFERENCES:
            value = local.get(engine, {}).get(key)
            cells.append(f"{fmt(pub[engine].get(key))} / {fmt(value)} / {fmt(value / qjs if value and qjs else None)}")
        print(f"| {key} | " + " | ".join(cells) + " |")
    for engine in OFFSCRIPT:
        if engine not in local:
            continue
        estimate = estimates(local, pub, engine)
        print(f"\n{engine}: local / local-to-QuickJS / estimated Zoo score")
        print("| Benchmark | Local | Ratio | Estimate |\n|---|---:|---:|---:|")
        for key in SCORES:
            value, qjs = local[engine].get(key), local.get("quickjs-ng", {}).get(key)
            print(f"| {key} | {fmt(value)} | {fmt(value / qjs if value and qjs else None)} | {fmt(estimate.get(key))} |")
        for title, keys in (("all 17", SCORES), ("vendored 6 (no latency)", VENDORED)):
            print(f"Geomean {title}: local={fmt(geomean(local[engine], keys))}; "
                  f"estimated={fmt(geomean(estimate, keys))}; completed {sum(k in estimate for k in keys)}/{len(keys)}")
    print("\nValidation error = (local engine/QuickJS) / (published engine/QuickJS) - 1.")
    print("| Benchmark | Hermes V1 error | V8 jitless error |\n|---|---:|---:|")
    errors = {engine: {} for engine in ("hermes-v1", "v8-jitless")}
    for key in SCORES:
        cells = []
        qjs = local.get("quickjs-ng", {}).get(key)
        for engine in errors:
            value = local.get(engine, {}).get(key)
            error = (value / qjs) / (pub[engine][key] / pub["quickjs-ng"][key]) - 1 if value and qjs else None
            if error is not None:
                errors[engine][key] = error
            cells.append("N/A" if error is None else f"{100 * error:+.1f}%")
        print(f"| {key} | " + " | ".join(cells) + " |")
    for engine, error in errors.items():
        if error:
            print(f"{engine}: median absolute error {100 * statistics.median(abs(x) for x in error.values()):.1f}%; "
                  f"max {100 * max(abs(x) for x in error.values()):.1f}%; validated {len(error)}/17")
    for engine in REFERENCES:
        for title, keys in (("all 17", SCORES), ("vendored 6", VENDORED)):
            print(f"{engine} geomean {title}: published={fmt(geomean(pub[engine], keys))}, "
                  f"local={fmt(geomean(local.get(engine, {}), keys))}")
    failures = [r for r in result["runs"] if r["errors"]]
    if failures:
        print("\nFailures (retained; no reduced-set geometric mean):")
        for sample in failures:
            tail = sample.get("error_tail", "").strip().splitlines()
            print(f"- {sample['benchmark']}/{sample['engine']}: {'; '.join(sample['errors'])}; "
                  f"{tail[-1] if tail else ''} [stderr: {sample['stderr']}]")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache", type=Path, default=CACHE)
    commands = parser.add_subparsers(dest="subcommand", required=True)
    commands.add_parser("tools", help="fetch checksummed exact Zoo Linux amd64 release tools and sources")
    measure = commands.add_parser("run", help="serial, interleaved, fresh-process measurements")
    measure.add_argument("--cli", type=Path, default=ROOT / "target/release/offscript")
    measure.add_argument("--cpu", type=int, default=15)
    measure.add_argument("--lock-file", help="override measurement lock on another host")
    measure.add_argument("--repetitions", type=int, choices=range(3, 6), default=3)
    measure.add_argument("--timeout", type=float, default=1800,
                         help="per-process seconds (Zoo's default: 1800); failures are retained")
    measure.add_argument("--benchmarks", nargs="+", choices=ORDER, default=ORDER)
    measure.add_argument("--engines", nargs="+", choices=[*REFERENCES, *OFFSCRIPT])
    measure.add_argument("--output", type=Path, required=True)
    show = commands.add_parser("report", help="report a frozen results.json without refetching published data")
    show.add_argument("results", type=Path)
    args = parser.parse_args()
    if args.subcommand == "tools":
        tools(args)
    elif args.subcommand == "run":
        if args.timeout <= 0:
            parser.error("--timeout must be positive")
        run(args)
    else:
        report_data(json.loads(args.results.read_text()))


if __name__ == "__main__":
    main()
