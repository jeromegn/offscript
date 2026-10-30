#!/usr/bin/env python3
"""Generate vendor/jawsm/src/ryu_table.bin for the shortest round-trip number
formatting in vendor/jawsm/src/wasm.rs (fs_ryu_shortest, docs/number-format.md).

Ryu (Ulf Adams, "Ryu: fast float-to-string conversion", PLDI 2018) multiplies
by two tables of 125-bit values:

    POW5[i]     = 5^i scaled to 125 significant bits, truncated  (0 <= i < 326)
    POW5_INV[q] = floor(2^(bitlength(5^q) - 1 + 125) / 5^q) + 1  (0 <= q < 342)

Like Ryu's small-table variant, the runtime keeps only every 26th entry and
5^0 .. 5^25, and rebuilds the others with one 128 x 64-bit product:

    POW5[i]     = (POW5[26b] * 5^o) >> (pow5bits(i) - pow5bits(26b)) + c       i = 26b + o
    POW5_INV[q] = ((POW5_INV[26b] - 1) * 5^o) >> (pow5bits(26b) - pow5bits(q))
                  + 1 + c                                                      q = 26b - o

with a correction c in 0..3 per index (two bits). This script computes the
full tables exactly, derives the bases and corrections, rebuilds every entry
the way the runtime does and fails unless each one matches.

Layout (little-endian): POW5 bases (13 x 16 bytes, low word first), POW5_INV
bases (15 x 16 bytes), 5^0..5^25 (26 x 8 bytes), POW5 corrections (326 two-bit
fields, 4 per byte, 82 bytes), POW5_INV corrections (342 fields, 86 bytes).
"""
import pathlib
import sys

POW5_BITS = 125
POW5_INV_BITS = 125
POW5_SIZE = 326
POW5_INV_SIZE = 342
STEP = 26
MASK64 = (1 << 64) - 1


def pow5bits(e):
    return ((e * 1217359) >> 19) + 1


def pow5(i):
    value = 5 ** i
    shift = value.bit_length() - POW5_BITS
    return value >> shift if shift >= 0 else value << -shift


def pow5_inv(q):
    value = 5 ** q
    j = value.bit_length() - 1 + POW5_INV_BITS
    return (1 << j) // value + 1


def main():
    out = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else (
        pathlib.Path(__file__).resolve().parent.parent / 'vendor/jawsm/src/ryu_table.bin')
    for i in range(POW5_SIZE):
        assert pow5bits(i) == (5 ** i).bit_length(), i
    pow5_bases = [pow5(STEP * b) for b in range((POW5_SIZE - 1) // STEP + 1)]
    inv_bases = [pow5_inv(STEP * b) for b in range((POW5_INV_SIZE - 1 + STEP - 1) // STEP + 1)]
    small = [5 ** o for o in range(STEP)]
    pow5_fix, inv_fix = [], []
    for i in range(POW5_SIZE):
        b, o = divmod(i, STEP)
        rebuilt = (pow5_bases[b] * small[o]) >> (pow5bits(i) - pow5bits(STEP * b))
        c = pow5(i) - rebuilt
        assert 0 <= c <= 3, (i, c)
        assert (rebuilt + c) == pow5(i) and (rebuilt + c) >> 128 == 0
        pow5_fix.append(c)
    for q in range(POW5_INV_SIZE):
        b = (q + STEP - 1) // STEP
        o = STEP * b - q
        rebuilt = ((inv_bases[b] - 1) * small[o]) >> (pow5bits(STEP * b) - pow5bits(q))
        c = pow5_inv(q) - rebuilt - 1
        assert 0 <= c <= 3, (q, c)
        assert rebuilt + 1 + c == pow5_inv(q) and pow5_inv(q) >> 128 == 0
        inv_fix.append(c)
    # The runtime's 128 x 64-bit products and shifts stay inside 192 bits.
    assert max(small) < 1 << 64 and max(pow5_bases + inv_bases) < 1 << 128
    data = bytearray()
    for value in pow5_bases + inv_bases:
        data += (value & MASK64).to_bytes(8, 'little') + (value >> 64).to_bytes(8, 'little')
    for value in small:
        data += value.to_bytes(8, 'little')
    for fixes in (pow5_fix, inv_fix):
        packed = bytearray((len(fixes) + 3) // 4)
        for index, c in enumerate(fixes):
            packed[index // 4] |= c << (2 * (index % 4))
        data += packed
    out.write_bytes(bytes(data))
    print(f'{out}: {len(data)} bytes ({len(pow5_bases)} + {len(inv_bases)} bases, '
          f'corrections up to {max(pow5_fix)} / {max(inv_fix)})')


if __name__ == '__main__':
    main()
