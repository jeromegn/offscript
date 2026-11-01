# Warm lazy name linking

The measured large-fixture names ceiling is10.361M instructions across12
requests: canonical guard4.381M, registration5.004M, map-local filter0.976M.
There are11,496 positive dependencies and2,212 new-name checks. This lane keeps
positive text-to-exact-offset validation unchanged; membership by offset alone
has no accepted uniqueness proof.

The first change computes each new name's FNV from the validated record bytes
once and carries it through negative collision probing, the map-local filter and
index insertion. Every canonical match still compares full UTF-16 bytes and
checks the exact offset. Hashes are not serialized or accepted as proof.
Filtered views retain the offset/text/hash association and original order.
An empty map-local filter returns without per-name iteration; a nonempty filter
retains the existing two-bit guard, value-only exclusion and key-name rejection.

Scratch ownership is one optional boxed u32 array in the current link record:
four bytes per new name plus a fixed OnceLock header per record; 8,848 bytes
cumulatively across the measured 12 requests,
with only the active record live. Worst-case scratch is at most32MiB under the64MiB
record cap (name ranges consume eight bytes each). It allocates no name strings and retains no
record beyond its existing link lifetime. The record remains bounded at64MiB;
its name count is independently bounded by the encoded8-byte ranges. Existing
compiler-view ownership and table/index growth are unchanged in this checkpoint.
The shared filter helper materializes only one view vector after an exclusion;
the usual path needs no filtered vector. The empty-filter check scans at most
8KiB per request and may lose for tiny nonempty records; measurement is pending.

Expected benefit is removal of up to two repeated new-name hashes and most
empty-filter per-name checks. The11,496 positive-dependency hashes remain, as
does first-append index rebuilding. This is a bounded partial reduction, not a
claim to remove the whole names ceiling or measured application penalty.
No production default, hash algorithm, index-slot dispersion or runtime-name
reservation quantum is changed.

Focused native library selection passed 8/8, including explicit deferred
execution and zero-translation native replay in both compiler configurations.
The portable JS fixture passed 2/2 with default and unoptimized options. Function
construction is checked in the explicit dynamic/native test because the ordinary
whole-module runner does not support that constructor. The initial fixture
incorrectly expected 32 again after incrementing it to 33; that assertion was
corrected. Failed fixture attempts and the stopped unfiltered library invocation
are retained, and are not counted as passing evidence or engine regressions.

Quiet performance measurements and final optimized Test262 selection are pending.
Evidence is outside the repository at
`/data/ferro-agents/lazy-warm-fix-20261101/names/`.

## Bounded initial lazy index

A separate change gives only optimized lazy top units with at least 256 initial
names room for `min(N, 4096)` additional names. Smaller lazy units, eager units,
runtimes and dynamic units retain their compact emission and resize thresholds.
The same high-product slot mapping and exact lookup checks use the actual slot
count throughout; there is no power-of-two masking or hash algorithm change.

The lazy index is emitted after resolving source descriptors and before property
cells/data-end placement, so capacity cannot push descriptors beyond their
existing 23-bit word envelope. Names/literal offsets remain unchanged. This
mutable index has unique raw data storage, preventing aliasing with an identical
literal or descriptor. The original ordered table retains capacity zero and is
still copied on first append. A stale nonzero index marker forces a rebuild;
only an index matching the complete previous table count may be extended.

Capacity adds exactly `16 * min(N, 4096)` index payload bytes relative to a
standalone compact index, at most 65,536 bytes. Unique placement can also forgo
an unusual identical-data deduplication; overall index storage is bounded by
32 bytes per original name and 16 extra bytes per name up to the 4096-name cap.
Actual serialized Wasm/native artifact changes include metadata and variable
encoding, and need measurement. Full source descriptor fallback is unchanged;
new slot/byte/address arithmetic is checked before placement.

With no intervening runtime names, the previous first append of K names rebuilt
an index occupying `32 * (N + K)` arena bytes while retaining the original
`16 * N` embedded bytes. If K fits the reserved room, the new first append keeps
the index and avoids that arena block; it does not avoid moving the immutable
ordered table. Later geometric growth and arena tails remain. These byte counts
are a retained-capacity model, not measured RSS or a lower-RSS claim.

The original unrestricted headroom experiment lost native reuse in the tiny
placement fixture because runtime-key insertion crossed a new index resize
threshold and moved a lazy data base. Its exact hit assertions are preserved;
the 256-name minimum keeps that small layout unchanged. The larger initial-index
test uses 128 object fields plus 128 declarations: 256 fields would create a
separately deferred literal helper during initialization and invalidate the
test's pre-append condition. Final focused native selection passed 8/8 with
first-append index reuse, immutable original table, stale-marker rebuilding,
runtime growth, exact dependency guards and original placement expectations.
The headroom layout/overflow test passed 1/1 across 0/1/32/128/255/256/4095/4096/
4097 initial names. Small/unused helper output equals the compact index byte for
byte. Shipping JS, focused optimized Test262 and quiet A/B remain pending for
this second checkpoint.

## Qualification and remaining capacity questions

At runtime source 37c40f04, all selected checks completed before the coordinator's
quiet window: native tests 8/8, headroom/overflow 1/1, allocation boundaries 2/2,
and ordinary JS 8/8 (four fixtures in both compiler configurations). Optimized
forced-lazy Test262 passed 194/194 with exact status equality to the frozen
370f1e85 ledger: Function toString/name/length/property-order paths. Seven batch
processes show positive deferred selection and 208 actual cold native misses /
compiler attempts, with no disabled probes, fallback rows or truncated stderr.
The explicit native unit fixture supplies hit/replay proof; the cold Test262
selection does not. Protected-file check against 0e7cc69a passed.

The 256-name minimum is an unmeasured amortization heuristic, not an established
optimal cutoff. At that boundary, spare capacity adds at least 4 KiB while a
first-append rebuild would write at least 8 KiB and hash/probe at least 256 texts.
The first-append reuse assertion is nonvacuous: a real store has at least 256
initial names and retains its original index address after adding another name.
It also proves the original ordered table remains unchanged and stale-marker
repair restores all exact lookups before subsequent runtime growth.

Large inputs can still cross the new index resize threshold. An extra runtime
name at that point allocates a new index, moves later data placement and may
turn a former native hit into a safe miss. The minimum only preserves small
layouts; it does not guarantee placement stability for every large case. An
explicit large near-capacity resize/hit/miss test remains required before this
headroom candidate is accepted. The coordinator is measuring host-hash reuse
without capacity first. No performance or lower-RSS result is claimed here.

Two additional cost caveats remain for A/B: the zero-filter shortcut reads a
fixed 8 KiB, which can cost more than per-name checks for very small requests;
and nonnative hashed iterators compute lazily, so eliminating unused hashes in
cloned offset/length-only passes depends on compiler optimization. Computed-once
hash reuse is guaranteed only for Record-backed native names. Positive dependency
hashing remains unchanged. No new tests or engines run during quiet windows.
