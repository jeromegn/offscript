#!/usr/bin/env python3
"""Mechanical performance gate: Zoo workload instructions and scores, compile time, output size,
and memory (compile page faults, compile and run peak resident memory).

Compiles the six supported Zoo workloads and a minimal program with a candidate
CLI. The primary speed metric counts user-space instructions (perf stat -e
instructions:u) for a fixed number of iterations of each workload, minus a
setup-only run of the same driver, so the count excludes Wasmtime compilation
and runtime start-up and barely depends on host load. The workloads' own
wall-clock scores remain a secondary metric with a loose budget, for slowdowns
that instruction counts miss (cache misses, memory traffic). Exits 1 when the
instructions or a score, a compile time or an output size regress beyond their
budgets, or when building a string by repeated appends scales worse than
--scaling-budget (instructions for 4n appends over those for n). With
--reference, the reference CLI is measured in the same run,
alternating with the candidate, so load on a busy host affects both; --baseline
compares with a recording instead. perf must be able to count instructions:u
(kernel.perf_event_paranoid <= 2); the gate fails otherwise.

  scripts/perf-gate.py --offscript new/offscript --reference old/offscript
  scripts/perf-gate.py --offscript target/test262/offscript --record /data/ferro-agents/perf-baseline.json
  scripts/perf-gate.py --offscript target/test262/offscript --baseline /data/ferro-agents/perf-baseline.json
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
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
# Iterations of each benchmark's run function in the instruction-count driver:
# a few billion instructions at the time of writing, far above the setup-run
# variation. Changing them changes the metric; record a new baseline.
ITERATIONS = {'raytrace': 4, 'richards': 30, 'navier-stokes': 3, 'deltablue': 20, 'splay': 60, 'crypto': 1}
DRIVER_DONE = 'offscript-perf-gate: done'
# Scaling guard: building a string by repeated `+=` must stay amortized
# linear (docs/strings.md). The same instruction counting measures n and 4n
# appends, minus a zero-append run; the 4n run may cost at most --scaling-budget
# times the n run (4.0 is linear; a quadratic implementation measures ~16).
# Only the candidate is checked, and a run that times out counts as failing.
APPEND_COUNT = 250000
APPEND_TIMEOUT = 60


def driver(source, iterations):
    """The Zoo script with its timed suite runner replaced by a fixed-iteration
    loop. The deterministic random-number generator is reset first, as the
    suite runner does, so every run executes the same work."""
    start = source.rindex('BenchmarkSuite.RunSuites(')
    return source[:start] + f'''
BenchmarkSuite.ResetRNG();
for (var __fsSuite = 0; __fsSuite < BenchmarkSuite.suites.length; __fsSuite++) {{
  var __fsBenchmarks = BenchmarkSuite.suites[__fsSuite].benchmarks;
  for (var __fsIndex = 0; __fsIndex < __fsBenchmarks.length; __fsIndex++) {{
    var __fsBenchmark = __fsBenchmarks[__fsIndex];
    __fsBenchmark.Setup();
    for (var __fsRun = 0; __fsRun < {iterations}; __fsRun++) __fsBenchmark.run();
    __fsBenchmark.TearDown();
  }}
}}
print('{DRIVER_DONE}');
'''


def append_driver(count):
    """A string of `count` units built one `+=` at a time inside a function."""
    return f'''(function () {{
  var s = '';
  for (var i = 0; i < {count}; i++) s += 'x';
  if (s.length !== {count}) throw new Error('string-append: wrong length');
}})();
print('{DRIVER_DONE}');
'''


def append_scaling(offscript, directory, cpus, timeout, repetitions, env):
    """Instructions for APPEND_COUNT and 4 * APPEND_COUNT appends, each minus a
    zero-append run, and their ratio; infinite when a run fails or times out."""
    counts = {}
    for count in (0, APPEND_COUNT, 4 * APPEND_COUNT):
        script = directory / f'string-append-{count}.js'
        script.write_text(append_driver(count))
        module = directory / f'string-append-{count}.wasm'
        compile_program(offscript, script, module, cpus, timeout)
        samples = []
        # The first run compiles the module and caches its native code; count warm runs.
        for _ in range(repetitions + 1):
            try:
                samples.append(run_driver(offscript, module, cpus, APPEND_TIMEOUT, env))
            except (RuntimeError, subprocess.TimeoutExpired):
                return {'append_count': APPEND_COUNT, 'scaling': float('inf')}
        counts[count] = statistics.median(samples[1:])
    small = counts[APPEND_COUNT] - counts[0]
    large = counts[4 * APPEND_COUNT] - counts[0]
    return {'append_count': APPEND_COUNT, 'instructions_n': small, 'instructions_4n': large,
            'scaling': large / small if small > 0 else float('inf')}


def parse_counter(text, event):
    """The count of one event from `perf stat -x,` output, or None."""
    for line in text.splitlines():
        fields = line.split(',')
        if len(fields) > 2 and fields[2].startswith(event):
            return int(fields[0]) if fields[0].isdigit() else None
    return None


def parse_instructions(text):
    """The instructions:u count from `perf stat -x,` output, or None."""
    return parse_counter(text, 'instructions')


class RusagePopen(subprocess.Popen):
    """Popen that keeps the child's wait4 usage, so peak RSS is that of the measured
    command (ru_maxrss covers waited-for descendants: here perf and its target)."""
    rusage = None

    def _try_wait(self, wait_flags):
        try:
            pid, status, usage = os.wait4(self.pid, wait_flags)
        except ChildProcessError:
            return (self.pid, 0)
        if pid == self.pid:
            self.rusage = usage
        return (pid, status)


def waited(command, timeout, env=None):
    """Run command; (completed process, peak resident KiB or None)."""
    with RusagePopen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env) as child:
        try:
            stdout, stderr = child.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            child.kill()
            child.communicate()
            raise
    peak = child.rusage.ru_maxrss if child.rusage is not None else None
    return subprocess.CompletedProcess(command, child.returncode, stdout, stderr), peak


def perf_stat(command, cpus, timeout, env=None):
    """Run command pinned to cpus under perf stat; (completed process, user-space instructions).
    The process also carries `page_faults` and `peak_rss_kib` attributes."""
    with tempfile.NamedTemporaryFile('r', prefix='offscript-perf-stat-', suffix='.csv') as stat:
        result, peak = waited(['taskset', '-c', cpus, 'perf', 'stat', '-x,', '-e', 'instructions:u,page-faults',
                               '-o', stat.name, '--', *map(str, command)], timeout, env)
        text = Path(stat.name).read_text()
        result.page_faults = parse_counter(text, 'page-faults')
        result.peak_rss_kib = peak
        return result, parse_instructions(text)


def cpu_count(cpus):
    """The number of CPUs in a taskset list such as '2,3' or '4-7'."""
    count = 0
    for part in cpus.split(','):
        first, _, last = part.partition('-')
        count += int(last or first) - int(first) + 1
    return max(1, count)


def require_perf(cpus):
    """Fail clearly, rather than fall back, when instructions cannot be counted."""
    if not shutil.which('perf'):
        sys.exit('perf-gate: perf is required to count instructions (install linux perf)')
    result, count = perf_stat(['true'], cpus, 30)
    if result.returncode or not count:
        try:
            paranoid = Path('/proc/sys/kernel/perf_event_paranoid').read_text().strip()
        except OSError:
            paranoid = 'unknown'
        sys.exit('perf-gate: perf stat cannot count instructions:u '
                 f'(kernel.perf_event_paranoid={paranoid}; it must be 2 or lower):\n{result.stderr[-500:]}')


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def compile_program(offscript, source, wasm, cpus, timeout):
    """CPU seconds, user-space instructions and output bytes. CPU time is less
    sensitive to scheduling delays on a busy host; instructions barely at all."""
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    result, instructions = perf_stat([offscript, 'compile', source, '-o', wasm], cpus, timeout)
    if result.returncode or instructions is None:
        raise RuntimeError(f'compiling {source} failed with {offscript}: {result.stderr[-500:]}')
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    seconds = after.ru_utime - before.ru_utime + after.ru_stime - before.ru_stime
    return seconds, instructions, wasm.stat().st_size, result.page_faults, result.peak_rss_kib


def run_driver(offscript, module, cpus, timeout, env):
    """User-space instructions of one fixed-iteration driver run."""
    result, instructions = perf_stat([offscript, 'run', module, '--gc-heap-mib', '8'], cpus, timeout, env)
    if result.returncode or DRIVER_DONE not in result.stdout or instructions is None:
        raise RuntimeError(f'{module.name} failed with {offscript}: {result.stderr[-500:]}')
    return instructions


def measure(executables, repetitions, cpus, timeout, compiles=3, instruction_repetitions=2):
    """Metrics for each executable; compiles and runs alternate in rotating order."""
    base_env = {k: v for k, v in os.environ.items() if k not in {'LD_PRELOAD', 'MALLOC_CONF', '_RJEM_MALLOC_CONF'}}
    metrics = [{} for _ in executables]
    with tempfile.TemporaryDirectory(prefix='offscript-perf-gate-') as directory:
        directory = Path(directory)
        # `run` caches each program's native code. Each executable gets a cache
        # of its own, private to this measurement.
        envs = [{**base_env, 'OFFSCRIPT_CACHE_DIR': str(directory / f'cache-{index}')}
                for index in range(len(executables))]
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
            counts = [[] for _ in executables]
            faults = [[] for _ in executables]
            peaks = [[] for _ in executables]
            for _ in range(compiles):
                for index, offscript in enumerate(executables):
                    modules[index, name] = directory / f'{name}-{index}.wasm'
                    cpu, instructions, size, fault_count, peak = compile_program(
                        offscript, source, modules[index, name], cpus, timeout)
                    seconds[index].append(cpu)
                    counts[index].append(instructions)
                    if fault_count is not None:
                        faults[index].append(fault_count)
                    if peak is not None:
                        peaks[index].append(peak)
            for index in range(len(executables)):
                # Load only slows a process down: the fastest compile is the
                # least disturbed measurement of its CPU time.
                metrics[index][name] = {'compile_seconds': min(seconds[index]),
                                        'compile_seconds_median': statistics.median(seconds[index]),
                                        'compile_instructions': statistics.median(counts[index]),
                                        'wasm_bytes': modules[index, name].stat().st_size,
                                        'wasm_sha256': sha(modules[index, name])}
                # Memory of the compile. Page faults are nearly deterministic for
                # an allocation pattern (median); peak RSS varies a few percent with
                # compiler-thread interleaving, so, like compile time, take the least.
                if faults[index]:
                    metrics[index][name]['compile_page_faults'] = statistics.median(faults[index])
                if peaks[index]:
                    metrics[index][name]['compile_peak_rss_kib'] = min(peaks[index])
                if label:
                    metrics[index][name].update(label=label, scores=[])
        # Fixed-iteration drivers, and setup-only drivers whose count (runtime
        # start-up, benchmark setup) is subtracted. Every driver runs once first,
        # untimed: that run compiles it with Wasmtime and, for executables that
        # cache native code, stores it, so the counted runs of both kinds load
        # the same way. The first setup run's excess is Wasmtime's compilation.
        # Instruction counts do not depend on scheduling, so these compiles and
        # runs share the measurement CPUs concurrently, one process per CPU.
        drivers = {}
        jobs = []
        for name in zoo.BENCHMARKS:
            source = (ROOT / 'vendor/javascript-zoo/bench' / f'{name}.js').read_text()
            for iterations, kind in ((ITERATIONS[name], 'run'), (0, 'setup')):
                script = directory / f'{name}-{kind}.js'
                script.write_text(driver(source, iterations))
                for index, offscript in enumerate(executables):
                    drivers[index, name, kind] = directory / f'{name}-{kind}-{index}.wasm'
                    jobs.append((offscript, script, drivers[index, name, kind], cpus, timeout))
        workers = cpu_count(cpus)
        with ThreadPoolExecutor(workers) as pool:
            list(pool.map(lambda job: compile_program(*job), jobs))
            first = [(index, name, kind) for name in zoo.BENCHMARKS for kind in ('setup', 'run')
                     for index in range(len(executables))]
            cold = list(pool.map(lambda run: run_driver(executables[run[0]], drivers[run], cpus, timeout,
                                                        envs[run[0]]), first))
            runs = [(index, name, 'setup') for name in zoo.BENCHMARKS for index in range(len(executables))]
            runs += [(index, name, 'run') for _ in range(instruction_repetitions)
                     for name in zoo.BENCHMARKS for index in range(len(executables))]
            counts = pool.map(lambda run: run_driver(executables[run[0]], drivers[run], cpus, timeout,
                                                     envs[run[0]]), runs)
            for (index, name, kind), count in zip(runs, counts):
                entry = metrics[index][name]
                entry.setdefault('iterations', ITERATIONS[name])
                if kind == 'setup':
                    entry['setup_instructions'] = count
                else:
                    entry.setdefault('instruction_samples', []).append(count)
            for (index, name, kind), count in zip(first, cold):
                if kind == 'setup':
                    metrics[index][name]['first_setup_instructions'] = count
        # The scaling guard is absolute, so only the candidate is measured.
        metrics[0]['string-append'] = append_scaling(executables[0], directory, cpus, timeout,
                                                     instruction_repetitions, envs[0])
        order = list(range(len(executables)))
        for repetition in range(repetitions):
            for name in zoo.BENCHMARKS:
                for index in order[repetition % len(order):] + order[:repetition % len(order)]:
                    label = metrics[index][name]['label']
                    result, peak = waited(['taskset', '-c', cpus, str(executables[index]), 'run',
                                           str(modules[index, name]), '--gc-heap-mib', '8'], timeout, envs[index])
                    if peak is not None:
                        metrics[index][name].setdefault('run_peak_rss_samples', []).append(peak)
                    match = re.search(rf'^{re.escape(label)}: ([0-9.e+]+)$', result.stdout, re.M)
                    if result.returncode or not match:
                        raise RuntimeError(f'{name} failed with {executables[index]}: {result.stderr[-500:]}')
                    metrics[index][name]['scores'].append(float(match[1]))
    for entry in (entry for run in metrics for entry in run.values()):
        if 'scores' in entry:
            # As for compiles, the best of the timed runs is the least
            # disturbed by other work on the host.
            entry['score'] = max(entry['scores'])
            entry['score_median'] = statistics.median(entry['scores'])
        if entry.get('run_peak_rss_samples'):
            entry['run_peak_rss_kib'] = min(entry['run_peak_rss_samples'])
        if 'instruction_samples' in entry:
            entry['instructions'] = statistics.median(entry['instruction_samples']) - entry['setup_instructions']
            # Wasmtime's compilation of the driver, when the executable caches native code (else about 0).
            entry['native_compile_instructions'] = entry['first_setup_instructions'] - entry['setup_instructions']
            if entry['instructions'] <= 0:
                raise RuntimeError(f'nonpositive execution instructions {entry["instructions"]}: '
                                   'the setup and fixed-iteration runs were not measured alike')
    return metrics


RSS_NOISE_KIB = 2048


def compare(baseline, candidate, budgets):
    """Rows of (metric, baseline, candidate, relative change, failed)."""
    rows = []
    scaling = candidate.get('string-append', {}).get('scaling')
    if scaling is not None:
        # Reported against linear growth (4.0); fails above the budget.
        rows.append(('string-append.scaling', 4.0, scaling, scaling / 4.0 - 1, scaling > budgets['scaling']))
    for name, entry in candidate.items():
        old = baseline['metrics'].get(name)
        if old is None or name == 'string-append':
            continue
        checks = [('compile_seconds', -1, budgets['compile']), ('compile_instructions', -1, budgets['compile']),
                  ('wasm_bytes', -1, budgets['size']),
                  ('compile_page_faults', -1, budgets['faults']), ('compile_peak_rss_kib', -1, budgets['rss']),
                  ('run_peak_rss_kib', -1, budgets['rss'])]
        if 'score' in entry:
            # Identical modules run the same generated code; only the host
            # runtime could change their speed, so allow more measurement noise.
            identical = entry.get('wasm_sha256') is not None and entry.get('wasm_sha256') == old.get('wasm_sha256')
            checks.insert(0, ('score', 1, budgets['identical_score'] if identical else budgets['score']))
        if 'instructions' in entry:
            checks.insert(0, ('instructions', -1, budgets['instructions']))
        for key, direction, budget in checks:
            # Older recordings may lack a metric; compare what both contain.
            if key not in entry or key not in old:
                continue
            change = entry[key] / old[key] - 1
            failed = direction * change < -budget
            if key.endswith('_rss_kib'):
                # Peak RSS of identical binaries varies by up to about 2 MiB
                # (allocation timing); a regression must exceed that as well.
                failed = failed and entry[key] - old[key] > RSS_NOISE_KIB
            if key == 'run_peak_rss_kib':
                # Report only: a run's peak follows GC timing (identical binaries
                # differed by 9.7%, about 25 MB, on splay), unlike a compile's.
                failed = False
            rows.append((f'{name}.{key}', old[key], entry[key], change, failed))
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--offscript', type=Path, required=True)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument('--reference', type=Path, help='measure this CLI alongside and compare with it')
    action.add_argument('--baseline', type=Path, help='compare with this recorded baseline')
    action.add_argument('--record', type=Path, help='write a new baseline here')
    parser.add_argument('--repetitions', type=int, default=5,
                        help='timed score runs per workload and CLI; the best counts')
    parser.add_argument('--instruction-repetitions', type=int, default=2,
                        help='fixed-iteration runs per workload and CLI; the median counts')
    parser.add_argument('--compiles', type=int, default=3,
                        help='compiles per program and CLI; the fastest CPU time and median instructions count')
    parser.add_argument('--cpus', default='2,3')
    parser.add_argument('--timeout', type=float, default=180)
    parser.add_argument('--instruction-budget', type=float, default=0.03,
                        help='largest allowed growth of a workload\'s instruction count')
    parser.add_argument('--score-budget', type=float, default=0.15,
                        help='largest allowed wall-clock score drop (secondary, noisy on a busy host)')
    parser.add_argument('--compile-budget', type=float, default=0.20, help='largest allowed compile-time growth')
    parser.add_argument('--identical-score-budget', type=float, default=0.15,
                        help='largest allowed score drop for a workload whose module is byte-identical')
    parser.add_argument('--size-budget', type=float, default=0.02, help='largest allowed output-size growth')
    parser.add_argument('--fault-budget', type=float, default=0.05, help='largest allowed compile page-fault growth')
    parser.add_argument('--rss-budget', type=float, default=0.05,
                        help='largest allowed compile peak resident memory growth (Zoo run peaks are reported only)')
    parser.add_argument('--scaling-budget', type=float, default=4.5,
                        help='largest allowed instructions(4n)/instructions(n) of the string-append workload')
    parser.add_argument('--output', type=Path, help='write the measurements and comparison as JSON')
    args = parser.parse_args()
    if not shutil.which('taskset'):
        parser.error('taskset is required')
    if args.repetitions < 1 or args.instruction_repetitions < 1 or args.compiles < 1:
        parser.error('repetitions and compiles must be positive')
    require_perf(args.cpus)
    offscript = args.offscript.resolve()
    executables = [offscript] + ([args.reference.resolve()] if args.reference else [])
    measured = measure(executables, args.repetitions, args.cpus, args.timeout, args.compiles,
                       args.instruction_repetitions)
    metrics = measured[0]
    result = {'recorded_utc': datetime.now(timezone.utc).isoformat(), 'offscript_sha256': sha(offscript),
              'repetitions': args.repetitions, 'instruction_repetitions': args.instruction_repetitions,
              'cpus': args.cpus, 'metrics': metrics}
    if args.record:
        args.record.write_text(json.dumps(result, indent=2) + '\n')
        for name, entry in metrics.items():
            if name == 'string-append':
                print(f'{name:14} scaling={entry["scaling"]:.2f}')
                continue
            print(f'{name:14} instructions={entry.get("instructions", "-")} score={entry.get("score", "-")} '
                  f'compile={entry["compile_seconds"]:.2f}s wasm={entry["wasm_bytes"]:,}')
        print(f'recorded {args.record}')
        return
    if args.reference:
        baseline = {'offscript_sha256': sha(executables[1]), 'metrics': measured[1]}
        result['reference'] = baseline
    else:
        baseline = json.loads(args.baseline.read_text())
    budgets = {'instructions': args.instruction_budget, 'score': args.score_budget,
               'compile': args.compile_budget, 'size': args.size_budget,
               'identical_score': args.identical_score_budget, 'scaling': args.scaling_budget,
               'faults': args.fault_budget, 'rss': args.rss_budget}
    rows = compare(baseline, metrics, budgets)
    for metric, old, new, change, failed in rows:
        print(f'{"FAIL" if failed else "ok  "} {metric:32} {old:>12,.2f} -> {new:>12,.2f} ({change:+.1%})')
    result['comparison'] = [dict(zip(['metric', 'baseline', 'candidate', 'change', 'failed'], row)) for row in rows]
    if args.output:
        args.output.write_text(json.dumps(result, indent=2) + '\n')
    sys.exit(1 if any(row[-1] for row in rows) else 0)


if __name__ == '__main__':
    main()
