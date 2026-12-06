#!/usr/bin/env python3
"""Pinned Test262 inventory and an explicitly scoped script conformance baseline.

Uses the existing CLI: no Rust build, test rewriting, or compatibility polyfills.
Unsupported adapter capabilities remain unmeasured, never successful tests.
Python 3.12+ and GNU time are required. No third-party Python packages are needed.
"""
import argparse
import ast
from collections import Counter, defaultdict
from contextlib import contextmanager
from concurrent.futures import ThreadPoolExecutor, wait, FIRST_COMPLETED
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import resource
import shutil
import signal
import subprocess
import sys
import tarfile
import tempfile
import time
from test262_groups import GROUPS, ownership

ROOT = Path(__file__).resolve().parent.parent
PIN_PATH = ROOT / 'tests/test262-pin.json'
PIN = json.loads(PIN_PATH.read_text())
SUITE = ROOT / 'target/tools' / ('test262-' + PIN['revision'])
KNOWN_FLAGS = {'onlyStrict', 'noStrict', 'module', 'raw', 'async', 'generated',
               'CanBlockIsFalse', 'CanBlockIsTrue', 'non-deterministic'}
ASYNC_PASS = 'Test262:AsyncTestComplete'
ASYNC_FAIL = 'Test262:AsyncTestFailure:'
BOOTSTRAP = Path(__file__).with_name('test262-bootstrap.js').read_text()
PINNED_DETACH_ARRAY_BUFFER_HELPER = '''// Copyright (C) 2016 the V8 project authors.  All rights reserved.
// This code is governed by the BSD license found in the LICENSE file.
/*---
description: |
    A function used in the process of asserting correctness of TypedArray objects.

    $262.detachArrayBuffer is defined by a host.
defines: [$DETACHBUFFER]
---*/

function $DETACHBUFFER(buffer) {
  if (!$262 || typeof $262.detachArrayBuffer !== "function") {
    throw new Test262Error("No method available to detach an ArrayBuffer");
  }
  $262.detachArrayBuffer(buffer);
}
'''


def digest(data):
    return hashlib.sha256(data).hexdigest()


def file_hash(path):
    return digest(Path(path).read_bytes())


def stream_file_hash(path):
    """Hash potentially large result logs without loading them in memory."""
    hasher = hashlib.sha256()
    with Path(path).open('rb') as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b''):
            hasher.update(chunk)
    return hasher.hexdigest()


def stream_prefix_hash(path, size):
    """Hash exactly a checkpointed prefix, rejecting a truncated log."""
    if not isinstance(size, int) or isinstance(size, bool) or size < 0:
        raise ValueError('invalid results checkpoint size')
    hasher = hashlib.sha256()
    with Path(path).open('rb') as source:
        remaining = size
        while remaining:
            chunk = source.read(min(remaining, 1024 * 1024))
            if not chunk:
                raise ValueError('truncated results checkpoint')
            hasher.update(chunk)
            remaining -= len(chunk)
    return hasher.hexdigest()


def dump(path, value):
    temporary = path.with_name(path.name + '.tmp')
    temporary.write_text(json.dumps(value, indent=2, sort_keys=True) + '\n')
    temporary.replace(path)


def fetch(download=True, verify_files=True):
    """Verify the archive and extract only the pinned checkout, preserving bytes."""
    archive = ROOT / 'target/tools' / ('test262-' + PIN['revision'][:8] + '.tar.gz')
    archive.parent.mkdir(parents=True, exist_ok=True)
    if not archive.exists():
        if not download:
            raise ValueError('pinned archive missing; use --fetch')
        url = f'https://codeload.github.com/tc39/test262/tar.gz/{PIN["revision"]}'
        with tempfile.NamedTemporaryFile(dir=archive.parent) as temporary:
            subprocess.run(['curl', '-fsSL', url, '-o', temporary.name], check=True)
            if file_hash(temporary.name) != PIN['archive_sha256']:
                raise ValueError('Test262 archive hash mismatch')
            shutil.copyfile(temporary.name, archive)
    if file_hash(archive) != PIN['archive_sha256']:
        raise ValueError('Test262 archive hash mismatch')
    with tarfile.open(archive) as bundle:
        members = bundle.getmembers()
        if any(m.name != SUITE.name and not m.name.startswith(SUITE.name + '/') for m in members):
            raise ValueError('unexpected archive root')
        if not SUITE.exists():
            bundle.extractall(SUITE.parent, filter='data')
        # Do not trust an existing checkout just because its directory is named
        # after a revision. Check all upstream files against the verified archive.
        if verify_files:
            for member in members:
                if member.isfile():
                    path = SUITE.parent / member.name
                    with bundle.extractfile(member) as source:
                        if not path.is_file() or file_hash(path) != digest(source.read()):
                            raise ValueError(f'modified/missing pinned suite file: {path}')
    return SUITE


def load_metadata_parser(suite):
    packaging = suite / 'tools/packaging'
    for name in ('parseTestRecord', 'monkeyYaml'):
        if file_hash(packaging / (name + '.py')) != PIN[name + '_sha256']:
            raise ValueError(f'upstream metadata parser changed: {name}')
    spec = importlib.util.spec_from_file_location('test262_metadata', packaging / 'parseTestRecord.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.parseTestRecord


def proposed_features(suite):
    result = set()
    for line in (suite / 'features.txt').read_text().splitlines():
        if line == '## Standard language features':
            break
        feature = line.split('#')[0].strip()
        if feature:
            result.add(feature)
    return result


def variants(flags):
    flags = set(flags)
    if flags - KNOWN_FLAGS:
        raise ValueError('unknown flags: ' + ', '.join(sorted(flags - KNOWN_FLAGS)))
    if ('onlyStrict' in flags and flags & {'noStrict', 'raw', 'module'}) or ('module' in flags and 'noStrict' in flags):
        raise ValueError('conflicting mode flags')
    if 'module' in flags:
        return ['module']
    if 'raw' in flags:
        return ['raw']
    if 'onlyStrict' in flags:
        return ['strict']
    if 'noStrict' in flags:
        return ['sloppy']
    return ['sloppy', 'strict']


def category(path):
    parts = path.split('/')
    # Split the large language expression/statement families, but report each
    # built-in together so a broad first sample remains practical.
    depth = 3 if parts[0] == 'language' and parts[1] in {'expressions', 'statements', 'literals'} else 2
    if parts[0] == 'annexB':
        depth = 3
    return '/'.join(parts[:min(depth, len(parts) - 1)])


def inventory(suite):
    parse = load_metadata_parser(suite)
    proposals = proposed_features(suite)
    entries = []
    for path in sorted((suite / 'test').rglob('*.js')):
        if '_FIXTURE' in path.name:
            continue
        relative = path.relative_to(suite / 'test').as_posix()
        source = path.read_bytes().decode('utf-8')  # Keep CR/CRLF and raw bytes.
        entry = {'path': relative, 'sha256': digest(source.encode('utf-8')),
                 'category': category(relative)}
        warnings = []
        try:
            metadata = parse(source, relative, warnings.append)
            if not re.search(r'/\*---[\s\S]*?---\*/', source):
                raise ValueError('missing frontmatter')
            for key in ('flags', 'features', 'includes'):
                entry[key] = metadata.get(key, [])
                if not isinstance(entry[key], list) or any(not isinstance(x, str) for x in entry[key]):
                    raise ValueError(f'invalid {key}')
            entry['negative'] = metadata.get('negative')
            if entry['negative']:
                if entry['negative'].get('phase') not in {'parse', 'resolution', 'runtime'}:
                    raise ValueError('invalid negative phase')
                if not isinstance(entry['negative'].get('type'), str):
                    raise ValueError('missing negative error type')
            entry['variants'] = variants(entry['flags'])
            entry['proposals'] = sorted(proposals.intersection(entry['features']))
            top = relative.split('/')[0]
            entry['scope'] = top if top in {'staging', 'intl402', 'harness'} else (
                'proposals' if entry['proposals'] else ('annexB' if top == 'annexB' else 'core'))
        except Exception as error:
            entry.update(scope='metadata-error', metadata_error=str(error), variants=['unknown'])
        if warnings:
            entry['metadata_warnings'] = warnings
        entry.update(ownership(entry))
        entries.append(entry)
    return entries


def inventory_cache_key():
    """An inventory depends only on the pinned suite and this runner's parsing and grouping."""
    groups = Path(__file__).with_name('test262_groups.py')
    return digest(PIN_PATH.read_bytes() + Path(__file__).read_bytes() + groups.read_bytes())


def cached_inventory(directory):
    """Return an inventory and its helper hashes saved after full suite verification."""
    path = Path(directory) / inventory_cache_key()
    try:
        with (path / 'inventory.jsonl').open() as file:
            entries = [json.loads(line) for line in file]
        return entries, json.loads((path / 'harness.json').read_text())
    except FileNotFoundError:
        return None


def store_inventory(directory, entries, helpers):
    """Publish atomically; concurrent runners may race to save the same inventory."""
    directory = Path(directory)
    directory.mkdir(parents=True, exist_ok=True)
    final = directory / inventory_cache_key()
    if final.exists():
        return
    temporary = Path(tempfile.mkdtemp(prefix='.inventory-', dir=directory))
    with (temporary / 'inventory.jsonl').open('w') as file:
        for entry in entries:
            file.write(json.dumps(entry) + '\n')
    (temporary / 'harness.json').write_text(json.dumps(helpers, sort_keys=True))
    try:
        temporary.rename(final)
    except OSError:
        shutil.rmtree(temporary)


def select(entries, scopes, per_group, seed, paths=()):
    eligible = [e for e in entries if e['scope'] in scopes and
                (not paths or any(e['path'] == p or e['path'].startswith(p.rstrip('/') + '/') for p in paths))]
    if per_group == 0:
        return eligible
    groups = defaultdict(list)
    for entry in eligible:
        # Avoid allowing cheap parser-negative successes to displace positive
        # semantic tests in the sample. Each stratum receives the same cap.
        phase = (entry.get('negative') or {}).get('phase', 'positive')
        groups[(entry['category'], phase)].append(entry)
    chosen = []
    for members in groups.values():
        chosen.extend(sorted(members, key=lambda e: digest((seed + ':' + e['path']).encode()))[:per_group])
    return sorted(chosen, key=lambda e: e['path'])


def shard(entries, index, count):
    """Keep all modes of a file together, independent of scheduling/order."""
    if count < 1 or not 0 <= index < count:
        raise ValueError('shard count must be positive and index in [0, count)')
    return [e for e in entries if int(digest(e['path'].encode()), 16) % count == index]


def bounded_results(pool, tasks, run, window):
    """Bound queued futures as well as running children for the full suite."""
    tasks = iter(tasks)
    pending = set()
    exhausted = False
    while pending or not exhausted:
        while not exhausted and len(pending) < window:
            try:
                task = next(tasks)
            except StopIteration:
                exhausted = True
                break
            pending.add(pool.submit(run, task))
        if pending:
            done, pending = wait(pending, return_when=FIRST_COMPLETED)
            for future in done:
                yield future.result()


# The structured executor's main agent can block unless a test needs it not to.
CANNOT_BLOCK = '__fs_test262_agent(9, 0);\n'


def harness_source(suite, entry):
    if 'raw' in entry['flags']:
        return ''
    names = ['assert.js', 'sta.js']
    if 'async' in entry['flags']:
        names.append('doneprintHandle.js')
    names += entry['includes']
    chunks = [BOOTSTRAP]
    for name in names:
        path = (suite / 'harness' / name).resolve()
        if not path.is_relative_to((suite / 'harness').resolve()) or not path.is_file():
            raise ValueError(f'missing/invalid harness include: {name}')
        chunks.append(path.read_bytes().decode('utf-8'))
    return '\n'.join(chunks) + '\n'


def adapter_blocker(entry, source, harness, engine, structured=False):
    if 'metadata_error' in entry:
        return 'metadata: ' + entry['metadata_error']
    flags = set(entry['flags'])
    if 'module' in flags and not (structured and engine == 'offscript'):
        return 'module realm/loader adapter not implemented (not a claim that all modules are unsupported)'
    if flags & {'CanBlockIsFalse', 'CanBlockIsTrue'} and not (structured and engine == 'offscript'):
        return 'agent CanBlock capability not implemented'
    negative = entry.get('negative') or {}
    if (negative.get('phase') == 'resolution' and 'module' not in flags) or (negative.get('phase') == 'runtime' and not structured):
        return 'uncaught exception constructor/phase observation not implemented'
    if 'raw' in flags and negative and not structured:
        return 'raw negative test requires structured phase observation without source injection'
    # Conservatively include helper dependencies and text in comments/strings.
    # Only detachArrayBuffer without a key is implemented, using the guest's
    # actual transfer primitive. Keyed detachment needs a real [[DetachKey]].
    scanned_harness = harness
    if 'detachArrayBuffer.js' in entry.get('includes', []):
        # Includes are concatenated in metadata order with separator newlines,
        # and the helper need not be the final include. Remove only one exact
        # occurrence of the pinned helper bytes from the assembled harness.
        # This still rejects modified or duplicated versions.
        if scanned_harness.count(PINNED_DETACH_ARRAY_BUFFER_HELPER) != 1:
            return 'pinned detachArrayBuffer.js helper differs from the supported helper'
        # Trust only this exact pinned helper. Its prose and typeof capability
        # guard contain property references that are not calls; test source is
        # still scanned in full below.
        scanned_harness = scanned_harness.replace(PINNED_DETACH_ARRAY_BUFFER_HELPER, '', 1)
    combined = source + '\n' + scanned_harness
    detach_reference = re.compile(r'\$262\s*\.\s*detachArrayBuffer')
    for reference in detach_reference.finditer(combined):
        suffix = combined[reference.end():].lstrip()
        if not suffix.startswith('('):
            return '$262.detachArrayBuffer aliases require a complete host adapter'
        # Only admit a simple one-identifier argument. Balanced parsing of
        # comments, strings and nested expressions is intentionally avoided;
        # uncertain calls are blocked instead of silently ignoring a key.
        if not re.match(r'\(\s*[A-Za-z_$][\w$]*\s*\)', suffix):
            return 'keyed or complex $262.detachArrayBuffer requires ArrayBuffer detach-key support'
    hooks = set(re.findall(r'\$262\s*\.\s*(\w+)', combined)) - {'global', 'detachArrayBuffer'}
    if structured:
        # The structured executor binds a real [[IsHTMLDDA]] object, a realm
        # constructor and a script evaluator for the bootstrap.
        hooks.discard('IsHTMLDDA')
        hooks.discard('createRealm')
        hooks.discard('evalScript')
        # ...and agents, with [[CanBlock]] as the test's flags ask.
        hooks.discard('agent')
    if hooks:
        return 'missing $262 host hooks: ' + ', '.join(sorted(hooks))
    if re.search(r'\$262\s*\[', source + '\n' + harness):
        return 'computed $262 host access requires a complete host adapter'
    if 'raw' in flags and re.search(r'(?<![\w$])(?:print|\$262)(?![\w$])', source):
        return 'raw test requires host bindings without source injection'
    return None


def assemble(source, harness, mode, ready):
    if mode == 'raw':
        return source
    prefix = '"use strict";\n' if mode == 'strict' else ''
    return prefix + harness + f'print({json.dumps(ready)});\n' + source


def invoke(command, directory, phase, timeout, env, time_tool):
    metrics = directory / (phase + '.metrics')
    wrapped = [time_tool, '-f', '{"peak_rss_kib":%M,"user_seconds":%U,"system_seconds":%S,"wall_seconds":%e}',
               '-o', str(metrics), '--', *map(str, command)]
    started = time.monotonic()
    with (directory / (phase + '.stdout')).open('wb') as stdout, (directory / (phase + '.stderr')).open('wb') as stderr:
        process = subprocess.Popen(wrapped, stdout=stdout, stderr=stderr, env=env, start_new_session=True)
        timed_out = False
        try:
            process.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            timed_out = True
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            process.wait()
    result = {'phase': phase, 'command': list(map(str, command)), 'exit_code': process.returncode,
              'timeout': timed_out, 'seconds': time.monotonic() - started}
    for stream in ('stdout', 'stderr'):
        path = directory / (phase + '.' + stream)
        result[stream + '_bytes'] = path.stat().st_size
        with path.open('rb') as file:
            result[stream] = file.read(128 * 1024).decode('utf-8', errors='replace')
    if metrics.exists():
        # GNU time adds a status line for nonzero exits/signals.
        for line in metrics.read_text().splitlines():
            if line.startswith('{'):
                result['metrics'] = json.loads(line)
    return result


@contextmanager
def wasmtime_cache_environment(env, enabled, persistent=None):
    """Create an ephemeral, private per-run cache directory when requested."""
    process_env = env.copy()
    process_env.pop('OFFSCRIPT_TEST262_CACHE_DIR', None)
    process_env.pop('OFFSCRIPT_TEST262_CACHE_PARENT', None)
    process_env.pop('OFFSCRIPT_TEST262_CACHE_FAILURE', None)
    if not enabled:
        yield process_env
        return
    if persistent is not None:
        # Reuse compiled functions across runs, e.g. by local agents. The same
        # private two-level layout satisfies the executable's directory checks.
        parent = Path(persistent).resolve() / 'offscript-test262-cache-root-persistent'
        cache = parent / 'offscript-test262-cache-persistent'
        cache.mkdir(parents=True, exist_ok=True)
        parent.chmod(0o700)
        cache.chmod(0o700)
        process_env['OFFSCRIPT_TEST262_CACHE_DIR'] = str(cache)
        process_env['OFFSCRIPT_TEST262_CACHE_PARENT'] = str(parent)
        yield process_env
        return
    trusted_parent = None
    cache_directory = None
    try:
        parent = Path(os.environ.get('RUNNER_TEMP') or tempfile.gettempdir()).resolve()
        if not parent.is_dir():
            raise OSError('runner temp parent is not a directory')
        trusted_parent = tempfile.TemporaryDirectory(
            prefix='offscript-test262-cache-root-', dir=parent)
        cache_directory = tempfile.TemporaryDirectory(
            prefix='offscript-test262-cache-', dir=trusted_parent.name)
    except OSError:
        if cache_directory is not None:
            cache_directory.cleanup()
        if trusted_parent is not None:
            trusted_parent.cleanup()
        print('test262-cache disabled: runner could not create private cache directory',
              file=sys.stderr)
        process_env['OFFSCRIPT_TEST262_CACHE_FAILURE'] = 'runner could not create private cache directory'
        yield process_env
        return
    # System temp roots such as /tmp are commonly world-writable. Put the
    # cache in a private 0700 wrapper, then make the cache a direct child of
    # that wrapper so the Rust side can safely use openat/no-follow checks.
    process_env['OFFSCRIPT_TEST262_CACHE_DIR'] = str(Path(cache_directory.name).resolve())
    process_env['OFFSCRIPT_TEST262_CACHE_PARENT'] = str(Path(trusted_parent.name).resolve())
    try:
        yield process_env
    finally:
        cache_directory.cleanup()
        trusted_parent.cleanup()


def process_failure(result):
    if result['timeout']:
        return 'timeout'
    if max(result['stdout_bytes'], result['stderr_bytes']) > 128 * 1024:
        return 'output-limit'
    if result['exit_code'] < 0 or result['exit_code'] >= 128 or 'panicked at' in result['stderr']:
        return 'compiler-crash' if result['phase'] == 'compile' else 'runtime-crash'
    return None


def classify_compile(result, negative):
    failure = process_failure(result)
    if failure:
        return failure
    error = result['stderr']
    # Only known frontend parse diagnostics can satisfy a parse-negative test.
    # Unsupported lowering, panics and invalid Wasm must never count as passes.
    syntax_error = (error.startswith('error: JAWSM parse:') or
                    bool(re.match(r'error: TypeScript [^\n]+ rejected the module graph:', error)))
    if result['exit_code']:
        if negative and negative['phase'] == 'parse' and negative['type'] == 'SyntaxError' and syntax_error:
            return 'pass'
        if syntax_error:
            return 'syntax-rejected'
        if re.search(r'not (?:yet )?supported|unsupported|not implemented', error, re.I):
            return 'unsupported-compiler'
        return 'compiler-failure'
    if negative and negative['phase'] == 'parse':
        return 'fail-expected-parse-error'
    return None


def classify_runtime(result, entry, ready, engine):
    failure = process_failure(result)
    if failure:
        return failure
    negative = entry.get('negative')
    if engine == 'quickjs' and negative and negative['phase'] == 'parse':
        # A parse error occurs before the READY marker; a SyntaxError thrown by
        # evaluated code is not an early error. Runtime negatives are blocked.
        if result['exit_code'] and ready not in result['stdout'].splitlines() and result['stderr'].startswith('SyntaxError:'):
            return 'pass' if negative['type'] == 'SyntaxError' else 'fail-error-type'
        return 'fail-expected-parse-error'
    if result['exit_code']:
        if engine == 'quickjs' and result['stderr'].startswith('SyntaxError:') and ready not in result['stdout'].splitlines():
            return 'syntax-rejected'
        if 'raw' not in entry['flags'] and ready not in result['stdout'].splitlines():
            return 'harness-setup-failure'
        return 'runtime-failure'
    if 'async' in entry['flags']:
        lines = result['stdout'].splitlines()
        if any(line.startswith(ASYNC_FAIL) for line in lines):
            return 'fail-async'
        if lines.count(ASYNC_PASS) != 1:
            return 'fail-async-completion'
    return 'pass'


def structured_outcome(step):
    try:
        result = json.loads(step['stdout'])
        if (not isinstance(result, dict) or result.get('protocol') != 1 or
                result.get('status') not in {'pass', 'throw', 'error', 'trap'} or
                result.get('phase') not in {'parse', 'compile', 'initialization', 'harness', 'runtime', 'resolution'} or
                not isinstance(result.get('stdout'), str) or
                result.get('error_type') is not None and not isinstance(result['error_type'], str)):
            return None
        return result
    except (ValueError, TypeError):
        return None


def classify_structured(step, entry):
    failure = process_failure(step)
    if failure:
        return failure
    value = structured_outcome(step)
    if step['exit_code'] or value is None:
        return 'adapter-protocol-failure'
    negative = entry.get('negative')
    phase, status = value['phase'], value['status']
    allowed = {'parse', 'compile', 'harness'} if step['phase'] == 'compile' else {'compile', 'initialization', 'harness', 'runtime', 'resolution'}
    if phase not in allowed:
        return 'adapter-protocol-failure'
    if step['phase'] != 'compile' and phase == 'compile' and status != 'error':
        return 'adapter-protocol-failure'
    if status == 'throw':
        if negative and phase == negative['phase']:
            return 'pass' if value['error_type'] == negative['type'] else 'fail-error-type'
        if phase in {'initialization', 'harness'}:
            return 'harness-setup-failure'
        return 'syntax-rejected' if phase == 'parse' else 'runtime-failure'
    if status in {'error', 'trap'}:
        if phase in {'initialization', 'harness'}:
            return 'harness-setup-failure'
        if phase == 'compile':
            return 'unsupported-compiler' if re.search(r'not (?:yet )?supported|unsupported|not implemented', value.get('diagnostic') or '', re.I) else 'compiler-failure'
        return 'runtime-crash'
    if step['phase'] == 'compile':
        if phase != 'compile':
            return 'adapter-protocol-failure'
        return 'fail-expected-parse-error' if negative and negative['phase'] == 'parse' else None
    if phase not in {'runtime', 'resolution'}:
        return 'adapter-protocol-failure'
    if negative:
        return 'fail-expected-' + negative['phase'] + '-error'
    if 'async' in entry['flags']:
        lines = value['stdout'].splitlines()
        if any(line.startswith(ASYNC_FAIL) for line in lines):
            return 'fail-async'
        if lines.count(ASYNC_PASS) != 1:
            return 'fail-async-completion'
    return 'pass'


def execute(suite, entry, mode, engine, executable, timeout, work, env, time_tool, adapter='legacy'):
    result = {'path': entry['path'], 'mode': mode, 'engine': engine,
              'category': entry['category'], 'scope': entry['scope'],
              'features': entry.get('features', []), 'flags': entry.get('flags', []),
              'negative': entry.get('negative'), 'source_sha256': entry['sha256']}
    result.update(ownership(entry))
    source_bytes = (suite / 'test' / entry['path']).read_bytes()
    source = source_bytes.decode('utf-8')
    if digest(source_bytes) != entry['sha256']:
        raise ValueError('suite changed during run: ' + entry['path'])
    del source_bytes
    if 'metadata_error' in entry:
        return dict(result, status='harness-blocked', reason=entry['metadata_error'])
    try:
        harness = harness_source(suite, entry)
    except ValueError as error:
        return dict(result, status='harness-blocked', reason=str(error))
    structured = adapter == 'structured' and engine == 'offscript'
    blocker = adapter_blocker(entry, source, harness, engine, structured)
    if blocker:
        return dict(result, status='harness-blocked', reason=blocker)
    if structured and 'CanBlockIsFalse' in entry['flags']:
        harness = CANNOT_BLOCK + harness
    ready = '__OFFSCRIPT_TEST262_READY_' + digest((entry['path'] + ':' + mode).encode())[:20]
    prepared = assemble(source, harness, mode, ready)
    prepared_bytes = prepared.encode('utf-8')
    result['prepared_sha256'] = digest(prepared_bytes)
    result['processes'] = []
    with tempfile.TemporaryDirectory(prefix='case-', dir=work) as temporary:
        directory = Path(temporary)
        source_path = directory / 'test.js'
        # The structured adapter passes source and harness in request.json.
        if not structured:
            source_path.write_bytes(prepared_bytes)
        del prepared_bytes
        if engine == 'offscript':
            wasm = directory / 'test.wasm'
            if structured:
                request = {'source': source, 'harness': harness, 'strict': mode == 'strict', 'raw': mode == 'raw'}
                # The executor resolves imports and import() against the test.
                request['path'] = str((suite / 'test' / entry['path']).resolve())
                if mode == 'module':
                    request['module'] = True
                source_path = directory / 'request.json'
                source_path.write_text(json.dumps(request))
                result['request_sha256'] = file_hash(source_path)
                command = [executable, 'test262', 'compile', source_path, wasm]
            else:
                command = [executable, 'compile', source_path, '-o', wasm]
            step = invoke(command, directory, 'compile', timeout, env, time_tool)
            result['processes'].append(step)
            status = classify_structured(step, entry) if structured else classify_compile(step, entry.get('negative'))
            if status is None:
                if not wasm.is_file():
                    status = 'compiler-failure'
                else:
                    result['wasm_bytes'] = wasm.stat().st_size
                    result['wasm_sha256'] = file_hash(wasm)
                    command = [executable, 'test262', 'run', wasm] if structured else [executable, 'run', wasm, '--gc-heap-mib', '2']
                    step = invoke(command, directory, 'execute', timeout, env, time_tool)
                    result['processes'].append(step)
                    status = classify_structured(step, entry) if structured else classify_runtime(step, entry, ready, engine)
        else:
            step = invoke([executable, '--script', source_path], directory, 'execute', timeout, env, time_tool)
            result['processes'].append(step)
            status = classify_runtime(step, entry, ready, engine)
    result['status'] = status
    for process in result['processes']:
        for stream in ('stdout', 'stderr'):
            if len(process[stream]) > 6000:
                process[stream] = process[stream][:3000] + '\n[truncated]\n' + process[stream][-3000:]
    return result


def execute_batch(suite, tasks, executable, timeout, work, env, time_tool):
    """Preflight cases, then split failed compilations under a bounded budget."""
    rows, candidates = [], []
    for entry, mode, engine in tasks:
        source_bytes = (suite / 'test' / entry['path']).read_bytes()
        if digest(source_bytes) != entry['sha256']:
            raise ValueError('suite changed during run: ' + entry['path'])
        source = source_bytes.decode('utf-8')
        try:
            harness = harness_source(suite, entry)
        except ValueError:
            harness = None
        if ('metadata_error' in entry or harness is None or mode == 'module' or 'import(' in source or
                adapter_blocker(entry, source, harness, engine, True)):
            rows.append(execute(suite, entry, mode, engine, executable, timeout, work, env, time_tool, 'structured'))
            continue
        if engine == 'offscript' and 'CanBlockIsFalse' in entry['flags']:
            harness = CANNOT_BLOCK + harness
        ready = '__OFFSCRIPT_TEST262_READY_' + digest((entry['path'] + ':' + mode).encode())[:20]
        request = {'source': source, 'harness': harness, 'strict': mode == 'strict', 'raw': mode == 'raw'}
        row = {'path': entry['path'], 'mode': mode, 'engine': engine,
               'category': entry['category'], 'scope': entry['scope'],
               'features': entry.get('features', []), 'flags': entry.get('flags', []),
               'negative': entry.get('negative'), 'source_sha256': entry['sha256'],
               'prepared_sha256': digest(assemble(source, harness, mode, ready).encode('utf-8')),
               'request_sha256': digest(json.dumps(request).encode()), 'processes': []}
        row.update(ownership(entry))
        candidates.append((entry, mode, engine, row, request))
    if not candidates:
        return rows

    def retry(items):
        result = []
        for entry, mode, engine, _, _ in items:
            row = execute(suite, entry, mode, engine, executable, timeout, work, env, time_tool, 'structured')
            row['batch_fallback'] = True
            result.append(row)
        return result

    def invoke_requests(operation, items):
        with tempfile.TemporaryDirectory(prefix='batch-', dir=work) as temporary:
            directory = Path(temporary)
            input_path = directory / 'requests.json'
            input_path.write_text(json.dumps([item[4] for item in items]))
            return invoke([executable, 'test262', operation, input_path], directory,
                          'compile' if operation == 'preflight' else 'execute', timeout, env, time_tool)

    def outcomes_for(step, items, phase):
        try:
            outcomes = json.loads(step['stdout'])
            if (process_failure(step) or step['exit_code'] != 0 or
                    not isinstance(outcomes, list) or len(outcomes) != len(items)):
                return None
            for outcome, (entry, _, _, _, _) in zip(outcomes, items):
                fake = {'phase': phase, 'timeout': False, 'exit_code': 0, 'stderr': '',
                        'stderr_bytes': 0, 'stdout': json.dumps(outcome), 'stdout_bytes': 0}
                if structured_outcome(fake) is None or classify_structured(fake, entry) == 'adapter-protocol-failure':
                    return None
            return outcomes
        except (ValueError, TypeError):
            return None

    preflight = invoke_requests('preflight', candidates)
    checked = outcomes_for(preflight, candidates, 'compile')
    if checked is None:
        retried = retry(candidates)
        retried[0]['preflight_process'] = preflight
        rows.extend(retried)
        return rows

    eligible = []
    for outcome, item in zip(checked, candidates):
        entry, _, _, row, _ = item
        fake = {'phase': 'compile', 'timeout': False, 'exit_code': 0, 'stderr': '',
                'stderr_bytes': 0, 'stdout': json.dumps(outcome), 'stdout_bytes': 0}
        status = classify_structured(fake, entry)
        # A parse-negative input which parsed successfully must still pass the
        # ordinary compiler before it can be classified as an expected failure.
        if outcome['phase'] == 'compile' and outcome['status'] == 'pass':
            if (entry.get('negative') or {}).get('phase') == 'parse':
                rows.extend(retry([item]))
            else:
                eligible.append(item)
        else:
            row['status'] = status
            row['preflight_outcome'] = outcome
            rows.append(row)

    # Limit whole-module retries to prevent pathological groups from causing
    # unbounded compilation work. Timeout/crash/protocol errors do not split.
    budget = [8]
    def run_group(items):
        if len(items) == 1 or budget[0] == 0:
            return retry(items)
        budget[0] -= 1
        step = invoke_requests('batch', items)
        outcomes = outcomes_for(step, items, 'execute')
        if outcomes is not None:
            result = []
            for outcome, (entry, _, _, row, _) in zip(outcomes, items):
                fake = {'phase': 'execute', 'timeout': False, 'exit_code': 0, 'stderr': '',
                        'stderr_bytes': 0, 'stdout': json.dumps(outcome), 'stdout_bytes': 0}
                row['status'] = classify_structured(fake, entry)
                row['batch_size'] = len(items)
                row['outcome'] = outcome
                result.append(row)
            result[0]['processes'].append(step)
            return result
        if (not process_failure(step) and step['exit_code'] != 0 and budget[0] > 0 and
                'OFFSCRIPT_TEST262_BATCH_COMPILE_ERROR' in step['stderr'].splitlines()):
            mid = len(items) // 2
            result = run_group(items[:mid]) + run_group(items[mid:])
        else:
            result = retry(items)
        result[0].setdefault('batch_attempts', []).append(step)
        return result

    if eligible:
        rows.extend(run_group(eligible))
    # Attribute each shared process only once in the result stream.
    rows[-len(candidates)]['preflight_process'] = preflight
    return rows


class SummaryAccumulator:
    """Keep status counts and one pass bit per file, not every process trace."""
    def __init__(self):
        self.engines = {}

    def add(self, row):
        state = self.engines.setdefault(row['engine'], {
            'variants': 0, 'statuses': Counter(), 'files': {}, 'files_all_pass': 0,
            'breakdown': {field: defaultdict(Counter) for field in
                          ('category', 'scope', 'features', 'mode', 'phase')}})
        state['variants'] += 1
        state['statuses'][row['status']] += 1
        for field, groups in state['breakdown'].items():
            values = (row.get('features') or ['(untagged)']) if field == 'features' else [
                (row.get('negative') or {}).get('phase', 'positive') if field == 'phase' else row[field]]
            for value in values:
                groups[value][row['status']] += 1
        path = row['path']
        passed = row['status'] == 'pass'
        previous = state['files'].get(path)
        if previous is None:
            state['files'][path] = passed
            state['files_all_pass'] += int(passed)
        elif previous and not passed:
            state['files'][path] = False
            state['files_all_pass'] -= 1

    def snapshot(self):
        result = {}
        for engine, state in sorted(self.engines.items()):
            breakdown = {field: {key: dict(value) for key, value in sorted(groups.items())}
                         for field, groups in state['breakdown'].items()}
            result[engine] = {'variants':state['variants'], 'statuses':dict(state['statuses']),
                              'files':len(state['files']), 'files_all_selected_variants_pass':state['files_all_pass'],
                              'breakdown':breakdown}
        return result


def summarize(rows):
    accumulator = SummaryAccumulator()
    for row in rows:
        accumulator.add(row)
    return accumulator.snapshot()


def adapter_hash(source, bootstrap=None):
    """Allow scheduling/reporting edits without reusing results from changed semantics."""
    functions = {'digest', 'file_hash', 'harness_source', 'adapter_blocker', 'assemble',
                 'invoke', 'process_failure', 'classify_compile', 'classify_runtime',
                 'structured_outcome', 'classify_structured', 'execute', 'execute_batch'}
    constants = {'BOOTSTRAP', 'PINNED_DETACH_ARRAY_BUFFER_HELPER', 'ASYNC_PASS', 'ASYNC_FAIL'}
    nodes = []
    for node in ast.parse(source).body:
        if isinstance(node, ast.FunctionDef) and node.name in functions:
            nodes.append(node)
        elif isinstance(node, ast.Assign) and any(isinstance(t, ast.Name) and t.id in constants for t in node.targets):
            nodes.append(node)
    serialized = '\n'.join(ast.dump(n, include_attributes=False) for n in nodes)
    if bootstrap is None:
        bootstrap = BOOTSTRAP
    if isinstance(bootstrap, str):
        bootstrap = bootstrap.encode()
    return digest(serialized.encode() + b'\n' + bootstrap)


def harness_hashes(suite, selected):
    """Hash every JS helper and each selected include, using portable names."""
    root = (suite / 'harness').resolve()
    paths = {p.resolve() for p in root.rglob('*.js') if p.is_file() and p.resolve().is_relative_to(root)}
    for entry in selected:
        for include in entry.get('includes', []):
            path = (root / include).resolve()
            if path.is_relative_to(root) and path.is_file():
                paths.add(path)
    return {str(path.relative_to(root)): file_hash(path) for path in sorted(paths)}


def prepared_snapshot_hash(report, name):
    matches = {value for path, value in report.get('hashes', {}).items()
               if Path(path).name == name}
    if len(matches) != 1:
        raise ValueError(f'prepared manifest has missing/ambiguous {name} hash')
    return next(iter(matches))


def load_prepared_manifest(directory, args):
    """Load the already validated inventory selection without reparsing metadata."""
    directory = Path(directory)
    report_path = directory / 'report.json'
    report = json.loads(report_path.read_text())
    settings = report.get('settings', {})
    if not report.get('complete') or not settings.get('inventory_only'):
        raise ValueError('prepared manifest must be a complete inventory-only run')
    if settings.get('shard_count', 1) != 1 or settings.get('shard_index', 0) != 0:
        raise ValueError('prepared manifest must contain the complete unsharded selection')
    if settings.get('engines') != ['offscript'] or settings.get('adapter') != 'structured':
        raise ValueError('prepared manifest must use structured Offscript inventory')
    if report.get('pin') != PIN:
        raise ValueError('prepared manifest Test262 pin mismatch')
    for name in ('runner.py', 'test262-bootstrap.js', 'pin.json', 'test262_groups.py', 'inventory.jsonl', 'selection.json'):
        path = directory / name
        if not path.is_file() or stream_file_hash(path) != prepared_snapshot_hash(report, name):
            raise ValueError(f'prepared manifest {name} checksum mismatch')
    if (directory / 'runner.py').read_bytes() != Path(__file__).read_bytes():
        raise ValueError('prepared manifest runner differs from current runner')
    if (directory / 'test262-bootstrap.js').read_bytes() != Path(__file__).with_name('test262-bootstrap.js').read_bytes():
        raise ValueError('prepared manifest bootstrap differs from current bootstrap')
    if (directory / 'pin.json').read_bytes() != PIN_PATH.read_bytes():
        raise ValueError('prepared manifest pin snapshot differs from current pin')
    groups_path = Path(__file__).with_name('test262_groups.py')
    if (directory / 'test262_groups.py').read_bytes() != groups_path.read_bytes():
        raise ValueError('prepared manifest grouping snapshot differs from current code')
    manifest_adapter = adapter_hash((directory / 'runner.py').read_text(), (directory / 'test262-bootstrap.js').read_bytes())
    if report.get('adapter_sha256') != manifest_adapter or manifest_adapter != adapter_hash(Path(__file__).read_text(), BOOTSTRAP):
        raise ValueError('prepared manifest adapter implementation differs from current runner')
    bootstrap_digest = stream_file_hash(directory / 'test262-bootstrap.js')
    if report.get('adapter_bootstrap_sha256') != bootstrap_digest:
        raise ValueError('prepared manifest bootstrap provenance mismatch')
    for key, actual in (('scopes', args.scopes), ('sample_per_group', args.sample_per_group),
                        ('seed', args.seed), ('group', args.group), ('path', args.path),
                        ('jobs', args.jobs), ('timeout', args.timeout)):
        if settings.get(key) != actual:
            raise ValueError(f'prepared manifest setting mismatch for {key}')
    selection = json.loads((directory / 'selection.json').read_text())
    variants_count = sum(len(entry['variants']) for entry in selection)
    if (len(selection) != report.get('selected_files') or
            variants_count != report.get('selected_variants_per_engine')):
        raise ValueError('prepared manifest selection denominator mismatch')
    return report, selection


def verify_selected_sources(suite, selected):
    """Check worker inputs against the authenticated manifest without hashing unrelated files."""
    root = suite.resolve()
    for entry in selected:
        path = (suite / 'test' / entry['path']).resolve()
        if not path.is_relative_to(root) or not path.is_file():
            raise ValueError(f'invalid/missing selected Test262 source: {entry["path"]}')
        if stream_file_hash(path) != entry['sha256']:
            raise ValueError(f'selected Test262 source checksum mismatch: {entry["path"]}')


def previous_harness_hashes(report):
    """Extract the helper snapshot from current or pre-snapshot reports."""
    if 'harness_hashes' in report:
        return report['harness_hashes']
    result = {}
    suite_name = 'test262-' + report['pin']['revision']
    for name, value in report['hashes'].items():
        parts = Path(name).parts
        for index in range(len(parts) - 2):
            if parts[index:index + 2] == (suite_name, 'harness'):
                relative = Path(*parts[index + 2:])
                if relative.suffix == '.js':
                    result[str(relative)] = value
                break
    return result


def snapshot_binary_hash(hashes, setting):
    """Find the recorded executable even if its original path is now a symlink."""
    path = Path(setting)
    for candidate in (str(path.resolve()), os.path.abspath(path)):
        if candidate in hashes:
            return hashes[candidate]
    raise ValueError('recorded executable path missing from report')


def recorded_snapshot_hash(report, previous, name):
    """Find a report's own snapshot digest after the report is relocated."""
    hashes = report['hashes']
    # Older in-place reports and fixtures may not record the output setting.
    current = str(previous / name)
    if current in hashes:
        return hashes[current]
    output = report.get('settings', {}).get('output')
    if output is not None:
        parts = Path(output).parts
        matches = [digest for path, digest in hashes.items()
                   if Path(path).name == name and
                   (not parts or Path(path).parent.parts[-len(parts):] == parts)]
    else:
        matches = [digest for path, digest in hashes.items() if Path(path).name == name]
    if not matches or len(set(matches)) != 1:
        raise ValueError(f'missing or ambiguous recorded {name} snapshot')
    return matches[0]


def iter_reuse_results(previous, selected, engines, binaries, timeout, hashes, adapter='legacy', current_harness=None,
                       unoptimized=False):
    previous = previous.resolve()
    old = json.loads((previous / 'report.json').read_text())
    if bool(old['settings'].get('unoptimized')) != unoptimized:
        raise ValueError('cannot reuse results from a different compiler configuration')
    snapshot = previous / 'runner.py'
    if file_hash(snapshot) != recorded_snapshot_hash(old, previous, 'runner.py'):
        raise ValueError('previous runner snapshot changed')
    bootstrap_snapshot = previous / 'test262-bootstrap.js'
    if (not bootstrap_snapshot.is_file() or
            file_hash(bootstrap_snapshot) != recorded_snapshot_hash(old, previous, 'test262-bootstrap.js')):
        raise ValueError('previous bootstrap snapshot missing or changed')
    old_adapter = adapter_hash(snapshot.read_text(), bootstrap_snapshot.read_bytes())
    current_adapter = adapter_hash(Path(__file__).read_text(), BOOTSTRAP)
    if old.get('adapter_sha256') != old_adapter or old_adapter != current_adapter:
        raise ValueError('cannot reuse results from a different adapter implementation')
    if old.get('adapter_bootstrap_sha256') != file_hash(bootstrap_snapshot):
        raise ValueError('previous bootstrap provenance mismatch')
    if old['pin'] != PIN or old['settings']['timeout'] != timeout:
        raise ValueError('cannot reuse different suite/timeout settings')
    if old['settings'].get('adapter', 'legacy') != adapter:
        raise ValueError('cannot reuse a different adapter protocol')
    if current_harness is None:
        raise ValueError('cannot reuse results without a current harness snapshot')
    old_harness = previous_harness_hashes(old)
    result_digest = old.get('results_sha256')
    prefix_bytes = old.get('results_bytes')
    if prefix_bytes is not None:
        if old.get('complete') or result_digest is None:
            raise ValueError('invalid results checkpoint')
        actual_digest = stream_prefix_hash(previous / 'results.jsonl', prefix_bytes)
    else:
        actual_digest = stream_file_hash(previous / 'results.jsonl') if result_digest is not None else None
    if result_digest is not None and actual_digest != result_digest:
        raise ValueError('previous completed results changed')
    for engine in engines:
        old_hash = snapshot_binary_hash(old['hashes'], old['settings'][engine])
        if stream_file_hash(binaries[engine]) != old_hash:
            raise ValueError('cannot reuse results from a different executable')
    for filename in ('report.json', 'runner.py', 'test262-bootstrap.js', 'results.jsonl'):
        hashes[str(previous / filename)] = stream_file_hash(previous / filename)
    wanted = {(e['path'], mode, engine): e for e in selected for mode in e['variants'] for engine in engines}
    seen = set()
    with (previous / 'results.jsonl').open('rb') as source:
        while prefix_bytes is None or source.tell() < prefix_bytes:
            limit = -1 if prefix_bytes is None else prefix_bytes - source.tell()
            raw_line = source.readline(limit)
            if not raw_line:
                break
            if prefix_bytes is not None and not raw_line.endswith(b'\n'):
                raise ValueError('results checkpoint does not end on a row boundary')
            line = raw_line.decode('utf-8')
            try:
                row = json.loads(line)
            except json.JSONDecodeError as error:
                if not old.get('complete') and not line.endswith('\n'):
                    break  # An interrupted write can leave one trailing partial row.
                raise ValueError('invalid reused result row') from error
            key = row['path'], row['mode'], row['engine']
            if key not in wanted:
                continue
            if key in seen or row['source_sha256'] != wanted[key]['sha256']:
                raise ValueError('duplicate or changed test in reused results')
            test = wanted[key]
            if 'raw' not in test.get('flags', []):
                needed = ['assert.js', 'sta.js', *test.get('includes', [])]
                if 'async' in test.get('flags', []):
                    needed.append('doneprintHandle.js')
                for helper in needed:
                    helper = os.path.normpath(helper)
                    if helper not in current_harness or old_harness.get(helper) != current_harness[helper]:
                        raise ValueError(f'cannot reuse results with changed or unverified harness script: {helper}')
            seen.add(key)
            row.update(ownership(wanted[key]))
            row['reused_from'] = str(previous)
            # A later checksum cannot authenticate an earlier unhashed source.
            prior = row.get('reused_integrity', 'sha256')
            row['reused_integrity'] = 'sha256' if result_digest is not None and prior == 'sha256' else 'legacy-unhashed'
            yield row


def reuse_results(*args, **kwargs):
    return list(iter_reuse_results(*args, **kwargs))


def main():
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--fetch', action='store_true', help='download/verify the pinned archive')
    p.add_argument('--inventory-only', action='store_true')
    p.add_argument('--adapter', choices=['legacy', 'structured'], default='structured', help='structured requires the test262 CLI entrypoint; legacy preserves earlier baselines')
    p.add_argument('--output', type=Path, required=True)
    p.add_argument('--prepared-manifest', type=Path,
                   help='reuse a verified inventory-only manifest instead of reparsing Test262 metadata')
    p.add_argument('--engines', nargs='+', choices=['offscript', 'quickjs'], default=['offscript'])
    p.add_argument('--reuse-results', type=Path, help='reuse completed matching results from an earlier/interrupted run')
    p.add_argument('--merge-results', nargs='+', type=Path, default=[], help='merge disjoint completed shards; execute any remaining selected cases')
    p.add_argument('--group', action='append', choices=GROUPS, default=[], help='implementation ownership group; repeatable')
    p.add_argument('--shard-count', type=int, default=1)
    p.add_argument('--shard-index', type=int, default=0, help='zero-based stable file shard')
    p.add_argument('--offscript', type=Path, default=ROOT / 'target/release/offscript')
    p.add_argument('--quickjs', type=Path, default=ROOT / 'target/tools/quickjs/quickjs-2026-06-04/qjs')
    p.add_argument('--scopes', nargs='+', choices=['core', 'annexB', 'proposals', 'intl402', 'staging', 'harness'], default=['core', 'annexB'])
    p.add_argument('--sample-per-group', type=int, default=8, help='per category/negative-phase stratum; 0 selects all')
    p.add_argument('--seed', default='offscript-test262-v1')
    p.add_argument('--path', action='append', default=[], help='exact test path or directory under test/; repeatable')
    p.add_argument('--jobs', type=int, default=4)
    p.add_argument('--batch-size', type=int, default=1, help='experimental structured Offscript batch size (1 to 32)')
    p.add_argument('--timeout', type=float, default=20)
    p.add_argument('--wasmtime-cache', action='store_true',
                   help='enable the Linux Test262-only ephemeral per-run Wasmtime cache')
    p.add_argument('--wasmtime-cache-dir', type=Path,
                   help='keep the Wasmtime cache in this local directory across runs (implies --wasmtime-cache)')
    p.add_argument('--inventory-cache', type=Path,
                   help='reuse a verified inventory from this directory, saved by the first run; '
                        'later runs verify only selected sources and harness files')
    p.add_argument('--unoptimized', action='store_true',
                   help='compile without optional optimization passes: faster, but not the shipping configuration')
    args = p.parse_args()
    if args.wasmtime_cache_dir is not None:
        args.wasmtime_cache = True
    if len(set(args.engines)) != len(args.engines):
        p.error('duplicate engines are not allowed')
    if args.jobs < 1 or args.timeout <= 0 or args.sample_per_group < 0:
        p.error('positive jobs/timeout and nonnegative sample size required')
    if args.shard_count < 1 or not 0 <= args.shard_index < args.shard_count:
        p.error('shard count must be positive and index in [0, count)')
    if args.wasmtime_cache and (args.inventory_only or args.engines != ['offscript'] or args.adapter != 'structured'):
        p.error('--wasmtime-cache requires a structured Offscript execution run')
    if args.unoptimized and (args.inventory_only or args.engines != ['offscript'] or args.adapter != 'structured'):
        p.error('--unoptimized requires a structured Offscript execution run')
    if args.inventory_cache and args.prepared_manifest:
        p.error('--inventory-cache and --prepared-manifest are alternatives')
    if not 1 <= args.batch_size <= 32 or (args.batch_size > 1 and (args.inventory_only or args.engines != ['offscript'] or args.adapter != 'structured')):
        p.error('--batch-size must be 1 to 32 and batching requires a structured Offscript execution run')
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if (out / 'report.json').exists():
        p.error('choose a fresh output directory')
    cached = cached_inventory(args.inventory_cache) if args.inventory_cache and not args.fetch else None
    # A cached inventory was saved after full verification; selected sources and
    # helpers are checked against it below instead of rehashing the whole suite.
    suite = SUITE if cached else fetch(download=args.fetch, verify_files=args.prepared_manifest is None)
    if not suite.is_dir():
        p.error('pinned suite missing; use --fetch')
    started = time.time()
    manifest_report = None
    if args.prepared_manifest:
        manifest_report, entries = load_prepared_manifest(args.prepared_manifest, args)
        selected = entries
    else:
        if cached:
            entries = cached[0]
        else:
            entries = inventory(suite)
            if args.inventory_cache:
                store_inventory(args.inventory_cache, entries, harness_hashes(suite, entries))
        selected = select(entries, args.scopes, args.sample_per_group, args.seed, args.path)
        if args.group:
            selected = [e for e in selected if e['work_group'] in args.group]
    selected = shard(selected, args.shard_index, args.shard_count)
    if not selected:
        p.error('no selected tests')
    if manifest_report is not None or cached:
        verify_selected_sources(suite, selected)
    if manifest_report is None:
        with (out / 'inventory.jsonl').open('w') as file:
            for entry in entries:
                file.write(json.dumps(entry) + '\n')
    else:
        manifest_inventory = Path(args.prepared_manifest) / 'inventory.jsonl'
        if args.inventory_only:
            shutil.copyfile(manifest_inventory, out / 'inventory.jsonl')
        else:
            try:
                os.link(manifest_inventory, out / 'inventory.jsonl')
            except OSError:
                # Different filesystems cannot share a hard link; keep the
                # report snapshot path local to the shard in that case.
                shutil.copyfile(manifest_inventory, out / 'inventory.jsonl')
    dump(out / 'selection.json', selected)
    (out / 'runner.py').write_bytes(Path(__file__).read_bytes())
    bootstrap_path = Path(__file__).with_name('test262-bootstrap.js')
    (out / 'test262-bootstrap.js').write_bytes(bootstrap_path.read_bytes())
    (out / 'pin.json').write_bytes(PIN_PATH.read_bytes())
    groups_path = Path(__file__).with_name('test262_groups.py')
    (out / groups_path.name).write_bytes(groups_path.read_bytes())
    inventory_path = out / 'inventory.jsonl'
    hashes = {str(PIN_PATH): file_hash(PIN_PATH), str(Path(__file__)): file_hash(__file__),
              str(out / 'runner.py'): file_hash(out / 'runner.py'), str(out / 'pin.json'): file_hash(out / 'pin.json'),
              str(bootstrap_path): file_hash(bootstrap_path), str(out / 'test262-bootstrap.js'): file_hash(out / 'test262-bootstrap.js'),
              str(inventory_path): file_hash(inventory_path),
              str(out / 'selection.json'): file_hash(out / 'selection.json')}
    hashes[str(groups_path)] = file_hash(groups_path)
    hashes[str(out / groups_path.name)] = file_hash(out / groups_path.name)
    helpers = harness_hashes(suite, entries if manifest_report is not None else selected)
    if manifest_report is not None and helpers != manifest_report.get('harness_hashes'):
        raise ValueError('prepared manifest harness files differ from extracted pinned suite')
    if cached and any(cached[1].get(name) != value for name, value in helpers.items()):
        raise ValueError('cached inventory harness files differ from extracted pinned suite')
    for name, value in helpers.items():
        hashes[str((suite / 'harness' / name).resolve())] = value
    binaries = {'offscript': args.offscript.resolve(), 'quickjs': args.quickjs.resolve()}
    if not args.inventory_only:
        for engine in args.engines:
            hashes[str(binaries[engine])] = stream_file_hash(binaries[engine])
    if args.inventory_only and (args.reuse_results or args.merge_results):
        p.error('inventory-only cannot reuse or merge result rows')
    reused_log = tempfile.TemporaryFile(mode='w+t', encoding='utf-8')
    complete_keys = set()
    summary = SummaryAccumulator()
    reused_integrity = Counter()
    sources = ([args.reuse_results] if args.reuse_results else []) + args.merge_results
    for previous in sources:
        if previous in args.merge_results and not json.loads((previous / 'report.json').read_text())['complete']:
            p.error('merge requires completed shards; use --reuse-results for an interrupted run')
        for row in iter_reuse_results(previous, selected, args.engines, binaries, args.timeout, hashes, args.adapter, helpers,
                                      args.unoptimized):
            key = row['path'], row['mode'], row['engine']
            if key in complete_keys:
                p.error('overlapping reused/merged results')
            complete_keys.add(key)
            summary.add(row)
            reused_integrity[row['reused_integrity']] += 1
            reused_log.write(json.dumps(row) + '\n')
    reused_count = len(complete_keys)
    report = {'complete': False, 'pin': PIN, 'settings': json.loads(json.dumps(vars(args), default=str)),
              'started_unix': started, 'hashes': hashes, 'adapter_sha256': adapter_hash(Path(__file__).read_text()),
              'adapter_bootstrap_sha256': file_hash(out / 'test262-bootstrap.js'),
              'reused_variants': reused_count,
              'reused_integrity': dict(reused_integrity),
              'harness_hashes': helpers,
              'inventory_files': (manifest_report['inventory_files'] if manifest_report else len(entries)),
              'inventory_scopes': (manifest_report['inventory_scopes'] if manifest_report else
                                   dict(Counter(e['scope'] for e in entries))),
              'inventory_metadata_errors': (manifest_report['inventory_metadata_errors'] if manifest_report else
                                            [e for e in entries if 'metadata_error' in e]),
              'selected_files': len(selected), 'selected_variants_per_engine': sum(len(e['variants']) for e in selected),
              'work_groups': {group: {'title': title,
                  'files': sum(e['work_group'] == group for e in selected),
                  'variants': sum(len(e['variants']) for e in selected if e['work_group'] == group)}
                  for group, title in GROUPS.items()},
              'limitations': ['A deterministic stratified sample unless --sample-per-group 0; not a percentage of the ES specification.',
                  'Proposal classification follows features.txt in the pinned revision, not an ES-edition mapping.',
                  'Module execution and advanced $262 hooks are unmeasured adapter gaps; runtime-negative identity requires the structured Offscript adapter.',
                  'Host-hook detection is conservative and also sees references in comments, strings and included helpers.',
                  'Stock harness scripts and test bodies are unchanged; non-raw scripts receive print/$262.global bindings; legacy mode adds a readiness marker.',
                  'Standalone script runtime only; native TypeScript and WHATWG/HTTP APIs are outside this report.',
                  'Each variant/engine is a fresh process. Resource usage is per-process peak, not live guest memory.',
                  'Parallel conformance execution is not a performance benchmark.'], 'engines': {}}
    dump(out / 'report.json', report)
    print(f'Inventory: {report["inventory_files"]} files; selected {len(selected)} files / {report["selected_variants_per_engine"]} variants per engine', flush=True)
    if not args.inventory_only:
        time_tool = shutil.which('time')
        if not time_tool:
            p.error('GNU time is required')
        env = os.environ.copy()
        # Limit compilation worker multiplication; this changes scheduling only.
        env['RAYON_NUM_THREADS'] = '1'
        env['RUST_BACKTRACE'] = '0'
        env['TZ'] = 'UTC'
        for key in ('LD_PRELOAD', 'MALLOC_CONF', '_RJEM_MALLOC_CONF', 'OFFSCRIPT_TEST262_UNOPTIMIZED'):
            env.pop(key, None)
        if args.unoptimized:
            env['OFFSCRIPT_TEST262_UNOPTIMIZED'] = '1'
        tasks = [(e, mode, engine) for e in selected for mode in e['variants'] for engine in args.engines]
        pending_tasks = [(e, mode, engine) for e, mode, engine in tasks if (e['path'], mode, engine) not in complete_keys]
        print(f'Reusing {reused_count} results; scheduling {len(pending_tasks)} variants', flush=True)
        completed = reused_count
        with tempfile.TemporaryDirectory(prefix='work-', dir=out) as work, \
                wasmtime_cache_environment(env, args.wasmtime_cache, args.wasmtime_cache_dir) as process_env, \
                (out / 'results.jsonl').open('w', buffering=1) as log:
            reused_log.seek(0)
            results_hasher = hashlib.sha256()
            results_bytes = 0
            for line in reused_log:
                log.write(line)
                encoded = line.encode('utf-8')
                results_hasher.update(encoded)
                results_bytes += len(encoded)
            reused_log.close()
            with ThreadPoolExecutor(max_workers=args.jobs) as pool:
                groups = (pending_tasks[i:i + args.batch_size] for i in range(0, len(pending_tasks), args.batch_size))
                def run(group):
                    if args.batch_size > 1:
                        return execute_batch(suite, group, binaries['offscript'], args.timeout, work, process_env, time_tool)
                    e, mode, engine = group[0]
                    return [execute(suite, e, mode, engine, binaries[engine], args.timeout, work, process_env, time_tool, args.adapter)]
                batches = bounded_results(pool, groups, run, args.jobs * 2)
                for row in (row for batch in batches for row in batch):
                    summary.add(row)
                    completed += 1
                    line = json.dumps(row) + '\n'
                    log.write(line)
                    encoded = line.encode('utf-8')
                    results_hasher.update(encoded)
                    results_bytes += len(encoded)
                    if completed % 50 == 0 or completed == len(tasks):
                        log.flush()
                        report['results_sha256'] = results_hasher.hexdigest()
                        report['results_bytes'] = results_bytes
                        report['engines'] = summary.snapshot()
                        report['elapsed_seconds'] = time.time() - started
                        dump(out / 'report.json', report)
                        print(f'{completed}/{len(tasks)} variants, {report["elapsed_seconds"]:.0f}s: ' +
                              str({e: r['statuses'] for e, r in report['engines'].items()}), flush=True)
        report['engines'] = summary.snapshot()
    if args.inventory_only:
        reused_log.close()
    else:
        report['results_sha256'] = stream_file_hash(out / 'results.jsonl')
        report.pop('results_bytes', None)
    for path, expected in hashes.items():
        if stream_file_hash(path) != expected:
            raise ValueError('input changed during run: ' + path)
    report['complete'] = True
    report['elapsed_seconds'] = time.time() - started
    dump(out / 'report.json', report)
    print(f'Complete: {out / "report.json"}', flush=True)


if __name__ == '__main__':
    main()
