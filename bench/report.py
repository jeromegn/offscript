#!/usr/bin/env python3
"""Recompute offscript.run metrics from recorded samples or fresh runner output."""
import argparse
import json
from collections import defaultdict
from pathlib import Path
from statistics import geometric_mean, mean, median

# One revision measured every suite on the site but the standalone ones, which
# a later build repeated. Pass older recordings by path.
RECORDED = Path(__file__).resolve().parent / 'results' / 'add7e35ac'
STANDALONE = RECORDED.parent / '302ec3fc4'
TEST262 = RECORDED.parent / '32316a823' / 'test262.json'
WASM_ENGINES = RECORDED / 'wasm-engines.json'
TYPE_HINTS = RECORDED / 'type-hints.json'
SUITES = {name: RECORDED / f'{name}.json' for name in (
    'ssr', 'zoo', 'fixed', 'tenants', 'cached', 'startup')}
SUITES.update(standalone=STANDALONE / 'standalone.json', sizes=STANDALONE / 'sizes.json', wasm=WASM_ENGINES)


def launches(rows, *fields):
    """Each HTTP and memory configuration needs three distinct launches."""
    groups = defaultdict(list)
    for row in rows:
        groups[tuple(row[key] for key in fields)].append(row)
    for key, group in groups.items():
        if sorted(r['index'] for r in group) != [0, 1, 2]:
            raise ValueError(f'expected launches 0, 1 and 2 for {key}')
    return dict(groups)


def route_summary(rows):
    rate = median(r['rps'] for r in rows)
    latency = median(r['p99_ms'] for r in rows)
    return f'{rate:,.0f} req/s, p99 {latency:.2f} ms'


def ssr(rows):
    groups = launches(rows, 'arm', 'restart')
    if ('tiered', True) not in groups or ('tiered', False) not in groups:
        raise ValueError('missing default launches or restarts')
    for (arm, restart), runs in groups.items():
        expected = [.25, .25, .5, 1, 2] if restart else [.25, .25, .5, 1, 3, 4, 4]
        if any(r['seconds'] != expected or len(r['rps']) != len(expected) for r in runs):
            raise ValueError(f'incomplete SSR sampling windows for {arm}')
        if restart:
            continue
        rates = [v for r in runs for v in r['rps'][-2:]]
        print(f'SSR {arm}: {median(rates):,.0f} req/s ({min(rates):,.0f}–{max(rates):,.0f})')
        if 'first_ms' in runs[0]:
            print(f"  First response: {median(r['first_ms'] for r in runs):,.1f} ms")
        if arm == 'tiered':
            for warm, label in [(False, 'empty cache'), (True, 'populated cache')]:
                initial = median(r['rps'][0] for r in groups[arm, warm])
                print(f'  First 250 ms, {label}: {initial:,.0f} req/s')
        if any('hono' in r for r in runs):
            for route in ['/fixed', '/json']:
                sample = [r['hono'][route] for r in runs]
                print(f'  Hono {route}: {route_summary(sample)}')


def standalone(rows):
    groups = launches(rows, 'arm', 'route')
    for arm in {arm for arm, _ in groups}:
        if (arm, '/fixed') not in groups or (arm, '/json') not in groups:
            raise ValueError(f'missing standalone route for {arm}')
    for (arm, route), runs in groups.items():
        rss = median(r['peak_rss_mib'] for r in runs)
        print(f'Standalone {arm} {route}: {route_summary(runs)}, peak RSS {rss:.1f} MiB')


def executable_sizes(sizes):
    for case in ('hello', 'http', 'catalog', 'node'):
        size = sizes.get(case)
        if type(size) is not int or size <= 0:
            raise ValueError(f'invalid executable byte count for {case}')
        print(f'Executable {case}: {size / 2**20:.1f} MiB ({size:,} bytes)')


def sandbox_memory(rows):
    for (app, runtime), runs in launches(rows, 'app', 'runtime').items():
        def mib(count, field='VmRSS'):
            return median(r['samples'][count][field] for r in runs) / 1024
        first, last = mib('1'), mib('100')
        label = 'Event processing' if app == 'webhook' else app
        print(f"{label} {runtime}: RSS {first:.1f} → {last:,.1f} MiB, "
              f"anonymous {mib('100', 'RssAnon'):,.1f} MiB, {(last-first)/99:.2f} MiB per additional instance")


def relative(title, values, reference):
    """Higher is faster. Include only columns shared by all engines."""
    if reference not in values:
        raise ValueError(f'missing reference engine {reference}')
    common = set.intersection(*(set(row) for row in values.values()))
    if not common:
        raise ValueError(f'no shared results for {title}')
    print(f'{title} ({len(common)} shared, relative to {reference})')
    for engine, row in values.items():
        ratio = geometric_mean(row[key] / values[reference][key] for key in common)
        print(f'  {engine}: {ratio:.2f}×')


def fixed(workloads):
    engines = ['offscript', 'qjs', 'v8-jitless', 'hermes', 'v8']
    rates = {engine: {} for engine in engines}
    for name, entry in workloads.items():
        if name == 'floor-empty' or entry['group'] == 'page':
            continue
        results = [entry[e] for e in engines if entry[e]['status'] == 'ok']
        if len({r['digest'] for r in results}) > 1 or any(
                set(r['digests']) != {r['digest']} for r in results):
            raise ValueError(f'inconsistent output for {name}')
        if len(results) == len(engines):
            for engine in engines:
                rates[engine][name] = 1 / entry[engine]['exec']['per_iter_ms']
    relative('Fixed work', rates, 'qjs')


def wasm_metrics(data):
    """Keep a matching pair even if another engine fails the workload."""
    engines = ('compiled', 'run', 'javy', 'starling', 'nightmonkey')
    shared, memory = {}, defaultdict(list)
    matched = {peer: [] for peer in engines[2:]}
    warmup = data['warmup']
    for name, row in sorted(data['workloads'].items()):
        times, digests = {}, {}
        for key in engines:
            if key in row['errors']:
                continue
            samples = row['samples'][key]
            if len(samples) != data['rounds'] or any(
                    len(s['iters']) != warmup + data['measured'] or min(s['iters']) <= 0
                    for s in samples):
                raise ValueError(f'incomplete timings for {name} on {key}')
            times[key] = median(mean(s['iters'][warmup:]) for s in samples)
            digests[key] = {s['digest'] for s in samples}
        for peer in matched:
            keys = ('compiled', 'run', peer)
            if times.keys() >= set(keys) and len(set.union(*(digests[k] for k in keys))) == 1:
                matched[peer].append(times)
        if len(times) != len(engines) or len(set.union(*digests.values())) != 1:
            continue
        shared[name] = times
        for key in engines:
            memory[key].append(median(s['rss_kib'] for s in row['samples'][key]) / 1024)
    if not shared:
        raise ValueError('no shared Wasm workloads')
    rates = {k: geometric_mean(t['javy'] / t[k] for t in shared.values()) for k in engines}
    startup = {k: median(data['startup_ms'][k]) for k in engines}
    rss = {k: median(memory[k]) for k in engines}
    return shared, matched, rates, startup, rss


def wasm_engines(data):
    shared, matched, rates, startup, rss = wasm_metrics(data)
    print(f'Wasm engines ({len(shared)} shared, relative to Javy)')
    print(f'{"ms per iteration":20}', *(f'{key:>12}' for key in rates))
    for name in sorted(data['workloads']):
        if name in shared:
            print(f'{name:20}', *(f'{shared[name][key]:12.2f}' for key in rates))
        else:
            print(name, 'excluded from common set', data['workloads'][name]['errors'])
    for key in rates:
        print(f'  {key}: {rates[key]:.2f}×, startup {startup[key]:.2f} ms, peak RSS {rss[key]:.1f} MiB')
    for peer, rows in matched.items():
        if rows:
            for base in ('compiled', 'run'):
                ratios = [t[peer] / t[base] for t in rows]
                wins = sum(r > 1 for r in ratios)
                print(f'{base} vs {peer}  {geometric_mean(ratios):.2f}x  '
                      f'Offscript faster on {wins}/{len(rows)} matching workloads')


def octane(data):
    scores = defaultdict(lambda: defaultdict(list))
    repetitions = data.get('repetitions', 3)
    if 'benchmarks' in data:
        title, reference = 'Cached Octane', 'qjs'
        for case in data['benchmarks'].values():
            key = case['label']  # Throughput only. Exclude SplayLatency.
            for engine, entry in case['engines'].items():
                scores[engine][key] = [r['scores'][key] for r in entry.get('runs', []) if r['ok']]
    else:
        title, reference = 'Zoo / Octane', 'quickjs-ng'
        if not data.get('complete', True):
            raise ValueError('incomplete Zoo recording')
        samples = data['samples'] if 'samples' in data else data['runs']
        for run in samples:
            if run.get('phase', 'measurement') != 'measurement':
                continue
            if run['errors'] or run['exit_code'] or run['timeout']:
                raise ValueError(f"failed Zoo run for {run['engine']} {run['benchmark']}")
            for key, score in run['scores'].items():
                scores[run['engine']][key].append(score)
    values = {e: {k: median(v) for k, v in row.items() if len(v) == repetitions}
              for e, row in scores.items()}
    relative(title, values, reference)


def report(path):
    with path.open() as stream:
        if path.suffix == '.jsonl':
            data = [json.loads(line) for line in stream if line.strip()]
        else:
            data = json.load(stream)
    if not data:
        raise ValueError('empty recording')
    if isinstance(data, list):
        if 'runtime' in data[0]:
            sandbox_memory(data)
        elif 'route' in data[0]:
            standalone(data)
        else:
            ssr(data)
    elif 'executable_bytes' in data:
        executable_sizes(data['executable_bytes'])
    elif 'startup_ms' in data and 'workloads' in data:
        wasm_engines(data)
    elif 'workloads' in data:
        fixed(data['workloads'])
    elif data.get('runs') and 'arm' in data['runs'][0]:
        ssr(data['runs'])
    elif 'engines' in data and 'offscript-cold' in data['engines']:
        for engine, entry in data['engines'].items():
            runs = entry['runs']
            if not all(r['ok'] for r in runs):
                raise ValueError(f'failed startup sample for {engine}')
            wall = median(r['wall_s'] for r in runs) * 1000
            rss = median(r['rss_mib'] for r in runs)
            print(f'Startup {engine}: {wall:.2f} ms, peak RSS {rss:.1f} MiB')
    else:
        octane(data)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('files', type=Path, nargs='*', help='runner JSON or JSONL, or a directory of recordings (default: published samples)')
    args = parser.parse_args()
    paths = []
    for path in args.files or SUITES.values():
        if path.is_dir():
            found = [path / suite.name for suite in SUITES.values() if (path / suite.name).is_file()]
            paths += found or parser.error(f'{path}: no recordings')
        else:
            paths.append(path)
    for path in paths:
        try:
            report(path)
        except (ValueError, KeyError, TypeError, IndexError, OSError, ZeroDivisionError) as error:
            parser.error(f'{path}: {error}')
