# Moving a stopped local WAL volume

The [two-store prototype](unikernel-volume-migration.md) moves one volume
between two local state directories. It transfers write ownership and a
description of the old data. Cold reads can still need the original SSTs.
Keep **all previous object directories** mounted at their original absolute
paths. The original deploy process can stay stopped.

Use disposable stores under a single administrative and data residency
policy. Physical SSTs can contain data from several tenants. The adapter
limits the volume's reads to its projected key range, but a replica contains
the whole file. Do not give tenants filesystem access to these directories.

## Try it

Build the [local WAL backend](unikernel-local-wal.md), stop both deploys
gracefully and wait for the processes to exit. The CLI takes both exclusive
store locks. Other tenants sharing the stores also need to stop. Supply
the application and volume name used at creation.

```sh
bin=target/test262/offscript
"$bin" vm volume move vaultwarden --name data --local-wal \
    --state-dir "$from" --to-state-dir "$to"
```

Start the package with `vm deploy`, `--local-wal` and `--state-dir "$to"`.
Keep its normal package and environment settings. Move transfers disk
state only. It cannot move a running VM, its memory or a group of disks.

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

## What the prototype does

* [Export and ownership](../src/unikernel_local_wal/migration.rs) use the
  pinned SlateDB projection API. Publish outstanding source writes, briefly
  checkpoint the store and project a copy of its manifest in memory. Keep
  owner-local hard links under `.local-wal/objects/held` for the referenced
  files. Drop the ordinary checkpoint after export. Its expiry is five
  minutes if the coordinator exits. No hard link crosses stores.
* The destination commits the slot, import descriptor and preparation
  record in a single WAL batch. It opens the projected manifests before
  fencing the source. Each ownership transition waits for local WAL
  durability. This uses exclusive offline access in place of the proposed
  distributed ownership service.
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

The experiment conservatively retains hard links, replicas and retired
slots. Disk use can grow with moves and promotions. There is no automatic
reclamation, compaction of imported views, bucket drain or cloud adapter.

## Local validation

These observations use local directories on the same machine. They measure
the prototype, with no WAN or object-store service involved.

```sh
OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 scripts/agent-cargo.sh test \
  --features unikernel-local-wal --lib -- unikernel_local_wal:: \
  --include-ignored --skip measure_ --nocapture --test-threads=1
```

The 26 tests include an abrupt coordinator process exit after the source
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
