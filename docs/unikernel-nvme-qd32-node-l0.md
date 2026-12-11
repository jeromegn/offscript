# Unikernel DW-3: QD=32 NVMe, folded cold reads, and warm node-compat L0

DW-3 has two parts:

- **Storage.** The Ring-0 NVMe stack (Track BM-2, `docs/unikernel-nvme.md`)
  now keeps up to 32 commands in flight behind one doorbell. The VMM
  emulator can fold a batch of cold reads into one backend round trip.
  `node:fs` drops a host copy on writes and gains an in-place read path.
- **Node-compat warm snapshots.** `--node-compat` apps get a warm `L0`
  (`crates/unikernel-vmm/src/node_l0.rs`). It carries the node-compat
  runtime and the engine images. Tenants are captured as `L1` deltas on top
  of it and served from pooled shells that hot-swap between them.

The numbers below come from `crates/unikernel-vmm/tests/nvme_qd32_node_l0.rs`
on the shared KVM host, with the `test262` profile. Every run used the same
build and workload. "Before" means a guest ELF built with `crates/unikernel-nvme`
at `7d88b5ae6` (DW-3's base) and `offscript_shims.rs` at `d4620884d` (the base
plus its build fix). "After" means a guest ELF built from this branch.

## 1. QD=32 in the Ring-0 driver (`crates/unikernel-nvme`)

- **`nvme.rs`.** The I/O queue pair keeps up to 32 commands in flight
  (`MAX_INFLIGHT`). Each command has its own PRP-list page. A batch writes
  all its SQEs, then rings the SQ doorbell once. Completions are matched by
  command id, so out-of-order CQEs are fine. Transfers larger than MDTS are
  split into per-slot pipelined chunks.
- **`read_scatter` and `write_scatter`.** These take a list of
  `(lba, buffer)` extents and issue them as QD=32 batches. An extent the
  guest cannot translate for DMA goes through the bounce buffer. Errors are
  reported per command.
- **`fat32.rs`.** Reads and writes of fragmented cluster chains become
  coalesced runs, issued through one scatter call instead of one command per
  cluster.
- **Tests.** The unit tests cover PRP layout, out-of-order CID matching, CQ
  wrap-around, batch splitting, and bounce fallback. They also cover a QEMU
  reference NVMe controller with QD>1, scatter, and multi-MDTS
  (`qemu_reference_nvme_qd32_scatter_and_multi_mdts`).

## 2. Folding cold reads into one round trip (`nvme_emu.rs`)

When a Read SQE misses the emulator's cache and the backend must fetch it
asynchronously, the emulator keeps going down the same SQ. Every queued
Read that also misses joins the same `PendingNvmeIo`, so the awaiter fetches
them all concurrently: `async_storage::drive_pending_io` in the async
scheduler, or `block_on_pending_io` in the synchronous run loops. The
emulator posts the CQEs in submission order once every segment has landed.
A Write, Flush, or any other non-Read command ends the batch.

This is opt-in: `NvmeEmulator::with_max_read_batch(n)` or
`set_max_read_batch(n)`, with `n` from 1 to 32. The default of 1 keeps
DW-1's one-command-per-yield chaining, which `async_storage` tests rely on.
`NvmeEmuStats` gains `io_sq_doorbells`, `read_batches`, `batched_read_cmds`
and `max_read_batch`.

### Measured: 32 fragmented cold reads on a 25 ms backend

The guest writes 32 files whose clusters interleave on disk, so the reader
gets 32 cold, fragmented 4 KiB clusters. The backend delays each `COLD`
block by 25 ms. A freshly swapped guest has no block cache.

| Configuration | Wall time (`kvm_run`) | I/O SQ doorbells | VM exits | Effective cold-read rate |
|---|---:|---:|---:|---:|
| Before: QD=1 guest | **805.7 ms** | 37 | 97 | ≈40 reads/s |
| QD=32 guest, emulator folding off (`max_read_batch = 1`) | 803.9 ms | 6 | 66 | ≈40 reads/s |
| **After: QD=32 guest + `max_read_batch(32)`** | **26.4 ms** | **6** (5 metadata + 1 batch) | 66 | **≈1,210 reads/s** |

The 32 cold reads arrive as one 32-command batch (`read_batches = 1`,
`max_read_batch = 32`), with 0 errors and 0 `HC_HOST_CALL`s. Folding makes
the run 30.5× faster. The QD=32 guest on its own only cuts doorbells and
exits; the wall time falls when the emulator folds the batch. With 32
blocks at 25 ms, a serial run would take 800 ms. The test asserts the run
takes under 70 ms.

## 3. `node:fs` copies (`offscript_shims.rs`)

- **Writes: one less copy.** `FD_WRITE` to an NVMe fd now DMAs from the
  request bytes the shim already copied out of the guest Buffer. It used to
  copy them again into a second `Vec`. `writeFileSync` on `/nvme` already
  did this.
- **In-place reads.** When `FS_OP_FD_READ` gets a destination as `data` and
  that destination is a linear `LinearBytes` buffer (every large `Buffer`),
  the host reads from the NVMe straight into the buffer's linear memory and
  returns the byte count. No GC array is allocated and JS copies nothing.
  GC-array destinations and every other case keep the previous path, which
  returns a fresh byte array.
- **Allocator type.** Byte arrays the shim allocates for node calls use the
  runtime's own `ArrayBufferBytes` array type: the first parameter type of
  `offscript.node.tcp_deliver`, then the hint's type, then
  `fs_string_from_ascii_bytes`. This matters because `ArrayBufferBytes` is
  distinct from `StringBytes` in the rec group, and only `ArrayBufferBytes`
  gets wrapped by `fs_node_wrap_host_result`.

### Measured: 4 MiB `node:fs` transfers (memory disk, best of 5, 2 runs each)

| Operation | Before | After | Notes |
|---|---:|---:|---|
| `fs.writeSync` 4 MiB to `/dev/nvme0n1` + `fsyncSync` | 0.27–0.28 ms (≈14.5 GiB/s) | **0.17 ms (≈23 GiB/s)** | Extra host copy removed |
| `fs.writeFileSync('/nvme/big.bin')` 4 MiB | 0.47–0.49 ms | 0.46–0.48 ms | Already single-copy |
| `fs.readFileSync('/nvme/big.bin')` 4 MiB | 0.87–0.91 ms (≈4.4 GiB/s) | 0.94–0.95 ms (≈4.2 GiB/s) | Unchanged within noise |
| `fs.readFileSync('/dev/nvme0n1')` (4 MiB device) | 1.10–1.20 ms, 13 doorbells | 1.16–1.18 ms, **7 doorbells** | QD=32 batches |
| `fs.readSync` 4 MiB into a `Buffer` (`/nvme`) | 32.1–32.6 ms (≈124 MiB/s) | 32.1–32.2 ms | JS-side copy; see below |
| `fs.readSync` 4 MiB into a `Buffer` (`/dev/nvme0n1`) | 34.7–35.1 ms | 34.7 ms | Same |
| **In-place read: `__es.node_fs_call(11, …, buf)`** | not available | **0.36–0.41 ms (≈9.5–11 GiB/s), 3 runs** | **≈80–90× faster than `readSync`** |
| `buf.set(src)` (linear → linear, 4 MiB) | 0.14 ms | 0.13–0.14 ms | Reference |
| `buf.set(hostArray)` (GC array → linear, 4 MiB) | 32.0 ms | 31.6–31.8 ms | Where `readSync` spends its time |

On the 64 MiB disk run, which does writes plus the read benches, the
I/O doorbells went from 143 to 122. Dirty Slot 3 per run went from 78,300 KiB
to 66,760 KiB.

**`readSync` hasn't sped up yet: that needs a change in `mod_fs.js`.** The
host read is already fast; `readFileSync` takes under 1 ms. The 32 ms goes
to `new Uint8Array(buffer…).set(res)`, which copies the returned GC
`[mut i8]` into the linear Buffer one byte at a time, at ≈7.6 ns/byte through
`fs_storage_copy_bytes`. The in-place path is implemented and measured
(last row of the table). It takes effect for `fs.readSync` once
`src/node_compat/mod_fs.js` (not part of this track) passes the
destination view as `data` and treats a numeric result as the byte count:

```js
const res = nativeFdCall(FS_OP_FD_READ, entry, `${entry.native} ${start} ${want}`,
  new Uint8Array(buffer.buffer, buffer.byteOffset + offset, want), 'read');
const n = typeof res === 'number' ? res : res.byteLength; // older hosts: bytes
```

Two remaining costs:

- **GC-array to linear copy loop.** `crates/wasm-runtime` has no bulk
  "write host bytes into a GC i8 array" API, so `alloc_guest_bytes`'s
  GC-array fill loop and the SAB copy loop still go one element at a time.
  I recommend adding an `offscript_write_i8_bytes`-style bulk setter to the
  Wasmtime fork.
- **Request-byte copy.** `writeFileSync` still copies the request bytes out
  of the guest once. That copy is how the shim gets a stable slice for DMA.

## 4. Node-compat `L0` → tenant `L1` → pooled shells (`node_l0.rs`)

| API | What it does |
|---|---|
| `NodeL0Assets` | Inputs: node-compat runtime (`.wasm`/`.cwasm`), regex/normalizer/temporal/intl engine `.cwasm`s, Intl data, TZif, host capability flags, GC heap and Slot 3 sizes |
| `NodeL0Template::capture` | Boots the runtime with its 75 Slot 0 imports linked and captures `L0`. Records the runtime's imports and exports |
| `check_unit_links(unit)` | Checks a tenant unit against the `L0` runtime: which runtime module it imports and which imports are missing |
| `capture_tenant(kvm, name, unit, TenantSetup)` | Restores `L0` with the unit in Slot 1, attaches the compiler backend, NVMe and WASI config, and runs `$init` to `HC_READY_FOR_REQUEST`, giving an `L1` `TenantApp` |
| `spawn_shell(ctx, tenant, seed)` | Pooled shell (`restore_pooled`) on the shared `L0` memfd plus the tenant's `L1` |
| `hot_swap(vm, tenant, seed)` | `VmShellPool::hot_swap_layered`, then `rebind_nvme` |
| `reset(vm, tenant, seed)` | `reset_to_template` to the tenant's `L1`, then `rebind_nvme` when the disk cannot rewind |
| `rebind_nvme(vm, tenant)` | Moves the attached disk under the NVMe controller state the tenant's `L1` was captured with; the disk contents move, not copied |
| `bare_metal_pack(assets, unit_cwasm)` | The same Slot 0 inputs plus the unit as an `OFFSBM01` `BareMetalPack` |
| `ProcessDynamicBackend` | A `DynamicCompilerBackend` served by a child process over stdin/stdout, for VMM hosts that cannot link the compiler |

**Why `rebind_nvme` exists.** The guest probes NVMe once and caches the
result. WASI preopen listing during `$init` triggers that probe, so a
tenant's `L1` holds a guest driver whose queue heads and tails match the
controller it was captured with. That means:

- Tenants must be captured with a disk attached (`TenantSetup::nvme`).
  Otherwise their `L1` remembers "no NVMe".
- A shell must restore the controller state from that `L1`
  (`attach_restored_nvme`) whenever it swaps to a tenant or resets to one.

A rewindable backend gets this from the registered NVMe template. Memory
and file disks cannot rewind, so `rebind_nvme` does it while keeping the
disk's data. That is the right behaviour for tenants sharing a volume.

### Measured (`kvm_node_l0_linked_tenants_hot_swap_and_reset_with_zero_host_calls`)

Two tenants share one 64 MiB, 4 KiB-LBA memory disk:

- **Tenant A** writes `/nvme/shared/{blob.bin,meta.json}` and the raw tail
  block of `/dev/nvme0n1`, then fsyncs.
- **Tenant B** reads all of these back and checks them with an FNV hash.

The test serves 6 rounds alternating A, B, A, B, … Each round has one
cross-tenant hot-swap, one measured turn, and two "reset to `L1` + same
turn" repeats: 18 turns in all.

| Metric | Value |
|---|---|
| Node-compat runtime | `offscript-runtime:0e675d0010596758`, 2,684 KiB wasm, 4,326 exports |
| Runtime imports linked at `L0` boot | 75: `offscript:js` 33, `offscript:node` 16, `offscript:temporal` 8, `offscript:weak` 6, `offscript:intl` 4, `offscript:compression` 2, `wasi_snapshot_preview1` 2, `offscript:engines` 1, `offscript:fetch` 1, WASI clocks/poll 1+1 |
| `L0` | 845 pages (3.3 MiB); capture 8.2–8.4 s, mostly the runtime's AOT precompile |
| Tenant units | 29 / 27 KiB; 90 / 88 imports of the `L0` runtime, 0 missing |
| Tenant `L1` | 198 / 183 pages; `$init` 54 / 48 ms; **0 compiler host calls** |
| **Cross-tenant hot-swap** | **median 38 µs** (min 33); 51 µs (min 38) with another KVM test running in parallel |
| **`reset_to_template`** | **median 22–23 µs** (min 21) |
| `rebind_nvme` after reset | median < 1 µs |
| Serve, `kvm_run` | median 1.78 ms per turn. Every turn after a reset or swap remounts FAT32 from the `L1` state |
| Dirty Slot 3 per measured turn | 704–920 KiB |
| `HC_HOST_CALL` while serving | **0** over 18 turns |
| NVMe over 18 turns | 313 I/O commands (158 reads, 145 writes, 10 flushes), 0 errors |
| Bare-metal pack (runtime + engines + Intl + TZ + tenant A) | 29,484 KiB |

### Known gap: linked ES module graphs on the node-compat `L0`

The test tenants are runtime-linked page units: scripts in document order
compiled statically by `units::compile_page` with the node-compat options.
They are multi-file and use node-compat globals (`Buffer`, `TextEncoder`,
`TextDecoder`) and `node:fs`'s native hook (`__es.node_fs_call`) on `/nvme`
and `/dev/nvme0n1`. They are not linked ES module graphs.

Linked ES module graphs (`module_bundle::compile_graph_linked_with_options`)
embed their module sources. The runtime's compiler compiles each module the
first time it is loaded. On the guest, that compiler is the dynamic-compiler
backend, and `OffscriptDynamicBackend::new` (`src/unikernel_dynamic.rs`)
always compiles with `JavascriptOptions::default()`, not the node-compat
options. Two `#[ignore]`d tests reproduce the result:

- **`kvm_node_l0_linked_esm_tenants`** (local modules only). The same tenant
  sources are loaded as side-effect modules. All four module compiles
  succeed (`DW3_TRACE=1` shows them), then `$init` throws a Wasm exception
  in `fs_unit_run`.
- **`kvm_node_l0_builtin_module_tenants`** (graphs importing `node:fs`,
  `node:crypto`, `node:buffer`, `node:path`, `node:zlib`). `$init` fails in
  `fs_dynamic_compile` ← `fs_module_compile_builtin` with
  `dynamic unit names out of order`.

I traced the local-module case only down to the options mismatch; the
exception's exact cause is not identified. The shipped CLI has the same gap:
`offscript vm run` of a linked node unit has no backend (status -28) and
compiles node ES modules whole-program on an engines-only kernel.

Follow-ups, all outside this track's files:

1. Give `DynamicBackendConfig` the unit's `JavascriptOptions` (with
   `node_compat`), so dynamic units link against the node-compat runtime.
2. Fix the built-in compile path's name ordering
   (`fs_module_compile_builtin` → `crates/unikernel-host/src/dynamic.rs`),
   or precompile the `node:` built-ins into the `L0` runtime.
3. Make the one-line `mod_fs.js` change above, so `fs.readSync` uses the
   in-place read.
4. Add a bulk i8 array write to the Wasmtime fork, for GC-array fills and
   the SAB copy loop.

## Verification

- **`crates/unikernel-nvme` unit tests** (with the QEMU QD>1 reference test):
  `scripts/cargo.sh test --offline --manifest-path crates/unikernel-nvme/Cargo.toml`.
- **`crates/unikernel-vmm` integration tests** under
  `OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`:
  - `--test nvme_qd32_node_l0`
  - `--test nvme_storage`
  - `--test nvme_snapshots`
- **`crates/unikernel-vmm --lib`:**
  - `nvme_emu` with the `qd32_*` folding tests.
  - `node_l0` tests:
    - the Wasm import/export reader, including GC reference types;
    - the process-backend frame round trip.
  - The `examples/loop.ts` dirty-Slot-3 budget (< 600 KiB).
- **Fixture.** `nvme_qd32_node_l0` compiles its tenants in a helper binary
  built against the newest `target/test262/deps/liboffscript-*.rlib`. Build it
  first: `scripts/agent-cargo.sh build --bin offscript --features unikernel-vm`.
  `DW3_KERNEL_ELF` selects a different guest ELF for A/B runs.
