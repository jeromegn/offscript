# Property access: dictionary index, instanceof and own reads

The later [R2 implementation](shapes-r2-followup.md) adds shape-identity own
caches, attributed/accessor shapes and prototype validity records. Its
validated-slot fallback preserves polymorphic gains after removal of the
secondary PIC tables. This note retains the earlier dictionary-index measurements.

Lane: perf-props. Status: implemented. Code: `fs_dictionary_slot` and its
neighbours, `instance_of`, `fs_inherits_function_has_instance`,
`fs_ordinary_has_instance`, `get_property_value`,
`get_property_or_array_value` and `fs_read_named_property_miss` in
`vendor/jawsm/src/wasm.rs`. Regression: `tests/js/dictionary-index.js`, whose
output matches Node.js.

The scoreboard at `868ae6ff` ranked property access first: 33.5% of real
code's cycles, 1.88x the best reference engine by instructions. This note
classifies what remained slow on trunk `b14156e7` and describes three
changes, each mergeable on its own.

## Where the time went

Release build of `b14156e7`, `scripts/bench.py profile` (2,000 Hz, execution
only) plus call graphs (`perf record --call-graph fp --user-callchains` on the
same unit), percent of samples:

| Workload | Property functions | What calls them |
| --- | --- | --- |
| app-objects | `propertymap_get` 10.4, `propertymap_delete` 3.5, `propertymap_set` 3.4 | `dict[k] = v` on a 1,000-key dictionary: `set_property_value` -> `get_own_property` -> `propertymap_peek` scans the entries, then `propertymap_set` scans them again for a new key; `delete` scans and shifts |
| app-mapset | `propertymap_get` 17.7, `fs_get_property_value_walk` 8.4 | `obj[word]` on a 1,500-key word count (13.5 of the 17.7), the rest through `set_property_value`; Map, Set and WeakSet method reads (`seen.has`) through `fs_read_named_property_slow` |
| tooling-source-map | `propertymap_get` 14.5, `propertymap_set` 7.8 | `cachedSegments[str]` in `parseMappings` and the generator's string-keyed sets: dictionaries of thousands of keys, scanned |
| tooling-uglify | `get_own_prototype` 6.7, `strict_equal` 4.1, `fs_get_property_value_walk` 2.9, `fs_function_properties` 2.8, `propertymap_get` 2.3, `fs_ordinary_has_instance` 1.9, `get_property_sym` 1.9, `get_propertymap` 1.3, `is_true` 1.2, `instance_of` 0.9 | all `instanceof` (`node instanceof AST_Scope`): GetMethod(C, @@hasInstance) walked the constructor's chain with `get_property_sym`, which materializes each function's property map; `C.prototype` took the generic walk; each prototype level was `get_own_prototype` and `strict_equal` |
| tooling-terser | `get_own_prototype` 6.5, `fs_get_property_value_walk` 5.6, `fs_function_properties` 4.7, `strict_equal` 4.3, `propertymap_get` 3.4, `fs_ordinary_has_instance` 3.2, `get_property_sym` 2.2, `get_propertymap` 2.1, `instance_of` 1.8 | the same `instanceof` |
| app-generators | `fs_get_property_value_walk` 6.6 | `is_iterator_done` and `get_iterator_result_value` reading `done` and `value` of compact result objects through the complete walk |
| tooling-acorn, -babel-parser, octane-typescript | `fs_read_named_property_at` 7.6-21.9, `set_property_value_at` 4.6-6.6, `fs_read_method_at` 3.4-6.0, `fs_read_inherited_at` 0.4-4.6, `fs_read_named_property_miss` 1.2-3.8; `propertymap_get` at most 1.1 | site-cell hits (compact and dictionary own reads, recorded chains): dependent loads, not lookups |

By operation: dictionary get, set, `in`, `hasOwnProperty` and delete were
linear scans of the entries (plus a shift for delete), so their cost grew
with the dictionary; a read of an inherited method through a dictionary
receiver scanned the whole receiver first. `get_own_prototype` was hot only
inside `instanceof`. Enumeration, prototype-walk misses and stores that leave
the compact form were each below 1% in these profiles.

## Changes

1. **instanceof** (`instance_of`, `fs_ordinary_has_instance`). A function
   whose chain is plain Functions up to the running realm's
   %Function.prototype%, none with a symbol key, gets that object's
   @@hasInstance, which is non-writable and non-configurable: GetMethod is
   skipped without an observable difference and OrdinaryHasInstance runs
   directly. `C.prototype` is read from the function's own map when it is a
   data property (no realms, no Proxy), and an ordinary prototype is
   compared by identity along the chain, following plain Objects' stored
   prototypes; Proxies keep their trap. A static `[Symbol.hasInstance]`,
   bound functions, Proxies and other realms keep the general path.
2. **Own reads without the walk.** `get_property_value` (the runtime's named
   reads: iterator results' `done` and `value`, descriptor fields, ...) reads
   a plain compact Object's own slot first; `obj[key]` with a string key
   reads a compact slot or a dictionary's entry before walking. Site misses on
   Objects whose internal value has ordinary named properties (Map, Set,
   WeakMap, WeakSet, Date, RegExp, Error, wrappers: `fs_plain_object_value`)
   use the site's cell and the chain records as plain Objects do, instead of
   the complete lookup.
3. **A hash index for dictionary maps.** A dictionary's `values` field,
   which only compact maps used, holds an open-addressing table of entry
   slots once a lookup would scan 16 or more entries (an anyref array of
   i31, so no struct grows). It is built at most two thirds and kept at most
   three quarters full, and its last element counts deleted entries.
   `propertymap_get`, `_set`, `_delete`, `fs_dictionary_index` (the site
   paths) and the constructor-site record all find slots through
   `fs_dictionary_slot`. Deleting from an indexed map leaves null in its
   slot of `entries`, which keeps the order of the others; an insertion
   reuses an index element that refers to a deleted entry, so a key deleted
   and added again does not lengthen probe sequences. With at least 8 deleted
   entries making up half the slots, or a quarter of a full array that would
   otherwise grow, the entries are compacted in order, a mostly empty array
   is replaced by a smaller one, and the index is built again by the next
   lookup. Every reader of dictionary entries skips null (`fs_live_entry`
   gives hint reads a record whose key matches no name). A global object's
   map is never indexed (`fs_unindexed_property_values`): the global read
   cache and `fs_global_own_property_index` keep its slots.

Order is unchanged: entries stay in insertion order, deleted ones are
skipped, and integer-like keys are still ordered by
`fs_order_ordinary_property_names`. Site hints, the shared slot cache, index
elements and `NewSite` records hold slots that the key or record there
validates, so compaction needs no other invalidation.

## Measurements

Release builds of trunk `b14156e7` and this branch. Workloads:
`scripts/bench.py run --engines offscript` (unit mode, a cached visit), three
runs each, user-space instructions per iteration (N iterations minus zero;
they repeat to within 0.01%) and the whole process's peak RSS:

| Workload | Trunk | Branch | Change | Peak RSS, trunk | Branch |
| --- | ---: | ---: | ---: | ---: | ---: |
| app-objects | 1.381 G | 0.978 G | -29.2% | 43.9-46.1 MiB | 48.2 MiB |
| app-mapset | 1.379 G | 0.956 G | -30.7% | 47.3-48.9 MiB | 51.4 MiB |
| tooling-source-map | 10.952 G | 7.833 G | -28.5% | 86.3-88.1 MiB | 91.3 MiB |
| tooling-uglify | 15.650 G | 8.907 G | -43.1% | 113.0 MiB | 114.7 MiB |
| tooling-terser | 9.094 G | 5.809 G | -36.1% | 70.3 MiB | 70.9 MiB |
| app-generators | 1.819 G | 1.728 G | -5.0% | 38.2 MiB | 39.4 MiB |
| tooling-acorn | 4.543 G | 4.530 G | -0.3% | 213.0-215.2 MiB | 216.4 MiB |
| tooling-babel-parser | 6.003 G | 5.936 G | -1.1% | 247.9 MiB | 249.1 MiB |
| octane-typescript (1 iteration) | 19.720 G | 19.685 G | -0.2% | 203.6 MiB | 205.1 MiB |

Digests are unchanged. Peak RSS of the same trunk binary moved by about
2 MiB between two recordings (the ranges), and the branch measured 0.6 to
5 MiB higher, including `tooling-acorn`, whose collected heap is identical:
after its last collection, `OFFSCRIPT_TIMINGS` reports 41.82 MB live in a
253 MB heap on both. The live data that does change is the index:
`app-mapset` peaks at 5.05 MB live after a collection instead of 4.57 MB
(heap 26.5 instead of 26.3 MB), `tooling-source-map` at 11.05 MB instead of
10.57 MB (heap 65.3 instead of 64.1 MB).

Live GC bytes per dictionary entry (a dictionary from its first,
non-enumerable key, `d['k' + i] = V` with a shared value, read once so that
an index exists; peak live bytes after a collection, minus the same program
without keys):

| Dictionary | Trunk | Branch |
| --- | ---: | ---: |
| 8 keys (scanned, no index) | 38.8 | 38.8 |
| 16 keys | 39.5 | 49.5 |
| 100 keys | 37.7 | 48.3 |
| 1,000 keys | 37.9 | 46.2 |
| 10,000 keys | 39.5 | 46.0 |
| 1,000 keys, a quarter deleted (per live key) | 39.9 | 50.9 |

Per operation, instructions per iteration of a loop in a function minus the
empty loop (157), unit mode (`hash` has 1,500 keys of the form `w123`,
`big` 80; `d` is four constructor levels below `A`; `k4` four classes):

| Body | Trunk | Branch |
| --- | ---: | ---: |
| `t = hash[words[i % 1500]]` | 18,533 | 1,244 |
| `hash[words[i % 1500]] = i` | 19,250 | 2,112 |
| `t = words[i % 1500] in hash` | 18,898 | 1,758 |
| `t = hash.hasOwnProperty(words[i % 1500])` | 53,391 | 1,905 |
| `getOwnPropertyDescriptor(hash, words[i % 1500])` | 21,066 | 3,966 |
| `hash.zz = i; delete hash.zz` | 141,467 | 4,763 |
| `big['n' + (i & 1023)] = i; delete big['n' + ((i + 512) & 1023)]` | 48,997 | 9,023 |
| `t = o instanceof P` (direct prototype) | 1,649 | 360 |
| `t = d instanceof A` (four levels) | 2,112 | 481 |
| `t = o instanceof A` (miss) | 1,854 | 425 |
| `t = k4 instanceof K1` (classes) | 2,297 | 649 |
| `for (v of iter) t = v` (one step and the end) | 6,730 | 5,873 |
| `t = o[kx]` (compact, string key) | 305 | 198 |

(The per-operation rows are from the branch before its last change, which
moved the Map, Set and Date reads to the cells; none of these cases reads
one.)

Zoo (`scripts/perf-gate.py`, whole modules, against `b14156e7`, two runs):
instructions deltablue and splay +0.6%, raytrace +0.3%, richards +0.1%,
navier-stokes and crypto 0.0%; outputs +0.2% (2.2 KB); compile
instructions +0.1-0.2%. Whole modules keep map-local keys, so their small
dictionaries now pay a call to `fs_dictionary_slot` for the scan. Wall-clock
scores moved by -15% to +63% between the two runs on a host at load 50-60
(raytrace -14.0% and -15.5%, splay -18.3% then +5.3%); six alternating
raytrace runs of each binary had the same median, 1,366 and 1,362.

## Remaining costs

Since docs/object-layout.md: the map is folded into the Object (one load
fewer per hit), deep inherited reads use a holder cache, computed keys are
found by string identity before any index probe, and instanceof has a direct
path; dictionary records remain (measured there).

- **Site-cell hits.** In the parsers and TypeScript, property access is the
  hit paths of the read and store cells (`fs_read_named_property_at`,
  `set_property_value_at`, `fs_read_method_at`): dependent loads of the
  Object, its map, shape, keys and values, each with Wasmtime's checks.
  Folding the map into the Object (docs/object-model.md, steps 3 and 4)
  removes two of them; nothing here changes them.
- **Deep inherited reads** (`fs_read_inherited_at`, 4.2% of
  `tooling-babel-parser`) walk the prototype pointers to the holder. About a
  quarter of that function's samples are the walk itself; a bounded cache of
  holder references keyed by site, valid for the cell's epoch and first
  prototype, would remove it (about 1% of babel's instructions, estimated).
- **String keys.** `obj[key]` with a string the program builds still
  resolves its name offset by hashing and comparing the text
  (`fs_find_unit_string`, `fs_string_equals_memory`): about a third of a
  dictionary read's 1,244 instructions in the micro case above.
- **Memory.** The index adds 6.5 to 10.6 bytes per dictionary entry
  (16 to 28% over the 32-byte `Property` record and the entries slot), and a
  deleted entry keeps its 4-byte slot and index element until compaction.
  Dropping the `Property` records of dictionaries (keys, flags and values in
  arrays) would save far more, but every reader of entries and every holder
  of a record (global read records, `NewSite`) would change.
- **Not done.** Attributes in shapes would make prototypes and frozen or
  accessor-bearing objects compact, but inherited reads through dictionary
  prototypes are already served by hint-validated cells, and no profile here
  shows dictionary holders, frozen objects or accessor objects as a separate
  cost, against a writability check that every compact store path would
  need. The shape limit (16,384) is not reached: `octane-typescript`, the
  largest user, holds 14,781 shapes and 67,037 key words after an iteration.
