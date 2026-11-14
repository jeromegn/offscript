#!/usr/bin/env python3
"""Console call instructions, subtracting two processes after a warmup batch.

Run in a memory-capped systemd scope. Engines visit alternately on one CPU;
stdout goes to /dev/null for each engine, including Node. Ferroscript compilation is cached. The shorter process supplies an initial
warmup batch; subtracting it largely removes Node's initial JIT work. Results include the raw counters used for every subtraction.
"""
import argparse
import json
import os
import pathlib
import statistics
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--baseline', required=True)
parser.add_argument('--candidate', required=True)
parser.add_argument('--node', action='store_true')
parser.add_argument('--out', required=True)
parser.add_argument('--cpu', default='16')
parser.add_argument('--repeats', type=int, default=5)
parser.add_argument('--calls', type=int, default=100000)
parser.add_argument('--warm-calls', type=int, default=100000)
args = parser.parse_args()
root = pathlib.Path(args.out).resolve()
root.mkdir(parents=True, exist_ok=True)
engines = [('baseline', str(pathlib.Path(args.baseline).resolve())),
           ('candidate', str(pathlib.Path(args.candidate).resolve()))]
if args.node:
    engines.append(('node', '/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'))
results = []
for kind, expression in [('string', '"a short string"'), ('number', '42')]:
    for count in [args.warm_calls, args.warm_calls + args.calls]:
        (root / f'{kind}-{count}.js').write_text(
            f'for(let i=0;i<{count};i++)console.log({expression});\n')

    def command(name, binary, count):
        script = str(root / f'{kind}-{count}.js')
        return [binary, script] if name == 'node' else [binary, 'run', script]

    for name, binary in engines:
        env = dict(os.environ, FERROSCRIPT_CACHE_DIR=str(root / name / 'cache'))
        for count in [args.warm_calls, args.warm_calls + args.calls]:
            subprocess.run(command(name, binary, count), env=env,
                           stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                           check=True, timeout=120)
    for repeat in range(args.repeats):
        for name, binary in engines:
            env = dict(os.environ, FERROSCRIPT_CACHE_DIR=str(root / name / 'cache'))
            counts = []
            for count in [args.warm_calls, args.warm_calls + args.calls]:
                stat = root / f'{kind}-{name}-{repeat}-{count}.perf'
                subprocess.run(['taskset', '-c', args.cpu, 'perf', 'stat', '-x,',
                                '-e', 'instructions:u', '-o', str(stat),
                                *command(name, binary, count)], env=env,
                               stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                               check=True, timeout=120)
                counts.append(int(next(line.split(',')[0]
                                       for line in stat.read_text().splitlines()
                                       if ',instructions:u,' in line)))
            row = dict(kind=kind, engine=name, repeat=repeat,
                       instructions_per_call=(counts[1] - counts[0]) / args.calls,
                       counts=counts)
            results.append(row)
            print(row, flush=True)
            (root / 'results.json').write_text(json.dumps(results, indent=2) + '\n')
print({kind: {name: statistics.median(row['instructions_per_call'] for row in results
                                    if row['kind'] == kind and row['engine'] == name)
              for name, _ in engines} for kind in ['string', 'number']})
