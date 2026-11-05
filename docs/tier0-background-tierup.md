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
