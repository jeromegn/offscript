//! Immutable object routing for local bucket experiments. The manifest is
//! local. Only explicit file grants can leave the destination store.
use super::*;
use async_trait::async_trait;
use futures_core::stream::BoxStream;
use greff_wal::slatedb::object_store::{
    self as os, ObjectStoreExt, memory::InMemory, path::Path as ObjectPath,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fmt,
    io::{Read, Write},
    ops::Range,
    path::PathBuf,
    sync::{Mutex, Weak, atomic::AtomicBool},
    time::Instant,
};
use tokio::sync::{OnceCell, Semaphore};

const STREAMS: u32 = 2;
const WINDOW: Duration = Duration::from_secs(300);

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Grant {
    pub name: String,
    pub source: PathBuf,
    pub size: u64,
}

#[derive(Debug)]
pub(super) struct Region {
    pub root: PathBuf,
    streams: Arc<Semaphore>,
    placements: Mutex<HashMap<PathBuf, Weak<Placement>>>,
    #[cfg(test)]
    pub requests: AtomicU64,
    #[cfg(test)]
    pub transferred: AtomicU64,
    #[cfg(test)]
    pub copies: AtomicU64,
    #[cfg(test)]
    pub delay: AtomicU64,
}

impl Region {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            streams: Arc::new(Semaphore::new(STREAMS as usize)),
            placements: Mutex::default(),
            #[cfg(test)]
            requests: AtomicU64::default(),
            #[cfg(test)]
            transferred: AtomicU64::default(),
            #[cfg(test)]
            copies: AtomicU64::default(),
            #[cfg(test)]
            delay: AtomicU64::default(),
        }
    }

    // A second mount can use a copy published by the first immediately.
    // Keep no history for files with no readers or transfers.
    fn placement(self: &Arc<Self>, path: &Path) -> Arc<Placement> {
        let mut registry = self.placements.lock().unwrap();
        if let Some(existing) = registry.get(path).and_then(Weak::upgrade) {
            return existing;
        }
        let entry = Arc::new(Placement {
            region: Arc::downgrade(self),
            path: path.to_owned(),
            ready: OnceCell::new(),
            copying: AtomicBool::new(false),
            heat: Mutex::default(),
        });
        registry.insert(path.to_owned(), Arc::downgrade(&entry));
        entry
    }

    #[cfg(test)]
    pub fn placement_count(&self) -> usize {
        self.placements.lock().unwrap().len()
    }

    pub async fn join(&self) {
        // Called after the last disk command and before dropping the cell lock.
        let _permits = self.streams.acquire_many(STREAMS).await;
    }

    pub fn replica(&self, origin: u128, name: &str) -> PathBuf {
        self.root
            .join("replicas")
            .join(format!("{origin:032x}-{name}"))
    }
}

// Sample 64 evenly spaced byte positions. A hot page or an index read alone
// cannot cause a full transfer. Age and space are bounded per mounted file.
#[derive(Debug, Default)]
struct Heat {
    since: Option<Instant>,
    seen: u64,
    requests: u8,
}

impl Heat {
    fn observe(&mut self, range: &Range<u64>, len: u64) -> bool {
        if self.since.is_none_or(|t| t.elapsed() >= WINDOW) {
            *self = Self {
                since: Some(Instant::now()),
                ..Self::default()
            };
        }
        let below = |end: u64| {
            let n = ((end as u128 * 128 + len as u128 - 1) / (2 * len as u128)).min(64);
            ((1u128 << n) - 1) as u64
        };
        let new = below(range.end) & !below(range.start) & !self.seen;
        if new != 0 {
            self.seen |= new;
            self.requests = self.requests.saturating_add(1);
        }
        self.requests >= 4 && self.seen.count_ones() >= 16
    }
}

#[derive(Debug)]
struct FileRoute {
    size: u64,
    source: ObjectPath,
    source_file: PathBuf,
    local: PathBuf,
    local_object: ObjectPath,
    placement: Arc<Placement>,
}

#[derive(Debug)]
struct Placement {
    region: Weak<Region>,
    path: PathBuf,
    ready: OnceCell<AtomicBool>,
    copying: AtomicBool,
    heat: Mutex<Heat>,
}

impl Drop for Placement {
    fn drop(&mut self) {
        if let Some(region) = self.region.upgrade() {
            let mut registry = region.placements.lock().unwrap();
            if registry
                .get(&self.path)
                .is_some_and(|w| std::ptr::eq(w.as_ptr(), self))
            {
                registry.remove(&self.path);
            }
        }
    }
}

fn digest(mut file: File, out: &mut impl Write) -> io::Result<[u8; 32]> {
    let mut buf = vec![0u8; 256 << 10];
    let mut hash = Sha256::new();
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(hash.finalize().into());
        }
        out.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
    }
}

/// A complete directory is published by rename, never by a cache flag.
/// The source is a trusted immutable file held by its owning store.
pub(super) fn verified(dir: &Path, size: u64) -> io::Result<bool> {
    if !dir.try_exists()? {
        return Ok(false);
    }
    let file = File::open(dir.join("data"))?;
    if file.metadata()?.len() != size
        || digest(file, &mut io::sink())? != fs::read(dir.join("sha256"))?.as_slice()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid SST replica",
        ));
    }
    Ok(true)
}

fn make_copy(route: &FileRoute) -> io::Result<bool> {
    if verified(&route.local, route.size)? {
        return Ok(false);
    }
    let parent = route.local.parent().unwrap();
    fs::create_dir_all(parent)?;
    File::open(parent.parent().unwrap())?.sync_all()?;
    let partial = route.local.with_extension("partial");
    fs::create_dir_all(&partial)?;
    let mut out = File::create(partial.join("data"))?;
    let hash = digest(File::open(&route.source_file)?, &mut out)?;
    out.sync_all()?;
    let mut receipt = File::create(partial.join("sha256"))?;
    receipt.write_all(&hash)?;
    receipt.sync_all()?;
    File::open(&partial)?.sync_all()?;
    if !verified(&partial, route.size)? {
        return Err(io::Error::other("missing staged SST"));
    }
    fs::rename(partial, &route.local)?;
    File::open(parent)?.sync_all()?;
    Ok(true)
}

fn failure(err: io::Error) -> os::Error {
    os::Error::Generic {
        store: "volume import",
        source: Box::new(err),
    }
}

impl FileRoute {
    fn promote(self: &Arc<Self>, region: &Arc<Region>) {
        let Ok(permit) = region.streams.clone().try_acquire_owned() else {
            return;
        };
        if self.placement.copying.swap(true, Ordering::AcqRel) {
            return;
        }
        let route = self.clone();
        #[cfg(test)]
        let region = region.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            match make_copy(&route) {
                Ok(_copied) => {
                    #[cfg(test)]
                    if _copied {
                        region.copies.fetch_add(1, Ordering::Relaxed);
                    }
                    route
                        .placement
                        .ready
                        .get()
                        .unwrap()
                        .store(true, Ordering::Release);
                }
                Err(err) => {
                    *route.placement.heat.lock().unwrap() = Heat::default();
                    tracing::warn!("volume replica failed, retaining remote placement: {err}");
                }
            }
            route.placement.copying.store(false, Ordering::Release);
            drop(route);
        });
    }
}

#[derive(Debug)]
pub(super) struct ImportStore {
    metadata: InMemory,
    files: HashMap<ObjectPath, Arc<FileRoute>>,
    fs: LocalFileSystem,
    region: Arc<Region>,
}

impl ImportStore {
    pub async fn open(
        region: Arc<Region>,
        origin: u128,
        grants: &[Grant],
        manifest_key: ObjectPath,
        manifest: Bytes,
    ) -> Result<Arc<Self>> {
        let metadata = InMemory::new();
        metadata.put(&manifest_key, manifest.into()).await?;
        let mut files = HashMap::with_capacity(grants.len());
        for grant in grants {
            let name = &grant.name;
            ensure!(
                name.len() == 30
                    && name.ends_with(".sst")
                    && name.as_bytes()[..26].iter().all(u8::is_ascii_alphanumeric)
                    && grant.size > 0,
                "invalid SST grant"
            );
            let local = region.replica(origin, name);
            let route = Arc::new(FileRoute {
                size: grant.size,
                source: ObjectPath::from_absolute_path(&grant.source)?,
                source_file: grant.source.clone(),
                local_object: ObjectPath::from_absolute_path(local.join("data"))?,
                placement: region.placement(&local),
                local,
            });
            let key = ObjectPath::from(format!("{PREFIX}/compacted/{name}"));
            ensure!(
                files.insert(key, route).is_none(),
                "duplicate import object"
            );
        }
        Ok(Arc::new(Self {
            metadata,
            files,
            fs: LocalFileSystem::new(),
            region,
        }))
    }
}

impl fmt::Display for ImportStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("volume import")
    }
}

#[async_trait]
impl ObjectStore for ImportStore {
    async fn get_opts(
        &self,
        path: &ObjectPath,
        options: os::GetOptions,
    ) -> os::Result<os::GetResult> {
        let Some(file) = self.files.get(path) else {
            // Includes the local manifest. An unknown SST fails closed.
            return self.metadata.get_opts(path, options).await;
        };
        let ready = file
            .placement
            .ready
            .get_or_try_init(|| async {
                let file = file.clone();
                let found = tokio::task::spawn_blocking(move || verified(&file.local, file.size))
                    .await
                    .map_err(io::Error::other)??;
                Ok::<_, io::Error>(AtomicBool::new(found))
            })
            .await
            .map_err(failure)?
            .load(Ordering::Acquire);
        let remote = !ready && !file.source_file.starts_with(&self.region.root);
        let location = if ready {
            &file.local_object
        } else {
            &file.source
        };
        let count = remote && !options.head && options.range.is_some();
        #[cfg(test)]
        if remote {
            let delay = self.region.delay.load(Ordering::Relaxed);
            if delay > 0 {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
        }
        let mut result = self.fs.get_opts(location, options).await?;
        result.meta.location = path.clone();
        if result.meta.size != file.size {
            return Err(failure(io::Error::other("SST length changed")));
        }
        if count {
            #[cfg(test)]
            {
                self.region.requests.fetch_add(1, Ordering::Relaxed);
                self.region
                    .transferred
                    .fetch_add(result.range.end - result.range.start, Ordering::Relaxed);
            }
            if file
                .placement
                .heat
                .lock()
                .unwrap()
                .observe(&result.range, file.size)
            {
                file.promote(&self.region);
            }
        }
        Ok(result)
    }

    // Only the private in-memory metadata namespace supports listings.
    fn list(&self, path: Option<&ObjectPath>) -> BoxStream<'static, os::Result<os::ObjectMeta>> {
        self.metadata.list(path)
    }
    async fn list_with_delimiter(&self, path: Option<&ObjectPath>) -> os::Result<os::ListResult> {
        self.metadata.list_with_delimiter(path).await
    }
    async fn put_opts(
        &self,
        _: &ObjectPath,
        _: os::PutPayload,
        _: os::PutOptions,
    ) -> os::Result<os::PutResult> {
        Err(failure(io::Error::other("read-only volume import")))
    }
    async fn put_multipart_opts(
        &self,
        _: &ObjectPath,
        _: os::PutMultipartOptions,
    ) -> os::Result<Box<dyn os::MultipartUpload>> {
        Err(failure(io::Error::other("read-only volume import")))
    }
    fn delete_stream(
        &self,
        paths: BoxStream<'static, os::Result<ObjectPath>>,
    ) -> BoxStream<'static, os::Result<ObjectPath>> {
        InMemory::new().delete_stream(paths)
    }
    async fn copy_opts(
        &self,
        _: &ObjectPath,
        _: &ObjectPath,
        _: os::CopyOptions,
    ) -> os::Result<()> {
        Err(failure(io::Error::other("read-only volume import")))
    }
}
#[cfg(test)]
mod tests {
    use super::super::tests::Scratch;
    use super::*;
    const NAME: &str = "01JABCDEFGHIJKLMNOPQRSTUVW.sst";

    #[test]
    fn sparse_repeats_do_not_request_a_copy() {
        let mut heat = Heat::default();
        for _ in 0..100 {
            assert!(!heat.observe(&(0..4096), 1 << 20));
        }
        assert!(!heat.observe(&(0..1 << 20), 1 << 20));
        assert!(!heat.observe(&(0..1 << 20), 1 << 20));
        assert_eq!(heat.requests, 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn one_copy_across_mounts_and_corrupt_replica_fails_closed() -> Result<()> {
        let (a, b) = (Scratch::new(), Scratch::new());
        let source = a.path().join(NAME);
        let payload = vec![34u8; 1 << 20];
        fs::write(&source, &payload)?;
        let shared = Arc::new(Region::new(b.path().to_owned()));
        let mounts = || async {
            ImportStore::open(
                shared.clone(),
                5,
                &[Grant {
                    name: NAME.into(),
                    source: source.clone(),
                    size: payload.len() as u64,
                }],
                "test/manifest".into(),
                Bytes::new(),
            )
            .await
        };
        let (first, second) = tokio::try_join!(mounts(), mounts())?;
        let path = ObjectPath::from(format!("{PREFIX}/compacted/{NAME}"));
        // Disjoint ranges seen by separate readers must combine. Race both
        // when reaching the copy threshold.
        for n in 0..6u64 {
            let off = n * (1 << 15);
            let reader = if n % 2 == 0 { &first } else { &second };
            reader.get_range(&path, off..off + (1 << 15)).await?;
        }
        assert_eq!(shared.copies.load(Ordering::Relaxed), 0);
        tokio::try_join!(
            first.get_range(&path, 196608..262144),
            second.get_range(&path, 262144..327680)
        )?;
        shared.join().await;
        assert_eq!(shared.copies.load(Ordering::Relaxed), 1);
        fs::remove_file(&source)?;
        for reader in [&first, &second] {
            assert_eq!(reader.get_range(&path, 14..21).await?.as_ref(), &[34; 7]);
            assert!(
                reader
                    .get_range(&"volumes-v1/compacted/unknown.sst".into(), 0..1)
                    .await
                    .is_err()
            );
        }
        drop((first, second));
        assert!(shared.placements.lock().unwrap().is_empty());
        fs::write(shared.replica(5, NAME).join("data"), vec![1; payload.len()])?;
        let cold = mounts().await?;
        assert!(cold.get_range(&path, 0..5).await.is_err());
        Ok(())
    }
}
