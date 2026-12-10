#!/usr/bin/env python3
"""Rewrite regress's src/unicodetables.rs to compact, lazily decoded tables.

regress generates its Unicode tables as `[Interval; N]` constants (8 bytes per
range) and emoji sequence tables as `&[&[u32]]` (a slice header per sequence
plus 4 bytes per code point). Every compiled Offscript program embeds the
engine, so these tables dominate its fixed size. This script replaces them with
byte strings decoded on first use by `crate::packed` (see OFFSCRIPT.md in the
https://github.com/jeromegn/regress fork):

- ranges: LEB128 of the gap from the previous range's end, then of the length;
- sequences: front coding against the previous sequence (shared prefix
  length, suffix length, then each suffix code point as a zigzag delta from
  the previous sequence's code point at that position, or from zero).

Run it on a freshly generated unicodetables.rs; it refuses already-packed input.
"""
import re
import sys
from pathlib import Path

if len(sys.argv) != 2:
    sys.exit('usage: pack-regress-tables.py PATH/TO/regress/src/unicodetables.rs')
path = Path(sys.argv[1])
source = path.read_text()
if 'PackedIntervals' in source:
    sys.exit(f'{path} is already packed')


def leb(value, out):
    assert value >= 0
    while True:
        byte = value & 0x7F
        value >>= 7
        if value:
            out.append(byte | 0x80)
        else:
            out.append(byte)
            return


def zigzag(value):
    return value * 2 if value >= 0 else -value * 2 - 1


def literal(data):
    return 'b"' + ''.join(f'\\x{byte:02x}' for byte in data) + '"'


interval_table = re.compile(
    r'^const ([A-Z0-9_]+): \[Interval; (\d+)\] = \[\n(.*?)^\];\n', re.M | re.S)
interval = re.compile(r'Interval::new\((\d+), (\d+)\)')
names = []


def pack_intervals(match):
    name, count, body = match.group(1), int(match.group(2)), match.group(3)
    ranges = [(int(a), int(b)) for a, b in interval.findall(body)]
    assert len(ranges) == count, name
    out = bytearray()
    previous = 0
    for first, last in ranges:
        assert first >= previous and last >= first, name
        leb(first - previous, out)
        leb(last - first, out)
        previous = last
    names.append(name)
    return f'static {name}: PackedIntervals = PackedIntervals::new({literal(out)}, {count});\n'


source = interval_table.sub(pack_intervals, source)

sequence_table = re.compile(
    r'^static ([A-Z0-9_]+): &\[&\[u32\]; (\d+)\] = &\[\n(.*?)^\];\n', re.M | re.S)
sequence = re.compile(r'&\[([0-9,\s]+)\]')
sequence_names = []


def pack_sequences(match):
    name, count, body = match.group(1), int(match.group(2)), match.group(3)
    sequences = [[int(x) for x in s.split(',') if x.strip()] for s in sequence.findall(body)]
    assert len(sequences) == count, name
    out = bytearray()
    previous = []
    for current in sequences:
        shared = 0
        while shared < min(len(current), len(previous)) and current[shared] == previous[shared]:
            shared += 1
        leb(shared, out)
        leb(len(current) - shared, out)
        for index in range(shared, len(current)):
            base = previous[index] if index < len(previous) else 0
            leb(zigzag(current[index] - base), out)
        previous = current
    sequence_names.append(name)
    return f'static {name}: PackedSequences = PackedSequences::new({literal(out)}, {count});\n'


sequences_by_name = {}


def collect_sequences(match):
    name, body = match.group(1), match.group(3)
    sequences_by_name[name] = [tuple(int(x) for x in s.split(',') if x.strip())
                               for s in sequence.findall(body)]
    return match.group(0)


sequence_table.sub(collect_sequences, source)
# RGI_Emoji is the union of the other emoji sequence properties; decode it
# from them instead of storing every sequence twice.
UNION = 'RGI_EMOJI'
union_parts = [name for name in sequences_by_name if name != UNION]
if UNION in sequences_by_name:
    combined = sorted(sequence for name in union_parts for sequence in sequences_by_name[name])
    assert combined == sorted(sequences_by_name[UNION]), 'RGI_Emoji is not the union of its parts'


def pack_union_or_sequences(match):
    name, count = match.group(1), int(match.group(2))
    if name != UNION:
        return pack_sequences(match)
    sequence_names.append(name)
    parts = ', '.join(f'&{part}' for part in union_parts)
    return f'static {name}: PackedSequences = PackedSequences::union(&[{parts}], {count});\n'


source = sequence_table.sub(pack_union_or_sequences, source)

for name in names:
    source, replaced = re.subn(rf'&{name}\b', f'{name}.get()', source)
    assert replaced, name
for name in sequence_names:
    source, replaced = re.subn(rf'\b{name}\.as_slice\(\)', f'{name}.get()', source)
    assert replaced, name
# Tables of one or two ranges, written on one line, stay unpacked.
assert not re.search(r'\[Interval; \d+\] = \[\n', source)
source = source.replace(
    'use crate::codepointset::Interval;\n',
    'use crate::codepointset::Interval;\nuse crate::packed::{PackedIntervals, PackedSequences};\n', 1)
path.write_text(source)
print(f'packed {len(names)} range tables and {len(sequence_names)} sequence tables', file=sys.stderr)
