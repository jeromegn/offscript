#!/usr/bin/env python3
"""Recompute offscript.run metrics from recorded samples or fresh runner output."""
import argparse
import json
from collections import defaultdict
from pathlib import Path
from statistics import geometric_mean, median

RECORDED = Path(__file__).resolve().parent / 'results' / 'a67390f01'
SUITES = ('ssr', 'standalone', 'zoo', 'fixed', 'tenants', 'cached', 'startup')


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
    for (arm, route), runs in launches(rows, 'arm', 'route').items():
        rss = median(r['peak_rss_mib'] for r in runs)
        print(f'Standalone {arm} {route}: {route_summary(runs)}, peak RSS {rss:.1f} MiB')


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
    parser.add_argument('files', type=Path, nargs='*', help='runner JSON or JSONL (default: published samples)')
    args = parser.parse_args()
    for path in args.files or [RECORDED / f'{name}.json' for name in SUITES]:
        try:
            report(path)
        except (ValueError, KeyError, TypeError, IndexError, OSError, ZeroDivisionError) as error:
            parser.error(f'{path}: {error}')
