#!/usr/bin/env python3
"""Compare the same catalog program on Wasm/QuickJS, including TCP reuse."""
import argparse
from contextlib import closing
import hashlib
import http.client
import importlib.util
import itertools
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import time
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("http_bench", ROOT / "scripts/bench-http.py")
common = importlib.util.module_from_spec(spec)
spec.loader.exec_module(common)
ROUTES = {"products": "/api/products?category=fruit&inStock=true", "stats": "/api/stats"}
PRODUCTS = [
    {"id": 1, "name": "Apples", "category": "fruit", "priceCents": 250, "stock": 40, "tags": ["local", "fresh"]},
    {"id": 2, "name": "Bananas", "category": "fruit", "priceCents": 180, "stock": 25, "tags": ["fresh"]},
    {"id": 3, "name": "Café beans", "category": "drinks", "priceCents": 1250, "stock": 12, "tags": ["organic", "roasted"]},
    {"id": 4, "name": "Green tea", "category": "drinks", "priceCents": 650, "stock": 18, "tags": ["organic"]},
    {"id": 5, "name": "Sourdough", "category": "bakery", "priceCents": 550, "stock": 8, "tags": ["local", "fresh"]},
    {"id": 6, "name": "Croissant", "category": "bakery", "priceCents": 320, "stock": 0, "tags": ["fresh"]},
]


def selection(*ids):
    return {"count": len(ids), "products": [PRODUCTS[i - 1] for i in ids]}


CASES = [
    ("GET", "/", 200, {"ok": True, "service": "Perry WASI HTTP catalog"}),
    ("GET", "/health", 200, {"ok": True, "service": "Perry WASI HTTP catalog"}),
    ("GET", ROUTES["products"], 200, selection(2, 1)),
    ("GET", ROUTES["stats"], 200, {"inventory": {"products": 6, "categories": 3, "unitsInStock": 103, "inventoryValueCents": 45600}}),
    ("GET", "/api/products", 200, selection(2, 1, 6, 5, 4, 3)),
    ("GET", "/api/products?inStock=true", 200, selection(2, 1, 5, 4, 3)),
    ("GET", "/api/products?category=drinks", 200, selection(4, 3)),
    ("GET", "/api/products?q=caf%C3%A9", 200, selection(3)),
    ("GET", "/api/products?q=CAF%C3%89", 200, selection(3)),
    ("GET", "/api/products?q=green+tea", 200, selection(4)),
    ("GET", "/api/products?q=green%20tea", 200, selection(4)),
    ("GET", "/api/products?q=%F0%9F%98%80", 200, selection()),
    ("GET", "/api/products?category=fruit&category=drinks", 200, selection(2, 1)),
    ("GET", "/api/products?q=apple&q=banana", 200, selection(1)),
    ("GET", "/api/products?%71=apple", 200, selection(1)),
    ("GET", "/api/products?__proto__=x&constructor=y&toString=z&q=apple", 200, selection(1)),
    ("GET", "/api/products?&&q&", 200, selection(2, 1, 6, 5, 4, 3)),
    ("GET", "/api/products/3", 200, PRODUCTS[2]),
    ("GET", "/api/products/03", 200, PRODUCTS[2]),
    ("GET", "/api/products/999", 404, {"error": "Product not found", "id": 999}),
    ("GET", "/missing", 404, {"error": "Route not found", "path": "/missing"}),
    ("GET", "/api/products/3a", 404, {"error": "Route not found", "path": "/api/products/3a"}),
    ("GET", "/api/products/", 404, {"error": "Route not found", "path": "/api/products/"}),
    ("POST", "/api/products", 405, {"error": "This demo supports GET only"}),
] + [("GET", "/api/products?q=" + bad, 400, {"error": "URI malformed"})
     for bad in ["%ZZ", "%", "%A", "%80", "%C0%AF", "%E0%80%80", "%ED%A0%80", "%F4%90%80%80", "%E2%82", "%E2x%AC"]]


def check_response(connection, method, path, status, expected, close=False):
    connection.request(method, path, headers={"Connection": "close" if close else "keep-alive"})
    response = connection.getresponse()
    body = response.read()
    actual = json.loads(body)
    assert response.status == status, (path, response.status, status, actual)
    assert actual == expected, (path, actual, expected)
    assert body.endswith(b"\n"), (path, "missing newline")
    assert response.getheader("content-type") == "application/json; charset=utf-8"
    assert response.getheader("allow") == ("GET" if status == 405 else None)
    return {"method": method, "path": path, "status": response.status,
            "body_bytes": len(body), "body_sha256": hashlib.sha256(body).hexdigest()}


def validate(base):
    """Validate complete payloads and actual reuse of a single TCP connection."""
    url = urlsplit(base)
    connection = http.client.HTTPConnection(url.hostname, url.port, timeout=15)
    rows = []
    try:
        connection.connect()
        original_socket = connection.sock
        local_address = original_socket.getsockname()
        for case in CASES:
            rows.append(check_response(connection, *case))
            assert connection.sock is original_socket, "server closed the persistent connection"
            assert connection.sock.getsockname() == local_address
        # Exercise closure separately, including the two timed response bodies.
        for case in CASES[2:4]:
            check_response(connection, *case, close=True)
            assert connection.sock is None, "Connection: close was ignored"
        return {"cases": rows, "persistent_requests_on_one_socket": len(CASES),
                "connection_close_checks": 2}
    finally:
        connection.close()


def metrics(base):
    url = urlsplit(base)
    with closing(http.client.HTTPConnection(url.hostname, url.port, timeout=10)) as connection:
        connection.request("GET", "/__ferroscript/metrics")
        response = connection.getresponse()
        assert response.status == 200
        return json.loads(response.read())


def affinity(value):
    cpus = [int(part) for part in value.split(",")]
    if not cpus or not set(cpus).issubset(os.sched_getaffinity(0)):
        raise argparse.ArgumentTypeError("CPU list must be within this process's affinity")
    return cpus


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "target/http-catalog-benchmark")
    parser.add_argument("--server", type=Path, default=ROOT / "target/release/ferroscript-http")
    parser.add_argument("--application", type=Path, default=ROOT / "examples/http/catalog.js")
    parser.add_argument("--oha", default=shutil.which("oha"))
    parser.add_argument("--oracle", type=Path, help="optional original Perry app.ts, validated in Deno")
    parser.add_argument("--deno", default=shutil.which("deno"))
    parser.add_argument("--seconds", type=float, default=3)
    parser.add_argument("--repetitions", type=int, default=3)
    parser.add_argument("--workers", nargs="+", type=int, default=[1, 2])
    parser.add_argument("--clients", nargs="+", type=int, default=[1, 32])
    parser.add_argument("--engines", nargs="+", choices=["wasm", "quickjs"], default=["wasm", "quickjs"])
    parser.add_argument("--fresh-case", action="store_true",
                        help="restart before every route/client/connection condition to control request-history effects")
    parser.add_argument("--isolate-compilation", action="store_true",
                        help="compile Wasm in a child process so serving RSS excludes compiler memory")
    parser.add_argument("--quickjs-native-json", action="store_true")
    parser.add_argument("--server-cpus", type=affinity, default="2,3")
    parser.add_argument("--client-cpus", type=affinity, default="6,7")
    parser.add_argument("--validate-only", action="store_true")
    args = parser.parse_args()
    if args.seconds <= 0 or args.repetitions <= 0 or min(args.workers + args.clients) <= 0:
        parser.error("duration, repetitions, workers and clients must be positive")
    if not args.oha and not args.validate_only:
        parser.error("oha is required; specify --oha or put it on PATH")
    if args.oracle and not args.deno:
        parser.error("Deno is required with --oracle")
    if set(args.server_cpus) & set(args.client_cpus):
        parser.error("server and client CPUs must be disjoint")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    if (output / "report.json").exists():
        parser.error("output already contains report.json; choose a new directory")
    server, source = args.server.resolve(), args.application.resolve()
    shutil.copy2(source, output / "catalog.js")
    shutil.copy2(ROOT / "Cargo.lock", output / "Cargo.lock")
    shutil.copy2(Path(__file__), output / "bench-http-catalog.py")
    shutil.copy2(ROOT / "scripts/bench-http.py", output / "bench-http.py")
    report = {
        "protocol": "serial HTTP/1.1 closed-loop oha; fresh process per " + ("case" if args.fresh_case else "engine/workers/repetition") + "; rotated cases and configurations; 350ms warmup per case",
        "limitations": "shared development host; two small stateless GET/JSON routes; shared HTTP/JSON library with engine-specific string primitives; "
                       + ("Wasm compiler exits before serving; its peak RSS is separate; " if args.isolate_compilation else "Wasm serving RSS includes compilation; ")
                       + "payload checks before/after load, status and byte counts throughout load",
        "settings": {"seconds": args.seconds, "repetitions": args.repetitions, "workers": args.workers,
                     "clients": args.clients, "engines": args.engines, "server_cpus": args.server_cpus,
                     "client_cpus": args.client_cpus, "keepalive": [True, False], "routes": ROUTES,
                     "fresh_case": args.fresh_case, "isolated_compilation": args.isolate_compilation,
                     "quickjs_native_json": args.quickjs_native_json},
        "versions": {"wasmtime": "50.0.0", "quickjs": "QuickJS-NG 0.16.2 via rquickjs 0.14.0",
                     "oha": subprocess.check_output([args.oha, "--version"], text=True).strip() if args.oha else None},
        "inputs": {"server": str(server), "application": str(source), "oha": args.oha},
        "hashes": {"server": common.digest(server), "application": common.digest(source),
                   "Cargo.lock": common.digest(ROOT / "Cargo.lock"), "script": common.digest(Path(__file__)),
                   "oha": common.digest(Path(args.oha)) if args.oha else None},
        "machine": {"uname": list(os.uname()), "logical_cpus": os.cpu_count()},
        "validations": [], "runs": [], "medians": [], "failures": [], "complete": False,
    }

    def save():
        groups = {}
        for row in report["runs"]:
            key = tuple(row[k] for k in ["engine", "workers", "clients", "keepalive", "route"])
            groups.setdefault(key, []).append(row)
        report["medians"] = []
        for key, rows in groups.items():
            result = dict(zip(["engine", "workers", "clients", "keepalive", "route"], key))
            result["samples"] = len(rows)
            for name in ["requests_per_second", "p50_ms", "p95_ms", "p99_ms", "server_cpu_us_per_request", "rss_kib", "guest_us_per_request"]:
                result[name] = statistics.median(r[name] for r in rows)
            result["rps_min"] = min(r["requests_per_second"] for r in rows)
            result["rps_max"] = max(r["requests_per_second"] for r in rows)
            report["medians"].append(result)
        (output / "report.json").write_text(json.dumps(report, indent=2) + "\n")

    def pin(cpus, command):
        return ["taskset", "-c", ",".join(map(str, cpus))] + command

    def load(base, route, clients, keepalive, seconds):
        command = [args.oha, "--no-tui", "--output-format", "json", "--worker-threads", "2",
                   "--http-version", "1.1", "-z", str(seconds) + "s", "-w", "-t", "10s", "-c", str(clients)]
        if not keepalive:
            command.append("--disable-keepalive")
        command.append(base + ROUTES[route])
        result = subprocess.run(pin(args.client_cpus, command), capture_output=True, text=True,
                                check=True, timeout=seconds + 30)
        return json.loads(result.stdout)

    def check_load(result, expected_bytes):
        assert not result["errorDistribution"], result["errorDistribution"]
        assert set(result["statusCodeDistribution"]) == {"200"}, result["statusCodeDistribution"]
        assert result["summary"]["successRate"] == 1, result["summary"]
        requests = result["statusCodeDistribution"]["200"]
        assert result["summary"]["totalData"] == requests * expected_bytes, result["summary"]
        return requests

    try:
        if args.oracle:
            oracle = args.oracle.resolve()
            report["oracle"] = {"path": str(oracle), "sha256": common.digest(oracle),
                                "deno": subprocess.check_output([args.deno, "--version"], text=True).strip()}
            shutil.copy2(oracle, output / "original-catalog.ts")
            wrapper = output / "oracle.ts"
            wrapper.write_text('import { fetch as catalogFetch } from "./original-catalog.ts";\n'
                'Deno.serve({hostname:"127.0.0.1",port:0,onListen(a){console.log(JSON.stringify({address:a.hostname+":"+a.port}));}}, request => {\n'
                ' const reply=catalogFetch(request); const headers={"content-type":"application/json; charset=utf-8"};\n'
                ' if(reply.status===405)headers.allow="GET"; return new Response(reply.body,{status:reply.status,headers});\n});\n')
            current = common.Server([args.deno, "run", "--quiet", "--no-config", "--no-prompt",
                                     "--allow-net=127.0.0.1", str(wrapper)], output, "oracle")
            try:
                report["oracle"]["validation"] = validate(current.base)
                print(f"original catalog: {len(CASES)} cases passed", flush=True)
            finally:
                current.close()
            save()
        configs = list(itertools.product(args.workers, args.engines))
        sessions = []
        for repetition in range(1 if args.validate_only else args.repetitions):
            order = configs[repetition % len(configs):] + configs[:repetition % len(configs)]
            for workers, engine in order:
                cases = list(itertools.product(ROUTES, args.clients, [True, False]))
                offset = (repetition + configs.index((workers, engine))) % len(cases)
                cases = [] if args.validate_only else cases[offset:] + cases[:offset]
                groups = [[case] for case in cases] if args.fresh_case and cases else [cases]
                for index, group in enumerate(groups):
                    name = f"{engine}-w{workers}-r{repetition}" + (f"-case{index}" if args.fresh_case else "")
                    sessions.append((repetition, workers, engine, name, group))
        for repetition, workers, engine, name, cases in sessions:
            command = pin(args.server_cpus, [str(server), "--engine", engine, "--workers", str(workers)]
                          + (["--isolate-compilation"] if args.isolate_compilation and engine == "wasm" else [])
                          + (["--quickjs-native-json"] if args.quickjs_native_json and engine == "quickjs" else []) + [str(source)])
            current = common.Server(command, output, name)
            try:
                checked = validate(current.base)
                if "oracle" in report:
                    assert checked == report["oracle"]["validation"], "responses differ from the original catalog"
                report["validations"].append({"name": name, "phase": "before", **checked})
                print(f"{name}: {len(CASES)} cases passed; startup {current.startup}", flush=True)
                save()
                for route, clients, keepalive in cases:
                    expected_bytes = next(c["body_bytes"] for c in checked["cases"] if c["path"] == ROUTES[route])
                    check_load(load(current.base, route, clients, keepalive, 0.35), expected_bytes)
                    metrics_before = metrics(current.base)
                    before = common.process_metrics(current.process.pid)
                    started = time.monotonic()
                    result = load(current.base, route, clients, keepalive, args.seconds)
                    elapsed = time.monotonic() - started
                    after = common.process_metrics(current.process.pid)
                    metrics_after = metrics(current.base)
                    trial = f"{name}-{route}-c{clients}-{'keep' if keepalive else 'close'}"
                    (output / f"{trial}.oha.json").write_text(json.dumps(result, indent=2) + "\n")
                    requests = check_load(result, expected_bytes)
                    per_request = {key: (metrics_after[key] - value) / requests
                                   for key, value in metrics_before.items()
                                   if isinstance(value, (int, float)) and isinstance(metrics_after.get(key), (int, float))}
                    row = {"engine": engine, "workers": workers, "repetition": repetition, "route": route,
                           "clients": clients, "keepalive": keepalive, "requests": requests,
                           "requests_per_second": result["summary"]["requestsPerSec"],
                           "p50_ms": result["latencyPercentiles"]["p50"] * 1000,
                           "p95_ms": result["latencyPercentiles"]["p95"] * 1000,
                           "p99_ms": result["latencyPercentiles"]["p99"] * 1000,
                           "server_cpu_us_per_request": (after["cpu_seconds"] - before["cpu_seconds"]) * 1e6 / requests,
                           "guest_us_per_request": per_request.get("guest_nanoseconds", 0) / 1000,
                           "rss_kib": after["rss_kib"], "process_before": before, "process_after": after,
                           "startup": current.startup, "metrics_before": metrics_before, "metrics_after": metrics_after,
                           "metrics_per_request": per_request, "load_average": os.getloadavg(),
                           "wall_seconds": elapsed, "raw_oha": f"{trial}.oha.json"}
                    report["runs"].append(row)
                    save()
                    print(f"{trial}: {row['requests_per_second']:.0f} RPS, p99 {row['p99_ms']:.2f}ms, RSS {row['rss_kib']/1024:.1f}MiB", flush=True)
                checked_after = validate(current.base)
                assert checked_after == checked, "responses changed during load"
                report["validations"].append({"name": name, "phase": "after", **checked_after})
            finally:
                current.close()
            save()
        assert common.digest(source) == report["hashes"]["application"], "application changed during benchmark"
        assert common.digest(server) == report["hashes"]["server"], "server changed during benchmark"
        report["complete"] = True
    except Exception as error:
        report["failures"].append({"type": type(error).__name__, "message": str(error)})
        raise
    finally:
        save()


if __name__ == "__main__":
    main()
