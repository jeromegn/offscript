//! What a connection waits for besides its requests, without a cost for each.
use hyper::rt::{Sleep, Timer};
use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};
use tokio::sync::Notify;

/// Polls a future only after it woke its task, not whenever anything else did.
/// Polling a Tokio signal or timer takes a lock and registers the waker again.
pub(super) struct Rare<F> {
    gate: Arc<Gate>,
    waker: Waker,
    /// The task that `gate` wakes, which seldom changes.
    task: Option<Waker>,
    future: Pin<Box<F>>,
}

struct Gate {
    woken: AtomicBool,
    task: Mutex<Option<Waker>>,
}

impl Wake for Gate {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        // `Rare::poll` stores the task before it looks at the flag.
        self.woken.store(true, Ordering::Release);
        let task = self.task.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(task) = task {
            task.wake();
        }
    }
}

impl<F> Rare<F> {
    pub(super) fn new(future: F) -> Self {
        let gate = Arc::new(Gate { woken: AtomicBool::new(true), task: Mutex::new(None) });
        let waker = gate.clone().into();
        Self { gate, waker, task: None, future: Box::pin(future) }
    }
}

impl<F: Future> Future for Rare<F> {
    type Output = F::Output;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        let this = self.get_mut();
        if !this.task.as_ref().is_some_and(|task| task.will_wake(cx.waker())) {
            let task = Some(cx.waker().clone());
            this.gate.task.lock().unwrap_or_else(|e| e.into_inner()).clone_from(&task);
            this.task = task;
        }
        if !this.gate.woken.load(Ordering::Acquire) {
            return Poll::Pending;
        }
        this.gate.woken.swap(false, Ordering::AcqRel);
        this.future.as_mut().poll(&mut Context::from_waker(&this.waker))
    }
}

/// What a deadline limits. A connection has one of each at a time.
#[derive(Clone, Copy)]
pub(super) enum Limit {
    Head,
    Reply,
}

const NEVER: u64 = u64::MAX;

/// The deadlines of a connection. Each request sets two and nearly always
/// meets them. They share one Tokio timer, which is set again only when it
/// fires, or for a deadline before that.
///
/// The connection's task polls `run`, then whatever waits for a [`Deadline`].
/// Times are nanoseconds since `start`, and zero in `set` for no deadline.
/// Other threads only take part if the runtime moves the task.
pub(super) struct Deadlines {
    start: Instant,
    /// When `run` last looked. Earlier deadlines have passed.
    seen: AtomicU64,
    /// When the timer fires.
    armed: AtomicU64,
    set: [AtomicU64; 2],
    earlier: Notify,
}

impl Deadlines {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            start: Instant::now(),
            seen: AtomicU64::new(0),
            armed: AtomicU64::new(NEVER),
            set: Default::default(),
            earlier: Notify::new(),
        })
    }

    pub(super) fn at(self: &Arc<Self>, limit: Limit, deadline: Instant) -> Deadline {
        let at = deadline.saturating_duration_since(self.start).as_nanos();
        let at = u64::try_from(at).unwrap_or(NEVER).max(1);
        self.set[limit as usize].store(at, Ordering::Relaxed);
        if at < self.armed.load(Ordering::Relaxed) {
            self.armed.store(at, Ordering::Relaxed);
            self.earlier.notify_one();
        }
        Deadline { of: self.clone(), limit, at }
    }

    /// Never returns.
    pub(super) async fn run(&self) -> std::convert::Infallible {
        loop {
            let now = self.start.elapsed().as_nanos() as u64;
            self.seen.store(now, Ordering::Relaxed);
            let set = self.set.iter().map(|at| at.load(Ordering::Relaxed));
            let next = set.filter(|&at| at > now).min().unwrap_or(NEVER);
            self.armed.store(next, Ordering::Relaxed);
            let earlier = self.earlier.notified();
            // One that never comes is no reason to keep a timer.
            match self.start.checked_add(Duration::from_nanos(next)).filter(|_| next != NEVER) {
                Some(next) => tokio::select! {
                    _ = earlier => {}
                    _ = tokio::time::sleep_until(next.into()) => {}
                },
                None => earlier.await,
            }
        }
    }
}

/// Resolves when [`Deadlines::run`] has seen this time.
pub(super) struct Deadline {
    of: Arc<Deadlines>,
    limit: Limit,
    at: u64,
}

impl Deadline {
    pub(super) fn has_passed(&self) -> bool {
        self.of.seen.load(Ordering::Relaxed) >= self.at
    }
}

impl Future for Deadline {
    type Output = ();
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        // `run` wakes this task.
        if self.has_passed() { Poll::Ready(()) } else { Poll::Pending }
    }
}

impl Drop for Deadline {
    fn drop(&mut self) {
        let set = &self.of.set[self.limit as usize];
        if set.load(Ordering::Relaxed) == self.at {
            set.store(0, Ordering::Relaxed);
        }
    }
}

impl Sleep for Deadline {}

/// Hyper's timer for the time that a request's head may take.
pub(super) struct HeadTimer(pub(super) Arc<Deadlines>);

impl Timer for HeadTimer {
    fn sleep(&self, duration: Duration) -> Pin<Box<dyn Sleep>> {
        self.sleep_until(Instant::now() + duration)
    }
    fn sleep_until(&self, deadline: Instant) -> Pin<Box<dyn Sleep>> {
        Box::pin(self.0.at(Limit::Head, deadline))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[tokio::test]
    async fn rare_futures_are_only_polled_when_woken() {
        let polls = Cell::new(0);
        let signal = Notify::new();
        let mut rare = Rare::new(async {
            let mut notified = std::pin::pin!(signal.notified());
            std::future::poll_fn(|cx| {
                polls.set(polls.get() + 1);
                notified.as_mut().poll(cx)
            })
            .await
        });
        for _ in 0..10 {
            tokio::select! {
                biased;
                _ = &mut rare => panic!("not notified"),
                _ = tokio::task::yield_now() => {}
            }
        }
        assert_eq!(polls.get(), 1);
        // Another task polls it now, which it has to wake.
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                let waiting = async {
                    tokio::time::timeout(Duration::from_secs(10), &mut rare).await.unwrap()
                };
                tokio::join!(waiting, async {
                    tokio::task::yield_now().await;
                    signal.notify_one();
                });
            })
            .await;
        assert_eq!(polls.get(), 2);
    }

    async fn wait<F>(run: &mut Rare<F>, deadline: Deadline)
    where
        F: Future<Output = std::convert::Infallible>,
    {
        tokio::select! {
            biased;
            never = run => match never {},
            _ = deadline => {}
        }
    }

    #[tokio::test]
    async fn deadlines_share_a_timer_and_pass_in_time() {
        let deadlines = Deadlines::new();
        let mut run = Rare::new({
            let deadlines = deadlines.clone();
            async move { deadlines.run().await }
        });
        let ms = Duration::from_millis;
        let start = Instant::now();
        // Ones that are met, a later one, and then an earlier one.
        for _ in 0..100 {
            assert!(!deadlines.at(Limit::Reply, start + ms(5000)).has_passed());
        }
        wait(&mut run, deadlines.at(Limit::Reply, start + ms(60))).await;
        assert!(start.elapsed() >= ms(60));
        let head = deadlines.at(Limit::Head, start + ms(60_000));
        wait(&mut run, deadlines.at(Limit::Reply, start + ms(90))).await;
        assert!((ms(90)..ms(30_000)).contains(&start.elapsed()));
        assert!(!head.has_passed());
        wait(&mut run, deadlines.at(Limit::Reply, start)).await;
        // The one for the head is still set.
        assert_eq!(deadlines.armed.load(Ordering::Relaxed), 60_000_000_000 + (start - deadlines.start).as_nanos() as u64);
        drop(head);
        wait(&mut run, deadlines.at(Limit::Reply, start)).await;
        // Nothing is left to wait for, so no timer runs.
        assert_eq!(deadlines.armed.load(Ordering::Relaxed), NEVER);
    }
}
