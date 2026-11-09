# Runtime allocation and shapes lane

## Current batch

| Commit | Change |
| --- | --- |
| bc073142 | Scan literal widths four UTF-16 units at a time. |
| b5b6215f | Reuse physical GC padding in short string appends. |
| 31e3a34e | Reuse the padded reference slot in odd literal backings. |

Measurements below are at 31e3a34e, before integration merge e7474d2c.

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
release warm page/startup instructions are flat. Cold timing results follow below.
The batch grows raw runtime Wasm 200 bytes (1,568,863 -> 1,569,063); native text and
serialized cwasm stay 8,609,792 / 12,285,816 bytes.

Small string concatenations with suffixes of at most four units expose existing
8-byte GC alignment padding as spare capacity (up to seven narrow or three wide
units). Ownership transfers through the existing append path; larger suffixes
keep exact allocation. No cache, root or ABI is added. At 64 units, a builder
performs 71/73 allocations (strings on/off), versus 126/128 for fresh storage.
10,000 builders: 1,286,556 -> 736,556 allocations (-42.75%), live bytes unchanged.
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

469 library tests pass, zero failures, 22 ignored. After the integration merge,
20 whole-module JS variants and 18 Rust string tests pass; both encode-checked
threshold-2 and independent-inf selections pass ten cases. Three string unit tests pass. The new test checks lengths 0–16, every unit
position and ASCII/Latin-1/wide/surrogate values at the final memory boundary,
in both configurations. The encode-checked threshold-2 CLI regression passes.
Updated regex/encoding assertions pass both variants too. No Test262 was run.

## Reproduction and scope

`scripts/runtime-loop.sh` builds through agent-cargo, emits native inspection
artifacts, primes each binary's runtime and units untimed, and measures 20
fixed-work cases concurrently on CPUs 20–29. Process instructions are exact;
helper self-instructions are sampling estimates. Calls/instructions per call
remain unavailable. The supplied main CLI is snapshotted by SHA256, currently
7093ff1356d68339 (the probe path can change between sessions).
Isolated baseline is the initial merged lane without our three new changes:
`target/runtime-loop-work/alloc-literal-uncached/`; width scan: `alloc-memory-kind/`.
Runtime and all 20 shared unit Wasm/native code artifacts match release exactly.
All three edited helper bodies are retained verbatim by e7474d2c.
Code inspection is read-only. Initial `alloc-session-before/`
accidentally included the cache prototype: artifact inspection caught this;
its numbers are excluded. All scratch remains in this worktree's target/.

b99bef1f resolves the initial requested merge; e7474d2c follows the integrator
note requiring trunk before landing. Only docs/runtime-perf.md conflicted.
Post-merge checks pass. No stashes or pushes.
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

## Previous allocation work

599e1fdb reuses a matching compact shape child (binarytrees18 -8.75% instructions).
b4af7a75 uses bulk matching-width copies; c09c0072 fixes the allocation census.
6d776587 fits four compact properties in the initial backing; 1ccdec2e skips
empty copies. Four-field objects retain 80 rather than 88 bytes. Historical
release/memory evidence and the current profile matrix are in runtime-perf.md.

## Release measurements

On the frozen main CLI 7093ff1356d68339 comparison, release Splay improves
4.015661 -> 3.961667G instructions (-1.345%); warm page 343.447 -> 343.100M
(-0.101%); startup 26.072 -> 26.082M (+0.040%). Source-cold page RSS is flat:
63.8 -> 63.7 MiB, faults 11,401 -> 11,420; private 61.79 -> 61.84 MiB (2ms samples).
Ordinary warm print(0): 26.227 -> 26.223M instructions; faults 1,086 -> 1,109;
least RSS 21.1 -> 21.5 MiB, below the stated 3 MiB noise threshold.
Bowser preparation vs supplied main probe c22e9c6c (three counts): base
0.933408 -> 0.933827G; TS 1.351371 -> 1.352001G, both within 0.05%.

QuickJS head-to-head, runtime primed, source-cold, three instruction counts on
CPU 28: base 0.9341/1.6178G (F/Q), page 1.1500/1.6594G. Page RSS 65.0/35.0
MiB and faults 11,371/8,677. A separate seven-run locked CPU-15 measurement
reports page 0.242/0.208 s, base 0.201/0.203 s, TS 0.324/0.323 s. Host is
shared; wall results remain secondary. Ferroscript still loses RSS/faults and
some wall comparisons. The broad overnight goal is not achieved by this batch.

Zoo: all 17 three-run medians complete, geomean +0.97%; initial worst Box2D
-29.48%. Seven-run repeats reverse Box2D (+36.63%) and RegExp (+4.47%), but
Richards remains lower (-55.89%); its same-binary scores vary over 6x. Wall
scores do not establish the 5% gate. No budget exception is requested.
Locked cold-page serial medians: main/candidate 0.201/0.220 s; alternating
repeat 0.364/0.188 s with essentially flat instructions. Wall delta is unresolved.
Repeats used the existing CPU-14 lease after its timed child finished.
Full scores/protocol are in runtime-perf.md.

## Remaining costs

fs_string_write is still the largest own-family helper (~1.2G sampled matrix
instructions). Linear-memory UTF-16 to GC-array stores pay per-unit bounds
and heap-address checks. An earlier unroll lost 1–3% on short copies; Wasmtime
GC code generation remains a separate follow-up, with no Wasmtime edit here.
Next: extend the bounded literal creator beyond six fields with a separate
logical count, and profile its fixed six-key hash/comparison work for two-field
literals. Keep the fast <=6-field creator exact until count and capacity separate.
Inline two-field object values could avoid a 24-byte backing array per tree
node (~1.64 GB traffic in binarytrees18); this needs a joint access/layout design.
RSS/fault gaps to QuickJS remain; these helper wins do not achieve the overnight
goal by themselves. Full prior release/memory evidence is in runtime-perf.md.
