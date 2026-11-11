# Garbage collection, allocation and the GC heap

Lane: perf-gc. Status: implemented (collector loop, lazy builtin metadata,
proportional heap growth); measured against trunk `3662c9d`.

This note describes Wasmtime 50's copying (Cheney semi-space) collector, which
was Ferroscript's only collector when it was written. Every collection copies
the whole live set, including the runtime's own built-in objects, into the
other half of the heap. This note covers what that cost, what changed, and
what is left.

**Since then** the default collector is the generational one: a 4 MiB nursery
(a quarter of smaller heaps) with card marking over a mark-compact old space
without a copy reserve (`Collector::Generational`; docs/gc-generational.md,
which also measures all three collectors). The copying collector (this note)
and the mark-compact collector alone stay selectable: `FERROSCRIPT_GC=copying`
or `FERROSCRIPT_GC=mark-compact` for `runtime_config()` and the CLI, or
`Config::collector`. The collector loop, the object layout, proportional
growth and the reference-array `memmove` below apply to all three (the
generational collector marks the destination's cards after the `memmove`);
the measurements here are the copying collector's.

## Measuring

`FERROSCRIPT_TIMINGS=1 ferroscript run …` now prints one more line after the
run, from the vendored collector's event counters (enabled before the runtime
is instantiated, so start-up collections count):

```
[timings] gc capacity=… resident_bytes=… collections=… surviving_bytes=… collection_nanoseconds=… growths=… …
```

`surviving_bytes` (new) is the sum of post-collection occupancy, which for a
copying collector is the bytes copied. `resident_bytes` is the GC heap
mapping's `Rss` from `/proc/self/smaps`; the heap never returns pages on its
own, so at exit it is the heap's peak resident size.

`bench/gc/run.py` runs allocation-heavy microbenchmarks (`bench/gc/*.js`: small
objects, arrays of records, closures, string building, JSON round trips,
Map/Set churn, float accumulators, iterators, a large retained tree) and, with
`--zoo`, the performance gate's fixed-iteration Zoo drivers. It reports
user-space instructions of N iterations minus zero (as the gate counts them),
collections, copied bytes, collector time, heap capacity and resident size:

```sh
bench/gc/run.py --ferro target/test262/ferroscript [--ferro OTHER] [--gc-heap-mib 8] [--zoo] [NAME ...]
```

`host::gc_census_probe` (an ignored unit test) prints the live heap by Wasm
type after a full collection, and with `FERROSCRIPT_CENSUS_SITES=1` the
allocations of the whole run by function and type:

```sh
FERROSCRIPT_CENSUS_SOURCE=script.js [FERROSCRIPT_CENSUS_SITES=1] \
  scripts/agent-cargo.sh test --lib -- gc_census_probe --ignored --nocapture
```

Instruction counts are deterministic to about 0.1% for one binary. Collector
milliseconds come from a host running 30 to 40 other processes and are only
indicative; the instructions carry the comparison.

## Where the time went

On trunk the collector was most of the GC-heavy workloads. A profile of the
`splay` driver attributed 16% of all instructions (including Wasmtime's
compilation of the module) to the collector and 4.3% to the JavaScript
itself. Forced collections of a known live set:

| Live set | Trunk | After |
| --- | ---: | ---: |
| 500,000 `{x, next}` objects, 74.7 MB | 1,778 M instructions per collection (23.8 per byte) | 479 M (6.4 per byte) |
| Empty program's start-up heap (337 KB on trunk, 278 KB after) | 7.5 M per collection | 2.1 M |

The collector loop forwarded and scanned every field through `GcHeap::index`
and `heap_slice_mut`, which rebuilt a `VMMemoryDefinition` and a checked slice
per access and were not inlined; the test262 profile, which the gate measures,
also keeps debug assertions, which checked every reference against both
spaces.

## Changes

### 1. The collector loop (vendored Wasmtime)

`CopyingHeap::scan_worklist` reads the heap's base and length once per
16,384-object increment and scans grey objects in one loop (`scan_object`,
`scan_slot`, `forward_raw`, `copy_raw`). Every heap access is still
bounds-checked against the heap's length, and everything read from the heap
is validated before use: object sizes (aligned, at least the minimum, inside
their space, room in the destination), field offsets against the object's
size, array lengths against the array's size, references against the old
space, forwarding references non-null. A failed check is a `WasmtimeBug`
error, as before. Objects of up to 64 bytes are copied in 16-byte chunks,
larger ones with `copy_nonoverlapping` (the two spaces never overlap). Roots go
through the same forwarding code. Recorded as a section of
`vendor/wasmtime/ferroscript.patch`.

### 2. Builtin metadata on demand (runtime)

`fs_named_builtin` gave each builtin an eager property map with `length` and
`name`. It now uses the lazy representation that source functions and
`fs_lazy_builtin` already had: the length in bits 6..28 of `Function.builtin`,
the name in the `properties` slot, bit 3 against a lazy `prototype`, and
`fs_function_properties` materializes `length` then `name` on first
reflection or mutation. The name is a `StaticString` over the runtime's
UTF-16 data (`fs_data_name`) instead of a `String` with a copy of the text.
Constructors that reset `builtin` to 1 afterwards now clear bit 1 only (the
same value for an eager builtin), keeping the lazy length. Identity,
descriptors, own-key order and `Function.prototype.toString` are unchanged.

Live heap after a collection of an empty program (`compile_javascript`):

| Type | Before | After |
| --- | ---: | ---: |
| `Property` (32 B) | 1,777 | 1,129 |
| `PropertyMap` (48 B) | 623 | 299 |
| `PropertyEntriesArray` | 481 (26.8 KB) | 157 (11.3 KB) |
| Total | 279,872 bytes, 6,999 objects | 228,032 bytes, 5,703 objects |

The CLI's whole module (more of the runtime) goes from 337,344 to 277,488
bytes. Every collection copies this set; at a 2 MiB heap it is most of what a
collection does.

### 3. Proportional heap growth

Wasmtime grows the heap when a collection leaves less than half of it free
(the live set counted twice for the copying reserve), and then doubles it, so
the heap is four to eight times the live set. `Store::set_gc_heap_growth_target`
(vendored, opt-in) sizes the new heap so that the last live set with its
reserve uses the given share of it, by at least a quarter of the current size
and the failed allocation. When to grow is unchanged.
`host::configure_gc_heap` sets 33% (`GC_HEAP_GROWTH_TARGET_PERCENT`: each
semi-space three times the live set) on the stores Ferroscript creates for
scripts: `run`, the test and benchmark harnesses and the REPL. It is exported
for embedders. HTTP sessions keep their own tuned policy (65% above 8 MiB).

Choosing it, on the collector of change 1, 8 MiB initial heap (instructions M /
resident MiB at exit), with the other candidates measured:

| Workload | Doubling, 50% (Wasmtime) | Growth 33% (chosen) | Doubling, 65% | 65%, growth 40% | 80%, growth 50% |
| --- | ---: | ---: | ---: | ---: | ---: |
| map_set | 22,737 / 16.0 | 21,640 / 22.8 | 22,805 / 16.0 | 23,483 / 13.9 | 23,990 / 13.1 |
| object_arrays | 12,911 / 64.0 | 13,546 / 46.9 | 12,894 / 64.0 | 12,185 / 55.8 | 17,045 / 26.6 |
| tree | 10,393 / 733.5 | 10,377 / 675.0 | 12,230 / 512.0 | 12,256 / 641.4 | 12,240 / 512.0 |
| navier-stokes | 3,780 / 16.0 | 3,765 / 16.7 | 3,777 / 16.0 | 3,827 / 13.8 | 4,478 / 8.0 |
| splay | 2,613 / 256.0 | 1,877 / 218.4 | 2,616 / 256.0 | 2,613 / 244.1 | — |

Workloads whose live set stays well inside the initial heap never grow and do
not change. Growth 33% is no worse in instructions overall and holds less
memory on the large heaps; map_set is the exception (+6.8 MiB). Raising the
utilization threshold saves more memory but costs instructions on the
workloads that build large structures (tree +18%, object_arrays +32% at 80%).
Splay's gain is collection timing as much as less work: its last collection
falls in setup rather than in the gate's 60 measured iterations, and it copies
251 MB instead of 462 MB in all.

### Initial heap size

The initial heap decides small programs: with the start-up set (about 0.28 MB)
and any live data of their own, a semi-space of S bytes collects every
S − live bytes of allocation, and pages are committed as they are touched, so
an allocating program's GC heap is resident up to its capacity. This branch,
growth 33%, by initial size (instructions M / resident MiB):

| Workload | 2 MiB | 4 MiB | 8 MiB (gate) |
| --- | ---: | ---: | ---: |
| raytrace | 3,099 / 2 | 2,948 / 4 | 2,892 / 8 |
| richards | 2,444 / 2 | 2,432 / 4 | 2,423 / 5 |
| deltablue | 3,571 / 2 | 3,522 / 4 | 3,508 / 8 |
| crypto | 2,812 / 2 | 2,584 / 4 | 2,500 / 8 |
| navier-stokes | 3,761 / 16 | 3,745 / 16 | 3,739 / 16 |
| splay | 2,582 / 338 | 2,580 / 259 | 1,864 / 218 |
| objects | 6,987 / 2 | 5,652 / 4 | 5,199 / 8 |
| iterators | 9,732 / 2 | 8,592 / 4 | 8,209 / 8 |
| closures | 3,002 / 2 | 2,780 / 4 | 2,690 / 8 |
| strings | 2,693 / 2 | 2,486 / 4 | 2,405 / 8 |
| numbers | 4,035 / 2 | 3,811 / 4 | 3,715 / 8 |
| json | 60,914 / 3 | 58,362 / 4 | 55,288 / 8 |

From 8 to 4 MiB, small programs hold half the heap for 0.4% to 3.4% more Zoo
instructions and 3% to 9% on the allocation microbenchmarks; from 4 to 2 MiB
another 2 MiB costs up to 9% (crypto) and 24% (objects). The defaults, by
entry point:

- `runtime_config()`, the embedder-facing configuration: 8 MiB. The library
  tests, `js_regressions` and the tier 0 corpus use it (they do not go
  through the CLI), and the perf gate passes `--gc-heap-mib 8` explicitly.
- The CLI's `run`: 16 MiB since 2026-11-11 (4 MiB before, 2 MiB before
  that). With the generational collector's nursery at a quarter of the heap
  (up to 4 MiB), the 4 MiB heap collected a warm page four times, once
  fully; 16 MiB collects it once, for 9-14% fewer instructions on short runs
  and 2-3% on long ones, and about 4 MiB more resident on a page, 7 MiB at
  peak on app-objects, 3.5 MiB less on tooling-acorn
  (docs/startup-faults.md).
- The CLI's `repl`: 4 MiB (2 MiB until the measurements in docs/memory.md
  showed the empty script's floor does not move and allocating programs hold
  exactly 2 MiB more).
- `serve`: 2 MiB per session.
- The Bowser profile (`bowser_runtime_config`): 1 MiB, the embedder's own
  choice. **For the browser host, which
configures its own engine, 4 MiB with `configure_gc_heap` is the
recommendation**, plus `Store::gc` and `reclaim_gc_heap_pages` when a page is
idle (the HTTP server's idle reclaim): that returns the touched pages beyond
the live set, which a copying heap otherwise keeps at its peak.

## Results

Measured first against trunk `3662c9d` (with only the diagnostics added, so
that it reports its collections), `bench/gc/run.py --zoo`, 8 MiB initial heap
(the gate's configuration). Instructions in millions; collections, copied MB,
collector ms and heap capacity MiB as trunk / branch; the branch's GC heap
resident MiB at exit. The instruction counts after rebasing onto `80848807`
follow below.

| Workload | Trunk | Branch | Change | Collections | Copied MB | Collector ms | Capacity | Resident |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| splay | 4,493 | 1,864 | -58.5% | 12 / 8 | 462 / 251 | 842 / 213 | 512 / 516 | 218 |
| navier-stokes | 4,524 | 3,761 | -16.9% | 19 / 19 | 49.5 / 48.3 | 45 / 12 | 16 / 16 | 16 |
| crypto | 2,684 | 2,500 | -6.9% | 27 / 26 | 11.4 / 9.4 | 12 / 5 | 8 / 8 | 8 |
| raytrace | 3,024 | 2,892 | -4.4% | 20 / 19 | 7.7 / 6.2 | 9 / 4 | 8 / 8 | 8 |
| deltablue | 3,545 | 3,508 | -1.0% | 5 / 5 | 2.1 / 1.9 | 3 / 1 | 8 / 8 | 8 |
| richards | 2,431 | 2,423 | -0.3% | 1 / 1 | 0.4 / 0.3 | 1 / 0 | 8 / 8 | 5 |
| tree | 17,398 | 10,247 | -41.1% | 9 / 11 | 580 / 748 | 940 / 437 | 1,024 / 675 | 675 |
| object_arrays | 18,201 | 13,383 | -26.5% | 34 / 48 | 329 / 426 | 723 / 185 | 64 / 47 | 47 |
| map_set | 29,418 | 21,592 | -26.6% | 127 / 80 | 430 / 262 | 805 / 173 | 16 / 22 | 22 |
| objects | 6,187 | 5,199 | -16.0% | 128 / 126 | 59.5 / 51.1 | 81 / 16 | 8 / 8 | 8 |
| json | 61,657 | 55,288 | -10.3% | 723 / 712 | 415 / 369 | 493 / 143 | 8 / 8 | 8 |
| iterators | 9,056 | 8,208 | -9.4% | 115 / 113 | 53.1 / 45.5 | 62 / 18 | 8 / 8 | 8 |
| strings | 2,594 | 2,405 | -7.3% | 41 / 40 | 12.0 / 9.4 | 13 / 4 | 8 / 8 | 8 |
| closures | 2,899 | 2,690 | -7.2% | 41 / 40 | 12.7 / 10.0 | 16 / 4 | 8 / 8 | 8 |
| numbers | 3,939 | 3,715 | -5.7% | 49 / 48 | 13.7 / 10.6 | 25 / 5 | 8 / 8 | 8 |

Trunk's resident sizes, measured with the new collector and Wasmtime's
doubling (identical heap states): tree 733.5, splay 256, object_arrays 64,
map_set 16, navier-stokes 16 MiB; the others equal their capacity or less.
By change: the collector loop alone gave splay -41.7%, tree -40.3%,
object_arrays -29.1%, map_set -22.7%, navier-stokes -16.6%, objects -14.9%,
crypto -6.3%, raytrace -4.0%; lazy builtin metadata -0.5% to -1% at 8 MiB and
-4% to -5% at 2 MiB (closures, iterators); proportional growth as in its
table.

### After rebasing, and in the release profile

Trunk `80848807` against this branch rebased onto it, instructions in
millions (`bench/gc/run.py`, 8 MiB, warm native-code cache), in the test262
profile that the gate measures and in the release profile that ships
(`cargo build --release`: thin LTO, no debug assertions or overflow checks,
for every crate including Wasmtime):

| Workload | test262 trunk | test262 branch | Change | release trunk | release branch | Change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| splay | 4,504 | 1,877 | -58.3% | 3,056 | 1,870 | -38.8% |
| tree | 17,279 | 10,129 | -41.4% | 11,661 | 9,867 | -15.4% |
| map_set | 27,375 | 19,360 | -29.3% | 21,845 | 19,187 | -12.2% |
| object_arrays | 18,124 | 13,311 | -26.6% | 13,801 | 13,056 | -5.4% |
| objects | 6,066 | 5,078 | -16.3% | 5,306 | 5,034 | -5.1% |
| json | 60,620 | 54,317 | -10.4% | 55,558 | 53,872 | -3.0% |
| iterators | 8,166 | 7,475 | -8.5% | 7,635 | 7,444 | -2.5% |
| strings | 2,590 | 2,402 | -7.3% | 2,438 | 2,382 | -2.3% |
| closures | 2,797 | 2,588 | -7.5% | 2,640 | 2,578 | -2.3% |
| numbers | 3,858 | 3,634 | -5.8% | 3,689 | 3,623 | -1.8% |

The test262 profile overstated the old collector's cost: its debug assertions
checked every reference against both spaces, and trunk's splay costs 4,504 M
instructions there against 3,056 M in release. The new loop has few
assertions, so the branch is nearly the same in both profiles (splay 1,877 M
and 1,870 M). In the shipping build the collector work saves 39% of splay,
12% to 15% of the large-heap microbenchmarks, and 2% to 5% of those with small
live sets; the gate's percentages, measured in the test262 profile, are larger
than what ships.

### Gate and checks

After the rebase, trunk's `scripts/perf-gate.py` (warm native-code cache, CPUs
26 and 27, one score repetition) against the trunk `80848807` CLI, with
positive warm setup counts for both: instructions splay -58.3%,
navier-stokes -17.0%, crypto -7.1%, raytrace -4.3%, deltablue -1.0%,
richards -0.3%; scores splay +61%, navier-stokes +15%, raytrace +5.4%,
deltablue +3.9%, richards -1.1%, crypto -12.6%; compile instructions
-0.0% to +0.1%; outputs +270 bytes (+0.0%); `string-append.scaling` 4.01.
The crypto score was one timed run on a loaded host: run alternately six
times each on one CPU, the branch scored 698 to 969 (best 969) and trunk 640
to 897 (best 897). Before the rebase, against `3662c9d`, the gate measured the
same within a point (splay -58.4%, navier-stokes -16.8%, crypto -6.6%).

The gate test set plus `gc_growth` passes, with `js_regressions` in both
compiler configurations (342 runs). The stratified Test262 sample (559
variants) and built-ins/Function, Math, Boolean, ArrayBuffer, DataView,
SharedArrayBuffer, TypedArrayConstructors, Reflect, String/prototype,
FinalizationRegistry, WeakMap, WeakRef and Object/{getOwnPropertyNames,
getOwnPropertyDescriptor, freeze, isFrozen} (8,597 variants), both in the
shipping configuration: no variant regressed against the trunk statuses.

## Allocation: what the profiles show

`FERROSCRIPT_CENSUS_SITES` over the Zoo drivers (setup plus the gate's
iterations), allocations by site:

| Workload | Allocations | Largest sites |
| --- | ---: | --- |
| crypto | 3.16 M | boxed numbers 97.5%; argument arrays of scalar calls 2% |
| navier-stokes | 2.82 M | boxed numbers 99.7% |
| raytrace | 2.28 M | boxed numbers 30%; `new`: Object, PropertyMap, values array and a `FunctionMetadata` 12% each; argument arrays (`fs_forward_apply`, `fs_scalar_fallback`) 23% |
| richards | 0.15 M | boxed numbers 91% |
| deltablue | 0.54 M | argument arrays 23% (`fs_scalar_fallback`, `arguments` objects, `Function.prototype.call`); `new` 34%; boxed numbers 8% |
| splay | 6.21 M | object literals (Object, PropertyMap, values array) 40%; strings 40% (`StaticString` for literals, String, bytes); arrays 13% |

Boxed numbers belong to the performance lane's boxed accumulators and
argument arrays to the call lane. Measured here for them and for later work:

- **Literal strings allocate at each evaluation.** `'String for key ' + tag`
  compiles to `i32.const 42520 i32.const 15 call $new_static_string` unless
  the literal is among the 512 the constant-string pool keeps
  (`src/constant_strings.rs`, chosen by static count across the whole module,
  so mostly the runtime's). Splay allocates 820,000 `StaticString`s (26 MB,
  13% of its allocations) this way. Lazily initialized globals for the
  remaining literals, or literal variants of the concatenation helpers, would
  remove them.
- **Each `new` allocates a `FunctionMetadata`** (32 B, 266,000 in raytrace)
  besides the object.
- **Objects are large.** 100,000 `{x, y}` objects hold 148 bytes each (Object
  32 + PropertyMap 48 + values array 32, plus array slots); a Map entry holds
  238 bytes (a six-property node object per entry, `src/collections.js`).
  These sizes are what every collection copies and what the heap must hold;
  a property map folded into the object, or an ordered hash table in Wasm
  arrays for Map and Set, would cut both several times. Both are object-model
  changes beyond this lane.
- **JSON.parse costs about 10,400 instructions per input byte** (350 M per
  parse of a 33.5 KB document) and a round trip allocates about 18 MB: the
  parser is JavaScript (`src/ecmascript/json.js`) reading the text one
  character string at a time. `JSON.stringify` costs about 2,300 instructions
  per output byte. A parser in the runtime would remove most of both.

## Remaining costs

- A collection still costs about 6.4 instructions per byte copied; memory
  latency on the old space dominates its time. Every collection copies the
  start-up set (0.23 to 0.28 MB): 835 builtin `Function`s and the properties
  that hold them, interned names and shapes. Creating builtin method objects
  on first access would need a lazy property value that every property reader
  understands.
- The copying heap needs twice the live set plus headroom: with growth 33% a
  heap that grew is about six times its live set at the moment of growth, and
  it never shrinks; only `reclaim_gc_heap_pages` returns its pages.
- The test262 profile, which the gate measures, keeps debug assertions and
  overflow checks in every crate, Wasmtime included, so its counts for
  host-side work (the collector, growth, host calls) differ from the release
  build's; the table above gives both.

## Object layout

The vendored `wasmtime-environ` gives copying-collector objects a 12-byte
header and 8-byte alignment instead of upstream's 16 and 16: a Number box,
String, Object or Property is 24 bytes instead of 32, live sets are 10-15%
smaller and allocation volume 8-25% smaller. Details, measurements and the
survey of the memory floor, the large peaks, Wasmtime's DRC collector and a
nursery are in docs/memory-gc-survey.md.

## Array copies of references

Wasmtime compiles `array.copy` between arrays of GC references as a loop
that reads and writes each element through the collector's barriers, about
8 instructions per element and 40 per copy on x86-64, because a collector
with barriers needs them (an upstream FIXME). The copying collector, the only
one Ferroscript builds, reads and writes references as plain 32-bit loads and
stores, and nothing in a copy can collect. The vendored translator
(`vendor/wasmtime-internal-cranelift`, `ferroscript.patch` and
`ferroscript-provenance.json` beside it) therefore copies references between
two GC arrays as `memmove` under the copying and null collectors: a constant
length takes the inline copy or the libcall as scalar arrays do; otherwise a
copy of up to four references keeps the loop (the libcall's fixed cost is
about 80 instructions) and a longer one calls `memmove` (0.3 instructions per
element). Bounds checks, the trap on out-of-bounds ranges and overlapping
copies are unchanged. A Wasm module copying an `anyref` array into another
and then onto itself shifted by one, per pair of copies:

| Length | 2 | 4 | 6 | 8 | 16 | 64 | 1,000 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| loop (before) | 98 | 130 | 162 | 195 | 323 | 1,090 | 16,067 |
| this patch | 108 | 140 | 157 | 155 | 153 | 172 | 561 |

Array methods that move elements with `array.copy` gain most. The Array
lane's per-method benchmark (instructions per operation, the same branch
with and without the patch, 4 MiB initial heap):

| Method | 10 elements | 1,000 | 100,000 |
| --- | ---: | ---: | ---: |
| `a.push(a.shift())` | 3,063 → 3,038 | 10,012 → 3,266 | 702,918 → 21,751 |
| `a.unshift(j); a.pop()` | 3,142 → 3,105 | 11,107 → 3,350 | 802,981 → 21,793 |
| `splice` out and back in | 6,591 → 6,599 | 14,093 → 6,906 | 765,644 → 34,520 |
| draining with `shift` | 2,351 → 2,343 | 5,514 → 2,152 | 352,181 → 11,603 |
| `slice` | 324 → 319 | 15.0 → 7.2 | 106 → 99 |

`push`, `filter` and `flatMap` gain 1% to 5%, `map` and `sort` are
unchanged. Spreading 1,000 elements into a call costs 4.9% fewer
instructions per element, rest parameters 6.0%, `[...a]` 3.9%. The Zoo and
the GC microbenchmarks at 8 MiB stay within 0.2% (json +0.16%).

