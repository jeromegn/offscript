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
