# Runtime allocation and strings lane

Session baseline 2fbf8bea, merged by integrator. Two optimizations:

| Commit | Change | Isolated evidence |
| --- | --- | --- |
| 35c4e0a1 | Construct literals with final backing | Empty/1/4/8-field probes: -1.86/-1.14/-0.83/-0.60% instructions |
| ecd6c838 | Byte backing before rope dispatch | Byte concatenation: -2.82 to -3.70%; wide controls -0.87 to -1.43% |

## Equivalent-work matrix

Runtimes prepared untimed, warm units, three counts, CPUs 20–29. Full matrix,
current top 50, calls and primary Zoo kernels are in runtime-perf.md. Matched
fast host profiles isolate these changes; release/main includes inherited work.

| Workload | Before fast G | Final fast G | Isolated | Release/main |
| --- | ---: | ---: | ---: | ---: |
| pdfjs | 3.503633 | 3.489152 | -0.413% | -11.403% |
| regexp | 4.370537 | 4.364998 | -0.127% | -1.167% |
| splay | 4.968535 | 4.948492 | -0.403% | -1.590% |
| typescript | 17.215664 | 17.215203 | -0.003% | -7.363% |
| plb-binarytrees | 0.140984 | 0.140967 | -0.012% | -11.275% |
| page | 0.450831 | 0.450738 | -0.021% | +2.002% |
| startup | 0.026875 | 0.026870 | -0.017% | -0.137% |

All 20: 226.223493 -> 226.180769G (-0.0189%) isolated; release/main 223.394723/246.029083G (-9.200%).
Do not attribute the large release/main difference to these two changes.
Code-load is +0.84% and warm tiered page +2.00% versus main; isolated rows are
-0.007/-0.021%. Tiered compile scheduling contributes process-count variation.
All six Zoo gate instruction kernels are lower than supplied main. Isolated
Splay is -0.403%; the other five kernels are within 0.013%.

Binary SHAs (prefixes): before d687a10260abf585, final fast 8828dcdf887c1b36,
release de16040cea221dbb, supplied main 3b5e5455b04111f5. Fast/release runtime
Wasm/native text match exactly, as do 20 common unit Wasm files and 38 unit native
text sections. Runtime native text/cwasm stay 8,593,408 / 12,273,616 B; raw
runtime Wasm grows only 30 B (17 B constructor, 13 B string dispatch).

## Allocation and memory

Whole-module allocation-operator census, excluding global initializers:

| Probe | Allocations before / after | Live bytes before / after |
| --- | ---: | ---: |
| 1k held empty literals | 9,475 / 9,475 | 289,480 / 289,480 |
| 1k held computed 4-field literals | 10,481 / 10,481 | 321,736 / 321,736 |
| 1k held computed 65-field literals | 79,475 / 79,475 | 2,665,480 / 2,665,480 |
| Binarytrees10 | 347,350 / 347,350 | 236,984 / 236,984 |
| Splay | 5,129,891 / 5,129,891 | 338,352 / 338,352 |
| Page | 114,985 / 114,985 | 2,894,792 / 2,894,792 |

Cold page with ready runtime/engines, five release/main runs on CPU 28:
least RSS 64.6/65.0 MiB; median faults 11,324/11,322. No memory win claimed.
Own-profile five-run private sampling: page RSS 67,096 -> 68,184 KiB,
private peak 64,816 -> 65,984 KiB; faults 11,597 -> 11,593 (flat).
Warm CLI floor, five runs: release/main median RSS 17,224/15,608 KiB,
faults 1,207/1,210. Small-process RSS differences under 3 MiB are inconclusive.
Fast-host startup RSS was 17,452 -> 22,380 KiB; direct-only is 16,204 KiB.
The shipping release is 17,224 KiB despite identical guest machine code, so
that transient fast-host difference is not evidence of increased guest storage.

Ready Bowser-config preparation, three runs, release/main:
base instructions 0.932291/0.933635G, faults 9,851/9,917, least RSS
62,152/59,240 KiB; TypeScript 1.349784/1.351521G, faults 17,150/17,182,
RSS 83,312/79,760 KiB. These include inherited host changes and do not prove
an allocation-memory improvement.

## Direct QuickJS comparison

Ready runtimes, cold page units, three direct instruction counts on CPU 28.

| Workload | Instructions G F / Q | RSS MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| base | 0.9324 / 1.6175 | 59.6 / 35.0 | 9,944 / 8,559 |
| typescript | 1.3498 / 2.2924 | 81.0 / 66.2 | 17,144 / 16,593 |
| page | 1.1567 / 1.6570 | 63.4 / 35.0 | 11,318 / 8,606 |

The RSS gap remains. Both quiet cores were leased at two attempts; no new wall
or timed Zoo scores were taken. All 20 fixed-work instruction workloads pass,
including Zlib. Wall-time Zoo scores from prior sessions remain historical.

## Correctness and cost audit

474 library tests pass / 22 ignored. 14 literal/shape and eight string
whole-module JS variants pass (shipping and unoptimized). Eight threshold-2
encode-checked corpus cases and eight independent-link threshold-inf cases
pass. agents.py check and git diff --check pass. No Test262, merge, stash or push.
The fresh helper-entry diagnostic covers 19/20 workloads; spectral-norm needs
SharedArrayBuffer unavailable in that diagnostic host; ordinary CLI case passes.
Call figures are lower bounds and sampled self instructions are estimates.

Direct construction still allocates one Object and its same-size nonempty
backing, just in the opposite order. Empty backing, shape, field defaults,
prototype, fallback capacities and property ordering are unchanged. There are
no properties or watched identity to materialize on the old empty-map path.
The shared empty shape is initialized nonnull before execution.

Flat-byte writes skip the failed rope test. Non-byte ropes flatten through the
existing helper, then retry against updated data/info; the retry sees flat
backing and cannot repeat flattening. Wide and StaticString fallbacks remain.
Copy bounds/overlap, wrapper/view ownership, copied bytes, lifetime, alignment,
caches, roots and retention are unchanged. No new allocations or host crossings.
No unit format change. GC layout and measured live bytes are unchanged.

## Remaining costs

Binarytrees still allocates a 24 B values array per two-field node. An inline
subtype could save an estimated net 16 B/node of allocation traffic, but needs
property-access/layout coordination; this is not an RSS result. String writes
remain prominent in Splay/PDF.js despite the dispatch reduction. No broader
architecture change or general memory win is established by these small changes.

Receipts: target/runtime-loop-work/{alloc-s8-*,s8-*}. Older landed character
pool, shape padding and permanent-view compaction evidence: runtime-perf.md.

Dynamic-String-first value dispatch was tested and discarded: Splay +0.47%,
PDF.js +0.19%, RegExp +0.07% process instructions versus the byte-first winner.
Eight focused JS variants passed, but the performance hypothesis was wrong.
No source from that prototype remains; artifacts: alloc-s8-string-guard.
