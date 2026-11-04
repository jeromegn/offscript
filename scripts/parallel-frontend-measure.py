#!/usr/bin/env python3
"""Measure existing release CLIs; never builds, fetches or executes guest code.

The timed reference is the base with src/timings.rs's CPU reporting only.
Use --base for a separate, uninstrumented serial-instruction control.
Inputs are newline-preserving assembled .js workloads in --inputs.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import time

WORKLOADS = ('base', 'page-youtube-all', 'octane-mandreel', 'tooling-typescript-transpile')
PHASE = re.compile(r'\[timings\] (?P<indent> *)(?P<name>\S.*?)\s+(?P<wall>[\d.]+) ms\s+rss\s+(?P<rss>\d+) MiB\s+peak\s+(?P<peak>\d+) MiB(?:\s+cpu\s+(?P<cpu>[\d.]+) ms)?$')


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def measure(binary, source, out, tag, threads, cpus, cache, timings=True, page=False):
    env = {**os.environ, 'FERROSCRIPT_COMPILER_THREADS': str(threads),
           'FERROSCRIPT_TIMINGS': '1' if timings else '0', 'FERROSCRIPT_CACHE_DIR': str(cache)}
    wasm, log, perf = (out / (tag + suffix) for suffix in ('.wasm', '.log', '.perf'))
    # GNU time is supplied by Nix on this host; allow an explicit path elsewhere.
    timer = os.environ.get('FERROSCRIPT_MEASURE_TIME', '/run/current-system/sw/bin/time')
    arguments = [str(source), str(wasm)] if page else ['compile', str(source), '--link', 'runtime', '-o', str(wasm)]
    command = ['taskset', '-c', cpus, 'perf', 'stat', '-x,', '-e', 'instructions:u', '-o', str(perf),
               timer, '-f', 'RESOURCE %e %U %S %M', str(binary), *arguments]
    with log.open('w') as output:
        subprocess.run(command, env=env, stdout=output, stderr=output, check=True)
    text = log.read_text()
    resource = re.search(r'^RESOURCE ([\d.]+) ([\d.]+) ([\d.]+) (\d+)$', text, re.M)
    assert resource, log
    phases = []
    for line in text.splitlines():
        match = PHASE.fullmatch(line)
        if match:
            phases.append({'name': match['name'], 'depth': len(match['indent']) // 2,
                           'wall_ms': float(match['wall']),
                           'cpu_ms': float(match['cpu']) if match['cpu'] else None,
                           'rss_mib': int(match['rss']), 'peak_mib': int(match['peak'])})
    instructions = next(int(line.split(',')[0]) for line in perf.read_text().splitlines()
                        if ',instructions:u,' in line)
    return {'binary': str(binary), 'source': str(source), 'threads': threads,
            'wall_s': float(resource[1]), 'cpu_s': float(resource[2]) + float(resource[3]),
            'peak_rss_kib': int(resource[4]), 'instructions': instructions,
            'wasm_bytes': wasm.stat().st_size, 'sha256': digest(wasm), 'phases': phases,
            'command': command, 'log': str(log), 'perf': str(perf), 'wasm': str(wasm)}


def prepare_inputs(directory):
    """Use already fetched, pinned benchmark sources; never fetch here."""
    import bench
    directory.mkdir(parents=True, exist_ok=True)
    workload = bench.Workload(bench.BENCH / 'workloads/page-youtube-base')
    parts = [bench.resolve_part_path(workload, name, bench.WORK / 'src/page-youtube-base').read_text()
             for name in ['@external/dom-shim.js', '@external/base.js', 'bench.js']]
    (directory / 'base.js').write_text('\n'.join(parts))
    for name in WORKLOADS[1:]:
        workload = bench.Workload(bench.BENCH / 'workloads' / name)
        (directory / (name + '.js')).write_text(bench.assemble(workload, 1, bench.WORK / 'src' / name))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--base', type=Path, required=True)
    parser.add_argument('--base-timed', type=Path, required=True)
    parser.add_argument('--candidate', type=Path, required=True)
    parser.add_argument('--inputs', type=Path, required=True)
    parser.add_argument('--prepare-inputs', action='store_true', help='assemble inputs from already fetched benchmark sources')
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--rounds', type=int, default=2)
    parser.add_argument('--cpus', default='8-15')
    parser.add_argument('--page-parts', type=Path, help='measure frontend_probe executables using these prepared corpus directories')
    args = parser.parse_args()
    if args.prepare_inputs:
        prepare_inputs(args.inputs)
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    binaries = {name: path.resolve() for name, path in
                [('base', args.base), ('before', args.base_timed), ('after', args.candidate)]}
    caches = {name: out / ('cache-' + name) for name in binaries}
    page = args.page_parts is not None
    if page:
        sources = {name: (args.page_parts / ('page-youtube-base' if name == 'base' else name) / 'parts.json').resolve() for name in WORKLOADS}
        balanced = out / 'balanced-four-base.json'
        balanced.write_text(json.dumps([str((args.inputs / 'base.js').resolve())] * 4) + '\n')
        sources['balanced-four-base'] = balanced
    else:
        sources = {name: (args.inputs / (name + '.js')).resolve() for name in WORKLOADS}
    receipt = {'started': time.time(), 'cpus': args.cpus, 'rounds': args.rounds,
               'binaries': {name: {'path': str(path), 'sha256': digest(path)} for name, path in binaries.items()},
               'inputs': {name: {'path': str(path), 'bytes': path.stat().st_size, 'sha256': digest(path)} for name, path in sources.items()},
               'rows': []}
    def save():
        (out / 'results.json').write_text(json.dumps(receipt, indent=2) + '\n')
    warm = out / 'warm.js'
    warm.write_text('print(1);\n')
    if page:
        manifest = out / 'warm-parts.json'
        manifest.write_text(json.dumps([str(warm)]) + '\n')
        warm = manifest
        receipt['page_parts'] = {name: [{'path': item, 'bytes': Path(item).stat().st_size, 'sha256': digest(Path(item))} for item in json.loads(path.read_text())] for name, path in sources.items()}
    for name, binary in binaries.items():
        measure(binary, warm, out, 'warm-' + name, 1, args.cpus, caches[name], page=page)
    # Rotate worker order; alternate before/after rather than timing all of one
    # binary first. Each compile is a fresh process and a fresh source compile.
    for repetition in range(args.rounds):
        for w, (workload, source) in enumerate(sources.items()):
            counts = [1, 2, 4, 8]
            rotate = (repetition + w) % len(counts)
            counts = counts[rotate:] + counts[:rotate]
            for count in counts:
                kinds = ['before', 'after'] if (repetition + w) % 2 == 0 else ['after', 'before']
                for kind in kinds:
                    tag = f'{kind}-{workload}-{count}-r{repetition}'
                    row = measure(binaries[kind], source, out, tag, count, args.cpus, caches[kind], page=page)
                    row.update(kind=kind, workload=workload, repetition=repetition, timings=True)
                    receipt['rows'].append(row)
                    save()
                    print(tag, f"wall={row['wall_s']:.2f} cpu={row['cpu_s']:.2f} instructions={row['instructions']}", flush=True)
    # Compare actual shipping code at one worker, with all telemetry disabled.
    for repetition in range(0 if page else args.rounds):
        for workload, source in sources.items():
            for kind in (['base', 'after'] if repetition % 2 == 0 else ['after', 'base']):
                tag = f'serial-{kind}-{workload}-r{repetition}'
                row = measure(binaries[kind], source, out, tag, 1, args.cpus, caches[kind], timings=False)
                row.update(kind=kind, workload=workload, repetition=repetition, timings=False)
                receipt['rows'].append(row)
                save()
                print(tag, f"instructions={row['instructions']}", flush=True)
    for workload in sources:
        hashes = {row['sha256'] for row in receipt['rows'] if row['workload'] == workload}
        assert len(hashes) == 1, (workload, hashes)
    receipt['finished'] = time.time()
    receipt['all_bytes_identical'] = True
    save()


if __name__ == '__main__':
    main()
