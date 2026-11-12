# Tier-up compilation: cost, batching and caching

`run --tiered` interprets functions in tier 0 and compiles hot ones (1,000
entries and back edges) on background workers (docs/tier0-background-tierup.md).
This file measures what one tier-up compilation costs, then batches and caches
them. Measured on main c5799739 (release CLI) unless stated.

## Part 1: what a tier-up batch costs

`FERROSCRIPT_TIER_STATS=1` now prints one line per compiled batch
(`ferroscript-tier-up-compile`: functions, ids, Wasm, data and name bytes,
native code bytes, frontend and native thread-CPU milliseconds) and one per
installation (`ferroscript-tier-up-install`: link and entry-run thread-CPU
milliseconds on the guest thread). `FERROSCRIPT_TIMINGS=1` splits the
frontend into its passes. Deterministic tier-up
(`FERROSCRIPT_TIER_DETERMINISTIC=1`), default threshold:

| | app-vdom, 2 iterations | tooling-terser | octane-typescript |
| --- | ---: | ---: | ---: |
| batches / functions | 32 / 32 | 370 / 370 | 344 / 344 |
| functions compiled more than once | 0 | 0 | 0 |
| Wasm / native code bytes | 176 K / 397 K | 2.20 M / 5.06 M | 3.19 M / 5.84 M |
| frontend (worker CPU) | 164 ms | 2,035 ms | 1,945 ms |
| Cranelift (worker CPU) | 146 ms | 2,082 ms | 14,723 ms |
| link + install (guest CPU) | 13 ms | 153 ms | 138 ms |

Every request becomes its own module: the CLI's managed workers dispatch a
request as soon as a worker is free, and deterministic mode compiles each one
at the next safe point. Requests coalesce only while every worker is busy
(non-deterministic terser: 58 batches for 376 functions, 21 of them single).

Fitting cost against Wasm size over batches under 60 KB:

| per batch | fixed | per KB of Wasm |
| --- | ---: | ---: |
| frontend | 4.2–4.8 ms | 0.10–0.18 ms |
| Cranelift | ≈ 2 ms (the smallest batch is 2.2 KB of Wasm) | 0.63–0.95 ms |
| link (guest) | 0.39–0.41 ms | 0.013 ms per KB of data |

- **Frontend, fixed.** For a one-function batch the module-wide passes cost
  more than the function: per batch (terser, `FERROSCRIPT_TIMINGS`) lazy
  passes 2.1 ms (declaration printing 0.43, call protocol 0.38, lexical
  locals 0.32, encode 0.30, generator scan 0.29, numeric locals 0.28), table
  lowering 0.94 ms, emission 0.93 ms. Parsing and lowering the function is
  0.15 ms. The source is reparsed per batch; nothing is shared across batches.
- **Cranelift, fixed.** Each module carries again its unit-local helpers
  (`fs_unit_read_at`, `fs_local_call_enter/leave`, argument entries,
  `fs_dynamic_run/link`, `init`): about 2.2 KB of Wasm and 8–12 KB of
  native code for a one-function batch.
- **Linking, fixed.** Names, imports, a fresh 64 KiB guest page per module
  and instantiation: 0.4 ms of guest time per batch.
- **One outlier dominates typescript.** Its 47 KB `parseStatement` becomes
  one 284 KB Wasm function whose Cranelift compile takes 12–24 s of worker
  CPU (75% in regalloc2's backtracking allocator), while compiling the whole
  native program, this function included, takes 5.2 s on one thread. Not
  explained here; batching cannot help it, the cache does on later runs.

So for the typical one-function batch about 7 ms of the 10 ms it costs is
per-module overhead: frontend 4.5 ms, Cranelift about 2 ms, linking 0.4 ms.

## Part 2: batching

A request opens a batch instead of being dispatched at once. Later requests
of the same namespace join it until its window closes: 16 more hot-entry
crossings (new requests and the polls of pending functions, once every 256
of their entries), 32 functions or 32 KiB of source, or the end of the turn
(`finish_tier_up`). Then it is compiled as one module and installed as
before. Requests arriving while it compiles open the next batch. The window
is counted in crossings, not time, so a deterministic run's batches are
reproducible, and its cost is bounded: the first function of a batch runs
at most 16 × 256 more interpreted entries, and the polls stop as soon as it
is installed. `FERROSCRIPT_TIER_BATCH_WINDOW`, `_IDLE_WINDOW`, `_FUNCTIONS`
and `_BYTES` override the defaults; `WINDOW=0 IDLE_WINDOW=0` dispatches at
once, as before, with batches capped at 32 functions.

Workers that run beside the guest (the CLI's default) use a 2-crossing
window instead, which gathers a burst of simultaneous requests without
holding back an idle worker; requests arriving while every worker is busy
still coalesce, as they did before. Deterministic tier-up compiles at the
next safe point while the guest waits, so nothing coalesces behind a running
compile; it keeps the 16-crossing window. Time from a batch's first request
to its installation, first batch, five non-deterministic runs (ms):

| idle window | app-vdom ×1 | tooling-acorn ×1 |
| --- | --- | --- |
| 0 (dispatch at once) | 33 36 37 49 52 | 19 22 19 26 21 |
| 2 (default) | 26 22 21 21 22 | 20 23 20 22 38 |
| 16 | 74 65 69 65 31 | 81 85 34 35 75 |

Guest-thread CPU of the bursts does not separate these settings: repeated
runs of one unchanged binary differ by up to 25% (two copies of the c5799739
binary on app-vdom ×1: 87 and 108 ms). Medians of nine interleaved runs
(guest / worker ms): app-vdom ×2 base 204 / 228, window 2 225 / 212,
window 16 220 / 198; tooling-acorn ×1 734 / 566, 721 / 508, 753 / 479;
app-objects ×2 130 / 141, 129 / 136, 122 / 116.

The CLI no longer drains pending tier-up work after a page's last turn
(`host.rs`): nothing runs on that store afterwards, so that compile and its
installation were pure cost.

Window sweep, deterministic tier-up, whole-process instructions (no-batch
row: window 0, one function per batch):

| window | app-vdom ×2 | tooling-terser |
| --- | ---: | ---: |
| no batching | 3.85 G, 32 batches | 41.52 G, 370 batches |
| 2 | 3.37 G, 20 | 31.86 G, 138 |
| 4 | 3.19 G, 15 | 29.84 G, 92 |
| 8 | 3.00 G, 11 | 28.38 G, 60 |
| 16 | 2.86 G, 8 | 27.48 G, 41 |

Non-deterministic bursts (guest-thread / worker CPU ms, N minus 0, minimum
/ median of five, CPUs 9,10,25,26, end-of-turn drain removed in all rows):

| burst | no batching | window 8 | window 16 | window 32 |
| --- | ---: | ---: | ---: | ---: |
| app-vdom 1 | 107 / 254 | 90 / 136 | 86 / 108 | 86 / 102 |
| app-vdom 2 | 152 / 321 | 123 / 171 | 121 / 149 | 136 / 140 |
| tooling-acorn 1 | 634 / 918 | 479 / 391 | 489 / 359 | 485 / 346 |
| zoo-richards 15 | 95 / 150 | 51 / 65 | 52 / 64 | 51 / 65 |
| app-objects 2 | 90 / 143 | 74 / 86 | 75 / 79 | 74 / 72 |
| app-classes 2 | 56 / 121 | 63 / 107 | 58 / 94 | 61 / 97 |

Guest time does not grow with the window (fewer, larger installations
replace many small ones), and worker time keeps falling slowly past 16.

## Part 3: caching tier-up batches across runs

`units::tier_up_cache` stores each compiled batch in the private cache
(`FERROSCRIPT_CACHE_DIR`, `runtimes/`) and replays it in later runs:

- **Store.** After a worker compiles a batch it writes the serialized native
  code (`…-T<identity>-<content hash>.cwasm`), a link record (`….tier`: the
  batch's sorted ids, the relocatable unit's data, names, Wasm and the
  canonical names whose offsets the code embeds) and appends the batch to the
  program's index (`….tierindex`, at most 4,096 entries, newest kept). The
  record names the native file by content, so concurrent writers cannot pair
  one compile's code with another's metadata. The frontend records the
  embedded names (`compile_background_tier_up_tracked`) only when a cache is
  in use.
- **Identity.** Executable build (its path and inode token, as the unit
  cache), engine compatibility hash, variant, options and environment
  switches, the program's native digest (every script's text and every
  descriptor: capture-slot layouts, contexts, batches), the namespace base,
  and per record the batch's ids and tier. Tier-up units are position
  independent (data and code-table indices are imports resolved at linking),
  so the store's data and table sizes are not part of it.
- **Replay.** A namespace reads its index once, at its first request. When a
  function becomes hot and a stored batch contains it whose functions are all
  still cold (none installed, cancelled or pending), that batch is queued
  whole and dispatched at once; the worker maps its native code and link
  record instead of compiling. Its siblings are installed with it, as a
  coalesced batch's are. Replaying stored batches rather than recomputing
  them makes hits independent of the timing that formed them.
- **Stable names.** From the first tier-up installation on, requests compile
  against the canonical names linked before it, frozen. Names registered by
  tier-up units get offsets that depend on installation order; code
  embedding them failed validation in a later run (7 of 15 acorn batches
  before this rule, none after). A unit using such a name carries its own
  copy, which linking resolves to the canonical one.
- **Validation.** Before linking, the store checks that every embedded
  canonical name is at the recorded offset (`validate_native_names`, as the
  lazy native cache does). Otherwise the batch is recompiled: it returns to
  the queue as an ordinary request. A changed script, function, layout,
  build or engine is a different identity, so it never reaches validation.
- **Bounds and lifetime.** Files share the unit cache's 512 MiB budget and
  its oldest-first eviction, and the build token in their names lets
  `FileStore::retire` drop older builds. Records are capped at 64 MiB and
  native code at the unit limit. In the process only one decoded index per
  namespace is kept, with its tier-up queue. `FERROSCRIPT_TIER_CACHE=0` (or
  `FERROSCRIPT_LAZY_NATIVE_CACHE=0`) disables it, as does a host whose
  `dynamic_disk_cache()` is false; eval and `Function` namespaces are not
  cached.

Library tests use a cache only when a test asks for one (a thread's own
directory and build tag) or `FERROSCRIPT_TIER_CACHE_TEST_DIR` is set.
Regressions: `tier_up_cache_replays_batches_and_misses_when_anything_changes`
(second run loads its batches; text changed elsewhere, a changed function in
the batch and another build tag compile afresh with correct output) and
`tier_up_cache_keeps_parent_layouts_and_shared_function_text_apart` (one
inner function text over parents laid out differently, one function text in
two scripts, run alternately against one warm cache).

## Results

Base is c5799739; "new" is 6739bb74 (all three parts). "First run": the
tier-up cache is empty (the runtime and program unit are cached, as in every
row); "second run": the same script again. One cache directory per workload
and configuration.

Deterministic tier-up (`FERROSCRIPT_TIER_DETERMINISTIC=1`), whole-process
instructions of the N-iteration file, CPU 9, with `FERROSCRIPT_TIER_STATS=1`
for the batch counts. Every digest matches the base run.

| Workload | base | new, first run | new, second run | native `run` (survey) |
| --- | ---: | ---: | ---: | ---: |
| octane-typescript | 118.67 G, 344 units | 105.37 G, 41 | 21.62 G, 41 (all loaded) | 12.8 |
| tooling-prettier | 47.61 G, 385 | 32.83 G, 38 | 18.69 G, 38 (all loaded) | 14.9 |
| octane-box2d | 43.48 G, 164 | 36.21 G, 14 | 15.31 G, 14 (all loaded) | 14.3 |
| tooling-terser | 41.52 G, 370 | 27.33 G, 40 | 11.52 G, 40 (all loaded) | 9.3 |
| tooling-uglify | 31.75 G, 282 | 21.29 G, 37 | 6.68 G, 34 (32 loaded) | 5.3 |
| tooling-acorn | 22.99 G, 144 | 17.10 G, 15 | 13.37 G, 15 (all loaded) | 10.5 |
| app-vdom | 13.22 G, 38 | 11.98 G, 9 | 10.30 G, 9 (all loaded) | |
| app-objects | 13.02 G, 21 | 12.98 G, 7 | 11.72 G, 7 (all loaded) | |
| zoo-richards | 9.84 G, 20 | 9.00 G, 3 | 8.42 G, 3 (all loaded) | |

Units are linked tier-up modules (one per batch); functions compiled more
than once: none in any run. Tier-up worker CPU (frontend + Cranelift) in the
first run: typescript 18.3 → 16.1 s (its `parseStatement` alone is 12 s or
more), prettier 2.66 → 1.11 s, terser 2.93 → 1.39 s, uglify 2.64 → 1.28 s,
box2d 2.38 → 1.51 s, acorn 0.90 → 0.40 s; zero in the second runs.

Without deterministic tier-up: guest-thread / tier-up-worker CPU ms from
`/proc/PID/task/*/schedstat`, N minus 0, median of three (five for the
bursts), CPUs 9,10,25,26, configurations interleaved. Runs of one binary
vary by up to 25% on this host; the worker columns and the second-run guest
columns are well outside that.

| Workload | base | new, first run | new, second run |
| --- | ---: | ---: | ---: |
| octane-typescript | 3459 / 24838 | 3186 / 5451 | 2391 / 2328 |
| tooling-prettier | 2492 / 2347 | 2510 / 2337 | 2176 / 25 |
| octane-box2d | 2177 / 2946 | 2104 / 2874 | 1401 / 9 |
| tooling-terser | 1517 / 2391 | 1546 / 2038 | 1236 / 446 |
| tooling-uglify | 1065 / 1576 | 1041 / 1554 | 853 / 368 |
| tooling-acorn | 1219 / 855 | 1171 / 718 | 1040 / 9 |
| app-vdom | 1176 / 337 | 1133 / 287 | 1063 / 6 |
| app-objects | 641 / 130 | 633 / 163 | 570 / 3 |
| zoo-richards | 614 / 114 | 460 / 99 | 562 / 2 |
| app-vdom ×1 | 147 / 211 | 112 / 166 | 62 / 20 |
| app-vdom ×2 | 173 / 206 | 143 / 191 | 94 / 4 |
| app-objects ×1 | 81 / 81 | 68 / 101 | 46 / 7 |
| app-objects ×2 | 123 / 137 | 79 / 111 | 77 / 16 |
| app-classes ×1 | 43 / 67 | 38 / 68 | 24 / 7 |
| app-classes ×2 | 78 / 134 | 74 / 108 | 48 / 33 |
| tooling-acorn ×1 | 717 / 528 | 678 / 486 | 540 / 6 |
| tooling-acorn ×2 | 1021 / 815 | 1026 / 763 | 811 / 10 |
| zoo-richards ×1 | 8 / 58 | 7 / 4 | 9 / 4 |
| zoo-richards ×2 | 14 / 60 | 14 / 16 | 14 / 16 |
| zoo-richards ×15 | 66 / 77 | 77 / 86 | 28 / 1 |

Non-deterministic first runs already coalesced while both workers were busy,
so batching saves less there; much of the first-run worker saving on
typescript is the end-of-page drain no longer finishing its 20-second
`parseStatement` compile at exit. That compile also explains typescript's
second-run worker time: when the run ends before it finishes, nothing is
stored, and the next run starts it again. Terser's and uglify's remaining
second-run compiles are requests whose stored batches overlap functions
already installed from another stored batch (non-deterministic runs store
differently composed batches; replay needs all members cold).

Unchanged elsewhere (whole-process instructions, base / new): native `run`
app-vdom 9.6196 / 9.6196 G, tooling-acorn 10.6478 / 10.6478 G, zoo-richards
7.8351 / 7.8351 G; interpreter only (`FERROSCRIPT_TIER_THRESHOLD=inf`)
32.7276 / 32.7275 G, 31.8783 / 31.8782 G, 28.1033 / 28.1033 G. The tiered
page (`page.js`, deterministic): cold 8.064 / 7.961 G, cached 0.344 /
0.244 G, same output.

Memory, peak RssAnon sampled every 2 ms (median of three): app-vdom ×2
native 9.7 MiB, tiered base 24.0, new first run 24.0, new second run 10.5;
tooling-terser 16.0 / 72.0 / 71.5 / 57.2. Cache directories after the
deterministic runs: tier-up files 0.2–8.3 MiB per workload (typescript 83
files, 8.3 MiB; terser 81, 5.6 MiB; app-vdom 19, 0.7 MiB) beside 15–30 MiB
of runtime and program units.

## What remains

- **The giant function.** typescript's `parseStatement` (284 KB of Wasm)
  takes 12–24 s of Cranelift in a tier-up unit but at most 5.2 s inside the
  whole native program. Neither Wasmtime's inlining thresholds
  (`FERROSCRIPT_INLINE_SMALL=0`, `FERROSCRIPT_INLINE_SUM=0`) nor the frozen
  name snapshot change it; 75% is regalloc2. Splitting such bodies or a
  cheaper allocator for very large tier-up functions is the next lever.
- **Per-module frontend.** Batching amortizes the 4.5 ms of fixed frontend
  work per module; making those passes proportional to the unit's own
  functions would also help one-function batches.
- **Calls between batch members** still go through the call protocol:
  closures created by the interpreter carry no static callee, so the
  direct-call pass finds none even inside one batch.
- **Replay granularity.** A stored batch is replayed only if all its
  functions are cold. Non-deterministic runs store overlapping batches; a
  per-function index of the newest batch, or compiling replay misses into
  batches aligned with stored ones, would raise the hit rate.
- **A persisted hot set** (out of scope here) would let the second run
  install stored batches before their first function crosses the threshold:
  the interpreter's share before installation (the first-run interpreter
  time) would mostly disappear. From docs/tier0-capture-slots.md's
  breakdown that share is 8–17% of a first tiered run; it is an estimate,
  not measured here.

## Checks

On 6739bb74 (this file's last commit adds only documentation):
`FERROSCRIPT_JS_VARIANTS=default,unoptimized` js_regressions 1,376 passed,
0 failed; `--lib` 480 passed, 0 failed, 22 ignored; `tier0_js_corpus` with
`FERROSCRIPT_CHECK_ENCODE=1` and both variants: threshold 2, 1,376 cases,
7,042 compilations, failures=0; infinity, 0 compilations, failures=0;
`tier0_independent_js_corpus` at infinity, 1,376 cases, 0 regressions;
`scripts/agents.py check` passes.

The library corpus uses the synchronous tier-up path, so it was also run
with managed workers (`FERROSCRIPT_TIER_ASYNC=1`) against one tier-up cache
(`FERROSCRIPT_TIER_CACHE_TEST_DIR`), threshold 2, encode check, both
variants: deterministic cold (519 batches compiled), warm twice (148 loaded,
2 stale and recompiled, 360 compiled, each time) and non-deterministic warm
(151 loaded, 1 stale): failures=0 in all four. In a 96-case subset the warm
run loaded 15 of 17 batches; the two compiled ones belong to eval code
(`oxc-tiered-eval-classes.js`), whose namespaces are not cached.

## Warm runs: compiles lost at exit (2026-11-11)

On a warm burst (`app-objects-i1`), `FERROSCRIPT_TIER_STATS` reports only
hits: 6 to 9 cached installs and no compiles. The tier-up workers still did
real work, and the reason is that a stats line is printed only when a
compile finishes.

- **What happens.** The last batch or two are requested late in the run.
  Their compile builds the runtime view on the worker
  (`runtime_view_seeded`, manifest and `unit_baseline`, so
  `jawsm::wasm::generate_module` and tarnik WAT building) and runs the
  frontend. The process exits first, so the batch is never stored. It misses
  again in the next run, and in every run after that.
- **How it was found.** Phase markers on the worker (branch
  `exp/tier-bt`):
  - tickets 1-6 hit;
  - ticket 7 misses, followed by `runtime_view_seeded`, two manifest index
    decodes, `Runtime::baseline` and `WatFunction::new`;
  - the same in every run after eight warm-ups.
- **What a hit costs.** A hit is already a lookup and a load. With misses
  skipped (an experiment), the workers' share of instructions, sampled
  without throttling (`-c 5000000`), fell from 6.2% to 0%. So loading
  cached batches is negligible, and all of the workers' cost on a warm burst
  was the lost compile.
- **`FERROSCRIPT_TIER_SETTLE_MS=N`** (50 ms by default in the CLI, set in
  src/main.rs; off for library users and embedders; 0 turns it off). At the end of a page,
  the host waits up to N ms for compiles already running, which the workers
  then store. It installs nothing and starts nothing new
  (`embedding::settle_tier_up_compiles`). After one or two runs that wait
  (about 15 ms at exit each), every batch hits.

Warm burst, 40 runs each, two passes, `perf stat -r 20` for the counts:

| | Lost compiles (today) | Settled cache |
| --- | ---: | ---: |
| Instructions | 509.7 M | 472.7 M (−7.3%) |
| Minor faults | 4,205 | 3,270 (−22%) |
| User ms | 28.7-29.5 | 25.8-26.0 |
| System ms | 7.2-8.0 | 5.9-6.3 |
| Wall ms (median) | 32.2-32.3 | 31.0-31.2 |
| Peak RssAnon | 14.2 MiB | 11.7 MiB |
| Peak RssFile | 37.1-37.4 MiB | 29.8-29.9 MiB |

The page tiers nothing up, so it is unaffected.

The cost of settling is a wait at exit: about 15 ms in the run or two
before the cache settles, and up to N ms whenever a run's late batches are
new. A host that runs the same programs repeatedly (the CLI, a test runner)
gains. A browser tab that is closing should not wait, so this belongs to
the host: an embedder calls `settle_tier_up_compiles` where waiting is
acceptable.
