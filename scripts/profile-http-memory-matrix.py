#!/usr/bin/env python3
"""Serial memory profiles of every HTTP workload, with independent fresh processes."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent
CASES = [('empty', 32), ('catalog', 32), ('stats', 32), ('json', 32),
         ('json', 128), ('gateway', 32), ('gateway', 128), ('proxy', 32), ('proxy', 128)]


def summarize(report):
    samples = report['samples']
    warm = next(s for s in samples if s['label'] == 'warm')
    drained = next(s for s in samples if s['label'] == 'drained')
    idle = [s for s in samples if s['label'] == 'idle'][-1]
    a, b = warm['memory_details']['after'], drained['memory_details']['before']
    requests = report['validated_requests']
    def total(details, key):
        return sum(w.get(key, 0) for w in details['workers'])
    def events(details, key):
        return sum(w.get('gc_events', {}).get(key, 0) for w in details['workers'])
    wasm = report['settings']['engine'] == 'wasm'
    last_gc = report['final_gc']
    result = {'requests': requests, 'partition_bytes': drained['resident_categories_bytes'],
        'rss_bytes': drained['memory_details']['pagemap_rss_bytes'],
        'smaps_totals_bytes': drained['memory_details']['smaps_totals_bytes'],
        'rss_plus_compiled_backing_bytes': drained['rss_plus_unmapped_compiled_cache_bytes'],
        'sampled_peak_rss_bytes': max(s['memory_details']['pagemap_rss_bytes'] for s in samples if s['label'] != 'after_final_census'),
        'idle_partition_bytes': idle['resident_categories_bytes'],
        'idle_rss_bytes': idle['memory_details']['pagemap_rss_bytes'],
        'gc_capacity_bytes': total(b, 'gc_heap_capacity_bytes'),
        'linear_capacity_bytes': total(b, 'linear_memory_bytes'),
        'occupied_before_idle_bytes': total(b, 'gc_occupied_bytes') if wasm else None,
        'retained_after_final_gc_bytes': sum(w['live_after_gc_bytes'] for w in last_gc['workers']),
        'packet_buffer_capacity_bytes': total(b, 'input_packet_capacity_bytes') + total(b, 'output_packet_capacity_bytes'),
        'quickjs_used_bytes': total(b, 'memory_used_bytes') if not wasm else None,
        'quickjs_malloc_bytes': total(b, 'malloc_bytes') if not wasm else None,
        'gc_collections_during_load': events(b, 'collections') - events(a, 'collections') if wasm else None,
        'gc_ms_during_load': (events(b, 'collection_nanoseconds') - events(a, 'collection_nanoseconds')) / 1e6 if wasm else None,
        'max_gc_pause_ms_since_start': max((w.get('gc_events', {}).get('max_collection_nanoseconds', 0) for w in b['workers'])) / 1e6 if wasm else None,
        'heap_growths_since_start': events(b, 'growths') if wasm else None,
        'heap_growth_ms_since_start': events(b, 'growth_nanoseconds') / 1e6 if wasm else None,
        'aligned_gc_allocation_churn_bytes_per_request': ((events(b, 'reclaimed_occupancy_bytes') - events(a, 'reclaimed_occupancy_bytes') + total(b, 'gc_occupied_bytes') - total(a, 'gc_occupied_bytes')) / requests) if wasm else None,
        'peak_post_gc_bytes_sum_of_worker_maxima': events(b, 'peak_post_gc_occupied_bytes') if wasm else None,
        'host_tables_drained': b['host_tables'],
        'rust_allocator_drained': b['rust_allocator'],
        'rust_allocator_idle': idle['memory_details']['before']['rust_allocator'],
        'max_abs_rss_scan_delta_bytes': max(abs(s['memory_details']['rss_scan_delta_bytes']) for s in samples),
        'max_sampling_seconds': max(s['memory_details']['sampling_seconds'] for s in samples),
        'max_sampling_attempts': max(s['memory_details']['attempts'] for s in samples),
        'process_drained': drained['process'], 'startup': report['startup']}
    types = {}
    if wasm:
        for w in last_gc['workers']:
            for ty, count, size in w['live_objects_by_type']:
                name = '|'.join(w['gc_type_names'].get(str(ty), [f'type_{ty}']))
                row = types.setdefault(name, {'count': 0, 'bytes': 0})
                row['count'] += count; row['bytes'] += size
        result['retained_types_after_final_gc'] = dict(sorted(types.items(), key=lambda pair: -pair[1]['bytes']))
    return result


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--server', type=Path, default=ROOT/'target/release/ferroscript-http')
    p.add_argument('--output', type=Path, required=True)
    p.add_argument('--rounds', type=int, default=2)
    p.add_argument('--seconds', type=float, default=5)
    p.add_argument('--oha', default=shutil.which('oha'))
    p.add_argument('--deno', default=shutil.which('deno'))
    args = p.parse_args()
    assert args.rounds > 0 and args.seconds > 0 and args.oha and args.deno
    out = args.output.resolve(); out.mkdir(parents=True, exist_ok=True)
    assert not (out/'summary.json').exists(), 'choose a fresh output directory'
    result = {'complete': False, 'protocol': '2 workers; initial 2 MiB per Wasm worker; isolated compilation; 0.5s warmup; serial fresh processes; ordinary idle GC; read-only snapshots during load; final census after 3 idle snapshots; sampling timings are not throughput benchmarks',
              'settings': {k: str(v) if isinstance(v, Path) else v for k, v in vars(args).items()},
              'server_sha256': hashlib.sha256(args.server.read_bytes()).hexdigest(), 'runs': []}
    def save(): (out/'summary.json').write_text(json.dumps(result, indent=2)+'\n')
    save()
    responses = {}
    for r in range(args.rounds):
        for workload, clients in CASES:
            for engine in (['wasm', 'quickjs'] if r % 2 == 0 else ['quickjs', 'wasm']):
                name = f'{workload}-c{clients}-{engine}-r{r}'
                subprocess.run([sys.executable, str(ROOT/'scripts/profile-http-memory.py'),
                    '--production-residency', '--post-load-census', '--server', str(args.server.resolve()),
                    '--output', str(out/name), '--workload', workload, '--clients', str(clients),
                    '--engine', engine, '--seconds', str(args.seconds), '--oha', args.oha,
                    '--deno', args.deno], cwd=ROOT, check=True)
                report = json.loads((out/name/'report.json').read_text())
                assert report['complete'] and report['hashes']['server'] == result['server_sha256']
                key = (workload, clients)
                assert responses.setdefault(key, report['response_sha256']) == report['response_sha256'], 'engine response mismatch'
                result['runs'].append({'workload': workload, 'clients': clients, 'engine': engine,
                    'round': r, 'report': str(out/name/'report.json'), **summarize(report)})
                save()
    result['complete'] = True; save()


if __name__ == '__main__': main()
