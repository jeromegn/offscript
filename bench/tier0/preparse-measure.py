#!/usr/bin/env python3
"""Focused cold preparation comparison for opt-in body preparsing.

Build probes with scripts/agent-cargo.sh rustc --release --example tier0_prepare.
Runtime seeding, perf FIFO setup and source reading are outside the total window.
Whole-process RSS/fault samples use wait4; diagnostic runs are measured separately.
"""
import argparse
import importlib.util
import hashlib
import json
import os
from pathlib import Path
import statistics
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--parent', type=Path, required=True)
    parser.add_argument('--candidate', type=Path, required=True)
    parser.add_argument('--work', type=Path, required=True)
    parser.add_argument('--cpu', default='10')
    parser.add_argument('--repetitions', type=int, default=3)
    parser.add_argument('--scratch-only', action='store_true',
                        help='compare parent, default and bounded full-grammar scratch only')
    parser.add_argument('--attribution-phases', action='store_true',
                        help='also measure parent parse/semantic/catalog fault envelopes')
    parser.add_argument('sources', type=Path, nargs='+')
    args = parser.parse_args()
    work = args.work.resolve()
    (work / 'tmp').mkdir(parents=True, exist_ok=True)
    warm = work / 'warm.js'
    warm.write_text('print(0);\n')
    spec = importlib.util.spec_from_file_location('prepare_measure', Path(__file__).with_name('prepare-measure.py'))
    measure = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(measure)
    env = dict(os.environ, TMPDIR=str(work / 'tmp'), FERROSCRIPT_COMPILER_THREADS='1',
               RAYON_NUM_THREADS='1', FERROSCRIPT_QUICK_UNITS='1', PROBE_CONFIG='bowser')
    for key in ('FERROSCRIPT_PREPARSE_COMPACT', 'FERROSCRIPT_PREPARSE_STATS', 'FERROSCRIPT_PREPARSE_TRIVIAL', 'FERROSCRIPT_PREPARSE_SCRATCH', 'FERROSCRIPT_TIMINGS', 'FERROSCRIPT_TIER_THRESHOLD'):
        env.pop(key, None)
    modes = {'parent': args.parent.resolve(), 'default': args.candidate.resolve(), 'compact': args.candidate.resolve(), 'trivial': args.candidate.resolve()}
    if args.scratch_only:
        modes = {mode: modes[mode] for mode in ('parent', 'default')}
        modes['scratch'] = args.candidate.resolve()
    environments = {}
    for mode, probe in modes.items():
        sample_env = dict(env, FERROSCRIPT_CACHE_DIR=str(work / (mode + '-seed')))
        if mode == 'compact':
            sample_env['FERROSCRIPT_PREPARSE_COMPACT'] = '1'
        if mode == 'trivial':
            sample_env['FERROSCRIPT_PREPARSE_TRIVIAL'] = '1'
        if mode == 'scratch':
            sample_env['FERROSCRIPT_PREPARSE_SCRATCH'] = '1'
        environments[mode] = sample_env
        subprocess.run(['taskset', '-c', args.cpu, str(probe), str(warm), 'seed'], env=sample_env,
                       capture_output=True, check=True)
    result = {'cpu': args.cpu, 'repetitions': args.repetitions,
              'probes': {mode: hashlib.sha256(probe.read_bytes()).hexdigest() for mode, probe in modes.items()},
              'sources': {}}
    for source in args.sources:
        source = source.resolve()
        rows = {mode: {'window': [], 'process': []} for mode in modes}
        for _ in range(args.repetitions):
            for mode, probe in modes.items():
                command = ['taskset', '-c', args.cpu, str(probe), str(source), 'total']
                measured = measure.measured(command[3:], environments[mode], work, args.cpu,
                                            'instructions:u,cycles:u,page-faults')
                rows[mode]['window'].append(measured['counters'])
                with open(os.devnull, 'w') as null:
                    child = subprocess.Popen(command, stdout=null, stderr=null, env=environments[mode])
                    _, status, usage = os.wait4(child.pid, 0)
                    if os.waitstatus_to_exitcode(status):
                        raise RuntimeError(f'{mode} preparation failed')
                rows[mode]['process'].append({'peak_rss_kib': usage.ru_maxrss, 'minor_faults': usage.ru_minflt})
        summary = {}
        for mode, samples in rows.items():
            summary[mode] = {kind: {key: statistics.median(row[key] for row in values)
                                   for key in values[0]} for kind, values in samples.items()}
        diagnostics = {}
        for mode in (mode for mode in modes if mode != 'parent'):
            run = subprocess.run(['taskset', '-c', args.cpu, str(modes[mode]), str(source), 'total'],
                                 env=dict(environments[mode], FERROSCRIPT_PREPARSE_STATS='1'),
                                 text=True, capture_output=True, check=True)
            (work / f'{source.name}-{mode}.stderr').write_text(run.stderr)
            prefix = 'ferroscript-preparse-accounting: '
            records = [json.loads(line[len(prefix):]) for line in run.stderr.splitlines() if line.startswith(prefix)]
            diagnostics[mode] = records[-1]
            diagnostics[mode]['prepared_wasm_bytes'] = json.loads(run.stdout.splitlines()[-1])['wasm_bytes']
            if mode == 'compact':
                diagnostics[mode]['compact'] = [line for line in run.stderr.splitlines()
                                               if line.startswith('ferroscript-preparse-compact:')][-1]
            if mode == 'trivial':
                diagnostics[mode]['trivial'] = [line for line in run.stderr.splitlines()
                                               if line.startswith('ferroscript-preparse-trivial:')][-1]
            if mode == 'scratch':
                diagnostics[mode]['scratch'] = [line for line in run.stderr.splitlines()
                                               if line.startswith('ferroscript-preparse-scratch:')][-1]
        if not args.scratch_only:
            assert len({row['prepared_wasm_bytes'] for row in diagnostics.values()}) == 1
        phase_faults = {}
        if args.attribution_phases:
            for phase in ('oxc parse', 'oxc scopes', 'oxc function catalog'):
                samples = [measure.measured([str(modes['parent']), str(source), phase],
                           environments['parent'], work, args.cpu,
                           'instructions:u,cycles:u,page-faults')['counters']
                           for _ in range(args.repetitions)]
                phase_faults[phase] = {key: statistics.median(row[key] for row in samples)
                                       for key in samples[0]}
        result['sources'][source.name] = {'bytes': source.stat().st_size, 'sha256': hashlib.sha256(source.read_bytes()).hexdigest(), 'summary': summary,
                                         'attribution': diagnostics, 'parent_phase_envelopes': phase_faults, 'samples': rows}
        (work / 'results.json').write_text(json.dumps(result, indent=2) + '\n')
        print(source.name, json.dumps(summary), flush=True)


if __name__ == '__main__':
    main()
