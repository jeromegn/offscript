# Runtime allocation and strings lane

## Current batch

Baseline: merge 7c84daa1. Resolved the requested runtime-perf.md conflict by
retaining both lanes’ evidence. Prior allocation wins remain in git history.

| Commit | Change | Isolated evidence |
| --- | --- | --- |
| e999a21e | Bulk substring copies above four units | RegExp -0.4265%; matrix -0.00964% |
| 86bcaeb5 | Share small one-byte slices within the exact-copy allocation bucket | 10k matches: -10k allocations / -240–320k live B |
| fc34fd2f | Reuse interned names within that same physical-size bound | 10k 71-unit names: -20k allocations / -1.2M live B |
| d5a3c653 | Skip speculative byte storage when the first UTF-16 unit is wide | 10k results: -10k allocations; unchanged live bytes |

First-unit follow-up (current commit) reuses the width probe and seeds byte
unit zero, removing one input load and native stack reloads. At 50k calls:
ASCII -0.76–3.79%, leading wide -0.57–8.71%, late-wide -1.06–6.38% relative
to d5a3c653. Native helper +18 B; full native/cwasm sizes stay unchanged; raw
Wasm +27 B. Eight focused whole-module variants pass; allocation decisions
and retained sizes do not change. Full release refresh is pending.

## Fixed-work instructions

Own runtime-loop binaries, runtimes prepared untimed and unit caches primed,
two exact counts, CPUs 20–29; host is shared. All 15 Zoo scripts (17 scores),
three PLB kernels, page and startup complete. Main comparison and release/code
equivalence are pending the release build. Artifacts: alloc-current-baseline,
alloc-substring-bulk, alloc-small-slices, alloc-intern-padding, alloc-wide-memory.

| Workload | Baseline G | Current G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.954264 | 1.954294 | +0.002% |
| code-load | 5.794336 | 5.803575 | +0.159% |
| crypto | 1.102802 | 1.102738 | -0.006% |
| deltablue | 1.459266 | 1.459269 | +0.000% |
| earley-boyer | 1.229512 | 1.229512 | -0.000% |
| gbemu | 9.411910 | 9.412203 | +0.003% |
| mandreel | 57.981444 | 57.981447 | +0.000% |
| navier-stokes | 1.981337 | 1.981341 | +0.000% |
| pdfjs | 3.938262 | 3.938307 | +0.001% |
| raytrace | 1.486486 | 1.486489 | +0.000% |
| regexp | 4.416642 | 4.397226 | -0.440% |
| richards | 1.201156 | 1.201152 | -0.000% |
| splay | 4.983154 | 4.983155 | +0.000% |
| typescript | 18.508598 | 18.509397 | +0.004% |
| zlib | 135.265771 | 135.263750 | -0.001% |
| plb-binarytrees | 0.173706 | 0.173705 | -0.000% |
| plb-nbody | 0.413656 | 0.413658 | +0.000% |
| plb-spectral-norm | 0.375697 | 0.375711 | +0.004% |
| page | 0.447867 | 0.448605 | +0.165% |
| startup | 0.026887 | 0.026875 | -0.045% |

Aggregate: 252.152750 -> 252.142407G (-0.00410%).
Page is scheduler-sensitive; two counts do not establish a sub-percent win.
Native runtime text stays 8,589,312 B; cwasm stays 12,272,208 B.
Portable runtime Wasm: 1,572,280 -> 1,572,418 B (+138 B).

## Focused cost and memory

* 100k ASCII substring copies, lengths 5/8/16: -5.78/-11.96/-24.92%
  instructions. Lengths 2/4/17+ are flat. Allocations/sizes unchanged.
* 100k held matching small slices: -4.1–6.4% instructions. Nonmatches add
  0.1–0.2%. At 10k slices, save one 24/32-byte backing each. Widths 9/17/25
  in the held-source probe do not match and keep their allocation/live totals.
* Interned keys: 10k padded six-unit keys save 20k allocations / 560k live B;
  71-unit views save 20k / 1.2M. Normal CLI registers names up to 64 units;
  long-name probes explicitly cover the map-local interner. Five repetitions
  at 50k objects: ASCII 71 units -0.25%, wide 71 units +2.35%, wide 127 units
  -16.64%. Matching faults fall 28–50%; adjacent nonmatches add 0.3–0.5%
  instructions. Samples show wide-71 guest work -19M but GC host work +27M;
  GC policy changes the cost even when allocations and live bytes decrease.
* Leading-wide static slices, 50k results: 2/8/32/128/512 units save
  8.70/15.19/29.48/44.16/51.31% instructions. ASCII/late-wide guards cost
  0.05–0.82%. At 10k results, remove 10k speculative byte arrays; the full
  census after GC has the same objects/live bytes. Page removes one allocation.

Splay census stays 8,144 objects / 340,608 live B; binarytrees stays 5,771 /
239,240. Small-slice sharing removes 18 Splay allocations. Other new helpers
leave Splay/binarytrees allocations unchanged. Page live-byte variation is 8 B.
Iteration RSS sometimes rises 4–8 MiB while faults fall; no whole-process RSS
win is inferred from allocation counts. Release/QuickJS measurements are pending.

## Correctness and audit

474 library tests pass, 22 ignored, before the final wide-only change. Eight
encode-checked threshold-2 cases pass after it. Six independent inf cases pass
before it; final independent/whole-module reruns are pending. No Test262 run.
Regressions cover byte/wide/surrogate units, copy thresholds, nested views,
owner appends, widening, boxing/indexing, key hashing/reflection/deletion and
the linked runtime’s 64-unit registration limit. An initial new wide test
assumed slice could not clamp at the end; its expectations were corrected.

Sharing retains no larger physical backing than an exact copy. Owner writes
only extend beyond existing strings; views never gain ownership. Interned
primitive identity is unobservable. Exact strings retain their old early return.
All general width/retention/copy fallbacks remain. No new cache/root/ABI, host
crossing, or unbounded retention. Initial wide detection avoids one pass and
one allocation; late-wide input still takes the old speculative-byte path.

## Remaining work

The QuickJS RSS/fault target remains open. Runtime/code residency, GC policy
cliffs, and property-map/array backings dominate the remaining memory gap.
Binarytrees still allocates a 24-byte two-reference backing per node; inline
fields need a coordinated layout/property-access design. Earlier broad empty
pooling and reduced initial array capacities regressed page/append workloads;
do not reintroduce them without equivalent-workload measurements.

All scratch is under target/runtime-loop-work. No stash, push, protected-file
edit or landing signal. Final release/head-to-head checks will replace this
pending-validation text before handoff.
