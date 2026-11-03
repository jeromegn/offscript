# Garbage collector: mark-compact, then generational

Lane: gc-generational. Status: step 1 (a mark-compact collector) is
implemented behind a switch, `FERROSCRIPT_GC=mark-compact` or
`Config::collector(Collector::MarkCompact)`; the default stays the copying
collector. This note is the design for the later steps, with the evidence for
their order. Measured on release builds (`scripts/cargo.sh build --release`)
of branch `agent/gc-generational` (base `741bf41b`), cached runs.

## What has to change

docs/memory-gc-survey.md measured Wasmtime 50's semi-space copying
collector, the only one Ferroscript ran:

- **Peaks are the GC heap.** Two semi-spaces, each grown to three times the
  live set, make the heap 4.3 to 6.1 times the peak live set (splay 584 MiB
  for 96 MB live; acorn 172, esprima 235, babel-parser 219, typescript 297).
  Non-heap memory is 3 to 10 MiB, and a copying heap has no fragmentation.
- **Collections re-copy old objects.** For the Zoo, application workloads and
  box2d, 88 to 99% of collection work copies objects that survived before (the
  runtime's start-up set and long-lived data); a 1 MiB nursery would remove 80
  to 100% of it. The parsers keep 40 to 50% of what they allocate and splay
  78%, so a nursery does nothing for them or for any peak.
- Wasmtime's DRC collector is not an option: no cycle collection, 2 to 6
  times the instructions.

The user's priorities are peak memory (Bowser runs one store per page), then
time spent collecting. Peak memory needs an old space without a copy reserve;
collection time needs a nursery, which needs a write barrier. The two are
independent, so the old space comes first: it is what moves the peaks, it
needs no change to compiled code, and the generational step builds on it.

## Design

### Old space: sliding mark-compact (step 1, implemented)

`vendor/wasmtime/src/runtime/vm/gc/enabled/mark_compact.rs`. The heap is one
space; objects are bump-allocated from `ALIGN` up to the capacity exactly as
in the copying collector's active semi-space. The object layout
(`wasmtime_environ::copying`: 12-byte header, 8-byte alignment), the
JIT-visible allocation state (`VMCopyingHeapData`'s bump pointer and limit) and
therefore Cranelift's code are the copying collector's; `Collector::MarkCompact`
compiles with the copying `GcCompiler`. A collection:

1. **Marks** from the roots, depth first with an explicit stack, into a side
   bitmap with one bit per 8-byte granule; it sets the bits of every granule of
   a live object. Objects without references (Number boxes, strings' bytes,
   scalar arrays, `externref`s) are marked and never pushed.
2. **Computes new addresses**: for each 64-granule (512-byte) block, a prefix
   sum of the bitmap's population counts gives where the block's first live
   granule moves. An object's new address is its block's entry plus the live
   granules before it in the block: two loads and a `popcnt`, without touching
   the heap. (Baseline x86-64 has no `popcnt`; the passes that need it are
   compiled twice and pick the `popcnt` copy at run time, which removed a
   12-instruction software count per reference.)
3. **Updates the roots and the `externref` list**, freeing the host data of
   dead `externref`s (weak collections and finalization, below).
4. **Slides**: walks the live objects in address order (the next set bit), updates
   each one's references in place and moves it down to the end of the previous
   one. New addresses never exceed old ones, so everything above the current
   object is intact. References into the *dense prefix* (the live granules from
   the start of the heap without a gap: the runtime's start-up set and other
   old data that sank to the bottom) keep their value and are not rewritten;
   objects there do not move.

The side tables are 1/64 (bitmap) and 1/128 (block table) of the allocated
bytes, kept between collections (splay: 6.9 MiB beside a 292 MiB heap); the
mark stack is released after a collection if it held more than 64 Ki entries.
Every heap access is bounds-checked once per object: an object's extent is
validated against the collected range, and its fields are then read without
further checks. Sizes, offsets and references read from the heap are
validated before use, so a corrupt heap fails a collection with a
`WasmtimeBug` error, as with the copying collector.

**Alternatives.** Immix-style mark-region (lines and blocks, opportunistic
evacuation) collects without a compaction pass, but leaves holes that the
compiled bump allocator would have to skip (a limit per hole), and its
fragmentation and evacuation reserve raise exactly the peaks this step is
for. Mark-sweep with size classes needs free-list allocation, which is a host
call or a much larger inline sequence in compiled code (DRC's allocation was
part of its 2 to 6 times the instructions), and it fragments. Sliding
compaction keeps allocation a bump, allocation order (locality) and a dense
heap; its cost is a second pass over the live data. With a nursery (step 2)
the old space is collected rarely, so that cost matters less; if major pauses
become the problem, mark-region is the alternative for the old space then.

### Nursery (step 2)

A fixed region at the start of the heap, `[ALIGN, N)` with N a power of two
(1 MiB by default, configurable; 512 KiB is worth measuring for pages), and
the old space from N up, growing at the end as the heap grows. Compiled code
bump-allocates in the nursery with the same inline sequence (the limit is the
nursery's end). When it is full, the allocation's slow path runs a **minor
collection**: survivors are copied Cheney-style to the old space's bump
pointer (the copying collector's scan loop, with the old space's tail as the
to-space), from the roots and the remembered set; then the nursery is empty.
Everything that survives one minor collection is promoted (no aging): the
survey's estimate assumed exactly this, and with a 1 MiB nursery survival is
0.1 to 11% on the Zoo and application workloads. A **major collection** is a
minor one followed by the mark-compact collection of the old space (step 1,
with N as its base). Objects too large for the nursery (a fraction of it, to be
tuned) are allocated directly in the old space by the host slow path.

Because N is fixed for the heap's life, it can be a compile-time constant in
the barrier, and a reference is young exactly when its index is below N.

### Write barrier and remembered set

Measured: every store of a reference into a GC object that compiled code
executes (`struct.set`, `array.set` and the element stores of `array.fill`
and of `array.copy`'s short-copy loop; its `memmove` copies, which would mark
a card range each, are not counted), counted by an instrumented build (a
throwaway patch to the translator's `write_field_at_addr`, not kept), with
the mark-compact collector so that "young" means allocated since the last
collection. Whole cached runs; instructions from the copying collector's runs:

| Workload | Instructions G | Reference stores M | Per 1,000 instructions | Into objects allocated since the last collection | Old to young M | +3 instructions per store | +6 per store |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| zoo-richards | 13.17 | 15.3 | 1.16 | 99% | 0.03 | 0.35% | 0.70% |
| zoo-deltablue | 16.75 | 8.8 | 0.53 | 96% | 0.02 | 0.16% | 0.32% |
| zoo-crypto | 8.75 | 2.5 | 0.29 | 98% | 0.00 | 0.09% | 0.17% |
| zoo-raytrace | 14.77 | 28.4 | 1.92 | 95% | 0.00 | 0.58% | 1.15% |
| zoo-navier-stokes | 11.46 | 0.0 | 0.00 | | 0.00 | 0.00% | 0.00% |
| zoo-splay | 18.62 | 48.0 | 2.58 | 88% | 1.20 | 0.77% | 1.55% |
| app-json | 77.65 | 150.0 | 1.93 | 91% | 5.19 | 0.58% | 1.16% |
| app-generators | 65.99 | 217.0 | 3.29 | 96% | 6.57 | 0.99% | 1.97% |
| tooling-acorn | 17.90 | 23.2 | 1.29 | 84% | 2.06 | 0.39% | 0.78% |
| tooling-babel-parser | 17.42 | 23.3 | 1.34 | 88% | 1.44 | 0.40% | 0.80% |
| tooling-esprima | 20.83 | 22.5 | 1.08 | 88% | 0.84 | 0.32% | 0.65% |
| octane-typescript | 19.59 | 22.1 | 1.13 | 61% | 3.80 | 0.34% | 0.68% |
| page-youtube-base | 0.25 | 0.2 | 0.65 | 100% | 0.00 | 0.19% | 0.39% |

The runtime plus a one-line unit has 6,874 reference-store sites in compiled
code. A 1 MiB nursery is smaller than the heaps above, so with it fewer stores
hit young objects and more are old-to-young; the shares are an upper bound.

**Card marking** with 512-byte cards and an unconditional byte store
(`card_table[dst >> 9] = 1`, where `dst` is the stored slot's heap index): a
shift and a store, plus the table's base when it is not already in a register
(from `VMCopyingHeapData`, read once per function where no call intervenes):
three instructions, no branch, 0.1 to 1.0% more instructions on the
workloads above, and about 14 bytes per site (some 100 KB, 1.2% of the
runtime's 7.9 MiB of code; the Wasm output does not change). It marks cards of
nursery objects too, which minor collections simply clear.

**A filtering barrier with a sequential store buffer** (record the slot only
when the destination is old and the value is young: `dst >= N`, `val < N`,
`val` not null and not `i31`) costs five or six instructions with two
branches on every store (0.2 to 2.0%), and the slow path is rare (0 to 3% of
stores); it gives exact slots, but needs an overflow path into the host and
duplicate filtering.

Card marking is cheaper per store and simpler in compiled code, so the
design uses it. Its cost moves to minor collections, which scan dirty cards
of the old space: finding objects in a card needs the first object start per
card, which the old space maintains cheaply because it is only ever appended
to (promotion) or rebuilt in address order (the slide), both by the
collector. Expected benefit, from the survey: collection is 10% of app-json's
cycles and 8% of app-generators', and the nursery removes 80 to 100% of the
work for the Zoo and application workloads; the barrier costs about a tenth of
that.

Other stores: `table.set` and `global.set` need no barrier (tables and
globals are roots, scanned at every minor collection; about 1,000 to 1,500
non-stack roots per collection on these workloads, and 16 to 305 stack roots).
`array.copy` between reference arrays, which runs as `memmove` for the
copying, null and mark-compact collectors, marks the destination's cards once
per copy. Allocation-time initialization (`struct.new`, `array.new`) needs no
barrier for nursery objects; the host marks every card of an object it
allocates directly in the old space. Host writes into GC objects go through
`GcHeap::write_gc_ref`, the existing hook (DRC uses it for reference counts),
which marks the card.

### Roots

Unchanged in kind from the copying collector, which already moves objects:
Wasm stack maps from Cranelift, `Rooted`/`OwnedRooted` host roots, globals and
tables holding GC references, and the store's pending exception
(`GcRootsList`). Linear memory holds no GC references: large ArrayBuffers
(docs/memory.md) are tracked by `externref` sentinels in the GC heap, not the
other way round. The mark-compact collector visits the roots twice (mark, then
update), through the new `GcRootsIter::rewind`. A minor collection reads the
same roots plus the dirty cards.

### Weak references and finalization

WeakMap, WeakSet and FinalizationRegistry (`ferroscript:weak`,
docs/host-contract.md) rely on one thing from the collector: when an
`externref` becomes unreachable its host data is dropped, and the host queues
the sentinel's id. The copying collector found them by walking the old
semi-space's intrusive list; the mark-compact collector walks the same list
after marking, frees the unmarked ones and relinks the live ones with their new
addresses. `WeakRef` holds its target strongly, so it needs nothing. With a
nursery, young `externref`s go on a list of their own: a minor collection frees
the dead ones and moves the survivors to the old list; a dead old one is found
at the next major collection, which the specification allows (no timing is
promised).

### GC arrays, `i31`, `externref`, `anyref`

Arrays move like any object; ones larger than 64 bytes move with `memmove`,
the rest in 16-byte chunks. An array of references larger than a card gets
its cards marked by slot, so a minor collection scans only the dirty part.
`i31ref`s are tagged values, never followed (a set low bit), and the card
barrier does not look at the value. `externref`s are host-allocated objects in
the GC heap with no references of their own; `any.convert_extern` and
`extern.convert_any` do not allocate. Nothing in Ferroscript's runtime depends on
addresses (hash codes are not addresses), so moving remains invisible.

### Pauses

Collections are stop-the-world, as before. Mark-compact pauses are about the
copying collector's (longest pauses below: splay 135 against 222 ms, esprima
77 against 100, babel-parser 72 against 64; wall times on a loaded host). A
minor collection's pause will be the survivors of 1 MiB (at most a few hundred
KB at 6 instructions per byte, well under a millisecond) plus the roots and the
dirty cards. Major collections keep the full-heap pause; incremental marking
would need a snapshot barrier on every reference store and is not planned.

### Heap sizing

Wasmtime's growth heuristics work on "capacity required for the live set":
twice the live set for the copying collector, the live set itself here. With
Ferroscript's growth target (`GC_HEAP_GROWTH_TARGET_PERCENT`, 33%) a
mark-compact heap grows to three times its live set, half a copying heap,
with the same allocation between collections. A mark-compact collection does
more work per live byte, so `configure_gc_heap` lets it grow earlier, at 40%
utilization (`MARK_COMPACT_TARGET_UTILIZATION_PERCENT`) instead of 50%:
app-generators' 1.9 MB live set otherwise stayed in a 4 MiB heap and collected
every 2 MiB (13.1% more instructions than copying at 50%, 4.0% at 40%, heap
5.4 against 11.5 MiB); the other workloads did not change. `GcHeapPolicy`'s
ratios (the live-set policy, `configure_gc_heap_policy`) multiply the same
"required" capacity, so with mark-compact a ratio of 300% makes the heap three
times the live set instead of six, and a cap holds twice the live data. With a
nursery, the old space keeps this policy and the nursery is a fixed extra.

### Compiled-artifact compatibility

The mark-compact collector compiles exactly the copying collector's code, but
it is its own `Collector` in the engine's tunables, so a module compiled for one
is refused by an engine using the other ("module was compiled for the copying
collector but the host is configured to use the mark-compact collector") and
`Engine::precompile_compatibility_hash` differs, which keys Ferroscript's
native-code cache and Bowser's. The serialization `VERSION` byte only tracks
the object layout, which is unchanged. Step 2 changes compiled code (the
barrier, a card-table base in the JIT-visible heap data) and will be another
`Collector` variant, so the same checks separate it; `VERSION` changes only
if the object layout does.

### Selecting the collector

- **Ferroscript.** `runtime_config()` (the CLI, the test harnesses, Test262)
  selects the copying collector unless `FERROSCRIPT_GC=mark-compact`
  (`collector_from_environment`); `configure_gc_heap` applies the 40%
  threshold when the store's engine uses mark-compact.
- **Bowser** (`src/wasm_compiler.rs`, `config()`): replace
  `.collector(wasmtime::Collector::Copying)` with
  `.collector(wasmtime::Collector::MarkCompact)`. Its `configure_gc_heap_policy`
  call (large ratio 200%, cap 512 MiB) keeps working with the new meaning: the
  heap becomes two to three times the live set, and the 512 MiB cap admits
  about twice the live set it did (the comment there about 128 MiB of live
  objects no longer applies). Its caches are namespaced by the pinned revision,
  and the collector check refuses artifacts of the other collector anyway.

## Step 1 results

Release build at the branch head, the same binary with each collector
(`FERROSCRIPT_GC`), CLI defaults (4 MiB initial heap), the benchmark scripts as
`scripts/bench.py` assembles them with their scoreboard iteration counts.
`bench/memory/run.py` (cached runs: peak RSS from `wait4`, anonymous memory
after the run, GC heap capacity, user-space instructions of the whole run)
and `FERROSCRIPT_TIMINGS=1` runs (collections, longest pause), copying →
mark-compact:

| Workload | Peak RSS MiB | Anonymous after MiB | GC heap MiB | Instructions G | Collections | Longest pause ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| zoo-richards | 29.8 → 29.2 | 7.5 → 7.6 | 4.0 → 4.0 | 13.173 → 13.156 (-0.1%) | 18 → 8 | 0.4 → 0.5 |
| zoo-deltablue | 29.8 → 29.9 | 7.6 → 7.7 | 4.0 → 4.0 | 16.753 → 16.685 (-0.4%) | 57 → 25 | 3.1 → 0.8 |
| zoo-crypto | 29.9 → 30.0 | 7.7 → 7.8 | 4.0 → 4.0 | 8.751 → 8.641 (-1.3%) | 97 → 44 | 0.5 → 0.8 |
| zoo-raytrace | 29.1 → 28.4 | 7.6 → 7.7 | 4.0 → 4.0 | 14.774 → 14.520 (-1.7%) | 246 → 113 | 1.6 → 0.7 |
| zoo-navier-stokes | 30.2 → 27.9 | 9.9 → 7.6 | 6.4 → 4.0 | 11.463 → 11.423 (-0.3%) | 164 → 118 | 1.5 → 0.9 |
| zoo-splay | 607.3 → 324.1 | 587.1 → 304.4 | 583.6 → 291.8 | 18.618 → 19.186 (+3.1%) | 13 → 8 | 221.7 → 135.2 |
| app-json | 167.8 → 98.4 | 147.5 → 77.6 | 143.9 → 72.1 | 77.650 → 79.459 (+2.3%) | 81 → 74 | 43.8 → 25.7 |
| app-generators | 36.4 → 30.4 | 15.0 → 9.2 | 11.5 → 5.4 | 65.991 → 68.622 (+4.0%) | 1,059 → 1,111 | 5.2 → 3.9 |
| tooling-acorn | 201.4 → 134.7 | 178.1 → 111.6 | 171.8 → 101.6 | 17.900 → 18.264 (+2.0%) | 12 → 9 | 71.1 → 61.9 |
| tooling-babel-parser | 190.4 → 131.0 | 165.5 → 105.9 | 218.9 → 95.8 | 17.416 → 18.054 (+3.7%) | 13 → 9 | 64.2 → 72.1 |
| tooling-esprima | 263.7 → 138.3 | 240.4 → 115.5 | 234.9 → 106.1 | 20.832 → 21.446 (+2.9%) | 13 → 10 | 100.3 → 77.0 |
| octane-typescript | 212.9 → 158.1 | 184.4 → 129.0 | 297.3 → 115.2 | 19.590 → 19.738 (+0.8%) | 12 → 8 | 66.0 → 53.6 |
| page-youtube-base | 62.4 → 67.0 | 19.8 → 19.7 | 11.1 → 4.0 | 0.252 → 0.226 (-10.3%) | 2 → 0 | 3.2 → 0.0 |

- **Peaks.** Every program whose heap grows peaks 26 to 48% lower (splay
  -283 MiB, esprima -125, app-json -69, acorn -67, babel-parser -59,
  typescript -55). Programs that stay in the initial heap peak the same, at the
  21 to 23 MiB floor plus 4 MiB; they now get a 4 MiB space instead of two of 2
  MiB, so they collect about half as often. YouTube's anonymous memory is the
  same (its peak differs in file-backed pages). Side tables add 1 to 9 MiB to
  the "other anonymous" memory of the large heaps (included above).
- **Instructions.** The Zoo programs with small heaps run 0.1 to 1.7% fewer
  instructions (fewer collections); YouTube's top level 10% fewer (no
  collection instead of two and a growth). Programs that collect a large live
  set run 0.8 to 4.0% more: a mark-compact collection costs about twice a
  copying one per live byte in instructions (splay: about 590 M instructions
  per collection against 306 M), and the collections happen about as often.
- **Collector time** (wall, a loaded host, indicative only): lower for every
  large heap (splay 525 against 991 ms, esprima 255 against 361, acorn 241
  against 349, app-json 688 against 703), except babel-parser (306 against 235)
  and app-generators (1,095 against 665). Half the memory is touched, so the
  extra instructions cost less than they count.
- Before the optimizations here (inline `popcnt`, bounds checks once per
  object, a running destination instead of a forwarding lookup per object, the
  dense prefix), splay was +9.6% and app-generators +21.8% (at 50%).

The performance gate's own metric (fixed-iteration Zoo drivers, 8 MiB heap,
iterations minus setup) on the same binary, copying → mark-compact
(`bench/gc/run.py --zoo`, millions of instructions): raytrace 1,802.5 →
1,791.7, richards 1,101.0 → 1,101.0, navier-stokes 2,318.5 → 2,299.2,
deltablue 1,412.1 → 1,411.7, splay 1,205.3 → 1,205.3 (heap 526 → 258 MiB; its
collections all fall in setup), crypto 1,322.7 → 1,316.8.

### Checks

- The merge gate's test set (`--lib --test js_regressions --test pipeline
  --test retained --test buffers --test modules --test cli --test benchmark`,
  `FERROSCRIPT_JS_VARIANTS=default,unoptimized`) passes with
  `FERROSCRIPT_GC=mark-compact` and with the default: 526 `js_regressions`
  runs each, including the new `tests/js/gc-compaction.js` (survivors
  interleaved with garbage, reference arrays spanning bitmap words, cycles,
  Map and WeakMap keys, a WeakRef, strings across collections).
- `host::mark_compact_collector` (a library test, always on the mark-compact
  collector): a Wasm module builds lists and arrays among garbage of every
  size, collects, and checks contents and identity; a dropped `externref`'s
  host data is freed and a global's kept.
- Test262, both collectors, the stratified sample (559 variants) and
  built-ins/{WeakRef, FinalizationRegistry, WeakMap, WeakSet, ArrayBuffer}
  (987 variants), in the shipping configuration and without the optional
  passes: every variant passes in all eight runs.
- `scripts/perf-gate.py` (release builds, CPUs 18 and 19, one timed run)
  against the base `741bf41b`. Default (copying) collector: every Zoo
  workload's instructions within 0.0%, compile instructions -0.0% to -0.1%,
  outputs unchanged, `string-append.scaling` 4.02; the first run failed
  `richards.score` (-16.5%, one timed run with the instructions unchanged),
  the rerun passed (+1.3%). With `FERROSCRIPT_GC=mark-compact` (through a shell
  wrapper, which adds 8.4 M instructions to every compile): passes, with
  instructions raytrace -0.7%, navier-stokes -0.9%, crypto -0.5%, deltablue,
  richards and splay 0.0%.
- `scripts/agents.py check --path .` passes.

## Order of the next steps

1. **Flip the default** to mark-compact for Ferroscript's stores and Bowser,
   once the user agrees: peaks fall 26 to 48% wherever the heap grows, the
   gate's Zoo metric is unchanged or better, and whole runs with large live
   sets cost 0.8 to 4.0% more instructions until step 2.
2. **Nursery with card marking** (above): a 1 MiB nursery at the start of the
   heap, a new `Collector` variant whose compiled code marks cards (a shift
   and a byte store per reference store into an object; `array.copy` marks a
   range), minor collections that promote into the mark-compact old space,
   and a card-start table maintained by promotion and the slide. Expected:
   80 to 100% less collection work for the Zoo, application and box2d
   workloads (collection was 8 to 10% of app-json's and app-generators'
   cycles), the cost of re-tracing the start-up set gone from every
   collection, small heaps cheap enough for pages; barrier cost 0.1 to 1.0%.
   It is also what recovers this step's extra instructions on app-generators
   (whose old objects are re-traced 1,111 times).
3. **Pretenuring of large objects** into the old space, and measuring the
   nursery size for pages (512 KiB against 1 MiB).
4. Only if major pauses matter: mark-region (Immix-style) old-space
   collections that skip the slide when fragmentation is low, or incremental
   marking with a snapshot barrier.

## Remaining costs

- A mark-compact collection does about twice the instructions of a copying
  collection of the same live set (two passes; the forwarding lookups); the
  nursery is what removes most collections of old data.
- The side tables (2.3% of the allocated bytes) stay allocated between
  collections; freeing them would trade page faults at every collection for
  that memory.
- The heap never shrinks; `reclaim_gc_heap_pages` discards the free tail above
  the live objects (one range instead of two semi-spaces).
- The vendored crates' patches were stale before this branch (wasmtime's
  `engine.rs`, `runtime/code.rs` and `runtime/vm/instance.rs` hashes;
  `lib.rs`, `runtime/type_registry.rs` and three Cranelift files were not in
  the patches at all); they are regenerated from the pristine crates and
  verified to reproduce the vendored trees.
