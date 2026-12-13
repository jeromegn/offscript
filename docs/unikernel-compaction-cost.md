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

## Avoiding redundant spill

SlateDB `b17723b9` watches the upload of the oldest eligible table. New
progress can extend the initial wait by up to 200 ms. A blocked single PUT
can lend its complete SST to the spill worker. This avoids a second encode.
The worker still needs a separate encode for a stalled multipart upload,
a queued table, a sharded table or a table with blob packs. See the
[storage settings](unikernel-local-wal.md#local-spill-under-pressure).

We repeated the normal 64 MiB configuration above with spill enabled,
alternating five pairs per workload against `e293dd65`. The hot set cycles
through 4 MiB. The host load average fell from about 13 to 8. These are
medians. CPU counts the full process, including warmup, drain and the final
data check. Elapsed time covers the measured write loop only.

| Workload | Attempts | Local MiB | CPU ms | Elapsed ms | p99 µs | Max ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Hot | 0 → 0 | 0 → 0 | 1288 → 1291 | 716 → 717 | 130 → 120 | 3.7 → 2.7 |
| Cycle | 10 → 0 | 420 → 0 | 4461 → 3653 | 1495 → 1499 | 160 → 179 | 111.1 → 112.4 |
| Append | 10 → 0 | 414 → 0 | 5957 → 4988 | 1496 → 1429 | 237 → 185 | 108.1 → 105.1 |

Local MiB here uses Linux `write_bytes`. Linux also reported 418 and
412 MiB canceled before the change for cycle and append respectively.
All 15 new runs recorded zero spill attempts and zero local writeback
bytes. This measures work avoided in the host kernel. Physical SSD
traffic remains unknown.

Median SST ratios stayed at 0.084, 1.244 and 2.281. Every run produced
10,240 WAL records totaling 677,724,160 bytes. Cycle and append still
hit the memory limit nine times each. We kept all memory limits, the L0
target and the compaction settings. Peak RSS medians in MiB were 958 → 960,
2829 → 2782 and 3491 → 3530. The in-process store dominates this metric.

### Delayed storage and recovery

With the [900 ms delayed store](unikernel-pressure-spill.md#delayed-remote-writes),
the new build reused the single PUT in all five repeated-page runs. With
distinct pages it spilled the full 33 MiB table in all five multipart runs.
Median waits for the second tenant were 65 µs and 58.7 ms respectively.
The timing depends on when the second tenant arrives relative to the spill.
An earlier series during compilation gave 75 µs and 66.7 ms.

The selected suites passed 1,403 SlateDB, 13 Greff and 37 regular Offscript
storage tests. The opt-in retention, idle publication, clone and cross-cell
migration probes passed too. Tests cover a blocked single PUT, a stalled
multipart completion, retries, bounded waiting, loss of scratch files,
snapshots, quota exhaustion and recovery from the WAL.

### Synced local WAL

We ran Offscript's `measure_volume_commits` against one local peer, with
30 alternating pairs and 16 rounds per workload. Every sample generated
16 WAL records. The eight-writer case waits for all eight volume commits.
The two middle timing columns show medians across runs. Worst includes
every round. All times use milliseconds.

| Writers | Bytes each | WAL bytes | Median | Run max | Worst |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 512 | 2005 → 2005 | 5.665 → 5.6885 | 5.774 → 5.794 | 7.395 → 12.918 |
| 1 | 4096 | 1917 → 1917 | 5.6705 → 5.6815 | 5.792 → 5.800 | 6.685 → 13.297 |
| 1 | 65536 | 7018 → 7018 | 5.676 → 5.6765 | 5.7965 → 5.8515 | 7.301 → 13.099 |
| 8 | 4096 | 10040 → 10038 | 5.704 → 5.6905 | 5.8605 → 5.783 | 9.605 → 8.597 |

The largest median shift was 0.42%. All three new single-writer maxima
came from the same run in the first ten pairs. No round in the 20 extra
pairs exceeded 10 ms. These short runs cannot rule out a tail regression.

GNU `size` reported 46,412 additional text bytes for the SlateDB benchmark
and 124,256 for the Offscript test executable. These are optimized test
builds. We did not measure the release CLI.

## Adaptive freezing

SlateDB `5e5fdf51` lets a writer reserve space for incoming writes while
frozen tables upload. Greff `2f75ccd75` pins that version. Only the
Offscript local WAL cell opts in. The [policy](unikernel-local-wal.md#leave-memory-for-writes-during-uploads)
uses 24 and 64 MiB targets within the same 96 MiB admission threshold.
It adds one optional byte counter per database under the existing lock.
It adds no per-key work, timers, queues, copies of user data or threads.
The uploader must still keep a readable copy until publication or spill.

### Sustained writes

We alternated five pairs per pattern on CPUs 9–12. Each process wrote
128 MiB to warm up, then another 640 MiB in 64 KiB batches. The host
was busy. Its one-minute load average went from 22 to 20 on 32 logical
CPUs. The baseline uses `b17723b9`, fixed 64 MiB tables and a minimum
of four compaction inputs. The new cell uses adaptive freezing and a
minimum of six. Both use the same eight-input maximum, trigger of 12,
20-file cap, two uploaders, four Tokio workers and 4 GiB spill quota.

The table gives medians across runs. Max is the slowest batch per run.
The write loop excludes the final drain. SST bytes include compaction
through the drain and exclude the WAL. Each run checked the final ordered
scan and wrote 10,240 WAL objects totaling 677,724,160 bytes.

| Pattern | Writer waits | Loop ms | p50 µs | p99 µs | Max ms | SST bytes per byte |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Cycle over 64 MiB | 9 → 0 | 1971 → 1186 | 95 → 97 | 428 → 740 | 133.5 → 7.2 | 1.348 → 1.451 |
| Append | 9 → 0 | 2006 → 1233 | 96 → 94 | 537 → 925 | 127.3 → 5.8 | 2.281 → 1.950 |
| Hot 4 MiB | 0 → 0 | 1059 → 1062 | 91 → 93 | 226 → 234 | 3.1 → 4.3 | 0.084 → 0.084 |
| 7/8 to one tenant | 0 → 0 | 1011 → 1094 | 83 → 97 | 241 → 252 | 5.7 → 5.7 | 0.296 → 0.296 |

None of the 20 new runs hit memory backpressure, the L0 cap or spill.
The worst single write across them took 9.4 ms. More of the compaction
work overlapped writes. On cycle, the median count of batches over 1 ms
went from 38 to 68. On append it went from 55 to 91. A lower worst
pause came with more smaller delays.

| Pattern | CPU ms | Peak RSS MiB | Initial SST uploads | Manifest uploads | Live SST MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Cycle | 5079 → 5565 | 2857 → 2832 | 11 → 28 | 17 → 34 | 198 → 331 |
| Append | 6664 → 6697 | 3476 → 3286 | 11 → 28 | 17 → 33 | 794 → 794 |
| Hot | 1889 → 1901 | 970 → 984 | 11 → 11 | 16 → 16 | 8 → 8 |
| Skew | 2283 → 2283 | 1211 → 1216 | 11 → 11 | 16 → 16 | 100 → 100 |

CPU and RSS include warmup, drain, verification and the in-memory store.
The store keeps obsolete objects. Initial upload counts include multipart
uploads as one object each. The reader can still have more work after the
drain. Cycle ended with five sorted runs instead of three. Append ended
with four L0 files and four runs instead of zero and three. We did not
measure read latency. The run boundaries affect both live and uploaded bytes.

### Why these settings

A fixed 24 MiB target also removed the waits in a three-run sweep. It
increased the hot overwrite ratio from 0.084 to 0.220. Keeping the larger
target when uploads catch up avoided that cost in the sustained hot test.

We also tested the adaptive policy with 256 MiB warmup and 1,280 MiB of
writes. This pilot used the same decision logic before moving the opt-in
from settings to the builder. Each row gives medians of three runs.
Compilation overlapped the last part of this sweep.

| Workload | Minimum inputs | SST bytes per byte | p99 µs | Max ms |
| --- | ---: | ---: | ---: | ---: |
| Cycle, fixed | 4 | 1.244 | 203 | 121.9 |
| Cycle, adaptive | 4 | 1.555 | 761 | 7.0 |
| Cycle, adaptive | 6 | 1.503 | 760 | 4.7 |
| Append, fixed | 4 | 3.317 | 192 | 131.2 |
| Append, adaptive | 4 | 3.287 | 1072 | 6.5 |
| Append, adaptive | 6 | 2.974 | 896 | 7.2 |

One adaptive append run with six inputs hit memory backpressure once.
The slowest batch in that run took 4.6 ms. With 12 maximum inputs,
one shorter append pilot hit the L0 limit three times. We kept eight.

### When waits remain

* **Change in load.** After 128 MiB of hot overwrites the target was
  already 64 MiB. Switching to cycle or append for 640 MiB triggered
  one or two writer waits in each of six adaptive runs. The median
  worst batch took 110 ms for cycle and 114 ms for append. With fixed
  tables each run had nine waits. Feedback arrives only when an upload
  finishes, so it cannot prevent the first long pause.
* **Slow object storage.** With a 900 ms delay, 94 one-MiB batches from
  tenant A and a healthy WAL, we measured a single page commit by tenant B.
  For distinct pages the median wait over five pairs fell from 281.5 to
  51.6 ms. The spill file fell from 65.1 to 24.8 MiB. For repeated pages
  both reused a 1.03 MiB upload and median waits were 67 and 62 µs.
  The test verified the latest data for both tenants and drained spill.
  It disables compaction and uses a 256 MiB scratch quota.
* **Sustained overload.** The WAL, memory, spill and L0 limits still
  apply to the shared database. A long outage can exhaust space.

### Reproduce

See `docs/compaction-pressure.md` in the SlateDB checkout at `5e5fdf51`. With
the optimized examples on the path and a fresh private scratch directory,
run one process at a time. Use `ADAPTIVE=false MIN_IN=4` for the control.

```sh
export SPILL_DIR="$(mktemp -d)" L0_MIB=64 BUFFER_MIB=96 OUTPUT_KIB=32768
export WARM_MIB=128 WRITE_MIB=640 ADAPTIVE=true MIN_IN=6
for pattern in cycle append hot skew; do
    taskset -c 9-12 compaction_pressure "$pattern"
done
WARM_MODE=hot taskset -c 9-12 compaction_pressure append
PUBLICATION_SPILL_DIR="$SPILL_DIR" DISTINCT_PAGES=1 taskset -c 9-12 spill_pressure 900
```

### Synced WAL and verification

The [local commit probe](unikernel-local-wal.md#tenant-scopes-and-wal-traffic)
ran 30 alternating pairs against Offscript `30c86c5b5`. Each sample
covers 16 rounds, waiting for all writers. The table reports median
payload, median ninth-fastest round, median slowest round and the
worst single round. Times use milliseconds. These small runs check
ordinary commit overhead. They do not fill a table.

| Writers | Bytes each | WAL bytes | Median | Run max | Worst |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 512 | 2005 → 2005 | 5.841 → 5.876 | 6.4365 → 6.6385 | 10.323 → 9.193 |
| 1 | 4096 | 1917 → 1917 | 5.816 → 5.825 | 7.031 → 6.196 | 14.822 → 15.512 |
| 1 | 65536 | 7018 → 7018 | 5.86 → 5.8915 | 6.5225 → 7.589 | 18.327 → 11.97 |
| 8 | 4096 | 10045 → 10045 | 5.8895 → 5.8815 | 8.1225 → 6.4525 | 12.413 → 12.614 |

The largest median shift was 0.6%. Single-writer samples all wrote 16
records. With eight writers, five baseline samples and six new samples
used more than 16 records. Totals were 485 and 488 for the same 480
rounds. The host load average ranged from 20 to 25. Scheduling affects
grouping. The short runs do not establish a change in tail latency.

GNU `size` reported 160 more text bytes for the optimized SlateDB example
and 16,140 fewer for the Offscript test binary. Both include test or
benchmark code. We did not measure the release executable.

The selected suites passed 1,483 SlateDB, 13 Greff and 37 Offscript tests.
An existing compactor drain race test timed out once with adaptive freezing
off. Both cases passed alone and the full selection passed twice on rerun.
Offscript's four extra retention, idle publication, clone and migration
probes passed. These tests use local storage or in-memory stores.
