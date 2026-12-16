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
| `fs.readSync` 4 MiB into a `Buffer` (`/nvme`) | 32.1–32.6 ms (≈124 MiB/s) | **0.41 ms (≈9.8 GiB/s)** | In-place linear `Buffer` fill via `mod_fs.js` (**≈80× faster**) |
| `fs.readSync` 4 MiB into a `Buffer` (`/dev/nvme0n1`) | 34.7–35.1 ms | **0.39 ms (≈10.3 GiB/s)** | Same (**≈89× faster**) |
| **In-place read: `__es.node_fs_call(11, …, buf)`** | not available | **0.36–0.41 ms (≈9.5–11 GiB/s), 3 runs** | Direct host primitive backing `fs.readSync` |
| `buf.set(src)` (linear → linear, 4 MiB) | 0.14 ms | 0.13–0.14 ms | Reference |
| `buf.set(hostArray)` (GC array → linear, 4 MiB) | 32.0 ms | 31.6–31.8 ms | Old `readSync` bottleneck (eliminated for linear `Buffer`s) |

On the 64 MiB disk run, which does writes plus the read benches, the
I/O doorbells went from 143 to 122. Dirty Slot 3 per run went from 78,300 KiB
to **31,792 KiB** (`-59%`, since `fs.readSync` no longer allocates intermediate 4 MiB GC arrays).

**How `mod_fs.js` activates the in-place path.** `src/node_compat/mod_fs.js`
passes the destination `Uint8Array` view as `data` to `FS_OP_FD_READ` and treats
a numeric return value as the already-filled byte count (falling back to `.set(res)`
only for small GC-backed `Uint8Array` destinations):

```js
const dst = new Uint8Array(buffer.buffer, buffer.byteOffset + offset, want);
const res = nativeFdCall(FS_OP_FD_READ, entry, `${entry.native} ${start} ${want}`, dst, 'read');
const n = typeof res === 'number' ? res : res.byteLength;
if (typeof res !== 'number' && n > 0) dst.subarray(0, n).set(res);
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

### Linked ES module graphs on the node-compat `L0`

Linked ES module graphs (`module_bundle::compile_graph_linked_with_options`)
embed their module sources, including the `node:` built-ins they import. The
runtime compiles each module the first time it is loaded
(`__fsBundleCompile` → `fs_module_compile_builtin` → `$fs_dynamic_compile`),
and on the guest that request reaches the compiler backend
(`HOST_OP_DYNAMIC_COMPILE`). Two tests cover these graphs:
`kvm_node_l0_linked_esm_tenants` (local modules) and
`kvm_node_l0_builtin_module_tenants` (graphs importing `node:fs`,
`node:crypto`, `node:buffer`, `node:path` and `node:zlib`). Both used to be
`#[ignore]`d. Three separate problems broke them.

**1. Dynamic units were compiled for the wrong runtime.**
`OffscriptDynamicBackend` always compiled with `JavascriptOptions::default()`.
The node-compat runtime has different canonical names, data end and exports,
so a unit compiled for the default runtime does not link against it. In the
local-module test, `$init` threw in `fs_unit_run`.

Fix:

- `DynamicBackendConfig` and `OffscriptDynamicBackend` now carry the
  runtime's `options`. They select:
  - the baseline name table (`baseline_script_names`, a cache bounded to 8
    entries keyed by `option_bits`, also held per backend);
  - the compile options;
  - the `shared_cwasm_cache` key, `Sha256(option_bits ‖ wasm)`.
- The self-hosted `compiler.cwasm` reads the options from the seeded
  runtime manifest. `units::seed_runtime` now returns them, and
  `compiler_seed_runtime` applies them to the session backend.
- With `node_compat`, `ModuleLoad` resolves `node:` specifiers to their
  built-in sources instead of the filesystem.

**2. The `L0` runtime start left a unit arena behind.**
On the host, `fs_unit_run` links a unit first and then starts the runtime.
The `L0` starts the runtime with no unit loaded. The node runtime's start
registers a canonical runtime name, which allocated the unit arena,
the name table and the index just past the runtime's data end (first free
page: arena 852,548..917,504, names at 852,000). A large tenant unit (884 KiB
of data from 775,144) is later initialized over that page. The first dynamic
unit was then placed inside the tenant's data, and `$init` failed with
`dynamic unit names out of order`.

Fix: `start_runtime_without_unit` (`crates/unikernel/src/main.rs`) starts the
runtime with `fs_runtime_name_count` set to "full" (`1 << 30`) and then
restores it. Callers already fall back to uncompacted property keys when
registration is full. It then checks that `fs_arena_start` and
`fs_unit_names` are still 0, so a later runtime change that allocates unit
memory at start fails the boot instead of corrupting a tenant.

**3. The built-in tenants made host calls while serving.**
`node:crypto` hashes made 6 `HC_HOST_CALL`s per tenant-A turn, and `node:zlib`
one-shots made 2 per tenant-B turn. Two Ring-0 fast paths in
`offscript_shims.rs` now handle them in the guest:

- **Hashes.** SHA-1, SHA-256, SHA-384 and SHA-512 (`createHash`, `update`,
  `digest`, `copy`, release and one-shot) run on `hw_crypto::Hasher`,
  held in an `ExternRef`. SHA-224, HMAC and every other operation still go
  to the host, as do handles the host created.
- **zlib one-shots.** `deflate` and `deflateRaw` (levels -1..=9) and
  `inflate` and `inflateRaw` run through `deflate::node_oneshot` on
  miniz_oxide. These are the same compressor and settings as the host's
  `NodeZlibCodec` (16 KiB chunks, `MZFlush::Finish`), so the bytes are
  identical. Input and output are each capped at 1 MiB and at the
  caller's `maxOutputLength`. Anything else (gzip, brotli, zstd, errors,
  larger payloads) returns `None`, and the host answers exactly as before.

Together these add about 12 KiB of guest text (RX segment 3.03 MiB), with no
new dependency, because miniz_oxide and the hashers were already linked.

**CLI.**

- `offscript vm run --node-compat` of a linked `.wasm` unit now attaches a
  backend with the node-compat options. It used to have none and returned
  status -28 (`vm_run_linked_node_esm_unit_on_node_l0`).
- The `--node-compat` script path passes its options to its backend.
- `vm snapshot` and `vm prewarm` stay on the default runtime.

### Measured (`OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`)

Same disk and the same 18-turn schedule as above:

| | Linked ESM tenants | `node:` built-in tenants |
|---|---|---|
| Tenant units | 23 / 22 KiB | 884 / 799 KiB |
| Tenant `L1` | 305 / 287 pages | 4,552 / 4,308 pages (17.8 / 16.8 MiB) |
| `$init` | 88 / 77 ms, 4 / 3 compiler host calls | 1,384 / 1,251 ms, 15 / 14 compiler host calls |
| Compiler host calls after `$init` | 0 | 0 |
| **Cross-tenant hot-swap** | **median 49 µs** (min 41); 53–136 µs over repeated runs with other agents' builds running | **median 1,358 µs** (min 1,316) |
| **`reset_to_template`** | **median 29 µs** (min 20) | **median 60 µs** (min 23) |
| Serve, `kvm_run` | median 1.79 ms per turn | median 1.05 ms per turn |
| Dirty Slot 3 per measured turn | 700–1,596 KiB | 620–1,744 KiB |
| `HC_HOST_CALL` while serving | **0** over 18 turns | **0** over 18 turns (was 6 / 2 per turn) |
| Bare-metal pack | 29,436 KiB | 30,300 KiB |

The page tenants are unchanged: hot swap median 37 µs, reset median 23 µs,
0 compiler host calls.

**Remaining cost: built-in tenant `L1`s.**

- `hot_swap_layered_on_l0` copies every `L1` page (about 0.28 µs a page,
  ≈ 14 GB/s). The swap therefore scales with the `L1`, and the hot-swap
  budget in these tests is 0.5 µs a page, never under 100 µs.
- Most of a built-in tenant's `L1` is its compiled `node:` built-ins.
  Tenant A receives about 8.5 MB of cwasm during `$init`, and about 6.7 MB of
  that is built-ins tenant B compiles again.
- Recommended next step: precompile the `node:` built-ins into the
  node-compat `L0` (or a shared code layer), so tenants link them instead of
  carrying copies. That should bring these `L1`s and swaps down to the size
  of the linked ESM tenants.

Remaining follow-up outside this track: a bulk i8 array write in the Wasmtime
fork, for GC-array fills and the SAB copy loop.

## Verification

- **`crates/unikernel-nvme` unit tests** (with the QEMU QD>1 reference test):
  `scripts/cargo.sh test --offline --manifest-path crates/unikernel-nvme/Cargo.toml`.
- **`crates/unikernel-vmm` integration tests** under
  `OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`:
  - `--test nvme_qd32_node_l0` (5 tests, none ignored)
  - `--test self_hosted_compiler`
  - `--test nvme_storage`
  - `--test nvme_snapshots`
- **`crates/unikernel-vmm --lib`:**
  - `nvme_emu` with the `qd32_*` folding tests.
  - `node_l0` tests:
    - the Wasm import/export reader, including GC reference types;
    - the process-backend frame round trip.
  - The `examples/loop.ts` dirty-Slot-3 budget (< 600 KiB).
- **Offscript `--lib`** (`--features unikernel-vm,http`): `unikernel_vm::tests`
  and `unikernel_dynamic::` (filters after `--`).
- **Fixture.** `nvme_qd32_node_l0` compiles its tenants in a helper binary
  built against the newest `target/test262/deps/liboffscript-*.rlib`. Build it
  first: `scripts/agent-cargo.sh build --bin offscript --features unikernel-vm`.
  `DW3_KERNEL_ELF` selects a different guest ELF for A/B runs.
