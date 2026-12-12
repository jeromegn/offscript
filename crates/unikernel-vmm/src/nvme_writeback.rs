//! Optional age limit for writes staged in a custom NVMe disk. Only the
//! overlay and the backend's synchronous poll methods need the data lock.
//! A separate async lock orders commits without blocking reads or staging.
use super::{Buffer, CommitReason, NvmeOverlaySnapshot, SnapshotTokenBuf, StagePoll, StoragePoll};
use std::{
    io,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{runtime::Handle, time::Instant};

pub(super) struct Writeback {
    runtime: Handle,
    delay: Duration,
    serial: tokio::sync::Mutex<()>,
    state: Mutex<State>,
}

struct State {
    buffer: Buffer,
    deadline: Option<Instant>,
    armed: bool,
    failure: Option<io::Error>,
}

impl Writeback {
    pub(super) fn new(buffer: Buffer, runtime: Handle, delay: Duration) -> Arc<Self> {
        Arc::new(Self {
            runtime,
            delay,
            serial: tokio::sync::Mutex::new(()),
            state: Mutex::new(State {
                buffer,
                deadline: None,
                armed: false,
                failure: None,
            }),
        })
    }

    pub(super) fn read<R>(&self, f: impl FnOnce(&Buffer) -> R) -> R {
        f(&self.state.lock().unwrap().buffer)
    }

    pub(super) fn stage(
        self: &Arc<Self>,
        f: impl FnOnce(&mut Buffer) -> io::Result<Option<StagePoll>>,
    ) -> io::Result<Option<StagePoll>> {
        let mut state = self.state.lock().unwrap();
        let result = f(&mut state.buffer)?;
        if matches!(result, Some(StagePoll::Done)) {
            self.arm(&mut state);
        }
        Ok(result)
    }

    // One sleeper per dirty volume, sharing the runtime's timer wheel.
    // An early Flush can leave one wakeup behind. A weak reference keeps
    // neither the volume nor the database alive until that wakeup.
    fn arm(self: &Arc<Self>, state: &mut State) {
        if state.deadline.is_some() || state.buffer.overlay.is_empty() {
            return;
        }
        let mut deadline = Instant::now() + self.delay;
        state.deadline = Some(deadline);
        if state.armed {
            return;
        }
        state.armed = true;
        let weak = Arc::downgrade(self);
        self.runtime.spawn(async move {
            loop {
                tokio::time::sleep_until(deadline).await;
                let Some(disk) = weak.upgrade() else { return };
                // A background failure is latched below for the next barrier.
                if let Err(e) = disk.commit(CommitReason::Background).await {
                    eprintln!("NVMe background writeback failed, dirty sectors retained: {e:#}");
                }
                let mut state = disk.state.lock().unwrap();
                let Some(next) = state.deadline else {
                    state.armed = false;
                    return;
                };
                deadline = next;
            }
        });
    }

    pub(super) fn poll_commit(self: &Arc<Self>, reason: CommitReason) -> StoragePoll<()> {
        // Pending writes remain in the overlay until their commit succeeds.
        {
            let mut state = self.state.lock().unwrap();
            if state.buffer.overlay.is_empty() {
                return StoragePoll::Ready(state.failure.take().map_or(Ok(()), Err));
            }
        }
        let disk = self.clone();
        StoragePoll::Pending(Box::pin(async move { disk.commit(reason).await }))
    }

    async fn commit(&self, reason: CommitReason) -> io::Result<()> {
        let _order = self.serial.lock().await;
        let background = reason == CommitReason::Background;
        let poll = {
            let mut state = self.state.lock().unwrap();
            if background {
                // A racing flush may have cleaned or re-armed the disk.
                if state.deadline.is_none_or(|at| at > Instant::now()) {
                    return Ok(());
                }
            } else if let Some(e) = state.failure.take() {
                return Err(e);
            }
            if state.buffer.overlay.is_empty() {
                return Ok(());
            }
            // Foreground commits park the NVMe queue. Keep their timer
            // armed until success, including if the future is cancelled.
            if background {
                state.deadline = None;
                state.buffer.overlay.begin_writeback();
            }
            state.buffer.start_commit(reason)
        };
        let result = match poll {
            StoragePoll::Ready(r) => r,
            StoragePoll::Pending(fut) => fut.await,
        };
        let mut state = self.state.lock().unwrap();
        if background {
            let more = state.deadline.is_some();
            state.buffer.overlay.finish_writeback(result.is_ok(), more);
            if let Err(e) = &result {
                // Keep trying even on an idle disk. Retain the first error
                // for the next barrier, even if a later retry succeeds.
                state.deadline = Some(Instant::now() + Duration::from_secs(1));
                if state.failure.is_some() {
                    return Ok(()); // already logged
                }
                state.failure = Some(io::Error::new(
                    e.kind(),
                    format!("background writeback: {e}"),
                ));
            }
        } else if result.is_ok() {
            state.buffer.overlay.clear();
            state.deadline = None;
        }
        result
    }

    /// Pair the token and dirty sectors under both locks. A pending commit
    /// may advance the backend token during its await, so drain it instead.
    pub(super) fn try_snapshot(
        &self,
        limit: usize,
    ) -> io::Result<Option<(SnapshotTokenBuf, NvmeOverlaySnapshot)>> {
        if limit == 0 {
            return Ok(None);
        }
        let Ok(_order) = self.serial.try_lock() else {
            return Ok(None);
        };
        let mut state = self.state.lock().unwrap();
        if let Some(e) = state.failure.take() {
            return Err(e);
        }
        let b = &state.buffer;
        Ok((b.overlay.dirty_bytes() <= limit)
            .then(|| (b.backend.durable_token_buf(), b.overlay.snapshot())))
    }

    pub(super) fn restore(
        self: &Arc<Self>,
        token: Option<&[u8]>,
        snap: &NvmeOverlaySnapshot,
    ) -> io::Result<()> {
        let _order = self
            .serial
            .try_lock()
            .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "NVMe writeback in progress"))?;
        let mut state = self.state.lock().unwrap();
        if let Some(e) = state.failure.take() {
            return Err(e);
        }
        state.buffer.restore(token, snap)?;
        state.deadline = None;
        self.arm(&mut state);
        Ok(())
    }
}
