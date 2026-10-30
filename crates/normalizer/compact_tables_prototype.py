#!/usr/bin/env python3
"""Prototype encoder and round-trip check for compact normalization tables.

usage: compact.py UCD_DIR   (UnicodeData.txt and CompositionExclusions.txt of Unicode 17.0.0)
"""
import struct, sys

ucd = sys.argv[1]
ccc, canon, compat = {}, {}, {}
for line in open(ucd + '/UnicodeData.txt', encoding='utf-8'):
    f = line.rstrip('\n').split(';')
    c = int(f[0], 16)
    if f[1].endswith(', First>') or f[1].endswith(', Last>'):
        continue  # Hangul syllables and CJK ranges: algorithmic or unmapped
    if int(f[3]):
        ccc[c] = int(f[3])
    d = f[5]
    if d.startswith('<'):
        compat[c] = [int(x, 16) for x in d.split('>', 1)[1].split()]
    elif d:
        canon[c] = [int(x, 16) for x in d.split()]
excluded = set()
for line in open(ucd + '/CompositionExclusions.txt'):
    line = line.split('#')[0].strip()
    if line:
        excluded.add(int(line, 16))
# Full_Composition_Exclusion: the file, singletons, non-starter decompositions.
for c, d in canon.items():
    if len(d) == 1 or ccc.get(c, 0) or ccc.get(d[0], 0):
        excluded.add(c)

def leb(v):
    out = bytearray()
    while True:
        b, v = v & 0x7f, v >> 7
        out.append(b | (0x80 if v else 0))
        if not v:
            return bytes(out)
def unleb(b, i):
    v = s = 0
    while True:
        x = b[i]; i += 1
        v |= (x & 0x7f) << s; s += 7
        if not x & 0x80:
            return v, i
zz = lambda v: v * 2 if v >= 0 else -v * 2 - 1
unzz = lambda v: v >> 1 if not v & 1 else -((v + 1) >> 1)

seconds = sorted({d[1] for c, d in canon.items() if len(d) == 2 and c not in excluded})
index_of = {b: i for i, b in enumerate(seconds)}

# Entries: (first code point, count, kind, data), sorted by code point.
entries, singles = [], []
for c in sorted(set(canon) | set(compat)):
    if c in canon:
        d = canon[c]
        if len(d) == 2:
            entries.append((c, 1, 1 if c in excluded else 0, d))
        else:
            entries.append((c, 1, 2 if d[0] <= 0xffff else 3, d))
    elif len(compat[c]) == 1:
        singles.append((c, compat[c][0]))
    else:
        entries.append((c, 1, 4, compat[c]))
runs_c = []
for c, x in singles:  # consecutive code points mapping to consecutive targets
    if runs_c and c == runs_c[-1][0] + runs_c[-1][2] and x == runs_c[-1][1] + runs_c[-1][2]:
        runs_c[-1][2] += 1
    else:
        runs_c.append([c, x, 1])
entries += [(c, n, 5, [c, x, n]) for c, x, n in runs_c]
entries.sort(key=lambda e: e[0])

GROUP = 32
stream, index = bytearray(), []
prev_end = last_a = last_x = 0
for i, (c, n, kind, d) in enumerate(entries):
    if i % GROUP == 0:
        index.append((c, len(stream)))
        gap, last_a, last_x = 0, 0, 0
    else:
        gap = c - prev_end
    if kind == 5:
        kind = 5 if n == 1 else 6
    stream.append(kind | min(gap, 31) << 3)
    if gap >= 31:
        stream += leb(gap - 31)
    if kind == 0:
        stream += leb(zz(d[0] - last_a)) + bytes([index_of[d[1]]]); last_a = d[0]
    elif kind == 1:
        stream += leb(d[0]) + leb(d[1])
    elif kind == 2:
        stream += struct.pack('<H', d[0])
    elif kind == 3:
        stream += struct.pack('<I', d[0])[:3]
    elif kind == 4:
        stream += bytes([len(d)]) + leb(zz(d[0] - last_x)) + b''.join(leb(zz(d[j] - d[j - 1])) for j in range(1, len(d)))
        last_x = d[0]
    else:
        if kind == 6:
            stream += leb(n - 2)
        stream += leb(zz(d[1] - last_x)); last_x = d[1]
    prev_end = c + n

# Combining classes: start (18 bits) | length - 1 (6 bits) | class (8 bits).
runs = []
for c in sorted(ccc):
    if runs and c == runs[-1][0] + runs[-1][1] and ccc[c] == runs[-1][2] and runs[-1][1] < 64:
        runs[-1][1] += 1
    else:
        runs.append([c, 1, ccc[c]])
ccc_table = b''.join(struct.pack('<I', c << 14 | (n - 1) << 8 | k) for c, n, k in runs)

# Round trip.
decoded_canon, decoded_compat = {}, {}
for g, (first, offset) in enumerate(index):
    end = index[g + 1][1] if g + 1 < len(index) else len(stream)
    i, prev_end, last_a, last_x, count = offset, 0, 0, 0, 0
    while i < end:
        h = stream[i]; i += 1
        kind, gap = h & 7, h >> 3
        if gap == 31:
            extra, i = unleb(stream, i); gap += extra
        c = first if count == 0 else prev_end + gap
        count += 1
        n = 1
        if kind == 0:
            v, i = unleb(stream, i); a = last_a + unzz(v); last_a = a
            decoded_canon[c] = [a, seconds[stream[i]]]; i += 1
        elif kind == 1:
            a, i = unleb(stream, i); b, i = unleb(stream, i); decoded_canon[c] = [a, b]
        elif kind == 2:
            decoded_canon[c] = [struct.unpack('<H', stream[i:i + 2])[0]]; i += 2
        elif kind == 3:
            decoded_canon[c] = [struct.unpack('<I', stream[i:i + 3] + b'\0')[0]]; i += 3
        elif kind == 4:
            m = stream[i]; i += 1
            v, i = unleb(stream, i); items = [last_x + unzz(v)]; last_x = items[0]
            for _ in range(m - 1):
                v, i = unleb(stream, i); items.append(items[-1] + unzz(v))
            decoded_compat[c] = items
        else:
            if kind == 6:
                v, i = unleb(stream, i); n = v + 2
            v, i = unleb(stream, i); x = last_x + unzz(v); last_x = x
            for j in range(n):
                decoded_compat[c + j] = [x + j]
        prev_end = c + n
assert decoded_canon == canon, 'canonical mappings differ'
assert decoded_compat == compat, 'compatibility mappings differ'
decoded_ccc = {}
for word in struct.unpack('<%dI' % (len(ccc_table) // 4), ccc_table):
    for j in range((word >> 8 & 63) + 1):
        decoded_ccc[(word >> 14) + j] = word & 255
assert decoded_ccc == ccc, 'combining classes differ'

print('entries', len(entries), 'groups', len(index))
print('mapping stream', len(stream), 'group index', 5 * len(index),
      'combining classes', len(ccc_table), 'seconds', 4 * len(seconds))
print('total', len(stream) + 5 * len(index) + len(ccc_table) + 4 * len(seconds))
print('composable pairs', sum(1 for c, d in canon.items() if len(d) == 2 and c not in excluded))
