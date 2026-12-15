#!/usr/bin/env python3
"""Fixed-work runtime iteration. All generated inputs, caches and profiles stay in target/."""
import argparse
import bisect
import collections
import fcntl
from concurrent.futures import ThreadPoolExecutor
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import queue
import re
import statistics
import struct
import subprocess
import time

ROOT = Path(__file__).resolve().parent.parent
# Shared bench inputs, probes and tools; override with $OFFSCRIPT_AGENT_ROOT.
AGENT_ROOT = Path(os.environ.get('OFFSCRIPT_AGENT_ROOT') or '/data/ferro-agents')
WORK = ROOT / 'target/runtime-loop-work'
PERIOD = 997  # requested sampling frequency; each sample carries its actual period
RUNTIME_TARGET = 'native'
RUNTIME_LOADING = 'private-workload-v1'


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def run(command, directory, stem, env, timeout=300):
    with (directory / (stem + '.stdout')).open('w') as out, (directory / (stem + '.stderr')).open('w') as err:
        subprocess.run([str(x) for x in command], env=env, stdout=out, stderr=err,
                       check=True, timeout=timeout, cwd=ROOT)


def native_stats(directory):
    """Inspect serialized code read-only: objcopy without an output rewrites ELF."""
    package = directory / 'precompiled'
    indices = list(package.glob('*.json'))
    images = list(package.glob('*.wasm'))
    if not indices or not images:  # Old main primes a private native cache.
        return {}
    raw = min(images, key=lambda p: len(p.name))
    index = json.loads(indices[0].read_text())
    key = next(k for k in index if k.startswith(raw.stem + '-'))
    image = package / index[key][0]
    with image.open('rb') as binary:
        header = binary.read(64)
        if header[:6] != b'\x7fELF\x02\x01':
            raise ValueError('Expected little-endian ELF64 native image')
        offset = struct.unpack_from('<Q', header, 40)[0]
        stride, count, strings = struct.unpack_from('<HHH', header, 58)
        binary.seek(offset)
        sections = [struct.unpack('<IIQQQQIIQQ', binary.read(stride)) for _ in range(count)]
        binary.seek(sections[strings][4])
        names = binary.read(sections[strings][5])
        section = next(s for s in sections if names[s[0]:].split(b'\0', 1)[0] == b'.text')
        if section[4] % 4096:
            raise ValueError('Serialized native text lost its page alignment')
        binary.seek(section[4])
        digest = hashlib.sha256()
        remaining = section[5]
        while remaining:
            block = binary.read(min(remaining, 1 << 20))
            if not block:
                raise ValueError('Truncated native text')
            digest.update(block)
            remaining -= len(block)
    with raw.open('rb') as wasm:
        raw_digest = hashlib.file_digest(wasm, 'sha256').hexdigest()
    return dict(text_bytes=section[5], text_sha256=digest.hexdigest(),
                cwasm_bytes=image.stat().st_size, wasm_bytes=raw.stat().st_size,
                wasm_sha256=raw_digest)


def inputs(args):
    directory = WORK / 'inputs'
    directory.mkdir(parents=True, exist_ok=True)
    gate = load('runtime_gate', ROOT / 'scripts/perf-gate.py')
    result = {}
    for source in sorted(args.zoo.glob('*.js')):
        if source.stem == 'seed':
            continue
        if args.bench_workloads and source.stem not in gate.ITERATIONS:
            continue
        target = directory / source.name
        target.write_text(gate.driver(source.read_text(), gate.ITERATIONS.get(source.stem, 1)))
        result[source.stem] = target
    args.bench_iterations = {}
    if args.bench_workloads:
        bench = load('runtime_bench_inputs', ROOT / 'scripts/bench.py')
        bench.WORK = WORK / 'bench-workloads'
        for workload in bench.load_workloads(args.bench_workloads.split(',')):
            sources = bench.fetch_workload(workload)
            args.bench_iterations[workload.id] = workload.iterations
            for count in (0, workload.iterations):
                source = bench.assemble(workload, count, sources)
                driver = (bench.DRIVER_ASYNC if workload.is_async else bench.DRIVER_SYNC)
                driver = driver.replace('__BENCH_ITERATIONS__', str(count))
                if not source.endswith(driver):
                    raise ValueError('Benchmark driver changed; cannot form fixed-work input')
                # Keep the library/setup and fixed work, with deterministic
                # digest output so counted and uninstrumented runs can agree.
                wait = 'await ' if workload.is_async else ''
                fixed = ('var B=__bench; if(typeof B.setup==="function") '
                         + wait + 'B.setup(); '
                         + f'var value; for(var i=0;i<{count};i++) value={wait}B.run(); '
                         + (f'print(typeof B.check==="function" ? {wait}B.check(value) : String(value));'
                            if count else 'print("setup");'))
                if workload.is_async:
                    fixed = '(async function(){' + fixed + '})().catch(function(e){throw e;});'
                else:
                    fixed = '(function(){' + fixed + '})();'
                name = workload.id + ('-setup' if count == 0 else '')
                target = directory / (name + '.js')
                target.write_text(source[:-len(driver)] + fixed + '\n')
                result[name] = target
        startup = directory / 'startup.js'
        startup.write_text('print(0);\n')
        result['startup'] = startup
        if args.filter:
            names = set(args.filter.split(','))
            if missing := names - result.keys():
                raise ValueError(f'Unknown workloads: {sorted(missing)}')
            result = {k: v for k, v in result.items() if k in names}
        return result
    plb = load('runtime_plb', ROOT / 'scripts/plb-compare.py')
    for name, filename, count in [('binarytrees', '1.js', '10'), ('nbody', '6.js', '10000'),
                                  ('spectral-norm', '7-erased.js', '100')]:
        path, _, error = plb.prepare(args.plb, name, filename, count, directory / name)
        if error:
            raise RuntimeError(error)
        result['plb-' + name] = path
    page = directory / 'page.js'
    parts = [AGENT_ROOT / 'bench/youtube/dom-shim.js',
             AGENT_ROOT / 'bench/youtube/base.js',
             ROOT / 'bench/workloads/page-youtube-base/bench.js']
    page.write_text('\n'.join(p.read_text() for p in parts) + '\nprint(__bench.check());\n')
    result['page'] = page
    startup = directory / 'startup.js'
    startup.write_text('print(0);\n')
    result['startup'] = startup
    if args.bench:
        bench = load('runtime_bench', ROOT / 'scripts/bench.py')
        for workload in bench.load_workloads(args.bench.split(',')):
            target = directory / (workload.id + '.js')
            target.write_text(bench.assemble(workload, workload.iterations))
            result[workload.id] = target
    if args.filter:
        names = set(args.filter.split(','))
        missing = names - result.keys()
        if missing:
            raise ValueError(f'Unknown workloads: {sorted(missing)}')
        result = {k: v for k, v in result.items() if k in names}
    return result


def symbolize(directory, env):
    maps = {}
    for path in directory.glob('perf-*.map'):
        rows = []
        for line in path.read_text().splitlines():
            address, length, name = line.split(' ', 2)
            rows.append((int(address, 16), int(length, 16), name))
        rows.sort()
        maps[int(path.stem[5:])] = ([r[0] for r in rows], rows)
    guest = collections.Counter()
    host = collections.Counter()
    with subprocess.Popen(['perf', 'script', '-i', str(directory / 'perf.data'),
                           '-F', 'pid,ip,period,sym'], env=env, text=True,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as process:
        for line in process.stdout:
            fields = line.split(None, 3)
            if len(fields) != 4:
                continue
            # perf prints fields in its canonical order, independent of -F order.
            pid, period, address, symbol = fields
            address = int(address, 16)
            starts, rows = maps.get(int(pid), ([], []))
            index = bisect.bisect_right(starts, address) - 1
            if index >= 0 and address < rows[index][0] + rows[index][1]:
                guest[rows[index][2]] += int(period)
            else:
                host[symbol.rstrip()] += int(period)
        if process.wait():
            raise RuntimeError('perf script failed')
    (directory / 'symbols.json').write_text(json.dumps({'guest': guest, 'host': host}, indent=1) + '\n')
    return guest, host


def measure(cli, label, sources, args, host_profile):
    directory = WORK / label
    directory.mkdir(parents=True, exist_ok=True)
    source_cli = str(cli)
    with cli.open('rb') as binary:
        digest = hashlib.file_digest(binary, 'sha256').hexdigest()
    snapshot = directory / 'offscript'
    if not snapshot.exists():
        # COW snapshots stay immutable even when the linker rewrites its output.
        # Hard links would expose mapped benchmark processes to those writes.
        subprocess.run(['cp', '--reflink=auto', str(cli), str(snapshot)], check=True)
        snapshot.chmod(0o755)
    with snapshot.open('rb') as binary:
        snapshot_digest = hashlib.file_digest(binary, 'sha256').hexdigest()
    if snapshot_digest != digest:
        raise ValueError(f'{label}: binary changed; choose a new --label')
    cli = snapshot
    env = {k: v for k, v in os.environ.items() if not k.startswith('OFFSCRIPT_')}
    env.update(TMPDIR=str(WORK / 'tmp'), OFFSCRIPT_COMPILER_THREADS='1', RAYON_NUM_THREADS='1',
               XDG_CACHE_HOME=str(directory / 'xdg'), XDG_CONFIG_HOME=str(directory / 'config'),
               OFFSCRIPT_CACHE_DIR=str(directory / 'cache'))
    precompiled = directory / 'precompiled'
    ready = directory / ('runtime-target-' + RUNTIME_TARGET + '-' + RUNTIME_LOADING)
    if (directory / 'binary.sha256').exists() and precompiled.exists() and not ready.exists():
        raise ValueError(f'{label}: old runtime loading configuration; choose a new --label')
    if not (directory / 'binary.sha256').exists() or (directory / 'binary.sha256').read_text() != digest:
        if precompiled.exists():
            raise ValueError(f'{label}: binary changed; choose a new --label')
        try:
            run([cli, 'precompile', '--out', precompiled, '--config', 'cli', '--target', RUNTIME_TARGET],
                directory, 'precompile', env, 600)
        except subprocess.CalledProcessError:
            if 'unknown command precompile' not in (directory / 'precompile.stderr').read_text():
                raise
            # Older frozen probes predate the optional distribution command.
            pass
        # Use the same private-cache loading path for old and current CLIs.
        # The distribution above is for code inspection, not an alternate
        # measured configuration that forces runtime metadata to be decoded.
        run([cli, 'run', WORK / 'inputs/startup.js'], directory, 'runtime-prime', env, 600)
        (directory / 'binary.sha256').write_text(digest)
        ready.touch()
    cpus = queue.Queue()
    for cpu in args.cpus.split(','):
        cpus.put(cpu)

    def one(item):
        name, source = item
        cpu = cpus.get()
        work = directory / name
        work.mkdir(exist_ok=True)
        saved = work / 'result.json'
        if saved.exists():
            row = json.loads(saved.read_text())
            if (row.get('period') == PERIOD and row.get('runtime_target') == RUNTIME_TARGET
                    and row.get('runtime_loading') == RUNTIME_LOADING
                    and len(row.get('counts', [])) >= args.reps
                    and (args.no_profile or row.get('profiled') or row.get('guest'))
                    and row.get('source_sha256') == hashlib.sha256(source.read_bytes()).hexdigest()):
                cpus.put(cpu)
                return name, row
        # Keep cache/priming state independent across workloads and profiling.
        # Copy only the ready runtime; runtime and unit preparation stay untimed.
        local = dict(env, OFFSCRIPT_CACHE_DIR=str(work / 'cache'),
                     XDG_CACHE_HOME=str(work / 'xdg'), XDG_CONFIG_HOME=str(work / 'config'))
        command = [cli, 'run', *(['--tiered'] if name == 'page' else []), source]
        try:
            runtime_cache = work / 'cache/runtimes'
            runtime_cache.mkdir(parents=True, exist_ok=True, mode=0o700)
            for runtime_source in (directory / 'cache/runtimes').glob('runtime-*'):
                target = runtime_cache / runtime_source.name
                if runtime_source.is_file() and not target.exists():
                    subprocess.run(['cp', '--reflink=auto', str(runtime_source), str(target)], check=True)
                    target.chmod(0o600)
            # Untimed runtime preparation above; prime script/native units too.
            run(['taskset', '-c', cpu, *command], work, 'prime', local, args.timeout)
            counts = []
            for rep in range(args.reps):
                stat = work / f'stat-{rep}.csv'
                run(['taskset', '-c', cpu, 'perf', 'stat', '-x,', '-e', 'instructions:u,page-faults',
                     '-o', stat, '--', *command], work, f'count-{rep}', local, args.timeout)
                row = {}
                for line in stat.read_text().splitlines():
                    fields = line.split(',')
                    if len(fields) > 2 and fields[0].isdigit():
                        row[fields[2]] = int(fields[0])
                if 'instructions:u' not in row:
                    raise RuntimeError(f'No instruction counter: {stat}')
                counts.append(row)
            guest, host = {}, {}
            if not args.no_profile:
                profile_cache = work / 'profile-cache'
                profile_cache.mkdir(exist_ok=True)
                subprocess.run(['cp', '--reflink=auto', '-a', str(work / 'cache') + '/.',
                                str(profile_cache)], check=True)
                profile_env = dict(local, OFFSCRIPT_CACHE_DIR=str(profile_cache),
                                   OFFSCRIPT_PERF_MAP='1', OFFSCRIPT_PROFILE_DIR=str(work),
                                   LD_PRELOAD=str(args.shim))
                run(['taskset', '-c', cpu, *command], work, 'profile-prime', profile_env, args.timeout)
                run(['taskset', '-c', cpu, 'perf', 'record', '--no-buildid-cache', '-m', '8',
                     '-e', 'instructions:u', '-F', str(PERIOD),
                     '-o', work / 'perf.data', '--', *command], work, 'profile', profile_env, args.timeout)
                guest, host = symbolize(work, local)
                if not guest and name != 'startup':
                    raise RuntimeError('No Wasm symbols resolved')
            row = dict(name=name, counts=counts, guest=guest, host=host, period=PERIOD, runtime_target=RUNTIME_TARGET,
                       runtime_loading=RUNTIME_LOADING,
                       profiled=not args.no_profile,
                       source_sha256=hashlib.sha256(source.read_bytes()).hexdigest())
            (work / 'result.json').write_text(json.dumps(row, indent=1) + '\n')
            print(f'{label} {name}: {counts[0]["instructions:u"] / 1e9:.4f}G process; '
                  f'{sum(guest.values()) / 1e9:.4f}G guest (sampled)', flush=True)
            return name, row
        except (subprocess.SubprocessError, RuntimeError, ValueError) as error:
            print(f'{label} {name}: FAILED {error}; see {work}', flush=True)
            return name, {'name': name, 'error': str(error)}
        finally:
            cpus.put(cpu)

    with ThreadPoolExecutor(max_workers=cpus.qsize()) as pool:
        rows = dict(pool.map(one, sources.items()))
    result = dict(cli=str(cli), source_cli=source_cli, host_profile=host_profile, binary_sha256=digest, workloads=rows,
                  bench_iterations=getattr(args, 'bench_iterations', {}), period=PERIOD,
                  runtime_target=RUNTIME_TARGET, runtime_loading=RUNTIME_LOADING, native=native_stats(directory))
    (directory / 'results.json').write_text(json.dumps(result, indent=1) + '\n')
    return result


def report(result, label, previous, baseline):
    def counter(row, event):
        return statistics.median(sample[event] for sample in row['counts'])

    def profile(data):
        if not data:
            return None
        if data.get('host_profile'):
            return data['host_profile']
        # Older receipts recorded the build output path before snapshotting.
        source = data.get('source_cli', '')
        for name in ('runtime-loop', 'release'):
            if f'/target/{name}/' in source:
                return name
        return None

    guest = collections.Counter()
    for row in result['workloads'].values():
        guest.update(row.get('guest', {}))
    runtime = set(re.findall(r'\bfn (\w+)\(', (ROOT / 'crates/wasm-runtime/src/wasm.rs').read_text()))
    runtime_counted = set(result.get('counted_runtime_helpers', []))
    helpers = {k: v for k, v in guest.items() if k in runtime or k in runtime_counted or k.startswith('fs_')
               and not k.startswith(('fs_scalar_body_', 'fs_local_'))}
    total = sum(guest.values())
    calls = result.get('helper_entries', {})
    count_failures = result.get('helper_entry_failures', {})
    coverage = ('Entry counts were not collected. ' if not calls else
                'Entry counts omit ' + ', '.join(count_failures) + '; every shown count is a lower bound. '
                if count_failures else 'Handwritten runtime entries are complete. ')
    lines = ['# Fixed-work guest profile: ' + label, '',
             'Self instructions are sampling estimates; entries come from a separate instrumented run '
             'when --counts-cli is supplied. ' + coverage + 'Generated helpers '
             'may also occur in dynamic units, so their counts are lower bounds (shown with >=). '
             'The counted runtime name list also includes JS prelude bodies. Instructions/entry divide native self '
             'samples by logical entries; inlining affects attribution. Whole-process perf stat is exact; '
             'its deltas require matching host build profiles.', '',
             '| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |',
             '| --- | ---: | ---: | ---: | ---: |']
    for name, count in sorted(helpers.items(), key=lambda x: -x[1])[:50]:
        entries = calls.get(name)
        complete = name in runtime and not count_failures
        entry_text = f'{"" if complete else ">="}{entries:,}' if entries is not None else 'N/A'
        per_entry = f'{"" if complete else "<="}{count / entries:,.1f}' if entries else 'N/A'
        lines.append(f'| {name} | {count / max(total, 1):.2%} | {count:,} | {entry_text} | {per_entry} |')
    matrix_start = len(lines)
    lines += ['', '| Workload | Process G | Previous | Main | Guest G (sampled) | Faults |',
              '| --- | ---: | ---: | ---: | ---: | ---: |']
    for name, row in result['workloads'].items():
        if 'error' in row:
            lines.append(f'| {name} | FAILED | | | | |')
            continue
        count = sum(row['guest'].values())
        def delta(other):
            old = other.get('workloads', {}).get(name, {}) if other else {}
            if 'counts' not in old:
                return 'N/A'
            if old.get('source_sha256') != row.get('source_sha256'):
                return 'N/A (input changed)'
            if profile(result) is None or profile(result) != profile(other):
                return 'N/A (host profile)'
            return f'{counter(row, "instructions:u") / counter(old, "instructions:u") - 1:+.2%}'
        stat = row['counts'][0]
        faults = next((event for event in ('page-faults:u', 'page-faults') if event in stat), None)
        lines.append(f'| {name} | {counter(row, "instructions:u") / 1e9:.4f} | {delta(previous)} | {delta(baseline)} | '
                     f'{count / 1e9:.4f} | {counter(row, faults) if faults else 0:,.0f} |')
    matrix_end = len(lines)
    if result.get('bench_iterations'):
        lines += ['', '| Target kernel | Instructions/iteration G | Previous | Main |',
                  '| --- | ---: | ---: | ---: |']
        for name, count in result['bench_iterations'].items():
            def kernel(data):
                rows = data.get('workloads', {}) if data else {}
                full, setup = rows.get(name, {}), rows.get(name + '-setup', {})
                if 'counts' not in full or 'counts' not in setup:
                    return None
                return (counter(full, 'instructions:u') - counter(setup, 'instructions:u')) / count
            value = kernel(result)
            if value is None:
                continue
            def change(other):
                old = kernel(other)
                if old is None or not other or profile(result) != profile(other):
                    return 'N/A'
                for key in (name, name + '-setup'):
                    if result['workloads'][key].get('source_sha256') != other['workloads'][key].get('source_sha256'):
                        return 'N/A (input changed)'
                return f'{value / old - 1:+.3%}'
            lines.append(f'| {name} | {value / 1e9:.6f} | {change(previous)} | {change(baseline)} |')
        matrix_end = len(lines)
    lines += ['', '| Helper | Previous | Main |', '| --- | ---: | ---: |']
    for name, count in sorted(helpers.items(), key=lambda x: -x[1])[:50]:
        def helper_delta(other):
            pairs = [(row, other.get('workloads', {}).get(workload, {}))
                     for workload, row in result['workloads'].items()] if other else []
            pairs = [(row, old) for row, old in pairs if row.get('source_sha256')
                     and row.get('source_sha256') == old.get('source_sha256')
                     and row.get('guest') and old.get('guest')]
            before = sum(old['guest'].get(name, 0) for _, old in pairs)
            after = sum(row['guest'].get(name, 0) for row, _ in pairs)
            return f'{after / before - 1:+.2%}' if before else 'N/A'
        lines.append(f'| {name} | {helper_delta(previous)} | {helper_delta(baseline)} |')
    text = '\n'.join(lines) + '\n'
    (WORK / label / 'report.md').write_text(text)
    if count_failures:
        print('Incomplete entry counts (all counts are lower bounds): ' + ', '.join(count_failures), flush=True)
    if result.get('native'):
        print('Runtime code:', json.dumps(result['native']), flush=True)
    print('\n'.join(lines[matrix_start:matrix_end]), flush=True)


def count_entries(probe, result, sources, args):
    """Count separately: never benchmark instrumented code or publish it to normal caches."""
    directory = WORK / args.label / 'entry-counts'
    directory.mkdir(exist_ok=True)
    env = {k: v for k, v in os.environ.items() if not k.startswith('OFFSCRIPT_')}
    env.update(TMPDIR=str(WORK / 'tmp'), OFFSCRIPT_COMPILER_THREADS='1', RAYON_NUM_THREADS='1',
               OFFSCRIPT_CACHE_DIR=str(directory / 'cache'),
               XDG_CACHE_HOME=str(directory / 'xdg'), XDG_CONFIG_HOME=str(directory / 'config'))
    probe = probe.resolve()
    digest = hashlib.sha256(probe.read_bytes()).hexdigest()
    snapshot = directory / ('probe-' + digest[:16])
    if not snapshot.exists():
        subprocess.run(['cp', '--reflink=auto', str(probe), str(snapshot)], check=True)
        snapshot.chmod(0o755)
    probe = snapshot
    ready = directory / 'binary.sha256'
    if not ready.exists() or ready.read_text() != digest:
        run([probe, 'prepare', directory], directory, 'prepare', env, 600)
        ready.write_text(digest)
    # Refuse to silently count a stale probe built before the helper edit.
    if hashlib.sha256((directory / 'original.wasm').read_bytes()).hexdigest() != result['native']['wasm_sha256']:
        raise ValueError('Count probe runtime differs from measured CLI; rebuild --count-probe')
    cpus = queue.Queue()
    for cpu in args.cpus.split(','):
        cpus.put(cpu)

    def one(item):
        name, source = item
        cpu = cpus.get()
        try:
            try:
                run(['taskset', '-c', cpu, probe, 'run', directory, source,
                     *(['tiered'] if name == 'page' else [])], directory, name, env, args.timeout)
            except subprocess.CalledProcessError:
                return name, None, (directory / (name + '.stderr')).read_text()[-2000:]
            row = json.loads((directory / (name + '.stdout')).read_text())
            expected = (WORK / args.label / name / 'count-0.stdout').read_text()
            if row['stdout'] != expected:
                raise ValueError(f'{name}: instrumented output differs from measured output')
            return name, row['entries'], None
        finally:
            cpus.put(cpu)

    entries = collections.Counter()
    failures = {}
    with ThreadPoolExecutor(max_workers=cpus.qsize()) as pool:
        for name, row, error in pool.map(one, sources.items()):
            if error:
                failures[name] = error
            else:
                entries.update(row)
    result['helper_entries'] = dict(entries)
    result['helper_entry_failures'] = failures
    result['counted_runtime_helpers'] = json.loads((directory / 'names.json').read_text())
    (WORK / args.label / 'results.json').write_text(json.dumps(result, indent=1) + '\n')


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--skip-build', action='store_true')
    p.add_argument('--release', action='store_true')
    p.add_argument('--cli', type=Path)
    p.add_argument('--baseline', type=Path, default=AGENT_ROOT / 'probes/ferroscript-main')
    p.add_argument('--label', default=time.strftime('%Y%m%d-%H%M%S'))
    p.add_argument('--previous', type=Path,
                   help='explicit results.json to compare, instead of the last completed loop')
    p.add_argument('--zoo', type=Path, default=AGENT_ROOT / 'agents/zoo-compare/target/zoo-compare/first/scripts')
    p.add_argument('--plb', type=Path, default=AGENT_ROOT / 'agents/plb/target/plb')
    p.add_argument('--cpus', default=','.join(map(str, range(20, 30))))
    p.add_argument('--filter')
    p.add_argument('--bench', help='also include named bench/workloads with their fixed iteration counts')
    p.add_argument('--bench-workloads',
                   help='comma-separated bench/workloads IDs; fixed work plus zero-iteration controls, Zoo gate set and startup')
    p.add_argument('--timeout', type=int, default=300)
    p.add_argument('--reps', type=int, default=1)
    p.add_argument('--no-profile', action='store_true')
    p.add_argument('--counts-cli', type=Path,
                   help='runtime_helper_counts example built from the same source as --cli')
    p.add_argument('--allow-partial-counts', action='store_true',
                   help='report entry lower bounds if the diagnostic host cannot run a workload')
    args = p.parse_args()
    if args.cli is None:
        args.cli = ROOT / ('target/release/offscript' if args.release else 'target/runtime-loop/offscript')
    WORK.mkdir(exist_ok=True)
    (WORK / 'tmp').mkdir(exist_ok=True)
    source = ROOT / 'scripts/runtime-perf-map.c'
    args.shim = WORK / ('perf-map-' + hashlib.sha256(source.read_bytes()).hexdigest()[:16] + '.so')
    if not args.shim.exists():
        # Never truncate a library another matrix process may have mapped.
        staging = WORK / 'tmp' / f'perf-map-{os.getpid()}.so'
        subprocess.run(['cc', '-shared', '-fPIC', '-O2', '-o', str(staging), str(source), '-ldl'],
                       env=dict(os.environ, TMPDIR=str(WORK / 'tmp')), check=True)
        staging.replace(args.shim)
    sources = inputs(args)
    args.baseline = args.baseline.resolve()
    with args.baseline.open('rb') as binary:
        baseline_digest = hashlib.file_digest(binary, 'sha256').hexdigest()[:16]
    baseline_label = 'main-workload-' + baseline_digest
    if args.bench_workloads:
        # Keep immutable legacy and other target-set receipts independent.
        fingerprint = hashlib.sha256()
        for name, path in sorted(sources.items()):
            fingerprint.update(name.encode())
            fingerprint.update(hashlib.sha256(path.read_bytes()).digest())
        baseline_label += '-bench-' + fingerprint.hexdigest()[:12]
    baseline_path = WORK / baseline_label / 'results.json'
    with (WORK / (baseline_label + '.lock')).open('a') as baseline_lock:
        fcntl.flock(baseline_lock, fcntl.LOCK_EX)
        baseline = json.loads(baseline_path.read_text()) if baseline_path.exists() else None
        if (baseline is None or baseline.get('period') != PERIOD
                or baseline.get('runtime_loading') != RUNTIME_LOADING
                or any(n not in baseline['workloads'] or 'error' in baseline['workloads'][n]
                       or baseline['workloads'][n].get('source_sha256') != hashlib.sha256(p.read_bytes()).hexdigest()
                       for n, p in sources.items())):
            baseline = measure(args.baseline, baseline_label, sources, args, 'release')
    baseline['host_profile'] = 'release'  # Frozen main is a release probe.
    previous_path = WORK / 'latest.json'
    comparison_path = args.previous or previous_path
    previous = json.loads(comparison_path.read_text()) if comparison_path.exists() else None
    if args.previous and previous is None:
        p.error(f'previous receipt does not exist: {args.previous}')
    if previous and (previous.get('period') != PERIOD or previous.get('runtime_target') != RUNTIME_TARGET
                     or previous.get('runtime_loading') != RUNTIME_LOADING):
        previous = None
    result = measure(args.cli.resolve(), args.label, sources, args,
                     'release' if args.release else 'runtime-loop')
    for name in args.bench_iterations:
        for key in (name, name + '-setup'):
            row = result['workloads'].get(key, {})
            old = baseline['workloads'].get(key, {})
            if (row.get('source_sha256') and row.get('source_sha256') == old.get('source_sha256')
                    and 'error' not in row and 'error' not in old):
                output = (WORK / args.label / key / 'prime.stdout').read_bytes()
                expected = (WORK / baseline_label / key / 'prime.stdout').read_bytes()
                if not output or output != expected:
                    raise ValueError(f'{key}: fixed-work digest differs from main')
    result['baseline_binary_sha256'] = baseline['binary_sha256']
    (WORK / args.label / 'results.json').write_text(json.dumps(result, indent=1) + '\n')
    if args.counts_cli and not any('error' in r for r in result['workloads'].values()):
        count_entries(args.counts_cli, result, sources, args)
    report(result, args.label, previous, baseline)
    if result.get('helper_entry_failures') and not args.allow_partial_counts:
        raise SystemExit('Entry probe failed; see entry-counts/*.stderr or explicitly allow partial counts')
    if any('error' in r for r in result['workloads'].values()):
        raise SystemExit(1)
    previous_path.write_text(json.dumps(result, indent=1) + '\n')


if __name__ == '__main__':
    main()
