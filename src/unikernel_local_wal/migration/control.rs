//! Same-UID control channel between a move command and the two cell
//! writers. A live deploy keeps its only SlateDB writer. For an idle
//! store the command owns that writer for the duration of the operation.
use super::*;
use bincode::Options;
use std::{
    ffi::OsString,
    os::unix::{ffi::OsStringExt, fs::MetadataExt},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    task::JoinSet,
    time::timeout,
};

const SESSIONS: usize = 4;
const FRAME: usize = MAX_DESCRIPTOR + INLINE_PAGES * BLOCK + 8192;
const IDLE: Duration = Duration::from_secs(60);

// Kernel lifetime, independent of path spelling and Unix sun_path limits.
// Directories are never unlinked or replaced during a store's lifetime.
fn address(root: &Path) -> io::Result<OsString> {
    let meta = root.metadata()?;
    Ok(OsString::from_vec(
        format!(
            "\0offscript.move.v1.{}.{}.{}",
            uid(),
            meta.dev(),
            meta.ino()
        )
        .into_bytes(),
    ))
}

fn uid() -> u32 {
    // SAFETY: geteuid takes no arguments and cannot fail.
    unsafe { libc::geteuid() }
}

#[derive(Serialize, Deserialize)]
enum Message {
    Start {
        source: bool,
        app: String,
        name: String,
    },
    From(Source),
    To(Destination),
    Export(Plan),
    Prepared(Ticket),
    Fenced(Ticket),
    Done,
    Error(String),
    // Appended so older relays reject the whole message before fencing.
    ExportPages(Plan, Delta),
    Identify,
    Bucket(u128),
    Import {
        app: String,
        name: String,
    },
    StartPeer {
        app: String,
        name: String,
        to: u128,
    },
    // Only an immutable read plan. No staging or authority until the
    // drained source confirms it or supplies a complete replacement.
    Offer(Source, Vec<u8>, Hints),
    Confirm(Ticket, Option<Delta>),
}

async fn send(io: &mut UnixStream, message: &Message) -> Result<()> {
    let bytes = bincode::options()
        .with_limit(FRAME as u64)
        .serialize(message)?;
    send_bytes(io, &bytes).await
}

async fn send_bytes(io: &mut UnixStream, bytes: &[u8]) -> Result<()> {
    timeout(IDLE, async {
        io.write_u32(bytes.len() as u32).await?;
        io.write_all(bytes).await
    })
    .await
    .context("move send timeout")??;
    Ok(())
}

async fn receive_bytes(io: &mut UnixStream) -> Result<Vec<u8>> {
    timeout(IDLE, async {
        let len = io.read_u32().await? as usize;
        ensure!(len <= FRAME, "move message too large");
        let mut bytes = vec![0; len];
        io.read_exact(&mut bytes).await?;
        Ok::<_, anyhow::Error>(bytes)
    })
    .await
    .context("move receive timeout")?
}

async fn receive(io: &mut UnixStream) -> Result<Message> {
    let bytes = receive_bytes(io).await?;
    let msg = bincode::options()
        .with_limit(FRAME as u64)
        .deserialize(&bytes)?;
    if let Message::Error(reason) = msg {
        anyhow::bail!("{reason}");
    }
    Ok(msg)
}

fn validate(app: &str, name: &str) -> Result<()> {
    crate::unikernel_package::validate_app_name(app)?;
    crate::unikernel_volume::validate_volume_name(name)
}

async fn serve(cell: &Cell, io: &mut UnixStream, tenants: Option<&MoveTenants>) -> Result<()> {
    let (source, app, name, remote, peer) = match receive(io).await? {
        Message::Start { source, app, name } => (source, app, name, false, None),
        Message::StartPeer { app, name, to } => (true, app, name, false, Some(to)),
        Message::Import { app, name } => (false, app, name, true, None),
        Message::Identify => return send(io, &Message::Bucket(identity(cell).await?)).await,
        _ => anyhow::bail!("expected move request"),
    };
    validate(&app, &name)?;
    let key = Key::new(&app, &name);
    let lease = cell.access.reserve(key)?;
    if source {
        serve_source(
            cell,
            io,
            lease,
            tenants.map(|t| (t, app.as_str(), name.as_str())),
            peer,
        )
        .await
    } else {
        serve_destination(cell, io, lease, remote).await
    }
}

async fn serve_source(
    cell: &Cell,
    io: &mut UnixStream,
    lease: Lease,
    tenant: Option<(&MoveTenants, &str, &str)>,
    peer: Option<u128>,
) -> Result<()> {
    let mut trial = OfferHolds::default();
    let result = exchange(cell, io, &lease, tenant, peer, &mut trial).await;
    // Adopt the links only after Prepared, before the irreversible fence.
    // A rejected, disconnected or superseded offer can release them.
    trial.finish(cell, result.is_ok()).await?;
    let Some((ticket, mut fence)) = result? else {
        drop(lease);
        return send(io, &Message::Done).await;
    };
    // Reassert on recovery too. A previous failed WAL flush could have
    // left a visible but not yet durable fence in this writer's memtable.
    Route::Moved(ticket).write(&mut fence, lease.key)?;
    commit_control(cell, fence).await?;
    drop(lease);
    send(io, &Message::Fenced(ticket)).await
}

async fn exchange(
    cell: &Cell,
    io: &mut UnixStream,
    lease: &Lease,
    tenant: Option<(&MoveTenants, &str, &str)>,
    peer: Option<u128>,
    trial: &mut OfferHolds,
) -> Result<Option<(Ticket, WriteBatch)>> {
    let key = lease.key;
    let source = inspect(cell, key).await?;
    let offered = if let Some(to) = peer
        && source.fenced.is_none()
    {
        let dest = Destination {
            to,
            root: PathBuf::new(),
            done: false,
        };
        let mut draft = plan(cell, key, source, dest, Some(trial)).await?;
        let descriptor = draft
            .plan
            .descriptor
            .take()
            .context("missing peer export")?;
        let offer = Message::Offer(source, descriptor, lease.hints());
        send(io, &offer).await?;
        let Message::Offer(_, descriptor, _) = offer else {
            unreachable!()
        };
        Some((draft, descriptor))
    } else {
        send(io, &Message::From(source)).await?;
        None
    };
    let Message::To(destination) = receive(io).await? else {
        anyhow::bail!("expected destination");
    };
    if let Some(to) = peer {
        ensure!(
            destination.to == to && destination.root.as_os_str().is_empty(),
            "wrong destination bucket"
        );
    }
    if destination.done {
        ensure!(
            source.fenced.is_some_and(|t| t.to == destination.to),
            "unexpected completion"
        );
        return Ok(None);
    }
    if let Some((tenants, app, name)) = tenant {
        tenants
            .drain(app, name)
            .await
            .context("drain source tenant")?;
    }
    lease.check_drained()?;
    let (export, confirm) = match offered {
        Some((draft, _)) if draft.unchanged(cell).await? => (draft, true),
        Some((draft, descriptor)) => {
            // Discard the old retirement batch too. The last guest flush
            // can change both the inline delta and the immutable files.
            drop(draft);
            trial.finish(cell, false).await?;
            let current = plan(cell, key, source, destination, Some(trial)).await?;
            let same = current.plan.descriptor.as_ref() == Some(&descriptor);
            (current, same)
        }
        None => (plan(cell, key, source, destination, None).await?, false),
    };
    let Export {
        plan, delta, fence, ..
    } = export;
    let ticket = plan.ticket;
    let message = match (confirm, delta) {
        (true, delta) => Message::Confirm(ticket, delta),
        (false, Some(delta)) => Message::ExportPages(plan, delta),
        (false, None) => Message::Export(plan),
    };
    send(io, &message).await?;
    drop(message);
    ensure!(
        matches!(receive(io).await?, Message::Prepared(t) if t == ticket),
        "unexpected preparation"
    );
    Ok(Some((ticket, fence)))
}

async fn serve_destination(
    cell: &Cell,
    io: &mut UnixStream,
    lease: Lease,
    remote: bool,
) -> Result<()> {
    let key = lease.key;
    let (source, offer) = match receive(io).await? {
        Message::From(s) => (s, None),
        Message::Offer(s, encoded, hints) if remote && s.fenced.is_none() => {
            (s, Some((encoded, hints)))
        }
        _ => anyhow::bail!("expected source"),
    };
    let (mut destination, target) = admit(cell, key, source).await?;
    if remote {
        // A peer never gets a local path or asks its source to inspect one.
        destination.root.clear();
    }
    if destination.done {
        drop(lease);
        return send(io, &Message::To(destination)).await;
    }
    lease.check_drained()?;
    let to = destination.to;
    send(io, &Message::To(destination)).await?;
    let (warm, hints) = if let Some((_, hints)) = &offer
        && hints.iter().any(|&p| p != 0)
    {
        let (tx, rx) = oneshot::channel();
        (Some(tx), Some((rx, *hints)))
    } else {
        (None, None)
    };
    let finish = async move {
        // Receive the final decision while the reverse hold checks run.
        // A replacement export always goes through full validation.
        let (reply, checked) = if let Some((encoded, _)) = offer {
            let frame = receive(io);
            let validation = receive_grants(cell, to, encoded, warm);
            tokio::pin!(frame, validation);
            // Keep a partial frame alive if validation wins the race.
            // A changed export or disconnect cancels obsolete checks.
            tokio::select! {
                reply = &mut frame => {
                    let reply = reply?;
                    let checked = match reply {
                        Message::Confirm(..) => Some(validation.await),
                        _ => None,
                    };
                    (reply, checked)
                }
                checked = &mut validation => (frame.await?, Some(checked)),
            }
        } else {
            (receive(io).await?, None)
        };
        let (plan, delta, check) = match reply {
            Message::Confirm(ticket, delta) => (
                Plan {
                    ticket,
                    descriptor: Some(checked.context("no offer to confirm")??),
                },
                delta,
                false,
            ),
            Message::Export(plan) => (plan, None, remote),
            Message::ExportPages(plan, delta) => (plan, Some(delta), remote),
            _ => anyhow::bail!("expected export"),
        };
        let ticket = prepare(cell, key, target, source, plan, delta, check).await?;
        send(io, &Message::Prepared(ticket)).await?;
        ensure!(
            matches!(receive(io).await?, Message::Fenced(t) if t == ticket),
            "unexpected source fence"
        );
        set_route(cell, key, Route::Active(ticket)).await?;
        drop(lease);
        send(io, &Message::Done).await
    };
    let Some((rx, pages)) = hints else {
        return finish.await;
    };
    // No detached work, and no extra wait for a speculative read.
    tokio::pin!(finish);
    tokio::select! {
        biased;
        result = &mut finish => result,
        _ = async {
            if let Ok(view) = rx.await {
                prefetch(cell, view, pages).await;
            }
        } => finish.await
    }
}

// A disconnect only releases admission. Neither participant invents a
// decision on EOF. The next attempt resolves the durable records.
async fn endpoint(cell: &Cell, mut io: UnixStream, tenants: Option<&MoveTenants>) {
    if let Err(error) = serve(cell, &mut io, tenants).await {
        let _ = send(&mut io, &Message::Error(format!("{error:#}"))).await;
    }
}

pub(crate) struct Service {
    stop: oneshot::Sender<()>,
    task: JoinHandle<Result<()>>,
}

impl Service {
    pub(crate) async fn stop(self) -> Result<()> {
        let _ = self.stop.send(());
        self.task.await?
    }
}

impl Store {
    pub(crate) fn listen_for_moves(&self, tenants: MoveTenants) -> Result<Service> {
        self.listen(Some(tenants))
    }

    fn listen(&self, tenants: Option<MoveTenants>) -> Result<Service> {
        let addr = address(
            self.cell
                .region
                .root
                .parent()
                .context("missing cell root")?,
        )?;
        let listener = UnixListener::bind(addr).context("bind local WAL move channel")?;
        let (stop, mut shutdown) = oneshot::channel();
        let cell = self.cell.clone();
        let task = tokio::spawn(async move {
            let mut sessions = JoinSet::new();
            let mut result = Ok(());
            loop {
                tokio::select! {
                    _ = &mut shutdown => break,
                    Some(done) = sessions.join_next(), if !sessions.is_empty() => {
                        if let Err(e) = done { tracing::error!("volume move task failed: {e}"); }
                    }
                    accepted = listener.accept(), if sessions.len() < SESSIONS => {
                        let (stream,_) = match accepted {
                            Ok(pair) => pair,
                            Err(e) => { result = Err(e.into()); break; }
                        };
                        if !stream.peer_cred().is_ok_and(|cred| cred.uid() == uid()) { continue; }
                        let cell = cell.clone();
                        let tenants = tenants.clone();
                        sessions.spawn(async move { endpoint(&cell,stream,tenants.as_ref()).await; });
                    }
                }
            }
            drop(listener);
            // A shutdown must not cancel a worker drain or drop the store
            // out from under an in-flight WAL write.
            while let Some(done) = sessions.join_next().await {
                if let Err(e) = done {
                    result = Err(e.into());
                }
            }
            result
        });
        Ok(Service { stop, task })
    }
}

struct Peer {
    stream: UnixStream,
    owner: Option<JoinHandle<Result<()>>>,
}

impl Peer {
    async fn open(state: &Path, create: bool) -> Result<Self> {
        let root = state.join(".local-wal");
        if root.try_exists()? {
            match timeout(IDLE, UnixStream::connect(address(&root)?)).await? {
                Ok(stream) => {
                    ensure!(stream.peer_cred()?.uid() == uid(), "different move owner");
                    return Ok(Self {
                        stream,
                        owner: None,
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {}
                Err(e) => return Err(e.into()),
            }
        }
        // A concurrent startup or a deploy without the control protocol
        // still owns the cell lock. Never force a second writer.
        let store = Store::open(state, create).await?;
        let (stream, other) = UnixStream::pair()?;
        let owner = tokio::spawn(async move {
            endpoint(&store.cell, other, None).await;
            store.close().await
        });
        Ok(Self {
            stream,
            owner: Some(owner),
        })
    }

    async fn close(self) -> Result<()> {
        drop(self.stream);
        if let Some(owner) = self.owner {
            owner.await??;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Stop {
    Never,
    #[cfg(test)]
    Prepared,
    #[cfg(test)]
    Fenced,
}

async fn relay(
    a: &mut UnixStream,
    b: &mut UnixStream,
    _pause: Stop,
    expected: Option<u128>,
) -> Result<()> {
    send_bytes(b, &receive_bytes(a).await?).await?;
    let dest = receive(b).await?;
    if let Some(id) = expected {
        ensure!(
            matches!(&dest, Message::To(d) if d.to == id && d.root.as_os_str().is_empty()),
            "wrong destination bucket"
        );
    }
    let done = matches!(dest, Message::To(Destination { done: true, .. }));
    send(a, &dest).await?;
    if done {
        ensure!(
            matches!(receive(a).await?, Message::Done),
            "move retry failed"
        );
        return Ok(());
    }
    // Only the destination interprets the potentially large export.
    send_bytes(b, &receive_bytes(a).await?).await?;
    let prepared = receive(b).await?;
    #[cfg(test)]
    if _pause == Stop::Prepared {
        anyhow::bail!("injected stop after prepare");
    }
    send(a, &prepared).await?;
    let fenced = receive(a).await?;
    #[cfg(test)]
    if _pause == Stop::Fenced {
        anyhow::bail!("injected stop after fence");
    }
    send(b, &fenced).await?;
    ensure!(
        matches!(receive(b).await?, Message::Done),
        "activation failed"
    );
    Ok(())
}

async fn coordinate(a: &mut UnixStream, b: &mut UnixStream, app: &str, name: &str) -> Result<()> {
    for (io, source) in [(a as &mut UnixStream, true), (b as &mut UnixStream, false)] {
        send(
            io,
            &Message::Start {
                source,
                app: app.to_owned(),
                name: name.to_owned(),
            },
        )
        .await?;
    }
    relay(a, b, Stop::Never, None).await
}

pub(in crate::unikernel_local_wal) async fn store_id(state: &Path) -> Result<u128> {
    let mut p = Peer::open(state, true).await?;
    let result = async {
        send(&mut p.stream, &Message::Identify).await?;
        let Message::Bucket(id) = receive(&mut p.stream).await? else {
            anyhow::bail!("expected bucket ID");
        };
        Ok(id)
    }
    .await;
    p.close().await?;
    result
}

// Only destination sessions are forwarded. An idle cell uses the same
// locked writer as a local move. Finish closing it even after disconnect.
pub(in crate::unikernel_local_wal) async fn forward(
    state: &Path,
    mut io: UnixStream,
) -> Result<()> {
    let start = receive(&mut io).await?;
    ensure!(
        matches!(start, Message::Import { .. }),
        "expected remote import"
    );
    let mut p = Peer::open(state, false).await?;
    let result = async {
        send(&mut p.stream, &start).await?;
        send_bytes(&mut p.stream, &receive_bytes(&mut io).await?).await?;
        let to = receive(&mut p.stream).await?;
        if matches!(to, Message::To(Destination { done: true, .. })) {
            return Ok(to);
        }
        send(&mut io, &to).await?;
        send_bytes(&mut p.stream, &receive_bytes(&mut io).await?).await?;
        send(&mut io, &receive(&mut p.stream).await?).await?;
        send(&mut p.stream, &receive(&mut io).await?).await?;
        receive(&mut p.stream).await
    }
    .await;
    // Wait for any temporary writer (including its final flush and
    // exclusive lock release) before reporting success to the caller.
    let closed = p.close().await;
    match result.and_then(|msg| closed.map(|()| msg)) {
        Ok(msg) => send(&mut io, &msg).await,
        Err(e) => send(&mut io, &Message::Error(format!("{e:#}"))).await,
    }
}

pub(crate) fn move_to_peer(state: &Path, to: u128, app: &str, name: &str) -> Result<()> {
    validate(app, name)?;
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?
        .block_on(async {
            let mut dest = gateway::destination(state, to).await?;
            let mut src = Peer::open(state, false).await?;
            let result = async {
                send(
                    &mut src.stream,
                    &Message::StartPeer {
                        to,
                        app: app.into(),
                        name: name.into(),
                    },
                )
                .await?;
                send(
                    &mut dest,
                    &Message::Import {
                        app: app.into(),
                        name: name.into(),
                    },
                )
                .await?;
                relay(&mut src.stream, &mut dest, Stop::Never, Some(to)).await
            }
            .await;
            drop(dest);
            result.and(src.close().await)
        })
}

pub(crate) fn move_volume(source: &Path, destination: &Path, app: &str, name: &str) -> Result<()> {
    validate(app, name)?;
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?
        .block_on(async {
            let mut src = Peer::open(source, false).await?;
            let mut dst = match Peer::open(destination, true).await {
                Ok(dst) => dst,
                Err(e) => {
                    src.close().await?;
                    return Err(e);
                }
            };
            let result = coordinate(&mut src.stream, &mut dst.stream, app, name).await;
            let (a, b) = tokio::join!(src.close(), dst.close());
            result.and(a).and(b)
        })
}

#[cfg(test)]
pub(super) async fn transfer(a: &Cell, b: &Cell, key: Key, stop: Stop) -> Result<()> {
    let (mut x, mut left) = UnixStream::pair()?;
    let (mut y, mut right) = UnixStream::pair()?;
    let src = a.access.reserve(key)?;
    let dst = b.access.reserve(key)?;
    let (_, _, result) = tokio::join!(
        async move {
            if let Err(e) = serve_source(a, &mut left, src, None, None).await {
                let _ = send(&mut left, &Message::Error(format!("{e:#}"))).await;
            }
        },
        async move {
            if let Err(e) = serve_destination(b, &mut right, dst, false).await {
                let _ = send(&mut right, &Message::Error(format!("{e:#}"))).await;
            }
        },
        async move { relay(&mut x, &mut y, stop, None).await }
    );
    result
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::Scratch;
    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn new_sst_after_offer_must_pass_reverse_check() -> Result<()> {
        let (a, b) = (Scratch::new(), Scratch::new());
        let src = Store::open(a.path(), true).await?;
        let dst = Store::open(b.path(), true).await?;
        let key = Key::new("moving", "data");
        src.cell.create("moving", "data", 8 << 20).await?;
        let disk = src.cell.attach("moving", "data").await?;
        let to = identity(&dst.cell).await?;
        let (mut x, mut left) = UnixStream::pair()?;
        let (mut y, mut right) = UnixStream::pair()?;
        let dst_lease = dst.cell.access.reserve(key)?;
        let (sent, received, relayed) = tokio::join!(
            serve_source(
                &src.cell,
                &mut left,
                src.cell.access.reserve(key)?,
                None,
                Some(to)
            ),
            async {
                let result = serve_destination(&dst.cell, &mut right, dst_lease, true).await;
                drop(right);
                result
            },
            async move {
                let offer = receive(&mut x).await?;
                assert!(matches!(&offer, Message::Offer(_, _, _)));
                send(&mut y, &offer).await?;
                let dest = receive(&mut y).await?;
                // Original offer has no holds. The final export needs a
                // reverse gateway which deliberately does not exist.
                disk.commit(disk.own(&[(0, &[99; BLOCK])])?).await?;
                drop(disk);
                send(&mut x, &dest).await?;
                let replacement = receive(&mut x).await?;
                assert!(matches!(replacement, Message::Export(_)));
                send(&mut y, &replacement).await?;
                assert!(receive(&mut y).await.is_err());
                Ok::<_, anyhow::Error>(())
            }
        );
        relayed?;
        assert!(sent.is_err() && received.is_err());
        assert!(dst.cell.db.get(key.at(META)).await?.is_none());
        assert!(src.cell.region.offers.lock().unwrap().is_empty());
        assert_eq!(src.cell.region.root.join("held").read_dir()?.count(), 0);
        let disk = src.cell.attach("moving", "data").await?;
        assert_eq!(disk.page(0).await?.unwrap()[0], 99);
        drop(disk);
        src.close().await?;
        dst.close().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn late_commit_replaces_offered_delta_before_fencing() -> Result<()> {
        let (a, b) = (Scratch::new(), Scratch::new());
        let src = Store::open(a.path(), true).await?;
        let dst = Store::open(b.path(), true).await?;
        let key = Key::new("moving", "data");
        // An imported empty base makes the return trip an inline export.
        dst.cell.create("moving", "data", 8 << 20).await?;
        transfer(&dst.cell, &src.cell, key, Stop::Never).await?;
        let disk = src.cell.attach("moving", "data").await?;
        disk.commit(disk.own(&[(0, &[33; BLOCK])])?).await?;
        assert_eq!(disk.page(0).await?.unwrap()[0], 33);
        let slot = disk.key;
        let to = identity(&dst.cell).await?;
        let (mut x, mut left) = UnixStream::pair()?;
        let (mut y, mut right) = UnixStream::pair()?;
        let old = dst.cell.db.get(key.at(META)).await?;
        tokio::try_join!(
            serve_source(
                &src.cell,
                &mut left,
                src.cell.access.reserve(key)?,
                None,
                Some(to)
            ),
            serve_destination(&dst.cell, &mut right, dst.cell.access.reserve(key)?, true),
            async {
                let offer = receive(&mut x).await?;
                assert!(matches!(&offer, Message::Offer(_,_,pages) if pages[0]==1));
                send(&mut y, &offer).await?;
                let dest = receive(&mut y).await?;
                assert_eq!(dst.cell.db.get(key.at(META)).await?, old);
                disk.commit(disk.own(&[(0, &[77; BLOCK * 2])])?).await?;
                drop(disk);
                send(&mut x, &dest).await?;
                let final_plan = receive(&mut x).await?;
                assert!(
                    matches!(&final_plan, Message::Confirm(_,Some(delta)) if delta.token==2 && delta.pages.len()==2)
                );
                send(&mut y, &final_plan).await?;
                let prepared = receive(&mut y).await?;
                assert_eq!(src.cell.page(slot, 1).await?.unwrap()[0], 77);
                send(&mut x, &prepared).await?;
                send(&mut y, &receive(&mut x).await?).await?;
                assert!(matches!(receive(&mut y).await?, Message::Done));
                Ok(())
            }
        )?;
        assert!(src.cell.page(slot, 1).await?.is_none());
        assert!(src.cell.attach("moving", "data").await.is_err());
        let disk = dst.cell.attach("moving", "data").await?;
        assert_eq!(disk.durable_token(), 2u64.to_be_bytes());
        for i in 0..2 {
            assert_eq!(disk.page(i).await?.unwrap()[0], 77);
        }
        drop(disk);
        src.close().await?;
        dst.close().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn stalled_session_only_blocks_its_volume() -> Result<()> {
        let (a, b) = (Scratch::new(), Scratch::new());
        let src = Store::open(a.path(), true).await?;
        let dst = Store::open(b.path(), true).await?;
        for app in ["waiting", "moving", "neighbor"] {
            src.cell.create(app, "data", 8 << 20).await?;
        }
        dst.cell.create("other", "data", 8 << 20).await?;
        let left = src.listen(None)?;
        let right = dst.listen(None)?;
        let mut stalled = Peer::open(a.path(), false).await?;
        ensure!(stalled.owner.is_none(), "expected live writer");
        send(
            &mut stalled.stream,
            &Message::Start {
                source: true,
                app: "waiting".into(),
                name: "data".into(),
            },
        )
        .await?;
        assert!(matches!(
            receive(&mut stalled.stream).await?,
            Message::From(_)
        ));
        assert!(src.cell.attach("waiting", "data").await.is_err());
        assert!(
            src.cell
                .access
                .reserve(Key::new("waiting", "data"))
                .is_err()
        );
        // A stalled coordinator holds no catalog or database lock.
        let mut x = Peer::open(a.path(), false).await?;
        let mut y = Peer::open(b.path(), false).await?;
        let write = |store: &Store, app: &str| {
            let cell = store.cell.clone();
            let app = app.to_owned();
            async move {
                let disk = cell.attach(&app, "data").await?;
                for n in 1..=8u8 {
                    disk.commit(disk.own(&[(0, &[n; BLOCK])])?).await?;
                    assert_eq!(disk.page(0).await?.unwrap()[0], n);
                }
                Ok::<_, anyhow::Error>(())
            }
        };
        timeout(Duration::from_secs(10), async {
            tokio::try_join!(
                coordinate(&mut x.stream, &mut y.stream, "moving", "data"),
                write(&src, "neighbor"),
                write(&dst, "other")
            )
        })
        .await??;
        dst.cell.attach("moving", "data").await?;
        assert!(src.cell.attach("moving", "data").await.is_err());
        stalled.close().await?;
        x.close().await?;
        y.close().await?;
        left.stop().await?;
        right.stop().await?;
        src.cell.attach("waiting", "data").await?;
        src.close().await?;
        dst.close().await
    }
}
