# Shared local WAL follow-up, 12 December 2026

This follows the [initial 128-tenant tests](unikernel-local-wal-load.md).
All fixtures used independent 8 MiB volumes in one shared cell, a synced
local Greff peer, XFS and a local filesystem object store. Each experiment
copied the same seeded 128-volume state. Guests checked `fd_sync` before
replying. Clients verified tenant-specific data before and after killing and
restarting the deploy process. The 128-tenant tests used four logical CPUs
for deploy and two separate CPUs for the client. Other users and builds
were active. Results are observations on this host, with no guarantee on
tail latency.

## Background compaction

The [Greff cell builder](https://github.com/jeromegn/blobtree/blob/15d48b8004e7b30accbb481a74e093c6b8cd132a/crates/greff-core/src/database.rs#L2218-L2281)
uses the fork's size-tiered scheduler with `quiet_embedded` enabled.
I found no separate scheduler named Safekeeper in this path. The WAL
peers handle durability. SlateDB handles compaction. The previous prototype
ran background compaction too, but used the default polling path and
eight L0 slots. The earlier 250 ms experiment shortened the coordinator
poll only. The worker still had a five-second polling interval.

[Embedded compaction](https://github.com/greffcloud/slatedb/blob/384b4f593e14342cb914e05b848911bc7d17d088/slatedb/src/compactor/quiet.rs)
coordinates in-process jobs and delivers manifest updates without waiting
for the next external poll. The change also sets the worker poll, limits
background concurrency and output buffers and adopts Greff's 20-slot
L0 limits. The 96 MiB unflushed threshold and 64 MiB memtable target
are unchanged. This is a subset of Greff's configuration. There is no
tenant-drop filter or tree segmentation here.

| Embedded, before adding the cache | Synced writes | Peak L0 sampled | Writes/s | Slowest request |
|---|---:|---:|---:|---:|
| Eight slots | 76,800 | 5 | 6,708 | 94 ms |
| Twenty slots | 153,600 | 4 | 6,327 | 134 ms |

The previous 5 s polling runs hit 5.45–9.45 s for the slowest request.
The eight-slot comparison shows that extra slots alone cannot explain
the improvement. Several settings changed together. The 250 ms sampler
can miss short peaks. When compaction falls far enough behind, the L0 and
memory limits will still apply backpressure by design.

## Shared worker budget with the mmap cache

Each write run issued 76,800 synced 512 B overwrites, ten per guest
per batch, 60 batches. Each read run fetched 48 KiB per guest, 4,096
requests per pass after publication, three passes. All runs below used
two vCPU permits. Peak Tokio counts include two async workers. The two
WAL I/O workers and KVM kernel tasks are counted separately.

| Blocking limit | Peak Tokio threads | Writes/s | Slowest write per run | Published reads/s | Peak write-run RSS |
|---|---:|---:|---:|---:|---:|
| 8 | 10 | 5,822 / 6,237 | 884 / 128 ms | 6,668–7,511 | 739 / 815 MiB |
| 16 | 18 | 5,826 / 7,065 | 450 / 98 ms | 8,739–9,132 | 722 / 797 MiB |
| 512 (Tokio default) | 40 | 5,169 | 599 ms | 7,507–8,741 | 807 MiB |

The 16-worker setting gave the best observed read rate with spare capacity
for disk work. The sample size and host load preclude a precise ranking.
The CLI reserves headroom when selecting its default vCPU count. Explicit
large vCPU requests increase the limit. Tokio's blocking threads can be
waiting for I/O or idle, so total thread count is a poor CPU measure.

The 884 ms outlier occurred with two L0 files and a jump in cumulative
quorum wait. The old multi-second stalls coincided with eight L0 files
at the cap. These results still warrant measuring disk latency separately.

## Cache and memory

All three worker settings served the 6 MiB working set after publication
with zero additional read syscalls in the measured passes. The previous
OS-cache-only runs delivered 1,075–1,104 requests/s. At the 16-worker
limit, median reads took 13.8–14.5 ms. Foyer alone previously delivered
8,830–9,641 requests/s. The mmap data tier gets close while letting
Linux reclaim its pages. The new CLI includes a 4 MiB heap metadata tier
and a heap index for the 32 MiB file cache. The stripped test262 profile
binary went from 109,284,080 to 109,651,312 bytes (+359 KiB).

With 384 KiB per guest (48 MiB total), all reads and restart checks
passed. Three post-publication passes of 256 reads each reached 876–963
requests/s with p99 of 234–261 ms. The process issued 18,336 read calls
across those passes. The OS served them from memory. RSS peaked at
1,019 MiB including the VMs, larger guest buffers and the storage stack.
This workload exercises cache eviction, with a different request size
from the 48 KiB test.

## Opening a writer and replaying the WAL

32 tenants sent 96 writes and 288 reads per second for 19 seconds,
then stopped. All 1,824 writes were newer than the manifest when the
server was killed. There were 1,087 WAL flushes in the writing phase.
A fresh copy of that same state was used for each instrumented reopen.

* A traced database open took 8.729 s. The WAL files were opened with
  `O_DIRECT | O_DSYNC`. The 1,089 successful `pwrite64` calls on those
  files took 8.234 s in total (94% of open time, median 5.84 ms each).
  The calls were serialized. Counting only `fsync` and `fdatasync`
  would miss these synchronous writes.
* An untraced open took 9.502 s. An earlier run under load took 15.93 s.
  These times exclude guest startup. The database reported durable
  sequence 2,208 and published sequence 384 at open.
* [Greff writer recovery](https://github.com/jeromegn/blobtree/blob/15d48b8004e7b30accbb481a74e093c6b8cd132a/crates/greff-wal/src/recovery.rs#L1-L35)
  fences prior writers, chooses the tail, durably appends it under the
  new epoch and seals it. The peer serializes appends to its log even
  when the recovery pipeline submits several requests. SlateDB replays
  the resulting rows. Disabling replay or weakening sync would break
  the recovery contract. Coalescing durable appends during recovery is
  the next experiment for Greff. It needs tests for a crash partway
  through a group, fencing and a second reopen.
* In a separate 23-second test with a one-second publication target and
  embedded compaction, maximum sampled backlog was 97 writes. This
  was a noisy run with p99 write latency of 383 ms. The prototype keeps
  the default 20 s / 32 MiB publication triggers. A target interval
  alone cannot bound recovery time.

## Final binaries and checks

The following runs used clean test262-profile builds without benchmark
overrides. They used copies of the same seed as the diagnostic builds.
The earlier comparison included two vCPU permits on the old binary.
The new default ran with CPU affinity limited to four logical CPUs.
The longer run explicitly set two permits. Times include inter-batch gaps.

| Build | Sync writes | Writes/s | Slowest request | Peak Tokio tasks | Peak process RSS |
|---|---:|---:|---:|---:|---:|
| Before, two vCPU permits | 76,800 | 3,418 | 4,369 ms | 90 | 837 MiB |
| Updated, default permits | 76,800 | 5,968 | 130 ms | 18 | 717 MiB |
| Updated, two vCPU permits | 192,000 | 5,554 | 615 ms | 18 | 786 MiB |

In the final mixed test, reader p99 was 3.75 ms with no writers,
2.65 ms with one busy writer, 2.72 ms with eight and 4.53 ms with none
again. Each reader targeted 25 requests/s. There was one outstanding
request per guest. These tests cannot predict open-loop overload behavior.

A separate reopen test requested eviction of only the stopped test
instance's cache files. Linux reported 512 of 3,072 mapped pages
nonresident before opening. All 128 guests read the correct data and
4,096 subsequent reads reached 8,768/s. This was a partially cold test.
It did not measure reactor stall time or isolate the cost of a page fault.

All 18 workload runs passed 2,112 final-value checks after process kills,
including the baseline and repeated checks of the same volume identities.
The tests cover same-host process recovery. They do not simulate power
loss, a networked quorum or cross-host migration. The targeted Rust run
passed 25 storage and deploy tests. Two long-running timing probes
remained ignored.
