#!/usr/bin/env python3
"""Repeated load/drain/GC cycles, with optional outstanding Rust allocation tracking."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location('gateway', ROOT/'scripts/bench-http-gateway.py')
gateway = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gateway)
FIELDS = ['active_requests', 'active_inputs', 'active_fetches', 'active_io_tasks',
          'active_timers', 'pending_responses', 'streaming_responses']


def drain(server):
    deadline = time.monotonic()+20
    while True:
        metrics = gateway.metrics(server.base)
        if all(metrics[k] == 0 for k in FIELDS):
            time.sleep(.15)
            metrics = gateway.metrics(server.base)
            if all(metrics[k] == 0 for k in FIELDS): return metrics
        if time.monotonic() > deadline: raise RuntimeError(('did not drain', metrics))
        time.sleep(.05)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--server', type=Path, default=ROOT/'target/release/ferroscript-http')
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--oha', default=shutil.which('oha'))
    parser.add_argument('--deno', default=shutil.which('deno'))
    parser.add_argument('--workers', type=int, default=2)
    parser.add_argument('--heap-mib', type=int, default=2)
    parser.add_argument('--clients', type=int, default=128)
    parser.add_argument('--requests', type=int, default=10000)
    parser.add_argument('--cycles', type=int, default=8)
    parser.add_argument('--delay-ms', type=int, default=5)
    parser.add_argument('--gc-policy', choices=['each', 'final'], default='each')
    parser.add_argument('--allow-untracked-rust', action='store_true',
                        help='allow ordinary builds; measure RSS/guest live bytes without Rust allocator counters')
    parser.add_argument('--workload', choices=['gateway', 'proxy', 'empty'], default='gateway')
    parser.add_argument('--server-cpus', default='2,3')
    parser.add_argument('--client-cpus', default='6,7')
    parser.add_argument('--upstream-cpus', default='4,5')
    args = parser.parse_args()
    if not args.oha or (args.workload in ['gateway', 'proxy'] and not args.deno): parser.error('oha and Deno required')
    if min(args.workers, args.heap_mib, args.clients, args.requests, args.cycles) <= 0 or args.delay_ms < 0:
        parser.error('positive configuration values required')
    cpu_sets = [set(s.split(',')) for s in [args.server_cpus, args.client_cpus, args.upstream_cpus]]
    if any(a & b for i, a in enumerate(cpu_sets) for b in cpu_sets[i+1:]): parser.error('CPU sets overlap')
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if (out/'report.json').exists(): parser.error('choose a fresh output directory')
    server_binary = args.server.resolve()
    report = {'complete': False, 'settings': {k: str(v) if isinstance(v, Path) else v for k, v in vars(args).items()},
        'protocol': 'same process across all cycles; fixed request counts and keepalive; isolated compiler exits before serving; drain tracked resources before snapshots; explicit GC outside loads',
        'limitations': 'diagnostic allocator overhead; GC changes scheduling/growth; requested Rust bytes exclude direct C allocations, mmap, fragmentation and allocator caches; samples include small diagnostic overhead; finite run does not prove absence of all leaks',
        'hashes': {'server': gateway.common.digest(server_binary), 'driver': gateway.common.digest(Path(__file__)),
                   'Cargo.lock': gateway.common.digest(ROOT/'Cargo.lock')}, 'cycles': [], 'idle': []}
    for path in [Path(__file__), ROOT/'scripts/bench-http-gateway.py', ROOT/'scripts/bench-http.py', ROOT/'Cargo.lock']:
        shutil.copy2(path, out/path.name)
    def save(): (out/'report.json').write_text(json.dumps(report, indent=2)+'\n')
    upstream = current = load = None
    try:
        payload = None; load_extra = []
        if args.workload in ['gateway', 'proxy']:
            fixture = ROOT/('examples/http/workloads-upstream.js' if args.workload == 'proxy' else 'examples/http/gateway-upstream.js')
            source = ROOT/('examples/http/workloads.js' if args.workload == 'proxy' else 'examples/http/gateway.js')
            for path in [fixture, source]: shutil.copy2(path, out/path.name)
            report['hashes']['application'] = gateway.common.digest(source)
            upstream = gateway.common.Server(gateway.pin(args.upstream_cpus, [args.deno, 'run', '--quiet',
                '--no-config', '--no-prompt', '--allow-net=127.0.0.1', str(fixture)]), out, 'upstream')
            if args.workload == 'proxy':
                text = 'var WORKLOAD_UPSTREAM='+json.dumps(upstream.base)+';\n'+source.read_text()
                path = '/proxy'; payload = bytes(range(256))*4096
                body_file = out/'proxy.body'; body_file.write_bytes(payload)
                report['hashes']['payload'] = gateway.common.digest(body_file)
                load_extra = ['-m','POST','-T','application/octet-stream','-D',str(body_file)]
            else:
                text = 'var GATEWAY_UPSTREAM='+json.dumps(upstream.base+'/')+';\n'+source.read_text()
                path = '/aggregate?q=tea+%2B+coffee&delay='+str(args.delay_ms)
        else:
            text = "serve(function () { return new Response('ok'); });\n"
            path = '/'
        application = out/'application.js'; application.write_text(text)
        command = gateway.pin(args.server_cpus, [str(server_binary), '--workers', str(args.workers),
            '--max-requests', str(max(512, args.clients)), '--isolate-compilation', '--memory-diagnostics',
            '--gc-heap-mib', str(args.heap_mib), str(application)])
        report['command'] = command
        current = gateway.common.Server(command, out, 'server')
        report['startup'] = current.startup
        if args.workload == 'gateway': report['validation_before'] = gateway.validate(current.base)
        def request():
            if payload is None: return gateway.request(current.base, path)
            req = gateway.urllib.request.Request(current.base+path, data=payload,
                headers={'content-type':'application/octet-stream'}, method='POST')
            with gateway.opener.open(req, timeout=30) as response: return response.status, response.read()
        status, expected = request()
        if payload is not None: assert expected == payload
        assert status == 200
        if args.workload == 'gateway': assert json.loads(expected) == gateway.expected('tea + coffee')

        def snapshot():
            return {'time': time.monotonic(), 'process': gateway.common.process_metrics(current.process.pid),
                    'metrics': gateway.metrics(current.base)}

        def collect():
            drain(current)
            status, data = gateway.request(current.base, '/__ferroscript/diagnostics/gc', method='POST')
            assert status == 200, (status, data)
            result = json.loads(data)
            allocator = result.get('rust_allocator') or {}
            assert allocator.get('tracking_active', False) or args.allow_untracked_rust, \
                'build with --features http-memory-diagnostics, or explicitly use --allow-untracked-rust'
            assert len(result['workers']) == args.workers
            assert all(result['metrics'][k] == 0 for k in FIELDS), result
            result['total_live_after_gc_bytes'] = sum(w['live_after_gc_bytes'] for w in result['workers'])
            result['total_gc_capacity_bytes'] = sum(w['gc_heap_capacity_bytes'] for w in result['workers'])
            return result

        def show(label, gc, snap):
            live = '?' if gc is None else f"{gc['total_live_after_gc_bytes']/1024:.1f} KiB"
            allocator = snap['metrics'].get('rust_allocator') or {}
            rust_bytes = allocator.get('live_requested_bytes')
            rust = 'untracked' if rust_bytes is None else f'{rust_bytes/1024**2:.3f} MiB'
            print(f"{label}: post-GC live {live}; Rust {rust}; RSS {snap['process']['rss_kib']/1024:.2f} MiB; capacity {snap['metrics']['gc_heap_capacity_bytes']/1024**2:.0f} MiB", flush=True)

        report['initial_gc'] = collect()
        time.sleep(.2)
        report['initial'] = snapshot()
        show('initial', report['initial_gc'], report['initial'])
        save()
        for cycle in range(args.cycles):
            name = f'cycle-{cycle+1}'
            snapshots = [snapshot()]
            command = gateway.pin(args.client_cpus, [args.oha, '--no-tui', '--output-format', 'json',
                '--worker-threads', '2', '--http-version', '1.1', '-w', '-t', '10s',
                '-c', str(args.clients), '-n', str(args.requests)] + load_extra + [current.base+path])
            with (out/(name+'.oha.json')).open('w') as stdout, (out/(name+'.oha.stderr')).open('w') as stderr:
                load = subprocess.Popen(command, stdout=stdout, stderr=stderr)
                deadline = time.monotonic()+120
                while load.poll() is None:
                    if time.monotonic() > deadline: raise RuntimeError('load timed out')
                    try: load.wait(timeout=.25)
                    except subprocess.TimeoutExpired: pass
                    if time.monotonic()-snapshots[-1]['time'] >= 1: snapshots.append(snapshot())
                assert load.returncode == 0
            result = json.loads((out/(name+'.oha.json')).read_text())
            count = gateway.check_load(result, len(expected)); assert count == args.requests
            assert request() == (200, expected)
            drain(current)
            pre = snapshot()
            gc = collect() if args.gc_policy == 'each' or cycle == args.cycles-1 else None
            time.sleep(.2)
            post = snapshot()
            report['cycles'].append({'cycle': cycle+1, 'requests': count, 'command': command,
                'load_average': os.getloadavg(), 'snapshots': snapshots, 'pre_gc': pre, 'gc': gc, 'post': post})
            show(name, gc, post); save()
        # Collect again without traffic to detect roots retained by diagnostics,
        # and distinguish idle changes from per-request retention.
        for n in range(3):
            time.sleep(1)
            gc = collect(); post = snapshot()
            report['idle'].append({'gc': gc, 'post': post})
            show(f'idle-{n+1}', gc, post); save()
        if args.workload == 'gateway':
            report['validation_after'] = gateway.validate(current.base)
            assert report['validation_after'] == report['validation_before']
        assert gateway.common.digest(server_binary) == report['hashes']['server']
        report['complete'] = True
    finally:
        if load is not None and load.poll() is None: load.kill(); load.wait()
        if current is not None: current.close()
        if upstream is not None: upstream.close()
        save()


if __name__ == '__main__': main()
