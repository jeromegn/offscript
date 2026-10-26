#!/usr/bin/env python3
"""Profile a synchronous HTTP handler, separately from throughput measurements."""
import argparse
import json
import os
from pathlib import Path
import select
import shutil
import signal
import struct
import subprocess
import time

ROOT = Path(__file__).resolve().parent.parent


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("module", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--wasm-tools", default=shutil.which("wasm-tools"))
    parser.add_argument("--profile", type=Path, default=ROOT / "target/release/profile")
    parser.add_argument("--requests", type=int, default=15000)
    parser.add_argument("--seconds", type=int, default=8)
    parser.add_argument("--url", default="http://127.0.0.1:8080/api/products?category=fruit&inStock=true")
    parser.add_argument("--body-size", type=int, default=212)
    args = parser.parse_args()
    if not args.wasm_tools or args.requests < 1 or args.seconds < 1:
        parser.error("wasm-tools and positive requests/seconds are required")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    wat = subprocess.check_output([args.wasm_tools, "print", str(args.module.resolve())], text=True)
    headers = [["host", "127.0.0.1:8080"], ["accept", "*/*"], ["user-agent", "oha/1.16.0"]]
    compact = '(export "ferroscript.http.packet_version"' in wat
    if compact:
        def string(value):
            data = value.encode()
            return struct.pack("<I", len(data)) + data
        metadata = struct.pack("<I", 7) + string(args.url) + string("GET") + struct.pack("<I", len(headers))
        metadata += b"".join(string(name) + string(value) for name, value in headers)
    else:
        metadata = json.dumps({"method": "GET", "url": args.url, "headers": headers}, separators=(",", ":")).encode()
    packet = struct.pack("<5I", 1 | (1 << 31 if compact else 0), 1, 1, len(metadata), 0) + metadata
    escaped = "".join(f"\\{byte:02x}" for byte in packet)
    wrapper = f'''
      (global $catalog_profile_id (mut i32) (i32.const 0))
      (data $catalog_profile_packet "{escaped}")
      (func $catalog_profile_dispatch (param f64) (result f64)
        global.get $catalog_profile_id i32.eqz
        if
          memory.size i32.const 65536 i32.mul global.set $fs_http_in
          i32.const 64 memory.grow i32.const -1 i32.eq if unreachable end
          global.get $fs_http_in i32.const 2097152 i32.add global.set $fs_http_out
          global.get $fs_http_in i32.const 0 i32.const {len(packet)} memory.init $catalog_profile_packet
        end
        global.get $catalog_profile_id i32.const 1 i32.add global.set $catalog_profile_id
        global.get $fs_http_in global.get $catalog_profile_id i32.store offset=4
        i32.const {len(packet)} call $fs_http_dispatch drop
        global.get $fs_http_out i32.load i32.const 2147483647 i32.and i32.const 1 i32.ne if unreachable end
        global.get $fs_http_out i32.load offset=8 i32.const 200 i32.ne if unreachable end
        global.get $fs_http_out i32.load offset=16 i32.const {args.body_size} i32.ne if unreachable end
        f64.const 0)
      (export "ferroscript.benchmark" (func $catalog_profile_dispatch))
    '''
    point = wat.rindex(")")
    path = output / "profile.wat"
    path.write_text(wat[:point] + wrapper + wat[point:])
    command = [str(args.profile.resolve()), str(path), "0", str(args.requests)]
    # perf must be the workload's parent on systems with Yama ptrace_scope=1.
    # Start counters disabled so compiler CPU is excluded from guest samples.
    control_read, control_write = os.pipe()
    perf_command = ["perf", "record", "-e", "cycles:u", "-F", "499", "--user-callchains", "-g", "--call-graph", "fp",
                    "--delay=-1", "--control", f"fd:{control_read}", "-o", str(output / "perf.data"), "--"] + command
    process = subprocess.Popen(perf_command, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                               pass_fds=(control_read,), start_new_session=True)
    os.close(control_read)
    lines = []
    try:
        deadline = time.monotonic() + 180
        while True:
            if time.monotonic() > deadline:
                raise RuntimeError("profile startup timeout")
            if not select.select([process.stderr], [], [], 1)[0]:
                continue
            line = process.stderr.readline()
            if not line:
                raise RuntimeError("profile startup failed: " + "".join(lines))
            lines.append(line)
            if "Profile workload ready" in line:
                break
        print(lines[-1], end="", flush=True)
        children = Path(f"/proc/{process.pid}/task/{process.pid}/children").read_text().split()
        for pid in children:
            mapping = Path(f"/tmp/perf-{pid}.map")
            if mapping.exists():
                shutil.copy2(mapping, output / mapping.name)
        os.write(control_write, b"enable\n")
        time.sleep(args.seconds)
        if process.poll() is None:
            os.write(control_write, b"disable\n")
        stdout, stderr = process.communicate(timeout=180)
        (output / "stdout").write_text(stdout)
        (output / "guest-samples.txt").write_text("".join(lines) + stderr)
        if process.returncode:
            raise RuntimeError("profile execution failed: " + stderr)
        result = subprocess.run(["perf", "report", "--stdio", "--no-children", "--call-graph", "none", "--sort", "symbol", "-i", str(output / "perf.data")],
                                capture_output=True, text=True, check=True)
        (output / "perf-report.txt").write_text(result.stdout)
        (output / "perf-report.stderr").write_text(result.stderr)
        inclusive = subprocess.run(["perf", "report", "--stdio", "--children", "--call-graph", "none", "--sort", "symbol", "-i", str(output / "perf.data")],
                                   capture_output=True, text=True, check=True)
        (output / "perf-inclusive.txt").write_text(inclusive.stdout)
        print("\n".join(result.stdout.splitlines()[:45]), flush=True)
        (output / "metadata.json").write_text(json.dumps({"module": str(args.module.resolve()), "command": command,
            "native_sample_hz": 499, "sample_seconds": args.seconds, "compact_metadata": compact,
            "url": args.url, "expected_body_size": args.body_size,
            "limitations": "direct guest dispatch; no TCP; profile CLI also collects 1ms epoch stack samples (safe-point bias); diagnostic timing is not benchmark throughput"}, indent=2) + "\n")
    finally:
        os.close(control_write)
        if process.poll() is None:
            os.killpg(process.pid, signal.SIGTERM)
            process.communicate()


if __name__ == "__main__":
    main()
