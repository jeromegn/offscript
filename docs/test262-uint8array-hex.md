# Uint8Array hexadecimal methods

`Uint8Array.fromHex`, `Uint8Array.prototype.setFromHex`, and `toHex` now use
native Wasm loops over the existing byte and string representations. Decoding
validates the complete source before allocating for `fromHex`; `setFromHex`
writes the valid prefix directly and respects view offsets and capacity.
`toHex` allocates one exactly sized output array. Unlike the evaluated guest-JS
implementation, the native paths avoid per-byte JS operations, temporary
string chunks, and a discarded validation result object. Offscript's string layout
currently uses four bytes per UTF-16 code unit, so the `toHex` output array
uses eight bytes per input byte, plus its wrapper.

The focused hex regression test passed. A matched cohort of 29 pinned Test262
files (core and proposal scopes) improved from 10/58 to 56/58 passing variants,
with no regressions. The two remaining failures exercise immutable ArrayBuffers,
which Offscript does not support. SharedArrayBuffer-backed views are also not yet
supported. The fixed core and Annex B sample remained at 462/559 passes, with
no status changes. It is a regression sample, not overall ECMAScript coverage.

A Offscript-only guest-timed comparison used precompiled Wasm, two warmups, and
three alternating measured pairs. Each small workload converted 4 KiB 100 times;
each large workload converted 64 KiB eight times. All outputs and checksums
matched. Median JS/native times in milliseconds were:

| Method | Small | Large |
| --- | ---: | ---: |
| `fromHex` | 387 / 6 | 430 / 7 |
| `setFromHex` | 238 / 3 | 260 / 4 |
| `toHex` | 839 / 2 | 497 / 2 |

The guest timer has millisecond resolution, so the shortest timings and their
ratios are imprecise. An existing typed-array search control measured 16 ms in
both versions. The tested native Wasm programs were 12,190 bytes smaller than
the equivalent guest-JS implementation; the native search control was 3,914
bytes larger than the pre-feature baseline. The probe did not measure live
memory or peak allocation traffic.
