#!/usr/bin/env python3
"""Map and Set microbenchmarks: user-space instructions per operation.

Each case runs ROUNDS rounds of an operation over a collection of SIZE keys
(10, 1,000 and 100,000 by default) and is compiled twice, with its rounds and
with zero rounds; the difference of the two `perf stat -e instructions:u`
counts, divided by rounds * size, is the cost of one operation, with
compilation, start-up and setup (building the keys and the filled
collection) cancelled out. Runs use an 8 MiB initial GC heap, as the
performance gate does, so collections count, and a fresh native-code cache
each, so every run compiles its module.

    bench/collections/run.py --offscript target/test262/offscript [--offscript OTHER] \
        [--qjs PATH] [--sizes 10,1000,100000] [--keys int,str,obj] [--cpus 8-15] [--jobs 4] [CASE ...]

`--qjs` runs the same scripts under a QuickJS-NG `qjs` binary (its
instructions include parsing, which the zero-round run cancels too).
"""
import argparse
import concurrent.futures
import os
import pathlib
import subprocess
import sys
import tempfile

# Operations per case: rounds * size is about this many.
OPERATIONS = 1_000_000

KEYS = {
    'int': 'function key(i) { return i; }',
    'str': "function key(i) { return 'key' + i; }",
    'obj': 'function key(i) { return {i: i}; }',
}

# name: (setup, body of one round). `K` holds SIZE keys, `M` SIZE keys that
# are absent, `S` the sink. Setup builds `m` (a Map of K[i] -> i) or `s` (a
# Set of K) when the case uses one.
CASES = {
    'map.set.new': ('', 'var m = new Map(); for (var i = 0; i < SIZE; i++) m.set(K[i], i); S += m.size;'),
    'map.set.overwrite': ('MAP', 'for (var i = 0; i < SIZE; i++) m.set(K[i], i + r);'),
    'map.get': ('MAP', 'for (var i = 0; i < SIZE; i++) S += m.get(K[i]);'),
    'map.has.miss': ('MAP', 'for (var i = 0; i < SIZE; i++) if (m.has(M[i])) S++;'),
    'map.delete.set': ('MAP', 'for (var i = 0; i < SIZE; i++) m.delete(K[i]); for (var i = 0; i < SIZE; i++) m.set(K[i], i);'),
    'map.forof': ('MAP', 'for (var e of m) S += e[1];'),
    'map.values': ('MAP', 'for (var v of m.values()) S += v;'),
    'map.forEach': ('MAP', 'm.forEach(function (v) { S += v; });'),
    'map.destructure': ('MAP', 'for (var [k, v] of m) S += v;'),
    'map.spread': ('MAP', 'S += [...m.keys()].length;'),
    'map.from': ('', 'S += new Map(E).size;'),
    'set.add.new': ('', 'var s = new Set(); for (var i = 0; i < SIZE; i++) s.add(K[i]); S += s.size;'),
    'set.has': ('SET', 'for (var i = 0; i < SIZE; i++) if (s.has(K[i])) S++;'),
    'set.forof': ('SET', 'for (var v of s) S++;'),
    'set.from': ('', 'S += new Set(K).size;'),
    # Not collections: the Array iterator paths that Map entries go through.
    'array.forof': ('', 'for (var v of K) S++;'),
    'array.destructure': ('', 'for (var i = 0; i < SIZE; i++) { var [a, b] = E[i]; S += b; }'),
}


def program(case, size, keys, rounds):
    setup, body = CASES[case]
    lines = [
        KEYS[keys],
        f'var SIZE = {size}, ROUNDS = {rounds};',
        '(function () {',
        '  var K = [], M = [], E = [], S = 0;',
        '  for (var i = 0; i < SIZE; i++) { K.push(key(i)); M.push(key(i + SIZE)); E.push([K[i], i]); }',
    ]
    if setup == 'MAP':
        lines.append('  var m = new Map(); for (var i = 0; i < SIZE; i++) m.set(K[i], i);')
    if setup == 'SET':
        lines.append('  var s = new Set(); for (var i = 0; i < SIZE; i++) s.add(K[i]);')
    lines += [
        '  for (var r = 0; r < ROUNDS; r++) { ' + body.replace('SIZE', 'SIZE') + ' }',
        '  console.log(typeof S === "number" ? "done" : S);',
        '})();',
    ]
    return '\n'.join(lines) + '\n'


def run(command, cpu):
    if cpu is not None:
        command = ['taskset', '-c', str(cpu)] + command
    # `run` caches each module's native code; a fresh cache directory per
    # process keeps every run cold, so compilation cancels out exactly.
    with tempfile.TemporaryDirectory() as cache:
        env = dict(os.environ, OFFSCRIPT_CACHE_DIR=cache)
        result = subprocess.run(command, capture_output=True, text=True, env=env)
    if result.returncode:
        sys.exit(f'{command}: exit {result.returncode}\n{result.stdout[-2000:]}\n{result.stderr[-2000:]}')
    return result


def instructions(command, cpu):
    with tempfile.NamedTemporaryFile('r', suffix='.csv') as stat:
        run(['perf', 'stat', '-x,', '-e', 'instructions:u', '-o', stat.name, '--'] + command, cpu)
        for line in pathlib.Path(stat.name).read_text().splitlines():
            fields = line.split(',')
            if len(fields) > 2 and fields[2].startswith('instructions'):
                return int(fields[0])
    sys.exit(f'{command}: no instruction count')


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--offscript', action='append', default=[])
    parser.add_argument('--qjs')
    parser.add_argument('--sizes', default='10,1000,100000')
    parser.add_argument('--keys', default='int,str')
    parser.add_argument('--cpus', default=None, help='taskset CPU list for every process')
    parser.add_argument('--gc-heap-mib', type=int, default=8)
    parser.add_argument('--jobs', type=int, default=4)
    parser.add_argument('cases', nargs='*')
    args = parser.parse_args()
    engines = [(pathlib.Path(f).name, 'offscript', f) for f in args.offscript]
    if args.qjs:
        engines.append(('qjs', 'qjs', args.qjs))
    cases = args.cases or list(CASES)
    sizes = [int(s) for s in args.sizes.split(',')]
    print(f'{"case":20} {"keys":4} {"size":>7} ' + ' '.join(f'{name[-16:]:>16}' for name, _, _ in engines))
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp)

        def measure(job):
            case, keys, size, index, (name, kind, path) = job
            rounds = max(1, OPERATIONS // size)
            total = []
            for label, n in (('n', rounds), ('zero', 0)):
                js = tmp / f'{case}-{keys}-{size}-{label}-{index}.js'
                js.write_text(program(case, size, keys, n))
                if kind == 'offscript':
                    wasm = tmp / f'{case}-{keys}-{size}-{label}-{index}.wasm'
                    run([path, 'compile', str(js), '-o', str(wasm)], args.cpus)
                    command = [path, 'run', str(wasm), '--gc-heap-mib', str(args.gc_heap_mib)]
                else:
                    command = [path, str(js)]
                total.append(instructions(command, args.cpus))
            return (total[0] - total[1]) / (rounds * size)

        rows = [(case, keys, size) for case in cases for keys in args.keys.split(',') for size in sizes]
        jobs = [row + (index, engine) for row in rows for index, engine in enumerate(engines)]
        with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
            results = iter(pool.map(measure, jobs))
            for case, keys, size in rows:
                counts = [next(results) for _ in engines]
                print(f'{case:20} {keys:4} {size:>7} ' + ' '.join(f'{c:>16.0f}' for c in counts), flush=True)

if __name__ == '__main__':
    main()
