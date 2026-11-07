#!/usr/bin/env python3
"""Repeat cold/warm CLI bootstraps, retaining exit status, stdout and stderr.

Correctness stress only: parallel cold compilations are not timing samples.
All caches and receipts live under --work; each pair owns an isolated cache.
"""
import argparse
from collections import deque
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cli', type=Path, required=True)
    parser.add_argument('--work', type=Path, required=True)
    parser.add_argument('--repetitions', type=int, default=300)
    parser.add_argument('--jobs', type=int, default=2)
    parser.add_argument('--timeout', type=float, default=90)
    parser.add_argument('--cpus', help='optional taskset CPU list')
    parser.add_argument('--fixture', choices=['print', 'engines'], default='print')
    args = parser.parse_args()
    if args.repetitions < 1 or args.jobs < 1 or args.timeout <= 0:
        parser.error('repetitions, jobs and timeout must be positive')

    cli = args.cli.resolve(strict=True)
    def binary_identity():
        stat = cli.stat()
        with cli.open('rb') as binary:
            digest = hashlib.file_digest(binary, 'sha256').hexdigest()
        return dict(device=stat.st_dev, inode=stat.st_ino, size=stat.st_size,
                    modified_ns=stat.st_mtime_ns, sha256=digest)

    identity = binary_identity()
    work = args.work.resolve()
    # Refuse to overwrite a previous receipt or somebody else's cache.
    work.mkdir(parents=True, exist_ok=False)
    (work / 'tmp').mkdir()
    source = work / 'input.js'
    source.write_text('print(0);\n' if args.fixture == 'print' else
                      "/a/.test('a'); new Intl.NumberFormat('en').format(1); "
                      "Temporal.Now.instant(); 'a'.normalize(); print(0);\n")
    env = dict(os.environ, TMPDIR=str(work / 'tmp'),
               XDG_CACHE_HOME=str(work / 'xdg'), XDG_CONFIG_HOME=str(work / 'xdgc'),
               FERROSCRIPT_COMPILER_THREADS='1', RAYON_NUM_THREADS='1')
    command = [str(cli), 'run', str(source)]
    if args.cpus:
        command = ['taskset', '-c', args.cpus] + command

    def pair(iteration):
        cache = work / f'cache-{iteration}'
        rows = []
        try:
            for mode in ['cold', 'warm']:
                started = time.monotonic()
                try:
                    result = subprocess.run(command, env=dict(env, FERROSCRIPT_CACHE_DIR=str(cache)),
                                            capture_output=True, timeout=args.timeout)
                    status, stdout, stderr = result.returncode, result.stdout, result.stderr
                except subprocess.TimeoutExpired as error:
                    status, stdout, stderr = 'timeout', error.stdout or b'', error.stderr or b''
                except OSError as error:
                    status, stdout, stderr = 'spawn-error', b'', str(error).encode()
                cache_ready = any((cache / 'runtimes').glob('*.cwasm'))
                rows.append(dict(iteration=iteration, mode=mode, status=status,
                                 stdout=stdout.decode(errors='replace'),
                                 stderr=stderr.decode(errors='replace'),
                                 seconds=time.monotonic() - started,
                                 cache_ready=cache_ready,
                                 ok=status == 0 and stdout == b'0\n' and cache_ready))
        finally:
            shutil.rmtree(cache, ignore_errors=True)
        return rows

    failures = dict(cold=0, warm=0)
    with (work / 'results.jsonl').open('w', buffering=1) as receipt:
        with ThreadPoolExecutor(max_workers=args.jobs) as pool:
            # Bound queued work and completed result retention even when one
            # child is slow. Each future owns at most one cold/warm pair.
            pending = deque()
            next_iteration = 0
            while next_iteration < min(args.jobs, args.repetitions):
                pending.append(pool.submit(pair, next_iteration))
                next_iteration += 1
            iteration = 0
            while pending:
                rows = pending.popleft().result()
                if next_iteration < args.repetitions:
                    pending.append(pool.submit(pair, next_iteration))
                    next_iteration += 1
                for row in rows:
                    receipt.write(json.dumps(row) + '\n')
                    if not row['ok']:
                        failures[row['mode']] += 1
                        print(json.dumps(row), flush=True)
                if (iteration + 1) % 25 == 0:
                    print(f'{iteration + 1} pairs; failures: {failures}', flush=True)
                iteration += 1
    try:
        final_identity = binary_identity()
    except OSError:
        final_identity = None
    changed = identity != final_identity
    summary = dict(cli=str(cli), binary=identity, binary_after=final_identity,
                   changed_during_run=changed,
                   fixture=args.fixture, repetitions=args.repetitions, failures=failures)
    (work / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n')
    print(json.dumps(summary))
    return int(changed or any(failures.values()))


if __name__ == '__main__':
    raise SystemExit(main())
