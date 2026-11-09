# Cheaper and shorter major collections (lane gc-major)

Splay-like programs spend most GC time in full collections (the nursery
stops when most of it survives); SplayLatency, the RMS of splay's pauses, is
our worst Zoo score against QuickJS-NG (0.38 to 0.53 times).

## Step 1: sweep instead of compacting (implemented)

`vendor/wasmtime/src/runtime/vm/gc/enabled/mark_compact.rs`. A full
collection that no minor collection follows may **sweep**: it leaves the live
objects in place, and the free space becomes **runs** (gaps of at least
`MIN_HOLE_BYTES`, 4 KiB, and the top run). It compacts instead when minor
collections follow (they need a dense old space and a crossing map), when a
collection was requested (`request_full_collection`), or when the runs hold
less than 75% of the free bytes (`SWEEP_MIN_USABLE_PERCENT`).

**Allocation** bump-allocates to the current run's end; the slow path
(`allocate_in_holes`) moves to the next run with room among the next 64 (or
the top run), carving objects over 4 KiB. `MarkCompactHeap::holes` exists
between a sweep and the next compaction; `walk_objects` visits marked
objects plus each run's allocated prefix. Growth uses the marked bytes.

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
least 4 MiB incrementally. It stays off by default: it costs the Zoo's
Splay score about 15% for 80% more SplayLatency (below), and the Zoo gate
rejects a score 5% lower. Design
(`IncrementalMark`, `StartMarking`, `mark_slice`, `finish_incremental_marking`):

- **Trigger**: the space's end is capped 256 KiB (`SLICE_BYTES`) above the
  bump pointer so compiled code takes the slow path regularly. Marking starts
  when the free space left is a fifth of what the sweep freed
  (`MARK_START_DIVISOR`, `FERROSCRIPT_GC_MARK_START=N`), or `2 * live / 8 +
  8 slices` if more: it sets `collect_due`, and the next `gc_alloc_raw`
  libcall (`GcHeap::collection_due()`) runs a store collection first.
- **Start**: clear the cards, mark the roots (object-start bitmap `starts`).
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
- **Nursery stops in one run** (incremental enabled only): a minor
  collection that stops the nursery turns the dense heap into a swept heap
  with one run from the first object, so the next full collection can mark
  incrementally instead of a 50 ms stop-the-world sweep.
- **Growth stops** (`resize_space`, incremental enabled, old space of at
  least `GROWTH_STOP_MIN_OLD`, 16 MiB): a heap that grows while the nursery
  holds objects and survival is high stops the nursery in place (two runs),
  instead of a 45 to 88 ms compaction per growth step of splay's setup.
- `FERROSCRIPT_GC_VERIFY=1` re-marks from the roots after each incremental
  marking and fails (`WasmtimeBug`) on a missed live object.

Splay fixed (below); RMS is wall time (lower is better); the quiet rows
paired on locked CPUs 14 and 15 (3 rounds, swapped).

| splay fixed | instructions | RMS | full (incremental) |
| --- | ---: | ---: | ---: |
| default (stop-the-world sweeps) | 62.51G | 48.5k | 26 (0) |
| paced, start at 1/5 | 70.46G | 35.9k | 30 (24) |
| quiet: default | 62.5 to 63.6G | 47.8k, 49.5k, 50.4k | 26 (0) |
| quiet: incremental (1/5, growth stops) | 70.5 to 71.8G | 26.2k, 27.2k, 28.1k | 31 (28) |

Longest quiet samples: default 80 to 87 ms; incremental 38 to 51 ms
(retries' compaction finals). Peak RSS unchanged; pdfjs unchanged.

## Step 4: prefetching while tracing (implemented)

`Marker::drain` and `drain_slice` prefetch each referent's header and mark it
8 references later (`enqueue`, `flush`), for heaps of at least 128 MiB
(`PREFETCH_MIN_HEAP`): splay's full collections about 12% shorter at 3% more
instructions; binarytrees (81 MB, marked in address order) got slower.

## Step 5: bounded card rescans (implemented)

Precleaning and the final rescan found a dirty card's objects with an
unbounded next-set-bit scan of the object-start bitmap, which crossed whole
free runs (megabytes of zero words) for every card in the current run's
unseen part: `alloc_raw` was 2.9% of incremental splay's cycles.
`next_marked_below` stops at the card's end. Splay fixed, incremental:
70.56 to 70.86G down to 69.44G instructions (-1.6%); the default path is
unchanged.

## Why incremental marking stays opt-in (measured 2026-11-09)

Zoo splay.js, 4 alternating pairs on locked CPU 15 (build 18e1ea35):
default Splay 5840 to 5990, SplayLatency 5450 to 5637; incremental Splay
4201 to 5199 (about -15%), SplayLatency 9517 to 10505 (about +80%). The
Zoo gate rejects a score more than 5% lower, so this is a user/gate
decision. Instruction-sampled profiles of splay fixed: marking costs 15.4G
by default and about 21G incremental (+36%): 31 full cycles instead of 26
(floating garbage plus the unused fifth), and the objects allocated while
marking (about 22 MB a cycle against 84 MB live) are traced too, since
`struct.new`'s initializing stores have no barrier and incremental update
must see their referents. **Recommendation:** a snapshot-at-the-beginning
(deletion) barrier, recording the old value of a reference field on
overwrite while marking runs, would let allocate-black objects go untraced
and remove most of the gap; it changes compiled code's GC barrier.
Threshold tuning cannot: denser slices (a later start) cost the latency
score about what they save.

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
  tests/js under the stress mode with the verifier and under incremental
  marking with the verifier; `cargo test --lib`: no failures. Step 5
  (2026-11-09): tests/js 600/600 under stress with the verifier; the Zoo
  under incremental marking with the verifier and under stress with the
  verifier; `cargo test --lib` 473 passed.

## Remaining costs and next steps

- Incremental marking's cost (above).
- Nursery retries still compact: default 67 to 76 ms pauses on an unlocked
  run (sweeps 44 to 50 ms); incremental finals 25 to 45 ms. Running the retry's
  nursery in a swept heap's top run needs a crossing map built from the
  mark bitmap and dead objects skipped in card scans.
- Gaps under 4 KiB are lost until a compaction (splay: about 23 MB of
  180 MB free after a sweep).
- **EarleyBoyer:** the CLI's 4 MiB heap holds about 0.9 MB live, so the
  heap never reaches the 40% growth threshold. 136 of its 192 full
  collections run at 4 MiB with a 1 MiB nursery promoting about 31%, and GC
  is about 13% of its cycles (minor 4.8%, marking 6.1%, slide 2.1%). A
  16 MiB heap (`--gc-heap-mib 16`, deterministic iterations) saves only
  2.3% of instructions at the same RSS, so the policy was left alone.
- Tried and dropped this session: a lookahead prefetch of young referents'
  headers in the minor collection's Cheney scan (the header load is 41% of
  minor time) cost 1.4% more instructions on EarleyBoyer, with cycles
  within noise. Growth stops and one-run nursery stops without incremental
  marking (`resize_space`, `collect_minor`): splay fixed -1.2%
  instructions, binarytrees +1.7% (12 to 15 full collections).
- Tried and dropped earlier: transparent huge pages above 32 MiB; a nursery
  that shrinks when the old space is short (EarleyBoyer faults 5.5k to 213k);
  carrying the nursery's survival counts across full collections.
- The vendored wasmtime patch is regenerated only for the files this lane
  changes (target/gcm/refresh_patch2.py, from the pristine crate).
