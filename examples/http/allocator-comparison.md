# Native allocators and Wasmtime memory controls

The easiest controls work, but they address different memory. Wasmtime's
existing limiter bounds guest growth, and our existing page-release hook
releases unused GC backing while retaining live state. In the idle 1 MiB proxy
profile, however, guest GC residency is already only about 0.43 MiB across both
workers. Native buffers and allocator retention account for much more memory.

The initial experiment retained glibc. Default mimalloc v3 and jemalloc increase
RSS in this matrix. Jemalloc with background decay is a useful optional
candidate for the large proxy: persistent-connection idle RSS falls from
90.47 to 60.38 MiB with effectively unchanged burst throughput. It does not
improve gateway RSS, and end-of-load proxy RSS is higher. No production
allocator, GC policy or CLI memory-limit setting was changed by that experiment.
The subsequent integration makes jemalloc with background decay the default
for Linux executables, as described in the integration section below.

## What the numbers mean

Freeing an allocation is not the same as making its physical pages discardable.
A native allocator may retain freed blocks in resident anonymous pages. The
kernel does not interpret the allocator's free lists. It may swap those pages
out, but cannot simply discard their contents until the allocator tells it that
they are no longer needed. `MADV_DONTNEED` releases eligible backing now;
`MADV_FREE` marks it discardable under pressure while it may still count in RSS.

No single process statistic means "all live memory that cannot be released":

| Measurement | Meaning and limits |
|---|---|
| RSS / PSS | Current resident pages / proportionally accounted shared pages. Includes code, live objects, fragmentation and retained free capacity. |
| `LazyFree` | Resident anonymous memory explicitly marked lazily discardable. It is not all allocator-free memory. |
| `Anonymous - LazyFree` | Anonymous pages not marked lazily discardable. Includes live allocations and allocator-retained free pages; it is not an irreducible working set. |
| `Locked`, `Swap` | Locked and swapped pages. Ordinary live anonymous pages can be swapped; locked pages have different reclaim constraints. |
| Rust requested live bytes | Outstanding sizes passed to Rust's allocator. Excludes C allocations, size-class rounding, metadata and direct mappings. Idle samples are more coherent than concurrent samples. |
| jemalloc `allocated` / `active` | Allocator-accounted allocation bytes / active pages, with allocator caching and sampling qualifications. Their difference includes fragmentation; neither is process RSS. |
| jemalloc dirty / muzzy pages | Free pages awaiting purging / pages in a purged state whose physical backing may remain. Use kernel `LazyFree` to measure currently resident lazily discardable pages. |
| jemalloc `resident`, `mapped`, `retained` | Allocator estimates and address-space accounting, not interchangeable with measured physical RSS. Metadata accounting can exceed currently resident metadata. |
| mimalloc `committed`, `reserved` | Allocator commit/reservation counters, not a live-byte or exact resident-byte measure. |
| Wasm GC/linear residency | Actual present pages in known guest mappings, measured separately from native allocations. GC capacity includes unused space and copying reserve. |

Mimalloc's normal release build omits some allocation counters. Zero values
there mean unavailable, not zero memory use. A separate `MI_STAT=2` diagnostic
build was also tried: `malloc_requested.current` is cumulative rather than live
(the free path intentionally does not decrement it), and a threaded snapshot
also produced a negative `malloc_normal.current`. These values are retained in
the smoke artifacts but are not used to infer live bytes. The main diagnostic
runs use the same allocator library as the timing runs, plus our independent
Rust live-byte tracker.

The mapping breakdown also separates guest memory, native executable/library
pages, generated Wasm code/data and other anonymous memory. The compiled image
is a RAM-backed memfd, not ordinary disk-backed executable cache. These
measurements overlap in different ways; do not add all allocator and kernel
counters together.

Sources: [Linux proc documentation](https://www.kernel.org/doc/html/latest/filesystems/proc.html),
[jemalloc statistics](https://jemalloc.net/jemalloc.3.html),
[mimalloc v3.3.2](https://github.com/microsoft/mimalloc/tree/v3.3.2), and the
versioned native library hashes in the experiment artifacts.

## Allocator experiment

The experiment uses glibc 2.42, mimalloc 3.3.2 and jemalloc 5.3.1. The latter is
the jemalloc version wrapped by `tikv-jemallocator` 0.7.x. Linux `LD_PRELOAD`
selects the allocator in the same frozen server executable, covering both Rust
System allocations and C allocations, including QuickJS. This tests the
allocator implementation rather than a differently compiled Rust wrapper build.
A separate probe verifies both `malloc` and `posix_memalign` resolve to the
expected library. The load clients and Deno fixtures retain their own allocators.

Native idle trimming is disabled throughout. Existing Wasm idle GC and page
discard remain enabled. The timed server has no allocation instrumentation or
statistics probe. Compilation runs in a child which exits before serving; its
memory is excluded. Each engine has two workers, and each Wasm worker starts
with a 2 MiB GC heap. Three fresh-process rounds rotate and reverse the allocator
order. There is a 0.5 s warmup followed by 5 s oha load. Cases cover products at
32 clients, and JSON, a gateway with 5 ms upstream delay, and a 1 MiB proxy at
128 clients. The gateway and proxy also run two persistent-client bursts per
process, validating every response and preserving all 128 client sockets across
idle pauses. Medians first aggregate bursts within each process.

Two additional Offscript configurations test allocator release policies:

- `mimalloc-lazy`: `MIMALLOC_PURGE_DELAY=0`, `MIMALLOC_PURGE_DECOMMITS=0`.
  Empty allocator pages are eligible for immediate lazy reset; on this Linux
  build that uses `MADV_FREE`. This does not mark every freed block discardable:
  partially occupied pages and allocator caches still constrain release.
- `jemalloc-bg`: `MALLOC_CONF=background_thread:true,dirty_decay_ms:1000,muzzy_decay_ms:1000`.
  Jemalloc's own background threads purge according to its decay policy.

These are automatic allocator policies, not calls to Offscript's global
idle-trim hook. The tuned comparison includes a fresh glibc control and uses
the same gateway/proxy protocol. It covers Offscript only; the default-allocator
matrix covers both engines.

The diagnostic runs are separate from all timing runs. They combine the
existing Rust-allocation-instrumented server with `native-allocator-probe.c`,
which responds on a private Unix socket and never flushes, purges, collects or
trims. Snapshots are taken under load, drained, at 3/15 seconds idle with client
connections retained, and after clients disconnect. Sampling can itself
allocate or wake host threads; these are diagnostic profiles, not timing data.
Both alternative allocators passed all 30 existing HTTP heap/timer/async tests.

### Default allocator results

Medians of three fresh processes. RSS is MiB; the end-of-load sample is taken
immediately after oha completes and is **not** a peak or sustained-load average.
The next sample follows 2.25 seconds idle, with oha's connections closed.
Small throughput differences should not be treated as established improvements
from three short rounds on a shared development host.

Offscript/Wasm:

| Workload / clients | Allocator | RPS | p99 ms | End-of-load RSS | Idle RSS |
|---|---|---:|---:|---:|---:|
| Products / 32 | glibc | 27,359 | 2.06 | 20.57 | 17.00 |
| Products / 32 | mimalloc v3 | 27,987 | 2.02 | 34.25 | 30.69 |
| Products / 32 | jemalloc | 27,993 | 2.00 | 24.16 | 20.59 |
| JSON / 128 | glibc | 1,644 | 89.89 | 24.57 | 20.99 |
| JSON / 128 | mimalloc v3 | 1,657 | 81.43 | 37.93 | 34.35 |
| JSON / 128 | jemalloc | 1,656 | 81.40 | 26.17 | 22.59 |
| Gateway / 128 | glibc | 5,218 | 41.97 | 46.04 | 30.48 |
| Gateway / 128 | mimalloc v3 | 5,368 | 39.53 | 65.68 | 50.12 |
| Gateway / 128 | jemalloc | 5,197 | 40.59 | 51.85 | 36.29 |
| Proxy / 128 | glibc | 774 | 204.34 | 97.23 | 89.66 |
| Proxy / 128 | mimalloc v3 | 790 | 194.59 | 118.34 | 110.76 |
| Proxy / 128 | jemalloc | 787 | 196.49 | 107.30 | 99.73 |

QuickJS, the same Rust transport and two workers:

| Workload / clients | Allocator | RPS | p99 ms | End-of-load RSS | Idle RSS |
|---|---|---:|---:|---:|---:|
| Products / 32 | glibc | 7,932 | 6.68 | 14.09 | 14.09 |
| Products / 32 | mimalloc v3 | 7,937 | 6.09 | 24.74 | 24.86 |
| Products / 32 | jemalloc | 7,969 | 6.33 | 17.47 | 17.47 |
| JSON / 128 | glibc | 899 | 147.68 | 18.83 | 18.83 |
| JSON / 128 | mimalloc v3 | 905 | 155.19 | 35.83 | 35.83 |
| JSON / 128 | jemalloc | 906 | 160.99 | 22.88 | 22.88 |
| Gateway / 128 | glibc | 1,988 | 117.30 | 31.27 | 31.27 |
| Gateway / 128 | mimalloc v3 | 1,970 | 118.58 | 47.99 | 47.99 |
| Gateway / 128 | jemalloc | 1,983 | 119.58 | 35.12 | 35.12 |
| Proxy / 128 | glibc | 697 | 224.94 | 88.40 | 88.41 |
| Proxy / 128 | mimalloc v3 | 715 | 220.93 | 105.97 | 105.97 |
| Proxy / 128 | jemalloc | 694 | 224.78 | 102.16 | 100.57 |

### Tuned allocator results

Separate Offscript-only matrix with a fresh glibc control, same process/worker/client
counts. Persistent idle samples retain 128 connections after drain. RPS/p99 in
this first table are the five-second oha trials; the burst table below uses the
separate persistent client. Compare like with like.

| Workload | Allocator | RPS | p99 ms | End-of-load RSS | Idle RSS, connections closed | Idle RSS, connections open | Open-idle LazyFree |
|---|---|---:|---:|---:|---:|---:|---:|
| Gateway | glibc | 4,993 | 43.74 | 46.05 | 30.49 | 31.45 | 0.00 |
| Gateway | mimalloc-lazy | 5,199 | 40.06 | 55.50 | 39.94 | 41.12 | 5.51 |
| Gateway | jemalloc-bg | 5,235 | 40.12 | 51.19 | 32.25 | 33.46 | 2.02 |
| Proxy | glibc | 781 | 211.29 | 94.78 | 87.20 | 90.47 | 0.00 |
| Proxy | mimalloc-lazy | 755 | 227.07 | 125.93 | 118.36 | 124.29 | 30.86 |
| Proxy | jemalloc-bg | 769 | 215.36 | 105.12 | 43.26 | 60.38 | 0.35 |

| Workload | Allocator | Burst RPS | Burst p99 ms | First request after idle, ms |
|---|---|---:|---:|---:|
| Gateway | glibc | 5,088 | 41.75 | 7.37 |
| Gateway | mimalloc-lazy | 5,269 | 38.99 | 7.28 |
| Gateway | jemalloc-bg | 5,210 | 40.72 | 7.25 |
| Proxy | glibc | 744 | 209.86 | 3.82 |
| Proxy | mimalloc-lazy | 744 | 214.83 | 3.58 |
| Proxy | jemalloc-bg | 744 | 208.62 | 3.74 |

Jemalloc background decay cuts proxy open-idle RSS by 33.3%, while five-second
RPS is 1.5% lower and end-of-load RSS is 10.9% higher. Burst throughput is
essentially the same; no large first-request penalty appears here. Gateway idle
RSS increases about 2 MiB. These mixed results support an optional configuration,
not changing the allocator globally on this evidence.

Mimalloc-lazy makes about 31 MiB of proxy idle memory explicitly reclaimable by
the kernel, but total idle RSS is about 34 MiB higher than glibc. Even subtracting
the observed LazyFree does not establish a smaller irreducible working set.
The default matrix predates the added `LazyFree` sampling field: missing fields
in those timing artifacts mean **not sampled**, not zero. The separate default
allocator diagnostic profiles do record it and report zero at the idle samples.

### What remains allocated

Separate instrumented Offscript profiles, sampled after 15 seconds idle with client
connections retained. Values are MiB, not timing data or three-round medians.
All four workloads have about 0.11 MiB of resident guest linear memory as well.

| glibc workload / clients | Process RSS | Rust requested live | Rust requested peak | Guest GC resident | Other anonymous resident | glibc free arena chunks |
|---|---:|---:|---:|---:|---:|---:|
| Products / 32 | 17.96 | 1.18 | 1.47 | 0.43 | 2.25 | 1.11 |
| JSON / 128 | 21.58 | 3.02 | 4.24 | 0.42 | 5.49 | 2.70 |
| Gateway / 128 | 30.21 | 11.09 | 14.33 | 0.44 | 13.53 | 6.55 |
| Proxy / 128 | 90.71 | 36.58 | 61.90 | 0.43 | 74.05 | 38.11 |

The columns overlap: Rust live and allocator-free chunks occupy parts of the
anonymous mappings. Free chunk counts are allocator address-space accounting,
not a guarantee that every byte is currently resident or independently
releasable. Still, the proxy's 75 MiB of glibc arena storage and 38.11 MiB of free
chunks provide direct evidence of substantial allocator retention. Closing
clients drops Rust live bytes from 36.58 to 19.15 MiB, while RSS barely changes
(90.71 to 90.07 MiB) and free chunks grow to 54.55 MiB. Some remaining live native
memory belongs to still-open upstream connections and other retained runtime
state; it cannot all be labelled Wasmtime overhead.

The diagnostic jemalloc-bg proxy has 36.58 MiB Rust live bytes and 38.35 MiB
jemalloc `allocated`, with only about 0.01 MiB dirty free pages at 15 seconds
idle. Default jemalloc has the same Rust live bytes and 35.46 MiB dirty free
pages. This supports the interpretation that background decay releases free
native pages rather than reducing the workload's live data. The tuned profile
reports four allocator background threads. Idle `Swap` and `Locked` are zero
throughout the diagnostic matrix; zero Locked does not make anonymous contents
discardable.

The initial mimalloc-lazy mapping breakdown exposed another measurement trap:
raw present-PTE counts exceeded smaps RSS by 13–19 MiB even at idle. The detailed
sampler now uses a read-only `PAGEMAP_SCAN` to identify and exclude shared zero
pages, which can have present PTEs without contributing to process RSS. A
regression probe reads 64 anonymous pages, writes one, and verifies that the
residency calculation counts one page rather than 64. If the ioctl is unavailable,
the report explicitly flags the limitation. Historical raw profiles remain
unchanged; their mimalloc-lazy host partitions must not be used as physical RSS.
All timing RSS/LazyFree figures above come directly from smaps and are unaffected.
See the [kernel page-table interface](https://www.kernel.org/doc/html/latest/admin-guide/mm/pagemap.html).

Four fresh follow-up profiles confirm the correction. At 15 seconds idle, the
corrected page partition sums **exactly** to smaps RSS in all four samples:

| Workload | Allocator | Process RSS MiB | Other anonymous resident MiB | LazyFree MiB | Shared zero mappings excluded MiB |
|---|---|---:|---:|---:|---:|
| Gateway | mimalloc-lazy | 40.23 | 23.21 | 3.05 | 14.27 |
| Gateway | jemalloc-bg | 30.99 | 11.91 | 0.00 | 0.03 |
| Proxy | mimalloc-lazy | 125.14 | 108.34 | 32.06 | 16.71 |
| Proxy | jemalloc-bg | 60.93 | 42.14 | 0.00 | 0.03 |

This fixes the diagnostic accounting, not application allocations or benchmark
RSS. The older glibc idle partitions above also match their smaps totals;
their two-decimal figures are retained as originally measured.

## Wasmtime: the easiest controls first

An executable probe confirmed that Wasmtime 50's `ResourceLimiter` sees both
GC and linear memory growth. A 4 MiB per-memory ceiling rejected an oversized
GC allocation and a linear-memory growth while preserving a live marker object.
A later small allocation succeeded. This is a safety ceiling, not a process
RSS limit and not an aggregate limit across all worker memories. The copying
collector also needs reserve space: allowable live objects are less than the
logical GC capacity. Denying growth can cause a guest out-of-memory error.

Our fork already exposes `Store::reclaim_gc_heap_pages(keep_bytes)`. It preserves
allocated objects, keeps headroom in both semi-spaces and discards eligible
unused backing pages, retaining logical capacity. A completed GC makes dead
objects eligible; page discard itself is a separate operation. In the probe,
logical GC capacity remained 3,473,408 bytes throughout:

| Headroom per semi-space | GC residency after collection, before discard | GC residency after discard |
|---|---:|---:|
| 64 KiB | 1,265,664 bytes | 131,072 bytes |
| 256 KiB | 1,462,272 bytes | 524,288 bytes |
| 1 MiB | 2,248,704 bytes | 2,097,152 bytes |

These are standalone API/semantics probes, not HTTP performance comparisons.
The different pre-discard values follow the earlier release in each probe
while its large object was still live. All variants preserve state and resume
allocation. The existing headroom parameter is the simplest way to test a less
aggressive release policy before implementing incremental discard.

An "at most N pages" API would need a progress cursor across unused ranges,
correct invalidation when GC swaps semi-spaces or the heap grows, live-page and
guard-page exclusion, and a policy to stop maintenance when traffic returns.
Otherwise repeated calls can simply advise the same pages again. Its budget
would count OS pages submitted for discard (usually 4 KiB here), not 64 KiB Wasm
pages or guaranteed RSS reduction. It would bound discard work, not make the
copying GC incremental. Eventually discarding the same amount can still incur
the same refill cost; retaining headroom and stopping early matter as well.

## Arena feasibility

The existing copying GC already allocates guest objects with a bump pointer
inside semi-space arenas. Replacing native malloc does not replace that path.
An executable probe confirmed that `Config::with_host_memory` is invoked for
both GC backing and ordinary linear memory in Wasmtime 50, despite the public
method description mentioning linear memory. The probe deliberately rejects
allocation to identify the path; it is not an implemented custom arena.

A real backing arena must satisfy alignment, zeroing, growth, lifetime and
guard-page contracts. Our current `discard_unused_pages` implementation only
supports Wasmtime-owned mmap backing and skips custom/raw memory, so a custom
arena also needs an explicit discard interface. A generic Rust bump allocator
is not a safe drop-in replacement for that contract.

Wasmtime's built-in pooling allocator supports GC and reuses backing slots when
Stores are destroyed. It requires matching GC/linear-memory configurations and
is currently not enabled in this build. Its primary reuse boundary is Store
lifetime; our two HTTP workers persist throughout the benchmark. It therefore
does not directly address temporary native HTTP buffers. Custom arenas and
pooling remain separate architectural options rather than measured wins here.

Implementation evidence: [GC memory allocation](../../vendor/wasmtime/src/runtime/store/gc.rs),
[page-discard implementation](../../vendor/wasmtime/src/runtime/vm/memory.rs),
[copying collector](../../vendor/wasmtime/src/runtime/vm/gc/enabled/copying.rs),
[custom-memory probe](../../target/http-allocators/memory-creator-probe.log),
and [limit/headroom probe results](../../target/http-allocators/wasmtime-limit-probes.json).

## Validation, artifacts and reproduction

Completed 90 steady-load trials and 108 persistent-client bursts. The steady
loads check status counts and response sizes and validate representative bodies;
the persistent client checks every response byte. All runs drain request/fetch/
timer/stream activity, and native idle-trim counters stay zero. Timing runs use
the same frozen binary and never overlap builds, tests or allocation profiles.
Both alternative allocators pass 30 existing integration tests each. The GC
limit/release probes pass at all three headroom settings, and the custom-memory
hook probe confirms both allocation paths. The memory-sampler tests cover file
aliases, COW, guest precedence, remap retries, zero-page exclusion and explicit
unsupported-ioctl fallback.

There are 16 original allocation profiles plus four fresh tuned profiles after
the zero-page fix. Profiles are separate instrumented runs, not throughput
measurements. All server/compiler binaries, libraries and relevant source hashes
are recorded in the reports or final manifest. The initial allocator experiment
left production defaults, runtime code and compiler optimizations unchanged;
the subsequent default-allocator integration is documented separately below.

- [Aggregated results](../../target/http-allocators/summary.json)
- [Default allocator timing matrix](../../target/http-allocators/matrix/report.json)
- [Tuned allocator timing matrix](../../target/http-allocators/tuned-matrix/report.json)
- [Default allocation profiles](../../target/http-allocators/profiles/report.json)
- [Original tuned allocation profiles](../../target/http-allocators/tuned-profiles/report.json)
- [Corrected tuned allocation profiles](../../target/http-allocators/tuned-profiles-zero/report.json)
- [Final validation and hashes](../../target/http-allocators/final-validation.json)
- [Wasmtime limit/release probe source](../../scripts/wasmtime-memory-controls.rs)
- [Wasmtime custom-memory probe source](../../scripts/wasmtime-memory-creator-probe.rs)

The allocator config is a JSON list. Use paths to the chosen shared libraries:

```json
[
  {"name": "glibc"},
  {"name": "mimalloc3", "library": "/path/to/libmimalloc.so"},
  {"name": "jemalloc", "library": "/path/to/libjemalloc.so"}
]
```

Run the preload allocator matrix with the existing idle-benchmark client and a
release server built with `--no-default-features --features http-quickjs`.
Disabling the compiled-in allocator is required for these preload experiments:

```sh
python3 scripts/bench-http-idle.py \
  --server /path/to/uninstrumented/offscript-http \
  --burst-client /path/to/http-idle-load \
  --allocator-configs /path/to/allocators.json \
  --output target/allocator-timing-new \
  --oha /path/to/oha --deno /path/to/deno \
  --cases products32 json128 gateway128 proxy128 \
  --burst-cases gateway128 proxy128 --cycles 2
```

For a diagnostic run, build a **separate** server with
`--no-default-features --features http-quickjs,http-memory-diagnostics`, then build
the statistics probe. That probe measures interposed C allocators, not the
separately prefixed allocator in the new default binaries:

```sh
cc -O2 -Wall -Wextra -Werror -shared -fPIC -pthread \
  scripts/native-allocator-probe.c -ldl -o target/native-allocator-probe.so
python3 scripts/profile-http-allocators.py \
  --server /path/to/instrumented/offscript-http \
  --burst-client /path/to/http-idle-load \
  --probe target/native-allocator-probe.so \
  --allocators /path/to/allocators.json --engines wasm \
  --output target/allocator-profiles-new --deno /path/to/deno
python3 scripts/test-http-memory-profile.py
```

Standalone Wasmtime probes link the Wasmtime rlib from the corresponding release
build's Cargo JSON artifact manifest; use the same Rust toolchain and dependency
directory as that build. They do not add a server CLI option:

```sh
rustc --edition=2024 scripts/wasmtime-memory-controls.rs \
  -L dependency=target/release/deps \
  --extern wasmtime=/path/to/libwasmtime-HASH.rlib \
  -o target/wasmtime-memory-controls
target/wasmtime-memory-controls 65536
target/wasmtime-memory-controls 262144
target/wasmtime-memory-controls 1048576
```

## Compiled-in default (2026-10-26)

The CLI and HTTP server now install `tikv-jemallocator` 0.7.0 on Linux, using
the locked jemalloc-sys 0.7.1 / jemalloc 5.3.1. The startup configuration enables
background threads and sets both dirty and muzzy decay to 1,000 milliseconds.
The configuration is immutable static storage read during allocator startup,
so it takes effect before `main` without modifying environment variables or
adding work to the request path. The decay periods are allocator heuristics,
not deadlines guaranteeing every freed byte returns within one second.

The default Cargo feature is `jemalloc`. `--no-default-features` selects the
system allocator. Other operating systems retain `System`. The global allocator
is installed only in the two executables: a host embedding the Rust library
keeps control of its own process allocator. The external load generators are
unchanged. Diagnostic builds wrap the selected allocator, so requested-byte
tracking also works with jemalloc in both executables.

This integration deliberately keeps jemalloc's C symbols prefixed. It replaces
Rust allocations, while direct C allocations (including QuickJS's own heap)
retain their existing allocator. This differs from the earlier `LD_PRELOAD`
experiment, which replaced both. Wasmtime's direct guest/code mappings also
remain separate. The effective configuration is verified through `mallctl`,
and the actual compiled binaries are compared with a fresh glibc control below.

`_RJEM_MALLOC_CONF` can override startup policy, for example:

```sh
_RJEM_MALLOC_CONF=dirty_decay_ms:2000,muzzy_decay_ms:2000 offscript serve app.js
```

`MALLOC_CONF` configures an unprefixed C allocator and does not override this
Rust allocator. The historical `--native-heap-idle-ms` option calls glibc's
`malloc_trim`, so it is rejected when the jemalloc feature is enabled; it remains
available in Linux/glibc system-allocator builds. Wasm's `--gc-idle-ms` policy is
independent and remains enabled as before.

Integration artifacts are in `target/http-jemalloc-default/`. Unlike the earlier
preload experiment, the new matrix selects explicit server binaries using the
benchmark's optional per-configuration `server` field. It clears allocator
environment overrides and uses no preload libraries or diagnostic instrumentation.

### Integration measurements

Three fresh processes per workload/configuration, two Wasm workers, 2 MiB initial
GC heaps per worker, 0.5 s warmup, 5 s oha load, and two persistent-client bursts
for gateway/proxy. Compilation stays in a separate child. The two configurations
alternate order between workloads, but repeat the same order within a workload
across rounds; these short runs on a shared host do not establish precise small
throughput changes. No builds, tests or profilers overlap the timing runs.

Each arrow is **glibc → compiled-in jemalloc with background decay**. RSS is MiB.
End-of-load RSS is a sample immediately after oha completes, not peak memory.
Idle RSS follows 2.25 seconds idle with oha's connections closed.

| Workload / clients | RPS | p99 ms | End-of-load RSS | Idle RSS |
|---|---:|---:|---:|---:|
| Products / 32 | 27,401 → 27,741 | 2.05 → 2.01 | 20.66 → 22.77 | 17.09 → 18.24 |
| JSON / 128 | 1,650 → 1,656 | 83.19 → 82.42 | 24.16 → 24.55 | 20.59 → 20.09 |
| Gateway / 128 | 4,990 → 5,392 | 42.50 → 38.92 | 42.66 → 49.71 | 30.27 → 30.64 |
| Proxy / 128 | 780 → 776 | 201.46 → 207.01 | 96.32 → 102.24 | 88.74 → 41.79 |

The separate persistent client retains all 128 connections across idle. Burst
medians are first aggregated per process, then across the three processes:

| Workload | Burst RPS | Burst p99 ms | Idle RSS, connections open | First request after idle, ms |
|---|---:|---:|---:|---:|
| Gateway | 5,183 → 5,324 | 40.92 → 39.45 | 31.36 → 31.88 | 7.41 → 7.39 |
| Proxy | 764 → 763 | 212.82 → 206.65 | 90.44 → 59.23 | 3.74 → 3.87 |

The integration reproduces the proxy retention improvement: idle RSS falls
52.9% after client disconnect or 34.5% with persistent connections. Proxy burst
throughput is effectively unchanged; steady p99 is slightly higher and burst
p99 lower. Products pays about 1.15 MiB more idle RSS, and gateway/proxy have
higher end-of-load samples. Gateway's measured throughput improves, but this is
a short comparison rather than a universal speedup claim. The allocator is now
the default as requested, accepting these measured tradeoffs.

The HTTP executable grows by 881,752 bytes (0.84 MiB); this is native executable
size, not Wasm program size. No compiler or guest-runtime optimization changed.
The release binary and timed server hashes match. Validation passes 36 combined
policy/HTTP/CLI tests, one allocator-tracking test, two glibc fallback tests, and
an instrumented HTTP smoke check confirming active live-byte tracking. Effective
configuration is verified both through `mallctl` and startup configuration
output from both production executables. All 24 steady trials and 24 persistent
bursts pass response, resource-drain and socket-retention checks.

- [Integration benchmark summary](../../target/http-jemalloc-default/summary.json)
- [Full integration matrix](../../target/http-jemalloc-default/matrix/report.json)
- [Integration validation and hashes](../../target/http-jemalloc-default/validation.json)
- [Executable allocator configuration](../../src/bin/shared/allocator.rs)
- [Effective-policy regression tests](../../tests/native_allocator.rs)
