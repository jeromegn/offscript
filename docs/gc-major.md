# Cheaper and shorter major collections (lane gc-major)

The generational collector (docs/gc-generational.md) spends most of its time
on splay-like programs in full collections: the nursery stops when most of
what it allocates survives, so every collection marks and slides the whole
heap (main 8b7618cf, Splay: `MarkCompactCollection` marking 12.8% and
`slide_popcnt` 12.1% of all instructions, minor collections 0.44%).
SplayLatency, the RMS of splay's pauses, was our worst Zoo score against
QuickJS-NG (0.38 to 0.53 times).

## Step 1: sweep instead of compacting (implemented)

`vendor/wasmtime/src/runtime/vm/gc/enabled/mark_compact.rs`. A full
collection that no minor collection follows may **sweep**: after marking it
leaves the live objects where they are, and the free space becomes a list of
**runs**: the gaps of at least `MIN_HOLE_BYTES` (4 KiB) between marked
objects, and the top run up to the capacity. Smaller gaps stay unused until
the next compaction. A collection compacts as before when

- minor collections follow it (the nursery is running, or this is a nursery
  retry): they need a dense old space and a crossing map;
- a collection was requested (`request_full_collection`: explicit
  collections, idle reclaim, unit release), which expect the free space at the
  top for `reclaim_unused_pages`;
- the runs would hold less than `SWEEP_MIN_USABLE_PERCENT` (75%) of the free
  bytes (fragmentation).

**Allocation.** Compiled code is unchanged: it bump-allocates between the bump
pointer and the space's end, which is the current run's end. When an object
does not fit, the slow path (`alloc_raw`, `allocate_in_holes`) moves to the
next run with room among the next 64 (or the top run), abandoning the rest of
the current one; an object larger than `MIN_HOLE_BYTES` is carved from such a
run and allocation continues in the current one. No collection happens until
the runs are used up. A grown heap extends the top run.

**State.** `MarkCompactHeap::holes` (runs with `start`, `next`, `end`; the
current run; free bytes after it; the sweep's live bytes) exists between a
sweep and the next compaction; the mark bitmap then describes the kept
objects, so `walk_objects` visits marked objects plus each run's allocated
prefix. `objects_end()` replaces the bump pointer as the objects' end.

**Growth** uses the marked bytes (counting fragments as live grew splay's
heap from 269 to 340 MB). Peak RSS unchanged (289 against 290 MB).

**Knobs** (read once per process): `FERROSCRIPT_GC_SWEEP=0` never sweeps;
`=1` sweeps whenever allowed, stops the nursery after every minor collection
and marks every swept heap incrementally in 16 KiB slices, deferring every
seventh object (stress);
`FERROSCRIPT_GC_MIN_HOLE=BYTES` (stress: 16); `FERROSCRIPT_GC_LOG=1` prints a
`FERROSCRIPT_GC_FULL` line per full collection (kind: sweep, or compaction
for fragmentation, a following nursery, or a request; incremental; live
bytes; time). `statistics()` (and
`FERROSCRIPT_TIMINGS=1`) report `sweeps` and `hole_switches`.

## Step 2: back off nursery retries (implemented)

While the nursery is stopped, every `PRETENURE_RETRY_CYCLES` (4) full
collections one compacts and runs the nursery again to measure survival. On
splay every retry fails, so a quarter of the full collections were
compactions with the longest pauses. Each failed retry now doubles the wait,
up to 32 (`Nursery::note_full`); a retry that keeps the nursery resets it.

## Step 3: incremental marking (implemented, opt-in)

`FERROSCRIPT_GC_INCREMENTAL=1` marks a swept generational heap that kept at
least 4 MiB incrementally; it is off by default until its pauses are measured
on a quiet host (tonight's host made wall times meaningless). Design
(`IncrementalMark`, `StartMarking`, `mark_slice`, `finish_incremental_marking`):

- **Trigger**: the space's end is capped 256 KiB above the bump pointer so
  compiled code takes the slow path regularly; when the free space left is
  `2 * live / 8 + 8 slices` it sets `collect_due`, and the next
  `gc_alloc_raw` libcall (`GcHeap::collection_due()`) runs a store collection
  first. Failing an allocation instead could grow the heap.
- **Start**: that collection clears the cards and marks the roots (with an
  object-start bitmap, `starts`), and returns.
- **Slices** (each slow path): mark and queue the objects allocated before
  the previous slice (one slice of lag, so every object is initialized), and
  clear the cards inside them; trace 8 times the bytes allocated per slice
  (`drain_slice`, without the store's trace state: out-of-line trace infos
  come from `ool_offsets`, else the object is deferred to the final pause).
  When the stack is empty, one pass rescans and clears the dirty cards
  (precleaning, 1024 a slice); then `collect_due` asks for the final pause.
- **Final pause**: mark the roots again, the remaining new objects and the
  marked objects of dirty cards (found with `starts`), trace the deferred
  objects (caching their offsets), drain, then sweep or compact as usual.
  Incremental update with the generational card barrier, which marks a card
  on every compiled and host reference store; objects allocated while marking
  runs survive the cycle.
- `FERROSCRIPT_GC_VERIFY=1` re-marks from the roots after each incremental
  marking and fails (`WasmtimeBug`) on a missed live object; it caught a real
  bug (cards of already-traced new objects cleared; `mark_new` now requeues
  them). `dealloc_uninit_*` marks the object reference-free, since slices
  walk new objects linearly.

Splay fixed, one run each (shared host): default 61.4G instructions;
incremental 63.7G (+4%), 20 of 29 full collections finish incremental
marking, peak RSS unchanged (290 MB). On a calmer host an earlier version
measured splay's RMS at 40.3k against 73.6k, slices up to 4 ms and the
finals' marking about 1 ms; later paired runs on the saturated host showed
nothing (all about 100k, compactions 160 to 350 ms).

## Step 4: prefetching while tracing (implemented)

The tracing loops (`Marker::drain`, `drain_slice`) hold each reference in an
8-entry FIFO after prefetching its object's header, and mark it when 8 newer
ones follow (`enqueue`, `flush`); a mark reads the header for the object's
size and trace information, a cache miss on large heaps. Only for heaps whose
objects span at least 128 MiB (`PREFETCH_MIN_HEAP`), a heuristic from two
programs: paired runs (same binary, `FERROSCRIPT_GC_PREFETCH=0` against on, at
the same time on neighbouring CPUs) on splay-fixed shortened full
collections by about 12% and lowered cycles in every pair (e.g. 26.8 against
27.1G, 29.1 against 32.1G), at 2G (3%) more instructions for the FIFO; on
binarytrees (81 MB heap, objects marked almost in address order) it
lengthened collections (313 against 261 ms), so it is off there.

## Measurements

Release builds, runtime precompiled (`ferroscript precompile --config cli`),
own binaries: base = trunk 1fa5910c, sweep = step 1, bo = steps 1 and 2.
Instructions pinned to one of CPUs 20 to 29. Octane runs for a fixed time,
so splay is measured with fixed work: the Zoo's splay.js (prelude
included) with its runner replaced by `SplaySetup()`, 3000 `SplayRun()`s,
`print("rms " + SplayRMS())` and `SplayTearDown()` (RMS of sample pauses,
the harness's latency measure; lower is better).

| Workload | base | sweep | bo |
| --- | ---: | ---: | ---: |
| splay fixed, instructions | 64.89G | 60.85G (-6.2%) | 59.95G (-7.6%) |
| splay fixed, full collections (sweeps) | 24 (0) | 26 (15) | 26 (17) |
| splay fixed, full-collection time | 2.05 s | 1.81 s | 1.75 s |
| splay fixed, RMS of sample pauses | 78.2k | 68.0k | 65.4k |
| binarytrees 17, instructions | 34.92G | 34.44G | 34.44G |
| binarytrees 17, full-collection time | 218 ms | 184 ms | 169 ms |
| binarytrees 17, page faults | 24.1k | 24.1k | 24.3k |

Times are wall times, one after another on shared CPU 24 (load average 40 to
50). Phase timers on bo, splay fixed: sweeps off, marking 1.25 s (52 ms a
collection) and slide 0.61 s; sweeps on, marking 1.51 s (58 ms: a swept heap
is less dense) and slide 0.18 s. Larger minimum holes (16, 64 KiB) leave too
little reusable space. The "locked" CPU 15 Zoo runs were as noisy as
unlocked ones (trunk splay 1.4k to 5.9k; agent builds use CPU 15 too).
Programs other than splay never sweep (their nursery stays on).

## Correctness checks

- Stress `FERROSCRIPT_GC_SWEEP=1` (sweeps always, nursery stopped after
  every minor, incremental marking of every swept heap, deferrals), with and
  without `FERROSCRIPT_GC_MIN_HOLE=16` and `FERROSCRIPT_GC_VERIFY=1`: tests/js
  577/577, the Zoo's 15 programs (each verifies its result), also with the
  plain mark-compact collector for the sweep alone.
- splay fixed with `FERROSCRIPT_GC_INCREMENTAL=1`: 32/32, and 22/22 under
  the verifier; `cargo test --lib` 467 passed; unit test
  `free_runs_between_marked_objects`.

## Remaining costs and next steps

- Measure incremental marking's pauses (SplayLatency, splay fixed RMS) on a
  quiet host and enable it by default if they hold up (cost: about 4% more
  instructions on splay, from tracing new objects while marking runs).
- The longest pauses are now compactions: setup collections while the heap
  grows (nursery on), nursery retries, requested and fragmented collections.
- Gaps under 4 KiB are lost until a compaction (splay: about 23 MB of 180 MB
  free after a sweep).
- EarleyBoyer runs about 150 full collections on a 15 MB heap with 3 MB
  live: a minor collection needs old-space room for the whole nursery.
- Tried and dropped: transparent huge pages above 32 MiB (the kernel fell
  back for almost every 2 MiB fault here; `defrag=madvise` risks stalls); a
  nursery that shrinks when the old space is short (EarleyBoyer faults 5.5k
  to 213k, peak RSS 37 to 232 MB; box2d RSS 28 to 104 MB: something outside
  the collector scales with minor collections, not investigated).
- The vendored wasmtime patch was already stale for other files (code
  builder, config, engine); only the files this lane changes were
  regenerated (from the pristine crate; they reproduce the vendored files).
