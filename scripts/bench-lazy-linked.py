#!/usr/bin/env python3
"""Replay host-owned classic-script manifests through the embedding APIs.

Each eager/source/adaptive process has identical ordered script entries. CPU
counts cover completed native worker threads; peak RSS includes runtime setup.
This uses an inert DOM shim, and is deliberately not a browser navigation.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--parts', type=Path, nargs='+', required=True)
    parser.add_argument('--modes', nargs='+', choices=['eager', 'source', 'adaptive', 'profiled', 'probe'], default=['eager', 'source', 'adaptive', 'profiled'])
    parser.add_argument('--visits', type=int, default=2)
    parser.add_argument('--cpus', default='8,9')
    parser.add_argument('--probe', action='store_true')
    parser.add_argument('--no-instructions', action='store_true')
    args = parser.parse_args()
    if args.visits < 1: parser.error('--visits must be positive')
    out = args.output.resolve(); out.mkdir(parents=True, exist_ok=True)
    binary = args.binary.resolve()
    meta = {'binary': str(binary), 'binary_sha256': hashlib.sha256(binary.read_bytes()).hexdigest(),
            'cpus': args.cpus, 'visits': args.visits}
    (out / 'metadata.json').write_text(json.dumps(meta, indent=2)+'\n')
    summaries = []
    for manifest in args.parts:
        paths = json.loads(manifest.read_text())
        inputs = [{'path': p, 'bytes': Path(p).stat().st_size, 'sha256': hashlib.sha256(Path(p).read_bytes()).hexdigest()} for p in paths]
        digests = []
        expected_errors = None
        for mode in args.modes + (['probe'] if args.probe else []):
            stem = out / (manifest.parent.name + '-' + mode)
            env = dict(os.environ, RAYON_NUM_THREADS='2', FERROSCRIPT_LAZY_STATS='1')
            for key in ['FERROSCRIPT_LAZY', 'FERROSCRIPT_LAZY_BATCH_BYTES', 'FERROSCRIPT_LAZY_COALESCE', 'FERROSCRIPT_LAZY_TIER']:
                env.pop(key, None)
            profile = out / (manifest.parent.name + '.profile.json')
            if mode == 'source': env['FERROSCRIPT_BATCH_PROFILE_OUT'] = str(profile)
            if mode == 'profiled': env['FERROSCRIPT_BATCH_PROFILE'] = str(profile)
            if mode == 'probe': env['FERROSCRIPT_PROBE_FUNCTIONS'] = str(stem.with_suffix('.functions'))
            begin = time.monotonic()
            with stem.with_suffix('.jsonl').open('w') as stdout, stem.with_suffix('.log').open('w') as stderr:
                command = ['taskset', '-c', args.cpus, str(binary), str(manifest.resolve()), mode, str(args.visits)]
                if not args.no_instructions:
                    command = ['perf', 'stat', '-x,', '-e', 'instructions:u', '-o', str(stem.with_suffix('.perf')), '--'] + command
                process = subprocess.Popen(command, stdout=stdout, stderr=stderr, env=env)
                _, status, usage = os.wait4(process.pid, 0)
                process.returncode = os.waitstatus_to_exitcode(status)
            instructions = None
            if not args.no_instructions:
                for line in stem.with_suffix('.perf').read_text().splitlines():
                    if 'instructions:u' in line: instructions = int(line.split(',')[0])
            rows = [json.loads(line) for line in stem.with_suffix('.jsonl').read_text().splitlines()]
            if process.returncode: raise RuntimeError(f'{stem}: exit {process.returncode}; see log')
            complete = [row for row in rows if 'complete' in row]
            if mode != 'probe':
                if len(complete) != args.visits: raise RuntimeError(f'{stem}: incomplete run')
                for row in complete:
                    digests.append(row['digest'])
                errors = [(r['script'], r['output'].splitlines()[-1:]) for r in rows if r.get('error')]
                for row in complete:
                    if row['digest'] is None and not errors:
                        last = next((r for r in reversed(rows) if r.get('visit') == row['complete'] and 'output' in r), None)
                        failure = [line for line in last['output'].splitlines() if line.startswith('BENCH_ERROR')] if last else []
                        if not failure: raise RuntimeError(f'{stem}: no digest and no reported failure')
                        errors.append((last['script'], failure))
                if expected_errors is None: expected_errors = errors
                elif errors != expected_errors: raise RuntimeError(f'{stem}: exception mismatch: {errors} != {expected_errors}')
                prepare = [r for r in rows if 'prepare' in r]
                first = [r for r in rows if r.get('visit') == 0 and 'script' in r]
                total = {key: sum(r.get('lazy_totals', {}).get(key, 0) for r in first) for key in
                         ['compilations', 'translations', 'translation_cpu_ms', 'native_cpu_ms', 'link_cpu_ms']}
                summary = {'case': manifest.parent.name, 'mode': mode, 'peak_mib': usage.ru_maxrss/1024,
                    'wall_s':time.monotonic()-begin,'process_cpu_s':usage.ru_utime+usage.ru_stime,
                    'instructions':instructions,
                    'prepare_cpu_s':sum(r['frontend_cpu_ms']+r['native_cpu_ms'] for r in prepare)/1000,
                    'first_statement_ms':first[0]['first_statement_ms'] if first else None,
                    'script_ready_ms':[r.get('compile_to_statement_ms') for r in first],
                    'cold_lazy':total,'visits':complete,'errors':errors,'sources':inputs}
                summaries.append(summary)
                print(summary['case'], mode, 'batches', total['compilations'], 'compile CPU',
                      round(summary['prepare_cpu_s']+(total['translation_cpu_ms']+total['native_cpu_ms'])/1000, 3),
                      'peak MiB', round(summary['peak_mib']), 'errors', errors, flush=True)
            else:
                probe = next(row for row in rows if 'probe_output' in row)
                table = {int(fields[0]): [int(n) for n in fields[1:]] for line in stem.with_suffix('.functions').read_text().splitlines()
                         if (fields := line.split())}
                order = [int(line.split()[1]) for line in probe['probe_output'].splitlines() if line.startswith('probe ')]
                trace = []
                for id in order:
                    script, sl, sc, el, ec = table[id]
                    parents = [(other, info) for other, info in table.items() if info[0] == script
                               and (info[1],info[2]) < (sl,sc) and (info[3],info[4]) >= (el,ec)]
                    parent = max(parents, key=lambda p:(p[1][1],p[1][2]))[0] if parents else None
                    trace.append({'id':id,'script':script,'span':[[sl,sc],[el,ec]],'enclosing':parent})
                stem.with_suffix('.trace.json').write_text(json.dumps({'called':trace,'functions':len(table),'error':probe['error']},indent=2)+'\n')
        if digests and any(d != digests[0] for d in digests): raise RuntimeError(f'{manifest}: digest mismatch')
        (out / 'results.json').write_text(json.dumps(summaries, indent=2)+'\n')
    print(out / 'results.json')


if __name__ == '__main__': main()
