#!/usr/bin/env python3
"""User-space instructions per JavaScript operation, Offscript against V8 jitless
(docs/tiered-execution.md, "Where run time goes").

Each case runs a loop of N iterations and of zero inside `run`, both engines
print the same result (checked), and the row is (N run - zero run) / N minus
the `empty` row, the best of three runs each. Offscript runs cached units
from a private cache filled by a first run, so compilation is not counted.

  bench/objects/op-costs.py --offscript target/release/offscript [--node node] [CASE ...]
"""
import argparse
import os
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

# name: (where the setup goes, setup, loop body, returned value)
#   local:   inside run(), before the loop
#   global:  top-level script declarations
#   closure: declarations of an enclosing function (the bundler pattern)
CASES = {
    'empty': ('local', '', '', 'n'),
    'read_own': ('local', 'const o = {x: 1, y: 2};', 't = o.x;', 't'),
    'write_own': ('local', 'const o = {x: 1, y: 2};', 'o.x = t;', 'o.x'),
    'read_inherited': ('local', 'class C { m() { return 1; } } const o = new C();', 't = o.m;', 'typeof t'),
    'read_poly4': ('local', 'const objs = [{x: 1}, {a: 0, x: 1}, {b: 0, x: 1}, {c: 0, x: 1}];',
                   't = objs[i & 3].x;', 't'),
    'call_direct': ('local', 'function f(a) { return a; }', 't = f(t);', 't'),
    'call_method': ('local', 'const o = { m(a) { return a; } };', 't = o.m(t);', 't'),
    'literal': ('local', '', 't = {x: t};', 'typeof t'),
    'array_read': ('local', 'const a = [1, 2, 3, 4, 5, 6, 7, 8];', 't = a[i & 7];', 't'),
    'add_boxed': ('local', 'const o = {x: 1000.5};', 't = o.x + 1;', 't'),
    'string_equal': ('local', "const a = 'abc', b = 'abd';", 't = (a === b);', 't'),
    'string_concat': ('local', '', "t = ('a' + i).length;", 't'),
    'map_get': ('local', "const m = new Map(); for (let j = 0; j < 64; j++) m.set('k' + j, j);",
                "t = m.get('k' + (i & 63));", 't'),
    'global_const_read': ('global', 'const o = {x: 1, y: 2};', 't = o.x;', 't'),
    'global_var_read': ('global', 'var o = {x: 1, y: 2};', 't = o.x;', 't'),
    'closure_const_read': ('closure', 'const o = {x: 1, y: 2};', 't = o.x;', 't'),
    'closure_call': ('closure', 'function f(a) { return a; }', 't = f(t);', 't'),
}


def source(case, n):
    where, setup, body, result = CASES[case]
    local = setup if where == 'local' else ''
    run = f'function run(n) {{ {local} let t = 0; for (let i = 0; i < n; i++) {{ {body} }} return {result}; }}'
    out = "const out = typeof print === 'function' ? print : console.log;"
    if where == 'global':
        return f'{out}\n{setup}\n{run}\nout(run({n}));\n'
    if where == 'closure':
        return f'{out}\n(function () {{ {setup}\n{run}\nout(run({n})); }})();\n'
    return f'{out}\n{run}\nout(run({n}));\n'


def instructions(command, env, repetitions=3):
    best = None
    for _ in range(repetitions):
        result = subprocess.run(['perf', 'stat', '-x,', '-e', 'instructions:u', *command],
                                env=env, capture_output=True, text=True, check=True)
        line = next(l for l in result.stderr.splitlines() if 'instructions' in l)
        value = int(line.split(',')[0])
        best = value if best is None else min(best, value)
    return best


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--offscript', required=True)
    parser.add_argument('--node', default='node')
    parser.add_argument('--qjs-wasm-host', help='QuickJS Wasm host (scripts/bench.py qjs-wasm setup)')
    parser.add_argument('--qjs-wasm', default='target/tools/quickjs-wasm/quickjs.wasm')
    parser.add_argument('--json', type=Path, help='write raw counts and net instructions')
    parser.add_argument('--repetitions', type=int, default=3)
    parser.add_argument('--iterations', type=int, default=2_000_000)
    parser.add_argument('--cpu', default='3', help='CPU to pin both engines to')
    parser.add_argument('cases', nargs='*')
    args = parser.parse_args()
    cases = args.cases or list(CASES)
    if 'empty' not in cases:
        cases.insert(0, 'empty')
    if args.iterations <= 0 or args.repetitions <= 0:
        parser.error('iterations and repetitions must be positive')
    with tempfile.TemporaryDirectory(prefix='op-costs-') as temporary:
        work = Path(temporary)
        env = dict(os.environ, OFFSCRIPT_CACHE_DIR=str(work / 'cache'))
        engines = {
            'offscript': ['taskset', '-c', args.cpu, str(Path(args.offscript).resolve()), 'run'],
            'v8 jitless': ['taskset', '-c', args.cpu, args.node, '--jitless'],
        }
        if args.qjs_wasm_host:
            # Its host writes the native cache beside the module. Never mutate
            # target/tools, which can link to a shared tool installation.
            module = work / 'quickjs.wasm'
            shutil.copyfile(args.qjs_wasm, module)
            engines['qjs wasm'] = ['taskset', '-c', args.cpu,
                                   str(Path(args.qjs_wasm_host).resolve()), str(module)]
        raw, rows = {}, {}
        for case in cases:
            counts = {name: [] for name in engines}
            for n in (args.iterations, 0):
                path = work / f'{case}-{n}.js'
                path.write_text(source(case, n))
                outputs = {name: subprocess.run([*command, str(path)], env=env,
                            capture_output=True, text=True, check=True).stdout
                           for name, command in engines.items()}
                if len(set(outputs.values())) != 1:
                    sys.exit(f'{case}: output mismatch: {outputs!r}')
                for name, command in engines.items():
                    counts[name].append(instructions([*command, str(path)], env, args.repetitions))
            raw[case] = counts
            rows[case] = {name: (values[0] - values[1]) / args.iterations
                          for name, values in counts.items()}
            print(f'measured {case}', file=sys.stderr, flush=True)
        net = {case: {name: value - (rows['empty'][name] if case != 'empty' else 0)
                      for name, value in values.items()} for case, values in rows.items()}
        print(f"{'case':<20}" + ''.join(f'{name:>14}' for name in engines))
        for case, values in net.items():
            print(f'{case:<20}' + ''.join(f'{value:>14.2f}' for value in values.values()))
        if args.json:
            args.json.write_text(json.dumps({'iterations': args.iterations,
                'repetitions': args.repetitions, 'cpu': args.cpu, 'commands': engines,
                'raw': raw, 'per_iteration': rows, 'net': net}, indent=2) + '\n')


if __name__ == '__main__':
    main()
