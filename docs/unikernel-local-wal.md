# Shared local WAL for deploy

The opt-in Linux x86-64 prototype gives one deploy process a single SlateDB
writer, compactor, garbage collector and in-process Greff WAL peer. All app
volumes in that state directory share them. The existing file backend stays
the default.

## Try it on a fresh state directory

Build in the Offscript worktree with access to the pinned Blobtree and SlateDB
Git dependencies. Use a package that declares `--volume /nvme` and the usual
guest kernel. For a package named `vaultwarden` the commands are

```sh
scripts/agent-cargo.sh build --features unikernel-local-wal --bin offscript
bin=target/test262/offscript
state=$(mktemp -d)
"$bin" vm volume create vaultwarden --local-wal --state-dir "$state" --size-mb 256
"$bin" vm deploy vaultwarden.offspkg --state-dir "$state" --local-wal \
    --listen 127.0.0.1:8080 --no-watch
```

Create each volume explicitly before deploying. Use the same state directory
and flag on each command. Creation needs exclusive access to the store, so
stop the deploy process first. A package attaches only its own named volume.
Missing volumes fail at attach. A blank namespace gets formatted by the
guest on first use. The prototype has no import from a file image, online
provisioning, list, destroy, resizing or rewind to older durable tokens.
The existing file commands use a separate namespace.

The state directory contains `.local-wal/peer` and `.local-wal/objects`.
The latter uses the filesystem object-store adapter with file and directory
sync enabled. Keep both together. They can share a failure domain. The
database checks its peer configuration on open and a directory lock excludes
a second local writer. There is no network listener for the WAL. The build
includes Greff's iroh dependency but uses `LocalTransport`.

## What each operation pays for

| Guest operation | Host work | What survives a crash |
| --- | --- | --- |
| Read | Check dirty sectors, then SlateDB memtables and local SST files. Missing blocks return zeros. | Reads include writes still in the overlay. |
| Write | Stage updated 512-byte sectors in a bounded 4 MiB overlay per attached disk. | Best effort until a flush. Spills commit earlier. |
| NVMe Flush with dirty data | Commit sorted runs plus a new volume token in one SlateDB batch. Wait for WAL flush and that batch's durability handle. | One peer has synced the batch on its disk. No remote replica. |
| Empty flush | No new batch. | Previously acknowledged flushes retain their guarantee. |
| Background publication | Freeze a shared memtable, write L0 SSTs and advance the manifest in the object store. | Reopening can recover covered sequences from the SSTs. |
| Orderly stop | Drain volumes, propagate flush failures, close the database with a final memtable flush. | Shutdown errors reach the CLI. |

Storage keys use SHA-256 of the app name, a zero separator and volume name,
followed by a big-endian 4 KiB block index. The reserved maximum index
contains size and the per-volume durable token. Both names are validated DNS
labels. Concurrent attaches use deploy's existing per-volume lock. A full
block skips the old value lookup. Disjoint partial updates read the old block
once. Read hits that resolve on the initial poll can fill the guest buffer
directly. Cold reads and commits release the vCPU worker while awaiting I/O.

There are two shared Greff I/O workers. The WAL uses the append log with
16 MiB pre-zeroed files, a synchronized write on Linux and a buffered write
plus data sync fallback. Large records can take the separate segment path.
The store sets SlateDB's unflushed data backpressure threshold to 96 MiB.
This is not a process memory limit. Account separately for per-VM overlays,
in-flight run copies, the WAL queue and replay cache, compaction, runtime
threads and OS file cache. The local object store uses the OS page cache with
SlateDB's own heap cache disabled. Greff's mmap DbCache and the remote range
cache are future work.

## When the WAL stops being the only copy

At the pinned revisions, [Greff's writer](https://github.com/jeromegn/blobtree/blob/15d48b8004e7b30accbb481a74e093c6b8cd132a/crates/greff-wal/src/writer.rs)
checks 32 MiB of uncovered durable WAL or 20 seconds since the oldest such
record. [SlateDB's batch writer](https://github.com/greffcloud/slatedb/blob/384b4f593e14342cb914e05b848911bc7d17d088/slatedb/src/batch_write.rs)
asks for that check when applying a write. A quiet database can sit past the
age threshold. Explicit WAL flushes can group concurrent requests and have
no intentional batching delay here. They do not force SST publication.

A single task watches the database durability watermark, including replayed
writes. When it first exceeds the published L0 sequence, the task starts a
20-second timer. Later writes do not postpone it. If data is still uncovered
at expiry, the task requests a memtable flush. The normal size and age
triggers still apply. The task sleeps when clean and reports publication
errors. The interval is a scheduling target. Object-store latency, retries,
backpressure and restarts can extend the time to publication.

Only then can GC reclaim older WAL IDs. The prototype follows the Greff
WAL-only collector's 60-second interval and 60-second minimum age.
[SlateDB's current manifest](https://github.com/greffcloud/slatedb/blob/384b4f593e14342cb914e05b848911bc7d17d088/slatedb/src/garbage_collector/wal_gc.rs)
pins the ID at its replay boundary and everything newer. Checkpoints may pin
earlier ranges. The last ID can therefore stay indefinitely on an idle
database. Physical append-log files can outlive individual records until
the log rolls and becomes reclaimable.

Greff's [quorum contract](https://github.com/jeromegn/blobtree/blob/15d48b8004e7b30accbb481a74e093c6b8cd132a/crates/greff-wal/src/quorum.rs)
counts synced peers. With a volatile majority, a common power failure could
lose an acknowledged flush before publication. Even losing one volatile
acknowledger and temporarily losing access to the other can leave a new
majority without that write. A weaker mode needs explicit recovery and
failover rules. The prototype leaves production policy unchanged. Guests
still decide when to issue a flush. SQLite WAL with synchronous=NORMAL can
acknowledge an application write before the guest asks for durability.

## Reading before publication

SlateDB recovers a writer through `WriterInit::fence_and_init`, which returns
both a writer and a replay iterator. A read-only follower uses a separate
`WalReader`. Pass `Arc::new(wal.reader())` to `DbReaderBuilder::with_wal_reader`
for a Greff cell. With replay enabled, a follower of the latest state builds
local memtables from the WAL after the manifest's replay position. Subsequent
polls or an explicit `refresh()` pick up later writes.

The cold follower regression opens independent clients with block caching
disabled. An object-only reader sees the published block. The WAL reader
sees its acknowledged replacement, then a third version after refresh.
The test checks that the peer handled reads without fencing the live writer
and that the published L0 sequence stayed unchanged.

Replay operates on a whole cell. A follower can lag during a quorum outage,
so a handoff must verify progress through the source's final acknowledged
sequence and exclude concurrent writers. The local peer is only reachable
in-process. Moving one live volume between independent databases requires
additional coordination and access to its source data.

## Reproduce the timing and recovery checks

```sh
scripts/agent-cargo.sh test --features unikernel-local-wal --lib -- unikernel_local_wal::
scripts/agent-cargo.sh test --features unikernel-local-wal --lib -- \
    unikernel_local_wal::tests::measure_ --ignored --nocapture
scripts/agent-cargo.sh test --manifest-path crates/unikernel-vmm/Cargo.toml \
    --lib -- nvme_emu:: nvme_overlay::
```

The wall-clock probes run on real local files. They observe the sequence
in the manifest and the peer's list of live records. A process kill tests
WAL replay while the host OS is still running. It cannot simulate power
loss, a failed device, multi-host failover or cloud object-store latency.

## Local observations on 2026-12-12

With the real 20-second setting, the first WAL acknowledgement in the probes
took 3.6–7.3 ms. The stock writer was still WAL-only at 20.50 seconds idle.
A second write triggered publication at about 20.55 seconds. The added task
published at 20.04–20.05 seconds with no further writes. In a separate probe
the peer listed IDs 1, 2 and 3 both before and immediately after publication.
At 60.22 seconds the list held only ID 3, matching the manifest boundary.

Two native HTTP guests, one vCPU permit and two fresh 8 MiB volumes on
local XFS were exercised on cores 10–13. A POST replaces a file, calls WASI
`fd_sync` and replies. The client verifies the final bytes independently for
both guests. Each range spans four warm run medians from two alternating
file/WAL pairs, 25 requests per active tenant per run. All numbers include
HTTP and guest work. Load averages were 22–24 on a 32-logical-CPU machine.
Run-to-run variation, especially on the file backend, precludes a precise
speedup claim.

| POST body | Active tenants | File p50, ms | Local WAL p50, ms |
| --- | ---: | ---: | ---: |
| 512 B | 1 | 7.3–10.5 | 6.5–6.7 |
| 48 KiB | 1 | 7.7–12.4 | 6.8–7.0 |
| 512 B | 2 | 13.8–18.3 | 9.8–13.9 |
| 48 KiB | 2 | 16.4–19.7 | 10.0–12.5 |

In a separate two-tenant run, process RSS was 50.4 MiB after startup,
67.3 MiB after the write workload and 50.3 MiB seven seconds after the
first new SST appeared. Anonymous RSS was 26.1, 42.9 and 25.9 MiB.
The process had 15 threads, including two shared WAL I/O workers. In the
paired file runs the process had eight threads and about 40 MiB RSS.
These small tests do not establish a bound for many tenants or sustained
compaction. With the same test262 build profile, GNU strip reduced the
file-only and WAL-enabled CLIs to 92.9 and 104.2 MiB respectively. Enabling
the feature added 7.6 MiB of executable .text.

Ten consecutive SIGKILL/reopen cycles with two concurrently acknowledged
payloads per cycle, before any new SST appeared, returned the original
payloads. Reopening after publication also passed. Three fresh Vaultwarden
runs with SQLite synchronous=FULL passed registration, login, cipher
creation and encrypted attachment upload, then verified decryption after
restart. The 200 KiB upload exposed a VMM bug when a sector crosses
non-contiguous guest memory pages. The emulator now stages that write
directly into whole overlay sectors and gathers it only when it must spill
or write through.
