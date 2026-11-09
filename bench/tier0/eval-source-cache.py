#!/usr/bin/env python3
"""Measure repeated eval source costs with a primed runtime and script cache.

Each fresh process compiles its first dynamic unit and reuses it thereafter.
Instructions need no quiet-core lock; this harness makes no wall-time claim.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess


def source_text(size, shape, iterations):
    if shape == 'ascii':
        expression = "'/*' + 'x'.repeat(%d) + '*/({value:42})'" % size
    elif shape == 'front':
        expression = "'/*日本語😀' + 'x'.repeat(%d) + '*/({value:42})'" % size
    elif shape == 'tail':
        expression = "'/*' + 'x'.repeat(%d) + '日本語😀*/({value:42})'" % size
    elif shape == 'dense':
        expression = "'/*' + '日本語😀'.repeat(%d) + '*/({value:42})'" % (size // 5)
    elif shape.startswith('mixed'):
        period = int(shape[5:])
        if period < 1:
            raise ValueError('mixed period must be positive')
        expression = "'/*' + ('é' + 'x'.repeat(%d)).repeat(%d) + '*/({value:42})'" % (period - 1, size // period)
    elif shape == 'space':
        expression = "'({value:42' + ' '.repeat(%d) + '})'" % size
    elif shape == 'leadspace':
        expression = "' '.repeat(%d) + '({value:42})'" % size
    else:
        raise ValueError('unknown source shape: ' + shape)
    return ('var source = ' + expression + '; var sum=0; for(var i=0;i<' +
            str(iterations) + ';i++)sum+=(0,eval)(source).value; if(sum!==' +
            str(iterations * 42) + ")throw Error('checksum');print(sum);\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cli', type=Path, required=True)
    parser.add_argument('--work', type=Path, default=Path('target/eval-source-cache'))
    parser.add_argument('--label', default='sample')
    parser.add_argument('--cpu', type=int, default=24)
    parser.add_argument('--reps', type=int, default=3)
    parser.add_argument('--sizes', default='4096,1048576')
    parser.add_argument('--shapes', default='ascii,front,tail,dense,mixed4,space,leadspace')
    parser.add_argument('--iterations', type=int, default=64)
    parser.add_argument('--policies', default='eager,tier0')
    args = parser.parse_args()
    sizes = [int(value) for value in args.sizes.split(',')]
    policies = args.policies.split(',')
    if min(args.reps, args.iterations, *sizes) < 1:
        parser.error('repetitions, iterations and sizes must be positive')
    if any(policy not in ['eager', 'tier0'] for policy in policies):
        parser.error('policies must be eager or tier0')
    timer = shutil.which('time')
    if not timer:
        parser.error('GNU time must be available on PATH')
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    (work / 'tmp').mkdir(exist_ok=True)
    binary = args.cli.resolve(strict=True)
    with binary.open('rb') as file:
        digest = hashlib.file_digest(file, 'sha256').hexdigest()
    rows = []
    result = dict(binary=str(binary), sha256=digest, cpu=args.cpu,
                  iterations=args.iterations, rows=rows, runtime_primed=True,
                  cache='warm ordinary units; fresh Store per process')
    output = work / (args.label + '.json')
    base = {key: value for key, value in os.environ.items() if not key.startswith('FERROSCRIPT_')}
    base.update(TMPDIR=str(work / 'tmp'), FERROSCRIPT_COMPILER_THREADS='1', RAYON_NUM_THREADS='1')
    for policy in policies:
        env = dict(base, FERROSCRIPT_CACHE_DIR=str(work / (args.label + '-' + policy + '-cache')),
                   FERROSCRIPT_EVAL_TIER0='1' if policy == 'tier0' else '0')
        for size in sizes:
            for shape in args.shapes.split(','):
                script = work / f'source-{size}-{shape}-{args.iterations}.js'
                script.write_text(source_text(size, shape, args.iterations))
                command = ['taskset', '-c', str(args.cpu), str(binary), 'run', str(script)]
                # Prepare this exact binary/configuration untimed, including its
                # runtime, before measuring anything. No runtime compile in rows.
                subprocess.run(command, env=env, check=True, capture_output=True, timeout=300)
                samples = []
                for rep in range(args.reps):
                    stem = work / f'{args.label}-{policy}-{size}-{shape}-{rep}'
                    perf, memory = Path(str(stem) + '.perf'), Path(str(stem) + '.memory')
                    measured = [timer, '-f', '%M %R', '-o', str(memory), 'perf', 'stat',
                                '-x,', '-e', 'instructions:u,page-faults', '-o', str(perf), '--', *command]
                    completed = subprocess.run(measured, env=env, capture_output=True, text=True, timeout=300)
                    Path(str(stem) + '.stdout').write_text(completed.stdout)
                    Path(str(stem) + '.stderr').write_text(completed.stderr)
                    completed.check_returncode()
                    if completed.stdout != str(args.iterations * 42) + '\n':
                        raise RuntimeError('eval checksum mismatch: ' + str(stem))
                    counts = {cells[2]: int(cells[0]) for line in perf.read_text().splitlines()
                              if len(cells := line.split(',')) > 2 and cells[0].isdigit()}
                    rss, faults = map(int, memory.read_text().split())
                    samples.append(counts['instructions:u'])
                    rows.append(dict(policy=policy, size=size, shape=shape, rep=rep,
                                     counts=counts, rss_kib=rss, faults=faults))
                    output.write_text(json.dumps(result, indent=2) + '\n')
                print(policy, size, shape, int(statistics.median(samples)), flush=True)
    result['complete'] = True
    output.write_text(json.dumps(result, indent=2) + '\n')


if __name__ == '__main__':
    main()
