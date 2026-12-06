#!/usr/bin/env python3
"""Fixed-work async benchmarks: instructions and time per operation.

Each benchmark declares `var N = <count>;` and prints its result followed by
the milliseconds elapsed inside the program (Date.now()). The script compiles
it twice to Wasm, once with N and once with N = 0, runs both under
`perf stat -e instructions:u` and reports the difference per operation, so
compilation, Wasmtime start-up and setup cancel out. Time per operation is the
best in-program elapsed time over the repetitions divided by N.

    bench/async/run.py --offscript target/test262/offscript [--offscript OTHER] \
        [--cpu 18] [--repetitions 3] [NAME ...]
"""
import argparse
import pathlib
import re
import statistics
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent


def perf_run(offscript, wasm, cpu):
    command = ["perf", "stat", "-x,", "-e", "instructions:u"]
    if cpu is not None:
        command = ["taskset", "-c", str(cpu)] + command
    result = subprocess.run(
        command + [str(offscript), "run", str(wasm)],
        capture_output=True,
        text=True,
    )
    if result.returncode:
        sys.exit(f"{wasm}: exit {result.returncode}\n{result.stdout}\n{result.stderr}")
    counts = {}
    for line in result.stderr.splitlines():
        fields = line.split(",")
        if len(fields) > 2 and fields[0] and fields[0][0].isdigit():
            counts[fields[2]] = float(fields[0])
    words = result.stdout.split()
    elapsed = float(words[-1]) if words else 0.0
    return counts["instructions:u"], elapsed, result.stdout


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--offscript", action="append", required=True)
    parser.add_argument("--cpu", type=int, default=18)
    parser.add_argument("--repetitions", type=int, default=3)
    parser.add_argument("names", nargs="*")
    args = parser.parse_args()
    names = args.names or sorted(p.stem for p in HERE.glob("*.js"))
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp)
        print(f"{'benchmark':22} {'offscript':>12} {'ops':>7} {'instr/op':>10} {'us/op':>8}  output")
        for name in names:
            source = (HERE / f"{name}.js").read_text()
            match = re.search(r"var N = (\d+)", source)
            ops = int(match.group(1))
            zero = source.replace(match.group(0), "var N = 0", 1)
            for index, offscript in enumerate(args.offscript):
                wasm = {}
                for label, text in (("n", source), ("zero", zero)):
                    js = tmp / f"{name}-{label}.js"
                    js.write_text(text)
                    wasm[label] = tmp / f"{name}-{label}-{index}.wasm"
                    subprocess.run(
                        [offscript, "compile", str(js), "-o", str(wasm[label])],
                        check=True,
                        capture_output=True,
                    )
                instructions, times, output = [], [], ""
                for _ in range(args.repetitions):
                    n_instr, n_time, output = perf_run(offscript, wasm["n"], args.cpu)
                    z_instr, _, _ = perf_run(offscript, wasm["zero"], args.cpu)
                    instructions.append(n_instr - z_instr)
                    times.append(n_time)
                print(
                    f"{name:22} {pathlib.Path(offscript).name[-12:]:>12} {ops:>7} "
                    f"{statistics.median(instructions) / ops:>10.0f} "
                    f"{min(times) * 1000 / ops:>8.3f}  {output.strip()[:30]}"
                )


if __name__ == "__main__":
    main()
