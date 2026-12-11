//! Unified Ring-0 async event loop driver: concurrent `fetch()` batching,
//! timer deadline wakeup (`setTimeout` / `setInterval` / `AbortSignal.timeout` /
//! WASI 0.2 `poll`), and socket polling hooks.
//!
//! One [`step_async_event_loop`] tick:
//!
//! 1. polls the registered socket poller (`node:net` / `node:tls`);
//! 2. fires every timer already due (`func/fs_promise_drain` runs the
//!    runtime's `SHARED_HOST_POLL` loop, which pops due `SharedMemState` waiters);
//! 3. hands all ready outbound `fetch()`es (up to [`MAX_BATCH_FETCHES`]) plus the
//!    time until the earliest timer to the host in **one** `HC_YIELD_ASYNC`
//!    ([`crate::fetch`]), or, with nothing to fetch, waits for the earliest
//!    timer with [`wait_ns`] and drains again.
//!
//! Timer waits never spin on KVM. [`wait_ns`] asks the VMM with
//! [`HOST_OP_TIMER_WAIT`] (`HC_HOST_CALL`, handled by every VMM run loop):
//! the host either sleeps inline (blocking loops: `run_cwasm_once`,
//! `resume_to_completion`, `serve_request`) or answers
//! [`TIMER_WAIT_STATUS_YIELD`], after which the guest parks at
//! `HC_YIELD_ASYNC` with a timer-only [`AsyncBatchYieldDesc`] so async
//! schedulers release the worker thread and `L2` hibernation can capture the
//! VM mid-timer. Bare metal, hosts without the op, and sub-50 µs residuals
//! use `PlatformCallbacks::sleep_until_tsc` (`PAUSE`).

use alloc::vec::Vec;
use core::ptr::read_volatile;
use core::sync::atomic::{AtomicUsize, Ordering};
use offscript_unikernel_abi::{
    ASYNC_BATCH_REQ_MAGIC, ASYNC_BATCH_RESP_MAGIC, AsyncBatchRespHeader, AsyncBatchYieldDesc,
    ControlPage, FLAG_BARE_METAL, FLAG_REQUEST_LOOP, HOST_CAP_FETCH, HOST_CAP_TIMERS,
    HostCallRequest, SLOT2_GPA, SLOT2_HOST_RESP_GPA,
};
use wasmtime::{Caller, Extern, Instance, Result, Store, TypedFunc, ensure, format_err};

use crate::UnikernelHostState;

/// `HC_HOST_CALL` op: wait up to `arg0` ns for a guest timer. `arg1` bit 0 =
/// the guest can park at `HC_YIELD_ASYNC` instead. Mirrored by
/// `unikernel-vmm::host_capabilities::HOST_OP_TIMER_WAIT`.
pub const HOST_OP_TIMER_WAIT: u32 = 0x0700;
/// [`HOST_OP_TIMER_WAIT`] status: the host slept inline (`out0` = elapsed ns).
pub const TIMER_WAIT_STATUS_SLEPT: i32 = 0;
/// [`HOST_OP_TIMER_WAIT`] status: park at `HC_YIELD_ASYNC` with a timer-only
/// [`AsyncBatchYieldDesc`] instead.
pub const TIMER_WAIT_STATUS_YIELD: i32 = 1;
/// [`AsyncBatchYieldDesc::flags`] bit: timer-only wait; the host must sleep
/// `sleep_ns` and must not deliver fetch responses on this yield (it keeps
/// completed ones for the next batch yield).
pub const AYLD_FLAG_TIMER_ONLY: u32 = 1 << 0;
/// [`AsyncBatchRespHeader::flags`] bit: the host holds more completed
/// responses than fit in Slot 2; yield again to collect them.
pub const ARSP_FLAG_MORE: u32 = 1 << 0;
/// [`AsyncBatchRespHeader::flags`] bit: the host has no outstanding or queued
/// fetches left for this guest.
pub const ARSP_FLAG_IDLE: u32 = 1 << 1;
/// Upper bound on new fetches handed to the host per `HC_YIELD_ASYNC`.
pub const MAX_BATCH_FETCHES: usize = 64;
/// Upper bound on live WASI 0.2 clock pollables per store.
pub const MAX_POLLABLES: usize = 1024;
/// Waits shorter than this spin on `PAUSE` instead of exiting to the host.
const SPIN_THRESHOLD_NS: u64 = 50_000;
/// While sockets are active, timer waits are capped so polling keeps running.
const SOCKET_POLL_SLICE_NS: u64 = 1_000_000;
const FREE_POLLABLE: u64 = u64::MAX;

/// Optional Ring-0 socket poller hook registered by `net_sockets` (`node:net` / `node:tls`).
/// Returns `Ok(true)` if any socket made progress or still has active I/O pending.
pub type SocketPollerFn = fn(&mut Store<UnikernelHostState>, &Instance) -> Result<bool>;

static SOCKET_POLLER: AtomicUsize = AtomicUsize::new(0);

pub fn set_socket_poller(poller: Option<SocketPollerFn>) {
    SOCKET_POLLER.store(poller.map_or(0, |f| f as usize), Ordering::Release);
}

pub fn socket_poller() -> Option<SocketPollerFn> {
    match SOCKET_POLLER.load(Ordering::Acquire) {
        0 => None,
        addr => Some(unsafe { core::mem::transmute::<usize, SocketPollerFn>(addr) }),
    }
}

/// Per-store Ring-0 timer & WASI 0.2 pollable deadline tracking.
#[derive(Default)]
pub struct TimerState {
    /// Cached `func/fs_promise_drain` of the runtime instance driving the loop.
    drain: Option<(Instance, Option<TypedFunc<(), ()>>)>,
    /// WASI 0.2 clock pollables: wall-anchored deadline (`now_ns` domain, which
    /// stays continuous across `L2` restores), [`FREE_POLLABLE`] when free.
    /// Handle = index + 1.
    pollables: Vec<u64>,
    free_pollables: Vec<u32>,
    /// The host answered [`HOST_OP_TIMER_WAIT`] with an error: spin locally.
    host_wait_unsupported: bool,
    /// The host asked for a timer yield but resumed without an
    /// [`AsyncBatchRespHeader`] (a run loop that ignores `HC_YIELD_ASYNC`).
    yield_ignored: bool,
    /// Nonzero token echoed by the host in [`AsyncBatchRespHeader::_pad`].
    yield_seq: u32,
    /// Counters (diagnostics).
    pub host_sleeps: u32,
    pub timer_yields: u32,
}

impl TimerState {
    /// A new host may serve timer waits differently: re-negotiate.
    pub fn invalidate_for_resume(&mut self) {
        self.host_wait_unsupported = false;
        self.yield_ignored = false;
    }

    /// Next nonzero `HC_YIELD_ASYNC` token.
    pub(crate) fn next_token(&mut self) -> u32 {
        self.yield_seq = self.yield_seq.wrapping_add(1).max(1);
        self.yield_seq
    }

    // --- WASI 0.2 clock pollables (bounded table, slot reuse) ---

    /// Allocate a pollable firing at wall-anchored `deadline_ns`.
    pub fn subscribe(&mut self, deadline_ns: u64) -> Option<u32> {
        let deadline_ns = deadline_ns.min(FREE_POLLABLE - 1);
        if let Some(idx) = self.free_pollables.pop() {
            self.pollables[idx as usize] = deadline_ns;
            return Some(idx + 1);
        }
        if self.pollables.len() >= MAX_POLLABLES {
            return None;
        }
        self.pollables.push(deadline_ns);
        Some(self.pollables.len() as u32)
    }

    /// Deadline of a live pollable (`None` for unknown / dropped handles).
    pub fn pollable_deadline(&self, handle: u32) -> Option<u64> {
        let idx = handle.checked_sub(1)? as usize;
        self.pollables.get(idx).copied().filter(|&d| d != FREE_POLLABLE)
    }

    pub fn drop_pollable(&mut self, handle: u32) {
        let Some(idx) = handle.checked_sub(1) else {
            return;
        };
        if let Some(slot) = self.pollables.get_mut(idx as usize)
            && *slot != FREE_POLLABLE
        {
            *slot = FREE_POLLABLE;
            self.free_pollables.push(idx);
            if self.free_pollables.len() == self.pollables.len() {
                // All dropped: return the table to zero capacity.
                self.pollables = Vec::new();
                self.free_pollables = Vec::new();
            }
        }
    }

    pub fn live_pollables(&self) -> usize {
        self.pollables.len() - self.free_pollables.len()
    }
}

/// Wall-anchored "now" for pollable deadlines (continuous across restores).
#[inline]
pub fn pollable_now(state: &mut UnikernelHostState) -> u64 {
    state.now_ns().max(0) as u64
}

#[inline]
fn control_flags() -> u32 {
    unsafe { read_volatile(&raw const (*(SLOT2_GPA as *const ControlPage)).flags) }
}

/// Spin on `PAUSE` (via the platform's `sleep_until_tsc`) for `ns`.
fn spin_ns(state: &UnikernelHostState, ns: u64) {
    let cycles = ((ns as u128 * state.tsc_khz() as u128) / 1_000_000u128).min(u64::MAX as u128) as u64;
    let target = (state.callbacks.read_tsc)().saturating_add(cycles);
    (state.callbacks.sleep_until_tsc)(target);
}

/// Park for up to `ns` nanoseconds of guest monotonic time without spinning
/// on KVM. Returns early only if the host resumed sooner (callers re-check
/// their deadlines and call again). Never delivers fetch responses.
pub fn wait_ns(state: &mut UnikernelHostState, ns: u64) {
    if ns == 0 {
        return;
    }
    let start = state.monotonic_ns();
    let flags = control_flags();
    let caps = state.host_cap_flags;
    let host_capable = (flags & FLAG_BARE_METAL) == 0
        && (caps & (HOST_CAP_TIMERS | HOST_CAP_FETCH)) != 0
        && !state.timers.host_wait_unsupported;
    if ns < SPIN_THRESHOLD_NS || !host_capable {
        spin_ns(state, ns);
        return;
    }
    let req = HostCallRequest {
        op: HOST_OP_TIMER_WAIT,
        arg0: ns,
        arg1: u64::from(!state.timers.yield_ignored),
        ..Default::default()
    };
    let (resp, _) = (state.callbacks.host_call)(&req);
    match resp.status {
        TIMER_WAIT_STATUS_SLEPT => state.timers.host_sleeps = state.timers.host_sleeps.wrapping_add(1),
        TIMER_WAIT_STATUS_YIELD => {
            let token = state.timers.next_token();
            let desc = AsyncBatchYieldDesc {
                magic: ASYNC_BATCH_REQ_MAGIC,
                flags: AYLD_FLAG_TIMER_ONLY,
                fetch_count: 0,
                _pad: token,
                sleep_ns: ns,
                fetches_gpa: 0,
            };
            state.timers.timer_yields = state.timers.timer_yields.wrapping_add(1);
            (state.callbacks.yield_async)((&desc as *const AsyncBatchYieldDesc) as u32);
            let hdr = unsafe { read_volatile(SLOT2_HOST_RESP_GPA as *const AsyncBatchRespHeader) };
            if hdr.magic != ASYNC_BATCH_RESP_MAGIC || hdr._pad != token {
                // This run loop does not service timer yields: ask for inline
                // sleeps from now on (reset on the next restore).
                state.timers.yield_ignored = true;
            }
        }
        _ => {
            state.timers.host_wait_unsupported = true;
            spin_ns(state, ns);
            return;
        }
    }
    // A host that woke a few µs early (or a coarse TSC rate) leaves a short
    // residual: finish it locally instead of another exit.
    let now = state.monotonic_ns();
    let done = now.saturating_sub(start);
    if done < ns && ns - done < SPIN_THRESHOLD_NS {
        spin_ns(state, ns - done);
    }
}

/// Returns `true` when the guest runtime has pending outbound `fetch()` requests,
/// pending timers / `Atomics.waitAsync` deadlines, or notified waiters.
pub fn has_pending_async_work(state: &UnikernelHostState) -> bool {
    state.fetch.has_ready()
        || state.fetch.has_inflight()
        || state.shared.next_deadline_ns().is_some()
        || state.shared.has_ready_waiter(0)
}

/// `func/fs_promise_drain` of `runtime_inst`, looked up once per instance.
pub(crate) fn drain_func(
    store: &mut Store<UnikernelHostState>,
    runtime_inst: &Instance,
) -> Option<TypedFunc<(), ()>> {
    if let Some((inst, f)) = &store.data().timers.drain
        && inst == runtime_inst
    {
        return f.clone();
    }
    let f = runtime_inst
        .get_func(&mut *store, "func/fs_promise_drain")
        .and_then(|f| f.typed::<(), ()>(&*store).ok());
    store.data_mut().timers.drain = Some((*runtime_inst, f.clone()));
    f
}

#[inline]
fn run_drain(store: &mut Store<UnikernelHostState>, drain: &Option<TypedFunc<(), ()>>) -> Result<()> {
    if let Some(f) = drain {
        f.call(&mut *store, ())?;
    }
    Ok(())
}

/// Nanoseconds until the earliest pending timer (`Some(0)` when one is due).
fn timer_wait_ns(state: &mut UnikernelHostState) -> Option<u64> {
    let deadline = state.shared.next_deadline_ns()?;
    Some(deadline.saturating_sub(state.monotonic_ns()))
}

/// Advance one step of the Ring-0 async event loop (concurrent outbound `fetch()`es,
/// timers, sockets, and microtask draining). Returns `Ok(true)` if work was
/// processed or remains active, `Ok(false)` when completely idle.
pub fn step_async_event_loop(
    store: &mut Store<UnikernelHostState>,
    runtime_inst: &Instance,
) -> Result<bool> {
    step_inner(store, runtime_inst, true)
}

fn step_inner(
    store: &mut Store<UnikernelHostState>,
    runtime_inst: &Instance,
    wait_for_timers: bool,
) -> Result<bool> {
    let drain = drain_func(store, runtime_inst);
    let sockets_active = match socket_poller() {
        Some(poll) => poll(store, runtime_inst)?,
        None => false,
    };
    let mut progressed = sockets_active;

    // Timers (and notified `Atomics.waitAsync` waiters) already due.
    let now = store.data_mut().monotonic_ns();
    if store.data().shared.has_ready_waiter(now) {
        run_drain(store, &drain)?;
        progressed = true;
    }

    let state = store.data_mut();
    if state.fetch.has_ready() || state.fetch.has_inflight() {
        let mut sleep_ns = timer_wait_ns(state).map_or(0, |ns| ns.max(1));
        if sockets_active {
            sleep_ns = if sleep_ns == 0 { SOCKET_POLL_SLICE_NS } else { sleep_ns.min(SOCKET_POLL_SLICE_NS) };
        }
        crate::fetch::run_fetch_step(store, runtime_inst, &drain, sleep_ns)?;
        progressed = true;
    } else if wait_for_timers && let Some(mut ns) = timer_wait_ns(state) {
        if sockets_active {
            ns = ns.min(SOCKET_POLL_SLICE_NS);
        }
        wait_ns(state, ns);
        let now = store.data_mut().monotonic_ns();
        if store.data().shared.has_ready_waiter(now) {
            run_drain(store, &drain)?;
        }
        progressed = true;
    }
    let state = store.data();
    Ok(progressed
        || state.fetch.has_ready()
        || state.fetch.has_inflight()
        || (wait_for_timers && state.shared.next_deadline_ns().is_some()))
}

/// Run the event loop until no fetch, timer, or socket work remains.
///
/// In request-loop mode (`FLAG_REQUEST_LOOP`) this only flushes fetches and
/// already-due timers: a handler's leftover `setInterval` must not hold the
/// response (`serve(async req => ...)` awaits its own timers through
/// [`step_async_event_loop`]).
pub fn drain_async_until_idle(
    store: &mut Store<UnikernelHostState>,
    runtime_inst: &Instance,
) -> Result<()> {
    let wait_for_timers = (control_flags() & FLAG_REQUEST_LOOP) == 0;
    while step_inner(store, runtime_inst, wait_for_timers)? {}
    Ok(())
}

// ---------------------------------------------------------------------------
// WASI 0.2 `wasi:io/poll` + `wasi:clocks/monotonic-clock` pollables
// ---------------------------------------------------------------------------

/// `subscribe-duration` / `subscribe-instant`: allocate a bounded pollable.
pub(crate) fn subscribe_pollable(state: &mut UnikernelHostState, deadline: u64) -> Result<i32> {
    match state.timers.subscribe(deadline) {
        Some(handle) => Ok(handle as i32),
        None => Err(format_err!("too many live WASI pollables (limit {MAX_POLLABLES})")),
    }
}

/// `wasi:io/poll@0.2.1#poll(in: list<borrow<pollable>>) -> list<u32>`.
///
/// Waits (once per earliest deadline, never spinning on KVM) until at least
/// one handle is ready, then returns the ready subset as indices into `in`.
/// The result list goes to memory from the guest's `cabi_realloc` when it
/// exports one (canonical ABI); otherwise it overwrites the input list in
/// place (`len` slots always suffice). `(list_ptr, count)` is stored at `out`.
pub(crate) fn wasi_poll(
    caller: &mut Caller<'_, UnikernelHostState>,
    in_ptr: i32,
    len: i32,
    out: i32,
) -> Result<()> {
    let Some(mem) = caller.get_export("memory").and_then(Extern::into_memory) else {
        return Ok(());
    };
    let n = len.max(0) as usize;
    ensure!(n <= MAX_POLLABLES * 4, "poll list too long ({n})");
    let start = in_ptr as u32 as usize;
    let mut handles: Vec<u32> = Vec::with_capacity(n);
    {
        let bytes = mem
            .data(&*caller)
            .get(start..start + n * 4)
            .ok_or_else(|| format_err!("poll list out of bounds"))?;
        handles.extend(bytes.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])));
    }
    let mut ready: Vec<u32> = Vec::new();
    while n > 0 {
        let state = caller.data_mut();
        let now = pollable_now(state);
        let mut earliest = u64::MAX;
        for (i, &h) in handles.iter().enumerate() {
            match state.timers.pollable_deadline(h) {
                Some(d) if d > now => earliest = earliest.min(d),
                // Due, or not a clock pollable we track: ready.
                _ => ready.push(i as u32),
            }
        }
        if !ready.is_empty() {
            break;
        }
        wait_ns(state, earliest - now);
    }
    let list_ptr = match caller.get_export("cabi_realloc").and_then(Extern::into_func) {
        Some(realloc) if !ready.is_empty() => {
            let f = realloc.typed::<(i32, i32, i32, i32), i32>(&*caller)?;
            f.call(&mut *caller, (0, 0, 4, (ready.len() * 4) as i32))?
        }
        _ => in_ptr,
    };
    let dst = list_ptr as u32 as usize;
    for (k, idx) in ready.iter().enumerate() {
        mem.write(&mut *caller, dst + k * 4, &idx.to_le_bytes())?;
    }
    let out = out as u32 as usize;
    mem.write(&mut *caller, out, &(list_ptr as u32).to_le_bytes())?;
    mem.write(&mut *caller, out + 4, &(ready.len() as u32).to_le_bytes())?;
    Ok(())
}
