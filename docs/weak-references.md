# Weak references

Wasm GC has no weak references. This note covers what Ferroscript does about
that today and what the runtime would need to do more.

1. [WeakMap and WeakSet: entries stored on the key](#weakmap-and-weakset-entries-stored-on-the-key)
   (implemented), including the choice of where the per-key slot lives and the
   measurements behind it.
2. [Dead collections: the sentinel](#dead-collections-the-sentinel) (implemented):
   how entries of a collection that died before its keys are dropped.
3. [FinalizationRegistry](#finalizationregistry) (implemented): cleanup jobs
   for targets the collector found dead.
4. [WeakRef](#weakref) (still strong) and what a real one needs from the host
   (investigation only).
5. [Measurements](#measurements) of the sentinel design.

## WeakMap and WeakSet: entries stored on the key

### Behavior

A `WeakMap` or `WeakSet` is only an identity (`WeakCollection`: a slot number
and generation, a kind and a sentinel). It references no key and no value.
Every entry lives in a hidden table on its key (`WeakTable`): open-addressed
`(slot, generation, value)` triples, found by the collection's slot. An entry
is therefore reachable
exactly as long as its key is, which is ephemeron behavior for the common shape
(a long-lived map and short-lived keys). A memoization cache keyed by request
or node objects no longer retains them, or their values, after the keys die.
`get`, `set`, `has` and `delete` are expected O(1) in the number of entries and
in the number of collections a key belongs to. The methods are runtime builtins
(`WeakMap_get` and friends in `vendor/jawsm/src/wasm.rs`); `src/collections.js`
keeps the constructors, `getOrInsertComputed`, `WeakRef` and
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

## Dead collections: the sentinel

A key's table is reachable from the key, never from the collection, so the
first design had a reverse leak: **a collection that became unreachable before
its keys left its entries on them for as long as they lived.** Trunk frees
them with the collection. The pattern

```js
function walk(root) {
  const seen = new WeakSet();       // dies on return
  visit(root, seen);                // adds every node of a long-lived graph
}
```

left one 8-byte pair and a 32-byte identity object per `(call, node)`. Six
thousand calls over 500 nodes, 3,000,000 insertions, left 33,365,232 bytes
live and grew the GC heap to 128 MiB; a dead `WeakSet` over one live key left
45.1 bytes (902,256 bytes for 20,000).

Wasm GC cannot tell the guest that a collection died, but Wasmtime tells the
host: when the collector finds an `externref` unreachable it drops the
`externref`'s host data inside that collection. A throwaway probe confirmed it
(a `Drop` counter on an `externref` held by a Wasm struct becomes 1 in the
`Store::gc` after the struct is dropped), and `Sentinel` in `src/host.rs` is
that mechanism:

1. When a collection stores its first entry, it acquires a **slot** number and
   a **generation** (`fs_weak_bind`) and creates a sentinel with the host
   import `ferroscript:weak`/`sentinel`. The host returns an `externref`
   (converted to `anyref`) whose host data is a `Sentinel { kind, id, deaths }`.
   The collection's own record is the only thing that references the sentinel,
   and only the `WeakMap` object references that record, so the sentinel dies
   with the collection.
2. Tables name a collection by two `i31` integers, its slot and generation, not
   by a reference. They hold nothing that reaches the collection or its
   sentinel (a table that held the collection would keep the sentinel alive
   through any live key).
3. When the collector sweeps the sentinel, its `Drop` pushes the slot onto a
   host list (`WeakDeaths`). It runs inside the collection and cannot touch the
   store, so it only records. The list holds at most one id per live slot, and
   the guest drains it each time it creates a sentinel, so it is bounded by
   the number of collections that have entries.
4. The guest drains the list at `fs_weak_poll` (when a collection binds, and
   when a table is about to grow): each dead slot's generation is incremented,
   the slot goes on a free stack, and a global **epoch** changes. A pair whose
   generation differs from its slot's belongs to a dead collection. Slots
   are reused; a slot whose generations are used up (they must fit an `i31`) is
   retired, never wrapped, so a stale pair can never match a later collection.
5. A table remembers the epoch at which it last dropped dead pairs. Any access
   to a key's table (`get`, `has`, `set`, `delete`, `getOrInsert`) compares the
   epoch and, if it changed, drops the dead pairs first (`fs_weak_purge`, an
   in-place backward-shift pass over the table). Growth polls first, so it
   drops dead pairs instead of growing when they are the reason it is full. A
   pair left by a dead collection in the same slot as a new one is simply
   replaced by it.

Cost: one host call at a collection's first entry (an `externref`, a 32-byte
GC object, and about 70 bytes of host memory for the box and slab slot), one
atomic load per poll, and a pass over a table only when deaths happened since
it was last touched. `weak_collection_death.js` and `weak-keys.js` check that
live entries survive purges, that a reused slot never shows a dead
collection's entries, and a randomized workload against `Map` models with
collections coming and going.

Results (`src/collections.rs`, `weak_entry_collection`): the walk pattern now
leaves 419,520 bytes live against 419,408 without the calls (+112 bytes) and
the heap stays at 8 MiB. Dead collections leave a fixed 33,344 bytes
for any count (20,000 or 40,000): the slot table, sized by the collections that
were unreachable at the same time between two collections. The walk loop costs
159.8 billion instructions against 156.2 for the leaking design (+2.3%): a
host call and a purge per call, against table growth that was unbounded.

What stays: purging is lazy, so a key's table that is never touched again keeps
the pairs of collections that died before the last touch (12 bytes each, and a
WeakMap's value), until the key dies. The bound is the dead collections that
shared the key between its last two accesses, not the number of calls. A program
that stops creating collections stops polling, so a table that is idle when the
last collections die is purged only when something next touches it.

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

`WeakRef` still holds its target strongly, which the specification allows
(`deref` may always return the target). The sentinel gives the host a
**death notification**, not a **weak pointer**. A `WeakRef` needs a reference
that the collector updates when the target moves and clears when it dies, and
nothing a guest or an embedder can do gives it one: a raw heap index dangles
after the next collection, and Wasmtime's own handles are strong. So a correct
`WeakRef` is not available from the sentinel, and it stays as it was. What it
would need from the host follows.

### What a real WeakRef needs

Investigation only; nothing in this section is implemented, apart from the
sentinel described above. The host is our own Wasmtime embedding, so none of
it is blocked.

### What the collector provides (vendor/wasmtime 50, at `6fac1e7`)

* The only collector compiled in is the Cheney semi-space copying collector
  (`wasmtime` features `gc` and `gc-copying` in the root `Cargo.toml`; the
  reference-counting collector is not built). It has no read or write
  barriers, and **every live object moves at every collection**, because each
  collection copies the live set into the other semi-space. A host that kept a
  raw heap index to a guest object would hold a dangling one after the next
  collection.
* A collection (`CopyingCollection`, `copying.rs`) has three phases:
  `ProcessRoots` flips the spaces and forwards every root, `ProcessWorklist`
  scans the grey objects 16,384 at a time, and `SweepExternRefs` finishes. The
  roots (`Store::trace_roots` in `store/gc.rs`) are the Wasm stack maps, the
  `vmctx` and instance globals and tables, `Rooted` handles the host holds, and
  a pending exception. Wasmtime's own handles (`Rooted`, `ManuallyRooted`,
  `OwnedRooted`) are all strong.
* After the worklist drains, an object in the old space is live exactly when
  its header has the copied bit and a forwarding reference
  (`VMCopyingHeaderAndForwardingRef::forwarding_ref`). Both stay readable until
  the next flip.
* `sweep_extern_refs` already does the one thing a weak mechanism needs: every
  `externref` is on an intrusive list per semi-space, and after the worklist
  drains the sweep walks the old list and deallocates the host data of each one
  that was not copied (`ExternRefHostDataTable::dealloc` returns the `Box`,
  which is dropped on the spot). `vendor/wasmtime/ferroscript.patch` only adds
  diagnostics and allocation helpers to this collector; the collector is
  upstream's.

### What each feature needs

`FinalizationRegistry` needs a **death notification**: to learn that a target
is unreachable, not to touch it. `WeakRef` needs a **weak pointer**: a
reference that does not keep the target alive and that the collector updates
when the target moves, or clears when it dies. The first is implemented with
stock Wasmtime (above); the second needs the collector.

#### A weak-root table

A weak pointer needs the collector, because only the collector knows where a
target went. A `WeakRefTable` in `GcStore`, next to `host_data_table`, would
hold one slot per weak reference: `Free`, `Live(VMGcRef)` (a raw reference
that is **not** a root), or `Cleared`, plus a free list and a queue of ids
cleared since the host last asked. It is passed to the collector through
`GcStoreTraceState` as a mutable reference, like the host-data table. The
copying collector gets one more phase between `ProcessWorklist` and
`SweepExternRefs`:

```text
for each Live slot:
    match forwarding_ref(old object):
        Some(new) => slot = Live(new)        // the target survived and moved
        None      => slot = Cleared, queue the id
```

The phase has to be part of the same atomic collection: `CopyingCollection`'s
`Drop` finishes an interrupted collection from `ProcessWorklist` or
`SweepExternRefs`, and would need `SweepWeakRefs` in that list. Slots are not
traced, so a target reachable only through slots dies, which is the point.
Cost: a pass over the table per collection (8 bytes a slot, and a collection
is already linear in the live set), nothing on the allocation or mutator path.

The embedding API is four methods on `Store` and `Caller`, for example
`weak_ref_new(&Rooted<AnyRef>) -> WeakRefId`, `weak_ref_get(id) ->
Option<Rooted<AnyRef>>`, `weak_ref_free(id)` and `weak_refs_take_cleared() ->
Vec<WeakRefId>`, exposed to the guest as host imports taking and returning
`anyref` (Wasmtime supports `anyref` in host function signatures). The cleared
state is permanent, as the specification needs: once `deref` has returned
`undefined` it always does.

Guest protocol:

* `new WeakRef(t)` calls `weak_new(t)` and stores the id in the instance with
  a **guard externref**, so that the slot is freed when the WeakRef object
  itself dies (the same sentinel mechanism queues the id to free). Without the
  guard, every dropped `WeakRef` would leak a slot.
* `deref()` calls `weak_get(id)`.
* KeepDuringJob: the constructor and `deref` push the target on a strong guest
  list that the job-queue drain clears, so a target cannot disappear in the
  middle of the job that created or read it.
* `FinalizationRegistry` could use one slot per registration instead of the
  sentinel, which would make its registry weak as well; the sentinel already
  does the notification.

A weak table would also let a registry be collected, and would let a key's
table see a dead collection without a poll; the sentinel covers the rest.

#### Effort

| Piece | Where | Estimate |
| --- | --- | --- |
| `WeakRefTable`, trace-state plumbing, sweep phase, `Drop` path | `vendor/wasmtime` (copying collector only) | 1 to 2 days |
| `Store`/`Caller` API, rooting, free list and guard queue | `vendor/wasmtime` | 1 day |
| Collector tests: moves, deaths, growth, `Drop` mid-collection, many slots | `vendor/wasmtime` | 1 day |
| Host imports and linkage (`host.rs`, `javascript.rs`) | Ferroscript | 0.5 day |
| `WeakRef`, KeepDuringJob (a strong guest list cleared when the job queue drains) | `src/collections.js`, `__fsDrain` | 1 day |
| Tests that observe collection | `tests/js`, Rust tests | 1 day |

About five days for the copying collector alone. The risks are collector
invariants (forwarding references must be read before the spaces flip back,
the sweep must see exactly the objects the worklist did) and the guest
protocol (a collection can happen at any allocation, so a target read through
`weak_get` must be in a Wasm local before the next allocation).

#### Upstream

The mechanism is general and small (about 150 lines in the copying collector
and a table), and embedders that run another language's weak references on
Wasm GC have the same need, so it looks upstreamable as a "weak GC handle" API.
What stands in the way: Wasmtime would want the reference-counting collector
to support it too (a weak slot cleared when a count reaches zero, and the
no-GC collector trivially live), a reviewed public API and `gc` tests, and
agreement on the name and the cleared-queue shape. The Wasm GC proposal has no
weak references, so this would be an embedder feature, not a spec one. I did
not check Wasmtime's issue tracker or release notes for existing work (no
network access from here); raise it upstream before building it. Until then it
stays a local patch beside the existing diagnostics in `ferroscript.patch`.

#### Rejected

* Keeping `VMGcRef`s or heap indices in host memory: they dangle after the
  next collection.
* `Rooted`/`ManuallyRooted`: strong, so the target never dies.
* A guest-side mark phase or a periodic `gc_heap_object_statistics` census:
  the guest cannot see the collector's reachability, and the census is
  per type, not per object.
* Reference counting in the guest for tracked targets: it cannot see
  references held by the rest of the program.

## Measurements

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

