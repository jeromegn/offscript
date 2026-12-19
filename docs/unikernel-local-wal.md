# Shared local WAL for deploy

The opt-in Linux x86-64 prototype gives one deploy process a single SlateDB
writer, compactor, garbage collector and in-process Greff WAL peer. All app
volumes in that state directory share them. The existing file backend stays
the default.

## Try it on a fresh state directory

Build in the Offscript worktree with access to the pinned Blobtree and SlateDB
Git dependencies. Cargo resolves optional dependencies even for the standard
CLI, so this prototype has its own manifest and lockfile. The command below
generates the manifest under `target/local-wal` from the current checkout.
It uses the same sources and leaves the public manifest and lockfile intact.
When changing dependency versions, update both the root lockfile and
`scripts/local-wal/Cargo.lock`. Use a package that declares `--volume /nvme` and the usual
guest kernel. For a package named `vaultwarden` the commands are

```sh
scripts/agent-cargo.sh build --manifest-path "$(scripts/local-wal/manifest.sh)" --features unikernel-local-wal --bin offscript
bin=target/test262/offscript
state=$(mktemp -d)
"$bin" vm volume create vaultwarden --local-wal --state-dir "$state" --size-mb 256
"$bin" vm deploy vaultwarden.offspkg --state-dir "$state" --local-wal \
    --listen 127.0.0.1:8080 --no-watch \
    --env 'vaultwarden:DATABASE_CONN_INIT=PRAGMA locking_mode = EXCLUSIVE; PRAGMA temp_store = MEMORY; PRAGMA synchronous = FULL;'
```

This Vaultwarden example explicitly requests a flush per SQLite commit.
With the port's default `NORMAL`, a save can be acknowledged before the
guest asks for durability. [Background writeback](unikernel-local-wal-writeback.md)
reduces the number of saves exposed to a crash. Only a successful flush
gives the guest the durability guarantee below.

Create each volume explicitly before deploying. Use the same state directory
and flag on each command. Creation needs exclusive access to the store, so
stop the deploy process first. A package attaches only its own named volume.
Missing volumes fail at attach. A blank namespace gets formatted by the
guest on first use. The prototype has no import from a file image, online
provisioning, list, destroy, resizing or rewind to older durable tokens.
The existing file commands use a separate namespace.

To move one volume while other tenants keep running, see
[per-volume handoff and SST replicas](unikernel-local-wal-move.md) or
[private gateways for separate hosts](unikernel-wal-peers.md).
The destination can continue to depend on the source object directory.

The durable state lives in `.local-wal/peer` and `.local-wal/objects`.
The latter uses the filesystem object-store adapter with file and directory
sync enabled. Keep both together. They can share a failure domain. The
database checks its peer configuration on open and a directory lock excludes
a second local writer. There is no network listener for the WAL. The build
includes Greff's iroh dependency but uses `LocalTransport`.

## What each operation pays for

| Guest operation | Host work | What survives a crash |
| --- | --- | --- |
| Read | Check dirty sectors, SlateDB memtables, cached SST blocks and local SST files. Missing blocks return zeros. | Reads include writes still in the overlay. |
| Write | Stage 512-byte sectors in a 4 MiB overlay per attached disk. Start a 10 ms timer on the first dirty write. | Best effort. Capacity spills and the timer can commit early. |
| Timer expires | Commit dirty sectors through the same synced WAL path. New writes stay in the overlay for the next batch. | No guarantee at the 10 ms mark. Queueing and sync take additional time. |
| NVMe Flush with dirty data | Commit sorted runs plus a new volume token in one SlateDB batch. Wait for WAL flush and that batch's durability handle. | One peer has synced the batch on its disk. No remote replica. |
| Empty flush | No new batch. Report any outstanding background failure. | Previously acknowledged flushes retain their guarantee. |
| Background publication | Freeze a shared memtable, write L0 SSTs and advance the manifest in the object store. | Reopening can recover covered sequences from the SSTs. |
| Orderly stop | Drain volumes, propagate flush failures, close the database with a final memtable flush. | Shutdown errors reach the CLI. |

Each volume uses a SlateDB tenant handle. The 32-byte ID remains the
SHA-256 digest of the app name, a zero separator and the volume name.
The relative key is the big-endian index of a 4 KiB block. Imported
volumes use their existing slot IDs. The reserved maximum index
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
threads and OS file cache.

## Tenant scopes and WAL traffic

The tenant handle builds the same 40-byte physical key. Reads use an
inline key. Batch writes own a key and take ownership of the page
via `Bytes`. Scopes add no per-volume WAL, queue, worker or compactor. A dirty
commit still sends changed 4 KiB pages and one durable token in one batch.
A 512-byte write can therefore log a whole page. An empty flush still
creates no record.

Run the local probe with

```sh
OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 scripts/agent-cargo.sh test --lib \
  --manifest-path "$(scripts/local-wal/manifest.sh)" --features unikernel-local-wal -- measure_volume_commits --ignored --nocapture
```

The baseline was `be14a4fc6` with the same probe added. Ten pairs alternated
which binary ran first on four pinned CPUs. Each case used 16 rounds on a
local XFS volume under `/tmp`. Every writer waited for its own durable
sequence. Setup and final shutdown are outside the sample. The columns
show medians across runs. Bytes are the sum of Greff record lengths over
the 16 rounds. For time, take the ninth-fastest round in each run
and report the median of those ten times.

| Writes per round | Records before / after | Payload bytes before / after | Round ms before / after |
| --- | --- | --- | --- |
| 1 × 512 B | 16 / 16 | 2,005 / 2,005 | 5.61 / 5.60 |
| 1 × 4 KiB | 16 / 16 | 1,917 / 1,917 | 5.59 / 5.65 |
| 1 × 64 KiB | 16 / 16 | 7,018 / 7,018 | 5.62 / 5.67 |
| 8 × 4 KiB in parallel | 16 / 16 | 10,039 / 10,042 | 5.60 / 5.62 |

Each round uses a different repeated byte. Compression makes these byte
counts much lower than a workload with encrypted pages. A separate Linux
system call trace showed one 4 KiB `pwrite64` per round to the
`O_DIRECT | O_DSYNC` log in both builds. Those are file writes. The
filesystem and device can perform additional I/O. Grouping depends on
when writers arrive. The test uses a single local peer.

## Shared cache, compactor and worker limits

Each cell has one [Greff mmap block cache](../src/unikernel_local_wal/mmap_block_cache.rs)
under `.local-wal/block-cache`. This directory is disposable while the
cell is stopped. Keep it private alongside the other volume files. It can
contain plaintext from old SSTs. The mapped segments have a 32 MiB file
budget. Linux can reclaim resident file pages. The in-memory key index,
4 MiB Foyer metadata cache, transient decoded blocks, file descriptors and
mapping overhead are additional costs. There is no remote range cache.

The implementation adapts [Greff's original cache implementation](https://github.com/jeromegn/blobtree/blob/15d48b8004e7b30accbb481a74e093c6b8cd132a/crates/greff-core/src/mmap_block_cache.rs)
without linking greff-core or Blobtree. Opening, filling and closing files
use the shared blocking pool. Fills acquire a single permit before entering
that pool. Linux `mincore` checks page residency before a lookup. Cold or
oversized records go to a blocking worker. A hot record is verified and
decoded inline. A page can still be reclaimed between the check and access.
The cache validates keys and CRCs. On a miss, SlateDB reads its SST.
An orderly close writes a single-use index. After a kill the next open
can reconstruct the index from the segments.

SlateDB uses its size-tiered scheduler with Greff's `quiet_embedded`
mode. In-process manifest updates drive background compaction. Both the
coordinator and the worker are configured with a one-second poll interval.
The fork handles idle external checks separately. Each cell allows two
compactions, two subcompactions per job, 32 MiB output SSTs and two
concurrent L0 flushes. The total and per-key limits are both 20 L0 files.
When L0 grows to 12 files, a notification wakes the embedded scheduler.
A busy worker checks again when it finishes. The remaining eight slots
give uploads room while compaction runs. At 20 files, publication can
still stall. Other tenants can keep committing while memory or local
spill space is available and the WAL remains healthy.

### Leave memory for writes during uploads

Offscript enables SlateDB's adaptive freeze option on each local WAL cell.
All volumes share one decision. The 96 MiB admission threshold and the
64 MiB maximum freeze target stay in place. The targets use size estimates.
A batch can cross a target before the writer checks it.

* Start at 24 MiB. This leaves room for two uploads, another frozen table
  and new writes. Each upload must finish before its table can leave the
  shared read view, unless local spill replaces it first.
* When SlateDB publishes an upload batch to the read view, it checks the
  bytes in the current table and the remaining queue. A nonempty queue or
  at least 24 MiB resets the target to 24 MiB. An empty queue with less
  than 12 MiB counts as quiet. The middle range leaves the decision alone.
  Two quiet observations restore the 64 MiB target.
* While three or more tables await publication, use the 64 MiB target
  to avoid fragmenting an extended spill backlog. Admission can still
  block. Explicit flushes, the WAL age limit and recovery keep their
  existing rules. Reopening starts with a fresh decision.

The size-tiered scheduler now asks for six to eight sources per merge.
This limits extra uploads from small tables. Reads may check more files
and compaction can overlap more writes. See the
[pressure measurements](unikernel-compaction-cost.md#adaptive-freezing)
for the measured trade-offs and the pause after a change in load.

### Local spill under pressure

The local WAL backend enables SlateDB spill. All writers using the same
directory share its limits. Use the same settings across processes.

| Variable | Default | Purpose |
| --- | --- | --- |
| `OFFSCRIPT_SPILL_DIR` | `spill` under the unikernel cache | Private local NVMe directory with file locks and preallocation |
| `OFFSCRIPT_SPILL_MAX_BYTES` | 4294967296 (4 GiB) | Combined encoded data budget. Zero disables spill. |
| `OFFSCRIPT_SPILL_MIN_FREE_BYTES` | 1073741824 (1 GiB) | Free space to leave on the device |

The cache uses `OFFSCRIPT_CACHE_DIR`, then `XDG_CACHE_HOME`, then
`$HOME/.cache`. With no cache path or explicit directory, spill stays off.
The budget is a ceiling. No scratch files are necessary at open. A
nonzero budget must cover at least the 64 MiB L0 target. Allow extra
room for encoding, filesystem metadata, the WAL and other disk users.
Keep the directory intact until all its writers stop.

At 70% of the 96 MiB memory budget, SlateDB normally waits 20 ms. At
90% it skips that delay. It then samples the oldest WAL-durable frozen
table over 15 ms. If the uploader encodes more of that table, it gets
another 50 ms, up to four times. A retry must pass its previous high
water mark to earn more time. A successful publication ends the wait.
Writers can still hit the memory limit while this happens.

If pressure persists, one task per database moves frozen tables to
anonymous local SSTs until the estimate drops below 50%. It uses the
shared blocking pool. A pending single PUT can supply the complete SST
without a second encode. Multipart uploads release earlier blocks, so
a stalled multipart upload can still require a second encode. The active
table stays in RAM. A read-only mapping serves reads. Open scans may
retain the previous representation.

See the [spill measurements](unikernel-compaction-cost.md#avoiding-redundant-spill)
for the costs of the extra wait and the effect on local writes.

The normal uploader drains those SSTs when slots and object storage
become available. A spill does not advance the WAL replay point, require
a local fsync, or complete a remote checkpoint. If the local disk, 256
file slots or byte budget runs out, writers can still stall at the memory
limit. Recovery needs the WAL and the remote database. It can discard
every scratch file. A WAL outage can still block a guest flush. Graceful
close still waits for remote publication.

See [the measurements and test conditions](unikernel-pressure-spill.md).

The local-WAL deploy CLI uses two async Tokio workers and defaults to at
most 16 blocking workers. They are shared across vCPUs, filesystem work,
the cache and package loading. The default vCPU permit count is capped at
12 so VM preparation can wait on I/O using that same pool. An explicit
`--vcpu-threads N` overrides this and raises the blocking limit to
`max(16, N + 4)`. The two Greff peer workers and KVM's per-VM kernel
tasks are separate. An embedder supplies its own runtime.

See [the follow-up load tests](unikernel-local-wal-followup.md) for
measurements with 128 active volumes.

## When the WAL stops being the only copy

With the local WAL settings, [Greff's writer](https://github.com/jeromegn/blobtree/blob/15d48b8004e7b30accbb481a74e093c6b8cd132a/crates/greff-wal/src/writer.rs)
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

Only then can GC reclaim older WAL IDs. The prototype uses Greff's
60-second interval and minimum age for WAL collection. It leaves SlateDB's
other collectors at their defaults. The [volume fork experiments](unikernel-volume-forks.md)
cover how checkpoints affect retention for other tenants.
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

Opening a writer has an additional cost. Greff fences the previous writer,
selects the recoverable tail, re-replicates those WAL records at the new
epoch and seals the end. SlateDB then replays the rows into memtables.
The pinned revision performs the durable re-appends even on one peer.
The [local Greff experiment](unikernel-local-wal-recovery.md) reuses
validated records for a fixed single voter and prepares the next append
log in the background. Skipping replay after
a kill can hide acknowledged writes newer than the published manifest.
A clean shutdown normally publishes outstanding writes first.

Replay operates on a whole cell. A follower can lag during a quorum outage,
so a handoff must verify progress through the source's final acknowledged
sequence and exclude concurrent writers. The local peer is only reachable
in-process. Moving one live volume between independent databases requires
additional coordination and access to its source data.

## Reproduce the timing and recovery checks

```sh
scripts/agent-cargo.sh test --manifest-path "$(scripts/local-wal/manifest.sh)" --features unikernel-local-wal --lib -- unikernel_local_wal::
scripts/agent-cargo.sh test --manifest-path "$(scripts/local-wal/manifest.sh)" --features unikernel-local-wal --lib -- \
    unikernel_local_wal::tests::measure_ --ignored --nocapture
scripts/agent-cargo.sh test --manifest-path crates/unikernel-vmm/Cargo.toml \
    --lib -- nvme_emu:: nvme_overlay::
```

The wall-clock probes run on real local files. They observe the sequence
in the manifest and the peer's list of live records. A process kill tests
WAL replay while the host OS is still running. It cannot simulate power
loss, a failed device, multi-host failover or cloud object-store latency.

## Initial measurements before the embedded compactor and mmap cache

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
