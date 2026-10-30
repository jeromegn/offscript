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
  written. A reused run is zeroed. Allocation falls back to a GC array once
  memory would pass 2 GiB (addresses then stay positive `i32`s).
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

Freed runs stay resident until reused; the resident linear memory is the
peak of simultaneously live large buffers. Returning them to the system would
need a `madvise` from the host (it could do so in `pop_cell(-1)` and report
that the run is already zero), which no host does yet.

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

Splay and box2d hold their memory in the copying collector's heap: both
semi-spaces end up touched, and the heap grows to keep the semi-space three
times the live set (`GC_HEAP_GROWTH_TARGET_PERCENT`, 33). Measured with the
CLI's 2 MiB initial heap (peak RSS MiB / instructions G):

| Growth target | 33% (default) | 40% | 45% |
| --- | ---: | ---: | ---: |
| zoo-splay | 688.6 / 26.76 | 571.7 / 28.36 | 463.4 / 29.53 |
| octane-box2d | 46.5 / 60.54 | 41.6 / 61.23 | 42.0 / 61.25 |
| zoo-navier-stokes | 39.4 / 18.59 | 37.2 / 19.29 | 35.3 / 19.19 |
| bench/gc tree | 533.0 / 14.57 | 509.9 / 15.06 | 520.4 / 15.71 |
| bench/gc object_arrays | 80.4 / 13.74 | 56.9 / 14.72 | 64.5 / 14.29 |

The default stays at 33%: at the performance gate's 8 MiB initial heap, 40%
moves a collection of splay's 115 MB live set into the measured iterations
(+38% instructions) and ends with a larger heap (550 against 516 MiB). An
embedder that prefers memory can call `Store::set_gc_heap_growth_target`
after `configure_gc_heap`; a browser page that goes idle can `gc` and
`reclaim_gc_heap_pages` (as `serve` does), which returns the touched pages
beyond the live set.

## Checks

- `scripts/perf-gate.py` (release builds, CPUs 26 and 27, one timed run)
  against trunk `a1c42d1f`: every Zoo workload's instructions within 0.1%,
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
  saved there is saved four to six times in the copying heap.
- **Dynamic units**: zlib's remaining peak is the in-process compile of its
  `eval` code; caching them needs units that do not embed store positions.
- **Freed linear runs**: a host `madvise` in `pop_cell(-1)` (above).
- **The CLI's own memory**: the script text it keeps for
  `Function.prototype.toString` (2.6 MB for YouTube) could be mapped from the
  file instead of read; a browser host keeps the page's text anyway.
- **Wasmtime's module metadata**: 4.8 MiB for the YouTube unit's 15,000
  functions, per process; not investigated further.
