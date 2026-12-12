# Shared VM execution and volume durability

## What ships in this branch

`vm deploy` starts a task per warm VM. A tenant with a volume owns one VM,
one disk and one serial request queue. Stateless tenants have up to
`--workers` VMs. Each tenant admits at most `--queue` waiting starts and
has a bounded job queue of that size. A disconnected client cannot cancel
an in-progress boot or a commit.

`--vcpu-threads` caps concurrent blocking VM work across a deployment.
The default is the process's available parallelism. A permit is acquired
before submitting work to Tokio's shared blocking pool. The blocking
closure owns the permit, even if its caller goes away. No user-space
thread is reserved for an idle VM. KVM can still create per-VM kernel
tasks. A long CPU turn and synchronous file reads and syncs can occupy a
slot until they finish. This is cooperative scheduling at VM exits.

The [NVMe stepper](unikernel-async-storage.md) yields pending operations
during both startup and HTTP processing. The VM stays stopped until the
completion and any chained operations are retired. The same HTTP state
machine serves the synchronous API. In deployment it also yields during
guest fetches and when the response channel fills. The bounded channel
holds eight chunks. At most one additional descriptor is pending, with
data before any terminal error. A flat response transfers its vector
directly to the request handler.

### Failed storage operations

- The NVMe controller returns an error to the guest on a failed flush.
  A controller shutdown notification reports completion only on success.
  A failed shutdown flush sets the fatal status bit and keeps the overlay.
- The deployment recovers the quiescent disk before restarting a failed VM.
  If recovery fails, the tenant stops serving. A disk that cannot be safely
  detached must never be silently reopened.
- On removal or replacement, the old tenant stops accepting work and drains.
  If its final flush fails, the old version keeps its lock and dirty disk.
  Health reports `failed` and HTTP 503. The watcher retries before admitting
  a replacement. A failed startup that cannot flush also keeps the disk
  for a subsequent stop.
- Process shutdown drains all tenants and reports failures to the caller.
  A nonzero exit cannot save an uncommitted RAM overlay. Only the previous
  successful durability boundary can be relied upon.

## Validation on the local KVM host

The package suite (18), NVMe emulator tests (11), and the HTTP streaming,
NVMe storage and async NVMe pool suites (13) passed in both test modes.
The new cases pause an asynchronous commit during startup and during a
write while a second tenant runs on the only slot. They also cover
overload during startup, failed initialization with a dirty disk, guest
fsync failure, blocked reload, successful retry, failed final shutdown
and immediate and deferred controller shutdown failures.

For a before/after comparison, use the same guest ELF and `test262`
profile with `unikernel-vm,http` on the combined baseline `1d01cce93`
and on this change. Deploy 16 copies of the package tests' vault WAT on
separate 16 MiB local images, pin deploy to CPUs 10–13 and the HTTP driver
to 8, 9, 14 and 15. Start each app sequentially. On one keep-alive
connection per case, discard the first request and time 1,000 binary GETs
and 400 reads of a previously posted 48 KiB file. Then run eight clients
against eight apps, each making 201 binary GETs. Report 1,600 timed GETs
divided by the elapsed parallel phase, including the first GET per client.
Medians below cover seven alternating pairs on a shared host.

| Measurement | Before | Shared execution |
| --- | ---: | ---: |
| Process tasks after sequential startup | 38 | 22 |
| Process tasks after concurrent requests | 38 | 25 (23–28) |
| Resident memory after concurrent requests | 97.0 MiB | 93.8 MiB |
| Anonymous RSS at that point | 80.3 MiB | 78.0 MiB |
| Median 256-byte GET | 64.4 µs | 67.7 µs |
| Median 48 KiB GET | 176.0 µs | 178.7 µs |
| Eight-client throughput | 18,953/s | 19,001/s |
| Host executable text section | 55,337,888 B | 55,676,048 B |

Both versions had 16 KVM kernel tasks. The dedicated 16 application
threads disappeared. Tokio can retain spare blocking threads after a
burst. The limit applies to concurrent VM work. RSS ranges overlapped,
and the small-request median increased by about 3 µs. The seven
per-run small-request medians ranged from 63–67 µs before and 65–90 µs
after. Throughput was similar within that noise.

A real Vaultwarden WAL package on a fresh 1 GiB file-backed volume with
one execution slot and a test-only `synchronous=FULL` override passed
registration, login, cipher and encrypted attachment operations, then
login and decryption again after shutdown and restart. Five paired
existing-volume `/alive` checks on pinned CPUs measured 74.0 ms before
and 72.3 ms after at the median, starting once the listener accepted a
connection. These checks exercise local persistence. They do not test
power failure or real peer replication.

## Proposed SlateDB backend

This is a design for the next storage experiment. The changes above add
no SlateDB dependencies. The current file backend still uses local
`sync_data`. The tests simulate delayed and failing remote commits.

### Resource ownership

Start with one writable SlateDB database per storage cell, initially one
cell per host. Give each cell a stable ID and an object-store prefix. A
single bucket can hold many cells. The database groups WAL writes and
shares the manifest, memtables, compaction and garbage collection. Giving
separate databases the same bucket would leave those costs per database.
A replacement host can take over a cell without renaming its objects.

| Scope | State and limits |
| --- | --- |
| Host | Shared execution slots, bounded storage workers, NVMe cache capacity, total dirty bytes, network and copy concurrency |
| Cell | One fenced writer, quorum WAL client, compaction and GC budget, shared in-flight reads |
| Volume | Stable ID, ownership generation, one writable layer, optional immutable parent, dirty overlay, per-volume admission and byte limits |

Use fixed-width volume and layer IDs followed by the big-endian block
number. Start with 4 KiB values. Preserve untouched 512-byte sectors on
partial writes, including inherited sectors. The VMM already coalesces
dirty sectors into sorted runs. Its default 4 MiB per-disk cap still needs
a host-wide budget before running many dirty volumes. Count buffers held
by in-flight commits as well as resident overlays. Apply backpressure or
spill early when the host budget is exhausted.

### Durability contract

A completed write must be visible to that volume's subsequent reads. It
may survive a crash before a flush, including through early overlay spill.
It has no such guarantee until a flush succeeds.

1. Assign a per-volume ordered sequence under the current ownership
   generation. Capture the prefix covered by each flush. Commit changed
   blocks and the volume's sequence together in one atomic write batch.
2. Connect the fork's WAL writer to Greff's quorum writer. Group concurrent
   flushes across volumes. Trigger a WAL flush and wait for the covered
   writes' durability handles and the synced peer quorum. Enqueuing the
   batch or writing the local cache cannot complete a guest flush.
3. Advance the durable token and clear the staged prefix only after success.
   On timeout or an ambiguous result, keep it staged. Reconcile the durable
   sequence before retrying. Reject stale generations at the point writes
   are committed. A database writer epoch alone cannot fence a single
   volume while other volumes keep using that database.

For a vault, SQLite must issue a sync before reporting a transaction as
durable. WAL with `synchronous=FULL` requests that boundary on commit.
`NORMAL` can acknowledge a transaction before issuing a flush. The volume
cannot infer transaction boundaries from ordinary sector writes.

### Local NVMe

Start with the fork plus the quorum writer and the mmap block cache.
Extract the latter from `greff-core` with its serialization, locking,
validation and eviction tests. Measure the stripped binary and runtime
memory after each dependency. Add `greff-range-cache` only if traces show
enough additional hits to justify its memory and invalidation costs.

The mmap cache's clean file-backed payload is reclaimable. Its sharded
index, live mappings, pinned segments and decoded entries still cost
memory. In `greff-core/src/mmap_block_cache.rs`, `get_block` calls
`get_cached` inline. After dropping the locks, `decode_record` can incur
a disk fault on the calling thread. An async signature does not prevent
this. Run potentially faulting lookups and decoding on bounded storage
workers. Measure hot-hit scheduling overhead, cold p99, major faults,
anonymous RSS and file-backed RSS separately. Test a warm tenant while
another tenant scans more than the cache can hold. Scope cached entries
by database and immutable object identity across reader opens and restarts.

### Ordering a checkpoint after writes

Use the source volume's final batch to persist a unique move ID, ownership
generation and final volume sequence. Keep its SlateDB `WriteHandle::seqnum()`
as a lower bound. While that volume is fenced, unrelated tenants may keep
writing. The checkpoint may include those later writes without changing
the moving volume. This is why a lower bound is sufficient here.

The pinned SlateDB revision already has two relevant paths.

| Operation | Ordering and completion |
| --- | --- |
| `begin_checkpoint(All)` | Enqueues a forced flush on the batch writer. Cuts the WAL and freezes the memtable. The returned handle means the request was accepted. Wait for completion to get a persisted checkpoint covering the requested writes through L0. |
| `flush_with_options(Wal)` then `create_checkpoint(Durable)` | Waits for a WAL flush, then records the durable boundary observed by the manifest writer. No forced L0 flush. The pinned reader needs the source WAL reader and replay enabled. |

For a move, try the second path first. `Durable` alone can miss outstanding
writes. `All` is the simpler fallback if replaying a shared cell's WAL would
take too long or hold too much memory. Ordinary guest flushes need only
the quorum acknowledgement. Publishing a checkpoint per guest flush
would add manifest work for every sync.

**Check completeness on every open.** Greff's quorum reader can return
`WalTruncated` after a temporary outage. SlateDB's replay loop treats
that as end of input. A follower can poll again, but a pinned checkpoint
has no poller. Require both the expected move record and
`reader.last_committed_seq() >= final_batch_seq` before handing out
reads. On failure retry with a newly opened reader or stay unavailable.
Exercise this with one missing final WAL file and with a later write
from another volume. The source remains fenced during an ambiguous
handoff.

**Watch what the pin retains.** The checkpoint reader replays only the
WAL range in the manifest, but that range contains writes for the whole
cell. Greff peers truncate prefixes. One long-lived pin with a nonempty
WAL range can therefore retain newer WAL files for every tenant. Bound
the number and lifetime of such moves without expiring a parent still
in use. Once L0 covers the marker, a new L0-backed checkpoint of the
still-frozen source layer can replace the first pin. Verify the marker,
switch the parent atomically, drain old readers and release the old pin.

If the two-step path proves costly, prototype a `CheckpointScope::Wal`
that uses the existing `force_batch_writer_flush(false)` cursor and
does not request an L0 wait. Verify concurrent checkpoint bounds before
promising any exact sequence semantics. `WalWriter::flush` and
`WalObserver` already supply the ordered file boundary and durability
notification. Moving the *checkpoint record itself* onto peers to avoid
object-store publication would require crash recovery and GC to honor
it even if the source died before publishing a manifest. That is a
different protocol and needs separate justification.

Source references for this design are SlateDB `384b4f59` in
`slatedb/src/{batch_write,checkpoint,db_reader}.rs` and
`slatedb/src/memtable_flusher/manifest_writer.rs`, plus the local Blobtree
checkout in `crates/greff-wal/src/{writer,reader,gc}.rs` and
`crates/greff-core/src/{database,lineage}.rs`. The fork's
`skip_wal_replay_should_control_checkpoint_wal_reads` test covers a
WAL-only value. Greff's `CheckpointBackend::build_reader` explicitly
skips that replay. The combined move protocol has not been run.

### Moving a volume between databases

Greff's checkpoint fork records a checkpoint and physical source layer
inside one cell. Its existing cross-cell migration copies, catches up and
then cuts over. A lazy move needs a reference to a **different source
database**. The destination can open a separate read-only
`DbReaderMode::Checkpoint` against the source store and prefix. A bare
checkpoint UUID looked up in the destination is insufficient.

1. Stop admission on the source, drain the guest, flush to quorum and
   fence the old volume writer. Persist the handoff state so recovery
   can distinguish an interrupted move from a new owner.
2. Publish a checkpoint covering the final sequence. Open it against
   the source database and verify the move record as described above.
3. Prepare an empty destination layer and persist the source database
   locator, checkpoint, physical layer and volume geometry. Conditionally
   change ownership to the next generation. Only then admit destination
   writes. The old process can disappear. The source objects must remain
   readable and protected from GC.
4. Read locally first and fall back to the immutable parent on absence.
   Explicit zero and discard markers mask inherited data. A failed parent
   read is an I/O error. Never silently substitute zeros. Copy untouched
   blocks in the background under a bandwidth limit. Serialize each
   copy-if-absent with guest writes so a stale copy cannot win.
5. Verify coverage, durably remove the parent reference, drain live parent
   reads and release the source pin last. Persist progress and make retries
   idempotent. Initially allow one parent and require detachment before
   another move.

The pause includes fencing, drain, quorum sync, checkpoint publication
and ownership change. It does not include copying the whole volume.
A database-wide checkpoint can retain unrelated tenants' obsolete SSTs.
Measure that retention under churn and cap overlapping moves. If the
publication pause dominates, evaluate preparing a checkpoint in advance
and carrying a bounded immutable tail.

Before enabling this backend, test loss of a quorum before and after the
acknowledgement, a stale writer after handoff, a crash at every move step,
overlapping writes and discards during copying, and source GC while a
parent is pinned. Compare recovered bytes and durable sequences for
multiple volumes sharing the same database.
