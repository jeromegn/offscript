# Number formatting in the runtime

Lane: number-format. Status: implemented, measured against trunk `93595ce`.

## Problem

Trunk formatted numbers through three host imports: `ferroscript:http`
`format_decimal` for `Number::toString` of values that are not safe integers
(the shortest round-trip digits; JSON.stringify used it too), `ferroscript:js`
`format` for `toFixed`, `toPrecision` and `toExponential` (four modes, behind a
JavaScript wrapper), and the unused `ferroscript:http` `parse_decimal`. Every
non-integer `String(x)` crossed into the host with an allocate/free pair around
it, and Bowser's vendored host implements only two of `format`'s four modes, so
`toExponential` was wrong there. Separately, radix `toString` of a non-integer
cost about 1.5 M instructions (an exact interval algorithm over 64-limb arrays),
which `Math.random().toString(36)`, a common way to make ids on pages, pays.

## What the runtime does now

All of it is in `vendor/jawsm/src/wasm.rs`; no import remains.

- **Shortest digits** (`fs_ryu_shortest`): Ryu (Ulf Adams, PLDI 2018), the
  `d2d` routine: the shortest decimal in the rounding interval, the closest of
  those to the value, ties to the even digit. That is ECMA-262 6.1.6.1.20
  Number::toString's choice of k and s. The 128-bit products of Ryu's tables
  are computed from 32-bit halves in i64 locals (every partial product is
  below 2^64 and its bit pattern exact; every intermediate of `d2d` stays below
  2^62, so signed i64 division is enough). The tables are 824 bytes
  (`vendor/jawsm/src/ryu_table.bin`): as in Ryu's small-table variant, every
  26th entry of 5^i (125 bits, truncated) and of the inverse table, 5^0..5^25,
  and a two-bit correction per index; `scripts/generate_ryu_table.py`
  computes the full tables exactly, rebuilds each entry the way the runtime
  does and fails unless all 668 match. `writeF64AsAscii` (the radix-10 path of
  `NumberToString`, JSON.stringify's number writer) formats them with the
  exponent thresholds of Number::toString; safe integers keep a direct i64
  path.
- **toFixed, toPrecision, toExponential** (`fs_number_format`, and the native
  `Number_toFixed`, `Number_toPrecision`, `Number_toExponential` builtins that
  replace the JavaScript wrappers of `src/javascript.js`): the exact value
  m * 2^b times a power of ten, rounded half away from zero (ECMA-262
  21.1.3.3: "if there are two such n, pick the larger n"). It is one 128-bit
  product shifted with rounding when m * 5^k (k <= 27) fits, an i64 quotient
  when dividing by 5^k * 2^t fits, and otherwise BigInt (`fs_bigint_*`,
  `BigIntToString`). toPrecision and toExponential start from QuickJS's
  exponent estimate E = 1 + floor((e - 1) * log10 2), after which the rounded
  significand has P or P + 1 digits, so at most one correction.
  `toExponential()` without an argument uses the shortest digits. The
  builtins keep the specified order: [[NumberData]] of the receiver, then
  ToIntegerOrInfinity of the argument (user code), then finiteness, then the
  RangeError for the range.
- **Radix toString** keeps its algorithm (below) and gains a fast path: the
  same interval digit generation with r, s and the margins in two 56-bit limbs
  instead of 64-limb arrays, for binary exponents -104..50 (any
  `Math.random()` value, and magnitudes up to about 2^103), where every value
  stays below 2^112. Its output is identical to the array version's
  (211,693 conversions compared, below).

## Choices against QuickJS-NG

QuickJS-NG (Bellard's `dtoa.c`, which Bowser's page engine also uses) finds the
shortest output by trying P = 17, 16, ... digits of the *nearest* P-digit
rounding and stopping at the first that does not round-trip. That differs from
the specification's "k as small as possible" at the boundaries of binades,
where a P-digit number inside the rounding interval exists but the nearest
P-digit rounding is outside it. In 120,314 corpus values, 6 differ: QuickJS-NG
prints `5.9604644775390625e-8` for 2^-24, where the 16-digit
`5.960464477539063e-8` round-trips. This branch follows the specification,
which is what the host formatter did, bit for bit.

For radix toString, which the specification leaves implementation-defined
("a generalization of" Number::toString), the same difference appears and the
runtime keeps its existing shortest-interval digits: over 88,593 conversions
in radixes 2-36 other than 10, both outputs always round-trip (checked
exactly with rationals), they are identical in 88,575, and in all 18 others
the runtime's is shorter by a digit, never longer. `(0.5).toString(3)` is one
of them (`0.1111111111111111111111111111111112`, 34 fraction digits;
QuickJS-NG prints 35). Matching QuickJS-NG would mean printing digits the value
does not need.

`toExponential()` without an argument: the specification lets the last digit
vary ("the least significant digit of n is not necessarily uniquely
determined"). The former host (Rust's `{:e}`) rounded ties of the 17th digit
up; the runtime prints the digits `String(x)` prints (ties to even), as
QuickJS-NG does: `(1280974377320.28125).toExponential()` is
`1.2809743773202812e+12` (10 of 120,314 corpus values changed).

## Correctness

- An exact reference in Python (rationals: round half up for toFixed,
  toPrecision and toExponential(d); the shortest repr for String and
  toExponential()) over 999,746 values on the final build (ten seeds of
  generated doubles: random bit patterns, decimals of 1-18 digits, normal and
  subnormal extremes, multiples of powers of two) with random digit counts
  0-100: no mismatch in any of the five results. One seed of 100,000 on
  QuickJS-NG also matches (its boundary cases are rarer than this generator
  produces).
- Against trunk's host output on a 120,314-value corpus: `String`, `toFixed`,
  `toPrecision` and `toExponential(d)` identical; `toExponential()` differs
  only in the 10 ties above; radix identical.
- The Python model of the runtime's Ryu with the compact tables matched
  Python's shortest repr on 604,060 values, including every power of two and
  three times every power of two.
- Test262 (shipping configuration): built-ins/Number, built-ins/JSON,
  language/literals/numeric, built-ins/parseFloat and
  built-ins/Object/getOwnPropertyNames, 1,511 of 1,511; built-ins/Number
  unoptimized 680 of 680; intl402 and built-ins Number toLocaleString 8 of 8;
  the stratified sample 559 of 559; no status changed.
- `tests/js/number-format.js` covers boundary values, ties, the toFixed /
  toPrecision / toExponential edge cases, step order and errors, descriptors,
  and radix strings; its values agree with QuickJS-NG except the two
  boundary cases above.

## Measurements

Instructions per conversion (`perf stat -e instructions:u`, 20 x 10,000
conversions minus none, minus the same loop without a conversion; mixed
values: two-decimal prices, [0, 1), values near 1e-9 and up to 2.6e13), CPU 30:

| Operation | Trunk | This branch | QuickJS-NG |
| --- | ---: | ---: | ---: |
| `'' + x` | 3,138 | 2,860 | 3,053 |
| `x.toFixed(2)` | 12,956 | 3,127 | 1,097 |
| `x.toPrecision(6)` | 14,088 | 3,163 | 1,364 |
| `x.toExponential(3)` | 14,833 | 3,088 | 1,351 |
| `x.toString(36)` | 1,525,768 | 9,727 | 3,210 |
| a number in `JSON.stringify` | 2,531 | 2,297 | 3,613 |

A conversion now costs mostly what surrounds it: the call, the result's two
allocations and, for `'' + x`, ToString's dispatch. In a profile of `'' + x`
Ryu itself (`fs_ryu_shortest` and its table) is 14% of the instructions.

Size: a minimal program (`print(1)`) is 905,503 bytes against 901,821
(+3,682, +0.41%); the separately compiled runtime 1,415,793 against 1,411,291
(+4,502, +0.32%), its native code 11,559,400 against 11,522,288 (+0.32%). A
whole module imports 33 functions instead of 36, the runtime 46 instead of
49 (`docs/host-contract.md`).

## Remaining costs

- `toFixed` and friends still cost about three times QuickJS-NG's: the
  builtin call, ToIntegerOrInfinity's boxed Number, the formatted bytes copied
  into a new string. Writing the digits straight into the string's array
  would remove one copy.
- The BigInt path (toFixed/toPrecision/toExponential beyond 128-bit products,
  and radix toString outside binary exponents -104..50) allocates per limb
  operation; it is exact but slow (tens of thousands of instructions).
- Radix toString for values that do take the fast path is still three times
  QuickJS-NG's (repeated subtraction per digit).
