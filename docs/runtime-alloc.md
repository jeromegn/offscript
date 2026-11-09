# Runtime allocation and strings lane

Session baseline: 221e36ea; own fast CLI 8152ae01e5b207e7.
No Test262, merges, stash, push, protected-file edits or unit-format changes.
Earlier allocation wins remain in git history and the prior handoff commit.

## Current batch

1. Extend optimized primitive pooling to Latin-1 units 128–255. A fixed 128-slot
table starts empty; first use creates a byte array and wrapper; subsequent uses
allocate nothing. The existing eager ASCII path and disabled-string-optimization
behavior remain. The table is per runtime and needs no invalidation because
primitive units have immutable value and no realm-dependent state.

Ready-runtime, warm-unit instruction medians, three runs on CPUs 20–29.
Shared host; process instruction counts are primary, not wall time.

| Character workload (100k results) | Before M | Latin cache M | Change |
| --- | ---: | ---: | ---: |
| create-ascii | 192.895 | 192.932 | +0.019% |
| create-latin | 198.646 | 193.634 | -2.523% |
| create-wide | 222.599 | 222.847 | +0.112% |
| index | 169.894 | 165.017 | -2.871% |
| slice | 207.901 | 203.025 | -2.345% |
| held | 325.495 | 264.343 | -18.787% |

| Standard workload | Before G | Latin cache G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.928831 | 1.929098 | +0.014% |
| code-load | 5.794262 | 5.805363 | +0.192% |
| crypto | 0.922436 | 0.922450 | +0.002% |
| deltablue | 1.458711 | 1.458717 | +0.000% |
| earley-boyer | 1.229530 | 1.229531 | +0.000% |
| gbemu | 9.170364 | 9.168803 | -0.017% |
| mandreel | 57.433275 | 57.433198 | -0.000% |
| navier-stokes | 1.979724 | 1.979725 | +0.000% |
| pdfjs | 3.904671 | 3.873287 | -0.804% |
| raytrace | 1.484266 | 1.484195 | -0.005% |
| regexp | 4.391743 | 4.391776 | +0.001% |
| richards | 1.200865 | 1.200870 | +0.000% |
| splay | 4.962396 | 4.950788 | -0.234% |
| typescript | 18.493652 | 18.495642 | +0.011% |
| zlib | 133.702104 | 133.705148 | +0.002% |
| plb-binarytrees | 0.156717 | 0.156768 | +0.032% |
| plb-nbody | 0.413640 | 0.413642 | +0.000% |
| plb-spectral-norm | 0.374092 | 0.374087 | -0.001% |
| page | 0.449856 | 0.445367 | -0.998% |
| startup | 0.026869 | 0.026853 | -0.059% |

All 20 workloads: 249.478003 -> 249.445308G (-0.0131%).
Page tier scheduling varies; this alone does not establish a page speed win.

## Allocation, ownership and validation

Allocation-instrumented unit checks cover all 256 byte values across GC:
ASCII zero allocations; new Latin-1 first use two, repeat zero; wide units two.
With string optimization disabled, existing allocation counts remain. The fixed
table is 528 B; populated entries retain at most 128 * 48 B = 6,144 B. No new
input retention, host crossings, copies on hits, or unbounded cache. All cached
strings are flat, have no append ownership, and are separate from JS wrappers.

Five focused Rust tests pass, including backing-size/alias checks and pool
allocation counts. Allocation counting normalizes raw WAT before instrumentation.
Six whole-module JS variants pass. Ten-thousand-result held-character census:
57,229 -> 47,245 allocation operators; live bytes 562,600 -> 290,744. The
unheld Latin-1 loop also removes 9,984 allocations, but its live bytes rise
239,624 -> 247,320 because the new bounded roots outlive the loop. These
whole-module diagnostic counts are separate from ordinary process RSS.
The new regression covers all 256 values, reflection, slicing/indexing, JSON,
wrappers, aliases, wide units, coercion and lone surrogates. Threshold-2 linked
selection: six variants, 20 interpreter entries, six compilations, zero failures.
Threshold-inf: six variants / 29,950 entries / zero compilations, all pass.
Full-library, final release/matrix, page/startup and Zoo checks follow.

## Shared backing and remaining costs

2. All 256 byte characters now share a dedicated 272-byte backing. ASCII
keeps its direct table and Latin-1 miss allocation drops from two to one.
The layout removes 127 eager arrays / 2,800 live bytes per pool; with all
Latin-1 populated it saves a further 128 arrays / 3,072 bytes. No input
retention is added; interned-name compaction keeps its general fallback.
Five focused Rust tests pass, including all 256 values across collections.
Splay instructions fall another 0.27%; startup stays flat. Runtime native
text drops 12,288 B and cwasm 20,448 B; raw Wasm grows 180 B.

Combined 400k held-character loop, five alternating ready-runtime/warm-unit
runs on CPU 28: median instructions 1,082.533 -> 846.552M (-21.8%), RSS
48,236 -> 25,464 KiB and process faults 8,784 -> 2,555. This includes GC
capacity changes, not only live data; it is a focused workload, not a broad
application RSS claim. All scratch/receipts remain under target/.

3. Property-shape branch copies expose their existing alignment padding. A
1,000-layout six-field fork probe removes 999 allocation operators and
63,920 live bytes (554,096 -> 490,176); instructions -0.512%. Thirty-two
layouts remove 31 allocations / 1,968 live bytes; instructions -0.114%.
The 20-case matrix is flat (-0.0031% vs shared-character backing); startup
allocation count stays 6,948. Native text stays unchanged; raw runtime +6 B.
The bounded metadata-word budget counts the exposed slots; parent prefixes,
attributes, reflection, deletion and dictionary fallbacks remain valid.

4. Pool-backed character names bypass interner compaction: the backing is
already rooted independently, so a smaller copy cannot release anything.
Allocation checks across all byte values show zero compaction allocations
(instead of a new wrapper/array). The 50k-key saturated-name-table probe
improves 4.424%; a wide-key control adds 0.216%. The 20-case matrix is flat
(+0.00172% vs the preceding step), native text unchanged, raw Wasm +30 B.
No new roots, capacity, caches or host calls are introduced by this guard.
UTF-8 encoder tests also verify pooled offsets and writable-output independence.

Checks before this final guard: 474 library tests pass / 22 ignored; eight focused JS variants
pass. Encode-checked linked corpus passes eight variants at threshold 2
(32 entries / 14 compilations) and inf (33,098 entries / no compilations).
Binarytrees still pays a 24-byte values backing per two-field node; inline
storage requires coordinated property access/layout work. Fixed runtime/code
residency and collector policy remain larger RSS levers than these caches.

Receipts: target/runtime-loop-work/alloc-s7-* and s7-*. Runtime compilation
is excluded from every reported runtime benchmark.
