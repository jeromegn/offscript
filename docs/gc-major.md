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
least 4 MiB incrementally; off by default (below). Code: `IncrementalMark`,
`StartMarking`, `mark_slice`, `finish_incremental_marking`.

- **Trigger**: the space's end is capped 256 KiB (`SLICE_BYTES`) above the
  bump pointer so compiled code takes the slow path. Marking starts when the
  free space left is a fifth of what the sweep freed (`MARK_START_DIVISOR`,
  `FERROSCRIPT_GC_MARK_START=N`), or `2 * live / 8 + 8 slices` if more, by
  setting `collect_due` (the next `gc_alloc_raw` libcall collects first).
- **Start**: clear the cards, mark the roots (object-start bitmap `starts`).
- **Slices**, one per 256 KiB allocated: mark and queue the objects
  allocated before the previous slice, clear their cards, trace
  `(live + free) / (75% of free)` times the bytes allocated
  (`MARK_FINISH_PERCENT`) without the store's trace state (out-of-line
  trace infos from `ool_offsets`, else deferred); then precleaning rescans
  dirty cards, 1024 a slice, then `collect_due` asks for the final pause.
- **Final pause**: roots again, remaining new objects, marked objects of
  dirty cards, deferred objects; drain; sweep or compact. Objects allocated
  while marking survive the cycle, so growth's live set (`major_live`,
  `live_for_growth`) excludes them (up to half).
- **Nursery stops in one run** and **growth stops** (`resize_space`, old
  space of at least `GROWTH_STOP_MIN_OLD`, 16 MiB), incremental only: a
  stopping nursery becomes a swept heap so the next full collection can mark
  incrementally, instead of 45 to 88 ms compactions in splay's setup.
- `FERROSCRIPT_GC_VERIFY=1` re-marks from the roots after each incremental
  marking and fails (`WasmtimeBug`) on a missed live object.

Splay fixed, quiet locked CPUs 14/15, 3 swapped rounds (RMS is wall time,
lower is better): default 62.5 to 63.6G instructions, RMS 47.8k to 50.4k,
26 full collections, longest samples 80 to 87 ms; incremental 70.5 to
71.8G, RMS 26.2k to 28.1k, 31 full (28 incremental), longest 38 to 51 ms
(retries' compaction finals). Peak RSS and pdfjs unchanged.

## Step 4: prefetching while tracing (implemented)

`Marker::drain` and `drain_slice` prefetch each referent's header and mark it
8 references later (`enqueue`, `flush`), for heaps of at least 128 MiB
(`PREFETCH_MIN_HEAP`): splay's full collections about 12% shorter at 3% more
instructions; binarytrees (81 MB, marked in address order) got slower. The
queue is a ring whose empty entries are 0, without a length (2026-11-09):
splay fixed -0.3% instructions (62.08 to 61.92G, 61.21 to 61.00G).
The prefetching loops are generic over prefetching (`Prefetcher` visitor:
no per-field flag test; the ring head is masked, no bounds check): -0.7%
(60.91-60.99G to 60.48-60.59G). They test the mark bit before queueing
(`prefetch_slot`), so references to marked objects (shared shapes) skip
the prefetch and the ring: -2.8% instructions (60.42-60.65G to
58.77-58.82G) and summed full-collection time 1061-1132 ms to 954-1007 ms
on locked CPU 15 (5 pairs; RMS 39.7-42.4k to 36.0-38.0k).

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
CPUs 20 to 29. **splay fixed** (target/gcm/splay-fixed.js) is the Zoo's
splay.js running `SplaySetup()`, 3000 `SplayRun()`s and printing the RMS of
the pause samples (setup included; lower is better). Steps 1 and 2 against
trunk 1fa5910c: splay fixed -7.6% instructions, binarytrees 17 -1.4%. Only
splay sweeps among the Zoo programs.

## Correctness checks

Stress `FERROSCRIPT_GC_SWEEP=1` (always sweeps, nursery stopped in one run
after every minor, every swept heap marked incrementally with deferrals),
also with `FERROSCRIPT_GC_MIN_HOLE=16`, and `FERROSCRIPT_GC_INCREMENTAL=1`,
each with `FERROSCRIPT_GC_VERIFY=1`: the Zoo's 15 programs (each verifies
its result), tests/js 600/600 under stress, `cargo test --lib` 473 passed
(step 5). The prefetch ring: the Zoo default and incremental with the
verifier.

## Remaining costs and next steps

- Nursery retries still compact: default 67 to 76 ms pauses on an unlocked
  run (sweeps 44 to 50 ms); incremental finals 25 to 45 ms. Running the retry's
  nursery in a swept heap's top run needs a crossing map built from the
  mark bitmap and dead objects skipped in card scans.
- Gaps under 4 KiB are lost until a compaction (splay: about 23 MB of
  180 MB free after a sweep).
- **EarleyBoyer:** the CLI's 4 MiB heap holds about 0.9 MB live, so the
  heap never reaches the 40% growth threshold; GC is about 13% of its
  cycles. A 16 MiB heap saves only 2.3% of instructions, so the policy was
  left alone.
- Open: earley-boyer-det's peak RSS varies 142 to 248 MB between runs of the
  same binary (instructions within 0.2%, 1525 full collections) while its GC
  heap stays at most 15 MiB: the variance is outside the GC heap, not yet
  attributed.
- Tried and dropped: a lookahead prefetch in the minor collection's Cheney
  scan (EarleyBoyer +1.4% instructions); growth stops and one-run nursery
  stops without incremental marking (binarytrees +1.7%); transparent huge
  pages above 32 MiB; a nursery that shrinks when the old space is short
  (EarleyBoyer faults 5.5k to 213k); carrying survival counts across full
  collections.
- Profile of splay fixed before the mark-bit test (instruction samples):
  `Marker::drain` 22%, `slide_popcnt` 3.7%, `fs_string_write` (Wasm) 23%;
  out-of-line trace infos are not hot. Marking is the remaining cost (26
  full collections over 84 MB live in a 256 MiB heap).
- `FERROSCRIPT_GC_PREFETCH_MIN=BYTES` sets the prefetching threshold
  (`FERROSCRIPT_GC_PREFETCH=0` disables it). Even with the cheaper ring,
  prefetching binarytrees (81 MB) costs +0.2% instructions (30.17 to
  30.23G) and lengthens its full collections, so 128 MiB stays.
- Release CLI instruction numbers drift by up to 1% on a CLI's first run
  after precompiling (script cache); compare the second and later runs.
- Building: `scripts/agent-cargo.sh build --release` fails (it adds
  `--profile test262`); release CLIs come from `scripts/cargo.sh build
  --release --locked --offline` with this worktree's `CARGO_TARGET_DIR`.
- The vendored wasmtime patch is regenerated only for the files this lane
  changes (target/gcm/refresh_patch2.py, from the pristine crate).
