# Volume snapshots by key prefix

Use a native SlateDB checkpoint for the 32 bytes that identify a volume.
The volume's pages and metadata share that prefix. The caller gets one
checkpoint ID. A saved VM can keep the ID without keeping a reader, a VM,
or a compactor running. Moving the VM should require no background copy
of all the pages.

Offscript now pins the SlateDB fork with prefix checkpoints and tenant
scopes. The [live move path](unikernel-local-wal-move.md) uses
`tenant.published_view` for page ranges and retains the files itself.
A saved VM needs a durable checkpoint. The snapshot API below describes
the storage primitive. Deploy has no VM rewind command for this backend.
The older [fork experiments](unikernel-volume-forks.md)
explain why projecting only the child can retain an entire source cell.

## Snapshot and restore

```rust
let cut = db.create_prefix_checkpoint(&volume_prefix, None).await?;
let mode = DbReaderMode::Checkpoint(cut.id);
let from = CloneSourceSpec::with_checkpoint("source-cell", cut.id);
```

The reader and the clone builder use their existing APIs. A clone
takes its own reference before the caller releases the snapshot.
The critical change is that the **source** stores a smaller manifest.
It lists only table files whose key bounds intersect the prefix, clips
visible ranges to that prefix and preserves the physical file IDs.
A point lookup or scan cannot see the other keys in a shared file.
The object store itself remains trusted. Anyone with raw object access
can read the entire file.

1. Sample the committed sequence. If it exceeds the published sequence,
   flush the database's pending memory tables. The on-disk state now
   covers the initial sequence or the call fails. Take the snapshot at
   the published sequence, which can include concurrent writes. The
   prefix reader needs no source WAL. This avoids replay of unrelated
   keys and lets the WAL collector truncate independently.
2. Reserve a unique manifest version with a five-minute checkpoint.
   Write the projected metadata in a separate namespace. Replace the
   reservation with the final checkpoint in one conditional manifest
   update. Check the writer epoch and the reservation on retries.
3. Manifest GC lists view objects before reading the source log. It
   protects reservations and published references. It keeps these IDs
   out of the log deletion boundary. After an interrupted upload, the
   reservation expires and normal GC can collect the orphan. A lost
   reply after final publication still needs reconciliation.

Ordinary disk flushes keep their existing WAL contract. A VM snapshot
can cost more. A busy cell can have dirty data from unrelated volumes
to publish. If many VMs need snapshots, amortize this publication over
a batch. For an exact VM cut, stop its writes, drain the device and
serialize with writeback. Record the checkpoint ID and durable volume
identity with the VM state. Include any guest-owned dirty tail exactly
once. Offscript does not yet do this.

## What one 4 KiB snapshot keeps

The layout test writes one uncompressed 4 KiB page for each of 64
synthetic volumes in a single batch. It publishes them together, then
takes a checkpoint for one volume. It measures actual in-memory object
store sizes. The target file already exists. Its size is the amount
that could remain pinned once the live database replaces that file.

| Layout | Data files at publication | Total data bytes | Bytes kept by one view | View bytes | Two log updates, bytes |
|---|---:|---:|---:|---:|---:|
| Shared file | 1 | 266,990 | 266,990 | 490 | 980 |
| Eight groups | 8 | 268,656 | 33,582 | 554 | 4,196 |
| One file per volume | 64 | 280,448 | 4,382 | 554 | 28,388 |

All three checkpoints left the data object inventories unchanged.
The prototype added three metadata objects in each quiet case. These
counts exclude the initial flush, reads, listings, retries and any
subsequent compaction. They do not measure cloud latency or request
cost. Two snapshots can share the same file. Count distinct file IDs
when estimating total retained bytes.

A snapshot keeps an intersecting table or referenced blob pack whole.
Even a gap in a file's key range can cause conservative retention.
Compaction can replace the live file but cannot release a snapshot's
last reference. The best grouping depends on the write distribution
and snapshot lifetime. Start with bounded groups in a shared database.
Measure file count, retained bytes and aggregate manifest traffic under
skew and repeated snapshots before picking the group count. The fork
requires a stable segment extractor from database creation.

## Repeated snapshots and collection

Saving the same single 4 KiB page 64 times kept the original 4,380-byte
file. The test wrote 31,872 bytes in 64 small view objects and 273,664
bytes in 128 new manifest versions. Those are cumulative bytes written
before deleting any references. Old log versions are collectible. The
active checkpoint list still grows with snapshot count. For long histories,
test a shared, versioned index of snapshot references with one root in
the active manifest. GC must always see the previous root or its complete
replacement. Batch updates and reuse unchanged views.

The five tests in `slatedb/src/prefix_checkpoint_tests.rs` cover two
concurrent cuts of the same file, point reads and scans, an all-FF
prefix, pending WAL data, shared files, metadata collection, independent
writes and a source compaction with physical file collection. The last
case keeps the original file for A alive solely through the child and
removes the old file for B.

A local Offscript test build used a Cargo path override for SlateDB.
The harness temporarily included these five tests and adapted the two
[existing probes](../src/unikernel_local_wal/fork_probe.rs). It ran 21
selected tests, including the cache and local WAL tests. All passed.
The clone changed from two source files retained to one. In the Greff
case an update started in the WAL, and a fresh reader with only object
storage access saw the updated page and no neighbor key. Both GC probes
shortened grace periods in disposable stores. The tenant integration
subsequently updated the dependency pin.

## How this differs from a live move

The [cross-bucket migration design](unikernel-volume-migration.md)
proposes fast attachment, a fenced ownership switch and demand-driven
replication. Bucket draining is deferred.

* The existing clone builder creates a new database path in the same
  object store. It proves independent writes and shared backing files.
  The next primitive is attachment of a disjoint range to a running
  destination cell. Preserve file origin, handle sequence numbers,
  keep compaction shared and refuse collisions. Keep source objects
  reachable after the old compute host stops. A host-local bucket with
  no cross-host access cannot support this. Deleting a source database
  must respect all external references.
* A move needs a durable owner epoch and source fence. A checkpoint
  alone permits two writable copies. Test failed transfers before and
  after the ownership switch. Verify a reboot cannot revive the wrong
  writer. A fork intentionally permits two writers with separate identities.
* The experiment tags the high bit of a manifest ID and stores the
  projected metadata under `prefix-views/`. Version the format before
  deployment. Test older clients, mirrors, explicit deletion, GC during
  publication, expiry, and process failure at each write boundary.
* Projection scans the source manifest. Ordinary log updates still
  serialize its checkpoint list. GC lists the extra namespace and reads
  each distinct referenced manifest. At high snapshot counts, measure
  this cost before committing to one metadata object per saved VM.
