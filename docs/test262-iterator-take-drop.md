# Lazy iterator take and drop

`Iterator.prototype.take` and `drop` now reuse the existing lazy iterator
helper record and prototype. They cache the source `next` method and retain no
additional per-helper fields. `take` closes the source when its limit is
exhausted; `drop` skips values without reading their `value` properties. Both
release the source and cached method on completion, error, or explicit return.
Map/filter counters now saturate at 2^53, matching Number increment semantics.

The limit validation follows the current ECMAScript draft and the pinned
Test262 tests: finite limits greater than `Number.MAX_SAFE_INTEGER` throw a
RangeError. The published 2025 and 2026 editions do not include this upper
bound. Positive Infinity remains supported.

The two focused take/drop tests and two existing map/filter tests passed. A
matched cohort of 67 pinned Test262 files improved from 8/134 to 134/134
passing variants, with no regressions. The fixed core and Annex B sample
remained at 462/559 passes, with no status changes. This sample is a regression
check, not overall ECMAScript coverage.

A Offscript-only guest-timed probe used precompiled Wasm, two warmups, and three
alternating measured pairs. Median before/after times were 2,577/2,573 ms for
ordinary `for...of`, 3,982/4,098 ms for `every`, 172/172 ms for a small
map/filter pipeline, and 387/386 ms for a larger one. Checksums matched. The
roughly 3% `every` slowdown in this single run set warrants further measurement
if that path becomes performance-sensitive; the sample is too small to assign a
cause. Candidate-only take/drop workloads had medians of 157 ms and 409 ms.
Matching Wasm programs increased by 2,329 bytes. No live-memory measurement was
made in this probe; the existing helper record is reused without new fields.
