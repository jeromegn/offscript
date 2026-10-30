# The plain-object model: measurements and a proposal

Lane: collections-native, part 2. Status: measured and proposed; nothing in
this note is implemented. It describes how an ordinary object is laid out
and accessed today, with byte and instruction counts. It then proposes a
compact representation in steps that can merge independently.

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

The compact form is fast and fairly small, but several common things leave
it, and none of them come back:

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

1. **Stop leaving the compact form.** Lift the shape cap and key limit, add
   attributes to shapes, add the delete-last transition, and make
   reflection read-only. No struct changes. Measure with a program that
   has thousands of layouts (a bundled framework app), where today most
   objects are dictionaries. Expected: 112 instead of 176 to 720 bytes for
   those objects, and inherited reads through compact prototypes.
2. **Elide `FunctionMetadata`.** Allocate it only when the callee can
   observe it: a function that uses `new.target`, `super`, direct `eval`,
   or a derived class. Otherwise pass a shared constant. This saves 32
   bytes of garbage per `new`, about 22% of `new P(x, y)`'s allocation.
3. **Funnel access.** Route every read of `Object.properties` through a few
   runtime functions: the DSL, the raw WAT in `src/*.rs`
   (`construction.rs`, `lookups.rs`, `compact_properties.rs`, temporal and
   intl helpers), and the compiler's emitters. No behavior change, but it
   makes step 4 a local change. The other object kinds keep their
   `PropertyMap` for now.
4. **Fold the map into Object** and add the two inline slots, with `cold`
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
