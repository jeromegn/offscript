"""Compare promoted HTTP handlers against the same binary with optimizations off."""

import argparse
import http.client
import json
import os
from pathlib import Path
import re
from statistics import median
import subprocess
import tempfile
import time

APP = Path(__file__).with_suffix(".mjs")
ROUTES = ("chain", "fields", "csv")
FLAGS = ("OFFSCRIPT_CHAIN_OPT", "OFFSCRIPT_SHAPE_OPT", "OFFSCRIPT_STRING_OPT")
MODES = {
    "off": ("0", "0", "0"),
    "default": (None, None, None),
    "late": ("0", "0", "0"),
    "chain": ("1", "0", "0"),
    "fields": ("0", "1", "0"),
    "all": ("1", "1", "1"),
}


def pinned(cpus, command):
    return ["taskset", "-c", cpus, *command] if cpus else command


def sample(args, mode, root, reference=None):
    env = os.environ.copy()
    env.pop("OFFSCRIPT_TEST262_CACHE_DIR", None)
    env["OFFSCRIPT_CACHE_DIR"] = str(root / "cache")
    if reference is None:
        command = [args.node, APP]
        pattern = rb"Ready on port (\d+)"
    else:
        # The chain pass also enables late binding. Isolate its contribution
        # and keep a parent shell's setting out of the other comparisons.
        env.pop("OFFSCRIPT_LATE_CALLS", None)
        if mode == "late":
            env["OFFSCRIPT_LATE_CALLS"] = "1"
        for key, value in zip(FLAGS, MODES[mode]):
            if value is None:
                env.pop(key, None)
            else:
                env[key] = value
        command = [args.binary, "serve", APP, "--listen", "127.0.0.1:0", "--workers", "1"]
        pattern = rb"Listening on http://127\.0\.0\.1:(\d+)"
    log = root / "server.log"
    with log.open("wb") as output:
        process = subprocess.Popen(pinned(args.server_cpus, command), env=env,
                                   stdout=output, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + 60
            while not (match := re.search(pattern, log.read_bytes())):
                if process.poll() is not None or time.monotonic() > deadline:
                    raise RuntimeError(log.read_text(errors="replace")[-2000:])
                time.sleep(0.02)
            port = int(match[1])
            conn = http.client.HTTPConnection("127.0.0.1", port, timeout=10)

            def read(route):
                conn.request("GET", "/" + route)
                response = conn.getresponse()
                body = response.read()
                if response.status != 200 or not body or (reference and body != reference[route]):
                    raise RuntimeError(f"{mode} /{route} returned {response.status} {body[:80]!r}")
                return body

            if reference is None:
                return {route: read(route) for route in ROUTES}
            for _ in range(560):
                for route in ROUTES:
                    read(route)
            results = {}
            for route in ROUTES:
                for seconds in (0.75, args.seconds):
                    load = [args.generator, f"http://127.0.0.1:{port}", "/" + route,
                            str(seconds), "12"]
                    row = json.loads(subprocess.check_output(pinned(args.client_cpus, load),
                                                             timeout=seconds + 30))
                read(route)
                results[route] = dict(rps=row["requests_per_second"], p99_ms=row["latency_ms"]["p99"])
            return results
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--generator", type=Path)
    parser.add_argument("--node", default="node")
    parser.add_argument("--server-cpus")
    parser.add_argument("--client-cpus")
    parser.add_argument("--seconds", default=2, type=float)
    parser.add_argument("--modes", nargs="+", choices=MODES, default=["off", "default", "all"])
    args = parser.parse_args()
    args.binary = args.binary.resolve()
    args.generator = (args.generator or args.binary.with_name("http-bench")).resolve()
    with tempfile.TemporaryDirectory() as directory:
        reference = sample(args, "node", Path(directory))
    results = {mode: [] for mode in args.modes}
    for mode in [*args.modes, *reversed(args.modes)]:
        with tempfile.TemporaryDirectory() as directory:
            results[mode].append(sample(args, mode, Path(directory), reference))
    medians = {
        mode: {route: {key: median(r[route][key] for r in rows) for key in ("rps", "p99_ms")}
               for route in ROUTES}
        for mode, rows in results.items()
    }
    print(json.dumps(dict(medians=medians, samples=results), indent=2))


if __name__ == "__main__":
    main()
