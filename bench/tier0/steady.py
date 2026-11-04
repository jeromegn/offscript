#!/usr/bin/env python3
"""Zoo instruction drivers from perf-gate, with tier-up outside the perf window.
Reports linked eager versus linked threshold-2 execution, not whole-module scores.
"""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import statistics
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('gate', ROOT / 'scripts/perf-gate.py')
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)


def count(command, cpu, repetitions):
    samples = []
    for _ in range(repetitions):
        with tempfile.TemporaryDirectory(prefix='tier0-steady-') as directory:
            directory = Path(directory)
            ctl, ack, output = [directory / name for name in ('ctl', 'ack', 'perf')]
            os.mkfifo(ctl)
            os.mkfifo(ack)
            result = subprocess.run(['perf', 'stat', '-D', '-1', '--control', f'fifo:{ctl},{ack}', '-x,', '-o', str(output), '-e', 'instructions:u', '--', 'taskset', '-c', cpu, *map(str, command)],
                env=dict(os.environ, PROBE_PERF_CTL=str(ctl), PROBE_PERF_ACK=str(ack)), capture_output=True, text=True, timeout=600)
            if result.returncode:
                raise RuntimeError(f'{command}\n{result.stdout}\n{result.stderr}')
            sample = json.loads(result.stdout.splitlines()[-1])
            sample['instructions'] = int(next(line for line in output.read_text().splitlines() if 'instructions:u' in line).split(',')[0])
            samples.append(sample)
    return samples

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--probe', type=Path, required=True)
    p.add_argument('--cpu', default='10')
    p.add_argument('--output', type=Path, required=True)
    p.add_argument('--repetitions', type=int, default=3)
    args = p.parse_args()
    args.output.parent.mkdir(parents=True, exist_ok=True)
    work = args.output.parent / 'steady-inputs'
    work.mkdir(exist_ok=True)
    rows = {}
    for name, iterations in gate.ITERATIONS.items():
        source = (ROOT / 'vendor/javascript-zoo/bench' / f'{name}.js').read_text()
        full = gate.driver(source, iterations)
        # Keep the gate's exact deterministic RNG/setup/run/teardown workload.
        prefix = source[:source.rindex('BenchmarkSuite.RunSuites(')]
        body = full[len(prefix):]
        body = body[:body.rindex("print('ferroscript-perf-gate: done');")]
        path = work / f'{name}.js'
        path.write_text(prefix + '\nfunction __tier0Run() {\n' + body + '\n}\n')
        row = {}
        for policy in ('eager', '2'):
            samples = count([args.probe.resolve(), path.resolve(), policy, '1'], args.cpu, args.repetitions)
            row[policy] = {'samples': samples, 'instructions': statistics.median(sample['instructions'] for sample in samples), 'seconds': statistics.median(sample['seconds'] for sample in samples)}
        row['change_percent'] = (row['2']['instructions'] / row['eager']['instructions'] - 1) * 100
        row['wall_speed_change_percent'] = (row['eager']['seconds'] / row['2']['seconds'] - 1) * 100
        rows[name] = row
        print(name, row['change_percent'], flush=True)
        args.output.write_text(json.dumps({'cpu':args.cpu, 'rows': rows}, indent=2) + '\n')
    raise SystemExit(any(row['change_percent'] > 5 for row in rows.values()))

if __name__ == '__main__':
    main()
