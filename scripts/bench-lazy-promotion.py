#!/usr/bin/env python3
"""Measure promotion in release lazy_promotion example, with fresh Stores.

Runtime and initial-unit preparation are separate from three visit latencies.
Native Modules are shared in a bounded host cache; no guest state is reused.
This isolates translation/promotion, not browser worker or disk-cache latency.
"""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--cases', nargs='+', default=[
        'page-youtube-base', 'octane-mandreel', 'tooling-typescript-transpile'])
    parser.add_argument('--repetitions', type=int, default=3)
    parser.add_argument('--cpus', default='8,9')
    args = parser.parse_args()
    binary = args.binary.resolve()
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    sys.dont_write_bytecode = True
    spec = importlib.util.spec_from_file_location('bench', ROOT / 'scripts/bench.py')
    bench = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(bench)
    metadata = {'binary': str(binary), 'binary_sha256': hashlib.sha256(binary.read_bytes()).hexdigest(),
                'cpus': args.cpus, 'repetitions': args.repetitions, 'sources': {}}
    results = []
    for workload in bench.load_workloads(args.cases):
        source = output / (workload.id + '.js')
        source.write_text(bench.assemble(workload, 1, bench.fetch_workload(workload)))
        metadata['sources'][workload.id] = hashlib.sha256(source.read_bytes()).hexdigest()
        (output / 'metadata.json').write_text(json.dumps(metadata, indent=2) + '\n')
        for repeat in range(args.repetitions):
            stem = output / f'{workload.id}-{repeat}'
            env = dict(os.environ, FERROSCRIPT_LAZY_STATS='1', RAYON_NUM_THREADS='2')
            for key in ['FERROSCRIPT_LAZY', 'FERROSCRIPT_TIMINGS', 'FERROSCRIPT_LAZY_COALESCE',
                        'FERROSCRIPT_LAZY_EAGER', 'FERROSCRIPT_LAZY_TIER']:
                env.pop(key, None)
            with stem.with_suffix('.jsonl').open('w') as out, stem.with_suffix('.log').open('w') as err:
                run = subprocess.run(['taskset', '-c', args.cpus, str(binary), str(source)],
                                     stdout=out, stderr=err, env=env, timeout=1800)
            if run.returncode:
                raise RuntimeError(f'{stem}: exit {run.returncode}')
            rows = [json.loads(line) for line in stem.with_suffix('.jsonl').read_text().splitlines()]
            batches = {}
            current = None
            for line in stem.with_suffix('.log').read_text().splitlines():
                match = re.search(r'ferroscript-lazy-state: store (\d+)', line)
                if match:
                    current = int(match[1])
                match = re.search(r'ferroscript-lazy: batch \d+ .*: compile ([\d.]+) ms', line)
                if match:
                    entry = batches.setdefault(current, {'translation_ms': 0, 'batches': 0})
                    entry['translation_ms'] += float(match[1])
                    entry['batches'] += 1
            visits = [row for row in rows if 'visit' in row]
            if len(visits) != 6 or any(row['digest'] != visits[0]['digest'] for row in visits):
                raise RuntimeError(f'{stem}: incomplete visits/digest mismatch')
            for index, row in enumerate(visits):
                row.update(batches.get(index, {'translation_ms': 0, 'batches': 0}))
                if row['visit'] and row['native_misses']:
                    raise RuntimeError(f'{stem}: repeat native miss: {row}')
                if row['promoted'] and row['batches']:
                    raise RuntimeError(f'{stem}: promoted replay still translates: {row}')
            result = {'case': workload.id, 'repeat': repeat, 'rows': rows}
            results.append(result)
            (output / 'results.json').write_text(json.dumps(results, indent=2) + '\n')
            print(workload.id, repeat, 'visits ms:', [round(row['visit_ms'], 1) for row in visits], flush=True)
    print(output / 'results.json')


if __name__ == '__main__':
    main()
