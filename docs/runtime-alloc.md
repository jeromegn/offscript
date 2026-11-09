# Runtime allocation and shapes lane

## Current batch

The width scan reads four UTF-16 units per linear-memory load, rejects wide
units with a byte mask, and combines ASCII bits before its scalar tail.
Short strings and incomplete chunks use scalar loads; there is no over-read,
allocation, decoded copy, cache, extra root, layout or ABI change.

| Workload | Before G instructions | Width scan G | Change |
| --- | ---: | ---: | ---: |
| splay | 4.022864 | 3.956521 | -1.649% |
| regexp | 4.423727 | 4.423696 | -0.001% |
| page | 0.438438 | 0.442757 | +0.985% |
| startup | 0.026735 | 0.026721 | -0.053% |

The other fixed-work matrix cases are within 0.2%; CodeLoad is noisy (-0.19%).
Concatenation probes, 100,000 operations, two counts each: 4 units improve
0.8–1.5%, 16 units 4.2–4.8%, 32 units 7.6–8.1%, 128 units 16.6–16.7%.
One-unit probes cost 0.10–0.15% more; three units are flat. The warm page's
+0.99% needs the cold release check before landing. Startup is flat.
Raw runtime Wasm grows 71 bytes (1,568,863 -> 1,568,934); native text and
serialized cwasm stay 8,609,792 / 12,285,816 bytes.

Three string unit tests pass. The new test checks lengths 0–16, every unit
position and ASCII/Latin-1/wide/surrogate values at the final memory boundary,
in both configurations. The encode-checked threshold-2 CLI regression passes.
Whole-module variants and filtered tier 0 corpora are queued under shared
unit slots. No Test262 was run.

## Reproduction and scope

`scripts/runtime-loop.sh` builds through agent-cargo, emits native inspection
artifacts, primes each binary's runtime and units untimed, and measures 20
fixed-work cases concurrently on CPUs 20–29. Process instructions are exact;
helper self-instructions are sampling estimates. Calls/instructions per call
remain unavailable. The supplied main CLI is snapshotted by SHA256, currently
7093ff1356d68339 (the probe path can change between sessions).
Baseline for this batch is the merged lane without our new changes:
`target/runtime-loop-work/alloc-literal-uncached/`; width scan: `alloc-memory-kind/`.
Their runtime code is inspected read-only. Initial `alloc-session-before/`
accidentally included the cache prototype: artifact inspection caught this;
its numbers are excluded. All scratch remains in this worktree's target/.

The only merge was explicitly requested to resolve docs/runtime-perf.md;
b99bef1f preserves both lanes' prior evidence. No stashes or pushes.
Protected runner/adapter/gate/agent scripts and progress files are unchanged.

## Discarded literal cache

A 512-entry direct-mapped, store-local immutable-wrapper cache passes
collision, length, GC-root, bounded-retention, UTF-16 and boxed-identity tests.
Whole-module Splay allocations fall 5,129,701 -> 4,310,306 (-15.97%);
StaticString allocations 820,252 -> 870. Post-GC live bytes rise only
340,304 -> 342,992 (+2,688); worst possible retention is about 14 KiB.
However ordinary linked CLI Splay instructions are flat (4.022870 ->
4.022696G, three alternating runs) and the warm page rises 438.451 ->
463.962M (+5.82%). Linked units already pool most hot literals. Startup
improves 26.722 -> 26.448M, but this does not justify the page regression.
The cache and its tests are saved only in target/; no cache is delivered.

## Previously delivered allocation work

| Commit | Change and evidence |
| --- | --- |
| 599e1fdb | Reuse matching compact shape child; binarytrees18 -8.75% instructions. |
| b4af7a75 | Bulk matching-width string copies above four units; 8/16-unit probes -11.5–24.7%. |
| c09c0072 | Normalize allocation census and support frozen artifacts. |
| 6d776587 | Initial compact capacity 4, then 6; four-field allocations 2 -> 1, live bytes 88 -> 80. |
| 1ccdec2e | Skip empty backing-array copies; construction -0.63–1.30%. |

That batch's four-field census: 506,336 -> 406,324 dynamic allocations for
100,000 constructions. Across 13 census workloads: 14,708,115 -> 14,652,104
(-0.381%). Seven whole-module census cases have pre-existing eval/Gameboy
limitations; their ordinary linked CLI workloads work. String copies preserve
allocation counts; object identity, ordering, descriptors and general fallback
remain covered. Large binarytrees18 creates 68,332,206 nodes; 106.3788 ->
97.0720G instructions. No resident-memory win was established.
Prior validation: 466 library tests pass, both compiler variants for focused
JS regressions and two eight-case tier 0 selections pass. Prior release Zoo
scores versus main: geomean +9.83%, worst RegExp -4.99% and DeltaBlue -4.67%.
Those main comparisons include inherited numbers-lane work.

## Remaining costs

fs_string_write is still the largest own-family helper (~1.2G sampled matrix
instructions). Linear-memory UTF-16 to GC-array stores pay per-unit bounds
and heap-address checks. An earlier unroll lost 1–3% on short copies; Wasmtime
GC code generation remains a separate follow-up, with no Wasmtime edit here.
Next experiment: expose existing physical padding as spare capacity for small
string appends, so immutable prefixes can share a backing array without
increasing its physical size. Check aliases, branch appends and retained bytes.
Inline two-field object values could avoid a 24-byte backing array per tree
node (~1.64 GB traffic in binarytrees18); this needs a joint access/layout design.
RSS/fault gaps to QuickJS remain; these helper wins do not achieve the overnight
goal by themselves. Full prior release/memory evidence is in runtime-perf.md.
