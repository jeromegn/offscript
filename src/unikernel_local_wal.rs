//! Opt-in, single-host volume store. One cell, WAL peer and compactor per deploy.
//! This is a different namespace from the file backend, with explicit creation.
use std::{
    fs::{self, File},
    io,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use greff_wal::{
    CellConfig, CellId, LocalTransport, PeerService, PeerSlot, PeerStore, PeerStoreOptions,
    QuorumWal, QuorumWalOptions,
    slatedb::{
        Db, GarbageCollectorBuilder, Settings, SpillOptions, TenantId, WriteBatch,
        config::{
            CompactorOptions, FlushOptions, FlushType, GarbageCollectorDirectoryOptions,
            GarbageCollectorOptions,
        },
        object_store::{ObjectStore, local::LocalFileSystem},
    },
};
use offscript_unikernel_vmm::{
    nvme_backend::{NvmeBlockBackend, ReadCompletion, StoragePoll},
    nvme_emu::NvmeDisk,
};
use sha2::{Digest, Sha256};
use tokio::{runtime::Handle, sync::oneshot, task::JoinHandle};

#[cfg(test)]
mod fork_probe;
mod gateway;
mod migration;
mod mmap_block_cache;
mod replica;
mod replica_window;
pub(crate) use gateway::run as run_gateway;
use greff_wal::slatedb::db_cache::{
    SplitCache,
    foyer::{FoyerCache, FoyerCacheOptions},
};
pub(crate) use migration::{Unavailable, move_to_peer, move_volume};
use mmap_block_cache::MmapBlockCache;

use crate::unikernel_package::deploy::{NvmeDiskRequest, ProvidedDisk};

const PREFIX: &str = "volumes-v1";
const BLOCK: usize = 4096;
const META: u64 = u64::MAX;
const HEADER: [u8; 8] = META.to_be_bytes();
// Time to start a best-effort commit. Explicit NVMe flushes bypass the timer.
const WRITEBACK_DELAY: Duration = Duration::from_millis(10);

pub(crate) struct Store {
    cell: Arc<Cell>,
    stop: oneshot::Sender<()>,
    publisher: JoinHandle<()>,
    blocks: Arc<MmapBlockCache>,
    #[cfg(test)]
    peer: std::sync::Weak<PeerStore>,
    #[cfg(test)]
    peer_config: CellConfig,
}

struct Cell {
    db: Db,
    runtime: Handle,
    _exclusive: File,
    access: migration::Access,
    identity: tokio::sync::OnceCell<u128>,
    region: Arc<replica::Region>,
    cache: Arc<dyn greff_wal::slatedb::db_cache::DbCache>,
}

// Follow Greff's embedded cell configuration. Notifications let the worker
// start when L0 changes, even with a long external manifest poll interval.
// Keep a separate, hard bound on the RAM waiting for L0 publication.
fn cell_settings() -> Settings {
    let mut compactor = CompactorOptions {
        quiet_embedded: true,
        poll_interval: Duration::from_secs(1),
        max_concurrent_compactions: 2,
        ..Default::default()
    };
    // Early freezes can produce more L0 files. Merge at least six sources
    // to reduce repeat uploads. Keep the eight-source maximum.
    compactor
        .scheduler_options
        .insert("min_compaction_sources".into(), "6".into());
    if let Some(worker) = &mut compactor.worker {
        worker.compactions_poll_interval = compactor.poll_interval;
        worker.max_concurrent_compactions = compactor.max_concurrent_compactions;
        worker.max_subcompactions = 2;
        worker.max_sst_size = 32 << 20;
        worker.min_spliced_sst_size = 8 << 20;
    }
    Settings {
        flush_interval: None,
        garbage_collector_options: None,
        max_unflushed_bytes: 96 << 20,
        l0_compaction_trigger: Some(12),
        l0_max_ssts: 20,
        l0_max_ssts_per_key: 20,
        l0_flush_parallelism: 2,
        compactor_options: Some(compactor),
        ..Default::default()
    }
}

// All cells using this directory share capacity, including cells in other processes.
// Opening a cell creates no spill files. SlateDB only allocates them under pressure.
fn spill_options() -> Result<Option<SpillOptions>> {
    fn bytes(name: &str, default: u64) -> Result<u64> {
        match std::env::var(name) {
            Ok(raw) => raw
                .parse()
                .with_context(|| format!("{name} must be a byte count")),
            Err(std::env::VarError::NotPresent) => Ok(default),
            Err(e) => Err(e).context(name.to_owned()),
        }
    }
    let max = bytes("OFFSCRIPT_SPILL_MAX_BYTES", 4 << 30)?;
    if max == 0 {
        return Ok(None);
    }
    let dir = match std::env::var_os("OFFSCRIPT_SPILL_DIR") {
        Some(dir) => dir.into(),
        None => match crate::unikernel_vm::resolve_cache_dir(None) {
            Ok(dir) => dir.join("spill"),
            Err(_) => return Ok(None),
        },
    };
    let mut options = SpillOptions::new(dir, max);
    options.min_free_disk_bytes = bytes("OFFSCRIPT_SPILL_MIN_FREE_BYTES", 1 << 30)?;
    Ok(Some(options))
}

impl Store {
    pub(crate) async fn open(state: &Path, create: bool) -> Result<Self> {
        Self::open_with(state, create, QuorumWalOptions::default().max_wal_age).await
    }

    async fn open_with(state: &Path, create: bool, age: Duration) -> Result<Self> {
        let mut settings = cell_settings();
        settings.spill = spill_options()?;
        Self::open_configured(state, create, age, settings).await
    }

    async fn open_configured(
        state: &Path,
        create: bool,
        age: Duration,
        settings: Settings,
    ) -> Result<Self> {
        settings.validate()?;
        let root = state.join(".local-wal");
        if create {
            fs::create_dir_all(&root)?;
            File::open(state)?.sync_all()?;
        }
        let lock = File::open(&root).with_context(|| {
            format!(
                "open {} (use vm volume create --local-wal first)",
                root.display()
            )
        })?;
        lock.try_lock().context("exclusive local WAL cell lock")?;
        let dir = root.join("objects");
        let wal_dir = root.join("peer");
        ensure!(
            dir.exists() == wal_dir.exists(),
            "local WAL cell is missing its objects or peer directory"
        );
        if !dir.exists() {
            ensure!(create, "local WAL cell has not been initialized");
            fs::create_dir(&dir)?;
            fs::create_dir(&wal_dir)?;
            lock.sync_all()?;
        }
        let objects: Arc<dyn ObjectStore> =
            Arc::new(LocalFileSystem::new_with_prefix(&dir)?.with_fsync(true));
        let peer = Arc::new(PeerStore::open_with_options(
            wal_dir,
            PeerStoreOptions::default().with_append_log(true),
        )?);
        // The endpoint is a stable label (the encoded Ed25519 base point).
        // LocalTransport never binds a socket. PEER supplies the real disk identity.
        let mut label = [0x66; 32];
        label[0] = 0x58;
        let config = CellConfig::new(
            CellId::new(PREFIX)?,
            vec![PeerSlot {
                endpoint_id: (&label).try_into()?,
                addrs: vec![],
                expected_peer_id: peer.peer_id(),
            }],
        )?;
        // Shared across all tenants. Keep a second worker for reads while
        // the serialized writer waits on the device.
        let transport =
            LocalTransport::new(Arc::new(PeerService::with_io_workers(peer.clone(), 2)));
        let wal = QuorumWal::with_transports(
            config,
            vec![Arc::new(transport)],
            QuorumWalOptions {
                flush_interval: None,
                max_wal_age: age,
                ..Default::default()
            },
        )?
        .with_database_store(objects.clone(), PREFIX);
        // Match Greff's WAL-only collector. Older checkpoint references
        // still pin the prefix. Leave the SST/manifest collector alone.
        let gc = GarbageCollectorBuilder::new(PREFIX, objects.clone())
            .with_options(GarbageCollectorOptions {
                wal_options: Some(GarbageCollectorDirectoryOptions {
                    interval: Some(Duration::from_secs(60)),
                    min_age: Duration::from_secs(60),
                    dry_run: false,
                }),
                ..Default::default()
            })
            .with_wal_gc(Arc::new(wal.gc()));
        // One cache namespace for this cell. SST ids and immutable block
        // offsets identify entries across clean opens and crash recovery.
        let cache_dir = root.join("block-cache");
        let blocks = Arc::new(
            tokio::task::spawn_blocking(move || {
                MmapBlockCache::open(cache_dir, 32 << 20, true, true)
            })
            .await??,
        );
        let cache = SplitCache::new()
            .with_block_cache(Some(blocks.clone()))
            .with_meta_cache(Some(Arc::new(FoyerCache::new_with_opts(
                FoyerCacheOptions {
                    max_capacity: 4 << 20,
                    shards: 4,
                },
            ))))
            .build();
        let cache = Arc::new(cache);
        let db = Db::builder(PREFIX, objects)
            .with_settings(settings)
            .with_adaptive_memtable_freeze(true)
            .with_db_cache(cache.clone(), 1)
            .with_gc_builder(gc)
            .with_wal_writer(Box::new(wal.writer_init()))
            .build()
            .await?;
        let cell = Arc::new(Cell {
            db,
            runtime: Handle::current(),
            _exclusive: lock,
            access: Default::default(),
            identity: Default::default(),
            region: Arc::new(replica::Region::new(dir.canonicalize()?)),
            cache,
        });
        let (stop, rx) = oneshot::channel();
        let publisher = tokio::spawn(publish_after_age(cell.clone(), age, rx));
        Ok(Self {
            cell,
            stop,
            publisher,
            blocks,
            #[cfg(test)]
            peer: Arc::downgrade(&peer),
            #[cfg(test)]
            peer_config: wal.cell().clone(),
        })
    }

    pub(crate) async fn close(self) -> Result<()> {
        let _ = self.stop.send(());
        let joined = self.publisher.await;
        self.cell.region.join().await;
        // SlateDB's normal close also publishes any remaining memtable.
        let db = self.cell.db.close().await;
        // with_db_cache borrows the cache. Only close it once the writer,
        // background jobs and compactor have finished using the mappings.
        let cache = self.blocks.close_async().await;
        db?;
        cache.context("close local WAL block cache")?;
        joined?;
        Ok(())
    }

    pub(crate) fn factory(
        &self,
    ) -> impl Fn(&NvmeDiskRequest<'_>) -> Result<ProvidedDisk> + Send + Sync + 'static {
        let cell = self.cell.clone();
        // Deploy holds the volume attach lock and calls the factory on a blocking worker.
        move |req| {
            let disk = cell.runtime.block_on(cell.attach(req.app, req.volume))?;
            Ok(ProvidedDisk {
                disk: NvmeDisk::from_backend_with_writeback(
                    disk,
                    cell.runtime.clone(),
                    WRITEBACK_DELAY,
                )?,
            })
        }
    }
}

// The Greff age check runs during a *write*. Drive one timer for the shared
// cell from its durability watermark, including WAL replay after a restart.
// Later writes never move the deadline. No timers run here for a clean cell.
async fn publish_after_age(cell: Arc<Cell>, age: Duration, mut stop: oneshot::Receiver<()>) {
    let mut changes = cell.db.subscribe();
    loop {
        let pending = {
            let status = changes.borrow_and_update();
            if status.close_reason.is_some() {
                return;
            }
            status.durable_seq > status.current_manifest.last_l0_seq()
        };
        if !pending {
            tokio::select! {
                _ = &mut stop => return,
                event = changes.changed() => if event.is_err() { return; },
            }
            continue;
        }
        tokio::select! {
            _ = &mut stop => return,
            _ = tokio::time::sleep(age) => {}
        }
        let dirty = {
            let status = changes.borrow();
            status.durable_seq > status.current_manifest.last_l0_seq()
        };
        if dirty
            && let Err(e) = cell
                .db
                .flush_with_options(FlushOptions {
                    flush_type: FlushType::MemTable,
                })
                .await
        {
            eprintln!("local WAL publication failed (data still requires WAL recovery): {e}");
        }
    }
}

impl Cell {
    async fn create(&self, app: &str, name: &str, size: u64) -> Result<()> {
        let logical = Key::new(app, name);
        let _lease = self.access.attach(logical)?;
        ensure!(
            self.db.tenant(logical.0).get(HEADER).await?.is_none(),
            "local WAL volume {app}/{name} already exists"
        );
        let mut batch = WriteBatch::new();
        batch
            .tenant(logical.0)
            .put(&HEADER, Bytes::copy_from_slice(&metadata(size, 0)))?;
        self.commit(batch).await
    }

    async fn commit(&self, batch: WriteBatch) -> Result<()> {
        let handle = self.db.write(batch).await?;
        // request_flush groups concurrent callers. No coalescing sleep or
        // quorum round trip per sector. Check this batch's own durable sequence.
        self.db.flush().await?;
        handle.await_durable().await?;
        Ok(())
    }

    async fn attach(self: &Arc<Self>, app: &str, name: &str) -> Result<Disk> {
        let key = Key::new(app, name);
        let lease = self.access.attach(key)?;
        let meta = self.db.tenant(key.0).get(HEADER).await?.with_context(|| format!(
            "missing local WAL volume {app}/{name}, create with vm volume create {app} --local-wal --name {name} --size-mb MB"
        ))?;
        let (key, meta, imports) = migration::resolve(self, key, meta).await?;
        let (size, token) = decode_metadata(&meta)?;
        Ok(Disk(Arc::new(Attachment {
            cell: self.clone(),
            lease,
            imports,
            key,
            size,
            token: AtomicU64::new(token),
        })))
    }

    async fn page(&self, key: Key, index: u64) -> Result<Option<Bytes>> {
        let value = self.db.tenant(key.0).get(index.to_be_bytes()).await?;
        ensure!(
            value.as_ref().is_none_or(|b| b.len() == BLOCK),
            "invalid local WAL block length"
        );
        Ok(value)
    }
}

impl Disk {
    async fn page(&self, index: u64) -> Result<Option<Bytes>> {
        self.lease.observe(index);
        let page = self.cell.page(self.key, index).await?;
        if page.is_some() {
            return Ok(page);
        }
        for run in &self.imports {
            if let Some(page) = run.get(index).await? {
                return Ok(Some(page));
            }
        }
        Ok(None)
    }

    async fn read(&self, mut off: u64, mut buf: &mut [u8]) -> Result<()> {
        while !buf.is_empty() {
            let start = off as usize % BLOCK;
            let n = buf.len().min(BLOCK - start);
            if let Some(page) = self.page(off / BLOCK as u64).await? {
                buf[..n].copy_from_slice(&page[start..start + n]);
            } else {
                buf[..n].fill(0);
            }
            buf = &mut buf[n..];
            off += n as u64;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key(TenantId);

impl Key {
    fn new(app: &str, name: &str) -> Self {
        Self(
            Sha256::new()
                .chain_update(app)
                .chain_update([0])
                .chain_update(name)
                .finalize()
                .into(),
        )
    }

    // Keep the original physical encoding as an independent test oracle.
    #[cfg(test)]
    fn at(self, index: u64) -> [u8; 40] {
        let mut bytes = [0; 40];
        bytes[..32].copy_from_slice(&self.0);
        bytes[32..].copy_from_slice(&index.to_be_bytes());
        bytes
    }
}

fn decode_metadata(meta: &[u8]) -> Result<(u64, u64)> {
    ensure!(meta.len() == 16, "invalid local WAL volume metadata");
    let size = u64::from_be_bytes(meta[..8].try_into()?);
    let token = u64::from_be_bytes(meta[8..].try_into()?);
    use crate::unikernel_volume::{MAX_VOLUME_MB, MIN_VOLUME_MB};
    ensure!(
        (MIN_VOLUME_MB << 20..=MAX_VOLUME_MB << 20).contains(&size) && size % (1 << 20) == 0,
        "invalid local WAL volume size"
    );
    Ok((size, token))
}

fn metadata(size: u64, token: u64) -> [u8; 16] {
    let mut bytes = [0; 16];
    bytes[..8].copy_from_slice(&size.to_be_bytes());
    bytes[8..].copy_from_slice(&token.to_be_bytes());
    bytes
}

// Pending I/O owns one reference. Keep the read plan and the token in
// the same allocation so a submission never copies a key or clones readers.
#[derive(Clone)]
struct Disk(Arc<Attachment>);

impl std::ops::Deref for Disk {
    type Target = Attachment;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

struct Attachment {
    lease: migration::Lease,
    imports: Box<[migration::Run]>,
    cell: Arc<Cell>,
    key: Key,
    size: u64,
    token: AtomicU64,
}

impl Disk {
    fn check(&self, off: u64, len: usize) -> io::Result<()> {
        if off
            .checked_add(len as u64)
            .is_none_or(|end| end > self.size)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "local WAL access beyond volume",
            ));
        }
        Ok(())
    }

    // Runs borrow the emulator overlay only until poll_commit_batch returns.
    // Take ownership once and pass complete blocks on to SlateDB as Bytes.
    fn own(&self, runs: &[(u64, &[u8])]) -> io::Result<Vec<(u64, Bytes)>> {
        let mut owned = Vec::with_capacity(runs.len());
        let mut end = 0;
        for &(off, data) in runs {
            self.check(off, data.len())?;
            if off < end {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "unsorted or overlapping writes",
                ));
            }
            end = off + data.len() as u64;
            if !data.is_empty() {
                owned.push((off, Bytes::copy_from_slice(data)));
            }
        }
        Ok(owned)
    }

    async fn commit(&self, runs: Vec<(u64, Bytes)>) -> Result<()> {
        if runs.is_empty() {
            return Ok(());
        }
        let mut batch = WriteBatch::new();
        let mut volume = batch.tenant(self.key.0);
        let mut parts = runs.into_iter().peekable();
        while let Some((first, bytes)) = parts.peek_mut() {
            let index = *first / BLOCK as u64;
            let base = index * BLOCK as u64;
            let key = index.to_be_bytes();
            if *first == base && bytes.len() >= BLOCK {
                volume.put(&key, bytes.split_to(BLOCK))?;
                *first += BLOCK as u64;
                if bytes.is_empty() {
                    parts.next();
                }
                continue;
            }
            // A page can have several disjoint updated sectors. Fetch its
            // previous contents once and apply every patch before inserting it.
            let mut page = match self.page(index).await? {
                Some(value) => value.to_vec(),
                None => vec![0; BLOCK],
            };
            while let Some((off, bytes)) = parts.peek_mut() {
                if *off >= base + BLOCK as u64 {
                    break;
                }
                let start = (*off - base) as usize;
                let n = bytes.len().min(BLOCK - start);
                page[start..start + n].copy_from_slice(&bytes.split_to(n));
                *off += n as u64;
                if bytes.is_empty() {
                    parts.next();
                }
            }
            volume.put(&key, page.into())?;
        }
        // One VM owns the volume. The emulator serializes commits, including
        // overlay spills. A failed flush leaves the overlay and token intact.
        let next = self
            .token
            .load(Ordering::Acquire)
            .checked_add(1)
            .context("volume token exhausted")?;
        volume.put(&HEADER, Bytes::copy_from_slice(&metadata(self.size, next)))?;
        self.cell.commit(batch).await?;
        self.token.store(next, Ordering::Release);
        Ok(())
    }
}

impl NvmeBlockBackend for Disk {
    type SnapshotToken = [u8; 8];
    fn size(&self) -> u64 {
        self.size
    }

    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
        self.check(off, buf.len())?;
        self.cell
            .runtime
            .block_on(self.read(off, buf))
            .map_err(io::Error::other)
    }

    fn poll_read_at(&self, off: u64, buf: &mut [u8]) -> StoragePoll<ReadCompletion> {
        let len = buf.len();
        if let Err(e) = self.check(off, len) {
            return StoragePoll::Ready(Err(e));
        }
        let disk = self.clone();
        let start = off as usize % BLOCK;
        if len <= BLOCK - start {
            // A memtable hit can fill guest memory without parking the VM,
            // allocating a result buffer or scheduling another CPU slice.
            let mut lookup = Box::pin(async move { disk.page(off / BLOCK as u64).await });
            let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
            let copy = move |page: Option<Bytes>, out: &mut [u8]| match page {
                Some(page) => out.copy_from_slice(&page[start..start + len]),
                None => out.fill(0),
            };
            if let std::task::Poll::Ready(result) = lookup.as_mut().poll(&mut cx) {
                return StoragePoll::Ready(
                    result
                        .map(|page| {
                            copy(page, buf);
                            ReadCompletion::FilledInPlace
                        })
                        .map_err(io::Error::other),
                );
            }
            return StoragePoll::Pending(Box::pin(async move {
                let page = lookup.await.map_err(io::Error::other)?;
                let mut out = vec![0; len];
                copy(page, &mut out);
                Ok(ReadCompletion::Bytes(out))
            }));
        }
        StoragePoll::Pending(Box::pin(async move {
            let mut buf = vec![0; len];
            disk.read(off, &mut buf).await.map_err(io::Error::other)?;
            Ok(ReadCompletion::Bytes(buf))
        }))
    }

    fn commit_batch(&mut self, runs: &[(u64, &[u8])]) -> io::Result<()> {
        self.cell
            .runtime
            .block_on(self.commit(self.own(runs)?))
            .map_err(io::Error::other)
    }

    fn poll_commit_batch(&mut self, runs: &[(u64, &[u8])]) -> StoragePoll<()> {
        let runs = match self.own(runs) {
            Err(e) => return StoragePoll::Ready(Err(e)),
            Ok(runs) => runs,
        };
        let disk = self.clone();
        StoragePoll::Pending(Box::pin(async move {
            disk.commit(runs).await.map_err(io::Error::other)
        }))
    }

    fn durable_token(&self) -> [u8; 8] {
        self.token.load(Ordering::Acquire).to_be_bytes()
    }

    fn rewind_to_token(&mut self, token: &[u8]) -> io::Result<()> {
        if token != self.durable_token() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "local WAL cannot rewind durable writes",
            ));
        }
        Ok(())
    }
}

pub(crate) fn create_volume(state: &Path, app: &str, name: &str, mb: u64) -> Result<()> {
    use crate::unikernel_volume::{MAX_VOLUME_MB, MIN_VOLUME_MB};
    crate::unikernel_package::validate_app_name(app)?;
    crate::unikernel_volume::validate_volume_name(name)?;
    ensure!(
        (MIN_VOLUME_MB..=MAX_VOLUME_MB).contains(&mb),
        "--size-mb must be between {MIN_VOLUME_MB} and {MAX_VOLUME_MB}"
    );
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?
        .block_on(async {
            let store = Store::open(state, true).await?;
            let result = store.cell.create(app, name, mb << 20).await;
            let closed = store.close().await;
            result.and(closed)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use greff_wal::slatedb::config::CloseOptions;
    use std::time::Instant;
    use tokio::time::{sleep, timeout};

    pub(super) struct Scratch(std::path::PathBuf);
    impl Scratch {
        pub(super) fn path(&self) -> &Path {
            &self.0
        }
        pub(super) fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "offscript-local-wal-{:016x}",
                rand::random::<u64>()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    async fn published(db: &Db, seq: u64) {
        let mut change = db.subscribe();
        timeout(
            Duration::from_secs(30),
            change.wait_for(|status| status.current_manifest.last_l0_seq() >= seq),
        )
        .await
        .expect("waiting for L0 publication")
        .unwrap();
    }

    // Measure the peer's payload after durable commits. Exclude creation and final publication.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "measures synced local WAL traffic"]
    async fn measure_volume_commits() -> Result<()> {
        let dir = Scratch::new();
        let store = Store::open(dir.path(), true).await?;
        let peer = store.peer.upgrade().context("peer dropped")?;
        let id = CellId::new(PREFIX)?;
        let mut disks = Vec::new();
        for i in 0..8 {
            let name = format!("volume-{i}");
            store.cell.create(&name, "data", 8 << 20).await?;
            disks.push(store.cell.attach(&name, "data").await?);
        }
        for (writers, size) in [(1, 512), (1, BLOCK), (1, 16 * BLOCK), (8, BLOCK)] {
            let last = peer.list(&id, 0, 512)?.entries.last().unwrap().wal_id;
            let mut times = Vec::new();
            for round in 0..16 {
                let bytes = Bytes::from(vec![round; size]);
                let start = Instant::now();
                futures_util::future::try_join_all(
                    disks[..writers]
                        .iter()
                        .map(|disk| disk.commit(vec![(0, bytes.clone())])),
                )
                .await?;
                times.push(start.elapsed().as_micros());
            }
            times.sort_unstable();
            let entries = peer.list(&id, last, 512)?.entries;
            let payload: u64 = entries.iter().map(|e| e.len).sum();
            for disk in &disks[..writers] {
                assert_eq!(disk.page(0).await?.unwrap()[0], 15);
            }
            eprintln!(
                "wal-sample {writers} {size} {} {payload} {} {}",
                entries.len(),
                times[8],
                times[15]
            );
        }
        drop((peer, disks));
        store.close().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cold_follower_reads_wal_before_object_publication() -> Result<()> {
        use greff_wal::slatedb::{DbReader, DbReaderMode, config::DbReaderOptions};

        let dir = Scratch::new();
        let store = Store::open(&dir.0, true).await?;
        let db = &store.cell.db;
        store.cell.create("app", "data", 8 << 20).await?;
        let disk = store.cell.attach("app", "data").await?;
        let key = disk.key.at(0);
        let write = async |value| disk.commit(disk.own(&[(0, &[value; BLOCK])])?).await;
        write(1).await?;
        db.flush_with_options(FlushOptions {
            flush_type: FlushType::MemTable,
        })
        .await?;
        let published = db.manifest().last_l0_seq();
        write(2).await?;
        let ack = db.last_committed_seq();
        assert!(ack > published);

        // Independent WAL client and object store handle. Only the backing
        // files and peer are shared with the live writer, never its caches.
        let objects: Arc<dyn ObjectStore> = Arc::new(LocalFileSystem::new_with_prefix(
            dir.0.join(".local-wal/objects"),
        )?);
        let service = Arc::new(PeerService::with_io_workers(
            store.peer.upgrade().unwrap(),
            1,
        ));
        let wal = QuorumWal::with_transports(
            store.peer_config.clone(),
            vec![Arc::new(LocalTransport::new(service.clone()))],
            QuorumWalOptions::default(),
        )?
        .with_database_store(objects.clone(), PREFIX);
        let open = |skip_wal_replay| {
            DbReader::builder(PREFIX, objects.clone())
                .with_reader_mode(DbReaderMode::FollowLatest)
                .with_db_cache_disabled()
                .with_options(DbReaderOptions {
                    skip_wal_replay,
                    ..Default::default()
                })
                .with_wal_reader(Arc::new(wal.reader()))
        };
        let control = open(true).build().await?;
        assert_eq!(control.get(key).await?.as_deref(), Some(&[1; BLOCK][..]));
        assert_eq!(service.metrics().read_requests.load(Ordering::Relaxed), 0);
        control.close().await?;

        let follower = open(false).build().await?;
        assert_eq!(follower.get(key).await?.as_deref(), Some(&[2; BLOCK][..]));
        assert!(follower.last_committed_seq() >= ack);
        assert!(service.metrics().read_requests.load(Ordering::Relaxed) > 0);
        write(3).await?;
        follower.refresh().await?;
        assert_eq!(follower.get(key).await?.as_deref(), Some(&[3; BLOCK][..]));
        assert!(follower.last_committed_seq() >= db.last_committed_seq());
        assert_eq!(db.manifest().last_l0_seq(), published);
        assert_eq!(service.metrics().fence_requests.load(Ordering::Relaxed), 0);
        follower.close().await?;
        store.close().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn published_blocks_survive_cache_reopen_and_eviction() -> Result<()> {
        let dir = Scratch::new();
        let store = Store::open(&dir.0, true).await?;
        store.cell.create("app", "data", 8 << 20).await?;
        let disk = store.cell.attach("app", "data").await?;
        let data = vec![37; BLOCK * 4];
        disk.commit(disk.own(&[(0, &data)])?).await?;
        drop(disk);
        store.close().await?;

        let store = Store::open(&dir.0, false).await?;
        assert!(store.blocks.recovered_from_index_snapshot());
        let disk = store.cell.attach("app", "data").await?;
        let before = store.blocks.disk_read_ios();
        let mut out = vec![0; data.len()];
        disk.read(0, &mut out).await?;
        assert_eq!(out, data);
        assert!(store.blocks.disk_read_ios() > before);
        store.blocks.clear();
        out.fill(0);
        disk.read(0, &mut out).await?;
        assert_eq!(out, data);
        disk.commit(disk.own(&[(0, &[99; BLOCK])])?).await?;
        disk.read(0, &mut out).await?;
        assert_eq!(&out[..BLOCK], &[99; BLOCK]);
        assert_eq!(&out[BLOCK..], &data[BLOCK..]);
        drop(disk);
        store.close().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn spill_survives_loss_of_scratch_on_local_peer() -> Result<()> {
        let dir = Scratch::new();
        let scratch = dir.path().join("scratch");
        let mut settings = cell_settings();
        settings.compactor_options = None;
        settings.l0_compaction_trigger = None;
        settings.l0_max_ssts = 1;
        settings.l0_max_ssts_per_key = 1;
        settings.l0_sst_size_bytes = 64 << 10;
        settings.max_unflushed_bytes = 192 << 10;
        settings.spill = Some(SpillOptions::new(&scratch, 4 << 20));
        let store =
            Store::open_configured(dir.path(), true, Duration::from_secs(600), settings).await?;
        for app in ["a", "b"] {
            store.cell.create(app, "data", 8 << 20).await?;
        }
        let a = store.cell.attach("a", "data").await?;
        let b = store.cell.attach("b", "data").await?;
        // Publish only the creation records. A WAL acknowledgement can precede
        // manifest publication, so wait for the single L0 slot to fill first.
        timeout(
            Duration::from_secs(15),
            store.cell.db.flush_with_options(FlushOptions {
                flush_type: FlushType::MemTable,
            }),
        )
        .await??;
        assert_eq!(store.cell.db.manifest().l0().len(), 1);
        let frontier = store.cell.db.manifest().last_l0_seq();
        let data = vec![42; 64 << 10];
        timeout(Duration::from_secs(15), async {
            for i in 0..8 {
                a.commit(a.own(&[(i * 65536, &data)])?).await?;
            }
            b.commit(b.own(&[(0, &[71; BLOCK])])?).await?;
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        assert!(store.cell.db.spill_stats().unwrap().pending > 0);
        assert_eq!(store.cell.db.manifest().last_l0_seq(), frontier);
        assert_eq!(store.cell.db.manifest().l0().len(), 1);
        let mut buf = vec![0; data.len()];
        a.read(65536, &mut buf).await?;
        assert_eq!(buf, data);
        drop((a, b));
        let _ = store.stop.send(());
        store.publisher.await?;
        store
            .cell
            .db
            .close_for_handoff(Some(FlushType::Wal))
            .await?;
        drop((store.cell, store.blocks));
        fs::remove_dir_all(scratch)?;
        let next = Store::open(dir.path(), false).await?;
        let a = next.cell.attach("a", "data").await?;
        let b = next.cell.attach("b", "data").await?;
        for i in 0..8 {
            a.read(i * 65536, &mut buf).await?;
            assert_eq!(buf, data);
        }
        b.read(0, &mut buf[..BLOCK]).await?;
        assert_eq!(&buf[..BLOCK], &[71; BLOCK]);
        drop((a, b));
        next.close().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn isolated_volumes_survive_wal_only_reopen() -> Result<()> {
        let dir = Scratch::new();
        let store = Store::open(&dir.0, true).await?;
        assert!(Store::open(&dir.0, false).await.is_err());
        assert!(store.cell.attach("absent", "data").await.is_err());
        for app in ["a", "b"] {
            store.cell.create(app, "data", 8 << 20).await?;
        }
        assert!(store.cell.create("a", "data", 4 << 20).await.is_err());
        let mut a = store.cell.attach("a", "data").await?;
        let b = store.cell.attach("b", "data").await?;
        assert!(a.own(&[(a.size - 1, &[0; 2])]).is_err());
        assert!(a.own(&[(2, &[1; 4]), (3, &[2])]).is_err());
        let full = vec![7; 4 << 20];
        tokio::try_join!(
            a.commit(a.own(&[(0, &full)])?),
            b.commit(b.own(&[(0, &[8; 512])])?)
        )?;
        let token = a.durable_token();
        let patches = [
            (0, &[1; 512][..]),
            (1024, &[2; 512][..]),
            (3584, &[3; 5120][..]),
        ];
        match a.poll_commit_batch(&patches) {
            StoragePoll::Pending(f) => f.await?,
            StoragePoll::Ready(r) => r?,
        }
        assert!(a.rewind_to_token(&token).is_err());
        let token = a.durable_token();
        a.rewind_to_token(&token)?;
        assert_eq!(u64::from_be_bytes(token), 2);
        drop((a, b));
        let seq = store.cell.db.last_committed_seq();
        assert!(store.cell.db.manifest().last_l0_seq() < seq);
        let _ = store.stop.send(());
        store.publisher.await?;
        store
            .cell
            .db
            .close_with_options(CloseOptions::default().with_flush_type(None))
            .await?;
        // Simulate a dead process, including releasing its unflushed cache.
        drop((store.cell, store.blocks));

        // No new writes. The watchdog must notice the replayed data too.
        let next = Store::open_with(&dir.0, false, Duration::from_millis(200)).await?;
        let a = next.cell.attach("a", "data").await?;
        let b = next.cell.attach("b", "data").await?;
        assert_eq!(a.durable_token(), token);
        let mut out = vec![0; 3 * BLOCK];
        a.read(0, &mut out).await?;
        let mut expected = vec![7; out.len()];
        for (off, data) in patches {
            expected[off as usize..off as usize + data.len()].copy_from_slice(data);
        }
        assert_eq!(out, expected);
        b.read(0, &mut out).await?;
        assert_eq!(&out[..512], &[8; 512]);
        assert!(out[512..].iter().all(|b| *b == 0));
        published(&next.cell.db, seq).await;
        next.close().await?;
        let previous = b.durable_token();
        assert!(b.commit(b.own(&[(0, &[1; BLOCK])])?).await.is_err());
        assert_eq!(b.durable_token(), previous);
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "wait up to two real WAL collector intervals"]
    async fn measure_retention() -> Result<()> {
        let dir = Scratch::new();
        let store = Store::open(&dir.0, true).await?;
        let start = Instant::now();
        store.cell.create("first", "data", 8 << 20).await?;
        store.cell.create("second", "data", 8 << 20).await?;
        let db = &store.cell.db;
        let id = CellId::new(PREFIX)?;
        let ids = || -> Result<Vec<u64>> {
            Ok(store
                .peer
                .upgrade()
                .context("WAL peer dropped")?
                .list(&id, 0, 64)?
                .entries
                .into_iter()
                .map(|e| e.wal_id)
                .collect())
        };
        let before = ids()?;
        eprintln!("after ack: {before:?}");
        published(db, db.last_committed_seq()).await;
        let cut = db.manifest().replay_after_wal_id();
        eprintln!(
            "published after {:?}, replay_after={cut}, still present={:?}",
            start.elapsed(),
            ids()?
        );
        assert!(before.iter().any(|&i| i < cut));
        timeout(Duration::from_secs(130), async {
            loop {
                let live = ids()?;
                if live.iter().all(|&i| i >= cut) {
                    eprintln!("GC observed at {:?}, remaining={live:?}", start.elapsed());
                    assert!(live.contains(&cut));
                    return Ok::<_, anyhow::Error>(());
                }
                sleep(Duration::from_millis(250)).await;
            }
        })
        .await??;
        store.close().await
    }

    async fn compare_idle(age: Duration, watchdog: bool) -> Result<()> {
        let dir = Scratch::new();
        let store = Store::open_with(&dir.0, true, age).await?;
        if !watchdog {
            let _ = store.stop.send(());
            store.publisher.await?;
        }
        let db = &store.cell.db;
        let start = Instant::now();
        store.cell.create("probe", "data", 8 << 20).await?;
        let ack = Instant::now();
        let seq = db.last_committed_seq();
        assert!(db.manifest().last_l0_seq() < seq);
        eprintln!(
            "watchdog={watchdog} ack={:?} seq={seq} L0={}",
            ack - start,
            db.manifest().last_l0_seq()
        );
        if !watchdog {
            sleep(age + Duration::from_millis(500)).await;
            assert!(db.manifest().last_l0_seq() < seq);
            eprintln!(
                "still WAL-only at {:?}, issuing another write",
                ack.elapsed()
            );
            store.cell.create("trigger", "data", 8 << 20).await?;
        }
        published(db, seq).await;
        eprintln!(
            "watchdog={watchdog} ack to manifest={:?} L0={} replay_after={}",
            ack.elapsed(),
            db.manifest().last_l0_seq(),
            db.manifest().replay_after_wal_id()
        );
        db.close().await?;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn idle_age_requires_a_timer() -> Result<()> {
        tokio::try_join!(
            compare_idle(Duration::from_millis(200), false),
            compare_idle(Duration::from_millis(200), true)
        )?;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "wall-clock probe with the real Greff age threshold"]
    async fn measure_default_idle_age() -> Result<()> {
        let age = QuorumWalOptions::default().max_wal_age;
        tokio::try_join!(compare_idle(age, false), compare_idle(age, true))?;
        Ok(())
    }
}
