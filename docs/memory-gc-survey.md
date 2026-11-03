# Memory floor, peaks and collector options

Lane: perf-memory. Status: survey (phase 1) plus one implemented change, the
copying collector's smaller object layout. Measured on `test262/trunk`
`b14156e7`, release builds (`cargo build --release`) in this worktree,
cached runs (the unit's native code mapped from the CLI's cache), the
benchmark scripts assembled as `scripts/bench.py` does with their scoreboard
iteration counts. Peak RSS comes from `wait4`; `FERROSCRIPT_TIMINGS=1` and
`FERROSCRIPT_LOAD_TIMINGS=1` runs give the GC counters and the anonymous
memory after the top level. The host was loaded (load average 30-40), which
moves wall times and file-backed RSS, not instruction counts or anonymous
memory.

## The 23 MiB floor

An empty script peaks at 22-29 MiB; the spread is file-backed pages, which
depend on the page cache's state (an executable that was just written maps
more of itself). Resident pages of a running empty script, from
`/proc/PID/smaps` and `/proc/PID/pagemap` (anonymous 3.9 MiB, total 23.6):

| Mapping | Resident | Kind | Per process or per page |
| --- | ---: | --- | --- |
| CLI text | 6.8 MiB of 47 | clean, shared | process (Bowser: its own binary) |
| CLI `.rela.dyn` (65,000 relative relocations, 1.5 MB) and `.rodata` | 2.8 MiB | clean | process |
| CLI `.data.rel.ro` after relocation | 1.1 MiB | private dirty | process |
| runtime native code (`.cwasm`): text | 4.6 MiB of 7.9 | clean, shared | process |
| runtime native code: read-only data | 2.8 MiB of 3.5 | clean, shared | process |
| libc, libm, libgcc, ld.so | 2.2 MiB | clean, shared | process |
| malloc arenas (Wasmtime engine, module metadata, store, instance) | 1.9 MiB | anonymous | mostly process |
| GC heap | 0.44 MiB of 4 | anonymous | page |
| linear memory (copy-on-write image of the runtime's data) | 0.38 MiB, 68 KiB of it dirty | file mapping, private | page |
| thread stacks | 0.25 MiB | anonymous | page (Bowser: per thread) |

Most of the resident text is fault-around, not code that runs: the kernel
maps the whole 64 KiB window around each fault from the page cache, so
symbols that never run in a cached visit (`boa_parser`, Cranelift's Pulley
backend, `generate_simulated_dwarf`) are resident beside those that do.
`MADV_RANDOM` does not disable fault-around (docs/memory.md measured no
change). Only the anonymous rows are memory a page costs.

**Per page.** `FERROSCRIPT_LOAD_PAGES=51` keeps 51 stores with the runtime
and an empty unit alive in one process: each page adds 0.70 MiB of anonymous
memory (0.44 MiB GC heap: the runtime's start-up allocations, 0.28 MB of it
live; 68 KiB of linear memory; the rest instance, tables of 2,877 elements,
store and Wasmtime bookkeeping) and 0.3 MiB of file-backed RSS that is the
same physical pages of the linear memory's image mapped again. A realm in an
existing store costs about 0.3 MB of GC heap (docs/realms.md). Bowser shares
the engine, the runtime's native code and its binary per process; per page it
pays the anonymous 0.7 MiB plus whatever the page allocates, with its 1 MiB
initial GC heap and the 200%/512 MiB policy it configures.

What would move the floor, by size:

- CLI only: `-z pack-relative-relocs` (RELR) would shrink `.rela.dyn` from
  1.5 MB to a few KB (the 65,000 relocations are all relative); it needs glibc
  2.36 or later at run time. Linking without PIE would also make the 1.1 MiB
  of `.data.rel.ro` clean, at the cost of ASLR for the binary. Not done here.
- Runtime code placement: grouping the functions that run at start-up
  (installers, preludes' top levels) would let fault-around map fewer
  unrelated pages of the 7.9 MiB text; per process, clean pages.
- Per page: the runtime's start-up heap (lazy built-ins or a snapshot of an
  initialized store) and the object layout below (0.44 to 0.38 MiB).

## Where the large peaks are

Cached runs (`FERROSCRIPT_TIMINGS` resets the kernel's peak counter, so the
peak column is from separate plain runs). "Heap" is the GC heap's capacity,
all resident at exit except where noted; "live" is the largest
post-collection occupancy:

| Workload | Peak MiB | Anonymous at end | GC heap | Peak live | Heap / live | Collections | Copied MB | GC ms (max pause) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| zoo-splay | 690 | 671 | 667 | 110 | 6.1 | 13 | 720 | 745 (178) |
| octane-zlib | 342-385 | 39 | 4 | 0.4 | | 5,145 | 2,317 | 953 (0.6) |
| tooling-esprima | 260 | 237 | 232 | 49 | 4.7 | 14 | 252 | 201 (57) |
| tooling-babel-parser | 247 | 223 | 216 | 41 | 5.2 | 14 | 240 | 199 (46) |
| tooling-acorn | 214 | 192 | 240 (185 resident) | 40 | 6.0 | 13 | 183 | 152 (63) |
| octane-typescript | 202 | 172 | 339 (162 resident) | 56 | 6.1 | 12 | 200 | 132 (43) |
| app-json | 138 | 118 | 115 | 27 | 4.3 | 115 | 1,504 | 546 (32) |
| tooling-uglify | 118 | 61 | 27 | 6 | 4.4 | 25 | 124 | 65 (5) |
| tooling-csso | 111 | 86 | 80 | 16 | 5.0 | 19 | 174 | 105 (14) |

- Every large peak except zlib is the copying heap: two semi-spaces, each
  grown to three times the live set at its last growth (the kept 300%
  policy), so 4.3 to 6.1 times the peak live set. Non-heap anonymous memory
  is 3-10 MiB (34 for uglify and zlib, which compile dynamic code at run
  time).
- The live sets themselves are large: app-json's 27 MB live set alone is
  QuickJS-NG's whole peak for the workload (28 MiB). Objects take three
  allocations (Object, PropertyMap, values array, about 100-150 bytes for a
  small object) and every Number above 255 is a 32-byte box.
- octane-zlib's peak is the in-process compile of its `eval` unit
  (docs/memory.md); its GC heap stays at 4 MiB.
- Fragmentation is not a factor: a copying heap compacts at every
  collection; the waste is the reserve semi-space and the growth headroom.

## Wasmtime's DRC collector

Wasmtime 50's deferred reference counting collector is in the vendored
crate. It runs Ferroscript's output unchanged (an experiment enabling the
`gc-drc` feature and `Config::collector(DeferredReferenceCounting)` behind an
environment variable, not kept): every workload below returned the same
digest. But its source says it "does not have a tracing cycle collector, and
therefore cannot collect cycles", and JavaScript heaps are full of cycles
(constructors and prototypes, closures and their scopes, Map entry chains,
DeltaBlue's constraint graph), so cyclic garbage leaks until the store is
dropped. Its allocation is a host call into a free list rather than an inline
bump, and every reference store maintains reference counts.

Same binary, copying against DRC (peak RSS MiB, wall seconds on the loaded
host, user-space instructions of the whole run, collector milliseconds and
longest pause):

| Workload | Peak copying / DRC | Wall s | Instructions G | GC ms | Max pause ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| zoo-richards | 27 / 36 | 0.6 / 1.4 | 14.2 / 26.3 (1.85x) | 5 / 236 | 0.4 / 13.6 |
| zoo-deltablue | 28 / 97 (leak) | 0.8 / 2.5 | 16.8 / 40.2 (2.39x) | 12 / 1,038 | 0.5 / 9.8 |
| zoo-crypto | 28 / 36 | 0.5 / 2.9 | 9.0 / 35.5 (3.95x) | 28 / 1,698 | 0.5 / 14.0 |
| zoo-raytrace | 28 / 31 | 0.9 / 6.5 | 14.9 / 72.1 (4.85x) | 40 / 3,764 | 0.4 / 15.3 |
| zoo-navier-stokes | 30 / 30 | 0.5 / 2.5 | 11.9 / 50.1 (4.2x) | 29 / 1,609 | 0.6 / 14.0 |
| zoo-splay | 690 / 366 | 2.0 / 13.4 | 18.7 / 116.8 (6.25x) | 745 / 10,302 | 178 / 1,637 |
| app-json | 138 / 116 | 5.3 / 40.9 | | 546 / 26,467 | 32 / 54 |
| app-generators | 38 / 227 (leak) | 3.8 / 45.3 | | 385 / 32,834 | 0.8 / 234 |
| app-templating | 36 / 130 (leak) | 1.9 / 15.7 | | 150 / 10,237 | 1.3 / 47 |
| octane-box2d | 39 / 66 | 1.2 / 12.5 | | 104 / 7,782 | 1.5 / 16 |
| tooling-esprima | 260 / 152 | 1.4 / 8.4 | | 201 / 6,864 | 57 / 653 |
| tooling-babel-parser | 247 / 313 | 1.2 / 10.3 | | 199 / 6,821 | 46 / 179 |
| tooling-acorn | 214 / 431 (leak) | 1.2 / 9.6 | | 152 / 6,446 | 63 / 133 |
| octane-typescript | 201 / 193 | 1.3 / 11.7 | | 132 / 6,790 | 43 / 56 |
| tooling-csso | 111 / 196 | 1.2 / 11.7 | | 105 / 5,819 | 14 / 36 |
| tooling-uglify | 118 / 151 | 1.7 / 6.5 | | 65 / 3,671 | 5 / 42 |
| YouTube page, cached visit | 115-123 / 156 | | 0.49 / 0.95 (1.92x) | | |

DRC collects tens of thousands of times (splay 27,957 collections against
13), spends 50-80% of each run in the collector and pauses longer. It lowers
the peak only where the copying heap's reserve dominates and little cyclic
garbage is made (splay, esprima, app-json, typescript). It is not a usable
collector for JavaScript as it stands; making it one needs a cycle collector
(a backup trace), inline allocation and cheaper barriers, which is more work
than the alternatives below.

## A nursery: what the allocation profile says

An experiment (not kept) counted, at every collection, the bytes copied from
objects that had already survived a collection ("old") and, for objects
allocated since, the bytes copied by age (bytes allocated after them). Old
bytes are what a generational collector would not copy again; the survival
of young objects within the last N bytes estimates a nursery of N bytes.
"Generational / current" estimates the bytes a nursery of 1 MiB would copy
(its survivors copied once on promotion, plus major collections of an old
space that fills `survival` times as fast) against what the copying collector
copies now:

| Workload | Allocated MB | Copied MB | Old share of copying | Young survival, 1 MiB | Generational / current |
| --- | ---: | ---: | ---: | ---: | ---: |
| zoo-crypto | 225 | 50 | 99% | 0.1% | 0.00 |
| zoo-raytrace | 502 | 105 | 99% | 0.3% | 0.01 |
| zoo-navier-stokes | 489 | 239 | 99% | 0.5% | 0.02 |
| zoo-richards | 44 | 8 | 95% | 0.4% | 0.02 |
| app-generators | 5,729 | 1,620 | 97% | 1.4% | 0.07 |
| app-templating | 1,250 | 777 | 92% | 4.2% | 0.11 |
| octane-box2d | 622 | 325 | 91% | 6.1% | 0.18 |
| tooling-uglify | 166 | 124 | 93% | 8.6% | 0.20 |
| zoo-deltablue | 114 | 25 | 88% | 3.7% | 0.21 |
| tooling-csso | 312 | 174 | 82% | 14.5% | 0.41 |
| app-json | 4,077 | 1,504 | 66% | 11.2% | 0.41 |
| octane-typescript | 185 | 200 | 70% | 32% | 0.62 |
| app-vdom | 498 | 169 | 41% | 28% | 1.09 |
| tooling-esprima | 481 | 252 | 56% | 38% | 1.10 |
| tooling-babel-parser | 415 | 240 | 58% | 41% | 1.13 |
| tooling-acorn | 416 | 183 | 53% | 46% | 1.52 |
| zoo-splay | 910 | 720 | 41% | 78% | 1.77 |

- For the Zoo programs, the application workloads and box2d, 88-99% of the
  copying re-copies objects that survived before, mostly the runtime's
  start-up set and long-lived data; a 1 MiB nursery would remove 80-100% of
  it. That is app-json's 10% and app-generators' 8% of cycles in
  `collect_increment`, and it would let small programs run in a smaller heap
  without the extra collections docs/gc-heap.md measured at 2 MiB.
- The parsers keep 40-50% of what they allocate (the AST), and splay 78%
  (its tree is medium-lived by design): a nursery promotes and copies those
  objects twice and saves nothing there; their peaks need a cheaper old space
  instead.
- Every major collection still copies the whole live set (splay's 178 ms
  pause stays); minor pauses would be about the survivors of 1 MiB.
- Cost: Wasmtime's copying collector has no write barrier. A nursery needs
  one in the vendored Cranelift translator for every reference store into a
  GC object (a card mark or remembered-set check, a few instructions per
  `struct.set`/`array.set` of a reference), a remembered set scanned at minor
  collections, promotion, and an old space. Estimate: several weeks in
  `vendor/wasmtime` and `vendor/wasmtime-internal-cranelift`.

## Allocation sites

`host::gc_census_probe` with `FERROSCRIPT_CENSUS_SITES=1` (it now links the
RegExp and other engines into the instrumented module, so programs that use
RegExp run), whole modules, three iterations plus setup and `check`:

| Workload | Allocations | Largest |
| --- | ---: | --- |
| app-json | 16.7 M | argument arrays 35% (`fs_scalar_fallback` 3.25 M, `Function_call` 1.66 M, JSON prelude callbacks 0.8 M: the replacer and reviver run in `src/ecmascript/json.js` and are called with a fresh `JSArgs`); strings 26% (`fs_string_wrap` 2.1 M, `StringBytes` 1.9 M); object literals 12% (Object, PropertyMap, values array); Number boxes 9% |
| app-generators | 9.5 M | closures and scopes 17% (`new_function` 1.0 M, `new_scope` 0.6 M); generator results 9% (`return_custom_generator_result` and `_callback`, 0.83 M); generator frames (a state struct and a `StackArray` per resumption point) 20%; objects 18%; boxes 8% |
| app-templating | 10.5 M | Number boxes 37% (3.85 M: `Math.imul`, `^` and the scalar `mix`/`hashString` returns of the digest loop each box); argument arrays 8%; strings and RegExp builders 8% |
| tooling-esprima | 21.6 M | Number boxes 26% (5.5 M; 3.3 M of them the untimed `check` digest's `h ^= c; h = Math.imul(h, p)`); object literals 23%; `fs_scalar_fallback` arguments 6.5%; strings 9% |
| tooling-acorn | 14.2 M | Number boxes 30%; arguments 10.5%; objects 16% |
| tooling-babel-parser | 23.6 M | Number boxes 37% (`Array.length` reads above 255 on the property-miss path box too: 210 K); objects 11%; arguments 4% |

Avoidable, by owner:

- **Number boxes** (numbers lane): results of `Math.imul`, bitwise operators
  and scalar functions that are passed to a built-in or returned are boxed;
  an intrinsic `Math.imul` (guarded on the original built-in) and a numeric
  return entry (docs/boxed-numbers.md, "What is left") would remove most of
  the 26-37% in the parsers and templating. `fs_read_named_property_miss`
  boxes an Array's `length` on every miss-path read.
- **Argument arrays** (calls lane): `fs_scalar_fallback` allocates a
  `JSArgs` for every scalar call to a callee that needs one, and the JSON
  prelude calls replacers and revivers through `Function.prototype.call`.
- **Object literals**: three allocations per object; folding the property
  map into the object is an object-model change.
- **Generators**: one result object and one frame state plus `StackArray` per
  resumption.

## Implemented: a smaller object layout in the copying collector

Upstream's copying collector gives every object a 16-byte header (the 8-byte
`VMGcHeader` plus a 4-byte `object_size` and 4 bytes of padding) and rounds
every object to 16 bytes. Ferroscript's heaps are almost all small objects:
a Number box, String, Object or Property was 20-28 bytes of data in 32. The
vendored `wasmtime-environ` (new, `vendor/wasmtime-environ`, with its patch
and provenance) now uses a 12-byte header (the padding becomes the first
field, the array length or the forwarding reference) and 8-byte alignment.
Those objects are 24 bytes; arrays save 4-12 bytes each; Function and
PropertyMap (48) are unchanged.

- `vendor/wasmtime`'s copying collector writes the header's fields rather
  than the whole Rust struct, reads and writes array lengths at
  `ARRAY_LENGTH_OFFSET`, sizes the externref's forwarding slot from
  `FORWARDING_REF_OFFSET` (correct with either layout, so a build that does
  not patch `wasmtime-environ` keeps upstream's layout consistently), and
  copies small objects in 16-byte chunks plus an 8-byte tail.
- Compiled code embeds the layout. Serialized artifacts now carry engine
  section version 1 when the copying layout is not upstream's, so a module
  compiled with the other layout is rejected instead of misread.
- Field alignment within objects is unchanged (8 bytes for `f64`/`i64`);
  `v128` fields, which Ferroscript does not use, could be 8-aligned in
  memory, and GC heap accesses are not marked aligned.
- **Bowser** must add `wasmtime-environ` to its `[patch.crates-io]` (from the
  same repository) to get the smaller layout; without it, it keeps
  upstream's layout and stays correct.

Measured, release builds, base `b14156e7` against this branch:

| Workload | Peak live MB | GC heap MiB | Allocated MB | Copied MB | Collections |
| --- | ---: | ---: | ---: | ---: | ---: |
| empty script (per page) | 0.44 → 0.38 resident | 4 | | | |
| zoo-splay | 110.0 → 96.3 (-12%) | 667 → 584 (-12%) | 910 → 836 | 720 → 648 | 13 → 13 |
| tooling-esprima | 48.9 → 41.7 (-15%) | 232 → 235 | 481 → 388 | 252 → 224 | 14 → 13 |
| tooling-babel-parser | 41.4 → 36.1 (-13%) | 216 → 219 | 415 → 351 | 240 → 200 | 14 → 13 |
| tooling-acorn | 39.9 → 35.7 (-11%) | 240 → 172 (-29%) | 416 → 318 | 183 → 191 | 13 → 12 |
| octane-typescript | 56.0 → 49.0 (-13%) | 339 → 297 (-12%) | 185 → 191 | 200 → 200 | 12 → 12 |
| app-json | 26.7 → 24.0 (-10%) | 115 → 144 (+26%) | 4,077 → 3,597 | 1,504 → 895 | 115 → 83 |
| tooling-csso | 15.8 → 14.2 | 80 → 72 | 312 → 263 | 174 → 145 | 19 → 18 |
| octane-box2d | 2.5 → 2.2 | 12.2 → 13.0 | 622 → 475 | 325 → 189 | 161 → 107 |
| zoo-crypto | 0.4 → 0.3 | 4 | 225 → 170 | 50 → 31 | 131 → 96 |
| octane-zlib | 0.4 | 4 | 8,474 → 6,356 | 2,317 → 1,471 | 5,145 → 3,732 |

Live sets shrink 10-15% and allocated bytes 8-25%, so heaps that stay at
their initial size collect 10-35% less often and copy less. Grown heaps
follow their live set (splay -83 MiB, acorn -69, typescript -42), except
where the collections now fall at other points of the program and the last
growth meets a larger live set: app-json's heap ends 29 MiB larger (with 28%
fewer collections and 40% less copying), box2d's 0.8 MiB. Those steps come
from the growth policy, which sizes the heap from the last collection's live
set; they are not a change in what is live.

Instructions (whole runs, user space): zoo-splay +0.16%, app-json -2.6%,
babel-parser -0.5%, esprima +0.1%. `bench/gc/run.py` (N iterations minus
zero, which moves in steps of one collection): at 8 MiB every Zoo driver
within -0.2% to -0.8%, the microbenchmarks -0.2% to -2.5%, except
object_arrays +9.3% (same 32 collections, in a 4% smaller heap, at points
with more of the previous round alive; whole run +8.7%) and tree +12% (one
setup collection moved into the measured iterations; the whole run is
+0.2%). At 4 MiB: splay's measured iterations take one more collection of
its live set (+33%, its whole run +0.16%), tree's heap 777 → 656 MiB,
object_arrays' 60 → 34 MiB.

## Options that need a decision

1. **Collector: keep the copying collector.** DRC is 1.85-6.25x the
   instructions on the Zoo, 1.92x on the YouTube visit, leaks cyclic garbage
   (deltablue 97 MiB, app-generators 227 MiB against 28 and 38) and pauses
   longer; making it usable is larger than the alternatives.
2. **A nursery in the copying collector** (estimated above): removes 80-100%
   of collection work for the Zoo, application and box2d workloads and makes
   small heaps cheap; does nothing for the parsers' and splay's peaks. Needs a
   write barrier in compiled code (a few instructions per reference store,
   to be measured; for comparison, collection takes 28 of crypto's 468 ms and
   546 of app-json's 5,000 ms today) and several weeks of collector work.
3. **A non-moving or compacting old space** (mark-sweep with size classes,
   or mark-compact) under the nursery: the large peaks are 4.3-6.1 times the
   live set because of the copy reserve and 300% growth; a mark-compact old
   space needs no reserve semi-space (about 2-3 times the live set at the same
   growth target: splay about 300 MiB instead of 584). Largest effort; it
   goes with option 2.
4. **Policy, without new collector work:** growth from a fresh live set (a
   collection before each growth, a handful per run) would remove steps like
   app-json's; a lower large-heap ratio stays the user's earlier decision.
5. **Floor:** RELR packing for the CLI (-1.5 MiB file-backed, glibc 2.36+),
   start-up code placement in the runtime module, and a lazy or snapshotted
   start-up heap (per page and realm).
