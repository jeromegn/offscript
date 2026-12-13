# What early compaction costs

Keep the 12-file wake and the 20-file limit. A smaller test reproduces the
tradeoff that the [first pressure test](unikernel-pressure-spill.md) could
only estimate from a directory listing. At Offscript's table sizes another
limit dominates the slowest writes.

## The cost of waking early

A single tenant rewrites 16 pages in 64 KiB batches. We warm up with 32 MiB,
then measure 128 MiB. Each batch waits for WAL durability. We use one worker,
a 1 MiB L0 target, an 8 MiB memory threshold, an eight-file cap, 50 ms polls
and a 256 MiB output target. These are medians of seven alternating runs.

| Metric | Timer only | Wake at six |
| --- | ---: | ---: |
| Time to write (ms) | 858 | 142 |
| p99 write (µs) | 193 | 153 |
| Slowest write (µs) | 94,164 | 303 |
| Write backpressure events | 15 | 0 |
| Initial SST upload (MiB) | 8.32 | 8.32 |
| Compaction upload (MiB) | 1.17 | 1.89 |
| Compaction uploads | 18 | 29 |
| Manifest uploads | 165 | 192 |
| SST bytes per logical byte | 0.074 | 0.080 |

Starting earlier gave each L0 merge fewer inputs. The scheduler proposed 22
L0 jobs instead of 16. The extra 0.72 MiB amounts to 0.56% of the logical
payload, or about 7.5% more total SST traffic. The median estimated live
size was 203,172 bytes in both cases. Each wrote 2,048 WAL objects
totalling 135,544,832 bytes.
Overwrites within each memtable explain the low SST ratios.

## Where writes still wait

The next runs use 64 tenants, two workers, the 20-file cap, the 96 MiB
admission threshold, 32 MiB output files and a 4 GiB local spill budget.
Each run warms up with 128 MiB and measures another 640 MiB. The cycle
workload overwrites 64 MiB in rotation. Append always uses fresh keys.
These are medians of four runs. Max is the median slowest write in each run.

| Workload | L0 MiB | Scheduling | p99 µs | Max ms | SST bytes / byte | Local writes MiB |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| Cycle | 64 | Normal | 313 | 103.1 | 1.24 | 410 |
| Cycle | 64 | Deferred | 105 | 104.1 | 1.24 | 415 |
| Cycle | 32 | Normal | 810 | 6.5 | 1.45 | 50 |
| Append | 64 | Normal | 302 | 103.6 | 2.28 | 415 |
| Append | 64 | Deferred | 107 | 107.5 | 2.28 | 399 |
| Append | 32 | Normal | 891 | 4.6 | 3.32 | 43 |

Normal uses a one-second poll and wakes at 12 files. Deferred disables the
wake and uses a 60-second poll. No compaction bytes went out during the
deferred write loops. Separate checks also confirmed zero job proposals
before the final drain. The drain counts towards upload bytes in all runs.

All 64 MiB cases recorded nine writer waits and zero L0 limit events. A full
frozen table leaves about 32 MiB for new writes while the uploader processes
it. The writer reached the 96 MiB limit before the uploader finished.
Concurrent compaction still raised p99. Removing it did little for the worst
pause. Halving the table size cut the worst pause, increased p99 and wrote
more SST data. Every configuration wrote 10,240 WAL objects for 646.33 MiB.

Local writes use the Linux process counter `wchar`. The only application
files on disk during the loop are spill files. At 64 MiB the spill worker
started ten encodes per measured window. Remote uploads won the races. The
installed spill counter stayed at zero. Linux charged roughly 400 MiB to
writeback and reported nearly as many canceled bytes. This costs CPU and
page cache. These counters cannot establish physical NVMe traffic.

## Why the defaults stay

- Increasing the merge limit from eight to 12 reduced rewrites in a scaled
  1 MiB test. At 64 MiB the timer often ran first. With spill off, three
  runs per workload, 256 MiB warmup and 1,280 MiB measured, the median
  compaction output stayed at 265 MiB for cycle and 2,919 MiB for append.
  We cut read-ahead tasks per input from four to two for the wider merges.
- With spill enabled and the same longer window, a 32 MiB table with 12
  inputs raised total SST traffic from 0.081 to 0.149 bytes per byte for
  a 4 MiB hot set. A larger 192 MiB admission budget with 64 MiB tables
  kept the hot ratio at 0.081. It cut the median maximum for cycle and
  append to about 5 ms, but doubled the shared database's memory allowance.
  The budget covers estimated unflushed bytes. Peak process memory also
  includes upload buffers, cache and other allocations.
- An experimental check against the new manifest after compaction avoided
  small follow-up jobs. On a 528 MiB append test with 1 MiB tables it raised
  median compaction output from 1,620 to 1,733 MiB. We discarded the change.

## Reproduce the measurements

Use the SlateDB example `compaction_pressure` at `e293dd654b` and its guide
`docs/compaction-pressure.md`. We used the optimized agent build with
`--no-default-features --features foyer`, CPUs 9–12 and four Tokio threads.
We rotated configuration order and ran one benchmark process at a time.
Every run checked the final keys and page contents. The example waits for
the scheduler to run out of eligible work at each phase boundary. Residual
runs can differ. Finite windows can land on different merge boundaries.

The workload saturates a single writer against in-memory WAL and object
stores. The WAL has no network or fsync delay. The test bypasses the VM,
Greff quorum and volume write buffer. It measures SlateDB pressure and
upload costs. It cannot predict application latency or host RAM per tenant.
