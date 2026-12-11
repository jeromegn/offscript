# Unikernel unified async event loop (DW-1)

One Ring-0 event loop in the guest (`crates/unikernel-host/src/timers.rs`)
now drives outbound `fetch()`, JS timers (`setTimeout`, `setInterval`,
`AbortSignal.timeout`) and WASI 0.2 `wasi:io/poll`. Every wait leaves the
guest **once**: with all ready fetches batched into a single
`HC_YIELD_ASYNC`, or with a host sleep. Before this change, `Promise.all`
of N fetches cost N serial yields. Timers and `poll` busy-spun on `RDTSC`,
and `poll` was capped at 50 ms per call.

## Guest side

- `timers::step_async_event_loop(store, runtime)` advances one tick.
  DW-2's bridge calls it. The tick does this:
  1. polls the Ring-0 sockets;
  2. drains due timers;
  3. if fetches are ready or in flight, runs one fetch step, waiting at
     most until the earliest timer deadline;
  4. otherwise waits for the next timer.
- `timers::drain_async_until_idle` loops ticks until nothing is pending.
  `fetch::pump_pending_fetches` delegates to it.
  - In request-loop mode (`FLAG_REQUEST_LOOP`) it flushes fetches and due
    timers but does not block on future timers. Blocking there would stall
    the request loop.
- `timers::wait_ns(ns)` is the only blocking primitive:
  - **< 50 µs, bare metal, or no `HOST_CAP_TIMERS|HOST_CAP_FETCH`:** it
    spins with `PAUSE` (`bare_metal::sleep_until_tsc`).
  - **Otherwise:** it issues `HOST_OP_TIMER_WAIT`.
    - On a host that sleeps inline, the call returns after the sleep.
    - On a host that returns `YIELD`, the guest leaves with a timer-only
      `AYLD`.
    - On a legacy host (`-28`), the guest remembers it and spins.
- **Fetch step:** up to 64 ready requests are encoded into Slot 3, then
  one `AsyncBatchYieldDesc` is built. The requests move into
  `FetchState.inflight` and stay there across yields.
  - On resume, every `ARSP` record is delivered before any JS runs, then
    one drain. JS cannot overwrite Slot 2 mid-batch.
  - A lone fetch with nothing in flight and no timer pending keeps the
    legacy `FTCH`/`FRSP` path. That preserves hosts and L2 tooling that
    only know `FTCH`.
  - If the host answers with a legacy `FRSP` for an in-flight id, it is
    accepted. An invalid answer, or `ARSP_FLAG_IDLE` while fetches are
    still in flight, fails those fetches with a network error instead of
    hanging the guest.
- **WASI 0.2:** `subscribe-duration`, `subscribe-instant`, `ready`, `block`,
  `poll` and `[resource-drop]pollable` use a bounded pollable table:
  - 1024 slots with a free list, so handles are reused. The table drops
    back to zero capacity when empty.
  - Deadlines are stored on the wall-anchored `now_ns()` clock, which stays
    continuous across L2 restores.
  - `poll` waits once, until the earliest deadline among the polled
    handles. It writes only the ready indices, as a `list<u32>`, allocated
    via `cabi_realloc` when the caller exports it.
- **Bare metal:** `sleep_until_tsc` uses `PAUSE` for waits under 50 µs and
  256-`PAUSE` bursts for longer ones, finishing with single `PAUSE`s for the
  last 50 µs. It never uses `sti; hlt`, since no timer IRQ is armed.

## Protocol additions

The ABI crate was out of scope for this track, so the constants below are
duplicated in `unikernel-host/src/timers.rs` and
`unikernel-vmm/src/host_capabilities.rs`. Recommendation: move them into
`unikernel-abi`.

| Item | Value | Meaning |
|---|---|---|
| `HOST_OP_TIMER_WAIT` | `0x0700` | `arg0` = ns to wait; `arg1` bit 0 = guest may yield. Returns `0` (slept inline, at most 100 ms; `out0` = elapsed ns), `1` (yield with timer-only `AYLD`), or `-28` (unknown op on old hosts). |
| `AsyncBatchYieldDesc._pad` | non-zero token | Echoed in `AsyncBatchRespHeader._pad`. The guest rejects a stale or foreign `ARSP`. |
| `AYLD_FLAG_TIMER_ONLY` | `1` | No fetches. The host sleeps `sleep_ns` and answers with an empty `ARSP`. |
| `ARSP_FLAG_MORE` | `2^0` | More completed replies were queued than fit in 1 MiB. |
| `ARSP_FLAG_IDLE` | `2^1` | The host has nothing outstanding for this VM. |
| ARSP records | `AsyncFetchRespHeader` + meta + body | 8-byte aligned, after the 24-byte header, within `SLOT2_HOST_RESP_LEN`. |

**Host wait rule:** wake on the first completed fetch, then wait a short
coalescing grace so near-simultaneous replies share one resume. The grace is
`elapsed / 8`, clamped to [1 ms, 10 ms]. The host never waits past
`sleep_ns`. Replies that don't fit stay queued and set `MORE`. An oversized
single reply becomes a network error.

## VMM side (`unikernel-vmm`)

- **`BlockingAsyncHost` + `run_turn_blocking` / `run_to_completion_blocking`
  / `serve_request_blocking`:** a synchronous driver.
  - Fetches run on per-request host threads (at most 256 outstanding).
  - Timer-only yields sleep on the host.
  - Storage I/O runs via `drive_pending_io`.
- **`AsyncWarmVm::drive` and `AsyncVmScheduler`:** a `Segment::Batch`
  parks the VM off the worker.
  - Fetches run on a per-VM `JoinSet` (via the `AsyncFetchHandler`).
  - Timers use `tokio::time::sleep`.
  - The VM is requeued after the first completion plus the grace.
  - `FnFetchHandler(|req| async move { .. })` adapts an async closure.
- **`decode_async_yield_from_slot3` / `decode_async_yield_from_snapshot`:**
  decode `FTCH`, `AYLD` or cooperative yields from a live VM or from
  `[L0, L2..]` layers. `stage_async_batch_response` packs an `ARSP` into
  Slot 2 after a restore.
- **Legacy drivers** (`run_cwasm_once`, `serve_request`,
  `resume_to_completion`) never enable yield mode, so the host sleeps inline
  inside `HOST_OP_TIMER_WAIT`. Only the drivers above set
  `set_async_timer_yield`, and they reset it at the end of the turn.

## Measured (`crates/unikernel-vmm/tests/async_event_loop.rs`)

Measured on the shared agent host (not quiet), `test262` profile, with and without `OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`:

| Scenario | Result |
|---|---|
| `Promise.all` of 4 fetches, 40 ms per endpoint | 44.6–45.3 ms wall (40.4 ms host wait + 4.1–4.9 ms vCPU), **1 `HC_YIELD_ASYNC`**, 2 exits. Same JS with serial `await`: 165.5–166.4 ms, 4 yields. |
| Timer ordering (batch driver) | `t10@10, i1@20, abort:TimeoutError@27, t30@30, i2@40, race:timer@52, i3@60`. Order is exact; each timer fires 0–3 ms late. 12 exits for 250 ms of timers. |
| Same timers, legacy `run_to_completion` | `t10@10, i1@20, t30@30, i2@40, i3@60`. 7 host calls, 8 exits. Previously each wait was an `RDTSC` spin. |
| L2 hibernation | Mid-batch L2: 399 pages. Mid-timer L2: 132 pages. After 71–79 ms hibernated of an 80 ms timer, the restored VM waited only the remainder (0–8 ms resumed run). JS observed a delay ≥ 80 ms. |
| 16 JS tenants × (2 fetch + `setTimeout(30)`) + 4 hot tenants, 2 workers | Cohort 66.6–76.7 ms. Guest CPU bound is 75–93 ms total vCPU / 2 workers, so the wait overhead is 28.9–30.1 ms ≈ 1 RTT (30 ms). A worker-blocking pool would need ≥ 240 ms. Hot p50 21–27 µs, p90 42–83 µs. 32 batches, 32 batched fetches. |
| WASI `poll([15 ms, 80 ms])` | Returns `[0]` after 15 ms (`ready` = 1/0). Then `poll([h80])` returns at 80 ms; the old cap was 50 ms. Handle 1 is reused after the drops, and `block` on a 20 ms instant takes 20 ms. 4 exits inline, 7 with yields. |
| `examples/loop.ts` dirty Slot 3 | 532 KiB (< 600 KiB gate). |

### Not met / remaining costs

- **16-tenant cohort:** it does not finish in "~1 RTT" absolute (35–60 ms).
  Each fresh JS tenant restored from L0 needs about 5 ms of guest CPU
  (runtime start plus first-touch faults). 16 tenants on 2 workers is
  therefore about 40 ms of pure CPU before any waiting. The added wait is
  1 RTT, which is what this track controls.
  - Hot p99 (27–45 ms) is head-of-line blocking behind those ~5 ms tenant
    segments in the scheduler's FIFO run queue. Priority lanes for hot
    tenants are a scheduler (ST-2) change.
- **`BlockingAsyncHost` threads:** it spawns one OS thread per outstanding
  fetch (at most 256), not a `thread::scope` pool. Threads have to outlive
  a yield, because outstanding fetches persist across resumes. The tokio
  scheduler path has no per-fetch threads.
- **Allocation:** each batch allocates one `Vec` of descriptors in the
  guest. The in-flight list is reused, and Slot 3 request payloads are
  encoded once.
  - Host replies are copied once into Slot 2. Bodies above 1 MiB minus
    the header can't be delivered and become network errors, as with the
    legacy `FRSP` path.
- **Runtime quirk (pre-existing, not fixed here):** `Date.now()` returns
  fractional milliseconds (`10.479…`) on the unikernel JS runtime.
- **Timer selection:** `SHARED_HOST_POLL` fires the first due timer by
  insertion order, not by deadline. Two timers due within the same wake can
  fire out of deadline order.
