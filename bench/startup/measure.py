#!/usr/bin/env python3
"""Empty-process and retained-page costs with an already precompiled runtime.
Run counters on any CPU 20-29; use a locked quiet core for --wall.
"""
import argparse
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import time

p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--binary', type=Path, required=True)
p.add_argument('--runtime', type=Path, required=True)
p.add_argument('--out', type=Path, required=True)
p.add_argument('--cpu', default='20')
p.add_argument('--repetitions', type=int, default=5)
p.add_argument('--wall', action='store_true')
a = p.parse_args()
a.out.mkdir(parents=True, exist_ok=True)
source = a.out.resolve() / 'empty.js'
source.write_text('')
env = dict(os.environ, FERROSCRIPT_PRECOMPILED_DIR=str(a.runtime.resolve()),
           TMPDIR=str(a.out.resolve()), FERROSCRIPT_COMPILER_THREADS='1', RAYON_NUM_THREADS='1')
for key in ('FERROSCRIPT_LOAD_TIMINGS', 'FERROSCRIPT_TIMINGS', 'FERROSCRIPT_PERF_MAP'):
    env.pop(key, None)
command = ['taskset', '-c', a.cpu, str(a.binary.resolve()), 'run', str(source)]

def run(command, env, log):
    with log.open('w') as output:
        begin = time.perf_counter()
        proc = subprocess.Popen(command, env=env, stdout=output, stderr=output)
        _, status, usage = os.wait4(proc.pid, 0)
        elapsed = time.perf_counter() - begin
        proc.returncode = os.waitstatus_to_exitcode(status)
        if proc.returncode:
            raise RuntimeError(log.read_text())
    return dict(seconds=elapsed, peak_rss_kib=usage.ru_maxrss, minor_faults=usage.ru_minflt)

rows = {}
# Warm the runtime distribution and shared unit cache outside every window.
env['FERROSCRIPT_CACHE_DIR'] = str(a.out.resolve() / 'warm-cache')
run(command, env, a.out / 'prime.log')
for name, pages in [('cold', 1), ('warm', 1), ('pages', 51)]:
    samples = []
    for i in range(a.repetitions):
        sample_env = dict(env, FERROSCRIPT_LOAD_PAGES=str(pages))
        if name == 'cold':
            # New unit cache; runtime compilation is excluded by --runtime.
            sample_env['FERROSCRIPT_CACHE_DIR'] = str(a.out.resolve() / f'cold-{i}')
            if Path(sample_env['FERROSCRIPT_CACHE_DIR']).exists():
                raise RuntimeError('use a fresh --out for cold measurements')
        cmd = command
        if not a.wall:
            counter = a.out.resolve() / f'{name}-{i}.perf'
            cmd = ['perf', 'stat', '-x,', '-o', str(counter), '-e', 'instructions:u,page-faults', '--', *command]
        sample = run(cmd, sample_env, a.out / f'{name}-{i}.log')
        if not a.wall:
            for field, event in [('instructions', 'instructions:u'), ('faults', 'page-faults:u')]:
                line = next(line for line in counter.read_text().splitlines() if f',{event},' in line)
                sample[field] = int(line.split(',')[0])
        samples.append(sample)
    rows[name] = {key: statistics.median(s[key] for s in samples) for key in samples[0]}
    rows[name]['samples'] = samples
# A separate untimed resident-memory census, with every Store still alive.
mem_env = dict(env, FERROSCRIPT_LOAD_PAGES='51', FERROSCRIPT_LOAD_TIMINGS='1')
log = a.out / 'resident.log'
run(command, mem_env, log)
text = log.read_text()
resident = lambda label: float(re.search(r'ferroscript-load ' + label + r'\s+.*rss anon\s+([\d.]+) MiB', text)[1])
rows['per_additional_page'] = {'anon_mib': (resident('page 51') - resident('top level')) / 50}
if not a.wall:
    rows['per_additional_page'].update({key: (rows['pages'][key] - rows['warm'][key]) / 50 for key in ('instructions', 'faults')})
result = dict(binary=str(a.binary.resolve()), runtime=str(a.runtime.resolve()), cpu=a.cpu, wall=a.wall, rows=rows)
(a.out / 'results.json').write_text(json.dumps(result, indent=2) + '\n')
print(json.dumps({key: {k:v for k,v in row.items() if k != 'samples'} for key,row in rows.items()}, indent=2))
