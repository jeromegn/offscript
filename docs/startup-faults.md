# Start-up page faults (2026-11-11)

## Attribution (warm page and warm burst)

`perf record -e page-faults:u -c 1 -d` (every user fault with its address
and faulting instruction) joined with the run's MMAP2 events; faults inside
Wasmtime's 4 GiB reservations told apart by their committed sub-mappings.
About 2 µs of system time per fault. The release CLI after main `10e7fd39`.

Warm page (`shared-bench/page.js`, `run --tiered`, about 8,100 minor faults,
5,890 recorded in user mode):

| Cause | Faults | Paid |
| --- | ---: | --- |
| Prepared data: a 13 MB decode buffer (`lazy::decode`, serde), the lazy unit's placed data copied into the runtime's linear memory (about 4.7 MB), names written into it, decode scratch | about 3,350 (57%) | per page |
| GC heap first touch (allocation, and the mark-compact collector copying into fresh pages) | 942 (16%) | per store |
| Instance set-up: linking, type registry, primary maps | 506 (8.6%) | per store |
| Binary relocations (`_dl_relocate_object_no_relro`) | 300 (5%) | per process |
| Binary text and rodata, the runtime and Intl `.cwasm` images (file-backed, mapped) | about 320 | per process |
| jemalloc metadata, five threads' stacks and TLS | about 180 | per process |

Warm burst (`app-objects-i1`, about 4,100 faults): GC heap 1,939 (42%), the
tier-up worker 1,184 (26%: its stack and a 7 MB allocation rebuilding WAT),
host heap 483, per-process items about 670.

## Round 2: huge pages for the GC heap

`MarkCompactHeap::resize_space` (vendored Wasmtime) advises
`MADV_HUGEPAGE` on the heap's accessible range at attach and after every
growth (the host's THP mode is `madvise`, so nothing is backed by huge pages
unless asked). Since the evening of 2026-11-11 this is opt-in
(`FERROSCRIPT_GC_HUGEPAGES=1`); see "Huge pages are off by default" below.

Per run, mean of 50 (two passes, off -> on):

| Run | Minor faults | User ms | Sys ms | Wall ms (median) | Peak RssAnon KiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| warm page | 8,073 / 8,077 -> 7,136 / 7,136 | 22.4 / 20.8 -> 21.2 / 21.1 | 16.0 / 14.5 -> 15.2 / 13.3 | 39.1 / 35.8 -> 35.3 / 34.9 | 30,936 -> 31,264 |
| warm burst | 4,160 / 4,049 -> 2,539 / 2,524 | 33.6 / 31.8 -> 30.8 / 30.7 | 9.9 / 8.3 -> 7.8 / 7.4 | 39.2 / 36.9 -> 34.7 / 34.5 | 13,812 -> 14,056 |

Long runs (three each): app-objects 0.46 -> 0.46 s, peak RSS 37.7 ->
36.9-38.3 MiB, minor faults 3,055 -> 1,523; tooling-acorn 0.61-0.63 ->
0.61-0.63 s, peak RSS 77.1 -> 77.4-77.8 MiB, faults 13,370 -> 7,246.

## Round 3: the start-up GC heap

What decides it: the CLI's `--gc-heap-mib` (default 4 MiB for `run`, see
`src/cli/mod.rs`; `runtime_config`'s 8 MiB is not what `run` uses), and the
nursery is `min(capacity / 4, NURSERY_BYTES = 4 MiB)` (`place_nursery`). At
4 MiB the warm page's nursery is 1 MiB: three minor collections, then the
old space has no room for a fourth and the next collection is full (`minor_collection_suffices`).

Collections per run (FERROSCRIPT_TIMINGS): page 4 MiB: 3 minor + 1 full;
8 MiB: 2 minor; 16 MiB: 1 minor; 16 MiB with a start-up nursery of half the
heap (an experiment, `FERROSCRIPT_GC_STARTUP_NURSERY=1`, not committed): 0.
Burst: 4 MiB: 7 minor + 2 full and one growth; 16 MiB: 3 minor.

| Run, heap | Instructions (all threads) | Wall median (two passes of 40) | Peak RssAnon |
| --- | ---: | ---: | ---: |
| page 4 MiB | 241 M | 40.0 / 40.5 ms | 31.2 MiB |
| page 16 MiB | 219 M | 38.2 / 40.0 ms | 35.4 MiB |
| page 16 MiB + start-up nursery | 208 M | 36.2 / 37.4 ms | 33.4 MiB |
| burst 4 MiB | 564 M | 40.0 / 39.8 ms | 17.0-17.4 MiB |
| burst 16 MiB | 491 M | 33.6 / 35.3 ms | 14.8 MiB |
| app-objects 4 MiB | 9,521 M | 0.51 s | 34.1-34.7 MiB (max RSS) |
| app-objects 16 MiB | 9,229 M | 0.48-0.52 s | 41.7-41.9 MiB |
| tooling-acorn 4 MiB | 9,118 M | 0.61-0.63 s | 75.9-77.3 MiB |
| tooling-acorn 16 MiB | 8,955 M | 0.58-0.60 s | 72.6-73.2 MiB |

(load average 27-42; wall times are indicative, instruction counts are not.)

Decision (2026-11-11): the CLI's `run` defaults to 16 MiB (`--gc-heap-mib`
still overrides it). `runtime_config()` keeps 8 MiB and the Bowser profile
1 MiB: those are the embedder's settings. For a page-like embedder the
numbers above apply directly (at 1 MiB the nursery is 256 KiB and a page
collects many more times than at 4 MiB); its memory budget per page decides.
The start-up nursery experiment was not adopted.

## Round 4: instance set-up (investigation, no change)

The 506 faults of round 1's "instance set-up" row are all in one 7.5 MiB
anonymous mapping, a jemalloc extent shared by many allocations, not one
over-reserved vector. Faults in it, by what wrote them (a memmove or memset
is counted with the code that faulted just before it):

| What | Faults | Paid per |
| --- | ---: | --- |
| The names record of `link_independent_script` (`added`: 32 bytes per new name, about 32,000 names, 1 MB written once; the few copies suggest it grows in place) | 153 | script link |
| Module metadata deserialization (postcard: exports, function and global maps, address maps, string pool) | 143 | `Module` load |
| Type registry registration (rec groups, GC layouts, cloned value types) | 117 | `Module` per engine |
| `Instance::new` and the vmctx's funcrefs (31 faults: the unit's functions joining the code table) | 41 | instance |
| `Vec<(i32, lazy::Placed)>` | 29 | script link |
| Linker hash table (the `Linker` is rebuilt for every store, `host::linker`) | 18 | store |

A second store in the same process (reasoned from the code: the CLI runs one
store per process, so there is no two-page harness): the type registry and
module metadata are paid once per `Module` per engine (the runtime and engine
modules are cached per engine, `engines::MODULES`, and `serve` keeps its
`Module`), so a second store pays the instance, linker and script-link rows,
about 240 of the 506 faults (about 0.5 ms of system time), plus its own GC
heap and prepared data.

Not changed, because the cost is spread thin: the largest item, the names
record, is 2.6% of the warm page's faults; packing it to 12 bytes (an index
into `unit.names` and the hash) would save about 95 faults, 0.2 ms of system
time, 0.5% of the page's wall time, inside a function the compiler work
owns. Module metadata and type registration are Wasmtime's own structures,
paid once per process here. Building the `Linker` once per engine (or an
`InstancePre`) would matter only to an embedder creating many stores.

## Round 5: mapping placed data copy-on-write, sized (step 1)

Measured on the warm page (`shared-bench/page.js`) with an experiment build
(branch `exp/cow-dirty`, `FERROSCRIPT_EXP_DIRTY=1`). It compares the unit's
data range in linear memory with the record's bytes, page by page, right
after linking and at the end of the run.

- **Size and alignment.** The placed data is 4,672,156 bytes, 1,141 pages.
  It lands at `data_start = 0x70000`, which is page-aligned. On the
  fresh-pages path it is always aligned: `data_start` is the memory's size,
  a multiple of 64 KiB. Units packed into the arena tail are not aligned,
  but on the burst those are under 1 KiB each, so they would keep the copy.
- **Pages dirtied.** Linking dirties 0 pages: a position-independent unit
  receives its addresses through imports, so the data in linear memory
  equals the record byte for byte. By the end of the page's run the guest
  has written 268 of the 1,141 pages (23.5%).
- **Burst.** On `app-objects-i1` the data is 6.7 KB, so there is nothing to
  save there.

A C model of the two ways in, using the same length, a page-aligned file
offset, a guest that reads every page and writes 23.5% of them, and fresh
mappings each time (200 iterations, two passes):

| Way in | Faults | User ms | Sys ms | Wall ms |
| --- | ---: | ---: | ---: | ---: |
| `pread` into a fresh buffer, copy into linear memory | 2,282 | 0.47-0.52 | 3.73-3.74 | 4.22-4.29 |
| `MAP_PRIVATE \| MAP_FIXED` file mapping, copy-on-write | 340 | 0.05-0.07 | 0.59-0.60 | 0.65-0.68 |
| The same with every page written | 1,213 | 0.26 | 2.07 | 2.35 |

Expected effect on the warm page:

- **Faults and time.** About 1,900 fewer faults and about 3.5 ms less
  system and user time, out of about 35 ms of wall time. Read faults on
  clean pages are mapped 16 pages at a time (fault-around).
- **Anonymous memory.** The transient 4.5 MiB host buffer is gone. About
  873 clean pages (3.4 MiB) move from anonymous to file-backed memory,
  which is shared with the page cache.
- **Validation.** The link record has no integrity hash today. A SHA-256
  over 4.7 MB costs 1.8 ms on this host, half of the saving, so a hash over
  the mapped range should be a fast checksum, or none at all. Mapped
  runtime `.cwasm` images already rely on the same trust in the private
  cache directory.

Built (step 2): docs/placed-data-mapping.md. The Wasmtime API, the SIGBUS
handling and `src/placed_data.rs` are in place; the caller belongs to the
restore path. Measured with an experimental caller on the warm page: 1,973
fewer faults, 3.4 ms less wall time (median), 8.0 MiB less peak RssAnon and
3.7 MiB more RssFile. This needs relocation and lazy-site writes that skip
unchanged words; without them, relocation copies 989 of the 1,141 pages.

## Huge pages are off by default (2026-11-11, evening)

The GC heap's `MADV_HUGEPAGE` (round 2) now needs `FERROSCRIPT_GC_HUGEPAGES=1`.
The advice is in the vendored Wasmtime's collector (`MarkCompactHeap::resize_space`,
used by the mark-compact and generational heaps), so before this change every
store got it, an embedder's (the browser's) as well as the CLI's. Now none
does unless the environment variable is set in its process.

- **When the kernel has free 2 MiB blocks**, the advice pays (round 2's
  numbers above): page faults −12% on the warm page and −38% on the burst,
  about 1 ms less system time on the page and 1.5-2 ms on the burst.
- **When it has none**, it costs much more. With `defrag=madvise` (this
  host's setting, and a common default), every fault in an advised range
  stalls in direct compaction, and usually falls back to 4 KiB pages anyway.
  This host's `/proc/buddyinfo` showed no free blocks at orders 9 and 10.
  Over 20 warm-page runs: `compact_stall` +22, `thp_fault_alloc` +0.
  - Page median wall time: 37.7-49.7 ms with the advice, 26.0-35.4 ms
    without (load about 15).
  - Burst system time: 46 ms against 9 ms; wall time 72 against 33 ms.
- **Advising only when a huge page is free without compaction** would need
  the kernel's state:
  - the defrag mode, from `/sys/kernel/mm/transparent_hugepage/defrag`
    (only `defer` and `never` avoid the stall for advised ranges);
  - free order-9 blocks, from `/proc/buddyinfo`, which is racy: other
    processes take them between the read and the fault.

  Neither read is a sound per-start-up test, so the fix is off by default. A
  host that knows its machine keeps spare huge pages (or runs with
  `defrag=defer`) can opt in.

## CLI background purging and idle memory (2026-11-11)

The CLI's built-in jemalloc configuration now starts with
`background_thread:false`. `serve` and `repl` enable it with
`native_allocator::set_background_thread(true)` at command dispatch;
`_RJEM_MALLOC_CONF=background_thread:true|false` overrides the command default.
The control takes a C `bool`, with `newlen = size_of::<bool>()` and null
output pointers. A library test checks successful disable/enable calls and
reads the state back. This is startup work, with no per-request lookup,
allocation or retained configuration cache; the environment is read once for
long-lived commands. The library still selects no global allocator or policy.

`src/bin/shared/allocator.rs` is included only by `ferroscript-http`. It keeps
`background_thread:true,dirty_decay_ms:1000,muzzy_decay_ms:1000`: its main use
is a long-lived HTTP server, so it should retain background purging. Its
`--compile-only` and internal isolated-compiler modes share that executable's
configuration; this change does not retune those modes or its decay settings.

Release CLI (`target/release/ferroscript`, HTTP enabled), one private
`FERROSCRIPT_CACHE_DIR` (mode 0700), warm-up discarded, same binary with
`_RJEM_MALLOC_CONF=background_thread:false|true`. Three runs per setting,
reordered pairs; medians below are process `RssAnon` in MiB. Serve loads
precompiled HTTP Wasm, one worker, default 1000 ms idle GC, two seconds settling,
then 32 POSTs of 1 MiB at concurrency 16; each handler reads the text and waits
100 ms before returning its length. Run uses `--link runtime`, creates 250,000
objects with 128-character strings, drops the global array after 50 ms, then
waits on a 10.5-second timer. Burst peaks are sampled every 1–2 ms; idle zero
is the end of the requests / array drop. Whole-process values include native
pages retained from startup and guest GC mappings.

| Command, background thread | Burst peak | Right after | Idle 2 s | Idle 5 s | Idle 10 s |
| --- | ---: | ---: | ---: | ---: | ---: |
| serve, off | 222.0 | 220.7 | 162.8 | 162.8 | 162.8 |
| serve, on | 125.1 | 125.1 | 69.0 | 69.0 | 69.0 |
| run, off | 68.2 | 68.2 | 68.2 | 68.2 | 68.2 |
| run, on | 69.0 | 69.0 | 67.6 | 67.6 | 67.6 |

Serve's ten-second values ranged 143.7–167.9 MiB off and 68.4–69.3 MiB on;
the idle benefit is much larger than the thread overhead. Run has no idle GC
maintenance, so dropping references does not itself collect/discard its guest
heap; jemalloc cannot return those direct mappings. A tiered idle-script pilot
hit a nested-timer `ReferenceError: setTimeout`, so this idle test uses the
native linked script path; the warm-page test below remains tiered. Deferred
emission now propagates the target timer policy and fixes that discrepancy
(`tests/js/tier0-nested-timer-capture.js`).

Warm page: `run --tiered /data/ferro-agents/shared-bench/page.js`, 20 alternating
runs per setting after warm-up, normal CPU affinity, `perf stat -e instructions:u`
(all threads), anonymous peak sampled every 0.1 ms:

| Background thread | Median peak RssAnon KiB | Median user instructions |
| --- | ---: | ---: |
| off | 15,504 | 139,007,879 |
| on | 18,304 | 138,821,634 |

Off saves 2,800 KiB (2.73 MiB); instructions rise 0.13%, rather than being
literally unchanged. Peak ranges: 15,476–15,524 KiB off, 18,248–18,336 KiB on.
A separate 20-pair CPU-2 control gave 15,372 / 17,694 KiB and
138,833,811 / 138,796,910 instructions (off / on); CPU affinity changes the
thread/arena workload. Other agents shared the host; no wall-time claim is made.
Default serve/repl had `jemalloc_bg_thd` in `/proc/PID/task/*/comm`, default run
had none, and explicit false suppressed it in serve/repl. Repeated environment
keys were checked in both orders. Every spawned server was stopped by its PID.

Existing ways to give memory back (inventory for the later embedder trim API;
no new trim entry point is added here):

- `native_allocator::release_unused_memory()` explicitly purges the calling
  thread's jemalloc arena (`thread.arena`, then `arena.N.purge`). The whole-module
  compiler calls it after dropping syntax trees when binary encoding succeeded,
  text output is unnecessary and the output is at least 512 KiB. It releases
  unused arena pages, without freeing live objects or flushing thread
  caches; it does not purge every arena or the separate oversize arena. The
  non-jemalloc implementation returns false. Existing CLI preparation callbacks
  also use `release_unused_memory_for_startup()` (a bounded 64 MiB own-arena
  reserve) and `release_all_unused_memory()` (all arenas, including oversize).
- `serve --gc-idle-ms N` defaults to 1000; zero disables it. Periodic maintenance
  asks an idle worker with no active requests to collect once per idle period.
  `Session::reclaim_idle_memory()` collects its Wasmtime GC heap and discards
  unused physical pages, keeping 64 KiB headroom in each semi-space and the
  logical capacity for reuse. These direct mappings are separate from jemalloc.
- `serve --native-heap-idle-ms N` defaults to zero (disabled). In Linux/glibc
  system-allocator builds it waits for traffic and bookkeeping to become idle,
  obtains worker barriers confirming idle GC completion, then performs one
  serialized glibc trim on the blocking pool per idle period. The path in
  `src/http/server.rs` now delegates to `native_allocator::purge_unused_memory()`
  (whose system backend calls `malloc_trim(0)`); it is compiled out with jemalloc, and a nonzero option is
  rejected in jemalloc builds. It cannot purge prefixed jemalloc's allocations;
  jemalloc instead has explicit arena purges and, when enabled, background decay.

### Decision: one background purging thread per process, on by default

The owner's call after seeing the table above: keep the allocator's
background thread on by default in every CLI command, provided it can be
turned off and a process never has more than one. So the CLI's and the HTTP
server's `malloc_conf` set `background_thread:true,max_background_threads:1`
(jemalloc otherwise starts up to one per CPU as arenas appear), and
`FERROSCRIPT_ALLOCATOR_BACKGROUND_THREAD=0` (or jemalloc's own
`_RJEM_MALLOC_CONF=background_thread:false`) stops it. Checked on a running
process's thread list: one `jemalloc_bg_thd` by default, none with either
switch. The cost stays as measured: a short `run` peaks about 2.7 MiB higher
with the thread than without. The embeddable library selects no allocator, so
this does not apply to embedders.
