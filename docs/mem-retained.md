# Retained memory lane

Base `92e2077b`; merged `agent/prep-wall` at `1e00871e` in `e1349886`.
Manifest version 12; combined tiered cache identity `tier0-retained-resources-v69`.
Preparation's parse arenas, semantics, catalogs and emission buffers are unchanged
by this lane; the requested prep-wall merge brings its resource-cleanup work.

## Changes

1. Cached runtime loading retains its manifest/Wasm without generating native
   compiler IR. Hook-free tiered entries restore a small portable exception
   boundary from the manifest; data-only units share canonical names directly.
   Native compilation materializes/checks the full view on demand. Public hooks
   retain the rich view. A cold Runtime is 144 bytes; its 2,968-byte translator
   is boxed on demand. Thread views share portable metadata and canonical names.
2. Function rows and batch membership compact once while uniquely owned, then
   share across realm bindings. Free-name addresses remain separately relocated.
   Descriptor encoding, reflection, namespace binding and mutation semantics are
   unchanged. Shared allocation headers are included in cache accounting.
3. Hosts can explicitly release unused native allocator pages, or opt into
   `run_lazy_program_with_reclaimer` / `Runtime::release_preparation_memory`.
   Cold native views first reuse preparation pages. Existing RunOptions and
   run_lazy_program APIs remain compatible. **The CLI does not enable active-load
   purging:** its final repeated fault result exceeded the 5% gate. Normal
   jemalloc background decay remains in effect; live buffers are never purged.

## Attribution

`examples/tier0_memory.rs` wraps System allocation with requested-live-byte and
allocation counters, plus Linux smaps samples around phases. It matches the
preparation probe's allocator, not the CLI's jemalloc. Diagnostic timings include
sampling overhead and are not speed measurements. `PROBE_RUN=1` includes
execution; `PROBE_REVISITS=3 PROBE_HOLD_STORES=1` keeps four stores alive.

For warmed print, the original manifest ends at 10.4 MB RSS, runtime view at
37.3 MB, and fixed readiness at 63.5 MB. Only 9.61 MB is live requested Rust heap
there; anonymous RSS is 12.2 MB. View generation touches about 22 MB of
file-backed compiler code/data as well as its heap. Deferral reduces fixed live
heap to 6.66 MB and anonymous RSS to 8.8 MB; sampled RSS is 38.1 MB. Largest
mappings: executable 19.0 MiB, anonymous 7.9 MiB, native runtime 6.1 MiB, libc
1.5 MiB, plus the three warmed engine images. Native images were already mapped
from verified files. Virtual stack/GC reservations are not resident memory.

The original unexecuted base unit retains ~24.9 MB requested heap after linking,
~13.7 MB after dropping the prepared unit, with no immediate RSS decrease.
With one reusable page unit and four live stores, sharing/compaction reduces
live requested heap 46.10 to 41.67 MB; after unit drop, 34.88 to 31.71 MB.
Sampled RSS falls 171,420 to 168,924 KiB, less than the requested-heap saving.
Guest mmap-backed heaps and mapped code are excluded from Rust heap counts.
Prepared units share one registered source; callers retaining owned snapshots
can also retain their own input String until those snapshots are consumed.

The page promotes functions, eventually requiring the native view. Its peak
therefore improves much less than the compile-only floor. An earlier purge
before execution cut page RSS to ~127 MiB but raised faults ~8%; global decay-zero
cut RSS to 94,316 KiB but raised faults to 46,629 and cycles ~26%. Both were
rejected. Even the later purge, initially +2.3% faults / +0.9% cycles in five
same-binary trials, reached +5.1% faults in final interleaved parent comparisons.
It remains explicit host policy rather than the default CLI path.

## Measurements

Release, CPU 10, one compiler thread, cached runtime, fresh script preparation;
medians of three processes unless noted. `wait4` RSS/faults use a direct child;
perf is separate so its own footprint does not inflate the tiny-script floor.
The preparation probe warms regex/Intl/Temporal, unlike plain print execution.
QJS source probes compile only. Shared-host wall times are secondary.

Final merged preparation probes, parent / final / QuickJS-NG:

| Script | Peak KiB | Minor faults | Instructions M | Cycles M |
| --- | --- | --- | --- | --- |
| print(0) | 59,516 / 40,000 / 14,596 | 4,458 / 3,291 / 232 | 139.90 / 92.64 / 1.85 | 73.49 / 46.10 / 1.76 |
| dom-shim.js | 60,412 / 40,672 / 14,596 | 4,508 / 3,359 / 268 | 143.55 / 96.25 / 4.40 | 73.15 / 48.69 / 2.44 |
| base.js | 137,384 / 118,516 / 35,916 | 32,333 / 31,195 / 8,603 | 1,155.90 / 1,099.72 / 1,617.60 | 857.89 / 840.05 / 677.16 |

Step receipts: initial cold-view print 60,940 to 39,180 KiB, faults 4,462 to
3,316, instructions 139.9M to 92.9M; base 138,592 to 117,652 KiB. After table
sharing/compaction, source probes were print 40,364 / 3,298 faults / 92.62M
instructions; dom 40,904 / 3,364 / 96.26M; base 118,232 / 31,207 / 1,103.57M.
Code-layout/RSS and host-cycle variation prevent interpreting small deltas as
additional wins. All retain the substantial reduction against the parent.

`prepare-measure.py --events instructions:u,cycles:u,page-faults --phases total
--details none`: pre-merge base preparation window instructions 1.00555G parent
to 1.00332G, cycles 818.7M to 798.3M, faults 27,207 to 27,255; QJS compile-only
1.58788G instructions. Small dom window faults rise 49 to 70 while its whole
process faults fall substantially. No speed claim comes from noisy wall time.

Default CLI after rejecting active purging: e2e peak 170,144 KiB, 1.26088G
instructions, 0.715 s versus parent 169,060 KiB / 1.25634G / 0.263 s from its
earlier run. **The single-page peak is effectively flat, not a claimed win.**
Supplemental final page: 172,044 KiB / 29,980 faults / 1.25917G instructions /
1.60323G cycles / 0.427 s; earlier parent paired medians 167,868 KiB / 29,210
faults / 1.25569G / 1.29957G cycles / 0.373 s. Cycle/wall comparisons changed
with host contention and require the integrator's quiet repetition. Instructions,
faults and peak remain close to parent; transient working memory dominates.
QuickJS-NG classic-script page (`qjs -C`): 35,464 KiB, 8,687 faults, 1.78443G
instructions, 1.09921G cycles, 0.172 s. Autodetection chooses the wrong goal.

## Validation and remaining costs

Full library suite on the merged branch and after the API compatibility change:
352 passed, 19 ignored, no failures. Filtered encode-checked linked and
independent corpora at inf and 2: 12 cases each, zero regressions; independent
inf reports zero native heat/context/body compilations. Cold-view/release and
relocation/sharing/copy-on-write/descriptor-roundtrip unit regressions pass.
Test262 threshold 2: 943/943 with and without optional optimizations, with the
optimized selection rerun after merging prep-wall. Agent worktree check passes.

Integrator Test262 directories: `built-ins/Function/prototype/toString`,
`language/statements/function`, `language/expressions/arrow-function`.

Remaining costs: public runtime Wasm Vec copies (~1.5 MB each), process/config
metadata caches, encoded legacy descriptor materialization on binding, and
preparation/allocator capacity. First native promotion pays view construction
on its compiler worker. Data-only loads avoid it completely. Broader candidates:
persist/map the portable native view rather than touching ~22 MB of compiler
file pages, and introduce shared runtime-Wasm ownership without breaking its API.
The parallel transient-memory lane is needed for larger page-peak reductions.
