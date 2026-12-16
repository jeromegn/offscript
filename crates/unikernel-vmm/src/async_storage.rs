//! Non-blocking async NVMe storage & multi-tenant `WarmVm` scheduler (Track ST-2).
//!
//! Guests need no changes. When the Ring-0 NVMe driver
//! (`crates/unikernel-nvme`) writes an SQ tail doorbell, KVM exits with
//! `VcpuExit::MmioWrite` and the vCPU stays parked on that store.
//! [`crate::nvme_emu::service_exit_async`] then either:
//!
//! - completes the command inline (`StoragePoll::Ready`: VMM overlay or backend
//!   cache hit), posting the CQE before `KVM_RUN` resumes. No `Future`, no
//!   thread hop, no scheduler work; or
//! - returns a [`PendingNvmeIo`] *before* posting the CQE (`StoragePoll::Pending`:
//!   a cold remote read or an async batch commit).
//!
//! In the second case [`step`] returns [`VmAsyncStep::YieldedStorage`]. The
//! caller drives the I/O with [`drive_pending_io`] on any executor while no
//! thread is tied to the VM, then calls [`complete_storage`], which DMAs the
//! bytes into guest RAM, posts the CQE, and drains SQEs queued behind it
//! (possibly yielding again). On the next `KVM_RUN` the guest's CQ poll loop
//! finds the completion on its first iteration. Synchronous guest code
//! (`readFileSync`, `fd_read`, `fsync`, SQLite page reads) therefore stops
//! occupying an OS thread for the remote round trip.
//!
//! Layers:
//!
//! 1. Runtime-agnostic stepper (always compiled): [`begin_request`],
//!    [`begin_run`], [`step`], [`complete_storage`], [`drive_pending_io`],
//!    [`outbound_fetch_at_yield`] / [`resume_after_fetch`] (`HC_YIELD_ASYNC`),
//!    and the blocking drivers [`run_to_completion_blocking`] /
//!    [`serve_request_blocking`] over a [`BlockingAsyncHost`] (batched
//!    concurrent `fetch()` + timer waits, docs/unikernel-async-event-loop.md).
//! 2. With the `async-storage` feature (tokio): [`AsyncWarmVm`]
//!    (`serve_request_async` / `run_to_completion_async`: vCPU segments run
//!    on `spawn_blocking`, storage waits are plain `.await`s) and
//!    [`AsyncVmScheduler`] (`K` vCPU worker threads multiplexing `M >> K`
//!    tenant VMs, bounded admission, high-priority resume queue,
//!    [`AsyncPoolStats`]).

use crate::host_capabilities::{
    AsyncBatchRequest, AsyncYieldRequest, BlockingAsyncHost, FetchResponseSpec,
    OutboundFetchRequest, decode_async_yield_from_slot3, extract_async_fetch_from_slot3,
    stage_async_fetch_response,
};
use crate::nvme_backend::{
    BoxStorageFuture, PendingNvmeCompletion, PendingNvmeIo, PendingNvmeIoMeta, PendingNvmeKind,
    ReadCompletion,
};
use crate::nvme_emu::GuestRam;
use crate::snapshot::{RequestReport, WarmVm};
use crate::RunRequest;
use anyhow::{Result, bail, ensure};
use kvm_ioctls::VcpuExit;
use offscript_unikernel_abi::*;
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::task::Poll;
use std::time::Instant;

// ---------------------------------------------------------------------------
// Runtime-agnostic stepper
// ---------------------------------------------------------------------------

/// Result of one non-blocking [`step`] of a [`WarmVm`] turn.
pub enum VmAsyncStep {
    /// `HC_HTTP_RESPONSE`: a request-loop turn finished.
    CompletedRequest(RequestReport),
    /// `HC_DONE` / `HC_PANIC` / `HLT`: a one-shot run finished.
    CompletedRun {
        status: u32,
        result_bits: u64,
        console: String,
        kvm_run_micros: u64,
        exits: u32,
    },
    /// Guest parked at an NVMe doorbell waiting on an async `Read` or `Commit`.
    /// Drive it with [`drive_pending_io`], retire it with [`complete_storage`],
    /// then [`step`] again.
    YieldedStorage(PendingNvmeIo),
    /// Guest parked at `HC_YIELD_ASYNC` (outbound `fetch()` or a cooperative
    /// yield). Optionally fulfil it ([`outbound_fetch_at_yield`] +
    /// [`resume_after_fetch`]), then [`step`] again.
    YieldedAsyncFetch { arg: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TurnKind {
    Request,
    Run,
}

/// Per-turn counters kept by the stepper (plain integers: no atomics on the
/// exit path; schedulers fold them into shared stats once per turn).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TurnStats {
    /// NVMe PCI/BAR0 exits serviced inline (`StoragePoll::Ready` and register
    /// accesses): no future, no thread hop.
    pub sync_storage_exits: u32,
    /// Doorbell exits that yielded a [`PendingNvmeIo`] (including chained ones).
    pub async_storage_yields: u32,
    pub async_read_yields: u32,
    pub async_commit_yields: u32,
    /// Yields raised by [`complete_storage`] draining a queued SQE that also missed.
    pub chained_storage_yields: u32,
    /// `HC_YIELD_ASYNC` exits.
    pub async_fetch_yields: u32,
    /// `HC_YIELD_ASYNC` exits carrying an `"AYLD"` batch (fetches and/or timer).
    pub async_batch_yields: u32,
    /// Timer-only `"AYLD"` yields (`setTimeout`, WASI `poll`).
    pub async_timer_yields: u32,
    /// Requests delivered through `"AYLD"` batches.
    pub batched_fetches: u32,
}

impl TurnStats {
    #[inline]
    fn count_yield(&mut self, io: &PendingNvmeIo) {
        self.async_storage_yields += 1;
        match io.kind {
            PendingNvmeKind::Read { .. } => self.async_read_yields += 1,
            PendingNvmeKind::Commit { .. } => self.async_commit_yields += 1,
        }
    }
}

/// In-progress state of one request or run turn across non-blocking steps.
/// Owns only the response text accumulated so far and counters; the guest
/// state stays in the [`WarmVm`].
#[derive(Debug)]
pub struct VmTurn {
    kind: TurnKind,
    out: String,
    exits: u32,
    vcpu_micros: u64,
    finished: bool,
    stats: TurnStats,
}

impl VmTurn {
    fn new(kind: TurnKind) -> Self {
        Self {
            kind,
            out: String::new(),
            exits: 0,
            vcpu_micros: 0,
            finished: false,
            stats: TurnStats::default(),
        }
    }

    /// Counters for this turn so far.
    pub fn stats(&self) -> TurnStats {
        self.stats
    }

    /// Wall time spent inside `KVM_RUN` segments (excludes storage waits).
    pub fn vcpu_micros(&self) -> u64 {
        self.vcpu_micros
    }

    pub fn exits(&self) -> u32 {
        self.exits
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }
}

#[inline]
fn decode_pio_arg(data: &[u8]) -> u32 {
    match data.len() {
        4 => u32::from_le_bytes(data.try_into().unwrap()),
        2 => u16::from_le_bytes(data.try_into().unwrap()) as u32,
        1 => data[0] as u32,
        _ => 0,
    }
}

/// Stage one request-loop turn (same Slot 2 ingress + `ControlPage` protocol
/// as [`WarmVm::serve_request`]). The VM must be parked at
/// `HC_READY_FOR_REQUEST` / a previous `HC_HTTP_RESPONSE`.
pub fn begin_request(vm: &mut WarmVm, ingress: &[u8]) -> Result<VmTurn> {
    let max_ingress = (HUGE_PAGE_SIZE - PAGE_SIZE) as usize;
    ensure!(ingress.len() <= max_ingress, "ingress payload exceeds Slot 2");
    let p = vm.step_parts_mut();
    *p.request_seq = p.request_seq.wrapping_add(1);
    let off = PAGE_SIZE as usize;
    p.slot2.as_mut_slice()[off..off + ingress.len()].copy_from_slice(ingress);
    *p.last_ingress_len = (*p.last_ingress_len).max(ingress.len());
    let ctrl = unsafe { &mut *(p.slot2.as_mut_ptr() as *mut ControlPage) };
    ctrl.ingress_len = ingress.len() as u32;
    ctrl.request_id = *p.request_seq;
    ctrl.flags =
        FLAG_REQUEST_LOOP | p.control_flags | if p.nvme.is_some() { FLAG_RING0_NVME } else { 0 };
    *p.dirty_log_dirty = true;
    Ok(VmTurn::new(TurnKind::Request))
}

/// Stage a one-shot run (same `ControlPage` fields as
/// [`WarmVm::run_to_completion`]) on an `L0`-restored or reset VM.
pub fn begin_run(vm: &mut WarmVm, req: &RunRequest<'_>) -> Result<VmTurn> {
    if let Some(cfg) = req.wasi {
        // Also re-syncs `ControlPage::host_cap_flags`.
        vm.set_wasi_config(cfg.clone());
    }
    let p = vm.step_parts_mut();
    let ctrl = unsafe { &mut *(p.slot2.as_mut_ptr() as *mut ControlPage) };
    let name = req.export_name.as_bytes();
    ensure!(name.len() <= ctrl.export_name.len(), "export name too long");
    ctrl.gc_heap_initial_bytes = req.gc_heap_initial_bytes;
    ctrl.args_f64 = req.args_f64;
    ctrl.call_kind = req.call_kind;
    ctrl.export_name_len = name.len() as u32;
    ctrl.export_name[..name.len()].copy_from_slice(name);
    ctrl.repeat_calls = req.repeat_calls;
    ctrl.flags = p.control_flags | if p.nvme.is_some() { FLAG_RING0_NVME } else { 0 };
    *p.dirty_log_dirty = true;
    Ok(VmTurn::new(TurnKind::Run))
}

/// Run the vCPU until the turn completes or parks on async storage /
/// `HC_YIELD_ASYNC`. Hot NVMe commands complete inline inside this call.
pub fn step(vm: &mut WarmVm, turn: &mut VmTurn) -> Result<VmAsyncStep> {
    ensure!(!turn.finished, "VmTurn already completed");
    let mut p = vm.step_parts_mut();
    let t0 = Instant::now();
    let outcome = loop {
        turn.exits += 1;
        match p.vcpu.run() {
            Ok(
                exit @ (VcpuExit::IoIn(..)
                | VcpuExit::IoOut(0xcf8..=0xcff, _)
                | VcpuExit::MmioRead(..)
                | VcpuExit::MmioWrite(..)),
            ) => {
                // SAFETY: Slot 3's live mapping; the vCPU is stopped.
                let ram = unsafe { GuestRam::slot3(p.slot3.as_mut_ptr(), p.slot3.len()) };
                match crate::nvme_emu::service_exit_async(p.nvme.as_deref_mut(), exit, &ram) {
                    Ok(None) => turn.stats.sync_storage_exits += 1,
                    Ok(Some(io)) => {
                        turn.stats.count_yield(&io);
                        break Ok(VmAsyncStep::YieldedStorage(io));
                    }
                    Err(e) => break Err(e),
                }
            }
            Ok(VcpuExit::IoOut(HC_HTTP_RESPONSE, data)) if turn.kind == TurnKind::Request => {
                let arg = decode_pio_arg(data);
                let out = unsafe { &mut *(p.slot3.as_mut_ptr() as *mut OutputPage) };
                let n = (arg as usize).min(CONSOLE_BUF_CAP);
                turn.out.push_str(&String::from_utf8_lossy(&out.console[..n]));
                out.console_len = 0;
                turn.finished = true;
                break Ok(VmAsyncStep::CompletedRequest(RequestReport {
                    response: std::mem::take(&mut turn.out),
                    kvm_run_micros: 0, // filled below
                    call_cycles: out.call_cycles,
                    // Deferred like `serve_request`: the next reset fetches it.
                    dirty_slot3_pages: 0,
                    exits: turn.exits,
                }));
            }
            Ok(VcpuExit::IoOut(HC_CONSOLE_FLUSH, data)) => {
                let arg = decode_pio_arg(data);
                let out = unsafe { &mut *(p.slot3.as_mut_ptr() as *mut OutputPage) };
                let n = (arg as usize).min(CONSOLE_BUF_CAP);
                turn.out.push_str(&String::from_utf8_lossy(&out.console[..n]));
                out.console_len = 0;
            }
            Ok(VcpuExit::IoOut(HC_HOST_CALL, data)) => {
                p.host_caps.handle_host_call(
                    decode_pio_arg(data),
                    p.slot2.as_mut_slice(),
                    p.slot3.as_slice(),
                );
            }
            Ok(VcpuExit::IoOut(HC_YIELD_ASYNC, data)) => {
                turn.stats.async_fetch_yields += 1;
                break Ok(VmAsyncStep::YieldedAsyncFetch {
                    arg: decode_pio_arg(data),
                });
            }
            Ok(VcpuExit::IoOut(HC_READY_FOR_REQUEST, _)) if turn.kind == TurnKind::Run => {}
            Ok(VcpuExit::IoOut(HC_DONE | HC_PANIC, _)) | Ok(VcpuExit::Hlt)
                if turn.kind == TurnKind::Run =>
            {
                let out = unsafe { &*(p.slot3.as_ptr() as *const OutputPage) };
                let tail = (out.console_len as usize).min(CONSOLE_BUF_CAP);
                if tail > 0 {
                    turn.out.push_str(&String::from_utf8_lossy(&out.console[..tail]));
                }
                turn.finished = true;
                break Ok(VmAsyncStep::CompletedRun {
                    status: out.status,
                    result_bits: out.result_bits,
                    console: std::mem::take(&mut turn.out),
                    kvm_run_micros: 0, // filled below
                    exits: turn.exits,
                });
            }
            Ok(VcpuExit::IoOut(HC_PANIC | HC_DONE, _)) => {
                let out = unsafe { &*(p.slot3.as_ptr() as *const OutputPage) };
                let n = (out.console_len as usize).min(CONSOLE_BUF_CAP);
                turn.out.push_str(&String::from_utf8_lossy(&out.console[..n]));
                turn.finished = true;
                break Err(anyhow::anyhow!(
                    "guest crashed/exited during async request turn: {}",
                    turn.out
                ));
            }
            Ok(VcpuExit::Intr) => p.vcpu.set_kvm_immediate_exit(0),
            Err(e) if e.errno() == libc::EINTR => p.vcpu.set_kvm_immediate_exit(0),
            Ok(VcpuExit::Shutdown) => {
                let regs = p.vcpu.get_regs().ok();
                break Err(anyhow::anyhow!("guest triple-fault / shutdown: regs={regs:?}"));
            }
            Ok(other) => break Err(anyhow::anyhow!("unexpected VcpuExit in async step: {other:?}")),
            Err(e) => break Err(anyhow::anyhow!("vcpu.run() failed: {e}")),
        }
    };
    turn.vcpu_micros += t0.elapsed().as_micros() as u64;
    let mut outcome = outcome?;
    match &mut outcome {
        VmAsyncStep::CompletedRequest(rep) => rep.kvm_run_micros = turn.vcpu_micros,
        VmAsyncStep::CompletedRun { kvm_run_micros, .. } => *kvm_run_micros = turn.vcpu_micros,
        _ => {}
    }
    Ok(outcome)
}

/// Retire a completed async NVMe operation: scatter read bytes into the saved
/// Slot 3 PRPs (DMA-dirty tracked), post the CQE, and drain SQEs queued
/// behind it. Returns the next [`PendingNvmeIo`] if one of those also missed.
pub fn complete_storage(
    vm: &mut WarmVm,
    turn: &mut VmTurn,
    meta: PendingNvmeIoMeta,
    completion: PendingNvmeCompletion,
) -> Result<Option<PendingNvmeIo>> {
    let p = vm.step_parts_mut();
    let Some(nvme) = p.nvme else {
        bail!("async NVMe completion for a VM without an NVMe controller");
    };
    // SAFETY: Slot 3's live mapping; the vCPU is stopped.
    let ram = unsafe { GuestRam::slot3(p.slot3.as_mut_ptr(), p.slot3.len()) };
    nvme.complete_pending_io(meta, completion, &ram);
    let next = nvme.take_pending_io();
    if let Some(io) = &next {
        turn.stats.count_yield(io);
        turn.stats.chained_storage_yields += 1;
    }
    Ok(next)
}

/// Await every future of a [`PendingNvmeIo`] without touching the VM.
/// Multi-segment reads (scattered PRPs) are polled concurrently in one task.
pub async fn drive_pending_io(io: PendingNvmeIo) -> (PendingNvmeIoMeta, PendingNvmeCompletion) {
    let meta = PendingNvmeIoMeta {
        qid: io.qid,
        cqid: io.cqid,
        sq_head: io.sq_head,
        cid: io.cid,
    };
    let completion = match io.kind {
        PendingNvmeKind::Read {
            total_bytes,
            pending_segments,
        } => PendingNvmeCompletion::Read {
            total_bytes,
            segments: join_segments(pending_segments).await,
        },
        PendingNvmeKind::Commit {
            is_flush_cmd,
            future,
            post_spill_write,
        } => PendingNvmeCompletion::Commit {
            is_flush_cmd,
            result: future.await,
            post_spill_write,
        },
    };
    (meta, completion)
}

type ReadSegment = (u64, usize, std::io::Result<ReadCompletion>);

async fn join_segments(
    mut segs: Vec<(u64, usize, BoxStorageFuture<ReadCompletion>)>,
) -> Vec<ReadSegment> {
    if segs.len() == 1 {
        let (gpa, len, fut) = segs.pop().unwrap();
        return vec![(gpa, len, fut.await)];
    }
    enum Slot {
        Waiting(BoxStorageFuture<ReadCompletion>),
        Done(std::io::Result<ReadCompletion>),
    }
    let mut slots: Vec<(u64, usize, Slot)> = segs
        .into_iter()
        .map(|(gpa, len, fut)| (gpa, len, Slot::Waiting(fut)))
        .collect();
    let mut waiting = slots.len();
    poll_fn(|cx| {
        for (_, _, slot) in slots.iter_mut() {
            if let Slot::Waiting(fut) = slot
                && let Poll::Ready(r) = fut.as_mut().poll(cx)
            {
                *slot = Slot::Done(r);
                waiting -= 1;
            }
        }
        if waiting == 0 { Poll::Ready(()) } else { Poll::Pending }
    })
    .await;
    slots
        .into_iter()
        .map(|(gpa, len, slot)| match slot {
            Slot::Done(r) => (gpa, len, r),
            Slot::Waiting(_) => unreachable!("all segments completed"),
        })
        .collect()
}

/// Decode the outbound `fetch()` descriptor a guest passed to `HC_YIELD_ASYNC`
/// (`None` for cooperative yields without a fetch descriptor).
pub fn outbound_fetch_at_yield(vm: &mut WarmVm, arg: u32) -> Result<Option<OutboundFetchRequest>> {
    let p = vm.step_parts_mut();
    extract_async_fetch_from_slot3(arg, p.slot3.as_slice())
}

/// Stage a `fetch()` response (`None` = `NetworkError`) before the next [`step`].
pub fn resume_after_fetch(
    vm: &mut WarmVm,
    fetch_id: u64,
    reply: Option<&FetchResponseSpec>,
) -> Result<()> {
    stage_async_fetch_response(vm, fetch_id, reply)
}

/// Decode the `HC_YIELD_ASYNC` descriptor at `arg` (legacy fetch, batch, or
/// cooperative) and count it in `turn`.
pub fn async_yield_at(vm: &mut WarmVm, turn: &mut VmTurn, arg: u32) -> Result<AsyncYieldRequest> {
    let p = vm.step_parts_mut();
    let req = decode_async_yield_from_slot3(arg, p.slot3.as_slice())?;
    if let AsyncYieldRequest::Batch(b) = &req {
        turn.stats.async_batch_yields += 1;
        turn.stats.batched_fetches += b.fetches.len() as u32;
        if b.timer_only() {
            turn.stats.async_timer_yields += 1;
        }
    }
    Ok(req)
}

/// Report of a blocking turn ([`run_to_completion_blocking`] / [`serve_request_blocking`]).
#[derive(Debug)]
pub struct BlockingTurnReport {
    pub output: TurnOutput,
    pub stats: TurnStats,
    pub exits: u32,
    pub vcpu_run_micros: u64,
    pub total_micros: u64,
}

/// Drive `turn` to completion on the calling thread: cold storage blocks on
/// its future, `"FTCH"` / `"AYLD"` yields are served by `host` (parallel
/// fetches, timer sleeps) and guest timer waits park at `HC_YIELD_ASYNC`.
pub fn run_turn_blocking(vm: &mut WarmVm, mut turn: VmTurn, host: &mut BlockingAsyncHost) -> Result<BlockingTurnReport> {
    let t0 = Instant::now();
    vm.step_parts_mut().host_caps.set_async_timer_yield(true);
    let res = (|| -> Result<TurnOutput> {
        loop {
            match step(vm, &mut turn)? {
                VmAsyncStep::YieldedStorage(io) => {
                    let mut next = Some(io);
                    while let Some(io) = next.take() {
                        let (meta, completion) = crate::nvme_backend::block_on_future(Box::pin(drive_pending_io(io)));
                        next = complete_storage(vm, &mut turn, meta, completion)?;
                    }
                }
                VmAsyncStep::YieldedAsyncFetch { arg } => match async_yield_at(vm, &mut turn, arg)? {
                    AsyncYieldRequest::Fetch(req) => {
                        let written = host.serve_fetch(vm.step_parts_mut().slot2.as_mut_slice(), req)?;
                        vm.step_parts_mut().host_caps.record_host_resp_written(written);
                    }
                    AsyncYieldRequest::Batch(req) => {
                        let written = host.serve_batch(vm.step_parts_mut().slot2.as_mut_slice(), req)?;
                        vm.step_parts_mut().host_caps.record_host_resp_written(written);
                    }
                    AsyncYieldRequest::Cooperative => {}
                },
                done => return Ok(finish_step(done)),
            }
        }
    })();
    vm.step_parts_mut().host_caps.set_async_timer_yield(false);
    let output = res?;
    Ok(BlockingTurnReport {
        output,
        stats: turn.stats,
        exits: turn.exits,
        vcpu_run_micros: turn.vcpu_micros,
        total_micros: t0.elapsed().as_micros() as u64,
    })
}

/// Blocking one-shot run with batched async `fetch()` + timers ([`run_turn_blocking`]).
pub fn run_to_completion_blocking(
    vm: &mut WarmVm,
    req: &RunRequest<'_>,
    host: &mut BlockingAsyncHost,
) -> Result<BlockingTurnReport> {
    let turn = begin_run(vm, req)?;
    run_turn_blocking(vm, turn, host)
}

/// Blocking request-loop turn with batched async `fetch()` + timers ([`run_turn_blocking`]).
pub fn serve_request_blocking(
    vm: &mut WarmVm,
    ingress: &[u8],
    host: &mut BlockingAsyncHost,
) -> Result<BlockingTurnReport> {
    let turn = begin_request(vm, ingress)?;
    run_turn_blocking(vm, turn, host)
}

/// Boxed future produced by an [`AsyncFetchHandler`].
pub type BoxFetchFuture = Pin<Box<dyn Future<Output = Option<FetchResponseSpec>> + Send + 'static>>;

/// Host implementation of guest outbound `fetch()` for async schedulers: a
/// turn that does both cold NVMe I/O and `fetch()` parks on both through the
/// same scheduler. Returning `None` delivers a `NetworkError`.
pub trait AsyncFetchHandler: Send + Sync + 'static {
    fn fetch(&self, request: OutboundFetchRequest) -> BoxFetchFuture;
}

/// [`AsyncFetchHandler`] from an async closure:
/// `Arc::new(FnFetchHandler(|req| async move { Some(FetchResponseSpec::ok_json("{}")) }))`.
pub struct FnFetchHandler<F>(pub F);

impl<F, Fut> AsyncFetchHandler for FnFetchHandler<F>
where
    F: Fn(OutboundFetchRequest) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Option<FetchResponseSpec>> + Send + 'static,
{
    fn fetch(&self, request: OutboundFetchRequest) -> BoxFetchFuture {
        Box::pin((self.0)(request))
    }
}

/// Finished one-shot run (the [`VmAsyncStep::CompletedRun`] fields).
#[derive(Debug, Clone)]
pub struct AsyncRunReport {
    pub status: u32,
    pub result_bits: u64,
    pub console: String,
    pub kvm_run_micros: u64,
    pub exits: u32,
}

/// Final output of an async turn.
#[derive(Debug)]
pub enum TurnOutput {
    Request(RequestReport),
    Run(AsyncRunReport),
}

impl TurnOutput {
    /// Response text (request turns) or console (runs).
    pub fn text(&self) -> &str {
        match self {
            Self::Request(r) => &r.response,
            Self::Run(r) => &r.console,
        }
    }
}

/// Telemetry for one async turn.
#[derive(Debug)]
pub struct AsyncTurnReport {
    pub output: TurnOutput,
    pub stats: TurnStats,
    pub exits: u32,
    /// Time inside `KVM_RUN` segments (+ inline hot storage service).
    pub vcpu_run_micros: u64,
    /// Time parked on async storage / fetch futures (no thread held).
    pub storage_wait_micros: u64,
    /// Submission to first vCPU segment (pool only; 0 for [`AsyncWarmVm`]).
    pub queue_wait_micros: u64,
    /// Submission to completion.
    pub total_micros: u64,
}

fn finish_step(step: VmAsyncStep) -> TurnOutput {
    match step {
        VmAsyncStep::CompletedRequest(r) => TurnOutput::Request(r),
        VmAsyncStep::CompletedRun {
            status,
            result_bits,
            console,
            kvm_run_micros,
            exits,
        } => TurnOutput::Run(AsyncRunReport {
            status,
            result_bits,
            console,
            kvm_run_micros,
            exits,
        }),
        VmAsyncStep::YieldedStorage(_) | VmAsyncStep::YieldedAsyncFetch { .. } => {
            unreachable!("finish_step on a yielded step")
        }
    }
}

#[cfg(feature = "async-storage")]
/// What to do at the start of the next CPU segment.
enum Resume {
    Continue,
    Storage(PendingNvmeIoMeta, PendingNvmeCompletion),
    Fetch {
        fetch_id: u64,
        reply: Option<FetchResponseSpec>,
    },
    /// Stage an `"ARSP"` batch from the turn's [`AsyncFetchSet`].
    Batch {
        token: u32,
        elapsed_ns: u64,
        timer_only: bool,
    },
}

#[cfg(feature = "async-storage")]
/// Outcome of one CPU segment.
enum Segment {
    Done(TurnOutput),
    Storage(PendingNvmeIo),
    Fetch(OutboundFetchRequest),
    Batch(AsyncBatchRequest),
}

#[cfg(feature = "async-storage")]
/// Apply `resume`, then step until the turn finishes or must wait. Cooperative
/// yields without a fetch descriptor resume inline (no hop). Guest timer
/// waits park at `HC_YIELD_ASYNC` while this driver owns the VM.
fn run_segment(
    vm: &mut WarmVm,
    turn: &mut VmTurn,
    resume: Resume,
    fetches: &mut Option<Box<AsyncFetchSet>>,
) -> Result<Segment> {
    vm.step_parts_mut().host_caps.set_async_timer_yield(true);
    match resume {
        Resume::Continue => {}
        Resume::Storage(meta, completion) => {
            if let Some(next) = complete_storage(vm, turn, meta, completion)? {
                return Ok(Segment::Storage(next));
            }
        }
        Resume::Fetch { fetch_id, reply } => resume_after_fetch(vm, fetch_id, reply.as_ref())?,
        Resume::Batch {
            token,
            elapsed_ns,
            timer_only,
        } => {
            let set = fetches.get_or_insert_with(Default::default);
            set.stage(vm, token, elapsed_ns, timer_only)?;
        }
    }
    loop {
        match step(vm, turn)? {
            VmAsyncStep::YieldedStorage(io) => return Ok(Segment::Storage(io)),
            VmAsyncStep::YieldedAsyncFetch { arg } => match async_yield_at(vm, turn, arg)? {
                AsyncYieldRequest::Fetch(req) => return Ok(Segment::Fetch(req)),
                AsyncYieldRequest::Batch(req) => return Ok(Segment::Batch(req)),
                AsyncYieldRequest::Cooperative => {}
            },
            done => return Ok(Segment::Done(finish_step(done))),
        }
    }
}

#[cfg(feature = "async-storage")]
/// Host side of one turn's batched `fetch()`es on tokio: requests run as
/// tasks on the I/O runtime (progressing even while the VM runs), completed
/// replies queue here until a batch yield collects them. Dropped (aborting
/// stragglers) with the turn.
#[derive(Default)]
struct AsyncFetchSet {
    ready: std::collections::VecDeque<crate::host_capabilities::AsyncFetchReply>,
    inflight: tokio::task::JoinSet<Option<FetchResponseSpec>>,
    ids: std::collections::HashMap<tokio::task::Id, u64>,
}

#[cfg(feature = "async-storage")]
impl AsyncFetchSet {
    fn collect(
        &mut self,
        r: std::result::Result<(tokio::task::Id, Option<FetchResponseSpec>), tokio::task::JoinError>,
    ) {
        let (id, reply) = match r {
            Ok((id, reply)) => (id, reply),
            Err(e) => (e.id(), None),
        };
        if let Some(fetch_id) = self.ids.remove(&id) {
            self.ready.push_back((fetch_id, reply));
        }
    }

    /// Start `req`'s fetches and wait per the batch protocol: a timer-only
    /// yield sleeps `sleep_ns`; otherwise wake on the first completion (plus a
    /// short coalescing grace for siblings) or at `sleep_ns`, whichever is
    /// first. Must run inside the tokio runtime. Returns the wait in ns.
    async fn serve(&mut self, handler: Option<&std::sync::Arc<dyn AsyncFetchHandler>>, req: AsyncBatchRequest) -> u64 {
        use crate::host_capabilities::{MAX_OUTSTANDING_FETCHES, coalesce_grace};
        use std::time::Duration;
        let start = Instant::now();
        let timer_only = req.timer_only();
        for f in req.fetches {
            let fetch_id = f.fetch_id;
            match handler {
                Some(h) if self.inflight.len() < MAX_OUTSTANDING_FETCHES => {
                    let task = self.inflight.spawn(h.fetch(f));
                    self.ids.insert(task.id(), fetch_id);
                }
                _ => self.ready.push_back((fetch_id, None)),
            }
        }
        let has_deadline = req.sleep_ns > 0;
        let sleep = tokio::time::sleep(Duration::from_nanos(req.sleep_ns));
        tokio::pin!(sleep);
        if timer_only {
            if has_deadline {
                sleep.await;
            }
            return start.elapsed().as_nanos() as u64;
        }
        while let Some(r) = self.inflight.try_join_next_with_id() {
            self.collect(r);
        }
        while self.ready.is_empty() && !self.inflight.is_empty() {
            tokio::select! {
                r = self.inflight.join_next_with_id() => match r {
                    Some(r) => self.collect(r),
                    None => break,
                },
                _ = &mut sleep, if has_deadline => break,
            }
        }
        if !self.ready.is_empty() && !self.inflight.is_empty() {
            let grace = tokio::time::sleep(coalesce_grace(start.elapsed()));
            tokio::pin!(grace);
            loop {
                tokio::select! {
                    r = self.inflight.join_next_with_id() => match r {
                        Some(r) => self.collect(r),
                        None => break,
                    },
                    _ = &mut grace => break,
                    _ = &mut sleep, if has_deadline => break,
                }
            }
        }
        start.elapsed().as_nanos() as u64
    }

    /// Stage the `"ARSP"` reply (timer-only yields deliver nothing: queued
    /// replies wait for the guest's next fetch yield).
    fn stage(&mut self, vm: &mut WarmVm, token: u32, elapsed_ns: u64, timer_only: bool) -> Result<()> {
        use crate::host_capabilities::stage_async_batch_response;
        if timer_only {
            return stage_async_batch_response(vm, token, elapsed_ns, &mut Default::default(), 1);
        }
        stage_async_batch_response(vm, token, elapsed_ns, &mut self.ready, self.inflight.len())
    }
}

#[cfg(feature = "async-storage")]
/// Serve one batch off the vCPU thread; returns the [`Resume`] to stage.
async fn serve_batch(
    set: &mut Option<Box<AsyncFetchSet>>,
    handler: Option<&std::sync::Arc<dyn AsyncFetchHandler>>,
    req: AsyncBatchRequest,
) -> Resume {
    let token = req.token;
    let timer_only = req.timer_only();
    let set = set.get_or_insert_with(Default::default);
    let elapsed_ns = set.serve(handler, req).await;
    Resume::Batch {
        token,
        elapsed_ns,
        timer_only,
    }
}

#[cfg(feature = "async-storage")]
pub use tokio_pool::*;

#[cfg(feature = "async-storage")]
mod tokio_pool {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
    use std::sync::{Arc, Condvar, Mutex, RwLock};
    use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};

    // -----------------------------------------------------------------------
    // Layer 1: single VM, async methods
    // -----------------------------------------------------------------------

    /// A [`WarmVm`] driven from async code. Each CPU segment (vCPU execution
    /// plus inline hot storage) runs on tokio's blocking pool; cold storage
    /// and `fetch()` waits are `.await`s that hold no thread.
    ///
    /// Dropping a turn future mid-flight drops the VM (it may be inside a
    /// `spawn_blocking` segment or parked mid-command); later calls fail.
    pub struct AsyncWarmVm {
        vm: Option<Box<WarmVm>>,
        fetch: Option<Arc<dyn AsyncFetchHandler>>,
    }

    impl AsyncWarmVm {
        pub fn new(vm: WarmVm) -> Self {
            Self {
                vm: Some(Box::new(vm)),
                fetch: None,
            }
        }

        pub fn with_fetch_handler(mut self, handler: Arc<dyn AsyncFetchHandler>) -> Self {
            self.fetch = Some(handler);
            self
        }

        /// The VM between turns (`None` after a cancelled turn).
        pub fn vm_mut(&mut self) -> Option<&mut WarmVm> {
            self.vm.as_deref_mut()
        }

        pub fn into_inner(self) -> Option<WarmVm> {
            self.vm.map(|b| *b)
        }

        /// Async [`WarmVm::serve_request`].
        pub async fn serve_request_async(&mut self, ingress: &[u8]) -> Result<AsyncTurnReport> {
            let Some(vm) = self.vm.as_deref_mut() else {
                bail!("AsyncWarmVm lost its VM to a cancelled turn");
            };
            let turn = begin_request(vm, ingress)?;
            self.drive(turn).await
        }

        /// Async [`WarmVm::run_to_completion`].
        pub async fn run_to_completion_async(&mut self, req: &RunRequest<'_>) -> Result<AsyncTurnReport> {
            let Some(vm) = self.vm.as_deref_mut() else {
                bail!("AsyncWarmVm lost its VM to a cancelled turn");
            };
            let turn = begin_run(vm, req)?;
            self.drive(turn).await
        }

        async fn drive(&mut self, mut turn: VmTurn) -> Result<AsyncTurnReport> {
            let t0 = Instant::now();
            let mut vm = self.vm.take().expect("checked by caller");
            let mut resume = Resume::Continue;
            let mut wait_micros = 0u64;
            let mut fetches: Option<Box<AsyncFetchSet>> = None;
            loop {
                let (back_vm, back_turn, back_fetches, seg) = tokio::task::spawn_blocking(move || {
                    let seg = run_segment(&mut vm, &mut turn, resume, &mut fetches);
                    if !matches!(seg, Ok(Segment::Fetch(_) | Segment::Batch(_) | Segment::Storage(_))) {
                        vm.step_parts_mut().host_caps.set_async_timer_yield(false);
                    }
                    (vm, turn, fetches, seg)
                })
                .await
                .map_err(|e| anyhow::anyhow!("vCPU segment task failed: {e}"))?;
                vm = back_vm;
                turn = back_turn;
                fetches = back_fetches;
                let seg = match seg {
                    Ok(seg) => seg,
                    Err(e) => {
                        self.vm = Some(vm);
                        return Err(e);
                    }
                };
                let t_wait = Instant::now();
                resume = match seg {
                    Segment::Done(output) => {
                        self.vm = Some(vm);
                        return Ok(AsyncTurnReport {
                            output,
                            stats: turn.stats,
                            exits: turn.exits,
                            vcpu_run_micros: turn.vcpu_micros,
                            storage_wait_micros: wait_micros,
                            queue_wait_micros: 0,
                            total_micros: t0.elapsed().as_micros() as u64,
                        });
                    }
                    Segment::Storage(io) => {
                        let (meta, completion) = drive_pending_io(io).await;
                        Resume::Storage(meta, completion)
                    }
                    Segment::Fetch(req) => {
                        let fetch_id = req.fetch_id;
                        let reply = match &self.fetch {
                            Some(h) => h.fetch(req).await,
                            None => None,
                        };
                        Resume::Fetch { fetch_id, reply }
                    }
                    Segment::Batch(req) => serve_batch(&mut fetches, self.fetch.as_ref(), req).await,
                };
                wait_micros += t_wait.elapsed().as_micros() as u64;
            }
        }
    }

    // -----------------------------------------------------------------------
    // Layer 2: multi-tenant bounded worker pool
    // -----------------------------------------------------------------------

    /// Tenant handle returned by [`AsyncVmScheduler::add_tenant`].
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct TenantId(pub usize);

    /// Owned one-shot run request (the `'static` subset of [`RunRequest`]).
    #[derive(Clone, Debug)]
    pub struct PoolRunRequest {
        pub export_name: String,
        pub call_kind: u32,
        pub args_f64: [f64; 4],
        pub repeat_calls: u32,
        pub gc_heap_initial_bytes: u64,
        pub wasi: Option<crate::wasi_host::WasiConfig>,
    }

    impl Default for PoolRunRequest {
        fn default() -> Self {
            let d = RunRequest::default();
            Self {
                export_name: d.export_name.to_owned(),
                call_kind: d.call_kind,
                args_f64: d.args_f64,
                repeat_calls: d.repeat_calls,
                gc_heap_initial_bytes: d.gc_heap_initial_bytes,
                wasi: None,
            }
        }
    }

    /// Work submitted to a tenant.
    pub enum TurnInput {
        /// Request-loop turn (`HC_HTTP_RESPONSE`).
        Request(Vec<u8>),
        /// One-shot run to `HC_DONE` (on an `L0`-restored or reset VM).
        Run(PoolRunRequest),
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum SubmitError {
        UnknownTenant,
        /// [`AsyncPoolConfig::max_in_flight`] turns are already admitted.
        Full,
        ShutDown,
    }

    impl std::fmt::Display for SubmitError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(match self {
                Self::UnknownTenant => "unknown tenant",
                Self::Full => "async VM pool admission queue is full",
                Self::ShutDown => "async VM pool is shut down",
            })
        }
    }

    impl std::error::Error for SubmitError {}

    #[derive(Clone)]
    pub struct AsyncPoolConfig {
        /// `K` vCPU worker threads.
        pub workers: usize,
        /// Bound on admitted turns (queued + running + parked on storage).
        /// Excess `submit`s wait; `try_submit` fails with [`SubmitError::Full`].
        pub max_in_flight: usize,
        /// Optional CPU per worker (`sched_setaffinity`), cycled.
        pub pin_cpus: Option<Vec<usize>>,
        pub fetch_handler: Option<Arc<dyn AsyncFetchHandler>>,
    }

    impl Default for AsyncPoolConfig {
        fn default() -> Self {
            let workers = std::thread::available_parallelism().map_or(2, |n| n.get());
            Self {
                workers,
                max_in_flight: workers * 256,
                pin_cpus: None,
                fetch_handler: None,
            }
        }
    }

    /// Snapshot of pool counters (since creation or [`AsyncVmScheduler::reset_stats`]).
    #[derive(Clone, Copy, Debug, Default)]
    pub struct AsyncPoolStats {
        pub workers: usize,
        pub requests_completed: u64,
        pub runs_completed: u64,
        pub turns_failed: u64,
        pub sync_storage_exits: u64,
        pub async_storage_yields: u64,
        pub async_read_yields: u64,
        pub async_commit_yields: u64,
        pub chained_storage_yields: u64,
        pub async_fetch_yields: u64,
        /// `"AYLD"` batch yields (fetches and/or timer), counted when parked.
        pub async_batch_yields: u64,
        /// Timer-only batch yields (`setTimeout`, WASI `poll`).
        pub async_timer_yields: u64,
        /// Requests carried by batch yields.
        pub batched_fetches: u64,
        pub total_vcpu_run_micros: u64,
        pub total_storage_wait_micros: u64,
        pub total_queue_wait_micros: u64,
        pub worker_busy_micros: u64,
        pub elapsed_micros: u64,
        /// `worker_busy_micros / (workers * elapsed_micros)`.
        pub worker_utilization: f64,
        /// Highest ready-queue depth (new + resumed turns) observed.
        pub max_ready_depth: u64,
    }

    #[derive(Default)]
    struct Counters {
        requests_completed: AtomicU64,
        runs_completed: AtomicU64,
        turns_failed: AtomicU64,
        sync_storage_exits: AtomicU64,
        async_storage_yields: AtomicU64,
        async_read_yields: AtomicU64,
        async_commit_yields: AtomicU64,
        chained_storage_yields: AtomicU64,
        async_fetch_yields: AtomicU64,
        async_batch_yields: AtomicU64,
        async_timer_yields: AtomicU64,
        batched_fetches: AtomicU64,
        vcpu_run_micros: AtomicU64,
        storage_wait_micros: AtomicU64,
        queue_wait_micros: AtomicU64,
        worker_busy_micros: AtomicU64,
        max_ready_depth: AtomicU64,
    }

    struct Job {
        reply: oneshot::Sender<Result<AsyncTurnReport>>,
        _permit: OwnedSemaphorePermit,
        submitted: Instant,
    }

    struct Task {
        tenant: usize,
        vm: Box<WarmVm>,
        /// `None` until the first segment stages the input.
        turn: Option<VmTurn>,
        input: Option<TurnInput>,
        resume: Resume,
        /// Batched `fetch()`es of this turn (allocated on the first batch).
        fetches: Option<Box<AsyncFetchSet>>,
        job: Job,
        queue_wait_micros: u64,
        wait_micros: u64,
    }

    struct TenantSlot {
        /// `Some` while idle; owned by a [`Task`] while a turn is in flight.
        vm: Option<Box<WarmVm>>,
        /// Turns waiting for this tenant's in-flight turn (bounded by admission).
        backlog: VecDeque<(TurnInput, Job)>,
        removed: bool,
    }

    #[derive(Default)]
    struct ReadyQueues {
        /// Turns resuming after storage/fetch: their guests hold an
        /// outstanding NVMe command or response; run them first.
        resumed: VecDeque<Task>,
        fresh: VecDeque<Task>,
    }

    struct Shared {
        io: tokio::runtime::Handle,
        ready: Mutex<ReadyQueues>,
        ready_cv: Condvar,
        shutdown: AtomicBool,
        tenants: RwLock<Vec<Arc<Mutex<TenantSlot>>>>,
        admission: Arc<Semaphore>,
        max_in_flight: usize,
        fetch: Option<Arc<dyn AsyncFetchHandler>>,
        counters: Counters,
        stats_epoch: Mutex<Instant>,
        workers: usize,
    }

    /// `K` vCPU worker threads multiplexing `M` tenant [`WarmVm`]s; cold
    /// storage I/O and `fetch()` waits run on a tokio runtime while the VM is
    /// parked (no OS thread held). Turns of one tenant run in submission order.
    pub struct AsyncVmScheduler {
        shared: Arc<Shared>,
        threads: Vec<std::thread::JoinHandle<()>>,
    }

    /// Alias for [`AsyncVmScheduler`].
    pub type MultiTenantAsyncPool = AsyncVmScheduler;

    impl AsyncVmScheduler {
        /// Start `config.workers` vCPU threads; storage futures are spawned on `io`.
        pub fn new(config: AsyncPoolConfig, io: tokio::runtime::Handle) -> Result<Self> {
            ensure!(config.workers > 0, "AsyncVmScheduler needs at least one worker");
            ensure!(config.max_in_flight > 0, "max_in_flight must be > 0");
            let shared = Arc::new(Shared {
                io,
                ready: Mutex::new(ReadyQueues::default()),
                ready_cv: Condvar::new(),
                shutdown: AtomicBool::new(false),
                tenants: RwLock::new(Vec::new()),
                admission: Arc::new(Semaphore::new(config.max_in_flight)),
                max_in_flight: config.max_in_flight,
                fetch: config.fetch_handler.clone(),
                counters: Counters::default(),
                stats_epoch: Mutex::new(Instant::now()),
                workers: config.workers,
            });
            let mut threads = Vec::with_capacity(config.workers);
            for idx in 0..config.workers {
                let shared = shared.clone();
                let cpu = config.pin_cpus.as_ref().filter(|c| !c.is_empty()).map(|c| c[idx % c.len()]);
                threads.push(
                    std::thread::Builder::new()
                        .name(format!("vcpu-worker-{idx}"))
                        .spawn(move || {
                            if let Some(cpu) = cpu {
                                pin_current_thread(cpu);
                            }
                            shared.worker_loop();
                        })?,
                );
            }
            Ok(Self { shared, threads })
        }

        /// Register an idle VM (parked at `HC_READY_FOR_REQUEST` for request
        /// turns, or `L0`-restored for runs).
        pub fn add_tenant(&self, vm: WarmVm) -> TenantId {
            let mut tenants = self.shared.tenants.write().unwrap();
            tenants.push(Arc::new(Mutex::new(TenantSlot {
                vm: Some(Box::new(vm)),
                backlog: VecDeque::new(),
                removed: false,
            })));
            TenantId(tenants.len() - 1)
        }

        pub fn tenant_count(&self) -> usize {
            self.shared.tenants.read().unwrap().len()
        }

        /// Run `f` on an idle tenant VM (reset, hot-swap, inspection).
        /// `None` if a turn is in flight or the tenant is unknown/removed.
        pub fn with_idle_vm<R>(&self, tenant: TenantId, f: impl FnOnce(&mut WarmVm) -> R) -> Option<R> {
            let slot = self.shared.slot(tenant.0)?;
            let mut s = slot.lock().unwrap();
            if !s.backlog.is_empty() {
                return None;
            }
            s.vm.as_deref_mut().map(f)
        }

        /// Take an idle tenant's VM out of the pool (later submits fail).
        pub fn remove_tenant(&self, tenant: TenantId) -> Option<WarmVm> {
            let slot = self.shared.slot(tenant.0)?;
            let mut s = slot.lock().unwrap();
            if !s.backlog.is_empty() {
                return None;
            }
            let vm = s.vm.take()?;
            s.removed = true;
            Some(*vm)
        }

        /// Submit a turn, waiting for admission when `max_in_flight` turns are
        /// outstanding, and await its report.
        pub async fn submit(&self, tenant: TenantId, input: TurnInput) -> Result<AsyncTurnReport> {
            let permit = self
                .shared
                .admission
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| SubmitError::ShutDown)?;
            let rx = self.shared.enqueue(tenant.0, input, permit)?;
            rx.await.map_err(|_| anyhow::anyhow!(SubmitError::ShutDown))?
        }

        /// Submit without waiting for admission.
        pub fn try_submit(
            &self,
            tenant: TenantId,
            input: TurnInput,
        ) -> std::result::Result<oneshot::Receiver<Result<AsyncTurnReport>>, SubmitError> {
            let permit = self.shared.admission.clone().try_acquire_owned().map_err(|e| match e {
                tokio::sync::TryAcquireError::NoPermits => SubmitError::Full,
                tokio::sync::TryAcquireError::Closed => SubmitError::ShutDown,
            })?;
            self.shared.enqueue(tenant.0, input, permit)
        }

        pub async fn serve_request(&self, tenant: TenantId, ingress: impl Into<Vec<u8>>) -> Result<AsyncTurnReport> {
            self.submit(tenant, TurnInput::Request(ingress.into())).await
        }

        pub async fn run_to_completion(&self, tenant: TenantId, req: PoolRunRequest) -> Result<AsyncTurnReport> {
            self.submit(tenant, TurnInput::Run(req)).await
        }

        /// Turns admitted and not yet completed.
        pub fn in_flight(&self) -> usize {
            self.shared.max_in_flight - self.shared.admission.available_permits()
        }

        pub fn stats(&self) -> AsyncPoolStats {
            let c = &self.shared.counters;
            let elapsed = self.shared.stats_epoch.lock().unwrap().elapsed().as_micros() as u64;
            let busy = c.worker_busy_micros.load(Relaxed);
            let workers = self.shared.workers;
            AsyncPoolStats {
                workers,
                requests_completed: c.requests_completed.load(Relaxed),
                runs_completed: c.runs_completed.load(Relaxed),
                turns_failed: c.turns_failed.load(Relaxed),
                sync_storage_exits: c.sync_storage_exits.load(Relaxed),
                async_storage_yields: c.async_storage_yields.load(Relaxed),
                async_read_yields: c.async_read_yields.load(Relaxed),
                async_commit_yields: c.async_commit_yields.load(Relaxed),
                chained_storage_yields: c.chained_storage_yields.load(Relaxed),
                async_fetch_yields: c.async_fetch_yields.load(Relaxed),
                async_batch_yields: c.async_batch_yields.load(Relaxed),
                async_timer_yields: c.async_timer_yields.load(Relaxed),
                batched_fetches: c.batched_fetches.load(Relaxed),
                total_vcpu_run_micros: c.vcpu_run_micros.load(Relaxed),
                total_storage_wait_micros: c.storage_wait_micros.load(Relaxed),
                total_queue_wait_micros: c.queue_wait_micros.load(Relaxed),
                worker_busy_micros: busy,
                elapsed_micros: elapsed,
                worker_utilization: if elapsed == 0 {
                    0.0
                } else {
                    busy as f64 / (workers as f64 * elapsed as f64)
                },
                max_ready_depth: c.max_ready_depth.load(Relaxed),
            }
        }

        /// Zero all counters and restart the utilization window.
        pub fn reset_stats(&self) {
            let c = &self.shared.counters;
            for a in [
                &c.requests_completed,
                &c.runs_completed,
                &c.turns_failed,
                &c.sync_storage_exits,
                &c.async_storage_yields,
                &c.async_read_yields,
                &c.async_commit_yields,
                &c.chained_storage_yields,
                &c.async_fetch_yields,
                &c.async_batch_yields,
                &c.async_timer_yields,
                &c.batched_fetches,
                &c.vcpu_run_micros,
                &c.storage_wait_micros,
                &c.queue_wait_micros,
                &c.worker_busy_micros,
                &c.max_ready_depth,
            ] {
                a.store(0, Relaxed);
            }
            *self.shared.stats_epoch.lock().unwrap() = Instant::now();
        }
    }

    impl Drop for AsyncVmScheduler {
        fn drop(&mut self) {
            self.shared.shutdown.store(true, Relaxed);
            self.shared.admission.close();
            {
                // Pair with the workers' condvar wait.
                let _q = self.shared.ready.lock().unwrap();
                self.shared.ready_cv.notify_all();
            }
            for t in self.threads.drain(..) {
                let _ = t.join();
            }
            // Queued tasks drop their VMs and reply senders (callers see ShutDown).
            let mut q = self.shared.ready.lock().unwrap();
            q.resumed.clear();
            q.fresh.clear();
        }
    }

    fn pin_current_thread(cpu: usize) {
        // SAFETY: plain `sched_setaffinity` on the calling thread.
        unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            libc::CPU_SET(cpu, &mut set);
            let _ = libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set);
        }
    }

    impl Shared {
        fn slot(&self, idx: usize) -> Option<Arc<Mutex<TenantSlot>>> {
            self.tenants.read().unwrap().get(idx).cloned()
        }

        fn enqueue(
            &self,
            tenant: usize,
            input: TurnInput,
            permit: OwnedSemaphorePermit,
        ) -> std::result::Result<oneshot::Receiver<Result<AsyncTurnReport>>, SubmitError> {
            if self.shutdown.load(Relaxed) {
                return Err(SubmitError::ShutDown);
            }
            let slot = self.slot(tenant).ok_or(SubmitError::UnknownTenant)?;
            let (tx, rx) = oneshot::channel();
            let job = Job {
                reply: tx,
                _permit: permit,
                submitted: Instant::now(),
            };
            let mut s = slot.lock().unwrap();
            if s.removed {
                return Err(SubmitError::UnknownTenant);
            }
            match s.vm.take() {
                Some(vm) => {
                    drop(s);
                    self.push(Task::new(tenant, vm, input, job), false);
                }
                // A turn is in flight: it hands the VM to this job when done.
                None => s.backlog.push_back((input, job)),
            }
            Ok(rx)
        }

        fn push(&self, task: Task, resumed: bool) {
            if self.shutdown.load(Relaxed) {
                return; // Dropping the task drops its reply sender.
            }
            let mut q = self.ready.lock().unwrap();
            if resumed {
                q.resumed.push_back(task);
            } else {
                q.fresh.push_back(task);
            }
            let depth = (q.resumed.len() + q.fresh.len()) as u64;
            drop(q);
            self.counters.max_ready_depth.fetch_max(depth, Relaxed);
            self.ready_cv.notify_one();
        }

        fn worker_loop(self: Arc<Self>) {
            loop {
                let task = {
                    let mut q = self.ready.lock().unwrap();
                    loop {
                        if self.shutdown.load(Relaxed) {
                            return;
                        }
                        if let Some(t) = q.resumed.pop_front().or_else(|| q.fresh.pop_front()) {
                            break t;
                        }
                        q = self.ready_cv.wait(q).unwrap();
                    }
                };
                let t0 = Instant::now();
                self.run_task(task);
                self.counters
                    .worker_busy_micros
                    .fetch_add(t0.elapsed().as_micros() as u64, Relaxed);
            }
        }

        fn run_task(self: &Arc<Self>, mut task: Task) {
            let seg = (|| -> Result<Segment> {
                if task.turn.is_none() {
                    let Some(input) = task.input.take() else {
                        bail!("async task without turn or input");
                    };
                    task.queue_wait_micros = task.job.submitted.elapsed().as_micros() as u64;
                    let turn = match &input {
                        TurnInput::Request(ingress) => begin_request(&mut task.vm, ingress)?,
                        TurnInput::Run(r) => {
                            let req = RunRequest {
                                export_name: r.export_name.as_str(),
                                call_kind: r.call_kind,
                                args_f64: r.args_f64,
                                repeat_calls: r.repeat_calls,
                                gc_heap_initial_bytes: r.gc_heap_initial_bytes,
                                wasi: r.wasi.as_ref(),
                                ..Default::default()
                            };
                            begin_run(&mut task.vm, &req)?
                        }
                    };
                    task.turn = Some(turn);
                }
                let turn = task.turn.as_mut().expect("staged above");
                let resume = std::mem::replace(&mut task.resume, Resume::Continue);
                run_segment(&mut task.vm, turn, resume, &mut task.fetches)
            })();
            match seg {
                Ok(Segment::Done(output)) => self.finish(task, Ok(output)),
                Err(e) => self.finish(task, Err(e)),
                Ok(Segment::Storage(io)) => {
                    // Counted live (not at turn end) so `stats()` shows parked turns.
                    let c = &self.counters;
                    c.async_storage_yields.fetch_add(1, Relaxed);
                    match io.kind {
                        PendingNvmeKind::Read { .. } => c.async_read_yields.fetch_add(1, Relaxed),
                        PendingNvmeKind::Commit { .. } => c.async_commit_yields.fetch_add(1, Relaxed),
                    };
                    let shared = self.clone();
                    let parked = Instant::now();
                    self.io.spawn(async move {
                        let (meta, completion) = drive_pending_io(io).await;
                        task.wait_micros += parked.elapsed().as_micros() as u64;
                        task.resume = Resume::Storage(meta, completion);
                        shared.push(task, true);
                    });
                }
                Ok(Segment::Batch(req)) => {
                    let c = &self.counters;
                    c.async_batch_yields.fetch_add(1, Relaxed);
                    if req.timer_only() {
                        c.async_timer_yields.fetch_add(1, Relaxed);
                    }
                    c.batched_fetches.fetch_add(req.fetches.len() as u64, Relaxed);
                    // Parked: no worker thread is held while fetches / the timer run.
                    let shared = self.clone();
                    let parked = Instant::now();
                    let handler = self.fetch.clone();
                    self.io.spawn(async move {
                        let mut fetches = task.fetches.take();
                        task.resume = serve_batch(&mut fetches, handler.as_ref(), req).await;
                        task.fetches = fetches;
                        task.wait_micros += parked.elapsed().as_micros() as u64;
                        shared.push(task, true);
                    });
                }
                Ok(Segment::Fetch(req)) => {
                    let shared = self.clone();
                    let parked = Instant::now();
                    let handler = self.fetch.clone();
                    self.io.spawn(async move {
                        let fetch_id = req.fetch_id;
                        let reply = match handler {
                            Some(h) => h.fetch(req).await,
                            None => None,
                        };
                        task.wait_micros += parked.elapsed().as_micros() as u64;
                        task.resume = Resume::Fetch { fetch_id, reply };
                        shared.push(task, true);
                    });
                }
            }
        }

        fn finish(&self, task: Task, output: Result<TurnOutput>) {
            let Task {
                tenant,
                mut vm,
                turn,
                job,
                queue_wait_micros,
                wait_micros,
                ..
            } = task;
            // Blocking `WarmVm` loops must see inline timer sleeps again.
            vm.step_parts_mut().host_caps.set_async_timer_yield(false);
            let c = &self.counters;
            let (stats, exits, vcpu) = turn.map_or((TurnStats::default(), 0, 0), |t| (t.stats, t.exits, t.vcpu_micros));
            c.sync_storage_exits.fetch_add(u64::from(stats.sync_storage_exits), Relaxed);
            c.chained_storage_yields.fetch_add(u64::from(stats.chained_storage_yields), Relaxed);
            c.async_fetch_yields.fetch_add(u64::from(stats.async_fetch_yields), Relaxed);
            c.vcpu_run_micros.fetch_add(vcpu, Relaxed);
            c.storage_wait_micros.fetch_add(wait_micros, Relaxed);
            c.queue_wait_micros.fetch_add(queue_wait_micros, Relaxed);
            let result = match output {
                Ok(output) => {
                    match output {
                        TurnOutput::Request(_) => c.requests_completed.fetch_add(1, Relaxed),
                        TurnOutput::Run(_) => c.runs_completed.fetch_add(1, Relaxed),
                    };
                    Ok(AsyncTurnReport {
                        output,
                        stats,
                        exits,
                        vcpu_run_micros: vcpu,
                        storage_wait_micros: wait_micros,
                        queue_wait_micros,
                        total_micros: job.submitted.elapsed().as_micros() as u64,
                    })
                }
                Err(e) => {
                    c.turns_failed.fetch_add(1, Relaxed);
                    Err(e)
                }
            };
            // Hand the VM to the tenant's next turn (or park it idle) before
            // replying, so a caller that resubmits immediately finds it ready.
            if let Some(slot) = self.slot(tenant) {
                let mut s = slot.lock().unwrap();
                if let Some((input, next)) = s.backlog.pop_front() {
                    drop(s);
                    self.push(Task::new(tenant, vm, input, next), false);
                } else {
                    s.vm = Some(vm);
                }
            }
            let Job { reply, _permit, .. } = job;
            drop(_permit);
            let _ = reply.send(result);
        }
    }

    impl Task {
        fn new(tenant: usize, vm: Box<WarmVm>, input: TurnInput, job: Job) -> Self {
            Self {
                tenant,
                vm,
                turn: None,
                input: Some(input),
                resume: Resume::Continue,
                fetches: None,
                job,
                queue_wait_micros: 0,
                wait_micros: 0,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nvme_backend::{NvmeBlockBackend, StoragePoll, block_on_future};
    use crate::nvme_emu::{NVME_BAR0_GPA, NvmeDisk, NvmeEmulator};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::Context;

    /// Future that returns `Pending` `n` times (waking itself) before resolving.
    struct Delayed<T> {
        polls_left: usize,
        value: Option<T>,
        order: Arc<AtomicUsize>,
        finished_at: Option<Arc<AtomicUsize>>,
    }

    impl<T: Unpin> Future for Delayed<T> {
        type Output = T;
        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
            if self.polls_left > 0 {
                self.polls_left -= 1;
                cx.waker().wake_by_ref();
                return Poll::Pending;
            }
            if let Some(at) = self.finished_at.take() {
                at.store(self.order.fetch_add(1, Ordering::SeqCst), Ordering::SeqCst);
            }
            Poll::Ready(self.value.take().unwrap())
        }
    }

    fn block_pattern(block: u64) -> Vec<u8> {
        (0..4096u64).map(|i| ((block * 31 + i * 7) % 251) as u8).collect()
    }

    /// Even 4 KiB blocks are hot (inline), odd blocks cold (`Pending`, later
    /// blocks resolve first). Blocks in `fail` return `TimedOut`.
    struct TieredTestBackend {
        fail: Vec<u64>,
        order: Arc<AtomicUsize>,
    }

    impl NvmeBlockBackend for TieredTestBackend {
        type SnapshotToken = [u8; 8];
        fn size(&self) -> u64 {
            4 << 20
        }
        fn read_at(&self, off: u64, buf: &mut [u8]) -> std::io::Result<()> {
            for (i, chunk) in buf.chunks_mut(4096).enumerate() {
                chunk.copy_from_slice(&block_pattern(off / 4096 + i as u64)[..chunk.len()]);
            }
            Ok(())
        }
        fn poll_read_at(&self, off: u64, buf: &mut [u8]) -> StoragePoll<ReadCompletion> {
            let block = off / 4096;
            if block % 2 == 0 {
                return StoragePoll::Ready(self.read_at(off, buf).map(|()| ReadCompletion::FilledInPlace));
            }
            let value = if self.fail.contains(&block) {
                Err(std::io::Error::from(std::io::ErrorKind::TimedOut))
            } else {
                let mut v = vec![0u8; buf.len()];
                self.read_at(off, &mut v).unwrap();
                Ok(ReadCompletion::Bytes(v))
            };
            StoragePoll::Pending(Box::pin(Delayed {
                polls_left: 64 - block as usize,
                value: Some(value),
                order: self.order.clone(),
                finished_at: None,
            }))
        }
        fn commit_batch(&mut self, _runs: &[(u64, &[u8])]) -> std::io::Result<()> {
            Ok(())
        }
        fn durable_token(&self) -> [u8; 8] {
            [0; 8]
        }
        fn rewind_to_token(&mut self, _token: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
    }

    const ASQ: u64 = SLOT3_GPA + 0x10_0000;
    const ACQ: u64 = SLOT3_GPA + 0x10_1000;
    const IOSQ: u64 = SLOT3_GPA + 0x10_2000;
    const IOCQ: u64 = SLOT3_GPA + 0x10_3000;
    const LIST: u64 = SLOT3_GPA + 0x10_4000;
    const DATA: u64 = SLOT3_GPA + 0x20_0000;

    struct Ram(Vec<u8>);

    impl Ram {
        fn view(&mut self) -> GuestRam {
            unsafe { GuestRam::slot3(self.0.as_mut_ptr(), self.0.len()) }
        }
        fn at(&mut self, gpa: u64) -> &mut [u8] {
            &mut self.0[(gpa - SLOT3_GPA) as usize..]
        }
    }

    fn w32(e: &mut NvmeEmulator, ram: &mut Ram, off: u64, v: u32) {
        let view = ram.view();
        assert!(e.mmio_write(NVME_BAR0_GPA + off, &v.to_le_bytes(), &view));
    }

    fn cmd(opc: u8, cid: u32, prp1: u64, prp2: u64, slba: u32, nlb0: u32) -> [u32; 16] {
        let mut c = [0u32; 16];
        c[0] = u32::from(opc) | (cid << 16);
        c[6] = prp1 as u32;
        c[7] = (prp1 >> 32) as u32;
        c[8] = prp2 as u32;
        c[9] = (prp2 >> 32) as u32;
        c[10] = slba;
        c[12] = nlb0;
        c
    }

    fn put_sqe(ram: &mut Ram, sq: u64, slot: u32, c: [u32; 16]) {
        let bytes: Vec<u8> = c.iter().flat_map(|w| w.to_le_bytes()).collect();
        ram.at(sq + u64::from(slot) * 64)[..64].copy_from_slice(&bytes);
    }

    fn cqe_status(ram: &mut Ram, slot: u32) -> Option<u16> {
        let cqe = &ram.at(IOCQ + u64::from(slot) * 16)[..16];
        let dw3 = u32::from_le_bytes(cqe[12..16].try_into().unwrap());
        ((dw3 >> 16) & 1 == 1).then_some((dw3 >> 17) as u16)
    }

    /// Admin bring-up (4 KiB LBAs) + one I/O queue pair.
    fn controller(fail: Vec<u64>) -> (NvmeEmulator, Ram, Arc<AtomicUsize>) {
        let order = Arc::new(AtomicUsize::new(0));
        let backend = TieredTestBackend {
            fail,
            order: order.clone(),
        };
        let mut e = NvmeEmulator::with_lba_size(NvmeDisk::from_backend(backend).unwrap(), 4096);
        let mut ram = Ram(vec![0; 4 << 20]);
        w32(&mut e, &mut ram, 0x24, (3 << 16) | 3);
        w32(&mut e, &mut ram, 0x28, ASQ as u32);
        w32(&mut e, &mut ram, 0x30, ACQ as u32);
        w32(&mut e, &mut ram, 0x14, (4 << 20) | (6 << 16) | 1);
        let mut create_cq = cmd(0x05, 0, IOCQ, 0, (15 << 16) | 1, 0);
        create_cq[1] = 0;
        create_cq[11] = 1;
        put_sqe(&mut ram, ASQ, 0, create_cq);
        w32(&mut e, &mut ram, 0x1000, 1);
        let mut create_sq = cmd(0x01, 1, IOSQ, 0, (15 << 16) | 1, 0);
        create_sq[1] = 0;
        create_sq[11] = (1 << 16) | 1;
        put_sqe(&mut ram, ASQ, 1, create_sq);
        w32(&mut e, &mut ram, 0x1000, 2);
        assert!(e.take_pending_io().is_none());
        (e, ram, order)
    }

    fn read_cmd(cid: u32, prp1: u64, prp2: u64, slba: u32, blocks: u32) -> [u32; 16] {
        let mut c = cmd(0x02, cid, prp1, prp2, slba, blocks - 1);
        c[1] = 1;
        c
    }

    /// A 4-page read through a scattered PRP list: hot pages land inline,
    /// cold pages complete concurrently in one task (later blocks first) and
    /// land at their exact PRP pages; then a chained second SQE yields again.
    #[test]
    fn scattered_prp_read_joins_cold_segments_and_chains_queued_sqes() {
        let (mut e, mut ram, _order) = controller(Vec::new());
        // PRP1 = DATA, list = DATA+0x2000, +0x4000, +0x6000 (non-contiguous).
        let pages = [DATA, DATA + 0x2000, DATA + 0x4000, DATA + 0x6000];
        for (i, p) in pages[1..].iter().enumerate() {
            ram.at(LIST)[i * 8..i * 8 + 8].copy_from_slice(&p.to_le_bytes());
        }
        // Two SQEs rung with one doorbell: blocks 8..12 (scattered), then block 13 (cold).
        put_sqe(&mut ram, IOSQ, 0, read_cmd(0, DATA, LIST, 8, 4));
        put_sqe(&mut ram, IOSQ, 1, read_cmd(1, DATA + 0x10000, 0, 13, 1));
        w32(&mut e, &mut ram, 0x1008, 2);
        let io = e.take_pending_io().expect("cold blocks 9 and 11 yield");
        assert_eq!(cqe_status(&mut ram, 0), None, "CQE not posted before completion");
        match &io.kind {
            PendingNvmeKind::Read {
                total_bytes,
                pending_segments,
            } => {
                assert_eq!(*total_bytes, 16384);
                let gpas: Vec<u64> = pending_segments.iter().map(|s| s.0).collect();
                assert_eq!(gpas, vec![pages[1], pages[3]]);
            }
            PendingNvmeKind::Commit { .. } => panic!("expected a read"),
        }
        // Hot pages were filled in place already.
        assert_eq!(&ram.at(pages[0])[..4096], &block_pattern(8)[..]);
        assert_eq!(&ram.at(pages[2])[..4096], &block_pattern(10)[..]);

        let (meta, completion) = block_on_future(Box::pin(drive_pending_io(io)));
        let view = ram.view();
        e.complete_pending_io(meta, completion, &view);
        assert_eq!(cqe_status(&mut ram, 0), Some(0));
        for (i, p) in pages.iter().enumerate() {
            assert_eq!(&ram.at(*p)[..4096], &block_pattern(8 + i as u64)[..], "page {i}");
        }
        // The queued SQE drained behind it and missed too: chained yield.
        let next = e.take_pending_io().expect("chained cold SQE");
        assert_eq!(next.cid, 1);
        let (meta, completion) = block_on_future(Box::pin(drive_pending_io(next)));
        let view = ram.view();
        e.complete_pending_io(meta, completion, &view);
        assert_eq!(cqe_status(&mut ram, 1), Some(0));
        assert_eq!(&ram.at(DATA + 0x10000)[..4096], &block_pattern(13)[..]);
        assert!(e.take_pending_io().is_none());
        e.quiesce_check().unwrap();
        assert_eq!(e.stats().errors, 0);
    }

    #[test]
    fn cold_segment_error_posts_internal_error_and_leaves_controller_usable() {
        let (mut e, mut ram, _order) = controller(vec![11]);
        let pages = [DATA, DATA + 0x2000, DATA + 0x4000, DATA + 0x6000];
        for (i, p) in pages[1..].iter().enumerate() {
            ram.at(LIST)[i * 8..i * 8 + 8].copy_from_slice(&p.to_le_bytes());
        }
        put_sqe(&mut ram, IOSQ, 0, read_cmd(0, DATA, LIST, 8, 4));
        w32(&mut e, &mut ram, 0x1008, 1);
        let io = e.take_pending_io().unwrap();
        let (meta, completion) = block_on_future(Box::pin(drive_pending_io(io)));
        let view = ram.view();
        e.complete_pending_io(meta, completion, &view);
        assert_eq!(cqe_status(&mut ram, 0), Some(0x06), "SC_INTERNAL_ERROR");
        assert_eq!(e.stats().errors, 1);
        // Next command on the same queue still works.
        w32(&mut e, &mut ram, 0x1008 + 4, 1);
        put_sqe(&mut ram, IOSQ, 1, read_cmd(1, DATA + 0x10000, 0, 12, 1));
        w32(&mut e, &mut ram, 0x1008, 2);
        assert!(e.take_pending_io().is_none(), "hot block completes inline");
        assert_eq!(cqe_status(&mut ram, 1), Some(0));
        assert_eq!(&ram.at(DATA + 0x10000)[..4096], &block_pattern(12)[..]);
    }

    #[test]
    fn join_segments_polls_all_segments_concurrently() {
        let order = Arc::new(AtomicUsize::new(0));
        let done: Vec<Arc<AtomicUsize>> = (0..3).map(|_| Arc::new(AtomicUsize::new(usize::MAX))).collect();
        let segs: Vec<(u64, usize, BoxStorageFuture<ReadCompletion>)> = (0..3)
            .map(|i| {
                let fut: BoxStorageFuture<ReadCompletion> = Box::pin(Delayed {
                    polls_left: 30 - i * 10,
                    value: Some(Ok(ReadCompletion::Bytes(vec![i as u8; 8]))),
                    order: order.clone(),
                    finished_at: Some(done[i].clone()),
                });
                (i as u64 * 0x1000, 8, fut)
            })
            .collect();
        let out = block_on_future(Box::pin(join_segments(segs)));
        // Shortest future finishes first: no serial awaiting.
        let finish: Vec<usize> = done.iter().map(|d| d.load(Ordering::SeqCst)).collect();
        assert_eq!(finish, vec![2, 1, 0]);
        for (i, (gpa, len, r)) in out.into_iter().enumerate() {
            assert_eq!((gpa, len), (i as u64 * 0x1000, 8));
            match r.unwrap() {
                ReadCompletion::Bytes(b) => assert_eq!(b, vec![i as u8; 8]),
                ReadCompletion::FilledInPlace => panic!("expected bytes"),
            }
        }
    }
}
