//! The CLI supplies the monotonic clock and classic-script timers via the
//! shared-memory callback. This runner can supply both without compiling
//! an accessor module for a SharedArrayBuffer. HTTP timers still use the
//! application's normal request-aware timer queue.
use super::Host;
use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wasmtime::{
    AnyRef, AsContextMut, Caller, Func, Instance, Result, Rooted, Store, Val, bail, ensure,
};

// ABI of fs_shared_host_call in src/shared_memory.rs.
const POLL: i32 = 7;
const TIMER: i32 = 8;
const CLOCK: i32 = 9;
const MAX_TIMERS: usize = 4096;

#[derive(Default)]
pub(crate) struct Timers {
    // Keep no capacity for completed bursts. Equal deadlines fire in
    // registration order even when guest slots are reused.
    order: u64,
    ready: BTreeMap<(Instant, u64), u32>,
    by_id: BTreeMap<u32, (Instant, u64)>,
}

impl Timers {
    #[cfg(feature = "node")]
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.ready.first_key_value().map(|(&(deadline, _), _)| deadline)
    }

    fn cancel(&mut self, id: u32) {
        if let Some(key) = self.by_id.remove(&id) {
            self.ready.remove(&key);
        }
    }

    fn schedule(&mut self, id: u32, ms: f64) -> Result<()> {
        self.cancel(id);
        ensure!(
            self.by_id.len() < MAX_TIMERS,
            "pending shared-task quota exceeded"
        );
        let delay = Duration::try_from_secs_f64(ms.clamp(0.0, 1e12) / 1000.0)?;
        let deadline = Instant::now()
            .checked_add(delay)
            .ok_or_else(|| wasmtime::format_err!("timer deadline overflow"))?;
        self.order = self.order.wrapping_add(1);
        let key = (deadline, self.order);
        self.by_id.insert(id, key);
        self.ready.insert(key, id);
        Ok(())
    }
}

pub(super) fn enable(store: &mut Store<Host>, instance: &Instance) -> Result<()> {
    let Some(global) =
        instance.get_cached_global(&mut *store, export_key!("offscript.shared.host"))
    else {
        return Ok(());
    };
    let origin = Instant::now();
    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            elapsed.as_micros().min(i64::MAX as u128) as i64
        });
    let callback = Func::wrap(
        &mut *store,
        move |mut caller: Caller<'_, Host>,
              op: i32,
              _: Option<Rooted<AnyRef>>,
              a: i64,
              b: i64,
              ms: f64|
              -> Result<i64> {
            if op == CLOCK {
                return Ok(if a == 0 {
                    origin.elapsed().as_nanos().min(i64::MAX as u128) as i64
                } else {
                    epoch
                });
            }
            caller.data_mut().import_calls += 1;
            match op {
                TIMER => {
                    let timers = &mut caller.data_mut().timers;
                    if b == 1 {
                        timers.cancel(a as u32);
                    } else {
                        timers.schedule(a as u32, ms)?;
                    }
                    Ok(0)
                }
                POLL => {
                    let Some((&(deadline, _), &id)) = caller.data().timers.ready.first_key_value()
                    else {
                        return Ok(-1);
                    };
                    loop {
                        let now = Instant::now();
                        if now >= deadline {
                            break;
                        }
                        #[cfg(feature = "node")]
                        if crate::node_compat::http_server::in_event_loop(caller.data_mut()) {
                            return Ok(-1);
                        }
                        // Preserve interruption during a long park.
                        caller.as_context_mut().offscript_poll_wait_budget(0)?;
                        std::thread::sleep((deadline - now).min(Duration::from_millis(10)));
                        let cost = now.elapsed().as_micros().min(u64::MAX as u128) as u64;
                        caller.as_context_mut().offscript_poll_wait_budget(cost)?;
                    }
                    caller.data_mut().timers.cancel(id);
                    Ok(i64::from(id) * 4 + 2)
                }
                _ => bail!("shared memory requires the full Offscript runner"),
            }
        },
    );
    global.set(store, Val::FuncRef(Some(callback)))
}
