#!/usr/bin/env python3
"""Serial HTTP comparison with shared Rust transport and a separate Deno reference."""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import select
import shutil
import signal
import statistics
import subprocess
import time

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("http_memory", ROOT / "scripts/http_memory.py")
memory = importlib.util.module_from_spec(spec)
spec.loader.exec_module(memory)


def memory_snapshot(server, enabled=False):
    return ({"memory_details": memory.snapshot(server.process.pid, server.base,
               Path(f"/proc/{server.process.pid}/exe").resolve())} if enabled else {})


ROUTES = {"fixed": 0, "headers": 0, "echo": 1024, "json": 1024,
          "stream": 1024 * 1024, "upstream": 0, "parallel": 0}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def process_metrics(pid):
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    status = dict(line.split(":", 1) for line in Path(f"/proc/{pid}/status").read_text().splitlines())
    result = {"cpu_seconds": (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK"),
              "rss_kib": int(status["VmRSS"].split()[0]), "peak_rss_kib": int(status["VmHWM"].split()[0])}
    result.update({"minor_faults": int(fields[7]), "major_faults": int(fields[9]),
                   "threads": int(status["Threads"]),
                   "virtual_kib": int(status["VmSize"].split()[0]),
                   "page_tables_kib": int(status["VmPTE"].split()[0]),
                   "swap_kib": int(status["VmSwap"].split()[0])})
    try:
        rollup = dict(line.split(":", 1) for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines()[1:])
        for output, field in [("pss_kib", "Pss"), ("private_dirty_kib", "Private_Dirty"), ("anonymous_kib", "Anonymous")]:
            result[output] = int(rollup[field].split()[0])
        for output, field in [("lazy_free_kib", "LazyFree"), ("locked_kib", "Locked"),
                              ("private_clean_kib", "Private_Clean"), ("shared_clean_kib", "Shared_Clean")]:
            if field in rollup:
                result[output] = int(rollup[field].split()[0])
        # A kernel page-state distinction, not an application live-byte count.
        # The difference can still contain free allocator blocks; swapping is
        # possible even for anonymous pages that cannot simply be discarded.
        if "lazy_free_kib" in result:
            result["anonymous_not_lazy_free_kib"] = max(0, result["anonymous_kib"] - result["lazy_free_kib"])
        # VmRSS/VmHWM use approximate counters and can lag substantially. We
        # already walk smaps for PSS, so report its resident-page sum for both
        # engines. Retain the kernel counters for audit and legacy comparisons.
        result["status_rss_kib"] = result["rss_kib"]
        result["status_peak_rss_kib"] = result["peak_rss_kib"]
        result["rss_kib"] = int(rollup["Rss"].split()[0])
        result["peak_rss_kib"] = max(result["peak_rss_kib"], result["rss_kib"])
        result["rss_source"] = "smaps_rollup; peak=max(VmHWM,current Rss), sampled peak may miss brief spikes"
    except (OSError, KeyError, ValueError):
        pass
    return result


class Server:
    def __init__(self, command, output, name):
        self.err = (output / f"{name}.stderr").open("w")
        self.process = subprocess.Popen(command, cwd=ROOT, stdout=subprocess.PIPE,
                                        stderr=self.err, text=True)
        if not select.select([self.process.stdout], [], [], 180)[0]:
            self.process.kill()
            raise RuntimeError(f"Startup timeout: {command}")
        line = self.process.stdout.readline()
        try:
            self.startup = json.loads(line)
            self.base = "http://" + self.startup["address"]
        except Exception:
            self.close()
            raise RuntimeError(f"Startup failed: {command}; inspect {name}.stderr") from None
        self.output, self.name = output, name

    def close(self):
        if self.process.poll() is None:
            self.process.send_signal(signal.SIGTERM)
        try:
            remaining, _ = self.process.communicate(timeout=40)
        except subprocess.TimeoutExpired:
            self.process.kill()
            remaining, _ = self.process.communicate()
        if hasattr(self, "output"):
            (self.output / f"{self.name}.shutdown").write_text(remaining)
        self.err.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "target/http-baseline")
    parser.add_argument("--server", type=Path, default=ROOT / "target/release/ferroscript-http")
    parser.add_argument("--loadgen", type=Path, default=ROOT / "target/release/http-bench")
    parser.add_argument("--application", type=Path, default=ROOT / "examples/http/app.js")
    parser.add_argument("--source-lockfile", type=Path, default=ROOT / "Cargo.lock",
                        help="Cargo.lock from the server binary's source snapshot")
    parser.add_argument("--seconds", type=float, default=3)
    parser.add_argument("--repetitions", type=int, default=3)
    parser.add_argument("--concurrency", type=int, default=8)
    parser.add_argument("--workers", type=int, default=1)
    parser.add_argument("--engines", nargs="+", choices=["wasm", "quickjs", "native", "deno"],
                        default=["wasm", "quickjs", "native", "deno"])
    parser.add_argument("--routes", nargs="+", choices=ROUTES, default=list(ROUTES))
    parser.add_argument("--count-allocations", action="store_true", help="diagnostic run; do not compare its timings")
    args = parser.parse_args()
    if args.seconds <= 0 or args.concurrency <= 0 or args.repetitions <= 0:
        parser.error("duration, concurrency and repetitions must be positive")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    server, loadgen = args.server.resolve(), args.loadgen.resolve()
    source = args.application.resolve()
    deno = shutil.which("deno")
    if "deno" in args.engines and not deno:
        parser.error("Deno is requested but unavailable on PATH")
    deno_source = output / "deno-app.js"
    deno_source.write_text("""function serve(handler) {
      Deno.serve({hostname:'127.0.0.1',port:0,onListen:function (a) {
        console.log(JSON.stringify({address:a.hostname+':'+a.port}));
      }}, handler);
    }
    """ + source.read_text())
    report = {"protocol": "fresh server per engine/repetition; rotated engine order; serial loopback HTTP/1.1; persistent client connections",
              "limitations": "closed-loop load, shared development host, no CPU pinning; Deno uses its own transport and native web APIs; native Rust routes are buffered only",
              "versions": {"wasmtime": "50.0.0", "embedded_quickjs": "QuickJS-NG 0.16.2 via rquickjs 0.14.0",
                           "deno": subprocess.check_output([deno, "--version"], text=True).strip() if deno else None},
              "hashes": {"server": digest(server), "loadgen": digest(loadgen), "application": digest(source), "Cargo.lock": digest(args.source_lockfile.resolve())},
              "inputs": {"server": str(server), "loadgen": str(loadgen), "application": str(source),
                         "source_lockfile": str(args.source_lockfile.resolve())},
              "machine": dict(zip(["sysname", "nodename", "release", "version", "machine"], os.uname())),
              "settings": {"seconds": args.seconds, "concurrency": args.concurrency, "workers": args.workers,
                           "allocation_instrumented": args.count_allocations, "repetitions": args.repetitions,
                           "warmup_seconds": 0.3, "engines": args.engines, "routes": args.routes},
              "runs": [], "failures": [], "medians": {}}

    def save():
        for route in args.routes:
            report["medians"][route] = {}
            for engine in args.engines:
                rows = [r for r in report["runs"] if r["engine"] == engine and r["route"] == route]
                if rows:
                    report["medians"][route][engine] = {
                        "requests_per_second": statistics.median(r["requests_per_second"] for r in rows),
                        "p50_ms": statistics.median(r["latency_ms"]["p50"] for r in rows),
                        "p99_ms": statistics.median(r["latency_ms"]["p99"] for r in rows),
                        "server_cpu_us_per_request": statistics.median(r["server_cpu_us_per_request"] for r in rows),
                        "rss_kib": statistics.median(r["process_after"]["rss_kib"] for r in rows)}
        (output / "report.json").write_text(json.dumps(report, indent=2) + "\n")

    upstream = Server([str(server), "--engine", "native"], output, "upstream")
    try:
        for repetition in range(args.repetitions):
            order = args.engines[repetition % len(args.engines):] + args.engines[:repetition % len(args.engines)]
            for engine in order:
                name = f"{engine}-{repetition}"
                command = ([deno, "run", "--quiet", "--no-config", "--no-prompt", "--allow-net=127.0.0.1", str(deno_source)]
                           if engine == "deno" else [str(server), "--engine", engine, "--workers", str(args.workers)]
                           + (["--count-allocations"] if args.count_allocations else []) + [str(source)])
                current = Server(command, output, name)
                try:
                    for route in args.routes:
                        if engine == "native" and route not in ["fixed", "headers", "echo", "json"]:
                            continue
                        run = [str(loadgen), current.base, "/" + route, str(args.seconds), str(args.concurrency), str(ROUTES[route]), upstream.base + "/fixed"]
                        # Warm application code/GC independently, especially Deno's JIT.
                        warmup = subprocess.run(run[:3] + ["0.3"] + run[4:], capture_output=True, text=True, timeout=90)
                        if warmup.returncode:
                            report["failures"].append({"engine":engine,"repetition":repetition,"route":route,"stage":"correctness/warmup","stderr":warmup.stderr})
                            save()
                            print(f"{name} {route}: FAILED correctness/warmup",flush=True)
                            continue
                        before = process_metrics(current.process.pid)
                        result = subprocess.run(run, check=True, capture_output=True, text=True, timeout=120)
                        after = process_metrics(current.process.pid)
                        row = json.loads(result.stdout)
                        row.update(engine=engine, repetition=repetition, route=route, startup=current.startup,
                                   process_before=before, process_after=after, load_average=os.getloadavg(),
                                   server_cpu_us_per_request=(after["cpu_seconds"]-before["cpu_seconds"])*1e6/row["requests"])
                        mb, ma = row["metrics_before"], row["metrics_after"]
                        if isinstance(mb, dict) and isinstance(ma, dict):
                            row["metrics_per_request"] = {k: (ma[k]-mb[k])/row["requests"] for k in ma
                                                           if isinstance(ma[k], (int, float)) and k in mb}
                        report["runs"].append(row)
                        (output / f"{name}-{route}.json").write_text(json.dumps(row, indent=2) + "\n")
                        save()
                        print(f"{name} {route}: {row['requests_per_second']:.0f} req/s, p99 {row['latency_ms']['p99']:.2f} ms", flush=True)
                finally:
                    current.close()
    finally:
        upstream.close()
        save()


if __name__ == "__main__":
    main()
