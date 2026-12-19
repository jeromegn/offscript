# Writable volume forks for moving a VM

Use a [native prefix checkpoint](unikernel-prefix-checkpoints.md) for
a saved VM. The SlateDB prototype now shows that a writable clone can
share existing files while GC removes obsolete files belonging entirely
to another volume. A live shared destination still needs an attach
operation and a writer fence.

The [two earlier experiments](../src/unikernel_local_wal/fork_probe.rs)
below use Offscript's pinned dependency. They show why restricting the
child's view alone is insufficient and what the copy-based alternative
costs. Keep the ownership and failure tests from this design. Requiring
a complete copy after every fork makes repeated moves expensive.

## Which data would an old snapshot keep alive?

The pinned SlateDB revision is `384b4f59`. Its [clone builder](https://github.com/greffcloud/slatedb/blob/384b4f593e14342cb914e05b848911bc7d17d088/slatedb/src/db/builder.rs#L2705)
accepts a key range, as well as filters and projections per segment.
This applies to a new database at another path. It gives the child
a restricted view and its own writes. [Clone creation](https://github.com/greffcloud/slatedb/blob/384b4f593e14342cb914e05b848911bc7d17d088/slatedb/src/clone.rs#L179)
rejects projections with data WALs to replay because replay would bring
in other keys. It also creates a non-expiring parent checkpoint derived
from the original one. That [derivation](https://github.com/greffcloud/slatedb/blob/384b4f593e14342cb914e05b848911bc7d17d088/slatedb/src/manifest/store.rs#L169)
keeps the original manifest ID.

The [SST collector](https://github.com/greffcloud/slatedb/blob/384b4f593e14342cb914e05b848911bc7d17d088/slatedb/src/garbage_collector/compacted_gc.rs#L229)
protects the union of all files and referenced blob packs in the current
and checkpointed manifests. A single old snapshot can therefore retain
files belonging entirely to other tenants at that point in time. GC
can still remove superseded versions created later. A series of old
snapshots can retain multiple such sets.

WAL retention is different. [Greff's collector](https://github.com/jeromegn/blobtree/blob/15d48b8004e7b30accbb481a74e093c6b8cd132a/crates/greff-wal/src/gc.rs#L26)
skips empty replay intervals. A checkpoint fully published to L0 with
an empty replay interval doesn't hold back subsequent WAL truncation.
A nonempty interval can block prefix truncation even for unrelated writes.

A true range checkpoint would need to restrict both reads and the
source objects protected by GC. An SST or blob pack spanning two tenants
still has to survive as one object. The [layout experiment](unikernel-prefix-checkpoints.md)
measures this effect.

## What to borrow from Greff

* [Original split-on-fork](https://github.com/jeromegn/blobtree/blob/e3185eb8c08946640bbb5e56c8168acb6b7cd5d6/src/slate/lineage.rs)
  freezes a logical layer and gives each writer its own tip. A move only
  needs a destination tip. An independently writable clone needs two.
* Greff's later [fork implementation](https://github.com/jeromegn/blobtree/blob/303311ac653c4d2329d3b6c3a423662792a163e3/crates/greff-core/src/lineage.rs)
  keeps the source flat and pins the cell checkpoint. Its [range cache
  view](https://github.com/jeromegn/blobtree/blob/303311ac653c4d2329d3b6c3a423662792a163e3/crates/greff-core/src/checkpoint_reader.rs)
  speeds up reads at a sequence number. Cache entries can be evicted,
  and the view has no authority over physical file retention.
* [Tenant migration](https://github.com/jeromegn/blobtree/blob/303311ac653c4d2329d3b6c3a423662792a163e3/crates/greff-tenant-migrate/README.md)
  uses copy and delta replay before cutover. Borrow its durable source
  fence, migration attempt ID, routing epoch and verification discipline.
  For moving a whole cell, transferring its writer role and following
  its WAL can avoid per-volume forks altogether.

## Earlier handoff design with background copying

1. **Prepare the destination.** Reserve a fresh physical layer ID in the
   destination cell and a migration attempt ID. Share a follower of the
   source cell across moves from that cell. Verify access to the source
   objects and WAL before pausing the VM. A follower may have to replay
   the whole cell's unpublished tail. Keep it off the cutover path.
2. **Seal one volume.** Pause its VM, stop new I/O, finish outstanding
   device commands, and serialize with timed writeback. For the first
   implementation, drain to the durable WAL and fail the move on a
   flush error. Commit a fence identifying the attempt, owner epoch,
   layer, size and final volume token. A source writer must check the
   fence in the same serialization order as its commit. Today's
   [Disk::commit](../src/unikernel_local_wal.rs) assumes a single owner
   and would bypass the test fence. Reopening the old app must also
   enforce the fence.
3. **Validate and attach.** Read the expected seal and version from the
   same view used for base pages. Persist the destination's base
   descriptor, empty tip and durable migration state before switching
   ownership. The source must keep the sealed layer alive. One durable
   compare-and-swap of the routing epoch authorizes the new VM to run.
   Before that decision, rollback must revoke the prepared target before
   unsealing the source. If the result is unknown, resolve the recorded
   decision before resuming either side. After cutover, recovery follows
   the destination.
4. **Serve immediately after cutover.** Read the destination first and
   consult the sealed layer only on a miss. An absent page in both layers
   reads as zero. A missing base, unavailable WAL or unverified seal is an
   I/O failure. Full-page writes go straight to the tip. For partial
   writes, patch the merged 4 KiB page once. A zero page or discard needs
   an explicit mask so an older page cannot reappear. A flush waits on
   the destination WAL. The guest never receives credentials or a
   cross-tenant reader.
5. **Detach with bounded work.** Scan only allocated pages in the sealed
   volume range. Use small resumable batches and a shared host budget for
   I/O, memory and concurrent jobs. Copy only missing pages with
   transactional conflict detection against both foreground writes and
   stale migration attempts. Commit progress with each batch. Verify
   coverage and contents, drain in-flight base reads and durably drop
   the descriptor before releasing its source reference. A failed
   release can be retried. A failed copy must leave the base intact.
   Schedule detachment even for an idle VM.

A reader in [FollowLatest mode](https://github.com/greffcloud/slatedb/blob/384b4f593e14342cb914e05b848911bc7d17d088/slatedb/src/db_reader.rs#L56)
doesn't protect old physical files. Use short read views. If compaction
removes a file, refresh, revalidate the seal and retry from the last
durable cursor. A short lease on a managed reader is another option
for a bounded copy job. Never keep a reader snapshot for the lifetime
of a dormant VM.

**Availability constraint.** The VM can stop using the old compute host
as soon as the destination can independently read the sealed base. Until
detach, the base objects and any unpublished WAL must remain accessible.
The local prototype's only WAL voter lives on the source. To power off
that server safely, first move the WAL dependency to other voters, wait
for independent object publication and verify the seal from there, or
complete the copy. Local disk paths on the old server alone cannot
satisfy this.

## Snapshot IDs in the earlier design

Store a stable, opaque ID in the NVMe token. Resolve it through a durable
catalog to a volume ID, an immutable layer and its version, including
any backing dependencies. Give every active child and saved snapshot
its own durable reference. A background copy can relocate the layer by
publishing a new catalog location before retiring the old one. This
also permits a dormant snapshot to outlive its original server.

Current keys use a hash of app and volume names followed by a block
number. They already form a contiguous range. Separate the logical
volume name from physical layer identity before allowing a new tip in
the same cell or migrating back. Never reuse a physical ID. The NVMe
`durable_token()` call is synchronous and allocation-free. Do the seal
and catalog publication in an explicit snapshot phase. A small dirty
tail can then travel with the VM against the exact sealed version.
The [current backend](unikernel-local-wal-writeback.md) still drains
before capture and only validates the latest sequence.

Cap the read chain at one base for the first implementation. Finish a
detach before another move or split. A retained snapshot still costs
its live data and may share physical files with neighbors until
compaction rewrites them. Track live bytes, pending copy bytes and the
oldest dependency per source. Expiry of a migration worker's lease must
never destroy the only copy of a block.

## Reproduction and limits of the earlier experiments

Run the ignored storage experiments from the Offscript worktree. They
create only disposable state under the temporary directory. No KVM,
credentials or external services are required.

```sh
OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 scripts/agent-cargo.sh test \
  --manifest-path "$(scripts/local-wal/manifest.sh)" --features unikernel-local-wal --lib -- unikernel_local_wal::fork_probe:: \
  --ignored --nocapture --test-threads=1
```

On 12 December 2026 all three runs gave the same results. Each case
used a separate file containing only the neighboring volume's data,
then overwrote that data and waited for compaction. The control is a
second obsolete file written after the fork. Both files had left the
current manifest before collection.

| Experiment | Old neighbor file after GC | Later control file after GC |
|---|---|---|
| SlateDB projected clone | Retained | Removed |
| Sealed volume prefix with target offline | Removed | Removed |

The collector ran against real files. The tests closed old readers,
simulated expiration of temporary compaction checkpoints and used a zero
minimum file age in the scratch stores. They preserved all permanent pins.
Normally the [compactor protects inputs for 15 minutes](https://github.com/greffcloud/slatedb/blob/384b4f593e14342cb914e05b848911bc7d17d088/slatedb/src/config.rs#L1524).
These results establish reachability. They don't measure elapsed time
to reclaim storage in production.

* **Projected clone.** Native SlateDB storage, ordinary WAL, two separate
  L0 files. The child saw only one file and could write independently.
  After deletion of the original checkpoint, the clone's parent pin
  still referenced both files. Its checkpoint reader could still read
  the old neighbor value after GC.
* **Sealed volume.** Two local Offscript cells on one host, separate data
  directories and Greff peers. An independent cold reader found the
  seal and a page update still in the source WAL. The target changed a
  512-byte sector and masked a second page with zeroes before any bulk
  copy. With the target closed, the source processed neighbor updates
  and ran GC. On reopen the target still read its merged view. A stale
  source transaction and a conflicting copy both failed validation.
  Detach scanned four allocated pages out of 2,048 logical pages,
  installed the only one still missing and removed the dependency in
  one transaction. A further reopen succeeded after source removal.

The fixture hardcodes source identity and has only one attempt. It
exercises storage operations directly. It doesn't implement VM transfer,
routing or crash recovery of a distributed handoff. The next correctness
test should interrupt each step around the ownership decision, reopen
both sides, and prove that only the authorized writer can commit and
all acknowledged flushes survive. Measure time paused separately from
cold follower setup, first remote read and background copy throughput.
