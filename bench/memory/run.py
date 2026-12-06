#!/usr/bin/env python3
"""Resident memory of cached runs: peak RSS, anonymous and file-backed pages, and where they are.

Each script runs once to fill a private native-code cache (one per CLI), the
page cache is written back (`sync`, so freshly written cache files do not
count as dirty), then once measured with OFFSCRIPT_LOAD_TIMINGS=1 under
`perf stat -e instructions:u`. The report gives the process's peak RSS
(wait4), its anonymous and file-backed resident memory after the top level,
the GC heap and linear memories' resident bytes, and the run's user-space
instructions (the whole process, cached: no compilation).

    bench/memory/run.py --offscript target/release/offscript [--offscript OTHER] [--cpu 24] [--gc-heap-mib N] SCRIPT.js ...
"""
import argparse
import os
import pathlib
import re
import subprocess
import sys
import tempfile


def run(command, cpu, env):
    if cpu is not None:
        command = ['taskset', '-c', str(cpu)] + command
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        process = subprocess.Popen(command, stdout=out, stderr=err, env=env)
        _, status, usage = os.wait4(process.pid, 0)
        process.returncode = os.waitstatus_to_exitcode(status)
        out.seek(0)
        err.seek(0)
        stdout, stderr = out.read().decode(errors='replace'), err.read().decode(errors='replace')
    if process.returncode:
        sys.exit(f'{command}: exit {process.returncode}\n{stdout[-2000:]}\n{stderr[-2000:]}')
    return stdout, stderr, usage.ru_maxrss / 1024


def measure(offscript, script, cpu, cache, heap):
    env = dict(os.environ, OFFSCRIPT_CACHE_DIR=str(cache))
    flags = ['--gc-heap-mib', str(heap)] if heap else []
    run([str(offscript), 'run', *flags, str(script)], cpu, env)
    subprocess.run(['sync'], check=True)
    env['OFFSCRIPT_LOAD_TIMINGS'] = '1'
    with tempfile.NamedTemporaryFile('r', suffix='.csv') as stat:
        _, stderr, peak = run(['perf', 'stat', '-x,', '-e', 'instructions:u', '-o', stat.name, '--',
                               str(offscript), 'run', *flags, str(script)], cpu, env)
        instructions = next((int(l.split(',')[0]) for l in pathlib.Path(stat.name).read_text().splitlines()
                             if ',instructions' in l and l.split(',')[0].isdigit()), 0)
    marks = {m[0]: (float(m[1]), float(m[2])) for m in re.findall(
        r'^offscript-load (\S+(?: \S+)?)\s+[0-9.]+ ms\s+total\s+[0-9.]+ ms\s+rss anon\s+([0-9.]+) MiB file\s+([0-9.]+) MiB',
        stderr, re.M)}
    end = marks.get('top level') or (list(marks.values())[-1] if marks else (0, 0))
    gc = re.search(r'GC heap: capacity ([0-9.]+) MiB, ([0-9.]+) MiB resident', stderr)
    memories = sum(float(x) for x in re.findall(r'linear memory [0-9.]+ MiB \(([0-9.]+) MiB resident\)', stderr))
    return {'peak': peak, 'anon': end[0], 'file': end[1], 'gc_capacity': float(gc[1]) if gc else 0,
            'gc_resident': float(gc[2]) if gc else 0, 'memories': memories, 'instructions': instructions}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--offscript', action='append', required=True)
    parser.add_argument('--cpu', type=int, default=24)
    parser.add_argument('--gc-heap-mib', type=int, help="the CLI's initial GC heap (default: its own)")
    parser.add_argument('scripts', nargs='+')
    args = parser.parse_args()
    print(f'{"script":22} {"offscript":>16} {"peak":>7} {"anon":>7} {"file":>7} {"GC cap":>7} {"GC res":>7} '
          f'{"memories":>8} {"other anon":>10} {"instr G":>8}   (MiB)')
    with tempfile.TemporaryDirectory() as tmp:
        for script in args.scripts:
            for index, offscript in enumerate(args.offscript):
                r = measure(offscript, script, args.cpu, pathlib.Path(tmp) / f'cache-{index}', args.gc_heap_mib)
                other = r['anon'] - r['gc_resident'] - r['memories']
                print(f'{pathlib.Path(script).stem[:22]:22} {pathlib.Path(offscript).name[-16:]:>16} {r["peak"]:7.1f} '
                      f'{r["anon"]:7.1f} {r["file"]:7.1f} {r["gc_capacity"]:7.1f} {r["gc_resident"]:7.1f} '
                      f'{r["memories"]:8.2f} {other:10.1f} {r["instructions"] / 1e9:8.3f}', flush=True)


if __name__ == '__main__':
    main()
