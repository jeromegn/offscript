# Iterator.from and iterator wrappers

Offscript now exposes `Iterator.from` on its existing Iterator intrinsic. It returns
existing Iterator instances unchanged and wraps other iterator objects with
cached `next` and lazily retrieved `return` methods. Wrapper methods preserve
the underlying receiver and forward results; invalid wrapper receivers throw a
catchable TypeError. String primitives, Proxy traps, abrupt completion, and
abstract-constructor/new-target behavior follow the corresponding iterator
operations. The existing `Iterator.prototype.every` implementation is retained.
Other iterator helper methods, including `toArray`, are not implemented here.

The focused iterator test passed. In a matched 102-file pinned Test262 cohort,
passes rose from 124/204 to 186/204: 62 variants changed from runtime failure
to pass, with no new failures or crashes. The two remaining runtime failures
also fail on the baseline and call the unimplemented `toArray`. The fixed core
and Annex B sample remained 462/559 passes, with no individual status changes.
That stratified sample is a regression check, not overall ECMAScript coverage.

A small Offscript-only probe measured separately compiled Wasm after two warmups,
using three alternating pairs and matching checksums. Ordinary `for...of`
median guest time was 2,654 ms before and 2,704 ms after (+1.9%); this limited
measurement is not a general performance claim. A build overlapped the later
`Iterator.every` phase, so those timing results are inconclusive. The ordinary
probe's Wasm grew by 6,637 bytes. The new wrapper allocates an object and a
record containing the underlying iterator and cached next method; its methods
still enter the generic callable path. The candidate-only wrapper probe had a
770 ms median, without a comparable baseline.
