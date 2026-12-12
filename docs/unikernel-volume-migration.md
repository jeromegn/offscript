# Moving a volume between buckets and regions

**Proposed design.** Move write ownership once. Keep immutable files where
they are until the destination needs a local copy. The VM can leave the
old host once the new owner can recover without that host. A separate
check establishes when this volume can survive loss of the old bucket.

Start with a bucket per region and one shared SlateDB database per storage
cell. A host can run several cells. Use distinct prefixes for each cell
and one regional namespace for replicas. Placement can change without
renaming a volume, rebuilding a database or starting a compactor per VM.

| Operation | What must be ready before the VM runs | Remaining dependency |
|---|---|---|
| Move within the same bucket | Published prefix, durable attachment, new owner | The shared bucket and its retention records |
| Fast move across buckets | Same checks plus verified access to remote backing files | Cold reads, some partial writes and compaction can require the old bucket |
| Independent move | Destination can recover the final version with all source access blocked | Destination storage, WAL and control plane |
| Saved snapshot | Immutable view and durable references | Its own placement policy, independent of the live volume |

Use **independent** for planned regional evacuation. Offer **fast** when
remote reads and source-region outages are acceptable. Never silently
downgrade an independent move. Neither policy is automatic disaster
recovery from a source that disappeared before the final cut.

## Concrete example

Montréal holds files X and Y. Amsterdam already has a verified copy of X.
Amsterdam takes ownership of the volume, writes Z into its own cell and
reads Y remotely on a cache miss. To become independent it can copy Y
once, or retire it if compaction has already replaced every live reference.
A saved snapshot that still uses Y has its own hold.

On a return trip, Montréal reuses any matching copies it **still holds**.
It needs Z if still live and any missing compaction outputs. Budget for the actual files,
including any mixed-tenant content. A deleted replica, a different
encoding or a rewritten SST can require another transfer. A full logical
volume scan and mandatory detach are unnecessary.

## Interfaces and durable state

The [prefix checkpoint experiment](unikernel-prefix-checkpoints.md)
on SlateDB `678a61d4` supplies the cut. Its current clone builder creates a
new database path. Production needs an import into a running shared cell.
The names below describe proposed operations.

```text
prepare_move(volume, expected_epoch, destination, policy) -> attempt
export_prefix(attempt, fenced_token) -> immutable_export
stage_import(attempt, immutable_export, fresh_slot) -> prepared_root
prove_local(prepared_or_live_root) -> receipt
commit_move(attempt, expected_epoch, prepared_root, optional_receipt) -> new_epoch
abort_move(attempt, expected_epoch) -> decision
move_status(attempt) -> decision, active_root, dependencies, bytes, last_error
```

| Record | Keys and ownership |
|---|---|
| Route | Stable volume ID, monotonic epoch, active cell and slot, pending attempt and decision. One linearizable authority serializes changes. |
| Move | Unique attempt ID, source epoch, destination, policy, phase, final export digest and prepared root. Bind every retry to this tuple. |
| Slot | Fresh, never reused physical key prefix in one cell. The cell records size, volume token, epoch, attempt and gate state. |
| Export | Immutable digest of volume ID, size, token, source sequence, format, clipped table views in read order, referenced packs and their identities. Include any VM device snapshot binding. |
| Object | Immutable ID containing origin cell incarnation, kind and physical file ID. Bind it to encoded length, format and a strong content digest. |
| Placement | Store ID, immutable bucket incarnation, key and version, verification status and holding roots. A regional index tracks copies. |
| Hold | Durable, idempotent reference from a root or attempt to a set of objects in one owning store. Only the owner can retire it. |

Use a stable store registry to resolve store IDs to region, authority,
bucket and access policy. Resolve credentials locally. Keep them out of
manifests and control records. Include the store incarnation so a deleted
and recreated bucket cannot inherit an old object's identity. Keep the
content identity stable across byte-for-byte copies.

A root is an immutable manifest of the volume's data and dependencies.
The live slot points to its current root. A hold prevents deletion of a
particular placement until the holder releases it.

The path `volumes-v1` in [the local backend](../src/unikernel_local_wal.rs)
is reused by different stores. Give new cells unique IDs. Register the old
root as an explicitly identified legacy cell. Preserve the source key bytes
of existing files. Mount them under a fresh slot, translating only the
prefix and preserving the block suffix and metadata key. A return to an
old host must never match its retired slot. Keep gate and attempt records
in a separate namespace so imports cannot copy write authority.

```text
Control plane                one volume route and one decision per attempt
                                    |
                          epoch e -> epoch e+1
                                    |
Montréal cell A                     |                 Amsterdam cell B
  source WAL -> sealed export ------+----------------> staged import
  retained immutable Y <-------- remote range read --- shared NVMe cache
  retained immutable X                                  local replica X
                                                        B WAL -> new Z
```

## Read path and native attachment

1. Resolve the active slot, its checked import descriptor and placement
   table when opening a volume. Share immutable descriptors and clients
   per cell. Do no global catalog lookup on a page hit.
2. Check the [device overlay](unikernel-local-wal-writeback.md), then
   destination writes. For older data, consult the imported table views
   in the same SlateDB read plan. Check the local block cache, a verified
   regional replica, then an authorized origin. Use bounded range reads
   for indexes, filters, data blocks and any referenced pack records.
3. Return zero only for a known hole, explicit zero or discard. A timeout,
   missing object, invalid checksum or absent permission is an I/O error.
   Retry only another verified copy of the same object. A partial write
   can need a remote read to merge its 512-byte sectors into a 4 KiB page.
   A full-page overwrite can proceed without the old page.
4. New writes and Flush/FUA use the destination WAL. A fast move adds no
   cross-region acknowledgment to that barrier. Preserve explicit zero
   masks until no older value can reappear. Do not bridge a failed
   barrier by switching owners.

### How an import joins a live LSM

Reserve an empty physical slot. Stage its immutable file list and install
one manifest edit through the destination writer, with a durable import
ID, activation sequence and root digest. Retry the same edit by identity.
Hide the slot until ownership commits. Reject overlap, incompatible key
formats, conflicting file identities and unsupported features before
activation. An ordinary union clone cannot install this edit in a live DB.

Imported records represent a frozen image at the import sequence. The
reader first applies the source snapshot's own visibility and ordering,
including deletes, then exposes the winning value at the local import
sequence. Older destination snapshots cannot see the import. Later local
writes win. Comparing sequence numbers from different cells directly is
incorrect. Scope the first implementation to put/delete block data with
no TTL or merge operators.

Persist flat, clipped runs with explicit precedence, physical key prefix,
source visibility bound and file origin. Exporting an imported slot
composes the bounds, carries forward the existing run order and places
newer local records ahead of it. Never chase parent databases on a read.
Normalize prefixes once per view. Share the normal cell compactor. A
compaction that removes a mask or collapses versions must cover all older
inputs in that span and respect live read sequences. Publish replacement
files before retiring the inputs. If the planner cannot represent the
result safely, leave the old view intact.

Flat metadata still allows read amplification. Budget overlap per key and
metadata bytes per cell. Reject a proposed move that exceeds admission
limits or compact just the affected spans before the pause. A cold
foreign run should not consume ordinary writable L0 slots. Account for
its read and compaction cost separately.

## The ownership decision

One control record owns the decision. The route authority and its recovery
path must remain available independently of the source region. A move of
a VM with multiple writable disks requires a single decision covering the
whole group. Start with one disk and reject partial group moves.

1. **Prepare.** Use compare-and-swap (CAS) to change `Active(A,e)` to
   `Moving(A,e,m,B)`. A still serves. Reserve a new B slot for attempt m and check placement,
   capacity and object access. For an independent move, pre-copy a
   preliminary immutable view while A runs. Keep the preliminary hold
   until replaced or abandoned.
2. **Freeze and fence.** Pause the VM, stop submissions, drain commands
   and serialize with timed writeback. Drain the overlay through the WAL
   for the first implementation. Propagate any error. Persist a source
   fence with the attempt, epoch, size and final token. Every write batch,
   timer, retry and reopened handle must validate the gate and epoch in
   the same serializable transaction as its update. A delayed transaction
   that read an open gate must conflict with the fence.
3. **Export.** Publish the prefix through the fence sequence and check
   the exact volume identity, size and token in that view. Hold every
   underlying file. No recovery dependency on A's unshipped WAL may cross
   the handoff. Bind VM memory and device state to that export. Resolve
   the snapshot token through a durable catalog. The existing eight-byte
   volume counter alone cannot identify a historical snapshot.
4. **Stage.** Persist B's import and holds. Verify the installed root
   through a cold reader. For a fast move check owner grants, immutable
   versions and access, including pack dependencies. Use the owner's durable
   inventory and probe each store through the actual read path. Avoid a
   round trip per object. An unprobed read can still fail. For independence
   reconcile the *final* dependency set with verified pre-copies. Copy any missing
   files, including concurrent compaction outputs. Prove locality below.
   If the remaining work exceeds the pause budget, abort before commitment.
5. **Commit.** Register the prepared digest on the moving record by CAS.
   Freeze that prepared root until the decision. CAS the exact record
   to `Active(B,e+1)` and retain m's decision. Require a matching
   locality receipt for independent mode. This is the only ownership
   change. Only then arm B's gate and resume the VM. A remains fenced.
6. **Retire.** Remove A's old live slot after the decision and reader
   drain. Preserve the export holds. Remove the preliminary hold and
   unused staging objects. Keep the decision recoverable across retries
   and later moves.

SlateDB fences writers at the cell level. Each volume also needs its own
gate. The current [commit path](../src/unikernel_local_wal.rs) assumes
one owner. A cell restart or writer takeover must recover its WAL and
revalidate its control epoch before serving. A partition or a timeout
never authorizes a new writer. Loss of the configured WAL durability
domain remains a separate failure mode. After a move, keep the old slot
fenced even if its state directory reappears. A stale driver cannot
reactivate a retired epoch.

Abort and commit compete on the same record. Abort selects
`Active(A,e+1)` and records the aborted attempt. Only that decision
allows A to reopen. Check the expected epoch and attempt in every
gate transition. Never infer which decision won from a later owner name.
A stale abort can only clean up its own staging resources.

| Failure or uncertain outcome | Recovery |
|---|---|
| Before commitment, including a failed fence or copy | Request abort by CAS. If it wins, invalidate staged B and recover A under the new epoch. If it loses, follow the durable decision. |
| Decision reply lost | Read the authoritative decision. While it is unknown, keep fenced writers stopped. An abort request can lose to commit. |
| Commit durable, B has not started | Recover B's prepared slot and activate it at the recorded epoch. Returning to A requires a new move. |
| Source bucket unavailable after fast cutover | Continue supported local operations. Fail unresolved reads and dependent writes. Preserve holds and retry localization. |
| Worker dies during transfer or cleanup | Reopen durable progress, revalidate identities and retry the same conditional operation. A worker lease can expire without releasing data. |

## Proving independence and managing copies

For an export, form the set of distinct live physical objects, including
all referenced blob packs. Deduplicate by immutable identity. Compute
transfer work by subtracting verified, retained objects in the destination
region. Sum the encoded sizes of the remainder. Add metadata, verification
traffic, retries and wasted preliminary copies when accounting for egress.

* **Copy.** Reserve one regional copy job per identity. Coalesce waiters
  across cells and moves. Stream into a new generation under `replicas/`
  with a bounded buffer. Persist resumable progress by object or part.
  Verify byte count and content digest against the export before publishing
  a receipt. Compute digests when creating new files. For legacy objects
  missing a trusted digest, budget a validation pass or refuse the move.
  A provider-specific object tag alone is insufficient.
* **Protect.** A verified copy becomes selectable only after the destination
  has a durable hold. Check each claim against the current generation so
  a pending deletion cannot race an attachment. Interrupted copies stay
  outside the live cell's data directories and cannot satisfy a read.
* **Switch.** Replace the placement table with a conditional manifest
  edit against the expected root. If compaction or another move won,
  recompute the remaining dependencies and reuse valid copies. Never
  replace newer page contents with old transferred data.
* **Prove.** Produce a receipt bound to the volume, owner attempt, export
  digest, installed root and placement generation. Require verified local
  bytes for every reachable object, plus local manifests, routing metadata,
  keys, formats, WAL recovery and any VM state needed for resume. Reopen
  with fresh caches and a store that rejects every source operation,
  including manifest reads and listings. Check volume token and sample
  reads. The complete inventory and byte verification establish coverage.
  Sampling alone cannot do so.
* **Release.** Drain readers and compactions that still use the old
  placement before releasing their holds. For fast moves this can happen
  long after the VM resumes. A failed release is retryable. Independent
  service must continue even if A is unreachable during cleanup.
  Send release requests from a separate reconciliation queue. The
  independent cell's read, write, restart and GC paths do no source I/O.

An independence receipt covers the named root. Keep subsequent writes
and compaction outputs in the destination's durability domain. A new
import, placement change or concurrent handoff needs its own validation.
An evacuation of **the entire source bucket** must also account for
other tenants, snapshots, clones, outstanding grants and unfinished
attempts. An independent live volume alone cannot authorize bucket deletion.

### Source retention and GC races

Each mounted root owns references directly against the physical owners.
In the first two-store experiment, use one durable prefix checkpoint per
export in A. Allow conservative retention until the last dependency on
that export disappears. Only A's retention service can edit its manifest.
For subsequent moves, add owner-side operations to acquire a new set of
holds from an existing live grant and to release a named set. Group by
owner and batch the changes. B must be able to give C durable references
to A's files without keeping B running.

* Record the attempt before acquiring holds. Derive hold IDs from the
  attempt, owner and immutable set digest. Retrying acquire returns the
  original result or reports retirement. The owner validates that a
  protecting root is still live in the same serialization order as
  publication of the new hold. No resurrection from an arbitrary file ID.
* Put source-side file sets in the owner's GC reachability calculation.
  Include temporary exports, attached views, dormant snapshots, active
  readers and compactions. An outgoing snapshot or clone acquires its own
  references before the old root can release them. Missing metadata must
  stop the affected deletion pass.
* In the separate regional replica namespace, mark a generation retiring
  with a conditional update only if it has no holds or copy reservations.
  Reject new claims on a retiring generation. Drain outstanding reads and
  delete that exact version. A retry cannot delete a replacement object.
* Reconcile abandoned attempts against their durable decision. Lost
  responses can leave extra holds. A reconciler can retry named releases
  after it proves no live reference remains. Keep tombstones or a fencing
  watermark against late retries. Never infer liveness from a cache hit,
  a timed-out worker, a dead VM, or an object's original timestamp.

A mixed SST can contain keys outside the moving volume. Check policy for
the **entire physical object** before remote access, cache admission or
replication. If any bytes may not enter the destination region, reject
that path. A separately budgeted source-side rewrite of the allowed range
can make the move possible. Keep credentials and raw objects inside the
trusted storage service. A restricted key view alone cannot isolate raw
bytes. Prefer grouping volumes by compatible placement policy at creation.

## Resource budget

These are proposed starting limits for a two-store experiment. Measure
them before choosing production defaults.

| Resource | Host-wide trial limit | Behavior at the limit |
|---|---|---|
| Shared async runtime | 8 worker threads | No per-volume thread or per-snapshot reader |
| Foreground remote ranges | 16 active, up to 256 KiB per range | Split larger reads, coalesce identical misses, backpressure at the device |
| Bulk transfer | 2 streams, 4 MiB of application buffers per stream | Pause on foreground pressure, resume by verified part |
| Pending transfers | 128 in-memory work items | Page through durable jobs, rotate fairly across tenants |
| Cache | Existing bounded mmap cache on local NVMe | Charge by bytes, bypass on bulk transfer, evict independently of holds |

The explicit payload budgets total 12 MiB at saturation. They exclude
resident mmap pages, indexes, descriptors, SDK and TLS buffers, allocator
slack, queued callers and existing dirty overlays. Bound queued bytes
and active requests separately. Use one shared byte limiter for bulk
copy and remote compaction, with a reserved foreground lane. Do not
hold a cell write lock across remote reads or copies. Abort preparation
if a source cannot sustain progress within the configured transfer budget.

Namespace cached blocks by physical object identity, kind, offset and
format. Include the immutable origin to prevent aliasing across stores.
Resolve the namespace once per table handle. Two byte-identical replicas
of that object can share entries. Cache misses must work with an empty
cache. Track remote request count as well as bytes. A single 4 KiB
read may first need index and filter ranges across a long network path.

## Implementation order and acceptance tests

1. **Prove two-store reads.** Use two isolated local object stores with
   distinct IDs and deliberately identical underlying path names. Route
   immutable data reads through a store adapter. Require explicit clients
   for retention, manifest edits and GC. Exercise the existing prefix
   view and a disposable writable child. Instrument every GET, range,
   LIST, PUT and DELETE by store and operation. Verify zero SST or pack
   writes for a prepared fast import of already published data.
2. **Attach to a busy shared cell.** Implement slot guards, manifest
   import, compaction and a versioned snapshot token. Test conflicting
   source and target sequence numbers, mixed files, shared packs, holes,
   zero masks, multi-sector writes, a destination with unrelated tenants,
   A → B → A and A → B → C. Check data and token against a reference
   block image through compaction and GC. Ensure no added database or
   worker per tenant. Benchmark a held source reader and a dormant snapshot.
3. **Exercise ownership and failure recovery.** Stop either host before
   and after each durable transition. Lose CAS replies, race stale drivers
   and timed commits, partition the route service, corrupt a copied object,
   interrupt a transfer, and run GC during import and release. Require
   at most one authorized writer, recovery of all acknowledged barriers
   within the WAL failure model, and eventual cleanup after recovery.
4. **Prove regional independence.** Run the two policies with cold and
   warm caches. Disable the source store, source WAL, and source services.
   Fast mode must signal failures for unresolved blocks. Independent mode
   must cold boot, read the full image including holes and metadata, write,
   flush, restart, compact and collect with zero source calls. Separately
   test a saved snapshot whose retention policy still requires A.
5. **Measure cost.** Try 2, 40 and 100 ms simulated object-store round
   trips, then actual regional stores. Cover 1, 16 and 128 active volumes,
   repeated moves, skewed hot sets, idle snapshots and a write-heavy
   neighbor. Compare ordinary local service against moving one tenant.
   Report pause time separately from pre-copy and catch-up, p50/p99 read,
   partial write and flush latency, maximum write stall, object requests,
   cross-region bytes by cause, retained bytes by root, RSS, cache residency
   and threads. Account for duplicated transfer during compaction.

### Protocol sanity check

Run `python3 scripts/check-volume-migration.py`. The
[bounded model](../scripts/check-volume-migration.py) enumerates durable
step orderings for one move, one potentially late write and one old
reader. It checks both policies and includes deliberately unsafe variants.
It treats a lost reply as recovery from the same durable state. Atomic
control decisions, correct conditional updates and reliable storage are
assumptions. It does not simulate real WAL recovery, simultaneous moves,
cache behavior or network performance.

### Code to build on

* [SlateDB's path resolver](https://github.com/greffcloud/slatedb/blob/384b4f593e14342cb914e05b848911bc7d17d088/slatedb/src/paths.rs#L31)
  resolves external table paths and pack paths. The
  [clone builder](https://github.com/greffcloud/slatedb/blob/384b4f593e14342cb914e05b848911bc7d17d088/slatedb/src/clone.rs#L223)
  writes a parent checkpoint through one object store. The
  [detach collector](https://github.com/greffcloud/slatedb/blob/384b4f593e14342cb914e05b848911bc7d17d088/slatedb/src/garbage_collector/detach_gc.rs#L88)
  examines checkpoint references before releasing it. Extend all three.
* Legacy Blobtree's [prefix router](https://github.com/jeromegn/blobtree/blob/3cfb02f817fcc6db5f8dc959db2e5113324679e2/legacy/blobtree-native/src/object_store.rs#L1818)
  and [snapshot copy](https://github.com/jeromegn/blobtree/blob/3cfb02f817fcc6db5f8dc959db2e5113324679e2/docs/snapshot-copy.md)
  demonstrate routing, resumable work and verified release. Its copy
  destination must remain offline during copying.
* Greff's [tenant migration protocol](https://github.com/jeromegn/blobtree/blob/3cfb02f817fcc6db5f8dc959db2e5113324679e2/crates/greff-tenant-migrate/README.md)
  supplies the source fence, attempt and route-decision pattern. Borrow
  that ordering while moving file references at the block layer.
