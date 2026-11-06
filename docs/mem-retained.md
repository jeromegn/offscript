# Retained memory lane

Base: `92e2077b` (`agent/prep-wall`). Work stays outside preparation's parse,
semantic, catalog and emission buffers. Measurements below use a cached runtime,
release probes, CPU 10, one compiler thread, median of three fresh processes.
Shared-host wall times vary substantially; instructions are much steadier.

## Win 1: defer the native runtime view

Cached runtime loading now retains its manifest and Wasm without generating
native compiler IR. Hook-free tiered program/page entries use canonical names
and a portable script exception boundary stored in the manifest. Independent
units and expression evaluation also use shared canonical names directly.
Native compilation materializes and checks the complete view on first use;
compiler threads share its portable metadata. Public hook-based compilation
keeps its full view. Manifest version is 12; tiered input identity is v68.
Source ownership, bytecode format, reflection and namespace relocation are
unchanged. The restored exception boundary preserves its catch/rethrow logic,
including the conformance runtime's instrumentation.

Whole-process preparation probe (not just its acknowledged preparation window):

| Script | Peak KiB parent / win 1 / QJS | Minor faults parent / win 1 / QJS | Instructions M parent / win 1 / QJS | Cycles M parent / win 1 / QJS |
| --- | --- | --- | --- | --- |
| print(0) | 60,940 / 39,180 / 14,684 | 4,462 / 3,316 / 232 | 139.9 / 92.9 / 1.85 | 79.6 / 53.9 / 1.89 |
| dom-shim.js | 60,880 / 39,916 / 14,684 | 4,505 / 3,380 / 267 | 143.5 / 96.5 / 4.40 | 76.5 / 53.9 / 2.79 |
| base.js | 138,592 / 117,652 / 35,844 | 32,320 / 31,214 / 8,602 | 1,155.9 / 1,104.5 / 1,617.6 | 941.9 / 868.8 / 680.9 |

RSS/faults use direct child `wait4`; perf is a separate run so its own RSS and
faults do not inflate the tiny-script floor. QJS here is compile-only, including
its fixed process cost; neither probe executes the measured source. The probe
also warms regex/Intl/Temporal, unlike a plain print-only embedding.

`bench/tier0/e2e.py --shared-engines --policies tiered`: parent / win 1 peak
169,060 / 169,944 KiB, instructions 1.25634G / 1.24954G, wall 0.263 / 0.700 s.
Separate page runs counting all requested events: parent / win 1 minor faults
29,210 / 29,418, cycles 0.9998G / 1.0352G. This is not a page-peak win: the page
promotes functions and eventually materializes the native view. Cycle/wall
comparisons need the integrator's quiet repetition. QJS-NG classic-script page
execution: 35,420 KiB, 8,686 faults, 1.7844G instructions, 0.7787G cycles,
0.364 s (force `qjs -C`; autodetection selects the wrong goal for this corpus).

## Attribution

`examples/tier0_memory.rs` wraps System allocation with live-byte/allocation
counters and samples Linux smaps at phase boundaries. It matches the preparation
probe's allocator, not the CLI's jemalloc; use its RSS for attribution, not speed.
The diagnostic logs all phases to stderr, and preserves the preparation JSON on
stdout. Set `PROBE_RUN=1` to include execution and mapping summaries.

For warmed print, the old manifest ends at 10.4 MB RSS, the runtime view at
37.3 MB, and fixed runtime readiness at 63.5 MB. Only 9.61 MB is live requested
Rust heap there; anonymous RSS is 12.2 MB. Runtime view generation touches about
22 MB of file-backed compiler code/data as well as its heap. Deferral reduces
fixed live heap to 6.66 MB and anonymous RSS to 8.8 MB; sampled total RSS is
38.1 MB. Its largest mappings are executable 19.0 MiB, anonymous 7.9 MiB,
runtime native image 6.1 MiB, libc 1.5 MiB, plus three warmed engine images.
Native runtime/engine images already use verified file mappings; they were not
being copied from serialized native files.

The old base probe retains ~24.9 MB requested heap after linking, dropping to
~13.7 MB when its prepared unit is dropped, without an immediate RSS reduction.
The new diagnostic page reaches ~30.8 MB live requested heap after execution
with its reusable prepared unit still held, then ~19.6 MB after dropping it.
It explicitly separates heap bytes from anonymous, mapped and allocator-retained
pages. Live Rust bytes exclude Wasmtime's mmap-backed guest heaps.

A diagnostic jemalloc decay-zero page run reduced RSS to 94,316 KiB, but raised
faults to 46,629 and cycles to 1.309G versus 29,418 / 1.035G with normal decay.
Global eager purging is rejected: it fails both resource gates. A bounded,
phase-specific release of unused compiler pages remains worth investigating.

## Win 2: release unused compiler pages after native-view reuse

The CLI requests a release for uncached lazy sources at least 1 MiB. A cold
native view first reuses preparation's freed pages; the remainder is then
purged from that compiler arena. A warm view releases immediately. Small loads,
cached visits, live buffers and the bounded thread cache stay warm. Hosts opt in
with `RunOptions::release_compiler_memory` or `Runtime::release_preparation_memory`;
`native_allocator::release_unused_memory` provides an immediate release. The
callback keeps allocator selection with the embedding host. The cold Runtime
handle is now 144 bytes; its 2,968-byte native translator is boxed on demand.

Five interleaved same-binary release on/off page runs: RSS 164,528 / 170,108 KiB,
faults 30,178 / 29,491 (+2.3%), cycles 1.1776G / 1.1668G (+0.9%), instructions
1.25588G / 1.25429G (+0.13%). Earlier release points were rejected on faults.

Latest whole-process preparation medians (compare parent/QJS table above):

| Script | Peak KiB | Faults | Instructions M | Cycles M |
| --- | ---: | ---: | ---: | ---: |
| print(0) | 40,600 | 3,305 | 92.54 | 52.28 |
| dom-shim.js | 41,104 | 3,373 | 96.18 | 54.72 |
| base.js | 118,896 | 31,196 | 1,103.98 | 878.19 |
| page, five paired runs | 164,128 | 30,121 | 1,251.70 | 1,487.73 |

The paired page parent was 167,780 KiB / 29,221 faults / 1,256.27M instructions /
1,626.07M cycles. These cycles include substantial host noise; do not attribute
all of that improvement to reclamation. Latest e2e: 160,572 KiB, 1.25234G
instructions, 1.005 s under contention; paired direct page times were 0.788 s
candidate / 0.896 s parent. All page output checks pass.

## Win 3: compact and share retained descriptor tables

Function rows and batch membership compact once while uniquely owned, then
share across realm bindings; free-name relocations remain independent. With one
prepared page unit and four live stores, requested live heap drops 46.10 to
41.67 MB; after dropping the prepared unit, 34.88 to 31.71 MB. Sampled RSS drops
171,420 to 168,924 KiB. Encoded legacy descriptors still materialize on binding.
The relocation/sharing/copy-on-write and descriptor wire roundtrip test passes.

Step-3 whole-process probes (KiB / faults / instructions M / cycles M): print
40,364 / 3,298 / 92.62 / 48.45; dom 40,904 / 3,364 / 96.26 / 53.75; base
118,232 / 31,207 / 1,103.57 / 850.99. Page e2e: 163,728 KiB, 1.26543G,
0.621 s; supplemental page: 30,175 faults, 1.13928G cycles. Total preparation
windows (`prepare-measure.py`, CLI): base instructions 1.00555G parent to
1.00332G, cycles 818.7M to 798.3M, faults 27,207 to 27,255; QJS 1.58788G
compile-only instructions. Small dom window faults rise 49 to 70, while its
whole-process faults fall substantially. No speed claim comes from wall time.

## Validation and handoff

Passed: focused cold-view/release/native/reflection regression in both option
sets; filtered encode-checked linked and independent corpora at inf and 2
(10 cases per variant). Test262: 943/943 selected variants at threshold 2 both
with and without optional optimizations. Final full library tests remain.

Integrator Test262 directories: `built-ins/Function/prototype/toString`,
`language/statements/function`, `language/expressions/arrow-function`.

Remaining costs: runtime Wasm remains a public Vec and is copied into the
process cache and thread views; canonical names, manifests and native metadata
live with their bounded configuration caches. First native promotion now pays
view creation on that compiler worker. Data-only loads avoid it completely.
The page's allocator retention and preparation peak still dominate; do not
infer a page RSS reduction from reduced allocation traffic or fixed heap alone.

Next architectural candidates: persist/map the portable native view instead of
regenerating it (the measured ~22 MB of compiler file-page touches), and add a
shared runtime-Wasm byte API (each current Vec copy is ~1.5 MB). Both require
metadata/API work beyond these changes.
