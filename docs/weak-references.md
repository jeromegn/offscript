# Weak references

Wasm GC has no weak references. This note covers what Ferroscript does about
that today and what the runtime would need to do more.

1. [WeakMap and WeakSet: entries stored on the key](#weakmap-and-weakset-entries-stored-on-the-key)
   (implemented), including the choice of where the per-key slot lives and the
   measurements behind it.
2. [WeakRef and FinalizationRegistry](#weakref-and-finalizationregistry)
   (investigation only).

## WeakMap and WeakSet: entries stored on the key

### Behavior

A `WeakMap` or `WeakSet` is only an identity (`WeakCollection`: a hash seed, a
kind and a brand). It references no key and no value. Every entry lives in a
hidden table on its key (`WeakTable`): open-addressed `(collection, value)`
pairs, found by the collection's identity. An entry is therefore reachable
exactly as long as its key is, which is ephemeron behavior for the common shape
(a long-lived map and short-lived keys). A memoization cache keyed by request
or node objects no longer retains them, or their values, after the keys die.
`get`, `set`, `has` and `delete` are expected O(1) in the number of entries and
in the number of collections a key belongs to. The methods are runtime builtins
(`WeakMap_get` and friends in `vendor/jawsm/src/wasm.rs`); `src/collections.js`
keeps the constructors, `getOrInsertComputed`, and `WeakRef` and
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
live and a 1 GiB GC heap. The entries now stored on their keys leave 277,488
bytes live, 720 bytes more than a program that allocates nothing, and the heap
stays at its initial 8 MiB. `weak-keys.js` in `tests/js` covers every key
kind, frozen, sealed and non-extensible keys, Proxy keys (no trap runs),
symbols, invisibility and a randomized comparison against `Map`.

### Remaining leak shape

An entry is reachable from its key, never from its collection, and the
runtime cannot see a collection die. **If the collection becomes unreachable
before a key does, its entries stay alive as long as the key does.** Trunk
frees them with the collection. So the pattern

```js
function walk(root) {
  const seen = new WeakSet();       // dies on return
  visit(root, seen);                // adds every node of a long-lived graph
}
```

leaks one entry per `(call, node)` for as long as the nodes live. A long-lived
map with short-lived keys, the usual cache, frees everything.

What bounds the damage today:

* A leaked entry is one 8-byte `(collection, value)` pair in its key's slot
  array (about 11 bytes at the table's 75% maximum load) plus the dead
  collection's 32-byte identity object, which is the smallest GC object. The
  test `a_dead_collection_leaves_a_bounded_entry_on_a_live_key` measures 45
  bytes per dead `WeakSet` over one live key. A WeakSet's value is a constant.
  The first entry of a key adds a 32-byte `WeakTable` and a 48-byte slot
  array.
* The table is per key: it never outlives its key, and a key that belongs to a
  few collections has a table of one or two pairs.
* `delete` removes the entry, shrinks the table when sparse, and drops the
  slots when the last entry goes.

What would fix it is a weak reference to the collection: with the host
mechanism described below, a key's table could hold the collection weakly and
purge entries whose collection was collected (the same sweep that FinalizationRegistry
needs). Until then, a short-lived collection over long-lived keys should be a
`Set` or `Map` that the program clears, or one long-lived collection with
per-use values.

`WeakRef` and `FinalizationRegistry` are unchanged: they hold their targets
strongly, as the specification allows.

## WeakRef and FinalizationRegistry

Investigation only; nothing here is implemented. `WeakRef` keeps its target and
`FinalizationRegistry` keeps only its unregister tokens, which the
specification allows: `deref` may always return the target and cleanup
callbacks may never run. This section describes what real behavior would need
from the host, which is our own Wasmtime embedding, so none of it is blocked.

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
when the target moves, or clears when it dies. These differ, and the first is
available today.

#### Death notification with stock Wasmtime (FinalizationRegistry)

Give each registered target a sentinel `externref` that only the target
refers to. When the target becomes unreachable, so does the sentinel; the
existing sweep then drops the sentinel's host data. If that host value is a
guard whose `Drop` pushes the registration's id onto an `Arc<Mutex<Vec<u32>>>`
queue, the host learns of the death during the collection, with no change to
Wasmtime. The guard cannot call back into the store (it runs inside the
collector), so it only queues.

I checked the mechanism with a throwaway probe (not committed): a Wasm struct
holding an `externref` whose host data is a `Drop` counter, collected through
`Store::gc`. The count stays 0 while the struct is reachable and becomes 1 in
the collection after the struct is dropped.

The sentinel lives in the per-key slot added for WeakMap (the same `Interner`
field, or a second entry in the `WeakTable`), so it costs nothing for objects
that are never registered. The guest side is a registry of cells keyed by
registration id, a `weak_next_cleared() -> i32` import that pops the queue,
and a hook where the job queue drains (`__fsDrain`, and the HTTP dispatch loop
after each request) that schedules `cleanupCallback(heldValue)` jobs for the
ids it returns. `unregister` removes the cell; a sentinel that later dies finds
no cell and is ignored. Held values stay in the guest registry, so they are
strong, as the specification requires. Tokens are held weakly by storing them
as keys of a `WeakMap` from token to cells, which the new key-side tables make
exact.

Limits: one 32-byte `externref` plus a host box and slab slot (about 100
bytes) per registration; the registry stays alive while any of its targets
does, so a registry the program dropped can still run callbacks (permitted:
callbacks are optional); and the sweep is linear in the number of `externref`s
at every collection, which exists today. Effort: about two days including a
test that allocates and drops targets under a small heap.

#### A weak-root table (WeakRef, and exact FinalizationRegistry)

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
* `FinalizationRegistry` uses one slot per registration and the cleared queue,
  as above, instead of the sentinel; cleanup jobs run from the drain hook.
* Tokens are weak slots too, or `WeakMap` keys as above.

The same table fixes WeakMap's remaining leak. The identity object stored in a
key's `WeakTable` would hold a weak slot, so a table that is resized or
looked up can purge the pairs whose collection is `Cleared`, bounding what a
long-lived key keeps for dead collections to a table's worth until the next
resize. That is a host call (or a bitmap in guest memory that the sweep sets)
per entry per resize.

#### Effort

| Piece | Where | Estimate |
| --- | --- | --- |
| `WeakRefTable`, trace-state plumbing, sweep phase, `Drop` path | `vendor/wasmtime` (copying collector only) | 1 to 2 days |
| `Store`/`Caller` API, rooting, free list and guard queue | `vendor/wasmtime` | 1 day |
| Collector tests: moves, deaths, growth, `Drop` mid-collection, many slots | `vendor/wasmtime` | 1 day |
| Host imports and linkage (`host.rs`, `javascript.rs`, HTTP sessions, the split-runtime units) | Ferroscript | 0.5 day |
| `WeakRef`, `FinalizationRegistry`, KeepDuringJob, cleanup jobs, drain hook | `src/collections.js`, `__fsDrain` | 1 to 2 days |
| WeakMap purge of dead collections | `vendor/jawsm/src/wasm.rs` | 1 day |
| Tests that observe collection (the pinned Test262 has none: no `$262.gc`) | `tests/js`, Rust tests | 1 day |

About a week for the copying collector alone, with FinalizationRegistry
available after the first two days if it takes the sentinel route. The risks
are collector invariants (forwarding references must be read before the
spaces flip back, the sweep must see exactly the objects the worklist did) and
the guest protocol (a collection can happen at any allocation, so a target
read through `weak_get` must be in a Wasm local before the next allocation).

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
