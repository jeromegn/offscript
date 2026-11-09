# Runtime allocation and strings lane

Baseline 221e36ea. Four optimizations, committed separately:

| Commit | Change | Isolated evidence |
| --- | --- | --- |
| 91e2fea4 | Lazy Latin-1 character pooling | 100k held results: -18.79% instructions; 10k results: -9,984 allocations |
| 8751c902 | One bounded character backing | Removes 127 eager arrays / 2,800 B; another 128 arrays / 3,072 B when Latin-1 is populated |
| bf807190 | Shape branch alignment padding | 1k six-field layouts: -999 allocations, -63,920 live B, -0.512% instructions |
| 6591da51 | Skip compaction of permanent character views | 10k keys: -20k allocations / 560k live B; saturated-name probe -4.424% instructions |

## Matrix and code

Ready runtimes and warm units, three process instruction counts, CPUs 20–29.
Fast rows compare the same host profile; release/main includes inherited changes.
Guest profiles are sampling estimates; full matrix and top 50 are in runtime-perf.md.

| Workload | Own before G | Final fast G | Isolated | Final release/main |
| --- | ---: | ---: | ---: | ---: |
| splay | 4.962396 | 4.937259 | -0.507% | -1.875% |
| pdfjs | 3.904671 | 3.873055 | -0.810% | -0.770% |
| regexp | 4.391743 | 4.391617 | -0.003% | -0.557% |
| plb-binarytrees | 0.156717 | 0.156753 | +0.023% | -1.044% |
| page | 0.449856 | 0.450004 | +0.033% | -0.099% |
| startup | 0.026869 | 0.026889 | +0.074% | +0.069% |

All 20: 249.478003 -> 249.427581G (-0.020%); release/main
245.940296/246.029083G (-0.036%). Page tier scheduling varies.
CLI SHAs: own baseline 8152ae01e5b207e7, fast 064ef2bf0877f5e4,
release af11ac6c4249d6d2, supplied main 3b5e5455b04111f5.

Fast/release runtime Wasm/native text match exactly; 20 common unit Wasm files
and 38 native unit text sections also match. Native runtime text shrinks
8,577,024 -> 8,568,832 B; cwasm
12,259,920 -> 12,243,608 B. Raw runtime Wasm +342 B.

## Allocation and memory

Whole-module diagnostic allocation operators exclude global initializers.
These isolated counters are separate from uninstrumented process RSS:

| Probe | Allocations before/after | Live B before/after |
| --- | ---: | ---: |
| 10k held characters (first three changes) | 57,229 / 47,117 | 562,600 / 284,888 |
| 10k unheld Latin-1 (first three changes) | 47,450 / 37,338 | 239,624 / 241,464 |
| 1k branch layouts (padding only) | 13,732 / 12,733 | 554,096 / 490,176 |
| 10k interned byte keys (compaction guard) | 116,489 / 96,489 | 2,840,360 / 2,280,360 |
| 10k wide-key control (guard) | 96,490 / 96,490 | 2,280,384 / 2,280,384 |
| Binarytrees10 (first three changes) | 347,350 / 347,350 | 239,240 / 236,984 |
| Page (first three changes) | 114,991 / 114,987 | 2,897,248 / 2,894,848 |

Splay count repeats 5,129,800 / 5,129,800; live 340,608 / 338,352 B.
Earlier timing-dependent censuses differ by tens of allocations; no Splay
per-node allocation reduction is claimed. The 16 B census variation in padding
controls does not establish a storage increase or saving.

Measured String wrappers are 32 B, byte arrays of length one 24 B. The old
ASCII pool was 7,696 B. New character storage is 5,424 B before Latin-1
wrappers and at most 9,520 B when all are used: max +1,824 B vs the old pool.
The backing is a dedicated 272 B array, two tables are 528 B each, wrappers
have no append ownership, and no application input is retained. Cache lifetime
is one runtime; immutable primitive values need no invalidation across realms.

400k held characters, five alternating ready-runtime/warm-unit runs on CPU 28:
instructions 1,082.533 -> 846.552M (-21.8%); median RSS 48,236 -> 25,464 KiB;
faults 8,784 -> 2,555. This includes collector capacity, not only live data.
The saturated-name-table guard probe improves 4.424%; wide control adds 0.216%.

Cold page, ready runtime/engines, five runs: isolated least RSS 67,708 ->
69,212 KiB; median faults 11,615 -> 11,594; sampled private peak 65,648 ->
67,172 KiB. These differences do not establish an application memory win.
Warm startup, five runs: own fast RSS 16,876 -> 22,028 KiB; main/release
16,604 -> 23,360 KiB, with faults 1,261/1,228 and 1,203/1,145 respectively.
That peak RSS increase remains unlocalized. A post-main pause finds anonymous
RSS near 1.5 MiB in all four binaries and host ELF residency within 1 MiB;
it does not explain the transient peak. Live GC and runtime text are smaller.

## QuickJS and timing

Ready runtimes, cold page units; direct instruction counts, three runs on CPU 28.

| Workload | Instructions G F / Q | RSS MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| base | 0.9335 / 1.6175 | 58.4 / 35.0 | 9,925 / 8,559 |
| typescript | 1.3512 / 2.2924 | 80.1 / 66.2 | 17,134 / 16,592 |
| page | 1.1529 / 1.6570 | 65.2 / 35.1 | 11,337 / 8,606 |

Final seven-run page wall medians on leased CPU 15: 303/297 ms F/Q;
least RSS 64.1/35.1 MiB. Earlier three-change CPU-14 medians were
151/165 ms. The shared host has large timing variation; no universal wall lead
or broad RSS improvement is established. Six primary Zoo instruction kernels
are within 0.02% of main except Splay (-1.807%). All 16/17 wall scores are in
runtime-perf.md; timed Zlib omitted after prior harness stalls (fixed-work passes).

## Correctness and remaining costs

474 library tests pass / 22 ignored; eight whole-module JS variants pass.
Encode-checked linked corpus: eight cases at threshold 2 (32 entries / 14
compilations) and inf (33,098 entries / no compilations), all pass. Tests cover
all byte values across GC, wrapper identity, offset-sensitive UTF-8 encoding,
writable output independence, aliases, reflection, coercion, wide units, lone
surrogates, shape branches/attributes/deletion and the general fallbacks.
agents.py check and diff check pass. No Test262, stash, push or trunk merge.

No new hot-path host crossings, hidden temporary arrays, or unbounded retention.
Pool hits allocate/copy nothing. Compaction skips only the permanently rooted
pool; other input views retain the existing compaction policy. Shape padding
counts exposed slots in the bounded metadata budget and does not change layout.
No unit-format change. Final helper entry coverage is 19/20; the diagnostic
spectral-norm host lacks SharedArrayBuffer, while the ordinary CLI case passes.
PDF.js whole-module allocation census is unavailable because it uses eval.

Binarytrees still allocates a 24 B values array per two-field node. Coordinated
inline storage could save an estimated net 16 B/node traffic; that is not an
RSS result and requires property-access/layout coordination. Peak startup/image
residency and the broad QuickJS RSS gap remain open. Evidence is in the tables;
do not infer a broad RSS win from fewer allocation operators.

Receipts and immutable snapshots: target/runtime-loop-work/{alloc-s7-*,s7-*}.
