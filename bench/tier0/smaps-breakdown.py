#!/usr/bin/env python3
"""Attribute a saved self-smaps snapshot, keeping every VMA in the JSON receipt.

Capture with OFFSCRIPT_LOAD_TIMINGS=1 OFFSCRIPT_LOAD_SMAPS_DIR=DIR.
An optional `strace -f -k -e mmap,mprotect,munmap,brk` trace identifies anonymous
allocation sources. Trace/snapshot diagnostics must not be timed benchmarks.
Mixed allocator VMAs cannot assign RSS to individual allocations (e.g. tables).
"""
import argparse
import collections
import json
from pathlib import Path
import re

HEADER = re.compile(r'^([0-9a-f]+)-([0-9a-f]+)\s+(\S+)\s+([0-9a-f]+)\s+\S+\s+\d+\s*(.*)$')


def mappings(path):
    rows = []
    for line in path.read_text().splitlines():
        match = HEADER.match(line)
        if match:
            start, end, perms, offset, name = match.groups()
            rows.append(dict(start=int(start, 16), end=int(end, 16), perms=perms,
                             offset=int(offset, 16), path=name))
        elif ':' in line and rows:
            key, value = line.split(':', 1)
            if value.strip().split()[0].isdigit():
                rows[-1][key] = int(value.strip().split()[0])
    return rows


def sources(path):
    if path is None:
        return []
    result = []
    for block in re.split(r'(?m)(?=^\d+\s+mmap\()', path.read_text())[1:]:
        line = block.splitlines()[0]
        match = re.search(r'mmap\(.*?, (\d+), .*\) = (0x[0-9a-f]+)', line)
        if not match or 'MAP_ANONYMOUS' not in line:
            continue
        stack = '\n'.join(block.split('\n')[1:]).split('\n\n')[0]
        # Stop at the next syscall, rather than borrowing a later call's stack.
        stack = re.split(r'\n\d+\s', stack)[0]
        if '_rjem_' in stack:
            kind = 'malloc: jemalloc extents'
        elif 'alloc_new_heap' in stack or 'new_heap' in stack or 'sysmalloc' in stack:
            kind = 'malloc: glibc arenas'
        elif 'getrandom_vdso' in stack:
            kind = 'glibc getrandom state'
        elif 'allocate_sigaltstack' in stack or ('stack_overflow' in stack and 'MAP_STACK' in line):
            kind = 'thread signal stacks'
        elif 'MAP_STACK' in line:
            kind = 'thread stacks'
        elif 'mark_compact' in stack or 'GcHeap' in stack or 'gc_store' in stack:
            kind = 'Wasm GC heap and metadata'
        elif 'MmapMemory' in stack or 'Memory3new' in stack:
            kind = 'Wasm linear memories'
        elif '__libc_malloc' in stack or '__libc_calloc' in stack or '__libc_realloc' in stack:
            kind = 'malloc: glibc arenas'
        elif 'MAP_DROPPABLE' in line or '_dl_' in stack or '__minimal_malloc' in stack:
            kind = 'loader, TLS and glibc thread bookkeeping'
        else:
            kind = 'anonymous: unresolved source'
        result.append((int(match[2], 16), int(match[1]), kind))
    return result


def classify(row, previous, executable, allocations):
    path, perms = row['path'], row['perms']
    if path == str(executable):
        if 'x' in perms:
            return 'binary text'
        return 'binary data/RELRO' if row['offset'] and row.get('Anonymous', 0) else 'binary rodata'
    if path.removesuffix(' (deleted)').endswith(('.cwasm', '.tier')):
        if 'w' in perms:
            return 'Wasm linear memories (file image)'
        part = 'text' if 'x' in perms else 'rodata/metadata'
        module = 'runtime' if '/runtime-v' in path else ('shared engine' if '/runtime-engine-' in path else 'shell and entry')
        return f'Wasmtime {module} {part}'
    if path.startswith('/'):
        return 'shared libraries' if '.so' in path or '/ld-' in path else 'other mapped files'
    if path == '[heap]':
        return 'malloc: glibc heap'
    if path.startswith('[stack'):
        return 'thread stacks'
    if path.startswith('[v'):
        return 'kernel vvar/vdso'
    if previous and previous['end'] == row['start'] and previous['path'] == str(executable):
        return 'binary bss'
    if previous and previous['end'] == row['start'] and '.so' in previous['path']:
        # Linux can merge a later malloc mmap with the library's BSS VMA.
        # Keep its measured RSS intact rather than inventing a resident split.
        if any(row['start'] < start < row['end'] and kind.startswith('malloc:')
               for start, size, kind in allocations):
            return 'malloc and library bss (mixed VMA)'
        return 'shared libraries (anonymous bss)'
    for start, size, kind in reversed(allocations):
        if start <= row['start'] < start + size:
            return kind
    return 'anonymous: unresolved source'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('smaps', type=Path)
    parser.add_argument('--executable', type=Path, required=True)
    parser.add_argument('--trace', type=Path)
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    rows = mappings(args.smaps)
    allocations = sources(args.trace)
    totals = collections.defaultdict(collections.Counter)
    previous = None
    for row in rows:
        row['group'] = classify(row, previous, args.executable.resolve(), allocations)
        for key in ['Size', 'Rss', 'Private_Dirty', 'Anonymous']:
            totals[row['group']][key] += row[key]
        previous = row
    receipt = dict(smaps=str(args.smaps), executable=str(args.executable.resolve()),
                   groups=dict(totals), mappings=rows)
    args.out.write_text(json.dumps(receipt, indent=2) + '\n')
    print('| Mapping group | RSS KiB | Private_Dirty KiB |')
    print('| --- | ---: | ---: |')
    for group, stats in sorted(totals.items(), key=lambda item: -item[1]['Rss']):
        if stats['Rss']:
            print(f'| {group} | {stats["Rss"]:,} | {stats["Private_Dirty"]:,} |')
    print(f'| Total | {sum(r["Rss"] for r in rows):,} | {sum(r["Private_Dirty"] for r in rows):,} |')


if __name__ == '__main__':
    main()
