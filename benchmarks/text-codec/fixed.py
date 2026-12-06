#!/usr/bin/env python3
"""Fixed codec costs, warm native N-minus-zero; run in an 8 GiB scope."""
import argparse
import json
import os
import pathlib
import re
import statistics
import subprocess

p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--offscript', default='target/test262/offscript')
p.add_argument('--out', required=True)
p.add_argument('--repeats', type=int, default=3)
p.add_argument('--iterations', type=int, default=200000)
p.add_argument('--cpu', default='16')
a = p.parse_args()
root = pathlib.Path(a.out).resolve()
root.mkdir(parents=True, exist_ok=True)
env = dict(os.environ, OFFSCRIPT_CACHE_DIR=str(root / 'cache'))
binary = str(pathlib.Path(a.offscript).resolve())
cases = {
    'control': 'result = encoder;',
    'literal': 'result = { x: 1 }; checksum += result.x;',
    'decoder': 'result = new TextDecoder();',
    'decoder-utf-8': 'result = new TextDecoder("utf-8");',
    'decoder-utf8': 'result = new TextDecoder("utf8");',
    'decoder-utf-16le': 'result = new TextDecoder("utf-16le");',
    'decoder-options': 'result = new TextDecoder(undefined, options);',
    'encoder': 'result = new TextEncoder();',
    'decode': 'result = decoder.decode();',
    'decode-view': 'result = decoder.decode(bytes);',
    'decode-options': 'result = decoder.decode(undefined, options);',
    'encode': 'result = encoder.encode();',
    'encode-string': 'result = encoder.encode("");',
    'encodeInto': 'result = encoder.encodeInto("", destination);',
}
rows = []
for name, body in cases.items():
    paths = []
    for n in [0, a.iterations]:
        path = root / f'{name}-{n}.js'
        path.write_text('const encoder=new TextEncoder();const decoder=new TextDecoder();'
                        'const bytes=new Uint8Array(0);const destination=new Uint8Array(16);'
                        'const options={};function bench(n){let checksum=0;let result;'
                        'const start=Date.now();for(let i=0;i<n;i++){' + body +
                        'checksum+=result?1:0;}console.log("elapsed "+(Date.now()-start)+" checksum "+checksum);}'
                        f'bench({n});\n')
        paths.append(path)
    for path in paths:
        subprocess.run([binary, 'run', str(path)], env=env, check=True,
                       capture_output=True, timeout=180)
    samples = []
    for rep in range(a.repeats):
        counts = []
        elapsed = 0
        for i, path in enumerate(paths):
            stat = root / f'{name}-{i}-{rep}.perf'
            r = subprocess.run(['taskset', '-c', a.cpu, 'perf', 'stat', '-x,',
                                '-e', 'instructions:u', '-o', str(stat), binary, 'run', str(path)],
                               env=env, check=True, capture_output=True, text=True, timeout=180)
            counts.append(int(next(line.split(',')[0] for line in stat.read_text().splitlines()
                                   if ',instructions:u,' in line)))
            if i:
                elapsed = float(re.search(r'elapsed (\d+)', r.stdout)[1])
        samples.append({'instructions_per_call': (counts[1]-counts[0])/a.iterations,
                        'ns_per_call': elapsed*1e6/a.iterations, 'counts': counts})
    row = {'case': name, 'iterations': a.iterations, 'samples': samples,
           'instructions_per_call': statistics.median(s['instructions_per_call'] for s in samples),
           'load': pathlib.Path('/proc/loadavg').read_text().strip()}
    rows.append(row)
    print(json.dumps(row), flush=True)
    (root / 'results.json').write_text(json.dumps(rows, indent=2)+'\n')
