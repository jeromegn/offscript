# Moving one local WAL volume between running deploys

The [two-store prototype](unikernel-volume-migration.md) moves one volume
between two local state directories. It transfers write ownership and a
description of the old data. Cold reads can still need the original SSTs.
Keep **all previous object directories** mounted at their original absolute
paths. The source deploy can continue serving other tenants or shut down
after the move.

Use disposable stores under a single administrative and data residency
policy. Physical SSTs can contain data from several tenants. The adapter
limits the volume's reads to its projected key range, but a replica contains
the whole file. Do not give tenants filesystem access to these directories.

When the hosts have separate filesystems, use the [private gateway
variant](unikernel-wal-peers.md). It also supports a local link with
simulated network latency.

## Try it

Build the [local WAL backend](unikernel-local-wal.md). Either or both
directories can have a running `vm deploy --local-wal` using this version.
Run the command as the same Linux user on the same host, in the same
network and filesystem namespaces. For a quick restart, have the destination
deploy load the package and its environment in advance. Do **not** create a
second volume there. Use the application and volume name from the source.

```sh
bin=target/test262/offscript
"$bin" vm volume move vaultwarden --name data --local-wal \
    --state-dir "$from" --to-state-dir "$to"
```

After success, route traffic for this app to the destination. If needed,
start `vm deploy` there with `--local-wal` and `--state-dir "$to"`. The first
request starts a fresh VM with the moved disk. Requests to the old volume
owner get HTTP 503. Keep the package loaded there if a return is likely.

The command does not switch ingress, copy the package or transfer VM memory,
connections or a group of disks. Allow downtime for this app. Drain time
depends on outstanding work, including clients reading streaming responses.
Other tenants keep their workers and disks.

If the command stops or returns an uncertain result, **retry the same
command with the same directories**. Do not recreate either store. The
protocol assumes the two WALs and store locks are authoritative and that
neither state directory is copied or rolled back.

| Last durable step | Who can attach? | Retry |
|---|---|---|
| Target prepared | Source | Re-export to include any later source writes. |
| Source marked moved | Neither | Verify the exact ticket on both sides and activate the prepared slot. |
| Target active | Destination | Return success for the same ticket. |

The move refuses an unrelated existing volume. A return to a former owner
allocates a fresh slot so obsolete pages cannot resurface. The old volume
token continues across the move. Each new page batch advances it as usual.

## Coordination

Each running deploy retains its single writer and exclusive process lock.
The CLI uses a [local control channel](../src/unikernel_local_wal/migration/control.rs)
to talk to each writer. A Linux abstract Unix socket identifies the state
directory by the device and inode of `.local-wal`. Both sides check the
effective UID. All processes under that UID are trusted administrators.
An idle store uses a temporary local writer and the same message protocol.
An older deploy with no listener still holds its lock, so the command fails
safely until that deploy is upgraded.

There is one listener per deploy, with up to four concurrent sessions. Each
session holds a reservation for a single logical volume. Message size is
bounded by 4 MiB for the descriptor, 128 KiB of pages and 8 KiB of framing.
Idle message I/O times out after 60 seconds. Run the same version of the
command and both deploys. Older relays and destinations reject a message
containing pages before the source can be fenced.
A disconnect releases reservations after any current storage operation
finishes. A drain or WAL commit runs to completion even if the CLI exits.
Graceful shutdown waits for these operations before closing the database.

* Reserve the volume in both stores. Check the target for a collision or
  completed retry before stopping a worker. Concurrent moves of the same
  volume fail and can be retried.
* In the source deploy, serialize with that tenant's startup, stop queue
  admission, finish queued work and flush the guest disk including timed
  writeback. Preserve a failed overlay for a later retry. No app-table or
  reload lock is held over this wait.
* All clones and pending I/O share the original attachment lease. Even an
  outstanding write future prevents final export. The reservation also
  blocks new attachments, including those from hot reload. Neither read
  nor write submission looks up a lease in the registry.
* After draining, read the final metadata or verify that the provisional
  [peer offer](unikernel-wal-peers.md#what-crosses-the-link) still has the
  final sequence. Stage the data references, fence the source, then
  activate the destination. The CLI relays each writer’s acknowledgment
  with the exact ticket. The source remains fenced after its reservation
  ends. A retry or return can use the same loaded package.

A move can publish a shared memtable, so neighbors still compete for CPU,
I/O and compaction capacity. Their requests do not wait for a store-wide
migration lock.

## What the prototype does

* [Export and ownership](../src/unikernel_local_wal/migration.rs) use
  the volume metadata written in the same batch as each page update.
  After draining, its sequence identifies the last update that must be
  covered. A newer write to another tenant cannot raise this requirement.
* For the first export of data or a large change, use the latest immutable
  manifest. Only request a shared memtable flush if the published sequence
  is behind the volume. SlateDB's `tenant.published_view` reads the
  current in-memory manifest and checks that the tables cover the volume's
  last commit. The range ends before the import descriptor and route.
  A reader gets one embedded checkpoint and the original SST paths.
  There is no temporary database, source checkpoint or WAL replay in
  this export. The source and destination still commit ownership changes
  through their own WALs.
* Hard-link the required SSTs under the owner's `.local-wal/objects/held`
  directory and sync it before sending the descriptor. Once linked, a file
  survives deletion of its original name. If a file disappears
  during acquisition, retry once if a newer manifest exists. Other failures
  abort the export while the source still owns the volume.
* A previously moved volume has a fresh local slot. If its creation record
  is newer than the published sequence, scan just that slot for its complete
  set of local pages. Stop on page 33 and fall back to projection. Up to 32
  pages travel through the local CLI, including explicit zeros and any
  earlier staged pages. The destination puts them in the same durable batch
  as its preparation record. They add no extra view or WAL sync.
* The ticket token covers the immutable views. The slot's own metadata
  carries the current disk token, which can be higher. This difference
  remains visible on another move with no intervening writes. The source
  retires the small slot atomically with its fence, after preparation.
  A replacement preparation deletes the interrupted attempt's staged pages
  in the same batch. Neither changes the on-disk encoding.
* The destination commits the slot, import descriptor and preparation
  record in a single WAL batch. It opens the projected manifests before
  fencing the source. Each ownership transition waits for local WAL
  durability. If a disk is attached, migration metadata can share the
  next WAL sync. After 8 ms without an acknowledgment it requests a flush
  itself. This wait applies only to control records. A guest flush can
  start immediately. The command always checks durability of its own batch.
  Local reservations rely on exclusive cell writers. Cross-host ownership
  remains a separate design problem.
* Each read checks the destination first, then immutable checkpoint views
  from newest to oldest. These share the cell's mmap and metadata caches.
  Each view has a read handle with no polling worker. A subsequent move
  carries forward direct object references. Unchanged volumes add no
  extra view. Changed volumes can add one. Admission stops at 16 views
  or a 4 MiB serialized descriptor. Blob packs are unsupported.
* A missing required object fails the read or partial-page write. A full
  4 KiB overwrite can proceed. Explicit zero pages mask earlier data.
  New writes and flushes use the destination WAL.
* [Read routing](../src/unikernel_local_wal/replica.rs) shares interest in
  an SST across mounts in the same destination cell. Track 64 evenly
  spaced byte positions over five minutes. Four or more remote range
  requests covering new positions and at least 16 positions in total
  qualify the file for promotion. Repeated cache hits add no pressure.
  At most two copies run per cell. A busy cell retries on later misses
  without keeping a work queue. The last reader or copy releases its
  in-memory placement record.
* A copy streams the entire immutable source file using a 256 KiB buffer.
  The mmap cache holds serialized blocks, so earlier range reads can
  overlap the transfer. Sync the temporary data and SHA-256 receipt,
  reread and verify length and digest, then publish the directory with
  an atomic rename and sync its parent. A cold reader checks the local
  copy again before first use. A failed transfer leaves the old route
  usable. A corrupt published copy raises an error.

Source files and paths are trusted. The checksum detects copy errors and
later replica corruption. It does not authenticate the original bytes.
An onward move can reread existing replicas to verify them. A return to
the original store prefers its held files.

The experiment conservatively retains hard links, replicas and older
slots exported by projection. Disk use can grow with moves and promotions.
There is no automatic reclamation, compaction of imported views, bucket
drain or cloud adapter.

## Running deploys on one host

The targeted suite for this change covers storage, deployment and KVM.
The package tests require a matching guest kernel and access to KVM.

```sh
OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 scripts/agent-cargo.sh test \
  --manifest-path "$(scripts/local-wal/manifest.sh)" --features unikernel-local-wal --lib -- unikernel_local_wal:: \
  deploy_move_one_live_wal_volume_and_back \
  deploy_failed_flush_blocks_reload_and_fails_shutdown \
  deploy_failed_init_keeps_dirty_disk_until_flush \
  deploy_one_cpu_can_serve_another_tenant_during_quorum_wait \
  deploy_shutdown_stops_accepting_and_finishes_in_flight_requests \
  unix_dir_volume_app_start_failures_exclusive_attach_and_hot_reload \
  --include-ignored --skip measure_ --nocapture --test-threads=1
```

The tests include holding an unfinished commit after dropping its disk,
stalling one coordinator while moving another volume, and projecting a
published prefix alongside a neighbor whose data still needs WAL replay.
The first sustained-write run exposed that last case. Its return move failed
before fencing. After the fix, the same vault reopened at the source and
moved successfully.

### Original checkpoint path

For the local comparison on 2026-12-12, two KVM deploys each ran Vaultwarden
and an independent disk-backed Wasm tenant. Each neighbor looped on a 100-byte
HTTP POST, `fd_sync`, then GET with a byte comparison. Each run started with
a fresh 64 MiB vault. Create a user at A, move to B, retry, create a second
user there and move back. Then time ten alternating moves. Verify both
logins, decrypted ciphers and attachments after each move and check for
HTTP 503 at the former owner. Insert a 200 ms control window before each
outbound move and after each return, with both neighbors still writing.

Use three runs with an immediate WAL flush for every control record, then
five with grouping. The shared host had no concurrent Offscript builds from
this experiment and no artificial network latency.
For the neighbor columns, pool requests from both stores by the start of
the POST through completion of the matching GET. Include a pair in the
window in which it started. The CLI time includes drain, publication,
transfer of the descriptor and the ownership decision. The subsequent
request to boot the app is separate.

| Configuration | Window | Write/read pairs | Median | p95 | p99 | Max |
|---|---|---:|---:|---:|---:|---:|
| Immediate | Control | 1,899 | 6.25 ms | 6.59 ms | 8.29 ms | 52.14 ms |
| Immediate | 30 moves | 1,265 | 6.23 ms | 11.86 ms | 12.55 ms | 25.83 ms |
| Grouped | Control | 3,228 | 6.21 ms | 6.49 ms | 6.66 ms | 10.40 ms |
| Grouped | 50 moves | 2,280 | 6.16 ms | 7.32 ms | 13.66 ms | 28.54 ms |

With grouping, both neighbors completed at least 20 verified write/read
pairs during **each** move. The command took 134 ms median, 162 ms p95
and 312 ms maximum. The next `/alive` took another 95 ms median with
the package's static files already extracted. The first move into each
new destination required 237–516 ms for that request.

Grouping reduced the recurring p95 cost. The pooled p99 still shows a
slow tail. In the 312 ms move both stores slowed down together, accounting
for 33 of the 35 pairs that took at least 10 ms during the 50 moves.
The last two runs repeated the comparison after this outlier. Neither
exceeded 9.5 ms per pair during a move. The cause of the outlier is
unresolved. These windows establish progress and do not bound latency.
On an idle mounted neighbor that never flushes, the grouping timer can
add about 8 ms per metadata batch to the move.

A separate test delivered SIGTERM to the source during publication with
another HTTP request left incomplete. The server enforced its 250 ms
connection grace period, the command finished successfully and the vault
verified at the destination. Moves between a live and a stopped store
also passed in both directions. These checks cover same-host process
lifecycle and WAL recovery. They do not simulate loss of the host.

## Initial offline measurements

These observations use local directories on the same machine. They measure
the prototype, with no WAN or object-store service involved.

```sh
OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 scripts/agent-cargo.sh test \
  --manifest-path "$(scripts/local-wal/manifest.sh)" --features unikernel-local-wal --lib -- unikernel_local_wal:: \
  --include-ignored --skip measure_ --nocapture --test-threads=1
```

The initial 26 tests included an abrupt coordinator process exit after the source
fence, a retry after interrupted preparation with an intervening write,
return trips, missing and corrupt files, partial writes and a cold reopen
after deleting both the disposable source and destination cache. The exit
test leaves both stores unclosed and recovers through their WALs. Host
power loss was outside this test.

Two runs on 2026-12-12 used a 2 ms artificial delay per remote request
during reads. The first run overlapped a CLI build. The second ran after
the build finished.

| Check | Observed |
|---|---|
| Handoff of 16 volumes with 256 KiB written each | 1.49–1.50 s total in already open stores, zero imported SST range reads |
| Read all 16 concurrently while a neighbor commits | 2 replicas for 2 physical files, 2.82–2.90 MB of foreground ranges, one neighbor commit in 5.6–5.8 ms per run |
| First page of a separate 2 MiB fixture | 3 remote ranges, 9.7–9.8 ms, zero additional requests for 32 rereads |
| Scan of that fixture | 589–601 kB of foreground ranges including the first page, plus one complete SST transfer |
| Reopen the promoted fixture without the origin or block cache | All 2 MiB matched, zero remote ranges |

The counters cover the import adapter's foreground range requests.
They exclude publication of the source memtable, manifest operations,
directory checks and the additional bytes streamed during copying.
One neighboring commit per run cannot establish tail latency.

Two separate Vaultwarden KVM runs used fresh 64 MiB volumes, the port's
normal SQLite settings and no simulated delay. Each run created a vault,
shut deploy down with SIGTERM, moved A → B, created a second vault,
then moved B → C → A. At every destination the client logged in, synced
and decrypted each available user's cipher and attachment. All checks
passed. The CLI took 614–615 ms, 564 ms and 414–464 ms respectively,
including opening and closing both stores. Launch through the first
successful `/alive` took a further 274–468 ms. These are offline moves.
A live handoff needs independent ownership fencing and a separate pause
measurement.

### Direct projection and small changes

A separate instrumented run on the original code attributed a median
39 ms to creating the checkpoint (including publication), 17 ms to
deleting it and 7 ms to retaining files. Removing the live checkpoint
alone left a median of 117 ms in ten warm moves. Scanning a recently
imported slot found eight pages in eight of ten moves and 20 in the
others. The 32-page cap gives those cases some headroom while bounding
the data sent through the coordinator. This is a prototype threshold.

Repeat the same KVM workload on the home XFS volume, alternating five
fresh runs per binary with no overlapping builds from this experiment.
Both versions use the same WAL grouping and fsync settings. The baseline
is `d562e9de2`. The host was shared. All 120 moves, including the initial
ones, passed the former-owner check and the vault verification.

| Measurement | Original median | New median | Original p95 | New p95 |
|---|---:|---:|---:|---:|
| First move after creating the first account, 5 runs | 168 ms | 148 ms | — | — |
| Return after creating the second account, 5 runs | 146 ms | 125 ms | — | — |
| Subsequent move command, 50 moves | 133 ms | 63 ms | 176 ms | 70 ms |
| Next warm `/alive`, 50 requests | 86 ms | 83 ms | 210 ms | 133 ms |
| Paired command plus warm `/alive` | 232 ms | 146 ms | 368 ms | 210 ms |

The paired row sums those two samples for each move. It excludes the
former-owner probe, ingress changes and client retries. A first request
at a fresh destination also has to extract static files. It ranged from
232–275 ms before and 234–465 ms after, only five samples per version.

For neighbors during moves, p95 fell from 6.76 to 6.56 ms and p99 from
9.08 to 7.15 ms (2,281 and 1,040 verified pairs). The shorter windows
contain fewer pairs. Both neighbors made progress in every window.
The longest move took 456 ms before and 292 ms after. In the latter,
both stores slowed together, with individual pairs taking 155 and 169 ms.
The new binary also saw a 141 ms pair during a control window.

The optimized CLI grew by 4,000 bytes on disk. The extra data in an
export is transient and can be present at both writers and the relay
during serialization. Page values enter the destination batch as owned
`Bytes`. There is no additional bookkeeping on regular guest disk writes.
An already-completed retry took 29 ms in both versions. A local `perf`
sample traced about 20 ms of CLI startup to `fastant` clock calibration
via Foyer, before the source stops serving. A long-lived coordinator
would avoid paying process startup on each move.

A separate run kept one vault moving for 50 timed hops after the two
initial moves. The command took 67 ms median, 80 ms p95 and 122 ms maximum.
The two neighbors each completed at least nine verified pairs in every
move window. Their pooled p99 was 6.63 ms during moves and 6.53 ms in
control windows. This did not reproduce the simultaneous stall above.
The cause remains unknown.

The recovery test exits a child process after fencing and before
activation, once for projected files and once for pages in the WAL.
The parent reopens both stores, completes the move and checks the disk
token and contents. The tests also cover replacing an interrupted stage
after a partial overwrite, moving again with no new writes, exactly 32
and 33 pages, an absent manifest and losing the original SST names.
In a separate compatibility run, the older CLI rejected the new message
and the source kept serving. Retrying with the new CLI succeeded. The
older deploy then reopened the moved volume and verified both accounts.

## Tenant scope integration checks

In eight alternating pairs on four pinned CPUs, the test
`sixteen_volumes_share_physical_copies` measured the following medians.
The baseline used `be14a4fc6`. Both builds used local synced WALs.
The handoff timer includes attachment. The memory figure covers the
whole test process, including the later concurrent reads.

| Metric | Baseline | Tenant scopes |
| --- | ---: | ---: |
| 16 handoffs | 638 ms | 635 ms |
| Neighboring commit during reads | 5.76 ms | 5.82 ms |
| Peak resident memory | 45.3 MiB | 45.5 MiB |

The ranges overlap. An earlier run showed a 13 MiB increase in RSS.
Linux `smaps` attributed the difference to executable mappings.
The table uses fresh copies of both binaries read sequentially before
the runs. Sampled anonymous memory was about 13 MiB in both builds.

To test recovery across versions, set `OFFSCRIPT_MOVE_FIXTURE_BIN` to a
second Offscript library test binary and run
`crash_between_fence_and_activation`. The child exits after the source
fence. The parent must complete the move and verify the data, token
and exclusive attachment. Both directions passed against the baseline,
including the case with staged pages. Testing an older parent required
adding the child binary selector to that test.
