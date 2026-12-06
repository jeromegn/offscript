# Uint8Array Base64 methods

The method decodes the standard and URL-safe Base64 alphabets, supports the
three `lastChunkHandling` modes, validates its typed-array receiver and
options, and reports the number of input code units read and bytes written.
Valid decoded chunks are committed before a later syntax error is thrown.

On the pinned full method directory, matched 36-variant reports improved
from 2 passes to 34. The baseline's two passes were TypeError expectations
that happened to pass when the method was absent. All 32 core variants pass;
the remaining two failures depend on the immutable ArrayBuffer proposal,
which Offscript does not implement. Reports:
`/data/offscript-setfrombase64-baseline` and `/data/offscript-setfrombase64-candidate`.
The integrated 559-variant stratified sample improved from 433 to 435 passes,
with the two `setFromBase64/results.js` variants changing to pass and all
other statuses unchanged. This is not an overall conformance rate; the report
is `/data/offscript-base64-integrated-sample-559`.

The decoder creates a temporary Wasm byte array with capacity bounded by
`min(target length, floor(3 * input UTF-16 length / 4))`, avoiding a
whole-input copy for shorter targets. It commits the decoded prefix with one
bulk copy, including before reporting an error. This preserves the specified
decode-then-commit order; there is no per-byte host crossing. The options
default path does not allocate an empty options object. Scratch is retained
until GC; peak RSS and live/retained memory were not measured separately.

Candidate-only guest-timed probes had medians of 8 ms per 1,000 decodes of
1 KiB input and 39–40 ms per five decodes of 1 MiB input over three runs of
five samples; the clock resolution was 1 ms. This establishes no before/after
performance change. Scratch capacities were 768 and 786,432 bytes,
respectively. The matched `results.js` Test262 Wasm module grew from 1,118,922
to 1,123,547 bytes, including the runtime and test body.

## Static decoding and encoding

`Uint8Array.fromBase64` and `Uint8Array.prototype.toBase64` now support the
standard and URL-safe alphabets, decoding modes and optional output padding.
They validate options in observable order and respect view offsets and backing
buffer changes made by option getters. Decoding performs a validation/count
pass, then writes directly into an exact-sized result buffer without a second
full-size temporary buffer. It creates a small decode result record for each
pass. Encoding allocates one exactly sized UTF-16 backing array; Offscript currently
stores each code unit in four bytes. The existing `setFromBase64` path retains
its bounded scratch buffer and bulk copy.

The new focused test, existing Base64 regression, and hex regression passed.
A matched 41-file core and proposal cohort improved from 38/82 to 80/82
passing variants, with no regressions. The two remaining failures require the
unsupported immutable ArrayBuffer proposal. The fixed core and Annex B sample
remained at 462/559 passes with no status changes; it is a regression check,
not overall ECMAScript coverage.

A Offscript-only guest-timed probe used precompiled Wasm, two warmups and three
alternating measured pairs. For existing `setFromBase64`, 100 calls on 4 KiB
inputs measured 4–5 ms on both versions; 20 calls on 64 KiB inputs measured
12–13 ms before and 13–14 ms after. Checksums and byte checks matched; the
millisecond timer and few samples do not establish a small regression.
Candidate-only `fromBase64` workloads measured 8–9 ms and 27–28 ms,
respectively, and `toBase64` measured 1 ms and 3 ms. The matching Wasm modules
increased by 4,237 bytes. The probe did not separately measure live or
retained memory.
