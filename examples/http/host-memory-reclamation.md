# Native allocation tracing and idle reclamation

These focused diagnostics use the same frozen binaries as the detailed memory matrix. They change no runtime allocation or idle-reclamation policy. Production server SHA-256: `ec337751fff23c30f7b8402a6bb707694c08f74eb48dcf70088f5046e4c49ee1`. Rust-allocation-counter server SHA-256: `7c877d726f870de139de740b7dac8b4a6e3adb09a81913b8fc009ace45d44f81`.

## Current malloc stack traces

Heaptrack records native malloc/free/realloc events and stacks. Two workers, 128 keepalive clients, 1,000 requests per case, separate compiler process, ordinary idle-GC policy. Each row partitions allocations at the same global malloc peak. Wasm GC mappings and linear memory are outside these malloc totals; profiler-overhead RSS is not a performance measurement. Read-buffer stacks contain Hyper `poll_read_from_io` leading into `BytesMut::reserve_inner`; gateway peaks also include client channels, connection state and request tasks.

| Workload | Engine | Native malloc peak MiB | HTTP read buffers MiB | Read-buffer share | Other malloc MiB |
|---|---|---:|---:|---:|---:|
| proxy | wasm | 63.51 | 56.25 | 88.6% | 7.26 |
| proxy | quickjs | 70.68 | 61.50 | 87.0% | 9.18 |
| gateway | wasm | 13.45 | 4.12 | 30.6% | 9.33 |
| gateway | quickjs | 19.89 | 5.00 | 25.1% | 14.89 |

## One-shot native allocator trim

Two fresh-process rounds per engine/workload; 128 clients, two workers, initial Wasm GC heap 2 MiB each, 0.5 seconds warmup and five seconds of traffic. After resources drained, wait three seconds for existing idle GC. Sample, wait 300 ms, sample a no-op control, call `malloc_trim(0)` once, then sample again. A private Unix-socket probe runs the operation on a dedicated thread, not a signal handler; it invokes `malloc_info` for all allocator arenas. Only these launched test processes preload the probe. The compiler child skips its initialization.

| Workload | Engine | Idle RSS before trim MiB | After trim MiB | Released MiB | Trim time ms | Rust requested live before/after MiB |
|---|---|---:|---:|---:|---:|---:|
| proxy | wasm | 88.80 | 39.27 | 49.53 | 3.32 | 20.08 / 20.08 |
| proxy | quickjs | 89.87 | 37.18 | 52.69 | 3.36 | 18.76 / 18.76 |
| gateway | wasm | 30.57 | 26.67 | 3.90 | 0.79 | 9.03 / 9.03 |
| gateway | quickjs | 33.46 | 27.04 | 6.42 | 0.91 | 7.00 / 7.00 |

All no-op controls had zero RSS change. Guest GC/linear residency and GC collection counts were unchanged across trimming. Rust outstanding requested-byte counts were unchanged as well. Each process successfully served and validated another 256 requests plus full-body checks afterward. Across traces and trim runs, 99,765 load/warmup/resume requests were validated.

The proxy result demonstrates substantial allocator-retained resident memory. In the first Offscript proxy run, glibc reported about 52.6 MiB of free arena chunks before trimming. Its logical arena size barely changed afterward while process RSS fell by 48.5 MiB: freed physical backing can be returned without giving up most virtual capacity. Free-chunk totals are not exact reclaimable RSS, since partially occupied pages, caches and metadata constrain release.

These one-shot diagnostics did not change the production default. The subsequent
idle-policy experiment adds opt-in `--native-heap-idle-ms 1000` to both CLIs;
`0` remains the default. A trim may contend on allocator locks and later
allocations can fault discarded pages back in, so idle savings alone do not
establish loaded-memory or throughput improvements. The policy benchmark uses
the same binary with trimming off/on for both engines, and tests repeated
bursts with connections kept open across idle pauses.
See [the implementation, benchmark and results](idle-native-trim.md).

## Kernel reclaim semantics

A Rust value being dropped can make a block free inside glibc while its pages remain mapped and resident. The kernel does not interpret allocator free lists. To discard those anonymous pages safely, the allocator must release or advise them, e.g. `malloc_trim` uses `sbrk`/`madvise`. Otherwise anonymous data can be evicted to swap if available; swapping is not the same as recognizing unused blocks. Live buffers still need their contents preserved. Clean disk-backed executable/library pages can be discarded and reloaded. The compiled module here is a RAM-backed memfd, so it should not be treated as ordinary disk-backed page cache.

- [glibc allocation tunables](https://sourceware.org/glibc/manual/latest/html_node/Memory-Allocation-Tunables.html)
- [malloc_trim semantics](https://man7.org/linux/man-pages/man3/malloc_trim.3.html)
- [Linux anonymous memory and reclaim](https://www.kernel.org/doc/html/latest/admin-guide/mm/concepts.html)
- [Heaptrack](https://github.com/KDE/heaptrack)
- [Linux tmpfs](https://www.kernel.org/doc/html/latest/filesystems/tmpfs.html) and [memfd](https://man7.org/linux/man-pages/man2/memfd_create.2.html)

## Portable Wasm versus native compiled image

The gateway remains approximately 640 KiB of portable Wasm (about 0.625 MiB). An earlier checkpoint was 569,744 bytes / 556.4 KiB: the current file is about 15% larger than that checkpoint. That is real growth across feature/runtime/optimization work, but this experiment does not attribute every added byte to a particular change. The earlier memory table's approximately 3.34 MiB was **resident Wasmtime-generated machine code and metadata**, not the portable Wasm file. The full serialized native image is about 3.71 MiB. Recent inlining controls reduced that native image from about 5.00 MiB to 3.71 MiB; they did not enlarge the portable artifact by that amount.

Raw data and reproduction: [summary](../../target/http-host-reclaim/summary.json), [trim snapshots and allocator XML](../../target/http-host-reclaim/trim-results.json), [probe source](../../target/http-host-reclaim/probe.c), [trim driver](../../target/http-host-reclaim/run-trim.py), and [native trace driver](../../target/http-host-reclaim/native-profile.py). Each `native-current-*` directory contains raw/interpreted traces, top allocation stacks and global-peak stacks. Heaptrack retained-at-shutdown labels are not by themselves proof of a leak.
