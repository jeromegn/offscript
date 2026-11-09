# Runtime arrays lane

**Parked at the integrator’s request (07:25).** Indexed access is no longer a top loss; no new items are planned. The final trunk merge is `bcaecdd3`. The only conflict was the lazy cache identity; the trunk frontend revision and an independent view-owner revision are both retained.

Isolated batch: **213.904391 → 207.901356G instructions (-2.806%)**. This is after the initial requested merge, before the final trunk merge. Baseline has three counts; final has one. All 20 fixed-work sources and outputs match. Runtime precompiled and units primed untimed; CPUs 20–29, shared host. Whole-process counts compare the same runtime-loop host profile.

| Commit | Change | Evidence |
| --- | --- | --- |
| `3dd38d67` | Resolve initial trunk merge | Preserve indexed/int32 cache revisions |
| `54ad9ade` | Typed integer read regressions | Small/large and alternate storage, invalid indices, resize/detach, BigInt |
| `f9f6e4e2` | Cache immutable ordinary buffer owners in view padding | Guarded matrix -2.782%; views remain 32 B |
| `4896dae7` | Reuse owners for length, including shared sentinel shortcut | ~44 instructions/ordinary length read and ~111/shared read saved |

Each view keeps an immutable nullable ArrayBufferRecord reference, null for shared buffers. All production constructors initialize it. Buffer identity is stable; resize, reinterpretation and transfer mutate that same record, and reads still fetch live storage/length/detachment. Shared/tracking/detached/alternate-storage fallbacks and the DataView/typed-array structural alias plus bit-3 brand are preserved. The added field has a cache-identity revision.

Use the cached owner in boxed numeric reads, Number stores, integer reads, typed-array fast helpers and length. Non-integer split readers retain their original buffer lookup: the first trial added a saved register and raised Navier-Stokes 1.002%. The guard restores its 1,848 B native helper and original saved-register set; final Navier is flat.

| Workload | Baseline G | Final G | Delta |
| --- | ---: | ---: | ---: |
| box2d | 1.754668 | 1.754932 | +0.015% |
| code-load | 5.796775 | 5.808979 | +0.211% |
| crypto | 0.906587 | 0.906655 | +0.008% |
| deltablue | 1.307084 | 1.307096 | +0.001% |
| earley-boyer | 1.060748 | 1.060835 | +0.008% |
| gbemu | 7.546845 | 7.383736 | -2.161% |
| mandreel | 39.736929 | 38.042833 | -4.263% |
| navier-stokes | 1.944301 | 1.944406 | +0.005% |
| pdfjs | 3.467408 | 3.447376 | -0.578% |
| raytrace | 1.461329 | 1.461374 | +0.003% |
| regexp | 4.364867 | 4.365479 | +0.014% |
| richards | 0.986474 | 0.986474 | +0.000% |
| splay | 4.986045 | 4.984862 | -0.024% |
| typescript | 17.209544 | 17.209918 | +0.002% |
| zlib | 119.993303 | 115.857808 | -3.446% |
| plb-binarytrees | 0.140939 | 0.140960 | +0.015% |
| plb-nbody | 0.397956 | 0.398107 | +0.038% |
| plb-spectral-norm | 0.366078 | 0.362028 | -1.106% |
| page | 0.449633 | 0.450611 | +0.218% |
| startup | 0.026879 | 0.026887 | +0.029% |

All 15 Zoo fixed-work drivers (17 scores), three PLB kernels, page and startup are covered. These are instruction measurements, not timed Zoo scores. The planned release/main and QuickJS score sweeps were not started after the parking note; release CLI, preparation probe and diagnostic counter were built. No new call-count sweep was run. The latest sampled helper profile is `target/runtime-loop-work/arrays-s10-length/report.md` (before the final shared-length shortcut); baseline top 50 is in `arrays-s10-baseline/report.md`.

| 200k length reads | Before M | Final M | Instructions/read saved |
| --- | ---: | ---: | ---: |
| Uint8Array | 294.350 | 285.544 | 44.03 |
| Float64Array | 256.156 | 247.349 | 44.03 |
| Array | 185.936 | 185.932 | 0.02 |
| tracking | 300.597 | 291.784 | 44.06 |
| shared | 354.912 | 332.694 | 111.09 |

Ownership-cache micros (before the split-reader guard), 200k reads: small/large Int32 save 6.007/2.801M instructions; Uint8 6.010/2.809M; Float64 3.217/3.208M. Ordinary integer Array controls are flat.

Existing layout test allocates 1,000 records: both DataView and typed-array records use **32,000 B before and after**. The new reference fills padding. No new objects, backing copies, host crossings, queues or global caches. One additional constructor store/GC edge per view remains; retention is unchanged because the view already retained its buffer and record.

All nine runtime packages: native text **10,944,512 → 10,944,512 B**; serialized cwasm **15,520,896 → 15,520,904 B (+8 B)**. Core runtime Wasm 1,575,482 → 1,575,543 B (+61 B). All nine release/runtime-loop native text sections match byte for byte. This proves runtime code identity, not equality of whole-process host counts.

Earlier ownership-cache trial, before the split guard and length changes: cold units/ready engines, three alternating repeats; private peaks sampled at 2 ms are approximate.

| Workload | Instructions G before→trial | Faults | Least RSS MiB | Private dirty MiB |
| --- | ---: | ---: | ---: | ---: |
| Page | 1.272076→1.267015 | 11,525→11,475 | 66.2→68.3 | 41.72→42.26 |
| Startup | 0.107396→0.107431 | 3,075→3,006 | 41.7→44.2 | 13.98→14.57 |

No RSS win established; deltas below 3 MiB are host noise. Warm page instruction counts depend on cache population: the same baseline rose from 449.6 to 455.3M after extra scripts populated its cache. Nine paired warm controls give 455.250→455.867M (+0.135%) and startup 27.166→27.161M (flat). Treat small warm-page differences cautiously.

Validation completed on `4896dae7` before the final trunk merge: **474 library tests pass, 22 ignored**; four default/unoptimized module variants pass with text/binary encode checking. Threshold-2 corpus: four variants, 60 interpreter entries, 38 compilations, zero failures. Threshold-inf: four variants, 9,056 entries, zero compilations/failures. Fixed/tracking, small/large, byte/wide/reinterpreted, detached, growable-shared, aliasing and buffer identity are covered. `scripts/agents.py check --path .` passes after the merge. No Test262 archive/campaign was run.

An initial lib filter was put before the wrapper separator, starting unrelated ignored diagnostics including a synthetic batch-conformance probe; that run was stopped and discarded. The corrected selections above pass. An initial JS filter selected zero cases; corrected runs pass.

Rejected inline GC integer loads: small Int32 reads -7.5%, but byte/16-bit support added a saved register and +0.25% Zlib; direct missing-element returns still cost +0.13%. All those source changes were removed.

Remaining: RSS/fault gap to QuickJS, extra view GC edge/store, and generic/shared/slow lookups outside the selected fast paths. Native dispatch still materializes type-test booleans and repeats null/i31 guards; investigate Wasmtime only if a future profile warrants it. The lane is parked; broader compiler/loading/memory work belongs elsewhere. Final merged-state gating is the integrator’s responsibility.

Binary SHAs (pre-final-merge): baseline loop `e522f660cd756563`, final loop `31a8e6c8c9e45f4b`, release `5462137df2f82c83`. Receipts: `target/runtime-loop-work/arrays-s10-*`, `target/arrays-s10-{micro,length-micro,isolated-memory,controls,native-proof}*`.
