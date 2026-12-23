#!/usr/bin/env python3
"""Same-window, identical-input engine comparison behind docs/benchmarks.md.

Every engine runs the byte-identical script, pinned to one core, with the
engines interleaved per repetition (each repetition starts from a different
engine), and every engine's output digest must agree. Process measurement
(taskset, `perf stat -e instructions:u,cycles:u`, peak RSS of the engine alone
through wait4 in bench/rsswrap.c) is `scripts/bench.py`'s `run_process`, and
the workload scripts are `scripts/bench.py`'s `assemble`, so the inputs are the
scoreboard's.

Engines: Offscript (cached visit; `cold` = runtime cached, script not),
QuickJS (Bellard upstream, `qjs --script`), Hermes (`hermesc -O -emit-binary`
ahead of time, then `hermes x.hbc`), Node.js `--jitless` and Node.js with its
JIT (both through bench/lib/node-launch.js, which evaluates the text as a
global classic script).

    scripts/bench-engine-compare.py zoo        # Octane scores through the Zoo prelude
    scripts/bench-engine-compare.py workloads  # fixed-iteration bench/workloads
    scripts/bench-engine-compare.py startup    # empty-script floor and start-up
    scripts/bench-engine-compare.py ts         # bench/native-typescript/*.ts: native, --mode js, emitted JS
    scripts/bench-engine-compare.py report target/bench-live/*.json

Scratch data, caches and JSON results stay in target/bench-live/ (`--out`).
"""
from __future__ import annotations

import argparse
import importlib.util
import json
import math
import os
from pathlib import Path
import platform
import re
import shutil
import statistics
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / 'target/bench-live'
os.environ.setdefault('BENCH_WORK', str(OUT / 'work'))  # bench.py's fetched sources and rsswrap


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


bench = load('bench', ROOT / 'scripts/bench.py')
TOOLS = ROOT / 'target/tools'
QJS = Path(os.environ.get('COMPARE_QJS') or TOOLS / 'quickjs/quickjs-2026-06-04/qjs')
PEERS = bench.tool_paths()
NODE = PEERS['node']
HERMES = PEERS['hermes']
HERMESC = PEERS['hermesc']
NODE_LAUNCH = ROOT / 'bench/lib/node-launch.js'
ZOO = TOOLS / 'javascript-zoo'
ZOO_PRELUDE_SHA = 'c51c097526a3c2768d99f3ad4124a4999051ed1786a66a69b46a61c67b088a75'
# Octane sources as javascript-zoo ships them (SHA-256 from scripts/zoo-compare.py).
ZOO_SOURCES = {
    'richards': ('Richards', '98872e3ef6a399a7e783e90b6e8ba9ec39ee8be2af330142d2c83396881cbc80'),
    'deltablue': ('DeltaBlue', 'c56b4042b3ce16073483333ae3e0432bd4ef94089f357dd71e8cc8a50c76ca73'),
    'crypto': ('Crypto', 'f54860a994aa6a8664b97938d5f592b048e7fbcf37f7811f734c0473bcf9b090'),
    'raytrace': ('RayTrace', '5a6110dddc78de04c9782ceb5047d3a23178fab23e7e50d38c4b8767128ace7d'),
    'navier-stokes': ('NavierStokes', 'f6788c96f00aa61f9dbdca113e1e57b08572a643b281d3a7b940f8f974179d47'),
    'splay': ('Splay', '339edcfb34d7eecbe2d8c84d9263df7dd003955e33e726bbe3ac18f5fe0ceb74'),
    'earley-boyer': ('EarleyBoyer', '5af40115948d48fdc30d404708bcfabe41437af1a66c9714cedc8b017ca56272'),
    'regexp': ('RegExp', 'e369ccb1bc95519c847c32b0cf0a66ccd82a055280dfed2b48678e1c1f8cff2f'),
    'pdfjs': ('PdfJS', 'f8a4ad16ccd53959b4fc807991afe2d3c5c190cc38d5f3a2725d4ba9bd478807'),
    'gbemu': ('Gameboy', '2aa896e17ae5ae324bdf65d0bf5077f5322f2f32a0cd5314191a7544c3476f86'),
    'box2d': ('Box2D', '5861c95848d670f97d4c4e32e71c43f8abf8a5b9bca29f9b6854166b25fa6211'),
    'zlib': ('zlib', '661926572b2fdff05c66039ab9726c22d6f67a092fa4ea68c7df5cb112d7fb2e'),
    'typescript': ('Typescript', '63828b58ce93751cf9ce4d49d0ccebb8c3310228f81b08a8c1b667d875033918'),
}
DEFAULT_WORKLOADS = [
    'zoo-richards', 'zoo-deltablue', 'zoo-crypto', 'zoo-raytrace', 'zoo-navier-stokes', 'zoo-splay',
    'tooling-acorn', 'tooling-esprima', 'tooling-marked', 'app-vdom', 'app-json', 'app-async', 'app-classes',
    'micro-json-stringify', 'micro-array-callbacks', 'micro-int-math', 'octane-regexp',
]
ENGINES = ['offscript', 'qjs', 'hermes', 'node-jitless', 'node']
LABELS = {'offscript': 'Offscript (cached)', 'offscript-cold': 'Offscript (first run)', 'qjs': 'QuickJS 2026-06-04',
          'hermes': 'Hermes 0.13.0 (AoT)', 'node-jitless': 'Node 26 --jitless', 'node': 'Node 26 (V8 JIT)'}
SCORE = re.compile(r'^([A-Za-z0-9]+): ([0-9.eE+-]+)$', re.M)


# --------------------------------------------------------------------------- engines

class Engines:
    def __init__(self, args):
        self.offscript = Path(args.offscript).resolve()
        self.out = Path(args.out)
        self.warm_cache = self.out / 'cache-warm'
        self.runtime_cache = self.out / 'cache-runtime-only'
        self.cpu = args.cpu

    def env(self, cache=None):
        env = bench.base_env()
        env.pop('NODE_OPTIONS', None)
        env['NO_COLOR'] = '1'
        env['OFFSCRIPT_CACHE_DIR'] = str(cache or self.warm_cache)
        return env

    def prime_runtime(self):
        """Build the runtime cache once (unmeasured), keep a pristine copy for cold runs."""
        for cache in (self.warm_cache, self.runtime_cache):
            if not cache.exists():
                cache.mkdir(parents=True, mode=0o700)
                probe = self.out / 'prime.js'
                probe.write_text('print(1);\n')
                run = bench.run_process([self.offscript, 'run', probe], self.env(cache), None, 1800, False)
                if not run.ok:
                    sys.exit(f'priming {cache} failed: {run.stderr[-2000:]}')

    def fresh_cold_cache(self):
        """A copy of the runtime-only cache (reflinked where the file system can)."""
        target = self.out / 'cache-cold'
        shutil.rmtree(target, ignore_errors=True)
        subprocess.run(['cp', '-a', '--reflink=auto', str(self.runtime_cache), str(target)], check=True)
        return target

    def hermes_compile(self, script):
        output = script.with_suffix('.hbc')
        run = bench.run_process([HERMESC, '-O', '-emit-binary', '-out', output, script], self.env(), self.cpu, 600)
        if not run.ok or not output.exists():
            errors = [l.split('error: ', 1)[1].strip() for l in (run.stderr or run.stdout).splitlines() if 'error: ' in l]
            return None, {'error': '; '.join(dict.fromkeys(errors[:2])) or bench.failure_text(run)}
        return output, {'cpu_s': run.cpu, 'rss_mib': run.rss_mib, 'hbc_bytes': output.stat().st_size}

    def command(self, engine, script, hbc=None, extra=()):
        if engine in ('offscript', 'offscript-cold'):
            return [self.offscript, 'run', *extra, script]
        if engine == 'qjs':
            return [QJS, '--script', script]
        if engine == 'hermes':
            return [HERMES, hbc]
        if engine == 'node-jitless':
            return [NODE, '--jitless', NODE_LAUNCH, script]
        if engine == 'node':
            return [NODE, NODE_LAUNCH, script]
        raise ValueError(engine)

    def run(self, engine, script, hbc=None, timeout=900, cache=None, perf=True, extra=()):
        return bench.run_process(self.command(engine, script, hbc, extra), self.env(cache), self.cpu, timeout, perf)

    def run_blocking(self, engine, script, hbc=None, cache=None):
        """Wall time from a blocking wait4 (run_process polls every 5 ms, too coarse for start-up),
        peak RSS and CPU time of the engine alone from bench/rsswrap.c."""
        rss = self.out / 'startup' / 'rss'
        command = ['taskset', '-c', str(self.cpu), bench.rsswrap(), rss, *self.command(engine, script, hbc)]
        start = time.perf_counter()
        process = subprocess.Popen([str(c) for c in command], stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                   env=self.env(cache))
        stdout, stderr = process.communicate()
        run = bench.Run()
        run.wall = time.perf_counter() - start
        run.rc = process.returncode
        fields = rss.read_text().split()
        run.rss_mib, run.cpu = int(fields[0]) / 1024, float(fields[1]) + float(fields[2])
        run.stdout, run.stderr = stdout.decode(errors='replace'), stderr.decode(errors='replace')
        return run


def versions(args):
    def out(command):
        try:
            return subprocess.run(command, capture_output=True, text=True, timeout=30).stdout.strip()
        except OSError as error:
            return str(error)
    cpu = next((l.split(':', 1)[1].strip() for l in Path('/proc/cpuinfo').read_text().splitlines()
                if l.startswith('model name')), platform.processor())
    return {
        'host': {'cpu': cpu, 'kernel': platform.release(), 'loadavg_start': os.getloadavg(),
                 'pinned_cpu': args.cpu, 'date': time.strftime('%Y-%m-%d %H:%M:%S %Z')},
        'offscript': {'path': str(args.offscript), 'sha256': bench.sha256_file(args.offscript),
                      'commit': out(['git', '-C', str(ROOT), 'rev-parse', 'HEAD'])},
        'qjs': out([QJS, '-h']).splitlines()[0] if QJS.exists() else None,
        'node': out([NODE, '-p', 'process.version + " V8 " + process.versions.v8']),
        'hermes': next((l.strip() for l in out([HERMES, '-version']).splitlines() if 'Hermes release' in l), 'v0.13.0'),
    }


def median(values):
    values = [v for v in values if v is not None]
    return statistics.median(values) if values else None


def geomean(values):
    values = [v for v in values if v]
    return math.exp(sum(map(math.log, values)) / len(values)) if values else None


def rotate(items, offset):
    offset %= len(items)
    return items[offset:] + items[:offset]


def save(path, document):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(document, indent=1) + '\n')
    print(f'wrote {path}', file=sys.stderr)


def sample(run):
    return {'ok': run.ok, 'wall_s': run.wall, 'cpu_s': run.cpu, 'rss_mib': run.rss_mib,
            'instructions': run.instructions, 'cycles': run.cycles}


# --------------------------------------------------------------------------- zoo

def cmd_zoo(args, engines):
    zoo = ZOO
    if not zoo.is_dir():
        # Reuse the source archive already verified by zoo-compare.py tools.
        cache = ROOT / 'target/bench/zoo'
        manifest = cache / 'tools.json'
        if not manifest.is_file():
            sys.exit('Missing Octane sources. Run python3 scripts/zoo-compare.py tools')
        revision = json.loads(manifest.read_text())['zoo_revision']
        zoo = cache / 'upstream' / f'javascript-zoo-{revision}'
    prelude_path = zoo / 'harness/prelude-print.js'
    if bench.sha256_file(prelude_path) != ZOO_PRELUDE_SHA:
        sys.exit(f'{prelude_path}: unexpected SHA-256')
    prelude = prelude_path.read_text().strip()
    directory = Path(args.out) / 'zoo'
    directory.mkdir(parents=True, exist_ok=True)
    names = args.names or list(ZOO_SOURCES)
    result = {'versions': versions(args), 'benchmarks': {}}
    engines.prime_runtime()
    for name in names:
        label, digest = ZOO_SOURCES[name]
        source = zoo / 'bench' / f'{name}.js'
        if bench.sha256_file(source) != digest:
            sys.exit(f'{source}: unexpected SHA-256')
        script = directory / f'{name}.js'
        script.write_text(prelude + '\n' + source.read_text())
        entry = result['benchmarks'][name] = {'label': label, 'engines': {}}
        hbc, hermes = engines.hermes_compile(script)
        entry['hermesc'] = hermes
        # first Offscript run: runtime cached, this script not (also fills the warm cache below)
        cold = engines.run('offscript', script, cache=engines.fresh_cold_cache(), timeout=1800)
        entry['offscript_cold'] = {**sample(cold), 'scores': dict(SCORE.findall(cold.stdout))}
        engines.run('offscript', script, perf=False, timeout=1800)  # fill the warm cache
        order = [e for e in args.engines if e != 'hermes' or hbc]
        for repetition in range(args.reps):
            for engine in rotate(order, repetition):
                run = engines.run(engine, script, hbc, timeout=1800)
                scores = {k: float(v) for k, v in SCORE.findall(run.stdout)}
                record = entry['engines'].setdefault(engine, {'runs': []})
                record['runs'].append({**sample(run), 'scores': scores,
                                       'error': None if run.ok and label in scores else bench.failure_text(run)})
                print(f'zoo {name} {engine} {repetition + 1}/{args.reps}: '
                      f'{scores.get(label)} rss {run.rss_mib:.1f} MiB', file=sys.stderr, flush=True)
        if not hbc:
            entry['engines']['hermes'] = {'unsupported': hermes['error']}
        for engine, record in entry['engines'].items():
            runs = [r for r in record.get('runs', []) if r['ok'] and label in r['scores']]
            if not runs:
                record.setdefault('unsupported', record['runs'][0]['error'] if record.get('runs') else 'n/a')
                continue
            record['score'] = median(r['scores'][label] for r in runs)
            if label + 'Latency' in runs[0]['scores']:
                record['latency'] = median(r['scores'][label + 'Latency'] for r in runs)
            for key in ('wall_s', 'rss_mib', 'instructions', 'cycles'):
                record[key] = median(r[key] for r in runs)
    result['versions']['host']['loadavg_end'] = os.getloadavg()
    save(Path(args.out) / 'zoo.json', result)


# --------------------------------------------------------------------------- workloads

BENCH_LINE = re.compile(r'^BENCH (\{.*\})$', re.M)


def cmd_workloads(args, engines):
    directory = Path(args.out) / 'workloads'
    directory.mkdir(parents=True, exist_ok=True)
    result = {'versions': versions(args), 'workloads': {}}
    engines.prime_runtime()
    for workload in bench.load_workloads(args.names or DEFAULT_WORKLOADS):
        iterations = args.iterations or workload.iterations
        scripts = {}
        for count in (0, iterations):
            path = directory / f'{workload.id}.n{count}.js'
            path.write_text(bench.assemble(workload, count))
            scripts[count] = path
        script, empty = scripts[iterations], scripts[0]
        entry = result['workloads'][workload.id] = {'iterations': iterations, 'engines': {},
                                                    'script_sha256': bench.sha256_file(script),
                                                    'script_bytes': script.stat().st_size}
        hbc, hermes = engines.hermes_compile(script)
        hbc0 = engines.hermes_compile(empty)[0] if hbc else None
        entry['hermesc'] = hermes
        cold = engines.run('offscript', script, cache=engines.fresh_cold_cache(), timeout=3600)
        entry['offscript_cold'] = sample(cold)
        for path in (script, empty):
            engines.run('offscript', path, perf=False, timeout=3600)  # fill the warm cache
        order = [e for e in args.engines if e != 'hermes' or hbc]
        baselines = {}
        for engine in order:  # zero-iteration script: start-up, compile/load, init and setup
            baselines[engine] = [engines.run(engine, empty, hbc0, timeout=workload.timeout) for _ in range(2)]
        for repetition in range(args.reps):
            for engine in rotate(order, repetition):
                run = engines.run(engine, script, hbc, timeout=workload.timeout * 3)
                record = entry['engines'].setdefault(engine, {'runs': []})
                match = BENCH_LINE.search(run.stdout)
                data = json.loads(match.group(1)) if match else None
                record['runs'].append({**sample(run), 'iters_ms': data and data['iters'],
                                       'digest': data and data['digest'],
                                       'error': None if run.ok and data else bench.failure_text(run)})
                print(f'{workload.id} {engine} {repetition + 1}/{args.reps}: '
                      f'{sum(data["iters"]) if data else "FAIL"} ms rss {run.rss_mib:.1f}', file=sys.stderr, flush=True)
        if not hbc:
            entry['engines']['hermes'] = {'unsupported': hermes['error']}
        for engine, record in entry['engines'].items():
            runs = [r for r in record.get('runs', []) if r['iters_ms'] is not None and not r['error']]
            if not runs:
                record.setdefault('unsupported', record['runs'][0]['error'] if record.get('runs') else 'n/a')
                continue
            zero = [b for b in baselines[engine] if b.ok]
            zero_instr = median(b.instructions for b in zero)
            record['digests'] = sorted({r['digest'] for r in runs})
            record['ms_per_iter'] = median(statistics.median(r['iters_ms']) for r in runs)
            record['total_ms'] = median(sum(r['iters_ms']) for r in runs)
            record['instr_per_iter'] = median((r['instructions'] - zero_instr) / iterations for r in runs
                                              if r['instructions'] and zero_instr)
            record['rss_mib'] = median(r['rss_mib'] for r in runs)
            record['wall_s'] = median(r['wall_s'] for r in runs)
            record['startup_wall_s'] = median(b.wall for b in zero)
        digests = {d for r in entry['engines'].values() for d in r.get('digests', [])}
        entry['digests_agree'] = len(digests) == 1
        print(f'{workload.id}: digests {"agree" if len(digests) == 1 else "DIFFER: " + str(digests)}', file=sys.stderr)
    result['versions']['host']['loadavg_end'] = os.getloadavg()
    save(Path(args.out) / 'workloads.json', result)


# --------------------------------------------------------------------------- start-up

def cmd_startup(args, engines):
    directory = Path(args.out) / 'startup'
    directory.mkdir(parents=True, exist_ok=True)
    script = directory / 'hello.js'
    script.write_text('(typeof console === "object" ? console.log : print)("ok");\n')  # Hermes has no console
    hbc, hermes = engines.hermes_compile(script)
    engines.prime_runtime()
    engines.run('offscript', script, perf=False)
    result = {'versions': versions(args), 'hermesc': hermes, 'engines': {}}
    order = ['offscript-cold', *args.engines]
    # wall time and peak RSS without perf (its own start-up would be counted), then instructions with it
    for repetition in range(args.reps * 4):
        for engine in rotate(order, repetition):
            cache = engines.fresh_cold_cache() if engine == 'offscript-cold' else None
            run = engines.run_blocking(engine, script, hbc, cache=cache)
            assert run.ok and run.stdout.strip() == 'ok', (engine, run.stderr)
            result['engines'].setdefault(engine, {'runs': [], 'counted': []})['runs'].append(sample(run))
    for repetition in range(3):
        for engine in rotate(order, repetition):
            cache = engines.fresh_cold_cache() if engine == 'offscript-cold' else None
            result['engines'][engine]['counted'].append(sample(engines.run(engine, script, hbc, cache=cache)))
    for engine, record in result['engines'].items():
        for key in ('wall_s', 'cpu_s', 'rss_mib'):
            record[key] = median(r[key] for r in record['runs'])
        for key in ('instructions', 'cycles'):
            record[key] = median(r[key] for r in record['counted'])
        record['wall_min_s'] = min(r['wall_s'] for r in record['runs'])
    save(Path(args.out) / 'startup.json', result)


# --------------------------------------------------------------------------- TypeScript

# Fixed work, identical source: each example plus the same untyped driver (K calls of an entry
# point, then a checksum) is run natively (`run x.ts`), as checked TypeScript (`run --mode js x.ts`),
# and as the tsrs-emitted JavaScript (what `offscript compare` writes as baseline.js) on every JS
# engine. Cost per call = (K=N run - K=0 run) / N, so start-up, compile and caching cancel.
TS_CASES = [
    # (example, driver body with K, N calls, allocation-count argument for `compare --bench` or None)
    ('loop.ts', 'numeric', 'let acc = 0;\nfor (let k = 0; k < K; k++) { acc += numeric(20000); }\n', 1500, 1000),
    ('loop.ts', 'workload', 'let acc = 0;\nfor (let k = 0; k < K; k++) { acc += workload(20000); }\n', 800, 1000),
    ('retained.ts', 'workload', 'let acc = 0;\nfor (let k = 0; k < K; k++) { acc += workload(10000); }\n', 600, 1000),
    ('navier-stokes.ts', 'step', 'const sim = setup();\nlet acc = 0;\nfor (let k = 0; k < K; k++) { acc += step(sim); }\n', 200, None),
]
COUNT_ROWS = {'Workload fuel': 'fuel', 'Number allocations': 'number_allocations',
              'All GC allocations': 'gc_allocations', 'Warm execution median, ms': 'median_ms'}
COUNT_COLUMNS = ['legacy_generic', 'old_hybrid', 'native_records', 'scalar_replaced']


def parse_compare(text):
    counts = {}
    for line in text.splitlines():
        for label, key in COUNT_ROWS.items():
            if line.startswith(label):
                values = line[len(label):].split()
                counts[key] = dict(zip(COUNT_COLUMNS, (None if v == 'n/a' else float(v) for v in values)))
    return counts


def cmd_ts(args, engines):
    directory = Path(args.out) / 'ts'
    directory.mkdir(parents=True, exist_ok=True)
    engines.prime_runtime()
    env = engines.env()
    result = {'versions': versions(args), 'cases': {}}
    for file, function, driver, calls, count_argument in TS_CASES:
        fixture = ROOT / 'bench/native-typescript' / file
        key = f'{file}:{function}'
        work = directory / f'{Path(file).stem}-{function}'
        shutil.rmtree(work, ignore_errors=True)
        entry = result['cases'][key] = {'calls': calls, 'driver': driver}
        emit = subprocess.run([engines.offscript, 'compare', fixture, work / 'emit'],
                              env=env, capture_output=True, text=True, timeout=3600)
        if (work / 'emit/baseline.js').exists():
            entry['emitted_by'] = 'tsrs (offscript compare)'
        else:
            # `compare`'s legacy pipeline rejects some native programs (navier-stokes.ts: its bounds
            # proofs); erase the types instead (the example uses only erasable syntax).
            entry['emitted_by'] = 'node:module stripTypeScriptTypes (compare: ' + emit.stderr.strip().splitlines()[-1] + ')'
            (work / 'emit').mkdir(parents=True, exist_ok=True)
            stripped = subprocess.run([NODE, '-e', 'process.stdout.write(require("node:module").stripTypeScriptTypes('
                                       'require("fs").readFileSync(process.argv[1], "utf8")))', fixture],
                                      capture_output=True, text=True, check=True)
            (work / 'emit/baseline.js').write_text(stripped.stdout)
        if count_argument:
            # executed allocation instructions per call (fuel-bounded, so a small argument)
            counted = subprocess.run([engines.offscript, 'compare', fixture, work / 'counts', '--bench',
                                      function, str(count_argument), '--warmup', '2', '--samples', '3', '--batch', '5'],
                                     env=env, capture_output=True, text=True, timeout=3600)
            report = work / 'counts/benchmark.txt'
            entry['counts_argument'] = count_argument
            entry['counts'] = parse_compare(report.read_text()) if report.exists() else {'error': counted.stderr[-2000:]}
        sources = {'ts': fixture.read_text(), 'js': (work / 'emit/baseline.js').read_text()}
        # (engine, source kind, flags, N): native code and V8's JIT get 20x the calls for a stable delta
        variants = {'native': ('offscript', 'ts', [], calls * 20), 'mode-js': ('offscript', 'ts', ['--mode', 'js'], calls),
                    'emitted-js': ('offscript', 'js', [], calls), 'qjs': ('qjs', 'js', [], calls),
                    'node-jitless': ('node-jitless', 'js', [], calls), 'node': ('node', 'js', [], calls * 20)}
        paths = {}
        for kind, text in sources.items():
            for count in {0, calls, calls * 20}:
                path = work / f'{function}.k{count}.{kind}'
                path.write_text(text + '\n' + driver.replace('K', str(count)) + 'console.log("acc: " + acc / ' + str(max(count, 1)) + ');\n')
                paths[kind, count] = path
        runs = {}
        for name, (engine, kind, extra, n) in variants.items():
            for count in (0, n):  # fill the caches
                engines.run(engine, paths[kind, count], extra=extra, perf=False, timeout=1800)
        for repetition in range(args.reps):
            for name in rotate(list(variants), repetition):
                engine, kind, extra, n = variants[name]
                for count in (0, n):
                    run = engines.run(engine, paths[kind, count], extra=extra, timeout=1800)
                    runs.setdefault((name, count), []).append(
                        {**sample(run), 'stdout': run.stdout.strip()[-200:], 'error': None if run.ok else bench.failure_text(run)})
        entry['engines'] = {}
        for name, (_, _, _, calls) in variants.items():
            full, zero = runs[name, calls], runs[name, 0]
            ok = all(r['ok'] for r in full + zero)
            entry['engines'][name] = {
                'ok': ok, 'error': next((r['error'] for r in full + zero if r['error']), None),
                'output': sorted({r['stdout'] for r in full}),
                'ms_per_call': ok and (median(r['wall_s'] for r in full) - median(r['wall_s'] for r in zero)) * 1000 / calls,
                'instr_per_call': ok and (median(r['instructions'] for r in full) - median(r['instructions'] for r in zero)) / calls,
                'rss_mib': median(r['rss_mib'] for r in full), 'wall_zero_s': median(r['wall_s'] for r in zero),
                'calls': calls,
            }
        outputs = {o for e in entry['engines'].values() for o in e['output']}
        entry['outputs_agree'] = len(outputs) == 1
        print(f'{key}: outputs {"agree" if len(outputs) == 1 else "DIFFER " + str(outputs)}; ' + ', '.join(
            f'{n} {e["ms_per_call"]}' for n, e in entry['engines'].items()), file=sys.stderr, flush=True)
    result['versions']['host']['loadavg_end'] = os.getloadavg()
    save(Path(args.out) / 'ts.json', result)


# --------------------------------------------------------------------------- report

def fmt(value, digits=1):
    if value is None:
        return 'n/a'
    if abs(value) >= 1000:
        return f'{value:,.0f}'
    return f'{value:.{digits}f}'


def cmd_report(args, _engines):
    for path in args.files:
        document = json.loads(Path(path).read_text())
        print(f'\n## {path}\n\n```\n{json.dumps(document["versions"], indent=1)}\n```')
        if 'benchmarks' in document:
            names = list(document['benchmarks'])
            engines = ENGINES
            print('\n| benchmark | ' + ' | '.join(LABELS[e] for e in engines) + ' |')
            print('|---|' + '---:|' * len(engines))
            for name in names:
                entry = document['benchmarks'][name]
                print(f'| {name} | ' + ' | '.join(fmt(entry['engines'].get(e, {}).get('score'), 0) for e in engines) + ' |')
            common = [n for n in names if all(document['benchmarks'][n]['engines'].get(e, {}).get('score')
                                               for e in engines)]
            print(f'| geomean (all) | ' + ' | '.join(fmt(geomean(document['benchmarks'][n]['engines'].get(e, {}).get('score')
                                                                 for n in names), 0) for e in engines) + ' |')
            print(f'| geomean ({len(common)} common) | ' + ' | '.join(
                fmt(geomean(document['benchmarks'][n]['engines'][e]['score'] for n in common), 0) for e in engines) + ' |')
            print('\npeak RSS MiB / Offscript cold first-run wall s')
            for name in names:
                entry = document['benchmarks'][name]
                print(f'| {name} | ' + ' | '.join(fmt(entry['engines'].get(e, {}).get('rss_mib')) for e in engines)
                      + f' | cold {fmt(entry["offscript_cold"]["wall_s"], 2)} s {fmt(entry["offscript_cold"]["rss_mib"])} MiB |')
        if 'workloads' in document:
            engines = ENGINES
            for title, key, digits in (('ms per iteration', 'ms_per_iter', 2), ('M instructions per iteration', 'instr_per_iter', 1),
                                       ('peak RSS MiB', 'rss_mib', 1)):
                print(f'\n{title}\n\n| workload | ' + ' | '.join(LABELS[e] for e in engines) + ' | digests |')
                print('|---|' + '---:|' * len(engines) + '---|')
                for name, entry in document['workloads'].items():
                    def cell(e):
                        record = entry['engines'].get(e, {})
                        if 'unsupported' in record:
                            return 'unsupported'
                        value = record.get(key)
                        return fmt(value / 1e6 if key == 'instr_per_iter' and value else value, digits)
                    print(f'| {name} | ' + ' | '.join(cell(e) for e in engines)
                          + f' | {"agree" if entry["digests_agree"] else "DIFFER"} |')
        if 'cases' in document:
            for key, entry in document['cases'].items():
                print(f'\n### {key} x{entry["calls"]} (outputs {"agree" if entry["outputs_agree"] else "DIFFER"})')
                print(f'counts at {entry.get("counts_argument")}: {entry.get("counts")}')
                for name, record in entry['engines'].items():
                    print(f'- {name}: {fmt(record["ms_per_call"], 4)} ms/call, '
                          f'{fmt((record["instr_per_call"] or 0) / 1e6, 3)} M instr/call, '
                          f'rss {fmt(record["rss_mib"])} MiB {record["error"] or ""}')
        if 'engines' in document and 'cases' not in document:
            for engine, record in document['engines'].items():
                print(f'- {engine}: wall {fmt(record["wall_s"] * 1000, 1)} ms (min {fmt(record["wall_min_s"] * 1000, 1)}), '
                      f'cpu {fmt(record["cpu_s"] * 1000, 1)} ms, rss {fmt(record["rss_mib"])} MiB, '
                      f'instructions {fmt((record["instructions"] or 0) / 1e6)} M')


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--offscript', type=Path, default=ROOT / 'target/test262/offscript')
    parser.add_argument('--out', type=Path, default=OUT)
    parser.add_argument('--cpu', default='2', help='taskset CPU list for measured runs (default 2)')
    parser.add_argument('--reps', type=int, default=5)
    parser.add_argument('--engines', default=','.join(ENGINES))
    parser.add_argument('--iterations', type=int, help='override workload iterations')
    parser.add_argument('command', choices=['zoo', 'workloads', 'startup', 'ts', 'report'])
    parser.add_argument('names', nargs='*', help='benchmarks / workloads, or result files for report')
    args = parser.parse_args()
    args.engines = args.engines.split(',')
    args.out = args.out.resolve()  # OFFSCRIPT_CACHE_DIR must be absolute: a relative one disables the cache
    if args.command == 'report':
        args.files = args.names
        return cmd_report(args, None)
    engines = Engines(args)
    {'zoo': cmd_zoo, 'workloads': cmd_workloads, 'startup': cmd_startup, 'ts': cmd_ts}[args.command](args, engines)


if __name__ == '__main__':
    main()
