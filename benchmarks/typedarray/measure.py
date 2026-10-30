#!/usr/bin/env python3
"""Count user-space instructions of the typed-array benchmarks.

Each benchmark declares its work count as `const NAME = N; // work`. Every
CLI compiles the program and a copy with a zero
work count; the reported count is the difference of the two runs' medians, so
Wasmtime compilation, runtime start-up and setup are excluded.

  benchmarks/typedarray/measure.py --cli new=target/test262/ferroscript --cli old=/tmp/ferroscript-ref
"""
import argparse
import re
import statistics
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
WORK = re.compile(r'^const (\w+) = (\d+); // work$', re.M)


def perf_stat(command, cpus):
    with tempfile.NamedTemporaryFile('r', suffix='.csv') as stat:
        result = subprocess.run(['taskset', '-c', cpus, 'perf', 'stat', '-x,', '-e', 'instructions:u',
                                 '-o', stat.name, '--', *map(str, command)],
                                capture_output=True, text=True, timeout=600)
        if result.returncode:
            raise RuntimeError(f'{command} failed: {result.stderr[-800:]}')
        for line in Path(stat.name).read_text().splitlines():
            fields = line.split(',')
            if len(fields) > 2 and fields[2].startswith('instructions'):
                return result, int(fields[0])
    raise RuntimeError('no instruction count')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cli', action='append', required=True, metavar='NAME=PATH')
    parser.add_argument('--cpus', default='14')
    parser.add_argument('--repetitions', type=int, default=3)
    parser.add_argument('benchmarks', nargs='*')
    args = parser.parse_args()
    clis = [tuple(item.split('=', 1)) for item in args.cli]
    names = args.benchmarks or sorted(p.stem for p in HERE.glob('*.js'))
    with tempfile.TemporaryDirectory(prefix='typedarray-bench-') as directory:
        directory = Path(directory)
        rows = []
        for name in names:
            source = (HERE / f'{name}.js').read_text()
            assert len(WORK.findall(source)) == 1, name
            zero = WORK.sub(lambda m: f'const {m.group(1)} = 0; // work', source)
            row = {'name': name}
            for cli, path in clis:
                outputs = {}
                for variant, text in (('work', source), ('zero', zero)):
                    js = directory / f'{name}-{variant}.js'
                    js.write_text(text)
                    wasm = directory / f'{name}-{variant}-{cli}.wasm'
                    _, compile_count = perf_stat([path, 'compile', js, '-o', wasm], args.cpus)
                    counts = []
                    for _ in range(args.repetitions):
                        result, count = perf_stat([path, 'run', wasm], args.cpus)
                        counts.append(count)
                    outputs[variant] = (statistics.median(counts), result.stdout.strip(),
                                        compile_count, wasm.stat().st_size)
                row[cli] = (outputs['work'][0] - outputs['zero'][0], outputs['work'][1],
                            outputs['work'][2], outputs['work'][3])
            rows.append(row)
            cells = [f"{cli}={row[cli][0] / 1e6:,.1f}M" for cli, _ in clis]
            if len(clis) > 1:
                cells.append(f"ratio={row[clis[0][0]][0] / max(1, row[clis[-1][0]][0]):.3f}")
            print(f"{name:10}", *cells, *(f"out[{cli}]={row[cli][1]!r}" for cli, _ in clis), flush=True)
        print()
        print('| Benchmark | ' + ' | '.join(f'{cli} instructions' for cli, _ in clis) + ' |')
        print('| --- |' + ' ---: |' * len(clis))
        for row in rows:
            print(f"| {row['name']} | " + ' | '.join(f"{row[cli][0] / 1e6:,.1f} M" for cli, _ in clis) + ' |')
        print()
        for cli, _ in clis:
            sizes = {row['name']: row[cli][3] for row in rows}
            compiles = {row['name']: row[cli][2] for row in rows}
            print(cli, 'output bytes', sizes)
            print(cli, 'compile instructions (M)', {k: round(v / 1e6) for k, v in compiles.items()})


if __name__ == '__main__':
    main()
