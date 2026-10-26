#!/usr/bin/env python3
"""Measure initial GC heap size against actual capacity, serving memory and RPS."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import time

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("catalog", ROOT / "scripts/bench-http-catalog.py")
catalog = importlib.util.module_from_spec(spec)
spec.loader.exec_module(catalog)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "target/http-heap-sweep/matrix")
    parser.add_argument("--server", type=Path, default=ROOT / "target/release/ferroscript-http")
    parser.add_argument("--application", type=Path, default=ROOT / "examples/http/catalog.js")
    parser.add_argument("--oha", default=shutil.which("oha"))
    parser.add_argument("--oracle", type=Path, help="original catalog TypeScript, checked in Deno")
    parser.add_argument("--deno", default=shutil.which("deno"))
    parser.add_argument("--heaps", nargs="+", type=int, default=[8, 1, 4, 2], help="initial MiB per worker")
    parser.add_argument("--quickjs", action="store_true", help="include QuickJS with native JSON and slice")
    parser.add_argument("--routes", nargs="+", choices=catalog.ROUTES, default=list(catalog.ROUTES))
    parser.add_argument("--seconds", type=float, default=10)
    parser.add_argument("--repetitions", type=int, default=3)
    parser.add_argument("--order-offset", type=int, default=0, help="rotate engine order across separately controlled rounds")
    parser.add_argument("--workers", type=int, default=2)
    parser.add_argument("--clients", type=int, default=32)
    parser.add_argument("--server-cpus", type=catalog.affinity, default="2,3")
    parser.add_argument("--client-cpus", type=catalog.affinity, default="6,7")
    parser.add_argument("--memory-details", action="store_true", help="diagnostic residency/GC sampling; timings include observer overhead")
    args = parser.parse_args()
    if not args.oha or args.seconds <= 0 or min(args.heaps + [args.repetitions, args.workers, args.clients]) <= 0:
        parser.error("oha and positive duration, heaps, repetitions, workers and clients are required")
    if args.oracle and not args.deno:
        parser.error("--oracle requires Deno")
    if set(args.server_cpus) & set(args.client_cpus):
        parser.error("server and client CPUs must be disjoint")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    if (output / "report.json").exists():
        parser.error("choose an output directory without an existing report")
    server, source = args.server.resolve(), args.application.resolve()
    report = {
        "settings": {k: str(v) if isinstance(v, Path) else v for k, v in vars(args).items()},
        "protocol": "serial HTTP/1.1 keepalive; fresh process per heap/route/repetition; rotated configurations and routes; "
                    "350ms warmup; two-second memory/capacity samples; compiler child exits before serving",
        "limitations": "shared development host; small stateless catalog; capacity is not live bytes or RSS; "
                       "QuickJS has native JSON and slice; full payload checks before/after, status and byte counts throughout",
        "hashes": {"server": catalog.common.digest(server), "application": catalog.common.digest(source),
                   "script": catalog.common.digest(Path(__file__)), "Cargo.lock": catalog.common.digest(ROOT / "Cargo.lock"),
                   "oha": catalog.common.digest(Path(args.oha))},
        "versions": {"wasmtime": "50.0.0", "quickjs": "QuickJS-NG 0.16.2 via rquickjs 0.14.0",
                     "oha": subprocess.check_output([args.oha, "--version"], text=True).strip()},
        "machine": {"uname": list(os.uname()), "logical_cpus": os.cpu_count()},
        "runs": [], "medians": [], "complete": False,
    }
    for path in [source, Path(__file__), ROOT / "Cargo.lock", ROOT / "scripts/bench-http-catalog.py", ROOT / "scripts/bench-http.py", ROOT / "scripts/http_memory.py"]:
        shutil.copy2(path, output / path.name)

    def save():
        groups = {}
        for row in report["runs"]:
            groups.setdefault((row["engine"], row["heap_mib"], row["route"]), []).append(row)
        report["medians"] = []
        for (engine, heap, route), rows in groups.items():
            result = {"engine": engine, "heap_mib": heap, "route": route, "samples": len(rows)}
            for field in ["requests_per_second", "p50_ms", "p95_ms", "p99_ms", "server_cpu_us_per_request",
                          "guest_us_per_request", "rss_kib", "pss_kib", "peak_rss_kib", "gc_heap_capacity_bytes", "linear_memory_bytes"]:
                result[field] = statistics.median(r[field] for r in rows)
            result["rps_min"] = min(r["requests_per_second"] for r in rows)
            result["rps_max"] = max(r["requests_per_second"] for r in rows)
            report["medians"].append(result)
        (output / "report.json").write_text(json.dumps(report, indent=2) + "\n")

    def pin(cpus, command):
        return ["taskset", "-c", ",".join(map(str, cpus))] + command

    def load_command(base, route, seconds):
        return pin(args.client_cpus, [args.oha, "--no-tui", "--output-format", "json", "--worker-threads", "2",
            "--http-version", "1.1", "-w", "-t", "10s", "-c", str(args.clients), "-z", str(seconds) + "s",
            base + catalog.ROUTES[route]])

    def check_load(result, expected_bytes):
        assert not result["errorDistribution"], result["errorDistribution"]
        assert set(result["statusCodeDistribution"]) == {"200"}, result["statusCodeDistribution"]
        count = result["statusCodeDistribution"]["200"]
        assert result["summary"]["successRate"] == 1
        assert result["summary"]["totalData"] == count * expected_bytes
        return count

    try:
        if args.oracle:
            oracle = args.oracle.resolve()
            shutil.copy2(oracle, output / "original-catalog.ts")
            wrapper = output / "oracle.ts"
            wrapper.write_text('import { fetch as catalogFetch } from "./original-catalog.ts";\n'
                'Deno.serve({hostname:"127.0.0.1",port:0,onListen(a){console.log(JSON.stringify({address:a.hostname+":"+a.port}));}}, request => {\n'
                ' const reply=catalogFetch(request); const headers={"content-type":"application/json; charset=utf-8"};\n'
                ' if(reply.status===405)headers.allow="GET"; return new Response(reply.body,{status:reply.status,headers});\n});\n')
            oracle_server = catalog.common.Server([args.deno, "run", "--quiet", "--no-config", "--no-prompt",
                "--allow-net=127.0.0.1", str(wrapper)], output, "oracle")
            try:
                report["oracle"] = {"sha256": catalog.common.digest(oracle),
                    "deno": subprocess.check_output([args.deno, "--version"], text=True).strip(),
                    "validation": catalog.validate(oracle_server.base)}
            finally:
                oracle_server.close()
        configs = [("wasm", heap) for heap in dict.fromkeys(args.heaps)] + ([("quickjs", None)] if args.quickjs else [])
        for repetition in range(args.repetitions):
            offset = (repetition + args.order_offset) % len(configs)
            order = configs[offset:] + configs[:offset]
            for index, (engine, heap) in enumerate(order):
                routes = args.routes if (repetition + args.order_offset + index) % 2 == 0 else args.routes[::-1]
                for route in routes:
                    name = f"{engine}-h{heap}-r{repetition}-{route}"
                    command = pin(args.server_cpus, [str(server), "--engine", engine, "--workers", str(args.workers)]
                        + (["--isolate-compilation", "--gc-heap-mib", str(heap)] if engine == "wasm" else ["--quickjs-native-json"])
                        + (["--memory-details"] if args.memory_details else []) + [str(source)])
                    current = catalog.common.Server(command, output, name)
                    process = None
                    try:
                        def snapshot():
                            return {"time": time.monotonic(), "metrics": catalog.metrics(current.base),
                                    "process": catalog.common.process_metrics(current.process.pid),
                                    **catalog.common.memory_snapshot(current, args.memory_details)}

                        initial = snapshot()
                        if engine == "wasm":
                            assert current.startup["gc_heap_initial_bytes"] == heap * 1024 * 1024
                        validation = catalog.validate(current.base)
                        if "oracle" in report:
                            assert validation == report["oracle"]["validation"], "different from original TypeScript"
                        expected_bytes = next(c["body_bytes"] for c in validation["cases"] if c["path"] == catalog.ROUTES[route])
                        warmup = subprocess.run(load_command(current.base, route, 0.35), capture_output=True, text=True, check=True, timeout=30)
                        check_load(json.loads(warmup.stdout), expected_bytes)
                        snapshots = [snapshot()]
                        with (output / f"{name}.oha.json").open("w") as stdout, (output / f"{name}.oha.stderr").open("w") as stderr:
                            process = subprocess.Popen(load_command(current.base, route, args.seconds), stdout=stdout, stderr=stderr)
                            deadline = time.monotonic() + args.seconds + 30
                            while process.poll() is None:
                                if time.monotonic() > deadline:
                                    raise RuntimeError("load generator timed out")
                                try:
                                    process.wait(timeout=0.2)
                                except subprocess.TimeoutExpired:
                                    pass
                                if time.monotonic() - snapshots[-1]["time"] >= 2:
                                    snapshots.append(snapshot())
                            assert process.returncode == 0, name
                        snapshots.append(snapshot())
                        result = json.loads((output / f"{name}.oha.json").read_text())
                        requests = check_load(result, expected_bytes)
                        assert catalog.validate(current.base) == validation
                        before, after = snapshots[0], snapshots[-1]
                        row = {"engine": engine, "heap_mib": heap, "route": route, "repetition": repetition,
                            "command": command, "startup": current.startup, "initial": initial, "snapshots": snapshots,
                            "validation": validation, "requests": requests,
                            "requests_per_second": result["summary"]["requestsPerSec"],
                            "server_cpu_us_per_request": (after["process"]["cpu_seconds"] - before["process"]["cpu_seconds"]) * 1e6 / requests,
                            "guest_us_per_request": (after["metrics"]["guest_nanoseconds"] - before["metrics"]["guest_nanoseconds"]) / requests / 1000,
                            "load_average": os.getloadavg()}
                        for p in [50, 95, 99]:
                            row[f"p{p}_ms"] = result["latencyPercentiles"][f"p{p}"] * 1000
                        for field in ["rss_kib", "pss_kib", "peak_rss_kib"]:
                            row[field] = after["process"][field]
                        for field in ["gc_heap_capacity_bytes", "linear_memory_bytes"]:
                            row[field] = after["metrics"][field]
                        report["runs"].append(row)
                        print(f"{name}: {row['requests_per_second']:.0f} RPS; RSS {row['rss_kib']/1024:.2f} MiB; "
                              f"total GC capacity {row['gc_heap_capacity_bytes']/1024**2:.2f} MiB; checks passed", flush=True)
                        save()
                    finally:
                        if process is not None and process.poll() is None:
                            process.kill()
                            process.wait()
                        current.close()
        assert catalog.common.digest(server) == report["hashes"]["server"]
        assert catalog.common.digest(source) == report["hashes"]["application"]
        report["complete"] = True
    finally:
        save()


if __name__ == "__main__":
    main()
