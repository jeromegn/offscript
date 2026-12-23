#!/usr/bin/env python3
"""Compare synchronous and worker tier-ups with shared runtime/engines warmed.
The probe must be bench/probes/tier0_background.rs built with release settings. Source
must be the complete dom-shim + base.js load, including its load-end check.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import statistics
import shutil
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--probe', type=Path, required=True)
    parser.add_argument('--source', type=Path, required=True)
    parser.add_argument('--work', type=Path, required=True)
    parser.add_argument('--cpu', default='10')
    parser.add_argument('--threshold', default='10000')
    parser.add_argument('--base-threshold', default='1000')
    parser.add_argument('--cases', nargs='+', choices=['micro', 'base-load', 'burst'], default=['micro', 'base-load', 'burst'])
    parser.add_argument('--repetitions', type=int, default=3)
    args = parser.parse_args()
    root = args.work.resolve()
    root.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, TMPDIR=str(root), OFFSCRIPT_CACHE_DIR=str(root / 'cache'),
               OFFSCRIPT_COMPILER_THREADS='1', RAYON_NUM_THREADS='1')
    probe = args.probe.resolve()
    warm = root / 'warm.js'
    warm.write_text("/a/.test('a'); new Intl.NumberFormat('en').format(1); Temporal.Now.instant(); 'a'.normalize();\n")
    subprocess.run(['taskset', '-c', args.cpu, str(probe), str(warm), 'sync', args.threshold],
                   env=env, check=True, capture_output=True)
    micro = root / 'micro.js'
    micro.write_text('function bgHot(n) { var sum=0; for(var i=0;i<n;i++)sum+=i; return sum; }\n'
                     'for(var i=0;i<12000;i++)bgHot(3); print(bgHot(20));\n')
    burst = root / 'burst.js'
    burst.write_text('\n'.join(f'function bgBurst{i}(n) {{ return n + {i}; }}' for i in range(60))
                     + '\nfor(var j=0;j<10001;j++){' + ''.join(f'bgBurst{i}(j);' for i in range(60))
                     + '}\nprint(bgBurst59(1));\n')
    receipt = {'cpu': args.cpu, 'threshold': args.threshold,
               'base_threshold': args.base_threshold, 'cache': 'shared runtime and fixed engines warmed, source/program units cold', 'rows': {}}
    for case, source in [('micro', micro), ('base-load', args.source.resolve()), ('burst', burst)]:
        if case not in args.cases:
            continue
        threshold = args.base_threshold if case == 'base-load' else args.threshold
        samples = {mode: [] for mode in ['sync', 'background']}
        for repeat in range(args.repetitions):
            for mode in samples:
                rss = root / f'{case}-{mode}-{repeat}.rss'
                run = subprocess.run([shutil.which('time'), '-f', '%M', '-o', str(rss), 'taskset', '-c', args.cpu,
                                      str(probe), str(source), mode, threshold],
                                     env=env, check=True, capture_output=True, text=True)
                sample = json.loads(run.stdout.splitlines()[-1])
                sample['peak_rss_kib'] = int(rss.read_text())
                samples[mode].append(sample)
                (root / f'{case}-{mode}-{repeat}.stderr').write_text(run.stderr)
        assert len({s['output'] for values in samples.values() for s in values}) == 1
        row = {'sha256': hashlib.sha256(source.read_bytes()).hexdigest(), 'samples': samples}
        for mode, values in samples.items():
            turns = [s['turns'][0] for s in values]
            row[mode] = {
                'execute_ms': statistics.median(t['execute_ms'] for t in turns),
                'sync_wait_ms': statistics.median(t['sync_wait_ms'] for t in turns),
                'requests': [t['page_thread']['requests'] if mode == 'background' else t['sync_tierups'] for t in turns],
                'page_thread_ms': statistics.median(sum(t['page_thread'][x] for x in ['enqueue_ms', 'snapshot_ms', 'install_ms']) for t in turns),
                'worker_ms': statistics.median(t['worker_ms'] for t in turns),
                'snapshot_ms': statistics.median(t['snapshot_ms'] for t in turns),
                'install_ms': statistics.median(t['install_ms'] for t in turns),
                'rss_kib': [s['peak_rss_kib'] for s in values],
            }
        receipt['rows'][case] = row
        print(case, row['sync'], row['background'], flush=True)
        (root / 'results.json').write_text(json.dumps(receipt, indent=2) + '\n')


if __name__ == '__main__':
    main()
