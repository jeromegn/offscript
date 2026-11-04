# Property sites

The later [R2 implementation](shapes-r2-followup.md) grows sites to 32 bytes,
adds shape-identity own hits and a validated-slot fallback, and removes chain
walks from cached compact inherited-data reads. Its secondary PIC tables were
removed after application profiling. The 24-byte layouts and
attribute/prototype cliffs below describe the earlier implementation.

Lane: performance-8. Named property reads, method reads and stores get a
private 24-byte cell each (`lookups::read_sites`, docs/object-model.md "How
lookups use it"). This note covers where those cells now apply and what they
cache. The sections after the summary follow the branch's commits; their
numbers were taken at each step, on trunk `52b4fc1e`.

## Summary

Release builds on trunk `60e0f4c6` against this branch rebased onto it,
user-space instructions per iteration (N iterations minus zero, the default
`run` of a `.js` file, which links it as a script unit as Bowser does):

| Workload | Trunk | Branch | Change |
| --- | ---: | ---: | ---: |
| `tooling-acorn` | 15.84 G | 7.43 G | -53% |
| `tooling-babel-parser` | 27.80 G | 9.62 G | -65% |
| `octane-typescript` (one iteration) | 60.55 G | 26.29 G | -57% |
| `tooling-esprima` | 17.14 G | 10.24 G | -40% |
| `tooling-source-map` | 15.95 G | 13.34 G | -16% |
| `app-classes` | 750.7 M | 611.7 M | -19% |
| `app-json` | 6.594 G | 5.979 G | -9.3% |
| `app-objects` | 2.599 G | 2.482 G | -4.5% |
| `micro-props` | 138.8 M | 91.3 M | -34% |

Per operation, instructions per iteration of `for (...) { BODY }` in a
function minus the empty loop (`t = i`, 137-138), unit mode, release
(`o = new P(1, 2)` with `P.prototype.m`; `c = new K9()` nine classes deep
with `mN` on the N-th; `big` an 80-key dictionary):

| Kind | Body | Trunk | Branch |
| --- | --- | ---: | ---: |
| own read | `t = o.x` | 65 | 28 |
| own store | `o.x = i` | 361 | 183 |
| dictionary own read | `t = big.k40` | 442 | 12 |
| dictionary store | `big.k40 = i` | 1,081 | 273 |
| prototype read | `t = o.m` | 714 | 239 |
| method call, prototype | `t = o.m()` | 883 | 232 |
| class method, 1 / 4 / 7 / 9 levels up | `t = c.m9()` ... `c.m1()` | 869 / 1,699 / 2,533 / 3,087 | 289 / 747 / 881 / 969 |
| `Object.prototype` read, 2 levels up | `t = o.hasOwnProperty` | 877 | 417 |
| first store in a constructor | `new K(o)` minus `new E(o)` | 1,971 | 407 |
| constructor with 2 / 6 stores | `new P(i, o)`, `new Q(i)` | 4,085 / 10,052 | 2,130 / 3,247 |
| three adds to a literal | `t = {}; t.a = i; t.b = i; t.c = i` | 4,635 | 1,311 |
| keyed read, keyed store | `o[keys[i & 1]]`, `= i` | 1,589 / 1,812 | 637 / 1,047 |
| `hasOwnProperty` | `o.hasOwnProperty('x')` | 2,416 | 888 |
| function property | `t = P.prototype` | 588 | 416 |
| string / Array length | `s.length`, `a.length` | 320 / 315 | 217 / 112 |
| string method | `s.charCodeAt(1)` | 2,744 | 739 |
| getter on a literal | `t = g.v` | 722 | 598 |
| 4 shapes at one site | `t = objs[i & 3].x` | 663 | 553 |
| literal, `in` | `{a: i, b: o}`, `'x' in o` | 962 / 166 | 968 / 167 |

The perf gate's Zoo drivers (whole modules, which had cells before this
branch), same trunk: deltablue -18.2% instructions, richards -13.5%,
raytrace -6.1%, splay -4.5%, crypto -1.3%, navier-stokes 0.0%; whole-module
compiles +0.1-0.5% instructions, the minimal program's Wasm +0.5% (4.3 KB of
runtime code). Splay's wall-clock score fell 16% in that run, but its GC
counters (collections, surviving bytes) are identical to trunk's and
alternating runs of one binary on the loaded host scored 967-1,979.

Units pay for their cells in code: each site passes its cell's address
(`i32.const`), about 5 bytes. `tooling-acorn`'s unit grows 2.5% (947 KB ->
971 KB) and its compile 4.5% (1.86 G -> 1.94 G instructions);
`octane-typescript`'s 3.7% (3.98 MB -> 4.12 MB) and 4.2%. The cells
themselves are zeroed memory after the unit's data, 24 bytes a site (at
about 5 code bytes a site, TypeScript's 149 KB suggest some 30 K sites,
0.7 MB of cells, resident as they are written).

What remains, by kind:

- **Object creation** (`new E(o)` is 1,390 instructions with no property at
  all; a literal's two transitions and three allocations) belongs to the
  object-model lane, as does the values array a first property allocates.
- **Hits are dependent loads**: Object, map, shape, keys, values; the
  object-model proposal's folded layout removes two of them. Wasmtime's GC
  array accesses cost about 15 instructions each for their bounds checks.
- **Deep prototype reads** walk the prototype pointers to the holder, about
  35 instructions a level, because the cell cannot hold the holder itself.
- **Adds that shadow a writable prototype property**, and anything whose
  chain holds a Proxy or another exotic object, take the general path.
- **Polymorphic own reads** (one site, several shapes with the name at
  different slots) re-find the slot through the shared slot cache; the
  profiles of the target workloads show few (TypeScript about 0.1 M of
  59 M own reads per iteration), so there is no per-site polymorphic cache.
- **Name-keyed variables** (`get_variable_slow`, `variablemap_get`) and call
  dispatch are now larger than property access in these profiles.

## Script units

`lookups::read_sites` ran only in `backend::finish_with_partition`, so whole
modules (the perf gate's Zoo drivers, `ferroscript compile`) had site cells
and script units did not: `ferroscript run script.js`, page scripts, linked
script units and eval code all called `fs_read_named_property`,
`fs_get_call_property` and `set_property_value`, which use the shared
512-entry slot cache, and every inherited read walked the prototype chain.
That is the code Bowser runs and the scoreboard measures (a cached visit).

Units now place their cells too (`lookups::place_read_sites`):

- A static unit (`units::finish_unit`, also page units) places them after its
  data, outside the passive data segment, so the cells cost no bytes in its
  Wasm; its entry zeroes them (`memory.fill`) after copying the data in, and
  the scratch area starts after them. A check that no data is added between
  placing the cells and copying the data guards the layout.
- A dynamic unit (eval, `Function`, linked script units,
  `units::compile_dynamic_unit`) places them after its data as zero bytes of
  the data the host writes into its arena region.
- Typed entries (docs/typescript-hints.md) get cells as in whole modules.

Release builds, user-space instructions per iteration (N iterations minus
zero, the default `run` of a `.js` file, i.e. a unit):

| Workload | Trunk `52b4fc1e` | Units with sites |
| --- | ---: | ---: |
| `tooling-acorn` | 16.53 G | 10.17 G (-38%) |
| `tooling-babel-parser` | 28.41 G | 26.22 G (-7.7%) |
| `app-objects` | 2.613 G | 2.646 G (+1.3%) |
| `micro-props` | 139.8 M | 114.3 M (-18%) |

The whole-module CLI already had the cells, so the perf gate's Zoo counts do
not change.

## Receivers the cells did not serve

A read site's own fast path (`fs_read_named_property_at`) takes plain compact
Objects; everything else went to `fs_read_named_property_miss`, which handled
compact Objects, Arrays' and primitives' prototype methods, and sent the rest
to the complete lookup (`fs_read_named_property_slow`, the prototype walk and
`propertymap_get`'s linear scan). With units on sites that took a detour
before the same complete lookup, so these reads got slower than without
cells. The miss path now serves them from the cell too:

- **`length` of strings and Arrays** returns the intrinsic length directly.
- **Dictionary-mode Objects** (more than 64 keys, accessors, non-default
  attributes, `Math`, a namespace object such as TypeScript's) keep their own
  property's entry index in the cell's first word, which is the slot hint of
  compact receivers; the key at that entry validates it, since keys are
  unique within a map (`fs_read_own_entry_at`). A getter there is called.
- **Functions** with a property map (`F.prototype`, static methods) read
  their own properties the same way (`fs_read_function_at`). A name whose
  absence the function map's key filter proves (`f.call`, `f.apply`) is read
  from the function's prototype through the holder hint, marked -5 in the
  receiver word, as Arrays (-2), strings (-3) and Numbers (-4) are.
- **Chains a site cannot record** (`fs_read_inherited_fill`) mark the cell
  (-1 in the depth word) for that receiver shape, so later reads take the
  complete lookup once instead of walking for a record and then again.
- **Stores to an existing writable data property of a dictionary** write it
  through the cell's entry index (`set_property_value_miss`).

Instructions per iteration of `for (...) { BODY }` in a function, unit mode,
the empty loop (`t = i`) is 137-143:

| Body | Trunk | Units with sites | This step |
| --- | ---: | ---: | ---: |
| `t = big.k40` (80-key dictionary) | 587 | 682 | 346 |
| `t = Math.PI` (includes the global read of `Math`) | 720 | 815 | 478 |
| `t = P.prototype` | 771 | 924 | 595 |
| `t = s.length` / `t = a.length` | 458 / 453 | 519 / 514 | 353 / 247 |
| `t = g.v` (getter on a literal) | 866 | 961 | 712 |
| `big.k40 = i` | 1,215 | 1,382 | 423 |

(test262-profile build for this step; the Wasm code is the same as release.)

## Prototype chains: watched maps and an epoch

An inherited read was recorded only up to three levels and only through
compact prototypes, whose shape ids prove the name absent there. Class and
constructor prototypes are dictionaries (their methods and `constructor` are
non-enumerable), so a method two or more classes up, a read through
`F.prototype` to `Object.prototype` (`o.hasOwnProperty`), and every name the
chain lacks took the complete lookup: a walk with a linear scan of each
prototype's entries. In `@babel/parser` (a ten-class parser hierarchy) that
was 272 M scanned entries per iteration and 31% of its samples in
`propertymap_get`. Adding a property (`this.x = ...` in a constructor) walked
the chain the same way on every store, to look for setters and read-only
properties: about 1,400 instructions per added property.

A site now records any chain of plain Objects (no Proxy or other exotic
object, up to 64 levels), and the name's absence from it, by *watching* it:

- `PropertyMap.identity` gives bit 30 to a watched flag and keeps bits 0-29
  for the identity number that Map and Set already assign on first use
  (`src/collections.rs` masks to 30 bits and preserves the flag).
  `fs_watch_map` sets the flag and assigns a number if there is none.
- A global epoch (`fs_watch_epoch`) advances when a watched map gains or loses
  a key (`fs_compact_store`, `fs_compact_append`, `fs_compact_delete`,
  `propertymap_set`, `propertymap_delete`) or a watched Object's prototype
  changes (`set_own_prototype`, which every [[SetPrototypeOf]] reaches). Values
  and attributes may change freely: a holder's entry is read and validated on
  every hit, and absence does not depend on attributes.
- The cell records the receiver's shape (the receiver lacks the name), the
  identity number of its first prototype, the epoch, and a mode: 256 + the
  holder's depth, or 512 + the number of levels when no level has the name.
  While the epoch holds, the first prototype's identity fixes every later
  level by induction: each watched level's keys and prototype are unchanged.
  A hit checks the epoch and the identity, follows the prototype pointers to
  the holder (`fs_read_inherited_at`) and validates its entry at the hint; a
  getter there is called with the receiver. An absent name returns undefined
  without walking. Direct-prototype and compact two- or three-level chains
  keep their epoch-free records (modes 1-3).
- Identity numbers are unique while fewer than 2^30 have been assigned; the
  collection hash, symbol and watch paths disable watched records for good
  (`fs_watch_disable`, epoch -1) before the counter gets there, and the
  epoch disables them on reaching 2^31 - 1.

**Adding a property** uses the same proof: a store site that added `name` to
a compact Object records the shape it added to, with a watched chain that
lacks `name` (mode 512 + levels). The next store to an extensible receiver of
that shape whose chain still holds is the shape's transition by `name`
(`fs_property_transition`, usually its last transition) and an append
(`fs_compact_append`); no prototype can have a setter, a read-only property
or a Proxy trap for it. Anything else takes `fs_set_named_after_own_miss` as
before and records again (`fs_record_add`), or marks the shape as not
recordable.

**A shared chain cache.** Each site has one cell, so a site that sees
receivers of one shape with different prototypes, as base-class code does
for its subclasses' instances, would record and walk on every change. A
direct-mapped table of 24-byte entries after the other lookup caches (`fs_chain_entry`, keyed by
receiver shape, first prototype identity and name, with the epoch, mode and
hint) hold every recorded chain; a site that misses its cell copies a current
entry (`fs_chain_lookup`) before recording. With 1,024 entries that cut
`octane-typescript`'s chain recordings from 6.2 M to 1.3 M watched maps per
iteration (see below for the size).

The cache is bounded (entries are overwritten by later ones), holds no references, and its entries die with the epoch. A program
that keeps changing watched maps (adding methods to prototypes it also reads
through, in a loop) invalidates every watched record each time and falls back
to recording again, which costs about what the complete lookup did.

Release builds, unit mode, instructions per iteration:

| Workload | Trunk | Units with sites | Without the chain cache | This step |
| --- | ---: | ---: | ---: | ---: |
| `tooling-acorn` | 16.53 G | 10.17 G | 8.83 G (-47%) | 8.85 G (-46%) |
| `tooling-babel-parser` | 28.41 G | 26.22 G | 10.94 G (-61%) | 10.99 G (-61%) |
| `octane-typescript` (one iteration) | 62.33 G | | 37.61 G (-40%) | 34.62 G (-44%) |
| `app-objects` | 2.613 G | 2.646 G | 2.542 G | 2.529 G (-3.2%) |
| `micro-props` | 139.8 M | 114.3 M | 115.5 M | 116.8 M (-16%) |

(The shared chain cache costs acorn and babel 0.2-0.4% and saves TypeScript
8%.) The second step's dictionary, function and length reads are in all but
the first column. The perf gate's Zoo
drivers (whole modules, which had cells before): deltablue -6.5%
instructions, raytrace -0.7%, richards +0.3%, splay +0.9%, crypto and
navier-stokes unchanged; the minimal program's Wasm grows 0.4% (3.5 KB).

Instructions per iteration minus the empty loop (unit mode, release):

| Body | Trunk | Units with sites | This step |
| --- | ---: | ---: | ---: |
| `t = c.m1()`, nine classes up | 3,147 | 3,659 | 1,018 |
| `t = c.m6()`, four classes up | 1,729 | 2,241 | 795 |
| `t = o.hasOwnProperty` (`P.prototype`, `Object.prototype`) | 895 | 1,377 | 451 |
| `t = new P(i, o)`, two added properties | 4,131 | 4,109 | 2,740 |
| `t = new Q(i)`, six added properties | 10,098 | 10,106 | 4,984 |
| `t = {}; t.a = i; t.b = i; t.c = i` | 4,635 | 4,619 | 2,158 |

What remains in a deep read is the pointer walk to the holder, about 35
instructions a level (two type checks per level in the generated code).

## Shorter hits

The hit paths of `fs_read_named_property_at`, `fs_read_method_at` and
`set_property_value_at` are now raw WAT (`lookups::install_site_paths`,
replacing the DSL bodies, which stay as their readable specification). The
DSL's `ref_test!(x, Object)` followed by `x as Object` tests the type twice
(about a dozen instructions each in Wasmtime's code), and `shape as
PropertyShape` checks the shape again; `br_on_cast` and `br_on_null` test
each once. Misses tail-call the DSL's `_miss` functions.

test262-profile build, unit mode, instructions per iteration minus the empty
loop (143):

| Body | Before | After |
| --- | ---: | ---: |
| `t = o.x` | 57 | 23 |
| `o.x = i` | 208 | 170 |
| `t = o.m` (prototype) | 267 | 234 |
| `t = o.m()` | 293 | 226 |

The own read also serves a dictionary's own data property at the cell's
entry hint (the second step's `fs_read_own_entry_at`) without leaving the hit
path, which a namespace member (`TypeScript.Foo`), `Math.PI` or a large
table read is: `t = big.k40` 346 -> 149, `t = Math.PI` 478 -> 282 (the
global read of `Math` included), `octane-typescript` 31.78 G -> 28.80 G per
iteration (-9.4%), acorn -2.1%, babel -1.1%.

Per iteration, before the dictionary hint: `tooling-acorn` 8.92 G -> 8.52 G (-4.5%),
`tooling-babel-parser` 11.06 G -> 10.64 G (-3.8%), `micro-props` 116.8 M
-> 109.7 M (-6.1%), `app-objects` -0.4%.

## String keys

`o[k]` with a String or StaticString key on a plain Object, and
`o.hasOwnProperty(k)` on one, converted the key with ToPropertyKey
(ToPrimitive, then ToString, which copies a StaticString into a new String)
before looking up its name offset by hashing the copy. A string is its own
property key, so these now look up the offset directly
(`fs_string_key_offset`: a StaticString's units are hashed in place) and
read with the ordinary walk, store with `set_property_value`, or test the
own map; keys the names lack, other key types and other receivers take the
generic path as before. test262-profile build, unit mode, per iteration with
`keys = ['x', 'y']`:

| Body | Before | After |
| --- | ---: | ---: |
| `t = o[keys[i & 1]]` | 1,722 | 768 |
| `o[keys[i & 1]] = i` | 1,814 | 1,041 |
| `t = o.hasOwnProperty('x')` | 2,107 | 1,025 |

`micro-props` 109.7 M -> 90.6 M (-17%), `app-objects` -0.8%, acorn and
babel -0.6 to -0.7%.

## The chain cache's size

At 1,024 entries, `octane-typescript` (hundreds of classes, each field added
in base-class constructors for every subclass) still recorded 305 K adds and
watched 1.27 M maps per iteration: entries for different (shape, prototype,
name) triples evicted each other. Measured with the counting build, per
iteration (test262-profile build, instructions for the whole iteration):

| Entries (bytes) | Recorded adds | Watched maps | Adds through the general path | Instructions |
| ---: | ---: | ---: | ---: | ---: |
| 1,024 (24 KB) | 305 K | 1,272 K | 498 K | 28.80 G |
| 2,048 (48 KB) | 68 K | 284 K | 261 K | 28.19 G (-2.1%) |
| 4,096 (96 KB) | 8.7 K | 43 K | 202 K | 28.03 G (-2.7%) |

The cache now has 4,096 entries. It is linear memory of the runtime
instance, untouched (and so not resident) until entries are written, at most
96 KB per store.

## Constructor first stores

`function K(o) { this.o = o; }`: every `new K(o)` adds `o` to an empty
object, so the store site's own slot never matches. The add (the third
step's recorded shape and watched chain) is now on the raw store path too:
the receiver's shape is the one the site added to, the record's epoch and
first prototype hold, the shape's last transition is by the name, and the
value goes into the next slot of the values array, which grows as
`fs_compact_append` grows it (the first property allocates three slots).
Anything else, including a transition that is not the shape's last one,
misses to `set_property_value_miss`, which also consults the chain cache.

Per `new` (unit mode, `t = new K(o)` minus `t = new E(o)` with an empty `E`,
release): the first store costs 1,973 instructions on trunk `52b4fc1e`, 667
with the third step's add cache and 407 with this path (on trunk
`60e0f4c6`: 1,971 -> 407), of which the values array's allocation is most.
Per iteration, test262-profile build: `tooling-acorn` -1.5%,
`tooling-babel-parser` -2.1%, `octane-typescript` -0.15%; `micro-props`
+1.3% (its own stores pay for the longer function).

Not cached: an add whose prototype has the name as a writable data property
(`K.prototype.o = null; this.o = o` shadows it). That needs attribute changes
of watched maps to start an epoch too, and the runtime changes attributes in
place in many places (literal accessors, `defineProperty`, freeze and seal);
`octane-typescript` takes the general path for about 200 K adds per
iteration, at most 0.7% of its instructions.

## Dictionary receivers' inherited names

A dictionary receiver (an instance with more than 64 keys, or any layout
after the shape table filled) reading a name its prototypes hold, such as a
method, took the complete lookup every time: the own lookup missed and
`fs_read_named_property_slow` walked the chain. `fs_read_dictionary_at`'s
own lookup is complete (`fs_dictionary_index`: the key filter, the global
index, or a scan), so when it misses the receiver lacks the name exactly as
a matched shape proves for a compact receiver. The inherited part now uses
the compact receivers' records under one receiver word,
`FS_DICTIONARY_RECEIVER` (-6, shared by every dictionary): the cell's
modes, the watched chain from the receiver's first prototype, and the chain
cache, which serves every dictionary receiver with that prototype.

Since run-time names (object-model-2), `octane-typescript` fills the shape
table's key words (262,119 of 262,144, at 14,532 shapes) in its first
iteration: run-time-named tables stay compact up to 64 keys, and each shape
copies its whole key list. Later layouts, among them the 19-key `Emitter`
whose methods the emitter calls on itself, are dictionaries, and on trunk
`cd2dd7ae` 1.08 M reads per iteration missed a dictionary receiver's own map
and walked (test262-profile build: 27.97 G -> 27.12 G instructions per
iteration, -3.0%). The shape budget is the object model's.

## for-in's enumerability check

for-in tests each key's enumerability as it reaches it
(`fs_is_own_enumerable_string`), through `get_own_property`, which makes a
`Property` record for a compact map's slot. A plain Object's compact map
holds only enumerable data properties, so its slot answers directly: 226 K
fewer records per `tooling-babel-parser` iteration (its harness walks the
AST with for-in), -0.4% instructions.
