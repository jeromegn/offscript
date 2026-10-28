# Uint8Array.prototype.setFromBase64

The method decodes the standard and URL-safe Base64 alphabets, supports the
three `lastChunkHandling` modes, validates its typed-array receiver and
options, and reports the number of input code units read and bytes written.
Valid decoded chunks are committed before a later syntax error is thrown.

On the pinned full method directory, matched 36-variant reports improved
from 2 passes to 34. The baseline's two passes were TypeError expectations
that happened to pass when the method was absent. All 32 core variants pass;
the remaining two failures depend on the immutable ArrayBuffer proposal,
which Ferro does not implement. Reports:
`/data/ferro-setfrombase64-baseline` and `/data/ferro-setfrombase64-candidate`.
The integrated 559-variant stratified sample improved from 433 to 435 passes,
with the two `setFromBase64/results.js` variants changing to pass and all
other statuses unchanged. This is not an overall conformance rate; the report
is `/data/ferro-base64-integrated-sample-559`.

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
