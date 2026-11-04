# Resident memory

Lane: memory. Status: the breakdown below; large ArrayBuffers moved out of
the GC heap (implemented); the rest are measurements and recommendations.
Measured on trunk `a1c42d1f`, release builds (`cargo build --release`), warm
native-code caches.

## Measuring

`bench/memory/run.py` runs each script once to fill a private native-code
cache, writes the page cache back (`sync`: a cache file written moments
earlier is still dirty in the page cache, and smaps then reports its mapped
pages as private dirty), and runs it again measured, with
`FERROSCRIPT_LOAD_TIMINGS=1` under `perf stat`:

```sh
bench/memory/run.py --ferro target/release/ferroscript [--ferro OTHER] SCRIPT.js ...
```

It reports the process's peak RSS (wait4), its anonymous and file-backed
resident memory after the top level, the GC heap's capacity and resident
bytes, the linear memories' resident bytes, the remaining anonymous memory
and the run's user-space instructions. The load timings now print the GC heap
and each instance's linear memory with their resident bytes (smaps of their
mappings). The scripts are the benchmark suite's (`scripts/bench.py`'s
`assemble`, the workloads' own iteration counts).

The scoreboard (`bench/RESULTS.md`, `3662c9d`) measured `ferroscript run` of
a unit that the CLI compiled with Wasmtime in every run: its 40 MiB empty
script, 144 MiB box2d and 1.3 GB YouTube page were mostly compilation.
Trunk now keeps every `.wasm` program's native code in the cache, and these
are the cached runs.

## The floor

The empty script, cached: 21-24 MiB peak RSS, of which 3.7 MiB anonymous and
17-20 MiB file-backed (the file-backed share moves with the page cache's
state between runs). From `/proc/PID/smaps` of a running trivial script:

| Mapping | Resident | Kind |
| --- | ---: | --- |
| the CLI binary's text | 5.6 MiB | file, clean (shared) |
| the CLI binary's read-only data | 3.7 MiB | file; 1.2 MiB dirty (relocated `.data.rel.ro`) |
| the runtime's native code (cache file) | 5.8 MiB text, 1.1 MiB read-only, 0.3 MiB data | file, clean (shared) |
| libc, libm, libgcc, ld.so | 1.6 MiB | file, shared |
| anonymous | 3.7 MiB | private |

The anonymous 3.7 MiB: the GC heap 0.45 MiB resident of its 2 MiB, the
runtime's and the program's linear memory 0.58 MiB, and 2.7 MiB of the
process's heap (Wasmtime's engine and the runtime module's metadata, the
instance, the CLI). Mapped native code is already read-only and shared:
`deserialize_open_file` maps the cache file copy-on-write and nothing writes
it, so its pages are clean page-cache pages, shared between processes and
reclaimable. `MADV_RANDOM` on the mapping (no fault-around or readahead)
left the file-backed RSS unchanged (21.7 against 21.8 MiB), so the resident
code is code that runs; the runtime's start-up runs the preludes' top level
(`module_start` alone is 382 KB of machine code) and the builtins' install.

jemalloc is not retaining memory: `narenas:1`, `background_thread:false`,
`dirty_decay_ms:0,muzzy_decay_ms:0` and `tcache:false` left the anonymous
memory after the run unchanged (3.6, 24.1 and 19.9 MiB for the empty script,
box2d and YouTube).

The YouTube page (`page-youtube-base`, cached): 59-68 MiB peak, 19.8 MiB
anonymous, 40-48 MiB file-backed (the 93.5 MB of native code is mapped and
only the pages that ran are resident: 9.3 MiB of the unit's text, 5.9 MiB of
its read-only data). The anonymous memory by load phase:

| Phase | Anonymous after it |
| --- | ---: |
| engine created (the CLI has read the 2.6 MB script, kept for `Function.prototype.toString`) | 4.2 MiB |
| unit's native code mapped (Wasmtime's per-function metadata for 15,000 functions) | 9.0 MiB |
| runtime's native code mapped | 10.3 MiB |
| instantiated (35,129 table elements and their function references) | 12.2 MiB |
| top level run (GC heap 5.4 MiB resident of 15.1 MiB, linear memory 1.2 MiB) | 19.8 MiB |

## Large ArrayBuffers: the zlib outlier

Octane zlib (Emscripten) allocates its heap as one `new ArrayBuffer(134217728)`.
An ArrayBuffer's bytes were a GC array: the allocation zero-filled all
128 MiB, so the whole buffer was resident at once, and the copying collector
copied it at every collection and kept twice its size in semi-spaces plus
growth headroom: a 778 MiB GC heap for a 135 MB live set. QuickJS needs
6 MiB, because it only touches the pages zlib writes.

A fixed-length buffer of 256 KiB or more now keeps its data in the runtime's
linear memory (`LinearBytes`, docs/typedarray-storage.md):

- **Allocation.** A run of whole 64 KiB pages, first fit from a free list or
  new pages from `memory.grow`. New pages are zero and stay unresident until
  written. A reused run is zeroed unless it is clean (below). Allocation
  falls back to a GC array once memory would pass 2 GiB (addresses then stay
  positive `i32`s).
- **Freeing.** Each `LinearBytes` holds a sentinel (`ferroscript:weak`
  `sentinel`, kind -1, id = first page × 2^17 + pages). When the collector
  finds it dead the host queues the id; the next large allocation pops the
  ids (`pop_cell(-1)`) and returns the runs to the list, sorted and merged
  with free neighbours (a free run's first two words are its page count and
  the next run). The collector does not know about linear memory, so after
  64 MiB of large buffers the allocator asks for a collection before it grows
  memory again.
- **Access.** The storage helpers, the element paths, DataView,
  `ArrayBuffer.prototype.slice`, `transfer`, `fill` and `copyWithin` use
  memory loads and stores; two linear storages copy with `memory.copy`.
  base64/hex and shared-memory copies convert the buffer to bytes, as for
  wide storage. Resizable buffers stay GC arrays.

| octane-zlib | Trunk | This branch |
| --- | ---: | ---: |
| peak RSS | 881.3 MiB | 341.8 MiB |
| anonymous after the run | 813.7 MiB | 34.3 MiB |
| GC heap capacity / resident | 778 / 778 MiB | 2 / 2 MiB |
| instructions | 366.1 G | 359.8 G (-1.7%) |

What is left of zlib's peak is the compile of its run-time `eval` units: the
Ferroscript compiler's passes reach 178 MiB on that 200 KB of Emscripten
code, then Wasmtime compiles the unit. Dynamic units are not cached across
stores (their code embeds the store's name offsets, docs/runtime-split.md).

Element access over linear storage, benchmarks/typedarray (test262 profile,
against trunk): the programs as they are (4,096-element arrays, GC storage)
f64 -1.3%, gather -0.9%, i32 0.0%, u8 -0.2%, navier +1.4%, stencil +2.3%,
image +1.9%; the same programs over 256 KiB to 1 MiB arrays (linear) f64
+3.5%, i32 +2.6%, image +4.7%, u8 0.0%. A fixed-length buffer's byte length
is now its record's `max_byte_length` (every record is built so), which
removed a storage type dispatch from every `length`.

Freed runs leave the resident set: when the runtime pops a dead buffer's id
(`pop_cell(-1)`), Ferroscript's host discards the run's pages
(`madvise(MADV_DONTNEED)`, Linux) and adds 2^40 to the id it returns. The
run then reads as zero, so the free list marks it clean (bit 30 of its page
count clear) and reusing it writes only the two words of its list entry
instead of zeroing the buffer; merging with a dirty neighbour makes the
whole run dirty. A host without the discard returns the plain id, and its
runs stay resident until reused. Measured on a cached run that writes every
page of a 256 MiB buffer, drops it, collects and allocates 1 MiB and 64 MiB
buffers (the 64 MiB one reuses the run and reads as zero): anonymous memory
after the run 454.6 MiB before, 31.8 MiB with the discard; the run phase
142 ms before and 176 ms with it (the `madvise` of 256 MiB and the page
faults of the reused 64 MiB, which the zeroing used to touch anyway).

## Script text

`run` reads a script to look its native code up in the cache, and the
registry behind `Function.prototype.toString` (src/script_sources.rs) used to
keep a second copy. The CLI now hands the text it read to the registry
(`script_sources::register_owned`) and runs from that one copy, for single
scripts and for a page's scripts; `register` recognizes the registered text
by its address and skips hashing it again. On the cached YouTube page
(2.6 MB of script) anonymous memory after the top level falls from 20.5 to
17.9 MiB.

## The other outliers, cached

Release builds, `bench/memory/run.py` (peak / anonymous after the run, MiB);
the scoreboard's peak at `3662c9d`, which compiled every unit in the run, for
reference:

| Workload | Scoreboard peak | Trunk `a1c42d1f` | This branch | Where the anonymous memory is |
| --- | ---: | ---: | ---: | --- |
| empty script | 40 | 23.2 / 3.7 | 21.2 / 3.7 | above |
| zoo-crypto | 65.5 | 27.9 / 5.5 | 23.6 / 5.5 | GC heap 2 MiB (full), 0.6 linear, 2.9 other |
| zoo-navier-stokes | | 41.6 / 19.9 | 37.6 / 19.9 | GC heap 16.5 MiB |
| octane-box2d | 143.9 | 47.4 / 23.0 | 43.8 / 23.0 | GC heap 18.9 MiB for a live set peaking at 3.6 MB |
| page-youtube-base | 1,289 | 65.7 / 19.8 | 59.2 / 19.8 | above |
| zoo-splay | 552 | 692.2 / 670.3 | 688.0 / 670.3 | GC heap 667 MiB for a 115 MB live set |
| octane-zlib | 607 | 881.3 / 813.7 | 341.8 / 34.3 | above |

(The file-backed share differs by a few MiB between the two columns with the
page cache's state; the anonymous memory is what each build changes.)

YouTube's 1.3 GB was the compile: the uncached run peaks at 1,064 MiB here.

### The GC heap of large live sets

Since this section was written the default collector is the generational one
(docs/gc-generational.md), which has no copy reserve: with the same policy its
heap is three times the live set instead of six (splay 256 MiB against 513,
esprima 105 against 209, typescript 69 against 263 on trunk `07f64d67`), and
`GcHeapPolicy`'s ratios apply to the live set itself rather than to both
semi-spaces. The measurements below are the copying collector's
(`FERROSCRIPT_GC=copying`).

Splay and box2d hold their memory in the copying collector's heap: both
semi-spaces end up touched, so the heap's capacity is resident. Each
semi-space grows to three times the last live set
(`GC_HEAP_GROWTH_TARGET_PERCENT`, 33), which makes splay's heap six times its
115 MB live set. A live-set policy can size it more tightly for large live
sets: `GcHeapPolicy` with `configure_gc_heap_policy`
(`Store::set_gc_heap_live_policy` in the vendored Wasmtime). Each semi-space
grows to a ratio of the live set L that is `small_ratio_percent` up to
`small_live_bytes`, `large_ratio_percent` from `large_live_bytes`, and in
between falls linearly in log(L); the heap collects instead of growing while
each semi-space keeps half of that headroom after the allocation, grows by
at least a quarter, and an embedder can cap it (`max_capacity_bytes`,
collecting at the cap; the store's resource limiter still applies).

**Decision: Ferroscript's stores keep three times the live set at every
size** (`configure_gc_heap`, unchanged from trunk; `GcHeapPolicy::default()`
is the same 300% throughout). The user weighed the sweeps below: 150% for
large heaps halves splay's heap for 30% to 43% more instructions, and the
balanced 200% (300% up to 4 MiB live, 200% from 64 MiB) cuts splay's peak by
a third for 11% more instructions in its whole run and +35% in the gate's
measured iterations on the current trunk. They chose no collection cost:
large heaps stay at six times their live set, and an embedder that prefers
memory sets a lower `large_ratio_percent` or a cap.

The sweeps (vendored policy driven by an environment knob, test262
profile), first on trunk `066a0455`. At the CLI's start (then 2 MiB), whole cached runs, peak
RSS MiB / instructions G:

| Policy (semi-space ratio) | **33% target (kept)** | 300% ≤ 4 MiB → 200% ≥ 64 MiB | 300% ≤ 4 → 150% ≥ 64 | 300% ≤ 8 → 175% ≥ 128 | 300% ≤ 8 → 150% ≥ 128 |
| --- | ---: | ---: | ---: | ---: | ---: |
| zoo-splay | **691 / 27.30** | 431 / 31.80 | 343 / 39.03 | 423 / 32.06 | 360 / 35.47 |
| bench/gc tree | **535 / 12.81** | 473 / 14.83 | 364 / 20.78 | 428 / 15.81 | 377 / 19.06 |
| bench/gc object_arrays | **83 / 13.95** | 51 / 18.70 | 54 / 18.59 | 66 / 14.74 | 66 / 14.74 |
| octane-box2d | **47 / 54.12** | 46 / 54.32 | 49 / 54.32 | 46 / 54.32 | 46 / 54.32 |
| zoo-navier-stokes | **40 / 17.99** | 41 / 18.03 | 44 / 18.03 | 41 / 18.03 | 41 / 18.03 |
| zoo-crypto | **27 / 17.99** | 26 / 17.99 | 30 / 17.99 | 27 / 17.99 | 27 / 17.99 |

At the performance gate's 8 MiB start (`bench/gc/run.py --zoo`, measured
iterations, instructions M / heap MiB), every other Zoo workload and
microbenchmark is unchanged because its heap never grows:

| Policy | **33% target (kept)** | 300% ≤ 4 → 200% ≥ 64 | 300% ≤ 4 → 150% ≥ 64 | 300% ≤ 8 → 150% ≥ 128 |
| --- | ---: | ---: | ---: | ---: |
| splay | **1,854 / 516** | 1,853 / 440 | 2,562 / 329 | 2,561-3,270 / 348 |
| tree | **7,288 / 675** | 10,841 / 513 | 16,171 / 385 | 16,171 / 385 |
| object_arrays | **13,695 / 44** | 15,029 / 40 | 14,763 / 39 | 13,649 / 43 |

Splay's measured iterations move in steps of one collection of its live set
(about 700 M instructions), depending on where the collections fall; its
whole run is the steadier number. The 150% columns halve splay's resident
heap for 30% to 43% more instructions in its whole run; the 200% column
saves 38% for 16%, and leaves small and medium live sets (box2d,
navier-stokes, the rest of the Zoo) as they were.

On trunk `2050e48f`, the same knob, at the CLI's new 4 MiB start (peak RSS
MiB / instructions G) and at the gate's 8 MiB (measured iterations,
instructions M / heap MiB):

| Policy | **33% target (kept)** | 300% ≤ 4 → 200% ≥ 64 | 300% ≤ 8 → 200% ≥ 128 | 300% ≤ 8 → 250% ≥ 128 | 300% ≤ 16 → 200% ≥ 256 |
| --- | ---: | ---: | ---: | ---: | ---: |
| zoo-splay, CLI | **690.5 / 27.31** | 464.2 / 30.29 | 443.7 / 30.60 | 581.7 / 28.65 | 530.5 / 28.68 |
| tree, CLI | **704.4 / 11.26** | 389.0 / 17.34 | 484.6 / 14.45 | 590.6 / 12.84 | 541.0 / 12.87 |
| object_arrays, CLI | **84.7 / 4.63** | 73.2 / 4.82 | 80.9 / 4.87 | 82.5 / 4.92 | 81.8 / 4.95 |
| octane-box2d, CLI | **40.7 / 38.98** | 42.4 / 38.55 | 42.8 / 38.55 | 43.2 / 38.55 | 42.7 / 38.55 |
| splay, gate | **1,829 / 517** | 2,538 / 440 | 3,246 / 451 | 2,538 / 392 | 2,538 / 374 |
| tree, gate | **7,363 / 675** | 10,917 / 513 | 10,028 / 513 | 10,028 / 490 | 10,917 / 459 |
| object_arrays, gate | **4,473 / 37** | 5,299 / 34 | 4,691 / 58 | 4,735 / 59 | 4,402 / 60 |

No tested policy below the old heap size keeps splay's gate count flat on
this trunk: every one moves at least one collection (about 700 M) into the
iterations, which the release gate reported as splay.instructions +34.9%
for the 200% policy. `GcHeapPolicy::default()` (300% throughout) differs
from the kept growth target only in rounding (six times the live set
against 6.06): splay's and tree's gate counts are identical with it, while
object_arrays' collections fall elsewhere (CLI +7% instructions), which is
why the stores keep the growth target itself.

Discarding the idle semi-space after every collection (an experiment, not
kept) cut peaks further at no user-space instruction cost (splay 691 to
468 MiB, tree 535 to 391, object_arrays 83 to 62), but the kernel then
zero-fills every page of the next allocation: 2.5 to 25 times as many page
faults and 27% (splay), 56% (tree) and 100% (object_arrays) more CPU time.
Discarding at idle (`reclaim_gc_heap_pages`, which `serve` does) remains the
way to return those pages.

### Initial GC heap

Pages are committed as they are touched, so the initial heap only costs
memory once a program fills its first semi-space. Cached runs with the
policy above, 2 against 4 MiB (peak RSS / anonymous after the run MiB,
instructions G):

| Script | 2 MiB | 4 MiB |
| --- | ---: | ---: |
| empty | 26.8 / 4.3, 0.061 | 27.1 / 4.3, 0.061 |
| zoo-crypto | 28.4 / 6.1, 17.99 | 31.1 / 8.1, 16.29 (-9.4%) |
| zoo-raytrace | 28.0 / 6.0, 25.84 | 30.9 / 8.1, 24.51 (-5.1%) |
| zoo-deltablue | 28.0 / 6.0, 47.15 | 30.0 / 8.0, 46.53 (-1.3%) |
| zoo-richards | 27.5 / 6.0, 34.45 | 30.3 / 8.0, 34.36 (-0.3%) |
| octane-zlib | 330.2 / 34.7, 385.28 | 328.6 / 36.8, 344.45 (-10.6%) |
| octane-box2d | 46.5 / 22.4, 54.32 | 43.5 / 18.1, 55.46 (+2.1%) |
| page-youtube-base | 67.0 / 17.9, 2.78 | 62.9 / 16.5, 2.76 |
| zoo-splay | 364.3 / 343.0, 35.49 | 316.1 / 295.0, 42.00 |

The empty script's GC heap stays 0.4 MiB resident either way; programs that
allocate hold exactly 2 MiB more (8 MiB start: 6 MiB more, crypto another
-3.6%). `run` and `repl` now start at 4 MiB; `serve` keeps 2 MiB because
each HTTP session has its own heap. agent/performance-7 measured the same
trade on the gate's drivers (crypto +4.5% at 2 against 8 MiB once its number
boxing fixes land, raytrace +7.0%, deltablue +2.0%).

## Checks

Second round, as merged (the growth target kept, the live-set policy opt-in,
linear discard, script text, 4 MiB CLI heap, reference-array `memmove`),
release builds against trunk `91d72761`:

- `scripts/perf-gate.py` (CPUs 26 and 27, one timed run) passes: every Zoo
  workload's instructions within 0.1% (splay +0.0%), compile instructions
  +0.0%, output +175 bytes, `string-append.scaling` 4.01. With the 200%
  policy the same gate had failed splay.instructions (+34.9%).
- Cached runs, each CLI with its default initial heap (trunk 2 MiB, this
  branch 4 MiB), peak RSS / anonymous after the run MiB, instructions G:

  | Script | Trunk | This branch |
  | --- | ---: | ---: |
  | empty | 22.7 / 3.7, 0.047 | 25.6 / 3.7, 0.047 |
  | zoo-crypto | 26.0 / 5.5, 17.64 | 29.3 / 7.5, 16.14 |
  | zoo-raytrace | 25.6 / 5.4, 25.35 | 29.1 / 7.4, 24.19 |
  | zoo-deltablue | 25.3 / 5.4, 40.23 | 28.8 / 7.4, 39.90 |
  | zoo-splay | 689.9 / 670.3, 26.54 | 691.6 / 670.2, 26.80 |
  | octane-box2d | 41.6 / 18.4, 38.13 | 40.4 / 16.1, 38.56 |
  | bench/gc tree | 534.1 / 514.6, 12.12 | 705.1 / 683.9, 10.80 |
  | bench/gc object_arrays | 70.9 / 51.4, 4.82 | 84.8 / 63.8, 4.51 |
  | page-youtube-base | 58.9 / 19.8, 2.14 | 60.4 / 15.9, 2.12 |
  | octane-zlib | 358.7 / 32.9, 354.84 | 360.1 / 34.9, 317.20 |

  Peaks below 30 MiB move by a few MiB of file-backed pages between runs;
  the anonymous column is the steadier one. Tree's and object_arrays' larger
  heaps come from the 4 MiB start, not a policy change: a growing live set
  reaches its last growth at a different size (tree's heap is 511 MiB from
  2 MiB, 681 from 4 and 675 from 8), for 11% and 6% fewer instructions.
- The gate test set plus `gc_growth`, `js_regressions` in both compiler
  configurations (402 runs), passes; with the 200% policy on the same trunk
  the stratified Test262 sample (559 variants, shipping configuration) had
  no regression.
- Before the default moved from 150% to 200% (trunk `066a0455`): the gate
  test set (394 `js_regressions` runs) passed, and Test262 in the shipping
  configuration, the stratified sample (559 variants) and
  built-ins/{Array, ArrayBuffer, JSON, Promise, Reflect/apply,
  Function/prototype/{apply,bind}, String/raw, AsyncGeneratorPrototype},
  language/{expressions/call, expressions/array, rest-parameters,
  arguments-object} (9,334 variants) have no regression.

First round, against trunk `a1c42d1f`:

- `scripts/perf-gate.py` (release builds, CPUs 26 and 27, one timed run): every Zoo workload's instructions within 0.1%,
  compile instructions +0.1% to +0.3%, outputs +2.7 KB (+0.2% to +0.3%),
  `string-append.scaling` 4.01. Its one failure, crypto.score -28% from a
  single timed run while the other scores moved +7% to +24%, did not
  reproduce run alternately six times each on one CPU (branch 675-1,007,
  trunk 662-1,001).
- The gate test set plus `gc_growth`, with `js_regressions` in both compiler
  configurations (376 runs), passes.
- Test262, shipping configuration: the stratified sample (559 variants) and
  built-ins/{TypedArray, TypedArrayConstructors, ArrayBuffer, DataView,
  Atomics, FinalizationRegistry, WeakMap} (6,935 variants) have no
  regression. With every non-empty fixed-length buffer linear (threshold
  1 byte), 16,133 variants of the typed-array, ArrayBuffer, DataView,
  Atomics, Uint8Array, Array, JSON, Reflect and Annex B directories have
  none except one Array.prototype.reduce case that fails the same way with
  the trunk binary in its batch.

## Recommendations

- **Object sizes** (agent/object-model): splay's 115 MB live set is its tree
  of small objects at about 150 bytes each (docs/gc-heap.md); every byte
  saved there is saved three to six times in the copying heap.
- **A generational or pretenured heap**: the live-set policy trades memory
  against copying the whole live set at every collection. A nursery would
  copy only the survivors of recent allocation, so splay could keep a small
  heap without the 30% more instructions; even a region for the runtime's
  own start-up objects (about 0.3 MB copied by every collection) would cut
  most of what a small initial heap costs crypto and zlib.
- **Dynamic units**: zlib's remaining peak is the in-process compile of its
  `eval` code; caching them needs units that do not embed store positions.
- **Wasmtime's module metadata**: 4.8 MiB for the YouTube unit's 15,000
  functions, per process; not investigated further.
