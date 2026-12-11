# Unikernel NVMe overlay and VM + disk snapshots (Track ST-1)

The emulated NVMe controller (`crates/unikernel-vmm/src/nvme_emu.rs`) can sit
on a pluggable storage backend (`NvmeBlockBackend`, defined in
`nvme_backend.rs`). This track adds three things on that path:

- a sector-masked 4 KiB write overlay that holds unflushed guest writes in VMM
  memory (`nvme_overlay.rs`);
- a two-threshold policy that limits how much the overlay holds while the
  guest runs and how much of it goes into a snapshot;
- controller + disk state inside `OFFSSNP1` `L1`/`L2` snapshot layers, plus
  `WarmVm` support for restoring, CoW-cloning and rolling back the disk
  together with guest RAM (`snapshot.rs`).

File and memory backings (`NvmeDisk::open_file`, `open_raw_device`, `memory`)
still write in place and are unaffected, apart from the snapshot rules listed
under "Limits".

## Backend contract and token

```rust
pub trait NvmeBlockBackend: Send + 'static {
    type SnapshotToken: AsRef<[u8]>;            // e.g. [u8; 8] = u64 LSN
    fn size(&self) -> u64;
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()>;
    fn poll_read_at(..) -> StoragePoll<ReadCompletion>;      // default: read_at
    fn commit_batch(&mut self, runs: &[(u64, &[u8])]) -> io::Result<()>;
    fn poll_commit_batch(..) -> StoragePoll<()>;             // default: commit_batch
    fn durable_token(&self) -> Self::SnapshotToken;
    fn rewind_to_token(&mut self, token: &[u8]) -> io::Result<()>;
}
```

The VMM keeps tokens in `SnapshotTokenBuf`, which stores up to 64 bytes inline.
A `[u8; 8]` LSN is never heap-allocated, whether the VMM reads it
(`durable_token_buf`), compares it before a rewind, or stores it in a snapshot.

`commit_batch` always gets runs that are sorted, non-overlapping and
512 B-aligned. The VMM calls it in four cases:

- on an `NVMe Flush` (only when something is staged; a Flush with an empty
  overlay makes no backend call);
- when a write would push the overlay past `max_unflushed_bytes` (a spill);
- when a single write is larger than that cap on its own (written through);
- at snapshot capture, when the overlay is larger than
  `max_snapshot_overlay_bytes`.

## Sector-masked overlay

`NvmeWriteOverlay` is a `BTreeMap<u64, OverlayPage>` keyed by 4 KiB frame
(`byte_offset >> 12`). Each page has:

- `sector_mask: u8`: bit `s` set means 512 B sector `s` of the page holds guest
  data;
- `data: Box<[u8; 4096]>`.

The overlay never reads from the backend to stage a write:

- **Writes.** A 512 B or 4 KiB LBA write copies its bytes into the page and
  sets the mask bits. `dirty_bytes()` (unique dirty sectors × 512) grows only
  for sectors that were clean. Rewriting a hot WAL/FAT/B-tree block overwrites
  the page in place. The `rewritten_sectors` counter tracks those overwrites.
- **Reads.** There are three cases:
  - The overlay is empty, or holds none of the range: the read goes straight
    to `backend.poll_read_at`.
  - Every sector in the range is dirty: the bytes are copied from the overlay
    and the backend gets no call.
  - Some sectors are dirty: the backend gets one call for the whole range,
    then the dirty spans are copied on top. If the backend returns
    `StoragePoll::Pending`, the dirty spans are copied into the future and
    applied when it resolves. A pending read must resolve to
    `ReadCompletion::Bytes`.
- **Flush.** `with_commit_runs` walks the pages in ascending order and merges
  adjacent dirty sectors, both within a page and across consecutive pages,
  into the fewest possible runs. A run made of a single segment borrows the
  page buffer. A run spanning several segments is copied into one contiguous
  buffer. The overlay is cleared only after the commit succeeds. If the commit
  fails, the data stays staged for the next Flush. An asynchronous commit
  keeps the overlay until `complete_pending_io` retires it, and the controller
  processes no other command in the meantime.
- **Write Zeroes** (`opc 0x08`) stages zero sectors through the same path.

## Two-threshold policy (`NvmeOverlayConfig`)

| Threshold | Default | Invariant |
|---|---|---|
| `max_unflushed_bytes` | 4 MiB | Overlay memory (`resident_bytes()` = pages × 4 KiB) never exceeds it. Before staging a write that would cross it, the VMM spills the overlay and then stages the write. A write larger than the cap on its own is committed directly (written through). `0` means every write is written through. |
| `max_snapshot_overlay_bytes` | 128 KiB | At `L1`/`L2` capture, if `dirty_bytes()` exceeds it, the overlay is committed first and the snapshot carries only the new token. Otherwise there are 0 backend calls and the dirty sectors go into the snapshot. |

The live cap counts resident bytes rather than dirty bytes because that is the
memory the VMM actually holds. For 4 KiB-aligned traffic the two are equal.
For scattered 512 B writes, resident bytes can be up to 8× dirty bytes.

**Async spills.** If `poll_commit_batch` returns `Pending` during a spill, the
rest of the command, from the segment that triggered the spill onwards, goes
into `PendingNvmeKind::Commit::post_spill_write`. `complete_pending_io` then
clears the committed overlay and stages that tail. The tail copy is the only
extra copy, and it happens only on this path.

## Snapshot format

`NvmeDeviceSnapshot` (`OFFSNVM1`, little-endian, validated on decode) holds:

- `NvmeControllerState`:
  - `lba_shift` and serial number;
  - PCI state: `cf8`, `command`, BAR0 and BAR0 sizing latches;
  - registers: `CC`, `CSTS`, `AQA`, `ASQ`, `ACQ`, `INTMS`;
  - all 5 SQs (`base`, `size`, `head`, `tail`, `cqid`) and all 5 CQs (`base`,
    `size`, `head`, `tail`, `phase`).
- `disk_size`.
- `durable_token`: a `SnapshotTokenBuf`.
- `unflushed_overlay`: ascending `(page_idx, sector_mask)` entries plus the
  dirty sectors packed together. A page that is 1/8 dirty costs 9 + 512 bytes.

In an `OFFSSNP1` layer this snapshot sits at the end of the payload, after the
Slot 3 pages, as a `u32` length followed by the bytes. Header flag bit 1
(`SNAPSHOT_FLAG_HAS_NVME`) marks it. Because it is inside the payload, it is
zstd-compressed and covered by the layer's SHA-256 digest. Layers without NVMe
encode byte for byte as before. A unit test checks this against the old
encoder, kept verbatim in the test. A reader that predates this change rejects
layers that carry NVMe state with "trailing bytes" instead of misreading them.

The device snapshot is stored in `VcpuSnapshot`, as a private
`Option<Arc<NvmeDeviceSnapshot>>`, rather than in a new `SnapshotLayer` field.
`SnapshotLayer` is built with struct literals outside this track (`lib.rs`
tests), and a new field would break them. Since `MaterializedSnapshot::top_vcpu`
is a `VcpuSnapshot`, a materialized `L0 + L1` template also carries its NVMe
state. Callers reach it through `SnapshotLayer::nvme_snapshot()`,
`nvme_durable_token()`, `set_nvme_snapshot()` and
`MaterializedSnapshot::nvme_snapshot()`.

## `WarmVm` lifecycle

**Capture.** `run_to_l1_checkpoint`, cooperative `HC_YIELD_ASYNC` suspends and
preemptive suspends all go through `capture_delta_layer`. When an emulator is
attached, it calls `NvmeEmulator::capture_snapshot()`, which checks the
controller is quiesced and then applies the snapshot threshold.

**Hibernate and ship.** The usual sequence is:

1. Capture the layer, call `layer.to_bytes(true)`, and destroy the VM.
2. Later, call `SnapshotLayer::from_bytes`, then `nvme_durable_token()`.
3. Open the backend at that token (`ResumeExclusive`) or branch it there
   (`ForkCow`).
4. Call `WarmVm::restore_from_layers(..)` and then
   `attach_restored_nvme(disk, &[&l2])`.

`attach_restored_nvme` restores the controller registers exactly, including
queue pointers and phase tags, stages the snapshot's unflushed sectors, and
sets `FLAG_RING0_NVME`. If the restore uses the same `resume_generation`, the
guest keeps its driver and queues: the clones in test 3 issue 0 admin commands
after resume. If the generation changes, the guest re-probes the controller
and rebuilds its queues.

**Templates and reset.** `WarmVm` keeps an NVMe template, the state that
`reset_to_template` rewinds to. It is set by:

- `run_to_l1_checkpoint`;
- `attach_restored_nvme`, from the newest `L1` in its layer list;
- `restore_from_layers_with_nvme`, from the base template's top layer.

It is set only when the disk can rewind, which means custom backends.

With a template set, `reset_to_template` (and `reset_and_reclaim_idle`) rewinds
the NVMe state before resetting Slot 3 and the vCPU:

- unflushed writes are dropped;
- `rewind_to_token` is called only if the backend's current token differs from
  the template's;
- the template's overlay is staged again;
- the controller registers are restored;
- pages the device wrote by DMA this turn are still queued for the Slot 3
  reset.

To rewind to a checkpoint other than the stored template, call
`reset_to_template_with_nvme(template, seed, &snap)`. To keep disk writes
across resets, call `set_nvme_template(None)`. `attach_nvme` and `detach_nvme`
clear the template, and hot swaps leave NVMe untouched.

## Measurements

These numbers come from `crates/unikernel-vmm/tests/nvme_snapshots.rs` with
`OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`, on a Ryzen 7950X host that other agents
were also using. Host-only timings vary by about 2× from run to run, so they
are given as ranges.

| Scenario | Result |
|---|---|
| Churn: 40 rounds of 4 KiB file blocks, 512 B raw sectors and a 4 KiB raw block (≈340 KiB of data plus metadata) | 0 `commit_batch` calls before `fsync`. The `fsync` made 1 commit with 3 coalesced runs totalling 26,112 B. 1,213 sectors were rewritten in place. Re-reads of unflushed raw sectors made 0 backend reads. |
| Spill (256 KiB / 32 KiB), streaming 1 MiB without `fsync` | 3 spills of exactly 256 KiB (1 run each). Peak overlay memory was 256 KiB. |
| `L2` #1, 16 KiB dirty (inline) | 11.0 KB zstd, 0 commits |
| `L2` #2, 112 KiB dirty (committed at capture) | 6.6 KB zstd, token only, 1 commit (2 runs) |
| Hibernate: `L2` with 81 Slot 3 pages + 40 KiB NVMe tail | 12.6 KB zstd. Encode 0.75 ms, decode 0.27–0.35 ms. `attach_restored_nvme` 3–12 µs. |
| `reset_to_template` with NVMe rewind | 15–18 µs warm (55 pages), 43–46 µs first reset (78 pages) |
| Portable `L1` with 16 KiB NVMe tail | 12.4 KB zstd |
| Overlay on the host: staging a new 4 KiB page | 120–130 ns warm, 0.7–2.9 µs cold (first touch of fresh heap pages) |
| Overlay: rewriting a dirty 512 B sector | 13–17 ns |
| Overlay: 64 KiB read served from the overlay | 1.6–3.9 µs |
| Overlay: flushing 4 MiB of contiguous dirty data | 1 run, 1.5–1.8 ms (coalescing copy into a new 4 MiB buffer) |
| Overlay: snapshot of a 4 MiB overlay | 0.1–1.2 ms |

On the hot write path, a staged write performs no backend I/O and allocates
once per new 4 KiB frame. Rewrites and fully covered reads allocate nothing.
Each flush or spill makes 3–4 allocations (run index, segment list, coalescing
buffer, reference list) no matter how many runs it produces.

## Limits and remaining costs

- **Coalescing copy.** A run spanning several pages is copied into a
  contiguous buffer, because `commit_batch` takes `&[(u64, &[u8])]`. A
  vectored commit (`&[(u64, &[&[u8]])]`) in `nvme_backend.rs` would remove
  this copy: about 1 ms per 4 MiB flush, mostly from touching the new buffer
  for the first time.
- **Partly dirty reads.** The backend reads the whole range, including the
  dirty sectors that are then overwritten. One call is cheaper than several
  for remote backends, at the cost of reading some bytes twice.
- **File and memory backings** carry no token, so they cannot rewind:
  `rewind_to_snapshot` returns an error. They are also never registered as
  reset templates. Restoring a snapshot onto them writes the snapshot's
  overlay in place.
- **Async reads** that need overlay patching must resolve to
  `ReadCompletion::Bytes`. `FilledInPlace` from a `'static` future is
  reported as an I/O error.
- **Rewinds** are refused while an async storage operation is in flight.
  Snapshot capture likewise requires `quiesce_check()`.

## Tests

- `nvme_overlay.rs` unit tests: staging, coverage, patching, coalesced runs,
  the frame accounting used by the cap, and the codec (round trip and
  rejection of corrupt input).
- `nvme_emu.rs` unit tests: churn through real NVMe commands, spill and
  write-through, async spill/read/flush through `take_pending_io` /
  `complete_pending_io`, snapshot restore on a CoW clone with wrapped queues,
  rewind, and commit at capture.
- `snapshot.rs` unit tests: byte-identical legacy encoding, and the NVMe
  section covered by the payload digest.
- `tests/nvme_snapshots.rs` (KVM): the four scenarios above against
  `VersionedBlockStore`. This is a reference backend with a `[u8; 8]` LSN
  token, one CoW `Arc` map of committed 4 KiB blocks per LSN, an O(1)
  `rewind_to_token`, branching from any token, and an event log of every read,
  commit and rewind. Mid-run `L2` suspends are deterministic: the backend calls
  `PreemptHandle::kick()` from the vCPU thread when the guest reads a marker
  block.
