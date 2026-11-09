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
collection that no minor collection follows may **sweep**: it leaves the live
objects in place, and the free space becomes **runs** (gaps of at least
`MIN_HOLE_BYTES`, 4 KiB, and the top run). It compacts instead when minor
collections follow (they need a dense old space and a crossing map), when a
collection was requested (`request_full_collection`), or when the runs hold
less than 75% of the free bytes (`SWEEP_MIN_USABLE_PERCENT`).

**Allocation.** Compiled code bump-allocates up to the space's end (the
current run's end). The slow path (`allocate_in_holes`) moves to the next run
with room among the next 64 (or the top run); an object over 4 KiB is carved
from such a run. A grown heap extends the top run. **State**:
`MarkCompactHeap::holes` (runs with `start`, `next`, `end`) exists between a
sweep and the next compaction; the mark bitmap describes the kept objects, so
`walk_objects` visits marked objects plus each run's allocated prefix.
**Growth** uses the marked bytes. Peak RSS unchanged (289 against 290 MB).

**Knobs** (read once per process): `FERROSCRIPT_GC_SWEEP=0` never sweeps;
`=1` (stress) sweeps whenever allowed, stops the nursery after every minor
collection and marks every swept heap incrementally in 16 KiB slices,
deferring every seventh object; `FERROSCRIPT_GC_MIN_HOLE=BYTES` (stress: 16);
`FERROSCRIPT_GC_LOG=1` prints a `FERROSCRIPT_GC_FULL` line per full
collection (kind, incremental, live bytes, time), `=2` also a
`FERROSCRIPT_GC_PAUSE` line per pause; `FERROSCRIPT_TIMINGS=1` prints the
counters of `statistics()`.

## Step 2: back off nursery retries (implemented)

While the nursery is stopped, every `PRETENURE_RETRY_CYCLES` (4) full
collections one compacts and runs the nursery again to measure survival. On
splay every retry fails, so a quarter of the full collections were
compactions with the longest pauses. Each failed retry now doubles the wait,
up to 32 (`Nursery::note_full`); a retry that keeps the nursery resets it.

## Step 3: incremental marking (implemented, opt-in)

`FERROSCRIPT_GC_INCREMENTAL=1` marks a swept generational heap that kept at
least 4 MiB incrementally. It stays off by default: it costs splay about 13%
more instructions (below), which the Zoo gate (5%) would reject; it lowers
splay's RMS by 45% on a quiet core. Design
(`IncrementalMark`, `StartMarking`, `mark_slice`, `finish_incremental_marking`):

- **Trigger**: the space's end is capped 256 KiB (`SLICE_BYTES`) above the
  bump pointer so compiled code takes the slow path regularly. Marking starts
  when the free space left is a fifth of what the sweep freed
  (`MARK_START_DIVISOR`, `FERROSCRIPT_GC_MARK_START=N`), or `2 * live / 8 +
  8 slices` if more: it sets `collect_due`, and the next `gc_alloc_raw`
  libcall (`GcHeap::collection_due()`) runs a store collection first.
- **Start**: that collection clears the cards and marks the roots (with an
  object-start bitmap, `starts`), and returns.
- **Slices** (allocation slow paths, **paced**: one per 256 KiB allocated,
  measured with `allocated_bytes`): mark and queue the objects allocated
  before the previous slice, clear the cards inside them, and trace
  `(live + free) / (75% of free)` times the bytes allocated
  (`MARK_FINISH_PERCENT`; free and live at the start), without the store's
  trace state (out-of-line trace infos from `ool_offsets`, else deferred to
  the final pause). Then precleaning: one pass rescans dirty cards, 1024 a
  slice; then `collect_due` asks for the final pause.
- **Final pause**: mark the roots again, the remaining new objects and the
  marked objects of dirty cards, trace the deferred objects, drain, then
  sweep or compact. Incremental update with the generational card barrier;
  objects allocated while marking runs survive the cycle (floating garbage),
  so the growth decisions' live set (`major_live`, `live_for_growth`)
  excludes them (up to half): otherwise splay's heap sometimes grew from 256
  to 320 MiB when its counted live set crossed the 40% threshold.
- **Nursery stops in one run** (`stop_nursery_in_one_run`, only while
  incremental marking is enabled): when a minor collection stops the nursery
  (survival over 60%), the dense heap becomes a swept heap with one run from
  the first object (its allocated prefix is the old space; empty mark
  bitmap), so the next full collection can mark incrementally. Before, the
  full collection after every nursery retry was a 50 ms stop-the-world sweep.
- **Growth stops** (`resize_space`, incremental marking enabled, old space
  of at least 16 MiB, `GROWTH_STOP_MIN_OLD`): Wasmtime grows the heap before
  collecting while it is under its growth target, and a grown heap gave the
  new space to the non-empty nursery, so the old space had no room for a
  minor collection and each growth step ended in a full compaction (splay's
  setup: 45 to 88 ms each, no minor collection after the first three). When
  survival is high (`Nursery::high_survival`, the last minors' share, kept
  across full collections), the nursery now stops in place: two runs, the
  old space and the nursery's objects up to the new capacity. The next full
  collection marks incrementally (splay: 6 to 23 ms pauses). pdfjs stopped at
  3.6 MiB ran 3 more full collections at 4% more peak RSS, hence the size
  floor. `growth_stops` counts them; `FERROSCRIPT_GC_LOG=1` logs each.
- `FERROSCRIPT_GC_VERIFY=1` re-marks from the roots after each incremental
  marking and fails (`WasmtimeBug`) on a missed live object.

**Why pacing** (found with `FERROSCRIPT_GC_LOG=2`, whose pause lines carry
epoch microseconds to match against `Date.now()`): splay's long samples held
10 to 34 full-budget slices each, one per move to the next small free run,
so marking finished within a few 15 ms SplayRuns: about one 50 ms pause.

Splay fixed (below), release builds with the runtime precompiled per binary
(a new binary's first run otherwise compiles the runtime: 40G more
instructions and 100 MB more RSS). RMS is wall time (lower is better):
earlier rows on unlocked CPUs 21 to 29, the last two paired on locked quiet
CPUs 14 and 15 (3 rounds, swapped).

| splay fixed | instructions | RMS | full (incremental) |
| --- | ---: | ---: | ---: |
| default (stop-the-world sweeps) | 62.51G | 48.5k | 26 (0) |
| old incremental (main) | 65.5G | 42.1k | 29 (19) |
| paced, start late (`MARK_START=100`) | 69.85G | 37.9k | 30 (24) |
| paced, start at 1/5 | 70.46G | 35.9k | 30 (24) |
| paced, start at 1/3 | 75.92G | 35.0k | 34 (29) |
| quiet: default | 62.5 to 63.6G | 47.8k, 49.5k, 50.4k | 26 (0) |
| quiet: incremental (1/5, growth stops) | 70.5 to 71.8G | 26.2k, 27.2k, 28.1k | 31 (28) |

Quiet runs' longest samples: default 80 to 87 ms; incremental 38 to 51 ms
(finals of the nursery retries' compactions). Peak RSS unchanged (293 to
297 MB at best). pdfjs (deterministic Octane iterations): 89.8G in every
mode, as main.

Before growth stops (paced, 1/3), the longest pauses were the growth-phase
compactions (45 to 88 ms), then finals of incremental compactions (nursery
retries, 25 to 45 ms); slices are up to 4 ms (rarely 15). `drain_slice` traces as fast per byte as `drain` (27% of cycles
either way); the extra instructions are extra cycles (floating garbage), new
objects traced while marking, and precleaning (136k cards, 28k unpaced).

## Step 4: prefetching while tracing (implemented)

`Marker::drain` and `drain_slice` prefetch each referent's header and mark it
8 references later (`enqueue`, `flush`), for heaps of at least 128 MiB
(`PREFETCH_MIN_HEAP`): splay's full collections about 12% shorter at 3% more
instructions; binarytrees (81 MB, marked in address order) got slower.

## Measurements

Release builds, runtime precompiled per binary, instructions pinned to one of
CPUs 20 to 29. **splay fixed** is the Zoo's splay.js with its runner replaced
by `SplaySetup()`, 3000 `SplayRun()`s and `print("rms " + SplayRMS())` (RMS
of the sample pauses, setup's included as in the Zoo; lower is better).
Steps 1 and 2 against trunk 1fa5910c: splay fixed 64.89G to 59.95G (-7.6%),
binarytrees 17 34.92G to 34.44G. Only splay sweeps among the Zoo programs.

## Correctness checks

- Stress `FERROSCRIPT_GC_SWEEP=1` (sweeps always, the nursery stops, in one
  run, after every minor collection; incremental marking of every swept
  heap, deferrals), also with `FERROSCRIPT_GC_MIN_HOLE=16` and
  `FERROSCRIPT_GC_VERIFY=1`, and `FERROSCRIPT_GC_INCREMENTAL=1` with the
  verifier: the Zoo's 15 programs (each verifies its result) in all three;
  tests/js 593/593 under the stress mode with the verifier and under
  incremental marking with the verifier; `cargo test --lib`: no failures.

## Remaining costs and next steps

- **Incremental marking's instruction cost** (+13% on splay) blocks enabling
  it by default: fewer floating objects (start later, but slices get
  denser), cheaper precleaning, or a gate decision that weighs SplayLatency's
  gain (RMS -45%) against Splay's throughput. Carrying the nursery's
  survival counts across full collections did not help (tried, reverted).
- Nursery retries still compact (finals of 25 to 45 ms), now the longest
  pauses under incremental marking.
- Gaps under 4 KiB are lost until a compaction (splay: about 23 MB of 180 MB
  free after a sweep).
- EarleyBoyer runs about 150 full collections on a 15 MB heap with 3 MB
  live: a minor collection needs old-space room for the whole nursery.
- Tried and dropped earlier: transparent huge pages above 32 MiB; a nursery
  that shrinks when the old space is short (EarleyBoyer faults 5.5k to 213k).
- The vendored wasmtime patch is regenerated only for the files this lane
  changes (target/gcm/refresh_patch2.py, from the pristine crate).
