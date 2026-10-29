#!/usr/bin/env python3
"""Mechanical performance gate: Zoo workload scores, compile time and output size.

Compiles the six supported Zoo workloads and a minimal program with a candidate
CLI, runs each workload --repetitions times pinned to --cpus, and compares the
medians. Exits 1 when a score drops, or a compile time or output size grows,
beyond its budget. With --reference, the reference CLI is measured in the same
run, alternating with the candidate, so load on a busy host affects both;
--baseline compares with a recording instead, which needs a quiet host.

  scripts/perf-gate.py --ferro new/ferroscript --reference old/ferroscript
  scripts/perf-gate.py --ferro target/test262/ferroscript --record /data/ferro-agents/perf-baseline.json
  scripts/perf-gate.py --ferro target/test262/ferroscript --baseline /data/ferro-agents/perf-baseline.json
"""
import argparse
from datetime import datetime, timezone
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import resource
import shutil
import statistics
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location('zoo', ROOT / 'scripts/bench-zoo-generalization.py')
zoo = importlib.util.module_from_spec(spec)
spec.loader.exec_module(zoo)
# The fixed runtime cost every compiled program pays.
MINIMAL = 'print(1);\n'


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def compile_program(ferro, source, wasm, cpus, timeout):
    """CPU seconds and output bytes. CPU time is less sensitive to scheduling delays on a busy host."""
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    subprocess.run(['taskset', '-c', cpus, str(ferro), 'compile', str(source), '-o', str(wasm)],
                   check=True, capture_output=True, timeout=timeout)
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    seconds = after.ru_utime - before.ru_utime + after.ru_stime - before.ru_stime
    return seconds, wasm.stat().st_size


def measure(executables, repetitions, cpus, timeout, compiles=3):
    """Metrics for each executable; compiles and runs alternate in rotating order."""
    env = {k: v for k, v in os.environ.items() if k not in {'LD_PRELOAD', 'MALLOC_CONF', '_RJEM_MALLOC_CONF'}}
    metrics = [{} for _ in executables]
    with tempfile.TemporaryDirectory(prefix='ferroscript-perf-gate-') as directory:
        directory = Path(directory)
        minimal = directory / 'minimal.js'
        minimal.write_text(MINIMAL)
        modules = {}
        programs = [('minimal', None, minimal)]
        for name, (label, expected) in zoo.BENCHMARKS.items():
            source = ROOT / 'vendor/javascript-zoo/bench' / f'{name}.js'
            if sha(source) != expected:
                raise ValueError(f'unexpected Zoo source for {name}')
            programs.append((name, label, source))
        for name, label, source in programs:
            # Repeated, interleaved compiles: one compile's CPU time on a busy
            # host varies by tens of percent.
            seconds = [[] for _ in executables]
            for _ in range(compiles):
                for index, ferro in enumerate(executables):
                    modules[index, name] = directory / f'{name}-{index}.wasm'
                    cpu, size = compile_program(ferro, source, modules[index, name], cpus, timeout)
                    seconds[index].append(cpu)
            for index in range(len(executables)):
                metrics[index][name] = {'compile_seconds': statistics.median(seconds[index]),
                                        'wasm_bytes': modules[index, name].stat().st_size,
                                        'wasm_sha256': sha(modules[index, name])}
                if label:
                    metrics[index][name].update(label=label, scores=[])
        order = list(range(len(executables)))
        for repetition in range(repetitions):
            for name in zoo.BENCHMARKS:
                for index in order[repetition % len(order):] + order[:repetition % len(order)]:
                    label = metrics[index][name]['label']
                    result = subprocess.run(['taskset', '-c', cpus, str(executables[index]), 'run',
                                             str(modules[index, name]), '--gc-heap-mib', '8'],
                                            capture_output=True, text=True, timeout=timeout, env=env)
                    match = re.search(rf'^{re.escape(label)}: ([0-9.e+]+)$', result.stdout, re.M)
                    if result.returncode or not match:
                        raise RuntimeError(f'{name} failed with {executables[index]}: {result.stderr[-500:]}')
                    metrics[index][name]['scores'].append(float(match[1]))
    for entry in (entry for run in metrics for entry in run.values()):
        if 'scores' in entry:
            entry['score'] = statistics.median(entry['scores'])
    return metrics


def compare(baseline, candidate, budgets):
    """Rows of (metric, baseline, candidate, relative change, failed)."""
    rows = []
    for name, entry in candidate.items():
        old = baseline['metrics'].get(name)
        if old is None:
            continue
        checks = [('compile_seconds', -1, budgets['compile']), ('wasm_bytes', -1, budgets['size'])]
        if 'score' in entry:
            # Identical modules run the same generated code; only the host
            # runtime could change their speed, so allow more measurement noise.
            identical = entry.get('wasm_sha256') is not None and entry.get('wasm_sha256') == old.get('wasm_sha256')
            checks.insert(0, ('score', 1, budgets['identical_score'] if identical else budgets['score']))
        for key, direction, budget in checks:
            change = entry[key] / old[key] - 1
            rows.append((f'{name}.{key}', old[key], entry[key], change, direction * change < -budget))
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--ferro', type=Path, required=True)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument('--reference', type=Path, help='measure this CLI alongside and compare with it')
    action.add_argument('--baseline', type=Path, help='compare with this recorded baseline')
    action.add_argument('--record', type=Path, help='write a new baseline here')
    parser.add_argument('--repetitions', type=int, default=5)
    parser.add_argument('--compiles', type=int, default=3, help='compiles per program and CLI; the median counts')
    parser.add_argument('--cpus', default='2,3')
    parser.add_argument('--timeout', type=float, default=180)
    parser.add_argument('--score-budget', type=float, default=0.05, help='largest allowed score drop')
    parser.add_argument('--compile-budget', type=float, default=0.20, help='largest allowed compile-time growth')
    parser.add_argument('--identical-score-budget', type=float, default=0.15,
                        help='largest allowed score drop for a workload whose module is byte-identical')
    parser.add_argument('--size-budget', type=float, default=0.02, help='largest allowed output-size growth')
    parser.add_argument('--output', type=Path, help='write the measurements and comparison as JSON')
    args = parser.parse_args()
    if not shutil.which('taskset'):
        parser.error('taskset is required')
    ferro = args.ferro.resolve()
    executables = [ferro] + ([args.reference.resolve()] if args.reference else [])
    measured = measure(executables, args.repetitions, args.cpus, args.timeout, args.compiles)
    metrics = measured[0]
    result = {'recorded_utc': datetime.now(timezone.utc).isoformat(), 'ferro_sha256': sha(ferro),
              'repetitions': args.repetitions, 'cpus': args.cpus, 'metrics': metrics}
    if args.record:
        args.record.write_text(json.dumps(result, indent=2) + '\n')
        for name, entry in metrics.items():
            print(f'{name:14} score={entry.get("score", "-")} compile={entry["compile_seconds"]:.2f}s '
                  f'wasm={entry["wasm_bytes"]:,}')
        print(f'recorded {args.record}')
        return
    if args.reference:
        baseline = {'ferro_sha256': sha(executables[1]), 'metrics': measured[1]}
        result['reference'] = baseline
    else:
        baseline = json.loads(args.baseline.read_text())
    budgets = {'score': args.score_budget, 'compile': args.compile_budget, 'size': args.size_budget,
               'identical_score': args.identical_score_budget}
    rows = compare(baseline, metrics, budgets)
    for metric, old, new, change, failed in rows:
        print(f'{"FAIL" if failed else "ok  "} {metric:32} {old:>12,.2f} -> {new:>12,.2f} ({change:+.1%})')
    result['comparison'] = [dict(zip(['metric', 'baseline', 'candidate', 'change', 'failed'], row)) for row in rows]
    if args.output:
        args.output.write_text(json.dumps(result, indent=2) + '\n')
    sys.exit(1 if any(row[-1] for row in rows) else 0)


if __name__ == '__main__':
    main()
