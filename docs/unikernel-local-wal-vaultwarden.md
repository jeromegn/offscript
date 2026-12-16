# Local WAL on two drives and Vaultwarden

On 12 December 2026 the same synced local Greff peer had much lower tail
latency on the home drive than on the build drive. The change to reuse
the existing WAL tail mainly improved restart time for Vaultwarden.
These runs predate [timed volume writeback](unikernel-local-wal-writeback.md).
In this baseline the app's SQLite sync policy determines whether Greff
gets a write at all.

## A process kill can lose a successful save

Vaultwarden has its own SQLite WAL inside the guest filesystem. Greff
records block updates outside the VM, when the virtual disk commits them.
There are two separate decisions.

1. SQLite `synchronous=FULL` requests a guest flush at commit. With the
   port default of `NORMAL`, a commit can succeed without a flush.
2. When the NVMe device receives a flush, the custom backend commits its
   dirty sectors through Greff. The local peer normally uses O_DIRECT and
   O_DSYNC on Linux. Removing O_DSYNC from that write affects how long
   Greff waits. It does nothing for an update still in deploy's memory.

On a disposable volume, I created 24 encrypted ciphers, checked that
all 24 appeared in a live sync, killed deploy with SIGKILL, restarted it,
logged in again and decrypted the results. The original cipher and
attachment were present in every case. The counts below use the quieter
home drive and exclude traced runs unless otherwise indicated.

| Backend and SQLite setting | Stop | Missing new ciphers |
|---|---|---:|
| Pinned Greff, port default | Kill | 24 of 24 |
| Updated Greff, port default | Kill | 24 of 24 |
| Updated Greff, explicit NORMAL | Kill | 24 of 24 |
| Updated Greff, default or explicit NORMAL | Graceful | 0 of 48 |
| Updated Greff, FULL | Kill | 0 of 48 |
| File image, port default | Kill | 0 of 24 |
| File image, FULL | Kill | 0 of 48 |

In a separate traced run, the default made zero Greff append-log writes
during 24 creates and lost all 24 after the kill. The file backend made
277 positional writes to the image with no sync during those requests.
The host still had them after the process died. FULL on the Greff backend
made 60 synchronous positional writes for 12 creates. The guest's
[custom disk overlay](../crates/unikernel-vmm/src/nvme_emu.rs) stages up
to 4 MiB per volume before a spill. A checkpoint, spill or unrelated
flush can change how many unsynced writes survive.

For this port, use [the tested FULL setting](unikernel-vaultwarden.md#sqlite-durability)
when acknowledged saves must survive a process kill. The tests did not
cut power, fail a physical device or exercise a remote quorum.

## What the user experiences

These are loopback HTTP timings from the port's Python client. For each row
I started two independent copies of a seeded 64 MiB volume. Each run
logged in, fetched 12 syncs with one existing cipher, created 24 ciphers,
fetched six syncs with 25 ciphers, killed deploy and reopened the volume.
The login column times the password grant, excluding client-side derivation
of the master key. Restart runs from launching deploy through the first
successful `/alive`, including package loading, opening storage and guest
startup. Values are medians, with nearest-rank p95 for the 48 creates.
All rows here used SQLite FULL.

| Volume and peer | Create p50 / p95 | Sync 1 / 25 ciphers | Login | Restart |
|---|---:|---:|---:|---:|
| Home, file image | 45.5 / 51.3 ms | 3.2 / 3.6 ms | 486 ms | 212 ms |
| Home, pinned Greff | 31.9 / 43.8 ms | 3.4 / 3.9 ms | 500 ms | 1,009 ms |
| Home, updated Greff | 31.5 / 34.2 ms | 3.3 / 3.8 ms | 498 ms | 311 ms |
| Home, updated Greff without per-append sync | 2.3 / 3.3 ms | 3.2 / 3.7 ms | 489 ms | 290 ms |
| Data, updated Greff | 102.6 / 150.6 ms | 3.3 / 3.9 ms | 527 ms | 431 ms |
| Data, updated Greff without per-append sync | 5.8 / 19.6 ms | 3.3 / 3.7 ms | 494 ms | 393 ms |

The busiest drive saw outliers of 2.68 s synced and 3.27 s without the
per-append sync. The faster typical time without sync is a local estimate
of the cost of persistence. A production quorum would also pay for network
transport, peers, queueing and quorum acknowledgement.

The port's end-to-end check also ran three times per configuration with
fresh home-drive volumes, FULL and real client-side encryption. Startup
includes the first request and static file extraction on the fresh volume.
Registration measures the finish request. Attachment time sums the
reservation and multipart upload requests for 200 KiB of plaintext.
All twelve runs passed registration, login, the web vault, attachment
download and decryption, refresh, the admin check and verification after
a graceful restart. The table shows medians.

| Backend | Fresh startup | Clean restart | Registration | Attachment | Refresh |
|---|---:|---:|---:|---:|---:|
| File image | 1,195 ms | 215 ms | 493 ms | 31.7 ms | 13.2 ms |
| Pinned Greff | 1,031 ms | 353 ms | 483 ms | 29.9 ms | 18.0 ms |
| Updated Greff | 1,105 ms | 300 ms | 483 ms | 27.9 ms | 17.8 ms |
| Updated Greff without per-append sync | 669 ms | 272 ms | 473 ms | 9.9 ms | 6.3 ms |

The strongest improvement with the updated peer was reopening a dirty
volume. It avoided re-appending the entire recoverable prefix. A clean
shutdown normally publishes that data first. The fresh-start sample is
too small to distinguish modest changes from variation in key generation.

## Isolating the device

The earlier [write stall tests](unikernel-local-wal-recovery.md) used
`/data` on nvme1n1, a Samsung 980 PRO 2 TB. The user's home is on nvme0n1,
a Samsung 980 PRO 1 TB. Both are encrypted XFS. Each probe wrote to its
own prewritten 16 MiB file with O_DIRECT. The synced case also used
O_DSYNC. Two threads ran concurrently, one per drive, targeting one
submission every 50 ms with at most one outstanding per drive. Twelve
eight-second windows rotated the four combinations. A stalled drive
completed fewer requests. Each phase ended with a data sync outside
the measured writes.

| Write | Home p50 / p99 / max, ms | Data p50 / p99 / max, ms |
|---|---:|---:|
| 4 KiB synced | 5.56 / 7.55 / 14.73 | 5.75 / 722 / 2,174 |
| 4 KiB direct only | 0.08 / 0.13 / 8.77 | 0.06 / 860 / 1,552 |
| 256 KiB synced | 6.19 / 7.10 / 8.87 | 6.15 / 337 / 3,727 |
| 256 KiB direct only | 0.53 / 0.74 / 0.91 | 0.20 / 137 / 1,061 |

Over 99.6 seconds the data drive accounted for 11,545 MiB of writes,
including 215 MiB of timed test writes. The home drive accounted for
422 MiB, including 244 MiB from the probes. The physical device busy
counters advanced for about 99% and 13% of wall time respectively.
During the 2.17 s synced 4 KiB outlier on the data drive, that drive
completed 822 MiB of writes and the median sampled number of in-flight
I/Os was 115. The device remained busy serving other requests. Busy time
alone cannot establish saturation or identify the responsible process.

A separate minute of shorter paired windows found a 21 ms maximum on
home. The data drive took up to 2.27 s even for an unsynced 4 KiB direct
write. During that pause the drive wrote 627 MiB with a median 94 I/Os
in flight. A concurrent sample of this user's process I/O showed heavy
compiler activity. It did not show writes from the sampled PostgreSQL
process names. Such counts can miss short-lived processes and are neither
per-device nor a record of completion times. They cannot identify which
job delayed a particular write.

For local development, keeping the test state on the home drive avoids
the heaviest contention observed here. The application still pays the
normal cost of a synced write. For production sizing, a test should place
the quorum peers on independent hosts and measure the actual commit path
with one busy peer.

## Shared cell at 128 tenants

Each run exercised 128 KVM guests with independent volumes sharing one
local cell. Each guest replaced a file and checked fd_sync before replying.
I used 48 batches of ten 512 B requests per guest, 61,440 writes per run.
The client verified all final values before and after killing deploy.
The per-request p99 is computed over all writes in a run. Throughput
includes gaps between batches. The builds ran in sequence on a busy host.
These short runs show the scale of the difference. They do not establish
a latency bound.

| Location and peer | Writes/s | p99 | Maximum | Peak RSS |
|---|---:|---:|---:|---:|
| Home, pinned | 6,796 | 67.2 ms | 110 ms | 862 MiB |
| Home, updated, first run | 6,902 | 34.0 ms | 80 ms | 760 MiB |
| Home, updated, second run | 7,514 | 36.9 ms | 60 ms | 842 MiB |
| Home, updated without per-append sync | 9,785 | 28.3 ms | 71 ms | 771 MiB |
| Data, pinned | 5,136 | 131.6 ms | 295 ms | 750 MiB |
| Data, updated | 4,860 | 73.9 ms | 768 ms | 852 MiB |

## Scope

The Offscript build used the `unikernel-local-wal` feature on the
`unikernel/local-wal` branch. The pinned peer was Blobtree `15d48b80`.
The updated peer was the [local override](unikernel-local-wal-recovery.md#builds)
at `569c4812`. The Vaultwarden 2026.6.0 package had SHA-256
`1c6250543b308023f24df4f560497f0d1e15c76c2446b427afc029e8fe5422b1`.
All accounts and volumes were disposable. The same package, kernel and
server CPU affinity were used for both drives. The state directory moved
as a whole, including the object-store adapter, peer and cache.

Only the isolated comparison build removed O_DSYNC, and only for Greff
append logs under designated temporary test directories. File creation,
fencing, object publication and the buffered fallback kept their syncs.
A syscall trace confirmed the flag change. The regular binary remained
byte-identical to the previously tested synced build.
