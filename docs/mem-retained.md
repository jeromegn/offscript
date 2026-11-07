# Reuse dead arena pages at early packed placement

Branch `agent/mem-retained`, starting from `9366f408` after merging
`test262/trunk`. This session closes a pool bypass introduced by early
placement reservation. **Preparation faults improve; the 15% target and a page
benefit remain unmet.** No allocator tunables are enabled.

## Change and cost model

`WatModule::reserve_packed_placement` previously allocated its contiguous
payload with `Vec::reserve_exact`. That switches off staged packing, so the
finalizer never reached its existing buffer-pool acquisition. A dead arena
chunk stayed cached while placement faulted fresh payload pages.

Acquire through the existing `take_packed` at this earlier reservation point.
Base reserves 4,586,172 bytes, finishes at 4,445,732 bytes, and can consume the
available 8,388,607-byte arena chunk within the existing two-times size rule.
TypeScript finishes at 5,591,928 bytes. The expected benefit is about one
payload's fresh pages per preparation, with one pool lookup per large unit.

No new pool, cache capacity, unsafe code, representation, copy, unit format,
or cache identity is introduced. The byte reserve remains capped at 8 MiB
within the 64 MiB per-thread scratch budget, with two-second idle expiry.
An incompatible reserve is released before ordinary allocation. Existing
zero-filling, name ordering, addresses, and exact-size final shrinking remain.
The existing warm guard disables byte caching after a previous large parse;
this session does not change that guard or claim an across-script byte-pool win.

## Measurements

CPU 15 under `/data/ferro-agents/tools/.measure-cpu-15.lock`, one compiler and
Rayon thread, fixed runtimes warm and script units cold. Builds use only
`agent-cargo.sh`, with release-equivalent overrides of its test262 profile
(including disabling inherited debug/overflow checks), and `test262-cache`.
The embedding probe uses System/glibc; the CLI uses normal jemalloc.
Build work is excluded from measurements. Source, binaries, exact build flags,
JSON samples and commands are in `target/reuse-placement/`.

Eleven interleaved `tools/rss-measure.py` process samples, local baseline versus
candidate; least RSS, median faults:

| Workload | Faults before → after | Peak KiB before → after |
| --- | ---: | ---: |
| print(0) | 2,214 → 2,115 | 32,596 → 35,268 |
| base.js | 17,948 → 16,766 (-6.6%) | 75,216 → 75,236 |
| typescript.js | 25,252 → 23,792 (-5.8%) | 98,236 → 100,492 |

Base RSS is flat. TypeScript's +2.2 MiB is below the observed +2.6 MiB
small-script floor shift and the integrator's approximately 3 MiB noise band.
Neither an RSS win nor a statistically established RSS regression is claimed.

Three interleaved `bench/tier0/prepare-measure.py` Bowser-config total windows:

| Source | Instructions before → after | User faults before → after | Cycles before → after |
| --- | ---: | ---: | ---: |
| base.js | 882,149,177 → 882,085,782 | 14,377 → 13,288 | 621.2M → 614.3M |
| typescript.js | 1,340,761,630 → 1,340,707,974 | 18,720 → 17,352 | 974.3M → 985.0M |

Instructions are effectively unchanged; cycles move about ±1%. The removed
phase faults match approximately one payload's pages. No CPU-time win is claimed.
Generated Wasm stays at 285,282 / 355,899 bytes, with 4,096-byte native entry
text for each. CLI ELF size grows 2,920 bytes; the probe shrinks 24 bytes.
These file sizes are not resident-code measurements.

Seven-run `tools/vs-quickjs.py`, cells are process faults / least peak MiB.
Frozen main resolves to `8d575829`; main-relative differences include other
merged changes and are not attributable solely to this patch.

| Workload | Frozen main | Local before | Candidate | QuickJS-NG (candidate batch) |
| --- | ---: | ---: | ---: | ---: |
| base.js prepare | 18,002 / 72.1 | 17,864 / 75.6 | 16,784 / 74.0 | 8,604 / 35.0 |
| typescript.js prepare | 25,151 / 97.8 | 25,175 / 98.5 | 23,885 / 95.1 | 16,637 / 66.2 |
| page | 16,600 / 63.3 | 16,638 / 66.1 | 16,386 / 65.5 | 8,665 / 35.1 |

Eleven additional alternating-order page pairs establish a flat result:
faults 16,420 → 16,381; peak KiB 67,368 → 67,064; median user+sys
205.3 → 206.1 ms; wall 205.0 → 210.4 ms. Sequential scoreboard timings vary
substantially with host activity and do not establish a speed change.

## Validation and next step

Test262 `language/statements/block`: 40/40 normal and 40/40 optimized passes.
All 16 focused memory tests and the packed-data equivalence test pass.
`tests/js/tier0-direct-lazy-emission.js` passes in both default and unoptimized
variants (2/2). Agent and diff checks pass. An initial unfiltered library run
was stopped; no full checkpoint completed.
The new pointer-reuse regression fills returned pages with nonzero bytes and
checks existing raw/name content, padding, late-writer zero initialization,
duplicate names, and final capacity with ordinary and compact name indexes.

The page still pays allocator-specific shrinking and guest-memory writes;
ordinary preparation tables and the runtime floor remain. Re-profile those
remaining owners using `docs/fault-sites.md` before widening the pool. Existing
warm guards, per-thread limits (not a process-wide bound), and idle release
remain relevant for multi-worker hosts. Integrator checkpoint gates are pending.
