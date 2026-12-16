# Unikernel Ring-0 NVMe storage (Track BM-2)

A guest can own a PCIe NVMe 1.4 controller directly: a raw block device at
`/dev/nvme0n1` and a persistent FAT32 volume at `/nvme`, both served inside the
guest with **no `HC_HOST_CALL` exits**. In a KVM microVM the controller is the
VMM's NVMe emulator (`crates/unikernel-vmm/src/nvme_emu.rs`) backed by a file,
a raw block device, or memory. On bare metal it is the real device.

## Pieces

| Piece | Where | Notes |
|---|---|---|
| PCI scan, BAR0 decode/assign | `crates/unikernel-nvme/src/pci.rs` | Type-1 config ports `0xCF8/0xCFC`, class `01:08:02`; enables Memory Space + Bus Master + INTx Disable |
| NVMe driver | `crates/unikernel-nvme/src/nvme.rs` | `#![no_std]`, poll mode, admin queue + 1 I/O queue pair, phase-tag polling, PRP1/PRP2/PRP lists, 16 KiB bounce buffer |
| Block cache + FAT32 (VFAT/LFN) | `cache.rs`, `fat32.rs` | 16 x 4 KiB write-back cache (file writes stay cached until a boundary), auto-formatter, MBR or superfloppy |
| Ring-0 glue | `crates/unikernel-host/src/wasi.rs` | WASI `path_open`/`fd_*`/`path_*` on `/nvme` and `/dev/nvme0n1` |
| `node:fs` glue | `crates/unikernel-host/src/offscript_shims.rs`, `src/node_compat/mod_fs.js` | Path ops 1–9 plus native fd ops 10–14 (`open`/`read`/`write`/`sync`/`close`) |
| VMM emulator | `crates/unikernel-vmm/src/nvme_emu.rs` | PCI `00:04.0` `1b36:0010`, BAR0 `0xFE00_0000` (16 KiB), Identify, queue create/delete, Read/Write/Flush/Write Zeroes/DSM |

The host turns the device on with `RunRequest::nvme` for one-shot runs, or
`WarmVm::attach_nvme` for pooled VMs. Either way it sets
`FLAG_RING0_NVME`. The guest probes lazily on first use, maps BAR0 uncacheable
with `vm_traps::map_mmio_uc`, and DMAs straight from Slot 3 (identity mapped,
`ensure_dma_phys`).

BAR0 lies outside every KVM memory slot, so each register access is an MMIO
exit. PCI config-space accesses are port I/O exits. The emulator handles both
synchronously inside `run_cwasm_once` and the `WarmVm` run loops. A doorbell
write processes the submission queue right away, so the completion is ready
before the guest polls.

### Policies

- **Layout.** A blank namespace is auto-formatted as a FAT32 superfloppy.
  A raw tail is left outside the volume for block engines:
  `capacity / 16`, clamped to 1 MiB–1 GiB and 1 MiB aligned. Existing volumes,
  MBR-partitioned or superfloppy (`mkfs.fat`, QEMU images), are mounted as is.
  Writes to `/dev/nvme0n1` invalidate any cached FS blocks they overlap.
- **Durability.** `fd_sync`, `fd_datasync` and `fsyncSync` (on any `/nvme`
  or `/dev/nvme0n1` descriptor, directories included) write back every dirty
  cache block and FSInfo, then issue an NVMe `Flush`. With a file backing,
  the emulator turns that into `fdatasync`. When the call returns, all data
  and metadata written before it are on the device.
- **Write-back.** File writes (`fd_write`, `fd_pwrite`, `node:fs` `writeSync`)
  leave what they dirty in the cache: the directory entry's size and mtime,
  FAT and FSInfo updates for new clusters, and partial 4 KiB data blocks.
  Aligned 4 KiB data goes to the device directly. An entry whose bytes do not
  change is not dirtied (same size, mtime in the same 2 s FAT tick). Dirty
  blocks are written back, without a `Flush`, at these boundaries:
  - path operations (`path_open`, mkdir, rmdir, unlink, rename, `rm -r`),
    `fd_close`, truncate (`fd_filestat_set_size`, `fd_allocate`) and
    `writeFileSync`, as before;
  - the `HC_READY_FOR_REQUEST` checkpoint, the end of every request turn
    (before the response is published, also on the Ring-0 TCP server), and
    guest exit (`HC_DONE`, `proc_exit`, traps), through
    `wasi::nvme_writeback`. The host may snapshot, reset, detach or stop the
    VM only at these points (`vm deploy` detaches the volume after the last
    turn), so an acknowledged response's writes are in the backing file even
    if the VMM is killed afterwards.

  Between boundaries, dirty data is bounded by the cache: at most 16 dirty
  4 KiB blocks (64 KiB) plus the FSInfo counters. A miss on a full cache
  writes back the least recently used block. `L2` suspends need no write-back:
  RAM and the controller are captured together.
- **Exits.** The completion-queue head doorbell is deferred until half the
  queue has been consumed; the admin queue still rings on every command. Only
  one command is in flight, so the queue can't overflow. This cut exits per
  command from about 2 to about 1.1 (WASI writer: 216 → 139 exits).
- **Snapshots and resets.** Writes by device DMA bypass KVM's dirty log. The
  emulator keeps its own DMA-dirty page bitmap, and `WarmVm` merges it into
  the pending reset set. It does this when it fetches the dirty log, and when
  the controller is attached or detached. A reset or hot swap bumps
  `resume_generation`. The guest then drops its driver state and probes
  again, and bring-up resets `CC.EN`.
- **Non-NVMe VMs pay nothing at runtime.** The driver lives in
  `offscript-unikernel-nvme`, built with `opt-level = "s"`, no overflow checks
  and no debug assertions. Indexing that could panic was replaced with
  `get`/`first_chunk`/`as_chunks`. This matters because KVM counts every
  `.data` page the guest reads as dirty, and under PIC the panic `Location`s
  land in `.data`. Doing this took the `.data` growth from +7.4 KiB to +1.7 KiB.
  A sibling branch fixes the same drift more generally with a `linker.ld` rule
  that places library CGUs first.

## Measurements

KVM on the shared development host, `OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`, one
run each. Timings are indicative only; exit counts and byte counts are exact.

### Kernel image cost

| | Base (`9ac2d57b6`) | BM-2 | Delta |
|---|---|---|---|
| RX `PT_LOAD` | `0x1e0e4f` | `0x1f14af` | +65.6 KiB (≈59 KiB left below 2 MiB) |
| RW file size (`.data`) | `0x1c558` | `0x1cc18` | +1.7 KiB |
| RW mem size (`.bss`) | `0x23000` | `0x23000` | 0 |
| `examples/loop.ts` Slot 3 dirty (no NVMe) | 596 KiB | 596 KiB | 0 (budget < 600) |

### `--node-compat` app (`tests/nvme_storage.rs`)

This is the CLI's whole-program ES module path on an engines-only kernel with
`host_cap_flags = 0`, against a 64 MiB file-backed namespace. The test asserts
that every VM exit except the final `HC_DONE` was NVMe PCI or MMIO.

| Run | kvm_run | Exits | NVMe commands | Moved | Flushes |
|---|---|---|---|---|---|
| Writer | 149.7 ms | 239 (36 PCI, 202 MMIO) | 4 admin + 176 I/O | 7320 KiB read, 8500 KiB written | 5 |
| Reader (second VM, same image) | 14.7 ms | 119 | | | |
| Interop (host `mkfs.fat` image, raw-device backing) | | 78 | | | |

Throughput inside the writer, measured with `Date.now()` around 1 MiB
`readSync`/`writeSync` calls:

| Path | Size | Time | Rate |
|---|---|---|---|
| Raw `/dev/nvme0n1` write + `fsyncSync` | 3 MiB | 18.4 ms | ≈163 MiB/s |
| Raw `/dev/nvme0n1` read | 3 MiB | 26.6 ms | ≈113 MiB/s |
| `/nvme/bulk.bin` write + `fsyncSync` | 4 MiB | 19.8 ms | ≈202 MiB/s |
| `/nvme/bulk.bin` read | 4 MiB | 35.0 ms | ≈114 MiB/s |

Writes include the `fdatasync` on the host file. Reads come out slower than
writes. A likely cause, not yet profiled, is that `node:fs` reads cross the
shim as an owned `Vec` and are copied again into the JS `Buffer`.

### WASI Preview 1 unit on a pooled `WarmVm`

48 MiB in-memory namespace with 4 KiB LBAs, `host_cap_flags = 0`,
`host_call_count() == 0`.

| Run | kvm_run | Exits | Commands | Dirty |
|---|---|---|---|---|
| Writer (mkdir, 64 KiB + 100 B write, seeks/reads, `fd_readdir`, raw 16 KiB) | 2.08 ms | 139 (36 PCI, 102 MMIO) | 4 admin + 79 I/O; 80 KiB read, 400 KiB written, 3 flushes | 488 KiB |
| Reader after cross-tenant hot swap | 0.59 ms | 68 | 4 admin + 9 I/O; 108 KiB read | 400 KiB |
| Reader after same-tenant reset | 0.59 ms | 68 | 4 admin + 9 I/O | 400 KiB |
| Writer as a one-shot module (512 B LBAs) | 2.19 ms | 113 | 54 I/O | 456 KiB |

The reader first checks that the pages the previous request DMA'd into are
back to the template's zeros. I ran a negative control with the DMA-dirty merge
disabled: the reader failed that check, exiting with code 50.

### QEMU reference (`crates/unikernel-nvme/src/qtest.rs`)

The same driver drove QEMU's NVMe model (`qemu-system-x86_64 -qtest`):
"QEMU NVMe Ctrl", VS 1.4, 512 B LBAs, MDTS 512 KiB, volatile write cache
present. It ran 87 commands with 984 KiB bounced and 4 flushes. It mounted a
`mkfs.fat` image, and `fsck.fat` accepted the driver's writes.

### Deferred metadata write-back (Vaultwarden)

Before, every WASI write ended with a write-back, so FAT's per-write entry
update (size, mtime) rewrote the directory block after each data write. The
real Vaultwarden `.offspkg` (`vw-2026.6.0`, SQLite rollback journal,
`synchronous=FULL`) on a 1 GiB file-backed volume (512 B LBAs, 4 KiB
clusters), counted with temporary NVMe tracing:

| Workload | | Writes | Distinct LBAs | Same-LBA rewrites in a flush interval | Flushes / host `fdatasync` |
|---|---|---|---|---|---|
| Fresh-volume start (migrations) | before | 3102 | 84 | 2008 | 239 / 240 |
| | after | 895 | 84 | 11 | 239 / 240 |
| `POST /api/ciphers` (one cipher) | before | 84 | 7 | 47 | 15 / 15 |
| | after | 22 | 6 | 0 | 15 / 15 |

The directory block went from 1301 writes to 33 during the migrations, and
each FAT block from 81 to 29. The remaining rewrites happen at path-operation
boundaries during first-start setup. Wall time is dominated by the
`fdatasync`s, whose count is unchanged. The migration interval in
Vaultwarden's log went from 935 to 906 ms (median of 8 alternating runs, XFS
backing), or from 48 to 31 ms on tmpfs. A cipher create on tmpfs went from
2.73 to 2.21 ms (p50, median of 6 runs), and on XFS from 49.5 to 47.6 ms,
of which about 45 ms is the 15 `fdatasync`s. A 20-cycle `kill -9` loop with continuous
writes lost no acknowledged write. `PRAGMA integrity_check`, `fsck.vfat -n`
and the E2E `verify` passed, both on the killed image and on the image with
every write since the last flush undone (simulated power loss).

## Verification

- `scripts/cargo.sh test --offline --manifest-path crates/unikernel-nvme/Cargo.toml`
  → 19 passed: PRP construction, PCI scan, FAT32 (LFN, rename, ENOSPC, sparse
  files, remount), cache, and the QEMU interop.
- `crates/unikernel-vmm` `--test nvme_storage` → 4 passed:
  - the `node-compat` writer/reader with `fsck.fat` and `mtype` checks on the image
  - WASI on a `WarmVm` with hot swap and reset
  - WASI one-shot
  - host `mkfs.fat` + `mtools` interop over `NvmeDisk::open_raw_device`
- `crates/unikernel-vmm --lib`: `nvme_emu` unit tests and the `loop.ts` dirty
  budget pass. `kvm_stage2_hugepages_slot0_and_cow_pss_invariant` fails, and so
  does the THP-backing check in `hugepages::tests` when run in parallel. Both
  fail because the host is short of transparent huge pages, and neither touches
  NVMe code.

## Limitations and follow-ups

- **`node:fs` on a warm VM.** `node:fs` ES modules run with zero host calls only
  on the one-shot whole-program path (`offscript run --unikernel
  --node-compat`). A linked unit that imports `node:` built-ins needs host
  dynamic compilation. A whole-program module can't link against the L0 script
  runtime either: it fails with "runtime lacks fd_write". WASI units do run on
  warm VMs.
- **One queue pair, one command in flight, polling only.** This keeps exits per
  command near 1. Deeper queues or MSI-X would only pay off with concurrent
  requests in the guest.
- **`mod_fs.js` fd ops.** These go to the native fd ops only for `/nvme`,
  `/nvme/…` and `/dev/nvme0n1`, and only when a host fs call is present. If the
  native open returns `ENOSYS`, they fall back to the virtual-fs path, so
  other paths behave exactly as before.
