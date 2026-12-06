#!/usr/bin/env python3
"""Framework-like object workloads: many distinct literal layouts.

Generates a program with LAYOUTS factory functions, each returning an object
literal whose keys are `id` followed by 2 to 8 names drawn from a
200-name vocabulary (a deterministic generator), so a program has thousands of
shapes, as bundled framework code does. OBJECTS objects are created round-robin
over the layouts and kept. Each case then runs ROUNDS passes over them and is
measured as ROUNDS versus zero rounds (`perf stat -e instructions:u`), per object
per pass:

  create   make the objects again (`held[i] = makers[i % LAYOUTS](i)`)
  read     `s += held[i].id`, one megamorphic site
  write    `held[i].id = i`
  has      `'id' in held[i]`
  keys     `Object.keys(held[i]).length`
  describe `Object.getOwnPropertyDescriptor(held[i], 'id')`
  delete   `delete held[i].id; held[i].id = i`

    bench/objects/shapes.py --offscript target/release/offscript [--offscript OTHER] \
        [--layouts 2000] [--objects 20000] [--cpus 8-15] [CASE ...]

`--print LAYOUTS` writes the program (zero rounds) to stdout instead.
"""
import argparse
import concurrent.futures
import os
import pathlib
import subprocess
import sys
import tempfile

BODIES = {
    'create': 'for (var i = 0; i < N; i++) held[i] = makers[i % L](i);',
    'read': 'for (var i = 0; i < N; i++) s += held[i].id;',
    'write': 'for (var i = 0; i < N; i++) held[i].id = i;',
    'has': "for (var i = 0; i < N; i++) if ('id' in held[i]) s++;",
    'keys': 'for (var i = 0; i < N; i++) s += Object.keys(held[i]).length;',
    'describe': "for (var i = 0; i < N; i++) if (Object.getOwnPropertyDescriptor(held[i], 'id').writable) s++;",
    'delete': 'for (var i = 0; i < N; i++) { delete held[i].id; held[i].id = i; }',
}


def layouts(count):
    """Key lists: `id`, then 2 to 8 distinct vocabulary names."""
    state = 12345
    result = []
    for _ in range(count):
        state = (state * 1103515245 + 12345) % 2147483648
        extra = 2 + state % 7
        names = []
        while len(names) < extra:
            state = (state * 1103515245 + 12345) % 2147483648
            name = f'k{state % 200}'
            if name not in names:
                names.append(name)
        result.append(['id'] + names)
    return result


def program(layout_count, objects, case, rounds):
    lines = []
    for index, keys in enumerate(layouts(layout_count)):
        fields = ', '.join(f'{key}: v' for key in keys)
        lines.append(f'function m{index}(v) {{ return {{{fields}}}; }}')
    lines.append('var makers = [' + ', '.join(f'm{i}' for i in range(layout_count)) + '];')
    lines.append(f'var L = {layout_count}, N = {objects}, held = new Array(N);')
    lines.append('(function () {')
    lines.append('  var s = 0;')
    lines.append('  for (var i = 0; i < N; i++) held[i] = makers[i % L](i);')
    if case:
        lines.append(f'  for (var r = 0; r < {rounds}; r++) {{ {BODIES[case]} }}')
    lines.append("  console.log(s >= 0 ? 'done' : s);")
    lines.append('})();')
    return '\n'.join(lines) + '\n'


def instructions(command, cpus):
    if cpus:
        command = ['taskset', '-c', cpus] + command
    with tempfile.TemporaryDirectory() as cache, tempfile.NamedTemporaryFile('r', suffix='.csv') as stat:
        env = dict(os.environ, OFFSCRIPT_CACHE_DIR=cache)
        result = subprocess.run(['perf', 'stat', '-x,', '-e', 'instructions:u', '-o', stat.name, '--'] + command,
                                capture_output=True, text=True, env=env)
        if result.returncode:
            sys.exit(f'{command}: exit {result.returncode}\n{result.stderr[-2000:]}')
        for line in pathlib.Path(stat.name).read_text().splitlines():
            fields = line.split(',')
            if len(fields) > 2 and fields[2].startswith('instructions'):
                return int(fields[0])
    sys.exit(f'{command}: no instruction count')


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--offscript', action='append', default=[])
    parser.add_argument('--layouts', type=int, default=2000)
    parser.add_argument('--objects', type=int, default=20000)
    parser.add_argument('--rounds', type=int, default=20)
    parser.add_argument('--cpus')
    parser.add_argument('--jobs', type=int, default=4)
    parser.add_argument('--gc-heap-mib', type=int, default=8)
    parser.add_argument('--print', action='store_true')
    parser.add_argument('cases', nargs='*')
    args = parser.parse_args()
    if args.print:
        sys.stdout.write(program(args.layouts, args.objects, None, 0))
        return
    cases = args.cases or list(BODIES)
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp)

        def measure(job):
            case, index, offscript = job
            counts = []
            for rounds in (args.rounds, 0):
                js = tmp / f'{case}-{rounds}-{index}.js'
                js.write_text(program(args.layouts, args.objects, case, rounds))
                wasm = js.with_suffix('.wasm')
                subprocess.run([offscript, 'compile', str(js), '-o', str(wasm)], check=True, capture_output=True)
                counts.append(instructions([offscript, 'run', str(wasm), '--gc-heap-mib', str(args.gc_heap_mib)], args.cpus))
            return (counts[0] - counts[1]) / (args.rounds * args.objects)

        jobs = [(case, index, offscript) for case in cases for index, offscript in enumerate(args.offscript)]
        with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
            results = iter(pool.map(measure, jobs))
            print(f'{"case":10} ' + ' '.join(f'{pathlib.Path(f).name[-24:]:>24}' for f in args.offscript))
            for case in cases:
                print(f'{case:10} ' + ' '.join(f'{next(results):>24.0f}' for _ in args.offscript), flush=True)


if __name__ == '__main__':
    main()
