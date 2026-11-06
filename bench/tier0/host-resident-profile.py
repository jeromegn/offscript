#!/usr/bin/env python3
"""Attribute a stopped CLI's present ELF text pages to symbols (not execution).

Use --pid after the guest prints a marker and is SIGSTOPped. Alternatively,
--pages accepts file offsets, one hex page per line, with optional `map` lines
from a saved pagemap capture. Neither mincore nor the backing file's page cache
can establish process RSS: this reads the present bit in /proc/PID/pagemap.
Requires binutils; does not fault pages into the inspected process.
"""
import argparse
import bisect
import collections
import json
from pathlib import Path
import re
import struct
import subprocess


def sections(binary):
    result = []
    for line in subprocess.check_output(['readelf', '-SW', str(binary)], text=True).splitlines():
        match = re.search(r'\[\s*\d+\]\s+(\S+)\s+(\S+)\s+([0-9a-f]+)\s+([0-9a-f]+)\s+([0-9a-f]+)\s+\S+\s+(\S+)', line)
        if match:
            name, kind, address, offset, size, flags = match.groups()
            if kind != 'NOBITS':
                result.append((name, int(address, 16), int(offset, 16), int(size, 16), flags))
    return result


def present_pages(pid, binary, page_size):
    pages = []
    with open(f'/proc/{pid}/pagemap', 'rb', buffering=0) as pagemap:
        for line in Path(f'/proc/{pid}/maps').read_text().splitlines():
            fields = line.split(maxsplit=5)
            if len(fields) != 6 or fields[5] != str(binary):
                continue
            start, end = (int(x, 16) for x in fields[0].split('-'))
            offset = int(fields[2], 16)
            pagemap.seek(start // page_size * 8)
            entries = pagemap.read((end - start) // page_size * 8)
            for i, (entry,) in enumerate(struct.iter_unpack('<Q', entries)):
                if entry & (1 << 63):
                    pages.append(offset + i * page_size)
    return pages


def attribute(binary, pages, page_size):
    elf_sections = sections(binary)
    symbols = []
    for line in subprocess.check_output(['nm', '-n', '-S', '-C', '--defined-only', str(binary)], text=True).splitlines():
        match = re.fullmatch(r'([0-9a-f]+) ([0-9a-f]+) [tT] (.*)', line)
        if match:
            symbols.append((int(match[1], 16), int(match[2], 16), match[3]))
    # Aliases can share an address. Pick one deterministically and never count
    # overlapping extents twice. Padding is reported separately.
    symbols = sorted({address: (size, name) for address, size, name in symbols}.items())
    starts = [address for address, _ in symbols]
    functions = collections.Counter()
    by_section = collections.Counter()
    for page in sorted(set(pages)):
        for section, address, offset, size, flags in elf_sections:
            lo, hi = max(page, offset), min(page + page_size, offset + size)
            if lo >= hi or 'A' not in flags or section == '.tbss':
                continue
            by_section[section] += hi - lo
            if 'X' not in flags:
                continue
            lo, hi = lo + address - offset, hi + address - offset
            i = max(0, bisect.bisect_right(starts, lo) - 1)
            attributed = 0
            while i < len(symbols) and starts[i] < hi:
                start, (length, name) = symbols[i]
                end = min(start + length, starts[i + 1] if i + 1 < len(starts) else hi)
                overlap = max(0, min(end, hi) - max(start, lo))
                functions[name] += overlap
                attributed += overlap
                i += 1
            functions['[padding or no symbol]'] += hi - lo - attributed
    crates = collections.Counter()
    for function, count in functions.items():
        match = re.match(r'<*([A-Za-z_][A-Za-z_0-9]*)::', function)
        crates[match[1] if match else '[C/anonymous/padding]'] += count
    return dict(page_size=page_size, present_file_pages=len(set(pages)),
                section_bytes=dict(by_section.most_common()),
                text_crate_bytes=dict(crates.most_common()),
                text_function_bytes={name: count for name, count in functions.most_common() if count})


def main():
    import os
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument('--pid', type=int)
    source.add_argument('--pages', type=Path)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    page_size = os.sysconf('SC_PAGE_SIZE')
    binary = args.binary.resolve()
    pages = present_pages(args.pid, binary, page_size) if args.pid else [
        int(line, 16) for line in args.pages.read_text().splitlines()
        if line and not line.startswith('map ')]
    report = attribute(binary, pages, page_size)
    args.output.write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps({key: value for key, value in report.items() if key != 'text_function_bytes'}, indent=2))


if __name__ == '__main__':
    main()
