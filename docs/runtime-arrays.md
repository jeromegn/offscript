# Runtime arrays lane

Ownership-cache batch: **213.904391 → 207.954000G process instructions (-2.782%)**, isolated after the requested trunk merge. Baseline: three counts; candidate: one count. Ready runtimes and warm units; fixed drivers, CPUs 20–29, shared host. Release/main validation follows.

Commits: `3dd38d67` resolves the requested merge and preserves both cache revisions; `54ad9ade` adds integer-view regression coverage. Ownership cache: `f9f6e4e2`; measurement report: `013daca7`.

The immutable `owner` field caches an ordinary ArrayBuffer record, null for shared buffers. Buffer identity does not change after construction; resizing and transfer mutate the same record. Reads still fetch live storage, flags and lengths. Shared, tracking, detached and alternate-storage fallbacks remain. Lazy cache identity is bumped for the added field.

Both DataView and typed-array records retain their shared structural Wasm type and bit-3 brand discriminator. Existing layout probe: 1,000 records allocate 32,000 B for each kind, before and after. The new reference consumes existing padding. One additional GC edge/store per view; no new allocation, backing copy, host crossing, queue or global cache. Retention is unchanged because each view already retains its buffer and record.

Use the cached owner in boxed numeric reads, Number stores, integer reads, and typed-array shared fast helpers. Keep the original lookup in non-integer split reads: the first trial added one saved register and raised Navier-Stokes 1.002%; guarding it restores the native helper to 1,848 B and one saved register. Final Navier count is within 0.006% of baseline.

| Workload | Baseline G | Cache G | Delta |
| --- | ---: | ---: | ---: |
| box2d | 1.754668 | 1.754909 | +0.014% |
| code-load | 5.796775 | 5.812799 | +0.276% |
| crypto | 0.906587 | 0.906467 | -0.013% |
| deltablue | 1.307084 | 1.307084 | +0.000% |
| earley-boyer | 1.060748 | 1.060856 | +0.010% |
| gbemu | 7.546845 | 7.415297 | -1.743% |
| mandreel | 39.736929 | 38.044594 | -4.259% |
| navier-stokes | 1.944301 | 1.944413 | +0.006% |
| pdfjs | 3.467408 | 3.447393 | -0.577% |
| raytrace | 1.461329 | 1.461377 | +0.003% |
| regexp | 4.364867 | 4.365520 | +0.015% |
| richards | 0.986474 | 0.986479 | +0.001% |
| splay | 4.986045 | 4.984866 | -0.024% |
| typescript | 17.209544 | 17.210008 | +0.003% |
| zlib | 119.993303 | 115.868417 | -3.438% |
| plb-binarytrees | 0.140939 | 0.140956 | +0.012% |
| plb-nbody | 0.397956 | 0.398107 | +0.038% |
| plb-spectral-norm | 0.366078 | 0.362022 | -1.108% |
| page | 0.449633 | 0.455557 | +1.317% |
| startup | 0.026879 | 0.026880 | +0.005% |

474 library tests pass, 22 ignored. Four focused default/unoptimized module variants pass. Encode-checked threshold-2 corpus: four variants, 60 interpreter entries, 38 compilations, zero failures. Source hashes and output match for all 20 matrix workloads. No Test262 archive or campaign was run.

An initial lib filter was passed before the wrapper separator; that started unrelated ignored diagnostics (including a synthetic batch-conformance probe) and was stopped. Discarded that run; the corrected filtered corpus passes. An initial JS filter matched zero cases; corrected module runs pass.

First cache trial, 200k reads: small Int32 -6.007M instructions, large Int32 -2.801M; small Uint8 -6.010M, large Uint8 -2.809M; small Float64 -3.217M, large Float64 -3.208M. Ordinary integer Array controls are flat. These isolate the cache, before the split-reader register guard.

First cache trial cold units/ready engines, three alternating repeats: page 1.272076→1.267015G instructions, 11,525→11,475 faults, least RSS 66.2→68.3 MiB, median private dirty 41.72→42.26 MiB. Startup 0.107396→0.107431G, 3,075→3,006 faults, least RSS 41.7→44.2 MiB. Differences below 3 MiB are host noise; no RSS win established. Final guarded checks remain.

Rejected inline GC integer loads: small Int32 reads -7.5%, but byte/16-bit support added a saved register and +0.25% Zlib; direct missing-element returns still cost +0.13%. Removed all these source changes. Keep cold reference liveness out of the linear path.

Remaining: RSS/fault gap to QuickJS; shared/slow and length helpers still repeat buffer lookups. Native dispatch still materializes type-test booleans and repeats null/i31 guards; a Wasmtime investigation belongs in another lane.

Receipts: `target/runtime-loop-work/arrays-s10-*`, `target/arrays-s10-{micro,isolated-memory,controls}*`; source and native trial backups remain under target only. Warm page counts depend on cache population: the same baseline rose from 449.6 to 455.3M after additional scripts populated its cache. Treat small warm-page changes cautiously; use paired cold-cache checks.

Length follow-up: ordinary and tracking views use the cached owner once; shared views return the same -1 sentinel result after checking their brand, preserving the general fallback for other buffers. No new locals, second length-for body, allocations or metadata.

| 200k length reads | Before M | Final M | Instructions/read saved |
| --- | ---: | ---: | ---: |
| Uint8Array | 294.350 | 285.544 | 44.03 |
| Float64Array | 256.156 | 247.349 | 44.03 |
| Array | 185.936 | 185.932 | 0.02 |
| tracking | 300.597 | 291.784 | 44.06 |
| shared | 354.912 | 332.694 | 111.09 |

The full matrix before the shared shortcut is 207.954000→207.892702G (-0.0295%); Gameboy improves another 0.44%. Final shared shortcut retains the Gameboy result within 0.013%, with 111 fewer instructions/shared length read. New fixed/tracking/resized/detached/growable-shared assertions pass the encode-checked CLI; final module/corpus/library checks are running.
