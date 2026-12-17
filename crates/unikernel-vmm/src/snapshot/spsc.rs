//! Adaptive `0-VMEXIT` shared-memory SPSC request ring for burst serving.
//!
//! Reuses the two zero-copy windows every request-loop VM already maps, so it
//! needs **0 extra KVM memslots and 0 extra guest page tables**:
//!
//! - **Host -> guest:** `ControlPage::{ingress_len, request_id}` + the ingress
//!   payload at `SLOT2_INGRESS_GPA`. Slot 2 is `KVM_MEM_READONLY` to the guest,
//!   so a malicious guest can never corrupt host-owned ring state.
//! - **Guest -> host:** the response bytes in `OutputPage::console` and the
//!   cache-line-aligned [`SpscMailbox`] at the end of the same page (Slot 3).
//!
//! While [`FLAG_SPSC_RING`] is set the guest Release-publishes
//! `mailbox.resp_seq = request_id` after each response and spins (`pause`) for
//! up to `ControlPage::spsc_spin_us` watching `request_id`, instead of exiting.
//! A producer that posts the next request inside that window (observed through
//! L3 coherence in tens of ns) is served with **0 VMEXITs and 0 `KVM_RUN`
//! ioctls**. When the window expires the guest parks with one
//! `HC_HTTP_RESPONSE` exit and the runner thread sleeps (`futex` park, 0% idle
//! CPU) until the next post wakes it.
//!
//! [`WarmVm::serve_spsc`] runs the vCPU on the calling (pinned) thread and the
//! request producer on a scoped thread, so the ring can never outlive the VM.
//! The ring carries one request in flight, which makes every shared-memory
//! write single-owner: the producer writes Slot 2 only while the guest is idle
//! between requests, and reads the response only after `resp_seq` matches.

use super::*;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize};
use std::thread::Thread;
use std::time::Duration;

/// Default guest spin window after each response.
pub const DEFAULT_SPSC_SPIN_US: u32 = 100;

const RUNNING: u32 = 0;
const PARKED: u32 = 1;

/// Producer spin iterations before yielding while awaiting a response.
const PRODUCER_SPINS: u32 = 4096;
/// Producer `yield_now` iterations before sleeping while awaiting a response.
const PRODUCER_YIELDS: u32 = 2048;

/// Ring configuration for [`WarmVm::serve_spsc`].
#[derive(Debug, Clone, Copy)]
pub struct SpscConfig {
    /// Maximum guest spin window (µs) after each response (adaptive down to 1/4).
    pub spin_us: u32,
}

impl Default for SpscConfig {
    fn default() -> Self {
        Self {
            spin_us: DEFAULT_SPSC_SPIN_US,
        }
    }
}

/// One completed request.
#[derive(Debug)]
pub struct SpscReply {
    pub response: String,
    /// VMEXITs taken since the previous reply (park, console flush, host calls).
    pub exits: u64,
    /// Producer-observed service time from post to published response.
    pub service_micros: u64,
}

/// Totals for one [`WarmVm::serve_spsc`] session.
#[derive(Debug, Clone, Copy, Default)]
pub struct SpscStats {
    pub requests: u64,
    pub exits: u64,
    pub parks: u64,
    pub faults: u64,
}

/// Shared ring state. Lives on the [`WarmVm::serve_spsc`] stack frame only.
struct SpscLink {
    ctrl: *mut ControlPage,
    ingress: *mut u8,
    out: *mut OutputPage,
    slot4: *const u8,
    state: AtomicU32,
    runner: Thread,
    posted: AtomicU32,
    fault_seq: AtomicU32,
    fault: Mutex<Option<String>>,
    partial: Mutex<Vec<u8>>,
    stop: AtomicBool,
    dead: AtomicBool,
    max_ingress: AtomicUsize,
    max_slot4: AtomicUsize,
    exits: AtomicU64,
    parks: AtomicU64,
    requests: AtomicU64,
    faults: AtomicU64,
}

// SAFETY: the raw pointers address the owning `WarmVm`'s Slot 2/3 host mappings,
// which outlive the scoped producer thread; access is coordinated by the
// one-request-in-flight protocol described in the module docs.
unsafe impl Send for SpscLink {}
unsafe impl Sync for SpscLink {}

impl SpscLink {
    #[inline(always)]
    fn request_id(&self) -> &AtomicU32 {
        unsafe { &*(&raw mut (*self.ctrl).request_id as *const AtomicU32) }
    }

    #[inline(always)]
    fn flags(&self) -> &AtomicU32 {
        unsafe { &*(&raw mut (*self.ctrl).flags as *const AtomicU32) }
    }

    #[inline(always)]
    fn resp_seq(&self) -> &AtomicU32 {
        unsafe { &*(&raw mut (*self.out).spsc.resp_seq as *const AtomicU32) }
    }

    #[inline(always)]
    fn has_work(&self) -> bool {
        self.request_id().load(Ordering::SeqCst) != self.resp_seq().load(Ordering::SeqCst)
    }

    fn wake_runner(&self) {
        if self
            .state
            .compare_exchange(PARKED, RUNNING, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            self.runner.unpark();
        }
    }

    fn request_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        // A spinning guest observes the cleared flag and parks (1 exit).
        self.flags().fetch_and(!FLAG_SPSC_RING, Ordering::SeqCst);
        self.wake_runner();
    }

    fn publish_fault(&self, seq: u32, msg: String) {
        self.faults.fetch_add(1, Ordering::Relaxed);
        *self.fault.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
        self.fault_seq.store(seq, Ordering::Release);
    }
}

/// Producer handle passed to the [`WarmVm::serve_spsc`] closure.
pub struct SpscProducer<'a> {
    link: &'a SpscLink,
}

impl SpscProducer<'_> {
    /// Post one request into Slot 2 and wait for its response.
    pub fn call(&self, ingress: &[u8]) -> Result<SpscReply> {
        let link = self.link;
        ensure!(!link.dead.load(Ordering::Acquire), "microVM worker is unavailable");
        ensure!(
            ingress.len() <= SLOT2_INGRESS_MAX_LEN as usize,
            "ingress payload exceeds Slot 2 ingress window"
        );
        let mut seq = link.posted.load(Ordering::Acquire).wrapping_add(1);
        if seq == 0 {
            seq = 1;
        }
        link.partial.lock().unwrap_or_else(|e| e.into_inner()).clear();
        link.fault_seq.store(0, Ordering::Relaxed);
        let exits_before = link.exits.load(Ordering::Relaxed);
        // SAFETY: the guest is idle between requests (resp_seq == posted), so the
        // producer is the only party touching the Slot 2 ingress window.
        unsafe {
            ptr::copy_nonoverlapping(ingress.as_ptr(), link.ingress, ingress.len());
            ptr::write_volatile(&raw mut (*link.ctrl).ingress_len, ingress.len() as u32);
        }
        link.max_ingress.fetch_max(ingress.len(), Ordering::Relaxed);
        // Publish: the guest's Acquire load of `request_id` orders the bytes above.
        link.request_id().store(seq, Ordering::SeqCst);
        link.posted.store(seq, Ordering::Release);
        link.wake_runner();

        let t0 = Instant::now();
        let mut spins = 0u32;
        loop {
            if link.resp_seq().load(Ordering::Acquire) == seq {
                break;
            }
            if link.fault_seq.load(Ordering::Acquire) == seq {
                let msg = link
                    .fault
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take()
                    .unwrap_or_else(|| "guest fault".into());
                bail!("{msg}");
            }
            if link.dead.load(Ordering::Acquire) {
                bail!("microVM worker died while serving request");
            }
            if spins < PRODUCER_SPINS {
                std::hint::spin_loop();
            } else if spins < PRODUCER_SPINS + PRODUCER_YIELDS {
                std::thread::yield_now();
            } else {
                std::thread::sleep(Duration::from_micros(50));
            }
            spins = spins.saturating_add(1);
        }
        let service_micros = t0.elapsed().as_micros() as u64;
        // SAFETY: the guest published `resp_seq == seq` after writing these bytes
        // and will not touch the console or Slot 4 until the next post.
        let (len, src) = unsafe {
            let raw_len = ptr::read_volatile(&raw const (*link.out).spsc.resp_len);
            if (raw_len & HTTP_RESP_FLAG_SLOT4) != 0 {
                let len = ((raw_len & HTTP_RESP_LEN_MASK) as usize).min(SLOT4_EGRESS_LEN as usize);
                link.max_slot4.fetch_max(len, Ordering::Relaxed);
                (len, link.slot4)
            } else {
                let len = ((raw_len & HTTP_RESP_LEN_MASK) as usize).min(CONSOLE_BUF_CAP);
                (len, &raw const (*link.out).console as *const u8)
            }
        };
        let mut bytes = std::mem::take(&mut *link.partial.lock().unwrap_or_else(|e| e.into_inner()));
        bytes.extend_from_slice(unsafe { std::slice::from_raw_parts(src, len) });
        let response = match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        };
        link.requests.fetch_add(1, Ordering::Relaxed);
        Ok(SpscReply {
            response,
            exits: link.exits.load(Ordering::Relaxed).wrapping_sub(exits_before),
            service_micros,
        })
    }
}

impl WarmVm {
    /// Serve requests over the `0-VMEXIT` SPSC ring until `producer` returns.
    ///
    /// The vCPU runs on the calling thread; `producer` runs on a scoped thread
    /// and submits requests with [`SpscProducer::call`]. On a guest fault,
    /// `on_fault` must restore the VM to a clean request-loop checkpoint (e.g.
    /// [`WarmVm::reset_to_template`]); the in-flight request then fails and the
    /// ring re-arms. Returns after the guest is parked and detached (classic
    /// 1-`VMEXIT` `serve_request` / `shutdown` work afterwards).
    ///
    /// Not for `--stateless-reset` serving: resetting requires the vCPU to be
    /// paused on the host between every request.
    pub fn serve_spsc<R: Send>(
        &mut self,
        cfg: SpscConfig,
        producer: impl FnOnce(&SpscProducer<'_>) -> R + Send,
        mut on_fault: impl FnMut(&mut WarmVm) -> Result<()>,
    ) -> Result<(R, SpscStats)> {
        let link = SpscLink {
            ctrl: self.slot2.as_mut_ptr() as *mut ControlPage,
            ingress: unsafe { self.slot2.as_mut_ptr().add(PAGE_SIZE as usize) },
            out: self.slot3.as_mut_ptr() as *mut OutputPage,
            slot4: self.slot4.as_ptr(),
            state: AtomicU32::new(RUNNING),
            runner: std::thread::current(),
            posted: AtomicU32::new(0),
            fault_seq: AtomicU32::new(0),
            fault: Mutex::new(None),
            partial: Mutex::new(Vec::new()),
            stop: AtomicBool::new(false),
            dead: AtomicBool::new(false),
            max_ingress: AtomicUsize::new(0),
            max_slot4: AtomicUsize::new(0),
            exits: AtomicU64::new(0),
            parks: AtomicU64::new(0),
            requests: AtomicU64::new(0),
            faults: AtomicU64::new(0),
        };
        self.spsc_arm(&link, cfg);

        let (produced, run_res) = std::thread::scope(|scope| {
            let handle = std::thread::Builder::new()
                .name("vm-spsc-producer".into())
                .spawn_scoped(scope, || {
                    // Detach the runner even if `producer` panics.
                    struct StopOnDrop<'a>(&'a SpscLink);
                    impl Drop for StopOnDrop<'_> {
                        fn drop(&mut self) {
                            self.0.request_stop();
                        }
                    }
                    let _stop = StopOnDrop(&link);
                    producer(&SpscProducer { link: &link })
                });
            let handle = match handle {
                Ok(h) => h,
                Err(e) => return (None, Err(anyhow::Error::from(e))),
            };
            let run_res = self.spsc_runner(&link, cfg, &mut on_fault);
            if run_res.is_err() {
                // Keep failing requests until the producer finishes.
                link.dead.store(true, Ordering::Release);
            }
            (handle.join().ok(), run_res)
        });

        // Detach: hand the ring back to the classic 1-VMEXIT protocol.
        self.request_seq = link.request_id().load(Ordering::SeqCst);
        self.last_ingress_len = self
            .last_ingress_len
            .max(link.max_ingress.load(Ordering::Relaxed));
        let max_s4 = link.max_slot4.load(Ordering::Relaxed);
        if max_s4 > 0 {
            self.last_slot4_len = self.last_slot4_len.max(max_s4);
            self.slot4_touched = true;
        }
        {
            let ctrl = unsafe { &mut *(self.slot2.as_mut_ptr() as *mut ControlPage) };
            ctrl.flags = FLAG_REQUEST_LOOP | FLAG_SLOT4_EGRESS | self.vm.control_flags();
            ctrl.spsc_spin_us = 0;
        }
        let stats = SpscStats {
            requests: link.requests.load(Ordering::Relaxed),
            exits: link.exits.load(Ordering::Relaxed),
            parks: link.parks.load(Ordering::Relaxed),
            faults: link.faults.load(Ordering::Relaxed),
        };
        run_res?;
        let produced = produced.ok_or_else(|| anyhow::anyhow!("SPSC producer thread panicked"))?;
        Ok((produced, stats))
    }

    fn spsc_arm(&mut self, link: &SpscLink, cfg: SpscConfig) {
        let ctrl = unsafe { &mut *(self.slot2.as_mut_ptr() as *mut ControlPage) };
        ctrl.spsc_spin_us = cfg.spin_us.clamp(1, SPSC_MAX_SPIN_US);
        link.flags().store(
            FLAG_REQUEST_LOOP | FLAG_SPSC_RING | FLAG_SLOT4_EGRESS | self.vm.control_flags(),
            Ordering::SeqCst,
        );
        // Idle invariant: request_id == mailbox.resp_seq (0 after any reset/restore).
        link.posted
            .store(link.request_id().load(Ordering::SeqCst), Ordering::Release);
    }

    fn spsc_runner(
        &mut self,
        link: &SpscLink,
        cfg: SpscConfig,
        on_fault: &mut impl FnMut(&mut WarmVm) -> Result<()>,
    ) -> Result<()> {
        loop {
            match self.spsc_run_until_stop(link) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    let seq = link.posted.load(Ordering::Acquire);
                    let msg = format!("{e:#}");
                    self.last_ingress_len = self
                        .last_ingress_len
                        .max(link.max_ingress.swap(0, Ordering::Relaxed));
                    let max_s4 = link.max_slot4.swap(0, Ordering::Relaxed);
                    if max_s4 > 0 {
                        self.last_slot4_len = self.last_slot4_len.max(max_s4);
                        self.slot4_touched = true;
                    }
                    link.partial.lock().unwrap_or_else(|e| e.into_inner()).clear();
                    match on_fault(self) {
                        Ok(()) => {
                            self.spsc_arm(link, cfg);
                            if link.stop.load(Ordering::SeqCst) {
                                link.flags().fetch_and(!FLAG_SPSC_RING, Ordering::SeqCst);
                            }
                            link.publish_fault(seq, msg);
                        }
                        Err(reset_err) => {
                            link.dead.store(true, Ordering::Release);
                            link.publish_fault(seq, msg);
                            return Err(reset_err.context("resetting VM after SPSC guest fault"));
                        }
                    }
                }
            }
        }
    }

    fn spsc_run_until_stop(&mut self, link: &SpscLink) -> Result<()> {
        self.dirty_log_dirty = true;
        loop {
            if !link.has_work() {
                if link.stop.load(Ordering::SeqCst) {
                    return Ok(());
                }
                // Dekker handshake with `SpscProducer::call` (SeqCst on both sides).
                link.state.store(PARKED, Ordering::SeqCst);
                if link.has_work() || link.stop.load(Ordering::SeqCst) {
                    link.state.store(RUNNING, Ordering::SeqCst);
                    continue;
                }
                while link.state.load(Ordering::SeqCst) == PARKED {
                    std::thread::park();
                }
                continue;
            }
            // The guest serves requests (spinning between them) until its window expires.
            loop {
                let exit = self.vcpu.run();
                link.exits.fetch_add(1, Ordering::Relaxed);
                match exit {
                    Ok(VcpuExit::IoOut(HC_HTTP_RESPONSE, _)) => {
                        self.finish_ring_turn();
                        link.parks.fetch_add(1, Ordering::Relaxed);
                        break;
                    }
                    Ok(VcpuExit::IoOut(HC_CONSOLE_FLUSH, data)) => {
                        let n = (decode_pio_arg(data) as usize).min(CONSOLE_BUF_CAP);
                        // Raw access: the producer concurrently polls the mailbox line.
                        unsafe {
                            let console = &raw const (*link.out).console as *const u8;
                            link.partial
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .extend_from_slice(std::slice::from_raw_parts(console, n));
                            ptr::write_volatile(&raw mut (*link.out).console_len, 0);
                        }
                    }
                    Ok(VcpuExit::IoOut(HC_HOST_CALL, data)) => {
                        self.host_caps.handle_host_call(
                            decode_pio_arg(data),
                            self.slot2.as_mut_slice(),
                            self.slot3.as_slice(),
                        );
                    }
                    Ok(VcpuExit::IoOut(HC_PANIC | HC_DONE, _)) => {
                        let n = unsafe { ptr::read_volatile(&raw const (*link.out).console_len) }
                            as usize;
                        let n = n.min(CONSOLE_BUF_CAP);
                        let tail = unsafe {
                            std::slice::from_raw_parts(&raw const (*link.out).console as *const u8, n)
                        };
                        bail!(
                            "guest crashed/exited during SPSC serving: {}",
                            String::from_utf8_lossy(tail)
                        );
                    }
                    Ok(other) => bail!("unexpected VcpuExit in SPSC serving: {other:?}"),
                    Err(e) => bail!("vcpu.run() failed in SPSC serving: {e}"),
                }
            }
        }
    }
}

#[cfg(test)]
impl WarmVm {
    /// `(mailbox, request_id, ingress_len, flags, spsc_spin_us)` for hygiene tests.
    pub(crate) fn spsc_debug_state(&self) -> (SpscMailbox, u32, u32, u32, u32) {
        let ctrl = unsafe { &*(self.slot2.as_ptr() as *const ControlPage) };
        let mailbox = unsafe { ptr::read_volatile(&raw const (*(self.slot3.as_ptr() as *const OutputPage)).spsc) };
        (mailbox, ctrl.request_id, ctrl.ingress_len, ctrl.flags, ctrl.spsc_spin_us)
    }

    /// Whether the first `len` bytes of the Slot 2 ingress window are zero.
    pub(crate) fn ingress_window_is_zero(&self, len: usize) -> bool {
        self.slot2.as_slice()[PAGE_SIZE as usize..][..len].iter().all(|&b| b == 0)
    }
}
