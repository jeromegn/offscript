#!/usr/bin/env python3
"""Benchmark scoreboard: Offscript against QuickJS-NG (Wasm-configured reference build) and V8.

For every workload under bench/workloads/ it measures, per engine:

  * compile cost (Offscript only): the compiler's CPU time, wall time and
    peak memory, then Wasmtime's compile time and peak memory for the unit,
    from OFFSCRIPT_TIMINGS=1;
  * start-up: the cost of running the same script with zero iterations,
    which is the script's top-level code plus the workload's setup, and for
    Offscript the runtime load and instantiation with a warm runtime cache;
  * steady state: a fixed number of iterations. User-space instructions come
    from `perf stat -e instructions:u` as the count of the N-iteration run
    minus the 0-iteration run of the same script; wall time is measured inside
    the script around each iteration;
  * peak resident memory (wait4 maxrss of the whole process, and for
    Offscript the run phase's peak from OFFSCRIPT_TIMINGS).

  scripts/bench.py tools                       build QuickJS-NG, fetch Deno (V8)
  scripts/bench.py list
  scripts/bench.py fetch [WORKLOAD ...]        download and verify sources
  scripts/bench.py try WORKLOAD [--engines ...]   one quick run, for authoring a workload
  scripts/bench.py run [--engines offscript,qjs,v8] [WORKLOAD ...] [--output FILE]
  scripts/bench.py report FILE [FILE ...]      markdown tables
  scripts/bench.py compare OLD NEW             changes in a Offscript scoreboard
  scripts/bench.py profile WORKLOAD            perf record of a Offscript run

See bench/README.md for the workload format and the measurement method.
"""
import argparse
import hashlib
import collections
import json
import math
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
# Shared bench inputs, probes and tools; override with $OFFSCRIPT_AGENT_ROOT.
AGENT_ROOT = Path(os.environ.get('OFFSCRIPT_AGENT_ROOT') or '/data/ferro-agents')
BENCH = ROOT / 'bench'
WORK = Path(os.environ.get('BENCH_WORK') or ROOT / 'target/bench')
TOOLS = ROOT / 'target/tools'
DENO_VERSION = '2.9.8'
DENO_URL = f'https://github.com/denoland/deno/releases/download/v{DENO_VERSION}/deno-x86_64-unknown-linux-gnu.zip'
DENO_SHA256 = 'e890975bc2549807bbcc0b584ffafda72cc7c93349dd99c80483dd784f6c4609'
NODE_VERSION = '26.13.0'
NODE_URL = f'https://nodejs.org/dist/v{NODE_VERSION}/node-v{NODE_VERSION}-linux-x64.tar.xz'
NODE_SHA256 = 'd28a96af6c38596f6d9d97c0ee531c13d238d757742387d1928de822d959e997'  # nodejs.org SHASUMS256.txt
HERMES_VERSION = '0.13.0'
HERMES_URL = f'https://github.com/facebook/hermes/releases/download/v{HERMES_VERSION}/hermes-cli-linux.tar.gz'
HERMES_SHA256 = 'aead6eb0b8f563bb022354352eae32dad96c933330b6c1941b6db17674ca68ae'
# Offscript: the release build (cargo build --release) when it exists, else the test262-profile build.
RELEASE_OFFSCRIPT = ROOT / 'target/release/offscript'
T262_OFFSCRIPT = ROOT / 'target/test262/offscript'
DEFAULT_OFFSCRIPT = RELEASE_OFFSCRIPT if RELEASE_OFFSCRIPT.exists() else T262_OFFSCRIPT
HERMESC_FLAGS = ['-O', '-emit-binary']
# main comparison set first; `v8` (full JIT, Deno) and `offscript-t262` are reference columns
ENGINE_LABELS = {'offscript': 'Offscript', 'qjs': 'QJS', 'qjs-wasm': 'QJS-Wasm', 'v8-jitless': 'V8 jitless', 'hermes': 'Hermes',
                 'v8': 'V8 JIT', 'offscript-t262': 'Offscript (t262)'}
DEFAULT_ENGINES = 'offscript,qjs,qjs-wasm,v8-jitless,hermes'
# The comparison set. `run` measures Offscript only by default and takes these from a recorded
# scoreboard (--references), after checking that the workload and the engine are the ones measured.
REFERENCE_ENGINES = ('qjs', 'v8-jitless', 'hermes')
DEFAULT_REFERENCES = BENCH / 'results/baseline.json'
# CPUs reserved for the merge gate (2, 3) and their SMT siblings.
RESERVED_CPUS = {2, 3, 18, 19}
ENGINES = tuple(ENGINE_LABELS)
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
    request = urllib.request.Request(url, headers={'User-Agent': 'offscript-bench'})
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

def parse_counters(text):
    """(instructions:u, cycles:u) from `perf stat -x,` output; None for a counter that is missing."""
    found = {}
    for line in text.splitlines():
        fields = line.split(',')
        if len(fields) > 2 and fields[0].isdigit():
            for name in ('instructions', 'cycles'):
                if fields[2].startswith(name):
                    found[name] = int(fields[0])
    return found.get('instructions'), found.get('cycles')


class Run:
    """One process: exit status, wall time, CPU time, peak RSS, instructions, output."""

    def __init__(self):
        self.rc = None
        self.wall = 0.0
        self.cpu = 0.0
        self.rss_mib = 0.0
        self.instructions = None
        self.cycles = None
        self.stdout = ''
        self.stderr = ''
        self.timed_out = False

    @property
    def ok(self):
        return self.rc == 0 and not self.timed_out


def rsswrap():
    """The small C helper that reports a process's peak RSS (see bench/rsswrap.c), built once."""
    binary = WORK / 'bin/rsswrap'
    source = BENCH / 'rsswrap.c'
    if not binary.exists() or binary.stat().st_mtime < source.stat().st_mtime:
        binary.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run([os.environ.get('CC', 'cc'), '-O2', '-o', str(binary), str(source)], check=True)
    return binary


def run_process(command, env, cpu=None, timeout=300, count_instructions=True, cwd=None, enable_on=None):
    """Run command pinned to cpu (a taskset list), under `perf stat`, and measure it.

    The peak RSS and CPU time are those of the command alone (bench/rsswrap.c), not of
    taskset, perf or this process. With `enable_on`, the counters start disabled and are enabled
    when that text appears on the command's stderr (Offscript's OFFSCRIPT_TIMINGS lines),
    so that only what follows is counted: for a Offscript unit, the run phase."""
    command = [str(c) for c in command]
    with tempfile.TemporaryDirectory(prefix='bench-run-') as scratch:
        scratch = Path(scratch)
        stat = scratch / 'stat.csv'
        control = scratch / 'ctl'
        wrapped = []
        if cpu is not None:
            wrapped += ['taskset', '-c', str(cpu)]
        if count_instructions:
            wrapped += ['perf', 'stat', '-x,', '-e', 'instructions:u,cycles:u', '-o', str(stat)]
            if enable_on:
                os.mkfifo(control)
                os.mkfifo(scratch / 'ack')
                wrapped += ['-D', '-1', '--control', f'fifo:{control},{scratch / "ack"}']
            wrapped += ['--']
        wrapped += [rsswrap(), scratch / 'rss', *command]
        wrapped = [str(w) for w in wrapped]
        ack_fd = os.open(scratch / 'ack', os.O_RDONLY | os.O_NONBLOCK) if count_instructions and enable_on else None
        out = open(scratch / 'out', 'wb')
        err = open(scratch / 'err', 'wb')
        run = Run()
        start = time.perf_counter()
        process = subprocess.Popen(wrapped, stdout=out, stderr=err, env=env, cwd=cwd, start_new_session=True)
        status = rusage = None
        pending = bool(count_instructions and enable_on)
        while True:
            pid, status, rusage = os.wait4(process.pid, os.WNOHANG)
            if pid:
                break
            if time.perf_counter() - start > timeout:
                run.timed_out = True
                os.killpg(process.pid, signal.SIGKILL)
                pid, status, rusage = os.wait4(process.pid, 0)
                break
            if pending and (scratch / 'err').exists() and enable_on in (scratch / 'err').read_text(errors='replace'):
                try:
                    with open(control, 'w') as handle:
                        handle.write('enable\n')
                except OSError:
                    pass
                pending = False
            time.sleep(0.001 if pending else 0.005)
        run.wall = time.perf_counter() - start
        process.returncode = 0  # reaped by wait4; keep Popen from waiting again
        out.close()
        err.close()
        if ack_fd is not None:
            os.close(ack_fd)
        run.rc = os.waitstatus_to_exitcode(status)
        run.cpu = rusage.ru_utime + rusage.ru_stime
        run.rss_mib = rusage.ru_maxrss / 1024
        if (scratch / 'rss').exists():
            fields = (scratch / 'rss').read_text().split()
            run.rss_mib = int(fields[0]) / 1024
            run.cpu = float(fields[1]) + float(fields[2])
        run.stdout = (scratch / 'out').read_text(errors='replace')
        run.stderr = (scratch / 'err').read_text(errors='replace')
        if count_instructions and stat.exists():
            run.instructions, run.cycles = parse_counters(stat.read_text())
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
        'node': Path(os.environ.get('BENCH_NODE') or TOOLS / f'node-v{NODE_VERSION}/bin/node'),
        'hermes': Path(os.environ.get('BENCH_HERMES') or TOOLS / f'hermes-v{HERMES_VERSION}/hermes'),
        'hermesc': Path(os.environ.get('BENCH_HERMESC') or TOOLS / f'hermes-v{HERMES_VERSION}/hermesc'),
    }


def base_env():
    env = {k: v for k, v in os.environ.items()
           if k not in {'LD_PRELOAD', 'MALLOC_CONF', '_RJEM_MALLOC_CONF', 'OFFSCRIPT_TIMINGS'}}
    env.setdefault('HOME', str(Path.home()))
    return env


def offscript_lazy():
    """Whether Offscript runs the scripts lazily: `run --lazy script.js`, with the script's top-level
    unit, its descriptors and its batches' native code kept in the CLI's cache (BENCH_OFFSCRIPT_LAZY=1, or
    `bench.py run --lazy`)."""
    return os.environ.get('BENCH_OFFSCRIPT_LAZY', '') not in ('', '0')


def offscript_env(timings=True):
    env = base_env()
    cache = Path(os.environ.get('BENCH_OFFSCRIPT_CACHE') or WORK / 'offscript-cache').absolute()
    cache.mkdir(parents=True, exist_ok=True)
    cache.chmod(0o700)
    env['OFFSCRIPT_CACHE_DIR'] = str(cache)
    env['OFFSCRIPT_TIMINGS'] = '1' if timings else '0'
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
    """Top-level phases of a OFFSCRIPT_TIMINGS report with their children.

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


def sha256_files(*paths, extra=''):
    """One digest over the contents of several files (and a text), for an engine's fingerprint."""
    digest = hashlib.sha256(extra.encode())
    for path in paths:
        digest.update(sha256_file(path).encode())
    return digest.hexdigest()


class Engine:
    name = ''
    label = ''

    def fingerprint(self):
        """A digest of everything that decides this engine's results: binaries, launcher, flags."""
        raise NotImplementedError

    def cold_run(self, artifact, cpu, timeout, measured):
        """Hook for engines that cache native code: make the artifact's first (cold) run happen now."""
        return None

    def prepare(self, script, directory, cpu, timeout):
        """Make `script` runnable; returns (artifact, compile record or None)."""
        return script, None

    def command(self, artifact):
        raise NotImplementedError

    def env(self):
        return base_env()

    def available(self):
        return True


class Offscript(Engine):
    name = 'offscript'
    label = 'Offscript'

    def __init__(self, executable, name='offscript'):
        self.executable = Path(executable).resolve()
        self.name = name
        self.label = ENGINE_LABELS[name]
        self.lazy = offscript_lazy()

    def available(self):
        return self.executable.exists()

    def env(self):
        return offscript_env(True)

    def warm(self, cpu):
        """Build the runtime cache once, so measured runs find it."""
        with tempfile.TemporaryDirectory(prefix='bench-warm-') as directory:
            script = Path(directory) / 'warm.js'
            script.write_text('print(1);\n')
            run_process([self.executable, 'run', script], self.env(), cpu, 600, False)

    def compile(self, script, output, cpu, timeout):
        """One `compile --link runtime`: a Run, with its parsed timings."""
        run = run_process([self.executable, 'compile', script, *(['--lazy'] if self.lazy else []),
                           '--link', 'runtime', '-o', output], self.env(), cpu, timeout)
        return run, parse_timings(run.stderr)

    def prepare(self, script, directory, cpu, timeout):
        output = directory / (script.stem + '.unit.wasm')
        run, timings = self.compile(script, output, cpu, timeout)
        if not run.ok:
            return None, {'error': failure_text(run), 'timed_out': run.timed_out}
        compile_phase = timings['phases'].get('compile', {})
        record = {
            'cpu_s': run.cpu, 'wall_s': run.wall, 'instructions': run.instructions, 'cycles': run.cycles,
            'process_peak_mib': run.rss_mib, 'phase_peak_mib': compile_phase.get('peak_mib'),
            'compile_ms': compile_phase.get('ms'),
            'unit_ms': next((c['ms'] for c in compile_phase.get('nodes', []) if c['name'] == 'compile unit'), None),
            'runtime_load_ms': next((c['ms'] for c in compile_phase.get('nodes', []) if c['name'] == 'runtime'), None),
            'passes_ms': flatten_unit_phases(timings),
            'wasm_bytes': timings['sizes'].get('unit Wasm'),
            'artifact_bytes': timings['sizes'].get('unit Wasm'),
            'wat_bytes': timings['sizes'].get('unit WAT'),
        }
        # A lazily compiled script is not a detached unit: the artifact that runs is the script, which
        # the CLI compiles on its first run and then finds in its cache (the unit, the descriptors
        # and the native code of the batches the run compiled). The compile above is the cost of
        # the top-level unit; the batches are compiled by the runs.
        return (script if self.lazy else output), record

    def command(self, artifact):
        return [self.executable, 'run', *(['--lazy'] if self.lazy else []), artifact]

    def fingerprint(self):
        return sha256_files(self.executable)

    def cold_run(self, artifact, cpu, timeout, measured):
        """Run the unit once with its cached native code removed, so the next runs find it cached
        (the CLI keys a unit's native code by the SHA-256 of its Wasm). A measured cold run returns
        what Wasmtime's compile cost and what the whole process held while it did."""
        if self.lazy:
            # Cached entries are keyed by the script's text and the lazy configuration, not by a
            # Wasm hash: a run with a fresh BENCH_OFFSCRIPT_CACHE is the cold one. The unmeasured run of
            # the full script is measured instead, as the first use (compiling every batch it calls).
            run = run_process(self.command(artifact), self.env(), cpu, timeout, count_instructions=not measured)
            if not measured:
                return {'ok': run.ok, 'first_use': {'wall_s': run.wall, 'cpu_s': run.cpu, 'rss_mib': run.rss_mib,
                                                    'instructions': run.instructions, 'cycles': run.cycles}}
        else:
            digest = sha256_file(artifact)
            cache = Path(self.env()['OFFSCRIPT_CACHE_DIR']) / 'runtimes'
            for stale in cache.glob(f'unit-*-n{digest}-*.cwasm'):
                stale.unlink()
            run = run_process([self.executable, 'run', artifact], self.env(), cpu, timeout, count_instructions=False)
        if not measured:
            return {'ok': run.ok}
        timings = parse_timings(run.stderr)
        phases = timings['phases']
        return {'ok': run.ok, 'wasmtime_ms': phases.get('Wasmtime compile', {}).get('ms'),
                'wasmtime_peak_mib': phases.get('Wasmtime compile', {}).get('peak_mib'),
                'native_bytes': timings['sizes'].get('native code (serialized)'),
                'cold_rss_mib': max(run.rss_mib, phases.get('Wasmtime compile', {}).get('peak_mib') or 0),
                'cold_wall_s': run.wall}


class Qjs(Engine):
    name = 'qjs'
    label = 'QuickJS-NG'

    def available(self):
        return tool_paths()['qjs'].exists()

    def command(self, artifact):
        return [tool_paths()['qjs'], '-C', artifact]

    def fingerprint(self):
        return sha256_files(tool_paths()['qjs'], extra='qjs -C')


class QjsWasm(Engine):
    """QuickJS-NG compiled to Wasm (bench/qjs-wasm/build.sh) in Wasmtime, as a Wasm-sandboxed embedder runs it."""
    name = 'qjs-wasm'
    label = 'QuickJS-NG (Wasm)'

    def paths(self):
        release, profile = ROOT / 'target/release/qjs-wasm-host', ROOT / 'target/test262/qjs-wasm-host'
        return (Path(os.environ.get('BENCH_QJS_WASM_HOST') or (release if release.exists() else profile)),
                Path(os.environ.get('BENCH_QJS_WASM') or TOOLS / 'quickjs-wasm/quickjs.wasm'))

    def available(self):
        return all(p.exists() for p in self.paths())

    def env(self):
        env = offscript_env(True)
        env.pop('OFFSCRIPT_CACHE_DIR', None)
        return env

    def command(self, artifact):
        host, module = self.paths()
        return [host, module, artifact]

    def fingerprint(self):
        return sha256_files(*self.paths())


class V8Jitless(Engine):
    """V8 without its JIT compilers (Node.js `--jitless`: interpreter only)."""
    name = 'v8-jitless'
    label = 'V8 jitless (Node)'
    flags = ['--jitless']

    def available(self):
        return tool_paths()['node'].exists()

    def env(self):
        env = base_env()
        env.pop('NODE_OPTIONS', None)
        env['NO_COLOR'] = '1'
        return env

    def command(self, artifact):
        return [tool_paths()['node'], *self.flags, BENCH / 'lib/node-launch.js', artifact]

    def fingerprint(self):
        return sha256_files(tool_paths()['node'], BENCH / 'lib/node-launch.js', extra=' '.join(self.flags))


class Hermes(Engine):
    """Hermes ahead of time: `hermesc -O -emit-binary` to bytecode, then `hermes x.hbc`."""
    name = 'hermes'
    label = 'Hermes (AoT bytecode)'

    def available(self):
        return tool_paths()['hermes'].exists() and tool_paths()['hermesc'].exists()

    def prepare(self, script, directory, cpu, timeout):
        output = directory / (script.stem + '.hbc')
        run = run_process([tool_paths()['hermesc'], *HERMESC_FLAGS, '-out', output, script], self.env(), cpu, timeout)
        if not run.ok or not output.exists():
            # the first diagnostics say what Hermes does not support; the tail is source context
            errors = [l.split('error: ', 1)[1].strip() for l in (run.stderr or run.stdout).splitlines() if 'error: ' in l]
            return None, {'error': 'hermesc: ' + '; '.join(dict.fromkeys(errors[:3])) if errors else failure_text(run),
                          'timed_out': run.timed_out}
        return output, {'cpu_s': run.cpu, 'wall_s': run.wall, 'instructions': run.instructions, 'cycles': run.cycles,
                        'process_peak_mib': run.rss_mib, 'artifact_bytes': output.stat().st_size}

    def command(self, artifact):
        return [tool_paths()['hermes'], artifact]

    def fingerprint(self):
        return sha256_files(tool_paths()['hermes'], tool_paths()['hermesc'], extra=' '.join(HERMESC_FLAGS))


class V8(Engine):
    name = 'v8'
    label = 'V8 JIT (Deno)'

    def available(self):
        return tool_paths()['deno'].exists()

    def env(self):
        return deno_env()

    def fingerprint(self):
        return sha256_files(tool_paths()['deno'], BENCH / 'lib/deno-launch.js')

    def command(self, artifact):
        return [tool_paths()['deno'], 'run', '--quiet', '--no-check', '--no-prompt', '--no-config', '--no-lock',
                f'--allow-read={artifact}', BENCH / 'lib/deno-launch.js', artifact]


def make_engines(names, offscript_path, t262_path=None):
    table = {'offscript': Offscript(offscript_path), 'offscript-t262': Offscript(t262_path or T262_OFFSCRIPT, 'offscript-t262'), 'qjs': Qjs(),
             'qjs-wasm': QjsWasm(), 'v8-jitless': V8Jitless(), 'hermes': Hermes(), 'v8': V8()}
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
    # A run-once workload's work is its top level, which no zero-iteration run can be subtracted
    # from: count only the run phase of the engines that report one (Offscript, QuickJS-Wasm).
    enable_on = 'load runtime and instantiate' if workload.run_once and isinstance(engine, (Offscript, QjsWasm)) else None
    run = run_process(engine.command(artifact), engine.env(), cpu, timeout, count_instructions=perf, enable_on=enable_on)
    record = {'ok': run.ok, 'wall_s': run.wall, 'cpu_s': run.cpu, 'rss_mib': run.rss_mib,
              'instructions': run.instructions, 'cycles': run.cycles}
    if not run.ok:
        record['error'] = failure_text(run)
        return record
    bench, error = parse_bench(run.stdout)
    if bench is None:
        record['ok'] = False
        tail = '\n'.join(l for l in (run.stdout + run.stderr).splitlines() if not l.startswith('[timings]'))
        record['error'] = error + ': ' + tail.strip()[-300:]
        return record
    record['bench'] = bench
    if isinstance(engine, (Offscript, QjsWasm)):
        timings = parse_timings(run.stderr)
        phases = timings['phases']
        record['offscript'] = {
            'wasmtime_ms': phases.get('Wasmtime compile', {}).get('ms'),
            'wasmtime_peak_mib': phases.get('Wasmtime compile', {}).get('peak_mib'),
            'load_ms': phases.get('load runtime and instantiate', {}).get('ms'),
            'load_peak_mib': phases.get('load runtime and instantiate', {}).get('peak_mib'),
            'run_ms': phases.get('run', {}).get('ms'),
            'run_peak_mib': phases.get('run', {}).get('peak_mib'),
            'native_bytes': timings['sizes'].get('native code (serialized)'),
        }
    return record


def rotate(items, offset):
    """items starting at position offset (mod length): interleaving engines with a different
    leader each repetition, so a burst of load does not always hit the same one."""
    if not items:
        return items
    k = offset % len(items)
    return items[k:] + items[:k]


def prepare_engine(engine, workload, sources, iterations, cpu, options, root, result):
    """Write the N-iteration and zero-iteration scripts for engine, compile them when the engine
    is ahead of time, and return its state, or None after recording a failure in result."""
    directory = root / f'{workload.id}-{engine.name}'
    directory.mkdir(parents=True, exist_ok=True)
    full = directory / f'{workload.id}.n.js'
    base = directory / f'{workload.id}.0.js'
    full.write_text(assemble(workload, iterations, sources))
    base.write_text(assemble(workload, 0, sources))
    result['script_bytes'] = full.stat().st_size
    result['script_sha256'] = sha256_file(full)
    result['engine_sha256'] = engine.fingerprint()
    result['run_once'] = workload.run_once
    if getattr(engine, 'lazy', False):
        result['mode'] = 'lazy'
    timeout = workload.timeout * options.timeout_scale
    artifact, record = engine.prepare(full, directory, cpu, timeout)
    heavy = False
    if record is not None:
        result['compile'] = record
        if artifact is None:
            result['status'] = 'compile-error'
            result['error'] = record['error']
            return None
        # A slow compile (tens of CPU seconds) is measured once, and later runs, which each pay
        # Wasmtime's compile of the unit again, are repeated less.
        heavy = (record.get('cpu_s') or 0) > options.heavy_seconds
        keys = ('cpu_s', 'wall_s', 'instructions', 'cycles', 'process_peak_mib', 'compile_ms', 'unit_ms')
        samples = {k: [record[k]] for k in keys if record.get(k) is not None}
        for _ in range(0 if heavy else options.compile_reps - 1):
            again, extra = engine.prepare(full, directory, cpu, timeout)
            if again is None:
                break
            for key in samples:
                if extra.get(key) is not None:
                    samples[key].append(extra[key])
        for key, values in samples.items():
            record[key] = median(values)
        record['samples'] = len(samples['cpu_s'])
        record['cpu_s_min'] = min(samples['cpu_s'])
        record['cpu_s_spread'] = spread(samples['cpu_s'])
        base_artifact, base_record = engine.prepare(base, directory, cpu, timeout)
        if base_artifact is None:
            result['status'] = 'compile-error'
            result['error'] = base_record['error']
            return None
        # The first run of a unit pays Wasmtime's compile and writes its native code to the CLI's
        # cache: do that now, on the zero-iteration unit (measured: this is the cold run whose
        # Wasmtime time, native code size and process memory the compile table reports), and on the
        # full unit (unmeasured), so that every run that is counted maps cached native code.
        cold = engine.cold_run(base_artifact, cpu, timeout, True)
        if cold:
            record.update({k: v for k, v in cold.items() if k != 'ok'})
            full_cold = engine.cold_run(artifact, cpu, timeout, False)
            if full_cold and full_cold.get('first_use'):
                record['first_use'] = full_cold['first_use']
    else:
        base_artifact, artifact = base, full
    return {'engine': engine, 'full': artifact, 'base': base_artifact, 'heavy': heavy, 'timeout': timeout}


def measure_workload(workload, engines, cpu, options, root):
    """Everything for one workload on every engine, pinned to one CPU, with the engines interleaved:
    each repetition runs every engine once, in a rotating order, so that load on the host affects
    them equally. Returns {engine name: result dict}."""
    sources = fetch_workload(workload) if workload.fetch_items() else WORK / 'src' / workload.id
    iterations = options.iterations if options.iterations is not None else (
        workload.spec.get('iterations_quick', workload.iterations) if options.quick else workload.iterations)
    results = {e.name: {'engine': e.name, 'iterations': iterations} for e in engines}
    states = {}
    for engine in engines:
        state = prepare_engine(engine, workload, sources, iterations, cpu, options, root, results[engine.name])
        if state:
            states[engine.name] = state

    def run(name, artifact_key, perf):
        state = states[name]
        return measure_run(state['engine'], state[artifact_key], cpu, state['timeout'], workload, perf=perf)

    # Start-up: zero iterations, plain runs for wall time and counted runs for the baseline of the
    # instruction and cycle counts.
    startups = {name: [] for name in states}
    for rep in range(max(options.base_reps, options.base_perf_reps)):
        for name in rotate(list(states), rep):
            heavy = states[name]['heavy']
            if rep < (1 if heavy else options.base_reps):
                startups[name].append(run(name, 'base', False))
            if rep < (1 if heavy else options.base_perf_reps):
                startups[name].append(run(name, 'base', True))
    for name in list(states):
        good = [r for r in startups[name] if r['ok']]
        if not good:
            results[name]['status'] = 'run-error'
            results[name]['error'] = startups[name][-1].get('error')
            del states[name]
            continue
        results[name]['startup'] = summarize_startup(good, states[name]['engine'])
        cold = results[name].get('compile', {})
        for key in ('wasmtime_ms', 'wasmtime_peak_mib', 'native_bytes'):
            if cold.get(key) is not None:
                results[name]['startup'][key] = cold[key]

    # Steady state: the fixed number of iterations, every run under perf stat (the in-script times
    # are unaffected by it, and its own process is kept out of the peak RSS by rsswrap).
    caps = {}
    for name, state in states.items():
        wasmtime_s = (results[name]['startup'].get('wasmtime_ms') or 0) / 1000
        caps[name] = min(options.reps, 3) if state['heavy'] or wasmtime_s > 20 else options.reps
    runs = {name: [] for name in states}
    failed = {}
    for rep in range(options.reps):
        for name in rotate([n for n in states if n not in failed], rep):
            if rep >= caps[name]:
                continue
            record = run(name, 'full', True)
            runs[name].append(record)
            if not record['ok']:
                failed[name] = record
    for name, state in states.items():
        good = [r for r in runs[name] if r['ok']]
        if not good or name in failed:
            results[name]['status'] = 'run-error'
            results[name]['error'] = (failed.get(name) or runs[name][-1]).get('error')
            continue
        results[name]['exec'] = summarize_exec(good, results[name]['startup'], state['engine'])
        results[name]['digest'] = good[0]['bench']['digest']
        results[name]['digests'] = sorted({r['bench']['digest'] for r in good})
        results[name]['status'] = 'ok' if len(results[name]['digests']) == 1 else 'nondeterministic'
    return results


def summarize_startup(runs, engine):
    plain = [r for r in runs if r['instructions'] is None]
    counted = [r for r in runs if r['instructions'] is not None]
    summary = {
        'wall_ms': median([r['wall_s'] * 1000 for r in plain]) if plain else None,
        'wall_ms_min': min(r['wall_s'] * 1000 for r in plain) if plain else None,
        'wall_ms_spread': spread([r['wall_s'] for r in plain]) if plain else None,
        'cpu_ms': median([r['cpu_s'] * 1000 for r in plain]) if plain else None,
        'instructions': median([r['instructions'] for r in counted]),
        'cycles': median([r['cycles'] for r in counted if r.get('cycles')]),
        'rss_mib': median([r['rss_mib'] for r in (plain or runs)]),
        'init_ms': median([r['bench']['init'] for r in runs]),
        'setup_ms': median([r['bench']['setup'] for r in runs]),
        'runs': len(runs),
    }
    if isinstance(engine, (Offscript, QjsWasm)):
        for key in ('wasmtime_ms', 'wasmtime_peak_mib', 'load_ms', 'run_ms', 'run_peak_mib', 'native_bytes'):
            summary[key] = median([r['offscript'][key] for r in plain if r['offscript'].get(key) is not None])
        # What a warm-cache start costs without the unit's own Wasmtime compile.
        if summary.get('load_ms') is not None and summary.get('run_ms') is not None:
            summary['cached_start_ms'] = summary['load_ms'] + summary['run_ms']
    return summary


def summarize_exec(runs, startup, engine):
    """Medians over the runs; instructions and cycles net of the zero-iteration run, per iteration."""
    times = [sum(r['bench']['iters']) for r in runs]
    iters = [r['bench']['iters'] for r in runs]
    count = len(iters[0])
    instr = [r['instructions'] for r in runs if r['instructions']]
    cycles = [r['cycles'] for r in runs if r.get('cycles')]
    summary = {
        'runs': len(runs),
        'iterations': count,
        'total_ms': median(times),
        'total_ms_min': min(times),
        'total_ms_spread': spread(times),
        'first_iter_ms': median([i[0] for i in iters if i]),
        'later_iter_ms': median([t for i in iters for t in i[1:]]) if count > 1 else None,
        'per_iter_ms': median(times) / count if count else None,
        'per_iter_ms_min': min(times) / count if count else None,
        'per_iter_ms_spread': spread(times),
        'instructions_total': median(instr),
        'instructions_spread': spread(instr),
        'cycles_total': median(cycles),
        'cycles_spread': spread(cycles),
        'rss_mib': median([r['rss_mib'] for r in runs]),
        'rss_mib_max': max(r['rss_mib'] for r in runs),
        'init_ms': median([r['bench']['init'] for r in runs]),
    }
    for kind, total in (('instructions', summary['instructions_total']), ('cycles', summary['cycles_total'])):
        base = startup.get(kind)
        if total and base:
            delta = max(total - base, 0)
            summary[kind] = delta
            summary[f'{kind}_per_iter'] = delta / count if count else None
    if isinstance(engine, Offscript):
        for key in ('run_peak_mib', 'wasmtime_ms'):
            summary[key] = median([r['offscript'][key] for r in runs if r['offscript'].get(key) is not None])
    return summary


# --------------------------------------------------------------------------- commands

def extract_archive(archive, target, strip=0):
    """Unpack a .tar.gz, .tar.xz or .zip into a new directory."""
    target.mkdir(parents=True, exist_ok=True)
    if str(archive).endswith('.zip') or zipfile.is_zipfile(archive):
        with zipfile.ZipFile(archive) as zf:
            zf.extractall(target)
        return
    with tarfile.open(archive) as tar:
        for member in tar.getmembers():
            parts = Path(member.name).parts[strip:]
            if not parts or member.name.startswith('/') or '..' in parts:
                continue
            member.name = str(Path(*parts))
            tar.extract(member, target, filter='data')


def cmd_tools(args):
    """Build or fetch every engine the scoreboard compares with (pinned URLs and SHA-256 above)."""
    paths = tool_paths()
    if args.skip_qjs:
        del paths['qjs']
    elif not paths['qjs'].exists() or args.force:
        subprocess.run([str(ROOT / 'scripts/build-quickjs-ng.sh'), '--bowser'], check=True)
    if not paths['node'].exists():
        archive = download(NODE_URL, NODE_SHA256, WORK / 'cache' / NODE_SHA256)
        extract_archive(archive, paths['node'].parent.parent, strip=1)
    if not paths['hermes'].exists():
        archive = download(HERMES_URL, HERMES_SHA256, WORK / 'cache' / HERMES_SHA256)
        extract_archive(archive, paths['hermes'].parent)
        for name in ('hermes', 'hermesc'):
            (paths['hermes'].parent / name).chmod(0o755)
    if not paths['deno'].exists():
        archive = download(DENO_URL, DENO_SHA256, WORK / 'cache' / DENO_SHA256)
        paths['deno'].parent.mkdir(parents=True, exist_ok=True)
        with zipfile.ZipFile(archive) as zf:
            zf.extract('deno', paths['deno'].parent)
        paths['deno'].chmod(0o755)
    for name, path in paths.items():
        try:
            version = subprocess.run([str(path), '--version'], capture_output=True, text=True).stdout.splitlines()[:1]
        except OSError as error:
            version = [str(error)]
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
    for engine in make_engines(args.engines.split(','), args.offscript, args.offscript_t262):
        artifact, record = engine.prepare(script, directory, cpu, args.timeout)
        if artifact is None:
            print(f'{engine.name:6} COMPILE FAILED: {record["error"]}')
            continue
        if record:
            print(f'{engine.name:6} compile {record["cpu_s"]:.1f} s cpu, peak {record["process_peak_mib"]:.0f} MiB, '
                  f'{(record.get("artifact_bytes") or 0):,} bytes')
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


def workload_script_hash(workload, iterations):
    sources = fetch_workload(workload) if workload.fetch_items() else WORK / 'src' / workload.id
    return hashlib.sha256(assemble(workload, iterations, sources).encode()).hexdigest()


def check_references(path, workloads, wanted, engines):
    """Reference results for the workloads from a recorded scoreboard, or the reasons they cannot be
    reused: a workload whose assembled script differs from the one measured, an engine whose binaries
    differ, a recording without hashes (see `backfill-hashes`). Returns (results, problems)."""
    recorded = json.loads(Path(path).read_text())
    results, problems = {}, []
    fingerprints = {name: engines[name].fingerprint() for name in wanted}
    for workload in workloads:
        entry = recorded['workloads'].get(workload.id)
        if not entry:
            problems.append(f'{workload.id}: not in {path}')
            continue
        for name in wanted:
            result = entry.get(name)
            if result is None:
                continue
            iterations = result.get('iterations')
            if not result.get('script_sha256') or not result.get('engine_sha256'):
                problems.append(f'{workload.id} {name}: the recording has no hashes (run `bench.py backfill-hashes`)')
            elif result['script_sha256'] != workload_script_hash(workload, iterations):
                problems.append(f'{workload.id} {name}: the workload source changed since it was measured')
            elif result['engine_sha256'] != fingerprints[name]:
                problems.append(f'{workload.id} {name}: the engine binaries differ from the ones measured')
            else:
                results[workload.id, name] = dict(result, reference=f'{Path(path).name} recorded {recorded["recorded_utc"]}')
    return results, problems


def cmd_backfill_hashes(args):
    """Add script and engine hashes to a recording made without them, from the workload sources and
    engine binaries in this checkout, which are asserted (not proven) to be the ones measured."""
    path = Path(args.file)
    document = json.loads(path.read_text())
    engines = {e.name: e for e in make_engines(args.engines.split(','), args.offscript, args.offscript_t262)}
    workloads = {w.id: w for w in load_workloads()}
    for name, entry in document['workloads'].items():
        for engine_name, result in entry.items():
            if not isinstance(result, dict) or engine_name not in engines or name not in workloads:
                continue
            if result.get('iterations') is not None and not result.get('script_sha256'):
                result['script_sha256'] = workload_script_hash(workloads[name], result['iterations'])
            if not result.get('engine_sha256'):
                result['engine_sha256'] = engines[engine_name].fingerprint()
    document['hashes_backfilled'] = {'utc': datetime.now(timezone.utc).isoformat(), 'git': git_describe(),
                                     'note': 'computed from the workloads and engine binaries of this checkout'}
    path.write_text(json.dumps(document, indent=1) + '\n')
    print(f'backfilled {path}')


def cmd_run(args):
    if args.lazy:
        os.environ['BENCH_OFFSCRIPT_LAZY'] = '1'
    workloads = load_workloads(args.workloads or None)
    if args.group:
        workloads = [w for w in workloads if w.group in args.group.split(',')]
    engines = make_engines(args.engines.split(','), args.offscript, args.offscript_t262)
    if not engines:
        sys.exit('bench: no engine is available')
    # Reference engines that are not measured here come from a recorded scoreboard, after
    # checking that they would measure the same thing.
    reference_results = {}
    measured = {e.name for e in engines}
    wanted = [e for e in REFERENCE_ENGINES if e not in measured]
    if wanted and args.references != 'none':
        if not Path(args.references).exists():
            sys.exit(f'bench: reference results {args.references} not found (--references none to skip them)')
        available = {e.name: e for e in make_engines(wanted, args.offscript, args.offscript_t262)}
        reference_results, problems = check_references(args.references, workloads, [w for w in wanted if w in available], available)
        problems += [f'{name}: not available here, so its recorded results cannot be verified' for name in wanted if name not in available]
        if problems and not args.force_references:
            print('bench: the reference results cannot be reused:\n  ' + '\n  '.join(problems[:20]), file=sys.stderr)
            sys.exit('bench: refusing to merge them; measure those engines (--engines ...) or fix the cause')
    cpus = [int(c) for c in args.cpus.split(',')] if args.cpus != 'auto' else pick_cpus(max(args.jobs, 1))
    print(f'bench: CPUs {cpus}, load average {load_average()}, engines {[e.name for e in engines]}, '
          f'{len(workloads)} workloads', flush=True)
    offscript_engine = next((e for e in engines if isinstance(e, Offscript)), None)
    for engine in engines:
        if isinstance(engine, Offscript):
            engine.warm(cpus[0])
    out_path = result_path(args)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    document = {'recorded_utc': datetime.now(timezone.utc).isoformat(), 'git': git_describe(),
                'cpus': cpus, 'loadavg_start': load_average(), 'options': {k: v for k, v in vars(args).items() if k != 'func'},
                'offscript_sha256': sha256_file(Path(args.offscript).resolve()) if offscript_engine else None,
                'offscript_path': str(Path(args.offscript).resolve()), 'offscript_mode': 'lazy' if offscript_lazy() else 'eager',
                'tools': {name: str(p) for name, p in tool_paths().items()}, 'workloads': {}}
    if out_path.exists() and args.merge:
        previous = json.loads(out_path.read_text())
        document['workloads'] = previous.get('workloads', {})

    free_cpus = queue.Queue()
    for cpu in cpus:
        free_cpus.put(cpu)

    def job(workload):
        cpu = free_cpus.get()  # a job keeps one CPU for its whole duration
        try:
            started = time.time()
            try:
                results = measure_workload(workload, engines, cpu, args, WORK / 'scripts')
            except Exception as error:  # a harness failure should not lose the other workloads
                results = {e.name: {'engine': e.name, 'status': 'harness-error', 'error': repr(error)} for e in engines}
            for result in results.values():
                result['measured_s'] = round(time.time() - started, 1)
                result['cpu'] = cpu
            return workload, results
        finally:
            free_cpus.put(cpu)

    for (workload_id, name), result in reference_results.items():
        document['workloads'].setdefault(workload_id, {'group': next(w.group for w in workloads if w.id == workload_id)})[name] = result
    with ThreadPoolExecutor(max(1, min(args.jobs, len(cpus)))) as pool:
        futures = [pool.submit(job, w) for w in workloads]
        for future in futures:
            workload, results = future.result()
            entry = document['workloads'].setdefault(workload.id, {'group': workload.group})
            for engine in engines:
                entry[engine.name] = results[engine.name]
                print(describe(workload, engine, results[engine.name]), flush=True)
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
        return f'{workload.id:24} {engine.name:10} {status}: {str(result.get("error"))[:160]}'
    e = result['exec']
    s = result['startup']
    compile_text = ''
    if 'compile' in result and result['compile'].get('cpu_s') is not None:
        c = result['compile']
        compile_text = f' compile {c["cpu_s"]:.1f}s/{c["process_peak_mib"]:.0f}MiB'
    per = lambda v: (v or 0) / 1e9
    return (f'{workload.id:24} {engine.name:10} instr/it {per(e.get("instructions_per_iter")):7.3f}G  '
            f'cyc/it {per(e.get("cycles_per_iter")):7.3f}G  wall/it {e["per_iter_ms"]:8.1f} ms (min {e["per_iter_ms_min"]:.1f})  '
            f'rss {e["rss_mib"]:.0f} MiB  start {s.get("cached_start_ms") or s["wall_ms"]:.0f} ms{compile_text}')


# --------------------------------------------------------------------------- reporting

def fmt_ms(v):
    if v is None:
        return '-'
    return f'{v:,.0f}' if v >= 100 else f'{v:,.1f}'


def fmt_g(v):
    if v is None:
        return '-'
    return f'{v / 1e9:,.3f}' if v < 1e8 else f'{v / 1e9:,.2f}'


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


REFERENCES = ('qjs', 'hermes', 'v8-jitless')   # the comparison set Offscript's losses are measured against
SHORT = {'offscript': 'Offscript', 'qjs': 'QJS', 'qjs-wasm': 'QJS-Wasm', 'v8-jitless': 'V8 jitless', 'hermes': 'Hermes',
         'v8': 'V8 JIT', 'offscript-t262': 'Offscript t262'}


def ok_result(entry, engine):
    r = entry.get(engine)
    return r if r and r.get('status') == 'ok' else None


def cmd_report(args):
    document = load_results(args.files)
    out = []
    workloads = document['workloads']
    present = [e for e in ENGINES if any(e in w for w in workloads.values())]
    engines = [e for e in present if e != 'offscript-t262']          # the columns of the main tables
    out.append(f'Recorded {document["recorded_utc"]} at {document["git"]["commit"]} ({document["git"]["branch"]}), '
               f'CPUs {document["cpus"]}, load average at start {document.get("loadavg_start")} and end '
               f'{document.get("loadavg_end")}.\n')
    ordered = sorted(workloads.items(), key=lambda kv: (kv[1].get('group', ''), kv[0]))

    def geomean(values):
        values = [v for v in values if v and v > 0]
        return math.exp(sum(map(math.log, values)) / len(values)) if values else None

    if 'offscript' in engines:
        out.append('### Summary: Offscript over each engine, geometric mean over the workloads both ran\n')
        rows = []
        for ref in [e for e in engines if e != 'offscript']:
            both = [(ok_result(e, 'offscript'), ok_result(e, ref)) for _, e in ordered]
            both = [(f, r) for f, r in both if f and r]
            iterating = [(f, r) for f, r in both if not f.get('run_once')]
            def gm(pairs, get):
                try:
                    return geomean([get(f) / get(r) for f, r in pairs if get(r) and get(f)])
                except (KeyError, TypeError):
                    return None
            time_ratios = [f['exec']['per_iter_ms'] / r['exec']['per_iter_ms'] for f, r in iterating
                           if r['exec']['per_iter_ms'] and f['exec']['per_iter_ms']]
            rows.append([SHORT[ref], len(both),
                         fmt_x(gm(iterating, lambda x: x['exec'].get('instructions_per_iter'))),
                         fmt_x(gm(iterating, lambda x: x['exec'].get('cycles_per_iter'))),
                         fmt_x(gm(both, lambda x: x['exec']['rss_mib'])),
                         fmt_x(gm(iterating, lambda x: x['exec']['per_iter_ms'])),
                         f'{sum(1 for t in time_ratios if t < 1)} of {len(time_ratios)}'])
        out.append(table(['reference', 'workloads', 'instructions per iteration', 'cycles per iteration', 'peak RSS',
                          'wall time per iteration (loaded host)', 'workloads where Offscript is faster (wall)'], rows) + '\n')

    def cell(r, getter, formatter, spread, minimum=None):
        try:
            value = getter(r) if r else None
        except (KeyError, TypeError):
            value = None
        text = formatter(value)
        if minimum and value is not None:
            try:
                text += f' ({formatter(minimum(r))})'
            except (KeyError, TypeError):
                pass
        if spread and value is not None:
            try:
                text += f' ±{spread(r) / 2:.0%}'
            except (KeyError, TypeError):
                pass
        return value, text

    def section(title, getter, formatter, ratios=True, note=None, spread=None, with_t262=False, minimum=None):
        columns = engines + (['offscript-t262'] if with_t262 and 'offscript-t262' in present else [])
        refs = [e for e in REFERENCES if e in engines] if ratios and 'offscript' in engines else []
        header = ['workload'] + [SHORT[e] for e in columns] + [f'Offscript / {SHORT[e]}' for e in refs]
        rows = []
        for name, entry in ordered:
            values, row = {}, [name]
            for engine in columns:
                values[engine], text = cell(ok_result(entry, engine), getter, formatter, spread, minimum)
                row.append(text)
            row += [fmt_x(ratio(values.get('offscript'), values.get(ref))) for ref in refs]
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

    section('Execution: user-space instructions per iteration (G; `perf stat -e instructions:u`, the primary metric)',
            steady(lambda r: r['exec'].get('instructions_per_iter')), lambda v: fmt_g(v), with_t262=True,
            note='Median of the runs of the N-iteration script minus the zero-iteration script, all threads, divided by '
                 'the iterations. Instruction counts of Offscript, QuickJS and Hermes repeat to within 0.01% on this host whatever '
                 'its load (V8\'s to within 3%: its helper threads).')
    section('Execution: user-space cycles per iteration (G; `perf stat -e cycles:u`, the second metric)',
            steady(lambda r: r['exec'].get('cycles_per_iter')), lambda v: fmt_g(v), with_t262=True,
            note='Counts the time a core spends on the process, not time spent waiting for a core, so it is less '
                 'sensitive to load than wall time, but SMT siblings and memory contention still move it by 10-30%.')
    section('Execution: wall time per iteration (ms; median (minimum) ±half the relative range; LOADED HOST)',
            steady(lambda r: r['exec']['per_iter_ms']), fmt_ms, spread=lambda r: r['exec']['per_iter_ms_spread'],
            minimum=lambda r: r['exec']['per_iter_ms_min'],
            note='**Taken on a loaded host** (load average 20-40 on 32 CPUs from other builds and a game): treat it as '
                 'indicative; the instruction and cycle tables above are the scoreboard. Measured inside the script, '
                 'five runs per engine interleaved on one pinned core (three for slow Offscript units).')
    section('First iteration (ms, cold; median; LOADED HOST)', steady(lambda r: r['exec']['first_iter_ms']), fmt_ms)
    section('Peak RSS of the whole process while executing (MiB)', lambda r: r['exec']['rss_mib'], fmt_m,
            note='Offscript includes Wasmtime compiling the unit in the same process (the CLI has no native-code '
                 'cache for units) and the loaded runtime; the compile table gives the run-phase peak without the '
                 'compile.')
    floor = workloads.get('floor-empty', {})

    def start_cost(r):
        """Start-up of the zero-iteration run above an empty script, in ms."""
        def value(x):
            return x['startup'].get('cached_start_ms') or x['startup']['wall_ms']
        base = ok_result(floor, r['engine'])
        return value(r) - (value(base) if base else 0)

    section('Start-up to the end of the script above an empty script, no iterations (ms)', start_cost, fmt_ms,
            note='The script\'s top level plus setup(), measured from outside: process wall time for QuickJS, V8 and '
                 'Hermes (the Hermes bytecode is precompiled; V8 and QuickJS parse), and for Offscript and '
                 'QuickJS-Wasm the host\'s runtime load, instantiation and run phases with the unit\'s native code '
                 'assumed cached (Wasmtime\'s compile of it excluded). The empty script\'s own cost is subtracted '
                 '(next table).')
    out.append('### Empty-script floor\n')
    rows = []
    for engine in present:
        r = ok_result(floor, engine)
        if r:
            s_ = r['startup']
            rows.append([SHORT[engine], fmt_ms(s_.get('cached_start_ms') or s_['wall_ms']), fmt_ms(s_['wall_ms']),
                         f'{s_["rss_mib"]:.1f}'])
    out.append(table(['engine', 'start (ms; Offscript and QJS-Wasm: host phases)',
                      'process wall (ms; Offscript includes the unit\'s Wasmtime compile)', 'peak RSS (MiB)'], rows) + '\n')
    pages = [(n, e) for n, e in ordered if e.get('group') == 'page']
    if pages:
        out.append('### Page scripts: top-level execution only (YouTube watch page, inert DOM shim)\n')
        out.append('Each cell: user-space instructions and cycles (G) above an empty script, time from process start to '
                   'the end of the script (as in the start-up table, without subtracting the floor; wall clock, loaded '
                   'host), peak RSS. Offscript and QuickJS-Wasm count only the run phase, after the runtime is loaded '
                   'and the unit instantiated (Wasmtime\'s compile of the unit excluded, as when its native code is cached); '
                   'QuickJS, V8 and Hermes count the whole process, which includes parsing the 2.6 MB script.\n')
        rows = []
        for name, entry in pages:
            row = [name]
            for engine in engines:
                r = ok_result(entry, engine)
                base = ok_result(floor, engine)
                if not r:
                    row.append('-')
                    continue
                def net(kind):
                    v = r['exec'].get(f'{kind}_total')
                    b = base['exec'].get(f'{kind}_total') if base else 0
                    return None if v is None else max(v - (b or 0), 0)
                row.append(f'{fmt_g(net("instructions"))} instr; {fmt_g(net("cycles"))} cyc; '
                           f'{fmt_ms(r["startup"].get("cached_start_ms") or r["startup"]["wall_ms"])} ms; '
                           f'{r["exec"]["rss_mib"]:,.0f} MiB')
            rows.append(row)
        out.append(table(['workload'] + [SHORT[e] for e in engines], rows) + '\n')

    if 'offscript' in present or 'hermes' in present:
        out.append('### Ahead-of-time compile cost: Offscript (`compile --link runtime`, warm runtime cache) and Hermes '
                   '(`hermesc -O -emit-binary`), one CPU\n')
        rows = []
        for name, entry in ordered:
            f, h, t = ok_result(entry, 'offscript') or entry.get('offscript'), entry.get('hermes'), entry.get('offscript-t262')
            if not (f and 'compile' in f) and not (h and 'compile' in h):
                continue
            fc = (f or {}).get('compile', {})
            hc = (h or {}).get('compile', {})
            fs = (f or {}).get('startup', {})
            script = (f or h or {}).get('script_bytes')
            rows.append([name, f'{script:,}' if script else '-',
                         fmt_ms(fc['cpu_s'] * 1000) if fc.get('cpu_s') is not None else ('FAIL' if f else '-'),
                         fmt_m(fc.get('process_peak_mib')),
                         f'{fc["artifact_bytes"]:,}' if fc.get('artifact_bytes') else '-',
                         f'{fs["native_bytes"]:,}' if fs.get('native_bytes') else '-',
                         fmt_ms(fs.get('wasmtime_ms')), fmt_m(fs.get('wasmtime_peak_mib')),
                         fmt_ms(fs.get('cached_start_ms')), fmt_m(fs.get('run_peak_mib')),
                         fmt_ms(hc['cpu_s'] * 1000) if hc.get('cpu_s') is not None else ('FAIL' if h else '-'),
                         fmt_m(hc.get('process_peak_mib')),
                         f'{hc["artifact_bytes"]:,}' if hc.get('artifact_bytes') else '-',
                         (f or {}).get('status', '-')])
        out.append(table(['workload', 'script bytes', 'Offscript compile CPU ms', 'compiler peak MiB', 'unit Wasm bytes',
                          'native code bytes', 'Wasmtime compile ms', 'Wasmtime peak MiB', 'cached start ms',
                          'run-phase peak MiB', 'hermesc CPU ms', 'hermesc peak MiB', '.hbc bytes', 'Offscript status'],
                         rows) + '\n')
    if 'offscript-t262' in present and 'offscript' in present:
        out.append('### Release build against the test262-profile build (Offscript only; ratio release / test262 profile)\n')
        rows = []
        for name, entry in ordered:
            a, b = ok_result(entry, 'offscript'), ok_result(entry, 'offscript-t262')
            if not a or not b:
                continue
            def r_(x, y):
                return fmt_x(ratio(x, y))
            rows.append([name, r_(a['exec'].get('instructions_per_iter'), b['exec'].get('instructions_per_iter')),
                         r_(a['exec'].get('cycles_per_iter'), b['exec'].get('cycles_per_iter')),
                         r_(a.get('compile', {}).get('cpu_s'), b.get('compile', {}).get('cpu_s')),
                         r_(a.get('compile', {}).get('instructions'), b.get('compile', {}).get('instructions')),
                         r_(a['startup'].get('wasmtime_ms'), b['startup'].get('wasmtime_ms')),
                         r_(a['exec']['rss_mib'], b['exec']['rss_mib'])])
        out.append(table(['workload', 'instructions/iter', 'cycles/iter', 'compile CPU', 'compile instructions',
                          'Wasmtime compile', 'peak RSS'],
                         rows) + '\n')
    failures = []
    for name, entry in sorted(workloads.items()):
        for engine in present:
            r = entry.get(engine)
            if r and r.get('status') != 'ok':
                failures.append([name, SHORT[engine], r.get('status'),
                                 str(r.get('error', '')).replace('\n', ' ')[:200].replace('|', '/')])
    if failures:
        out.append('### Failures and unsupported workloads\n')
        out.append(table(['workload', 'engine', 'status', 'error'], failures) + '\n')
    for line in digest_mismatches(document):
        out.append(f'Digest mismatch: {line}\n')
    print('\n'.join(out))


def unit_phase_tree(timings):
    """(unit phases, passes phases): milliseconds by name for the children of `compile unit`
    and of its `passes`."""
    compile_phase = timings['phases'].get('compile')
    unit = {}
    passes = {}
    for child in (compile_phase or {}).get('nodes', []):
        if child['name'] == 'compile unit':
            unit = {c['name']: c['ms'] for c in reversed(child['children'])}
            unit['total'] = child['ms']
            for c in child['children']:
                if c['name'] == 'passes':
                    passes = {g['name']: g['ms'] for g in reversed(c['children'])}
    return unit, passes


def cmd_compile_phases(args):
    """Where Offscript's compile time goes, per workload: the compiler's phase report."""
    cpu = args.cpu if args.cpu != 'auto' else pick_cpus(1)[0]
    offscript = Offscript(args.offscript)
    offscript.warm(cpu)
    rows = []
    for workload in load_workloads(args.workloads or None):
        sources = fetch_workload(workload) if workload.fetch_items() else WORK / 'src' / workload.id
        directory = WORK / 'scripts' / f'{workload.id}-offscript'
        directory.mkdir(parents=True, exist_ok=True)
        script = directory / f'{workload.id}.n.js'
        script.write_text(assemble(workload, workload.iterations, sources))
        run, timings = offscript.compile(script, directory / 'phases.unit.wasm', cpu, workload.timeout)
        if not run.ok:
            rows.append([workload.id, f'{script.stat().st_size / 1024:,.0f}', 'FAIL'] + ['-'] * 8)
            continue
        unit, passes = unit_phase_tree(timings)
        top = max(passes.items(), key=lambda kv: kv[1], default=('-', 0))
        rows.append([workload.id, f'{script.stat().st_size / 1024:,.0f}', fmt_ms(unit.get('total')),
                     fmt_ms(unit.get('parse')), fmt_ms(unit.get('lower')), fmt_ms(unit.get('passes')),
                     f'{top[0]} {fmt_ms(top[1])}', fmt_ms(unit.get('print WAT')),
                     fmt_ms(unit.get('exception modernization')), fmt_ms(unit.get('WAT to Wasm')),
                     fmt_m(run.rss_mib)])
        print(f'{workload.id} done', file=sys.stderr, flush=True)
    print(table(['workload', 'script KiB', 'unit ms', 'parse', 'lower', 'passes', 'slowest pass', 'print WAT',
                 'EH conversion', 'WAT to Wasm', 'peak MiB'], rows))


PAGE_DIR = Path(os.environ.get('BENCH_PAGE_DIR') or AGENT_ROOT / 'bench/youtube')
# The YouTube watch page as a browser would run it: inline scripts are compiled at their turn, external
# ones are cached units. `shim` is the inert DOM shim.
PAGE_ORDER = [('dom-shim.js', False), ('inline0.js', True), ('inline1.js', True), ('inline2.js', True),
              ('base.js', False), ('network.js', False), ('scheduler.js', False), ('spf.js', False),
              ('intersection-observer.min.js', False)]
PAGE_VARIANTS = {
    'full page': PAGE_ORDER,
    'external scripts only': [(f, i) for f, i in PAGE_ORDER if not i],
    'shim + base.js': [('dom-shim.js', False), ('base.js', False)],
    'shim only': [('dom-shim.js', False)],
}
LOAD_LINE = re.compile(r'^offscript-load (\S+(?: \S+)*?)\s+([\d.]+) ms\s+total\s+([\d.]+) ms\s+rss anon\s+([\d.]+) MiB file\s+([\d.]+) MiB\s+peak\s+([\d.]+) MiB')


def page_command(executable, variant):
    command = [executable, 'run']
    for name, inline in PAGE_VARIANTS[variant]:
        command += (['--inline'] if inline else []) + [PAGE_DIR / name]
    return command


def parse_load_timings(stderr):
    """{phase: {ms, anon, file, peak}} from OFFSCRIPT_LOAD_TIMINGS lines, plus the mapped unit count."""
    phases = {}
    for line in stderr.splitlines():
        match = LOAD_LINE.match(line)
        if match:
            phases[match.group(1)] = {'ms': float(match.group(2)), 'anon_mib': float(match.group(4)),
                                      'file_mib': float(match.group(5)), 'peak_mib': float(match.group(6))}
    phases['units mapped from the cache'] = sum('script unit: mapped from the cache' in l for l in stderr.splitlines())
    gc = re.search(r'gc capacity=(\d+) resident_bytes=(\d+).*?collections=(\d+)', stderr)
    if gc:
        phases['gc'] = {'capacity_mib': int(gc.group(1)) / 2**20, 'collections': int(gc.group(3))}
    return phases


def classify_page_symbol(dso, symbol):
    """Which part of a cached page visit a sampled function belongs to."""
    if re.match(r'(runtime-v\d+-script|unit-v\d+)', dso):
        return 'Wasm: top-level execution'
    if dso.startswith('runtime-engine'):
        return 'Wasm: regex engine'
    if dso == 'offscript':
        if re.search(r'gc::|copying::|CopyingHeap|CopyingCollection', symbol):
            return 'GC'
        if re.search(r'cranelift|regalloc2|wasmtime_cranelift|pulley', symbol):
            return 'Wasmtime compile (inline scripts)'
        if re.search(r'jawsm|tarnik|wast::|wasm_encoder|offscript::(numeric|bindings|hoist|constant|call_arg|'
                     r'string|lookups|function_|generator|async|units|backend|script_sources|type_hints)', symbol):
            return 'our compile (inline scripts)'
        if re.search(r'offscript::dynamic|link_names|link_script|deserialize|ModuleRegistry|TypeRegistry|register_module|store_code|'
                     r'func_loc|string_pool|sha256', symbol):
            return 'map and link'
        if re.search(r'wasmtime', symbol):
            return 'host crossings and Wasmtime runtime'
        return 'native support (allocator, hashing, collections)'
    if dso == 'libc.so.6':
        return 'native support (allocator, hashing, collections)'
    return 'other'


def perf_categories(executable, variant, event, cpu):
    """Share of `event` samples per category for one warm run of a page variant, as absolute counts."""
    data = WORK / f'page-{variant.replace(" ", "-")}-{event.replace(":", "-")}.data'
    env = offscript_env(False)
    env['OFFSCRIPT_PERF_MAP'] = '1'  # a different engine configuration: needs its own cache entries, so run once first
    command = [str(c) for c in page_command(executable, variant)]
    subprocess.run(['taskset', '-c', str(cpu), *command], env=env, capture_output=True)
    subprocess.run(['taskset', '-c', str(cpu), 'perf', 'record', '-e', event, '-F', '10000', '-o', str(data), '--', *command],
                   env=env, capture_output=True)
    report = subprocess.run(['perf', 'report', '-i', str(data), '--no-children', '-F', 'sample,dso,sym', '--stdio', '-g', 'none'],
                            capture_output=True, text=True, env={**env, 'LC_ALL': 'C'}).stdout
    totals = collections.Counter()
    for line in report.splitlines():
        match = re.match(r'\s*(\d+)\s+(\S+)\s+\[.\]\s+(.*?)\s*$', line)
        if match:
            totals[classify_page_symbol(match.group(2), match.group(3))] += int(match.group(1))
    return totals


def perf_families(executable, variant, cpu, event='cycles:u', repeats=12):
    """The Wasm part of warm runs of a page variant by family of runtime functions (`profile_family`),
    as {family: percent of the Wasm samples, 'wasm_share_of_visit': percent of all samples}: the page
    input of `bench.py effects` (page.families.json). A visit is short, so the samples of `repeats` runs add up."""
    env = offscript_env(False)
    env['OFFSCRIPT_PERF_MAP'] = '1'
    command = [str(c) for c in page_command(executable, variant)]
    subprocess.run(['taskset', '-c', str(cpu), *command], env=env, capture_output=True)
    families, wasm, total = collections.Counter(), 0, 0
    for i in range(repeats):
        data = WORK / f'page-families-{variant.replace(" ", "-")}-{event.replace(":", "-")}.data'
        subprocess.run(['taskset', '-c', str(cpu), 'perf', 'record', '-e', event, '-F', '10000', '-o', str(data), '--', *command],
                       env=env, capture_output=True)
        report = subprocess.run(['perf', 'report', '-i', str(data), '--no-children', '-F', 'sample,dso,sym', '--stdio', '-g', 'none'],
                                capture_output=True, text=True, env={**env, 'LC_ALL': 'C'}).stdout
        for line in report.splitlines():
            match = re.match(r'\s*(\d+)\s+(\S+)\s+\[.\]\s+(.*?)\s*$', line)
            if not match:
                continue
            count, dso, symbol = int(match.group(1)), match.group(2), short_symbol(match.group(3))
            total += count
            if re.match(r'(runtime|unit)-v\d+|runtime-engine', dso):
                wasm += count
                families[profile_family('Wasm', re.sub(r'^wasm\[0\]::function\[\d+\]::', '', symbol))] += count
    shares = {family: 100 * count / wasm for family, count in families.most_common()} if wasm else {}
    shares['wasm_share_of_visit'] = round(100 * wasm / total, 1) if total else 0
    shares['samples'] = total
    return shares


def cmd_page(args):
    """Where a cached visit to the YouTube watch page goes: phases, instructions, cycles and memory."""
    if args.lazy:
        return cmd_page_lazy(args)
    executable = Path(args.offscript).resolve()
    cpu = args.cpu if args.cpu != 'auto' else pick_cpus(1)[0]
    # OFFSCRIPT_TIMINGS resets the kernel's peak-RSS counter at every phase (clear_refs), so the
    # runs measured for memory and instructions do without it; one more run reads the GC statistics.
    env = offscript_env(False)
    env['OFFSCRIPT_LOAD_TIMINGS'] = '1'
    rows, details = [], {}
    # A first visit: the runtime's native code is cached (it belongs to the browser build), the page's
    # scripts are not: seed an empty cache with only the runtime files.
    first = None
    seeded = WORK / 'page-first-visit-cache'
    shutil.rmtree(seeded, ignore_errors=True)
    (seeded / 'runtimes').mkdir(parents=True)
    seeded.chmod(0o700)
    (seeded / 'runtimes').chmod(0o700)
    offscript_engine = Offscript(executable)
    offscript_engine.warm(cpu)
    for source in (Path(env['OFFSCRIPT_CACHE_DIR']) / 'runtimes').glob('runtime-*'):
        shutil.copy2(source, seeded / 'runtimes' / source.name)
    first_env = dict(env, OFFSCRIPT_CACHE_DIR=str(seeded))
    first = run_process(page_command(executable, 'full page'), first_env, cpu, 1800, count_instructions=True)
    for variant in PAGE_VARIANTS:
        command = page_command(executable, variant)
        cold = run_process(command, env, cpu, 900, count_instructions=True)   # populates the cache
        if not cold.ok:
            print(f'page: {variant} failed: {failure_text(cold)}', file=sys.stderr)
            continue
        runs = [run_process(command, env, cpu, 900, count_instructions=True) for _ in range(args.reps)]
        marks = [parse_load_timings(r.stderr) for r in runs]
        def med(get):
            values = [get(m) for m in marks if get(m) is not None]
            return median(values) if values else None
        phase = lambda name, key: med(lambda m: m.get(name, {}).get(key) if isinstance(m.get(name), dict) else None)
        details[variant] = {
            'wall_s': median([r.wall for r in runs]), 'wall_s_min': min(r.wall for r in runs),
            'instructions': median([r.instructions for r in runs]), 'cycles': median([r.cycles for r in runs]),
            'rss_mib': median([r.rss_mib for r in runs]), 'units_mapped': marks[0].get('units mapped from the cache'),
            'gc_collections': med(lambda m: m.get('gc', {}).get('collections') if isinstance(m.get('gc'), dict) else None),
            'phases': {name: {k: phase(name, k) for k in ('ms', 'anon_mib', 'file_mib', 'peak_mib')}
                       for name in ('engine', 'bootstrap native', 'runtime native', 'instantiate', 'link scripts', 'scripts')},
        }
    gc_run = run_process(page_command(executable, 'full page'), dict(env, OFFSCRIPT_TIMINGS='1'), cpu, 900, count_instructions=False)
    gc_stats = parse_load_timings(gc_run.stderr).get('gc')
    if gc_stats and 'full page' in details:
        details['full page']['gc_collections'] = gc_stats['collections']
        details['full page']['gc_capacity_mib'] = gc_stats['capacity_mib']
    out = ['### Cached visit to the YouTube watch page, by variant (median of %d warm runs after one cold run; one core)\n' % args.reps]
    rows = []
    for variant, d in details.items():
        ph = {name: {k: (v or 0) for k, v in values.items()} for name, values in d['phases'].items()}
        load = sum((ph[n]['ms'] or 0) for n in ('engine', 'bootstrap native', 'runtime native', 'instantiate'))
        rows.append([variant, f'{d["wall_s"] * 1000:,.0f} ({d["wall_s_min"] * 1000:,.0f})', f'{load:.1f}', f'{ph["link scripts"]["ms"]:.1f}',
                     f'{ph["scripts"]["ms"]:.1f}', f'{d["instructions"] / 1e9:.2f}', f'{d["cycles"] / 1e9:.2f}', f'{d["rss_mib"]:.0f}',
                     f'{ph["scripts"]["anon_mib"]:.0f} / {ph["scripts"]["file_mib"]:.0f}', f'{d["units_mapped"]}'])
    out.append(table(['variant', 'wall ms (min)', 'map runtime + instantiate ms', 'link scripts ms', 'scripts ms (compile inline + run)',
                      'instructions G', 'cycles G', 'peak RSS MiB', 'anon / file MiB after scripts', 'units mapped'], rows) + '\n')
    if first and first.ok:
        out.append(f'First visit of the full page (runtime cached, none of the page\'s scripts): {first.wall:.1f} s wall, '
                   f'{first.rss_mib:,.0f} MiB peak RSS, {(first.instructions or 0) / 1e9:.0f} G instructions, '
                   f'{(first.cycles or 0) / 1e9:.0f} G cycles.\n')
        details['first visit'] = {'wall_s': first.wall, 'rss_mib': first.rss_mib, 'instructions': first.instructions,
                                  'cycles': first.cycles}
    out.append('### Resident memory after each phase of the full page (MiB anon + file, peak so far)\n')
    rows = []
    for name in ('engine', 'bootstrap native', 'runtime native', 'instantiate', 'link scripts', 'scripts'):
        p = {k: (v or 0) for k, v in details['full page']['phases'][name].items()}
        rows.append([name, f'{p["ms"]:.1f}', f'{p["anon_mib"]:.1f}', f'{p["file_mib"]:.1f}', f'{p["peak_mib"]:.1f}'])
    out.append(table(['phase', 'ms', 'anon MiB', 'file-backed MiB', 'peak MiB'], rows) + '\n')
    if args.profile:
        out.append('### Samples by part of the visit (user space, `perf record`, one warm run)\n')
        for event in ('cycles:u', 'instructions:u'):
            full = perf_categories(executable, 'full page', event, cpu)
            external = perf_categories(executable, 'external scripts only', event, cpu)
            total = sum(full.values())
            scale = details['full page']['cycles' if event.startswith('cycles') else 'instructions'] / total
            rows = []
            for category, count in full.most_common():
                rows.append([category, f'{count * scale / 1e9:.3f}', f'{100 * count / total:.1f}%',
                             f'{max(count - external.get(category, 0) * sum(full.values()) / max(sum(external.values()), 1) , 0) * scale / 1e9:.3f}'])
            out.append(f'**{event}** (G, share, and the part not present when the three inline scripts are left out)\n')
            out.append(table(['part', 'G', 'share', 'attributable to the inline scripts (G)'], rows) + '\n')
    print('\n'.join(out))
    if args.output:
        Path(args.output).write_text(json.dumps(details, indent=1) + '\n')
    if args.families:
        Path(args.families).write_text(json.dumps(perf_families(executable, 'full page', cpu), indent=1) + '\n')


def cmd_page_lazy(args):
    """The YouTube watch page's scripts as one classic script (the page-youtube-* workloads: pages and modules
    cannot run lazily), run eagerly and with `run --lazy`, each in an empty cache that has only the runtime:
    a first visit, then cached visits."""
    executable = Path(args.offscript).resolve()
    cpu = args.cpu if args.cpu != 'auto' else pick_cpus(1)[0]
    root = WORK / 'page-lazy'
    shutil.rmtree(root, ignore_errors=True)
    root.mkdir(parents=True)
    warm = root / 'warm.js'
    warm.write_text('print(1);\n')
    details, rows = {}, []
    for name in ('page-youtube-base', 'page-youtube-all'):
        workload = load_workloads([name])[0]
        sources = fetch_workload(workload) if workload.fetch_items() else WORK / 'src' / workload.id
        script = root / f'{name}.js'
        script.write_text(assemble(workload, workload.iterations, sources))
        for mode, flags in (('eager', []), ('lazy', ['--lazy'])):
            cache = root / f'cache-{name}-{mode}'
            (cache / 'runtimes').mkdir(parents=True)
            cache.chmod(0o700)
            (cache / 'runtimes').chmod(0o700)
            env = offscript_env(False)
            env['OFFSCRIPT_CACHE_DIR'] = str(cache)
            env['OFFSCRIPT_LOAD_TIMINGS'] = '1'
            run_process([executable, 'run', warm], env, cpu, 600, False)   # the runtime's native code, as the browser build has it
            command = [executable, 'run', *flags, script]
            first = run_process(command, env, cpu, 1800, count_instructions=True)
            label = f'{name} {mode}'
            if not first.ok:
                print(f'page: {label} failed: {failure_text(first)}', file=sys.stderr)
                details[label] = {'error': failure_text(first)}
                continue
            runs = [run_process(command, env, cpu, 900, count_instructions=True) for _ in range(args.reps)]
            digests = sorted({(parse_bench(r.stdout)[0] or {}).get('digest', '?') for r in runs + [first]})
            marks = [parse_load_timings(r.stderr) for r in runs]
            details[label] = {
                'first_visit': {'wall_s': first.wall, 'cpu_s': first.cpu, 'instructions': first.instructions,
                                'cycles': first.cycles, 'rss_mib': first.rss_mib},
                'wall_s': median([r.wall for r in runs]), 'wall_s_min': min(r.wall for r in runs),
                'instructions': median([r.instructions for r in runs]), 'cycles': median([r.cycles for r in runs]),
                'rss_mib': median([r.rss_mib for r in runs]), 'digests': digests,
                'phases': {k: v for k, v in marks[0].items() if isinstance(v, dict) and 'ms' in v},
                'units_mapped': marks[0].get('units mapped from the cache'),
            }
            d = details[label]
            rows.append([label, f'{first.wall:.1f}', f'{(first.instructions or 0) / 1e9:.0f}', f'{first.rss_mib:,.0f}',
                         f'{d["wall_s"] * 1000:,.0f} ({d["wall_s_min"] * 1000:,.0f})', f'{d["instructions"] / 1e9:.2f}',
                         f'{d["cycles"] / 1e9:.2f}', f'{d["rss_mib"]:.0f}', ','.join(digests)])
    print(f'### YouTube watch-page scripts as one script, eager and lazy (median of {args.reps} cached visits after one first visit; one core)\n')
    print(table(['script', 'first visit s', 'first visit G instr', 'first visit peak MiB', 'cached wall ms (min)',
                 'cached G instr', 'cached G cycles', 'cached peak MiB', 'digest'], rows) + '\n')
    if args.output:
        Path(args.output).write_text(json.dumps(details, indent=1) + '\n')


# Families of runtime functions, for weighting the losses by how much of real code's time they take.
FAMILIES = [
    ('GC: Wasmtime copying collector', None),
    ('name-keyed variable and global lookup', r'^(variablemap_get|get_variable|get_variable_slow|assign_variable|fs_global_|fs_scope_|fs_resolve_binding|fs_declare_binding|fs_binding_present|fs_identifier|fs_with_)'),
    ('property access: hash lookups, prototype walk, stores', r'^(propertymap_|get_propertymap|fs_get_property_value|fs_read_|fs_set_named|get_property_sym|fs_function_properties|fs_compact_append|fs_ordinary_property_names|get_value_of_property|get_own_property|get_own_prototype|set_property_|fs_property_transition|fs_compact_store|fs_try_compact_assignment|get_property_or_array_value|set_property_or_array_value|fs_get_numeric_index|fs_set_numeric_index|fs_invalidate|fs_for_in|operator_in|fs_string_exotic|fs_array_index_key|fs_proxy_record|fs_get_private)'),
    ('call dispatch', r'^(fs_call_|fs_scalar_fallback|fs_get_call_property|fs_new_|fs_construct)'),
    ('numbers: boxing, conversion, operators', r'^(fs_box_number|fs_number_to_int32|mod_op|ToNumber|ToNumeric|ToPrimitive|add$|IsLessThan|loose_|strict_equal|cast_ref_to_i32_bool|fs_unboxed|fs_pair_|fs_bit_|is_primitive|type_of|sub$|mul$|div$)'),
    ('strings', r'^(fs_string_|String_|NumberToString|writeF64AsAscii|ToString|offset_to_string|fs_find_static_string|fs_template_concat|fs_text_kind|fs_memory_utf16|fs_json_string)'),
    ('RegExp: engine and subject copy', r'^(fs_regex_|wasm\[0\]::function\[\d+\]$|fs_regexp)'),
    ('JSON, collections, array and generator built-ins', r'^(fs_json_|__fsCollection|fs_collection|push-\d|pop-\d|shift|unshift|splice|map-\d|filter|forEach|reduce|sort|Generator_|fs_async|fs_generator|Array_|Object_|JSON_)'),
    ('compiled JavaScript (the program)', r'^(0x[0-9a-f]+|fs_scalar_body_|init$|fs_unit_)'),
]
# Workloads whose Offscript / best-reference cycle ratio stands for a family's loss.
FAMILY_EVIDENCE = {
    'GC: Wasmtime copying collector': ['zoo-splay', 'zoo-crypto', 'app-generators'],
    'name-keyed variable and global lookup': ['micro-array-callbacks', 'micro-global-vars', 'app-classes', 'app-functional'],
    'property access: hash lookups, prototype walk, stores': ['tooling-babel-parser', 'octane-typescript', 'tooling-acorn', 'tooling-esprima', 'zoo-deltablue'],
    'call dispatch': ['zoo-richards', 'zoo-deltablue', 'micro-calls'],
    'numbers: boxing, conversion, operators': ['micro-int-math', 'app-number', 'zoo-crypto'],
    'strings': ['micro-strings', 'app-text', 'app-templating'],
    'RegExp: engine and subject copy': ['tooling-postcss', 'tooling-marked', 'octane-regexp'],
    'JSON, collections, array and generator built-ins': ['micro-json-parse', 'micro-json-stringify', 'micro-arrays', 'micro-array-push', 'app-mapset'],
}


def profile_family(obj, symbol):
    if obj == 'offscript':
        return FAMILIES[0][0] if re.search(r'copying::|CopyingCollection|CopyingHeap|gc::enabled', symbol) else 'host (Wasmtime runtime, libc, allocator)'
    for name, pattern in FAMILIES[1:]:
        if re.search(pattern, symbol):
            return name
    return 'other runtime Wasm'


def profile_shares(path):
    """{family: percent of the samples} from a `bench.py profile` table."""
    totals = collections.Counter()
    for line in Path(path).read_text().splitlines():
        match = re.match(r'\| ([\d.]+) \| (\S+(?: \S+)*?) \| `(.*)` \|$', line)
        if match:
            totals[profile_family(match.group(2), match.group(3))] += float(match.group(1))
    total = sum(totals.values())
    return {k: 100 * v / total for k, v in totals.items()} if total else {}


def cmd_effects(args):
    """Losses ordered by estimated effect: the share of real code's cycles in a family of runtime
    functions (from profiles of the tooling workloads and the Wasm part of a page visit) times the
    fraction of those cycles that matching the best reference would save (1 - 1 / ratio)."""
    document = load_results([args.results])
    directory = Path(args.profiles)
    key = f'{args.metric}_per_iter'
    profiles = {p.stem: profile_shares(p) for p in sorted(directory.glob('*.md'))}
    real = [n for n in profiles if n.startswith(('tooling-', 'octane-'))]
    page = json.loads((directory / 'page.families.json').read_text()) if (directory / 'page.families.json').exists() else {}
    page_wasm_share = float(page.pop('wasm_share_of_visit', 40.0)) / 100 if page else 0
    names = [f for f, _ in FAMILIES] + ['other runtime Wasm', 'host (Wasmtime runtime, libc, allocator)']
    rows = []
    for family in names:
        mean = statistics.mean(profiles[n].get(family, 0) for n in real) if real else 0
        page_share = page.get(family, 0) * page_wasm_share
        weighted = (2 * mean + page_share) / 3 if page else mean
        ratios = []
        for workload in FAMILY_EVIDENCE.get(family, []):
            entry = document['workloads'].get(workload, {})
            f = ok_result(entry, 'offscript')
            refs = [r['exec'].get(key) for e in REFERENCES if (r := ok_result(entry, e))]
            if f and refs and f['exec'].get(key):
                ratios.append(f['exec'][key] / min(v for v in refs if v))
        ratio = math.exp(sum(map(math.log, ratios)) / len(ratios)) if ratios else None
        effect = weighted * (1 - 1 / ratio) if ratio and ratio > 1 else 0
        rows.append((effect, family, mean, page_share, weighted, ratio))
    rows.sort(reverse=True)
    lines = [f'| rank | family | tooling and Octane real code: share of cycles | page visit: share of cycles | weighted share | loss ratio ({args.metric}, vs best reference) | estimated effect: share of Offscript\'s cycles recoverable |',
             '| ---: | --- | ---: | ---: | ---: | ---: | ---: |']
    for rank, (effect, family, mean, page_share, weighted, ratio) in enumerate(rows, 1):
        lines.append(f'| {rank} | {family} | {mean:.1f}% | {page_share:.1f}% | {weighted:.1f}% | {fmt_x(ratio)} | {effect:.1f}% |')
    print('\n'.join(lines))
    print('\nPer workload (percent of samples):\n')
    lines = ['| workload | ' + ' | '.join(n.split(':')[0][:24] for n in names) + ' |', '| --- | ' + ' | '.join('---:' for _ in names) + ' |']
    for name, shares in profiles.items():
        lines.append(f'| {name} | ' + ' | '.join(f'{shares.get(n, 0):.0f}' for n in names) + ' |')
    print('\n'.join(lines))


def cmd_lazy_pair(args):
    """Eager and lazy Offscript interleaved on the same core, workload by workload (each repetition runs both,
    in a rotating order): the cycle and wall differences of two scoreboards measured at different times are
    dominated by the host's load, these are not. Prints lazy over eager per workload and per group."""
    exe = Path(args.offscript).resolve()
    workloads = load_workloads(args.workloads or None)
    cpus = [int(c) for c in args.cpus.split(',')] if args.cpus != 'auto' else pick_cpus(max(args.jobs, 1))
    eager, lazy = Offscript(exe), Offscript(exe)
    eager.lazy, lazy.lazy, lazy.name = False, True, 'offscript-lazy'
    options = argparse.Namespace(iterations=None, quick=False, timeout_scale=1.0, compile_reps=1, heavy_seconds=15,
                                 base_reps=3, base_perf_reps=2, reps=args.reps)
    eager.warm(cpus[0])
    free = queue.Queue()
    for cpu in cpus:
        free.put(cpu)

    def job(workload):
        cpu = free.get()
        try:
            try:
                return workload, measure_workload(workload, [eager, lazy], cpu, options, WORK / 'scripts-pair')
            except Exception as error:
                return workload, {e.name: {'status': 'harness-error', 'error': repr(error)} for e in (eager, lazy)}
        finally:
            free.put(cpu)

    document = {'recorded_utc': datetime.now(timezone.utc).isoformat(), 'git': git_describe(), 'cpus': cpus,
                'loadavg_start': load_average(), 'offscript_sha256': sha256_file(exe), 'workloads': {}}
    rows, groups = [], collections.defaultdict(lambda: collections.defaultdict(list))
    with ThreadPoolExecutor(max(1, min(args.jobs, len(cpus)))) as pool:
        for future in [pool.submit(job, w) for w in workloads]:
            workload, results = future.result()
            document['workloads'][workload.id] = dict(results, group=workload.group)
            e, l = results.get('offscript', {}), results.get('offscript-lazy', {})
            if e.get('status') != 'ok' or l.get('status') != 'ok':
                print(f'{workload.id:30s} eager {e.get("status")} lazy {l.get("status")}', flush=True)
                continue
            line = {}
            for kind in ('instructions', 'cycles'):
                line[kind] = l['exec'][f'{kind}_per_iter'] / e['exec'][f'{kind}_per_iter']
            line['wall'] = l['exec']['per_iter_ms'] / e['exec']['per_iter_ms']
            line['rss'] = l['exec']['rss_mib'] / e['exec']['rss_mib']
            rows.append([workload.id, workload.group] + [f'{line[k]:.3f}' for k in ('instructions', 'cycles', 'wall', 'rss')])
            for k, v in line.items():
                groups[workload.group][k].append(v)
                groups['all'][k].append(v)
            print(rows[-1], flush=True)
            document['loadavg_end'] = load_average()
    summary = []
    for group, values in groups.items():
        summary.append([group, len(values['cycles'])] + [f'{math.exp(sum(map(math.log, values[k])) / len(values[k])):.3f}'
                                                         for k in ('instructions', 'cycles', 'wall', 'rss')])
    print('\n### Lazy over eager, interleaved on one core (geometric means)\n')
    print(table(['group', 'workloads', 'instructions', 'cycles', 'wall', 'peak RSS'], summary) + '\n')
    print(table(['workload', 'group', 'instructions', 'cycles', 'wall', 'peak RSS'], rows))
    if args.output:
        Path(args.output).write_text(json.dumps(document, indent=1) + '\n')


def cmd_cold(args):
    """Re-measure Wasmtime's cold compile of each Offscript unit in a recording, `--reps` times with the
    unit's cached native code removed each time (median), for recordings whose single cold run was disturbed."""
    path = Path(args.file)
    document = json.loads(path.read_text())
    engine = Offscript(args.offscript)
    cpu = args.cpu if args.cpu != 'auto' else pick_cpus(1)[0]
    for name, entry in document['workloads'].items():
        result = entry.get('offscript')
        if not result or 'compile' not in result or result['compile'].get('cpu_s') is None:
            continue
        if args.workloads and name not in args.workloads:
            continue
        unit = WORK / 'scripts' / f'{name}-offscript' / f'{name}.0.unit.wasm'
        if not unit.exists():
            continue
        reps = 1 if result['compile']['cpu_s'] > args.heavy_seconds else args.reps
        samples = [engine.cold_run(unit, cpu, 1800, True) for _ in range(reps)]
        samples = [s for s in samples if s and s.get('ok') and s.get('wasmtime_ms') is not None]
        if not samples:
            continue
        for key in ('wasmtime_ms', 'wasmtime_peak_mib', 'native_bytes', 'cold_rss_mib', 'cold_wall_s'):
            result['compile'][key] = median([s[key] for s in samples if s.get(key) is not None])
            if key in ('wasmtime_ms', 'wasmtime_peak_mib', 'native_bytes'):
                result.setdefault('startup', {})[key] = result['compile'][key]
        result['compile']['cold_samples'] = len(samples)
        print(f'{name:30} Wasmtime cold {result["compile"]["wasmtime_ms"]:9.1f} ms over {len(samples)} runs, '
              f'spread {spread([s["wasmtime_ms"] for s in samples]):.0%}', flush=True)
        path.write_text(json.dumps(document, indent=1) + '\n')


def cmd_rank(args):
    """Offscript's losses against the comparison set (QuickJS-NG, Hermes, V8 jitless), largest first.

    The ratio that ranks a row is Offscript's value over the best (smallest) value among the
    references that ran the workload."""
    document = load_results(args.files)
    refs = [r for r in REFERENCES if any(r in w for w in document['workloads'].values())]
    floor = document['workloads'].get('floor-empty', {})

    def start(r):
        base = ok_result(floor, r['engine'])
        def value(x):
            return x['startup'].get('cached_start_ms') or x['startup']['wall_ms']
        return value(r) - (value(base) if base else 0)

    def extract(kind, r):
        if kind == 'time/iter':
            return None if r.get('run_once') else r['exec']['per_iter_ms']
        if kind == 'cycles/iter':
            return None if r.get('run_once') else r['exec'].get('cycles_per_iter')
        if kind == 'instr/iter':
            return None if r.get('run_once') else r['exec'].get('instructions_per_iter')
        if kind == 'peak RSS':
            return r['exec']['rss_mib']
        if kind == 'start-up':
            return max(start(r), 0.1)
        return None

    groups = [('Execution instructions per iteration (primary)', 'instr/iter', 'instr'),
              ('Execution cycles per iteration', 'cycles/iter', 'cycles'),
              ('Execution wall time per iteration (loaded host)', 'time/iter', 'ms'),
              ('Peak RSS while executing', 'peak RSS', 'MiB')]
    for title, kind, unit in groups:
        rows = []
        for name, entry in document['workloads'].items():
            f = ok_result(entry, 'offscript')
            if not f:
                continue
            fv = extract(kind, f)
            values = {}
            for ref in refs:
                r = ok_result(entry, ref)
                v = extract(kind, r) if r else None
                if v:
                    values[ref] = v
            if not fv or not values:
                continue
            best = min(values, key=values.get)
            rows.append((fv / values[best], name, fv, best, {ref: fv / v for ref, v in values.items()}))
        rows.sort(reverse=True)
        print(f'### {title}: Offscript over the best of {", ".join(SHORT[r] for r in refs)}\n')
        lines = ['| ratio | workload | Offscript | best | ' + ' | '.join(f'vs {SHORT[r]}' for r in refs) + ' |',
                 '| ---: | --- | ---: | --- | ' + ' | '.join('---:' for _ in refs) + ' |']
        for ratio_, name, fv, best, per in rows[:args.top]:
            shown = f'{fv / 1e9:.2f} G' if unit in ('instr', 'cycles') else f'{fv:,.1f} {unit}'
            lines.append(f'| {ratio_:.2f}x | {name} | {shown} | {SHORT[best]} | '
                         + ' | '.join(fmt_x(per.get(r)) for r in refs) + ' |')
        print('\n'.join(lines) + '\n')

    # Ahead of time: Offscript's compile (plus Wasmtime's compile of the unit) against hermesc.
    aot = []
    for name, entry in document['workloads'].items():
        f, h = entry.get('offscript'), entry.get('hermes')
        if not f or not h or 'compile' not in f or 'compile' not in h or f['compile'].get('cpu_s') is None \
                or h['compile'].get('cpu_s') is None:
            continue
        fs = f.get('startup', {})
        aot.append((name, f['compile']['cpu_s'], f['compile']['cpu_s'] + (fs.get('wasmtime_ms') or 0) / 1000,
                    h['compile']['cpu_s'], f['compile']['process_peak_mib'],
                    max(f['compile']['process_peak_mib'], fs.get('wasmtime_peak_mib') or 0), h['compile']['process_peak_mib'],
                    f['compile'].get('artifact_bytes'), fs.get('native_bytes'), h['compile']['artifact_bytes']))
    aot.sort(key=lambda r: -r[2])
    print('### Ahead-of-time compile, largest first: Offscript (compile + Wasmtime compile of the unit) against hermesc\n')
    lines = ['| ratio (time) | workload | Offscript compile s | + Wasmtime s | hermesc s | Offscript peak MiB | with Wasmtime | hermesc MiB | unit Wasm | native code | .hbc |',
             '| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |']
    for name, fc, ft, hc, fm, fmw, hm, wasm, native, hbc in aot[:args.top]:
        lines.append(f'| {ft / max(hc, 1e-3):,.0f}x | {name} | {fc:.2f} | {ft:.2f} | {hc:.3f} | {fm:,.0f} | {fmw:,.0f} | {hm:,.0f} | '
                     f'{(wasm or 0) / 1e6:.2f} MB | {(native or 0) / 1e6:.2f} MB | {hbc / 1e6:.2f} MB |')
    print('\n'.join(lines) + '\n')


def cmd_compare(args):
    """Offscript's change between two scoreboards, per workload (negative is better)."""
    old, new = load_results([args.old]), load_results([args.new])
    rows, ratios = [], collections.defaultdict(list)
    for name, entry in sorted(new['workloads'].items()):
        o, n = old['workloads'].get(name, {}).get('offscript'), entry.get('offscript')
        if not o or not n or o.get('status') != 'ok' or n.get('status') != 'ok':
            continue
        def get(result, *path):
            for key in path:
                result = result.get(key) if isinstance(result, dict) else None
            return result
        def change(*path, scale=1):
            a, b = get(o, *path), get(n, *path)
            if not a or not b:
                return '-'
            ratios[path].append(b / a)
            return f'{b / a - 1:+.1%}'
        cold = get(n, 'compile', 'cold_rss_mib')
        rows.append([name, change('exec', 'instructions_per_iter'), change('exec', 'cycles_per_iter'), change('exec', 'per_iter_ms'),
                     change('exec', 'rss_mib'),
                     f'{cold / get(o, "exec", "rss_mib") - 1:+.1%}' if cold and get(o, 'exec', 'rss_mib') else '-',
                     change('compile', 'instructions'), change('compile', 'process_peak_mib'),
                     change('startup', 'wasmtime_ms'), change('startup', 'native_bytes'), change('startup', 'cached_start_ms')])
    summary = ['geomean'] + [f'{math.exp(sum(map(math.log, ratios[path])) / len(ratios[path])) - 1:+.1%}' if ratios.get(path) else '-'
                             for path in (('exec', 'instructions_per_iter'), ('exec', 'cycles_per_iter'), ('exec', 'per_iter_ms'),
                                          ('exec', 'rss_mib'))] + ['-'] + [
        f'{math.exp(sum(map(math.log, ratios[path])) / len(ratios[path])) - 1:+.1%}' if ratios.get(path) else '-'
        for path in (('compile', 'instructions'), ('compile', 'process_peak_mib'), ('startup', 'wasmtime_ms'),
                     ('startup', 'native_bytes'), ('startup', 'cached_start_ms'))]
    print(table(['workload', 'instructions/iter', 'cycles/iter', 'wall/iter (noisy)', 'peak RSS', 'cold peak RSS vs old peak RSS',
                 'compile instructions', 'compiler peak', 'Wasmtime compile ms', 'native code bytes', 'cached start ms'], rows + [summary]))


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
            dso, symbol = match.group(2).strip(), short_symbol(match.group(3))
            if re.match(r'(runtime|unit)-v\d+|runtime-engine', dso):
                # native code mapped from the CLI's cache: Wasm functions named wasm[0]::function[N]::name
                dso = '[JIT] mapped'
                symbol = re.sub(r'^wasm\[0\]::function\[\d+\]::', '', symbol)
            rows.append((float(match.group(1)), dso, symbol))
    return rows


def cmd_profile(args):
    """perf record of the execution of a Offscript unit (sampling starts when the
    unit has been compiled and instantiated), with Wasm function names from a perf map."""
    workload = load_workloads([args.workload])[0]
    sources = fetch_workload(workload) if workload.fetch_items() else WORK / 'src' / workload.id
    directory = WORK / 'profile'
    directory.mkdir(parents=True, exist_ok=True)
    iterations = args.iterations if args.iterations is not None else workload.iterations
    script = directory / f'{workload.id}.js'
    script.write_text(assemble(workload, iterations, sources))
    offscript = Offscript(args.offscript)
    unit, record = offscript.prepare(script, directory, args.cpu, args.timeout)
    if unit is None:
        sys.exit(f'compile failed: {record["error"]}')
    env = offscript.env()
    env['OFFSCRIPT_PERF_MAP'] = '1'
    data = directory / f'{workload.id}.perf.data'
    control, ack = directory / 'perf.ctl', directory / 'perf.ack'
    for fifo in (control, ack):
        fifo.unlink(missing_ok=True)
        os.mkfifo(fifo)
    ack_fd = os.open(ack, os.O_RDONLY | os.O_NONBLOCK)
    command = ['perf', 'record', '-F', str(args.frequency), '-D', '-1', '--control', f'fifo:{control},{ack}',
               '-o', str(data), '--', str(offscript.executable), 'run', str(unit)]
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
    p.add_argument('--skip-qjs', action='store_true',
                   help='fetch Node, Deno and Hermes without building the Bowser QuickJS-NG reference')
    p.set_defaults(func=cmd_tools)
    sub.add_parser('sources').set_defaults(func=cmd_sources)
    p = sub.add_parser('fetch')
    p.add_argument('workloads', nargs='*')
    p.set_defaults(func=cmd_fetch)

    def common(p):
        p.add_argument('--offscript', default=str(DEFAULT_OFFSCRIPT), help='the offscript executable (release build when present)')
        p.add_argument('--offscript-t262', default=str(T262_OFFSCRIPT), help='the test262-profile build, for the offscript-t262 engine')
        p.add_argument('--engines', default=DEFAULT_ENGINES, help=f'any of {",".join(ENGINES)}')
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
    p.add_argument('--reps', type=int, default=5, help='N-iteration runs per workload and engine, engines interleaved '
                   '(a slow Offscript unit, whose Wasmtime compile each run repeats, gets at most 3)')
    p.add_argument('--base-reps', type=int, default=5, help='0-iteration runs for wall time (no perf)')
    p.add_argument('--base-perf-reps', type=int, default=2, help='0-iteration runs under perf stat, for instructions')
    p.add_argument('--compile-reps', type=int, default=3, help='Offscript compiles')
    p.add_argument('--heavy-seconds', type=float, default=15, help='a compile above this many CPU seconds is measured once')
    p.add_argument('--iterations', type=int, help='override every workload\'s iteration count')
    p.add_argument('--quick', action='store_true', help='use iterations_quick where a workload has it')
    p.add_argument('--timeout-scale', type=float, default=1.0)
    p.add_argument('--output')
    p.add_argument('--label')
    p.add_argument('--merge', action='store_true', help='add to an existing output file')
    p.add_argument('--references', default=str(DEFAULT_REFERENCES),
                   help='recorded scoreboard to take the reference engines (qjs, v8-jitless, hermes) from, '
                        'unless they are measured; refused if a workload or an engine binary differs; "none" to skip')
    p.add_argument('--force-references', action='store_true', help='merge references although a hash differs')
    p.add_argument('--lazy', action='store_true', help='Offscript compiles lazily (`run --lazy`; use a fresh BENCH_OFFSCRIPT_CACHE)')
    common(p)
    p.set_defaults(func=cmd_run, engines='offscript')
    p = sub.add_parser('report')
    p.add_argument('files', nargs='+')
    p.set_defaults(func=cmd_report)
    p = sub.add_parser('compile-phases', help='per-phase compile time of Offscript for workloads')
    p.add_argument('workloads', nargs='*')
    p.add_argument('--cpu', default='auto')
    p.add_argument('--offscript', default=str(DEFAULT_OFFSCRIPT))
    p.set_defaults(func=cmd_compile_phases)
    p = sub.add_parser('backfill-hashes', help='add workload and engine hashes to a recording that lacks them')
    p.add_argument('file')
    p.add_argument('--offscript', default=str(DEFAULT_OFFSCRIPT))
    p.add_argument('--offscript-t262', default=str(T262_OFFSCRIPT))
    p.add_argument('--engines', default=','.join(ENGINES))
    p.set_defaults(func=cmd_backfill_hashes)
    p = sub.add_parser('page', help='phase breakdown of a cached visit to the YouTube watch page (Offscript only)')
    p.add_argument('--offscript', default=str(DEFAULT_OFFSCRIPT))
    p.add_argument('--cpu', default='auto')
    p.add_argument('--reps', type=int, default=5)
    p.add_argument('--profile', action='store_true', help='also perf-record one warm run per event and split the samples')
    p.add_argument('--families', help='write the Wasm samples of a warm full-page run by family of runtime functions '
                   'to this file (page.families.json, for `effects`)')
    p.add_argument('--lazy', action='store_true', help='instead: the page\'s scripts as one script (page-youtube-base, '
                   'page-youtube-all), eager against `run --lazy`')
    p.add_argument('--output')
    p.set_defaults(func=cmd_page)
    p = sub.add_parser('effects', help='losses ordered by (share of real code\'s cycles) x (what matching the references would save)')
    p.add_argument('--profiles', required=True, help='directory of `bench.py profile` outputs (NAME.md) and page.families.json')
    p.add_argument('--results', required=True)
    p.add_argument('--metric', choices=('cycles', 'instructions'), default='cycles',
                   help='the loss ratio: cycles (noisy across hosts and load) or instructions (exact, overstates a loss by '
                        'Offscript\'s higher IPC)')
    p.set_defaults(func=cmd_effects)
    p = sub.add_parser('lazy-pair', help='eager and lazy Offscript interleaved on one core: lazy over eager per workload and group')
    p.add_argument('workloads', nargs='*')
    p.add_argument('--offscript', default=str(DEFAULT_OFFSCRIPT))
    p.add_argument('--cpus', default='auto')
    p.add_argument('--jobs', type=int, default=1)
    p.add_argument('--reps', type=int, default=5)
    p.add_argument('--output')
    p.set_defaults(func=cmd_lazy_pair)
    p = sub.add_parser('cold', help='re-measure the cold Wasmtime compile of the units in a recording')
    p.add_argument('file')
    p.add_argument('--offscript', default=str(DEFAULT_OFFSCRIPT))
    p.add_argument('--cpu', default='auto')
    p.add_argument('--reps', type=int, default=3)
    p.add_argument('--heavy-seconds', type=float, default=15)
    p.add_argument('workloads', nargs='*', help='only these workloads')
    p.set_defaults(func=cmd_cold)
    p = sub.add_parser('rank')
    p.add_argument('files', nargs='+')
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
