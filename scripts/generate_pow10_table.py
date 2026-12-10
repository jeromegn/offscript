#!/usr/bin/env python3
"""Generate crates/wasm-runtime/src/pow10_table.bin for the decimal conversion in
src/ecmascript/numbers.rs (fs_decimal_eisel_lemire).

Entry q (for q in -342..308) is a 128-bit integer T with bit 127 set, such that

    10^q is within one unit of T * 2^E(q) in the direction stated below,

where E(q) = floor(q * log2(10)) - 127 for q >= 0 and E(q) = -128 - floor(-q * log2(10))
for q < 0. For q >= 0, T is 5^q truncated to 128 significant bits (T <= exact); for
q < 0, T is ceil(2^(127 + b) / 5^-q) with b = bit length of 5^-q (T >= exact). The
error is therefore less than one unit of T in one direction, which the runtime's
ambiguity test relies on.

Layout: 651 records of 16 bytes, record index q + 342, each four little-endian
u32 words of T, least significant first. The script checks every entry exactly
(integer arithmetic) and rejects a table that violates the bounds.
"""
import pathlib
import sys
from fractions import Fraction

Q_MIN, Q_MAX = -342, 308
TOP = 1 << 127


def floor_log2_10(k):
    # Exact for 0 <= k <= 4096 (fast_float's shift-based formula).
    return (217706 * k) >> 16


def entry(q):
    if q >= 0:
        f = 5 ** q
        b = f.bit_length()
        t = f << (128 - b) if b <= 128 else f >> (b - 128)
        e = q + b - 128
    else:
        g = 5 ** (-q)
        b = g.bit_length()
        m = 127 + b
        t = -((-(1 << m)) // g)  # ceil(2^m / g)
        e = q - m
        if t == 1 << 128:
            t >>= 1
            e += 1
    assert TOP <= t < (1 << 128), (q, t)
    return t, e


def check(q, t, e):
    exact = Fraction(10) ** q
    approx = Fraction(t) * (Fraction(2) ** e)
    if q >= 0:
        assert approx <= exact, q
    else:
        assert approx >= exact, q
    # Relative error below 2^-126: one unit of T against a 2^127 .. 2^128 significand.
    assert abs(approx - exact) <= exact * Fraction(1, 1 << 126), q
    if q >= 0:
        assert e == floor_log2_10(q) - 127, q
    else:
        assert e == -128 - floor_log2_10(-q), q


def main():
    out = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else
                       pathlib.Path(__file__).resolve().parent.parent / "crates/wasm-runtime/src/pow10_table.bin")
    records = bytearray()
    for q in range(Q_MIN, Q_MAX + 1):
        t, e = entry(q)
        check(q, t, e)
        for word in range(4):
            records += ((t >> (32 * word)) & 0xFFFFFFFF).to_bytes(4, "little")
    assert len(records) == 651 * 16
    out.write_bytes(bytes(records))
    print(f"generate_pow10_table: wrote {out} ({len(records)} bytes, {Q_MAX - Q_MIN + 1} entries)")


if __name__ == "__main__":
    main()
