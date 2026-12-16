//! A private, forwardable Unix socket for a single trusted cell. The
//! transport (e.g. an SSH tunnel) authenticates the two administrators.
//! The gateway serves immutable holds even when the deploy isn't running.
//! No caller-supplied filesystem path is ever opened by this service.
use super::*;
use std::{io::SeekFrom, os::unix::fs::PermissionsExt, path::PathBuf};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    task::JoinSet,
    time::timeout,
};

const MAGIC: &[u8; 4] = b"OVG1";
const CHECK: u8 = 1;
const GET: u8 = 2;
const MOVE: u8 = 3;
const NAME: usize = 30;
const ENTRY: usize = NAME + 8;
const MAX_FILES: usize = (4 << 20) / ENTRY;
const WAIT: Duration = Duration::from_secs(10);
const CHUNK: usize = 256 << 10;

pub(super) fn valid_name(name: &str) -> bool {
    name.len() == NAME
        && name.ends_with(".sst")
        && name.as_bytes()[..26].iter().all(u8::is_ascii_alphanumeric)
}

pub(super) fn socket(state: &Path, id: u128) -> PathBuf {
    state
        .join(".local-wal/peers")
        .join(format!("{id:032x}.sock"))
}

fn same_user(io: &UnixStream) -> io::Result<()> {
    // SAFETY: geteuid takes no arguments and cannot fail.
    if io.peer_cred()?.uid() != unsafe { libc::geteuid() } {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

async fn connect(path: &Path, id: u128, op: u8, payload: &[u8]) -> Result<UnixStream> {
    // Allow links to short runtime sockets from deep state directories.
    let short;
    let path = if path.as_os_str().len() >= 108 {
        short = tokio::fs::canonicalize(path).await?;
        &short
    } else {
        path
    };
    let mut io = UnixStream::connect(path)
        .await
        .with_context(|| format!("connect to bucket {id:032x}"))?;
    same_user(&io)?;
    let mut header = [0; 21];
    header[..4].copy_from_slice(MAGIC);
    header[4..20].copy_from_slice(&id.to_be_bytes());
    header[20] = op;
    io.write_all(&header).await?;
    io.write_all(payload).await?;
    Ok(io)
}

pub(super) async fn destination(state: &Path, id: u128) -> Result<UnixStream> {
    timeout(WAIT, connect(&socket(state, id), id, MOVE, &[])).await?
}

pub(super) async fn check(state: &Path, id: u128, files: Vec<(String, u64)>) -> Result<()> {
    ensure!(
        !files.is_empty() && files.len() <= MAX_FILES,
        "invalid hold count"
    );
    let mut data = Vec::with_capacity(4 + ENTRY * files.len());
    data.extend_from_slice(&(files.len() as u32).to_be_bytes());
    for (name, size) in files {
        ensure!(valid_name(&name), "invalid hold name");
        data.extend_from_slice(name.as_bytes());
        data.extend_from_slice(&size.to_be_bytes());
    }
    timeout(WAIT, async {
        let mut io = connect(&socket(state, id), id, CHECK, &data).await?;
        ensure!(
            io.read_u8().await? == 1,
            "missing or changed hold in {id:032x}"
        );
        Ok(())
    })
    .await?
}

#[derive(Debug)]
pub(super) struct Object {
    pub socket: PathBuf,
    pub id: u128,
    pub name: String,
    pub size: u64,
}

impl Object {
    pub async fn open(&self, start: u64, end: u64) -> io::Result<UnixStream> {
        let mut data = [0; ENTRY + 16];
        data[..NAME].copy_from_slice(self.name.as_bytes());
        data[NAME..ENTRY].copy_from_slice(&self.size.to_be_bytes());
        data[ENTRY..ENTRY + 8].copy_from_slice(&start.to_be_bytes());
        data[ENTRY + 8..].copy_from_slice(&end.to_be_bytes());
        timeout(WAIT, async {
            let mut io = connect(&self.socket, self.id, GET, &data)
                .await
                .map_err(io::Error::other)?;
            if io.read_u8().await? != 1 {
                return Err(io::Error::other("required remote SST unavailable"));
            }
            Ok(io)
        })
        .await?
    }

    // Called on the existing, bounded blocking pool for background promotion.
    pub fn reader(&self) -> io::Result<std::os::unix::net::UnixStream> {
        let stream = Handle::current()
            .block_on(self.open(0, self.size))?
            .into_std()?;
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(WAIT))?;
        Ok(stream)
    }
}

fn entry(bytes: &[u8]) -> Result<(&str, u64)> {
    let name = std::str::from_utf8(&bytes[..NAME])?;
    let size = u64::from_be_bytes(bytes[NAME..ENTRY].try_into()?);
    ensure!(valid_name(name) && size > 0, "invalid hold");
    Ok((name, size))
}

pub(super) async fn dispatch(state: Arc<PathBuf>, id: u128, mut io: UnixStream) -> Result<()> {
    same_user(&io)?;
    let mut header = [0; 21];
    timeout(WAIT, io.read_exact(&mut header)).await??;
    ensure!(
        &header[..4] == MAGIC && header[4..20] == id.to_be_bytes(),
        "wrong gateway"
    );
    let held = state.join(".local-wal/objects/held");
    match header[20] {
        MOVE => migration::forward(&state, io).await,
        CHECK => {
            let count = timeout(WAIT, io.read_u32()).await?? as usize;
            ensure!((1..=MAX_FILES).contains(&count), "invalid hold count");
            let mut buf = vec![0; count * ENTRY];
            timeout(WAIT, io.read_exact(&mut buf)).await??;
            let valid = tokio::task::spawn_blocking(move || -> Result<bool> {
                for item in buf.chunks_exact(ENTRY) {
                    let (name, size) = entry(item)?;
                    if !fs::symlink_metadata(held.join(name))
                        .is_ok_and(|m| m.is_file() && m.len() == size)
                    {
                        return Ok(false);
                    }
                }
                Ok(true)
            })
            .await??;
            io.write_u8(valid as u8).await?;
            Ok(())
        }
        GET => {
            let mut buf = [0; ENTRY + 16];
            timeout(WAIT, io.read_exact(&mut buf)).await??;
            let (name, size) = entry(&buf)?;
            let start = u64::from_be_bytes(buf[ENTRY..ENTRY + 8].try_into()?);
            let end = u64::from_be_bytes(buf[ENTRY + 8..].try_into()?);
            ensure!(start <= end && end <= size, "range outside hold");
            use std::os::unix::fs::OpenOptionsExt;
            let path = held.join(name);
            let file = tokio::task::spawn_blocking(move || -> io::Result<File> {
                let f = File::options()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW)
                    .open(path)?;
                let meta = f.metadata()?;
                if !meta.is_file() || meta.len() != size {
                    return Err(io::Error::other("invalid SST hold"));
                }
                Ok(f)
            })
            .await?;
            let Ok(file) = file else {
                io.write_u8(0).await?;
                return Ok(());
            };
            let mut file = tokio::fs::File::from_std(file);
            if start != 0 {
                file.seek(SeekFrom::Start(start)).await?;
            }
            io.write_u8(1).await?;
            let mut remaining = end - start;
            let mut chunk = vec![0; remaining.min(CHUNK as u64) as usize];
            while remaining > 0 {
                let n = chunk.len().min(remaining as usize);
                file.read_exact(&mut chunk[..n]).await?;
                timeout(WAIT, io.write_all(&chunk[..n])).await??;
                remaining -= n as u64;
            }
            Ok(())
        }
        _ => anyhow::bail!("unknown gateway request"),
    }
}

pub(crate) fn run(state: &Path, path: &Path) -> Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let state = Arc::new(state.canonicalize()?);
            let id = migration::store_id(&state).await?;
            fs::create_dir_all(state.join(".local-wal/peers"))?;
            let listener = UnixListener::bind(path).context("bind private volume gateway")?;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
            println!("bucket {id:032x}");
            let mut sessions = JoinSet::new();
            let mut stop =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
            let interrupt = tokio::signal::ctrl_c();
            tokio::pin!(interrupt);
            loop {
                tokio::select! {
                    _ = stop.recv() => break,
                    _ = &mut interrupt => break,
                    Some(done) = sessions.join_next(), if !sessions.is_empty() => { done?; },
                    pair = listener.accept(), if sessions.len() < 32 => {
                        let (io,_) = pair?;
                        let state = state.clone();
                        sessions.spawn(async move {
                            if let Err(e) = dispatch(state,id,io).await {
                                tracing::warn!("volume gateway: {e:#}");
                            }
                        });
                    }
                }
            }
            drop(listener);
            fs::remove_file(path)?;
            while let Some(done) = sessions.join_next().await {
                done?;
            }
            Ok(())
        })
}

#[cfg(test)]
mod tests {
    use super::super::{
        replica::{Grant, ImportStore, Region},
        tests::Scratch,
    };
    use super::*;
    use greff_wal::slatedb::object_store::{ObjectStoreExt, path::Path as ObjectPath};
    use std::os::unix::fs::symlink;
    use std::sync::atomic::AtomicUsize;

    // Separate state trees. A peer only knows a forwarded socket.
    struct Server {
        task: JoinHandle<()>,
        id: u128,
        path: PathBuf,
        calls: Arc<AtomicUsize>,
    }

    impl Drop for Server {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    impl Server {
        async fn start(root: &Path) -> Result<Self> {
            let id = migration::store_id(root).await?;
            let path = root.join("gate");
            let listener = UnixListener::bind(&path)?;
            let state = Arc::new(root.to_owned());
            let calls = Arc::new(AtomicUsize::new(0));
            let count = calls.clone();
            let task = tokio::spawn(async move {
                let mut sessions = JoinSet::new();
                loop {
                    tokio::select! {
                        Some(done)=sessions.join_next(), if !sessions.is_empty()=> { done.unwrap(); }
                        pair=listener.accept()=> {
                            let (io,_) = pair.unwrap();
                            count.fetch_add(1,Ordering::Relaxed);
                            let state=state.clone();
                            sessions.spawn(async move {let _=dispatch(state,id,io).await;});
                        }
                    }
                }
            });
            Ok(Self {
                task,
                id,
                path,
                calls,
            })
        }
        fn link(&self, root: &Path) -> Result<()> {
            let link = socket(root, self.id);
            fs::create_dir_all(link.parent().unwrap())?;
            symlink(&self.path, link)?;
            Ok(())
        }
    }

    async fn handoff(from: &Path, to: u128) -> Result<()> {
        let dir = from.to_owned();
        tokio::task::spawn_blocking(move || move_to_peer(&dir, to, "vault", "data")).await?
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn onward_move_needs_direct_origin_and_survives_middle_store_loss() -> Result<()> {
        let (a, b, c) = (Scratch::new(), Scratch::new(), Scratch::new());
        let (ga, gb, gc) = tokio::try_join!(
            Server::start(a.path()),
            Server::start(b.path()),
            Server::start(c.path())
        )?;
        gb.link(a.path())?;
        gc.link(b.path())?;
        let src = Store::open(a.path(), false).await?;
        src.cell.create("vault", "data", 8 << 20).await?;
        let disk = src.cell.attach("vault", "data").await?;
        disk.commit(disk.own(&[(0, &[39; BLOCK * 3])])?).await?;
        drop(disk);
        src.close().await?;
        // B has no route back to A. A must retain authority.
        assert!(handoff(a.path(), gb.id).await.is_err());
        let src = Store::open(a.path(), false).await?;
        src.cell.attach("vault", "data").await?;
        src.close().await?;
        // A socket pointed at a different bucket also fails closed.
        fs::create_dir_all(b.path().join(".local-wal/peers"))?;
        let wrong = socket(b.path(), ga.id);
        symlink(&gc.path, &wrong)?;
        assert!(handoff(a.path(), gb.id).await.is_err());
        fs::remove_file(wrong)?;
        ga.link(b.path())?;
        handoff(a.path(), gb.id).await?;
        handoff(a.path(), gb.id).await?;
        assert!(handoff(b.path(), gc.id).await.is_err());
        ga.link(c.path())?;
        handoff(b.path(), gc.id).await?;
        drop(gb);
        drop(b);
        let dst = Store::open(c.path(), false).await?;
        let disk = dst.cell.attach("vault", "data").await?;
        let calls = ga.calls.load(Ordering::Relaxed);
        assert_eq!(disk.page(1).await?.unwrap()[0], 39);
        assert!(ga.calls.load(Ordering::Relaxed) > calls);
        disk.commit(disk.own(&[(512, &[66; 512])])?).await?;
        drop(disk);
        dst.close().await?;
        let dst = Store::open(c.path(), false).await?;
        let disk = dst.cell.attach("vault", "data").await?;
        let row = disk.page(0).await?.unwrap();
        assert_eq!((row[0], row[512]), (39, 66));
        assert_eq!(disk.durable_token(), 2_u64.to_be_bytes());
        drop(disk);
        dst.close().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn peer_windows_coalesce_clip_and_promote_across_mounts() -> Result<()> {
        let (a, b) = (Scratch::new(), Scratch::new());
        let server = Server::start(a.path()).await?;
        server.link(b.path())?;
        let name = "01M9P960GJ1JNG5J5AQQWG0000.sst";
        let held = a.path().join(".local-wal/objects/held");
        fs::create_dir_all(&held)?;
        let payload: Vec<u8> = (0..(1 << 20) + 61).map(|i| (i % 241) as u8).collect();
        fs::write(held.join(name), &payload)?;
        let root = b.path().join(".local-wal/objects");
        fs::create_dir_all(&root)?;
        let region = Arc::new(Region::new(root));
        let mount = || async {
            ImportStore::open(
                region.clone(),
                server.id,
                &[Grant {
                    name: name.into(),
                    source: PathBuf::new(),
                    size: payload.len() as u64,
                }],
                "test/manifest".into(),
                Bytes::new(),
                false,
            )
            .await
        };
        let (first, second) = tokio::try_join!(mount(), mount())?;
        let path = ObjectPath::from(format!("{PREFIX}/compacted/{name}"));
        let start = (128 << 10) - 15;
        let (x, y) = tokio::try_join!(
            first.get_range(&path, start..start + 4096),
            second.get_range(&path, 70000..71234)
        )?;
        assert_eq!(&x[..], &payload[start as usize..start as usize + 4096]);
        assert_eq!(&y[..], &payload[70000..71234]);
        assert_eq!(server.calls.load(Ordering::Relaxed), 1);
        assert_eq!(
            &first.get_range(&path, (1 << 20)..(1 << 20) + 61).await?[..],
            &payload[1 << 20..]
        );
        let held_file = held.join(name);
        fs::rename(&held_file, held.join("offline"))?;
        assert!(second.get_range(&path, 400000..404096).await.is_err());
        fs::rename(held.join("offline"), &held_file)?;
        assert_eq!(
            &second.get_range(&path, 400000..404096).await?[..],
            &payload[400000..404096]
        );
        for i in 0..8u64 {
            let reader = if i % 2 == 0 { &first } else { &second };
            reader.get_range(&path, (i << 16)..((i + 1) << 16)).await?;
        }
        region.join().await;
        assert_eq!(region.copies.load(Ordering::Relaxed), 1);
        fs::remove_file(held_file)?;
        let calls = server.calls.load(Ordering::Relaxed);
        assert_eq!(
            &second.get_range(&path, 810000..820000).await?[..],
            &payload[810000..820000]
        );
        assert_eq!(server.calls.load(Ordering::Relaxed), calls);
        Ok(())
    }
}
