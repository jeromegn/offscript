# Synchronous yield delegation

Synchronous `yield*` acquires and caches the delegate's iterator and `next`
method, forwards resume, throw, and return completions with the correct
receiver, and handles iterator closing and abrupt completions. Non-complete
delegate result objects are returned intact, preserving identity and avoiding
an early `value` property read. Completion returns the delegate's final value.
Async generators remain unsupported by the shared promise runtime.

The pinned 41-file `language/expressions/yield/star-*` selection improved from
4/82 to 82/82 passing variants, with identical selection and no status
regressions. Reports: `/data/offscript-yield-star-test262-baseline` and
`/data/offscript-yield-star-test262-candidate-v2`. The focused Rust suite covers
result identity, nested and sequential delegation, forwarding and close/error
precedence. Existing nested generator, return/throw, async/await and iterator
regressions also passed.
The integrated 559-variant stratified sample improved from 435 to 437 passes,
with the two `star-rhs-iter-thrw-violation-no-rtrn.js` variants changing to
pass and every other status unchanged. This is not an overall conformance
rate; the report is `/data/offscript-yield-integrated-sample-559`.

The continuation transformer now visits the first instruction expanded from a
block and removes redundant null results after terminal callback instructions.
Those changes apply to ordinary generator and async transformations as well as
delegation, so their existing regressions were included in validation.

Each delegated suspension retains iterator, cached `next`, step and resume
locals plus a mode; the previous iterator result is cleared after handing it to
the caller. Delegated calls use the existing one-argument call representation.
The existing generator-result record carries a tag for a raw delegated result,
so ordinary generator results do not grow and a delegated result need not be
reboxed. Runtime retained memory and application RSS have not been measured.

A small matched guest-time probe of 150,000 ordinary `next()` calls had
five-sample medians of 79 ms before and 76 ms after. A separate candidate-only
delegated-yield probe had a 101 ms median for 150,000 values. These are
low-resolution, short probes rather than general throughput estimates; the old
delegation implementation is not a valid performance baseline. A separate
combined delegation/explicit-loop probe encountered a generated-local
validation failure; a minimized explicit-loop generator reproduces the same
failure on both the baseline and candidate, so it predates this change.
