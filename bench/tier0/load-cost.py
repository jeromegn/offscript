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
import shutil
import tempfile
import subprocess
p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--probe', type=Path, required=True)
p.add_argument('--source', type=Path, required=True)
p.add_argument('--work', type=Path, required=True)
p.add_argument('--cpu', default='10')
p.add_argument('--repetitions', type=int, default=3)
p.add_argument('--phases', nargs='+', help='select independent phase windows')
p.add_argument('--config', choices=['cli','bowser'], default='cli')
p.add_argument('--host', choices=['embedding','cli'], default='embedding')
p.add_argument('--shared-engines', action='store_true', help='seed fixed engine native artifacts alongside the shared runtime; program caches stay cold')
a = p.parse_args()
a.work.mkdir(parents=True, exist_ok=True)
(a.work / 'tmp').mkdir(exist_ok=True)
env = dict(os.environ, TMPDIR=str((a.work/'tmp').resolve()), FERROSCRIPT_CACHE_DIR=str((a.work/'runtime-cache').resolve()), FERROSCRIPT_COMPILER_THREADS='1', RAYON_NUM_THREADS='1', FERROSCRIPT_QUICK_UNITS='1', PROBE_CONFIG=a.config, PROBE_HOST=a.host)
command = [str(a.probe.resolve()), str(a.source.resolve())]
warm = a.work / 'warm.js'
warm.write_text("/a/.test('a'); new Intl.NumberFormat('en').format(1); Temporal.Now.instant(); 'a'.normalize(); print(0);\n" if a.shared_engines else 'print(0);\n')
subprocess.run(['taskset', '-c', a.cpu, command[0], str(warm.resolve()), 'seed'], env=env, capture_output=True, text=True, check=True)
seed = a.work / 'runtime-cache' / 'runtimes'
receipt = {'cpu':a.cpu, 'configuration':a.config, 'host':a.host, 'shared_engines':a.shared_engines, 'seed_artifacts':sorted(path.name for path in seed.glob('runtime-*')), 'rows':{}}
for phase in a.phases or ['total','runtime','engine regex compile','engine intl compile','oxc parse','oxc scopes','oxc bytecode','tier0 whole-script parse/scopes/emission','parse syntax','parse scopes','frontend','native','instantiate','execute']:
    counts, runs = [], []
    for index in range(a.repetitions):
        with tempfile.TemporaryDirectory(dir=a.work/'tmp', prefix='phase-') as tmp:
            cache = Path(tmp) / 'cache' / 'runtimes'
            cache.mkdir(parents=True, mode=0o700)
            for path in seed.glob('runtime-*'):
                shutil.copyfile(path, cache / path.name)
                (cache / path.name).chmod(0o600)
            ctl, ack, output = [Path(tmp)/name for name in ('ctl','ack','perf')]
            os.mkfifo(ctl); os.mkfifo(ack)
            run = subprocess.run(['perf','stat','-D','-1','--control',f'fifo:{ctl},{ack}',
                '-x,','-o',str(output),'-e','instructions:u','--','taskset','-c',a.cpu,*command,phase],
                env=dict(env,FERROSCRIPT_CACHE_DIR=str(cache.parent.resolve()),PROBE_PERF_CTL=str(ctl.resolve()),PROBE_PERF_ACK=str(ack.resolve())),capture_output=True,text=True,check=True)
            count = next(line for line in output.read_text().splitlines() if 'instructions:u' in line).split(',')[0]
            counts.append(0 if count == '<not counted>' else int(count))
            runs.append(json.loads(run.stdout.splitlines()[-1]))
            (a.work / f'{phase.replace("/", "-")}-{index}.stderr').write_text(run.stderr)
    row = {'entered':any(r['seconds'] for r in runs), 'instructions':counts, 'seconds':[sum(r['seconds']) for r in runs], 'runs':runs}
    receipt['rows'][phase] = row
    (a.work / 'results.json').write_text(json.dumps(receipt,indent=2)+'\n')
    print(phase, statistics.median(counts), statistics.median(row['seconds']), flush=True)
