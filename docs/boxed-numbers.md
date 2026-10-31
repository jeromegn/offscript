# Boxed numbers and inherited method reads

Lane: performance-7. This note covers where Number boxes come from in the
Zoo programs, the changes to `src/numeric_locals.rs` that remove the
avoidable ones, and per-site caching of methods read from Arrays, strings
and Numbers.

## Finding the box sites

Every `struct.new $Number` becomes a call of `fs_box_number`
(`src/constant_numbers.rs`), which returns one of 256 shared boxes for
the integers 0 to 255 and allocates otherwise. The allocation census
(`host::gc_census_probe`, docs/gc-heap.md) counted only that one
`struct.new` site. With `FERROSCRIPT_CENSUS_SITES=1` it now also wraps each
call of `fs_box_number` and of the pair locals' materializers
(`fs_pair_local_box`, `fs_lazy_box`) and counts, per calling function, the
calls that allocate (not a shared small integer, not a value that already
has a box):

```sh
FERROSCRIPT_CENSUS_SOURCE=driver.js FERROSCRIPT_CENSUS_SITES=1 \
  scripts/agent-cargo.sh test --lib -- gc_census_probe --ignored --nocapture
```

On the perf gate's drivers (trunk `a1c42d1f` with `agent/performance-6` and
`agent/perf-calls`), Number boxes were 98% of crypto's 3.2 M allocations,
99.6% of navier-stokes' 2.8 M and 90% of richards' 149 K:

| Workload | Boxes | Where |
| --- | ---: | --- |
| crypto | 3,142 K | `am3`: 1,490 K materializing the pair local `l` for `l >> 28` and `l & 0xfffffff`; 720 K for `c`, a parameter updated in the loop; 696 K storing `l & 0xfffffff` into an Array element |
| navier-stokes | 2,813 K | 2,400 K storing doubles into Array elements (`lin_solve`, `advect`, `project`); 374 K materializing pair locals for `x \| 0` in `advect` and `set_bnd` |
| richards | 134 K | object fields: `this.count--`, `this.v1 = ...` with values above 255 |

## Changes

1. **Bitwise operators read pair locals unboxed.** An accumulator that is
   assigned only Numbers and arithmetic results is an arithmetic pair
   (docs: the module comment of `src/numeric_locals.rs`); arithmetic read
   it unboxed, but a bitwise operator materialized it, allocating a box
   per read. The bitwise helpers with one proven Number operand now also
   take the other operand as a pair (`fs_unboxed_fs_bit_shr_6`: bit 2 or
   3 of the mask marks the pair side): a Number goes through
   `fs_number_to_int32` directly, a String or BigInt companion takes the
   general operator, which converts and throws exactly as before.
2. **Definite assignment through joins.** A local is numeric (or a pair)
   only if every read is definitely assigned, since an unassigned local
   reads `undefined`. Facts used to stop at every block, so the result
   local of `c ? a : b` (written in both arms of an `if`) and a `var`
   assigned in both arms stayed boxed. The pass now meets the assigned sets
   of both arms of an `if`, of a block's end and every branch to it, and of
   a loop's end (a branch to a loop goes to its start, where the facts of
   its entry hold, as assignment only grows along a path); an arm that ends
   in `br`, `return` or `throw` does not constrain the join. The sets are
   bit sets over the function's local indices (`Assigned`), so copying them
   at each nested list and branch costs a few words.
3. **Lazy pairs for loop-carried updates of other values.** A local that
   also takes values that are not Numbers or arithmetic results (a
   parameter, a property or element read, a call result) stayed boxed,
   and so allocated a box per Number written to it. When such a local is
   written a computed Number or arithmetic result inside a loop deeper
   than all its other writes (directly or through a pair it copies from
   there), it becomes a *lazy pair* (`Repr::Lazy` in
   `src/addition_pairs.rs`): an f64 and a companion that is null for an
   unboxed Number, a Number's box (kept, so its f64 is the same value),
   or else the value itself, with `undefined` as the element reads'
   private marker. Writes of other values go through `fs_lazy_value`
   (a box keeps itself as the companion); arithmetic, comparisons,
   bitwise operators, `ref.test (ref $Number)` and JAWSM's
   `ref.cast`/`struct.get` of the update fast path read the pair without
   boxing; a generic read boxes an unboxed Number once and keeps the box
   (`fs_lazy_box` returns the value and the new companion). So a lazy pair
   allocates at most one box per Number write, like the boxed local, and
   none when nothing reads it generically before the next write. The loop
   rule matters: lazy pairs for every local with such a write made
   raytrace 2.1% slower (their tests run on straight-line paths where the
   boxed write is rare), while the loop rule leaves every Zoo program but
   crypto byte-for-byte unchanged in behavior and within 0.03% in
   instructions.
4. **Inherited methods of Arrays, strings and Numbers through the read
   site's cell** (`fs_read_primitive_holder_at`, `vendor/jawsm/src/wasm.rs`).
   Method sites (`fs_read_method_at`) cached a holder for plain Objects
   only; `a.indexOf(x)`, `s.charCodeAt(i)` and `n.toFixed(2)` took the
   complete walk every time (about 1,600 instructions for a string:
   `get_own_property`, `fs_get_property_value_walk`, `get_own_prototype`,
   `propertymap_get`). A site now records, for such a receiver, a mark in
   its cell's receiver word (-2 an Array whose `properties` map is null,
   -3 a String, -4 a Number) and the holder's entry index. While the mark
   matches, the receiver's own properties cannot hold the name (an Array
   without a property map has only `length` and elements, a string only
   `length` and indices, a Number none; names that are `length` or a
   canonical index are never recorded), so its direct prototype (the
   Array's own, the running realm's `String.prototype` or
   `Number.prototype`) has it first if the entry at the hint still has
   that key and is a data property. Anything else (an own property added
   later, a replaced prototype without the key, an accessor, a Proxy
   prototype, a deleted method) fails the check and takes the complete
   lookup, which records the site again. Plain Objects keep their path;
   the new branch is only for non-Object receivers.

## Measurements

Release builds (`cargo build --release`), `perf stat -e instructions:u`, the
perf gate's fixed-iteration drivers with `--gc-heap-mib 8`, setup-only runs
subtracted, CPU 16. The steps were measured against trunk `a1c42d1f` +
`agent/performance-6` + `agent/perf-calls` (before those merged):

| Workload | Base | 1 (bitwise pairs) | 1+2 (joins) | 1+2+3 (lazy pairs) |
| --- | ---: | ---: | ---: | ---: |
| crypto | 2,439.6 M | 2,264.6 M (-7.17%) | 2,263.0 M (-7.24%) | 2,224.6 M (-8.81%) |
| navier-stokes | 3,632.3 M | 3,587.5 M (-1.23%) | 3,587.3 M (-1.24%) | 3,588.5 M (-1.21%) |
| richards | 2,093.2 M | 2,093.2 M | 2,093.2 M | 2,093.2 M |
| raytrace | 2,827.7 M | 2,827.7 M | 2,827.4 M | 2,827.4 M |
| deltablue | 3,063.7 M | 3,063.7 M | 3,063.6 M | 3,063.6 M |
| splay | 1,807.3 M | 1,807.3 M | 1,807.2 M | 1,807.2 M |

Allocation census of crypto: 3,142 K boxes before, 977 K after changes 1
and 3 (-69%); what is left is mostly `am3`'s element store (720 K).

Method reads, instructions per iteration of `for (...) r = x.m(arg)` (an
empty loop is 83):

| Call | Trunk `066a0455` | This branch |
| --- | ---: | ---: |
| `s.charCodeAt(1)` on a string literal | 2,950 | 861 |
| `a.indexOf(2)` on a 3-element Array (native since `agent/builtins-array`) | 1,814 | 1,194 |
| `x.toString()` on the Number 2.5 | 4,262 | 2,845 |
| `p.m(o)`, own method / prototype method / class method / two levels up | 362 / 400 / 464 / 706 | 362 / 401 / 465 / 705 |

The same build, crypto's `am3` loop as a micro benchmark: 2,379 -> 1,959
instructions per iteration. A first version sent `length` reads of Arrays
(not cached: an own property) through the new path too, costing raytrace
1.8% (`shapes.length` per pixel); `length` now goes straight to the
complete lookup, and a site whose receiver could not be recorded is marked
so that it does not search again.

## The initial GC heap

Fewer boxes make small heaps cheaper. Perf gate drivers at each initial
heap size, release builds of trunk `bd5a8a93` and of this branch before
its last fix (raytrace's +1.8% there came from an Array `length` miss that
the final version avoids), instructions in millions:

| Heap | crypto trunk | crypto branch | raytrace trunk | deltablue trunk | deltablue branch |
| --- | ---: | ---: | ---: | ---: | ---: |
| 2 MiB | 2,742.1 | 2,317.8 (-15.5%) | 3,029.1 | 3,118.9 | 3,086.7 |
| 4 MiB | 2,518.2 | 2,244.1 (-10.9%) | 2,885.9 | 3,073.3 | 3,041.2 |
| 8 MiB | 2,439.7 | 2,217.4 (-9.1%) | 2,832.3 | 3,057.6 | 3,025.5 |

At 2 MiB, crypto costs 12.4% more instructions than at 8 MiB on trunk and
4.5% more with this branch; raytrace 7.0% and deltablue 2.0% (unchanged by
it). An allocating program's GC heap is resident up to its capacity, so the
choice is 2, 4 or 8 MiB resident. The default stays where it is (the
memory lane owns heap sizing); docs/gc-heap.md's recommendation of 4 MiB
for the browser host holds, and with this branch crypto at 4 MiB is faster
than trunk at 8 MiB.

## Compile cost

The joins copy the definitely-assigned set at every nested list and branch
and meet sets at joins; bodies with a loop also probe every remaining
candidate as a lazy pair (and, when one pays, take further rounds). With
the sets as `BTreeSet<String>` this cost 7.4% more `ferroscript compile`
instructions for `print(1)` (test262 profile, trunk `91d72761`: 4.246 G ->
4.561 G). Three quarters of that came from also analyzing the runtime's
functions with strict self tail calls (`return_call`, mostly the Temporal
and Intl prelude), which the pass used to skip: 256 M. That support is
dropped again (it served only strict self-recursive functions), and
definite assignment is now a bit set over local indices. Whole-module
compiles now take fewer instructions than trunk: `print(1)` 4.176 G
(-1.6%), crypto's driver 7.892 G vs 8.019 G (-1.6%); units of page scripts
are within 0.4% (`spf.js` -0.3%, `network.js` +0.2%, `inline0.js` +0.03%,
`scheduler.js` -0.4%). With tail-call support kept, the bit sets alone
gave +3.1% for `print(1)`, with output byte-identical to the
`BTreeSet` version on every Zoo driver.

## Next: Numbers stored in the heap (options; A is implemented, docs/numeric-arrays.md)

After this branch, most boxes are Numbers written to Array elements and
object fields. Per avoided box, crypto saved about 117 instructions at the
gate's 8 MiB heap (1.49 M boxes, 175 M instructions) and more at the CLI's
2 MiB. Remaining boxes in the gate drivers (census, per run):

| Workload | Boxes | Array element stores | Object fields and others |
| --- | ---: | ---: | --- |
| navier-stokes | 2,524 K | ~2,400 K doubles (`lin_solve`, `advect`, `project`) | ~120 K |
| crypto | 978 K | 720 K integers below 2^28 (`w[j++] = l & 0xfffffff`) | `add`/`bitand` results, montReduce |
| richards | 134 K | none | all: integer fields (`this.count--`, `this.v1`) |

**A. Unboxed f64 element storage for dense numeric Arrays.** An Array whose
elements are all Numbers keeps them in an `f64` array (holes as one
reserved NaN payload, -0 kept); the first non-Number write, hole the
encoding cannot express, or exotic use converts it to the `anyref` store
(once, boxing every element). Element reads in numeric contexts take the
f64 directly (the split reads of src/element_reads.rs already accept a
pair); generic reads box on read, which is no worse than today's box per
write when each element is read once per write.
- Win: navier-stokes about -2.4 M boxes (about -280 M instructions,
  -8%, plus its element reads without the box's load), crypto -720 K
  (about -84 M, -4%). Numeric Arrays take 8 bytes per element instead of
  24 (slot and box): navier-stokes' live set would drop from 2.9 MB to
  about 1.3 MB, which every collection copies.
- Cost: every Array path learns the second kind: indexed get/set (the
  runtime and the compiler's element helpers), length changes, push, pop,
  shift, splice, slice, concat, fill, copyWithin, reverse, sort,
  indexOf/includes, join, iteration, spread and apply, Array.from/of,
  JSON and structured clone; the conversion must preserve aliasing (it
  changes the Array's own store in place). Medium-large, contained in
  array storage, and has to be done with agent/builtins-array (its native
  methods), plus a guard so mixed arrays do not flip between kinds
  (convert once, never back).

**B. Number-typed slots in compact shapes.** A shape records which slots
hold Numbers; those values live in a per-object `f64` array beside the
`anyref` values, and a non-Number write changes the shape (moving that
slot back to `anyref`).
- Win: small on the gate (richards -134 K boxes, under 1%). raytrace's
  and deltablue's boxes are mostly Numbers passed to constructors, which
  this does not remove without unboxed call arguments. Reads still box
  unless the numeric pass gets typed field reads.
- Cost: a second values array per object (memory for objects with few
  numeric fields), kind transitions in the shape tree, and every property
  path (get/set/define/delete, reflection, for-in, keys, assign, spread,
  JSON). High, and the property-map layout belongs to agent/object-model.

**C. Small integers as `i31ref`.** Integers in a reserved i31 range are
Numbers without a box. i31 values already encode booleans (0, 1), `null`
and private markers, so Numbers would need a tag (for example odd values,
integers in -2^29..2^29) and every Number test would become "box or tagged
i31": the runtime's 63 `ref_test!(_, Number)` and 96 casts, the compiler's
generated tests (numeric locals, element reads, typed calls), equality and
SameValue (an i31 3 equals a box 3; -0 stays a box), typeof, Map and Set
key normalization, ToString and JSON.
- Win: every integer box: crypto's element store and most of its other
  boxes (about -900 K, -5%), all of richards' (-0.8%), and integer-heavy
  application code (indices, counters, enums) generally; the small-integer
  table and its test disappear from `fs_box_number`.
- Cost: highest: a runtime-wide second Number representation, where any
  missed test is a wrong result rather than a slow path. Worth it only
  behind one `is_number` abstraction introduced first.

Recommended order: A first (the largest measured win, contained, with a
correct generic fallback), then C as an architectural step if integer
boxes still dominate real pages, B last.

## What is left

- **Increments of lazy pairs.** `n--` and `i++` on a lazy pair still go
  through `decrement_number`/`increment_number` with a materialized
  operand; `--n` on a parameter therefore never becomes a lazy pair.
  A split `fs_lazy_increment` (Number: f64 ± 1; else the general update)
  would make loop counters held in parameters unboxed.
- **Numeric return ABI.** Few plain-JavaScript functions return a proven
  Number (arithmetic on property reads is dynamic), so a Number-only
  return entry pays little; a pair-returning entry (`(f64, other)` like the
  typed calls' tagged result) reached through per-code-index dispatch, or
  from perf-calls' direct calls to known callees, is the general form.
- Inherited reads two or more levels up from Arrays and primitives (e.g.
  `"s".hasOwnProperty`), and Function receivers (`f.call`), still take
  the complete lookup.
