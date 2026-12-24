"""Compare the same tiering binary with and without speculative regions."""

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


def measure(binary, enabled):
    with tempfile.TemporaryDirectory() as root:
        env = dict(os.environ, OFFSCRIPT_CACHE_DIR=root,
                   OFFSCRIPT_SPECULATE=str(int(enabled)), OFFSCRIPT_TIER_THRESHOLD="8",
                   OFFSCRIPT_SPEC_STATS="1", OFFSCRIPT_TIER_STATS="1")
        env.pop("OFFSCRIPT_TEST262_CACHE_DIR", None)
        log = Path(root) / "server.log"
        command = [binary, "serve", Path(__file__).with_suffix(".js"),
                   "--listen", "127.0.0.1:0", "--workers", "1"]
        with log.open("wb") as output:
            process = subprocess.Popen(command, env=env, stdout=output, stderr=output)
            try:
                deadline = time.monotonic() + 60
                while not (match := re.search(rb"Listening on http://127\.0\.0\.1:(\d+)", log.read_bytes())):
                    if process.poll() is not None or time.monotonic() > deadline:
                        raise RuntimeError(log.read_text()[-2000:])
                    time.sleep(0.05)
                conn = http.client.HTTPConnection("127.0.0.1", int(match[1]), timeout=15)
                try:
                    samples = exercise(conn)
                finally:
                    conn.close()
            finally:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
        trace = log.read_text()
        if "offscript-tier-up: failed" in trace:
            raise RuntimeError("promotion failed")
        bodies = re.findall(r"^offscript-speculate: \d+ (\S+)", trace, re.M)
        if enabled and not all(any(b.startswith(name + "-") for b in bodies)
                               for name in ("apply", "transform")):
            raise RuntimeError(f"missing specialization in {bodies}")
        if any(b.startswith("scale-") for b in bodies):
            raise RuntimeError("the single-operation control should stay ordinary")
        return {"enabled": enabled, "bodies": bodies, "ns_per_iteration": samples}


def exercise(conn):
    routes = {"/scale": b"399980000", "/call": b"600010000", "/point": b"2199950000"}

    def batch(route, count):
        start = time.perf_counter_ns()
        for _ in range(count):
            conn.request("GET", route)
            response = conn.getresponse()
            body = response.read()
            if response.status != 200 or body != routes[route]:
                raise RuntimeError((route, response.status, body[:120]))
        return (time.perf_counter_ns() - start) / (count * 20000)

    # Warm the callee first. Let the worker finish all three promotions
    # before timing even the control, then rotate the measurement order.
    for route in routes:
        batch(route, 40)
        time.sleep(0.4)
        batch(route, 24)
    results = {route: [] for route in routes}
    order = list(routes)
    for _ in range(9):
        for route in order:
            results[route].append(batch(route, 24))
        order = order[1:] + order[:1]
    return results


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    runs = [measure(args.binary.resolve(), enabled) for enabled in (False, True, True, False)]
    print(json.dumps({"runs": runs, "median_ns_per_iteration": {
        key: {route: median(sample for run in runs if run["enabled"] == enabled
                            for sample in run["ns_per_iteration"][route])
              for route in runs[0]["ns_per_iteration"]}
        for key, enabled in (("ordinary", False), ("specialized", True))
    }}, indent=2))
