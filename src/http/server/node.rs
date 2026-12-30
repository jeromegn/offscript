//! A captured Node listener uses the same acceptor, worker assignment, request
//! budget and epoch clock as Fetch. Its script Store stays on the worker thread.
use super::{
    rare::{Deadline, Deadlines, HeadTimer, Limit, Rare},
    *,
};
use crate::node_compat::http_server::{self, Client, Link, PeerTls, ReplyBody, Replying};
use tokio::{
    sync::watch,
    task::{JoinSet, LocalSet},
};

struct Worker {
    index: usize,
    hub: Arc<Hub>,
    client: Client,
    last_activity: Cell<Instant>,
    reclaimed: Cell<bool>,
}

impl Worker {
    fn shard(&self) -> &Shard {
        &self.hub.shards[self.index]
    }

    /// Queues the request before returning. `Client::request` has the reason.
    fn handle(
        self: &Rc<Self>,
        peer: SocketAddr,
        req: Request<Incoming>,
        tls: Option<&Arc<PeerTls>>,
        link: &Arc<Link>,
        deadlines: &Arc<Deadlines>,
    ) -> Handling {
        match self.admit(&req) {
            Ok(permit) => Handling::Admitted(Admitted {
                reply: self.client.request(peer, req, self.hub.timeout, tls, link),
                deadline: deadlines.at(Limit::Reply, Instant::now() + self.hub.timeout),
                permit: Some(permit),
            }),
            // Its head may be large. Keep it as `request` keeps a refused one.
            Err(response) => Handling::Refused(Some(Box::new((response, req)))),
        }
    }

    #[allow(clippy::result_large_err)]
    fn admit(self: &Rc<Self>, req: &Request<Incoming>) -> Result<Permit, Response<NodeBody>> {
        let hub = &self.hub;
        if hub.metrics && req.uri().path() == "/__offscript/metrics" {
            return Err(Response::builder()
                .header("content-type", "application/json")
                .body(NodeBody {
                    body: ReplyBody::full(serde_json::to_vec(&hub.snapshot()).unwrap().into()),
                    _permit: None,
                })
                .unwrap());
        }
        if hub.stopping.load(Ordering::Relaxed) || !hub.try_admit(1) {
            return Err(plain(503, b"Busy".as_slice()));
        }
        let permit = Permit(self.clone());
        self.shard().active.fetch_add(1, Ordering::Relaxed);
        self.shard().stats.requests.fetch_add(1, Ordering::Relaxed);
        Ok(permit)
    }
}

/// The reply to a request. Hyper moves this several times, and takes a few
/// hundred bytes of stack for each copy, so keep it small.
enum Handling {
    Admitted(Admitted),
    Refused(Option<Box<(Response<NodeBody>, Request<Incoming>)>>),
}

struct Admitted {
    // The reply's receiver goes before the permit. Dropping it on disconnect
    // or timeout wakes the driver, which then aborts exactly that ticket.
    reply: Replying,
    deadline: Deadline,
    permit: Option<Permit>,
}

impl Future for Handling {
    type Output = Result<Response<NodeBody>, Infallible>;
    fn poll(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
        let admitted = match self.get_mut() {
            Self::Admitted(admitted) => admitted,
            Self::Refused(refused) => {
                let (response, _head) = *refused.take().expect("polled after completion");
                return Poll::Ready(Ok(response));
            }
        };
        let response = match Pin::new(&mut admitted.reply).poll(cx) {
            Poll::Ready(response) => response,
            // The driver cancels the old ticket asynchronously. Do not let
            // another request adopt its socket while cancellation is pending.
            Poll::Pending if admitted.deadline.has_passed() => Response::builder()
                .status(504)
                .header(hyper::header::CONNECTION, "close")
                .body(ReplyBody::full(Bytes::from_static(b"Handler timeout")))
                .unwrap(),
            Poll::Pending => return Poll::Pending,
        };
        let permit = admitted.permit.take().expect("polled after completion");
        let stats = &permit.0.shard().stats;
        if response.status().is_server_error() {
            stats.errors.fetch_add(1, Ordering::Relaxed);
        }
        stats.completed.fetch_add(1, Ordering::Relaxed);
        Poll::Ready(Ok(response.map(|body| NodeBody { body, _permit: Some(permit) })))
    }
}

struct Permit(Rc<Worker>);
impl Drop for Permit {
    fn drop(&mut self) {
        let others = self.0.shard().active.fetch_sub(1, Ordering::Relaxed) != 1;
        self.0.hub.in_flight.fetch_sub(1, Ordering::Release);
        // The worker is not idle before the last of them.
        if !others {
            self.0.last_activity.set(Instant::now());
        }
        self.0.reclaimed.set(false);
    }
}

// Retain admission until Hyper consumes or discards the entire reply.
struct NodeBody {
    body: ReplyBody,
    _permit: Option<Permit>,
}
impl Body for NodeBody {
    type Data = Bytes;
    type Error = std::io::Error;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        Pin::new(&mut self.body).poll_frame(cx)
    }
    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }
    fn size_hint(&self) -> hyper::body::SizeHint {
        self.body.size_hint()
    }
}
fn plain(status: u16, data: impl Into<Bytes>) -> Response<NodeBody> {
    Response::builder()
        .status(status)
        .body(NodeBody {
            body: ReplyBody::full(data.into()),
            _permit: None,
        })
        .unwrap()
}

async fn connection(
    worker: Rc<Worker>,
    stream: std::net::TcpStream,
    slot: Option<tokio::sync::OwnedSemaphorePermit>,
    mut shutdown: watch::Receiver<()>,
) {
    let Ok(peer) = stream.peer_addr() else { return };
    let Some(stream) = worker.hub.socket(stream, slot).await else {
        return;
    };
    let tls = match &stream.stream {
        Either::Left(_) => None,
        Either::Right(stream) => Some(PeerTls::negotiated(stream)),
    };
    let limit = worker.hub.timeout;
    let mut closed = worker.client.closed();
    // Declared before the Hyper connection, and so dropped after it.
    let Some(guard) = worker.client.connect() else { return };
    let link = guard.link().clone();
    let deadlines = Deadlines::new();
    let mut builder = hyper::server::conn::http1::Builder::new();
    builder
        .timer(HeadTimer(deadlines.clone()))
        .header_read_timeout(Duration::from_secs(30));
    let conn = builder
        .serve_connection(
            TokioIo::new(stream),
            service_fn({
                let deadlines = deadlines.clone();
                move |req| worker.handle(peer, req, tls.as_ref(), &link, &deadlines)
            }),
        )
        .with_upgrades();
    tokio::pin!(conn);
    enum End {
        Destroyed,
        Shutdown,
    }
    // Check for a destroyed socket first, so that its last reply tells the
    // client that the connection closes.
    let mut end = Rare::new(async {
        tokio::select! {
            biased;
            _ = guard.link().destroyed() => End::Destroyed,
            _ = shutdown.changed() => End::Shutdown,
            _ = closed.changed() => End::Shutdown,
            never = deadlines.run() => match never {},
        }
    });
    let ended = tokio::select! {
        biased;
        ended = &mut end => ended,
        _ = &mut conn => return,
    };
    conn.as_mut().graceful_shutdown();
    if matches!(ended, End::Shutdown) {
        // A response in progress has no deadline here except its own, unless
        // the application then destroys its socket.
        let mut end = Rare::new(async {
            tokio::select! {
                biased;
                _ = guard.link().destroyed() => {}
                never = deadlines.run() => match never {},
            }
        });
        tokio::select! {
            biased;
            _ = &mut end => {}
            _ = &mut conn => return,
        }
        conn.as_mut().graceful_shutdown();
    }
    let _ = tokio::time::timeout(limit, conn).await;
}

/// The tasks of a worker's connections, polled together with the driver.
///
/// In the worker's own `LocalSet` they would run after it: a request that
/// arrives there wakes the driver through the runtime, which first asks the
/// kernel for more events. That is an `epoll_wait` for each batch of requests.
#[derive(Default)]
struct Peers(RefCell<LocalSet>);

impl Peers {
    fn spawn(&self, set: &mut JoinSet<()>, connection: impl Future<Output = ()> + 'static) {
        set.spawn_local_on(connection, &self.0.borrow());
    }

    fn poll(&self, cx: &mut TaskContext<'_>) {
        let _ = Pin::new(&mut *self.0.borrow_mut()).poll(cx);
    }

    /// Poll the connections, then `driver` with the requests they read, then
    /// the connections again to write its replies.
    async fn serve<T>(&self, driver: impl Future<Output = T>) -> T {
        let mut driver = std::pin::pin!(driver);
        std::future::poll_fn(|cx| {
            self.poll(cx);
            let done = driver.as_mut().poll(cx);
            if done.is_pending() {
                self.poll(cx);
            }
            done
        })
        .await
    }

    /// Run the connections without a driver until `done`.
    async fn finish<T>(self, done: impl Future<Output = T>) -> T {
        self.0.into_inner().run_until(done).await
    }
}

pub(super) async fn run(
    program: Arc<crate::NodeServerProgram>,
    hub: Arc<Hub>,
    index: usize,
    mut receiver: mpsc::UnboundedReceiver<WorkerMessage>,
    address: SocketAddr,
    gc_target_percent: Option<u8>,
    latency_gc: bool,
    gc_idle_after: Option<Duration>,
    epoch_ticks: u64,
    ready: oneshot::Sender<Result<()>>,
) -> Result<()> {
    let init = || {
        program
            .instantiate(address, gc_target_percent, hub.tls.is_some())
            .and_then(|(mut store, runtime, between_turn_gc)| {
                // After startup, so only request handling is affected. A
                // restarted worker's new Store comes through here too.
                if latency_gc {
                    crate::http::session::enable_latency_gc(&mut store);
                }
                let (client, driver) = http_server::captured(
                    &mut store,
                    runtime,
                    epoch_ticks,
                    hub.max_requests,
                    between_turn_gc,
                )
                .map_err(|e| anyhow::anyhow!("{e:#}"))?;
                // Publish the bodies first called during startup and drop the
                // staging. The next worker then reads them instead of emitting
                // them again; a later first call reopens its module's record.
                crate::dynamic::flush_module_bodies(&mut store);
                let linear = runtime.get_memory(&mut store, "memory");
                Ok((store, client, driver, linear))
            })
    };
    let mut state = match init() {
        Ok(state) => state,
        Err(error) => {
            let _ = ready.send(Err(error));
            return Ok(());
        }
    };
    let _ = ready.send(Ok(()));
    loop {
        let (store, client, driver, linear) = state;
        let worker = Rc::new(Worker {
            index,
            hub: hub.clone(),
            client,
            last_activity: Cell::new(Instant::now()),
            reclaimed: Cell::new(false),
        });
        let error = match serve(worker, store, driver, linear, &mut receiver, gc_idle_after).await {
            Ok(()) => return Ok(()),
            Err(error) => error,
        };
        if hub.stopping.load(Ordering::Acquire) {
            return Ok(());
        }
        if !matches!(
            error.downcast_ref::<wasmtime::Trap>(),
            Some(wasmtime::Trap::Interrupt)
        ) {
            return Err(anyhow::anyhow!("Node HTTP worker {index}: {error:#}"));
        }
        // Epoch interruption skips JS cleanup and invalidates the listener
        // callback. Retire the entire Store. Never replay interrupted requests
        // or retry a failed initializer. Other workers keep their state.
        eprintln!("offscript: restarting Node HTTP worker {index} after a synchronous timeout");
        let restarted = init();
        // Also when it fails: nothing else releases them once the server stops.
        crate::units::module_cache::release(program.engine());
        state = restarted?;
    }
}

async fn serve(
    worker: Rc<Worker>,
    mut store: wasmtime::Store<crate::host::Host>,
    mut driver: http_server::Driver,
    linear: Option<wasmtime::Memory>,
    receiver: &mut mpsc::UnboundedReceiver<WorkerMessage>,
    gc_idle_after: Option<Duration>,
) -> wasmtime::Result<()> {
    let shard = worker.shard();
    let memory = &shard.memory;
    let mut connections = JoinSet::new();
    let peers = Peers::default();
    let (shutdown, _) = watch::channel(());
    loop {
        memory
            .gc_heap
            .store(store.gc_heap_capacity() as u64, Ordering::Relaxed);
        if let Some(linear) = linear {
            memory
                .linear
                .store(linear.data_size(&store) as u64, Ordering::Relaxed);
        }
        // Requests wake this task too, but only the driver has to see those.
        let any = !connections.is_empty();
        let joined = Rare::new(connections.join_next());
        let message = Rare::new(receiver.recv());
        tokio::select! {
            biased;
            _ = joined, if any => {
                // An idle peer can leave after we collected its last request.
                // Allow a later sweep to release the socket and its listeners.
                if worker.reclaimed.replace(false) {
                    worker.last_activity.set(Instant::now());
                }
            }
            msg = message => match msg {
                Some(WorkerMessage::Connection(stream, slot)) => {
                    let worker = worker.clone();
                    let closed = shutdown.subscribe();
                    peers.spawn(&mut connections, connection(worker, stream, slot, closed));
                }
                Some(WorkerMessage::IdleMaintenance(barrier)) => {
                    memory.idle_check_pending.store(false, Ordering::Relaxed);
                    let idle = shard.active.load(Ordering::Relaxed) == 0 &&
                        store.data().http.as_ref().is_none_or(|http| http.in_flight() == 0);
                    let elapsed = worker.last_activity.get().elapsed();
                    if idle && !worker.reclaimed.get() && gc_idle_after.is_some_and(|d| elapsed >= d) {
                        let start = Instant::now();
                        if let Ok(discarded) = trim::reclaim_gc_memory(&mut store, trim::TrimLevel::Full, 64 * 1024) {
                            driver.after_idle_gc();
                            memory.idle_reclaims.fetch_add(1, Ordering::Relaxed);
                            memory.idle_discard_bytes.fetch_add(discarded as u64, Ordering::Relaxed);
                            memory.idle_gc_ns.fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
                            worker.reclaimed.set(true);
                        }
                    }
                    if let Some((delay, reply)) = barrier {
                        let _ = reply.send(idle && elapsed >= delay);
                    }
                }
                Some(WorkerMessage::Stop) | None => return Ok(()),
                Some(_) => unreachable!("Fetch-only HTTP event"),
            },
            result = peers.serve(driver.run(&mut store)) => {
                // A handler may call server.close() before Hyper has polled
                // its final reply. Flush that reply without waiting on idle peers.
                drop(shutdown);
                drop(driver);
                drop(store);
                let flush = worker.hub.timeout.min(Duration::from_secs(1));
                let _ = peers.finish(tokio::time::timeout(flush, connections.join_all())).await;
                return result;
            }
        }
    }
}
