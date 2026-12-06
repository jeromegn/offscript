# JSON.stringify arraylike lengths

When an array or replacer array is a Proxy, its `length` get may return an
arbitrary value. `JSON.stringify` now performs LengthOfArrayLike once before
iterating: it converts the length to a number, handles abrupt completion,
clamps it, and truncates fractional values. Ordinary array lengths retain a
primitive uint32 fast path without allocating conversion data.

The focused shared-builtin suite passed 7/7. The new regression covers value
and replacer arrays, single getter and coercion counts, fractional lengths,
BigInt and Symbol rejection, infinity, NaN, and abrupt completion identity.
Four pinned Proxy and abrupt-completion Test262 files passed in both modes on
both the baseline and candidate (8/8 each). The fixed core and Annex B sample
remained 462/559 passes with zero status changes. This stratified sample is a
regression check, not an estimate of overall ECMAScript conformance.

A Offscript-only execution probe measured ordinary dense-array stringification
from separately compiled Wasm, excluding compilation. After two warmups and
three alternating measured pairs, matching output hashes and checksums were
observed. Median guest times were 7,320 to 7,472 ms for the small-array
workload and 6,780 to 6,917 ms for the large-array workload, about 2% slower
in each case. The three samples provide an indication, not a precise estimate.
The generated Wasm grew by 2,418 bytes in each workload (about 0.195%).
