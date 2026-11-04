#!/usr/bin/env python3
"""Measure one native compile, excluding cache priming, with unit_reuse_probe.

This is a measurement helper, not a gate. Build the example with test262-cache.
The FIFO acknowledgement keeps startup and the preceding compile out of perf.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile


def sha256(path):
    with open(path, 'rb') as source:
        return hashlib.file_digest(source, 'sha256').hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--probe', type=Path, required=True)
    parser.add_argument('--tier', choices=('quick', 'full'), required=True)
    parser.add_argument('--cpus', default='16,17')
    parser.add_argument('--threads', type=int, default=1)
    parser.add_argument('--measure-index', type=int, default=1)
    parser.add_argument('--profile', action='store_true')
    parser.add_argument('--disable-pretranslation', action='store_true')
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('wasm', nargs='+', type=Path)
    args = parser.parse_args()
    if not 0 <= args.measure_index < len(args.wasm) or args.threads < 1:
        parser.error('measure-index must name an input; threads must be positive')
    args.output.parent.mkdir(parents=True, exist_ok=True)
    inputs = [p.resolve() for p in args.wasm]
    probe = args.probe.resolve()
    with tempfile.TemporaryDirectory(prefix='wasm-cache-', dir=args.output.parent) as work:
        work = Path(work)
        control, ack, events = [work / name for name in ('control', 'ack', 'events')]
        for path in (control, ack):
            os.mkfifo(path)
        # perf opens nonblocking endpoints before starting the child. Holding
        # both ends avoids ENXIO; the probe reads one acknowledgement per command.
        handles = [os.open(p, os.O_RDWR) for p in (control, ack)]
        env = dict(os.environ, RAYON_NUM_THREADS=str(args.threads),
                   PROBE_PERF_INDEX=str(args.measure_index),
                   PROBE_PERF_CONTROL=str(control), PROBE_PERF_ACK=str(ack))
        env.pop('WASMTIME_PRETRANSLATION_VERIFY', None)
        for flag, enabled in [('WASMTIME_FUNCTION_CACHE_PROFILE', args.profile),
                              ('WASMTIME_PRETRANSLATION_CACHE', args.disable_pretranslation)]:
            env.pop(flag, None)
            if enabled:
                env[flag] = '0' if flag.endswith('_CACHE') else '1'
        command = ['perf', 'stat', '-e', 'instructions:u', '-x,', '-o', str(events),
                   '--control', f'fifo:{control},{ack}', '-D', '-1', '--',
                   'taskset', '-c', args.cpus, str(probe), 'cache']
        if args.threads == 1:
            command.append('--serial')
        if args.tier == 'quick':
            command.extend(['--quick', '--page'])
        command.extend(map(str, inputs))
        try:
            result = subprocess.run(command, env=env, text=True,
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        finally:
            for handle in handles:
                os.close(handle)
        if result.returncode:
            raise SystemExit(result.stdout)
        rows, pending = [], None
        for line in result.stdout.splitlines():
            if line.startswith('profile '):
                pending = {key: int(value) for key, value in
                           (item.split('=') for item in line.rsplit(': ', 1)[1].split())}
            cells = line.split('\t')
            if len(cells) != 9 or cells[0] == 'module':
                continue
            rows.append(dict(path=cells[0], lookups=int(cells[1]), hits=int(cells[2]),
                             hit_percent=float(cells[3]), writes=int(cells[4]),
                             written_mb=float(cells[5]), wall_ms=float(cells[6]),
                             cpu_ms=float(cells[7]), store_mb=float(cells[8]),
                             phases=pending))
            pending = None
        counts = [int(line.split(',')[0]) for line in events.read_text().splitlines()
                  if ',instructions:u,' in line and line.split(',')[0].isdigit()]
        if len(counts) != 1 or len(rows) != len(inputs):
            raise SystemExit('unexpected perf/probe output:\n' + result.stdout + events.read_text())
        data = dict(tier=args.tier, cpus=args.cpus, threads=args.threads,
                    measure_index=args.measure_index, profile=args.profile,
                    disabled=args.disable_pretranslation, instructions=counts[0],
                    probe_sha256=sha256(probe),
                    inputs=[dict(path=str(p), sha256=sha256(p)) for p in inputs], rows=rows)
        args.output.write_text(json.dumps(data, indent=2) + '\n')
        print(json.dumps(data['rows'][args.measure_index] | {'instructions': counts[0]}))


if __name__ == '__main__':
    main()
