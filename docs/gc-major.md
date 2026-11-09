# Cheaper and shorter major collections (lane gc-major)

Splay-like programs spend most GC time in full collections (the nursery
stops when most of it survives); SplayLatency is the RMS of their pauses.

## Step 1: sweep instead of compacting (implemented)

`vendor/wasmtime/src/runtime/vm/gc/enabled/mark_compact.rs`. A full
collection that no minor collection follows may **sweep**: it leaves the live
objects in place, and the free space becomes **runs** (gaps of at least
`MIN_HOLE_BYTES`, 4 KiB, and the top run). It compacts instead when minor
collections follow (they need a dense old space and a crossing map), when a
collection was requested (`request_full_collection`), or when the runs hold
less than 75% of the free bytes (`SWEEP_MIN_USABLE_PERCENT`).

**Allocation** bump-allocates to the current run's end; the slow path
(`allocate_in_holes`) moves to the next of 64 runs with room (or the top
one), carving objects over 4 KiB. `MarkCompactHeap::holes` exists between a
sweep and the next compaction. Growth uses the marked bytes.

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
collections one retries the nursery. Each failed retry doubles the wait, up
to 32 (`Nursery::note_full`); a retry that keeps the nursery resets it.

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

Splay fixed, locked: incremental +13% instructions, RMS 48-50k to 26-28k.

## Step 4: prefetching while tracing (implemented)

`Marker::drain` and `drain_slice` prefetch each referent's header and mark it
8 references later (`enqueue`, `flush`), for heaps of at least 128 MiB
(`PREFETCH_MIN_HEAP`; binarytrees, 81 MB in address order, got slower).
The queue is a ring of nonzero entries with a masked head; the loops are
generic over a `Prefetcher` visitor; `prefetch_slot` tests the mark bit
first, so shared referents skip the ring. Together on splay fixed: full
collections about 12% shorter, -3.8% instructions after the first cost.

## Step 5: bounded card rescans (implemented)

A dirty card's objects are found with `next_marked_below`, which stops at
the card's end instead of crossing free runs: incremental splay fixed -1.6%
instructions.

## Step 6: estimate survival before a nursery retry (implemented)

A scheduled retry (step 2) of a stopped nursery in a swept heap no longer
decides to compact up front: it marks with sweeping allowed, then counts
the marked share of the last `NURSERY_BYTES` (4 MiB) allocated, walking
the free runs back from the bump pointer (`Holes::recent_survival`,
`marked_granules`). Above `SURVIVAL_LIMIT_PERCENT` it sweeps and the
nursery stays stopped (`retries_skipped` counter; the retry wait does not
double); otherwise it compacts and reruns the nursery as before. An
incremental final always retries (allocate-black marks every new object).
Splay fixed: all 5 steady-state retries skipped, -1.3% instructions,
longest steady-state pause about 60 ms instead of 86 to 101 ms, RMS
59.7k/67.4k to 45.7k/50.9k (unlocked); binarytrees -0.5%; earley-boyer
unchanged. Zoo splay.js, 4 locked runs each: Splay 6136 to 6230,
SplayLatency 5922 to 6410 (noisy). A phase change to short-lived garbage
still restarts the nursery (target/gcm/t/phase.js).

## Why incremental marking stays opt-in (measured 2026-11-09)

Zoo splay.js, locked CPU 15: incremental Splay about -15%, SplayLatency
about +80%; the Zoo gate rejects a score more than 5% lower, so this is a
user/gate decision. Incremental marking costs +36% (31 cycles instead of
26, and the objects allocated while marking are traced too, since
`struct.new`'s initializing stores have no barrier). **Recommendation:** a
snapshot-at-the-beginning (deletion) barrier would let allocate-black
objects go untraced; it changes compiled code's GC barrier. Threshold
tuning cannot close the gap.

## Measurements

Release builds, runtime precompiled per binary, instructions pinned to one of
CPUs 20 to 29. **splay fixed** (target/gcm/splay-fixed.js) is the Zoo's
splay.js running `SplaySetup()`, 3000 `SplayRun()`s and printing the RMS of
the pause samples (setup included; lower is better). Steps 1 and 2: splay
fixed -7.6% instructions. Only splay sweeps among the Zoo programs.

## Correctness checks

Default, `FERROSCRIPT_GC_SWEEP=1` (stress; also with
`FERROSCRIPT_GC_MIN_HOLE=16`) and `FERROSCRIPT_GC_INCREMENTAL=1`, each with
`FERROSCRIPT_GC_VERIFY=1`: the Zoo's 15 programs (each verifies its result;
rerun for every marking change, target/gcm/stress.sh), tests/js 620/620
under stress and `cargo test --lib` 474 passed (step 6).

## Remaining costs and next steps

- Splay's longest pauses are now its setup compactions while the heap
  grows (60 to 90 ms at 63 to 256 MiB) and sweeps (45 to 64 ms); a retry
  that does run the nursery still compacts (incremental finals 25 to 45 ms).
- Memory against QuickJS-NG (same host, unlocked): splay fixed peak RSS
  291 to 328 MB and 70k faults (QuickJS 160 MB, 40k); our faults are
  almost all first touches of the 256 MiB heap (84 MB live). Its scores
  there: Splay 2247, SplayLatency 4409, RMS 76k (ours about 6000, 6000,
  46 to 51k).
- Page (dom-shim + base, `--tiered`): 4 minor collections, no full one,
  2.8 MB promoted; `MinorCollection` is 1.3% of instructions. A nursery of
  half the room above the old space (2 MiB in the 4 MiB heap) made it 2
  minors plus a full collection: +2.5% instructions, dropped.
- Gaps under 4 KiB are lost until a compaction (splay: about 23 MB of
  180 MB free after a sweep).
- **EarleyBoyer** (16 MiB heap, 3 to 4 MB live): 1526 full collections
  and 12k minors promoting 3.6 GB in all; GC about 13% of cycles. Its peak
  RSS varies 81 to 248 MB between runs of one binary while the GC heap
  stays at 16 MiB: outside the GC heap, not attributed.
- `FERROSCRIPT_GC_MIN_HOLE` 256 to 2048 on splay: 26 instead of 27 full
  collections, instructions within run noise (about 1%); left at 4 KiB.
- Vendored wasmtime's unit tests cannot run (`cargo test -p wasmtime`: not
  a workspace member); target/gcm/ut extracts the bitmap helpers and their
  tests into a standalone `rustc --test` file.
- Tried and dropped: a Cheney-scan lookahead prefetch (EarleyBoyer +1.4%);
  growth stops and one-run nursery stops without incremental marking
  (binarytrees +1.7%); THP above 32 MiB; a shrinking nursery (EarleyBoyer
  faults 5.5k to 213k); survival counts carried across full collections.
- Profile of splay fixed before the mark-bit test (instruction samples):
  `Marker::drain` 22%, `slide_popcnt` 3.7%, `fs_string_write` (Wasm) 23%;
  out-of-line trace infos are not hot. Marking is the remaining cost (26
  full collections over 84 MB live in a 256 MiB heap).
- `FERROSCRIPT_GC_PREFETCH_MIN=BYTES` sets the prefetching threshold
  (`FERROSCRIPT_GC_PREFETCH=0` disables it); binarytrees (81 MB) is +0.2%
  instructions with it, so 128 MiB stays.
- Building: `scripts/agent-cargo.sh build --release` fails (it adds
  `--profile test262`); use `scripts/cargo.sh build --release --locked
  --offline` with this worktree's `CARGO_TARGET_DIR`. A CLI's first run
  after precompiling drifts up to 1% in instructions; compare later runs.
- The vendored wasmtime patch is regenerated only for the files this lane
  changes (target/gcm/refresh_patch2.py, from the pristine crate).
