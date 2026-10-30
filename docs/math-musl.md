# Math results match musl libm

Bowser runs QuickJS-NG on wasi-libc. The user's browser therefore computes
`Math` results with musl libm, and a page must see the same bits on Ferroscript
and on Bowser on every platform. This document records the reference and the
provenance of the code that reproduces it.

## Reference

| Item | Value |
| --- | --- |
| Bowser wasi-sdk artifact | wasi-sdk-24, sha256 `35172f7d2799485b15a46b1d87f50a585d915ec662080f005d99153a50888f08` (`vendor/page-quickjs/wasi-libc/NOTICE.md` in bowser) |
| wasi-libc | commit `b9ef79d7dbd47c6c5bafdae760823467c2f60b70` (`libc-top-half/musl/VERSION` = `1.2.3`) |
| musl 1.2.3 tarball | `https://musl.libc.org/releases/musl-1.2.3.tar.gz`, sha256 `7d5b0b6062521e4627e099e4c9dc8248d32a30285e959b7eecaa780cf8cfd4a4` |

The sha256 was computed locally when the tarball was fetched. It was not checked
against an independent published checksum or signature. wasi-libc's `src/math`
tree is musl 1.2.3 except for the eleven files listed below, which is strong
evidence that the tarball is the same source.

wasi-libc's copy of musl differs from upstream in these math files, all for
WebAssembly (no rounding modes, no floating-point status flags):

- `cosh.c`, `sinh.c`, `__expo2.c`, `__rem_pio2.c` (`__expo2(x)` takes no sign
  argument, and the directed-rounding branch of `__rem_pio2` is removed),
  `coshf.c`, `sinhf.c`, `__expo2f.c`, `__rem_pio2f.c`, `__rem_pio2l.c`,
  `fmal.c`, `powl.c`.
- `libm.h` sets `WANT_ROUNDING 0` and `FORCE_EVAL` to a no-op.

The `exp_data.c`, `log_data.c`, `log2_data.c` and `pow_data.c` tables are
byte-identical in musl 1.2.3 and wasi-libc.

## What runs where

`src/musl_math.rs` ports the musl functions Bowser uses, following the wasi-libc
variant: round-to-nearest only, no fused multiply-add (wasm32 has none, and the
reference build compiles with `-ffp-contract=off`):

| Function | Source (musl 1.2.3 `src/math`) |
| --- | --- |
| `exp`, `pow` | `exp.c`, `pow.c` (ARM optimized-routines, MIT), tables from `exp_data.c`, `pow_data.c` |
| `log`, `log2` | `log.c`, `log2.c` (ARM, MIT), tables from `log_data.c`, `log2_data.c` |
| `cosh`, `sinh`, `asinh`, `acosh`, `hypot` | `cosh.c`, `sinh.c`, `asinh.c`, `acosh.c`, `hypot.c`, `__expo2.c` (musl, MIT) |
| `cbrt` | `cbrt.c` (musl, MIT; FreeBSD `s_cbrt.c` by Sun Microsystems and Bruce D. Evans) |

The `libm` crate (pinned to 0.2.16 in `Cargo.toml`) supplies the remaining
functions. On the verification corpus below they match musl bit for bit:
`sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `log10`, `expm1`, `log1p`,
`tanh`, `atanh`. `expm1` and `log1p` are also called from the ported `cosh`,
`sinh`, `asinh` and `acosh`.

`Math.hypot` with several arguments folds pairwise, as QuickJS-NG does
(`r = hypot(r, a)`), and returns `|x|` for a single argument.

`cbrt` is musl's algorithm, which is not correctly rounded for some inputs.
The `libm` crate's `cbrt` is correctly rounded, and against the musl reference it
differed on 164 of the 2000 cbrt samples in the first corpus.

## Verification

Reference: the wasi-libc math sources compiled natively with gcc 15.2
(`-O2 -std=c99 -fno-builtin -ffp-contract=off`), against wasi-libc's own internal
headers. Candidate: `Math[fn]` in Ferroscript, with inputs and outputs as raw
IEEE bits, so no number formatting is involved. NaN results are compared as NaN.

| Corpus | Lines | Result |
| --- | --- | --- |
| Random and mixed inputs, 22 functions (seed 1, 2000 per function) | 44,000 | 0 mismatches vs musl reference, 0 vs QuickJS-NG |
| Boundary inputs (subnormals, overflow and underflow edges, negative bases with integer exponents, `hypot` exponent gaps) | 66,000 | 0 mismatches vs musl reference, 0 vs QuickJS-NG |
| ts-hints `corpus_numeric`, seeds 1 to 3, against the bowser-like QuickJS-NG build | 15,987 output lines | 0 Math mismatches |
| `Math.hypot` arity (0, 1, 2, 3, 4 arguments, NaN and Infinity, subnormals) | 12 cases | identical to QuickJS-NG |

The bowser-like QuickJS-NG build is `target/tools/quickjs-ng-bowser/qjs` (built with
`scripts/build-quickjs-ng.sh --bowser`, against musl 1.2.5 `libc.a`). It agreed with
the musl 1.2.3 reference on every line, so the two musl versions have the same
results for these functions.

The ts-hints differential still reports three `Number.prototype.toString(0.5)`
lines in radix 2 where Ferroscript prints one digit more than QuickJS-NG. That is
number formatting, not Math.

## Regenerating the tables

```sh
python3 scripts/generate_musl_math_tables.py /path/to/musl-1.2.3/src/math src/musl_math_tables.rs
```

The generator writes every constant as its exact IEEE bit pattern, checks the
element counts against the musl headers, and rejects any initialiser expression it
does not understand. `pow_data.c` stores its polynomial pre-scaled by powers of two
(`0x1.555555555556p-2 * -2`), and the generator applies those factors.

## Licenses

musl as a whole is MIT licensed (`COPYRIGHT` in the tarball):

```
Copyright © 2005-2020 Rich Felker, et al.

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
"Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

Each ported file keeps its own notice. `exp.c`, `log.c`, `log2.c`, `pow.c` and the
four data files carry `Copyright (c) 2018, Arm Limited. SPDX-License-Identifier: MIT`.
`cbrt.c` carries the Sun Microsystems notice:

```
Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.
Developed at SunPro, a Sun Microsystems, Inc. business.
Permission to use, copy, modify, and distribute this
software is freely granted, provided that this notice
is preserved.
```

Upstream's `COPYRIGHT` lists the math code as covering Sun Microsystems, David
Schultz, Steven G. Kargl, Bruce D. Evans, Stephen L. Moshier and Arm Limited, all
under permissive terms.
