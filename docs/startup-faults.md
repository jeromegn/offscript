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
unless asked). `FERROSCRIPT_GC_HUGEPAGES=0` turns it off.

Per run, mean of 50 (two passes, off -> on):

| Run | Minor faults | User ms | Sys ms | Wall ms (median) | Peak RssAnon KiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| warm page | 8,073 / 8,077 -> 7,136 / 7,136 | 22.4 / 20.8 -> 21.2 / 21.1 | 16.0 / 14.5 -> 15.2 / 13.3 | 39.1 / 35.8 -> 35.3 / 34.9 | 30,936 -> 31,264 |
| warm burst | 4,160 / 4,049 -> 2,539 / 2,524 | 33.6 / 31.8 -> 30.8 / 30.7 | 9.9 / 8.3 -> 7.8 / 7.4 | 39.2 / 36.9 -> 34.7 / 34.5 | 13,812 -> 14,056 |

Long runs (three each): app-objects 0.46 -> 0.46 s, peak RSS 37.7 ->
36.9-38.3 MiB, minor faults 3,055 -> 1,523; tooling-acorn 0.61-0.63 ->
0.61-0.63 s, peak RSS 77.1 -> 77.4-77.8 MiB, faults 13,370 -> 7,246.
