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
