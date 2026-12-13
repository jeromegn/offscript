//! Local-WAL handoff. Only the writer of each store can edit its routes.
//! Hold the selected volume's gate through the decision. A durable source
//! fence is irreversible and authorizes exactly one staged destination.
mod control;
use super::replica::{Grant, ImportStore};
use super::*;
use crate::unikernel_package::deploy::MoveTenants;
#[cfg(test)]
use control::transfer;
pub(super) use control::{forward, store_id};
pub(crate) use control::{move_to_peer, move_volume};
use greff_wal::slatedb::{
    CloneSourceSpec, DbReader, DbReaderMode, VersionedManifest,
    admin::AdminBuilder,
    config::{CheckpointOptions, DbReaderOptions},
    object_store::{
        Error as StoreError, ObjectStoreExt, memory::InMemory, path::Path as ObjectPath,
    },
    wal::{WalAdmin, WalError, WalFileRange, WalGc},
};
use serde::{Deserialize, Serialize};
use std::ops::Bound::{Excluded, Included};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Mutex, atomic::AtomicU32},
};

const CUT: &str = "projection";
const BUCKET: &[u8] = b"local-wal/bucket/v1";
const MAGIC: &[u8] = b"OSMOVE01";
// Admission limits keep repeated moves from creating unbounded read plans.
const RUNS: usize = 16;
const INLINE_PAGES: usize = 32;
const MAX_DESCRIPTOR: usize = 4 << 20;

#[derive(Debug)]
pub(crate) struct Unavailable(&'static str);

impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Unavailable {}

// Short admission critical sections only. A cloned Disk and every pending
// write own the same attachment. No lookup or lock on an I/O submission.
#[derive(Default)]
struct Holders {
    mounted: HashMap<Key, Arc<Reads>>,
    moving: HashSet<Key>,
}

#[derive(Default)]
pub(super) struct Access(Arc<Mutex<Holders>>);

pub(super) struct Lease {
    access: Arc<Mutex<Holders>>,
    key: Key,
    reads: Option<Arc<Reads>>,
}

// Keep a few opening reads (filesystem metadata) and a sample from
// distinct recently used ranges (database pages). A lost or stale
// sample costs at most a cache miss. No lock or allocation per page.
const OPENING: usize = 8;
const RANGES: usize = 8;
type Hints = [u32; OPENING + RANGES];
#[derive(Default)]
struct Reads {
    count: AtomicU32,
    pages: [AtomicU32; OPENING + RANGES],
}

impl Access {
    pub(super) fn attach(&self, key: Key) -> Result<Lease> {
        let mut holders = self.0.lock().unwrap();
        if holders.moving.contains(&key) || holders.mounted.contains_key(&key) {
            return Err(Unavailable("volume moving or still attached").into());
        }
        let reads = Arc::new(Reads::default());
        holders.mounted.insert(key, reads.clone());
        Ok(Lease {
            access: self.0.clone(),
            key,
            reads: Some(reads),
        })
    }

    fn reserve(&self, key: Key) -> Result<Lease> {
        ensure!(
            self.0.lock().unwrap().moving.insert(key),
            "move already in progress"
        );
        Ok(Lease {
            access: self.0.clone(),
            key,
            reads: None,
        })
    }
}

impl Lease {
    pub(super) fn observe(&self, index: u64) {
        let Some(reads) = &self.reads else { return };
        // Maximum volume is 1 TiB. Zero denotes an unused slot.
        let page = index as u32 + 1;
        if reads.count.load(Ordering::Relaxed) < OPENING as u32 {
            let n = reads.count.fetch_add(1, Ordering::Relaxed) as usize;
            if n < OPENING {
                reads.pages[n].store(page, Ordering::Relaxed);
            }
        }
        let bucket = index as usize / 32 % RANGES;
        reads.pages[OPENING + bucket].store(page, Ordering::Relaxed);
    }

    fn hints(&self) -> Hints {
        self.access
            .lock()
            .unwrap()
            .mounted
            .get(&self.key)
            .map_or([0; OPENING + RANGES], |r| {
                std::array::from_fn(|i| r.pages[i].load(Ordering::Relaxed))
            })
    }

    fn check_drained(&self) -> Result<()> {
        debug_assert!(self.reads.is_none());
        ensure!(
            !self.access.lock().unwrap().mounted.contains_key(&self.key),
            "volume still attached or has pending I/O, retry the move"
        );
        Ok(())
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut holders = self.access.lock().unwrap();
        if self.reads.is_none() {
            holders.moving.remove(&self.key);
        } else {
            holders.mounted.remove(&self.key);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Ticket {
    lineage: u128,
    from: u128,
    to: u128,
    slot: [u8; 32],
    // The token covered by immutable views. The slot metadata holds
    // the actual disk token, including any pages staged in its WAL.
    token: u64,
    size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Route {
    Prepared(Ticket),
    Moved(Ticket),
    Active(Ticket),
}

impl Route {
    fn decode(bytes: &[u8]) -> Result<Self> {
        let encoded = bytes.strip_prefix(MAGIC).context("invalid volume route")?;
        Ok(bincode::deserialize(encoded)?)
    }

    fn write(self, batch: &mut WriteBatch, logical: Key) -> Result<()> {
        let mut value = MAGIC.to_vec();
        bincode::serialize_into(&mut value, &self)?;
        batch.put(logical.at(META), value);
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct View {
    origin: u128,
    prefix: [u8; 32],
    manifest_id: u64,
    manifest: Vec<u8>,
    checkpoint: String,
    grants: Vec<Grant>,
}

pub(super) struct Run {
    reader: DbReader,
    prefix: Key,
}

impl Run {
    pub async fn get(&self, index: u64) -> Result<Option<Bytes>> {
        let page = self.reader.get(self.prefix.at(index)).await?;
        ensure!(
            page.as_ref().is_none_or(|b| b.len() == BLOCK),
            "invalid imported page"
        );
        Ok(page)
    }
}

fn manifest_key(root: &str, version: u64) -> ObjectPath {
    format!("{root}/manifest/{version:020}.manifest").into()
}

fn descriptor(slot: Key) -> [u8; 40] {
    slot.at(META - 1)
}

async fn views(cell: &Cell, slot: Key) -> Result<(Vec<View>, u64)> {
    let record = cell
        .db
        .get_key_value(descriptor(slot))
        .await?
        .context("missing import descriptor")?;
    ensure!(
        record.value.len() <= MAX_DESCRIPTOR,
        "oversized import descriptor"
    );
    let views: Vec<View> = bincode::deserialize(&record.value)?;
    ensure!(views.len() <= RUNS, "too many imported runs");
    Ok((views, record.seq))
}

async fn mount(cell: &Cell, view: View, speculative: bool) -> Result<Run> {
    let store = ImportStore::open(
        cell.region.clone(),
        view.origin,
        &view.grants,
        manifest_key(CUT, view.manifest_id),
        view.manifest.into(),
        speculative,
    )
    .await?;
    let namespace = (view.origin as u64).max(2);
    let reader = DbReader::builder(CUT, store)
        .with_reader_mode(DbReaderMode::Checkpoint(view.checkpoint.parse()?))
        .with_options(DbReaderOptions {
            object_store_max_retries: Some(0),
            ..Default::default()
        })
        .with_db_cache(cell.cache.clone(), namespace)
        .build()
        .await?;
    Ok(Run {
        reader,
        prefix: Key(view.prefix),
    })
}

pub(super) async fn resolve(
    cell: &Cell,
    key: Key,
    record: Bytes,
) -> Result<(Key, Bytes, Box<[Run]>)> {
    if record.len() == 16 {
        return Ok((key, record, Box::default()));
    }
    let ticket = match Route::decode(&record)? {
        Route::Active(t) => t,
        Route::Prepared(_) => {
            return Err(Unavailable("volume is prepared, retry the original move").into());
        }
        Route::Moved(_) => return Err(Unavailable("volume moved to another store").into()),
    };
    open_ticket(cell, ticket).await
}

async fn open_ticket(cell: &Cell, ticket: Ticket) -> Result<(Key, Bytes, Box<[Run]>)> {
    let slot = Key(ticket.slot);
    let meta = cell
        .db
        .get(slot.at(META))
        .await?
        .context("missing imported volume")?;
    let (size, token) = decode_metadata(&meta)?;
    ensure!(
        size == ticket.size && token >= ticket.token,
        "invalid imported volume token"
    );
    let mut imports = Vec::new();
    for view in views(cell, slot).await?.0 {
        imports.push(mount(cell, view, false).await?);
    }
    Ok((slot, meta, imports.into_boxed_slice()))
}

// This admin belongs solely to the in-memory, SST-only projection.
// A published manifest can also name more recent WAL records.
// The gate excludes writes to this prefix after through_seq. Reject
// a cut that would need any WAL through that sequence. Never copy a
// neighboring tenant's WAL or change the live database's WAL reader / GC.
#[derive(Clone)]
struct PublishedPrefix {
    manifest: u64,
    through_seq: u64,
}

#[async_trait::async_trait]
impl WalAdmin for PublishedPrefix {
    fn garbage_collector(&self, _: &ObjectPath) -> Arc<dyn WalGc> {
        Arc::new(self.clone())
    }

    async fn delete_wal(&self, _: &ObjectPath, _: bool) -> Result<Vec<String>, WalError> {
        Err(WalError::Closed)
    }

    async fn is_empty(&self, path: &ObjectPath, _: u64, _: u64) -> Result<bool, WalError> {
        // The scratch store has no WAL. clone_wal validates the manifest
        // before SlateDB can publish its projected child.
        Ok(path.as_ref() == PREFIX)
    }

    async fn clone_wal(
        &self,
        from: &ObjectPath,
        manifest: VersionedManifest,
        to: &ObjectPath,
    ) -> Result<(u64, u64), WalError> {
        if from.as_ref() != PREFIX
            || to.as_ref() != CUT
            || manifest.id() != self.manifest
            || manifest.last_l0_seq() < self.through_seq
        {
            return Err(WalError::DataError(Arc::new(io::Error::other(
                "volume projection does not cover the drained sequence",
            ))));
        }
        Ok((0, 0))
    }
}

#[async_trait::async_trait]
impl WalGc for PublishedPrefix {
    async fn collect(&self, _: Vec<WalFileRange>, _: Duration, _: bool) -> Result<(), WalError> {
        Err(WalError::Closed)
    }
}

// Only track links first created by an in-flight offer. Multiple volumes
// can reference one table. Once any export adopts the link it is permanent.
// A process crash conservatively keeps the link, as for a normal export.
#[derive(Default)]
struct OfferHolds(Option<u128>);

impl OfferHolds {
    async fn finish(&mut self, cell: &Cell, keep: bool) -> Result<()> {
        let Some(id) = self.0.take() else {
            return Ok(());
        };
        let region = cell.region.clone();
        tokio::task::spawn_blocking(move || {
            region.offers.lock().unwrap().retain(|name, ids| {
                if !ids.contains(&id) {
                    return true;
                }
                if keep {
                    return false;
                }
                ids.retain(|other| *other != id);
                if !ids.is_empty() {
                    return true;
                }
                if let Err(e) = fs::remove_file(region.root.join("held").join(name)) {
                    tracing::warn!("could not release unused SST {name}: {e}");
                }
                false
            });
        })
        .await?;
        Ok(())
    }
}

// Project only data keys. The destination stores its own metadata and
// never inherits another cell's routing records or writer authority.
// Build the clone in RAM with a copy of the sealed manifest. Its ordinary
// full-parent pin exists only in this scratch store.
async fn project(
    cell: &Cell,
    origin: u128,
    key: Key,
    version: u64,
    through_seq: u64,
    offer: Option<u128>,
) -> Result<Option<View>> {
    let local = LocalFileSystem::new_with_prefix(&cell.region.root)?;
    let path = manifest_key(PREFIX, version);
    let tmp = Arc::new(InMemory::new());
    tmp.put(&path, local.get(&path).await?.bytes().await?.into())
        .await?;
    let parent = AdminBuilder::new(PREFIX, tmp.clone()).build();
    let source = parent
        .create_detached_checkpoint(&CheckpointOptions::default())
        .await?;
    let child = AdminBuilder::new(CUT, tmp.clone()).build();
    let range = (
        Included(Bytes::copy_from_slice(&key.at(0))),
        Excluded(Bytes::copy_from_slice(&descriptor(key))),
    );
    child
        .create_clone_builder_from_source(
            CloneSourceSpec::with_checkpoint(PREFIX, source.id).with_projection_range(range),
        )
        .with_wal_admin(Arc::new(PublishedPrefix {
            manifest: source.manifest_id,
            through_seq,
        }))
        .build()
        .await?;
    let pin = child
        .create_detached_checkpoint(&CheckpointOptions::default())
        .await?;
    let projected = child
        .read_manifest(Some(pin.manifest_id))
        .await?
        .context("missing projected manifest")?;
    let mut names = Vec::new();
    for table in projected.all_sst_views() {
        ensure!(
            table.sst.info.blob_pack_ids.is_empty(),
            "blob packs cannot cross local stores yet"
        );
        names.push(format!("{}.sst", table.sst.id.value()));
    }
    if names.is_empty() {
        return Ok(None);
    }
    names.sort_unstable();
    names.dedup();
    let manifest = tmp
        .get(&manifest_key(CUT, pin.manifest_id))
        .await?
        .bytes()
        .await?;
    let region = cell.region.clone();
    // Owner-local links survive normal SlateDB GC. No link crosses stores.
    // One record per owner/file also lets two exported prefixes share a file.
    let grants = tokio::task::spawn_blocking(move || -> Result<Vec<Grant>> {
        let root = &region.root;
        let dir = root.join("held");
        fs::create_dir_all(&dir)?;
        File::open(root)?.sync_all()?;
        let mut grants = Vec::with_capacity(names.len());
        for name in names {
            let original = root.join(PREFIX).join("compacted").join(&name);
            let source = dir.join(&name);
            // Serialize publication with tentative unlink on the blocking
            // pool. No guest I/O, link sync or network wait takes this lock.
            let mut pending = region.offers.lock().unwrap();
            match fs::hard_link(&original, &source) {
                Ok(()) => {
                    if let Some(id) = offer {
                        pending.insert(name.clone(), vec![id]);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    use std::os::unix::fs::MetadataExt;
                    let expected = fs::metadata(&original)?;
                    let held = fs::metadata(&source)?;
                    ensure!(
                        (expected.dev(), expected.ino()) == (held.dev(), held.ino()),
                        "immutable table identity conflict"
                    );
                    if let Some(id) = offer {
                        if let Some(ids) = pending.get_mut(&name) {
                            ids.push(id);
                        }
                    } else {
                        pending.remove(&name);
                    }
                }
                Err(e) => return Err(e.into()),
            }
            drop(pending);
            grants.push(Grant {
                size: fs::metadata(&source)?.len(),
                source,
                name,
            });
        }
        File::open(dir)?.sync_all()?;
        Ok(grants)
    })
    .await??;
    Ok(Some(View {
        origin,
        prefix: key.0,
        manifest_id: pin.manifest_id,
        manifest: manifest.to_vec(),
        checkpoint: pin.id.to_string(),
        grants,
    }))
}

// A new slot starts empty or with the previous small delta. Its
// descriptor is written exactly once at creation. When that sequence is
// newer than L0, scan just this slot for the complete set of local pages.
// The scan is over all committed tiers, even if L0 advances concurrently.
// Never send a partial result. Explicit zero pages must mask older data.
#[derive(Serialize, Deserialize)]
struct Delta {
    token: u64,
    pages: Vec<(u64, Bytes)>,
}

async fn local_pages(cell: &Cell, key: Key) -> Result<Option<Vec<(u64, Bytes)>>> {
    let mut rows = cell
        .db
        .scan(Bytes::copy_from_slice(&key.at(0))..Bytes::copy_from_slice(&descriptor(key)))
        .await?;
    let mut pages = Vec::new();
    while let Some(row) = rows.next().await? {
        if pages.len() == INLINE_PAGES {
            return Ok(None);
        }
        ensure!(
            row.key.len() == 40 && row.value.len() == BLOCK,
            "invalid local page"
        );
        let index = u64::from_be_bytes(row.key[32..].try_into()?);
        pages.push((index, row.value));
    }
    Ok(Some(pages))
}

// Only called for slots with a known, complete and bounded set of pages.
// Don't leave one copy per hop, or per retry of an interrupted preparation.
fn retire(batch: &mut WriteBatch, slot: Key, pages: &[(u64, Bytes)]) {
    for (index, _) in pages {
        batch.delete(slot.at(*index));
    }
    batch.delete(descriptor(slot));
    batch.delete(slot.at(META));
}

async fn export(
    cell: &Cell,
    origin: u128,
    key: Key,
    version: u64,
    through_seq: u64,
    offer: Option<u128>,
) -> Result<Option<View>> {
    // Each numbered manifest is immutable. GC can race the read or a
    // link, but cannot invalidate an acquired link. Retry once on a newer
    // version if it wins. No authority changes hands until all links are
    // durable and the destination has validated the projection.
    let result = project(cell, origin, key, version, through_seq, offer).await;
    if let Err(e) = &result {
        let missing = e
            .downcast_ref::<io::Error>()
            .is_some_and(|e| e.kind() == io::ErrorKind::NotFound)
            || matches!(
                e.downcast_ref::<StoreError>(),
                Some(StoreError::NotFound { .. })
            );
        let current = cell.db.current_manifest_id();
        if missing && current > version {
            return project(cell, origin, key, current, through_seq, offer).await;
        }
    }
    result
}

async fn identity(cell: &Cell) -> Result<u128> {
    Ok(*cell
        .identity
        .get_or_try_init(|| initialize_identity(cell))
        .await?)
}

// Let a busy neighbor's next WAL barrier include our metadata. Asking
// for one immediately can put an independent fsync ahead of that tenant.
// Only a control operation may wait for grouping. A guest Flush never
// waits on this timer. Always check this batch's own durable sequence.
async fn commit_control(cell: &Cell, batch: WriteBatch) -> Result<()> {
    if cell.access.0.lock().unwrap().mounted.is_empty() {
        return cell.commit(batch).await;
    }
    let handle = cell.db.write(batch).await?;
    let durable = handle.await_durable();
    tokio::pin!(durable);
    tokio::select! {
        biased;
        result = &mut durable => result?,
        _ = tokio::time::sleep(Duration::from_millis(8)) => {
            cell.db.flush().await?;
            durable.await?;
        }
    }
    Ok(())
}

async fn initialize_identity(cell: &Cell) -> Result<u128> {
    if let Some(id) = cell.db.get(BUCKET).await? {
        return Ok(u128::from_le_bytes(id.as_ref().try_into()?));
    }
    let id = rand::random::<u128>();
    let mut batch = WriteBatch::new();
    batch.put(BUCKET, id.to_le_bytes());
    commit_control(cell, batch).await?;
    Ok(id)
}

async fn set_route(cell: &Cell, key: Key, route: Route) -> Result<()> {
    let mut batch = WriteBatch::new();
    route.write(&mut batch, key)?;
    commit_control(cell, batch).await
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Source {
    from: u128,
    lineage: u128,
    fenced: Option<Ticket>,
}

#[derive(Serialize, Deserialize)]
struct Destination {
    to: u128,
    root: PathBuf,
    done: bool,
}

#[derive(Serialize, Deserialize)]
struct Plan {
    ticket: Ticket,
    // None resumes an already durable preparation.
    descriptor: Option<Vec<u8>>,
}

async fn inspect(a: &Cell, logical: Key) -> Result<Source> {
    let head =
        a.db.get(logical.at(META))
            .await?
            .context("missing source volume")?;
    let from = identity(a).await?;
    let (lineage, fenced) = if head.len() == 16 {
        (from, None)
    } else {
        match Route::decode(&head)? {
            Route::Prepared(_) => anyhow::bail!("source has an unfinished incoming move"),
            Route::Moved(t) => {
                ensure!(t.from == from, "invalid source fence");
                (t.lineage, Some(t))
            }
            Route::Active(t) => {
                ensure!(t.to == from, "invalid source store identity");
                (t.lineage, None)
            }
        }
    };
    Ok(Source {
        from,
        lineage,
        fenced,
    })
}

// Check collisions and completed retries before disturbing a serving VM.
async fn admit(b: &Cell, logical: Key, source: Source) -> Result<(Destination, Option<Route>)> {
    let to = identity(b).await?;
    ensure!(source.from != to, "stores have the same identity");
    let target = match b.db.get(logical.at(META)).await? {
        Some(value) if value.len() == 16 => anyhow::bail!("destination volume already exists"),
        Some(value) => Some(Route::decode(&value)?),
        None => None,
    };
    let done = if let Some(t) = source.fenced {
        ensure!(t.to == to, "different destination owns this volume");
        ensure!(
            target == Some(Route::Active(t)) || target == Some(Route::Prepared(t)),
            "destination attempt mismatch"
        );
        let done = target == Some(Route::Active(t));
        if done {
            // Resolve an earlier activation whose flush returned an error
            // after the route became visible in the local memtable.
            b.db.flush().await?;
        }
        done
    } else {
        match target {
            None => {}
            Some(Route::Moved(t)) if t.lineage == source.lineage => {}
            Some(Route::Prepared(t))
                if t.lineage == source.lineage && t.from == source.from && t.to == to => {}
            _ => anyhow::bail!("destination volume already exists or has another pending move"),
        }
        false
    };
    Ok((
        Destination {
            to,
            root: b.region.root.clone(),
            done,
        },
        target,
    ))
}

struct Export {
    plan: Plan,
    delta: Option<Delta>,
    fence: WriteBatch,
    version: Option<(Key, u64)>,
}

impl Export {
    // A reservation pins the route, but the current worker can still
    // commit. Compare the physical META sequence after the final flush.
    // A retry of a failed WAL flush can reuse a guest token.
    async fn unchanged(&self, cell: &Cell) -> Result<bool> {
        let Some((key, seq)) = self.version else {
            return Ok(false);
        };
        Ok(cell
            .db
            .get_key_value(key.at(META))
            .await?
            .is_some_and(|row| row.seq == seq))
    }
}

async fn plan(
    a: &Cell,
    logical: Key,
    source: Source,
    destination: Destination,
    trial: Option<&mut OfferHolds>,
) -> Result<Export> {
    let mut fence = WriteBatch::new();
    let Source {
        from,
        lineage,
        fenced,
    } = source;
    let to = destination.to;
    ensure!(from != to, "stores have the same identity");
    if let Some(ticket) = fenced {
        ensure!(ticket.to == to, "different destination owns this volume");
        return Ok(Export {
            plan: Plan {
                ticket,
                descriptor: None,
            },
            delta: None,
            fence,
            version: None,
        });
    }
    // An early export is provisional until unchanged() after drain.
    let head =
        a.db.get_key_value(logical.at(META))
            .await?
            .context("missing source volume")?;
    let (key, mut older, meta, base_token, created) = if head.value.len() == 16 {
        (logical, Vec::new(), head, 0, 0)
    } else {
        let Route::Active(t) = Route::decode(&head.value)? else {
            anyhow::bail!("inactive source")
        };
        let slot = Key(t.slot);
        let meta =
            a.db.get_key_value(slot.at(META))
                .await?
                .context("missing source slot")?;
        ensure!(
            decode_metadata(&meta.value)?.0 == t.size,
            "source size changed"
        );
        let (older, created) = views(a, slot).await?;
        (slot, older, meta, t.token, created)
    };
    let (size, token) = decode_metadata(&meta.value)?;
    ensure!(token >= base_token, "source token regressed");
    // Disk::commit writes META in the same batch as its pages.
    // Borrow the L0 watermark
    // without cloning a manifest or holding a guard across any await.
    let mut delta = None;
    let mut first = None;
    if token != base_token {
        let published = a.db.subscribe().borrow().current_manifest.last_l0_seq();
        if created > published
            && let Some(pages) = local_pages(a, key).await?
        {
            ensure!(!pages.is_empty(), "missing changed volume pages");
            // Only the durable fence commits these removals, after the
            // entire delta is durable at the destination.
            retire(&mut fence, key, &pages);
            delta = Some(Delta { token, pages });
        } else {
            if meta.seq > published {
                a.db.flush_with_options(FlushOptions {
                    flush_type: FlushType::MemTable,
                })
                .await?;
            }
            first = Some(
                export(
                    a,
                    from,
                    key,
                    a.db.current_manifest_id(),
                    meta.seq,
                    trial.map(|t| *t.0.get_or_insert_with(rand::random)),
                )
                .await?
                .context("missing changed volume pages")?,
            );
        }
    }
    let ticket = Ticket {
        lineage,
        from,
        to,
        slot: rand::random(),
        size,
        // Keep the delta visible to the next export, even when there
        // are no intervening writes (including with an older reader).
        token: if delta.is_some() { base_token } else { token },
    };
    let remote = destination.root.as_os_str().is_empty();
    if !remote {
        let region = a.region.clone();
        let destination = replica::Region::new(destination.root);
        // Flatten origins. Never route reads through another VM or its database.
        older = tokio::task::spawn_blocking(move || -> Result<_> {
            for view in &mut older {
                for grant in &mut view.grants {
                    ensure!(
                        !grant.source.as_os_str().is_empty(),
                        "use --to-peer for volumes with remote holds"
                    );
                    // On the way home prefer an existing owner-local hold. A hot
                    // replica at the intermediate stop need not become a dependency.
                    let home = destination.root.join("held").join(&grant.name);
                    if view.origin == to && home.try_exists()? {
                        grant.source = home;
                    } else if replica::verified(
                        &destination.replica(view.origin, &grant.name),
                        grant.size,
                    )? {
                        continue;
                    } else {
                        let local = region.replica(view.origin, &grant.name);
                        if replica::verified(&local, grant.size)? {
                            grant.source = local.join("data");
                        }
                    }
                    let held = File::open(&grant.source)
                        .context("missing inherited source file")?
                        .metadata()?;
                    ensure!(
                        held.is_file() && held.len() == grant.size,
                        "invalid inherited file"
                    );
                }
            }
            Ok(older)
        })
        .await??;
    }
    if let Some(view) = first {
        older.insert(0, view);
    }
    if remote {
        for view in &mut older {
            for grant in &mut view.grants {
                // Re-resolve at the destination by physical owner. Never
                // inherit paths, tunnel addresses or intermediate hops.
                grant.source = PathBuf::new();
            }
        }
    }
    ensure!(older.len() <= RUNS, "import run limit reached");
    let encoded = bincode::serialize(&older)?;
    ensure!(
        encoded.len() <= MAX_DESCRIPTOR,
        "import descriptor too large"
    );
    Ok(Export {
        plan: Plan {
            ticket,
            descriptor: Some(encoded),
        },
        delta,
        fence,
        version: Some((key, meta.seq)),
    })
}

// Check each origin once in parallel, before preparing or fencing.
// Resolve home files and verified replicas locally, including a return
// when the old owner has gone offline.
async fn receive_grants(
    cell: &Cell,
    to: u128,
    encoded: Vec<u8>,
    warm: Option<oneshot::Sender<View>>,
) -> Result<Vec<u8>> {
    ensure!(encoded.len() <= MAX_DESCRIPTOR, "oversized offer");
    let region = cell.region.clone();
    let (encoded, checks) = tokio::task::spawn_blocking(move || -> Result<_> {
        let mut views: Vec<View> = bincode::deserialize(&encoded)?;
        ensure!(views.len() <= RUNS, "too many imported runs");
        let mut checks = HashMap::<u128, Vec<(String, u64)>>::new();
        let mut home = false;
        for view in &mut views {
            for g in &mut view.grants {
                ensure!(
                    g.source.as_os_str().is_empty() && gateway::valid_name(&g.name) && g.size > 0,
                    "invalid remote hold"
                );
                if view.origin == to {
                    let path = region.root.join("held").join(&g.name);
                    let meta = path.symlink_metadata()?;
                    ensure!(meta.is_file() && meta.len() == g.size, "missing home SST");
                    g.source = path;
                    home = true;
                } else if !replica::verified(&region.replica(view.origin, &g.name), g.size)? {
                    checks
                        .entry(view.origin)
                        .or_default()
                        .push((g.name.clone(), g.size));
                }
            }
        }
        let encoded = if home {
            bincode::serialize(&views)?
        } else {
            encoded
        };
        ensure!(
            encoded.len() <= MAX_DESCRIPTOR,
            "import descriptor too large"
        );
        // Speculate on one remote SST only, never on a local replica
        // or a chain of imports. Consume the already decoded manifest.
        if let Some(tx) = warm
            && let Some(view) = views.into_iter().next()
            && view.grants.len() == 1
            && checks
                .get(&view.origin)
                .is_some_and(|files| files.iter().any(|(name, _)| *name == view.grants[0].name))
        {
            let _ = tx.send(view);
        }
        Ok((encoded, checks))
    })
    .await??;
    let state = cell.region.root.parent().unwrap().parent().unwrap();
    futures_util::future::try_join_all(
        checks
            .into_iter()
            .map(|(id, files)| gateway::check(state, id, files)),
    )
    .await?;
    Ok(encoded)
}

async fn prefetch(cell: &Cell, view: View, hints: Hints) {
    use futures_util::StreamExt;
    let Ok(_permit) = cell.region.prefetch.try_acquire() else {
        return;
    };
    let Ok(run) = mount(cell, view, true).await else {
        return;
    };
    let mut reads = futures_util::stream::FuturesUnordered::new();
    for (i, &page) in hints.iter().enumerate() {
        if page != 0 && !hints[..i].contains(&page) {
            // Bound the number of distinct point lookups per handoff.
            if reads.len() == 10 {
                break;
            }
            reads.push(run.get(u64::from(page - 1)));
        }
    }
    while reads.next().await.is_some() {}
}

async fn prepare(
    b: &Cell,
    logical: Key,
    target: Option<Route>,
    source: Source,
    plan: Plan,
    delta: Option<Delta>,
    remote: bool,
) -> Result<Ticket> {
    let ticket = plan.ticket;
    ensure!(
        ticket.from == source.from
            && ticket.lineage == source.lineage
            && ticket.to == identity(b).await?,
        "wrong move ticket"
    );
    let Some(encoded) = plan.descriptor else {
        ensure!(
            delta.is_none()
                && source.fenced == Some(ticket)
                && target == Some(Route::Prepared(ticket)),
            "destination attempt mismatch"
        );
        open_ticket(b, ticket).await?;
        return Ok(ticket);
    };
    ensure!(
        source.fenced.is_none() && encoded.len() <= MAX_DESCRIPTOR,
        "invalid move plan"
    );
    let encoded = if remote {
        receive_grants(b, ticket.to, encoded, None).await?
    } else {
        encoded
    };
    let slot = Key(ticket.slot);
    ensure!(b.db.get(slot.at(META)).await?.is_none(), "slot collision");
    let mut batch = WriteBatch::new();
    if let Some(Route::Prepared(old)) = target {
        // A may have accepted more writes since an interrupted prepare.
        // Discard only the unreachable staging keys, never an active slot.
        let pages = local_pages(b, Key(old.slot))
            .await?
            .context("invalid staged page count")?;
        retire(&mut batch, Key(old.slot), &pages);
    }
    let mut token = ticket.token;
    if let Some(delta) = delta {
        ensure!(
            delta.token > token && (1..=INLINE_PAGES).contains(&delta.pages.len()),
            "invalid staged delta"
        );
        token = delta.token;
        let mut previous = None;
        for (index, page) in delta.pages {
            ensure!(
                index < ticket.size / BLOCK as u64
                    && previous.is_none_or(|p| index > p)
                    && page.len() == BLOCK,
                "invalid staged page"
            );
            previous = Some(index);
            batch.put_bytes(Bytes::copy_from_slice(&slot.at(index)), page);
        }
    }
    batch.put(slot.at(META), metadata(ticket.size, token));
    batch.put(descriptor(slot), encoded);
    Route::Prepared(ticket).write(&mut batch, logical)?;
    commit_control(b, batch).await?;
    open_ticket(b, ticket).await?;
    Ok(ticket)
}

#[cfg(test)]
use control::Stop;

#[cfg(test)]
mod tests {
    use super::super::tests::Scratch;
    use super::*;
    use greff_wal::slatedb::config::CheckpointScope;

    const NAME: &str = "data";
    const APP: &str = "moving";

    async fn seed(store: &Store, count: usize) -> Result<Vec<u8>> {
        store.cell.create(APP, NAME, 8 << 20).await?;
        let data: Vec<u8> = (0..count)
            .flat_map(|i| [1 + (i % 251) as u8; BLOCK])
            .collect();
        let d = store.cell.attach(APP, NAME).await?;
        d.commit(d.own(&[(0, &data)])?).await?;
        Ok(data)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn rejected_offer_releases_only_unshared_holds() -> Result<()> {
        let a = Scratch::new();
        let store = Store::open(a.path(), true).await?;
        seed(&store, 4).await?;
        let cell = &store.cell;
        cell.create("second", NAME, 8 << 20).await?;
        let d = cell.attach("second", NAME).await?;
        d.commit(d.own(&[(0, &[3; BLOCK])])?).await?;
        drop(d);
        cell.db
            .flush_with_options(FlushOptions {
                flush_type: FlushType::MemTable,
            })
            .await?;
        let seq = cell.db.last_committed_seq();
        let version = cell.db.current_manifest_id();
        let project_one =
            |app: &str, id| project(cell, 1, Key::new(app, NAME), version, seq, Some(id));
        let (first, second) = tokio::try_join!(project_one(APP, 1), project_one("second", 2))?;
        let path = first.unwrap().grants.remove(0).source;
        assert_eq!(path, second.unwrap().grants[0].source);
        OfferHolds(Some(1)).finish(cell, false).await?;
        assert!(path.is_file());
        OfferHolds(Some(2)).finish(cell, false).await?;
        assert!(!path.try_exists()?);
        tokio::try_join!(project_one(APP, 3), project_one("second", 4))?;
        OfferHolds(Some(4)).finish(cell, true).await?;
        OfferHolds(Some(3)).finish(cell, false).await?;
        assert!(path.is_file());
        project_one(APP, 5).await?;
        OfferHolds(Some(5)).finish(cell, false).await?;
        assert!(path.is_file());
        assert!(cell.region.offers.lock().unwrap().is_empty());
        store.close().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn projection_excludes_later_wal_but_requires_drained_sequence() -> Result<()> {
        let a = Scratch::new();
        let src = Store::open(a.path(), true).await?;
        let data = seed(&src, 4).await?;
        let key = Key::new(APP, NAME);
        let _gate = src.cell.access.reserve(key)?;
        let through = src.cell.db.last_committed_seq();
        src.cell
            .db
            .flush_with_options(FlushOptions {
                flush_type: FlushType::MemTable,
            })
            .await?;
        // One published volume, followed by a known WAL-only neighbor.
        src.cell.create("neighbor", NAME, 8 << 20).await?;
        let newer = src.cell.db.last_committed_seq();
        let cut = src
            .cell
            .db
            .create_checkpoint(CheckpointScope::Durable, &CheckpointOptions::default())
            .await?;
        let admin = AdminBuilder::new(
            PREFIX,
            Arc::new(LocalFileSystem::new_with_prefix(&src.cell.region.root)?),
        )
        .build();
        let manifest = admin.read_manifest(Some(cut.manifest_id)).await?.unwrap();
        assert!(manifest.last_l0_seq() >= through && manifest.last_l0_seq() < newer);
        assert!(manifest.next_wal_sst_id() > manifest.replay_after_wal_id() + 1);
        let view = project(&src.cell, 19, key, cut.manifest_id, through, None)
            .await?
            .unwrap();
        let run = mount(&src.cell, view, false).await?;
        assert_eq!(run.get(0).await?.unwrap().as_ref(), &data[..BLOCK]);
        drop(run);
        assert!(
            project(&src.cell, 19, key, cut.manifest_id, newer, None)
                .await
                .is_err()
        );
        admin.delete_checkpoint(cut.id).await?;
        src.close().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn published_volume_skips_neighbor_flush_and_survives_gc() -> Result<()> {
        let (a, b) = (Scratch::new(), Scratch::new());
        let src = Store::open(a.path(), true).await?;
        let dst = Store::open(b.path(), true).await?;
        seed(&src, 4).await?;
        let key = Key::new(APP, NAME);
        let through = src.cell.db.last_committed_seq();
        src.cell
            .db
            .flush_with_options(FlushOptions {
                flush_type: FlushType::MemTable,
            })
            .await?;
        src.cell.create("neighbor", NAME, 8 << 20).await?;
        let db = &src.cell.db;
        let version = db.current_manifest_id();
        assert!(db.manifest().last_l0_seq() < db.last_committed_seq());
        // Simulate losing a stale manifest before we could read it.
        // Version zero never exists. Only a newer version permits retry.
        {
            let _lease = src.cell.access.reserve(key)?;
            assert!(project(&src.cell, 1, key, 0, through, None).await.is_err());
            assert!(export(&src.cell, 1, key, 0, through, None).await?.is_some());
        }
        transfer(&src.cell, &dst.cell, key, Stop::Never).await?;
        assert_eq!(db.current_manifest_id(), version);
        assert!(db.manifest().last_l0_seq() < db.last_committed_seq());
        src.close().await?;
        // Lose the original directory entries before the first read.
        let objects = a.path().join(".local-wal/objects");
        fs::rename(
            objects.join(PREFIX).join("compacted"),
            objects.join("retired"),
        )?;
        let disk = dst.cell.attach(APP, NAME).await?;
        assert_eq!(disk.page(2).await?.unwrap()[0], 3);
        drop(disk);
        dst.close().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn staged_page_limit_and_repeat_without_writes() -> Result<()> {
        let (a, b) = (Scratch::new(), Scratch::new());
        let src = Store::open(a.path(), true).await?;
        let dst = Store::open(b.path(), true).await?;
        let key = Key::new(APP, NAME);
        seed(&src, INLINE_PAGES + 2).await?;
        transfer(&src.cell, &dst.cell, key, Stop::Never).await?;
        let disk = dst.cell.attach(APP, NAME).await?;
        let old = disk.key;
        let mut pages = vec![0; BLOCK * INLINE_PAGES];
        pages[BLOCK..].fill(72);
        disk.commit(disk.own(&[(0, &pages)])?).await?;
        drop(disk);
        let versions = (
            src.cell.db.current_manifest_id(),
            dst.cell.db.current_manifest_id(),
        );
        // At the cap, stage the entire slot, including an explicit zero mask.
        transfer(&dst.cell, &src.cell, key, Stop::Never).await?;
        assert!(dst.cell.db.get(old.at(0)).await?.is_none());
        assert!(dst.cell.db.get(descriptor(old)).await?.is_none());
        transfer(&src.cell, &dst.cell, key, Stop::Never).await?;
        assert_eq!(
            versions,
            (
                src.cell.db.current_manifest_id(),
                dst.cell.db.current_manifest_id()
            )
        );
        let disk = dst.cell.attach(APP, NAME).await?;
        assert_eq!(disk.durable_token(), 2_u64.to_be_bytes());
        assert_eq!(disk.imports.len(), 1);
        let mut out = vec![1; pages.len()];
        disk.read(0, &mut out).await?;
        assert_eq!(out, pages);
        // The 33rd distinct page forces the whole slot through projection.
        disk.commit(disk.own(&[(pages.len() as u64, &[53; BLOCK])])?)
            .await?;
        drop(disk);
        transfer(&dst.cell, &src.cell, key, Stop::Never).await?;
        assert!(dst.cell.db.current_manifest_id() > versions.1);
        let disk = src.cell.attach(APP, NAME).await?;
        assert_eq!(disk.imports.len(), 2);
        assert_eq!(disk.durable_token(), 3_u64.to_be_bytes());
        disk.read(0, &mut out).await?;
        assert_eq!(out, pages);
        assert_eq!(disk.page(INLINE_PAGES as u64).await?.unwrap()[0], 53);
        assert_eq!(
            disk.page(INLINE_PAGES as u64 + 1).await?.unwrap()[0],
            (INLINE_PAGES + 2) as u8
        );
        drop(disk);
        src.close().await?;
        dst.close().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn staged_pages_retry_after_source_writes() -> Result<()> {
        let (a, b) = (Scratch::new(), Scratch::new());
        let src = Store::open(a.path(), true).await?;
        let dst = Store::open(b.path(), true).await?;
        let key = Key::new(APP, NAME);
        seed(&src, 3).await?;
        transfer(&src.cell, &dst.cell, key, Stop::Never).await?;
        let disk = dst.cell.attach(APP, NAME).await?;
        disk.commit(disk.own(&[(0, &[33; BLOCK])])?).await?;
        drop(disk);
        assert!(
            transfer(&dst.cell, &src.cell, key, Stop::Prepared)
                .await
                .unwrap_err()
                .to_string()
                .contains("injected")
        );
        let Route::Prepared(t) = Route::decode(&src.cell.db.get(key.at(META)).await?.unwrap())?
        else {
            unreachable!()
        };
        let prior = Key(t.slot);
        assert_eq!(src.cell.page(prior, 0).await?.unwrap()[0], 33);
        assert!(src.cell.attach(APP, NAME).await.is_err());
        let disk = dst.cell.attach(APP, NAME).await?;
        assert_eq!(disk.page(0).await?.unwrap()[0], 33);
        disk.commit(disk.own(&[(512, &[77; 512])])?).await?;
        drop(disk);
        transfer(&dst.cell, &src.cell, key, Stop::Never).await?;
        assert!(src.cell.db.get(prior.at(0)).await?.is_none());
        assert!(src.cell.db.get(prior.at(META)).await?.is_none());
        let disk = src.cell.attach(APP, NAME).await?;
        assert_eq!(disk.durable_token(), 3u64.to_be_bytes());
        let page = disk.page(0).await?.unwrap();
        assert_eq!(page[0], 33);
        assert_eq!(page[512], 77);
        assert_eq!(disk.page(2).await?.unwrap()[0], 3);
        drop(disk);
        src.close().await?;
        dst.close().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn pending_write_owns_lease_until_completion() -> Result<()> {
        let (a, b) = (Scratch::new(), Scratch::new());
        let src = Store::open(a.path(), true).await?;
        let dst = Store::open(b.path(), true).await?;
        seed(&src, 4).await?;
        let mut disk = src.cell.attach(APP, NAME).await?;
        assert!(src.cell.attach(APP, NAME).await.is_err());
        let StoragePoll::Pending(completion) = disk.poll_commit_batch(&[(0, &[66; BLOCK])]) else {
            anyhow::bail!("expected pending commit");
        };
        drop(disk);
        let key = Key::new(APP, NAME);
        let err = transfer(&src.cell, &dst.cell, key, Stop::Never)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("still attached"), "{err:#}");
        assert!(dst.cell.attach(APP, NAME).await.is_err());
        completion.await?;
        transfer(&src.cell, &dst.cell, key, Stop::Never).await?;
        let disk = dst.cell.attach(APP, NAME).await?;
        assert_eq!(disk.page(0).await?.unwrap()[0], 66);
        assert_eq!(disk.durable_token(), 2_u64.to_be_bytes());
        assert!(src.cell.attach(APP, NAME).await.is_err());
        drop(disk);
        src.close().await?;
        dst.close().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn move_recover_mask_and_return() -> Result<()> {
        let (a, b) = (Scratch::new(), Scratch::new());
        let key = Key::new(APP, NAME);
        let src = Store::open(a.path(), true).await?;
        let dst = Store::open(b.path(), true).await?;
        let mut expected = seed(&src, 128).await?;
        src.cell.create("neighbor", NAME, 8 << 20).await?;
        dst.cell.create("neighbor", NAME, 8 << 20).await?;
        let neighbor = dst.cell.attach("neighbor", NAME).await?;
        neighbor.commit(neighbor.own(&[(0, &[77; BLOCK])])?).await?;
        transfer(&src.cell, &dst.cell, key, Stop::Never).await?;
        assert!(src.cell.attach(APP, NAME).await.is_err());
        assert_eq!(dst.cell.region.requests.load(Ordering::Relaxed), 0);
        assert_eq!(neighbor.page(0).await?.unwrap()[0], 77);
        drop(neighbor);
        src.close().await?;
        dst.close().await?;

        let dst = Store::open(b.path(), false).await?;
        let disk = dst.cell.attach(APP, NAME).await?;
        assert_eq!(disk.durable_token(), 1u64.to_be_bytes());
        assert_eq!(disk.page(23).await?.unwrap()[0], 24);
        assert!(disk.page(130).await?.is_none());
        disk.commit(disk.own(&[(0, &[0; BLOCK]), (4608, &[42; 512])])?)
            .await?;
        expected[..BLOCK].fill(0);
        expected[4608..5120].fill(42);
        assert_eq!(disk.durable_token(), 2u64.to_be_bytes());
        drop(disk);
        let src = Store::open(a.path(), false).await?;
        transfer(&dst.cell, &src.cell, key, Stop::Never).await?;
        assert!(dst.cell.attach(APP, NAME).await.is_err());
        let home = src.cell.attach(APP, NAME).await?;
        let mut out = vec![0; expected.len()];
        home.read(0, &mut out).await?;
        assert_eq!(out.as_slice(), expected.as_slice());
        drop(home);
        src.close().await?;
        dst.close().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn retry_after_each_decision() -> Result<()> {
        let (a, b) = (Scratch::new(), Scratch::new());
        let key = Key::new(APP, NAME);
        let src = Store::open(a.path(), true).await?;
        let dst = Store::open(b.path(), true).await?;
        seed(&src, 4).await?;
        assert!(
            transfer(&src.cell, &dst.cell, key, Stop::Prepared)
                .await
                .unwrap_err()
                .to_string()
                .contains("injected")
        );
        assert!(dst.cell.attach(APP, NAME).await.is_err());
        let still = src.cell.attach(APP, NAME).await?;
        still.commit(still.own(&[(0, &[33; BLOCK])])?).await?;
        drop(still);
        assert!(
            transfer(&src.cell, &dst.cell, key, Stop::Fenced)
                .await
                .unwrap_err()
                .to_string()
                .contains("injected")
        );
        assert!(src.cell.attach(APP, NAME).await.is_err());
        assert!(dst.cell.attach(APP, NAME).await.is_err());
        src.close().await?;
        dst.close().await?;
        let src = Store::open(a.path(), false).await?;
        let dst = Store::open(b.path(), false).await?;
        transfer(&src.cell, &dst.cell, key, Stop::Never).await?;
        transfer(&src.cell, &dst.cell, key, Stop::Never).await?;
        assert!(src.cell.attach(APP, NAME).await.is_err());
        let new = dst.cell.attach(APP, NAME).await?;
        assert_eq!(new.page(0).await?.unwrap()[0], 33);
        drop(new);
        src.close().await?;
        dst.close().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn promote_then_reopen_offline() -> Result<()> {
        let (a, b) = (Scratch::new(), Scratch::new());
        let src = Store::open(a.path(), true).await?;
        let dst = Store::open(b.path(), true).await?;
        let expected = seed(&src, 512).await?;
        transfer(&src.cell, &dst.cell, Key::new(APP, NAME), Stop::Never).await?;
        src.close().await?;
        let disk = dst.cell.attach(APP, NAME).await?;
        let stats = &dst.cell.region;
        stats.delay.store(2, Ordering::Relaxed);
        let start = std::time::Instant::now();
        assert_eq!(disk.page(14).await?.unwrap()[0], 15);
        let first = start.elapsed();
        let misses = stats.requests.load(Ordering::Relaxed);
        for _ in 0..32 {
            assert_eq!(disk.page(14).await?.unwrap()[0], 15);
        }
        assert_eq!(misses, stats.requests.load(Ordering::Relaxed));
        assert!(misses > 0);
        assert_eq!(stats.copies.load(Ordering::Relaxed), 0);
        let mut out = vec![0; expected.len()];
        disk.read(0, &mut out).await?;
        assert_eq!(out, expected);
        stats.join().await;
        eprintln!(
            "first {first:?}, first requests {misses}, total remote {} bytes in {} requests, promotions {}",
            stats.transferred.load(Ordering::Relaxed),
            stats.requests.load(Ordering::Relaxed),
            stats.copies.load(Ordering::Relaxed)
        );
        assert_eq!(stats.copies.load(Ordering::Relaxed), 1);
        drop(disk);
        dst.close().await?;
        drop(a);
        fs::remove_dir_all(b.path().join(".local-wal/block-cache"))?;
        let dst = Store::open(b.path(), false).await?;
        let disk = dst.cell.attach(APP, NAME).await?;
        out.fill(0);
        disk.read(0, &mut out).await?;
        assert_eq!(out, expected);
        assert_eq!(dst.cell.region.requests.load(Ordering::Relaxed), 0);
        drop(disk);
        dst.close().await
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn return_reuses_origin_even_after_remote_promotion() -> Result<()> {
        let (a, b) = (Scratch::new(), Scratch::new());
        let src = Store::open(a.path(), true).await?;
        let dst = Store::open(b.path(), true).await?;
        let expected = seed(&src, 256).await?;
        let logical = Key::new(APP, NAME);
        transfer(&src.cell, &dst.cell, logical, Stop::Never).await?;
        let disk = dst.cell.attach(APP, NAME).await?;
        let mut out = vec![0; expected.len()];
        disk.read(0, &mut out).await?;
        dst.cell.region.join().await;
        assert_eq!(dst.cell.region.copies.load(Ordering::Relaxed), 1);
        drop(disk);
        transfer(&dst.cell, &src.cell, logical, Stop::Never).await?;
        dst.close().await?;
        drop(b);
        let disk = src.cell.attach(APP, NAME).await?;
        out.fill(0);
        disk.read(0, &mut out).await?;
        assert_eq!(out, expected);
        assert_eq!(src.cell.region.requests.load(Ordering::Relaxed), 0);
        drop(disk);
        src.close().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn missing_origin_is_never_a_hole() -> Result<()> {
        let (a, b) = (Scratch::new(), Scratch::new());
        let src = Store::open(a.path(), true).await?;
        let dst = Store::open(b.path(), true).await?;
        seed(&src, 32).await?;
        transfer(&src.cell, &dst.cell, Key::new(APP, NAME), Stop::Never).await?;
        src.close().await?;
        let disk = dst.cell.attach(APP, NAME).await?;
        let held = a.path().join(".local-wal/objects/held");
        let hidden = a.path().join("unreachable");
        fs::rename(&held, &hidden)?;
        let token = disk.durable_token();
        assert!(disk.page(0).await.is_err());
        assert!(disk.commit(disk.own(&[(512, &[42; 512])])?).await.is_err());
        assert_eq!(token, disk.durable_token());
        disk.commit(disk.own(&[(0, &[0; BLOCK])])?).await?;
        assert_eq!(disk.page(0).await?.unwrap().as_ref(), &[0; BLOCK]);
        fs::rename(&hidden, &held)?;
        assert_eq!(disk.page(1).await?.unwrap()[0], 2);
        assert_eq!(disk.page(0).await?.unwrap()[0], 0);
        drop(disk);
        dst.close().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn refuse_occupied_destination_and_locked_stores() -> Result<()> {
        let (a, b) = (Scratch::new(), Scratch::new());
        let src = Store::open(a.path(), true).await?;
        let dst = Store::open(b.path(), true).await?;
        assert!(Store::open(a.path(), false).await.is_err());
        seed(&src, 8).await?;
        seed(&dst, 4).await?;
        let error = transfer(&src.cell, &dst.cell, Key::new(APP, NAME), Stop::Never)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("already exists"));
        assert_eq!(
            src.cell.attach(APP, NAME).await?.page(6).await?.unwrap()[0],
            7
        );
        assert!(dst.cell.attach(APP, NAME).await?.page(6).await?.is_none());
        src.close().await?;
        dst.close().await
    }

    // Exit a child without closing either store. The coordinator process
    // recovering the decision must rely on the actual WAL on disk.
    #[test]
    fn crash_between_fence_and_activation() -> Result<()> {
        const CHILD: &str = "OFFSCRIPT_MOVE_CRASH_FIXTURE";
        const DELTA: &str = "OFFSCRIPT_MOVE_CRASH_WITH_DELTA";
        if let Some(root) = std::env::var_os(CHILD) {
            let path = Path::new(&root);
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?
                .block_on(async {
                    let a = Store::open(&path.join("a"), true).await?;
                    let b = Store::open(&path.join("b"), true).await?;
                    let key = Key::new(APP, NAME);
                    if std::env::var_os(DELTA).is_some() {
                        transfer(&b.cell, &a.cell, key, Stop::Never).await?;
                        let disk = a.cell.attach(APP, NAME).await?;
                        disk.commit(disk.own(&[(0, &[81; BLOCK])])?).await?;
                    }
                    let err = transfer(&a.cell, &b.cell, key, Stop::Fenced)
                        .await
                        .unwrap_err();
                    assert!(
                        err.to_string().contains("injected stop after fence"),
                        "{err:#}"
                    );
                    std::process::exit(75);
                    #[allow(unreachable_code)]
                    Ok::<_, anyhow::Error>(())
                })?;
        }
        for delta in [false, true] {
            let dir = Scratch::new();
            let a = dir.path().join("a");
            let b = dir.path().join("b");
            fs::create_dir(&a)?;
            fs::create_dir(&b)?;
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?;
            runtime.block_on(async {
                let store = Store::open(if delta { &b } else { &a }, true).await?;
                seed(&store, 32).await?;
                store.close().await
            })?;
            let mut child = std::process::Command::new(std::env::current_exe()?);
            if delta {
                child.env(DELTA, "1");
            }
            let status = child
                .args([
                    "--exact",
                    "unikernel_local_wal::migration::tests::crash_between_fence_and_activation",
                    "--nocapture",
                ])
                .env(CHILD, dir.path())
                .status()?;
            assert_eq!(status.code(), Some(75));
            move_volume(&a, &b, APP, NAME)?;
            runtime.block_on(async {
                let src = Store::open(&a, false).await?;
                let dst = Store::open(&b, false).await?;
                assert!(src.cell.attach(APP, NAME).await.is_err());
                let disk = dst.cell.attach(APP, NAME).await?;
                assert_eq!(disk.page(18).await?.unwrap()[0], 19);
                assert_eq!(disk.page(0).await?.unwrap()[0], if delta { 81 } else { 1 });
                assert_eq!(
                    disk.durable_token(),
                    (if delta { 2_u64 } else { 1 }).to_be_bytes()
                );
                assert_eq!(disk.imports.len(), 1);
                drop(disk);
                src.close().await?;
                dst.close().await
            })?;
        }
        Ok(())
    }
    // The 16 volumes start together. The live compactor can publish new
    // physical objects between moves. Each gets at most one replica across
    // all readers. Run a neighboring writer during those reads.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn sixteen_volumes_share_physical_copies() -> Result<()> {
        let (a, b) = (Scratch::new(), Scratch::new());
        let src = Store::open(a.path(), true).await?;
        let dst = Store::open(b.path(), true).await?;
        let name = |i: usize| format!("tenant-{i}");
        let mut keys = Vec::new();
        for i in 0..16 {
            let app = name(i);
            let k = Key::new(&app, NAME);
            src.cell.create(&app, NAME, 8 << 20).await?;
            let disk = src.cell.attach(&app, NAME).await?;
            disk.commit(disk.own(&[(0, &vec![i as u8 + 1; 64 * BLOCK])])?)
                .await?;
            keys.push(k);
        }
        let start = std::time::Instant::now();
        let mut disks = Vec::new();
        for (i, key) in keys.into_iter().enumerate() {
            transfer(&src.cell, &dst.cell, key, Stop::Never).await?;
            disks.push(dst.cell.attach(&name(i), NAME).await?);
        }
        let elapsed = start.elapsed();
        let region = &dst.cell.region;
        assert_eq!(region.requests.load(Ordering::Relaxed), 0);
        let files = region.placement_count();
        let holds = fs::read_dir(src.cell.region.root.join("held"))?.count();
        assert_eq!(files, holds);
        assert!((1..16).contains(&files));
        src.close().await?;
        dst.cell.create("neighbor", NAME, 8 << 20).await?;
        let neighbor = dst.cell.attach("neighbor", NAME).await?;
        region.delay.store(2, Ordering::Relaxed);
        let mut work = tokio::task::JoinSet::new();
        for (i, disk) in disks.into_iter().enumerate() {
            work.spawn(async move {
                let mut out = vec![0; 64 * BLOCK];
                disk.read(0, &mut out).await?;
                ensure!(
                    out.iter().all(|&b| b == i as u8 + 1),
                    "volume data mismatch"
                );
                Ok::<_, anyhow::Error>(())
            });
        }
        let write = std::time::Instant::now();
        neighbor.commit(neighbor.own(&[(0, &[8; BLOCK])])?).await?;
        let flush = write.elapsed();
        while let Some(job) = work.join_next().await {
            job??;
        }
        region.join().await;
        let copies = region.copies.load(Ordering::Relaxed) as usize;
        assert!((1..=files).contains(&copies));
        assert_eq!(fs::read_dir(region.root.join("replicas"))?.count(), copies);
        eprintln!(
            "16 handoffs {elapsed:?}, neighboring commit {flush:?}, {} remote bytes in {} requests, {copies} copies of {files} distinct SSTs",
            region.transferred.load(Ordering::Relaxed),
            region.requests.load(Ordering::Relaxed)
        );
        drop(neighbor);
        dst.close().await
    }
}
