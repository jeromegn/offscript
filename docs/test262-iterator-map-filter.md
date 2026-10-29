# Lazy iterator map and filter

`Iterator.prototype.map` and `filter` now create lazy helpers that share an
iterator-helper prototype and cache the underlying iterator's `next` method.
Callbacks receive the value and index, and abrupt callback completion closes
the underlying iterator. Helper state guards reentrant execution and releases
references to the iterator, cached method, and callback on completion, error,
or return. The callback index uses an i64 counter, which has a theoretical
representational limit after approximately 9.22e18 calls.

Two focused regression tests passed. A matched cohort of 73 pinned Test262
files improved from 16/146 to 146/146 passing variants, with no regressions.
The fixed core and Annex B sample remained at 462/559 passes with no status
changes. This sample is a regression check, not overall ECMAScript coverage.

A Ferro-only guest-timed probe ran precompiled Wasm with two warmups and three
alternating measured pairs. Ordinary `for...of` medians were 2,582 ms before
and 2,547 ms after; `Iterator.prototype.every` medians were 4,145 ms and
3,988 ms. Checksums matched. These few measurements can vary with system load
and do not establish a speedup. Candidate-only map/filter workloads measured
172 ms (small) and 386 ms (large), with stable checksums. Matching Wasm programs
increased by 4,519 bytes. The added helper record and retained references last
until completion or return; this probe did not measure live memory.
