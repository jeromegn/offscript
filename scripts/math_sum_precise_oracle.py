#!/usr/bin/env python3
"""Build a deterministic Math.sumPrecise JS probe using an integer oracle.

Expected values are rounded directly from the exact sum in units of 2**-1074.
The rounding step is implemented with integer quotient/remainder and ties-to-even;
no JS engine or candidate implementation participates.
"""
from fractions import Fraction
import argparse
import math
import random
import struct
import sys
from pathlib import Path

_parser = argparse.ArgumentParser(description=__doc__)
_parser.add_argument(
    '--output', type=Path, default=Path('target/math_sum_precise_oracle.js'),
    help='write generated JavaScript here (default: target/math_sum_precise_oracle.js)',
)
OUT = _parser.parse_args().output
RNG = random.Random(0x5A17_2026)
UNIT_SCALE = 1 << 1074


def from_bits(bits: int) -> float:
    return struct.unpack('>d', bits.to_bytes(8, 'big'))[0]


def sign_bit(value: float) -> bool:
    return math.copysign(1.0, value) < 0


def exact_units(values: list[float]) -> int:
    total = Fraction(0, 1)
    for value in values:
        if not math.isfinite(value):
            raise ValueError('oracle corpus only accepts finite inputs')
        total += Fraction.from_float(value)
    scaled = total * UNIT_SCALE
    if scaled.denominator != 1:
        raise AssertionError('binary64 sum was not an integer multiple of 2**-1074')
    return scaled.numerator


def rounded_binary64_bits(values: list[float]) -> int:
    # The spec's initial state is minus-zero; it changes on every value except
    # -0, so empty and all-negative-zero inputs return -0.
    remains_minus_zero = all(value == 0.0 and sign_bit(value) for value in values)
    exact = exact_units(values)
    if exact == 0:
        return (1 << 63) if remains_minus_zero else 0

    sign = (1 << 63) if exact < 0 else 0
    magnitude = abs(exact)
    if magnitude < (1 << 52):
        # Every exact sum is a whole number of minimum-subnormal units.
        return sign | magnitude

    bit_length = magnitude.bit_length()
    shift = max(0, bit_length - 53)
    significand, remainder = divmod(magnitude, 1 << shift)
    if shift:
        halfway = 1 << (shift - 1)
        if remainder > halfway or (remainder == halfway and (significand & 1)):
            significand += 1
    if significand == (1 << 53):
        significand >>= 1
        shift += 1

    unbiased_exponent = shift - 1022
    if unbiased_exponent > 1023:
        return sign | (0x7ff << 52)
    if unbiased_exponent < -1022:
        raise AssertionError('unexpected rounded subnormal path')
    exponent_field = unbiased_exponent + 1023
    fraction = significand - (1 << 52)
    return sign | (exponent_field << 52) | fraction


def js_number(value: float) -> str:
    if value == 0.0:
        return '-0' if sign_bit(value) else '0'
    return repr(value)


def js_expected(bits: int) -> str:
    value = from_bits(bits)
    if math.isinf(value):
        return '-Infinity' if value < 0 else 'Infinity'
    if value == 0.0 and sign_bit(value):
        return '-0'
    return repr(value)


def bits_with(exponent_field: int, fraction: int, negative: bool = False) -> float:
    bits = ((1 << 63) if negative else 0) | (exponent_field << 52) | fraction
    return from_bits(bits)


cases: list[list[float]] = [
    [],
    [-0.0],
    [-0.0, -0.0, -0.0],
    [+0.0],
    [-0.0, +0.0],
    [1.0, -1.0],
    [-1.0, 1.0, -0.0],
    [1e100, 1.0, -1e100],
    [1e308, -1e308, 1.0],
    [sys.float_info.max, sys.float_info.max, -sys.float_info.max],
    [sys.float_info.max, 2.0 ** 970],  # overflow midpoint, ties to infinity
    [sys.float_info.max, 2.0 ** 969],  # below overflow midpoint
    [-sys.float_info.max, -(2.0 ** 970)],
    [2.0 ** -1074],
    [2.0 ** -1074, 2.0 ** -1074],
    [2.0 ** -1074, -(2.0 ** -1074)],
    [sys.float_info.min, -(2.0 ** -1022) + 2.0 ** -1074],
    [1.0, 2.0 ** -53],  # exact midpoint: rounds to even 1.0
    [math.nextafter(1.0, math.inf), 2.0 ** -53],  # adjacent midpoint rounds upward
    [1.0, 3.0 * (2.0 ** -53)],
    [-(1.0), -(2.0 ** -53)],
]

# Exercise offset classes 20..23 in the 24-bit limb decomposition with
# fraction bits in the low portion of the mantissa, plus signed cancellation.
for offset in range(20, 24):
    exponent_field = offset + 1
    unbiased = exponent_field - 1023
    value = math.ldexp(1.0 + 2.0 ** -44, unbiased)
    cases.extend([[value], [-value], [value, -value, 2.0 ** -1074]])
    dense_fraction = bits_with(exponent_field, (1 << 52) - 1)
    cases.extend([[dense_fraction], [-dense_fraction], [dense_fraction, -dense_fraction]])

# Transitions around subnormal/normal and ordinary exponent boundaries.
for exponent_field in (1, 2, 20, 21, 22, 23, 24, 1022, 1023, 1024, 2045, 2046):
    for fraction in (0, 1, (1 << 20) + 3, (1 << 52) - 1):
        positive = bits_with(exponent_field, fraction)
        cases.extend([[positive], [positive, -positive], [positive, positive, -positive]])

# Deterministic broad corpus of finite bit patterns, including random signs,
# subnormals, close magnitudes, and cancellation-heavy pairings.
finite_values: list[float] = []
while len(finite_values) < 160:
    bits = RNG.getrandbits(64)
    if ((bits >> 52) & 0x7ff) == 0x7ff:
        continue
    finite_values.append(from_bits(bits))
for index in range(0, len(finite_values), 4):
    group = finite_values[index:index + 4]
    if group:
        cases.append(group)
    if group:
        cases.append(group + [-group[0]])
    if len(group) >= 2:
        cases.append([group[0], group[1], -group[0], -group[1]])

lines = [
    '// Generated by scripts/math_sum_precise_oracle.py; deterministic seed 0x5A172026.',
    'var cases = ['
]
for values in cases:
    value_source = ', '.join(js_number(value) for value in values)
    expected = js_expected(rounded_binary64_bits(values))
    lines.append(f'  {{ values: [{value_source}], expected: {expected} }},')
lines.extend([
    '];',
    'for (var i = 0; i < cases.length; i++) {',
    '  var actual = Math.sumPrecise(cases[i].values);',
    '  if (!Object.is(actual, cases[i].expected)) {',
    "    throw new Error('Math.sumPrecise oracle mismatch case ' + i + ': got ' + actual + ', expected ' + cases[i].expected);",
    '  }',
    '}',
    "print('Math.sumPrecise oracle ok: ' + cases.length + ' cases');",
    ''
])
OUT.parent.mkdir(parents=True, exist_ok=True)
OUT.write_text('\n'.join(lines))
print(f'wrote {OUT} cases={len(cases)} bytes={OUT.stat().st_size}')
