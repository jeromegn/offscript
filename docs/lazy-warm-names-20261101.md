# Warm lazy name linking

Native lazy links reuse request-local name hashes and avoid the first large
initial-index rebuild when a bounded amount of capacity is available. Exact
canonical membership, ordering, map-local aliasing and fallback checks remain.
No production default, FNV algorithm, slot dispersion or name quantum changes.
Performance acceptance belongs to the coordinator's quiet A/B; this lane reports
correctness and a bounded cost model, not a measured speed or RSS improvement.

## Hash reuse and guards

The measured large-fixture ceiling is 10.361 million instructions across twelve
requests: canonical guards 4.381 M, registration 5.004 M, map-local filter
0.976 M. There are 11,496 positive dependencies and 2,212 new-name checks.
Positive full-text-to-exact-offset validation is unchanged; membership by offset
alone has no accepted uniqueness proof.

Each native record computes new-name FNV values from its validated bytes once,
then reuses them for exact negative-collision probes, the map-local filter and
index insertion. Hashes are not serialized or accepted as membership proof.
Filtered views preserve each offset/text/hash association and original order.
The common path creates no filtered vector; an exclusion creates one borrowed
view vector. A completely empty 8 KiB map-local filter skips per-name checks.
Value-only exclusions and key-name rejection still use the same two filter bits.

Hash scratch is an optional boxed u32 array plus a fixed OnceLock header in the
current record: four bytes per new name, or 8,848 bytes cumulatively for the
measured twelve requests, with only the active record live. The 64 MiB record
cap and eight-byte encoded ranges bound worst-case hash scratch below 32 MiB.
Text stays borrowed; no serialized buffer is retained beyond linking. Existing
compiler views still independently own new text when already materialized.
Hashes are prepared before dependency validation, so a rejected candidate can
still incur this bounded scratch work. Positive dependency hashing remains.

Computed-once reuse is guaranteed only for Record-backed native names. Nonnative
iterators compute lazily; eliminating unused hashes during cloned offset/length
passes depends on compiler optimization. The empty-filter shortcut reads a fixed
8 KiB and can lose for small requests. Both costs need quiet A/B accounting.

## Bounded initial index

Only optimized lazy top units with at least 256 initial names reserve room for
`min(N, 4096)` additional names. Smaller lazy units, eager units, runtimes and
dynamic units retain compact emission and their previous resize thresholds.
All host and Wasm probes use the actual slot count and the same high-product
mapping. Overflow and address bounds are checked before index placement.

This mutable index is placed uniquely after resolving source descriptors and
before property cells/data-end placement. Spare bytes therefore cannot push
source descriptors past their existing 23-bit word envelope. Names/literal
offsets stay unchanged. Raw placement prevents aliasing with identical literal
or descriptor bytes. The original ordered table keeps capacity zero and moves
on first append. An index can be extended only when its nonzero recorded count
matches the entire previous table; empty or stale indexes rebuild conservatively.

Capacity adds exactly `16 * min(N, 4096)` payload bytes versus a standalone
compact index, at most 65,536 bytes. Unique placement can also forgo unusual
identical-data deduplication. Total index storage stays at most 32 bytes per
original name. Actual Wasm/native artifact sizes also include metadata and
variable encoding and require measurement.

Without intervening runtime names, the previous first append of K names
allocated `32 * (N + K)` arena bytes for a new index, retaining the original
`16 * N` embedded bytes. If K fits the room, the new path avoids that arena
block and rehashing the old names. Moving the immutable ordered table, subsequent
geometric growth and unused arena tails remain. These are retained-capacity
counts, not measured RSS. At the 256-name cutoff, at least 4 KiB is reserved to
avoid an initial rebuild of at least 8 KiB plus hashing/probing 256 old texts.
The cutoff is an unmeasured amortization heuristic, not an optimality claim.

An unrestricted small-index experiment lost native hits because it changed a
runtime-name resize threshold and moved later data. The 256-name minimum keeps
those small layouts unchanged, but larger layouts can still cross their new
threshold. A resize can legitimately move data and cause a safe native miss;
this change does not guarantee placement stability across different layouts.

## Validation

Runtime source `ddc618a47c27b819f43a0e4bbbc960b513e210bf` passed:

- Native library selection: 9/9, including both compiler configurations, exact
  positive/negative dependency guards, map-local values, runtime growth,
  unchanged placement expectations and actual native-hit visits.
- Headroom/overflow test: 1/1 at 0/1/32/128/255/256/4095/4096/4097 names, with
  byte-identical compact output for small/unused cases.
- Selected JS: 10/10 from five fixtures in both compiler configurations.
- Optimized forced-lazy Test262: 194/194, all exact statuses matching frozen
  ledger `370f1e85f60cf06d72f8b87d57e3c6fd0a1b8a3c`; seven positive-deferred
  process groups, 208 actual cold batches/misses/compiler attempts, no fallback
  rows, disabled probes or truncated stderr. This cold selection is not a
  native-hit or bootstrap-quick coverage claim.
- Protected-file check against base `0e7cc69a` passed. Allocator boundaries also
  passed 2/2 at the earlier capacity checkpoint; their code is unchanged.

The large-boundary test is nonvacuous: at least 256 actual initial names, an
index filled to its actual half-load threshold, and a runtime-key setter that
asserts the real resize before calling the deferred body. Four fresh stores
show MISS/HIT at data base 590080 and MISS/HIT at resized base 606720, with
identical output, the same program/table, two distinct native keys and zero
compiler attempts on each hit. It proves safe misses and reuse per layout,
not stability across layouts. A separate first-append test proves index reuse,
immutable original table, stale-nonzero-marker repair and later runtime growth.

Historical `37c40f04` is an unaccepted, unsealed checkpoint: correction
`22633869` restores the nonzero ownership guard; `3a83a1e2` adds the large-boundary
fixture. Earlier stopped unfiltered tests, incorrect fixture expectations,
unsupported ordinary-runner Function construction and failed capacity experiments
are retained as attempts, not passing evidence or unexplained engine regressions.
The Function assertion remains in the explicit dynamic/native test.

Evidence and exact commands are in
`/data/ferro-agents/lazy-warm-fix-20261101/names/`, including
`test262-final-manifest.json`, `test262-final-analysis.json`,
`large-boundary-proof.json` and the raw wrapper logs. All engines/builds/tests
exited before handoff. Broad conformance and quiet performance remain the
coordinator's gates; no ledger was adopted and protected runners were untouched.
