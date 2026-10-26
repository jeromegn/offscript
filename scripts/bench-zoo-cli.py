#!/usr/bin/env python3
"""Recheck pinned Zoo workloads using existing unified CLI binaries; never builds Rust."""
import argparse
import hashlib
import importlib.util
import json
import math
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import time

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location('zoo', ROOT/'scripts/bench-zoo-generalization.py')
zoo = importlib.util.module_from_spec(spec)
spec.loader.exec_module(zoo)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--cli', type=Path, default=ROOT/'target/release/ferroscript')
    p.add_argument('--system-cli', type=Path, help='optional equivalent compiler/runtime before allocator change')
    p.add_argument('--previous-runner', type=Path, help='frozen legacy js --run-wasm host')
    p.add_argument('--previous-artifacts', type=Path, help='previous Zoo comparison directory with optimized/program.wasm')
    p.add_argument('--quickjs', type=Path, default=ROOT/'target/tools/quickjs/quickjs-2026-06-04/qjs')
    p.add_argument('--output', type=Path, required=True)
    p.add_argument('--repetitions', type=int, default=3)
    p.add_argument('--cpus', default='2,3')
    p.add_argument('--timeout', type=float, default=180)
    p.add_argument('--benchmarks', nargs='+', choices=zoo.BENCHMARKS, default=list(zoo.BENCHMARKS))
    args = p.parse_args()
    if bool(args.previous_runner) != bool(args.previous_artifacts):
        p.error('previous runner and artifacts must be provided together')
    if args.repetitions < 1 or args.timeout <= 0:
        p.error('positive repetitions and timeout required')
    time_tool, taskset = shutil.which('time'), shutil.which('taskset')
    if not time_tool or not taskset:
        p.error('GNU time and taskset are required')
    out = args.output.resolve(); out.mkdir(parents=True, exist_ok=True)
    if (out/'report.json').exists():
        p.error('choose a fresh output directory')
    cli, quickjs = args.cli.resolve(), args.quickjs.resolve()
    system = args.system_cli.resolve() if args.system_cli else None
    previous = args.previous_runner.resolve() if args.previous_runner else None
    previous_artifacts = args.previous_artifacts.resolve() if args.previous_artifacts else None
    files = [cli, quickjs, Path(__file__), ROOT/'scripts/bench-zoo-generalization.py']
    files += [f for f in [system, previous] if f]
    env = os.environ.copy()
    for key in ['LD_PRELOAD', 'MALLOC_CONF', '_RJEM_MALLOC_CONF']:
        env.pop(key, None)
    quick_version = subprocess.run([str(quickjs), '--help'], capture_output=True, text=True, env=env).stdout.splitlines()[0]
    assert quick_version.startswith('QuickJS'), quick_version
    report = {'complete':False, 'zoo_revision':zoo.REVISION, 'quickjs_version':quick_version,
        'settings':{k:str(v) if isinstance(v,Path) else v for k,v in vars(args).items()},
        'protocol':'unchanged stock Zoo/Octane harness; compile all current JS sources before timing; '
                   'fresh processes, serial rotated engine order on specified CPU affinity; no fuel; '
                   'old host uses its historical 8 MiB heap; explicit current 8/2 MiB heap controls',
        'memory_scope':'GNU time peak process RSS includes Wasmtime JIT compilation, setup and execution; '
                       'source-to-Wasm compilation runs in separate processes and is recorded separately',
        'limitations':'shared development host, CPU affinity is not exclusive isolation; '
                      'generic JavaScript only; six supported workloads, not a full Zoo score',
        'hashes':{str(f):sha(f) for f in files}, 'benchmarks':{}}
    def save():
        (out/'report.json').write_text(json.dumps(report,indent=2)+'\n')
    def command_with_metrics(command, metrics):
        return [time_tool, '--format', '{"max_rss_kib":%M,"user_seconds":%U,"system_seconds":%S,"wall_seconds":%e}',
                '--output', str(metrics), '--', taskset, '-c', args.cpus, *command]

    # Each current module is shared by the heap and allocator controls.
    for name in args.benchmarks:
        label, expected_hash = zoo.BENCHMARKS[name]
        source = ROOT/'vendor/javascript-zoo/bench'/f'{name}.js'
        assert sha(source) == expected_hash, name
        directory = out/name; directory.mkdir()
        source_copy = directory/'input.js'; source_copy.write_bytes(source.read_bytes())
        wasm = directory/'current.wasm'
        metrics = directory/'compile.process.json'
        command = command_with_metrics([str(cli),'compile',str(source_copy),'-o',str(wasm)],metrics)
        started = time.monotonic()
        result = subprocess.run(command,capture_output=True,text=True,env=env,timeout=args.timeout)
        (directory/'compile.stdout').write_text(result.stdout)
        (directory/'compile.stderr').write_text(result.stderr)
        if result.returncode or not wasm.exists():
            raise RuntimeError(f'{name} compilation failed; inspect {directory}')
        entry = {'label':label,'source_sha256':expected_hash,'source_bytes':source.stat().st_size,
                 'current_wasm_sha256':sha(wasm),'current_wasm_bytes':wasm.stat().st_size,
                 'compile':{'command':command,'seconds':time.monotonic()-started,'metrics':json.loads(metrics.read_text())},'runs':[]}
        if previous:
            prior_dir = previous_artifacts/name/'optimized'
            assert sha(prior_dir/'input.js') == expected_hash, 'previous module input differs'
            old = directory/'previous.wasm'; shutil.copy2(prior_dir/'program.wasm',old)
            old_report = json.loads((previous_artifacts/'comparison.json').read_text())
            expected_wasm = old_report['benchmarks'][name]['artifacts']['optimized']['wasm_sha256']
            assert sha(old) == expected_wasm, 'previous module changed'
            entry.update(previous_wasm_sha256=sha(old),previous_wasm_bytes=old.stat().st_size)
        report['benchmarks'][name] = entry; save()
        print(f'Compiled {name}: {wasm.stat().st_size} bytes',flush=True)

    engines = ([] if not previous else ['previous-8m']) + ([] if not system else ['system-8m']) + ['current-8m','current-2m','quickjs']
    report['engines'] = engines
    for repetition in range(args.repetitions):
        for case_index,name in enumerate(args.benchmarks):
            entry = report['benchmarks'][name]; directory = out/name
            offset = (repetition + case_index) % len(engines)
            for engine in engines[offset:] + engines[:offset]:
                if engine == 'previous-8m': command = [str(previous),'--run-wasm',str(directory/'previous.wasm')]
                elif engine == 'quickjs': command = [str(quickjs),str(directory/'input.js')]
                else:
                    executable = system if engine == 'system-8m' else cli
                    command = [str(executable),'run',str(directory/'current.wasm'),'--gc-heap-mib','2' if engine == 'current-2m' else '8']
                stem = f'{engine}-{repetition}'; metrics = directory/f'{stem}.process.json'
                command = command_with_metrics(command,metrics)
                start = time.monotonic(); load = os.getloadavg()
                print(f'Running {name}/{stem}',flush=True)
                result = subprocess.run(command,capture_output=True,text=True,env=env,timeout=args.timeout)
                (directory/f'{stem}.stdout').write_text(result.stdout)
                (directory/f'{stem}.stderr').write_text(result.stderr)
                labels = [entry['label'], *zoo.EXTRA_SCORES.get(name,[])]
                values = {}; lines = result.stdout.splitlines()
                for label,line in zip(labels,lines):
                    match = re.fullmatch(re.escape(label)+r': ([0-9]+(?:\.[0-9]+)?(?:e[+-]?[0-9]+)?)',line)
                    if match:values[label]=float(match[1])
                row = {'engine':engine,'repetition':repetition,'command':command,
                       'exit_code':result.returncode,'scores':values,'seconds':time.monotonic()-start,
                       'load_before':load,'load_after':os.getloadavg(),
                       'metrics':json.loads(metrics.read_text()) if result.returncode==0 else None}
                entry['runs'].append(row);save()
                if result.returncode or result.stderr or len(lines)!=len(labels) or len(values)!=len(labels) or not all(math.isfinite(v) and v>0 for v in values.values()):
                    raise RuntimeError(f'Failed {name}/{stem}; inspect stdout/stderr')
                print(f'  {values}; peak {row["metrics"]["max_rss_kib"]/1024:.1f} MiB',flush=True)
    for name,entry in report['benchmarks'].items():
        entry['summary']={engine:{
            'score':statistics.median(r['scores'][entry['label']] for r in entry['runs'] if r['engine']==engine),
            'score_range':[min(r['scores'][entry['label']] for r in entry['runs'] if r['engine']==engine),max(r['scores'][entry['label']] for r in entry['runs'] if r['engine']==engine)],
            'peak_rss_mib':statistics.median(r['metrics']['max_rss_kib']/1024 for r in entry['runs'] if r['engine']==engine),
            'extra_scores':{label:statistics.median(r['scores'][label] for r in entry['runs'] if r['engine']==engine) for label in zoo.EXTRA_SCORES.get(name,[])}
        } for engine in engines}
        assert sha(out/name/'input.js')==entry['source_sha256']
        assert sha(out/name/'current.wasm')==entry['current_wasm_sha256']
        if previous:assert sha(out/name/'previous.wasm')==entry['previous_wasm_sha256']
    for f,h in report['hashes'].items():assert sha(Path(f))==h,f
    report['complete']=True;save()
    print('Complete',flush=True)


if __name__ == '__main__':main()
