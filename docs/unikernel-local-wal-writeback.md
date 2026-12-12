# Timed writeback for local WAL volumes

A guest can keep writing without sending NVMe Flush. With `--local-wal`,
the first dirty sector now schedules a commit after 10 ms. Later writes
join the batch without postponing it. An explicit flush bypasses the timer
and waits for the synced WAL. The interval is a scheduling target. A busy
runtime, a previous commit or a slow device extends the loss window.

The volume can only persist writes that reached the virtual device. A
successful HTTP response says nothing about a disk barrier. A successful
NVMe Flush means the configured WAL has acknowledged the covered writes.
The local prototype uses one synced peer. Publication of SSTs to object
storage [runs on a separate schedule](unikernel-local-wal.md#when-the-wal-stops-being-the-only-copy).

## How batching works

* The [VMM overlay](../crates/unikernel-vmm/src/nvme_overlay.rs) keeps the
  latest value of each dirty 512-byte sector. A page costs 4 KiB even for
  one changed sector. The resident page limit stays at 4 MiB per disk.
  A write that would exceed it can force an early commit.
* The [writeback task](../crates/unikernel-vmm/src/nvme_writeback.rs)
  runs on the shared Tokio runtime. One timer covers a dirty volume. A
  flush can leave a single wakeup behind. Sleeping tasks hold a weak
  reference and clean volumes have no recurring work.
* A batch owns the runs it sends to storage. The live overlay remains
  readable while I/O is pending. One extra mask per page identifies the
  sectors changed during that commit. Success retires only the old
  sectors. The first concurrent write starts the next deadline. Commit
  order is serialized per disk, with no overlay lock held across an await.
* The [local backend](../src/unikernel_local_wal.rs) merges partial updates
  once per 4 KiB block and writes the blocks and new volume token in one
  SlateDB batch. A concurrent flush joins the pending commit, then commits
  any remaining dirty sectors. Different volumes can share a WAL sync.
  Run buffers, partial block reads and WAL copies add transient memory
  above the page cap.
* A failed background commit retains the dirty data, logs the error and
  schedules a retry after one second. The next barrier reports the first
  failure even if the retry succeeded. The caller can then retry the
  barrier.

## Snapshots and lost power

The overlay belongs to the virtual disk in the VMM. It follows the VM
through NVMe device snapshots. A backend that can reopen the saved
durable token can set a nonzero `max_snapshot_overlay_bytes` on a timed
disk. Small tails then ride in the snapshot, paired with the token under
the same commit lock. Restoration re-arms writeback. A large tail or a
commit in flight drains before capture. Rewind can return `WouldBlock`
during a commit.

The local WAL currently cannot reopen historical volume versions. It
keeps the timed disk default of zero inline bytes, flushing the tail
before capture and aborting capture on failure. Recovery still requires
the matching backing volume. This does not provide arbitrary rollback.

A normal stop (SIGTERM or Ctrl-C) drains the volume. SIGKILL of deploy
removes the VMM and the volatile disk buffer without taking a snapshot.
A guest fault with a surviving deploy process follows a different path.
The controller advertises a volatile write cache. [NVMe Flush](https://nvmexpress.org/wp-content/uploads/NVM-Express-Base-Specification-Revision-2.1-2024.08.05-Ratified.pdf#page=485)
covers earlier completed writes. [Force Unit Access](https://nvmexpress.org/wp-content/uploads/NVM-Express-NVM-Command-Set-Specification-Revision-1.2-2025.08.01-Ratified.pdf#page=61)
on Write and Write Zeroes waits for a durability barrier before reporting
success. That barrier may also persist neighboring dirty sectors.

## Direct WAL writes and transactions

One guest flush can cover many writes to the same block. Sending each
segment straight to the current durable commit method would repeat the
4 KiB merge, token update and sync. A buffered append without a durability
wait could pipeline those writes. It would still need ordered visibility
for subsequent reads, bounded backlog, error handling and a barrier that
waits for the last covered sequence. Acknowledging a queued write leaves a
crash window until the WAL persists it.

The existing overlay already implements most of the proposed batching.
One batch is atomic in SlateDB. The interval between guest flushes can span
several such batches because of the timer and capacity spills. NVMe Flush
provides an ordering and durability boundary. The guest database decides
which writes constitute an application transaction.

## Vaultwarden on 12 December 2026

I compared the overlay at `2c57d8160`, the timed version and a temporary
build setting `NvmeOverlayConfig.max_unflushed_bytes` to zero instead of
enabling writeback. The latter sends each segment through the current
durable commit path. It measures synchronous write-through. Queued WAL
appends without a wait were not benchmarked.

Each run started with a fresh copy of a seeded 64 MiB volume on the home
NVMe. The loopback client created 24 encrypted ciphers, killed deploy with
SIGKILL, restarted it, logged in, decrypted the recovered items and checked
the original cipher and attachment. Immediate kills came about 0.1–0.2 ms
after the last response. Idle kills used 100 ms of silence after that
response. Timings exclude traced runs. The host had substantial concurrent
build activity, with load averages around 27–29.

| Volume / SQLite policy | Kill | Missing acknowledged saves | Create p50 / p95 |
|---|---|---:|---:|
| Original overlay / NORMAL | Idle | 48 of 48 | 1.45 / 1.87 ms |
| Timed / NORMAL | Idle | 0 of 72 | 1.38 / 1.96 ms |
| Timed / NORMAL | Immediate | 6 of 72 | 1.49 / 2.09 ms |
| Timed / FULL | Immediate | 0 of 48 | 32.43 / 40.69 ms |
| Write-through / NORMAL | Immediate | 0 of 48 | 69.81 / 85.62 ms |

In a separate one-save trial, timed NORMAL lost the save on an immediate
kill and recovered it after 100 ms idle. An orderly stop recovered all 24
saves. These tests cover process death on one local device. They cannot
establish power-loss behavior, a time bound or a remote quorum latency.

In separate traced runs I counted positional writes to the Greff append
log from the first create through six subsequent reads of the vault.

| 24 creates | Synced WAL writes | Bytes written |
|---|---:|---:|
| Timed / NORMAL | 5 | 112 KiB |
| Timed / FULL | 120 | 1,276 KiB |
| Write-through / NORMAL | 277 | 1,132 KiB |

Timing runs used [the local Greff changes](unikernel-local-wal-recovery.md#builds)
at `569c4812` for every variant. I also retested the repository pin
`15d48b80` with the timed disk. Both idle NORMAL and immediate FULL
recovered all 24 saves in one trial each.

## Shared worker checks

The [128-tenant workload](unikernel-local-wal-recovery.md) issues explicit
flushes. Each small-write run sent 61,440 requests of 512 bytes. Peak
thread count was 151 in every case, including 128 KVM kernel threads
and two shared WAL workers. The first comparison used the initial timer
implementation. The second used the final error handling and ran the
timed version first.

| Run | Writes/s | p50 / p99 / max | Peak process RSS |
|---|---:|---:|---:|
| Original, first pair | 6,443 | 17.6 / 39.8 / 70 ms | 683 MiB |
| Timed, first pair | 6,480 | 17.1 / 39.6 / 90 ms | 667 MiB |
| Timed, second pair | 5,570 | 20.2 / 53.9 / 90 ms | 672 MiB |
| Original, second pair | 3,996 | 20.8 / 228.4 / 1,392 ms | 782 MiB |

A 256-request check at 48 KiB fell from 969 to 664 writes/s. Repeating
with 4,096 requests each in reverse order gave 731 writes/s timed and
708 original. Every run verified the contents of all 128 volumes before
and after a kill. The outliers and changing host load prevent a reliable
speed or memory ranking. The host executable's text grew by 55,224 bytes
in the local Greff comparison.
