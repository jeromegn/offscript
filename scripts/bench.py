#!/usr/bin/env python3
"""Benchmark scoreboard: Ferroscript against QuickJS-NG (built like Bowser's) and V8.

For every workload under bench/workloads/ it measures, per engine:

  * compile cost (Ferroscript only): the compiler's CPU time, wall time and
    peak memory, then Wasmtime's compile time and peak memory for the unit,
    from FERROSCRIPT_TIMINGS=1;
  * start-up: the cost of running the same script with zero iterations,
    which is the script's top-level code plus the workload's setup, and for
    Ferroscript the runtime load and instantiation with a warm runtime cache;
  * steady state: a fixed number of iterations. User-space instructions come
    from `perf stat -e instructions:u` as the count of the N-iteration run
    minus the 0-iteration run of the same script; wall time is measured inside
    the script around each iteration;
  * peak resident memory (wait4 maxrss of the whole process, and for
    Ferroscript the run phase's peak from FERROSCRIPT_TIMINGS).

  scripts/bench.py tools                       build QuickJS-NG, fetch Deno (V8)
  scripts/bench.py list
  scripts/bench.py fetch [WORKLOAD ...]        download and verify sources
  scripts/bench.py try WORKLOAD [--engines ...]   one quick run, for authoring a workload
  scripts/bench.py run [--engines ferro,qjs,v8] [WORKLOAD ...] [--output FILE]
  scripts/bench.py report FILE [FILE ...]      markdown tables
  scripts/bench.py compare OLD NEW             changes in a Ferroscript scoreboard
  scripts/bench.py profile WORKLOAD            perf record of a Ferroscript run

See bench/README.md for the workload format and the measurement method.
"""
import argparse
import hashlib
import json
import os
import queue
import re
import shutil
import signal
import statistics
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request
import zipfile
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BENCH = ROOT / 'bench'
WORK = Path(os.environ.get('BENCH_WORK') or ROOT / 'target/bench')
TOOLS = ROOT / 'target/tools'
DENO_VERSION = '2.9.8'
DENO_URL = f'https://github.com/denoland/deno/releases/download/v{DENO_VERSION}/deno-x86_64-unknown-linux-gnu.zip'
DENO_SHA256 = 'e890975bc2549807bbcc0b584ffafda72cc7c93349dd99c80483dd784f6c4609'
DEFAULT_FERRO = ROOT / 'target/test262/ferroscript'
# CPUs reserved for the merge gate (2, 3) and their SMT siblings.
RESERVED_CPUS = {2, 3, 18, 19}
ENGINES = ('ferro', 'qjs', 'qjs-wasm', 'v8')
BENCH_PREFIX = 'BENCH '


# --------------------------------------------------------------------------- workloads

class Workload:
    def __init__(self, directory):
        self.dir = directory
        self.spec = json.loads((directory / 'workload.json').read_text())
        self.id = directory.name
        self.group = self.spec.get('group', 'misc')
        self.iterations = self.spec['iterations']
        self.is_async = bool(self.spec.get('async', False))
        self.run_once = bool(self.spec.get('run_once', False))
        self.timeout = self.spec.get('timeout', 300)

    def fetch_items(self):
        return self.spec.get('fetch', [])

    def external_files(self):
        """Names of inputs that live outside the repository (`external` entries)."""
        return self.spec.get('external', [])


def load_workloads(names=None):
    found = {}
    for path in sorted((BENCH / 'workloads').glob('*/workload.json')):
        workload = Workload(path.parent)
        found[workload.id] = workload
    if names:
        missing = [n for n in names if n not in found]
        if missing:
            sys.exit(f'bench: unknown workload(s): {", ".join(missing)} (see `bench.py list`)')
        return [found[n] for n in names]
    return list(found.values())


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, 'rb') as handle:
        for block in iter(lambda: handle.read(1 << 20), b''):
            digest.update(block)
    return digest.hexdigest()


def download(url, sha256, destination):
    """Fetch url to destination (a cache file named by the hash), verifying it."""
    if destination.exists() and sha256_file(destination) == sha256:
        return destination
    destination.parent.mkdir(parents=True, exist_ok=True)
    request = urllib.request.Request(url, headers={'User-Agent': 'ferroscript-bench'})
    temporary = destination.with_suffix('.partial')
    with urllib.request.urlopen(request, timeout=120) as response, open(temporary, 'wb') as out:
        shutil.copyfileobj(response, out)
    actual = sha256_file(temporary)
    if actual != sha256:
        temporary.unlink()
        sys.exit(f'bench: {url}\n  sha256 {actual}\n  expected {sha256}')
    temporary.rename(destination)
    return destination


def fetch_workload(workload):
    """Download a workload's sources into WORK/src/<id>/ and return that directory."""
    out = WORK / 'src' / workload.id
    out.mkdir(parents=True, exist_ok=True)
    for item in workload.fetch_items():
        target = out / item['name']
        if target.exists() and item.get('sha256_of_member') and sha256_file(target) == item['sha256_of_member']:
            continue
        archive = download(item['url'], item['sha256'], WORK / 'cache' / item['sha256'])
        member = item.get('extract')
        if member:
            data = extract_member(archive, item['url'], member)
            target.write_bytes(data)
        else:
            shutil.copyfile(archive, target)
    return out


def extract_member(archive, url, member):
    """One file from a .tgz or .zip, by its path in the archive."""
    if url.endswith(('.tgz', '.tar.gz')):
        with tarfile.open(archive) as tar:
            handle = tar.extractfile(member)
            if handle is None:
                sys.exit(f'bench: {member} is not a file in {url}')
            return handle.read()
    if url.endswith('.zip'):
        with zipfile.ZipFile(archive) as zf:
            return zf.read(member)
    sys.exit(f'bench: cannot extract from {url}')


def resolve_part_path(workload, name, sources):
    if name.startswith('@lib/'):
        return BENCH / 'lib' / name[5:]
    if name.startswith('@root/'):
        return ROOT / name[6:]
    if name.startswith('@external/'):
        key = name[10:]
        base = os.environ.get('BENCH_EXTERNAL_' + re.sub(r'\W', '_', workload.id).upper())
        base = Path(base or workload.spec['external_dir'])
        path = base / key
        expected = workload.spec.get('external_sha256', {}).get(key)
        if expected and path.exists() and sha256_file(path) != expected:
            sys.exit(f'bench: {path} differs from the recorded SHA-256 {expected}')
        return path
    for base in (workload.dir, sources):
        if (base / name).exists():
            return base / name
    sys.exit(f'bench: {workload.id}: no file {name} (run `bench.py fetch {workload.id}`)')


def assemble(workload, iterations, sources=None):
    """The classic script every engine runs: prelude, parts, then the driver."""
    sources = sources if sources is not None else WORK / 'src' / workload.id
    pieces = [(BENCH / 'lib/prelude.js').read_text(), 'var __bench_t0 = __bench_now();\n']
    for index, part in enumerate(workload.spec['parts']):
        if isinstance(part, str):
            part = {'file': part}
        text = resolve_part_path(workload, part['file'], sources).read_text(encoding='utf-8', errors='surrogateescape')
        cut = part.get('cut')
        if cut:
            position = text.rindex(cut)
            text = text[:position]
        for old, new in part.get('replace', []):
            if old not in text:
                sys.exit(f'bench: {workload.id}: replacement text not found in {part["file"]}: {old[:60]!r}')
            text = text.replace(old, new)
        if part.get('wrap') == 'cjs':
            text = (f'var {part["as"]} = (function () {{ var module = {{ exports: {{}} }}, exports = module.exports;\n'
                    f'{text}\n;return module.exports; }}).call(this);\n')
        elif part.get('wrap') == 'iife':
            text = f'(function () {{\n{text}\n}}).call(this);\n'
        pieces.append(text if text.endswith('\n') else text + '\n')
    pieces.append(DRIVER_ASYNC if workload.is_async else DRIVER_SYNC)
    return ''.join(pieces).replace('__BENCH_ITERATIONS__', str(iterations))


DRIVER_SYNC = '''
var __bench_t1 = __bench_now();
(function () {
  var B = __bench, N = __BENCH_ITERATIONS__;
  if (typeof B.setup === 'function') B.setup();
  var t2 = __bench_now(), times = [], last;
  for (var i = 0; i < N; i++) { var s = __bench_now(); last = B.run(); times.push(__bench_now() - s); }
  var digest = N > 0 && typeof B.check === 'function' ? B.check(last) : (N > 0 ? String(last) : '');
  print('BENCH ' + JSON.stringify({ init: __bench_t1 - __bench_t0, setup: t2 - __bench_t1, iters: times, digest: String(digest) }));
})();
'''

DRIVER_ASYNC = '''
var __bench_t1 = __bench_now();
(async function () {
  var B = __bench, N = __BENCH_ITERATIONS__;
  if (typeof B.setup === 'function') await B.setup();
  var t2 = __bench_now(), times = [], last;
  for (var i = 0; i < N; i++) { var s = __bench_now(); last = await B.run(); times.push(__bench_now() - s); }
  var digest = N > 0 && typeof B.check === 'function' ? await B.check(last) : (N > 0 ? String(last) : '');
  print('BENCH ' + JSON.stringify({ init: __bench_t1 - __bench_t0, setup: t2 - __bench_t1, iters: times, digest: String(digest) }));
})().then(null, function (e) { print('BENCH_ERROR ' + (e && e.stack || e)); });
'''


# --------------------------------------------------------------------------- processes

def parse_instructions(text):
    for line in text.splitlines():
        fields = line.split(',')
        if len(fields) > 2 and fields[2].startswith('instructions'):
            return int(fields[0]) if fields[0].isdigit() else None
    return None


class Run:
    """One process: exit status, wall time, CPU time, peak RSS, instructions, output."""

    def __init__(self):
        self.rc = None
        self.wall = 0.0
        self.cpu = 0.0
        self.rss_mib = 0.0
        self.instructions = None
        self.stdout = ''
        self.stderr = ''
        self.timed_out = False

    @property
    def ok(self):
        return self.rc == 0 and not self.timed_out


def run_process(command, env, cpu=None, timeout=300, count_instructions=True, cwd=None):
    """Run command pinned to cpu (a taskset list), under `perf stat`, and measure it.

    The peak RSS is wait4's ru_maxrss, the largest of the process tree."""
    command = [str(c) for c in command]
    with tempfile.TemporaryDirectory(prefix='bench-run-') as scratch:
        scratch = Path(scratch)
        stat = scratch / 'stat.csv'
        wrapped = []
        if cpu is not None:
            wrapped += ['taskset', '-c', str(cpu)]
        if count_instructions:
            wrapped += ['perf', 'stat', '-x,', '-e', 'instructions:u', '-o', str(stat), '--']
        wrapped += command
        out = open(scratch / 'out', 'wb')
        err = open(scratch / 'err', 'wb')
        run = Run()
        start = time.perf_counter()
        process = subprocess.Popen(wrapped, stdout=out, stderr=err, env=env, cwd=cwd, start_new_session=True)
        status = rusage = None
        while True:
            pid, status, rusage = os.wait4(process.pid, os.WNOHANG)
            if pid:
                break
            if time.perf_counter() - start > timeout:
                run.timed_out = True
                os.killpg(process.pid, signal.SIGKILL)
                pid, status, rusage = os.wait4(process.pid, 0)
                break
            time.sleep(0.005)
        run.wall = time.perf_counter() - start
        process.returncode = 0  # reaped by wait4; keep Popen from waiting again
        out.close()
        err.close()
        run.rc = os.waitstatus_to_exitcode(status)
        run.cpu = rusage.ru_utime + rusage.ru_stime
        run.rss_mib = rusage.ru_maxrss / 1024
        run.stdout = (scratch / 'out').read_text(errors='replace')
        run.stderr = (scratch / 'err').read_text(errors='replace')
        if count_instructions and stat.exists():
            run.instructions = parse_instructions(stat.read_text())
        return run


def pick_cpus(count):
    """The `count` least busy cores (one CPU each), never the gate's CPUs or their siblings.

    A core counts as idle only if both of its SMT threads are."""
    def sample():
        rows = {}
        for line in Path('/proc/stat').read_text().splitlines():
            if re.match(r'cpu\d+ ', line):
                fields = line.split()
                values = list(map(int, fields[1:]))
                rows[int(fields[0][3:])] = (values[3] + values[4], sum(values))
        return rows
    first = sample()
    time.sleep(1.0)
    second = sample()
    idle = {}
    for cpu, (i2, t2) in second.items():
        i1, t1 = first[cpu]
        idle[cpu] = (i2 - i1) / max(1, t2 - t1)
    scores = []
    for cpu in sorted(idle):
        if cpu in RESERVED_CPUS:
            continue
        try:
            siblings = [int(x) for x in Path(f'/sys/devices/system/cpu/cpu{cpu}/topology/thread_siblings_list').read_text().strip().split(',')]
        except OSError:
            siblings = [cpu]
        if cpu != min(siblings):
            continue
        scores.append((min(idle.get(s, 0) for s in siblings), cpu))
    scores.sort(reverse=True)
    return [cpu for _, cpu in scores[:count]]


def load_average():
    return Path('/proc/loadavg').read_text().split()[:3]


# --------------------------------------------------------------------------- engines

def tool_paths():
    return {
        'qjs': Path(os.environ.get('BENCH_QJS') or TOOLS / 'quickjs-ng-bowser/qjs'),
        'deno': Path(os.environ.get('BENCH_DENO') or TOOLS / f'deno-{DENO_VERSION}/deno'),
    }


def base_env():
    env = {k: v for k, v in os.environ.items()
           if k not in {'LD_PRELOAD', 'MALLOC_CONF', '_RJEM_MALLOC_CONF', 'FERROSCRIPT_TIMINGS'}}
    env.setdefault('HOME', str(Path.home()))
    return env


def ferro_env(timings=True):
    env = base_env()
    cache = WORK / 'ferro-cache'
    cache.mkdir(parents=True, exist_ok=True)
    cache.chmod(0o700)
    env['FERROSCRIPT_CACHE_DIR'] = str(cache)
    env['FERROSCRIPT_TIMINGS'] = '1' if timings else '0'
    return env


def deno_env():
    env = base_env()
    env['DENO_DIR'] = str(WORK / 'deno-dir')
    env['DENO_NO_UPDATE_CHECK'] = '1'
    env['NO_COLOR'] = '1'
    return env


TIMING_LINE = re.compile(r'^\[timings\] ( *)(.+?)\s+([\d.]+) ms\s+rss\s+(\d+) MiB\s+peak\s+(\d+) MiB\s*$')
SIZE_LINE = re.compile(r'^\[timings\] size ([^:]+): (\d+) bytes')


def parse_timings(stderr):
    """Top-level phases of a FERROSCRIPT_TIMINGS report with their children.

    Phases print when they end, so a phase's children are the preceding, more
    deeply indented lines. Returns {'phases': {name: {ms, peak_mib, rss_mib,
    children: {name: ms}}}, 'sizes': {name: bytes}}."""
    stack = []
    sizes = {}
    for line in stderr.splitlines():
        match = SIZE_LINE.match(line)
        if match:
            sizes[match.group(1)] = int(match.group(2))
            continue
        match = TIMING_LINE.match(line)
        if not match:
            continue
        depth = len(match.group(1))
        node = {'name': match.group(2), 'ms': float(match.group(3)), 'rss_mib': int(match.group(4)),
                'peak_mib': int(match.group(5)), 'depth': depth, 'children': []}
        while stack and stack[-1]['depth'] > depth:
            node['children'].append(stack.pop())
        stack.append(node)
    phases = {}
    for node in stack:
        phases[node['name']] = {'ms': node['ms'], 'rss_mib': node['rss_mib'], 'peak_mib': node['peak_mib'],
                                'children': {c['name']: c['ms'] for c in reversed(node['children'])},
                                'nodes': node['children']}
    return {'phases': phases, 'sizes': sizes}


def flatten_unit_phases(timings):
    """Per-pass milliseconds of the unit compile (a `compile unit` phase, nested in `compile`)."""
    compile_phase = timings['phases'].get('compile')
    if not compile_phase:
        return {}
    for child in compile_phase['nodes']:
        if child['name'] == 'compile unit':
            return {c['name']: c['ms'] for c in reversed(child['children'])}
    return {}


def parse_bench(stdout):
    """The workload's BENCH line, or (None, error text)."""
    for line in stdout.splitlines():
        if line.startswith(BENCH_PREFIX):
            try:
                return json.loads(line[len(BENCH_PREFIX):]), None
            except ValueError as error:
                return None, f'unparsable BENCH line: {error}'
        if line.startswith('BENCH_ERROR'):
            return None, line
    return None, 'no BENCH line in the output'


class Engine:
    name = ''
    label = ''

    def prepare(self, script, directory, cpu, timeout):
        """Make `script` runnable; returns (artifact, compile record or None)."""
        return script, None

    def command(self, artifact):
        raise NotImplementedError

    def env(self):
        return base_env()

    def available(self):
        return True


class Ferro(Engine):
    name = 'ferro'
    label = 'Ferroscript'

    def __init__(self, executable):
        self.executable = Path(executable).resolve()

    def available(self):
        return self.executable.exists()

    def env(self):
        return ferro_env(True)

    def warm(self, cpu):
        """Build the runtime cache once, so measured runs find it."""
        with tempfile.TemporaryDirectory(prefix='bench-warm-') as directory:
            script = Path(directory) / 'warm.js'
            script.write_text('print(1);\n')
            run_process([self.executable, 'run', script], self.env(), cpu, 600, False)

    def compile(self, script, output, cpu, timeout):
        """One `compile --link runtime`: a Run, with its parsed timings."""
        run = run_process([self.executable, 'compile', script, '--link', 'runtime', '-o', output],
                          self.env(), cpu, timeout)
        return run, parse_timings(run.stderr)

    def prepare(self, script, directory, cpu, timeout):
        output = directory / (script.stem + '.unit.wasm')
        run, timings = self.compile(script, output, cpu, timeout)
        if not run.ok:
            return None, {'error': failure_text(run), 'timed_out': run.timed_out}
        compile_phase = timings['phases'].get('compile', {})
        record = {
            'cpu_s': run.cpu, 'wall_s': run.wall, 'instructions': run.instructions,
            'process_peak_mib': run.rss_mib, 'phase_peak_mib': compile_phase.get('peak_mib'),
            'compile_ms': compile_phase.get('ms'),
            'unit_ms': next((c['ms'] for c in compile_phase.get('nodes', []) if c['name'] == 'compile unit'), None),
            'runtime_load_ms': next((c['ms'] for c in compile_phase.get('nodes', []) if c['name'] == 'runtime'), None),
            'passes_ms': flatten_unit_phases(timings),
            'wasm_bytes': timings['sizes'].get('unit Wasm'),
            'wat_bytes': timings['sizes'].get('unit WAT'),
        }
        return output, record

    def command(self, artifact):
        return [self.executable, 'run', artifact]


class Qjs(Engine):
    name = 'qjs'
    label = 'QuickJS-NG'

    def available(self):
        return tool_paths()['qjs'].exists()

    def command(self, artifact):
        return [tool_paths()['qjs'], '-C', artifact]


class QjsWasm(Engine):
    """QuickJS-NG compiled to Wasm (bench/qjs-wasm/build.sh) in Wasmtime, as Bowser runs it."""
    name = 'qjs-wasm'
    label = 'QuickJS-NG (Wasm)'

    def paths(self):
        return (Path(os.environ.get('BENCH_QJS_WASM_HOST') or ROOT / 'target/test262/qjs-wasm-host'),
                Path(os.environ.get('BENCH_QJS_WASM') or TOOLS / 'quickjs-wasm/quickjs.wasm'))

    def available(self):
        return all(p.exists() for p in self.paths())

    def env(self):
        env = ferro_env(True)
        env.pop('FERROSCRIPT_CACHE_DIR', None)
        return env

    def command(self, artifact):
        host, module = self.paths()
        return [host, module, artifact]


class V8(Engine):
    name = 'v8'
    label = 'V8 (Deno)'

    def available(self):
        return tool_paths()['deno'].exists()

    def env(self):
        return deno_env()

    def command(self, artifact):
        return [tool_paths()['deno'], 'run', '--quiet', '--no-check', '--no-prompt', '--no-config', '--no-lock',
                f'--allow-read={artifact}', BENCH / 'lib/deno-launch.js', artifact]


def make_engines(names, ferro_path):
    table = {'ferro': Ferro(ferro_path), 'qjs': Qjs(), 'qjs-wasm': QjsWasm(), 'v8': V8()}
    engines = []
    for name in names:
        engine = table[name]
        if not engine.available():
            print(f'bench: engine {name} is not available (see bench/README.md); skipping', file=sys.stderr)
            continue
        engines.append(engine)
    return engines


def failure_text(run):
    if run.timed_out:
        return 'timeout'
    text = (run.stderr or run.stdout).strip()
    lines = [line for line in text.splitlines() if not line.startswith('[timings]')]
    text = '\n'.join(lines[-6:]) if lines else f'exit {run.rc}'
    return f'exit {run.rc}: {text[:600]}'


# --------------------------------------------------------------------------- measurement

def median(values):
    return statistics.median(values) if values else None


def spread(values):
    """(max - min) / median, the relative range of repeated measurements."""
    if len(values) < 2:
        return 0.0
    m = statistics.median(values)
    return (max(values) - min(values)) / m if m else 0.0


def measure_run(engine, artifact, cpu, timeout, workload, perf=True):
    """One run of the artifact: a dict of what the process and the script reported.

    Without `perf` the process runs directly under taskset, so its wall time does
    not include `perf stat`'s own start-up."""
    run = run_process(engine.command(artifact), engine.env(), cpu, timeout, count_instructions=perf)
    record = {'ok': run.ok, 'wall_s': run.wall, 'cpu_s': run.cpu, 'rss_mib': run.rss_mib,
              'instructions': run.instructions}
    if not run.ok:
        record['error'] = failure_text(run)
        return record
    bench, error = parse_bench(run.stdout)
    if bench is None:
        record['ok'] = False
        record['error'] = error + ': ' + (run.stdout + run.stderr).strip()[-300:]
        return record
    record['bench'] = bench
    if isinstance(engine, (Ferro, QjsWasm)):
        timings = parse_timings(run.stderr)
        phases = timings['phases']
        record['ferro'] = {
            'wasmtime_ms': phases.get('Wasmtime compile', {}).get('ms'),
            'wasmtime_peak_mib': phases.get('Wasmtime compile', {}).get('peak_mib'),
            'load_ms': phases.get('load runtime and instantiate', {}).get('ms'),
            'load_peak_mib': phases.get('load runtime and instantiate', {}).get('peak_mib'),
            'run_ms': phases.get('run', {}).get('ms'),
            'run_peak_mib': phases.get('run', {}).get('peak_mib'),
            'native_bytes': timings['sizes'].get('native code (serialized)'),
        }
    return record


def measure_workload(workload, engine, cpu, options, directory):
    """Everything for one (workload, engine). Returns a JSON-able dict."""
    result = {'engine': engine.name}
    sources = fetch_workload(workload) if workload.fetch_items() else WORK / 'src' / workload.id
    iterations = options.iterations if options.iterations is not None else (
        workload.spec.get('iterations_quick', workload.iterations) if options.quick else workload.iterations)
    result['iterations'] = iterations
    full = directory / f'{workload.id}.n.js'
    base = directory / f'{workload.id}.0.js'
    full.write_text(assemble(workload, iterations, sources))
    base.write_text(assemble(workload, 0, sources))
    result['script_bytes'] = full.stat().st_size
    result['run_once'] = workload.run_once
    timeout = workload.timeout * options.timeout_scale

    full_artifact, compile_record = engine.prepare(full, directory, cpu, timeout)
    heavy = False
    if compile_record is not None:
        result['compile'] = compile_record
        if full_artifact is None:
            result['status'] = 'compile-error'
            result['error'] = compile_record['error']
            return result
        # A slow compile (tens of CPU seconds) is measured once, and later runs, which each
        # pay Wasmtime's compile of the unit again, are repeated less.
        heavy = (compile_record.get('cpu_s') or 0) > options.heavy_seconds
        samples = {k: [compile_record[k]] for k in ('cpu_s', 'wall_s', 'instructions', 'process_peak_mib',
                                                    'compile_ms', 'unit_ms') if compile_record.get(k) is not None}
        for _ in range(0 if heavy else options.compile_reps - 1):
            again, record = engine.prepare(full, directory, cpu, timeout)
            if again is None:
                break
            for key in samples:
                if record.get(key) is not None:
                    samples[key].append(record[key])
        for key, values in samples.items():
            compile_record[key] = median(values)
        compile_record['samples'] = len(samples['cpu_s'])
        compile_record['cpu_s_min'] = min(samples['cpu_s'])
        compile_record['cpu_s_spread'] = spread(samples['cpu_s'])
        base_artifact, base_compile = engine.prepare(base, directory, cpu, timeout)
        if base_artifact is None:
            result['status'] = 'compile-error'
            result['error'] = base_compile['error']
            return result
    else:
        base_artifact = base
        full_artifact = full

    # Start-up: zero iterations.
    startups = [measure_run(engine, base_artifact, cpu, timeout, workload, perf=False)
                for _ in range(1 if heavy else options.base_reps)]
    startups += [measure_run(engine, base_artifact, cpu, timeout, workload, perf=True)
                 for _ in range(1 if heavy else options.base_perf_reps)]
    good = [s for s in startups if s['ok']]
    if not good:
        result['status'] = 'run-error'
        result['error'] = startups[-1].get('error')
        return result
    result['startup'] = summarize_startup(good, engine)

    # Steady state: the fixed number of iterations.
    reps = 2 if heavy else options.reps
    if isinstance(engine, Ferro):
        # Every run of a Ferroscript unit pays Wasmtime's compile again (the CLI has no
        # native-code cache for units); slow ones are not repeated as often.
        wasmtime_s = (result['startup'].get('wasmtime_ms') or 0) / 1000
        if wasmtime_s > 20:
            reps = min(reps, 2)
        elif wasmtime_s > 8:
            reps = min(reps, 3)
    # Wall time and memory come from runs without `perf stat` (its own process has a
    # resident set of about 30 MiB, which would hide small programs); instruction
    # counts from separate runs under it.
    runs = []
    for _ in range(reps):
        record = measure_run(engine, full_artifact, cpu, timeout, workload, perf=False)
        runs.append(record)
        if not record['ok']:
            break
    good = [r for r in runs if r['ok']]
    if not good:
        result['status'] = 'run-error'
        result['error'] = runs[-1].get('error')
        return result
    counted = []
    for _ in range(1 if heavy else options.perf_reps):
        record = measure_run(engine, full_artifact, cpu, timeout, workload, perf=True)
        if record['ok']:
            counted.append(record)
    result['exec'] = summarize_exec(good, counted, result['startup'], engine)
    result['digest'] = good[0]['bench']['digest']
    result['digests'] = sorted({r['bench']['digest'] for r in good + counted})
    result['status'] = 'ok'
    if len(result['digests']) > 1:
        result['status'] = 'nondeterministic'
    return result


def summarize_startup(runs, engine):
    plain = [r for r in runs if r['instructions'] is None]
    counted = [r for r in runs if r['instructions'] is not None]
    summary = {
        'wall_ms': median([r['wall_s'] * 1000 for r in plain]) if plain else None,
        'wall_ms_min': min(r['wall_s'] * 1000 for r in plain) if plain else None,
        'cpu_ms': median([r['cpu_s'] * 1000 for r in plain]) if plain else None,
        'instructions': median([r['instructions'] for r in counted]),
        'rss_mib': median([r['rss_mib'] for r in (plain or runs)]),
        'init_ms': median([r['bench']['init'] for r in runs]),
        'setup_ms': median([r['bench']['setup'] for r in runs]),
        'runs': len(runs),
    }
    if isinstance(engine, (Ferro, QjsWasm)):
        for key in ('wasmtime_ms', 'wasmtime_peak_mib', 'load_ms', 'run_ms', 'run_peak_mib', 'native_bytes'):
            summary[key] = median([r['ferro'][key] for r in plain if r['ferro'].get(key) is not None])
        # What a warm-cache start costs without the unit's own Wasmtime compile.
        if summary.get('load_ms') is not None and summary.get('run_ms') is not None:
            summary['cached_start_ms'] = summary['load_ms'] + summary['run_ms']
    return summary


def summarize_exec(runs, counted, startup, engine):
    times = [sum(r['bench']['iters']) for r in runs]
    iters = [r['bench']['iters'] for r in runs]
    count = len(iters[0])
    first = [i[0] for i in iters if i]
    later = [t for i in iters for t in i[1:]]
    instr = [r['instructions'] for r in counted if r['instructions']]
    summary = {
        'runs': len(runs),
        'iterations': count,
        'total_ms': median(times),
        'total_ms_min': min(times),
        'total_ms_spread': spread(times),
        'first_iter_ms': median(first),
        'later_iter_ms': median(later) if later else None,
        'per_iter_ms': median(times) / count if count else None,
        'per_iter_ms_spread': spread(times),
        'per_iter_ms_min': min(times) / count if count else None,
        'instructions_total': median(instr),
        'rss_mib': median([r['rss_mib'] for r in runs]),
        'rss_mib_max': max(r['rss_mib'] for r in runs),
        'wall_s': median([r['wall_s'] for r in runs]),
        'init_ms': median([r['bench']['init'] for r in runs]),
    }
    if summary['instructions_total'] and startup.get('instructions'):
        delta = summary['instructions_total'] - startup['instructions']
        summary['instructions'] = max(delta, 0)
        summary['instructions_per_iter'] = max(delta, 0) / count if count else None
    if isinstance(engine, Ferro):
        for key in ('run_peak_mib', 'wasmtime_ms'):
            summary[key] = median([r['ferro'][key] for r in runs if r['ferro'].get(key) is not None])
    return summary


# --------------------------------------------------------------------------- commands

def cmd_tools(args):
    build = ROOT / 'scripts/build-quickjs-ng.sh'
    qjs = tool_paths()['qjs']
    if not qjs.exists() or args.force:
        subprocess.run([str(build), '--bowser'], check=True)
    deno = tool_paths()['deno']
    if not deno.exists():
        archive = download(DENO_URL, DENO_SHA256, WORK / 'cache' / DENO_SHA256)
        target = deno.parent
        target.mkdir(parents=True, exist_ok=True)
        with zipfile.ZipFile(archive) as zf:
            zf.extract('deno', target)
        deno.chmod(0o755)
    for name, path in tool_paths().items():
        version = subprocess.run([str(path), '--version'], capture_output=True, text=True).stdout.splitlines()[:1]
        print(f'{name}: {path} {version}')
    print(f'perf: {shutil.which("perf")}')


def cmd_list(args):
    for w in load_workloads():
        print(f'{w.id:28} {w.group:12} N={w.iterations:<5} {"async " if w.is_async else ""}{w.spec.get("description", "")}')


def cmd_sources(args):
    """bench/sources.md: every third-party input of the workloads, with URL, version, license, SHA-256."""
    rows = []
    for w in load_workloads():
        for item in w.fetch_items():
            rows.append((w.id, item['name'], item['url'], item.get('version', item.get('commit', '')),
                         item.get('license', ''), item['sha256']))
        for name, digest in sorted(w.spec.get('external_sha256', {}).items()):
            rows.append((w.id, name, f'external: {w.spec.get("external_dir")}/{name}', '', 'not redistributed', digest))
        for part in w.spec['parts']:
            file = part if isinstance(part, str) else part['file']
            if file.startswith('@root/'):
                path = ROOT / file[6:]
                rows.append((w.id, path.name, f'repository: {file[6:]}', '', 'see the file header',
                             sha256_file(path)))
    lines = ['# Benchmark sources', '', 'Generated by `scripts/bench.py sources`. SHA-256 is of the file the URL serves '
             '(a tarball or zip when the workload extracts a member), or of the external file.', '',
             '| workload | file | URL | version | license | SHA-256 |', '| --- | --- | --- | --- | --- | --- |']
    lines += [f'| {a} | {b} | {c} | {d} | {e} | `{f}` |' for a, b, c, d, e, f in rows]
    text = '\n'.join(lines) + '\n'
    (BENCH / 'sources.md').write_text(text)
    print(f'wrote {BENCH / "sources.md"} ({len(rows)} rows)')


def cmd_fetch(args):
    for w in load_workloads(args.workloads or None):
        if w.fetch_items():
            fetch_workload(w)
            print(f'fetched {w.id}')


def cmd_try(args):
    workload = load_workloads([args.workload])[0]
    fetch_workload(workload)
    directory = WORK / 'try'
    directory.mkdir(parents=True, exist_ok=True)
    iterations = args.iterations if args.iterations is not None else 1
    script = directory / f'{workload.id}.try.js'
    script.write_text(assemble(workload, iterations))
    print(f'{script} ({script.stat().st_size:,} bytes), {iterations} iteration(s)')
    digests = {}
    cpu = args.cpu
    for engine in make_engines(args.engines.split(','), args.ferro):
        artifact, record = engine.prepare(script, directory, cpu, args.timeout)
        if artifact is None:
            print(f'{engine.name:6} COMPILE FAILED: {record["error"]}')
            continue
        if record:
            print(f'{engine.name:6} compile {record["cpu_s"]:.1f} s cpu, peak {record["process_peak_mib"]:.0f} MiB, '
                  f'{(record["wasm_bytes"] or 0):,} bytes')
        run = measure_run(engine, artifact, cpu, args.timeout, workload)
        if not run['ok']:
            print(f'{engine.name:6} FAILED: {run["error"]}')
            continue
        bench = run['bench']
        digests[engine.name] = bench['digest']
        print(f'{engine.name:6} wall {run["wall_s"]:.2f} s, init {bench["init"]:.0f} ms, setup {bench["setup"]:.0f} ms, '
              f'iterations {[round(t, 1) for t in bench["iters"]][:6]} ms, rss {run["rss_mib"]:.0f} MiB, '
              f'instr {(run["instructions"] or 0) / 1e9:.2f} G, digest {bench["digest"][:60]!r}')
    if len(set(digests.values())) > 1:
        print('DIGESTS DIFFER:', digests)
    elif digests:
        print('digests agree')


def result_path(args):
    return Path(args.output) if args.output else WORK / 'results' / f'{args.label or "latest"}.json'


def git_describe():
    def git(*a):
        return subprocess.run(['git', '-C', str(ROOT), *a], capture_output=True, text=True).stdout.strip()
    return {'commit': git('rev-parse', '--short=10', 'HEAD'), 'branch': git('rev-parse', '--abbrev-ref', 'HEAD'),
            'dirty': bool(git('status', '--porcelain', '--', 'src', 'vendor'))}


def cmd_run(args):
    workloads = load_workloads(args.workloads or None)
    if args.group:
        workloads = [w for w in workloads if w.group in args.group.split(',')]
    engines = make_engines(args.engines.split(','), args.ferro)
    if not engines:
        sys.exit('bench: no engine is available')
    cpus = [int(c) for c in args.cpus.split(',')] if args.cpus != 'auto' else pick_cpus(max(args.jobs, 1))
    print(f'bench: CPUs {cpus}, load average {load_average()}, engines {[e.name for e in engines]}, '
          f'{len(workloads)} workloads', flush=True)
    ferro_engine = next((e for e in engines if isinstance(e, Ferro)), None)
    if ferro_engine:
        ferro_engine.warm(cpus[0])
    out_path = result_path(args)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    document = {'recorded_utc': datetime.now(timezone.utc).isoformat(), 'git': git_describe(),
                'cpus': cpus, 'loadavg_start': load_average(), 'options': {k: v for k, v in vars(args).items() if k != 'func'},
                'ferro_sha256': sha256_file(Path(args.ferro).resolve()) if ferro_engine else None,
                'tools': {name: str(p) for name, p in tool_paths().items()}, 'workloads': {}}
    if out_path.exists() and args.merge:
        previous = json.loads(out_path.read_text())
        document['workloads'] = previous.get('workloads', {})

    free_cpus = queue.Queue()
    for cpu in cpus:
        free_cpus.put(cpu)

    def job(workload, engine):
        cpu = free_cpus.get()  # a job keeps one CPU for its whole duration
        try:
            return run_job(workload, engine, cpu)
        finally:
            free_cpus.put(cpu)

    def run_job(workload, engine, cpu):
        directory = WORK / 'scripts' / f'{workload.id}-{engine.name}'
        directory.mkdir(parents=True, exist_ok=True)
        started = time.time()
        try:
            result = measure_workload(workload, engine, cpu, args, directory)
        except Exception as error:  # a harness failure should not lose the other results
            result = {'engine': engine.name, 'status': 'harness-error', 'error': repr(error)}
        result['measured_s'] = round(time.time() - started, 1)
        return workload, engine, result

    tasks = [(w, e) for w in workloads for e in engines]
    with ThreadPoolExecutor(max(1, min(args.jobs, len(cpus)))) as pool:
        futures = [pool.submit(job, w, e) for w, e in tasks]
        for future in futures:
            workload, engine, result = future.result()
            document['workloads'].setdefault(workload.id, {'group': workload.group})[engine.name] = result
            print(describe(workload, engine, result), flush=True)
            document['loadavg_end'] = load_average()
            out_path.write_text(json.dumps(document, indent=1) + '\n')
    mismatches = digest_mismatches(document)
    for line in mismatches:
        print('DIGEST MISMATCH', line)
    print(f'bench: wrote {out_path}')


def digest_mismatches(document):
    found = []
    for name, entry in document['workloads'].items():
        digests = {e: r['digest'] for e, r in entry.items() if isinstance(r, dict) and r.get('status') == 'ok'}
        if len(set(digests.values())) > 1:
            found.append(f'{name}: {digests}')
    return found


def describe(workload, engine, result):
    status = result.get('status')
    if status != 'ok':
        return f'{workload.id:24} {engine.name:6} {status}: {str(result.get("error"))[:160]}'
    e = result['exec']
    s = result['startup']
    compile_text = ''
    if 'compile' in result and result['compile'].get('cpu_s') is not None:
        c = result['compile']
        compile_text = f' compile {c["cpu_s"]:.1f}s/{c["process_peak_mib"]:.0f}MiB'
    return (f'{workload.id:24} {engine.name:6} iter {e["per_iter_ms"]:.1f} ms  instr {(e.get("instructions") or 0) / 1e9:.2f}G  '
            f'rss {e["rss_mib"]:.0f} MiB  start {s.get("cached_start_ms") or s["wall_ms"]:.0f} ms{compile_text}')


# --------------------------------------------------------------------------- reporting

def fmt_ms(v):
    if v is None:
        return '-'
    return f'{v:,.0f}' if v >= 100 else f'{v:,.1f}'


def fmt_g(v):
    return '-' if v is None else f'{v / 1e9:,.2f}'


def fmt_m(v):
    return '-' if v is None else f'{v:,.0f}'


def ratio(a, b):
    return None if not a or not b else a / b


def fmt_x(v):
    return '-' if v is None else f'{v:.2f}x'


def load_results(paths):
    merged = None
    for path in paths:
        document = json.loads(Path(path).read_text())
        if merged is None:
            merged = document
            continue
        for name, entry in document['workloads'].items():
            merged['workloads'].setdefault(name, {'group': entry.get('group')}).update(entry)
    return merged


def table(headers, rows):
    lines = ['| ' + ' | '.join(headers) + ' |', '| ' + ' | '.join(['---'] + ['---:'] * (len(headers) - 1)) + ' |']
    lines += ['| ' + ' | '.join(str(c) for c in row) + ' |' for row in rows]
    return '\n'.join(lines)


def cmd_report(args):
    document = load_results(args.files)
    out = []
    workloads = document['workloads']
    engines = [e for e in ENGINES if any(e in w for w in workloads.values())]
    labels = {'ferro': 'Ferro', 'qjs': 'QJS', 'qjs-wasm': 'QJS-Wasm', 'v8': 'V8'}
    out.append(f'Recorded {document["recorded_utc"]} at {document["git"]["commit"]} ({document["git"]["branch"]}), '
               f'CPUs {document["cpus"]}, load average at start {document.get("loadavg_start")} and end '
               f'{document.get("loadavg_end")}.\n')

    def cells(entry, getter, formatter, spread=None):
        row = []
        for engine in engines:
            r = entry.get(engine)
            try:
                value = getter(r) if r and r.get('status') == 'ok' else None
            except (KeyError, TypeError):
                value = None
            text = formatter(value)
            if spread and value is not None:
                try:
                    text += f' ±{spread(r) / 2:.0%}'
                except (KeyError, TypeError):
                    pass
            row.append(text)
        return row

    def section(title, getter, formatter, ferro_ratio=True, note=None, spread=None):
        refs = [e for e in ('qjs', 'qjs-wasm') if e in engines] if ferro_ratio and 'ferro' in engines else []
        header = ['workload'] + [labels[e] for e in engines] + [f'Ferro / {labels[e]}' for e in refs]
        rows = []
        for name, entry in sorted(workloads.items(), key=lambda kv: (kv[1].get('group', ''), kv[0])):
            row = [name] + cells(entry, getter, formatter, spread)
            for ref in refs:
                try:
                    a = getter(entry['ferro']) if entry.get('ferro', {}).get('status') == 'ok' else None
                    b = getter(entry[ref]) if entry.get(ref, {}).get('status') == 'ok' else None
                except (KeyError, TypeError):
                    a = b = None
                row.append(fmt_x(ratio(a, b)))
            rows.append(row)
        out.append(f'### {title}\n')
        if note:
            out.append(note + '\n')
        out.append(table(header, rows) + '\n')

    def steady(getter):
        def wrapped(r):
            if r.get('run_once'):
                raise KeyError('run once')
            return getter(r)
        return wrapped

    section('Steady-state time per iteration (ms; median of runs, ± half the relative range; lower is better)',
            steady(lambda r: r['exec']['per_iter_ms']), fmt_ms, spread=lambda r: r['exec']['per_iter_ms_spread'])
    section('User-space instructions per iteration (G, `perf stat -e instructions:u`, minus the 0-iteration run)',
            steady(lambda r: r['exec'].get('instructions_per_iter')), lambda v: fmt_g(v))
    section('First iteration (ms, cold)', steady(lambda r: r['exec']['first_iter_ms']), fmt_ms)
    section('Peak RSS of the whole process while executing (MiB)', lambda r: r['exec']['rss_mib'], fmt_m,
            note='Ferroscript: includes Wasmtime compiling the unit in the same process (the CLI has no native-code '
                 'cache for units); the run-phase peak below excludes it but includes the loaded runtime.')
    section('Ferroscript run-phase peak RSS (MiB)', lambda r: r['exec'].get('run_peak_mib'), fmt_m, ferro_ratio=False)
    section('Start-up with the unit already compiled (ms)', lambda r: r['startup'].get('cached_start_ms') or r['startup']['wall_ms'], fmt_ms,
            note='Time from process start to the end of the script with zero iterations: the script\'s top level '
                 'and setup(). QuickJS and V8: process wall time (includes parsing). Ferroscript: runtime load, '
                 'instantiation and the script, with the unit\'s native code assumed cached (its Wasmtime compile excluded).')
    if 'ferro' in engines:
        out.append('### Ferroscript compile cost (`compile --link runtime`, warm runtime cache, one CPU)\n')
        rows = []
        for name, entry in sorted(workloads.items(), key=lambda kv: (kv[1].get('group', ''), kv[0])):
            r = entry.get('ferro')
            if not r or 'compile' not in r:
                continue
            c = r['compile']
            s = r.get('startup', {})
            rows.append([name, f'{r["script_bytes"]:,}', fmt_ms((c.get('cpu_s') or 0) * 1000) if c.get('cpu_s') is not None else 'FAIL',
                         fmt_m(c.get('process_peak_mib')), f'{c["wasm_bytes"]:,}' if c.get('wasm_bytes') else '-',
                         fmt_ms(s.get('wasmtime_ms')), fmt_m(s.get('wasmtime_peak_mib')),
                         f'{s["native_bytes"]:,}' if s.get('native_bytes') else '-',
                         fmt_ms(s.get('cached_start_ms')), fmt_m(s.get('run_peak_mib')), r.get('status')])
        out.append(table(['workload', 'script bytes', 'Ferro compile CPU ms', 'compiler peak MiB', 'unit Wasm bytes',
                          'Wasmtime compile ms', 'Wasmtime peak MiB', 'native code bytes', 'cached start ms',
                          'run-phase peak MiB', 'status'], rows) + '\n')
    failures = []
    for name, entry in sorted(workloads.items()):
        for engine in engines:
            r = entry.get(engine)
            if r and r.get('status') != 'ok':
                failures.append([name, labels[engine], r.get('status'), str(r.get('error', '')).replace('\n', ' ')[:200].replace('|', '/')])
    if failures:
        out.append('### Failures\n')
        out.append(table(['workload', 'engine', 'status', 'error'], failures) + '\n')
    for line in digest_mismatches(document):
        out.append(f'Digest mismatch: {line}\n')
    print('\n'.join(out))


def cmd_rank(args):
    """Ferroscript's losses against a reference engine, largest first."""
    document = load_results(args.files)
    ref = args.ref
    rows = []
    for name, entry in document['workloads'].items():
        f, q = entry.get('ferro'), entry.get(ref)
        if not f or not q or f.get('status') != 'ok' or q.get('status') != 'ok':
            continue
        def add(kind, a, b, unit, extra=''):
            if a and b:
                rows.append((a / b, kind, name, a, b, unit, extra))
        if not f.get('run_once'):
            add('time/iter', f['exec']['per_iter_ms'], q['exec']['per_iter_ms'], 'ms')
            add('instr/iter', f['exec'].get('instructions_per_iter'), q['exec'].get('instructions_per_iter'), 'instr')
        add('peak RSS', f['exec']['rss_mib'], q['exec']['rss_mib'], 'MiB')
        add('start-up', f['startup'].get('cached_start_ms') or f['startup']['wall_ms'], q['startup']['wall_ms'], 'ms')
        c = f.get('compile', {})
        if c.get('cpu_s') is not None:
            first_visit = c['cpu_s'] * 1000 + (f['startup'].get('wasmtime_ms') or 0)
            add('first visit (compile + Wasmtime)', first_visit, q['startup']['wall_ms'], 'ms')
    groups = [('Execution speed (time per iteration)', ('time/iter',)),
              ('Execution instructions per iteration', ('instr/iter',)),
              ('Peak memory', ('peak RSS',)),
              ('Start-up with native code cached', ('start-up',)),
              ('First visit: Ferroscript compile + Wasmtime compile of the unit', ('first visit (compile + Wasmtime)',))]
    for title, kinds in groups:
        chosen = sorted((r for r in rows if r[1] in kinds), reverse=True)
        print(f'### {title}, Ferroscript / {ref}\n')
        lines = ['| ratio | workload | Ferroscript | ' + ref + ' |', '| ---: | --- | ---: | ---: |']
        for r, kind, name, a, b, unit, extra in chosen[:args.top]:
            fmt = (lambda v: f'{v / 1e9:.2f} G') if unit == 'instr' else (lambda v: f'{v:,.1f} {unit}')
            lines.append(f'| {r:.2f}x | {name} | {fmt(a)} | {fmt(b)} |')
        print('\n'.join(lines) + '\n')


def cmd_compare(args):
    old, new = load_results([args.old]), load_results([args.new])
    rows = []
    for name, entry in sorted(new['workloads'].items()):
        o, n = old['workloads'].get(name, {}).get('ferro'), entry.get('ferro')
        if not o or not n or o.get('status') != 'ok' or n.get('status') != 'ok':
            continue
        def change(a, b):
            return '-' if not a or not b else f'{b / a - 1:+.1%}'
        rows.append([name,
                     change(o['exec'].get('instructions_per_iter'), n['exec'].get('instructions_per_iter')),
                     change(o['exec']['per_iter_ms'], n['exec']['per_iter_ms']),
                     change(o['exec']['rss_mib'], n['exec']['rss_mib']),
                     change(o.get('compile', {}).get('cpu_s'), n.get('compile', {}).get('cpu_s')),
                     change(o.get('compile', {}).get('process_peak_mib'), n.get('compile', {}).get('process_peak_mib')),
                     change(o['startup'].get('cached_start_ms'), n['startup'].get('cached_start_ms'))])
    print(table(['workload', 'instr/iter', 'time/iter', 'peak RSS', 'compile CPU', 'compiler peak', 'cached start'], rows))


def short_symbol(symbol):
    """Wasmtime's long Rust paths, abbreviated for a table."""
    for old, new in (('wasmtime::runtime::vm::gc::enabled::copying::', 'copying::'),
                     ('wasmtime::runtime::vm::gc::gc_runtime::', ''),
                     ('wasmtime::runtime::vm::', 'vm::'), ('cranelift_codegen::', 'cranelift::')):
        symbol = symbol.replace(old, new)
    return symbol


def profile_report(data, env, limit):
    """Top symbols of a perf.data file as (percent, dso, symbol) rows."""
    report = subprocess.run(['perf', 'report', '-i', str(data), '--no-children', '-F', 'overhead,dso,sym', '--stdio',
                             '-g', 'none', '--percent-limit', str(limit)],
                            capture_output=True, text=True, env={**env, 'LC_ALL': 'C'}).stdout
    rows = []
    for line in report.splitlines():
        match = re.match(r'\s*([\d.]+)%\s+(.+?)\s+\[[.k]\]\s+(.*?)\s*$', line)
        if match:
            rows.append((float(match.group(1)), match.group(2).strip(), short_symbol(match.group(3))))
    return rows


def cmd_profile(args):
    """perf record of the execution of a Ferroscript unit (sampling starts when the
    unit has been compiled and instantiated), with Wasm function names from a perf map."""
    workload = load_workloads([args.workload])[0]
    sources = fetch_workload(workload) if workload.fetch_items() else WORK / 'src' / workload.id
    directory = WORK / 'profile'
    directory.mkdir(parents=True, exist_ok=True)
    iterations = args.iterations if args.iterations is not None else workload.iterations
    script = directory / f'{workload.id}.js'
    script.write_text(assemble(workload, iterations, sources))
    ferro = Ferro(args.ferro)
    unit, record = ferro.prepare(script, directory, args.cpu, args.timeout)
    if unit is None:
        sys.exit(f'compile failed: {record["error"]}')
    env = ferro.env()
    env['FERROSCRIPT_PERFMAP'] = '1'
    data = directory / f'{workload.id}.perf.data'
    control, ack = directory / 'perf.ctl', directory / 'perf.ack'
    for fifo in (control, ack):
        fifo.unlink(missing_ok=True)
        os.mkfifo(fifo)
    ack_fd = os.open(ack, os.O_RDONLY | os.O_NONBLOCK)
    command = ['perf', 'record', '-F', str(args.frequency), '-D', '-1', '--control', f'fifo:{control},{ack}',
               '-o', str(data), '--', str(ferro.executable), 'run', str(unit)]
    if args.cpu is not None:
        command = ['taskset', '-c', str(args.cpu)] + command
    process = subprocess.Popen(command, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    enabled = False
    for line in process.stderr:
        if not enabled and 'load runtime and instantiate' in line:
            with open(control, 'w') as handle:
                handle.write('enable\n')
            enabled = True
    process.wait()
    os.close(ack_fd)
    if not enabled:
        sys.exit('profile: never saw the instantiate phase')
    rows = profile_report(data, env, args.limit)
    print(f'## {workload.id}: {iterations} iterations, {args.frequency} Hz, execution only\n')
    print('| % of samples | object | symbol |\n| ---: | --- | --- |')
    for percent, dso, symbol in rows[:args.top]:
        print(f'| {percent:.2f} | {"Wasm" if dso.startswith("[JIT]") else dso} | `{symbol[:120]}` |')
    wasm = sum(p for p, d, _ in rows if d.startswith('[JIT]'))
    print(f'\nWasm code: {wasm:.1f}% of samples; the rest is native code in the host (Wasmtime runtime, libc).')


def build_parser():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest='command', required=True)
    sub.add_parser('list').set_defaults(func=cmd_list)
    p = sub.add_parser('tools')
    p.add_argument('--force', action='store_true')
    p.set_defaults(func=cmd_tools)
    sub.add_parser('sources').set_defaults(func=cmd_sources)
    p = sub.add_parser('fetch')
    p.add_argument('workloads', nargs='*')
    p.set_defaults(func=cmd_fetch)

    def common(p):
        p.add_argument('--ferro', default=str(DEFAULT_FERRO), help='the ferroscript executable')
        p.add_argument('--engines', default='ferro,qjs,v8')
        p.add_argument('--timeout', type=float, default=300)
    p = sub.add_parser('try', help='one quick run of a workload on each engine')
    p.add_argument('workload')
    p.add_argument('--iterations', type=int)
    p.add_argument('--cpu', default=None)
    common(p)
    p.set_defaults(func=cmd_try)
    p = sub.add_parser('run')
    p.add_argument('workloads', nargs='*')
    p.add_argument('--group')
    p.add_argument('--cpus', default='auto', help='taskset list, or auto: the idlest cores')
    p.add_argument('--jobs', type=int, default=1, help='workloads measured at once, one CPU each')
    p.add_argument('--reps', type=int, default=5, help='N-iteration runs per workload and engine')
    p.add_argument('--base-reps', type=int, default=3, help='0-iteration runs for wall time (no perf)')
    p.add_argument('--base-perf-reps', type=int, default=2, help='0-iteration runs under perf stat, for instructions')
    p.add_argument('--perf-reps', type=int, default=2, help='N-iteration runs under perf stat, for instructions')
    p.add_argument('--compile-reps', type=int, default=3, help='Ferroscript compiles')
    p.add_argument('--heavy-seconds', type=float, default=15, help='a compile above this many CPU seconds is measured once')
    p.add_argument('--iterations', type=int, help='override every workload\'s iteration count')
    p.add_argument('--quick', action='store_true', help='use iterations_quick where a workload has it')
    p.add_argument('--timeout-scale', type=float, default=1.0)
    p.add_argument('--output')
    p.add_argument('--label')
    p.add_argument('--merge', action='store_true', help='add to an existing output file')
    common(p)
    p.set_defaults(func=cmd_run)
    p = sub.add_parser('report')
    p.add_argument('files', nargs='+')
    p.set_defaults(func=cmd_report)
    p = sub.add_parser('rank')
    p.add_argument('files', nargs='+')
    p.add_argument('--ref', default='qjs-wasm')
    p.add_argument('--top', type=int, default=15)
    p.set_defaults(func=cmd_rank)
    p = sub.add_parser('compare')
    p.add_argument('old')
    p.add_argument('new')
    p.set_defaults(func=cmd_compare)
    p = sub.add_parser('profile')
    p.add_argument('workload')
    p.add_argument('--iterations', type=int)
    p.add_argument('--cpu', default=None)
    p.add_argument('--frequency', type=int, default=2000)
    p.add_argument('--limit', type=float, default=0.3, help='smallest percentage reported')
    p.add_argument('--top', type=int, default=30)
    common(p)
    p.set_defaults(func=cmd_profile)
    return parser


def main():
    args = build_parser().parse_args()
    if not shutil.which('perf') or not shutil.which('taskset'):
        sys.exit('bench: perf and taskset are required')
    args.func(args)


if __name__ == '__main__':
    main()
