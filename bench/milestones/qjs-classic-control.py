#!/usr/bin/env python3
"""Prepare/seal control metadata; never compile or execute an engine.

The integrator executes the emitted command arrays with the campaign's normal
measurement wrapper. Full SHA checks here are OUTSIDE known-artifact clocks.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import stat
import struct
import subprocess

ROOT = Path(__file__).resolve().parents[2]
QJS = ROOT / 'target/tools/rquickjs-sys-0.14.0/quickjs'  # scripts/quickjs-ng-source.sh
HELPER = ROOT / 'bench/milestones/qjs-classic-control.c'
STOCK_TREE = 'be7aaa16bbe96f785db3d92980817d71594343e0'
STOCK_SHA = 'fdad083813a5c57dacc58f4ec3e82daeec8d3a5619965b5bb508e2dc2f7ef3be'
FLAGS = ['-O2', '-D_GNU_SOURCE', '-DQJS_BUILD_LIBC', '-I.', '-w']
SOURCE_MAX, PAYLOAD_MAX, NAME_MAX = 64 << 20, 256 << 20, 4096
HEADER = struct.Struct('<8sIIQQ64s64s')


def require(condition, message):
    if not condition:
        raise ValueError(message)


def sha(path):
    with open(path, 'rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()


def load(path):
    return json.loads(Path(path).read_text())


def private_dir(path):
    path.mkdir(parents=True, mode=0o700, exist_ok=True)
    st = path.lstat()
    require(stat.S_ISDIR(st.st_mode) and st.st_uid == os.geteuid() and not st.st_mode & 0o077,
            'output directory must be private, owned, and not a symlink')


def save_new(path, doc):
    path = Path(path)
    private_dir(path.parent)
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_CLOEXEC, 0o600)
    with os.fdopen(fd, 'w') as f:
        json.dump(doc, f, indent=2)
        f.write('\n')


def core_identity(stock):
    require(stock['source_tree'] == STOCK_TREE and stock['sha256'] == STOCK_SHA and
            stock['cc_version'] == 'clang version 21.1.8' and stock['build_flags'] == FLAGS,
            'stock campaign provenance differs from pinned standard build')
    require(sha(stock['binary']) == STOCK_SHA, 'stock QJS binary changed')
    for name, digest in stock['source_files'].items():
        path = ROOT / name
        require(path.is_relative_to(QJS) and sha(path) == digest, 'pinned source changed: ' + name)
    return stock['source_files']


def validate_plan(plan):
    require(plan['schema'] == 'qjs-classic-build-v1', 'wrong build plan schema')
    require(sha(HELPER) == plan['inputs']['helper_sha256'] and
            sha(__file__) == plan['inputs']['controller_sha256'], 'control sources changed')
    stock = load(plan['stock_provenance'])
    require(sha(plan['stock_provenance']) == plan['stock_provenance_sha256'], 'stock provenance changed')
    require(core_identity(stock) == plan['inputs']['core_files'], 'core source identity changed')
    require(sha(plan['inputs']['compiler']) == plan['inputs']['compiler_sha256'], 'compiler changed')
    expected = '#define QJS_CLASSIC_BUILD_ID "' + plan['build_id'] + '"\n'
    require(Path(plan['build_header']).read_text() == expected, 'generated identity header changed')


def validate_build(path):
    proof = load(path)
    require(proof['schema'] == 'qjs-classic-build-seal-v1', 'wrong build seal')
    plan = load(proof['plan'])
    require(sha(proof['plan']) == proof['plan_sha256'], 'build plan changed')
    validate_plan(plan)
    require(sha(proof['binary']) == proof['sha256'] and proof['build_id'] == plan['build_id'],
            'helper executable changed')
    for lib in proof['linked_libraries']:
        require(sha(lib['path']) == lib['sha256'], 'linked library changed')
    return proof


def linked_libraries(binary):
    # Called only by seal-build, after the integrator's separately authorized
    # build. This queries the system dynamic loader, never the engine entry.
    result = subprocess.run(['ldd', str(binary)], capture_output=True, text=True, check=True)
    require('not found' not in result.stdout, 'unresolved linked library')
    paths = re.findall(r'(?:=>\s+|^\s*)(/\S+)', result.stdout, re.M)
    require(paths, 'expected dynamic library provenance')
    return [dict(path=str(Path(p).resolve()), sha256=sha(p)) for p in sorted(set(paths))], result.stdout


def inspect_artifact(path, filename, source_hash, build_id):
    # Ordinary known-artifact SHA validation is controller-side only. Do not put
    # this Python operation in the measured per-process launch chain.
    fd = os.open(path, os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, 'rb') as f:
        st = os.fstat(f.fileno())
        require(stat.S_ISREG(st.st_mode) and st.st_uid == os.geteuid() and not st.st_mode & 0o077,
                'artifact is not a private owned regular file')
        header = f.read(HEADER.size)
        require(len(header) == HEADER.size, 'truncated artifact header')
        magic, version, nn, sn, pn, source, build = HEADER.unpack(header)
        require(magic == b'QJSCBC1\0' and version == 1 and 0 < nn <= NAME_MAX and
                sn <= SOURCE_MAX and 0 < pn <= PAYLOAD_MAX and st.st_size == HEADER.size + nn + pn,
                'artifact header/size mismatch')
        name = f.read(nn)
        require(name == os.fsencode(filename) and source == source_hash.encode('ascii') and
                build == build_id.encode('ascii'), 'artifact source/filename/build identity mismatch')
        full, payload = hashlib.sha256(header + name), hashlib.sha256()
        remaining = pn
        while remaining:
            block = f.read(min(1 << 20, remaining))
            require(block, 'truncated artifact payload')
            remaining -= len(block)
            full.update(block)
            payload.update(block)
        require(not f.read(1), 'artifact has trailing bytes')
        return dict(sha256=full.hexdigest(), payload_sha256=payload.hexdigest(),
                    source_bytes=sn, payload_bytes=pn, artifact_bytes=st.st_size)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    sub = p.add_subparsers(dest='action', required=True)
    b = sub.add_parser('plan-build')
    b.add_argument('--stock-provenance', type=Path, required=True)
    b.add_argument('--compiler', type=Path, required=True)
    b.add_argument('--directory', type=Path, required=True)
    b = sub.add_parser('seal-build')
    b.add_argument('--plan', type=Path, required=True)
    b.add_argument('--output', type=Path, required=True)
    b = sub.add_parser('plan-prepare')
    b.add_argument('--build', type=Path, required=True)
    b.add_argument('--source', required=True, help='exact original filename token; do not normalize it')
    b.add_argument('--artifact', type=Path, required=True)
    b.add_argument('--output', type=Path, required=True)
    b.add_argument('script_args', nargs=argparse.REMAINDER)
    b = sub.add_parser('seal-artifact')
    b.add_argument('--plan', type=Path, required=True)
    b.add_argument('--stdout', type=Path, required=True)
    b.add_argument('--stderr', type=Path, required=True)
    b.add_argument('--exit-code', type=int, required=True)
    b.add_argument('--output', type=Path, required=True)
    b = sub.add_parser('verify-known')
    b.add_argument('--manifest', type=Path, required=True)
    b.add_argument('--source-sha256', required=True, help='expected identity from immutable campaign input manifest')
    b.add_argument('--filename', required=True)
    a = p.parse_args()
    if a.action == 'plan-build':
        stock_path = a.stock_provenance.resolve()
        stock = load(stock_path)
        files = core_identity(stock)
        cc = a.compiler.resolve()
        # Version query only; the controller never invokes a compiler build.
        version = subprocess.run([str(cc), '--version'], text=True, capture_output=True, check=True).stdout
        require(version.splitlines()[0] == stock['cc_version'], 'compiler version differs from campaign')
        directory = a.directory.resolve()
        private_dir(directory)
        inputs = dict(core_tree=STOCK_TREE, core_files=files, helper_sha256=sha(HELPER),
                      controller_sha256=sha(__file__), compiler=str(cc), compiler_sha256=sha(cc),
                      compiler_version=version, flags=FLAGS, links=['-lm', '-lpthread', '-ldl'])
        build_id = hashlib.sha256(json.dumps(inputs, sort_keys=True, separators=(',', ':')).encode()).hexdigest()
        header = directory / 'qjs-classic-build.h'
        with open(header, 'x') as f:
            f.write('#define QJS_CLASSIC_BUILD_ID "' + build_id + '"\n')
        binary = directory / 'qjs-classic-control'
        command = [str(cc), *FLAGS, '-I' + str(directory), '-o', str(binary),
                   'gen/repl.c', 'gen/standalone.c', str(HELPER), 'dtoa.c', 'libregexp.c',
                   'libunicode.c', 'quickjs.c', 'quickjs-libc.c', *inputs['links']]
        doc = dict(schema='qjs-classic-build-v1', build_id=build_id, inputs=inputs,
                   stock_provenance=str(stock_path), stock_provenance_sha256=sha(stock_path),
                   build_header=str(header), binary=str(binary), cwd=str(QJS), command=command)
        save_new(directory / 'build-plan.json', doc)
        print(json.dumps(dict(cwd=str(QJS), command=command, shell=shlex.join(command)), indent=2))
    elif a.action == 'seal-build':
        plan = load(a.plan)
        validate_plan(plan)
        libraries, ldd_text = linked_libraries(plan['binary'])
        stock = load(plan['stock_provenance'])
        stock_libs, stock_ldd = linked_libraries(stock['binary'])
        require(libraries == stock_libs, 'helper libraries differ from frozen stock QJS')
        doc = dict(schema='qjs-classic-build-seal-v1', plan=str(a.plan.resolve()),
                   plan_sha256=sha(a.plan), binary=plan['binary'], sha256=sha(plan['binary']),
                   build_id=plan['build_id'], linked_libraries=libraries, ldd=ldd_text,
                   stock_ldd=stock_ldd, standard_core_unpatched=True,
                   validation='source/metadata only; functional parity and measurements still required')
        save_new(a.output, doc)
        print(json.dumps(doc, indent=2))
    elif a.action == 'plan-prepare':
        build = validate_build(a.build)
        source_len = Path(a.source).stat().st_size
        require(source_len <= SOURCE_MAX and 0 < len(os.fsencode(a.source)) <= NAME_MAX,
                'source/filename exceeds control bounds')
        source_hash = sha(a.source)
        artifact = a.artifact.absolute()
        private_dir(artifact.parent)
        require(not artifact.exists(), 'artifact already exists')
        args = a.script_args[1:] if a.script_args[:1] == ['--'] else a.script_args
        common = [source_hash, str(artifact), a.source, *args]
        doc = dict(schema='qjs-classic-prepare-v1', build=str(a.build.resolve()), build_sha256=sha(a.build),
                   build_id=build['build_id'], filename=a.source, source_sha256=source_hash,
                   source_bytes=source_len, artifact=str(artifact), script_args=args, cwd=os.getcwd(),
                   command=[build['binary'], 'prepare', *common],
                   source_command=[build['binary'], 'source', source_hash, a.source, *args],
                   bytecode_command=[build['binary'], 'bytecode', *common])
        save_new(a.output, doc)
        print(json.dumps(doc, indent=2))
    elif a.action == 'seal-artifact':
        plan = load(a.plan)
        require(plan['schema'] == 'qjs-classic-prepare-v1' and a.exit_code == 0, 'preparation failed')
        require(sha(plan['build']) == plan['build_sha256'], 'build seal changed')
        validate_build(plan['build'])
        require(os.getcwd() == plan['cwd'] and sha(plan['filename']) == plan['source_sha256'],
                'original source or working directory changed during preparation')
        require(a.stdout.read_bytes() == b'', 'preparation executed guest output')
        lines = a.stderr.read_text().splitlines()
        require(len(lines) == 1 and lines[0].startswith('QJS_CLASSIC '), 'unexpected preparation diagnostics')
        proof = json.loads(lines[0][len('QJS_CLASSIC '):])
        meta = inspect_artifact(plan['artifact'], plan['filename'], plan['source_sha256'], plan['build_id'])
        require(proof == dict(mode='prepare', classic=True, top_level_source_compiles=1,
                              source_bytes=meta['source_bytes'], payload_bytes=meta['payload_bytes'],
                              source_sha256=plan['source_sha256'], build_id=plan['build_id'], filename=plan['filename'])
                and meta['source_bytes'] == plan['source_bytes'], 'preparation proof mismatch')
        doc = dict(schema='qjs-classic-artifact-v1', plan=str(a.plan.resolve()), plan_sha256=sha(a.plan),
                   prepare=plan, artifact=meta, prepare_proof=proof,
                   stdout_sha256=sha(a.stdout), stderr_sha256=sha(a.stderr),
                   validation_policy='known immutable artifact; controller SHA preflight outside launch clocks')
        save_new(a.output, doc)
        print(json.dumps(doc, indent=2))
    else:
        doc = load(a.manifest)
        require(doc['schema'] == 'qjs-classic-artifact-v1', 'wrong artifact manifest')
        require(sha(doc['plan']) == doc['plan_sha256'], 'preparation plan changed')
        plan = doc['prepare']
        require(plan == load(doc['plan']) and plan['source_sha256'] == a.source_sha256 and
                plan['filename'] == a.filename and os.getcwd() == plan['cwd'], 'requested artifact identity differs')
        require(sha(plan['build']) == plan['build_sha256'], 'build seal changed')
        validate_build(plan['build'])
        meta = inspect_artifact(plan['artifact'], a.filename, a.source_sha256, plan['build_id'])
        require(meta == doc['artifact'], 'artifact corruption: SHA/size mismatch; no source fallback')
        print(json.dumps(dict(cwd=plan['cwd'], command=plan['bytecode_command'],
                              source_command=plan['source_command'], native_code=False,
                              policy=doc['validation_policy'], artifact=meta), indent=2))


if __name__ == '__main__':
    try:
        main()
    except (ValueError, OSError, KeyError, subprocess.CalledProcessError) as error:
        raise SystemExit('qjs-classic-control: ' + str(error))
