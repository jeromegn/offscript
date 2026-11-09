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

So the plain mark-compact collector sweeps most full collections, and the
generational one sweeps while its nursery is stopped.

**Allocation.** Compiled code is unchanged: it bump-allocates between the bump
pointer and the space's end, which is the current run's end. When an object
does not fit, the slow path (`alloc_raw`, `allocate_in_holes`) moves to the
next run with room among the next 64 (or the top run), abandoning the rest of
the current one; an object larger than `MIN_HOLE_BYTES` is carved from such a
run and allocation continues in the current one. No collection happens until
the runs are used up. A grown heap extends the top run.

**State.** `MarkCompactHeap::holes` (`Holes`: runs with their `start`, `next`
and `end`, the current one, the free bytes after it, the sweep's live bytes)
exists between a sweep and the next compaction. While it does, the mark bitmap
describes the objects the sweep kept, so `walk_objects` (census and unit
release) visits exactly the marked objects and then each run's allocated
prefix; dead objects in small gaps are never visited. `objects_end()` replaces
the bump pointer as the end of the allocated objects (the bump pointer may be
in a low run). Minor collections never run on a swept heap.

**Growth.** `post_gc_live_bytes` after a sweep is the marked bytes, not the
capacity minus the runs: counting fragments as live grew splay's heap from
269 to 340 MB. Peak RSS is unchanged (VmHWM 289 against 290 MB, sampled).

**Knobs** (read once per process): `FERROSCRIPT_GC_SWEEP=0` never sweeps;
`=1` sweeps whenever allowed and stops the nursery after every minor
collection (stress: sweeps, compactions and nursery retries alternate);
`FERROSCRIPT_GC_MIN_HOLE=BYTES` (stress: 16). `statistics()` (and
`FERROSCRIPT_TIMINGS=1`) report `sweeps` and `hole_switches`.

## Step 2: back off nursery retries (implemented)

While the nursery is stopped, every `PRETENURE_RETRY_CYCLES` (4) full
collections one compacts and runs the nursery again to measure survival. On
splay every retry fails, so a quarter of the full collections were
compactions with the longest pauses. Each failed retry now doubles the wait,
up to 32 (`Nursery::note_full`); a retry that keeps the nursery resets it.

## Measurements

Release builds, runtime precompiled (`ferroscript precompile --config cli`),
own binaries: base = trunk 1fa5910c, sweep = step 1, bo = steps 1 and 2.
Instruction counts pinned to one of CPUs 20 to 29; Zoo scores on locked CPU
15 (the host is shared; Octane runs for a fixed time, so its instruction
counts are not a workload measure).

| Workload | base | sweep | bo |
| --- | ---: | ---: | ---: |
| splay, fixed work (3000 runs), instructions | 64.89G | 60.85G (-6.2%) | 59.95G (-7.6%) |
| splay, fixed work, full collections (sweeps) | 24 (0) | 26 (15) | 26 (17) |
| splay, fixed work, full-collection time | 2.05 s | 1.81 s | 1.75 s |
| splay, fixed work, RMS of sample pauses | 78.2k | 68.0k | 65.4k |
| binarytrees 17, instructions | 34.92G | 34.44G | 34.44G |
| binarytrees 17, full-collection time | 218 ms | 184 ms | 169 ms |
| binarytrees 17, page faults | 24.1k | 24.1k | 24.3k |

Splay fixed work is target/gcm/splay-fixed.js: the Zoo's splay.js with its
runner replaced by `SplaySetup()`, 3000 `SplayRun()`s and `SplayTearDown()`,
printing `SplayRMS()` (the harness's latency measure, lower is better).
Times are wall times on one shared CPU (24), run one after another; the host
was loaded (load average 40 to 50), so cycles were not comparable between
runs. Phase timers (`forward_nanoseconds`, `slide_nanoseconds`; marking is
the rest) on the bo build, splay fixed work: with sweeps off, marking 1.25 s
(52 ms a collection) and slide 0.61 s; with sweeps, marking 1.51 s (58 ms a
collection: the swept heap is less dense) and slide 0.18 s (the 9
compactions). A cycle profile of the bo build agrees: marking 29% of cycles
(base 20%), slide 3.6% (base 9.9%). Larger minimum holes (16 and 64 KiB)
leave too little reusable space, so collections compact again.

LOCKED-RESULTS

## Correctness checks

- `FERROSCRIPT_GC_SWEEP=1 FERROSCRIPT_GC_MIN_HOLE=16`: tests/js (577 passed),
  and the Zoo (15 programs, every one verifies its result) with the
  generational and the plain mark-compact collector; also with the default
  hole size.
- Unit test `free_runs_between_marked_objects`; `cargo test --lib`.

## Remaining costs and next steps

- Marking is still a full-heap pause (splay about 40 ms for 89 MB live).
  Next: incremental marking for swept heaps. The generational barrier already
  marks a card for every reference store, so an incremental-update scheme
  fits: mark roots at a collection started early, trace in slices from the
  allocation slow path (cap the space's end so compiled code takes it every
  few hundred KiB), trace the objects allocated since each slice, and at the
  final pause re-mark from the roots and rescan the marked objects of dirty
  cards (object starts from a start bitmap, as swept heaps have no crossing
  map), then sweep. Out-of-line trace infos need the store's trace state:
  slices defer such objects to the final pause.
- Retries and requested collections still compact the whole heap.
- Gaps under 4 KiB are lost until a compaction (splay: about 23 MB of 180 MB
  free after a sweep).
