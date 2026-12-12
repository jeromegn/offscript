# Shared volume load tests, 12 December 2026

These tests exercised [the local WAL prototype](unikernel-local-wal.md)
at `d5a9186ca`. Two results matter most for a shared host. A full first
level of SST files (L0) coincided with seconds of stalled writes across the
database. Repeated reads from published SSTs also cost much more than reads
from memtables, even when Linux served every read from memory.

## Scaling the active tenant count

Each tenant ran a separate KVM guest with its own 8 MiB volume and HTTP
connection. All tenants used the same deploy process, SlateDB writer,
compactor and synced local Greff peer with two WAL I/O workers. The guest
replaced a file, checked `fd_sync` and returned success. Times include the
loopback HTTP round trip. There was one request in flight per active tenant.

| Active tenants | Idle RSS / anonymous MiB | Peak RSS MiB | 512 B sync writes/s | p50 / p99 ms | 48 KiB sync writes/s | p50 / p99 ms |
|---:|---:|---:|---:|---:|---:|---:|
| 8 | 96 / 71 | 159 | 611–965 | 7.9–12.9 / 19–25 | 792–1,067 | 7.1–7.4 / 24–26 |
| 32 | 279 / 255 | 338 | 2,175–2,320 | 13.1–13.4 / 23–24 | 1,575–1,630 | 19.3–19.6 / 23 |
| 128 | 605 / 580 | 796 | 6,449–7,527 | 14.3–14.6 / 26–60 | 2,616–2,756 | 42.2–42.9 / 61–69 |

Each range covers two **short bursts** with reads between bursts. Idle
means 11 seconds after the initial reads. RSS includes the running VMs,
allocator and storage, and excludes the OS file cache outside the process.
At 128 idle guests, 128 of the 167 tasks were KVM kernel tasks
(`kvm-nx-lpage-re`), 34 were Tokio workers and two were WAL workers.
In another run with 128 guests, Tokio reached 114 workers. Shared storage
still has material thread and memory costs. These samples cannot establish
a fixed per-tenant cost.

With 128 tenants and a target of 25 reads/s per reader, reader p99 was
3.30 ms without writers, 2.38 ms with one unpaced 48 KiB writer, 2.59 ms
with eight and 3.23 ms without writers again. The writers averaged 204
and 1,027 writes/s respectively in five-second phases. This lighter workload
did not reproduce the stalls below.

## Sustained writes

Each run issued 76,800 synced 512 B overwrites across all 128 guests in
60 consecutive batches of 1,280. Throughput includes stalls and collection
between batches. Each p99 covers one batch.

| Run | Compactor poll setting | Wall seconds | Writes/s | Median batch p99 ms | Batches over 0.5 s | Slowest request s |
|---|---:|---:|---:|---:|---:|---:|
| pressure | 5 s | 27.68 | 2,775 | 27.6 | 3 | 9.45 |
| full5000 | 5 s | 20.64 | 3,722 | 27.8 | 3 | 5.45 |
| full250 | 250 ms | 28.36 | 2,709 | 29.8 | 5 | 6.05 |
| full250b | 250 ms | 22.52 | 3,410 | 30.9 | 5 | 3.43 |

The three instrumented L0 runs showed eight live L0 files during every
long stall. Durable and published sequence numbers stopped advancing
for multiple samples. SlateDB's
[flush scheduler](https://github.com/greffcloud/slatedb/blob/384b4f593e14342cb914e05b848911bc7d17d088/slatedb/src/memtable_flusher/tracker.rs#L355-L368)
pauses dispatch when live plus reserved slots reach the limit of eight.
The WAL reported zero peer errors, dropped appends or writer backpressure
waits. Faster compactor polling alone did not solve this. Trace the time
from L0 saturation through compaction scheduling, execution and manifest
visibility before raising any limits. A higher memory cap could just defer
the stall.

The 37.5 MiB of payload per run generated about 436 MiB of WAL data in
roughly 1,750–1,825 WAL files as counted by Greff. The deploy process
accounted for about 1.0 GiB of Linux `write_bytes` during the batches.
These counters include different layers and cannot be added together.
Peak deploy RSS across these runs was 842–874 MiB.

## WAL publication and restart

32 tenants issued 96 synced 512 B writes/s and 288 reads/s. Each target
was tested for 19 and 26 seconds. Backlog is the sampled difference
between the durable and published sequence numbers. Each write advanced
one sequence. The last sample was taken after 0.7 seconds of quiet, close
to the kill. Ready time includes opening the database and connecting all
clients. Booting the guests and verifying their files took another 86–108 ms.

| Publication target | Peak backlog, 19 s / 26 s | Last backlog, 19 s / 26 s | Ready after kill, 19 s / 26 s | Write p99 ms, 19 s / 26 s |
|---|---:|---:|---:|---:|
| 1 s | 797 / 814 | 205 / 0 | 1.36 s / 0.14 s | 13.9 / 79.0 |
| 5 s | 482 / 483 | 372 / 77 | 2.13 s / 0.47 s | 10.4 / 14.3 |
| 20 s | 1,824 / 1,900 | 1,824 / 574 | 8.70 s / 2.68 s | 10.8 / 9.2 |

Median write latency was 6.68–6.75 ms across all six runs. The 20 s
case recovered every tenant's last acknowledged value after a run with
**no new publication**. At this rate, writes produced almost one WAL
file per request. At saturation many more writes shared each WAL file.
The number of outstanding writes alone cannot predict recovery time.

One second was a scheduling target. The largest backlog at that setting
represented 8.5 seconds of traffic. In two additional 19-second runs,
L0 reached eight files with both 5 s and 250 ms compactor polling.
Five seconds is a useful comparison point for the next test. It kept
publication close to schedule at this moderate rate. No default changed.

## Read cost after publication

Each of the 128 tenants wrote one 48 KiB file. Clients then read the same
6 MiB working set in two passes before publication and three passes after.
Each pass had 4,096 requests. The manifest advanced by all 128 sequences
between the two groups. Each configuration ran twice, alternating between
the two. Both had the same five-second publication target.

| Read path | Requests/s | p50 ms | p99 ms |
|---|---:|---:|---:|
| Before publication, both configurations | 10,099–10,561 | 11.9–12.4 | 13.9–18.2 |
| Published, OS page cache only | 1,075–1,104 | 115.6–118.1 | 135.0–146.8 |
| Published, shared 32 MiB Foyer cache | 8,830–9,641 | 13.1–14.6 | 14.0–16.5 |

With the OS cache only, each post-publication pass returned 192 MiB of
payload. The process recorded about 6.4 GiB in `rchar` and 180,224 read
calls, roughly 44 calls per request. Physical `read_bytes` was zero.
With the shared cache, the same counters stayed flat during those passes.
These are process-wide counters. They include background activity.
The volume reader currently calls `db.get` once per 4 KiB block.

The temporary cache used SlateDB's Foyer implementation with four shards.
Peak RSS was 730 and 889 MiB without it and 886 and 887 MiB with it.
The two uncached runs already differed by 164 MiB at guest boot. This
doesn't isolate the cache's memory cost. The next useful comparison is
Greff's mmap DbCache with a working set larger than its budget, including
eviction and cold faults on the async read path. This experiment measured
warm reuse with Foyer only.

## Setup and scope

* Ryzen 9 7950X, Linux KVM, XFS, one local synced WAL peer and a local
  filesystem object store. Deploy used logical CPUs 10–13 and
  `--vcpu-threads 2`. One asyncio client process used CPUs 14–15. The
  host was shared and some diagnostic builds ran on separate cores.
* Sequential offline packaging and volume creation took about three
  minutes for 128 volumes. Each create opened and closed the database.
  Guests formatted and seeded the volumes in a separate warm-up. Each
  run copied this same 128-volume state and activated the indicated subset.
  Setup and guest boot were excluded from throughput.
* The scale and mixed-tenant runs used the unchanged binary. Other runs
  used temporary builds with a 250 ms sampler and overrides for publication
  age, compactor polling or shared cache. Reported rates use request
  counts. In the first 26-second paced runs the raw aggregate rate also
  counted scheduling samples, so use the separate write and read counts.
* Every response was checked. Payloads included tenant ID, revision and
  deterministic pseudorandom bytes. After the workload, the client checked
  each tenant's final value, killed deploy with SIGKILL, restarted it on
  the same state and checked each file byte for byte. All 1,576 checks
  across 20 restarts passed. These are repeated checks of up to 128
  distinct tenants. Earlier revisions were overwritten.
* This tests process recovery after writes complete. It leaves the OS
  page cache intact. Power loss, mid-write crashes, a networked quorum,
  remote object storage and cross-host moves require separate tests.
