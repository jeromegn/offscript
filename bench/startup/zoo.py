#!/usr/bin/env python3
"""Focused Zoo instruction comparison; shared runtimes and native units primed.
Uses the gate's exact deterministic drivers, without changing the gate.
"""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import statistics
import subprocess

root = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('gate', root / 'scripts/perf-gate.py')
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)
p = argparse.ArgumentParser(description=__doc__)
for key in ('candidate', 'reference', 'candidate-runtime', 'reference-runtime', 'out'):
    p.add_argument('--' + key, type=Path, required=True)
p.add_argument('--cpu', default='20')
p.add_argument('--repetitions', type=int, default=3)
a = p.parse_args()
a.out.mkdir(parents=True, exist_ok=True)
rows = {}
for name, iterations in gate.ITERATIONS.items():
    original = (root / f'vendor/javascript-zoo/bench/{name}.js').read_text()
    sources = {}
    for kind, count in [('setup', 0), ('run', iterations)]:
        source = a.out.resolve() / f'{name}-{kind}.js'
        source.write_text(gate.driver(original, count))
        sources[kind] = source
    counts = {label: {} for label in ('reference', 'candidate')}
    for kind, source in sources.items():
        for label in counts:
            binary = getattr(a, label).resolve()
            runtime = getattr(a, label + '_runtime').resolve()
            env = dict(os.environ, FERROSCRIPT_PRECOMPILED_DIR=str(runtime),
                       FERROSCRIPT_CACHE_DIR=str(a.out.resolve() / label / 'cache'),
                       TMPDIR=str(a.out.resolve()), FERROSCRIPT_COMPILER_THREADS='1', RAYON_NUM_THREADS='1')
            cmd = [str(binary), 'run', str(source)]
            prime = subprocess.run(['taskset', '-c', a.cpu, *cmd], env=env, capture_output=True, text=True, timeout=600)
            if prime.returncode or gate.DRIVER_DONE not in prime.stdout:
                raise RuntimeError(prime.stderr + prime.stdout)
            values = []
            for i in range(a.repetitions):
                stat = a.out.resolve() / f'{name}-{kind}-{label}-{i}.perf'
                result = subprocess.run(['perf', 'stat', '-x,', '-o', str(stat), '-e', 'instructions:u', '--',
                                         'taskset', '-c', a.cpu, *cmd], env=env, capture_output=True, text=True, timeout=600)
                if result.returncode or gate.DRIVER_DONE not in result.stdout:
                    raise RuntimeError(result.stderr + result.stdout)
                values.append(int(next(line for line in stat.read_text().splitlines() if ',instructions:u,' in line).split(',')[0]))
            counts[label][kind] = values
    row = {'samples':counts}
    for label, samples in counts.items():
        row[label] = statistics.median(samples['run']) - statistics.median(samples['setup'])
    row['change_percent'] = 100 * (row['candidate'] / row['reference'] - 1)
    rows[name] = row
    (a.out / 'results.json').write_text(json.dumps(rows, indent=2) + '\n')
    print(name, row['reference'], row['candidate'], round(row['change_percent'], 3), flush=True)
raise SystemExit(any(row['change_percent'] > 1 for row in rows.values()))
