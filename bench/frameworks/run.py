#!/usr/bin/env python3
"""Measure the same production build under Offscript and Node.js, sequentially."""

import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import shutil
import signal
import socket
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
import time

HERE = Path(__file__).resolve().parent
APPS = {
    "next": (".next/standalone/server.js", (65, 20), (200, 750), 7),
    "nuxt": (".output/server/index.mjs", (16, 9), (900, 4500), 5),
}
ROUTES = ("/", "/api/greet")


def cpus(value):
    ids = {int(c) for c in value.split(",")}
    if not ids <= os.sched_getaffinity(0):
        raise argparse.ArgumentTypeError("choose available CPU IDs")
    return ",".join(map(str, sorted(ids)))


def binary(name):
    path = shutil.which(name)
    if not path:
        raise SystemExit(f"Missing executable {name}")
    return str(Path(path).resolve())


def verify(server, port, route, name, starting=False):
    deadline = time.monotonic() + 120
    while True:
        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=40)
        try:
            connection.request("GET", f"{route}?name={name}", headers={"x-name": "reader"})
            response = connection.getresponse()
            body = response.read()
            break
        except ConnectionRefusedError:
            if not starting or server.poll() is not None or time.monotonic() >= deadline:
                raise
            time.sleep(.01)
        finally:
            connection.close()
    if route == "/":
        # React may split adjacent text nodes with comments.
        valid = f"<h1>Hello {name}</h1>".encode() in re.sub(rb"<!--.*?-->", b"", body, flags=re.S)
    else:
        valid = json.loads(body) == {"name": name}
    if response.status != 200 or not valid:
        raise RuntimeError(f"Unexpected {route} response {response.status} {body[:200]!r}")


def rss(pid):
    status = Path(f"/proc/{pid}/status").read_text()
    return int(re.search(r"^VmRSS:\s+(\d+) kB", status, re.M)[1])


def measure(args, app, runtime, cache):
    entry, warm, rates, duration = APPS[app]
    cwd = args.fixtures / app
    digest = hashlib.sha256((cwd / entry).read_bytes()).hexdigest()
    executable = binary(getattr(args, runtime))
    version = subprocess.check_output([executable, "--version"], text=True).strip()
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    address = f"127.0.0.1:{port}"
    env = dict(os.environ, PORT=str(port), HOST="127.0.0.1", HOSTNAME="127.0.0.1",
               NODE_ENV="production", CI="1", NEXT_TELEMETRY_DISABLED="1",
               NUXT_TELEMETRY_DISABLED="1", OFFSCRIPT_CACHE_DIR=cache)
    for key in ("NODE_OPTIONS", "NITRO_PORT", "NITRO_HOST", "ORIGIN", "OFFSCRIPT_METRICS",
                "OFFSCRIPT_TEST262_CACHE_DIR", "OFFSCRIPT_JS_THREADS", "RAYON_NUM_THREADS"):
        env.pop(key, None)
    cmd = [executable, entry]
    if runtime == "offscript":
        cmd = [executable, "serve", entry, "--listen", address, "--workers", "1"]
    if args.profile_calls:
        env["OFFSCRIPT_PERF_MAP"] = "1"
    windows = []
    server = subprocess.Popen(["taskset", "-c", args.server_cpus, *cmd], cwd=cwd, env=env,
                              stdout=sys.stderr, stdin=subprocess.DEVNULL, start_new_session=True)
    try:
        verify(server, port, "/", "FirstHTML", starting=True)
        verify(server, port, "/api/greet", "FirstJSON")
        plan = ["warm", "profile"] if args.profile_calls else (
            ["warm"] + ["paced"] * args.windows + ["saturated"] * args.windows
        )
        for i, phase in enumerate(plan):
            for r, route in enumerate(ROUTES):
                seconds = warm[r] if phase == "warm" else duration if phase == "paced" else 5
                if args.smoke:
                    seconds = 1
                path = route + "?name=Robin"
                if phase == "paced":
                    probe = [sys.executable, HERE / "pace.py", port, path, seconds, rates[r]]
                else:
                    probe = [args.generator, f"http://{address}", path, seconds, 16]
                command = ["taskset", "-c", args.client_cpus, *map(str, probe)]
                if phase == "profile":
                    from calls import record
                    counts = record(server.pid, args.profile_calls, cache, command, seconds + 45)
                    verify(server, port, route, f"AfterProfile{r}")
                    windows.append(dict(route=route, phase=phase, **counts))
                    continue
                result = subprocess.check_output(command, text=True, timeout=seconds + 45)
                sample = json.loads(result)
                verify(server, port, route, f"After{i}Route{r}")
                windows.append(dict(route=route, phase=phase, rss_kib=rss(server.pid),
                                    rps=sample["requests_per_second"], requests=sample["requests"],
                                    latency_ms=sample["latency_ms"]))
                if phase == "paced":
                    windows[-1].update(target=sample["target"], wire_ms=sample["wire_ms"],
                                       wait_ms=sample["wait_ms"])
                print(app, runtime, route, phase, round(windows[-1]["rps"]), file=sys.stderr)
    finally:
        if server.poll() is None:
            os.killpg(server.pid, signal.SIGTERM)
            try:
                server.wait(timeout=7)
            except subprocess.TimeoutExpired:
                os.killpg(server.pid, signal.SIGKILL)
                server.wait()
    with open(executable, "rb") as stream:
        binary_digest = hashlib.file_digest(stream, "sha256").hexdigest()
    return dict(app=app, runtime=runtime, version=version, entry_sha256=digest,
                binary_sha256=binary_digest,
                server_cpus=args.server_cpus, client_cpus=args.client_cpus, smoke=args.smoke,
                windows=windows)


def summary(record):
    stats = {}
    for route in ROUTES:
        rows = [row for row in record["windows"] if row["route"] == route]
        paced = [row for row in rows if row["phase"] == "paced"]
        stats[route] = dict(
            saturated_rps=median(row["rps"] for row in rows if row["phase"] == "saturated"),
            paced_p99_ms=median(row["latency_ms"]["p99"] for row in paced),
            paced_rss_mib=median(row["rss_kib"] for row in paced) / 1024,
        )
    return stats


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fixtures", default=HERE, type=Path)
    parser.add_argument("--app", choices=APPS, action="append")
    parser.add_argument("--runtime", choices=["offscript", "node"], action="append")
    parser.add_argument("--server-cpus", type=cpus, required=True)
    parser.add_argument("--client-cpus", type=cpus, required=True)
    parser.add_argument("--windows", type=int, default=3)
    parser.add_argument("--profile-calls", metavar="RETURN_EVENT",
                        help="sample Offscript worker calls after warm-up using a perf near-return event")
    parser.add_argument("--smoke", action="store_true", help="one short window per phase for wiring checks")
    parser.add_argument("--generator", default="target/test262/http-bench")
    parser.add_argument("--offscript", default="offscript")
    parser.add_argument("--node", default="node")
    args = parser.parse_args()
    if args.profile_calls:
        if args.runtime and args.runtime != ["offscript"]:
            parser.error("--profile-calls requires one Offscript process per app")
        args.runtime = ["offscript"]
        binary("perf")
    if args.windows < 1:
        parser.error("expected at least one window")
    if set(args.server_cpus.split(",")) & set(args.client_cpus.split(",")):
        parser.error("server and client must use separate CPUs")
    if args.smoke:
        args.windows = 1
    args.generator = binary(args.generator)
    for app in args.app or APPS:
        for runtime in args.runtime or ["offscript", "node"]:
            with TemporaryDirectory(prefix="offscript-framework-") as cache:
                result = measure(args, app, runtime, cache)
                if not args.profile_calls:
                    result["summary"] = summary(result)
                print(json.dumps(result), flush=True)


if __name__ == "__main__":
    main()
