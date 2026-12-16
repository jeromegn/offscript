# Polymorphic own reads, missing reads and function property reads

Guarded fast paths for named reads in Preact-style server rendering. All of
them are runtime functions customized in `src/lookups.rs`. Each one declines
to the earlier general path whenever its guard fails, so observable behavior
is unchanged.

## Polymorphic own reads already train

The brief for this work said that a read site seeing four receiver layouts
never trains its polymorphic cache (PIC). That is not the case. After
`fs_compact_slot` finds the own slot, `fs_read_compact_property_miss` calls
`fs_cache_read_shape`. That fills the primary shape and then up to three
secondaries (cell mode -16). The 4-way micro read below settles after the
first four misses. It then costs about 40 instructions more than a
monomorphic hit, all of them in `fs_read_compact_miss`'s PIC probe.

Two changes to the PIC entry were tried and dropped:

- **A small `fs_read_compact_miss` front.** This was the PIC probe plus the
  negative proof, falling back to a renamed general body. Wasmtime inlined
  the small front into `fs_read_named_property_at`, which grew from 0x237 to
  0x50b bytes. The entry then stopped being inlined into its callers, and
  monomorphic own reads got 29 instructions slower.
- **Inline own hits in self-recursive functions.** Preact's
  `_renderToString` (`z`) has 60 read sites and calls itself. Wasmtime
  inlines no callee into such a function, so each read pays the entry call.
  Inlining the cell's primary-shape hit, with at most 64 sites per function,
  cut z's samples in `fs_read_named_property_at` from 214 to 21. But it saved
  only 0.1% of instructions per request and added 0.56% to the Wasm. In
  three interleaved pairs it was 2-8% slower in cycles, probably because a
  larger `z` saves more registers on every entry.

## What changed

**A recorded absence for this exact shape skips the holder probes.** If
`fs_read_compact_miss`'s receiver has the shape the cell recorded, and the
cell is in negative mode (512 + levels), the code goes straight to the
`lacking` proof. Before, it first tried the inherited-primary, direct-holder
and holder-cache probes, and none of them could hit. This is
`options.vnode` in Preact's `createVNode` (`x`). The proof is unchanged and
still checks the epoch and the identity of the first prototype.

**Arrays lacking a name (`value.peek`).** preact-render-to-string tests
`typeof e.peek` at a site that also sees plain objects. Before, an Array
receiver refilled the cell through `fs_read_primitive_holder_fill` on every
alternation. `fs_read_named_property_miss` now answers `undefined` up front
when all of these hold:

- the receiver is an Array without its own named properties;
- the name is not `length` and does not start with a digit;
- the cell is not marked -2 (an Array holder record);
- `fs_chain_lacks(array.[[Prototype]], name)` holds. This is the watched,
  epoch-checked absence proof.

This path neither reads nor writes the cell, so it does not thrash the
cell's other receiver kinds. A later `Array.prototype.peek` bumps the epoch
and fails the proof.

**RegExp method reads (`re.test`).** The RegExp guard proves own absence
from the map's key filter first. If the filter is nonnegative (untagged) and
the name's bit is clear, the name is absent without calling
`fs_dictionary_index`, the same check that function makes first. A set bit
still takes the complete lookup.

**Static reads on functions (`fn.defaultProps`, `contextType`).** A
function's own compact map is checked against the shape's i64 key filter
before `fs_compact_slot`. Dictionary maps use the RegExp path's filter check.
A set filter bit can be a collision, so it still takes the complete lookup.

**`f.call` / `f.apply` (-7 cells).** `fs_read_map_fill_at` records the index
("hint") of Function.prototype's own data property. `fs_read_function_at`
now reads it directly when all of these hold:

- there is no other realm (`$fs_realm_count` is 0, as for
  `fs_read_function_at`'s hint use);
- the function is not a proxy;
- its own properties lack the name;
- the name is not one of the lazily materialized function names;
- the holder is the function's current [[Prototype]], and that is a
  non-proxy Function whose properties are a map;
- the entry at the hint still has the name as its key and is a data
  property. For a compact map the shape must have no attributes; for a
  dictionary the entry's flags must not have the accessor bits (24).

Because the holder is the live [[Prototype]] and its entry is checked by key
and flags, `Object.setPrototypeOf(fn, …)` works without an epoch bump. So do
a redefined `call`, an accessor `call` and a deleted `call`. The -8 check
(holder lacked) comes first, so `defaultProps` does not pay for the -7 test.

## Measurements

Host: shared and loaded (load average 20-40), so the numbers below are user
instruction counts (`perf stat -e instructions:u`). The server ran with
`taskset -c 4` and the client with `taskset -c 5-6`. The base is
`78fa5a778`.

SSR (`/ssr?category=compute`, `bench_real_http_app.py`'s app, medians of 3,
two rounds):

| build | instructions/request | Wasm bytes |
|-------|---------------------:|-----------:|
| base  | 3,205,900 | 1,323,526 |
| this  | 3,164,000 | 1,325,168 (+0.12%) |

That is 1.3% fewer instructions. In the same alternating runs, cycles
dropped about 1% (1.83 M to 1.80 M), within the noise. The HTML is
byte-identical (`cmp`). In the profile, `fs_read_primitive_holder_fill`
(0.87% inclusive in the base) no longer appears.

Micro reads: instructions per call of a loop body with one read, `run
--link whole`, the same harness in both builds:

| read | base | this |
|------|-----:|-----:|
| own, monomorphic | 782 | 783 |
| own, 4 layouts | 820 | 822 |
| missing, monomorphic | 880 | 865 |
| missing, 4 layouts | 896 | 893 |
| `array.peek` (missing) | 1033 | 944 |
| `re.test` | 894 | 890 |
| `fn.call` / `fn.apply` | 965 | 895 |
| `fn.defaultProps` | 1016 | 1025 |
| `fn.prototype` | 1132 | 1116 |
| `fn.name` | 1122 | 1138 |

`fn.name` is a lazily materialized name, so the guard declines it, and it
pays about 15 instructions for the -7/-8 checks it fails. `defaultProps`
is about 9 instructions slower. That has not been attributed to a step.

`scripts/perf-gate.py --reference` (base) passed. It ran on the build
before the -8/-7 reorder, which only changes the order of two guard tests. Zoo instruction counts
are within 0.05%. Wasm is up 609 bytes per workload (+0.04%), and compile
instructions are within 0.1%.

## Remaining costs

- A missing static read on a function (`defaultProps`) still costs about
  270 instructions more than an own read. It checks the function's own map,
  then Function.prototype's map completely, and then `fs_chain_lacks` from
  Object.prototype. Most of that would go away with a per-site negative
  proof. That would need Function.prototype's [[Prototype]] and own-key
  changes to bump the watch epoch. Today `set_own_prototype` on a Function
  does not bump it.
- The `fs_read_named_property_miss` guard for RegExp method reads still
  takes about 60-90 instructions per read, about 1.3% of the SSR request.
