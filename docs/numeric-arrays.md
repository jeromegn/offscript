# Numeric Arrays

Option A of docs/boxed-numbers.md: a dense Array whose elements are all
Numbers keeps them unboxed, as `f64`, until a value that is not a Number
arrives.

## Representation

`$Array` has a `numbers: mut Nullable<F64Array>` field (it fits the
object's 16-byte alignment, so an Array stays 48 bytes). While it is
non-null the Array is *numeric*: its elements are `numbers[0 .. length)`,
`array` is the shared empty cell array, and cells past the length are
holes, as for cells. A hole is the NaN `0x7FF4_0000_0000_0001`
(`FS_ARRAY_HOLE`); every stored NaN is canonicalized first
(`fs_number_cell`), so no element is ever the hole. -0 is stored as it is.

`[]`, `new Array()`, `Array()` and `new Array(n)` create numeric Arrays
(`fs_create_number_array`); so do `slice`, `concat` of numeric parts and
Numbers, `splice`'s removed elements, `map` and `filter` results over more
than 4,096 elements (`map`'s when its first result is a Number), a numeric
Array's rest elements
(`[a, ...rest] = numbers`) and `Array.from` of a numeric Array (`clone_array`).
Every other creation path (literals with elements, runtime results) makes a
cell Array as before.

The kind changes once, never back: the first store of a value that is not a
Number, and any path that wants cells, calls `fs_array_cells`, which boxes the
elements into a cell array (holes become hole markers) and clears `numbers`.
Identity and aliases are unaffected: the Array object is the same, only its
store changes.

## Paths

Numeric-aware (no conversion): indexed get and set in the runtime
(`get_property_or_array_value`, `set_property_or_array_value`,
`fs_get_numeric_index`, `fs_set_numeric_index`, `get_array_element`,
`set_array_element`, `fs_create_array_data_property`,
`fs_try_create_array_data_property_any`), length changes
(`array_set_length` → `fs_numbers_set_length`, same capacity policy),
`fs_array_reserve`, holes and presence (`is_array_element_available`,
`fs_array_populated_range`, `fs_array_cell`), push, pop, shift, unshift,
splice, slice, concat, fill, reverse, sort with a comparator,
indexOf/lastIndexOf/includes (searches over `f64`), every callback method of
`fs_array_iterate` and reduce/reduceRight, flatMap, Array iterators, spread
and apply (`fs_apply_get_index`), destructuring rest, Array.from,
JSON.stringify (writes the `f64` without a box), property names and
descriptors, Reflect.get.

Converting (rare, or wanting cells anyway): a store of a value that is not a
Number, defining an element descriptor, deleting an element, Reflect.set and
the set paths through inherited setters. Freezing and sealing keep the kind
(the integrity bits are checked on store). join of a numeric Array skips the
all-strings path and reads its elements through the general join, boxing
them. The runtime's internal arrays (key lists, pairs) are created as cells.

Compiler side (src/numeric_locals.rs, src/element_reads.rs):

- The split element reads (`fs_element_split_index`/`_key`) return a numeric
  Array's `f64` directly; the hole takes the general read.
- A proven Number stored at a proven Number index calls
  `fs_set_numeric_number` (`f64` index and value); under any other key,
  `fs_set_number_key`. Neither boxes the value for a numeric Array.
- An element read stored as it is (`a[i] = b[j]`) passes its split pair to
  `fs_set_numeric_pair`/`fs_set_key_pair`.
- Bitwise operators take an element read's split pair
  (`this_array[i] & 0x3fff`), as they already took pair locals.

## Callback passes

A callback method (forEach, map, filter, some, every, the find methods,
reduce, reduceRight, flatMap) passes each element of a numeric Array boxed:
a box per element per pass, shared only for 0..255. An Array that callbacks
keep visiting would box the same elements again on every pass, so
`fs_numbers_callback_pass` counts the passes over a numeric Array of at most
4,096 elements (`FS_NUMBERS_CALLBACK_CELLS`) in bits 3-4 of
`length_writable`, and the third pass moves it to cells: its elements are
boxed once and every later pass reads them as before numeric Arrays existed.
A numeric store resets the count (`fs_set_numeric_number`,
`fs_numbers_store`), so an Array that numeric code writes between passes
stays numeric; one that is mapped once or twice and then used in numeric
code keeps its f64s too. Larger Arrays always stay numeric: boxing per pass
costs less there than the collector copying their live boxes.

`map` and `filter` over at most 4,096 elements create cell results, which
keep the boxes the callback returned or was passed instead of unboxing them
for the next pass to box again; map stores into a cell result directly.

## Measurements

Release builds, user-space instructions, trunk `a2afdbf4` against this
branch. Perf gate (Zoo, fixed iterations): navier-stokes -10.2%, crypto
-14.6%, the others within +0.2%; Wasm output +0.3-0.4% (about 4 KB), compile
instructions +0.1-0.5%. Timed crypto scores alternated on a loaded host:
784/723/752 (trunk) against 916/848/877.

Memory: an element of a numeric Array takes 8 bytes. A cell Array's
element takes a 4-byte reference plus, for a Number outside the shared
0..255 boxes, a 32-byte box (16-byte header, 8-byte value, 16-byte
alignment): 36 bytes. Arrays of small integers, whose boxes are shared, take
4 bytes per element as cells and 8 as numbers. Measured with
bench/memory/run.py: building a 2,000,000-element Array by `push(i + 0.5)`
and summing it, GC heap resident 246.8 → 127.4 MiB, peak RSS 267.7 → 149.0
MiB, instructions 5.84 G → 4.99 G; twenty live 50,000-element Arrays of
doubles, GC heap resident 36.8 → 27.0 MiB (the heap's capacity policy, not
the 8 MB of elements, sets that figure), instructions 0.644 G → 0.486 G.

Array methods (target/arraybench, instructions per element operation,
elements `(i * 7919) % N`):

| case | N | trunk | branch | QuickJS-NG Wasm |
| --- | ---: | ---: | ---: | ---: |
| indexOf | 1,000 | 72.8 | 37.6 | 64.3 |
| slice | 100,000 | 89.7 | 15.1 | 380.7 |
| forEach | 100,000 | 744.6 | 612.6 | 666.1 |
| forEach | 1,000 | 558.2 | 630.5 | 652.4 |
| map | 1,000 | 488.3 | 663.6 | 1,025.6 |
| push | 1,000 | 1,682.6 | 1,745.2 | 1,017.6 |
| shift (queue) | 100,000 | 21,671 | 40,608 | 39,622 |

Callback passes (trunk `60e0f4c6`, numeric Arrays without this, against
this branch; instructions per repetition, 1,000 elements of 300..1,300):

| workload | trunk | branch |
| --- | ---: | ---: |
| forEach + map over the same Array, repeated | 1,314 K | 1,068 K |
| fresh Array per repetition, one forEach + one map (minus the fill) | 1,313 K | 1,190 K |
| numeric read-write loop, forEach every 8th repetition | 529.8 K | 529.1 K |
| numeric read-only loop, map every 8th repetition | 283.4 K | 300.6 K |

The read-only Array moves to cells after its third map: its loop then reads
boxes (+6%). Resetting the count on numeric reads too kept it numeric
(242 K) but cost navier-stokes 1.0% and crypto 0.4% (a flag test in every
split element read), so reads do not reset it.

arraybench, repeated passes over one Array (instructions per element;
before numeric Arrays / numeric Arrays / this branch): map(10) 779 / 949 /
785, map(1,000) 488 / 663 / 488, forEach(1,000) 559 / 627 / 562,
filter(1,000) 532 / 665 / 547, reduce(1,000) 558 / 639 / 584,
forEach(100,000) 745 / 609 / 604; QuickJS-NG Wasm: 1,880, 1,026, 652, 898,
653, 666.

## Remaining costs

- A read into a generic context boxes the element. Callback passes over a
  numeric Array still box per element until the third pass (single passes
  over fresh small Arrays: about +9% per element against cell Arrays), and
  an Array that numeric code only reads (never writes) between repeated
  callback passes moves to cells. Typed entries exist only for hinted
  TypeScript functions, so plain callbacks cannot take elements unboxed.
- Moving elements costs twice the bytes of references: shift, unshift and
  splice of large numeric Arrays move 8 bytes per element (QuickJS moves
  16).
- An element read stored through an assignment temporary
  (`x[i] = x0[i]` with its value reused) still boxes: the temporary would
  have to become a pair local for element pairs.
- Arrays of small integers take 8 bytes per element instead of 4; an int32
  kind would take 4 without boxes.
- The default sort (string order) of a numeric Array takes the general
  algorithm.
