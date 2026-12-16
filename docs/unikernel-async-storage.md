# Unikernel async NVMe storage and multi-tenant scheduler (Track ST-2)

`crates/unikernel-vmm/src/async_storage.rs` lets a `WarmVm` turn park on cold
storage without holding an OS thread, with no guest changes. A guest's
synchronous `readFileSync`, `fsyncSync`, WASI `fd_read`/`fd_sync`, or SQLite
page read that misses the host cache frees its vCPU worker for other tenants
while the remote I/O runs on tokio.

## The doorbell coroutine

The Ring-0 NVMe driver (`crates/unikernel-nvme`) submits a command by writing
an SQ tail doorbell in BAR0 (`0xFE00_1008` for I/O queue 1). That MMIO store
exits KVM (`VcpuExit::MmioWrite`), and the vCPU stays stopped on that
instruction until the host calls `KVM_RUN` again. `nvme_emu::service_exit_async`
processes the SQE:

- **Hot (`StoragePoll::Ready`)**: VMM overlay or backend cache hit. The data
  is copied straight into the guest's PRP pages, the CQE is posted, and the
  call returns `Ok(None)`. No future, no allocation in the scheduler, no
  thread hop. The guest resumes and finds the completion on its first CQ poll.
- **Cold (`StoragePoll::Pending`)**: a remote read miss or an async batch
  commit (`NVMe Flush` / overlay spill). The emulator stores a
  `PendingNvmeIo` **before** posting the CQE and returns it.

The stepper hands that `PendingNvmeIo` to the caller as
`VmAsyncStep::YieldedStorage`. The VM is now just memory: nothing runs and no
thread waits on it. `drive_pending_io` awaits the backend futures (all
segments of a scattered PRP read are polled concurrently in one task). When
they finish, `complete_storage` copies the bytes into the saved PRP pages
(recording DMA-dirty pages for the next reset), posts the CQE, and drains SQEs
queued behind it. If one of those also misses, it yields again (counted as
`chained_storage_yields`). The next `KVM_RUN` retires the doorbell store, and
the guest's poll loop sees the CQE immediately, spending 0 cycles spinning
during the remote wait.

## API

Runtime-agnostic stepper (always compiled; no tokio):

| Function | Purpose |
| --- | --- |
| `begin_request(vm, ingress)` / `begin_run(vm, &RunRequest)` | Stage a turn (same Slot 2 / `ControlPage` protocol as `serve_request` / `run_to_completion`). |
| `step(vm, &mut turn) -> VmAsyncStep` | Run until `CompletedRequest`, `CompletedRun`, `YieldedStorage(PendingNvmeIo)`, or `YieldedAsyncFetch { arg }`. |
| `drive_pending_io(io).await` | Await the I/O without touching the VM. |
| `complete_storage(vm, &mut turn, meta, completion)` | Retire it; returns a chained `PendingNvmeIo` if one follows. |
| `outbound_fetch_at_yield` / `resume_after_fetch` | Decode and answer an `HC_YIELD_ASYNC` `fetch()`. |
| `AsyncFetchHandler` | Host `fetch()` implementation for schedulers, so one turn can wait on both cold NVMe I/O and `fetch()`. |

With the crate feature `async-storage` (tokio):

- `AsyncWarmVm::{serve_request_async, run_to_completion_async}`: each CPU
  segment runs on `spawn_blocking`; storage and fetch waits are `.await`s.
  Cancelling a turn future mid-flight drops the VM.
- `AsyncVmScheduler` (alias `MultiTenantAsyncPool`): `K` vCPU worker threads
  (optionally pinned) serving `M` tenants.
  - Turns of one tenant run in submission order; the VM moves with its task.
  - Two ready queues: resumed turns, whose guests hold an outstanding NVMe
    command, run before fresh ones.
  - Admission is bounded by `max_in_flight` (queued + running + parked):
    `submit` waits for a slot, `try_submit` fails with `SubmitError::Full`.
  - `with_idle_vm` runs maintenance such as `reset_to_template` between turns.
  - `AsyncPoolStats` reports completions, `sync_storage_exits`,
    `async_storage_yields` (split into read and commit), chained and fetch
    yields, vCPU, storage-wait and queue-wait micros, `worker_utilization`,
    and `max_ready_depth`.

### Why tokio is an optional feature

`crates/unikernel-vmm` is a standalone workspace and also an optional path
dependency of the root crate (`--features unikernel-vm`). The root
`Cargo.lock` lists the path crate's dependencies, and `agent-cargo.sh` builds
with `--locked`, so a plain `tokio` dependency would require a root lock change.
Optional dependencies of a non-member path crate are locked only when
activated, so `tokio = { optional = true }` behind `async-storage` leaves the
root lock untouched. The stepper (everything the root binary could use) has no
tokio dependency. The crate enables the feature for its own tests through a
self dev-dependency
(`offscript-unikernel-vmm = { path = ".", features = ["async-storage"] }`),
so `agent-cargo.sh test --manifest-path crates/unikernel-vmm/Cargo.toml --test
async_nvme_pool` needs no extra flags. tokio resolves to 1.54.1, the same
version the root lock uses.

## Tests

`crates/unikernel-vmm/tests/async_nvme_pool.rs` uses unmodified guests:

- **Tenant app**: a WASI request-loop unit (`offscript.http.dispatch`, which
  the guest kernel serves through its `HttpPacket` dispatcher) on pooled
  `WarmVm`s. It does synchronous raw `/dev/nvme0n1` `fd_read`, `fd_write` and
  `fd_sync` through the Ring-0 NVMe driver and answers with FNV-64 hashes of
  the bytes it read.
- **Storage**: `SimulatedTieredObjectBlockStore` (`SnapshotToken = [u8; 8]`).
  - A bounded L1 block cache sits in front of a shared object store.
  - Hits return `Ready(FilledInPlace)` with no allocation.
  - Misses return `Pending`: a `tokio::time::sleep` GET (25 or 60 ms) that
    then fills the cache.
  - `poll_commit_batch` is a 20 ms PUT that publishes the batch, writes it
    through the cache, and bumps an `AtomicU64` LSN (`durable_token`).

`async_storage.rs` unit tests drive the emulator directly. They cover:
- a 4-page read through a non-contiguous PRP list (2 hot pages inline, 2 cold
  segments joined concurrently);
- a chained second SQE that also misses;
- `TimedOut` becoming `SC_INTERNAL_ERROR` with the queue still usable;
- concurrent polling in `join_segments`.

## Measurements

Host: Ryzen 9 7950X, Linux 7.3, `test262` profile with
`OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`, other agents active on the host. Two
consecutive runs:

| Scenario | Run 1 | Run 2 |
| --- | --- | --- |
| 32 tenants x (16 KiB cold read 25 ms + 16 KiB write + `fsync` 20 ms + read-back), 2 blocking threads (`serve_request`) | 770.7 ms | 768.7 ms |
| Same, `AsyncVmScheduler` with `K = 2` | **48.9 ms** (15.8x) | **49.3 ms** (15.6x) |
| Per-turn latency, async (p50 / p99) | 48.6 / 48.8 ms | 49.1 / 49.2 ms |
| vCPU time per turn | 85 µs | 61 µs |
| Worker utilization during the 32-tenant burst | 3.1% | 2.2% |
| 4 hot tenants, 200 requests, while 16 tenants sit in 60 ms GETs on the same 2 workers: client p50 / p90 / p99 / max | 42 / 69 / 95 / 98 µs | 51 / 72 / 99 / 100 µs |
| Hot turn vCPU time p50 | 16 µs | 19 µs |
| Storage yields on hot turns | 0 | 0 |

- **32 tenants**: wall time is one storage round trip (25 + 20 ms) plus about
  4 ms of CPU and scheduling, instead of 16 sequential round trips per
  thread. Each turn yields exactly once for the read and once for the commit.
  The read-back after `fsync` is a write-through cache hit. Remote GETs equal
  32 x 4 blocks.
- **Head-of-line**: the hot run is paced (2 ms between requests per client),
  so it spans the cold tenants' completion bursts (48 cold turns finished
  during the window, with a peak ready-queue depth of 14). Client latency
  includes the tokio oneshot wake and the worker's condvar wake.
- **64 KiB mixed read**: one NVMe `Read` SQE through a PRP list, 8 hot + 8
  cold blocks, fetches only the 8 cold blocks and lands byte-exact. After
  `reset_to_template`, the guest finds its 64 KiB DMA buffer zeroed. Before
  the reset, `with_idle_vm` restores at least 16 pages, including the
  device-DMA'd ones.
- **Remote `TimedOut`**: the guest sees `EIO` (WASI errno 29). The emulator
  counts one error, the pool records 0 failed turns, and the next turn on
  the same tenant succeeds.

## Costs and limits

- **Hot path**: the stepper adds no allocation and no atomic per exit.
  Counters are plain integers in `VmTurn`, folded into the pool's atomics
  once per turn. Storage yields are counted live so `stats()` shows parked
  turns.
- **Pool overhead per turn**: one tokio oneshot, one ready-queue push with a
  condvar wake, and one tenant-slot lock. The VM is boxed once at
  `add_tenant`, so queues move a pointer-sized handle plus turn state.
- **Cold path**: one boxed future per pending segment (from the backend), one
  output `Vec` per multi-segment join, and the backend's read buffer, copied
  once into guest RAM by `complete_pending_io`. A parked turn retains its
  task, its futures and that buffer until it completes. `max_in_flight`
  bounds the total.
- **Thread migration**: a VM may run on a different worker after each wait.
  On this kernel `KVM_RUN` from a new thread is cheap (hot vCPU p50 16–19 µs
  includes migrations), so the pool does not pin VMs to workers.
- **Outbound `fetch()`**: tested only as a cooperative `HC_YIELD_ASYNC` without
  a fetch descriptor, which resumes inline in the same turn as a cold read.
  A real `fetch()` through `AsyncFetchHandler` needs a JS fixture; the path
  reuses the existing `extract_async_fetch_from_slot3` /
  `stage_async_fetch_response` code.
- **Fairness**: FIFO per queue, with resumed turns first. A storm of resumed
  turns can delay fresh turns by at most the turns admitted under
  `max_in_flight`.
