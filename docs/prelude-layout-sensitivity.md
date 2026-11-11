# Why prelude code a workload never runs changes its cost

Adding prelude JavaScript that a workload never executes moved controls by
up to ±4%. Round 14's Date and Set edits cost tooling-prettier about 3%,
and earlier rounds left unexplained ±1% moves on app-json and app-objects.
This note records the mechanism, the measurements, what was fixed and what
remains.

## The experiment

Each variant appends one never-called function to src/javascript.js. That
function assigns K new property names (`o.diagProbeNameN`). Prettier's cost
(N−0 instructions:u, merged head `11ee34e9`):

| K | Before the fix | After the fix |
| ---: | ---: | ---: |
| 0 | 13.406G | 13.417G |
| 1 | 13.526G | |
| 2 | 13.445G | |
| 3 | 13.941G (+4.0%) | 13.665G (+1.9%) |
| 5 | 13.753G | |
| 8 | 13.817G | |

The cost does not grow with K; it jumps around. Something keyed by name ids
is hashing differently.

The ids are data offsets. Every interned name is identified by its offset
in linear memory, and the program's names come after the runtime's and the
prelude's. So any new prelude string shifts every later id.

## Mechanism

Two id-keyed structures were measured with counters in a diagnostic build
(not committed). The build added no data strings, so its ids are the same
as the measured builds'.

### Compact shape lookups (the main effect)

`fs_compact_slot` looks a name up in a compact (shape-based) map. After a
miss in the shared slot cache, it tests the shape's 64-bit absence filter
(`fs_property_key_bit`: one bit per key, chosen by the id's multiplicative
hash). If the bit is set, it scans `keys[0..count]` linearly.

A shape with tens of keys sets most of the 64 bits. Whether a lookup of a
name the shape lacks passes the filter then depends only on the name's id.
Those lookups are common: every level of a prototype walk tests the name.

| Counter on prettier | K = 0 | K = 3 |
| --- | ---: | ---: |
| `fs_compact_slot` calls | 7.77M | 7.77M |
| filter false positives that scanned | 0.45M | 1.20M |
| keys scanned | 5.4M | 28.6M |

The 23M extra key comparisons, at about 20 instructions each, account for
the 0.5G difference. It shows up in profiles as `fs_get_property_value_walk`:
the same 1.61M walks and 3.99M levels, with more scanning per level.

### Dictionary indexes (a smaller effect)

Dictionary maps of 16 or more entries keep an open-addressing index at up to
3/4 load. A miss probes about 8.5 elements on average there, and the actual
length depends on how the keys' ids cluster. Lowering the load to 1/2 cut
the spread by a further 0.06G. But it raised app-functional's peak post-GC
occupancy from 4.9 MB to 6.2 MB, so it is not applied.

### Ruled out by measurement

None of these changed prettier's spread:

- the shared 512-entry property slot cache, grown to 4,096 entries with a
  multiplicative hash;
- the variable slot cache and global read cache, rehashed the same way;
- the global slot table, made eight times larger. It recovered about 90 of
  the +300 instructions on `new Map()`, nothing on prettier.

All of these changes were reverted.

## Fix

Compact shapes of more than four keys look up a filter false positive
through a per-shape index (`fs_shape_index_slot`). The index is an
open-addressing table, from the key's `fs_global_slot_hash` to slot + 1, of
a power of two of at least twice the key count and at least 8 entries:

- at most 128 entries (512 bytes) per shape;
- built on the shape's first false positive;
- counted in `fs_property_shape_words`.

A miss then costs a probe or two, whatever the id.

## Controls

N−0 instructions:u, merged head before and after the fix:

| Workload | Before | After | Change | Peak post-GC occupancy |
| --- | ---: | ---: | ---: | --- |
| tooling-prettier | 13.406G | 13.417G | +0.08% | 8.92 → 8.95 MB |
| app-json | 18.033G | 17.901G | −0.73% | 43.07 → 43.39 MB |
| app-objects | 10.441G | 10.459G | +0.18% | 4.69 → 4.95 MB |
| app-functional | 13.119G | 13.129G | +0.08% | 4.93 → 5.15 MB |
| `new Map()` per operation | 2,244 | 2,245 | | |

## What remains

The K = 3 variant still costs prettier 1.9%. A variant that only declares a
new, never-called global function costs about 1%. A profile of that variant
shows `fs_collection_find`'s share doubling. Object keys of Map and Set hash
by identity numbers from a shared counter, so the collision pattern again
depends on what was numbered before. Site-cache paths also move
(`fs_read_method_at`, `fs_read_own_entry_at`). Neither is pinned down.

`new Map()` itself is not explained either. It makes two `fs_global_slot`
lookups per call, about three probes each, with no table rebuilds. Its
+300 instructions against round 13 sit in that function.

Until those are fixed, a prelude addition can still move a control by a
percent or two. Bisect with K-name variants before attributing such a move
to the code that was added.

## Round 16: the rest of the mechanism

### `new Map()` and globals read from functions

A diagnostic build (not committed) recorded the keys that reached
`fs_global_slot`. On `new Map()` inside a function it was "Map", twice per
call, about three probes each. The cached slot was always 0.

`Map` is an own property of the global object with no binding in the global
scope. Every read from an inner scope therefore went this way:

1. walk to the global scope;
2. miss the variable slot cache, because there is nothing to cache;
3. probe the global slot table to an empty element (the probe length
   depends on how ids cluster);
4. look the name up in the global object's index.

The global read cache (`fs_global_read`) cached only bindings.

Changes:

- `fs_global_read` also caches a plain own data property of the global
  object. Deletion, accessor changes and lexical declarations already start
  a new read epoch.
- `get_variable_slow`, on reaching the global scope from an inner scope,
  reads through `get_variable`'s cache.
- An object-backed binding shadowed by a later global lexical binding is
  marked on the binding (`VARIABLE_GLOBAL_SHADOWED`, set by
  `fs_global_shadow`). Before, the variable slot cache tested a 64-bit
  filter of lexical names, so an unrelated name could fail it by id
  collision.
- Effect: `new Map()` went from 2,244 to 1,243 instructions (on the round 14
  base).

### Dictionary indexes

`fs_dictionary_hash` took the low bits of a multiplicative hash mixed with a
shift. Keys are data offsets, which come in runs of nearby even numbers, so
runs clustered and miss probe lengths depended on where a run fell. It now
takes bits 16 and up of the product, which spread arithmetic runs evenly.

### Acceptance (K variants, merged head)

N−0 instructions:u. "Global function" declares one never-called global
function. "K = 3" is that function plus three unused property names.

| Workload | K = 0 | Global function | K = 3 |
| --- | ---: | ---: | ---: |
| tooling-prettier | 12.910G | −0.28% | +0.62% |
| app-mapset | 8.264G | −0.03% | −0.03% |
| map.new-empty | 1,197 per op | 0.0% | 0.0% |

Before the dictionary hash change, prettier moved +1.18% (global function)
and +1.85% (K = 3).

The remaining +0.6% on prettier for K = 3 is not pinned down. Its profile
shows attribution shifting between site helpers and `strict_equal`, with no
hot lookup structure changing. These did not change it:

- a 4-times larger holder cache;
- rehashing the object and Symbol identity hash in Map/Set (an odd
  multiplier only);
- half-load dictionary indexes for watched maps only.

All three were reverted.

### The half-load dictionary index

With the better hash, a half-load index gains nothing over three quarters:
app-functional 12.261G → 12.258G, app-objects 9.840G → 9.838G, prettier
12.910G → 12.903G, with the same peak post-GC occupancy. The earlier
−0.9% on app-functional was clustering, which the hash now removes, so the
index stays at three quarters.
