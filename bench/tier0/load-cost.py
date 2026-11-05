#!/usr/bin/env python3
"""Disjoint cold-load phase costs, from acknowledged process-wide perf windows.
TMPDIR must name a directory inside this worktree. Shared runtime is seeded
before measurement; no program artifact or native unit is cached by the probe.
"""
import argparse
import json
import os
from pathlib import Path
import statistics
import tempfile
import subprocess
p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--probe', type=Path, required=True)
p.add_argument('--source', type=Path, required=True)
p.add_argument('--work', type=Path, required=True)
p.add_argument('--cpu', default='10')
p.add_argument('--repetitions', type=int, default=3)
p.add_argument('--phases', nargs='+', help='select independent phase windows')
a = p.parse_args()
a.work.mkdir(parents=True, exist_ok=True)
(a.work / 'tmp').mkdir(exist_ok=True)
env = dict(os.environ, TMPDIR=str((a.work/'tmp').resolve()), FERROSCRIPT_CACHE_DIR=str((a.work/'runtime-cache').resolve()), FERROSCRIPT_COMPILER_THREADS='1', RAYON_NUM_THREADS='1', FERROSCRIPT_QUICK_UNITS='1')
command = [str(a.probe.resolve()), str(a.source.resolve())]
subprocess.run(['taskset', '-c', a.cpu, *command, 'seed'], env=env, capture_output=True, text=True, check=True)
receipt = {'cpu':a.cpu, 'rows':{}}
for phase in a.phases or ['runtime','oxc parse','oxc scopes','oxc bytecode','tier0 whole-script parse/scopes/emission','parse syntax','parse scopes','frontend','native','instantiate','execute']:
    counts, runs = [], []
    for index in range(a.repetitions):
        with tempfile.TemporaryDirectory(dir=a.work/'tmp', prefix='phase-') as tmp:
            ctl, ack, output = [Path(tmp)/name for name in ('ctl','ack','perf')]
            os.mkfifo(ctl); os.mkfifo(ack)
            run = subprocess.run(['perf','stat','-D','-1','--control',f'fifo:{ctl},{ack}',
                '-x,','-o',str(output),'-e','instructions:u','--','taskset','-c',a.cpu,*command,phase],
                env=dict(env,PROBE_PERF_CTL=str(ctl.resolve()),PROBE_PERF_ACK=str(ack.resolve())),capture_output=True,text=True,check=True)
            counts.append(int(next(line for line in output.read_text().splitlines() if 'instructions:u' in line).split(',')[0]))
            runs.append(json.loads(run.stdout.splitlines()[-1]))
            (a.work / f'{phase.replace("/", "-")}-{index}.stderr').write_text(run.stderr)
    row = {'instructions':counts, 'seconds':[sum(r['seconds']) for r in runs], 'runs':runs}
    receipt['rows'][phase] = row
    (a.work / 'results.json').write_text(json.dumps(receipt,indent=2)+'\n')
    print(phase, statistics.median(counts), statistics.median(row['seconds']), flush=True)
