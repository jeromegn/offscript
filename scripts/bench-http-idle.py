#!/usr/bin/env python3
"""Compare native idle trimming or allocators: steady load, then persistent bursts.

Compile http-idle-load.rs against the server's release dependencies before timing.
No allocation instrumentation, statistics probe or forced GC is used. Optional
allocator configurations select malloc with LD_PRELOAD on the server only.
"""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import select
import shutil
import statistics
import subprocess
import time
import urllib.request

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location('gateway', ROOT/'scripts/bench-http-gateway.py')
g = importlib.util.module_from_spec(spec)
spec.loader.exec_module(g)
spec = importlib.util.spec_from_file_location('catalog', ROOT/'scripts/bench-http-catalog.py')
catalog = importlib.util.module_from_spec(spec)
spec.loader.exec_module(catalog)
FIELDS = ['active_requests', 'active_inputs', 'active_fetches', 'active_io_tasks',
          'active_timers', 'pending_responses', 'streaming_responses']


def drain(server):
    deadline = time.monotonic() + 30
    while any(g.metrics(server.base)[f] for f in FIELDS):
        if time.monotonic() > deadline:
            raise RuntimeError('resources did not drain')
        time.sleep(.02)


def snapshot(server):
    # smaps_rollup is observational: it does not collect or trim either heap.
    return {'time': time.monotonic(), 'process': g.common.process_metrics(server.process.pid),
            'metrics': g.metrics(server.base)}


def connection_inodes(client_pid, server_port):
    """Verify that the client retains exactly the same connected sockets at idle."""
    owned = set()
    for fd in Path(f'/proc/{client_pid}/fd').iterdir():
        try:
            target = os.readlink(fd)
            if target.startswith('socket:['): owned.add(target[8:-1])
        except FileNotFoundError:
            pass
    return sorted(row[9] for line in Path(f'/proc/{client_pid}/net/tcp').read_text().splitlines()[1:]
                  if (row := line.split())[9] in owned and row[3] == '01'
                  and int(row[2].split(':')[1], 16) == server_port)


class BurstClient:
    def __init__(self, binary, config, out):
        self.err = (out/'burst-client.stderr').open('w')
        self.process = subprocess.Popen(g.pin('6,7', [str(binary), str(config)]),
                                       stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                       stderr=self.err, text=True, bufsize=1)
        assert self.read()['ready']

    def read(self):
        if not select.select([self.process.stdout], [], [], 50)[0]:
            raise TimeoutError('burst client timeout')
        return json.loads(self.process.stdout.readline())

    def command(self, command, **args):
        self.process.stdin.write(json.dumps({'command': command, **args}) + '\n')
        self.process.stdin.flush()
        return self.read()

    def close(self):
        if self.process.poll() is None:
            self.process.stdin.close()
            try:
                self.process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        self.err.close()


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--server', type=Path, required=True)
    p.add_argument('--burst-client', type=Path, required=True)
    p.add_argument('--output', type=Path, required=True)
    p.add_argument('--oha', default=shutil.which('oha'))
    p.add_argument('--deno', default=shutil.which('deno'))
    p.add_argument('--repetitions', type=int, default=3)
    p.add_argument('--seconds', type=float, default=5)
    p.add_argument('--burst-seconds', type=float, default=2)
    p.add_argument('--cycles', type=int, default=3)
    p.add_argument('--idle-seconds', type=float, default=2.25)
    p.add_argument('--trim-ms', type=int, default=1000)
    p.add_argument('--engines', nargs='+', choices=['wasm', 'quickjs'], default=['wasm', 'quickjs'])
    p.add_argument('--allocator-configs', type=Path,
                   help='JSON list of {name, library?, env?, server?}; compare allocators with native trimming disabled')
    p.add_argument('--cases', nargs='+', default=['products32', 'stats32', 'json32', 'json128',
                                               'gateway32', 'gateway128', 'proxy32', 'proxy128'])
    p.add_argument('--burst-cases', nargs='*', default=['json32', 'gateway128', 'proxy128'])
    args = p.parse_args()
    if not args.oha or not args.deno or min(args.repetitions, args.seconds, args.burst_seconds, args.cycles, args.trim_ms) <= 0:
        p.error('tools and positive durations/counts are required')
    if args.idle_seconds <= max(1, args.trim_ms/1000) + .5:
        p.error('idle time must exceed GC/native delay plus observation interval')
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if (out/'report.json').exists():
        p.error('choose a fresh output directory')
    server_binary, client_binary = args.server.resolve(), args.burst_client.resolve()
    allocators = json.loads(args.allocator_configs.read_text()) if args.allocator_configs else [{'name':'default'}]
    assert allocators and len({a['name'] for a in allocators}) == len(allocators)
    for allocator in allocators:
        assert allocator['name'].replace('-', '').replace('_', '').isalnum()
        if allocator.get('library'):
            allocator['library'] = str(Path(allocator['library']).resolve())
            allocator['library_sha256'] = g.common.digest(Path(allocator['library']))
        if allocator.get('server'):
            allocator['server'] = str(Path(allocator['server']).resolve())
            allocator['server_sha256'] = g.common.digest(Path(allocator['server']))
    report = {'complete': False, 'runs': [],
              'settings': {k: str(v) if isinstance(v, Path) else v for k, v in vars(args).items()},
              'protocol': 'fresh server per case/config/round, 2 workers, 2 MiB per Wasm worker; '
                          'uninstrumented binaries, rotated configuration order; '
                          '0.5s warmup and oha steady load; compiler child exits before serving; '
                          'burst client keeps one HTTP/1.1 connection per slot across idle; '
                          'probe and every burst response fully byte-validated; smaps_rollup RSS',
              'limitations': 'shared development host, closed-loop load; custom burst client differs '
                            'from oha, compare configurations within that client only; '
                            'sampled RSS can miss peaks; allocator trim returns a boolean, not bytes',
              'hashes': {str(f): g.common.digest(f) for f in [server_binary, client_binary, Path(__file__),
                         ROOT/'scripts/http-idle-load.rs', ROOT/'Cargo.lock']}}
    report['allocator_configs'] = allocators
    if args.allocator_configs:
        report['protocol'] += '; native trim disabled for all allocator configurations; '
        report['protocol'] += 'only the server/compiler child receives LD_PRELOAD and allocator settings; '
        report['protocol'] += 'allocator order reversed on odd rounds before rotation'
        if any(a.get('server') for a in allocators):
            report['protocol'] += '; explicit per-configuration server binaries and hashes in allocator_configs'
    for f in [Path(__file__), ROOT/'scripts/http-idle-load.rs', ROOT/'scripts/bench-http.py',
              ROOT/'scripts/bench-http-gateway.py', ROOT/'scripts/bench-http-catalog.py']:
        shutil.copy2(f, out/f.name)

    def save():
        (out/'report.json').write_text(json.dumps(report, indent=2) + '\n')

    upstreams = []
    try:
        for fixture in ['workloads', 'gateway']:
            upstreams.append(g.common.Server(g.pin('4,5', [args.deno, 'run', '--quiet', '--no-config',
                             '--no-prompt', '--allow-net=127.0.0.1',
                             str(ROOT/'examples/http'/f'{fixture}-upstream.js')]), out, fixture+'-upstream'))
        sources = {}
        for name, prefix in [('workloads', 'var WORKLOAD_UPSTREAM='+json.dumps(upstreams[0].base)+';\n'),
                             ('gateway', 'var GATEWAY_UPSTREAM='+json.dumps(upstreams[1].base+'/')+';\n'),
                             ('catalog', '')]:
            source = out/(name+'.js')
            source.write_text(prefix + (ROOT/'examples/http'/(name+'.js')).read_text())
            sources[name] = source
        compact = lambda v: json.dumps(v, separators=(',', ':'), ensure_ascii=False).encode()
        items = [{'id':i, 'quantity':i%7+1, 'price':100+i, 'label':'item '+str(i)+' café'} for i in range(64)]
        lines = [{'id':x['id'], 'amount':x['quantity']*x['price']} for x in items]
        body = compact({'customer':'café + tea', 'items':items})
        expected = compact({'customer':'café + tea', 'count':len(items), 'total':sum(x['amount'] for x in lines), 'lines':lines})
        binary = bytes(range(256))*4096
        cases = {}
        for c in [32, 128]:
            cases[f'json{c}'] = ('workloads', '/json', c, body, expected, 'application/json')
            cases[f'proxy{c}'] = ('workloads', '/proxy', c, binary, binary, 'application/octet-stream')
            cases[f'gateway{c}'] = ('gateway', '/aggregate?q=tea+%2B+coffee&delay=5', c, None,
                                   compact(g.expected('tea + coffee')), None)
        for route in ['products', 'stats']:
            path = catalog.ROUTES[route]
            value = next(x[3] for x in catalog.CASES if x[1] == path)
            cases[route+'32'] = ('catalog', path, 32, None, compact(value)+b'\n', None)
        configs = [(engine, trim, allocator) for engine in args.engines for allocator in allocators
                   for trim in ([0] if args.allocator_configs else [0, args.trim_ms])]
        for repetition in range(args.repetitions):
            round_configs = list(reversed(configs)) if args.allocator_configs and repetition % 2 else configs
            for case_index, case in enumerate(args.cases):
                source, route, clients, body, expected, content_type = cases[case]
                offset = (repetition + case_index) % len(configs)
                for engine, trim_ms, allocator in round_configs[offset:] + round_configs[:offset]:
                    name = f'{case}-{engine}-trim{trim_ms}-r{repetition}'
                    if args.allocator_configs: name += '-'+allocator['name']
                    trial = out/name
                    trial.mkdir()
                    prefix = []
                    if args.allocator_configs:
                        prefix = ['env', '-u', 'LD_PRELOAD', '-u', 'MALLOC_CONF', '-u', '_RJEM_MALLOC_CONF']
                        if allocator.get('library'): prefix += ['LD_PRELOAD='+allocator['library']]
                        prefix += [k+'='+str(v) for k,v in allocator.get('env', {}).items()]
                    command = g.pin('2,3', prefix + [allocator.get('server', str(server_binary)), '--engine', engine, '--workers', '2',
                              '--max-requests', '512', '--native-heap-idle-ms', str(trim_ms)] +
                              (['--isolate-compilation', '--gc-heap-mib', '2'] if engine == 'wasm' else ['--quickjs-native-json']) + [str(sources[source])])
                    current = g.common.Server(command, trial, 'server')
                    burst = None
                    try:
                        url = current.base+route
                        def validate():
                            req = urllib.request.Request(url, data=body, headers={'content-type':content_type} if body else {})
                            with g.opener.open(req, timeout=30) as response:
                                actual = response.read()
                                assert response.status == 200 and actual == expected, (case, actual[:200])
                        validate()
                        load = g.pin('6,7', [args.oha, '--no-tui', '--output-format', 'json', '--worker-threads', '2',
                                     '--http-version', '1.1', '-w', '-t', '30s', '-c', str(clients)])
                        if body:
                            (trial/'body').write_bytes(body)
                            load += ['-m','POST','-T',content_type,'-D',str(trial/'body')]
                        warm = subprocess.run(load+['-z','0.5s',url], capture_output=True, text=True, check=True, timeout=40)
                        warm_count = g.check_load(json.loads(warm.stdout), len(expected))
                        before = snapshot(current)
                        samples = [before]
                        with (trial/'oha.json').open('w') as stdout, (trial/'oha.stderr').open('w') as stderr:
                            proc = subprocess.Popen(load+['-z',str(args.seconds)+'s',url], stdout=stdout, stderr=stderr)
                            try:
                                deadline = time.monotonic() + args.seconds + 40
                                while proc.poll() is None:
                                    if time.monotonic() > deadline: raise TimeoutError('oha timeout')
                                    try: proc.wait(timeout=.5)
                                    except subprocess.TimeoutExpired: pass
                                    samples.append(snapshot(current))
                                assert proc.returncode == 0
                            finally:
                                if proc.poll() is None: proc.kill(); proc.wait()
                        after = snapshot(current)
                        result = json.loads((trial/'oha.json').read_text())
                        count = g.check_load(result, len(expected))
                        assert after['metrics']['native_idle_trims'] == before['metrics']['native_idle_trims'], 'trim during sustained traffic'
                        validate(); drain(current)
                        time.sleep(args.idle_seconds)
                        idle = snapshot(current)
                        row = {'case':case, 'engine':engine, 'trim_ms':trim_ms, 'allocator':allocator['name'], 'round':repetition, 'clients':clients,
                               'command':command, 'startup':current.startup, 'warm_requests':warm_count, 'requests':count,
                               'rps':result['summary']['requestsPerSec'], 'p50_ms':result['latencyPercentiles']['p50']*1000,
                               'p99_ms':result['latencyPercentiles']['p99']*1000, 'before':before, 'after':after,
                               'samples':samples, 'idle':idle, 'bursts':[], 'load_average':os.getloadavg()}
                        assert idle['metrics']['native_idle_trims'] == before['metrics']['native_idle_trims'] + bool(trim_ms)
                        if case in args.burst_cases:
                            (trial/'expected').write_bytes(expected)
                            config = trial/'burst-config.json'
                            config.write_text(json.dumps({'clients':clients, 'url':url, 'expected':str(trial/'expected'),
                                                          'body':str(trial/'body') if body else None, 'content_type':content_type}))
                            burst = BurstClient(client_binary, config, trial)
                            row['burst_warm'] = burst.command('burst', seconds=.5)
                            for cycle in range(args.cycles):
                                drain(current)
                                loaded = snapshot(current)
                                connections = connection_inodes(burst.process.pid, int(current.base.rsplit(':',1)[1]))
                                assert len(connections) == clients, (case, len(connections), clients)
                                time.sleep(args.idle_seconds)
                                rested = snapshot(current)
                                assert connections == connection_inodes(burst.process.pid, int(current.base.rsplit(':',1)[1])), 'connections changed while idle'
                                assert rested['metrics']['native_idle_trims'] == loaded['metrics']['native_idle_trims'] + bool(trim_ms)
                                probe = burst.command('probe')
                                measured = burst.command('burst', seconds=args.burst_seconds)
                                resumed = snapshot(current)
                                assert resumed['metrics']['native_idle_trims'] == rested['metrics']['native_idle_trims']
                                row['bursts'].append({'cycle':cycle, 'loaded':loaded, 'idle':rested, 'probe':probe, 'connection_inodes':connections,
                                                      'load':measured, 'resumed':resumed})
                        report['runs'].append(row)
                        save()
                        print(f"{name}: {row['rps']:.0f} RPS, p99 {row['p99_ms']:.2f}ms; "
                              f"RSS load/idle {after['process']['rss_kib']/1024:.2f}/{idle['process']['rss_kib']/1024:.2f} MiB; "
                              f"{len(row['bursts'])} validated persistent-client bursts", flush=True)
                    finally:
                        if burst: burst.close()
                        current.close()
        report['complete'] = True
    finally:
        for upstream in upstreams: upstream.close()
        save()


if __name__ == '__main__':
    main()
