# Runtime allocation and strings lane

Baseline: merge defc2723, integrating trunk and retaining both lanes' evidence.
Earlier delivered string/allocation wins remain in git history and runtime-perf.md.
No ABI or dynamic-unit format changes. No Test262 run.

## Current changes

| Commit/change | Isolated evidence |
| --- | --- |
| f4d25ea1: share small UTF-16 slices within the exact-copy allocation bucket | Matching probes -22.9–31.0%; 10k slices remove 10k arrays / 240–320k live B |
| 0041d904: seed unit zero of tiny same-width copies | Four-unit byte/wide probes -0.55/-0.45%; Splay -0.017%, RegExp -0.012% |
| 9d38f25b: advancing UTF-16 source, bottom-tested memory-copy loop | Splay -0.214%, RegExp -0.046%; 8–129-unit literal-copy probes -0.29–3.12% |

Own runtime-loop binaries, runtimes prepared untimed, units primed. Three
instruction counts on CPUs 20–29 for selected changes, two for the full slice
matrix. Host is shared; instruction counts are the primary speed metric.

| Change | Splay | RegExp | TypeScript | Page | Startup |
| --- | ---: | ---: | ---: | ---: | ---: |
| Wide slices | unchanged | +0.0089% | +0.0002% | -0.175% | -0.030% |
| Tiny copies | -0.017% | -0.012% | flat | +0.57% | +0.04% |
| Memory-copy loop | -0.214% | -0.046% | -0.0048% | -1.14% | +0.029% |

Page tier scheduling varies; those sub-percent/tiny millisecond effects do not
establish a page speed win. Full slice matrix: 249.5153 -> 249.5060G (-0.0037%).
The loop native body is 411 -> 444 B, with a conditional backedge and one fewer
source-address operation per unit. Total native text 8,572,928 -> 8,577,024 B;
cwasm 12,255,824 -> 12,259,920 B. Portable runtime -3 B for that loop change.
Tiny copies grow their helper 205 B within unchanged total text/cwasm pages.

Leading-wide slice follow-up: the first unit proves narrowing impossible;
otherwise the existing scan starts at unit one. Long-source wide slice probes
(2/8/16/31 units) improve 1.45/6.12/11.69/20.47%; narrowable/late-wide probes
improve 0.27–0.51%. Matching-profile Splay/RegExp/TypeScript stay flat. Native
text/cwasm unchanged; portable runtime +14 B. No allocation path changes.
Six whole-module variants and eight encode-checked tier-0 cases pass.

Array growth now skips zero-length backing copies, for both reference and
numeric storage. Empty-literal push probes (1/2/4/8 elements) save about
0.77/0.64/0.44/0.25%; 128-element results are flat. Splay improves 0.024%,
TypeScript 0.009%; page +1.0% remains scheduling-sensitive. Native text/cwasm
unchanged; portable runtime +16 B. No allocation or capacity-policy changes.
All 82 array-related whole-module variants and 12 encode-checked tier-0 cases
pass (494 interpreter entries / 236 compiled bodies).

Literal shape-cache validation now nests count guards: small objects skip
checks for nonexistent later fields. One/two/three/four-field probes improve
1.25/0.91/0.58/0.28%; five/six fields stay flat. Binarytrees10 improves 1.026%,
Splay 0.195%. Native helper/text, cwasm, and portable runtime sizes unchanged.
All 34 literal-related whole-module variants pass. Allocation paths unchanged.

## Allocation, layout and retention

Wide sharing first proves that the slice cannot narrow to Latin-1. Its source
backing must fit the exact copy's eight-byte GC bucket, so sharing retains no
additional physical bytes. Views never own append capacity; appends leave all
existing units unchanged. General width/retention/copy fallbacks remain.

Whole-module diagnostic census, 10k held results:

| Wide source length | Allocations before / after | Live bytes before / after |
| --- | ---: | ---: |
| 3 | 46,488 / 36,488 | 842,584 / 602,584 |
| 4 | 46,488 / 36,488 | 842,584 / 602,584 |
| 5 (nonmatching) | 46,488 / 46,488 | 842,592 / 842,592 |
| 7, 8 | 46,488 / 36,488 | 922,592 / 602,592 |
| 9 (nonmatching) | 46,488 / 46,488 | 922,600 / 922,600 |

Splay removes 91 arrays (5,129,891 -> 5,129,800), same 340,608 live B.
Binarytrees10 remains 347,350 allocations / 239,240 live B; page remains 114,990
allocations, 2,897,248 -> 2,897,256 live B (8 B diagnostic variation).
The copy-loop changes add no allocation operators, copied units, roots, cache,
or retained capacity. These are allocation/live-data results, not process RSS.

## Validation and rejected experiments

Wide/tiny regressions pass both whole-module variants. Encode-checked threshold-2
corpus: six cases, 340 interpreter entries / 166 compiled bodies, no failures.
The first memory-loop variant passes eight cases / 346 entries / 168 bodies;
current loop validation and final release/memory/matrix checks are in progress.

Rejected: a 64-entry, second-use literal-copy cache helps 32–128-unit probes
11–44%, but regresses short copies 1–3% and Splay 0.40%. No cache ships.
A first advancing-destination loop is flat on ASCII and 0.4–3.2% slower on wide
copies: native code needs extra destination-address calculations. Keeping the
indexed destination fixes it. Both prototypes remain only in target receipts.

## Remaining costs and artifacts

QuickJS RSS/fault targets remain open. Fixed runtime/code residency and GC
policy are larger levers than these uncommon string allocations. Binarytrees
still pays for a 24-byte two-reference backing per node; inline fields require
coordinating layout and property access (estimated net 16 B/node traffic saving,
not an RSS result). Broad empty pooling and smaller capacities previously hurt
page/append workloads. Late-wide memory strings still allocate speculative bytes.

All scratch/receipts: target/runtime-loop-work/alloc-s6-*, s6-*. Runtime snapshots
are immutable; results.json records binary hashes. Main reference CLI/probe are
/data/ferro-agents/probes/{ferroscript,tier0_prepare}-main, explicitly labelled.
