# Shared local WAL recovery and write stalls

On 12 December 2026 the 128-tenant tests reproduced long pauses with
compaction enabled and disabled. Two costs were directly observable.
The writer prepared each new 16 MiB log on demand. Separately, synchronous
writes sometimes took over a second, even on an independent file with the
deploy workload stopped. Preparing a spare removes the first cost when the
worker keeps up. A single synced device still determines flush latency.

## Builds

The [earlier measurements](unikernel-local-wal-followup.md) used Offscript
`ba393b17d` and the pinned Blobtree revision `15d48b80`. The two changes live
on Blobtree's local `greff/local-wal-recovery` branch. Commit `99f52c93`
specializes writer recovery. Commit `569c4812` adds spare preparation. The
Offscript dependency remains pinned until these changes are published.

To build this combination from the Offscript worktree with the second
checkout at the tested revision, point Cargo at its Greff crate for this
invocation. Cargo warns about the development dependency graph with this
local override. The build log should list the local greff-wal directory.

```sh
greff="$(realpath /data/blobtree-greff-recovery/crates/greff-wal)"
scripts/agent-cargo.sh build --config "paths=['$greff']" \
    --manifest-path "$(scripts/local-wal/manifest.sh)" --features unikernel-local-wal --bin offscript
```

## Writer open

The workload wrote 512 B payloads to 32 independent volumes at a combined
96 writes and 288 reads per second for 18 seconds. It acknowledged 1,728
writes. The SST and manifest files stayed unchanged until SIGKILL. Each
reopen used a separate copy of the same state. The clock ran from launching
deploy with one tenant until a TCP connection succeeded. This measures
opening the shared cell, excluding the first guest request.

| Greff build | Five untraced opens (s) | Median | WAL pwrite64 calls before listening |
|---|---|---:|---:|
| Pinned | 12.161, 13.457, 12.746, 12.787, 14.674 | 12.787 s | 1,400 |
| Both changes | 0.548, 0.446, 0.466, 0.427, 0.447 | 0.447 s | 1 |

The first three baseline timings preceded implementation. The last two
were interleaved with the five final runs. Other disk users were active.
The counts come from separate traced opens. They exclude shutdown and
count positional writes to append logs, not total I/O. The final trace
also includes fdatasync on the existing log, creation and sync of a spare,
and metadata operations. The single positional write stores the seal.

A fixed, first-generation, single local voter already holds every accepted
value on a quorum. The new fence excludes older appends. On disk reopen,
the peer syncs each existing physical append log once before trusting the
scan. This covers a crash between a buffered write and its data sync.
Recovery still reads the decided tail in order, checks checksums and batch
decoding, checks the manifest's lower bound and durably seals the new epoch.
SlateDB replays rows. Cached payloads need no second list of peer addresses.
Uncached single-voter payloads reuse the original list for rereads.

Multiple voters, membership changes, carried records and transports without
the durable listing guarantee retain the repair protocol. Naively combining
several independently checksummed log records into one large write does
not give the scanner an atomic group. A power cut could leave a valid suffix
after a damaged record. A production batching experiment needs a recoverable
group boundary and compatibility tests with the previous reader. No disk
or wire format changed here.

## Compaction comparison

Each run used a fresh copy of the same seeded cell, 128 KVM guests with
one 8 MiB volume each, four logical CPUs for deploy, two vCPU permits,
two Tokio runtime threads, up to 16 shared blocking workers and two Greff
I/O workers. The client ran on two separate CPUs. A guest wrote a unique
512 B payload and checked fd_sync before replying. The client kept one
request outstanding per tenant for 28 batches of ten writes per tenant.
Each run checked all tenants' final values before and after a process kill.

The diagnostic build logged the time inside the aligned WAL write and
the time obtaining space, including rotation. It sampled L0 and WAL
counters every 40 ms and collected slow commit phases and SlateDB warnings.
Only the diagnostic build allowed turning off the compactor. The comparison
stayed below the configured 20 L0 files with both settings. The 96 MiB
unflushed threshold, sync policy and foreground concurrency were unchanged.

Each row covers three runs of 35,840 synced writes. Throughput and p99
are the medians of the per-run figures. The maximum covers all three runs.
The two builds ran in succession, alternating compaction settings within
each set. Builds and unrelated workloads were active on the same host.
Comparing exact throughput or p99 improvements across sets is unreliable.

| WAL preparation | Compaction | Writes/s | Request p99 | Worst request | Peak sampled L0 |
|---|---|---:|---:|---:|---:|
| On demand | On | 4,084 | 121.4 ms | 1,694 ms | 6 |
| On demand | Off | 4,435 | 141.6 ms | 847 ms | 11 |
| Background | On | 6,282 | 72.6 ms | 1,432 ms | 6 |
| Background | Off | 6,882 | 55.0 ms | 508 ms | 12 |

Across 430,080 writes the 72 foreground rotations in the first set took
81.9 ms at the median and up to 1,660 ms. The next 72 rotations took
1 µs at the median and at most 4 µs. Those numbers measure the file
switch only. The worker still zeroes and syncs a file. In the first
build's worst request, 1,660 of 1,694 ms went into obtaining space.

A worker starts preparation after replying when the active file is at
least a quarter full. At most one worker per local pool can do this.
The manager reserves unique file and generation numbers under lock and
releases both the log lock and fence gate for file creation. A reservation
uses one slot of the existing spare budget. There is at most one attempt
per active generation. A late spare gets a fresh generation when necessary.
Failure or a late worker leaves foreground allocation available.

There are no additional threads. Preparation can occupy one of the two I/O
workers and temporarily use a 256 KiB zero buffer and a 16 MiB file per
active cell. Peak deploy RSS ranged from 672 to 781 MiB before and 683 to
760 MiB after. All twelve runs peaked at 18 Tokio threads. This includes
the runtime and blocking pool. It excludes Greff's workers and KVM tasks.

## What still stalls

No sampled run reported a SlateDB backpressure warning or a Greff writer
backpressure wait. With background preparation, the worst request included
1,398 ms inside an aligned synchronous write. It began 10 ms into the load
phase, before the first new L0 publication at 2,244 ms. A different run with
compaction disabled spent 413 ms in a synchronous write.

An extra test ran a separate 4 KiB aligned O_DIRECT and O_DSYNC write every
50 ms on another file on the same XFS filesystem. The control loop had
one request in flight. This adds disk traffic and is separate from the
table. The host was busy with other builds and tests.

* With compaction enabled, 128,000 deploy writes produced eight sampled
  drops in L0 count. All eight slowest WAL operations overlapped a control
  write taking at least 166 ms. The longest request took 1,965 ms, including
  1,950 ms awaiting flush. The longest single WAL operation took 1,182 ms.
* With compaction disabled, the longest WAL operation in 35,840 writes
  took 164 ms and overlapped a 237 ms control write.
* With this deploy workload stopped, 429 control writes over 25 seconds
  had median 5.8 ms, p99 267 ms and maximum 1,214 ms.

These are elapsed times around writes. They include possible scheduling,
filesystem and hardware delays. The results show that long stalls can
occur independently of compaction. They cannot exclude competition for
CPU or storage during compaction. Sustained overload can still hit L0
and memory limits. Disabling compaction indefinitely would invite that.

The next isolation test should put the WAL on a different physical device
from SSTs, cache and build traffic, retain sync, and repeat the control
probe under steady load. Separate directories on this device still share
its flush path. A slow shared flush can delay unrelated tenants. For
production, measure independent quorum peers under concurrent compaction
and one slow peer before setting a latency target.

## Verification

* The final uninstrumented test262-profile binary ran 76,800 synced
  writes on 128 volumes with compaction enabled. Throughput was 6,377/s,
  request p50 was 16.02 ms, p99 was 57.08 ms, and maximum was 150.68 ms.
  Peak deploy RSS was 860 MiB, with 831 MiB anonymous. The unstripped
  binaries were 145,957,928 bytes before and 145,849,328 bytes after.
  These builds have different dependency source paths.
* All 128 final values matched after killing and restarting deploy.
  In a separate test, two successive reopens were interrupted when the
  fence file and then the WAL modification time changed. All 32 volumes
  returned the expected values on the next open, accepted another write
  and survived a further process kill. These are process crash checks.
  They do not simulate power loss or torn writes.
* 184 Greff checks passed across the library and nine integration suites,
  including malformed batches, stale writers, zero replay cache, peer loss,
  reconfiguration, interrupted file preparation, late completion and
  truncation. A standalone Cargo harness pointed directly at Greff source
  and test paths, excluding unrelated Blobtree development dependencies.
  This did not exercise the whole Blobtree workspace.
* The optimized Offscript selection passed 25 local WAL and deploy tests.
  Two opt-in wall-clock probes remained ignored. No production quorum,
  cross-host handoff or dedicated WAL device was tested.
