#!/usr/bin/env python3
"""Update optional ELF startup placement hints from perf recordings.

Record cached CLI runs with `perf record -e page-faults -c 1 -d -o FILE -- ...`.
Pass the exact executable that produced each recording. Missing input sections
remain in the linker's ordinary order; the profile never removes code.
Instruction samples also find executed functions already mapped by fault-around:
`perf record -e instructions:u -c 1000 -d -o FILE -- ...`.
"""
import argparse
import bisect
from pathlib import Path
import re
import struct
import subprocess


def executable_delta(binary):
    """Translate perf's DSO file offsets to ELF symbol virtual addresses."""
    with binary.open('rb') as f:
        header = f.read(64)
        if header[:6] != b'\x7fELF\x02\x01':
            raise ValueError('expected a little-endian ELF64 executable')
        phoff = struct.unpack_from('<Q', header, 32)[0]
        entsize, count = struct.unpack_from('<HH', header, 54)
        f.seek(phoff)
        for _ in range(count):
            entry = f.read(entsize)
            kind, flags, offset, address = struct.unpack_from('<IIQQ', entry)
            if kind == 1 and flags & 1:  # PT_LOAD, PF_X
                return address - offset
    raise ValueError('ELF has no executable load segment')


def section_pattern(symbol):
    # Rust v0 crate disambiguators and LTO/C optimizer suffixes are build-specific.
    # The remaining mangling is only a hint: a changed instantiation can miss
    # without affecting linking or semantics.
    symbol = re.sub(r'Cs[0-9A-Za-z]+_', 'Cs*_', symbol)
    symbol = re.sub(r'h[0-9a-f]{16}(?=E)', 'h*', symbol)
    return re.sub(r'\.(?:llvm|isra|constprop)\.[0-9]+$', '*', symbol)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--binary', type=Path, required=True)
    p.add_argument('--perf-data', type=Path, action='append', required=True)
    p.add_argument('--existing', type=Path)
    p.add_argument('--output', type=Path, required=True)
    a = p.parse_args()
    binary = a.binary.resolve()
    delta = executable_delta(binary)
    nm = subprocess.check_output(['nm', '-n', '-S', '--defined-only', str(binary)], text=True)
    symbols = []
    for line in nm.splitlines():
        m = re.fullmatch(r'([0-9a-f]+) ([0-9a-f]+) [tT] (.*)', line)
        if m:
            symbols.append((int(m[1], 16), int(m[2], 16), m[3]))
    starts = [entry[0] for entry in symbols]
    patterns = []
    if a.existing:
        patterns = re.findall(r'^\s*\*\(\.text\.(.*)\)$', a.existing.read_text(), re.M)
    seen = set(patterns)
    count = 0
    offset = re.compile(re.escape(binary.name) + r'\+0x([0-9a-f]+)\)')
    for recording in a.perf_data:
        # Keep long traces out of the terminal; stream them rather than retaining
        # another recording-sized representation in Python.
        process = subprocess.Popen(
            ['perf', 'script', '-i', str(recording), '--no-demangle',
             '-F', 'ip,dso,addr,dsoff'], stdout=subprocess.PIPE, text=True)
        for line in process.stdout:
            for match in offset.finditer(line):
                address = int(match[1], 16) + delta
                i = bisect.bisect_right(starts, address) - 1
                if i < 0 or address >= starts[i] + symbols[i][1]:
                    continue
                pattern = section_pattern(symbols[i][2])
                if pattern not in seen:
                    seen.add(pattern)
                    patterns.append(pattern)
                    count += 1
        if process.wait():
            raise RuntimeError(f'perf script failed for {recording}')
    a.output.write_text(
        '/* Generated startup placement hints; see docs/mem-retained.md.\n'
        ' * Compiler hashes are wildcards. Unmatched sections retain their normal order.\n'
        ' * Regenerate with bench/tier0/host-text-profile.py. */\n'
        '/* The dynamic loader has consumed these immutable records before main.\n'
        ' * Keep their bounds so the CLI can discard resident input pages afterward. */\n'
        'HIDDEN(__ferroscript_rela_start = ADDR(.rela.dyn));\n'
        'HIDDEN(__ferroscript_rela_end = ADDR(.rela.dyn) + SIZEOF(.rela.dyn));\n'
        'SECTIONS { .text.ferroscript_startup : {\n'
        + ''.join(f'  *(.text.{pattern})\n' for pattern in patterns)
        + '} } INSERT BEFORE .text;\n')
    print(f'{len(patterns)} placement hints ({count} added) -> {a.output}')


if __name__ == '__main__':
    main()
