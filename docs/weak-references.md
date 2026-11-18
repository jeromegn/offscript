# Weak references

Wasm GC has no weak-reference instructions. Ferroscript implements weak
collection lookups in the JavaScript runtime. The collector determines the liveness of both weak targets and weak collection entries.

1. [WeakMap and WeakSet: entries stored on the key](#weakmap-and-weakset-entries-stored-on-the-key)
   (implemented), including the choice of where the per-key slot lives and the
   measurements behind it.
2. [Dead collections and surviving keys](#dead-collections-and-surviving-keys) covers conditional tracing, slot reuse and diagnosing a retained frame.
3. [FinalizationRegistry](#finalizationregistry) (implemented): cleanup jobs
   for targets the collector found dead.
4. [WeakRef](#weakref) and the lifetime of targets returned by `deref()`.
5. [Measurements](#measurements) of the sentinel design.

## WeakMap and WeakSet: entries stored on the key

### Behavior

A `WeakMap` or `WeakSet` is only an identity (`WeakCollection`: a slot number
and generation, a kind and a sentinel). It references no key and no value.
Each key has a lazily allocated `WeakTable` with open-addressed
`(collection record, value)` pairs. The runtime hashes the collection's slot
and compares records by identity. The collector traces a value when both
its key's backing and its collection record are reachable. A value can make
another key or collection reachable.
`get`, `set`, `has` and `delete` are expected O(1) in the number of entries and
in the number of collections a key belongs to. The methods are runtime builtins
(`WeakMap_get` and friends in `vendor/jawsm/src/wasm.rs`); `src/collections.js`
keeps the weak collection constructors, `getOrInsertComputed` and
`FinalizationRegistry`.

Every `CanBeHeldWeakly` value can be a key: all object kinds the runtime has
(ordinary objects and their boxed, Date, RegExp, Map, Set, typed array,
ArrayBuffer, Proxy and Error forms, arrays, functions including built-in and
bound ones, promises, generators and async generators, arguments objects, the
global object) and symbols that `Symbol.for` did not register.

The table is invisible. It is not a property: `Reflect.ownKeys`, `for-in`,
`JSON`, descriptors, `Object.freeze`, `Object.preventExtensions` and Proxy
traps never see it, a frozen or non-extensible key still works, and a Proxy
key is used as itself, so no trap runs. A property-map clone does not copy it.

### Where the slot lives

Wasm GC structs have a fixed shape, so "added only when first used as a key"
needs either a nullable field on every key type or an existing lazily created
structure. The options, with measurements (Ryzen 9 7950X, `test262` profile,
GC heap bytes after a full collection, 20,000 keys per row; reproduce with
`scripts/agent-cargo.sh test --lib weak_layout_report -- --ignored --nocapture`):

* **A. A nullable `weak` field on every key type.**
* **B. A field in the cold `Interner` of the key's property map** (chosen). The
  `Interner` is the existing lazily allocated state for dynamic string keys,
  symbol keys and private brands; an object with only known-name properties
  has none. Objects always have a property map. Arrays, promises, arguments objects and functions
  materialize their lazily created map for a new key. Lookups of a value that
  was never inserted allocate nothing.
* **T. Trunk**, for reference: keys and values held strongly in a JavaScript
  hash table.

The collector's allocation granularity matters. Objects have a 16-byte header
and sizes round up to a multiple of 16 (`ALIGN` and `HEADER_SIZE` in
wasmtime-environ's `gc/copying.rs`), so an added 4-byte field is free where the
struct has padding and costs a whole 16 bytes where it has none:

| Type | Fields | Size now | Size with a slot |
| --- | ---: | ---: | ---: |
| Object | 12 B | 32 | 32 |
| Array | 20 B | 48 | 48 |
| Promise | 40 B | 64 | 64 |
| Generator | 24 B | 48 | 48 |
| AsyncGenerator | 12 B | 32 | 32 |
| ArgumentsObject | 24 B | 48 | 48 |
| GlobalThis | 8 B | 32 | 32 |
| Symbol | 8 B | 32 | 32 |
| **Function** | 32 B | 48 | **64** |
| Interner (cold) | 24 B | 48 | 48 |
| PropertyMap (for reference) | 32 B | 48 | 64 |

Bytes per live object are identical in T and B, and in A except for functions
(`function(){}` 80 to 96, a closure over a loop variable 175.6 to 191.6):

| Live heap | T | B | A |
| --- | ---: | ---: | ---: |
| 100,000 closures | 18,272,368 | 18,272,160 | 19,884,864 (+8.8%) |
| 100,000 captureless functions | 8,680,560 | 8,680,352 | 10,293,056 (+18.6%) |
| 200,000 `{x, y}` objects | 30,055,296 | 30,055,088 | 30,067,792 (+0.04%) |
| Splay, 20 runs, no teardown | 148,256,160 | 148,256,000 | 148,269,344 (+0.009%) |

Bytes added by the first entry of a key in one collection, beyond the key
itself (the WeakTable is 32 bytes and its first slot array 48):

| Key | T | B | A |
| --- | ---: | ---: | ---: |
| `{}` or `{a, b, c}` | 202.4 | 128 | 80 |
| Array | 250.4 | 176 | 80 |
| Function or closure | 554.4 | 480 | 80 |
| Promise | 202.4 | 128 | 80 |
| Symbol | 202.4 | 80 | 80 |

B pays an `Interner` (48 B) for an object without one, and a 48-byte property
map for an array or promise; a function materializes its map, `name`,
`length` and `prototype`, the same cost that identity-hashing it already paid
on trunk.

Instructions per operation (`perf stat -e instructions:u`, a 1,000-key loop
inside a function, 2,000 rounds, minus the same loop with `s += i`; the call
path dominates every row):

| Operation | T (JS) | B | A |
| --- | ---: | ---: | ---: |
| `WeakMap.get`, object key | 13,216 | 2,085 | 1,990 |
| `WeakMap.has`, object key | 14,973 | 1,619 | 1,534 |
| `WeakMap.set` overwrite, object key | 13,638 | 1,999 | 1,903 |
| `WeakMap.get`, function key | 15,428 | 2,441 | 2,018 |
| `WeakMap.set` overwrite, function key | 15,827 | 2,411 | 2,020 |
| `WeakMap.get`, array key | 13,215 | 2,137 | 2,467 |
| `has` with a non-object key | 10,070 | 1,723 | 1,708 |

A fixed cost on the allocation path: 3,000,000 `{x, y}` allocations add
6.686 billion instructions on T, 6.613 billion on B and 6.717 billion on A
(the extra field is one more store per allocation of every key type, and the
code layout moves too; repeat runs agree within 0.01%).

The sentinel design below changes the lookups (a generation compare, an epoch
check, three words per pair) and adds about 3 to 5% to an operation:

| Operation (instructions) | before sentinels | with sentinels |
| --- | ---: | ---: |
| `WeakMap.get`, object key | 2,091 | 2,167 (+3.6%) |
| `WeakMap.has`, object key | 1,612 | 1,689 (+4.8%) |
| `WeakMap.set` overwrite, object key | 1,997 | 2,056 (+3.0%) |
| `WeakMap.get`, function key | 2,523 | 2,610 (+3.4%) |
| `WeakMap.get`, array key | 2,138 | 2,217 (+3.7%) |
| `has` with a non-object key | 1,721 | 1,732 (+0.6%) |

Choice: **B.** A is faster by about 5% on an object-key operation (21% on a
function key) that is 6 to 8 times cheaper than trunk's, and cuts the
first-entry memory for objects from 128 to 80 bytes. But A costs every closure 16 bytes (up to 19% of a
small function), taxes every allocation of the other key types with a store,
and relies on padding that is a shared, finite resource: the next field added
to `Object` or `Promise` would make the weak slot cost 16 bytes per object.
B changes no hot struct, so programs that never use a weak collection cannot
tell, and it breaks even with A only when more than one function in 25 is a
weak key. If weak keys dominate a workload, adding a field to `Object` is a
mechanical follow-up that currently costs nothing. A hybrid (A for the types
with spare padding, B for `Function`) is possible, but two representations
would double the code and tests for a saving of 48 bytes per object key.

### What it fixes

`entries_of_dropped_keys_are_collected` (in `src/collections.rs`) puts 300,000
short-lived keys into one `WeakMap` and one `WeakSet`: objects, arrays,
closures, symbols, promises and arguments objects, each with a value that
refers back to its key. After a collection, trunk still has 284,453,392 bytes
live and a 1 GiB GC heap. The entries now stored on their keys leave 284,256
bytes live, 1,424 bytes more than a program that allocates nothing, and the
heap stays at its initial 8 MiB. `weak-keys.js` in `tests/js` covers every key
kind, frozen, sealed and non-extensible keys, Proxy keys (no trap runs),
symbols, invisibility and a randomized comparison against `Map`.

## Dead collections and surviving keys

On `e7cb8abd`, a key's table stored its values as ordinary strong Wasm
references. After a collection's sentinel died, the host queued its numeric
slot for reuse. A subsequent poll advanced the generation, and only a later
access to the key purged the obsolete triples. An idle key could retain its
value for its entire lifetime. When the value reached the map through a
closure or a realm, it also kept the sentinel alive. Polling and touching the
key could never break that cycle.

### What the collector traces

The runtime publishes a new backing after copying its pairs. The host checks
the Wasm types and the collector registers two weak offsets, one for the
table and one for its backing. The backing remains an array of mutable
nullable references. Its collector trace descriptor delegates its edges to
the ephemeron pass. Other arrays of the same Wasm type keep their ordinary
tracing behavior. The table's FinalizationRegistry registrations retain
their usual strong tracing.

After the ordinary work queue drains, a live backing and a separately live
collection activate the value between them. Tracing those values can activate
further pairs. Long chains use an index of their outstanding prerequisites
after three productive passes. The collector follows newly reachable strong
edges and wakes each waiting pair once per prerequisite. A cycle with no
incoming live edge has no way to start this process.

| Collection | Evidence of liveness and action |
| --- | --- |
| Copying | The forwarding pointer identifies a surviving owner or backing. Newly activated values enter the same Cheney work queue as other references. |
| Mark-compact | The mark bitmap identifies survivors. After the fixpoint, the collector updates references before sliding the objects. |
| Generational minor | Old objects conservatively survive until a major. Nursery owners and backings need a forwarding pointer. A live old key and old collection can promote a young value. |
| Generational incremental major | Conditional array edges stay hidden during incremental marking and card rescans. The final pause closes the fixpoint and resolves the pairs before the mutator resumes. The full-mark verifier includes the same conditional edges. Objects conservatively marked earlier in a cycle can survive that cycle. |

The collector removes dead pairs, rehashes survivors and updates the count
before returning to the caller. An emptied table immediately switches to a
shared zero-length array. A table at or below one eighth occupancy tries a
smaller backing without recursively collecting. If the heap cannot satisfy
that allocation, the remaining pairs stay in the cleared original backing.
A replaced array already counted as live in this collection can be reclaimed
by the next one. Neither removing pairs nor reclaiming storage requires
another JavaScript access to the key.

The numeric slot and generation still identify the collection in a
diagnostic. The sentinel sends its slot back to `fs_weak_poll` for recycling
when the next collection binds. Lookups compare the actual collection
record, so reusing a slot cannot return another collection's value. Existing
embedders can continue to use their usual checkpoint, root release and
between-turn maintenance. Rebuild runtime Wasm with the engine and use the
standard embedding linker. It supplies the private `ferroscript:weak/publish`
import whenever a backing is allocated or resized.

### Browser reproductions

The Browser fixture loads the map into the child as a script variable. The
value's own prototype carries `frameHandler`, whose scope reaches the child.
Holding just the private collection record is a positive control. Its only
outgoing heap edge is its sentinel. The named report then shows these two
routes to realm 256 (host ID 742):

```text
parent global → property ["sharedKey"] → key → WeakTable.slots → weak value
  → own_prototype → property ["onmessage"] → Function frameHandler → scope → child Realm

host root → parent closure → binding "m" → Map entry 0 value → key
  → WeakTable.slots → weak value → own_prototype → property ["onmessage"]
  → Function frameHandler → scope → child Realm
```

| Case | Observation |
| --- | --- |
| Map dies with the child, either key owner | The original reproduction counted two Realm records. After the checkpoint, teardown and a full GC, the new physical census has one for each key owner. Keeping the collection record alive preserves the child. |
| Dead map in a surviving realm | A WeakRef to a value pointing back to its map clears at the full GC after the job ends. The live key is untouched. |
| Many maps sharing a key | Of 257 entries, one deliberately live map survives. Its backing shrinks from at least 512 buckets to two and its value still reads as 42. |
| WeakSet | All 256 dead memberships disappear and the idle key's backing length becomes zero. The presence marker is an immediate value and carries no realm. |
| Engine-private brand | The agent owns the DOMException brand across realms. Its entry survives for a live exception and still supplies the name and message after an unrelated public map on that key dies. When a separate exception key is dropped, a collector weak handle to its private data clears while the brand stays live. |
| Dependent keys and collections | A 512-map chain preserves its tail with a live seed. Dropping the first map releases the tail even with the first key still live. An old key's new object value survives nursery promotion. |

**Inference about the editor log.** Both captured paths are consistent with a
dead map retaining a frame. The numeric paths identify a key and a value but
do not establish the map's liveness. A live page map, binding map or private
brand could produce the same suffix. To distinguish them, capture named
paths for both `Realm` and `WeakCollection` immediately after a full GC on
the updated engine. Include the slot and generation, the path to the
collection itself, the retaining property or Map entry, and labels for
long-lived browser roots. The diagnostic follows a weak value only once its
owner is reachable and never uses that pair as a route to the owner.
Compare captures before and after dropping the frame. No extra browser
teardown call is needed.

### Storage and operations

An empty collection allocates no key table. Each occupied bucket now uses
two 4-byte references instead of three 4-byte words. The table loses one
4-byte scalar and its alignment padding (32 → 24 bytes). For a key's initial
two buckets, the array shrinks from 40 to 32 bytes. The collector uses eight
host bytes per registered backing before vector capacity. It drops dead
registrations at collection, trims excess capacity above twice the live
count (with a 16-entry allowance), and drops the registry when empty.
An old backing separately held across a resize stays registered while live.
The only strong root in the registry is an empty array. Ordinary GC objects
acquire no new header or field. Temporary fixpoint and rehash worklists end
with the collection.

`get`, `has`, overwriting `set`, and deletion still probe by the collection's
slot. A hit compares the owner by reference and needs no epoch check or
host call. First insertion and resize publish the new backing once. The
typed Wasm import passes actual references from the calling Store. The
publisher checks the layouts on first use. Later calls borrow the table
and backing for a type check and an append to the host registry. No Wasm
allocation or collection can run during that append. This avoids creating
four temporary host roots on every first insertion.
`dead_weak_maps*` and `weak_ref_generational_pressure` in the existing
realm test module cover these cases. The earlier weak-collection churn
regressions now collect without touching the keys again.

### Measured collection and operation costs

The comparison uses the `e7cb8abd` reference and the generational collector,
with 100,000 ordinary keys and 100,000 holders kept alive. After one full
collection, each process times 40 further full collections. Seven paired
runs alternate binary order on CPU 3. The table gives median wall time.
For user CPU time and retired instructions, subtract the corresponding
process with zero timed collections to remove setup. The empty-set and
one-entry set rows use the same heap shapes as the earlier
`sentinel_collection_cost` workload.

| Holder for each key | Wall ms/GC, before → after | Added wall ns/key/GC | User CPU ms/GC, before → after | Instructions/key/GC, before → after |
| --- | ---: | ---: | ---: | ---: |
| Ordinary object, no weak table | 12.075 → 12.400 | +3.25 | 11.973 → 11.879 | 2,472.30 → 2,472.32 |
| Empty WeakSet, no weak table | 12.250 → 11.925 | −3.25 | 12.038 → 11.809 | 2,417.80 → 2,417.82 |
| WeakSet with a live entry | 21.125 → 24.400 | +32.75 | 20.898 → 24.273 | 4,118.51 → 4,069.95 |
| WeakMap with a live object value | 29.375 → 38.300 | +89.25 | 29.782 → 38.029 | 5,592.42 → 5,656.77 |

With no weak tables, the two wall-clock deltas have opposite signs, CPU
time falls slightly and the instruction deltas are below 0.001%. With
100,000 occupied tables, visiting the conditional references adds 3.275 ms
per full collection for sets and 8.925 ms for object-valued maps. These
deltas include finding the independently live owners and forwarding the
references. The set's immediate value adds no objects to the mark queue.

| WeakMap operation on object keys | Retired instructions, before → after |
| --- | ---: |
| `get` | 737 → 706 |
| `has` | 1,163 → 1,131 |
| Overwriting `set` | 830 → 772 |
| First `set` on a fresh key | 2,420 → 1,278 |
| `delete` | 1,114 → 1,078 |
| Delete and reinsert | 1,492 → 1,393 |

The warm measurements divide the difference between 310,000 and 10,000
evaluations over 1,000 keys by 300,000. Fresh insertion and deletion use
51,000 precreated keys and subtract a 1,000-operation run. Both binaries
include the same JavaScript loop and indexing. The first insertion
installs the table directly on an ordinary object with empty cold state
and borrows the table and backing during publication.

The original churn fixtures still fit in an 8 MiB heap. The 300,000
dropped keys leave 864 bytes over the empty program. After 6,000 walks
over 500 live keys, the measured excess is 16,280 bytes. Creating 20,000
or 40,000 dead sets on one live key leaves the same 65,808 bytes in each
run. These measurements include arrays already marked before GC replaced
their backing. The earlier sentinel measurements below explicitly touched
keys to purge them. The current runs never touch those keys after the
collections die.

### Verification on the dead-collection change

The JavaScript regressions passed 904 cases. The library passed 697 tests
with 33 ignored, and the CLI passed 29. Both interpreter-corpus runs passed
1,808 cases with encoding checks enabled. The threshold-two run compiled
9,646 functions and the interpreter-only run compiled zero. The agent
check passed.

All six Zoo workloads passed the gate against `e7cb8abd`. In gate order,
the score changes were raytrace +2.2%, richards −3.8%, navier-stokes
+0.4%, deltablue −0.9%, splay +0.4% and crypto −3.3%. The largest
absolute run-instruction change was under 0.013%. Every emitted module,
including the minimal program, shrank by 506 bytes.

## FinalizationRegistry

`register(target, heldValue, unregisterToken)` creates a cell and a sentinel
that only the target can reach: the JS array of `(cell id, sentinel)` pairs in
the target's table (`JAWSM.weakRegistrations`). When the collector finds the
target dead the host queues the cell id (`WeakDeaths::cells`, a heap so that
callbacks run in registration order). The guest polls when the job queue drains
(`__fsDrain`, so also after each HTTP event) and only after a first
registration. A dead cell moves to its registry's pending list, and one
cleanup job per registry calls `cleanupCallback(heldValue)` for each pending
cell. That is the host-enqueued job of the specification
(`HostEnqueueFinalizationRegistryCleanupJob`): the callback never runs inside
the job whose allocation made the collector find the target, and a job that
registers many targets (`registered_targets_run_their_callbacks...`, 100,000)
moves dead cells out of the registry every 1,024 registrations, though their
callbacks still wait for the drain.

* Cell ids are `generation * 2^32 + slot`, so cells live in an array of reusable
  slots. The id of a cell that was unregistered never names the cell that
  reuses its slot, so a sentinel that dies late is ignored.
* `unregister(token)` removes the cells of that registry with that token,
  including cells whose targets are dead and not yet cleaned, and reports
  whether it removed any. Tokens are weak: the token's cells are stored on the
  token itself, in a private `WeakMap`.
* Held values are strong, in the cell. Callbacks run in cell registration
  order; an error from a callback propagates from its job after the remaining
  cells get a job of their own.
* The registry stays alive while one of its cells is pending or its target is
  alive: the cell table references the registry's state and callback, so a
  registry the program dropped still runs callbacks. The specification allows
  it ("cleanup callbacks may never run", and an implementation may keep a
  registry alive); a weak registry would need a weak reference.
* `JAWSM.collectGarbage()` runs a collection from the guest, for tests
  (`finalization-registry.js`); `finalization-registry-pressure.js` checks that
  allocation pressure alone is enough.

Cost per registration: 391.7 bytes with a live target (the cell object, its
boxed id, the registrations array and the target's table, and the 32-byte
sentinel), plus about 208 more for a token's table and cell list; 0 bytes
before, because the registry ignored registrations. A dead cell waiting for
its job holds the cell object and its held value.

## WeakRef

`WeakRef` originally stored a strong target. The sentinel described above
could report that an object died, but only the collector knew where the
object moved while alive. Wasmtime's rooted handles keep the object alive,
and a raw heap index held outside the collector can be reused. The vendored
collector now owns and updates the weak slots.

Each JavaScript WeakRef holds an opaque externref guard. The guard and a
dense list in the Store each own a reference to one slot. That slot contains
the target's heap index. The collector follows the existing externref
lifetime. Sweeping the guard releases its ownership, and the same collection
removes the dead slot from the list. A cleared slot stays zero until its
guard dies. Allocation of the list and the kept-object set starts on the
first successful WeakRef construction. Neither adds fields to potential
targets. A WeakRef accepts the same targets as WeakMap, including
unregistered symbols.

A collection determines strong reachability before visiting the weak slots.

| Collector | Slot handling |
| --- | --- |
| Copying | The copied bit identifies live targets. The forwarding offset replaces the index. |
| Mark-compact and generational major | The live bitmap identifies live targets. The index follows the forwarding calculation on slide and stays unchanged on a sweep. |
| Generational minor | Old targets stay until a major collection. A young target is updated only if something already promoted it. The slot itself never promotes a target. |
| Generational incremental major | The initial marking slice leaves the slots alone. The final mark and forward phase resolves the slots before execution resumes. |

An unreachable target can have several WeakRefs and finalization
registrations. The strong traversal feeds both the weak-slot pass and the
externref sweep used by FinalizationRegistry's sentinels. A cleanup callback
runs only after the collector has cleared the weak slots whose target it
found dead. A minor collection can clear a young slot before a major
collection reports the death to FinalizationRegistry. Incremental marking
can retain objects marked at the start of its snapshot until another
collection.

The slot pass is linear in outstanding uncleared slots. It reads at most one
target's liveness and forwarding information per slot and stores the new
index or zero. Live cleared guards no longer take part in that pass. Dead
guards promoted by the nursery are removed at the next major sweep. The
runtime keeps one temporary strong root per distinct kept target, which also
follows forwarding. Small job lists use a linear lookup for up to eight
targets. Larger lists build a hash index on demand and rebuild it after a
moving collection when another target is kept. The job boundary releases
large list storage. The collector shrinks the slot list when its capacity
exceeds four times the larger of its occupancy and 256. There is no heap
walk or extra per-object work for this feature.

### Job boundaries and embedding

Both construction and a successful `deref()` add the target to the agent's
kept-object list. It stays alive even if the WeakRef itself is dropped. A
`deref()` of a cleared slot returns `undefined` permanently. The strong root
is visible in `Store::gc_retaining_paths` as `WeakRef kept object`.

* The Script runtime treats an outer host-to-Wasm entry as a synchronous
  sequence by default, with clearing on return. Reentrant calls from Wasm
  through the host stay in that sequence. The normal script entry drains its
  microtasks before returning. If the runtime drain dispatches another task,
  it clears the previous sequence's list before that task.
* Browser hosts can run a task across multiple entries. The existing
  `page_jobs` export clears the list at the end of its checkpoint, including
  when that checkpoint exits with a caught JavaScript exception. It stays
  intact across promise reactions and other microtasks in that checkpoint.
  The existing `embedding::import_module` entry clears after its own
  checkpoint when called from the host between guest calls.
* An embedder that drives its own Browser checkpoint uses
  `ferroscript::embedding::clear_kept_objects(store: &mut impl wasmtime::AsContextMut) -> wasmtime::Result<()>`
  after the last synchronous callback and microtask. Call it between guest
  calls. A host that abandons a task before its checkpoint can clear the
  roots there too. Dropping the target's other roots and collecting is
  sufficient once the checkpoint has cleared this list. A browser retiring
  discarded script units can run the checkpoint before
  `release_unused_script_units` so the maintenance collection sees the same
  reachability.

These boundaries implement ECMAScript's [ClearKeptObjects](https://tc39.es/ecma262/multipage/executable-code-and-execution-contexts.html#sec-clear-kept-objects)
and HTML's [microtask checkpoint](https://html.spec.whatwg.org/multipage/webappapis.html#perform-a-microtask-checkpoint).

The normal runtime linker supplies the new internal Wasm import
`ferroscript:weak/ref(i32, anyref) -> anyref`. It uses these vendored
`wasmtime::ferroscript` interfaces. Ferroscript's embedding API above is
the entry for a host that needs to signal its own checkpoint.

```rust
pub fn weak_ref_new(
    store: impl AsContextMut, target: Rooted<AnyRef>, checkpoint: bool,
) -> Result<Rooted<AnyRef>>;
pub fn weak_ref_get(
    store: impl AsContextMut, guard: Rooted<AnyRef>,
) -> Result<Option<Rooted<AnyRef>>>;
pub fn clear_kept_objects(store: impl AsContextMut);
pub fn clear_kept_objects_at_host_boundary(store: impl AsContextMut) -> bool;
```

### Regression coverage

`weak-ref-semantics.js` checks construction, subclassing, brand checks and
weakly held symbols against Node. Rust tests retain targets through explicit
collections in the creating job and after dereferencing, verify the agreed
state of two WeakRefs and their FinalizationRegistry, and check a chain
that is reachable only by weak slots. The Browser tests include promise
reactions in a single checkpoint, a realm census and the root-path
diagnostic. The retirement churn leaves a WeakRef to each discarded realm's
closure and checks that the closure is gone after its checkpoint and
collection. The generational stress test verifies collection counters while
testing both live and discarded targets.

In each of the copying, mark-compact and generational configurations, the
100-round churn reported one surviving realm at every round. Live GC bytes
were identical at rounds 10 and 100, at 387,624 for eager native and 387,744
for both threshold-two and interpreter-only execution. The incremental
stress run also verified that it entered incremental marking.

### WeakRef performance

Release builds of main `73802016` and the merged candidate were measured
with user-space instruction counters on core 3. Each binary had its own
warm cache. The presence rows use 31 alternating samples per binary,
`run --tiered`, and medians of the paired instruction changes. Peak
anonymous resident memory was sampled from `/proc/PID/status`.

| No-WeakRef workload | Main instructions | Candidate instructions | Paired change | Main / candidate RssAnon peak, KiB |
| --- | ---: | ---: | ---: | ---: |
| Empty script | 21,215,663 | 21,198,273 | -0.087% | 3,640 / 3,652 |
| Warm page (`/data/ferro-agents/shared-bench/page.js`) | 121,774,966 | 121,791,491 | +0.013% | 15,968 / 15,908 |

Both workloads meet the +0.05% presence limit. Against the initial main
commit `c73f0435`, the paired changes were -0.008% and +0.026%.

The following native loops keep one target strongly reachable and subtract
matched zero-iteration runs. Each row uses nine samples per binary and
120,000 operations per timed loop. Construction now allocates an externref
guard and its host slot. A successful dereference crosses to the host once,
reads the slot, and records the target in the current job.

| Operation | Main instructions per operation | Candidate |
| --- | ---: | ---: |
| `new WeakRef(target)` | 1,313 | 2,540 |
| `weak.deref().value` | 982 | 1,329 |

With 16,000 retained guards and identical strongly reachable objects, the
candidate spent **91 additional instructions per live weak slot per full
collection**, measured against cleared slots. This subtracts zero-iteration
controls from 20 full collections in a second script turn, after a priming
collection, for each of 21 alternating samples. Including the different
guest backing layouts, a comparison to a control that keeps the same objects
strongly measured 1,525 instructions per reference on main and 1,058 on the
candidate. The live GC heap for that run fell from 3,847,080 to 3,080,952
bytes. Peak anonymous RSS rose from 11,724 to 12,144 KiB with the 16,000
guards. The guard payloads and slot list reside in host memory.

The [repository gate](../scripts/perf-gate.py) passed against main
`73802016` with 5% score, 15% compile and 2% output-size limits. Timed Zoo
scores ranged from -2.8% to +10.1%. Fixed-work instructions fell by 0.4% in
raytrace and changed by less than 0.05% in the other five workloads. The
largest compile-time change was +14.0% on the minimal script, whose compile
instructions fell by 0.1%. Zoo compile instructions rose by about 0.5%.
All outputs shrank by 202 or 203 bytes. The reported Zoo run peak RSS
ranged from -7.0% to unchanged. The string-append ratio was 3.99×.

The full JavaScript suite passed 885 cases, the library suite passed 652
with 32 ignored, and the CLI suite passed 28. Five optimized weak
collection regressions also passed. The interpreter corpus passed 1,770
cases at each threshold with encode verification, with 9,384 promotions at
threshold two and zero at infinity. `scripts/agents.py check --path .`
passed. Raw counters and gate output are under `target/weakref-weak/`,
including `instructions.json`, `slots.json`, and `check-perf-final-main.log`.

## Measurements

The following tables record the earlier sentinel implementation, before collector ephemerons.

Ryzen 9 7950X, `test262` profile, `perf stat -e instructions:u` (deterministic
to 0.01% for one binary), GC bytes after a full collection. The tests are in
`src/collections.rs`; `weak_layout_report` and `sentinel_collection_cost` are
ignored tests that print the tables. "Before" is the branch without
sentinels (`agent/weak-on-key`).

### Memory

| Pattern | Before | With sentinels |
| --- | ---: | ---: |
| `walk`: a `WeakSet` per call, 6,000 calls over 500 nodes | 33,365,232 bytes live, heap grew to 128 MiB | +112 bytes live over the same program without the calls, heap 8 MiB |
| 20,000 / 40,000 dead `WeakSet`s over one live key | 902,256 / 1,804,400 bytes | 33,344 / 33,344 bytes (the slot table) |
| 300,000 dropped keys in one live `WeakMap` and `WeakSet` | unchanged | unchanged: +1,424 bytes over an empty program |
| 100,000 `FinalizationRegistry` registrations, targets dropped | callbacks never ran | all callbacks ran; heap 128 MiB at the peak because the cells wait for the job to end |

Per-entry costs (live bytes; the key table costs are as in the first section):

| | Before | With sentinels |
| --- | ---: | ---: |
| `new WeakSet()` with no entry | 116.2 | 116.2 |
| a `WeakSet` holding one live key (set, key table, sentinel) | 244.2 | 282.8 |
| a `WeakMap` holding one live key and a number | 275.8 | 314.4 |
| a pair in a key's table | 8 | 12 |
| a registration with a live target | 0 (ignored) | 391.7 |
| the same with an unregister token | 202.4 | 599.7 |

The 38.6 bytes a collection gains are the 32-byte sentinel `externref` and
the wider pairs; the host adds about 60 to 70 bytes per sentinel (the
`Sentinel` box and its slab slot), not counted above. A registration is the
cell object (an object with four properties), its boxed id, the target's
registrations array and table, and the sentinel.

### Sweep and drop cost

The collector walks the `externref` list once per collection, so a program
that has no sentinel pays nothing: Zoo workloads never create one. A live
sentinel costs about what one more small live object costs a collection.
Forced collections with 100,000 live holders (instructions per holder per
collection): a `{}` and its key 4,360; a `WeakSet` and its key 5,034; a
`WeakSet` holding its key 8,753. The entry adds 3,719, for four objects (the key
table's `Interner`, `WeakTable` and slot array, and the sentinel), about 930
each. Dropping a dead sentinel is a mutex lock and a heap push inside the
collector. A loop of 3,000,000 insertions into 500 tables that creates and
drops 6,000 collections costs 159.8 billion instructions against 156.2 before
(+2.3%): a host call and a purge per call, against table growth that was
unbounded.

Operations (instructions, a call included; function-local 1,000-key loops):
see the table in the first section; the generation compare and epoch check add
60 to 80 instructions to a get, has or set.

### Zoo instructions and layout sensitivity

The gate (`scripts/perf-gate.py`, CPUs 22 and 23) against trunk `6e4a6f2`,
which has the string layout and the lookup-cache fix:

| Workload | Instructions | Compile instructions | Output bytes |
| --- | ---: | ---: | ---: |
| raytrace | -0.8% | +1.3% | +1.0% |
| richards | -0.3% | +1.4% | +1.0% |
| navier-stokes | +0.0% | +1.4% | +1.0% |
| deltablue | -0.5% | +1.4% | +1.0% |
| splay | -0.2% | +1.5% | +1.4% |
| crypto | +0.2% | +1.2% | +0.9% |
| minimal program | | +1.5% | +1.5% |

The output grows by about 13 KB: the host imports, the natives, the table code
and the registry prelude. Before the exact sizing of the name index, crypto's
name count sat at a power of two and these new names doubled the index
(+2.6% for crypto, +32 KiB); that cliff is gone.

The measurements below were taken on trunk `324fdf6`, before the lookup-cache
fix; they are kept because they show what the fix removes.

**The instruction metric depended on where the runtime's data ends.** The same
code, differing only in the length of the name of one test-only property
(`JAWSM.collectGarbage`), moved richards by up to +15% and raytrace by up to
+6%, in either direction. Instructions of the six workloads against the branch
without sentinels, on trunk `324fdf6` (repeat runs of one binary agree to
0.01%):

| Property name | richards | raytrace | splay | deltablue | navier-stokes | crypto |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `collectGarbage` (kept) | 0.0% | -0.6% | +0.7% | +0.3% | +0.1% | +0.4% |
| `gc` | +12.7% | -0.9% | -4.0% | +0.3% | 0.0% | +0.1% |
| `collect` | +1.8% | +5.5% | -4.1% | 0.0% | 0.0% | -0.1% |
| `collectNow` | +12.5% | -1.0% | -4.1% | +1.5% | 0.0% | +0.1% |
| `forceCollection` | +1.1% | -0.5% | -4.3% | +0.5% | 0.0% | +0.3% |

On the base before the realms merge the same names gave richards +15.2% and
raytrace +5.5% for `collectGarbage` and -0.5% and -0.1% for `gc`. Property keys
are offsets of interned names in linear memory, and the lookup caches are
indexed by hashes of those offsets (`fs_property_slots_offset`,
`fs_variable_slots_offset`, the name caches of `lookups.rs`), so shifting the
data moves which hot names collide. I did not isolate the cache. Every lane
shifts the data when it adds a name, and the 3% instruction budget then fires
or not by luck. I kept the name that leaves all six within 1%; a fix belongs
to the lookups: align the start of program data, or stop indexing by the raw
offset.

