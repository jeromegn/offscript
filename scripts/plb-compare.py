#!/usr/bin/env python3
"""Output-checked PLB comparisons. No engine builds or engine API polyfills.

All downloads, generated sources, output and private runtime caches live in target/.
The small Zoo fetch helpers/constants below are reused from zoo-compare.py.
"""
from __future__ import annotations

import argparse
from contextlib import ExitStack
from datetime import datetime, timezone
import fcntl
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shlex
import shutil
import signal
import statistics
import subprocess
import tarfile
import time
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parent.parent
# Shared bench inputs, probes and tools; override with $OFFSCRIPT_AGENT_ROOT.
AGENT_ROOT = Path(os.environ.get('OFFSCRIPT_AGENT_ROOT') or '/data/ferro-agents')
PIN = 'ad18b203dd1769724f4eea94fc3ac1e99f6593e0'
PLB_SHA = 'd1e43632a15930585c4fa63eb79ca3d907bc88a813bb9b0f88d8665f332a3cb4'
REPO_URL = 'https://github.com/hanabi1224/Programming-Language-Benchmarks'
RELEASE = '20260303'
# Exact Zoo binaries, same pins and fetch implementation as scripts/zoo-compare.py.
ZOO = {
    'quickjs-ng': dict(package='quickjs-ng', binary='quickjs-ng', flags=['--script'],
        archive_sha256='37ade6c6245ed1bc0f01e1c816764b864cc6d2fa05d9cb6ec5176fa2e28d85b7',
        binary_sha256='5cf4a19adfe25e85072f1f52b495415c742e0932ea66835e236c4e15f0d4eda7'),
    'hermes-v1': dict(package='hermes-v1', binary='hermes-v1', flags=['-O', '-w'],
        archive_sha256='bf7b36d915c6d32414073400051a674fc65ee73ad7f18243a9ed44d1373af95e',
        binary_sha256='658c59ea38b303eb28499fd58c87026505b165197dae9bdb0468245b62744e13'),
    'v8-jitless': dict(package='v8', binary='v8_jitless', flags=['--jitless'],
        archive_sha256='dd97dace84c40719a9a04d2bed8ddfc3e65326e401c23db6d95f4d31d96d2767',
        binary_sha256='2b0f3c8d6acd68f2b605e306792ffa4590013be139d6ca1a0dbfaca091eff1f2'),
}
TOOLS = {
    'node': ('https://nodejs.org/dist/v24.4.1/node-v24.4.1-linux-x64.tar.xz',
             '7e067b13cd0dc7ee8b239f4ebe1ae54f3bba3a6e904553fcb5f581530eb8306d',
             'node-v24.4.1-linux-x64/bin/node', '24.4.1'),
    'deno': ('https://github.com/denoland/deno/releases/download/v2.4.3/deno-x86_64-unknown-linux-gnu.zip',
             '6ac18c7d95bedce23477adaccc2beeccdab05123fd1d7488bd62dff805d42f74', 'deno', '2.4.3'),
    'bun': ('https://github.com/oven-sh/bun/releases/download/bun-v1.2.19/bun-linux-x64.zip',
            'c3d3c14e9a5ec83ff67d0acfe76e4315ad06da9f34f59fc7b13813782caf1f66',
            'bun-linux-x64/bun', '1.2.19'),
}
OFFSCRIPT = ['offscript-native', 'offscript-ts-hints', 'offscript-ts-no-hints', 'offscript-js']
ANNOTATED = 'offscript-native-annotated'
ORIGINAL = 'offscript-native-original'
ENGINES = OFFSCRIPT + [ORIGINAL] + [ANNOTATED, 'deno', 'node', 'bun', 'quickjs-ng', 'hermes-v1', 'node-jitless', 'v8-jitless']
PROBLEMS = ['binarytrees', 'coro-prime-sieve', 'edigits', 'fannkuch-redux', 'fasta',
            'helloworld', 'http-server', 'json-serde', 'knucleotide', 'lru', 'mandelbrot',
            'merkletrees', 'nbody', 'nsieve', 'pidigits', 'regex-redux', 'secp256k1', 'spectral-norm']


def sha(path):
    with Path(path).open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def write_json(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix('.tmp')
    temporary.write_text(json.dumps(value, indent=2) + '\n')
    temporary.replace(path)


def download(url, digest, destination):
    if destination.exists() and sha(destination) == digest:
        return destination
    destination.parent.mkdir(parents=True, exist_ok=True)
    partial = destination.with_suffix('.part')
    try:
        with urllib.request.urlopen(url, timeout=120) as response, partial.open('wb') as output:
            shutil.copyfileobj(response, output)
        actual = sha(partial)
        if actual != digest:
            raise ValueError(f'{url}: SHA-256 {actual}, expected {digest}')
        partial.replace(destination)
    finally:
        partial.unlink(missing_ok=True)
    return destination


def unpack(archive, destination, zstd=False):
    destination.mkdir(parents=True, exist_ok=True)
    if str(archive).endswith('.zip'):
        with zipfile.ZipFile(archive) as z:
            for item in z.infolist():
                if not (destination / item.filename).resolve().is_relative_to(destination.resolve()):
                    raise ValueError('Unsafe zip entry')
                z.extract(item, destination)
        return
    if zstd:
        process = subprocess.Popen(['zstd', '-dc', str(archive)], stdout=subprocess.PIPE)
        try:
            with tarfile.open(fileobj=process.stdout, mode='r|') as tar:
                tar.extractall(destination, filter='data')
        finally:
            process.stdout.close()
            code = process.wait()
        if code:
            raise RuntimeError(f'zstd failed: {archive}')
    else:
        with tarfile.open(archive) as tar:
            tar.extractall(destination, filter='data')


def libraries(binary):
    """Zoo Nix dependency resolution, preserving the exact reference executables."""
    paths = []
    env = dict(os.environ)
    for _ in range(4):
        loaded = subprocess.run(['ldd', str(binary)], env=env, text=True, capture_output=True)
        missing = re.findall(r'^\s*(\S+) => not found', loaded.stdout, re.M)
        if not missing:
            break
        for name in missing:
            candidates = sorted(Path('/nix/store').glob('*/lib/' + name))
            if name == 'libstdc++.so.6':
                candidates.sort(key=lambda p: ('gcc-16' not in str(p), str(p)))
            if candidates:
                paths.append(str(candidates[0].parent))
        env['LD_LIBRARY_PATH'] = ':'.join(dict.fromkeys(paths + [os.environ.get('LD_LIBRARY_PATH', '')]))
    return {'LD_LIBRARY_PATH': env['LD_LIBRARY_PATH']} if 'LD_LIBRARY_PATH' in env else {}


def upstream(cache):
    return cache / 'upstream' / ('Programming-Language-Benchmarks-' + PIN)


def fetch_tools(args):
    cache = args.cache.resolve()
    if platform.machine() not in ('x86_64', 'amd64') or platform.system() != 'Linux':
        raise ValueError('Pinned reference binaries require Linux x86_64')
    archive = download(f'https://codeload.github.com/hanabi1224/Programming-Language-Benchmarks/tar.gz/{PIN}',
                       PLB_SHA, cache / 'upstream.tar.gz')
    # Re-extract the verified sources so cached edits cannot change the benchmark.
    unpack(archive, cache / 'upstream')
    manifest = dict(plb_revision=PIN, source_sha256=PLB_SHA, engines={})
    for name, (url, digest, relative, version) in TOOLS.items():
        archive = download(url, digest, cache / 'downloads' / url.rsplit('/', 1)[1])
        directory = cache / 'tools' / name
        unpack(archive, directory)
        binary = directory / relative
        binary.chmod(0o755)
        environment = libraries(binary)
        result = subprocess.run([str(binary), '--version'], capture_output=True, text=True,
                                env={**os.environ, **environment}, timeout=30)
        if result.returncode or version not in result.stdout:
            raise RuntimeError(f'{name} cannot run: {result.stderr[-1000:]}')
        command = [str(binary)] + (['run', '--no-check', '--quiet'] if name == 'deno' else
                                  ['--stack-size=10000'] if name == 'node' else ['run'])
        manifest['engines'][name] = dict(command=command, version=result.stdout.strip(),
            environment=environment, archive_sha256=digest, binary_sha256=sha(binary))
        print(f'{name}: {result.stdout.splitlines()[0]}', flush=True)
    manifest['engines']['node-jitless'] = {**manifest['engines']['node'],
        'command': [*manifest['engines']['node']['command'], '--jitless']}
    for name, spec in ZOO.items():
        package = spec['package']
        url = f'https://github.com/ivankra/javascript-zoo/releases/download/{RELEASE}/{package}.amd64.tar.zst'
        archive = download(url, spec['archive_sha256'], cache / 'downloads' / f'{package}.amd64.tar.zst')
        directory = cache / 'tools' / package
        binary = directory / spec['binary']
        unpack(archive, directory, zstd=True)
        if sha(binary) != spec['binary_sha256']:
            raise ValueError(f'Wrong Zoo binary: {binary}')
        environment = libraries(binary)
        manifest['engines'][name] = {**spec, 'command': [str(binary), *spec['flags']],
            'environment': environment, 'metadata': json.loads(binary.with_suffix('.json').read_text())}
        print(f'{name}: Zoo {RELEASE}, SHA-256 {sha(binary)[:12]}', flush=True)
    manifest['files'] = {str(p.relative_to(upstream(cache))): sha(p)
        for p in sorted((upstream(cache) / 'bench').rglob('*')) if p.is_file()}
    write_json(cache / 'tools.json', manifest)


def problem_configs(cache):
    """Read the pinned YAML subset (named blocks, input/output scalars, source lists).

    Not a general YAML parser: fail on unexpected shape rather than guessing.
    No optional Python dependencies are needed by the comparison CLI.
    """
    bench = upstream(cache) / 'bench'
    result = {}
    text = (bench / 'bench.yaml').read_text()
    for match in re.finditer(r'^  - name: (\S+)\n(.*?)(?=^  - name: |\Z)', text, re.M | re.S):
        name, block = match.groups()
        item = dict(inputs=[], fixtures=[], sources={})
        section = None
        for line in block.splitlines():
            if line == '    unittests:': section = 'fixtures'
            elif line == '    tests:': section = 'inputs'
            elif line.startswith('    ') and not line.startswith('      '): section = None
            m = re.fullmatch(r'      - input: (.+)', line)
            if m and section:
                value = m[1].strip('"\'')
                item[section].append(dict(input=value) if section == 'fixtures' else value)
            m = re.fullmatch(r'        output: (.+)', line)
            if m and section == 'fixtures': item['fixtures'][-1]['output'] = m[1]
        if not item['inputs'] or not item['fixtures'] or any('output' not in f for f in item['fixtures']):
            raise ValueError(f'Unexpected pinned YAML shape: {name}')
        result[name] = item
    for family, filename in [('ts', 'bench_typescript_deno.yaml'), ('js', 'bench_javascript.yaml')]:
        for m in re.finditer(r'^  - name: (\S+)\n    source:\n((?:      - .+\n)+)',
                             (bench / filename).read_text(), re.M):
            result[m[1]]['sources'][family] = re.findall(r'      - (\S+)', m[2])
    if not set(PROBLEMS).issubset(result):
        raise ValueError('Pinned problem configuration is incomplete')
    # The only upstream JS variant uses workers. Keep it visible as unsupported;
    # compare the sequential TS algorithm with an explicit, type-erased JS copy.
    result['spectral-norm']['sequential_js'] = '7-erased.js'
    return result


def source_file(config, engine):
    family = 'ts' if engine in OFFSCRIPT[:3] or engine in (ANNOTATED, ORIGINAL, 'deno') else 'js'
    if family == 'js' and 'sequential_js' in config:
        return config['sequential_js']
    files = config['sources'].get(family, [])
    # First listed variant is deterministic and shared by every engine of a family.
    return files[0] if files else None


def prepare(cache, problem, filename, arg, directory, annotate=False, native=False):
    if filename is None:
        return None, [], 'No source for this language in pinned PLB configuration'
    erased = problem == 'spectral-norm' and filename == '7-erased.js'
    path = upstream(cache) / 'bench/algorithm' / problem / ('7.ts' if erased else filename)
    source = path.read_text()
    original_source = source
    if native and problem != 'spectral-norm':
        if problem != 'binarytrees' or filename != '1.ts':
            return None, [], 'Native adaptation is defined only for binarytrees/1.ts'
        path = ROOT / 'bench/plb/binarytrees-native.ts'
        source = path.read_text()
    if re.search(r"require\(['\"](?:node:)?worker_threads['\"]\)|from\s+['\"](?:node:)?worker_threads['\"]", source):
        return None, [], 'worker_threads; no single-threaded JS variant in pinned configuration'
    if problem == 'http-server':
        return None, [], 'HTTP server/client APIs (net/http/fetch/TLS) are outside the argument/output harness'
    if problem == 'json-serde':
        return None, [], 'Filesystem reads plus MD5/remote checksum import are outside the argument/output harness'
    edits = []
    if native and problem != 'spectral-norm':
        edits.append(dict(kind='native-subset-variant', path=str(path.relative_to(ROOT)),
                          original_sha256=hashlib.sha256(original_source.encode()).hexdigest(),
                          variant_sha256=sha(path)))
    lines = source.splitlines(keepends=True)
    if erased:
        edits.append(dict(kind='sequential-type-erasure', origin='spectral-norm/7.ts',
                          unsupported_original='spectral-norm/6.js: worker_threads and os APIs'))
        for i, line in enumerate(lines):
            erased_line = re.sub(r': (?:number|Float64Array)\b', '', line)
            if erased_line != line:
                edits.append(dict(line=i+1, before=line.rstrip(), after=erased_line.rstrip()))
                lines[i] = erased_line
    if problem == 'spectral-norm' and filename.endswith('.ts') and not native:
        # tsrs enables noUncheckedIndexedAccess; loops bound every read by n.
        # Assertions erase completely and do not change the measured algorithm.
        for i, line in enumerate(lines):
            asserted = re.sub(r'([uv]\[[ij]\])(?!\s*=)', r'\1!', line)
            if asserted != line:
                edits.append(dict(line=i+1, before=line.rstrip(), after=asserted.rstrip()))
                lines[i] = asserted
    if annotate:
        if problem != 'binarytrees' or filename != '1.ts' or lines[0] != 'function main() {\n':
            return None, [], 'Minimal annotation experiment is defined only for binarytrees/1.ts'
        lines[0] = 'function main(): void {\n'
        edits.append(dict(line=1, before='function main() {', after=lines[0].rstrip()))
    # Unused encoder/write helper in coro, or raw-output helper in pidigits.
    if filename.endswith('.ts') and problem in ('coro-prime-sieve', 'pidigits'):
        for i, line in enumerate(lines):
            if 'const utf8Encoder =' in line or 'Deno.stdout.write(' in line:
                old = line
                lines[i] = '\n' if 'const utf8Encoder' in line else line[:len(line)-len(line.lstrip())] + '__plbWrite(str);\n'
                edits.append(dict(line=i+1, before=old.rstrip(), after=lines[i].rstrip()))
    arguments = shlex.split(arg)
    for i, line in enumerate(lines):
        old = line
        for pattern, offset in [(r'process\.argv\[(\d+)\]', 2), (r'Deno\.args\[(\d+)\]', 0)]:
            line = re.sub(pattern, lambda m: json.dumps(arguments[int(m[1])-offset])
                          if 0 <= int(m[1])-offset < len(arguments) else 'undefined', line)
        line = line.replace('process.argv.slice(2)', json.dumps(arguments)).replace('Deno.args', json.dumps(arguments))
        line = line.replace('process.stdout.write(', '__plbWrite(')
        if line != old:
            edits.append(dict(line=i+1, before=old.rstrip(), after=line.rstrip()))
            lines[i] = line
    source = ''.join(lines)
    # Bounded line buffering gives newline-free writes on print-only shells.
    # These programs finish every line; no whole-output retention or huge copies.
    prelude = ''
    if '__plbWrite(' in source:
        annotation = ': string' if filename.endswith('.ts') else ''
        returns = ': void' if filename.endswith('.ts') else ''
        prelude = ('let __plbLine = "";\nfunction __plbWrite(s' + annotation + ')' + returns + ' {\n'
                   '  __plbLine += s;\n  if (s.indexOf("\\n") >= 0) {\n'
                   '    console.log(__plbLine.slice(0, -1)); __plbLine = "";\n  }\n}\n')
    # Exact same adapted program across host runtimes and Offscript. Shell
    # console implementations are a tiny runtime-family-specific prelude.
    directory.mkdir(parents=True, exist_ok=True)
    output = directory / filename
    output.write_text(prelude + source)
    return output, edits, None


def newest_probe():
    probes = [p for p in (AGENT_ROOT / 'probes').glob('offscript-main-*')
              if p.is_file() and os.access(p, os.X_OK)]
    if not probes:
        raise ValueError('No offscript-main-* probe; pass --offscript explicitly')
    return max(probes, key=lambda p: p.stat().st_mtime).resolve()


def timed(command, environment, directory, timeout, spawnrss):
    directory.mkdir(parents=True, exist_ok=True)
    stdout, stderr = directory / 'stdout', directory / 'stderr'
    wrapper = directory / 'exec.sh'
    wrapper.write_text('#!/bin/sh\nexec ' + shlex.join([str(c) for c in command]) +
                       ' >' + shlex.quote(str(stdout)) + ' 2>' + shlex.quote(str(stderr)) + '\n')
    env = {k: v for k, v in os.environ.items() if not k.startswith('OFFSCRIPT_')}
    env.update(environment)
    env['TMPDIR'] = str(directory)
    started = time.monotonic()
    process = subprocess.Popen([str(spawnrss), '/bin/sh', str(wrapper)], stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE, env=env, start_new_session=True, cwd=directory)
    try:
        metadata, error = process.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        process.communicate()
        return dict(status='timeout', reason=f'exceeded {timeout:g}s'), stdout
    wall = time.monotonic() - started
    values = metadata.split()
    if len(values) != 4:
        return dict(status='failed', reason='invalid spawnrss metadata'), stdout
    rss, faults, user, system = map(int, values)
    measurement = dict(status='ok', wall_s=wall, rss_kib=rss, minflt=faults,
                       user_s=user/1e6, sys_s=system/1e6, cpu_s=(user+system)/1e6)
    if process.returncode:
        reason = stderr.read_bytes()[-3000:].decode(errors='replace') if stderr.exists() else error.decode(errors='replace')
        measurement.update(status='failed', reason=f'exit {process.returncode}: {reason.strip()}')
    return measurement, stdout


def normalize(path, destination):
    """Normalize CRLF and trim only the end of the whole output, like PLB.

    Stream to disk for large fasta outputs: bounded memory, one extra untimed copy.
    Internal spaces, line order and interior blank lines remain significant.
    """
    last_content = 0
    with path.open('rb') as source, destination.open('wb') as output:
        for line in source:
            line = line.replace(b'\r\n', b'\n')
            significant = line.rstrip(b'\r\n \t\v\f')
            if significant:
                last_content = output.tell() + len(significant)
            output.write(line)
        output.truncate(last_content)
    return sha(destination)


def run(args):
    cache = args.cache.resolve()
    manifest = json.loads((cache / 'tools.json').read_text())
    if manifest['plb_revision'] != PIN:
        raise ValueError('Run tools again: wrong PLB revision')
    # Verify every source/config/fixture before it can contribute a measurement.
    for relative, digest in manifest['files'].items():
        if sha(upstream(cache) / relative) != digest:
            raise ValueError(f'Cached source changed: {relative}; rerun tools')
    for engine in manifest['engines'].values():
        if sha(Path(engine['command'][0])) != engine['binary_sha256']:
            raise ValueError('Cached engine changed; rerun tools')
    configs = problem_configs(cache)
    selected = args.problems.split(',')
    engines = args.engines.split(',') if args.engines else [
        e for e in ENGINES if e not in (ANNOTATED, ORIGINAL) or selected != ['spectral-norm']]
    if set(selected) - set(PROBLEMS) or set(engines) - set(ENGINES):
        raise ValueError('Unknown problem or engine')
    offscript = args.offscript.resolve() if args.offscript else newest_probe()
    destination = args.output.resolve()
    work = destination.with_suffix('')
    if not work.is_relative_to(ROOT / 'target') or not cache.is_relative_to(ROOT / 'target'):
        raise ValueError('Keep cache and results under this worktree target/')
    work.mkdir(parents=True, exist_ok=True)
    harness = work / 'harness-source.py'
    harness.write_bytes(Path(__file__).read_bytes())
    result = dict(schema=1, timestamp=datetime.now(timezone.utc).isoformat(),
        plb_revision=PIN, offscript=dict(path=str(offscript), sha256=sha(offscript)), tools=manifest['engines'],
        harness_sha256=sha(harness), harness_snapshot=str(harness), published_sha256=sha(ROOT / 'scripts/plb-published.json'),
        cpu=args.cpu, repetitions=args.repetitions, timeout_s=args.timeout,
        cache_policy='fresh process; runtime cache retained; script/native-unit caches cleared before each Offscript invocation',
        host=platform.platform(), load_start=list(os.getloadavg()),
        cpu_model=next((s.split(':',1)[1].strip() for s in Path('/proc/cpuinfo').read_text().splitlines()
                        if s.startswith('model name')), 'unknown'),
        rows=[], adaptations=[], oracles=[], fixtures=[], sample_sets=[], capabilities=[],
        unsupported_sources=([dict(problem='spectral-norm', file='6.js', status='unsupported',
            reason='worker_threads and os APIs; use explicit sequential 7-erased.js from 7.ts')]
            if 'spectral-norm' in selected else []), complete=False)
    private_cache = work / 'offscript-cache'
    private_cache.mkdir(exist_ok=True)
    environment = dict(OFFSCRIPT_CACHE_DIR=str(private_cache), XDG_CACHE_HOME=str(work / 'xdg'),
                       DENO_DIR=str(work / 'deno-cache'))
    # Arguments and output only; no filesystem/Node/Deno API objects are installed.
    def command(engine, source, directory):
        env = dict(environment)
        if engine in OFFSCRIPT or engine in (ANNOTATED, ORIGINAL):
            # Share stable runtime artifacts, never a compiled benchmark unit.
            # This also bounds retained units across hundreds of invocations.
            for entry in private_cache.iterdir():
                if entry.name != 'runtimes':
                    if entry.is_dir(): shutil.rmtree(entry)
                    else: entry.unlink()
                elif entry.is_dir():
                    for artifact in entry.iterdir():
                        if not artifact.name.startswith('runtime-'):
                            if artifact.is_dir(): shutil.rmtree(artifact)
                            else: artifact.unlink()
            flags = [] if engine in ('offscript-native', 'offscript-js', ANNOTATED, ORIGINAL) else ['--mode', 'js']
            if engine == 'offscript-ts-no-hints': flags += ['--no-type-hints']
            return [str(offscript), 'run', str(source), *flags], env
        spec = manifest['engines'][engine]
        env.update(spec['environment'])
        # QuickJS and V8 shells have print but no console; Hermes supplies print.
        if engine in ZOO:
            directory.mkdir(parents=True, exist_ok=True)
            shell_source = directory / source.name
            shell_source.write_text('var console = {log: function(s) { print(s); }};\n' + source.read_text())
            source = shell_source
        return [*spec['command'], str(source)], env
    def execute(engine, problem, filename, arg, directory):
        source, edits, reason = prepare(cache, problem, filename, arg, directory / 'source',
                                        annotate=engine == ANNOTATED, native=engine == 'offscript-native')
        if reason:
            return dict(status='unsupported', reason=reason), None
        cmd, env = command(engine, source, directory)
        measurement, output = timed(cmd, env, directory, args.timeout, args.spawnrss)
        result['adaptations'].append(dict(engine=engine, problem=problem, file=filename,
            input=arg, source_sha256=sha(source), edits=edits, generated=str(source)))
        digest = normalize(output, directory / 'normalized') if measurement['status'] == 'ok' else None
        measurement['output_sha256'] = digest
        return measurement, digest
    with ExitStack() as stack:
        # Take both documented aliases, in a stable order, to cooperate with all lanes.
        locks = args.lock_file or [AGENT_ROOT / f'.measure-cpu-{args.cpu}.lock',
                                   AGENT_ROOT / f'tools/.measure-cpu-{args.cpu}.lock']
        for path in sorted(set(p.resolve() for p in locks)):
            path.parent.mkdir(parents=True, exist_ok=True)
            stream = stack.enter_context(path.open('a'))
            print(f'Waiting for measurement lock {path}', flush=True)
            fcntl.flock(stream, fcntl.LOCK_EX)
        old_affinity = os.sched_getaffinity(0)
        os.sched_setaffinity(0, {args.cpu})
        try:
            result['load_locked'] = list(os.getloadavg())
            if any(e in OFFSCRIPT or e in (ANNOTATED, ORIGINAL) for e in engines):
                seed = work / 'seed.js'
                seed.write_text('print(0);\n')
                priming, _ = timed([str(offscript), 'run', str(seed)], environment,
                                  work / 'runtime-prime', max(args.timeout, 120), args.spawnrss)
                result['runtime_prime'] = priming
                if priming['status'] != 'ok':
                    write_json(destination, result)
                    raise RuntimeError(f'Runtime priming failed: {priming}')
            for problem in selected:
                config = configs[problem]
                unsupported = {}
                if problem == 'spectral-norm':
                    # Probe the actual shared backing store and offset views, not
                    # just the constructor name. Never substitute ArrayBuffer.
                    for engine in engines:
                        if engine in ('offscript-native', ANNOTATED, ORIGINAL): continue
                        directory = work / 'capabilities' / engine
                        directory.mkdir(parents=True, exist_ok=True)
                        source = directory / 'shared.js'
                        source.write_text('const b = new SharedArrayBuffer(24);\n'
                            'const x = new Float64Array(b, 8, 1); x[0] = 7;\n'
                            'console.log(new Float64Array(b)[1]);\n')
                        cmd, env = command(engine, source, directory / 'shell') if engine in ZOO else command(engine, source, directory)
                        m, output = timed(cmd, env, directory / 'run', args.timeout, args.spawnrss)
                        supported = m['status'] == 'ok' and output.read_text().strip() == '7'
                        result['capabilities'].append(dict(engine=engine, shared_array_buffer=supported, measurement=m))
                        if not supported:
                            unsupported[engine] = 'SharedArrayBuffer/Float64Array shared views unavailable: ' + m.get('reason', 'incorrect aliasing result')
                    if 'offscript-native' in engines:
                        m, _ = execute('offscript-native', problem, source_file(config, 'offscript-native'),
                            config['inputs'][0], work / 'native-attempt' / problem)
                        result['native_attempt'] = m
                        if m['status'] != 'ok':
                            unsupported['offscript-native'] = 'Unmodified native TS rejected (one attempt): ' + m.get('reason', m['status'])
                prior_rows = {}

                # Validate both language references against every official fixture.
                validated = {}
                for reference in ('deno', 'node'):
                    filename = source_file(config, reference)
                    valid = True
                    for i, fixture in enumerate(config['fixtures']):
                        directory = work / 'fixtures' / problem / reference / str(i)
                        measurement, digest = execute(reference, problem, filename, fixture['input'], directory)
                        if measurement['status'] == 'unsupported':
                            valid = False
                            result['fixtures'].append(dict(problem=problem, engine=reference, **measurement))
                            break
                        expected = upstream(cache) / 'bench/algorithm' / problem / fixture['output']
                        expected_digest = normalize(expected, directory / 'expected')
                        good = digest == expected_digest and measurement['status'] == 'ok'
                        valid &= good
                        result['fixtures'].append(dict(problem=problem, engine=reference, input=fixture['input'],
                            status='ok' if good else 'failed', expected_sha256=expected_digest, measurement=measurement))
                    validated[reference] = valid
                for index, arg in enumerate(config['inputs']):
                    # Site has no large-input fixtures. Fixture-validated references
                    # establish explicit expected digests; agreement is mandatory.
                    oracle = {}
                    for reference in ('deno', 'node'):
                        if validated[reference]:
                            m, digest = execute(reference, problem, source_file(config, reference), arg,
                                work / 'oracles' / problem / str(index) / reference)
                            if m['status'] == 'ok': oracle[reference] = digest
                    required = {reference for reference in ('deno', 'node') if validated[reference]}
                    fixture_failure = any(f['status'] == 'failed' for f in result['fixtures']
                                          if f['problem'] == problem)
                    agreed = bool(oracle) and set(oracle) == required and not fixture_failure and len(set(oracle.values())) == 1
                    expected = next(iter(oracle.values())) if agreed else None
                    result['oracles'].append(dict(problem=problem, input=arg, references=oracle,
                        status='ok' if agreed else 'failed', expected_sha256=expected))
                    rows = {}
                    for engine in engines:
                        rows[engine] = dict(problem=problem, input=arg, engine=engine,
                            file=source_file(config, engine), samples=[], status='pending')
                    for engine, row in rows.items():
                        if engine in unsupported:
                            row.update(status='unsupported', reason=unsupported[engine])
                        elif problem == 'spectral-norm' and arg == '8000':
                            previous = prior_rows.get(('4000', engine), {})
                            elapsed = previous.get('median', {}).get('wall_s')
                            if elapsed is None or elapsed >= 30:
                                row.update(status='skipped', reason='8000 requires an output-checked 4000 median below 30s')
                    # Rotate engine order each repetition, retaining raw samples.

                    for repetition in range(args.repetitions):
                        order = engines[repetition % len(engines):] + engines[:repetition % len(engines)]
                        load = list(os.getloadavg())
                        uptime = subprocess.run(['uptime'], text=True, capture_output=True, check=True).stdout.strip()
                        result['sample_sets'].append(dict(problem=problem, input=arg, repetition=repetition+1,
                            timestamp=datetime.now(timezone.utc).isoformat(), load=load, uptime=uptime,
                            high_load=load[0] > 16, order=order))
                        print(f'{problem} {arg} set {repetition+1}: {uptime}' +
                              ('; load >16: noisy-host measurement' if load[0] > 16 else ''), flush=True)
                        for engine in order:
                            row = rows[engine]
                            if row['status'] not in ('pending', 'ok'): continue
                            directory = work / 'runs' / problem / str(index) / engine / str(repetition)
                            m, digest = execute(engine, problem, row['file'], arg, directory)
                            if m['status'] == 'ok' and digest != expected:
                                m['status'] = 'wrong-output' if expected else 'unverified'
                                m['reason'] = 'Output differs from expected digest' if expected else 'No agreeing fixture-validated reference output'
                            row['samples'].append(m)
                            if row['status'] in ('pending', 'ok'):
                                row['status'] = m['status']
                            if 'reason' in m: row['reason'] = m['reason']
                            print(f"{problem} {arg} {engine} {repetition+1}: {m['status']}" +
                                  (f" {m['wall_s']:.4f}s" if m['status'] == 'ok' else ''), flush=True)
                    for row in rows.values():
                        if row['status'] == 'ok' and len(row['samples']) == args.repetitions:
                            row['median'] = {key: statistics.median(s[key] for s in row['samples'])
                                for key in ('wall_s', 'rss_kib', 'minflt', 'user_s', 'sys_s', 'cpu_s')}
                        result['rows'].append(row)
                        prior_rows[(arg, row['engine'])] = row
                    write_json(destination, result)
        finally:
            os.sched_setaffinity(0, old_affinity)
    result['complete'] = True
    result['load_end'] = list(os.getloadavg())
    write_json(destination, result)
    print(f'Results: {destination}', flush=True)


def report(args):
    result = json.loads(args.results.read_text())
    published = json.loads((ROOT / 'scripts/plb-published.json').read_text())
    rows = {(r['problem'], r['input'], r['engine']): r for r in result['rows']}
    def local(problem, arg, engine):
        row = rows.get((problem, arg, engine), {})
        return row.get('median', {}).get('wall_s') if row.get('status') == 'ok' else None
    def site(problem, arg, engine, filename=None):
        matches = [r for r in published['rows'] if r['problem'] == problem and r['input'] == arg
                   and r['runtime'].startswith(engine + ' ') and (filename is None or r['file'] == filename)]
        return next((r['wall_ms']/1000 for r in matches if r['wall_ms'] is not None), None)
    out = [f"PLB {PIN}; Offscript `{Path(result['offscript']['path']).name}` ({result['offscript']['sha256'][:12]}).",
           f"CPU {result['cpu']}; {result['repetitions']} interleaved runs; median wall, peak RSS, user+sys, faults.",
           f"Run complete: {result.get('complete', False)}. Cache policy: {result.get('cache_policy', 'unrecorded')}.",
           'Only output-checked rows have scores. A ratio above 1 means Offscript is slower.', '']
    sets = result.get('sample_sets', [])
    if sets:
        loads = [s['load'][0] for s in sets]
        out += [f"Load (1 minute) at sample-set starts: {min(loads):.2f}–{max(loads):.2f}; "
                f"{sum(s['high_load'] for s in sets)}/{len(sets)} sets above 16. "
                'A quiet machine is needed for absolute numbers.', '']
    for source in result.get('unsupported_sources', []):
        out += [f"Upstream {source['problem']}/{source['file']}: {source['status']} — {source['reason']}.", '']
    if result.get('capabilities'):
        out += ['SharedArrayBuffer with aliased, offset Float64Array views: ' +
                '; '.join(f"{c['engine']}={'supported' if c['shared_array_buffer'] else 'unavailable'}"
                          for c in result['capabilities']) + '.', '']
    cases = list(dict.fromkeys((r['problem'], r['input']) for r in result['rows']))
    for problem, arg in cases:
        out += [f'### {problem} — {arg}', '',
                '| Engine | File | Wall ms | RSS MiB | CPU ms | Minor faults | Status |',
                '|---|---|---:|---:|---:|---:|---|']
        for r in result['rows']:
            if (r['problem'], r['input']) != (problem, arg): continue
            if r['status'] == 'ok' and 'median' in r:
                m = r['median']
                out.append(f"| {r['engine']} | {r['file']} | {m['wall_s']*1000:.2f} | {m['rss_kib']/1024:.2f} | {m['cpu_s']*1000:.2f} | {m['minflt']:g} | ok |")
            else:
                reason = ' '.join(r.get('reason', r['status']).split()).replace('|', '/')[:220]
                out.append(f"| {r['engine']} | {r['file'] or '—'} | — | — | — | — | {r['status']}: {reason} |")
        out += ['', '| Offscript path | /Deno | /Node | /QuickJS-NG | /Hermes V1 | Estimated site ms |',
                '|---|---:|---:|---:|---:|---:|']
        for engine in OFFSCRIPT:
            value = local(problem, arg, engine)
            if value is None: continue
            ratios = [f'{value/den:.2f}' if (den := local(problem,arg,ref)) else '—'
                      for ref in ('deno','node','quickjs-ng','hermes-v1')]
            reference = 'node' if engine == 'offscript-js' else 'deno'
            denominator = local(problem,arg,reference)
            ref_file = rows.get((problem,arg,reference),{}).get('file')
            site_time = site(problem,arg,reference,ref_file)
            estimate = f'{site_time*value/denominator*1000:.2f}' if denominator and site_time else '—'
            out.append('| ' + engine + ' | ' + ' | '.join(ratios) + ' | ' + estimate + ' |')
        out += ['']
    out += ['### Calibration of site-time estimates', '',
            'For each same-file pair, predict a held-out runtime from another reference: '
            'site(anchor) × local(target) / local(anchor). This checks wall-time scaling, not RSS or CPU. '
            'Different file numbers and multi-threaded site rows are excluded.', '',
            '| Target ← anchor | Cases | Median absolute error | Worst absolute error |',
            '|---|---:|---:|---:|']
    comparable = 0
    for target, anchor in [('node','deno'),('bun','deno'),('deno','node'),('bun','node'),('node','bun'),('deno','bun')]:
        errors = []
        for problem, arg in cases:
            t,a = local(problem,arg,target),local(problem,arg,anchor)
            tf = rows.get((problem,arg,target),{}).get('file')
            af = rows.get((problem,arg,anchor),{}).get('file')
            st,sa = site(problem,arg,target,tf),site(problem,arg,anchor,af)
            if t and a and st and sa: errors.append(abs((sa*t/a)/st-1)*100)
        if errors:
            comparable += len(errors)
            out.append(f'| {target} ← {anchor} | {len(errors)} | {statistics.median(errors):.1f}% | {max(errors):.1f}% |')
    if not comparable:
        out += ['', 'No comparable published runtime pairs for these input/file combinations; calibration error is unavailable.']
    text = '\n'.join(out) + '\n'
    if args.output: args.output.write_text(text)
    else: print(text, end='')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cache', type=Path, default=ROOT / 'target/plb')
    sub = parser.add_subparsers(dest='action', required=True)
    sub.add_parser('tools', help='Fetch checksummed PLB sources and exact reference binaries')
    p = sub.add_parser('run', help='Check official fixtures, establish expected output, measure all inputs')
    p.add_argument('--problems', default='binarytrees', help='Comma-separated problem filter (default: binarytrees)')
    p.add_argument('--engines', help='Comma-separated engine filter (default: native candidate, upstream native/annotation attempts, and 10 dynamic/reference paths)')
    p.add_argument('--offscript', type=Path, help='Default: newest offscript-main-* by mtime')
    p.add_argument('--cpu', type=int, default=15, help='CPU 14/15 on the agent host; an idle P-core elsewhere')
    p.add_argument('--lock-file', type=Path, action='append', help='Override host locks on another machine (repeatable)')
    p.add_argument('--repetitions', type=int, choices=[3,4,5], default=5)
    p.add_argument('--timeout', type=float, default=300)
    p.add_argument('--spawnrss', type=Path, default=AGENT_ROOT / 'tools/spawnrss')
    p.add_argument('--output', type=Path, default=ROOT / 'target/plb/binarytrees.json')
    p = sub.add_parser('report', help='Print local metrics, ratios, site estimates and calibration errors')
    p.add_argument('results', type=Path)
    p.add_argument('--output', type=Path)
    args = parser.parse_args()
    if not args.cache.resolve().is_relative_to(ROOT / 'target'):
        parser.error('--cache must be inside this worktree target/')
    if args.action == 'run':
        args.spawnrss = args.spawnrss.resolve()
        if not args.spawnrss.is_file(): parser.error('--spawnrss helper does not exist')
        if args.cpu not in os.sched_getaffinity(0): parser.error('--cpu is outside the allowed affinity')
        if args.timeout <= 0: parser.error('--timeout must be positive')
    if args.action == 'tools': fetch_tools(args)
    elif args.action == 'run': run(args)
    else: report(args)


if __name__ == '__main__':
    main()
