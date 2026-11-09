#!/usr/bin/env python3
"""Counter windows around creation of retained Stores with loaded shared modules."""
import argparse
import json
import os
from pathlib import Path
import statistics
import subprocess

p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--probe', type=Path, required=True)
p.add_argument('--runtime', type=Path, required=True)
p.add_argument('--out', type=Path, required=True)
p.add_argument('--config', choices=['cli', 'bowser'], default='bowser')
p.add_argument('--pages', type=int, default=101)
p.add_argument('--repetitions', type=int, default=3)
p.add_argument('--cpu', default='20')
a = p.parse_args()
a.out.mkdir(parents=True, exist_ok=True)
env = dict(os.environ, FERROSCRIPT_PRECOMPILED_DIR=str(a.runtime.resolve()),
           FERROSCRIPT_CACHE_DIR=str(a.out.resolve() / 'cache'), TMPDIR=str(a.out.resolve()))
rows = {}
for phase in ('all', 'instantiate', 'run', 'globals', 'prelude'):
    command = [str(a.probe.resolve()), str(a.pages), phase, a.config]
    prime = subprocess.run(['taskset', '-c', a.cpu, *command], env=env, capture_output=True, text=True, timeout=600)
    if prime.returncode:
        raise RuntimeError(prime.stderr + prime.stdout)
    samples = []
    for i in range(a.repetitions):
        directory = a.out.resolve() / f'{phase}-{i}'
        directory.mkdir()
        ctl, ack, stat = [directory / n for n in ('ctl', 'ack', 'stat')]
        os.mkfifo(ctl)
        os.mkfifo(ack)
        result = subprocess.run(['perf', 'stat', '-D', '-1', '--control', f'fifo:{ctl},{ack}',
                                 '-x,', '-o', str(stat), '-e', 'instructions:u,page-faults', '--',
                                 'taskset', '-c', a.cpu, *command],
                                env=dict(env, PROBE_PERF_CTL=str(ctl), PROBE_PERF_ACK=str(ack)),
                                capture_output=True, text=True, timeout=600)
        (directory / 'stderr').write_text(result.stderr)
        if result.returncode:
            raise RuntimeError(result.stderr + result.stdout)
        sample = json.loads(result.stdout.splitlines()[-1])
        if 'STARTUP_RUNTIME' in env and not sample.get('fixture'):
            raise RuntimeError('rebuild the probe: explicit artifact selection is missing')
        for key, event in [('instructions', 'instructions:u'), ('faults', 'page-faults:u')]:
            sample[key] = int(next(line for line in stat.read_text().splitlines() if f',{event},' in line).split(',')[0])
        samples.append(sample)
    rows[phase] = {'samples':samples}
    for key in ('instructions', 'faults', 'anon_kib', 'minor_faults', 'seconds'):
        rows[phase][key + '_per_page'] = statistics.median(s[key] for s in samples) / a.pages
    (a.out / 'results.json').write_text(json.dumps(dict(config=a.config, pages=a.pages, cpu=a.cpu, rows=rows), indent=2) + '\n')
    print(phase, {k:v for k,v in rows[phase].items() if k != 'samples'}, flush=True)
