# Borrowed native lazy records

Native lazy hits previously decoded each `.link` file into a separate data
buffer, one owned UTF-16 buffer per new name and positive dependency, and an
owned value-offset list. Those buffers were used only to validate the current
store and link its batch. On the measured base workload's twelve learned
batches this meant 13,708 individual text buffers and 1,431,034 copied payload
bytes (1,024,096 data, 250,056 new-name and 156,882 dependency bytes), in addition
to the 1,300,334 bytes already read from disk.

The decoder now transfers the file buffer into a private `Record` with validated
ranges. Name and dependency iterators borrow its bytes; linking writes data
straight from the original buffer into guest memory. Sorted value offsets are
searched in the original bytes only if the runtime's map-local-name filter
needs them. The record remains owned by the cache-hit scope until linking
finishes, then drops. It is never retained in a store, module or global cache.
The file read and decoder remain bounded at 64 MiB. There is no self-reference,
unsafe access, or per-name/per-dependency allocation in this representation.

Checksum, magic, expected data address, complete stream consumption, UTF-16
length, strict dependency/value ordering, name segment non-overlap, and value
membership checks all precede returning a view. Arena capacity and actual
positive/negative canonical-name validation still precede native deserialization
and store mutation. The native format and key are unchanged. A damaged record
still misses and follows the existing compilation path.

The linking helpers accept borrowed name iterators for either ordinary owned
units or cached records. A filtered result borrows the surviving strings and
preserves order; it allocates only its compact list of views when needed. An
existing compiler name snapshot still receives independently owned copies,
because that snapshot can outlive the record. The normal native-only path does
not create a compiler snapshot. No healed JavaScript call path changes.

Canonical dependency validation also computes each probe's FNV hash once and
reuses it across the static and linked indexes. Unindexed configurations retain
the ordered-table fallback and skip hashing entirely when neither index is
used. This adds no persistent hash storage.

The preceding frozen shared-trampoline release was profiled on the exact base
input with cloned learned caches: twelve alternating eager/lazy process pairs,
varied prime instruction periods near 3.5–4.5 million, no lost/throttled samples,
and below 1% unknown attribution. Host work accounted for most of the remaining
lazy/eager difference. Name validation, record decode and allocator work were
visible costs; per-module Wasmtime type/registration work was also significant.
The sample is useful for ranking costs, not precise percentage claims. Diagnostic
timings are excluded from performance comparisons.

Expected effect: remove the text/data allocation and copy traffic above and
avoid duplicate validation hashing, at fixed per-record metadata cost. The file
buffer now lives through linking instead of being replaced by larger decoded
buffers. Total RSS and startup improvements require the next immutable release
measurement; allocation savings alone do not prove a resident-memory win or
close the remaining lazy/eager gap.

Validation: 20 lazy library tests passed, including existing cross-store/native
hit and call-order cases, canonical collisions and stale-index fallback in
optimized/unoptimized configurations. New tests prove the input buffer is
transferred without replacement, all name/dependency text aliases that buffer,
cloned iterators preserve remaining lengths, and malformed counts/value ranges
with valid checksums reject. The borrowed map-local-name test verifies value
exclusion, key refusal, order and text identity. The owned eval declaration
regression passed; all 18 lazy/map-set JavaScript variants passed in default and
unoptimized modes; all 22 optimized Map.get Test262 variants passed. Protected
file and whitespace checks passed. No release performance result for this
change is claimed here.
