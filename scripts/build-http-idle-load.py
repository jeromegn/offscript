#!/usr/bin/env python3
"""Build the persistent burst client from a release Cargo JSON artifact log.

Run before benchmarks, never concurrently with timed load. Example:
  ./scripts/cargo.sh build --release --locked -j 2 --features http-quickjs \
    --bin ferroscript-http --message-format=json > target/http-build.jsonl
  python3 scripts/build-http-idle-load.py target/http-build.jsonl target/http-idle-load
"""
import argparse
import json
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parent.parent


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('artifacts', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    artifacts = {}
    for line in args.artifacts.read_text().splitlines():
        try:
            artifact = json.loads(line)
        except ValueError:
            continue
        if artifact.get('reason') != 'compiler-artifact' or artifact['profile']['opt_level'] != '3':
            continue
        for filename in artifact['filenames']:
            if filename.endswith('.rlib'):
                artifacts[artifact['target']['name']] = filename
    dependencies = ['anyhow', 'serde_json', 'tokio', 'reqwest', 'bytes']
    missing = set(dependencies) - artifacts.keys()
    if missing:
        parser.error(f'missing release dependencies: {sorted(missing)}; supply a Cargo release artifact log with --features http')
    rustc = subprocess.check_output(['rustup', 'which', '--toolchain', '1.99.0', 'rustc'], text=True).strip()
    command = [rustc, '--edition=2024', '-C', 'opt-level=2']
    for directory in sorted({str(Path(artifacts[d]).parent) for d in dependencies}):
        command += ['-L', 'dependency='+directory]
    for dependency in dependencies:
        command += ['--extern', dependency+'='+artifacts[dependency]]
    args.output.parent.mkdir(parents=True, exist_ok=True)
    command += [str(ROOT/'scripts/http-idle-load.rs'), '-o', str(args.output)]
    subprocess.run(command, check=True, env={**os.environ, 'CARGO_MANIFEST_DIR': str(ROOT)})


if __name__ == '__main__':
    main()
