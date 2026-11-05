#!/usr/bin/env python3
"""Cold base-page loads with only the same binary's shared runtime cached.
All caches/artifacts are private descendants of --work, never a shared cache.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import resource
import shutil
import subprocess
import time

ROOT = Path(__file__).resolve().parents[2]

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--reference', type=Path, required=True)
    p.add_argument('--candidate', type=Path, required=True)
    p.add_argument('--work', type=Path, required=True)
    p.add_argument('--cpu', default='10')
    p.add_argument('--repetitions', type=int, default=3)
    p.add_argument('--shared-engines', action='store_true', help='seed all fixed engine native artifacts with the shared runtime')
    p.add_argument('--policies', nargs='+', choices=['eager', 'tiered'], default=['eager', 'tiered'])
    a = p.parse_args()
    work = a.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    (work / 'tmp').mkdir(exist_ok=True)
    parts = [Path('/data/ferro-agents/bench/youtube') / name for name in ('dom-shim.js', 'base.js')]
    parts.append(ROOT / 'bench/workloads/page-youtube-base/bench.js')
    source = work / 'page.js'
    source.write_text('\n'.join(path.read_text() for path in parts) + '\nprint(__bench.check());\n')
    warm = work / 'warm.js'
    warm.write_text("/a/.test('a'); new Intl.NumberFormat('en').format(1); Temporal.Now.instant(); 'a'.normalize(); print(0);\n" if a.shared_engines else 'print(0);\n')
    receipt = {'cpu':a.cpu, 'shared_engines':a.shared_engines, 'sources':{str(path):hashlib.sha256(path.read_bytes()).hexdigest() for path in parts}, 'rows':{}}
    for label, binary in [('eager', a.reference.resolve()), ('tiered', a.candidate.resolve())]:
        if label not in a.policies: continue
        seed = work / f'{label}-runtime'
        env = dict(os.environ, TMPDIR=str(work / 'tmp'), XDG_CACHE_HOME=str(work / 'xdg-cache'), XDG_CONFIG_HOME=str(work / 'xdg-config'), FERROSCRIPT_CACHE_DIR=str(seed), FERROSCRIPT_COMPILER_THREADS='1', RAYON_NUM_THREADS='1', FERROSCRIPT_QUICK_UNITS='1')
        env.pop('FERROSCRIPT_TIER_THRESHOLD', None)
        subprocess.run(['taskset', '-c', a.cpu, str(binary), 'run', str(warm)], env=env, check=True, capture_output=True, text=True)
        rows = []
        for index in range(a.repetitions):
            cache = work / f'{label}-cold-{index}' / 'runtimes'
            cache.mkdir(parents=True, exist_ok=False, mode=0o700)
            for path in (seed / 'runtimes').glob('runtime-*'):
                shutil.copyfile(path, cache / path.name)
                (cache / path.name).chmod(0o600)
            runenv = dict(env, FERROSCRIPT_CACHE_DIR=str(cache.parent), FERROSCRIPT_TIER_STATS='1', FERROSCRIPT_LAZY_STATS='1',
                FERROSCRIPT_TIER_STATS_START=str(len(parts[0].read_bytes()) + 1),
                FERROSCRIPT_TIER_STATS_END=str(len(parts[0].read_bytes()) + 1 + len(parts[1].read_bytes())))
            output = work / f'{label}-{index}.stdout'
            errors = work / f'{label}-{index}.stderr'
            perf = work / f'{label}-{index}.perf'
            command = ['perf', 'stat', '-x,', '-o', str(perf), '-e', 'instructions:u', '--', 'taskset', '-c', a.cpu, str(binary), 'run']
            if label == 'tiered': command.append('--tiered')
            command.append(str(source))
            with output.open('w') as out, errors.open('w') as err:
                start = time.monotonic()
                child = subprocess.Popen(command, env=runenv, stdout=out, stderr=err)
                _, status, usage = os.wait4(child.pid, 0)
                child.returncode = os.waitstatus_to_exitcode(status)
                elapsed = time.monotonic() - start
            count = int(next(line for line in perf.read_text().splitlines() if 'instructions:u' in line).split(',')[0])
            row = {'seconds':elapsed, 'instructions':count, 'peak_rss_kib':usage.ru_maxrss, 'exit':child.returncode, 'stdout':output.read_text(), 'stderr':errors.read_text()}
            rows.append(row)
            receipt['rows'][label] = rows
            (work / 'results.json').write_text(json.dumps(receipt, indent=2) + '\n')
            print(label, index, elapsed, count, row['stdout'].strip(), flush=True)
            if child.returncode or row['stdout'] != 'object,object,object,undefined\n':
                raise RuntimeError(row)

if __name__ == '__main__': main()
