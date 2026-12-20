#!/usr/bin/env python3
"""CatalogPage over loopback on Linux. Write one JSON record per verified launch."""
import argparse
import concurrent.futures
import hashlib
import http.client
import json
import os
from pathlib import Path
import runpy
import shutil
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
TCP = runpy.run_path(str(HERE.parents[1] / 'scripts/bench-http-node-compare.py'))


def verify(port, route, standalone=False):
    conn = http.client.HTTPConnection('127.0.0.1', port, timeout=30)
    try:
        if route == '/json':
            body = b'{"name":"' + b'x' * 1002 + b'","count":41}'
            conn.request('POST', route, body, {'Content-Type': 'application/json'})
        else:
            conn.request('GET', route)
        response = conn.getresponse()
        data = response.read()
        if standalone:
            expected = (b'{"name":"' + b'x' * 1002 + b'","total":42}'
                        if route == '/json' else b'Hello, world!')
            if response.status != 200 or data != expected:
                raise ValueError(f'Incorrect {route} response (HTTP {response.status})')
            return
        digest = hashlib.sha256(data).hexdigest()
        if (response.status != 200 or response.getheader('x-app') != 'hono-preact-zod'
                or digest != RESPONSES[route]):
            raise ValueError(f'{route} returned HTTP {response.status}, SHA-256 {digest}')
    finally:
        conn.close()


def drive(args, port, seconds, pool, route=ROUTE):
    def client(pair):
        cpus, concurrency = pair
        cmd = ['taskset', '-c', cpus, args.generator, f'http://127.0.0.1:{port}', route,
               str(seconds), str(concurrency)]
        row = json.loads(subprocess.check_output(cmd, timeout=seconds + 45))
        if (row['path'] != route or row['concurrency'] != concurrency
                or (route == '/json' and row['body_bytes'] != 1024)
                or not row['requests'] or row['elapsed_seconds'] < seconds):
            raise ValueError(f'Incomplete load on CPUs {cpus}')
        return row
    clients = list(pool.map(client, zip(args.client_cpus, (43, 43, 42))))
    return dict(rps=sum(r['requests_per_second'] for r in clients),
                p99_ms=max(r['latency_ms']['p99'] for r in clients))


def measure_route(args, port, pool, route, standalone=False):
    verify(port, route, standalone)
    drive(args, port, 2 if standalone else 3, pool, route)
    sample = drive(args, port, 5 if standalone else 4, pool, route)
    verify(port, route, standalone)
    return sample


def launch(args, directory, arm, index, pool, restart=False, standalone_route=None):
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
    cache = directory / f'{arm}-{index}{(standalone_route or "").replace("/", "-")}'
    if not restart:
        cache.mkdir(mode=0o700)
    env = dict(os.environ, PORT=str(port), WORKERS='4', OFFSCRIPT_CACHE_DIR=str(cache),
               DENO_JOBS='4', DENO_NO_UPDATE_CHECK='1')
    peer = arm in ('node', 'deno', 'bun')
    adapters = directory if standalone_route else HERE
    if arm == 'deno':
        cmd = ['deno', 'serve', '--host=127.0.0.1', f'--port={port}', '--no-lock', '--no-config',
               '--parallel', '--node-modules-dir=manual', '--cached-only', adapters / 'deno.mjs']
    elif peer:
        cmd = [arm, adapters / f'{arm}.mjs']
    elif standalone_route:
        cmd = [directory / 'app-srv', '--listen', f'127.0.0.1:{port}', '--workers', '4']
    else:
        entry = directory / 'catalog.wasm' if arm == 'precompiled' else APP
        cmd = [args.cli, 'serve', entry, '--listen', f'127.0.0.1:{port}', '--workers', '4']
        if arm == 'whole':
            cmd.extend(['--link', 'whole'])

    log = directory / 'server.log'
    with log.open('wb') as output:
        start = time.monotonic()
        proc = subprocess.Popen(['taskset', '-c', args.server_cpus, *cmd], env=env, stdout=output, stderr=subprocess.STDOUT,
                                start_new_session=True)
    try:
        while True:
            text = log.read_text(errors='replace')
            if proc.poll() is not None or time.monotonic() - start > 90:
                raise RuntimeError(f'{arm} failed to start\n{text[-2000:]}')
            if arm == 'node' and standalone_route:
                ready = 'Listening' in text
            else:
                ready = text.count('ready') >= 4 if peer else 'Listening on http://' in text
            if ready and arm == 'deno':
                # deno serve loads the workers before it binds the shared listener.
                try:
                    with socket.create_connection(('127.0.0.1', port), timeout=1):
                        break
                except ConnectionRefusedError:
                    pass
            elif ready:
                break
            time.sleep(0.001)
        if standalone_route:
            sample = measure_route(args, port, pool, standalone_route, True)
            return dict(arm=arm, index=index, route=standalone_route, **sample,
                        peak_rss_mib=TCP['status_kib'](proc.pid, 'VmHWM') / 1024)
        verify(port, ROUTE)
        first = (time.monotonic() - start) * 1000
        durations = [0.25, 0.25, 0.5, 1, 2] if restart else [0.25, 0.25, 0.5, 1, 3, 4, 4]
        rates = [drive(args, port, duration, pool)['rps'] for duration in durations]
        for route in RESPONSES:
            verify(port, route)
        result = dict(arm=arm, index=index, restart=restart, seconds=durations, rps=rates)
        if not peer:
            result['first_ms'] = first
        if args.routes and not restart and (peer or arm == 'tiered'):
            routes = ['/fixed', '/json'] if index % 2 == 0 else ['/json', '/fixed']
            result['hono'] = {r: measure_route(args, port, pool, r) for r in routes}
        return result
    finally:
        if proc.poll() is None:
            os.killpg(proc.pid, signal.SIGTERM)
            try:
                proc.wait(5)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait()


def standalone(args, directory, pool):
    # Use the native node:http adapter and the same Fetch handler for the other three.
    (directory / 'node.mjs').write_text(TCP['NODE_SERVER'])
    app = TCP['APP']
    handler = 'const app = {}; function serve(fn) { app.fetch = fn; }\n' + app.read_text()
    (directory / 'app.mjs').write_text(handler + '\nexport default app;\n')
    for runtime in ['bun', 'deno']:
        shutil.copyfile(HERE / f'{runtime}.mjs', directory / f'{runtime}.mjs')
    subprocess.run(['taskset', '-c', args.server_cpus, args.cli, 'compile', '--runtime', 'http',
                    app, '-o', directory / 'app-srv'], check=True, stdout=subprocess.DEVNULL,
                   env=dict(os.environ, OFFSCRIPT_CACHE_DIR=str(directory / 'compile-cache')))
    modes = ['offscript', 'node', 'bun', 'deno'] if args.peers else ['offscript']
    for index in range(3):
        for route in ['/fixed', '/json']:
            for arm in modes[index:] + modes[:index]:
                print(json.dumps(launch(args, directory, arm, index, pool, standalone_route=route)), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cli', default='offscript')
    parser.add_argument('--generator', default=HERE.parents[1] / 'target/test262/http-bench')
    parser.add_argument('--server-cpus', default='12-15', help='taskset list for four workers (default 12-15)')
    parser.add_argument('--client-cpus', nargs=3, default=['6-7', '8-9', '10-11'], metavar='LIST',
                        help='one taskset list per load generator (default 6-7 8-9 10-11)')
    parser.add_argument('--peers', action='store_true', help='include Node, Bun and Deno from PATH')
    suite = parser.add_mutually_exclusive_group()
    suite.add_argument('--routes', action='store_true', help='measure Hono plaintext and JSON after SSR')
    suite.add_argument('--standalone', action='store_true', help='measure standalone handlers instead of SSR')
    args = parser.parse_args()
    os.environ.pop('OFFSCRIPT_TEST262_CACHE_DIR', None)  # Each launch controls its own cache.
    modes = ['tiered', 'whole', 'precompiled']
    if args.peers:
        modes = ['tiered', 'node', 'whole', 'bun', 'precompiled', 'deno']
    with tempfile.TemporaryDirectory() as temp, concurrent.futures.ThreadPoolExecutor(3) as pool:
        directory = Path(temp)
        if args.standalone:
            return standalone(args, directory, pool)
        subprocess.run(['taskset', '-c', args.server_cpus, args.cli, 'compile', '--runtime', 'http',
                        '--wasm', APP, '-o', directory / 'catalog.wasm'], check=True,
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
