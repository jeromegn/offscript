#!/usr/bin/env python3
"""Compile-only QuickJS-NG reference with acknowledged instruction windows."""
import argparse
import json
import os
from pathlib import Path
import statistics
import subprocess
import tempfile

p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--probe', type=Path, required=True)
p.add_argument('--work', type=Path, required=True)
p.add_argument('--cpu', default='10')
p.add_argument('--repetitions', type=int, default=3)
p.add_argument('sources', type=Path, nargs='+')
a = p.parse_args()
a.work.mkdir(parents=True, exist_ok=True)
rows = {}
for source in a.sources:
    samples = []
    for _ in range(a.repetitions):
        with tempfile.TemporaryDirectory(dir=a.work.resolve()) as directory:
            directory = Path(directory)
            ctl, ack, output = [directory / name for name in ('ctl', 'ack', 'perf')]
            os.mkfifo(ctl)
            os.mkfifo(ack)
            run = subprocess.run(['perf', 'stat', '-D', '-1', '--control', f'fifo:{ctl},{ack}',
                '-x,', '-o', str(output), '-e', 'instructions:u', '--', 'taskset', '-c', a.cpu,
                str(a.probe.resolve()), str(source.resolve())],
                env=dict(os.environ, PROBE_PERF_CTL=str(ctl), PROBE_PERF_ACK=str(ack)),
                capture_output=True, text=True, check=True)
            sample = json.loads(run.stdout.splitlines()[-1])
            sample['instructions'] = int(next(line for line in output.read_text().splitlines()
                if 'instructions:u' in line).split(',')[0])
            samples.append(sample)
    rows[str(source)] = {'instructions': statistics.median(s['instructions'] for s in samples),
        'seconds': statistics.median(s['seconds'] for s in samples), 'samples': samples}
    (a.work / 'results.json').write_text(json.dumps({'cpu': a.cpu, 'rows': rows}, indent=2) + '\n')
    print(source.name, rows[str(source)]['instructions'], rows[str(source)]['seconds'], flush=True)
