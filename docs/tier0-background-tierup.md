# Background tier-up embedding API

Tiering remains opt-in. The CLI's `run --tiered` uses lazy background workers
and installs completed native code mid-turn. Default runs and ordinary `--lazy`
keep their existing synchronous policy. There is no on-stack replacement.

## Managed workers and mid-turn installation

Bowser can use the same bounded pool as the CLI:

```rust
// Page thread, after enable_dynamic, before running scripts:
enable_background_tier_up_workers(&mut store, 64, 2, false,
    |engine, wasm, full| compile_native_on_worker(engine, wasm, full))?;
// Existing dynamic-compiler host crossings poll and install automatically.
// A host can also poll at its other safe points through a Store or Caller:
poll_tier_up(&mut store)?; // nonblocking
// At a turn boundary, either poll again or optionally wait for all work:
finish_tier_up(&mut store)?;
```

The native callback is `Send + Sync + 'static`, receives the Store's Engine,
and must honor `full=true`. No Store or browser capability crosses threads.
Workers, bounded completion channels and compiler views are created only on the first hot
interpreted request. Up to the configured worker count is dispatched; other
namespaces coalesce in the bounded Store queue. Results cannot outgrow the
in-flight count. The dedicated Rayon pool runs both the frontend and Wasmtime
native compiler; it does not submit native work to the process-global pool.
Store teardown drops channels and bookkeeping without joining
workers; running jobs finish and discard late results. Their compiler views die
with the worker threads. Errors cancel the ticket and keep interpreting.

Managed pending functions reset their existing heat counter with a threshold of
256, instead of infinity. Thus future entries reuse the existing hot-entry host
crossing to check a completion atomic. The idle poll takes no lock and allocates
nothing. Completed results are linked only on the Store thread. No host crossing
is added to back-edges: their existing heat recording stays entirely in Wasm.
A loop without function entries or other host crossings waits until a later
safe point or the turn boundary; its active frame cannot benefit without OSR.

Installation uses the synchronous lazy link/publication protocol. It appends
data/code and publishes body slots; it never rewrites active interpreter register
windows or continuation records. Active frames retain their original bytecode,
old closures heal on future calls, and suspended generator/async frames resume
their saved interpreter continuation. Strict mode is saved/restored around the
installer. Relocation, realm IDs, single-use tickets, alias-header expansion and
stale-result checks are shared with the manual API below.

The indexed lazy body cache is agent-wide, matching lazy IDs, bytecode headers and the
code table. A result can therefore publish while another JS realm is current.
Only code/strict metadata is shared: closure creation and invocation retain the
closure's own scope, identity and realm. Per-realm body caches could lose a
publication after its agent-wide header had already switched to native mode.
Unindexed configurations retain their realm-local Function wrappers and use
the existing synchronous fallback, avoiding new roots that keep dead realms.
The manual unindexed queue still installs only between turns.

CLI controls:

- `FERROSCRIPT_TIER_THREADS`: 1–32 workers, default compiler budget capped at 2;
  zero/unset uses automatic selection. `FERROSCRIPT_COMPILER_THREADS` retains its
  existing role as the per-frontend-pass budget and supplies the default cap.
- `FERROSCRIPT_TIER_DETERMINISTIC=1`: one worker, waiting for outstanding work
  at the next host safe point (also enforced by the managed API). This exercises
  the same installation path with
  reproducible dispatch order for regression tests.
- `FERROSCRIPT_TIER_ASYNC=0`: diagnostic synchronous comparison for `--tiered`.
  `=1` enables managed workers for embedding/test harnesses at `enable_dynamic`.
- `FERROSCRIPT_TIER_CPUS=12,13` (Linux): optional worker affinity, one listed
  CPU per worker, round robin; the guest thread keeps its original affinity.

Large uncached CLI preparations carry their existing native-view allocator
release callback to the first managed job. The preparation thread's deferred
callback alone cannot reclaim at that boundary: the background worker owns a
different Runtime view. The worker requests the same release after restoring
its first native view, before lowering the hot batch. This releases unused
preparation capacity without changing the live Program, canonical names, code,
or guest pages. A script without native work starts no pool and does not run
the deferred native-view callback.

`run_lazy_program_with_reclaimers` and its owned variant can therefore invoke
the second callback on a managed compiler thread. Use a process-wide unused-page
release when the reserve belongs to another thread. The managed embedding API
continues to leave allocator policy to the host. `FERROSCRIPT_LOAD_TIMINGS=1`
adds worker-start, frontend-done, native-done and turn-drained memory snapshots;
these diagnostics are excluded from timed measurements.

`enable_lazy_profiling(true)` enables installation and mid-turn installation
counts in `TierUpTotals`, along with the existing page-thread time measurements.

## Manual dispatch

The page-thread cost previously included parsing/lowering/passes, Wasmtime and
linking on every hot function's first native call. Only linking needs the Store.
The background path records one hot batch, sets its bytecode threshold to infinity
and returns to interpretation. Recursion and repeated entries then take the
existing interpreter-only fast path without allocation or another host crossing.
There is no OSR: active frames finish in tier 0, suspended generator/async frames
keep their saved interpreter continuation, and future calls heal old closures or
use installed native code directly at closure creation.

Hosts retaining their own worker scheduler can use these embedding APIs:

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

The final checkpoint receipt, timing limits and remaining costs are recorded below.

## Measurements and initial performance diagnosis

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
The completed threshold-2 corpus and release Zoo follow-up are recorded below.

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


## Final checkpoint receipt

Production source `820295c5`, with the final harness/layout assertions through
`cb834e28`, passes the checkpoint. Integration `df7abc8a` is an ancestor and
`test262/trunk` was already up to date. Nothing is pushed and no Bowser source
is changed. The full off/0/infinity/2 matrix remains the separate final integration
requirement; this checkpoint does not promote tiering to the default.

The immutable-load follow-up passes both full linked JS corpus configurations:
**690/690 at infinity and 690/690 at 2**, with the same 4,808,240 / 6,775 entries
and zero / 3,197 compilations. Register windows are empty after every case.
Both threaded Rust test functions pass, exercising shipping and unoptimized
modes; the standalone fixture also passes both ordinary whole-module variants.
The selected Test262 passing set remains identical as above; those frozen CLI
reports test `e0147b5d`, before the native scalar-flag optimization. The backend
follow-up is additionally covered by the full corpus and threaded harness.
Shipping records were created only with `scripts/test262-progress.py record`.

| Final async Zoo, setup-subtracted median of three | Instructions vs eager |
| --- | ---: |
| RayTrace | +0.578% |
| Richards | **+4.754%** |
| Navier-Stokes | +0.116% |
| DeltaBlue | +2.693% |
| Splay | -32.299% |
| Crypto | -0.250% |

Every timed window has **zero interpreter entries and zero compilations**.
The fixed **5% instruction gate passes**. These are linked-unit steady workloads,
not a browser navigation score or an attribution of all batching gains to one
optimizer change. Richards' repeatable +5.157% precursor is retained in the receipt;
readonly/movable scalar loads remove its regression without changing the budget.

Final source-cold, shared-runtime/engines-cached instruction medians are
**14,815,713,444 Full / 13,572,448,543 quick**, versus integration
14,816,771,284 / 13,574,038,004: **-0.0071% / -0.0117%**. Load markers match in
all six processes. Final wall medians are 2.428 / 2.215 s on the loaded host;
they do not establish a new two-second result. Repeats retain nearly identical
instructions while wall time varies. The earlier actual CLI control is 14.860 G.
Default-off minimal and six Zoo portable outputs remain byte-identical, so the
user's ordinary release-perf waiver applies.

**Concrete memory accounting (64-bit host, current managed API).** `Queue` and
`Option<Queue>` are 112 bytes, a pending namespace 56, worker request 112,
ticket 16, and completed result 168, before their owned buffers. The linked
dynamic State is 760 bytes and `embedding::State` 208 bytes in the test build;
these include intervening runtime changes since the original measurements.
The managed option plus two profiling counters add 24 inline bytes to the
original queue. The pool and callback are allocated only when enabled, and
channels, workers and worker compiler views only on the first hot request.
The existing guest i32 mode global consumes one VMGlobalDefinition slot. Pending
vectors are bounded by 256 requested batches; alias IDs are bounded by the
program's function count. Snapshot-only header sets/ID vectors die after draining.
Program/name ownership is shared, and completed request pins are removed.

The original manual-API runtime measurement was **1,486,581 Wasm bytes** (+101), including 880,577
code bytes (+44); native bodies are **7,106,869 bytes** (+3,969), native text
**8,388,608** (+4,096), serialized image **12,022,680** (+4,136), with 3,995
functions. Runtime and hot-unit data/native images are overlapping representations,
not additive RSS. This historical code-size measurement predates the managed
entry check and later trunk changes. Function and suspended-frame layouts are
unchanged. A new native
unit still grows linear capacity by at least 64 KiB and keeps code/data for the
Store lifetime; batching amortizes that capacity. Canonical-name snapshot traffic
and the existing compiler/name caches remain costs, not claimed RSS savings.

For manual scheduling, the first calls are `enable_background_tier_up(&mut store, 64)` after
`enable_dynamic`, then `take_tier_up_requests` between turns. Send each request
and an Engine clone to a bounded worker; call `request.compile(&engine, native)`
there. On the page thread call `install_tier_up` for success or `cancel_tier_up`
with the saved ticket after an error/cancellation. Dropping a queued request alone
does not cancel Store bookkeeping. Use nonblocking bounded job/result channels;
if a job is rejected, cancel its ticket. Drop the page Store on teardown without
joining workers; discard late results. `examples/tier0_background.rs` and the
library harness demonstrate this protocol, including actual threads.

The remaining priorities are the first canonical-name snapshot (2.105 ms in the
base probe), copying name snapshots when names grow during in-flight work, and
native/data retention for the Store lifetime. These are measured or explicit
lifetime costs. Per-script unit/cache invalidation remains the independent lane's
scope. No OSR, forced Rust-thread cancellation, or broader cache architecture is
introduced here.

The [machine-readable receipt](benchmarks/tier0-background-tierup-2026-11-05.json)
retains raw repeats, the rejected performance precursor, layouts, runtime footprint,
exact passing hashes and default-off identity checks. `agents.py check --path .`,
Python syntax compilation and `git diff --check` pass. No protected runner,
adapter, gate, script or aggregate progress ledger is modified.
