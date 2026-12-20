#!/usr/bin/env python3
"""CatalogPage over loopback on Linux. Write one JSON record per verified launch."""
import argparse
import concurrent.futures
import hashlib
import http.client
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
APP = HERE / 'app.mjs'
ROUTE = '/ssr?category=compute'
# Frozen response bytes from the reference app. Check before load and after tier changes.
RESPONSES = {
    ROUTE: 'f30214fb1421e58a7a2065a84e4a78fa5e7dcfd1286f2a69457fb79f3ec8f81f',
    '/fixed': '315f5bdb76d078c43b8ac0064e4a0164612b1fce77c869345bfc94c75894edd3',
    '/ssr?category=storage': '60f9bb9d4a3876b8ac9fabc04543e0a7a6002d4c750f8e301c40cf72e74d966c',
    '/ssr?category=all': '52d445733aa27e47e9ef4b6695092f651b7cc9c14293404ff2e862c7e4141817',
    '/ssr?category=%C3%A9%26%E2%98%80': '9d2d459d4ac60bc39d256fe259690c711166500f2f67011a5f7ed9c993f08922',
    '/json': 'ee5f292682130a6ddd910f08bb816acd00cfb2f8e835bc3e00768251d09ac5b8',
}
CLIENTS = [('6-7', 43), ('8-9', 43), ('10-11', 42)]
SERVER = ['taskset', '-c', '12-15']


def verify(port, route):
    conn = http.client.HTTPConnection('127.0.0.1', port, timeout=30)
    try:
        if route == '/json':
            body = b'{"name":"' + b'x' * 1002 + b'","count":41}'
            conn.request('POST', route, body, {'Content-Type': 'application/json'})
        else:
            conn.request('GET', route)
        response = conn.getresponse()
        digest = hashlib.sha256(response.read()).hexdigest()
        if (response.status != 200 or response.getheader('x-app') != 'hono-preact-zod'
                or digest != RESPONSES[route]):
            raise ValueError(f'{route} returned HTTP {response.status}, SHA-256 {digest}')
    finally:
        conn.close()


def drive(generator, port, seconds, pool):
    def client(pair):
        cpus, concurrency = pair
        cmd = ['taskset', '-c', cpus, generator, f'http://127.0.0.1:{port}', ROUTE,
               str(seconds), str(concurrency)]
        row = json.loads(subprocess.check_output(cmd, timeout=seconds + 45))
        if (row['path'] != ROUTE or row['concurrency'] != concurrency
                or not row['requests'] or row['elapsed_seconds'] < seconds):
            raise ValueError(f'Incomplete load on CPUs {cpus}')
        return row['requests_per_second']
    return sum(pool.map(client, CLIENTS))


def launch(args, directory, arm, index, pool, restart=False):
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
    cache = directory / f'{arm}-{index}'
    if not restart:
        cache.mkdir(mode=0o700)
    env = dict(os.environ, PORT=str(port), WORKERS='4', OFFSCRIPT_CACHE_DIR=str(cache),
               DENO_JOBS='4', DENO_NO_UPDATE_CHECK='1')
    peer = arm in ('node', 'deno', 'bun')
    if arm == 'deno':
        cmd = ['deno', 'serve', '--host=127.0.0.1', f'--port={port}', '--no-lock', '--no-config',
               '--parallel', '--node-modules-dir=manual', '--cached-only', HERE / 'deno.mjs']
    elif peer:
        cmd = [arm, HERE / f'{arm}.mjs']
    else:
        entry = directory / 'catalog.wasm' if arm == 'precompiled' else APP
        cmd = [args.cli, 'serve', entry, '--listen', f'127.0.0.1:{port}', '--workers', '4']
        if arm == 'whole':
            cmd.extend(['--link', 'whole'])

    log = directory / 'server.log'
    with log.open('wb') as output:
        start = time.monotonic()
        proc = subprocess.Popen(SERVER + cmd, env=env, stdout=output, stderr=subprocess.STDOUT,
                                start_new_session=True)
    try:
        while True:
            text = log.read_text(errors='replace')
            if proc.poll() is not None or time.monotonic() - start > 90:
                raise RuntimeError(f'{arm} failed to start\n{text[-2000:]}')
            if (text.count('ready') >= 4 if peer else 'Listening on http://' in text):
                break
            time.sleep(0.001)
        verify(port, ROUTE)
        first = (time.monotonic() - start) * 1000
        durations = [0.25, 0.25, 0.5, 1, 2] if restart else [0.25, 0.25, 0.5, 1, 3, 4, 4]
        rates = [drive(args.generator, port, duration, pool) for duration in durations]
        for route in RESPONSES:
            verify(port, route)
        return dict(arm=arm, index=index, restart=restart, seconds=durations, rps=rates,
                    **({} if peer else {'first_ms': first}))
    finally:
        if proc.poll() is None:
            os.killpg(proc.pid, signal.SIGTERM)
            try:
                proc.wait(5)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cli', default='offscript')
    parser.add_argument('--generator', default=HERE.parents[1] / 'target/test262/http-bench')
    parser.add_argument('--peers', action='store_true', help='include Node, Bun and Deno from PATH')
    args = parser.parse_args()
    modes = ['tiered', 'whole', 'precompiled']
    if args.peers:
        modes = ['tiered', 'node', 'whole', 'bun', 'precompiled', 'deno']
    with tempfile.TemporaryDirectory() as temp, concurrent.futures.ThreadPoolExecutor(3) as pool:
        directory = Path(temp)
        subprocess.run(SERVER + [args.cli, 'compile', '--runtime', 'http', '--wasm', APP,
                                 '-o', directory / 'catalog.wasm'], check=True,
                       env=dict(os.environ, OFFSCRIPT_CACHE_DIR=str(directory / 'compile-cache')),
                       stdout=subprocess.DEVNULL)
        for index in range(3):
            offset = index * (len(modes) // 3)
            for arm in modes[offset:] + modes[:offset]:
                print(json.dumps(launch(args, directory, arm, index, pool)), flush=True)
                if arm == 'tiered':
                    print(json.dumps(launch(args, directory, arm, index, pool, restart=True)), flush=True)


if __name__ == '__main__':
    main()
