#!/usr/bin/env python3
"""Compare dynamic-code cold turns and cached calls, with identical eager callers.

Use the differential lane's Engine outcome parser with --differential. All inputs,
caches and results stay under --work. Run serially after builds/gates finish.
"""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ('cli', 'baseline', 'probe', 'qjs', 'differential', 'work'):
        parser.add_argument('--' + option, type=Path, required=True)
    parser.add_argument('--botguard-body', type=Path)
    parser.add_argument('--cpu', default='10')
    parser.add_argument('--repetitions', type=int, default=3)
    parser.add_argument('--iterations', type=int, default=100000)
    parser.add_argument('--case', action='append', choices=['literal','expression','object','direct','function','botguard'])
    args = parser.parse_args()
    args.work = args.work.resolve()
    args.work.mkdir(parents=True, exist_ok=True)
    scratch = args.work / 'scratch'
    scratch.mkdir(exist_ok=True)
    spec = importlib.util.spec_from_file_location('eval_differential', args.differential)
    differential = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = differential
    spec.loader.exec_module(differential)
    differential.ROOT = Path(__file__).resolve().parents[2]
    cases = {
        'literal': ('evalProbe("1")', 'value === 1'),
        'expression': ('evalProbe("evalSeed + 2")', 'value === 42'),
        'object': ('evalProbe(\'({a: [1, "x", true], b: {c: evalSeed + 2}})\')', 'value.a[1] === "x" && value.b.c === 42'),
        'direct': ('eval("evalSeed + 2")', 'value === 42'),
        'function': ('new Function("x", "return x + 2")(40)', 'value === 42'),
    }
    inputs = {}
    for name, (expression, check) in cases.items():
        source = ('var evalProbe = eval, evalSeed = 40;\n'
                  'function __evalRun(n) { if(n < 0) { with({}) {} return eval("n"); } '
                  'for(var i=0; i<n; i++) { var value = ' + expression + '; '
                  'if (!(' + check + ')) throw new Error("bad result"); } }\n')
        inputs[name] = (source, args.iterations)
    if args.botguard_body:
        inputs['botguard'] = ('var window = globalThis, self = globalThis, evalProbe = eval;\n'
            'var botguardBody = ' + json.dumps(args.botguard_body.read_text()) + ';\n'
            'function __evalRun(n) { if(n < 0) { with({}) {} return eval("n"); } for(var i=0; i<n; i++) evalProbe(botguardBody); }\n', 1)
    rows = {}
    original_environment = dict(os.environ)
    os.environ.update(TMPDIR=str(scratch), OFFSCRIPT_COMPILER_THREADS='1', RAYON_NUM_THREADS='1')
    os.environ.pop('OFFSCRIPT_TIER_THRESHOLD', None)
    engines = [
        ('baseline-off', args.baseline, None, 'offscript'),
        ('baseline-2', args.baseline, '2', 'offscript'),
        ('candidate-off', args.cli, None, 'offscript'),
        ('candidate-2', args.cli, '2', 'offscript'),
        ('quickjs-ng', args.qjs, None, 'quickjs'),
    ]
    try:
        for name, (source, count) in inputs.items():
            if args.case and name not in args.case: continue
            path = args.work / (name + '.js')
            path.write_text(source)
            timed = args.work / (name + '-timed.js')
            timed.write_text(source + '\nvar coldStarted = Date.now(); __evalRun(1); '
                'var coldMs = Date.now()-coldStarted; var samples=[]; '
                'for(var s=0;s<3;s++) { var start=Date.now(); __evalRun(' + str(count) + '); '
                'samples.push(Date.now()-start); } '
                'print(JSON.stringify({cold_ms:coldMs, warm_ms:samples}));\n')
            row = {label: [] for label, *_ in engines}
            row['native_probe'] = {'off': [], '2': []}
            for repeat in range(args.repetitions):
                # Rotate independent processes; all measurements are serial.
                order = engines[repeat % len(engines):] + engines[:repeat % len(engines)]
                for label, binary, threshold, kind in order:
                    os.environ['OFFSCRIPT_CACHE_DIR'] = str(args.work / ('cache-' + label))
                    if threshold: os.environ['OFFSCRIPT_TIER_THRESHOLD'] = threshold
                    else: os.environ.pop('OFFSCRIPT_TIER_THRESHOLD', None)
                    command = ['taskset', '-c', args.cpu, str(binary.resolve()), 'run' if kind == 'offscript' else '--script']
                    engine = differential.Engine(label, command, kind)
                    outcome = engine.run(timed, 300)
                    if outcome.status != 'ok': raise RuntimeError((label, name, outcome))
                    sample = json.loads(outcome.stdout)
                    sample['warm_ns_per_call'] = statistics.median(sample['warm_ms']) * 1e6 / count
                    row[label].append(sample)
                for threshold in ('off', '2'):
                    env = dict(os.environ, OFFSCRIPT_CACHE_DIR=str(args.work / 'probe-cache'))
                    env.pop('OFFSCRIPT_TIER_THRESHOLD', None)
                    process = subprocess.run(['taskset', '-c', args.cpu, str(args.probe.resolve()), str(path), threshold, str(count)],
                        capture_output=True, text=True, timeout=300, env=env)
                    if process.returncode: raise RuntimeError(process.stderr + process.stdout)
                    row['native_probe'][threshold].append(json.loads(process.stdout.splitlines()[-1]))
            rows[name] = row
            print(name, {label: statistics.median(sample['warm_ns_per_call'] for sample in row[label]) for label, *_ in engines}, flush=True)
            (args.work / 'results.json').write_text(json.dumps({'cpu': args.cpu, 'iterations': args.iterations,
                'repetitions': args.repetitions, 'clock': 'Date.now milliseconds; warm batch / calls',
                'rows': rows}, indent=2) + '\n')
    finally:
        os.environ.clear()
        os.environ.update(original_environment)


if __name__ == '__main__':
    main()
