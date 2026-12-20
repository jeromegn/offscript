#!/usr/bin/env python3
"""Linux process RSS with 1 and 100 live tenants. Run with taskset, redirect stdout to JSONL."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import select
import shutil
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
WORKER = """
if (globalThis.Bun || globalThis.Deno) {
  globalThis.onmessage = () => {};
  console.log = value => postMessage(value);
} else {
  const { parentPort } = await import('node:worker_threads');
  parentPort.on('message', () => {});
  console.log = value => parentPort.postMessage(value);
}
"""


def sample(cmd, env):
    proc = subprocess.Popen(cmd, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    result = {}
    try:
        for n in [1, 100]:
            if not select.select([proc.stdout], [], [], 120)[0]:
                raise TimeoutError(f'{cmd} timed out warming {n} tenants')
            if proc.stdout.readline() != f'ready {n}\n'.encode():
                raise RuntimeError(f'{cmd} failed warming {n} tenants')
            time.sleep(0.2)
            status = Path(f'/proc/{proc.pid}/status').read_text().splitlines()
            result[n] = {line.split(':')[0]: int(line.split()[1]) for line in status
                         if line.startswith(('VmRSS:', 'RssAnon:', 'Threads:'))}
            proc.stdin.write(b'\n')
            proc.stdin.flush()
        if proc.wait(30):
            raise RuntimeError(f'{cmd} failed at shutdown')
        return result
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        proc.stdin.close()
        proc.stdout.close()


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('host', type=Path, help='path to the tenant_memory executable')
    args = p.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        directory = Path(tmp)
        env = dict(os.environ, OFFSCRIPT_CACHE_DIR=str(directory / 'cache'), DENO_NO_UPDATE_CHECK='1')
        env.pop('OFFSCRIPT_TEST262_CACHE_DIR', None)  # Use the same private cache for priming and sampling.
        workers = directory / 'workers.mjs'
        shutil.copyfile(HERE / workers.name, workers)
        for app in ['webhook', 'catalog']:
            script = directory / f'{app}.js'
            subprocess.run(['bun', 'build', HERE / script.name, '--format', 'iife',
                            '--target', 'browser', '--outfile', script], check=True,
                           stdout=subprocess.DEVNULL)
            (directory / 'worker.mjs').write_text(WORKER + script.read_text())
            unit = script.with_suffix('.wasm')
            # Compile and populate the native cache in a separate process.
            subprocess.run([args.host, unit, script], env=env, check=True,
                           stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
            commands = {
                'offscript': [args.host, unit],
                'node': ['node', workers],
                'bun': ['bun', workers],
                'deno': ['deno', 'run', '--no-config', '--no-lock', '--allow-read=' + tmp, workers],
            }
            for index in range(3):
                order = list(commands)
                for name in order[index:] + order[:index]:
                    print(json.dumps(dict(app=app, runtime=name, index=index,
                                          script_sha256=hashlib.sha256(script.read_bytes()).hexdigest(),
                                          samples=sample(commands[name], env))), flush=True)


if __name__ == '__main__':
    main()
