# Why two independent WAL writers paused together

The [501 ms move](unikernel-wal-peers.md#zero-delay-follow-up) had two
neighbors pause for 381 and 390 ms. The original run recorded client
timings only. In a reproduction on `6574ec9af`, almost the entire pause
was inside two synchronous 4 KiB writes to separate WAL files on the
same physical NVMe. Delayed writeback of extracted static files can
produce this pattern even when no volume is moving.

![Timeline of the reproduced stall, WAL writes, independent disk probes and NVMe write volume](unikernel-wal-writeback.svg)

## Where the time went

In the reproduction, a move took 447.8 ms. Time zero is the start of
the move command. Each adjacent tenant was repeatedly writing 100 bytes
with `fd_sync` and reading the result back.

| Operation | Start relative to command | Duration |
|---|---:|---:|
| Deploy B, append to existing WAL | −12.0 ms | 393.7 ms |
| Deploy A, append to existing WAL | +1.8 ms | 430.1 ms |
| Independent 4 KiB write, same NVMe | +13.2 ms | 418.7 ms |
| Slowest overlapping 4 KiB write, other NVMe | +272.9 ms | 4.8 ms |

The two request pairs took 395.2 and 431.3 ms. Each spent under 2 ms
outside its WAL write. Both writes succeeded. B was already waiting
before the move began. Neither process opened a new compacted SST for
creation during the pause. The shared device completed 250 MiB of writes
during A's append. Its sampled in-flight I/O count peaked at 193 in
that interval. The independent sampler's largest gap was 2.7 ms.

The local peer uses `O_DIRECT | O_DSYNC` on this filesystem. Timing only
`fsync` would miss the wait in `pwrite64`. The [earlier compaction
comparison](unikernel-local-wal-recovery.md#what-still-stalls) also saw
stalls with compaction disabled. The observed pauses do not require
compaction or a shared application lock. Timing alone cannot separate
the exact contributions of the filesystem, encryption, kernel queue
and SSD firmware.

## Why the traffic arrived late

On a cache miss, [static_dirs_for](../src/unikernel_package.rs) extracts
the package with buffered file writes and renames the directory. Each
fresh deploy wrote 279 files totaling 142.3 MiB. Two fresh state trees
produced 284.6 MiB. Moving back to an existing deployment normally
reuses its static directory.

This host had `dirty_expire_centisecs=3000` and
`dirty_writeback_centisecs=500`. In the fresh shared-device run below,
the ten largest files per tree still had about 106 MiB each in delayed
allocation or unwritten extents after startup. Both trees transitioned
to written extents during the slow writes. Host dirty memory fell from
about 300 MiB to 3 MiB. The timing varied with the writeback cycle.
These settings do not promise any particular persistence deadline.

The original pause began 3.5 seconds into its run but 34.9 seconds
after the first neighbor traffic of an earlier fresh run. The traced
448 ms move also overlapped a burst about 33 seconds after an earlier
extraction. Prior runs can affect later measurements. Attribution to
specific files in the original untraced run remains an inference.

## Isolation tests

Both KVM deploys ran on one shared Linux host, on disjoint CPU sets
4–7 and 8–11. Both physical devices used XFS over dm-crypt. For each
case, create a Vaultwarden account and attachment, move to B, verify,
add a second account, return to A and verify both. Keep the neighbors
running, with moves stopped for at least 35 seconds after the return.
Compare seconds 30–37 from the start of neighbor traffic in each run.

| Asset state | WAL location | Device 0 writes | Max WAL A | Max WAL B | Max probe 0 | Max probe 1 |
|---|---|---:|---:|---:|---:|---:|
| Cached | Both on 0 | 26.9 MiB | 10.9 ms | 11.1 ms | 9.7 ms | 8.2 ms |
| Fresh | Both on 0 | 307.8 MiB | 156.6 ms | 135.7 ms | 198.8 ms | 8.3 ms |
| Fresh | A on 0, B on 1 | 310.4 MiB | 75.5 ms | 8.2 ms | 78.6 ms | 8.8 ms |
| Fresh | A on 1, B on 0 | 306.3 MiB | 8.3 ms | 81.2 ms | 59.5 ms | 5.6 ms |

These are individual diagnostic runs with at least 1,000 appends per
WAL per window. The cached case reused the matching, already extracted
asset trees. For split placement only the chosen fresh store's
`.local-wal/peer` directory was placed on device 1 before opening the
deploy. All assets, caches and SSTs stayed on device 0. During both
split runs the slow writer was sampled waiting in `__iomap_dio_rw` on
device 0. The slowdown followed the competing I/O when the writers
swapped places. With Offscript stopped, buffered copies of the same
assets also coincided with a 43 ms independent write on device 0.

To repeat, follow the [gateway workload](unikernel-wal-peers.md#simulate-a-link-on-one-host)
with zero added delay. Record the POST and GET timestamps separately.
Trace each deploy with `strace -D -f --seccomp-bpf -ttt -T -y -s 0 -e
trace=pwrite64,fsync,fdatasync,fallocate,openat` and write the traces
to tmpfs. Sample `/sys/block/<device>/stat` about every 2 ms. Inspect
asset extents with `FIEMAP` without the sync flag every 15 ms and sample
`Dirty` and `Writeback` from `/proc/meminfo`. On each device use a
separate prewritten 1 MiB test file with one aligned synchronous direct
4 KiB overwrite at a time, advancing the offset and sleeping 9 ms
between calls. Probes and tracing add overhead. Keep the readback
checks and the real WAL sync policy enabled.

Across the 12 completed traced runs, all 104 moves passed former-owner
fencing and Vaultwarden verification. The neighbors verified 74,795
write/read pairs. These tests check visibility and contents during
handoff. They do not simulate power loss.

## Implications

* Keep the single-voter durability barrier. Isolating WAL I/O on a
  separate physical device was effective here. Separate directories
  on the same volume still compete.
* For a single device, test reuse of verified static assets by digest
  and paced writeback during extraction. This targets the observed
  source of the burst. Other buffered writers can still cause stalls.
* A separate 73 ms request in the cached run included 58 ms syncing a
  newly created 16 MiB WAL segment. The pinned Blobtree revision
  `15d48b80` can recycle spares. The [background preparation change](unikernel-local-wal-recovery.md#builds)
  remains on a separate branch. Neither long append in the timeline
  above was a rollover.
