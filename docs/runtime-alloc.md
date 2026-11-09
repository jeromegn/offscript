# Runtime allocation and shapes lane

## Current batch

Three changes are delivered in this batch. The width scan reads four UTF-16 units per linear-memory load, rejects wide
units with a byte mask, and combines ASCII bits before its scalar tail.
Short strings and incomplete chunks use scalar loads; there is no over-read,
allocation, decoded copy, cache, extra root, layout or ABI change.

| Workload | Before G | Final G | Net change |
| --- | ---: | ---: | ---: |
| splay | 4.022864 | 3.964304 | -1.456% |
| pdfjs | 3.941377 | 3.917794 | -0.598% |
| gbemu | 9.687323 | 9.681089 | -0.064% |
| regexp | 4.423727 | 4.422319 | -0.032% |
| page | 0.438438 | 0.443417 | +1.136% |
| startup | 0.026735 | 0.026719 | -0.062% |

The other fixed-work matrix cases are within 0.2%; CodeLoad is noisy (-0.19%).
Concatenation probes, 100,000 operations, two counts each: 4 units improve
0.8–1.5%, 16 units 4.2–4.8%, 32 units 7.6–8.1%, 128 units 16.6–16.7%.
One-unit probes cost 0.10–0.15% more; three units are flat. Warm page counts vary with these runtime bodies (+1.1% for the final batch);
cold release checks are pending. Startup is flat.
Raw runtime Wasm grows 71 bytes (1,568,863 -> 1,568,934); native text and
serialized cwasm stay 8,609,792 / 12,285,816 bytes.

Small string concatenations with suffixes of at most four units expose existing
8-byte GC alignment padding as spare capacity (up to seven narrow or three wide
units). Ownership transfers through the existing append path; larger suffixes
keep exact allocation. No cache, root or ABI is added. At 64 units, a builder
performs 71/73 allocations (strings on/off), versus 126/128 for fresh storage.
10,000-builder instruction counts fall 18% at 8 units, 22–25% at 32, 24–26% at
64, and 14–15% at 128. The first unconditional version slowed Splay 0.71%; the
guard reduces that to 0.17% while retaining these builder wins. Across 112
narrow/wide length cases, a retained builder uses no more live GC bytes than
an exact-sized string. Ordinary one-shot concatenations retain their old
physical storage size. The growth traffic benefit is separate from RSS.

Odd capacities in create_object_literal now expose one existing 4-byte slot of
GC padding. The <=6-field fast creator stays exact because it derives logical
count from array length. For a seven-field literal plus an eighth property,
backing allocations fall 2 -> 1; retained Object+values storage 120 -> 96 bytes.
10,000 held objects: 56,344 -> 46,344 dynamic allocations (-17.75%, startup
included), live bytes 1,482,760 -> 1,242,760 (-240,000). In 200,000-object runs,
ready runtime/units, three alternating counts on CPU 29: 0.998449 -> 0.860602G
instructions (-13.8%); least RSS 53.2 -> 44.1 MiB; faults 10,509 -> 7,501.
100,000 short-lived 7/9-field constructors plus append improve 7.48%/7.19%;
without append they cost 0.46%/0.40% more. Three-field fast literals are flat.
This establishes a memory win for this allocation pattern, not the page.
Object regressions cover getters, deletion/order, freezing and 65-key dictionary
fallback in both variants; both additional four-case tier 0 selections pass.

469 library tests pass, zero failures, 22 ignored. Six whole-module JS cases
pass across default/unoptimized variants, covering aliases, forks, width changes,
ropes and the 64-unit boundary. Both filtered tier 0 corpora pass six cases:
encode-checked threshold 2 and independently linked threshold inf. Three string unit tests pass. The new test checks lengths 0–16, every unit
position and ASCII/Latin-1/wide/surrogate values at the final memory boundary,
in both configurations. The encode-checked threshold-2 CLI regression passes.
No Test262 was run.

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

The initial merge was explicitly requested to resolve docs/runtime-perf.md;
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
97.0720G instructions. No resident-memory win was established for that earlier batch.
Prior validation: 466 library tests pass, both compiler variants for focused
JS regressions and two eight-case tier 0 selections pass. Prior release Zoo
scores versus main: geomean +9.83%, worst RegExp -4.99% and DeltaBlue -4.67%.
Those main comparisons include inherited numbers-lane work.

## Remaining costs

fs_string_write is still the largest own-family helper (~1.2G sampled matrix
instructions). Linear-memory UTF-16 to GC-array stores pay per-unit bounds
and heap-address checks. An earlier unroll lost 1–3% on short copies; Wasmtime
GC code generation remains a separate follow-up, with no Wasmtime edit here.
The fast <=6-field creator still derives size from array length; padding that
path requires separating logical count, a follow-up outside this bounded change.
Inline two-field object values could avoid a 24-byte backing array per tree
node (~1.64 GB traffic in binarytrees18); this needs a joint access/layout design.
RSS/fault gaps to QuickJS remain; these helper wins do not achieve the overnight
goal by themselves. Full prior release/memory evidence is in runtime-perf.md.
