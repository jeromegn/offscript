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
    p.add_argument('--cli', type=Path, help='also report ordinary Zoo wall-clock scores')
    p.add_argument('--output', type=Path, required=True)
    p.add_argument('--repetitions', type=int, default=3)
    args = p.parse_args()
    args.output.parent.mkdir(parents=True, exist_ok=True)
    work = args.output.parent / 'steady-inputs'
    work.mkdir(exist_ok=True)
    rows = {}
    for name, iterations in gate.ITERATIONS.items():
        source = (ROOT / 'vendor/javascript-zoo/bench' / f'{name}.js').read_text()
        prefix = source[:source.rindex('BenchmarkSuite.RunSuites(')]
        inputs = {}
        for kind, count_value in [('run', iterations), ('setup', 0)]:
            full = gate.driver(source, count_value)
            body = full[len(prefix):]
            body = body[:body.rindex("print('ferroscript-perf-gate: done');")]
            path = work / f'{name}-{kind}.js'
            path.write_text(prefix + '\nfunction __tier0Run() {\n' + body + '\n}\n')
            inputs[kind] = path
        row = {}
        for policy in ('eager', '2'):
            samples = {kind:count([args.probe.resolve(), path.resolve(), policy, '1'], args.cpu, args.repetitions) for kind,path in inputs.items()}
            runs = statistics.median(sample['instructions'] for sample in samples['run'])
            setup = statistics.median(sample['instructions'] for sample in samples['setup'])
            seconds = statistics.median(sample['seconds'] for sample in samples['run']) - statistics.median(sample['seconds'] for sample in samples['setup'])
            row[policy] = {'samples':samples, 'run_instructions':runs, 'setup_instructions':setup, 'instructions':runs-setup, 'seconds':seconds}
        row['change_percent'] = (row['2']['instructions'] / row['eager']['instructions'] - 1) * 100
        row['wall_speed_change_percent'] = (row['eager']['seconds'] / row['2']['seconds'] - 1) * 100
        if args.cli:
            scores = {}
            for policy in ('eager', '2'):
                env = dict(os.environ, FERROSCRIPT_CACHE_DIR=str(args.output.parent.resolve() / 'steady-score-cache' / policy), FERROSCRIPT_COMPILER_THREADS='1', RAYON_NUM_THREADS='1')
                env.pop('FERROSCRIPT_TIER_THRESHOLD', None)
                env.pop('FERROSCRIPT_LAZY', None)
                command = ['taskset', '-c', args.cpu, str(args.cli.resolve()), 'run']
                if policy == '2':
                    command.append('--tiered')
                    env['FERROSCRIPT_TIER_THRESHOLD'] = '2'
                command.extend([str(ROOT / 'vendor/javascript-zoo/bench' / f'{name}.js'), '--gc-heap-mib', '8'])
                score_run = subprocess.run(command, env=env, capture_output=True, text=True, timeout=600)
                if score_run.returncode:
                    raise RuntimeError(score_run.stderr + score_run.stdout)
                import re
                match = re.search(r'^([^:]+): ([0-9.e+]+)$', score_run.stdout, re.M)
                if not match:
                    raise RuntimeError(score_run.stdout)
                scores[policy] = {'label':match[1], 'score':float(match[2]), 'stdout':score_run.stdout}
            row['zoo_scores'] = scores
        rows[name] = row
        print(name, row['change_percent'], flush=True)
        args.output.write_text(json.dumps({'cpu':args.cpu, 'rows': rows}, indent=2) + '\n')
    raise SystemExit(any(row['change_percent'] > 5 for row in rows.values()))

if __name__ == '__main__':
    main()
