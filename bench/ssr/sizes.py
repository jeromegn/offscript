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


# The --node example in the standalone compilation guide.
NODE_CLI = '''import { basename } from "node:path";

const target: string = process.argv[2] ?? "index.ts";
console.log(basename(target));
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


def measure(cli, directory, key, source):
    binary = directory / key
    env = dict(os.environ, OFFSCRIPT_CACHE_DIR=str(directory / 'cache'))
    cmd = [cli, 'compile']
    if key == 'node':
        cmd += ['--node']
    elif key != 'hello':
        cmd += ['--runtime', 'http']
    subprocess.run([*cmd, source, '-o', binary], env=env, check=True)
    sections = subprocess.check_output(['readelf', '-SW', binary])
    if b'.symtab' not in sections:
        raise ValueError(f'missing symbol table in {binary}')
    if key == 'hello':
        if subprocess.check_output([binary], env=env, timeout=30) != b'Hello, Offscript!\n':
            raise ValueError('unexpected quickstart output')
    elif key == 'node':
        if subprocess.check_output([binary, 'docs/guide.md'], env=env, timeout=30) != b'guide.md\n':
            raise ValueError('unexpected Node.js CLI output')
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
        tool = directory / 'cli.ts'
        tool.write_text(NODE_CLI)
        inputs = {'hello': hello, 'http': serve.TCP['APP'], 'catalog': serve.APP, 'node': tool}
        sizes = {key: measure(cli, directory, key, source) for key, source in inputs.items()}
    print(json.dumps(dict(cli=subprocess.check_output([cli, '--version'], text=True).strip(),
                          cli_sha256=digest, executable_bytes=sizes), indent=2))


if __name__ == '__main__':
    main()
