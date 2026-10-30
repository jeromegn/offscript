# Map and Set

Lane: collections-native. Status: implemented. Measured against trunk
`8084880` (after the closure-private collection helpers of batch 38).

Map and Set are runtime builtins over an insertion-ordered hash table in
Wasm GC arrays. Each entry used to be a six-property JavaScript object,
about 200 bytes once its property map and values array were counted; an
entry is now 10 to 18 bytes of array slots. Every collection of the copying
collector copies the live set, so the same change shrinks the heap and
collection work. WeakMap and WeakSet are unchanged (docs/weak-references.md):
their entries live on the keys, a different structure for a different
reachability rule.

## Representation

A Map or Set is an ordinary `Object` whose `value` field holds its
`CollectionTable` (`vendor/jawsm/src/wasm.rs`):

```
CollectionTable {
  entries: AnyrefArray   // Map: key, value, key, value, ...; Set: key, key, ...
  index:   I32Array      // bucket heads, then one chain link per entry; empty when small
  used:    i32           // entry positions in use, deleted ones included
  size:    i32           // live entries
  flags:   i32           // bit 0 Set, bit 1 a cursor may read the table, bit 2 cleared
  next:    CollectionTable?  // set once the table is replaced (below)
}
```

- **Positions are insertion order.** A new entry takes position `used`. A
  deleted entry keeps its position with the internal empty marker (3i31,
  the same marker array holes use, which no JavaScript value can be) as its
  key, and its value slot is cleared so the value can be collected.
- **Capacities are 2^k - 1 entries** (3, 7, 15, 31, ...). With the 16-byte
  allocation unit and the 20-byte array header, these sizes fill their
  arrays exactly. Up to 7 entries there is no index: a lookup scans at most
  7 keys, which costs about what hashing does and saves the index array,
  48 bytes per small collection. From 15 entries on, `index` has
  `(capacity + 1) / 2` buckets, which is at most two entries per bucket, and
  chains run through `index[buckets + position]`, with -1 ending a chain.
  Deleted entries stay in their chains and match no key.
- **Growth and compaction.** An insertion into a full table rebuilds it at
  the same capacity if at least half of the positions are deleted, and
  otherwise at twice the capacity plus one. A deletion that leaves fewer
  than a quarter of a 31-or-larger table live halves it. A table whose last
  entry is deleted drops its arrays, unless a cursor may still read it.
  `clear()` drops them too. A rebuild copies the live entries in order and
  rehashes them; no hash is stored per entry.
- **Empty and small collections.** `new Map()` allocates the Object, its
  property map and the table (128 bytes, no arrays: the empty arrays are
  shared). The first insertion allocates three positions.

## Keys: SameValueZero

`fs_collection_hash` and `fs_collection_find` are WAT in
`src/collections.rs`, which replaces the runtime's stubs: comparing two
arbitrary values by identity needs `ref.eq` on `(ref null eq)`, which the
`wasm!` DSL cannot express.

- **Hash.** Numbers by their bits, with +0 and -0 equal and every NaN one
  value. Strings by FNV-1a over their UTF-16 units, the same for both string
  representations and for ropes, which hashing flattens in place. BigInts by
  sign and digits. Booleans, null and undefined by their immediate value.
  Objects and symbols by an identity number assigned on first use and kept
  in the property map's `identity` bits or the symbol. A mix step finishes
  every hash. String hashes are not cached, so each lookup with a string
  key hashes it again, which costs its length.
- **Find.** The search key is classified once, as a number, string, BigInt
  or identity key, so each candidate costs one comparison of the right kind:
  `ref.eq` for objects, symbols and immediates; the value for numbers; code
  units for strings, after a length check; digits for BigInts.
- **Canonical keys.** `set`, `add`, `getOrInsert*`, the constructors and
  `Map.groupBy` store +0 for -0 (CanonicalizeKeyedCollectionKey). Lookups
  need no canonicalization.

An object key costs nothing beyond its identity number. Functions are the
exception: they have no property map until one is needed, and identity
hashing materializes it, with `length`, `name` and, for a non-arrow
function, the `prototype` object, as on trunk. That costs about 430 bytes
per `function` key and 160 per arrow function (the layout report below),
which matters for Sets of listeners. A cheaper identity for functions would
need a field on `Function` (16 bytes per closure) or a lazy representation
that records the identity next to the lazy name; the second touches every
reader of `Function.properties`, in the runtime, the compiler and
`src/temporal.rs` and `src/intl.rs`.

## Live iteration

Iterators, `forEach` and the Set methods read the table through a cursor
(`CollectionIteratorRecord`: a table, the next position, a kind). The
specification's model is a list in which deletion leaves an empty slot,
appended entries go at the end, and `clear()` empties every slot. A cursor
sees exactly that.

- **Deletion and addition** need nothing: positions do not move, and a
  cursor skips empty markers and reads up to the current `used`.
- **Compaction moves positions.** Creating a cursor sets the table's cursor
  flag. A flagged table is never compacted in place: the rebuild goes into a
  new table, which replaces it in the Map or Set object. The old table keeps
  `next`, and its `index` keeps the ascending positions that the rebuild
  removed. A cursor that finds `next` set moves to the new table, and its
  position goes down by the number of removed positions before it (a binary
  search). It repeats this through every replacement it slept through.
  `clear()` on a flagged table works the same way: the old table is marked
  cleared, and a cursor continues at position 0 of the new table, where
  entries added after the clear are.
- **A finished iterator stays finished**, as a completed generator would,
  and drops its table.
- **Retention.** Tables that were never iterated are compacted in place and
  allocate nothing for cursors. Once a table has been flagged, each of its
  compactions allocates the new table (48 bytes) and the removed positions
  (4 bytes each). Those are garbage unless an unfinished iterator still holds
  an older table. An iterator that waits while its collection churns
  therefore retains about 4 bytes per deleted entry, until it advances or
  dies. In the churn test, 100,000 deletions with a waiting iterator left
  418 KB, against 7 KB without one (`churn_keeps_storage_proportional_to_live_entries`).
  V8's obsolete-table chain has the same bound. Bounding it by the table
  size instead would need either a stored position per entry (4 to 8 bytes
  each, for every iterated table) or references from the table to its
  iterators. Neither seemed worth it for this case.

## Builtins and the prelude

Each native method is a runtime builtin with the specification's name and
length, materialized lazily (`fs_lazy_builtin`). It checks its receiver's
brand: the table's Set bit must match. Iterators check their record's
kind. `%MapIteratorPrototype%` and `%SetIteratorPrototype%` are created
with the other intrinsics in every realm (`fs_create_collection_iterator_prototypes`),
and an iterator gets the prototype of the realm whose method created it.

`src/collections.js` keeps:

- **The constructors.** They are JavaScript, so `new.target`, subclassing
  and the realm of GetPrototypeFromConstructor come from the compiler and
  `fs_js_intrinsics` (docs/realms.md). They call
  `JAWSM.collectionInstall(Map.prototype, Set.prototype)` once. That call
  defines the native methods in specification order, the `size` getters,
  the `@@iterator` aliases (`Set.prototype.keys` is `values`) and
  `@@toStringTag`. It returns the five internal operations that the
  prelude keeps in its closure: bind a table to a new object, step a
  cursor, copy SetData, append to a `groupBy` group, and fill.
- **The Array fast path of the constructors.** `new Map(iterable)` reads
  `set`, checks that it is callable, and reads `iterable[@@iterator]`, all
  as the specification orders it. If the adder is the intrinsic method and
  the method is the realm's `%Array.prototype.values%` with
  `%ArrayIteratorPrototype%.next` intact, `fill` adds the Array's elements
  directly. Otherwise the generic iteration runs. `fill` reads the length
  and each element by index on every step, as the Array iterator does, so
  holes read through the prototype, and getters that change the array or
  the collection are seen identically. An error after a Map entry has been
  read closes an equivalent Array iterator, so a `return` that a program
  put on `%ArrayIteratorPrototype%` still runs.
- **The Set methods that take a set-like argument** (`union`,
  `intersection`, `difference`, `symmetricDifference`, `isSubsetOf`,
  `isSupersetOf`, `isDisjointFrom`), with GetSetRecord, GetIteratorFromMethod
  and IteratorClose in the specification's order. Their SetData operations
  call the intrinsic natives captured at start-up, never the receiver's
  properties. Loops over the receiver use a cursor, so entries that a
  callback adds or re-adds are visited, and deleted ones are not.
- **`Map.groupBy`**, which groups into a Map that user code cannot reach
  before it returns. `@@species`, `name` and the read-only `prototype`
  properties are also defined here.

**Iteration without result objects.** `fs_iterator_step(iterator, next)`
is IteratorStepValue with a cached `next`. It returns the value or a done
marker, an iterator record, which no JavaScript value can be. For-of, array
and call spread, array destructuring and the iterator path of `Array.from`
use it. When `next` is the running realm's intrinsic Map, Set or Array
Iterator `next` and the iterator is one of theirs, the value comes straight
from the source. The result object that `next` would have created is a fresh
ordinary object with two data properties, so skipping it is unobservable.
Any other `next`, including a replaced one or another realm's, is called as
before. `get_iterator` creates the Array iterator itself when the method is
the realm's `%Array.prototype.values%`, which only does that. The Array
paths are not specific to collections. They are there because
`for (const [k, v] of map)` destructures every entry through the Array
iterator, so they are a separate commit.

## Measurements

Host: Ryzen 9 7950X, `test262` profile CLI, user-space instructions
(`perf stat -e instructions:u`). The busy shared host does not affect
instruction counts.

### Memory

Live GC heap after a full collection, per entry, beyond the keys and
values (`scripts/agent-cargo.sh test --lib -- collection_layout_report --ignored --nocapture`).
Integer, string and object keys measure the same, since the table stores
references.

| Bytes per entry | Trunk n=10 | n=1,000 | n=100,000 | Branch n=10 | n=1,000 | n=100,000 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Map | 207-210 | 197 | 207 | 38.9 | 14.5 | 18.4 |
| Set | 207-210 | 197 | 207 | 32.5 | 10.4 | 13.1 |

With function keys the same report adds about 430 bytes per key
(`function () {}`) or 160 (`() => 0`) on trunk and branch alike: the
key's materialized property map, measured at 100,000 keys.

A copying collection copies exactly the live bytes, so these are also the
bytes that every collection copies per entry: 11 to 20 times fewer than on
trunk, and one or two arrays per collection instead of six objects per
entry to forward and scan.

At n=10 the Map or Set object's own 128 bytes are spread over the entries.
At 100,000 the capacity is 131,071, 76% full. A full table needs 8 bytes
per Map entry and 4 per Set entry, plus 6 bytes of index (a chain link and
half a bucket head): 14 and 10 bytes.

| Each collection | Trunk | Branch |
| --- | ---: | ---: |
| `new Map()` / `new Set()` | 432 | 128 |
| Set with 1 entry | 624 | 160 |
| Map with 1 entry | 624 | 176 |
| Set with 5 entries | 1,280 | 176 |
| Map with 5 entries | 1,280 | 208 |

Peak resident memory of whole runs (`ru_maxrss`, warm code cache; an
empty program is 22 MB on both):

| Workload | Trunk | Branch | QuickJS-NG (Bowser build) |
| --- | ---: | ---: | ---: |
| 200,000-entry Map and 200,000-string Set, retained across 2,000,000 small allocations | 546 MB | 153 MB | 50 MB |
| 100,000 small Sets (2 entries) and Maps (1 entry), retained | 284 MB | 88 MB | 72 MB |
| perf-gc's `map_set` churn (bounded live set) | 39 MB | 29 MB | 14 MB |

The retained Map's live data is mostly the boxed numbers and strings it
refers to (32 to 64 bytes each). The rest of the gap to QuickJS is the
copying heap's reserve and growth policy (docs/gc-heap.md on agent/perf-gc).
Every collection copies the live set; the tables are now one or two arrays
per collection instead of six objects per entry, and their index arrays
hold no references for the collector to scan.

### Instructions per operation

`bench/collections/run.py`: ROUNDS × SIZE operations minus the same
program with zero rounds, divided by the operation count. The loop and
its own work (`S += ...`, about 430 instructions) are included.
"int" keys are numbers, and "str" keys are flat strings such as `'key123'`.

| Operation | Keys | Trunk 10 | 1,000 | 100,000 | Branch 10 | 1,000 | 100,000 | QuickJS 10 | 1,000 | 100,000 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `map.set` (new keys, new Map) | int | 20,229 | 37,190 | 54,553 | 4,028 | 2,827 | 2,926 | 1,565 | 21,108 | 5,416 |
|  | str | 21,774 | 37,348 | 59,326 | 5,743 | 4,031 | 4,305 | 1,676 | 1,416 | 1,559 |
| `map.set` (overwrite) | int | 6,557 | 6,509 | 8,370 | 2,538 | 2,438 | 2,359 | 1,139 | 20,904 | 1,812 |
| `map.get` | int | 6,347 | 6,311 | 8,160 | 2,533 | 2,430 | 2,359 | 1,069 | 20,835 | 1,757 |
|  | str | 6,320 | 6,669 | 8,801 | 3,110 | 3,378 | 3,465 | 1,009 | 1,018 | 1,063 |
| `map.has` (miss) | int | 9,432 | 10,662 | 14,669 | 2,487 | 2,478 | 2,387 | 1,191 | 40,757 | 1,432 |
| `map.delete` + `set` | int | 31,055 | 60,844 | 86,667 | 5,629 | 5,615 | 5,768 | 2,096 | 21,863 | 2,804 |
| `for (e of map)` | int | 13,426 | 18,789 | 38,681 | 1,608 | 1,228 | 1,572 | 1,442 | 1,245 | 1,258 |
| `for (v of map.values())` | int | 12,849 | 17,929 | 36,925 | 1,241 | 695 | 768 | 561 | 331 | 502 |
| `for ([k, v] of map)` | int | 22,577 | 28,482 | 52,458 | 6,179 | 5,829 | 6,640 | 3,770 | 3,583 | 3,750 |
| `[...map.keys()]` | int | 12,588 | 17,617 | 36,844 | 1,269 | 660 | 602 | 939 | 470 | 494 |
| `map.forEach` | int | 12,222 | 17,792 | 36,329 | 1,124 | 847 | 873 | 713 | 407 | 418 |
| `new Map(entries)` | int | 37,926 | 52,786 | 66,309 | 3,324 | 1,909 | 1,917 | 1,723 | 21,074 | 5,344 |
| `set.add` (new Set) | int | 20,219 | 37,531 | 52,801 | 3,878 | 2,652 | 2,679 | 1,524 | 21,069 | 5,377 |
| `set.has` | int | 8,141 | 8,032 | 9,265 | 2,562 | 2,451 | 2,381 | 1,055 | 20,821 | 1,763 |
| `for (v of set)` | int | 12,613 | 17,780 | 34,011 | 1,024 | 612 | 627 | 490 | 294 | 327 |
| `new Set(array)` | int | 36,327 | 50,046 | 67,397 | 2,725 | 1,299 | 1,323 | 1,566 | 20,920 | 5,190 |

QuickJS-NG's hash of small integers collides badly at about 1,000 keys,
hence its 20,000-instruction column. Its string and 10-key columns are its
real costs.

What remains per operation is mostly the call. In the same loop,
`S += K[i]` costs 427 instructions, `S += m.size` 1,749 and
`S += m.get(K[i])` 2,207. So a builtin method call or getter costs about
1,300 instructions before the table is touched, and the lookup itself
about 450, including the argument array and a string key's hash.
`for ([k, v] of map)` destructures each `[key, value]` pair through the
Array iterator protocol. With only the Map paths, that cost about 9,000 of
10,300 instructions per entry: a call of `@@iterator`, two calls of `next`
with result objects, and IteratorClose's lookup of `return`. The Array
iterator paths remove the calls and result objects, leaving about 4,600
per entry. What remains is creating the Array iterator object (112 bytes)
and IteratorClose's `return` lookup through three prototypes. A lowering
of array patterns that reads a pristine Array by index, and proves that no
`return` exists, would remove the rest; that is compiler work beyond this
lane. The same paths speed up Arrays in general:

| Per element | Trunk 10 | 1,000 | Branch 10 | 1,000 | QuickJS 10 | 1,000 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `for (v of array)` | 3,413 | 2,811 | 1,101 | 685 | 655 | 448 |
| `var [a, b] = pair` | 11,942 | 11,947 | 7,343 | 7,203 | 3,007 | 2,968 |

### Workloads, output and start-up

| | Trunk | Branch |
| --- | ---: | ---: |
| retained Map and Set workload (above) | 73.9 G instructions | 48.8 G (-34%) |
| small collections workload | 56.1 G | 41.5 G (-26%) |
| perf-gc `map_set` | 64.4 G | 47.4 G (-26%) |
| minimal program (`print(1)`) output | 916,744 bytes | 892,571 bytes (-2.6%) |
| minimal program run, warm cache | 32.11 M instructions | 31.83 M (-0.9%) |

The prelude lost its JavaScript hash table, which was compiled into every
program, and start-up runs one native install instead of about 30
`defineProperty` calls.

`scripts/perf-gate.py` against trunk `8084880` (CPUs 22 and 23, one score
repetition, two runs): Zoo instructions -0.7% (raytrace) to +0.1%
(deltablue), compile instructions -4.4% to -5.3%, outputs -1.7% to -2.6%.
The Zoo programs use no Map, Set or for-of. Both runs failed on wall-clock
scores, but on different workloads each time: deltablue -30.6% and crypto
-17.1%, then raytrace -32.4%, deltablue -17.6% and splay -29.8%, with
richards +21.7% and +11.9%. The host's load average was 40 on 32 CPUs.

## Correctness

- `tests/js/map-set-native.js` covers SameValueZero keys of every kind,
  iterators across compaction, several waiting iterators, clear, `forEach`
  mutation, a 60,000-step random comparison with a model, the constructor
  fast path (prototype getters on holes, entry getters that grow the source,
  IteratorClose on a bad entry, replaced `next` and `@@iterator`,
  subclasses), upserts during compaction, brand checks, live Set-method
  loops and the iteration fast path's fallbacks. QuickJS-NG agrees on every
  check.
- `collections::collection_layout` (library tests) bounds storage after
  churn, with and without a waiting iterator.
- Test262 (pinned suite, both compiler configurations): built-ins/Map, Set,
  MapIteratorPrototype, SetIteratorPrototype, WeakMap, WeakSet, Iterator,
  Array/from, Array/prototype/{values,keys,entries}, ArrayIteratorPrototype,
  Object/groupBy, WeakRef, FinalizationRegistry, language/statements/for-of,
  for and for-in, every `dstr` directory, language/destructuring,
  assignment, rest parameters, yield, generators, and the array, call, new
  and super spread directories: 20,261 variants. No variant that passes on
  trunk fails, and 6 more pass (Array iterators over resizable buffers).
  The stratified sample passes all 559 variants.

## Remaining costs

- **Calls** (about 1,300 instructions per builtin method or getter) belong
  to the call path.
- **Array destructuring of entries** (above): about 4,600 instructions per
  entry.
- **Function keys** materialize the function's property map.
- **String keys** are hashed on every lookup. A hash cached in the string
  would need a field on `String`, 16 bytes per string with the current
  padding.
- **`size`** allocates a Number box per read, as every numeric result does.
- **A waiting iterator** retains the removed positions of each compaction
  (above).
