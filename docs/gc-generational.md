# Garbage collector: mark-compact, then generational

Lane: gc-generational. Status: step 1 (a mark-compact collector), step 2 (a
nursery with card marking over it, the generational collector) and step 3
(tuning) are implemented, and the generational collector is the default
(`runtime_config()`, the CLI, the embedding defaults). The copying and
mark-compact collectors stay selectable: `FERROSCRIPT_GC=copying` or
`FERROSCRIPT_GC=mark-compact`, or `Config::collector(Collector::Copying)` or
`Collector::MarkCompact`. This note is the design, with the evidence for the
order of the steps and the measurements of each. Measured on release builds (`scripts/cargo.sh build
--release`) of branch `agent/gc-generational` (step 1 on base `741bf41b`,
step 2 on trunk `ea04b147`), cached runs.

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

### Nursery (step 2, implemented)

`Collector::Generational` is the mark-compact heap with a nursery (the same
file, `MarkCompactHeap` with a `Nursery`). The nursery is the top of the heap,
`start .. capacity`: 4 MiB, or a quarter of a smaller heap (4 MiB in the CLI's
16 MiB `run` heap, 1 MiB at 4 MiB, 256 KiB in Bowser's 1 MiB one). The old space is `ALIGN ..
old_end` below it, dense, allocated in address order. Compiled code
bump-allocates in the nursery with the copying collector's inline sequence (its
limit is the capacity). When the nursery is full, the allocation's slow path
collects:

- **A minor collection** when the old space has room for every nursery object
  (and no full collection is due, below): survivors are copied Cheney-style to
  `old_end` from the roots, the old space's marked cards and the promoted
  objects themselves, leaving forwarding references in the nursery as the
  copying collector does. Everything that survives is promoted (no aging).
  Then the nursery is empty again at the top of the heap.
- **A full collection** otherwise: the mark-compact collection of the whole
  heap (step 1), which slides the nursery's survivors down after the old
  objects; it rebuilds the card start map as it moves objects and clears every
  card.

The nursery sits at the top so that the old space can start at `ALIGN`, like
mark-compact's, and grow in place; when the heap grows, an empty nursery moves
to the new top, and one that still holds objects extends to it until the next
collection (a grown heap needs no collection first). Allocations of more than
a quarter of the nursery go to the old space directly, with their cards
marked (compiled code initializes new objects without a barrier), or to the
nursery when the old space has no room. Barrier-free code is unchanged in
kind: the barrier only exists for the generational collector, which is its own
`Collector` in the tunables.

Measured choices (instructions of whole runs against the copying collector,
cached, release):

| Workload | Mark-compact | Nursery 1 MiB | 4 MiB | 1 MiB, limit 30% | 4 MiB, limit 60% (chosen) |
| --- | ---: | ---: | ---: | ---: | ---: |
| zoo-splay | +2.9% | +21.7% | +17.8% | +5.7% | +6.1% |
| app-json | +2.3% | +1.7% | +0.7% | -0.4% | +0.7% |
| app-generators | +4.1% | -9.0% | -9.1% | -8.9% | -9.1% |
| tooling-acorn | +2.0% | +5.0% | +1.7% | +2.9% | +1.7% |
| tooling-esprima | +2.9% | -0.0% | +0.4% | +3.3% | +0.4% |
| tooling-babel-parser | +3.6% | +2.8% | +0.3% | +2.7% | +0.3% |
| octane-typescript | +0.7% | +1.5% | +0.2% | +0.8% | +0.2% |

- **Nursery size.** 4 MiB promotes less of what the parsers, app-json and
  typescript allocate than 1 MiB, for fewer, cheaper minor collections. Small
  programs never see it: a 4 MiB heap's nursery is 1 MiB.
- **A survival limit.** Splay keeps 78% of what each nursery allocates
  (docs/memory-gc-survey.md): copying it on promotion is wasted work, and the
  old space still fills as fast. When the minor collections since the last
  full one (at least four) have promoted more than 60% of what they collected,
  the nursery becomes all the free space until the next full collection, so
  collections are mark-compact's; the next cycles stay that way, and the
  nursery is measured again every fourth full collection. 30% would also stop
  the nursery for the parsers (30 to 46% at 1 MiB), which do better with it at
  4 MiB.
- Two costs found on the way: every collection built the public type of each
  of the runtime's ~1,000 globals to find the ones with GC references
  (`Global::trace_root`, about 400,000 instructions a collection; it now reads
  the module's Wasm type, for every collector), and a collection before every
  growth while the nursery held objects (3 of splay's extra full collections).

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
collector uses it. Its cost moves to minor collections, which scan dirty cards
of the old space: finding objects in a card needs the first object start per
card, which the old space maintains cheaply because it is only ever appended
to (promotion, large objects) or rebuilt in address order (the slide), both by
the collector.

**As built** (`gc::emit_card_mark` in the vendored translator): after every
reference store into a GC object, `card_table_biased[slot address >> 9] = 1`;
the table is an 8 MiB anonymous mapping per heap that covers the 32-bit index
space (only touched pages are resident: 1/512 of the heap, 0.6 MiB for
splay's 292 MiB), so no bounds check is needed, and `VMCopyingHeapData`
holds its address biased by the heap's base (step 3). The stores have their own alias
region. **Measured cost**: on the gate's Zoo drivers, where richards and
deltablue barely collect, the generational collector runs 0.70% (richards) and
0.32% (deltablue) more instructions than mark-compact, about 5 instructions
per reference store (the counts above, scaled to the drivers' iterations), and
splay's whole run spends about 230 M more instructions in compiled code (48 M
stores). The runtime's native code grows by about 1.2%; the Wasm output does
not change.

Other stores: `table.set` and `global.set` need no barrier (tables and
globals are roots, scanned at every minor collection; about 1,000 to 1,500
non-stack roots per collection on these workloads, and 16 to 305 stack roots).
`array.copy` between reference arrays runs as `memmove` and then marks the
destination's cards in a loop (`gc::emit_card_range_mark`; usually one to
three cards). Allocation-time initialization (`struct.new`, `array.new`) needs
no barrier for nursery objects; the host marks every card of an object it
allocates directly in the old space. Host writes into GC objects
(`GcRef::write_val`, under `StructRef::set_field`, `ArrayRef::set` and the
element-segment libcalls) call the new `GcHeap::reference_stored` hook, which
marks the card: `write_gc_ref` itself only sees a copy of the slot. A minor
collection reads the card table eight cards at a time, clears what it scans
and the nursery's cards (stores into young objects mark them too).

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
nursery, young `externref`s go on a list of their own, and a minor collection
promotes all of them, reachable or not, to the old list: sentinel deaths are
found by full collections only. That keeps the runtime's guarantee that one
collection reports every sentinel that died since the last (in registration
order: `tests/js/finalization-registry-pressure.js` failed when minor
collections reported the young deaths early). Full collections therefore run,
once sentinels were promoted, after 16 minor collections (or one per nursery's
worth of the live set, if more) or 4,096 promoted sentinels (or one per 256
live bytes, if more), so the cost stays proportional to allocation. A dead
weak collection's slot in the runtime's weak tables waits for that
(`collections::weak_entry_collection` bounds it: 20,000 dead WeakSets left a
262 KB slot table before the count rule, the same as 40,000).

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
copying collector's. With the nursery, minor collections take 0.2 to 0.5 ms on
the Zoo and app-generators and up to 2 to 13 ms where much of 4 MiB survives
(the parsers, typescript), and full collections are rarer and shorter in the
results below (esprima 29 against 51 ms, typescript 25 against 48, app-json 11
against 19; wall times on a loaded host). Full collections keep the full-heap
pause (splay 95 ms); incremental marking would need a snapshot barrier on
every reference store and is not planned.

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
times the live set instead of six, and a cap holds twice the live data. The
generational collector keeps the same policy and the 40% threshold, with the
nursery inside the capacity; its growth decisions use the live set of the last
full collection (`GcHeap::post_gc_live_bytes`), since what minor collections
promote includes old garbage. `Store::gc` (and `gc_async`) without an
out-of-memory reason asks for a full collection (`request_full_collection`),
as explicit collections (`JAWSM.collectGarbage`, idle reclaim) expect every
unreachable object to be found.

### Compiled-artifact compatibility

The mark-compact collector compiles exactly the copying collector's code, but
it is its own `Collector` in the engine's tunables, so a module compiled for one
is refused by an engine using the other ("module was compiled for the copying
collector but the host is configured to use the mark-compact collector") and
`Engine::precompile_compatibility_hash` differs, which keys Ferroscript's
native-code cache and Bowser's. The serialization `VERSION` byte only tracks
the object layout, which is unchanged. The generational collector's code
differs (the barrier) and it is another `Collector`, so the same checks
separate it. `VMCopyingHeapData` gained the card table's address after its two
fields; the copying and mark-compact collectors leave it null and their code
does not read it.

### Selecting the collector

- **Ferroscript.** `runtime_config()` (the CLI, the test harnesses, Test262)
  selects the generational collector unless `FERROSCRIPT_GC=copying` or
  `FERROSCRIPT_GC=mark-compact` (`collector_from_environment`);
  `configure_gc_heap` applies the 40% threshold when the store's engine uses
  the generational or mark-compact collector.
- **Bowser**: in `src/wasm_compiler.rs`, `config()` (line 109), replace
  `.collector(wasmtime::Collector::Copying)` with
  `.collector(wasmtime::Collector::Generational)`. Keep the 1 MiB
  `gc_heap_initial_size` and the `configure_gc_heap_policy` call in
  `src/page_script.rs` (`large_ratio_percent: 200`, `max_capacity_bytes:
  Some(512 MiB)`): that is the setup measured in step 3 (3.0% fewer
  instructions than copying, 32% less anonymous memory, on the page and app
  workloads). Its ratios now apply to the live set rather than to two
  semi-spaces, so the heap is two to three times the live set instead of four
  to six, and the 512 MiB cap admits about twice the live data it did; the
  comment there (a copying heap reserves two spaces; 128 MiB of live objects
  under a 256 MiB capacity) no longer applies. Its executable caches are
  namespaced by the pinned revision, and the collector check refuses artifacts
  compiled for the copying collector anyway.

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

## Step 2 results

Release build at trunk `ea04b147` plus this step, the same binary with each
collector, the same workloads and tools as step 1 (`bench/memory/run.py`,
`FERROSCRIPT_TIMINGS=1` runs with the new full and minor counters). Each cell
is copying / mark-compact / generational; collections for the generational
collector are full + minor, and its longest pauses are full, minor:

| Workload | Peak RSS MiB | Anonymous after MiB | GC heap MiB (generational resident) | Instructions G (against copying) | Collections | Longest pause ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| zoo-richards | 29.9 / 28.8 / 26.5 | 7.6 / 7.6 / 5.0 | 4.0 / 4.0 / 4.0 (1.4) | 13.167 / 13.153 (-0.1%) / 13.201 (+0.3%) | 18 / 8 / 0+32 | 0.5 / 0.4 / 0.0, 0.41 |
| zoo-deltablue | 28.8 / 30.0 / 28.6 | 7.6 / 7.7 / 6.8 | 4.0 / 4.0 / 4.0 (3.0) | 16.732 / 16.677 (-0.3%) / 16.715 (-0.1%) | 57 / 25 / 4+91 | 1.9 / 0.3 / 0.4, 0.30 |
| zoo-crypto | 28.8 / 29.1 / 24.2 | 7.7 / 7.8 / 5.2 | 4.0 / 4.0 / 4.0 (1.5) | 8.703 / 8.621 (-0.9%) / 8.545 (-1.8%) | 97 / 44 / 0+163 | 0.5 / 0.5 / 0.0, 0.43 |
| zoo-raytrace | 28.1 / 28.0 / 24.8 | 7.6 / 7.7 / 5.9 | 4.0 / 4.0 / 4.0 (2.3) | 14.679 / 14.480 (-1.4%) / 14.402 (-1.9%) | 246 / 113 / 0+418 | 0.4 / 0.5 / 0.0, 0.24 |
| zoo-navier-stokes | 30.0 / 28.0 / 24.7 | 9.9 / 7.6 / 6.3 | 6.4 / 4.0 / 4.0 (2.8) | 11.404 / 11.384 (-0.2%) / 11.161 (-2.1%) | 164 / 118 / 0+351 | 0.6 / 0.3 / 0.0, 0.48 |
| zoo-splay | 607.0 / 323.9 / 327.2 | 587.1 / 304.4 / 309.2 | 583.6 / 291.8 / 291.8 | 18.613 / 19.177 (+3.0%) / 19.664 (+5.6%) | 13 / 8 / 8+7 | 124.7 / 101.1 / 95.4, 3.80 |
| app-json | 167.9 / 98.3 / 98.1 | 147.5 / 77.6 / 78.8 | 143.9 / 72.1 / 72.1 | 77.620 / 79.444 (+2.3%) / 78.027 (+0.5%) | 81 / 74 / 23+756 | 24.1 / 18.7 / 10.7, 2.11 |
| app-generators | 36.2 / 30.5 / 29.3 | 15.0 / 9.2 / 9.5 | 11.5 / 5.4 / 5.8 | 65.617 / 68.393 (+4.2%) / 59.596 (-9.2%) | 1,059 / 1,111 / 44+3,306 | 0.8 / 1.1 / 1.2, 0.47 |
| tooling-acorn | 201.3 / 134.3 / 119.3 | 178.0 / 111.6 / 97.8 | 171.8 / 101.6 / 87.3 | 17.894 / 18.256 (+2.0%) / 18.162 (+1.5%) | 12 / 9 / 6+64 | 41.4 / 41.0 / 21.7, 13.3 |
| tooling-babel-parser | 190.3 / 130.4 / 126.7 | 165.5 / 105.9 / 102.5 | 218.9 / 95.8 / 90.8 | 17.408 / 18.044 (+3.7%) / 17.423 (+0.1%) | 13 / 9 / 6+64 | 50.8 / 37.6 / 33.2, 3.0 |
| tooling-esprima | 263.6 / 138.2 / 128.3 | 240.4 / 115.5 / 107.1 | 234.9 / 106.1 / 96.5 | 20.825 / 21.437 (+2.9%) / 20.857 (+0.2%) | 13 / 10 / 7+83 | 52.4 / 51.3 / 28.7, 1.4 |
| octane-typescript | 214.0 / 158.4 / 117.9 | 184.4 / 129.1 / 89.9 | 297.3 / 115.2 / 76.5 | 19.581 / 19.730 (+0.8%) / 19.606 (+0.1%) | 12 / 8 / 7+29 | 74.5 / 48.2 / 25.2, 7.6 |
| page-youtube-base | 66.0 / 65.0 / 83.2 | 19.8 / 19.7 / 19.0 | 11.1 / 4.0 / 4.0 (3.1) | 0.248 / 0.226 (-8.9%) / 0.240 (-3.2%) | 2 / 0 / 0+3 | 1.1 / 0.0 / 0.0, 0.51 |

- **Does the nursery recover mark-compact's cost on large live sets?** Yes
  for every measured workload but splay: app-json +2.3% → +0.5%,
  app-generators +4.2% → -9.2% (its old objects are no longer re-traced
  1,111 times), babel-parser +3.7% → +0.1%, esprima +2.9% → +0.2%, typescript
  +0.8% → +0.1%, acorn +2.0% → +1.5%, against the copying collector. Splay
  gets worse, +3.0% → +5.6%: it keeps most of what it allocates, so the nursery
  stops after a few minor collections each time it is measured, and what
  remains is the barrier (about 1.2% for its 48 M reference stores) and the
  card start map's upkeep in every full collection.
- **Peaks** stay at mark-compact's or fall further: typescript 158 → 118 MiB,
  acorn 134 → 119, esprima 138 → 128, babel-parser 130 → 127 (against 190 to
  264 MiB with copying); splay +3 MiB (the card start map, below). Small
  programs touch less of their heap, since the nursery is reused and the old
  space holds only what survives: the Zoo's GC heaps are 1.4 to 3.0 MiB resident
  of 4 MiB, and their anonymous memory 5.0 to 6.8 MiB against 7.6. YouTube's
  peak difference is file-backed pages (its anonymous memory is lower).
- **The gate's Zoo metric** (`bench/gc/run.py --zoo`, 8 MiB, iterations minus
  setup, millions of instructions, copying / mark-compact / generational):
  raytrace 1,797.1 / 1,787.3 / 1,793.8, richards 1,101.0 / 1,101.0 / 1,108.7,
  navier-stokes 2,310.9 / 2,294.1 / 2,276.7, deltablue 1,411.4 / 1,411.3 /
  1,415.8, splay 1,205.3 / 1,205.3 / 1,228.8 (+1.9%; its heap 526 / 258 / 245
  MiB), crypto 1,320.1 / 1,315.0 / 1,311.7: within the 3% budget.

### Step 2 checks

- The merge gate's test set (as in step 1, `default,unoptimized`) passes with
  each collector: 528 `js_regressions` runs and the library tests (249) each,
  with `FERROSCRIPT_GC=generational`, `mark-compact` and the default.
- `host::mark_compact_collector` runs on both new collectors; the
  generational case stores young objects into an old struct and into a slot
  several cards into a large old array, collects by allocation only (minor
  collections), and checks them. With the card mark removed from the
  translator it fails, so it exercises the barrier.
- Test262, the stratified sample (559 variants) and
  built-ins/{WeakRef, FinalizationRegistry, WeakMap, WeakSet, ArrayBuffer}
  (987 variants), each collector, in the shipping configuration and without the
  optional passes: every variant passes in all twelve runs.
- The benchmark digests agree across the three collectors on every workload
  above.
- `scripts/perf-gate.py` against `741bf41b` (release builds; trunk `ea04b147`
  is this branch's base now, whose RegExp change does not touch the Zoo):
  default collector, every Zoo workload's instructions -0.3% to 0.0%, compile
  instructions -0.1% to 0.0%, outputs +68 bytes, `string-append.scaling`
  4.01: passes. With `FERROSCRIPT_GC=generational` (shell wrapper): every
  instruction count within budget (splay +1.9%, richards +0.7%, deltablue +0.3%,
  navier-stokes -1.8%, crypto -0.8%, raytrace -0.5%); its first run failed
  `raytrace.score` (-34.8%, one timed run with the instructions -0.5%), the
  rerun passed every metric (scores -8.9% to +4.2%).
- `scripts/agents.py check --path .` passes.

## Step 3: card start map, barrier, and nursery size for pages

On trunk `07f64d67` (with agent/property-maps and agent/builtin-fast-paths,
which change the workloads' own counts), the same tools as before.

- **The card start map** stores, per card, how many 8-byte granules before the
  card's first byte its object starts, in 16 bits; an object starting further
  back stores a marker that chains to the entry 1,023 cards earlier (which the
  same object covers). Half the memory: splay's other anonymous memory is
  14.5 MiB against mark-compact's 11.1 (16.6 against 11.8 with 32-bit
  entries). Full collections rebuild it only when minor collections follow;
  while the nursery is stopped they skip it, and minor collections are refused
  while it is stale.
- **The barrier** reads a card table pointer biased by the heap's page-aligned
  base (`card_table_biased`, rebased whenever the heap's memory is attached or
  replaced; compiled code reloads it after calls, as it does the base), so a
  card mark is a shift, an add and a byte store, without the heap base.
- **Splay** is still above mark-compact: 17.515 against 17.109 G instructions
  (+2.4%; +2.6% before these changes). Its first cycle measures the nursery
  (7 minor collections, 15 MB promoted) before the survival limit stops it,
  and its 48 M reference stores pay the barrier; its full collections do the
  same work as mark-compact's (12.6 M objects visited and 460 MB moved in
  both, counted). Measuring survival after 2 minor collections instead of 4
  made splay and the other workloads worse; how often the nursery is measured
  again (every 4th, 8th or no further full collection) made no difference.

Whole runs, copying / mark-compact / generational, CLI defaults (4 MiB
initial heap):

| Workload | Peak RSS MiB | Anonymous after MiB | GC heap MiB (generational resident) | Instructions G (against copying) | Collections (generational: full+minor) | Longest pause ms (generational: full, minor) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| zoo-richards | 35.6 / 31.3 / 28.0 | 7.6 / 7.7 / 5.0 | 4.0 / 4.0 / 4.0 (1.4) | 12.826 / 12.810 (-0.1%) / 12.870 (+0.3%) | 22 / 10 / 0+39 | 0.3 / 0.3 / 0.0, 0.43 |
| zoo-deltablue | 30.9 / 29.4 / 26.1 | 7.6 / 7.7 / 6.8 | 4.0 / 4.0 / 4.0 (3.1) | 15.881 / 15.841 (-0.3%) / 15.868 (-0.1%) | 44 / 20 / 2+71 | 0.5 / 0.3 / 0.3, 0.45 |
| zoo-crypto | 29.4 / 27.8 / 24.5 | 7.7 / 7.8 / 5.2 | 4.0 / 4.0 / 4.0 (1.5) | 7.532 / 7.450 (-1.1%) / 7.377 (-2.1%) | 97 / 44 / 0+163 | 0.3 / 0.5 / 0.0, 0.41 |
| zoo-raytrace | 28.9 / 26.9 / 24.8 | 7.6 / 7.7 / 5.7 | 4.0 / 4.0 / 4.0 (2.1) | 14.289 / 14.114 (-1.2%) / 14.070 (-1.5%) | 216 / 99 / 0+366 | 3.4 / 0.5 / 0.0, 0.54 |
| zoo-navier-stokes | 30.8 / 26.6 / 25.0 | 10.0 / 7.6 / 6.4 | 6.4 / 4.0 / 4.0 (2.8) | 11.120 / 11.105 (-0.1%) / 10.869 (-2.3%) | 163 / 119 / 0+351 | 0.9 / 0.6 / 0.0, 0.65 |
| zoo-splay | 537.0 / 286.6 / 290.1 | 516.2 / 268.1 / 271.6 | 512.7 / 256.3 / 256.3 | 16.696 / 17.109 (+2.5%) / 17.515 (+4.9%) | 13 / 8 / 8+7 | 173.8 / 130.6 / 135.0, 3.84 |
| app-json | 152.7 / 88.7 / 88.9 | 131.4 / 69.0 / 69.2 | 127.8 / 63.9 / 63.8 | 56.672 / 57.761 (+1.9%) / 57.891 (+2.2%) | 62 / 56 / 31+376 | 38.9 / 12.0 / 10.5, 1.43 |
| app-generators | 36.3 / 29.8 / 26.9 | 14.3 / 9.0 / 6.8 | 10.8 / 5.2 / 4.0 (3.1) | 64.811 / 65.933 (+1.7%) / 59.091 (-8.8%) | 1,194 / 1,076 / 79+4,313 | 1.4 / 0.9 / 0.7, 0.38 |
| tooling-acorn | 183.8 / 119.3 / 88.9 | 159.4 / 96.9 / 66.2 | 153.1 / 87.3 / 57.2 | 15.709 / 16.288 (+3.7%) / 16.118 (+2.6%) | 12 / 9 / 7+64 | 35.5 / 33.0 / 18.2, 1.56 |
| tooling-babel-parser | 155.2 / 128.6 / 126.1 | 129.3 / 104.1 / 102.0 | 122.7 / 93.9 / 91.9 | 15.802 / 15.651 (-1.0%) / 15.541 (-1.7%) | 15 / 9 / 7+58 | 34.2 / 35.1 / 28.0, 1.22 |
| tooling-esprima | 162.0 / 135.3 / 136.5 | 138.8 / 113.6 / 114.2 | 209.0 / 104.5 / 104.5 | 17.846 / 17.952 (+0.6%) / 17.869 (+0.1%) | 14 / 9 / 7+60 | 34.7 / 43.2 / 24.1, 1.01 |
| octane-typescript | 199.9 / 145.6 / 110.3 | 171.3 / 117.1 / 81.3 | 263.4 / 103.3 / 68.8 | 18.020 / 18.142 (+0.7%) / 18.080 (+0.3%) | 12 / 8 / 7+28 | 48.6 / 43.5 / 20.7, 6.54 |
| page-youtube-base | 83.8 / 76.3 / 83.2 | 19.8 / 19.6 / 19.0 | 11.1 / 4.0 / 4.0 (3.2) | 0.238 / 0.217 (-8.8%) / 0.229 (-3.8%) | 2 / 0 / 0+3 | 1.6 / 0.0 / 0.0, 0.49 |

The gate's Zoo metric (8 MiB heap, iterations minus setup, millions of
instructions, copying / mark-compact / generational): raytrace 1,759.5 /
1,750.9 / 1,760.6, richards 1,085.1 / 1,085.1 / 1,094.4, navier-stokes 2,311.7 /
2,294.7 / 2,276.9, deltablue 1,378.7 / 1,374.3 / 1,381.5, splay 1,103.9 /
1,103.9 / 1,129.3 (+2.3%), crypto 1,323.3 / 1,318.3 / 1,314.0.

### Nursery size for pages

Bowser runs each page with a 1 MiB initial heap and `GcHeapPolicy {
large_ratio_percent: 200, max_capacity_bytes: Some(512 MiB), .. }` (300% of
the live set up to 4 MiB live). With that setup (the CLI with `--gc-heap-mib
1` and the policy through a temporary knob, and a temporary nursery floor, not
kept), anonymous memory after the run (MiB) and instructions against copying:

| Workload | Copying | Mark-compact | Nursery a quarter (256 KiB at 1 MiB, chosen) | at least 512 KiB | at least 1 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| page-youtube-base | 19.2 MiB, 0.25 G | 19.0, +1.6% | 19.0, +4.0% | 19.0, +2.8% | 19.0, +2.0% |
| page-youtube-all | 38.7 MiB, 0.40 G | 35.9, -2.8% | 36.0, -1.3% | 36.0, -1.8% | 36.0, -2.3% |
| app-async | 7.8 MiB, 13.28 G | 6.3, +1.7% | 6.1, +5.1% | 6.1, +5.1% | 6.9, +1.1% |
| app-classes | 12.6 MiB, 18.05 G | 8.3, +2.1% | 7.2, -0.3% | 8.4, -3.8% | 8.4, -3.8% |
| app-eventloop | 10.8 MiB, 10.94 G | 8.1, +0.8% | 8.6, -0.3% | 7.5, +1.4% | 8.0, +0.9% |
| app-functional | 22.1 MiB, 30.42 G | 16.1, -1.5% | 12.6, -6.1% | 13.3, -8.1% | 16.7, -10.7% |
| app-generators | 13.2 MiB, 67.59 G | 9.4, +0.4% | 9.4, -12.2% | 9.3, -12.2% | 9.2, -12.2% |
| app-json | 115.5 MiB, 79.57 G | 61.1, +3.5% | 61.4, -0.3% | 61.4, -0.3% | 61.3, +0.7% |
| app-mapset | 24.6 MiB, 18.75 G | 15.3, +1.2% | 14.5, -2.0% | 14.6, -2.0% | 13.6, -1.1% |
| app-number | 6.0 MiB, 24.93 G | 4.5, +5.8% | 4.4, -5.3% | 4.4, +12.5% | 4.5, +6.2% |
| app-objects | 17.8 MiB, 17.16 G | 13.1, -0.5% | 13.2, +2.6% | 13.2, +2.6% | 13.2, +2.5% |
| app-proxy | 8.2 MiB, 29.48 G | 5.8, +2.2% | 6.0, -0.8% | 6.1, -0.5% | 5.8, +6.6% |
| app-templating | 15.9 MiB, 19.50 G | 9.8, +3.2% | 11.3, -3.1% | 10.3, -3.2% | 9.9, -3.5% |
| app-text | 19.6 MiB, 15.39 G | 13.9, +0.7% | 14.1, +1.0% | 14.1, +1.3% | 12.2, +1.2% |
| app-typedarray | 9.4 MiB, 28.21 G | 7.3, +2.1% | 7.3, -2.8% | 7.3, -0.5% | 7.3, +2.5% |
| app-vdom | 16.2 MiB, 17.59 G | 9.1, +5.8% | 10.9, +4.8% | 9.1, +10.0% | 9.1, +10.6% |
| total | 358 MiB, 391.5 G | 243, +2.0% | 242, -3.0% | 240, -1.7% | 241, -1.4% |

A nursery of a quarter of the heap (256 KiB at 1 MiB, 1 MiB at the CLI's 4
MiB, 4 MiB from 16 MiB up) is the best overall: 3.0% fewer instructions than
copying and 4.9% fewer than mark-compact, with mark-compact's memory (242
against 358 MiB summed over the 16 runs). Nurseries of at least 512 KiB or 1
MiB cost more where the heap stays at 1 MiB: they leave the old space no room
to promote into, so every collection is a full one (app-number: 1,520 full
collections against 17 full and 4,376 minor ones). The YouTube page runs barely
collect (2 to 5 collections); the base page costs 10 M instructions more than
copying (+4%), the full page 1.3% less. The sizing stays `min(4 MiB, capacity
/ 4)` for the CLI and for embedders.

## Order of the next steps

1. **Flip the default** (done, in its own commit) to the generational
   collector for Ferroscript's stores and Bowser: it keeps mark-compact's peaks or
   lowers them (33 to 51% below copying where the heap grows), recovers
   mark-compact's instruction cost everywhere but splay, and is within the
   gate's budget on the Zoo. Mark-compact alone remains the choice for
   splay-like programs (most of what they allocate stays live).
2. Done in step 3: the 16-bit card start map, no rebuild while the nursery is
   stopped, the biased barrier, and the nursery size for pages.
3. Only if full-collection pauses matter: mark-region (Immix-style) old-space
   collections that skip the slide when fragmentation is low, or incremental
   marking with a snapshot barrier.

## Remaining costs

- A mark-compact collection does about twice the instructions of a copying
  collection of the same live set (two passes; the forwarding lookups); the
  nursery removes most collections of old data, except where most of what is
  allocated survives (splay).
- The side tables (2.3% of the allocated bytes) stay allocated between
  collections; freeing them would trade page faults at every collection for
  that memory. The generational collector adds the card start map (1/256 of
  the heap) and the touched card table (1/512): splay's other anonymous memory
  is 14.5 MiB against mark-compact's 11.1.
- The barrier: three instructions and the reload of the biased table after
  calls per reference store (0.3 to 1.2% of the measured runs), and about 1%
  more native code. Splay, which keeps most of what it allocates, pays it
  without gaining from the nursery: 2.4% more instructions than mark-compact.
- Minor collections copy what survives 4 MiB of allocation: 2 to 13 ms pauses
  for the parsers and typescript, where 30 to 46% survives.
- Sentinel deaths (FinalizationRegistry callbacks, dead WeakMaps' slots, large
  ArrayBuffers' linear memory) are reported by full collections only, which
  run at least every 16 minor collections or 4,096 promoted sentinels while
  any wait.
- The heap never shrinks; `reclaim_gc_heap_pages` discards the free space above
  the live objects (and below a generational heap's nursery).
- The vendored crates' patches were stale before this branch (wasmtime's
  `engine.rs`, `runtime/code.rs` and `runtime/vm/instance.rs` hashes;
  `lib.rs`, `runtime/type_registry.rs` and three Cranelift files were not in
  the patches at all); they are regenerated from the pristine crates and
  verified to reproduce the vendored trees.
