#!/usr/bin/env python3
"""Compare layout-record reuse on pairs of release builds.

Uses already built release CLIs; never builds, fetches or runs JavaScript.
All generated units, layout records, logs and JSON stay in --out. A fresh
in-memory Wasmtime cache is used per pair with the browser profile's quick-tier
settings.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import time
# Shared bench inputs, probes and tools; override with $OFFSCRIPT_AGENT_ROOT.
AGENT_ROOT = Path(os.environ.get('OFFSCRIPT_AGENT_ROOT') or '/data/ferro-agents')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--base', type=Path, required=True)
    parser.add_argument('--candidate', type=Path, required=True)
    parser.add_argument('--probe', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--bench', type=Path, default=AGENT_ROOT / 'bench')
    parser.add_argument('--cpus', default='16,17')
    parser.add_argument('--kinds', default='base,candidate', help='base,candidate or either alone; preserves the other kind in an existing output directory')
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    sources = {name: args.bench / 'youtube-versions' / f'{name}-es6.js'
               for name in ['57bae81f', '0229cd64', 'cbcfbf2f', '11a45ffb', 'ef321720', '4a1e575f']}
    for name, file in [('vue-old', 'vue-3.4.37.global.prod.js'), ('vue-new', 'vue-3.4.38.global.prod.js'),
                       ('react-old', 'react-dom-18.2.0.production.min.js'), ('react-new', 'react-dom-18.3.1.production.min.js')]:
        sources[name] = args.bench / 'other-versions' / file
    pairs = list(zip(list(sources)[:5], list(sources)[1:6]))
    pairs += [('0229cd64', '4a1e575f'), ('vue-old', 'vue-new'), ('react-old', 'react-new')]
    kinds = set(args.kinds.split(','))
    if not kinds or not kinds <= {'base', 'candidate'}:
        parser.error('--kinds must select base, candidate or both')
    saved = out / 'compiles.json'
    rows = [row for row in json.loads(saved.read_text()) if row['kind'] not in kinds] if saved.exists() else []

    def run(command, label, env, instructions=False):
        start = time.monotonic()
        if instructions:
            command = ['perf', 'stat', '-x', ';', '-e', 'instructions:u', '-o', str(out / f'{label}.perf'), '--'] + command
        with (out / f'{label}.log').open('w') as log:
            process = subprocess.Popen(command, env=env, stdout=log, stderr=subprocess.STDOUT)
            _, status, usage = os.wait4(process.pid, 0)
            process.returncode = os.waitstatus_to_exitcode(status)
        if process.returncode:
            raise RuntimeError(f'{label}: exit {process.returncode}; see {out / (label + ".log")}')
        row = dict(wall_s=time.monotonic() - start, cpu_s=usage.ru_utime + usage.ru_stime,
                   peak_mib=usage.ru_maxrss / 1024)
        if instructions:
            for line in (out / f'{label}.perf').read_text().splitlines():
                fields = line.split(';')
                if len(fields) > 2 and fields[2] == 'instructions:u':
                    row['instructions'] = int(fields[0].replace(',', ''))
            if 'instructions' not in row:
                raise RuntimeError(f'instruction count unavailable for {label}')
        return row

    probe = str(args.probe.resolve())
    env = dict(os.environ, RAYON_NUM_THREADS='8')
    # Warm each CLI's runtime cache outside the compilation measurements.
    warm = out / 'warm.js'
    warm.write_text('print(1);\n')
    for kind, cli in [('base', args.base), ('candidate', args.candidate)]:
        if kind not in kinds:
            continue
        directory = out / kind
        directory.mkdir(exist_ok=True)
        local = dict(env, OFFSCRIPT_CACHE_DIR=str(directory / 'cache'), OFFSCRIPT_LAYOUT_DEBUG='1', OFFSCRIPT_TIMINGS='1')
        command = ['taskset', '-c', args.cpus, str(cli.resolve()), 'compile']
        run(command + [str(warm), '--link', 'runtime', '-o', str(directory / 'warm.wasm')], f'{kind}-warm', local)
        # The first unit of each pair always records a fresh layout, not one
        # accumulated through earlier releases. Keep a separate output per pair.
        for name, source in sources.items():
            label = f'{kind}-{name}-fresh'
            output = directory / f'{name}.wasm'
            layout = directory / f'{name}.layout'
            result = run(command + [str(source), '--link', 'runtime', '-o', str(output)], label,
                         dict(local, OFFSCRIPT_LAYOUT_OUT=str(layout)), instructions=True)
            rows.append(dict(kind=kind, source=name, mode='fresh', **result,
                             unit_bytes=output.stat().st_size, record_bytes=layout.stat().st_size))
            (out / 'compiles.json').write_text(json.dumps(rows, indent=2) + '\n')
            print(label, result, flush=True)
        for old, new in pairs:
            label = f'{kind}-{old}-{new}'
            output = directory / f'{old}-{new}.wasm'
            layout = output.with_suffix('.layout')
            result = run(command + [str(sources[new]), '--link', 'runtime', '-o', str(output)], label,
                         dict(local, OFFSCRIPT_LAYOUT_FROM=str(directory / f'{old}.layout'), OFFSCRIPT_LAYOUT_OUT=str(layout)), instructions=True)
            rows.append(dict(kind=kind, source=new, previous=old, mode='follow', **result,
                             unit_bytes=output.stat().st_size, record_bytes=layout.stat().st_size))
            (out / 'compiles.json').write_text(json.dumps(rows, indent=2) + '\n')
            # Use the same probe (and engine settings) for both compilers.
            run(['taskset', '-c', args.cpus, probe, 'reuse', str(directory / f'{old}.wasm'), str(output)], label + '-reuse', env)
            run(['taskset', '-c', args.cpus, probe, 'cache', '--quick', '--bowser', str(directory / f'{old}.wasm'), str(output)], label + '-cache', env)
            print(label, result, flush=True)


if __name__ == '__main__':
    main()
