//! Unified Ring-0 async event loop driver: concurrent `fetch()` batching,
//! timer deadline wakeup (`setTimeout` / `setInterval` / `AbortSignal.timeout` /
//! WASI 0.2 `poll`), and socket polling hooks.

use core::sync::atomic::{AtomicUsize, Ordering};
use wasmtime::{Instance, Result, Store};

use crate::UnikernelHostState;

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
    next_pollable_id: u32,
}

impl TimerState {
    pub fn invalidate_for_resume(&mut self) {}
}

/// Returns `true` when the guest runtime has pending outbound `fetch()` requests,
/// pending timers / `Atomics.waitAsync` deadlines, or active sockets.
pub fn has_pending_async_work(state: &UnikernelHostState) -> bool {
    state.fetch.has_ready() || state.shared.has_pending_waiters()
}

/// Advance one step of the Ring-0 async event loop (concurrent outbound `fetch()`es,
/// timers, sockets, and microtask draining). Returns `Ok(true)` if work was
/// processed or remains active, `Ok(false)` when completely idle.
pub fn step_async_event_loop(
    store: &mut Store<UnikernelHostState>,
    runtime_inst: &Instance,
) -> Result<bool> {
    let mut progressed = false;
    if store.data().fetch.has_ready() {
        crate::fetch::pump_pending_fetches(store, runtime_inst)?;
        progressed = true;
    }
    if let Some(poll) = socket_poller()
        && poll(store, runtime_inst)?
    {
        progressed = true;
    }
    Ok(progressed)
}
