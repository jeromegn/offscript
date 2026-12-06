# Proxy-valued descriptors and legacy accessor lookup

Property-descriptor conversion now performs observable Proxy `has` operations
for descriptor fields, including when a Proxy occurs in the descriptor's
prototype chain. Field presence and reads follow the existing descriptor
conversion order. Ordinary object descriptors retain compact/property-map
checks without materializing field keys; a Proxy path creates a short-lived
string key for each field check.

`__lookupGetter__` and `__lookupSetter__` now return accessor functions from a
Proxy's own descriptor, rather than treating an existing descriptor as an
undefined-valued shadow. Descriptor fields are read as own fields so polluted
`Object.prototype` properties cannot replace absent internal fields.

Both focused regression suites passed. A matched 19-file pinned Test262 cohort
improved from 32/38 to 34/38 passing variants, with no regressions; both
variants of `defineProperty-proxy.js` became passes. Four failures remain
unchanged. A separate matched probe showed the baseline failing to return Proxy
accessor functions and the candidate returning both functions. The fixed core
and Annex B sample remained 462/559 passes, with no status changes. It is a
stratified regression check, not overall ECMAScript coverage.

A Offscript-only guest-timed probe used precompiled Wasm, two warmups, and three
alternating measured pairs. Ordinary small descriptor definitions had median
17 ms before and 18 ms after; a larger descriptor workload measured 6 ms for
both. Checksums matched. These short timings are close to the clock's resolution
and are weak evidence of cost. Each matching Wasm program grew by 384 bytes.
The Proxy workload was measured only on the candidate because the old descriptor
semantics differ; its trap counts and checksum matched expectations.
