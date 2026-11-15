#!/usr/bin/env python3
"""Alternating release presence counters, with explicit execution policy.

Build both executables with scripts/agent-cargo.sh. No compiler, source fetch,
or benchmark source modification happens here. Full records include hashes,
load, instruction counts and paired bootstrap intervals. Suites stay in target/.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import random
import statistics
import subprocess
import time

p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--baseline', required=True)
p.add_argument('--candidate', required=True)
p.add_argument('--out', required=True)
p.add_argument('--page', default='/data/ferro-agents/shared-bench/page.js')
p.add_argument('--cpu', default='3')
p.add_argument('--repeats', type=int, default=101)
p.add_argument('--max-load', type=float)
a = p.parse_args()
out = Path(a.out).resolve()
out.mkdir(parents=True, exist_ok=True)
empty = out/'empty.js'
empty.write_text('// Empty presence and output probe.\n')
binaries = {key: str(Path(value).resolve()) for key, value in
            [('baseline', a.baseline), ('candidate', a.candidate)]}
record = {'cpu': a.cpu, 'tier_threshold': 'default (1000)', 'repeats': a.repeats,
          'binaries': {key: {'path': value, 'sha256': hashlib.file_digest(
              open(value, 'rb'), 'sha256').hexdigest()} for key, value in binaries.items()},
          'page_sha256': hashlib.file_digest(open(a.page, 'rb'), 'sha256').hexdigest(),
          'rows': []}

def execute(key, script, stem, measured):
    if measured and a.max_load is not None:
        while os.getloadavg()[0] > a.max_load:
            print('waiting for quiet host', os.getloadavg(), flush=True)
            time.sleep(5)
    env = dict(os.environ, FERROSCRIPT_CACHE_DIR=str(out/key/'cache'), LC_ALL='C')
    # Merely setting TIER_THRESHOLD forces lazy execution, even without --tiered.
    for name in ['FERROSCRIPT_TIER_THRESHOLD', 'FERROSCRIPT_LAZY',
                 'FERROSCRIPT_PERF_MAP', 'FERROSCRIPT_WASM_TRACE']:
        env.pop(name, None)
    command = ['systemd-run', '--user', '--scope', '-q', '-p', 'MemoryMax=24G',
               '-p', 'MemorySwapMax=0', '--', 'timeout', '300', 'taskset', '-c', a.cpu]
    counters = out/(stem+'.perf')
    if measured:
        command += ['perf', 'stat', '-x,', '-e',
                    'instructions:u,task-clock,minor-faults,major-faults', '-o', str(counters)]
    load = list(os.getloadavg())
    result = subprocess.run(command+[binaries[key], 'run', str(script), '--tiered'],
                            env=env, capture_output=True, text=True, timeout=330)
    (out/(stem+'.log')).write_text(result.stdout+result.stderr)
    if result.returncode:
        raise RuntimeError(f'{stem}: {result.returncode}: {result.stderr}')
    values = {}
    if measured:
        for line in counters.read_text().splitlines():
            cells = line.split(',')
            if len(cells) > 2 and not line.startswith('#'):
                values[cells[2]] = float(cells[0])
        values['instructions:u'] = int(values['instructions:u'])
    return {'engine': key, 'load_before': load, 'load_after': list(os.getloadavg()),
            'counters': values}

for case, script in [('empty', empty), ('page', Path(a.page))]:
    for key in binaries:
        for warm in range(2):
            execute(key, script, f'{case}-{key}-warm-{warm}', False)
    for repeat in range(a.repeats):
        order = list(binaries) if repeat % 2 == 0 else list(reversed(binaries))
        for key in order:
            row = execute(key, script, f'{case}-{key}-{repeat:03}', True)
            row.update(case=case, repeat=repeat)
            record['rows'].append(row)
        (out/'results.json').write_text(json.dumps(record, indent=2)+'\n')
        if repeat % 10 == 0:
            print(case, repeat+1, flush=True)

summary = {}
random_source = random.Random(20261114)
for case in ['empty', 'page']:
    values = {key: [row['counters']['instructions:u'] for row in record['rows']
                    if row['case'] == case and row['engine'] == key] for key in binaries}
    paired = [(c-b)/b*100 for b, c in zip(values['baseline'], values['candidate'])]
    bootstrap = sorted(statistics.median(random_source.choices(paired, k=len(paired)))
                       for _ in range(10000))
    summary[case] = {'instructions': {key: {'median': statistics.median(v),
                    'min': min(v), 'max': max(v)} for key, v in values.items()},
                    'paired_percent_median': statistics.median(paired),
                    'paired_percent_bootstrap_95': [bootstrap[250], bootstrap[9749]]}
record['summary'] = summary
(out/'results.json').write_text(json.dumps(record, indent=2)+'\n')
print(json.dumps(summary, indent=2), flush=True)
