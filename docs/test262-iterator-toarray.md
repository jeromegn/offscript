# Iterator.prototype.toArray

`Iterator.prototype.toArray` now collects values into a fresh Array. It reads
`next` once, preserves the iterator receiver, checks each result object, and
reads `done` before `value`. Abrupt completions propagate without an extra
iterator close. The result uses the existing geometrically growing Array
backing store rather than retaining a separate list. The current runtime's
signed-i32 Array representation limits this method to fewer elements than
ECMAScript's maximum Array length; the method rejects before that limit would
overflow.

Both focused tests passed. In a matched pinned cohort covering `toArray` and
the `Iterator.from` next-method caching test, passes rose from 8/38 to 38/38;
all 30 changes were runtime failures becoming passes. The fixed core and Annex B
sample remained 462/559 passes, with no status changes. That stratified sample
is a regression check, not overall ECMAScript coverage.

A small Offscript-only probe precompiled the programs and measured guest execution
for three alternating pairs after two warmups. Existing ordinary `for...of`
medians were 2,716 ms before and 2,638 ms after; existing `Iterator.every`
medians were 4,211 and 4,202 ms. Checksums matched, but the small sample does
not support a broad speed claim. These Wasm programs grew by 1,002 bytes each.
The new method had candidate-only medians of 207 ms for the small workload and
807 ms for the large workload; no equivalent baseline method existed.
