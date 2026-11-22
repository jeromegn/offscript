# The plain-object model: measurements and a proposal

The later [R2 implementation](shapes-r2-followup.md) supersedes the attribute, accessor,
prototype, freeze/seal and deletion cliffs described below. Compact shapes now
carry descriptor flags; the 64-key and shape-budget dictionary fallbacks remain.
The count cap is now 32,768, with the separate metadata budget unchanged.
The metadata budget (`FS_SHAPE_WORDS`) has since risen from 262,144 to
1,048,576 words; see [The words budget](#the-words-budget-for-long-lived-agents).

Lane: collections-native, part 2, then object-model. Status: steps 1, 2
and 4 implemented ([Step 1](#step-1-keeping-objects-compact-implemented),
[Step 2](#step-2-construction-implemented); step 4, without inline slots, in
docs/object-layout.md); the rest is proposed. The note describes how an ordinary object is laid out and
accessed, with byte and instruction counts, and proposes a compact
representation in steps that can merge independently. The measurements in
the first sections are from trunk `8084880`, before step 1.

All sizes are GC heap bytes: a 16-byte header, then the fields, rounded up
to a multiple of 16 (Wasmtime's copying collector). References and `i31`
values are 4 bytes. An array has a 4-byte length after the header, so an
array of n references takes 20 + 4n bytes, rounded up.

## How a plain object is laid out today

```
Object       { properties: PropertyMap, own_prototype: anyref, value: anyref }        12 B -> 32
PropertyMap  { key_filter: i64, entries: PropertyEntriesArray, size: i32,
               interner: Interner?, identity: i32, shape: PropertyShape?,
               values: PropertyValuesArray }                                         32 B -> 48
PropertyShape{ parent, key: i32, keys: I32Array, id: i32, transition }               shared
Property     { value: anyref, flags: i32, key: i32 }                                 12 B -> 32
Interner     { dynamic names, symbol entries, private brands, name index, weak table } 48, cold
```

(`vendor/jawsm/src/wasm.rs`, the type section.) A map has two forms:

- **Compact.** `shape` is a shared, immutable list of keys in insertion
  order, and `values[i]` holds the value of `shape.keys[i]`. This is on by
  default (`fs_compact_properties_enabled`, off only in the unoptimized
  configuration and the REPL). Only keys that are module data offsets and
  default data properties (writable, enumerable, configurable, no accessor)
  qualify. `values` grows 3, 6, 12 and is capped at 16.
- **Dictionary.** `shape` is null. `entries` holds one 32-byte `Property`
  record per key, with its attributes, in insertion order. Symbol keys,
  dynamic string keys and private brands live in the cold `Interner`.

`key_filter` is a 64-bit absence filter over key offsets. `identity` keeps
the object's Map/Set hash in its low 31 bits and non-extensibility in its
high bit. `Object.value` is the internal slot of exotic objects (a
`CollectionTable`, `DateRecord`, `ProxyRecord`, promise record, ...) and
null for plain ones. Arrays, functions, promises, generators, arguments
objects and the global object are other structs with their own
`properties` field.

### What objects cost

Live bytes per object after a full collection, values shared so that only
the object counts (`scripts/agent-cargo.sh test --lib -- object_ --ignored --nocapture`,
`src/compact_properties.rs`):

| Object | Bytes | Made of |
| --- | ---: | --- |
| `{}` | 80 | Object 32 + PropertyMap 48 (empty arrays are shared) |
| `{x, y}` | 112 | + values array of 2 (28 -> 32) |
| `{x, y}`, by `o.x = ...; o.y = ...` | 112 | the same; growth reaches capacity 3 |
| 5 properties | 128 | values array of 5 (40 -> 48) |
| 8 properties | 144 | |
| 16 properties | 176 | the compact limit |
| 17 properties | 720 | dictionary: entries array 96 + 17 `Property` records of 32 |
| `new P(x, y)` with `this.x = x` | 112 | the same as the literal |
| `new C()`, class fields | 112 | src/construction.rs pre-sizes the values array |
| `{x, y, z}` then `delete o.z` | 176 | deleting converts to a dictionary, permanently |
| `{x, y}` after `Object.getOwnPropertyDescriptor(o, 'x')` | 176 | a descriptor read converts too |
| `{x, y}` plus one symbol key | 320 | dictionary plus an `Interner` |
| `{x, y}` once the program has 600 shapes | 192 | the shape table is full (below) |
| `[a, b]`, for comparison | 80 | Array 48 + elements 32 |

So `{x, y}` is 112 bytes, not 148. The GC lane's 148 also counted the
boxed number its benchmark stored (32) and the holding array's slot (4).
Three allocations make one object: the Object, its map and its values.

Bytes allocated per construction, garbage included, beyond a loop's own
64 bytes: a `{x, y}` literal 112. `new P(x, y)` of a function is 144: the
object, plus a 32-byte `FunctionMetadata` (new.target and the current
constructor) that every `new` allocates. A `new` of a class read by name is
112, because src/construction.rs caches the site's metadata.

### Cliffs into dictionary form

The compact form is fast and fairly small, but several common things left
it, and none of them came back. Step 1 removed cliffs 1, 2 (up to 64 keys),
4, 5 and 6 for symbols; dynamic names and attributes remain:

1. **The shape table holds 512 shapes per agent.** It is never evicted and
   is shared by every realm. A shape is one key appended to its parent, so
   `{a, b}` uses two. `fs_property_transition` returns null once 512 exist,
   and every later layout is a dictionary. A program that had created 600
   two-key shapes paid 192 bytes for a new `{x, y}` instead of 112, plus
   dictionary lookups. Framework code has thousands of distinct object
   layouts, so after start-up most new layouts would be dictionaries.
2. **More than 16 keys** (720 bytes for 17).
3. **Any non-default attribute or accessor**: `Object.defineProperty` with a
   non-default flag, getters in literals, `Object.freeze` and `seal`. Every
   `F.prototype` is a dictionary, because `constructor` is non-enumerable.
   That matters for inherited reads (below).
4. **`delete`** of a present key, even the last one added.
5. **Reflection.** Any `propertymap_get` hit on a compact map materializes
   it: `Object.getOwnPropertyDescriptor`, `defineProperty` on an existing
   key, and for-in's liveness check after a deletion elsewhere in the
   program. `hasOwnProperty` and `in` avoid this (`fs_compact_slot`).
6. **Symbol keys** and dynamic (non-data) string keys: an `Interner`, and a
   dictionary.

## How lookups use it

- **Named reads and writes** compile to `fs_read_named_property` and
  `set_property_value`. When lookups are optimized, `lookups::read_sites`
  gives each site a private 24-byte cell in linear memory and calls the
  `_at` variants (`src/lookups.rs`). An own hit (`fs_read_named_property_at`)
  needs a plain Object with no internal value and a compact map. It
  validates the cached slot against the live shape: `slot < size` and
  `shape.keys[slot] == name`, then reads `values[slot]`. That is six
  dependent loads (object, map, shape, keys, values, element), and there is
  no shape-identity guard.
- **Inherited hits** (`fs_read_inherited_at`) check the receiver's shape id
  and those of up to two intermediate prototypes, all of which must be
  compact. They then validate the holder's slot hint against the holder's
  keys, or against its entries if the holder is a dictionary, which every
  `F.prototype` is.
- **Misses** fall back to `fs_compact_slot` and `propertymap_get`, through
  a shared 512-cell slot cache indexed by `(key ^ (key >> 9)) & 511` and the
  `key_filter`. Their collisions depend on data offsets, so adding a runtime
  name moves them (docs/realms.md, "Data offsets").

User-space instructions per loop iteration, minus an empty loop, which
costs 142 in Ferroscript and 234 in QuickJS-NG's interpreter
(`bench/objects/run.sh`: 1,000,000 iterations in a function, 8 MiB heap,
trunk `8084880`):

| Operation | Ferroscript | QuickJS-NG (Bowser build) |
| --- | ---: | ---: |
| `t = o.x`, own, monomorphic | 51 | 79 |
| `o.x = t`, own, existing | 67 | 71 |
| `t = o.m`, on the prototype | 303 | 118 |
| `t = objs[i & 3].x`, 4 shapes | 518 | 228 |
| `t = o.m()` | 551 | 396 |
| `t = {x: o, y: o}` | 904 | 1,403 |
| `t = new P(o, o)`, function constructor | 4,072 | 2,304 |
| `t = new C()`, class with two fields | 1,874 | 2,705 |

Own reads and writes are already cheap. The expensive operations are
inherited reads (the holder is a dictionary), polymorphic sites (one cell
per site), and creation: three allocations per object, two transitions
per literal, and for `new` of a function the metadata, the `prototype` read
and a prototype-chain walk for setters on every first store of a key
(`fs_set_named_after_own_miss`).

## Proposal

The aim is one allocation per small object, no PropertyMap for ordinary
objects, and keeping objects compact in real programs. Wasm GC shapes the
design. A struct has a fixed set of statically indexed fields: there are no
inline arrays and no dynamic field index. So "inline slots" can only be a
few named fields, read through a branch on the slot number, and the rest
must stay in an array.

### Target layout

```
Object {
  shape:         PropertyShape?   // null in dictionary form
  values:        PropertyValuesArray  // slots 2.. (shared empty array when unused)
  own_prototype: anyref
  value:         anyref           // internal slot of exotic objects
  cold:          ColdProperties?  // dictionary entries, interner, weak table, filter
  flags:         i32              // identity hash (31 bits) and non-extensible
  slot0, slot1:  anyref           // the first two property values
}                                  // 16 + 32 = 48 bytes
```

The current Object (32) and PropertyMap (48) together carry seven fields
of their own. The fields that only dictionaries, dynamic names, symbols and
weak keys need move into `cold`. With `identity` as `flags`, an object
without its first two values is 40 bytes, which rounds up to 48 anyway, so
two inline slots cost nothing.

| Object | Today | Proposed | Saving |
| --- | ---: | ---: | ---: |
| `{}` | 80 | 48 | 40% |
| `{x, y}` | 112 | 48 | 57% |
| 5 properties | 128 | 80 (48 + array of 3) | 38% |
| 16 properties | 176 | 128 (48 + array of 14) | 27% |
| a Map, Date or RegExp object | 80 + its record | 48 + its record | 32 B |
| dictionary with n keys | 80 + entries + 32n | 48 + cold + entries + 32n | about 32 B |

Each collection copies the live set, at about 6.4 instructions per byte
(docs/gc-heap.md on agent/perf-gc), so a live `{x, y}` costs about 300
instead of 720 instructions per collection. It is also one object to
forward and scan instead of three.

Instructions, estimated:

- **Own hit.** `object.shape`, `shape.keys[slot] == name`, then `slot0`,
  `slot1` or `values[slot - 2]`: four dependent loads instead of six, and a
  well-predicted branch. That saves perhaps 10-15 of 51.
- **Literal with static keys.** The compiler knows the key list, so a site
  can resolve its final shape once (a per-site cache like the read cells)
  and create the object with one `struct.new`, its values and its shape,
  instead of three allocations and one transition per key. That is
  roughly 300 instead of 900.
- **`new` of a function.** Constructing with a cached shape and skipping the
  metadata (below) would move it toward the class path's 1,874.
- **Inherited reads.** With attributes in shapes, prototypes would be
  compact, and the existing shape-id guards would cover the holder too,
  with no dictionary probe.

### Keeping objects compact

- **Shapes without the 512 and 16 limits.** Make the transition hint
  table growable and bound shapes by memory instead of count: a shape is
  48 bytes plus a key array of 20 + 4k bytes, and the arrays could share
  structure if needed. Raise the key limit to, say, 64, beyond which a
  dictionary is reasonable.
- **Attributes in the shape.** Store each key's flags next to it in
  `keys`, or as a parallel array, so non-enumerable, read-only and frozen
  properties and prototypes stay compact. Accessors stay values; a flag
  marks them, so the hit paths reject them as they reject `AccessorMethod`
  today.
- **Deleting the last-added key** returns to the parent shape, as V8 does.
  Other deletions still convert, which is rare in hot code.
- **Reflection without conversion.** `getOwnPropertyDescriptor`,
  `defineProperty` with unchanged attributes, and for-in's liveness check
  read the compact slot instead of materializing `Property` records.

### Steps

Each step is mergeable on its own, with the gate's Test262 sample, the
affected directories and the Zoo gate; steps 3 and 4 need a full Test262
run.

1. **Stop leaving the compact form** (implemented: caps, deletion,
   reflection, symbol keys, `in`; see Step 1 below). Then:
   - **Names first seen at run time** in an agent-wide, bounded table, so
     computed and `JSON.parse` keys are compact (implemented for programs
     linked against the runtime; see Run-time names below).
   - A hash index for the entries of maps that stay dictionaries (more
     than 64 keys, or a full table): `propertymap_get` and
     `propertymap_set` scanned entries linearly, which docs/json.md
     notes for large parsed objects (implemented, with deleted entries
     instead of shifts and bounded compaction; see
     docs/property-access.md).
   - **Attributes in shapes**, which would make prototypes and frozen
     objects compact.
2. **Elide `FunctionMetadata`.** Allocate it only when the callee can
   observe it: a function that uses `new.target`, `super`, direct `eval`,
   or a derived class. Otherwise pass a shared constant. This saves 32
   bytes of garbage per `new`, about 22% of `new P(x, y)`'s allocation.
   (Implemented with the constructor's prototype cache; see Step 2 below.)
3. **Funnel access** (not needed: step 4 made Object and PropertyMap one
   struct type, so no reader changed). Route every read of `Object.properties` through a few
   runtime functions: the DSL, the raw WAT in `src/*.rs`
   (`construction.rs`, `lookups.rs`, `compact_properties.rs`, temporal and
   intl helpers), and the compiler's emitters. No behavior change, but it
   makes step 4 a local change. The other object kinds keep their
   `PropertyMap` for now.
4. **Fold the map into Object** (implemented without inline slots and
   `cold`: docs/object-layout.md; `{x, y}` is 72 bytes, two allocations) and add the two inline slots, with `cold`
   created on demand. `get_propertymap` callers that only need dictionary
   operations take `cold`. The compact paths (`fs_compact_slot`,
   `fs_compact_store`, the `_at` read and store paths and construction's
   pre-sizing) address slots 0 and 1 in the struct.
5. **Literal shapes at compile time.** One allocation per static-key
   literal, with a per-site shape cell.
6. **Optionally, the same treatment for arrays, functions and promises**,
   whose `properties` maps are usually absent or tiny.

### Risks

- **Property order.** Compact shapes already define order by insertion;
  integer-like keys are ordered by `fs_order_ordinary_property_names` for
  both forms. Inline slots change where values live, not the key order, but
  every enumeration path (keys, for-in, JSON, spread, `Object.assign`,
  structured algorithms) must read through the same slot accessor.
- **Deletion and dictionary mode.** Converting a folded object to a
  dictionary moves its values into `cold.entries`. Every path that cached
  a slot must already handle a null shape, as the `_at` paths do.
- **Exotic objects.** Proxies, String objects, typed arrays and arguments
  objects use `Object.value` or their own structs. Folding changes only
  `Object`. The structs stay distinct, which matters because Wasm GC
  canonicalizes structurally identical types and brands depend on
  `ref.test`.
- **Reflection and attributes.** Attributes in shapes add a check to every
  compact store that reaches a new key. Frozen objects must reject writes
  on the hit path, so store hits check a flag that the shape records.
- **Realms.** Shapes are agent-wide (src/realms.rs). A larger table adds
  live memory that every collection copies, about 48 bytes per shape.
- **Units and the split runtime.** Units are compiled against the
  runtime's type layout (docs/runtime-split.md), so the struct change in
  step 4 changes the runtime's id and invalidates cached runtimes once.
- **Weak keys and Map identity.** WeakMap tables move with the interner
  into `cold`. Map/Set identity moves into `flags`; src/collections.rs's
  hash reads it there.
- **Size of the change.** The runtime reads `.properties` in hundreds of
  places. Step 3 exists so that step 4 does not have to be a big-bang
  change.

What this does not address: arrays (48 + elements) and closures (176 bytes
for a closure over one variable) have their own layouts. Boxed numbers (32
bytes each) are often the largest share of a heap: retained `{x: i, y: i}`
objects hold a 32-byte box per distinct number. Those belong to other
lanes.

## Step 1: keeping objects compact (implemented)

Objects no longer leave the compact form when they are deleted from,
reflected on or given symbol keys, and the shape table and key limit are
bounded by memory instead of 512 shapes and 16 keys.

- **Shape table.** `fs_property_transition` creates up to 16,384 shapes
  (`FS_SHAPE_LIMIT`), while their key arrays hold at most 262,144 key words
  in all (`FS_SHAPE_WORDS`, 1 MB; shared along transition chains since, see
  "Shape keys"), with up to 64 keys each
  (`FS_SHAPE_KEYS`). The transition table doubles and stays at most half
  full. A layout beyond these is a dictionary, as before. Values arrays grow
  3, 6, 12, 24, 48, 64; literals and `JSON.parse` objects of up to 64
  members are created compact (`fs_json_object` now asks which form
  `create_object_literal` chose). The shapes are agent-wide and live for the
  program's lifetime: at most about 2.2 MB (16,384 × 48 bytes, the key
  words with their array headers, a 32,768-slot table), which every
  collection copies. The many-shapes workload below holds 7,759 shapes in
  781 KB, about 100 bytes each.
- **Deletion** keeps a compact map compact (`fs_compact_delete`): the last
  key returns to the parent shape; any other key rebuilds the shape from
  that key's ancestor through the later keys' transitions and shifts their
  values down. Only a full shape table converts the map. Site caches
  validate a slot against the live shape's keys, and shape-id guards prove
  absence per shape, so both stay correct when slots move.
- **Reflection.** `get_own_property` and the read-only callers of
  `propertymap_get` (prototype walks, `in`, `hasOwnProperty`, the
  `defineProperties` source, delete's configurable check) read through
  `propertymap_peek`: from a compact map, a new record with the default
  attributes, and the map stays compact. The two writers that changed a
  returned record in place (`set_property_value`, `Reflect.set`) also store
  into the slot (`fs_compact_own_write`). `Object.getOwnPropertyDescriptor`
  reads a plain object's slot directly. `defineProperty` with default
  attributes on an existing key stores through `propertymap_set`, which
  keeps it compact.
- **Symbol keys** live in the cold `Interner` in either form, and every
  reader of symbol keys (`Reflect.ownKeys`, `Object.assign`, spread,
  descriptors, freeze and its tests, delete) already read them there. Adding
  one leaves the string keys compact; a compact map's clone copies them.
- **`'name' in object`** with a string literal spelled like an identifier
  (never an index or a canonical numeric string) passes the name's data
  offset to `fs_operator_in_named`. HasProperty then compares offsets at each
  level instead of converting the key and looking it up by its text there.

Still a dictionary: non-default attributes and accessors (so every
`F.prototype`), `freeze` and `seal`, more than 64 keys, a full shape table,
and dynamic names (below).

### Measurements

Live bytes per object after a full collection (`object_layout_report`,
trunk `93595ce` against the branch):

| Object | Before | After |
| --- | ---: | ---: |
| `{x, y}`, `new P(x, y)`, class instances | 112 | 112 |
| `{x, y, z}` then `delete o.z` | 176 | 112 |
| `{x, y}` after `getOwnPropertyDescriptor` | 176 | 112 |
| `{x, y}` plus a symbol key | 320 | 256 |
| 17 properties | 720 | 176 |
| new `{x, y}` once 600 other shapes exist | 192 | 112 |

The many-shapes workload (`bench/objects/shapes.py`: 2,000 literal
layouts of `id` plus 2 to 8 keys from 200 names, 7,759 shapes, 20,000
objects kept): **363 bytes per object before, 166 after**, which is what
each collection copies per object, plus the 781 KB shape table. Re-creating
the objects 20 times over the kept set (`FERROSCRIPT_TIMINGS=1`, 8 MiB
initial heap) copies 64.8 MB in 14 collections instead of 126 MB in 17,
spends 33 instead of 160 ms in the collector and ends with a 24 instead of
a 48 MB heap; with 60 layouts, within the old limits, every counter is
unchanged.

Instructions per object per pass (release builds, the same workload):

| Operation | 2,000 layouts, before | after | 60 layouts, before | after |
| --- | ---: | ---: | ---: | ---: |
| create (`makers[i % L](i)`) | 8,901 | 5,340 | 5,107 | 5,117 |
| `held[i].id`, one megamorphic site | 1,220 | 745 | 754 | 755 |
| `held[i].id = i` | 1,839 | 855 | 913 | 908 |
| `'id' in held[i]` | 2,804 | 831 | 2,687 | 851 |
| `Object.keys(held[i])` | 9,053 | 8,567 | 8,260 | 8,259 |
| `getOwnPropertyDescriptor(held[i], 'id')` | 6,132 | 6,029 | 6,271 | 5,906 |
| `delete held[i].id; held[i].id = i` | 6,217 | 5,122 | 6,283 | 5,004 |

On one monomorphic object (`bench/objects/run.sh`, release, minus the
106-instruction loop): own and inherited reads and writes, literals and
`new` are unchanged; `'x' in o` 1,430 -> 191, `'m' in o` (on the
prototype) 2,632 -> 474, `delete o.x; o.x = 1` 3,923 -> 2,973,
`getOwnPropertyDescriptor` 4,413 -> 4,154.

### What converts most objects now: dynamic names

A key the module's name index does not hold, which is any key that is
computed (`o[k]`) from a string the program does not spell as a property
name, and every `JSON.parse` key the program never names, is a *dynamic
name*: interned per object (an `InternedString` and a compacted copy of
the text), in a dictionary. String literals used only as values, such as
`['a', 'b']`, are not in the index either. Measured:

| Object | Bytes |
| --- | ---: |
| `{}` given 3 keys by `o[names[j]]` from `['n0', 'n1', ...]` | 608 |
| the same keys written `o.n0 = V` | 112 |
| `JSON.parse` record `{userId, title, completed, tags}`, keys never named | 669 |
| the same, keys also used as `o.userId` elsewhere in the program | 317 |

An agent-wide table of names first seen at run time, which gives each a
positive key like a data offset and keeps it for the agent's lifetime
under a memory bound like the shape table's, makes such objects compact
and shares their names (Run-time names, below).

## Run-time names (implemented)

In a split runtime, an eligible string first stored as a property key
can become a *run-time name*. On an unresolved store, `propertymap_set`
passes the spelling and its receiver to `fs_admit_property_name`. The small
JSON-object builder uses this path when installing members, then caches a
published offset. The large-object builder already uses a dictionary.
It reuses known offsets and interns new spellings locally. A later compiled
unit can publish a permanent address for any earlier map-local spelling.
Its first matching dictionary lookup promotes the descriptor in place.

- **Where.** The runtime does the whole registration in Wasm (raw WAT in
  `src/dynamic.rs`, put in place of a DSL stub that returns 0), with no
  host call: it allocates the text, a moved table and a rebuilt index from
  the store's arena, whose bounds are runtime globals the host allocates
  from too, growing memory by whole pages itself. Every allocation happens
  before the table changes, so a failure leaves it consistent and turns
  registration off. No import was added. In a whole module the stub
  stays and such keys stay map-local, as before.
- **Bounds.** All realms share at most 32,768 run-time names of 1–64 UTF-16
  units and 524,288 units (1 MiB of text) in all. The table and index grow on
  demand. Permanent addresses survive until Store destruction.
- **Admission.** A compact receiver can admit a field. One such receiver
  can finish its first record after materialization, within the same 64-key width. Digit-only keys stay local. A field ending in three
  or more ASCII digits needs a second recent observation. Integer indices
  keep their ECMAScript enumeration order with either representation. See
  [name canonicalization](name-canonicalization.md#spending-the-admission-budget).
- **Lookups by such keys.** A string that is a run-time name is found in the
  unit index, whose probe compares the text with memory, where an interned
  key used to be found by string identity first. The last 1,024 strings the
  name indexes found (up to 64 units each), by hash, answer a lookup with the
  same string value without that comparison (`fs_find_static_string`, since
  docs/object-layout.md; 256 strings of the unit index before). Names
  never move, so these entries never go stale.
- **Compiling later units.** The store's list of the table's names, which
  requests share, and the compiler threads' layers of them
  (docs/compiler-throughput.md) grow by the run-time names registered since
  the last compile, rather than being read again (`dynamic::link_names`).
  Cached script units link against a SHA-256 digest of the table, since
  run-time names make it depend on what ran.

Measured on release builds of trunk 9fa320e6 and this branch (bytes from
`live_heap_of_a_program`; instructions are `instructions:u` differences of
runs with and without the measured part: the per-object rows repeat to within
0.01%, the eval rows to within about 5%, since compiles run on a thread pool):

| | trunk | run-time names |
| --- | ---: | ---: |
| `{}` given 3 keys by `o[names[j]]` | 608 B | 112 B |
| `JSON.parse` record `{userId, title, completed, tags}`, keys never named | 669 B | 317 B |
| per object: `o[names[i]] = i`, the same key each time | 8,914 instr. | 5,786 |
| per object: the same with a new key each time | 9,227 | 8,056 |
| per object: a dictionary (after `defineProperty`), the same key | 20,154 | 18,829 |
| per object: the same with a new key each time | 20,467 | 20,763 |
| one eval of new names, after 10,000 one-key `JSON.parse` documents | refused (the filter is full) | 23.0-23.6 M instr., as with none (22.9-23.3 M) |
| one eval in a program with 20,000 property names, a run-time name registered before each | 23.4-24.0 M | 23.5-24.4 M |

Registering a name costs about 1,930 instructions, once per distinct name
(the dictionary rows' difference; the compact rows add a new shape per
key), with no host call. Because the store's name list and the compiler's
layers grow by the entries added since the last compile, an eval after
run-time names were registered costs what it costs without them (the last
row). Linked `scripts/bench.py` workloads (`compile --link runtime`),
instructions per iteration: app-objects -16.0%, app-functional -6.0%,
app-vdom -1.5%, app-json -0.8%, app-classes -0.3%, app-templating -0.2%,
app-mapset +0.6%, micro-props, micro-json-parse, tooling-marked and
tooling-acorn 0.0%; peak RSS -1.2% (geomean, within the runs' noise). The six
Zoo workloads (whole modules) are unchanged (`scripts/perf-gate.py`:
instructions within 0.01%), and a whole `print(1)` module grows by 344 bytes
(0.04%: the stub calls and the recent-string cache, unreachable there).

app-mapset's +0.6% is dictionary lookups: its word-count object holds 1,500
keys in entries, which `propertymap_get` scans linearly. An interned key used
to fail fast on maps whose interner lacked it (a miss up the prototype chain
or on a first occurrence); a run-time name, like any data offset, is looked
for by scanning. The hash index for dictionary entries in Steps would remove
both costs.

The YouTube watch page's scripts (`bench/workloads/page-youtube-all`, top-level
execution) register 2,934 run-time names with 61,862 units of text; the
linked-unit table then holds 25,842 names in all. With every script from the
cache, the page runs in 405.8 M instructions instead of 444.7 M, with 29.1 MiB
of anonymous memory at the end instead of 30.8. With its three inline scripts
compiled at load (`--inline`), 871-887 M instead of 891-914 M, with the same
anonymous memory (64-67 MiB). (File-backed resident memory, mostly the mapped
native code of the units, varied by up to 20 MiB in either direction between
cache directories of the same build, so it is not compared.) On trunk those
2,934 keys were interned per map and recorded in the interned filter, where
each new name of a later inline script or eval had about a 0.7% chance of
hitting it and getting the unit refused.

Remaining costs and limits:

- Run-time names are never freed. A program that keys objects by ever new
  strings (ids of a stream) stops registering at the budget and interns per
  map again. Retiring the last owner releases the map and its local keys
  during collection.
- Whole modules keep map-local keys (608 B and 669 B above). Enabling the
  table there would make the unit-name globals mutable in every module,
  losing the folding that removes the unit branches today.
- Enumerating such keys (`Object.keys`, for-in, `JSON.stringify`) makes a
  string from memory when the 128-entry reverse cache misses
  (`offset_to_string`), where an interned key reused its string.

## Step 2: construction (implemented)

Every `new` site of a program (`translate_new`) keeps a `NewSite`, created by
its first ordinary construction: the constructor it last saw, that
constructor's `FunctionMetadata`, and its prototype. Constructions that
`fs_should_defer_receiver_allocation` sends elsewhere (derived classes,
Proxies) are unchanged, and so are the runtime preludes' `new` sites
(nearly all errors), which keep the uncached code.

- **Metadata, shared.** Only a derived constructor's `super()` changes a
  call's metadata (`fs_call_super`), and derived constructors never reach
  the cache, so one metadata object per site serves every construction of
  the same constructor there: no allocation per `new`. A callee sees the
  same `new.target` as before.
- **Prototype.** A constructor whose own `prototype` is a non-writable,
  non-configurable object (every class's, and the builtins') keeps it in the
  site, and the hit is inline at the site: compare the constructor with the
  site's `fast` one, allocate, set the prototype. An ordinary function's
  `prototype` is writable: the site keeps the property's record and its
  slot in the function's map (`fs_new_instance`), and takes the record's
  value while the map still holds that record there, so an assignment (the
  record's value changes) is seen, and a redefinition or any change that
  moves the record makes the site look the prototype up again
  (`fs_constructor_prototype`) and find the record anew. Bound functions and
  programs with other realms always take the general path. This replaces
  the class-only site cache that `construction.rs` installed for `new`
  through a class's own name.
- **Layout.** Sizing an instance's slots from the site's earlier instances
  (measured after each of a site's first constructions) changed nothing below
  seven properties, where the slot array's allocation size class is the
  same, and saved 32 bytes per object from seven to eleven (188 to 156
  bytes for seven), for about 30 bytes of code per site. It is not
  included. The store side of `this.x = v` (the setter check along the
  prototype chain, the shape transition) is agent/performance-8's set-site
  cache.
- **Cost.** One global per `new` site (null until the site runs), about 70
  bytes of code per site, and one `NewSite` (about 40 bytes) per site that
  ran, which keeps its last constructor and that constructor's metadata
  alive. A whole `print(1)` module grows by 500 bytes (the helpers).

Measured on release builds of trunk fd4ce150 and this branch, instructions
per construction (`instructions:u`, 2,000,000 constructions in a function,
minus a run without them):

| | trunk | branch |
| --- | ---: | ---: |
| `new E()`, `function E() {}` | 1,512 | 929 (-39%) |
| `new K(o)`, one property | 2,869 | 2,287 (-20%) |
| `new P(o, i)`, two properties | 4,203 | 3,621 (-14%) |
| five properties | 8,937 | 8,355 (-7%) |
| eight properties | 12,775 | 12,193 (-5%) |
| `new C()`, class with an empty constructor | 1,019 | 967 (-5%) |
| class with one property | 2,353 | 2,300 (-2%) |

Zoo (`scripts/perf-gate.py`, whole modules): raytrace -4.6% instructions,
deltablue -1.3%, splay -0.9%, richards, navier-stokes and crypto unchanged;
outputs +0.1% to +0.4%. Linked `scripts/bench.py` workloads, instructions per
iteration: tooling-acorn -5.2%, the others within 0.7% (app-classes, -objects,
-vdom, -functional, -json, -mapset, -templating, -text, micro-props,
-strings, tooling-marked, -babel-parser, octane-typescript). Peak RSS moved
by -10% to +13% per workload, but the trunk binary's own startup RSS varied
by 4 MiB between two recordings, and on octane-typescript, whose live set is
the same on both (60.6 MB after the largest collection) and whose garbage is
12 MB smaller with shared metadata, one collection fewer let the copying
collector's heap grow to 360 MB instead of 310 MB: a growth-timing effect of
the heap policy, not retained memory. Most of what remains of `new K(o)` is the call
(`fs_call_scalar`), the first store (performance-8), the two allocations of
an object and its property map (step 4 folds them), and collection.

## Shape keys (implemented)

A shape's keys were a fresh array of all its keys, so a transition chain of
n keys held n(n+1)/2 key words. With run-time names, objects keyed at run
time stay compact up to 64 keys, and octane-typescript filled the 262,144
key words (`FS_SHAPE_WORDS`) in its first iteration: 262,119 at 14,532
shapes (agent/performance-9's finding). Every layout after that was a
dictionary, including the 19-key `Emitter` whose methods it calls, so each
read missed the own map and walked the chain.

Shapes along a chain now share one key array (`fs_property_transition`): a
shape stores its key count, its keys are `keys[0..count]`, and its first
child claims the next entry of the same array when that entry is free (keys
are never 0). A full array is copied with room to grow (twice the new
count, at most 64), and a second child of a shape (a branch, whose entry is
taken) copies the keys before it exactly. The words budget counts the
arrays' capacity, so a chain of n keys costs O(n) words, and every reader
bounds its index by the shape's count or the map's size (the field
installer in `construction.rs` and the add-property site cache read
`count`; the rest already compared against the map's size).
`FERROSCRIPT_TIMINGS` reports the shapes and key words at exit.

Measured on release builds of trunk 50c30463 and this branch:

| | trunk | branch |
| --- | ---: | ---: |
| octane-typescript, shapes and key words after 3 iterations | 14,532, 262,119 (full) | 14,785, 67,041 |
| octane-typescript, instructions per iteration | | -3.9% |
| tooling-prettier, instructions per iteration | | -2.0% |
| octane-typescript, bytes allocated in 3 iterations | 731.9 MB | 655.2 MB (-10%) |

The other workloads measured (acorn, babel-parser, typescript-transpile,
terser, earley-boyer, app-objects, -json, -vdom, -classes, micro-props) are
within 0.2% of trunk; none of them comes near the budgets (at most 4,965
shapes and 13,371 key words, typescript-transpile). octane-typescript is
now the one workload near `FS_SHAPE_LIMIT` (16,384 shapes).

Peak RSS rose on the two workloads that changed (octane-typescript +32%,
tooling-prettier +27%) although their live data did not: prettier's largest
live set after a collection is 9.2 MB on both, and its heap made 66
collections instead of 78 and grew to 55 MB instead of 37 MB; octane-
typescript allocates 10% less, and its heap reached about the same capacity
(301 MB against 312 MB) with more of it resident. The copying collector
grows the heap when a collection leaves less than half of it free, so
fewer collections at different moments end at a different size; this is the
heap policy's sensitivity to allocation timing (docs/gc-heap.md), not
retained memory.

## The words budget for long-lived agents

`FS_SHAPE_WORDS` was 262,144 words (1 MB). Shapes are agent-wide and never
freed, so an agent that runs many programs keeps every layout any of them
created. Bowser, which runs the 32 Speedometer 3.1 suites in one agent, filled
the budget at the end of the chart suites in the first iteration (238,200
words on entry to them); the suites after that point ran with every new layout
as a dictionary. The whole run needs 428,582 words and 28,597 shapes.

The budget is now 1,048,576 words (4 MB). Measured on Bowser at 0292d6d with
only this constant changed, 5 iterations, instructions in the scored steps:

| Suite | Instructions | Time |
| --- | ---: | ---: |
| React-Stockcharts-SVG | -39.7% | -30.6% |
| Perf-Dashboard | -13.1% | -12.5% |
| Charts-chartjs | -3.0% | -3.5% |
| Geometric mean, 32 suites | -1.8% | -0.6% |

Remaining costs and limits:

- Key and attribute arrays are allocated as shapes are created, so an agent
  below the old budget allocates nothing more. An agent above it holds up to
  3 MB more, which every collection copies.
- `FS_SHAPE_LIMIT` (32,768 shapes) is unchanged and is the next bound: the
  Speedometer run uses 87% of it. Raising it needs care, because property
  sites store a shape's id in 16 bits (`fs_record_read_layout` skips ids of
  65,535 and above, and the method sites in `src/lookups/method_sites.rs`
  compare `id + 1` with a 16-bit field).
- Shapes are still never reclaimed. An agent that outlives many unrelated
  programs reaches either bound eventually; reclaiming the shapes of retired
  realms would remove the cliff instead of moving it.
