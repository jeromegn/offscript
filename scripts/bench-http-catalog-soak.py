#!/usr/bin/env python3
"""Sample a sustained, connection-reusing catalog load on both engines."""
import argparse
import importlib.util
import json
from pathlib import Path
import shutil
import subprocess
import time

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("catalog", ROOT / "scripts/bench-http-catalog.py")
catalog = importlib.util.module_from_spec(spec)
spec.loader.exec_module(catalog)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "target/http-catalog-soak")
    parser.add_argument("--server", type=Path, default=ROOT / "target/release/ferroscript-http")
    parser.add_argument("--application", type=Path, default=ROOT / "examples/http/catalog.js")
    parser.add_argument("--oha", default=shutil.which("oha"))
    parser.add_argument("--seconds", type=float, default=30)
    parser.add_argument("--repetitions", type=int, default=2)
    parser.add_argument("--workers", type=int, default=2)
    parser.add_argument("--clients", type=int, default=32)
    parser.add_argument("--engines", nargs="+", choices=["wasm", "quickjs"], default=["wasm", "quickjs"])
    parser.add_argument("--isolate-compilation", action="store_true")
    parser.add_argument("--quickjs-native-json", action="store_true")
    parser.add_argument("--server-cpus", type=catalog.affinity, default="2,3")
    parser.add_argument("--client-cpus", type=catalog.affinity, default="6,7")
    args = parser.parse_args()
    if not args.oha or args.seconds <= 0 or min(args.repetitions, args.workers, args.clients) <= 0:
        parser.error("oha and positive duration/repetitions/workers/clients are required")
    if set(args.server_cpus) & set(args.client_cpus):
        parser.error("server and client CPUs must be disjoint")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    if (output / "report.json").exists():
        parser.error("choose an output directory without an existing report")
    source, server = args.application.resolve(), args.server.resolve()
    report = {"settings": {k: str(v) if isinstance(v, Path) else v for k, v in vars(args).items()},
              "protocol": "continuous HTTP/1.1 keepalive load; no warmup; five-second completed-request windows; validation before/after; rotated engine order",
              "hashes": {"server": catalog.common.digest(server), "application": catalog.common.digest(source),
                         "script": catalog.common.digest(Path(__file__)), "oha": catalog.common.digest(Path(args.oha))},
              "runs": [], "complete": False}
    for path in [source, Path(__file__), ROOT / "scripts/bench-http-catalog.py", ROOT / "scripts/bench-http.py"]:
        shutil.copy2(path, output / path.name)

    def save():
        (output / "report.json").write_text(json.dumps(report, indent=2) + "\n")

    def pinned(cpus, command):
        return ["taskset", "-c", ",".join(map(str, cpus))] + command

    try:
        for repetition in range(args.repetitions):
            for engine in (args.engines if repetition % 2 == 0 else args.engines[::-1]):
                name = f"{engine}-r{repetition}"
                current = catalog.common.Server(pinned(args.server_cpus, [str(server), "--engine", engine,
                    "--workers", str(args.workers)]
                    + (["--isolate-compilation"] if args.isolate_compilation and engine == "wasm" else [])
                    + (["--quickjs-native-json"] if args.quickjs_native_json and engine == "quickjs" else [])
                    + [str(source)]), output, name)
                process = None
                try:
                    validation = catalog.validate(current.base)
                    expected_bytes = next(c["body_bytes"] for c in validation["cases"] if c["path"] == catalog.ROUTES["products"])
                    snapshots = []

                    def snapshot():
                        counters = catalog.metrics(current.base)
                        snapshots.append({"time": time.monotonic(), "metrics": counters,
                                          "process": catalog.common.process_metrics(current.process.pid)})

                    snapshot()
                    command = pinned(args.client_cpus, [args.oha, "--no-tui", "--output-format", "json",
                        "--worker-threads", "2", "--http-version", "1.1", "-w", "-t", "10s",
                        "-c", str(args.clients), "-z", str(args.seconds) + "s", current.base + catalog.ROUTES["products"]])
                    with (output / f"{name}.oha.json").open("w") as stdout, (output / f"{name}.oha.stderr").open("w") as stderr:
                        process = subprocess.Popen(command, stdout=stdout, stderr=stderr)
                        deadline = time.monotonic() + args.seconds + 30
                        while process.poll() is None:
                            if time.monotonic() > deadline:
                                raise RuntimeError("load generator timed out")
                            try:
                                process.wait(timeout=0.2)
                            except subprocess.TimeoutExpired:
                                pass
                            if time.monotonic() - snapshots[-1]["time"] >= 5:
                                snapshot()
                                a, b = snapshots[-2:]
                                rate = (b["metrics"]["completed"] - a["metrics"]["completed"]) / (b["time"] - a["time"])
                                print(f"{name} at {b['time']-snapshots[0]['time']:.1f}s: {rate:.0f} RPS, RSS {b['process']['rss_kib']/1024:.1f}MiB", flush=True)
                        assert process.returncode == 0, name
                    snapshot()
                    result = json.loads((output / f"{name}.oha.json").read_text())
                    assert not result["errorDistribution"], result["errorDistribution"]
                    assert set(result["statusCodeDistribution"]) == {"200"}
                    count = result["statusCodeDistribution"]["200"]
                    assert result["summary"]["successRate"] == 1
                    assert result["summary"]["totalData"] == count * expected_bytes
                    assert catalog.validate(current.base) == validation
                    windows = []
                    for a, b in zip(snapshots, snapshots[1:]):
                        elapsed = b["time"] - a["time"]
                        completed = b["metrics"]["completed"] - a["metrics"]["completed"]
                        windows.append({"start": a["time"]-snapshots[0]["time"], "seconds": elapsed,
                                        "completed": completed, "requests_per_second": completed/elapsed,
                                        "guest_us_per_request": (b["metrics"]["guest_nanoseconds"]-a["metrics"]["guest_nanoseconds"])/max(completed, 1)/1000})
                    report["runs"].append({"engine": engine, "repetition": repetition, "startup": current.startup,
                        "validation": validation, "oha": result, "snapshots": snapshots, "windows": windows})
                    print(f"{name} overall: {result['summary']['requestsPerSec']:.0f} RPS; all checks passed", flush=True)
                    save()
                finally:
                    if process is not None and process.poll() is None:
                        process.kill()
                        process.wait()
                    current.close()
        assert catalog.common.digest(source) == report["hashes"]["application"]
        assert catalog.common.digest(server) == report["hashes"]["server"]
        report["complete"] = True
    finally:
        save()


if __name__ == "__main__":
    main()
