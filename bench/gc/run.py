#!/usr/bin/env python3
"""Allocation and collection benchmarks: instructions, collections, copied bytes, peak RSS.

Each benchmark here declares `var N = <count>;`. The script compiles it twice,
with N and with N = 0, and reports user-space instructions of the first minus
the second (`perf stat -e instructions:u`), so compilation, Wasmtime start-up
and setup cancel out. A third run of the N program with FERROSCRIPT_TIMINGS=1
reads the collector's counters (collections, bytes that survived them, time in
the collector, heap capacity) and the process's peak resident set size.
`--zoo` adds the performance gate's fixed-iteration Zoo drivers (iterations
against zero iterations, as scripts/perf-gate.py counts them).

    bench/gc/run.py --ferro target/test262/ferroscript [--ferro OTHER] \
        [--gc-heap-mib 8] [--cpu 18] [--zoo] [NAME ...]
"""
import argparse
import os
import pathlib
import re
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
ZOO = HERE.parent.parent / 'vendor/javascript-zoo/bench'
# scripts/perf-gate.py's iterations.
ZOO_ITERATIONS = {'raytrace': 4, 'richards': 30, 'navier-stokes': 3, 'deltablue': 20, 'splay': 60, 'crypto': 1}


def zoo_driver(source, iterations):
    start = source.rindex('BenchmarkSuite.RunSuites(')
    return source[:start] + f'''
BenchmarkSuite.ResetRNG();
for (var __fsSuite = 0; __fsSuite < BenchmarkSuite.suites.length; __fsSuite++) {{
  var __fsBenchmarks = BenchmarkSuite.suites[__fsSuite].benchmarks;
  for (var __fsIndex = 0; __fsIndex < __fsBenchmarks.length; __fsIndex++) {{
    var __fsBenchmark = __fsBenchmarks[__fsIndex];
    __fsBenchmark.Setup();
    for (var __fsRun = 0; __fsRun < {iterations}; __fsRun++) __fsBenchmark.run();
    __fsBenchmark.TearDown();
  }}
}}
print('done');
'''


def run(command, cpu, env=None):
    """(stdout, stderr, peak RSS in KiB) of a command pinned to cpu."""
    if cpu is not None:
        command = ['taskset', '-c', str(cpu)] + command
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        process = subprocess.Popen(command, stdout=out, stderr=err, env=env)
        _, status, usage = os.wait4(process.pid, 0)
        process.returncode = os.waitstatus_to_exitcode(status)
        out.seek(0)
        err.seek(0)
        stdout, stderr = out.read().decode(), err.read().decode()
    if process.returncode:
        sys.exit(f'{command}: exit {process.returncode}\n{stdout[-2000:]}\n{stderr[-2000:]}')
    return stdout, stderr, usage.ru_maxrss


def instructions(ferro, wasm, heap, cpu):
    with tempfile.NamedTemporaryFile('r', suffix='.csv') as stat:
        run(['perf', 'stat', '-x,', '-e', 'instructions:u', '-o', stat.name, '--',
             str(ferro), 'run', str(wasm), '--gc-heap-mib', str(heap)], cpu)
        for line in pathlib.Path(stat.name).read_text().splitlines():
            fields = line.split(',')
            if len(fields) > 2 and fields[2].startswith('instructions'):
                return int(fields[0])
    sys.exit(f'{wasm}: no instruction count')


def collector(ferro, wasm, heap, cpu):
    env = dict(os.environ, FERROSCRIPT_TIMINGS='1')
    _, stderr, peak = run([str(ferro), 'run', str(wasm), '--gc-heap-mib', str(heap)], cpu, env)
    line = next((l for l in stderr.splitlines() if l.startswith('[timings] gc ')), '')
    counters = {k: int(v) for k, v in re.findall(r'(\w+)=(\d+)', line)}
    counters['peak_rss_kib'] = peak
    # The run phase's peak over the resident set when it started: the GC
    # heap's touched pages and whatever else the program itself allocates,
    # without the compiler's and Wasmtime's own memory.
    phases = {name.strip(): (int(rss), int(peak)) for name, rss, peak in re.findall(
        r'^\[timings\] (\S.*?)\s+[0-9.]+ ms\s+rss\s+(\d+) MiB\s+peak\s+(\d+) MiB', stderr, re.M)}
    start = phases.get('load runtime and instantiate', (0, 0))[0]
    counters['run_rss_growth_mib'] = phases.get('run', (0, 0))[1] - start
    return counters


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--ferro', action='append', required=True)
    parser.add_argument('--gc-heap-mib', type=int, default=8)
    parser.add_argument('--cpu', type=int, default=18)
    parser.add_argument('--zoo', action='store_true')
    parser.add_argument('names', nargs='*')
    args = parser.parse_args()
    programs = {}
    for path in sorted(HERE.glob('*.js')):
        source = path.read_text()
        match = re.search(r'var N = (\d+);', source)
        programs[path.stem] = (source, source.replace(match.group(0), 'var N = 0;', 1))
    if args.zoo:
        for name, iterations in ZOO_ITERATIONS.items():
            source = (ZOO / f'{name}.js').read_text()
            programs[name] = (zoo_driver(source, iterations), zoo_driver(source, 0))
    names = args.names or list(programs)
    print(f'{"benchmark":15} {"ferro":>14} {"instr M":>9} {"GCs":>5} {"setup GCs":>9} {"copied MB":>10} '
          f'{"GC ms":>8} {"heap MiB":>8} {"resident MiB":>12}')
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp)
        for name in names:
            work, zero = programs[name]
            for index, ferro in enumerate(args.ferro):
                wasm = {}
                for label, text in (('n', work), ('zero', zero)):
                    js = tmp / f'{name}-{label}.js'
                    js.write_text(text)
                    wasm[label] = tmp / f'{name}-{label}-{index}.wasm'
                    subprocess.run([ferro, 'compile', str(js), '-o', str(wasm[label])], check=True,
                                   capture_output=True)
                count = (instructions(ferro, wasm['n'], args.gc_heap_mib, args.cpu)
                         - instructions(ferro, wasm['zero'], args.gc_heap_mib, args.cpu))
                gc = collector(ferro, wasm['n'], args.gc_heap_mib, args.cpu)
                setup = collector(ferro, wasm['zero'], args.gc_heap_mib, args.cpu)
                print(f'{name:15} {pathlib.Path(ferro).name[-14:]:>14} {count / 1e6:>9.1f} '
                      f'{gc.get("collections", 0):>5} {setup.get("collections", 0):>9} '
                      f'{gc.get("surviving_bytes", 0) / 1e6:>10.1f} '
                      f'{gc.get("collection_nanoseconds", 0) / 1e6:>8.1f} '
                      f'{gc.get("capacity", 0) / 2**20:>8.0f} {gc.get("resident_bytes", 0) / 2**20:>12.1f}', flush=True)


if __name__ == '__main__':
    main()
