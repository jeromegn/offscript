#!/usr/bin/env python3
"""HTTP server and `--node-compat` comparison of Offscript against Node.js 26.

Two suites, both behind docs/benchmarks.md ("HTTP server & --node-compat vs
Node.js"):

    scripts/bench-http-node-compare.py tcp        # real TCP HTTP/1.1 servers
    scripts/bench-http-node-compare.py nodecompat # identical node:* programs
    scripts/bench-http-node-compare.py report target/bench-http-live/{tcp,nodecompat}.json

`tcp`: examples/http/app.js compiled with `offscript compile --standalone
--runtime http` (the serving process never holds the compiler) against a
Node.js `node:http.createServer` server with the same routes and responses
(`node:cluster` for several workers). One worker is pinned to CPU 2 (Node: one
process on CPU 2); four workers to CPUs 2-5 (Node: four cluster workers plus
the primary on CPUs 2-5). target/test262/http-bench generates load from CPUs
6,7 (three clients on CPUs 6-11 for four workers, since one 2-thread client
saturates near 150k req/s), checks each route's exact response before the timed window, and fails on
any non-200 response during it. Per server start: idle RSS (after startup and
correctness requests, before any load), a 2 s warmup, then 5 s at each
concurrency; peak RSS is VmHWM summed over the server's process tree.

`nodecompat`: one ES module, byte-identical for both runtimes, built on
node:http, node:crypto, node:zlib, node:stream, node:async_hooks and
node:perf_hooks. Only the request transport differs, and it is reported:
  - Offscript `--node-compat` has no TCP listener for node:http; each Web
    Request goes through `http.Server#handleFetch` (in process).
  - Node.js `inproc` drives the same server in process: an IncomingMessage and
    a ServerResponse whose write/end are captured into a Web Response (the
    light-my-request technique; it skips Node's header serialisation, so it
    favours Node).
  - Node.js `tcp` sends each request through loopback TCP with the client
    (`fetch`) in the same process, for reference.
Routes: `api` (GET, URL parse, JSON response), `mw` (three middlewares, an
AsyncLocalStorage context, HMAC-SHA256 signing and an async gzip of a 4 KB JSON
payload), and `soak` (AES-256-GCM round trip, HMAC-SHA256, a streaming
pipeline(gzip -> gunzip), an AsyncLocalStorage check and a performance mark).
Requests run in batches of 50 concurrent; latency is per request from
dispatch to the last body byte. Peak RSS is the whole process (wait4). Every
response is checked (status and body or signature), and every 25th is fully
decoded and verified; ALS context leaks fail the run.

Scratch files and results stay in target/bench-http-live/ (`--out`).
"""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import signal
import socket
import statistics
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / 'target/bench-http-live'
OFFSCRIPT = ROOT / 'target/test262/offscript'
HTTP_BENCH = ROOT / 'target/test262/http-bench'
NODE = ROOT / 'target/tools/node-v26.13.0/bin/node'
APP = ROOT / 'examples/http/app.js'

NODE_SERVER = r"""
import http from 'node:http';
import cluster from 'node:cluster';
const workers = Number(process.env.WORKERS || 1);
const port = Number(process.env.PORT);
function handler(req, res) {
  const path = req.url;
  if (path === '/' || path === '/fixed') {
    res.setHeader('content-type', 'text/plain;charset=UTF-8');
    res.end('Hello, world!');
  } else if (path === '/headers') {
    res.setHeader('content-type', 'text/plain;charset=UTF-8');
    res.end('Hello, ' + (req.headers['x-name'] || 'world') + '!');
  } else if (path === '/json') {
    const chunks = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => {
      const value = JSON.parse(Buffer.concat(chunks).toString());
      res.setHeader('content-type', 'application/json');
      res.end(JSON.stringify({ name: value.name, total: value.count + 1 }));
    });
  } else {
    res.statusCode = 404;
    res.end('Not found');
  }
}
if (workers > 1 && cluster.isPrimary) {
  for (let i = 0; i < workers; i++) cluster.fork();
  let ready = 0;
  cluster.on('listening', () => { if (++ready === workers) console.log('Listening'); });
} else {
  http.createServer(handler).listen(port, '127.0.0.1', () => { if (workers === 1) console.log('Listening'); });
}
"""

NODE_COMPAT = r"""
import http from 'node:http';
import crypto from 'node:crypto';
import zlib from 'node:zlib';
import { pipeline, Readable, Writable } from 'node:stream';
import { AsyncLocalStorage, AsyncResource } from 'node:async_hooks';
import { performance } from 'node:perf_hooks';

const [route, total, transport] = process.argv.slice(2);
const N = Number(total);
const BATCH = 50;
const WARMUP = route === 'soak' ? 0 : 500;
const als = new AsyncLocalStorage();
const key = crypto.createHash('sha256').update('bench-key').digest();
const token = 'Bearer ' + crypto.createHmac('sha256', key).update('user-7').digest('hex');
let leaks = 0;
const soakBody = JSON.stringify({ items: Array.from({ length: 40 }, (_, i) => ({ id: i, name: 'item-' + i, tags: ['a', 'b', 'c'], price: i * 1.25 })) });
const catalog = Array.from({ length: 60 }, (_, i) => ({ sku: 'sku-' + i, title: 'Product ' + i, price: (i * 3.7).toFixed(2), stock: i % 7 }));

// Express-style middleware chain.
const middleware = [
  (req, res, next) => { const store = als.getStore(); store.start = performance.now(); res.setHeader('x-request-id', store.id); next(); },
  (req, res, next) => {
    const a = Buffer.from(req.headers.authorization || '');
    const b = Buffer.from(token);
    if (a.length !== b.length || !crypto.timingSafeEqual(a, b)) { res.statusCode = 401; res.end('unauthorized'); return; }
    next();
  },
  (req, res, next) => { res.on('finish', () => { if (als.getStore() !== undefined && als.getStore().id !== req.headers['x-request-id']) leaks++; }); next(); },
];
function run(req, res, i, last) {
  if (i === middleware.length) return last(req, res);
  middleware[i](req, res, () => run(req, res, i + 1, last));
}

function api(req, res) {
  const q = req.url.indexOf('?');
  const id = Number(req.url.slice(11, q < 0 ? req.url.length : q));
  res.setHeader('content-type', 'application/json');
  res.end(JSON.stringify({ id, name: 'user-' + id, active: id % 2 === 0, roles: ['reader'] }));
}
function mw(req, res) {
  run(req, res, 0, (req, res) => {
    const store = als.getStore();
    const body = JSON.stringify({ request: store.id, items: catalog });
    const sig = crypto.createHmac('sha256', key).update(body).digest('hex');
    zlib.gzip(body, (err, gz) => {
      if (err || als.getStore() !== store) { leaks++; res.statusCode = 500; res.end(); return; }
      res.setHeader('content-type', 'application/json');
      res.setHeader('content-encoding', 'gzip');
      res.setHeader('x-signature', sig);
      res.end(gz);
    });
  });
}
function soak(req, res) {
  const store = als.getStore();
  const chunks = [];
  req.on('data', (c) => chunks.push(c));
  // EventEmitter listeners run in the emitter's context; bind to the request's.
  req.on('end', AsyncResource.bind(() => {
    const body = Buffer.concat(chunks);
    const iv = crypto.randomBytes(12);
    const c = crypto.createCipheriv('aes-256-gcm', key, iv);
    const enc = Buffer.concat([c.update(body), c.final()]);
    const d = crypto.createDecipheriv('aes-256-gcm', key, iv);
    d.setAuthTag(c.getAuthTag());
    const dec = Buffer.concat([d.update(enc), d.final()]);
    const mac = crypto.createHmac('sha256', key).update(dec).digest('hex');
    const out = [];
    pipeline(Readable.from([dec]), zlib.createGzip(), zlib.createGunzip(),
      new Writable({ write(chunk, e, cb) { out.push(chunk); cb(); } }), (err) => {
        if (als.getStore() !== store) leaks++;
        if (err) { res.statusCode = 500; res.end(String(err)); return; }
        performance.mark('soak-done');
        res.setHeader('content-type', 'application/json');
        res.setHeader('x-hmac', mac);
        res.end(Buffer.concat(out));
      });
  }));
}
const routes = { api, mw, soak };
const server = http.createServer((req, res) => als.run({ id: req.headers['x-request-id'] }, () => routes[route](req, res)));

function requestFor(i) {
  const headers = { 'x-request-id': String(i), authorization: token };
  if (route === 'api') return new Request('http://local.test/api/users/' + (i % 1000) + '?fields=all', { headers });
  if (route === 'mw') return new Request('http://local.test/mw/catalog', { headers });
  return new Request('http://local.test/soak', { method: 'POST', headers, body: soakBody });
}
const soakMac = crypto.createHmac('sha256', key).update(soakBody).digest('hex');
async function verify(i, response, bytes, full) {
  if (response.status !== 200) throw new Error('status ' + response.status + ' for request ' + i);
  if (route === 'api') {
    const id = i % 1000;
    const want = JSON.stringify({ id, name: 'user-' + id, active: id % 2 === 0, roles: ['reader'] });
    if (Buffer.from(bytes).toString() !== want) throw new Error('api body ' + i);
  } else if (route === 'mw') {
    if (response.headers.get('x-request-id') !== String(i)) throw new Error('mw request id ' + i);
    if (full) {
      // The TCP client may already have decoded the gzip body.
      const raw = Buffer.from(bytes);
      const text = (raw[0] === 0x1f && raw[1] === 0x8b ? zlib.gunzipSync(raw) : raw).toString();
      const want = JSON.stringify({ request: String(i), items: catalog });
      if (text !== want) throw new Error('mw body ' + i);
      if (response.headers.get('x-signature') !== crypto.createHmac('sha256', key).update(want).digest('hex')) throw new Error('mw signature ' + i);
    }
  } else {
    if (response.headers.get('x-hmac') !== soakMac) throw new Error('soak hmac ' + i);
    if ((full || bytes.byteLength !== soakBody.length) && Buffer.from(bytes).toString() !== soakBody) throw new Error('soak body ' + i);
  }
}

let dispatch;
let close = () => {};
if (typeof http.Server.prototype.handleFetch === 'function') {
  server.listen(0);
  dispatch = (request) => server.handleFetch(request);
  close = () => server.close();
} else if (transport === 'tcp') {
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const base = 'http://127.0.0.1:' + server.address().port;
  dispatch = async (request) => {
    const u = new URL(request.url);
    const init = { method: request.method, headers: request.headers };
    if (request.method === 'POST') init.body = await request.arrayBuffer();
    return fetch(base + u.pathname + u.search, init);
  };
  close = () => { server.close(); server.closeAllConnections(); };
} else {
  // In-process Node.js dispatch: IncomingMessage in, captured ServerResponse out.
  dispatch = async (request) => {
    const u = new URL(request.url);
    const body = request.method === 'POST' ? Buffer.from(await request.arrayBuffer()) : null;
    const req = new http.IncomingMessage(null);
    req.method = request.method;
    req.url = u.pathname + u.search;
    req.httpVersion = '1.1'; req.httpVersionMajor = 1; req.httpVersionMinor = 1;
    const raw = [];
    const headers = {};
    for (const [k, v] of request.headers) { raw.push(k, v); headers[k] = v; }
    req.rawHeaders = raw;
    req.headers = headers;
    if (body) req.push(body);
    req.push(null);
    const res = new http.ServerResponse(req);
    return new Promise((resolve) => {
      const chunks = [];
      res.write = (chunk, enc, cb) => {
        if (typeof enc === 'function') { cb = enc; enc = undefined; }
        chunks.push(typeof chunk === 'string' ? Buffer.from(chunk, enc) : chunk);
        if (cb) cb();
        return true;
      };
      res.end = (chunk, enc, cb) => {
        if (typeof chunk === 'function') { cb = chunk; chunk = undefined; }
        if (chunk != null) res.write(chunk, enc);
        const headers = new Headers();
        for (const [k, v] of Object.entries(res.getHeaders())) {
          if (Array.isArray(v)) for (const x of v) headers.append(k, x); else headers.set(k, String(v));
        }
        resolve(new Response(chunks.length === 1 ? chunks[0] : Buffer.concat(chunks), { status: res.statusCode, headers }));
        res.emit('finish');
        if (cb) cb();
        return res;
      };
      server.emit('request', req, res);
    });
  };
}

async function batches(count, offset, latencies) {
  for (let b = 0; b < count / BATCH; b++) {
    await Promise.all(Array.from({ length: BATCH }, async (_, k) => {
      const i = offset + b * BATCH + k;
      const start = performance.now();
      const response = await dispatch(requestFor(i));
      const bytes = await response.arrayBuffer();
      if (latencies) latencies.push(performance.now() - start);
      await verify(i, response, bytes, !latencies || i % 25 === 0);
    }));
  }
}
await batches(WARMUP, 0, null);
const latencies = [];
const t0 = performance.now();
await batches(N, WARMUP, latencies);
const elapsed = performance.now() - t0;
close();
if (leaks) throw new Error('AsyncLocalStorage leaks: ' + leaks);
latencies.sort((a, b) => a - b);
const pct = (p) => latencies[Math.floor((latencies.length - 1) * p)];
console.log(JSON.stringify({ route, requests: latencies.length, elapsed_ms: elapsed,
  rps: latencies.length / (elapsed / 1000), p50_ms: pct(0.5), p99_ms: pct(0.99), max_ms: pct(1) }));
"""


def env():
    e = dict(os.environ)
    e['OFFSCRIPT_CACHE_DIR'] = str(OUT / 'cache')  # must be absolute
    return e


def free_port():
    with socket.socket() as s:
        s.bind(('127.0.0.1', 0))
        return s.getsockname()[1]


def tree(pid):
    """pid and all descendants."""
    children = {}
    for d in os.listdir('/proc'):
        if d.isdigit():
            try:
                stat = Path(f'/proc/{d}/stat').read_text()
            except OSError:
                continue
            ppid = int(stat.rsplit(')', 1)[1].split()[1])
            children.setdefault(ppid, []).append(int(d))
    out, todo = [], [pid]
    while todo:
        p = todo.pop()
        out.append(p)
        todo.extend(children.get(p, []))
    return out


def status_kib(pid, field):
    total = 0
    for p in tree(pid):
        try:
            for line in Path(f'/proc/{p}/status').read_text().splitlines():
                if line.startswith(field + ':'):
                    total += int(line.split()[1])
        except OSError:
            pass
    return total


def wait_listening(port, proc, timeout=20):
    deadline = time.time() + timeout
    while time.time() < deadline:
        if proc.poll() is not None:
            raise RuntimeError(f'server exited with {proc.returncode}')
        try:
            with socket.create_connection(('127.0.0.1', port), timeout=0.2):
                return
        except OSError:
            time.sleep(0.05)
    raise RuntimeError('server did not listen')


def load(port, path, seconds, concurrency, clients=1):
    """http-bench from `clients` processes on separate CPU pairs (6,7; 8,9; ...).

    With several clients, RPS and requests are summed, p50 is the request-weighted
    mean of the clients' medians, and p99/max are the worst client's (an upper bound).
    """
    procs = []
    for k in range(clients):
        share = concurrency // clients + (1 if k < concurrency % clients else 0)
        cpus = f'{6 + 2 * k},{7 + 2 * k}'
        procs.append(subprocess.Popen(['taskset', '-c', cpus, str(HTTP_BENCH), f'http://127.0.0.1:{port}', path,
                                       str(seconds), str(share)], stdout=subprocess.PIPE, text=True))
    rs = []
    for proc in procs:
        out, _ = proc.communicate()
        if proc.returncode != 0:
            raise RuntimeError(f'http-bench failed on {path}')
        rs.append(json.loads(out))
    n = sum(r['requests'] for r in rs)
    return {'rps': sum(r['requests_per_second'] for r in rs), 'requests': n,
            'p50_ms': sum(r['latency_ms']['p50'] * r['requests'] for r in rs) / n,
            'p99_ms': max(r['latency_ms']['p99'] for r in rs), 'max_ms': max(r['latency_ms']['max'] for r in rs),
            'clients': clients}


def tcp_server(runtime, workers, port):
    cpus = '2' if workers == 1 else f'2-{1 + workers}'
    if runtime == 'offscript':
        cmd = [str(OUT / 'app-srv'), '--listen', f'127.0.0.1:{port}', '--workers', str(workers)]
    else:
        cmd = [str(NODE), str(OUT / 'node-server.mjs')]
    e = env() | {'PORT': str(port), 'WORKERS': str(workers)}
    return subprocess.Popen(['taskset', '-c', cpus] + cmd, env=e, stdout=subprocess.DEVNULL,
                            stderr=subprocess.DEVNULL, start_new_session=True)


def run_tcp(args):
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / 'node-server.mjs').write_text(NODE_SERVER)
    subprocess.run([str(OFFSCRIPT), 'compile', '--standalone', '--runtime', 'http', str(APP), '-o',
                    str(OUT / 'app-srv')], check=True, env=env(), stdout=subprocess.DEVNULL)
    rows = []
    for rep in range(args.reps):
        for workers in args.workers:
            for path in args.paths:
                order = ['offscript', 'node'] if rep % 2 == 0 else ['node', 'offscript']
                for runtime in order:
                    port = free_port()
                    proc = tcp_server(runtime, workers, port)
                    try:
                        wait_listening(port, proc)
                        # Cluster workers listen one by one; let them all come up.
                        time.sleep(0.5 if workers == 1 else 1.5)
                        load(port, path, 0.2, 1)  # correctness request(s) only
                        idle = status_kib(proc.pid, 'VmRSS')
                        load(port, path, args.warmup, 32)
                        for c in args.concurrency:
                            r = load(port, path, args.seconds, c, args.clients if workers > 1 else 1)
                            r |= {'runtime': runtime, 'workers': workers, 'path': path, 'concurrency': c,
                                  'rep': rep, 'idle_rss_mib': idle / 1024,
                                  'peak_rss_mib': status_kib(proc.pid, 'VmHWM') / 1024}
                            rows.append(r)
                            print(json.dumps(r), flush=True)
                    finally:
                        os.killpg(proc.pid, signal.SIGTERM)
                        proc.wait()
    (OUT / args.out_name).write_text(json.dumps(rows, indent=1))


def measure(cmd):
    proc = subprocess.Popen(['taskset', '-c', '2'] + cmd, env=env(), stdout=subprocess.PIPE, text=True)
    _, status, usage = os.wait4(proc.pid, 0)
    out = proc.stdout.read()
    if status != 0:
        raise RuntimeError(f'{cmd} failed: {status}')
    return json.loads(out.strip().splitlines()[-1]) | {'peak_rss_mib': usage.ru_maxrss / 1024}


def run_nodecompat(args):
    OUT.mkdir(parents=True, exist_ok=True)
    script = OUT / 'node-compat-bench.mjs'
    script.write_text(NODE_COMPAT)
    cases = [(r, n) for r in ('api', 'mw') for n in (args.requests,)] + [('soak', 500), ('soak', 5000)]
    runners = {
        'offscript': lambda r, n: [str(OFFSCRIPT), 'run', '--node-compat', str(script), '--', r, str(n), 'fetch'],
        'node-inproc': lambda r, n: [str(NODE), str(script), r, str(n), 'inproc'],
        'node-tcp': lambda r, n: [str(NODE), str(script), r, str(n), 'tcp'],
    }
    for r, n in cases:  # warm Offscript's unit cache; not measured
        measure(runners['offscript'](r, n))
    rows = []
    for rep in range(args.reps):
        for r, n in cases:
            names = list(runners)
            names = names[rep % len(names):] + names[:rep % len(names)]
            for name in names:
                start = time.perf_counter()
                row = measure(runners[name](r, n))
                row |= {'runtime': name, 'n': n, 'rep': rep, 'process_ms': (time.perf_counter() - start) * 1000}
                rows.append(row)
                print(json.dumps(row), flush=True)
    (OUT / args.out_name).write_text(json.dumps(rows, indent=1))


def median_rows(rows, keys):
    groups = {}
    for r in rows:
        groups.setdefault(tuple(r[k] for k in keys), []).append(r)
    out = []
    for k, g in groups.items():
        m = dict(zip(keys, k))
        for f in g[0]:
            if f not in keys and isinstance(g[0][f], (int, float)) and f != 'rep':
                m[f] = statistics.median(x[f] for x in g)
        m['reps'] = len(g)
        out.append(m)
    return out


def report(args):
    for f in args.files:
        rows = json.loads(Path(f).read_text())
        if rows and 'path' in rows[0]:
            print('| workers | route | conc | runtime | RPS | p50 ms | p99 ms | max ms | idle MiB | peak MiB |')
            for m in median_rows(rows, ('workers', 'path', 'concurrency', 'runtime')):
                print(f"| {m['workers']} | {m['path']} | {m['concurrency']} | {m['runtime']} | {m['rps']:,.0f} | "
                      f"{m['p50_ms']:.3f} | {m['p99_ms']:.3f} | {m['max_ms']:.2f} | {m['idle_rss_mib']:.1f} | "
                      f"{m['peak_rss_mib']:.1f} |")
        else:
            print('| route | requests | runtime | RPS | wall ms | p50 ms | p99 ms | max ms | peak MiB | process ms |')
            for m in median_rows(rows, ('route', 'n', 'runtime')):
                print(f"| {m['route']} | {m['n']} | {m['runtime']} | {m['rps']:,.0f} | {m['elapsed_ms']:.0f} | "
                      f"{m['p50_ms']:.3f} | {m['p99_ms']:.3f} | {m['max_ms']:.2f} | {m['peak_rss_mib']:.1f} | "
                      f"{m['process_ms']:.0f} |")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest='cmd', required=True)
    t = sub.add_parser('tcp')
    t.add_argument('--reps', type=int, default=3)
    t.add_argument('--workers', type=int, nargs='+', default=[1, 4])
    t.add_argument('--paths', nargs='+', default=['/fixed', '/headers', '/json'])
    t.add_argument('--concurrency', type=int, nargs='+', default=[32, 128])
    t.add_argument('--seconds', type=float, default=5)
    t.add_argument('--warmup', type=float, default=2)
    t.add_argument('--clients', type=int, default=3, help='load-generator processes for multi-worker servers')
    t.add_argument('--out-name', default='tcp.json')
    t.set_defaults(func=run_tcp)
    n = sub.add_parser('nodecompat')
    n.add_argument('--reps', type=int, default=3)
    n.add_argument('--requests', type=int, default=5000)
    n.add_argument('--out-name', default='nodecompat.json')
    n.set_defaults(func=run_nodecompat)
    r = sub.add_parser('report')
    r.add_argument('files', nargs='+')
    r.set_defaults(func=report)
    args = p.parse_args()
    args.func(args)


if __name__ == '__main__':
    sys.exit(main())
