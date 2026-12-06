# Folded property maps and cheaper property paths

The later [R2 implementation](shapes-r2-followup.md) keeps shapes at 48 bytes while
adding descriptor metadata. Its holder records are 16 bytes, include a compact
slot, and read cached holders without a chain walk; the tables below describe
the earlier folded-layout changes.

Lane: property-maps. Status: implemented. Code: the `Object` and `PropertyMap`
definitions and `fs_new_object`, `fs_map_may_hold`, `fs_instance_of_object`,
`fs_read_inherited_at`, `fs_find_static_string` and `fs_remember_name` in
`vendor/jawsm/src/wasm.rs`; the hit paths in `src/lookups.rs` and the field
installer in `src/construction.rs`. Regressions: `tests/js/object-layout-fold.js`,
`instanceof-fast-path.js`, `inherited-holder-cache.js` and
`name-lookup-cache.js`, whose outputs match Node.js. This carries out steps 3
and 4 of docs/object-model.md (without inline slots, below) and three of the
remaining costs in docs/property-access.md.

All sizes are GC heap bytes with the copying collector's 12-byte header and
8-byte alignment (docs/memory-gc-survey.md): a struct of n 4-byte fields takes
12 + 4n bytes rounded up to 8, an array of n references 16 + 4n.

## One allocation for the map and the object

An ordinary object was an `Object` (24 bytes: the map, the prototype and the
internal slot) pointing at a `PropertyMap` (48 bytes), plus a values array
once it had a property. Every object literal, `new` and `JSON.parse` object
allocated all three, and every own-property hit loaded the map before its
shape and values.

`PropertyMap` now ends with `own_prototype` and `value`, and `Object` repeats
the same nine fields. Wasm GC canonicalizes structurally identical types, so
the two names denote one type: an Object *is* its map, `get_propertymap`
returns the object itself, and every `propertymap_*` function takes an Object
without a cast. Nothing else changed shape:

- The maps of other object kinds (Function, Array, Promise, Generator,
  arguments objects, the global object) are the same struct with
  `own_prototype` and `value` null. They live only in those objects' fields
  and never escape as JavaScript values, so `ref.test $Object` on a value
  still means an ordinary (or Object-based exotic) object. The few places that
  test `ref.test $PropertyMap` all read `Function.properties`, which holds a
  map, a lazy name string or null.
- The two definitions must stay identical; a comment on each says so. If they
  diverged, the type section would still validate where an Object is passed as
  a map only by accident, and validation would fail loudly elsewhere.
- Subtyping (`Object` as a `sub` of `PropertyMap`) would let the other kinds
  keep a smaller map, but the `wasm!` DSL and tarnik have no subtype syntax,
  and a non-final type turns every `ref.test`/`ref.cast` against it into a
  supertype check instead of one index comparison. With the key filter below
  the shared struct is 48 bytes, what a map alone took before, so the other
  kinds pay nothing.
- `clone` copies an Object as its map and sets the prototype and slot on the
  copy. `create_object`, `create_object_literal` and promise creation build
  the object in one `struct.new` (`fs_new_object`).

### Key filters

The map's absence filter was an `i64`, which padded the nine fields to 56
bytes. It is now 32 bits (`fs_map_key_bit`) and serves only the entries
(dictionary) form; compact maps test a 64-bit filter kept on their shape
(`PropertyShape.filter`, the parent's plus the key's bit, set once when the
shape is created), which is exact: it has no stale bits from deletions. So
compact stores, appends, the add path of the store sites and the constructor
field installer no longer update a filter (the installer looped over every
key per `new`), and converting a compact map to entries (`fs_materialize_propertymap`,
`freeze`/`seal`) computes the 32-bit filter from its keys. `fs_map_may_hold`
picks the right filter for the one reader that takes either form (the typed
array `length` check). A shape grows from 40 to 48 bytes: at most 128 KB more
at the 16,384-shape limit, about 118 KB in octane-typescript (14,781 shapes;
the shape count itself is unchanged).

The 32-bit filter alone, with compact maps still maintaining it, cost
dictionary-heavy workloads instructions (app-mapset +0.9%, app-json +0.5%
against the folded layout with a 64-bit filter); the shape filters recover
that and more (below).

### Bytes and allocations

`scripts/agent-cargo.sh test --lib -- object_layout_report --ignored --nocapture`,
live bytes per object after a full collection, values shared:

| Object | Trunk `741bf41b` | Branch |
| --- | ---: | ---: |
| `{}` | 72 | 48 (-33%) |
| `{x, y}` | 96 | 72 (-25%) |
| 5 properties | 112 | 88 |
| 8 properties | 120 | 96 |
| 16 properties | 152 | 128 |
| 17 properties | 160 | 136 |
| `new P(V, V)` (`this.x = x`) | 104 | 80 (-23%) |
| `new C()`, class fields | 104 | 80 |
| `{x, y, z}` then `delete o.z` | 104 | 80 |
| `{x, y}` plus a symbol key | 216 | 192 |
| `{x, y}` built by `o.x = V; o.y = V` | 104 | 80 |
| a dictionary, per key (8 / 16 / 100 / 1,000 / 10,000 keys) | | 37.0 / 44.0 / 40.0 / 36.4 / 37.1 |

Allocations per construction, garbage included, minus the loop's own 24
bytes: a `{x, y}` literal 96 -> 72 bytes and three allocations (Object, map,
values) -> two (Object, values); `{}` one instead of two; `new P(V, V)`,
`new C()` and `new D(V, V)` 104 -> 80 bytes, two allocations instead of three.
A Map, Set, Date, RegExp, Proxy or wrapper object is 24 bytes smaller too.

## instanceof

`instance_of` read `C.prototype` through `propertymap_peek` and
`propertymap_get`, then walked the instance's chain in
`fs_ordinary_has_instance`, which dispatched every non-Object level through
`get_own_prototype`. Every chain ends there: a null [[Prototype]] is stored as
JavaScript null (`i31` 2), which is not an Object, so every miss
(`node instanceof AST_Scope` in UglifyJS and Terser) took the generic step.

`fs_instance_of_object` serves an Object instance and a plain function in a
program without other realms: `C.prototype` through the function map's entry
(`fs_dictionary_index`, the site paths' lookup), then
`fs_inherits_function_has_instance` (so GetMethod(C, @@hasInstance) is the
intrinsic and unobservable), then a walk over Objects that ends at an absent
reference or JavaScript null and skips the Proxy test for levels without an
internal value. It returns -1, and the general path runs, for bound
functions, accessor or non-Object prototypes (a primitive one must throw),
Proxies anywhere on the chain (the trap is observable), a non-Object level
(`Array.prototype` in the chain) and other realms. A primitive instance never
reaches it, since OrdinaryHasInstance returns false before Get(C, "prototype").

## A holder cache for deep inherited reads

A watched chain record (docs/property-sites.md, mode 256 + depth) proves that
while the watch epoch holds, every level from the receiver's first prototype
on is as recorded; `fs_read_inherited_at` still followed `depth - 1` prototype
pointers to the holder, about 19 instructions a level. Since the holder is
then fixed by the site, the epoch and the first prototype, a direct-mapped
cache of 1,024 entries keyed by site keeps it: the key (site, epoch, first
prototype's identity number, 12 bytes) in linear memory after the chain cache
(`fs_holder_cache_offset`, 12 KB, untouched until used), the holder in a GC
array (`fs_holder_refs`, 4 KB). A hit replaces the walk; the holder's entry is
validated by its key as before. Only reads at least `FS_HOLDER_CACHE_DEPTH`
(5) levels up use it: below that the walk is cheaper than the probe. The array
keeps at most 1,024 prototypes alive, which are usually alive anyway.

A read nine levels up costs 549 instead of 647 instructions, five levels up
549 instead of 571; one three levels up, which the cache does not serve, 539
instead of 530 (the longer function; moving the probe into a function of its
own kept that and cost the hits 26). tooling-babel-parser -0.75%,
octane-typescript -0.2%.

## Computed keys found by string identity

`obj[key]` with a String key resolves the key's name offset by hashing its
text and probing the runtime's name index, then a linked unit's, comparing
text with memory at each candidate. A 256-entry cache by hash answered
repeated lookups of the same string value, but only for unit names and only
after the runtime index's probe. The cache (`fs_find_static_string`,
`fs_remember_name`) now has 1,024 entries, holds names found in either index,
and is consulted right after hashing, before any probe. Names never move, so
entries never go stale; strings of more than 64 units are not kept, so at most
1,024 strings of up to 64 units stay referenced. Hashing remains: a String has
no free bits for a cached hash or offset.

## Measurements

Release builds of trunk `741bf41b` and this branch. Workloads:
`scripts/bench.py run --engines offscript` (unit mode, a cached visit), user-space
instructions per iteration (N iterations minus zero; repeatable to about
0.01%) and the whole process's peak RSS, both binaries measured in the same
session:

| Workload | Instructions/iteration, trunk | Branch | Change | Peak RSS, trunk | Branch |
| --- | ---: | ---: | ---: | ---: | ---: |
| app-objects | 560.6 M | 551.8 M | -1.6% | 45.1 MiB | 39.3 MiB |
| app-mapset | 907.2 M | 901.0 M | -0.7% | 48.1 MiB | 41.4 MiB |
| app-json | 3.818 G | 3.737 G | -2.1% | 169.5 MiB | 149.9 MiB |
| tooling-acorn | 4.406 G | 4.378 G | -0.6% | 203.4 MiB | 178.7 MiB |
| tooling-babel-parser | 5.776 G | 5.648 G | -2.2% | 192.1 MiB | 157.6 MiB |
| tooling-esprima | 6.916 G | 6.786 G | -1.9% | 265.3 MiB | 229.4 MiB |
| tooling-uglify | 8.674 G | 7.428 G | -14.4% | 113.6 MiB | 109.8 MiB |
| tooling-terser | 5.626 G | 5.293 G | -5.9% | 68.4 MiB | 65.3 MiB |
| tooling-source-map | 7.233 G | 7.204 G | -0.4% | 72.2 MiB | 63.0 MiB |
| octane-typescript | 19.510 G | 19.199 G | -1.6% | 215.4 MiB | 199.3 MiB |

Digests are unchanged. The re-measured trunk binary repeated its earlier
recording (`bench-runs/targeted-741bf41b`) to within 0.01% in instructions
and 1.5 MiB in peak RSS. The memory is the layout's (the first commit alone
measured the same peaks to within 1.6 MiB; the parsers keep large ASTs of
objects). Of the instructions, the layout and filters account for -0.4% to
-1.3% (app-mapset +0.4%), and instanceof, the holder cache and the name cache
for the rest: UglifyJS -14.0% and Terser -5.5% (instanceof), the parsers and
octane-typescript -0.2% to -1.7%, app-json -1.0%, app-objects -1.2%,
app-mapset -1.1%, tooling-source-map 0.0% (its keys are new strings each
time, which the name cache cannot know).

Per operation, instructions per iteration of `for (...) { BODY }` in a
function minus the empty loop, unit mode (`o = new P(1, 2)`, `C` a class with
three fields, `big` an 80-key dictionary, `hash` 500 run-time-named keys, `d`
three constructors below `A`, `c9` nine classes below `K1`):

| Body | Trunk | Branch |
| --- | ---: | ---: |
| `t = o.x` | 29.9 | 29.6 |
| `o.x = i` | 162.0 | 159.0 |
| `t = o.m` | 185.0 | 179.6 |
| `t = {a: i, b: o}` | 813.1 | 732.0 (-10%) |
| `t = {}; t.a = i; t.b = i; t.c = i` | 1,124.6 | 1,034.7 (-8%) |
| `t = new P(i, o)` | 1,195.6 | 1,120.0 (-6%) |
| `t = new C()` | 1,109.5 | 914.3 (-18%) |
| `t = hash[words[i % 500]]` | 1,268.8 | 1,031.8 (-19%) |
| `t = d instanceof D` | 426.0 | 281.6 (-34%) |
| `t = d instanceof A` | 506.0 | 353.6 (-30%) |
| `t = o instanceof A` (a miss) | 490.0 | 332.5 (-32%) |
| `t = c9.m1()` | 649.0 | 543.7 (-16%) |
| `t = objs[i & 3].x`, `big.k40`, `o[keys[i & 1]]`, `'x' in o` | | within 1% |

UglifyJS's AST misses (`node instanceof AST_Scope`, walking to null) went from
755 to 432 instructions, its hits from 510 to 352.

Zoo (`scripts/perf-gate.py --repetitions 1` against `741bf41b`, whole modules,
instructions): raytrace -1.7%, richards -1.4%, splay -1.3%, deltablue -1.1%,
navier-stokes 0.0%, crypto +0.4%; outputs +0.1% (885 bytes); compile
instructions +0.0-0.1%. The layout commit alone measured raytrace -1.8%,
richards -1.5%, deltablue -1.5%, splay -1.3%, navier-stokes 0.0%, crypto
+0.3% and outputs -0.0%: the later changes cost deltablue, which reads
nothing more than three levels up and has no `instanceof`, 0.4%. The gate
passed; its wall-clock scores moved by -10% to +14% in both directions on a
loaded host.

## Not done: dictionary entries in arrays

docs/property-access.md estimated that storing dictionary keys, flags and
values in arrays instead of one `Property` record per key would save more
memory than the hash index costs. Measured here, a dictionary key costs 36-44
bytes (a 24-byte record, its 4-byte entries slot, 6-11 bytes of index and
growth slack); arrays would take about 16-20. But every reader of entries,
every holder of a stored record (the global read cache, `NewSite`, the
dictionary hint paths) and every caller of `propertymap_get`, which hands out
the stored, mutable record, would change, and the workloads measured here hold
few dictionary keys at any time: at the end of a run, `Property` records are
26-70 KB of app-mapset's, tooling-babel-parser's and tooling-source-map's live
heaps (`host::gc_census_probe`), against a peak RSS of 41-158 MiB. The cheaper
route, if dictionary memory starts to matter (pages with large lookup tables),
is to keep large data-only dictionaries compact with a per-object key array
and index ("private shapes"), which every compact reader already handles; it
needs mutable shape ids so that shape-id proofs expire, and three places that
keep shapes (`clone_propertymap`, the constructor shape cache and
`fs_json_shape_has_index`) to copy or skip them.

## Remaining costs

- **Inline slots.** A plain object without its first values would be 40
  bytes only with two of the nine fields gone (`entries` and `interner` into
  one cold record, `key_filter` with them); two inline value slots would then
  fit in 48. Every dictionary path reads `entries` directly.
- **WeakMap keys.** An object used as a WeakMap or WeakSet key gets a 48-byte
  `Interner` only to reach its `WeakTable` (app-mapset ends with 9,052
  Interners, 434 KB, beside 9,000 WeakTables).
- **String keys.** A computed key is still hashed per lookup (about a fifth of
  `hash[words[i]]`); a key string that is new each time (`cache[str.slice()]`
  in source-map) misses the identity cache.
- **Own hits** are unchanged at about 30 instructions: the folded map saves
  one load, and the rest is the receiver's type test, the internal-value
  check and two bounds-checked array reads.
