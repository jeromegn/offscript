# Explicit memory trim

Call `embedding::trim_memory` when a tab backgrounds or the host receives memory
pressure, after a guest turn returns. It accepts the host's existing Store context
and its Offscript runtime instance (the whole artifact for standalone/HTTP).
A Wasm stack check rejects calls from guest imports, before changing anything;
no call-hook installation or per-request bookkeeping is required.

```rust
pub fn trim_memory<T: embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
    level: embedding::TrimLevel, // Light or Full
) -> anyhow::Result<embedding::TrimReport>;

// In native_allocator:
pub fn purge_unused_memory() -> native_allocator::AllocatorPurgeReport;
```

Light trim performs no collection and executes no guest code. It advises away
whole unused GC pages beyond allocated extents, queued dead large-ArrayBuffer
runs, known free eval arena regions and the arena's unused tail. Dead-buffer
notices remain queued, marked zero-filled: the next ordinary runtime poll still
adds them to its free list. Partial live pages and file-mapped placed data are
skipped by the existing discard path (`wasmtime::offscript_file_mapped`).
External buffers' foreign memories are never discarded.

Full trim first calls the existing `gc(None)`, which requests a **full**, synchronous
collection, then performs the light steps, including discarding the now-empty
nursery and free old-space pages. It blocks the caller for the collection and
maintenance; earlier GC measurements were 0.5–0.9 ms per MB of live data. Neither
level reduces logical memory capacity, so later allocation may fault pages back
in without growing the heap again. Light cost includes bounded cache destruction
and a residency page-table walk; it is not a constant-time operation.

`TrimReport` contains successful discard-range bytes (`gc_heap_bytes`,
`linear_memory_bytes`), estimated evicted cache weight (`cache_bytes`),
`resident_before_bytes`, `resident_after_bytes`, and `duration_micros`.
Discard bytes can include already nonresident pages. Cache weights are estimates,
not a measured RSS reduction: other stores/workers can retain shared references.
Resident estimates use Linux `mincore`, bounded 4 KiB stack scratch, deduplicate
aliases, and cover the GC mapping and runtime/auxiliary-engine linear mappings.
They exclude native allocator capacity, compiled code/metadata, host roots and
foreign memories; they are not total process RSS. Unsupported OSes report `None`.

## Cache and execution state

| Scope / cache | Trim action |
| --- | --- |
| Store: bounded runtime export/import lookup and argument scratch | Drop storage; reconstruct on demand. |
| Store: eval expression lookup (128 entries, 1 MiB placed-data budget) | Drop lookup index; retain bytecode and cumulative byte budget. Repeated trims cannot reset the budget and grow permanent data without bound. |
| Store: linked eval units, names, function-site data, lazy programs, stack traces, promotion hints, profiling history | Retain: code, identity, suspended frames or host-visible records can depend on them. |
| Engine: process module-unit reuse list (256 units / 64 MiB data + Wasm) | Evict this exact Engine's entries. |
| Engine: compiled external/shared-memory accessors and optional built-in engines (four Engines each) | Evict cache references for this Engine; installed instances/table slots remain usable. |
| Engine: fixed-entry modules (eight entries process-wide) | Evict this Engine's cache references. |
| Process: deferred symbolic bodies (256 / 4 MiB) and stored-body staging (32 MiB records) | Evict; installed bytecode is independent. Worker-held Arcs remain valid. |
| Compiler: immutable runtime metadata/views, idle preparation scratch, disk caches | Retain; normal preparation expiry and existing cache budgets still apply. |
| Store: tier-up pending/coalesced requests, running/ready compiles, stable names and installed code | Retain; trim neither cancels, waits for, nor installs tier-up work. |

Shared-cache locks use `try_lock`: a cache currently being populated may be
skipped. Other stores may repopulate it immediately. Suspended generator/async
frames and their bytecode remain rooted by the existing runtime rules; trim does
not release native instances or their code.

A full trim has the same weak/finalization behavior as an ordinary full
collection. Rust externref finalizers enqueue death notices; JavaScript
FinalizationRegistry callbacks wait for the next ordinary runtime job checkpoint,
not the trim call. WeakRef targets are weak: the collector clears the slot of a
dead target, and a target is held strongly only on the agent's kept-object list
from construction or a successful `deref()` until the next job boundary
(ClearKeptObjects; `docs/weak-references.md`). A trim clears dead WeakRef slots
like any full collection, but does not itself clear the kept-object list.

## Allocator ordering and serve

The embedding entry never purges an allocator: this library selects none.
After engine trim, hosts using this build's `native_allocator::NATIVE_ALLOCATOR`
may call `purge_unused_memory()`. It reuses the all-arena jemalloc purge (including
oversize) or the existing glibc `malloc_trim(0)` wrapper. The report states support,
the backend's boolean result, jemalloc resident statistics before/after, and their
saturating difference where available (the current CLI jemalloc build does not
provide these statistics, so its byte fields are `None`). Other threads' tcaches
are not flushed.
A system-allocator host linked with the jemalloc feature must use its own purge,
or the explicitly glibc-only `release_system_unused_memory()`, instead.

For every other host: **engine trim first, then the host allocator's purge**.
The latter can return the native capacity released by cache eviction. The older
preparation-release API also invokes a glibc purge and is not called by trim.

`serve --memory-details` enables the operator endpoint
`POST /__offscript/diagnostics/trim?level=light|full` (default light). Each worker
trims between dispatches; then the CLI purges its selected allocator on the
blocking pool and returns worker and allocator reports. One admission permit
bounds pending snapshots/trims, including after client timeout. Ordinary
`--gc-idle-ms` retains its 64 KiB headroom and warm caches using the same GC-page
helper; `--native-heap-idle-ms` retains its glibc-only idle/barrier policy and now
calls the shared allocator purge wrapper.

## Page teardown and tier-up

Already dispatched managed jobs own their Engine, source/name snapshots and
cache identity, not a Store. Dropping the Store drops its completion receiver;
the worker still finishes and `TierUpRequest::compile_native` writes successful,
cache-eligible code **before** sending completion. Failed sends lose installation,
not the cache write. Undispatched coalesced requests disappear with the Store;
eval/Function namespaces and hosts disabling the disk cache have no such write.
Process exit can interrupt workers, which explains the CLI's lost late compiles.

A browser can drop the Store promptly and let dispatched work finish. Optionally
call `settle_tier_up_compiles(&mut store, bound)` immediately before teardown when
cache completion before a deadline matters. It drains completed results without
installing them or dispatching more work; use it only when retiring the Store,
not as a trim step for a page that will resume. It does not cancel work exceeding
the bound. `finish_tier_up` instead waits, dispatches and installs all pending work.

## Measurements (2026-11-11)

Release library probe `embedding::memory_trim_tests::memory_trim_measurements`,
three fresh processes after a discarded cold preparation, pinned to CPU 2,
8 GiB scopes. Each runs `shared-bench/page.js`, then light followed by full;
larger cases retain 200,000 / 800,000 objects with 64-character strings and drop
a touched 64 MiB ArrayBuffer. Pre-trim GC occupancy is about 40 / 155 MiB.
These use the embedding test engine, not the CLI heap preset. Medians:

| Store / level | Time ms | GC / linear discard MiB | Cache weight MiB | Tracked resident MiB before → after |
| --- | ---: | ---: | ---: | ---: |
| page / light | 0.113 | 4.72 / 3.72 | 1.07 | 13.16 → 12.91 |
| page / full | 2.233 | 5.16 / 3.72 | 0 | 12.91 → 12.48 |
| 200k / light | 0.370 | 23.77 / 0.11 | 0 | 113.87 → 113.87 |
| 200k / full | 18.625 | 25.13 / 64.11 | 0 | 113.87 → 48.52 |
| 800k / light | 4.898 | 100.71 / 0.11 | 0 | 287.98 → 228.94 |
| 800k / full | 88.681 | 109.19 / 64.11 | 0 | 228.94 → 156.46 |

Full-trim process RssAnon medians were 49.97 → 49.54 MiB (page),
155.30 → 90.13 MiB (200k), 274.88 → 208.85 MiB (800k). Collection can touch
previously nonresident live pages, so process and mapping deltas need not match
or equal discard ranges. The isolated correctness test drops both a large GC
burst and a 64 MiB buffer: tracked residency 137.82 → 1.69 MiB and process
RssAnon 442.16 → 306.14 MiB, with a real RSS-fall assertion allowing 32 MiB noise.

Cold native compilation in the discarded first probe retained about 1.6 GiB
process RssAnon, versus about 50 MiB for the warm page probes. That is preparation
and allocator memory, separate from the Store mappings reported here; trim does
not claim to release all process memory. No allocator purge was included in these
engine-only measurements. Light pressure trim adds no cost to ordinary turns;
its temporary memory is bounded scratch and moved existing free-list storage.

The release CLI operator smoke test served eight 1 MiB POSTs (two workers,
16 MiB temporary buffer per request, idle GC disabled), accepted both trim levels,
rejected GET/invalid levels, and served another request afterwards. Full trim
reported 16 MiB linear discard per worker; each worker's tracked residency fell
from about 23 MiB to 0.66 MiB. Its separate native purge control succeeded;
allocator byte counters were unavailable. The server was terminated by its PID.

### Standalone `run` process exit

The CLI's `run` command defaults to a non-returning process-final ownership
boundary. It completes guest/error checks, the existing tier settle deadline,
explicit body-cache writes and output flushing, then calls `std::process::exit`.
Stores keep their Engine/Modules alive until the OS reclaims the process;
redundant Store/metadata destruction is skipped. Worker queues still receive
normal cancellation/release, and C atexit hooks (including jemalloc statistics)
still run. Perf-map entries are written directly as functions are registered.
Load/GC/retention/direct-call diagnostics are emitted before the boundary.

`OFFSCRIPT_RUN_FAST_EXIT=0` forces full teardown for leak checking and tests.
This environment variable alone never enables retention in library use: only
the CLI's explicit non-returning `cli_process_exit::run` boundary can do so.
`serve`, REPL, compiler commands, Store drops and all trim/release APIs in a live
embedder retain full cleanup. The optimization cannot remove kernel process
address-space teardown. The tier settle deadline is unchanged: outstanding
compilation beyond that deadline can still be abandoned as before.
