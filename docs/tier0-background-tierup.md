# Background tier-up embedding API

Work in progress on `agent/tier0-bg-tierup`; tiering and background compilation
remain opt-in. The CLI keeps synchronous lazy/tier-up compilation. Independent
script units belong to `agent/tier0-units` and are outside this lane.

The page-thread cost previously included parsing/lowering/passes, Wasmtime and
linking on every hot function's first native call. Only linking needs the Store.
The background path records one hot batch, sets its bytecode threshold to infinity
and returns to interpretation. Recursion and repeated entries then take the
existing interpreter-only fast path without allocation or another host crossing.
There is no OSR: active frames finish in tier 0, suspended generator/async frames
keep their saved interpreter continuation, and future calls heal old closures or
use installed native code directly at closure creation.

Bowser should call these `ferroscript::embedding` APIs:

```rust
// Page thread, after enable_dynamic and before initial scripts execute:
enable_background_tier_up(&mut store, 64)?;

// Between guest turns, drain into a bounded worker pool:
for request in take_tier_up_requests(&mut store)? {
    let ticket = request.ticket();
    // Move request and a clone of this Store's Wasmtime Engine to the worker.
    let result = request.compile(&engine, |engine, wasm, full| {
        // Existing host native cache / bounded isolated native compiler.
        // full is true; the returned Module must belong to engine.
        compile_native_on_worker(engine, wasm, full)
    });
    // Send (ticket, result) to the page thread. Drop request after compiling.
}

// Page thread, between turns:
match result {
    Ok(compiled) => { install_tier_up(&mut store, compiled)?; }
    Err(error) => { cancel_tier_up(&mut store, ticket); /* report host diagnostic */ }
}
```

`request.compile` runs the Ferroscript frontend on the compiler-thread stack and
calls the supplied native compiler on the worker. No Store, Caller, instance,
GC root or browser capability crosses threads. Requests share immutable Program
and canonical-name snapshots. Generated code relocates new data and table indices
at installation; existing Scope keys and names remain stable in their realm.
Intervening runtime name creation, eval/Function, linked code and other completed
requests therefore do not stale a placement. A result is bound to one realm ID
and ticket; foreign, cancelled and already installed tickets return false before
mutating Wasm. No worker performs guest mutation.

Queued batches of one namespace coalesce into one frontend/Wasmtime module at
`take_tier_up_requests`. Draining once per event-loop turn captures bursts without
adding a host call per batch. Requests already in flight cannot grow; a later
burst becomes another ticket and can finish in either order. Distinct Scope-layout
stubs sharing a bytecode header/counter join the same request, so releasing that
header after installation cannot cause an alias to compile synchronously. One
linear directory scan per drained namespace finds these variants; no such scan
runs at a hot entry. Compiled variant count is bounded by the program's function
count, independently of the pending-batch limit. Native-only lazy
fallback bodies still compile synchronously because they have no interpreter to
run. The background branch is reached only on an actual hot interpreted entry.

The limit is 1–256 pending batches, queued plus dispatched. Overflow functions
continue interpreting and retry after another threshold's worth of calls; there
is no unbounded overflow queue. The host must also bound its worker/result queues
and install completed results regularly. Cancellation removes pending bookkeeping
and leaves affected functions interpreted for the realm's lifetime, avoiding
retry/error storms. Cancel before dropping an unwanted worker result. Store
teardown drops all pending bookkeeping immediately; worker-held source/name pins
last until the host cancels/finishes that job. Dropping a request alone does not
notify a live Store: use its ticket. Frontend work already running is cooperative;
this API does not forcibly terminate Rust threads. A host can cancel its isolated
native compiler using the existing callback. Compiler errors do not become JS
exceptions. Linking/trap errors can partially mutate the realm and require
teardown, matching existing dynamic-link policy.

Successful installation releases pending Program pins and worker metadata. Data,
site cells and native code have the existing Store lifetime; each coalesced module
currently allocates at least one 64-KiB guest page. The canonical-name cache uses
Arc copy-on-write: a growing name table can copy its previous snapshot while a
worker holds it. No source is copied per request and snapshots are taken once per
drain. Cancelled bytecode headers stay at infinity; no extra GC roots are kept.
`enable_lazy_profiling(true)` additionally enables `take_tier_up_totals` clocks for
request enqueue, snapshot and install page-thread times. It does not retain
source or detailed per-request histories.

Validation, timings, memory/code-size checks and checkpoint status will be added
below after the threaded harness and lane gates finish.

## Measurement checkpoint in progress

The integration baseline `df7abc8a` and `test262/trunk` were merged before the
checkpoint runs. The direct worker harness passes in shipping and unoptimized
compiler modes, including two outstanding bursts installed in reverse order,
shared-counter Scope variants, no synchronous fallback for new closures or
suspension, compiler error/cancellation, late results and Store teardown.

Three alternating processes per policy, CPU 2, release settings, cached shared
runtime and fixed engines, no page-unit/native-hot-body cache:

| Workload | Threshold | Synchronous waits (ms) | Background page thread (ms) | Worker (ms) |
| --- | ---: | ---: | ---: | ---: |
| Hot-loop microbenchmark | 10,000 | 11.134 | 0.079 | 11.295 |
| dom-shim + base.js load | 1,000 | 20.749 | 2.359 | 20.249 |
| 60-function burst | 10,000 | 401.048 | 0.184 total | 21.212 |

Page-thread time sums enqueue, snapshot and installation; worker time is excluded.
The burst makes **60 threshold requests but one frontend/native compile**, saving
both worker round trips and repeated compiler/native-module setup. Base.js alone
makes **zero** requests at Bowser's threshold 10,000; the 1,000 row deliberately
uses the existing cold-load threshold to measure its one actual promotion.
Snapshotting canonical names dominates its page-thread work (2.105 ms); the
micro/burst snapshots take 0.003 / 0.024 ms. Long turns still interpret until a
between-turn installation; no OSR or mid-turn installation is implied.

Micro peaks are 63.57–64.17 MiB synchronous and 63.59–64.01 MiB background; base
peaks are 395.20–398.18 / 398.33–398.56 MiB, and burst peaks 68.77–68.95 /
68.02–68.07 MiB. These mixed compiler/load peaks do not establish a resident-memory
reduction. The probe uses the system allocator; do not compare its peaks directly
with the CLI's jemalloc receipts. Compiler views/names caches retain their existing
bounded lifetimes, and native code/data still live with the Store.

The first async Zoo instruction run has zero timed interpreter entries or
compilations, but **Richards is +5.157%**, above the unchanged 5% gate. Its ordinary
synchronous tiered control is +4.408%. Other async rows are RayTrace +0.551%,
Navier-Stokes +0.116%, DeltaBlue +2.896%, Splay -32.250% and Crypto -0.206%.
The counter difference is repeatable; it is not dismissed as wall-time noise.
The native backend loads immutable scalar imports without readonly/movable
flags, unlike its non-moving reference path. Commit `820295c5` preserves those
facts for scalar/funcref loads, allowing imported site addresses to be reused
across helpers and loops. Mutable globals retain their previous flags; import
matching requires equal mutability. The threaded harness and infinity corpus
(690 cases, 4,808,240 entries, zero compilations) already pass this follow-up.
The final threshold-2 corpus and release Zoo probe remain running at this point.

Before that backend follow-up, source-cold load instruction medians are
**14.816 G Full embedding / 13.578 G quick embedding / 14.860 G actual CLI**,
matching the integration's 14.817 / 13.574 / 14.860 G within 0.03%. Wall times
(2.405 / 2.655 / 2.253 s) are loaded-host observations, not a new two-second claim.
All load markers match. All seven default-off portable Wasm hashes match the
integration receipt; the user's byte-identity waiver skips the release perf gate.

The selected Test262 directories have identical passing sets in shipping off,
shipping 2 and unoptimized 2: **6,384 / 6,386 variants**. Both variants of
`language/statements/try/completion-values.js` fail identically in every mode.
Passing-set SHA-256 of sorted compact JSON `(path, mode)` pairs is
`f09d2e78415b928e28d8596ba8152fe9facb476d301bbceffa8a2c312fe73990`.
The expanded final off/0/infinity/2 matrix remains the separate final integration
gate, not this lane's checkpoint. A later section will freeze the final receipt.

Reproduction and raw work are `bench/tier0/background.py`, the optional
`TIER0_STEADY_BACKGROUND=1` mode of `examples/tier0_steady.rs`, and
`target/bg-tierup/`. Background timing data is under
`target/bg-tierup/perf-final/background/results.json`; the pre-follow-up async
and synchronous Zoo comparisons are `perf-final/steady-{background,sync}.json`.
