#!/usr/bin/env python3
"""Cold independent snapshot -> compile -> native -> link, and QuickJS compile-only.

Fixed runtime/engines and file I/O are outside each acknowledged perf window.
Every program has a fresh cache and Store. Run serially after builds/tests finish.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile


def measured(command, env, work, cpu, events):
    with tempfile.TemporaryDirectory(dir=work / 'tmp', prefix='sample-') as directory:
        directory = Path(directory)
        ctl, ack, output = (directory / name for name in ('ctl', 'ack', 'perf'))
        os.mkfifo(ctl)
        os.mkfifo(ack)
        run = subprocess.run(['perf', 'stat', '-D', '-1', '--control', f'fifo:{ctl},{ack}',
            '-x,', '-o', str(output), '-e', events, '--', 'taskset', '-c', cpu, *command],
            env=dict(env, PROBE_PERF_CTL=str(ctl), PROBE_PERF_ACK=str(ack)),
            text=True, capture_output=True, check=True, timeout=600)
        stat_lines = output.read_text().splitlines()
        count = next(line for line in stat_lines if 'instructions:u' in line).split(',')[0]
        row = json.loads(run.stdout.splitlines()[-1])
        row['instructions'] = 0 if count == '<not counted>' else int(count)
        row['counters'] = {}
        for line in stat_lines:
            fields = line.split(',')
            if len(fields) >= 3 and fields[0].isdigit():
                row['counters'][fields[2]] = int(fields[0])
        if run.stderr:
            row['stderr'] = run.stderr
        return row


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--reference', type=Path, required=True)
    p.add_argument('--candidate', type=Path, required=True)
    p.add_argument('--quickjs', type=Path, required=True)
    p.add_argument('--work', type=Path, required=True)
    p.add_argument('--cpu', default='10')
    p.add_argument('--events', default='instructions:u', help='comma-separated perf events, including instructions:u')
    p.add_argument('--repetitions', type=int, default=3)
    p.add_argument('--phases', nargs='+', default=['total', 'frontend', 'native', 'link'])
    p.add_argument('--details', nargs='*', default=['base.js'], help='basenames with additional Boa/oxc phase windows')
    p.add_argument('--detail-phases', nargs='+', default=['parse source', 'parse syntax', 'parse scopes', 'tier0 whole-script parse/scopes/emission', 'oxc preparation facts', 'tier0 native shell', 'tier0 source positions', 'tier0 binding summaries', 'static name prefix', 'lazy selection', 'lower', 'passes', 'lexical locals and bindings', 'numeric locals', 'function local pipeline', 'early source descriptors', 'early share lazy stubs', 'source descriptors', 'share lazy stubs', 'tier0 early setup', 'tier0 shared creators', 'tier0 Boa fallback'])
    p.add_argument('sources', type=Path, nargs='+')
    a = p.parse_args()
    if 'instructions:u' not in a.events.split(','):
        p.error('--events must include instructions:u')
    work = a.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    (work / 'tmp').mkdir(exist_ok=True)
    env = dict(os.environ, TMPDIR=str(work / 'tmp'), FERROSCRIPT_COMPILER_THREADS='1', RAYON_NUM_THREADS='1', FERROSCRIPT_QUICK_UNITS='1')
    env.pop('FERROSCRIPT_TIER_THRESHOLD', None)
    probes = {'before':str(a.reference.resolve()), 'after':str(a.candidate.resolve())}
    warm = work / 'warm.js'
    warm.write_text('print(0);\n')
    seeds = {}
    for config in ['cli', 'bowser']:
        for policy, probe in probes.items():
            seed = work / f'{config}-{policy}-seed'
            subprocess.run(['taskset', '-c', a.cpu, probe, str(warm), 'seed'],
                env=dict(env, PROBE_CONFIG=config, FERROSCRIPT_CACHE_DIR=str(seed)), capture_output=True, text=True, check=True)
            seeds[config, policy] = seed / 'runtimes'
    receipt = {'cpu':a.cpu, 'events':a.events, 'repetitions':a.repetitions, 'compile_only':True, 'rows':{}}
    for source in a.sources:
        source = source.resolve()
        key = source.name
        assert key not in receipt['rows'], 'source basenames must be unique'
        row = {'source':str(source), 'bytes':source.stat().st_size, 'sha256':hashlib.sha256(source.read_bytes()).hexdigest(), 'quickjs':[], 'configurations':{}}
        receipt['rows'][key] = row
        for _ in range(a.repetitions):
            row['quickjs'].append(measured([str(a.quickjs.resolve()), str(source)], env, work, a.cpu, a.events))
        phases = list(a.phases)
        if key in a.details:
            phases.extend(name for name in a.detail_phases if name not in phases)
        for config in ['cli', 'bowser']:
            rows = {policy:{phase:[] for phase in phases} for policy in probes}
            row['configurations'][config] = rows
            for phase in phases:
                for _ in range(a.repetitions):
                    for policy, probe in probes.items():
                        with tempfile.TemporaryDirectory(dir=work / 'tmp', prefix='cache-') as directory:
                            cache = Path(directory) / 'runtimes'
                            cache.mkdir(mode=0o700)
                            for path in seeds[config, policy].glob('runtime-*'):
                                shutil.copyfile(path, cache / path.name)
                                (cache / path.name).chmod(0o600)
                            rows[policy][phase].append(measured([probe, str(source), phase],
                                dict(env, PROBE_CONFIG=config, FERROSCRIPT_CACHE_DIR=str(cache.parent)), work, a.cpu, a.events))
                (work / 'results.json').write_text(json.dumps(receipt, indent=2) + '\n')
                print(key, config, phase, {policy:statistics.median(run['instructions'] for run in rows[policy][phase]) for policy in probes}, flush=True)
        print(key, 'quickjs', statistics.median(run['instructions'] for run in row['quickjs']), flush=True)
    (work / 'results.json').write_text(json.dumps(receipt, indent=2) + '\n')


if __name__ == '__main__':
    main()
