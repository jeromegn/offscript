#!/usr/bin/env python3
"""Measure and verify complete Linux executables from the same Offscript CLI."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import select
import shutil
import subprocess
import tempfile

import serve


# The homepage quickstart. Use the same inputs as the HTTP charts below.
HELLO = '''const greet = (name: string) =>
  `Hello, ${name}!`;
console.log(greet("Offscript"));
'''


def verify_server(binary, env, catalog):
    with subprocess.Popen([binary, '--listen', '127.0.0.1:0', '--workers', '1'],
                          env=env, stderr=subprocess.PIPE, text=True) as server:
        try:
            if not select.select([server.stderr], [], [], 30)[0]:
                raise TimeoutError('no server startup message')
            line = server.stderr.readline()
            match = re.search(r'Listening on http://127\.0\.0\.1:(\d+)', line)
            if not match:
                raise RuntimeError(f'failed to start server: {line}')
            for route in serve.RESPONSES if catalog else ('/fixed', '/json'):
                serve.verify(int(match[1]), route, standalone=not catalog)
        finally:
            server.terminate()
            try:
                server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                server.kill()


def measure(cli, directory, key, source, runner):
    binary = directory / f'{key}-{runner}'
    env = dict(os.environ, OFFSCRIPT_CACHE_DIR=str(directory / 'cache'))
    cmd = [cli, 'compile']
    if key != 'hello':
        cmd += ['--runtime', 'http']
    if runner == 'full':
        cmd.append('--full-runner')
    result = subprocess.run([*cmd, source, '-o', binary], env=env, text=True, stderr=subprocess.PIPE)
    if result.returncode or f' {runner} runner,' not in result.stderr:
        raise RuntimeError(f'expected {runner} runner for {key}. Check the CLI and its companions.\n{result.stderr}')
    sections = subprocess.check_output(['readelf', '-SW', binary])
    if b'.symtab' not in sections:
        raise ValueError(f'missing symbol table in {binary}')
    if key == 'hello':
        if subprocess.check_output([binary], env=env, timeout=30) != b'Hello, Offscript!\n':
            raise ValueError('unexpected quickstart output')
    else:
        verify_server(binary, env, catalog=key == 'catalog')
    return binary.stat().st_size


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cli', default='offscript')
    args = parser.parse_args()
    if not (cli := shutil.which(args.cli)):
        parser.error(f'cannot find CLI: {args.cli}')
    os.environ.pop('OFFSCRIPT_TEST262_CACHE_DIR', None)
    cli = Path(cli).resolve()
    with cli.open('rb') as stream:
        digest = hashlib.file_digest(stream, 'sha256').hexdigest()
    with tempfile.TemporaryDirectory() as temp:
        directory = Path(temp)
        hello = directory / 'app.ts'
        hello.write_text(HELLO)
        inputs = {'hello': hello, 'http': serve.TCP['APP'], 'catalog': serve.APP}
        sizes = {key: {runner: measure(cli, directory, key, source, runner)
                       for runner in ('compact', 'full')} for key, source in inputs.items()}
    print(json.dumps(dict(cli=subprocess.check_output([cli, '--version'], text=True).strip(),
                          cli_sha256=digest, executable_bytes=sizes), indent=2))


if __name__ == '__main__':
    main()
