//! Offline local-WAL handoff. Both cell directory locks cover the entire
//! protocol. The source fence is the irreversible decision. A prepared
//! target cannot serve until we observe that exact decision.
use super::replica::{Grant, ImportStore};
use super::*;
use greff_wal::slatedb::{
    CloneSourceSpec, DbReader, DbReaderMode,
    admin::AdminBuilder,
    config::{CheckpointOptions, CheckpointScope, DbReaderOptions},
    object_store::{ObjectStoreExt, memory::InMemory, path::Path as ObjectPath},
};
use serde::{Deserialize, Serialize};
use std::ops::Bound::{Excluded, Included};

const CUT: &str = "projection";
const BUCKET: &[u8] = b"local-wal/bucket/v1";
const MAGIC: &[u8] = b"OSMOVE01";
// Admission limits keep repeated moves from creating unbounded read plans.
const RUNS: usize = 16;
const MAX_DESCRIPTOR: usize = 4 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Ticket {
    lineage: u128,
    from: u128,
    to: u128,
    slot: [u8; 32],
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

async fn views(cell: &Cell, slot: Key) -> Result<Vec<View>> {
    let record = cell
        .db
        .get(descriptor(slot))
        .await?
        .context("missing import descriptor")?;
    ensure!(
        record.len() <= MAX_DESCRIPTOR,
        "oversized import descriptor"
    );
    let views: Vec<View> = bincode::deserialize(&record)?;
    ensure!(views.len() <= RUNS, "too many imported runs");
    Ok(views)
}

async fn mount(cell: &Cell, view: View) -> Result<Run> {
    let store = ImportStore::open(
        cell.region.clone(),
        view.origin,
        &view.grants,
        manifest_key(CUT, view.manifest_id),
        view.manifest.into(),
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
        Route::Prepared(_) => anyhow::bail!("volume is prepared, retry the original move"),
        Route::Moved(_) => anyhow::bail!("volume moved to another store"),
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
    for view in views(cell, slot).await? {
        imports.push(mount(cell, view).await?);
    }
    Ok((slot, meta, imports.into_boxed_slice()))
}

// Project only data keys. The destination stores its own metadata and
// never inherits another cell's routing records or writer authority.
// Build the clone in RAM with a copy of the sealed manifest. Its ordinary
// full-parent pin exists only in this scratch store.
async fn project(cell: &Cell, origin: u128, key: Key, version: u64) -> Result<Option<View>> {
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
    let root = cell.region.root.clone();
    // Owner-local links survive normal SlateDB GC. No link crosses stores.
    // One record per owner/file also lets two exported prefixes share a file.
    let grants = tokio::task::spawn_blocking(move || -> Result<Vec<Grant>> {
        let dir = root.join("held");
        fs::create_dir_all(&dir)?;
        File::open(&root)?.sync_all()?;
        let mut grants = Vec::with_capacity(names.len());
        for name in names {
            let original = root.join(PREFIX).join("compacted").join(&name);
            let source = dir.join(&name);
            match fs::hard_link(&original, &source) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    use std::os::unix::fs::MetadataExt;
                    let expected = fs::metadata(&original)?;
                    let held = fs::metadata(&source)?;
                    ensure!(
                        (expected.dev(), expected.ino()) == (held.dev(), held.ino()),
                        "immutable table identity conflict"
                    );
                }
                Err(e) => return Err(e.into()),
            }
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

async fn export(cell: &Cell, origin: u128, key: Key) -> Result<Option<View>> {
    cell.db
        .flush_with_options(FlushOptions {
            flush_type: FlushType::MemTable,
        })
        .await?;
    let pin = cell
        .db
        .create_checkpoint(
            CheckpointScope::All,
            &CheckpointOptions {
                lifetime: Some(Duration::from_secs(300)),
                ..Default::default()
            },
        )
        .await?;
    let result = project(cell, origin, key, pin.manifest_id).await;
    let admin = AdminBuilder::new(
        PREFIX,
        Arc::new(LocalFileSystem::new_with_prefix(&cell.region.root)?.with_fsync(true)),
    )
    .build();
    admin.delete_checkpoint(pin.id).await?;
    result
}

async fn identity(cell: &Cell) -> Result<u128> {
    if let Some(id) = cell.db.get(BUCKET).await? {
        return Ok(u128::from_le_bytes(id.as_ref().try_into()?));
    }
    let id = rand::random::<u128>();
    let mut batch = WriteBatch::new();
    batch.put(BUCKET, id.to_le_bytes());
    cell.commit(batch).await?;
    Ok(id)
}

async fn set_route(cell: &Cell, key: Key, route: Route) -> Result<()> {
    let mut batch = WriteBatch::new();
    route.write(&mut batch, key)?;
    cell.commit(batch).await
}

#[derive(Clone, Copy, PartialEq)]
enum Stop {
    Never,
    #[cfg(test)]
    Prepared,
    #[cfg(test)]
    Fenced,
}

async fn transfer(a: &Cell, b: &Cell, logical: Key, _stop: Stop) -> Result<()> {
    let head =
        a.db.get(logical.at(META))
            .await?
            .context("missing source volume")?;
    let from = identity(a).await?;
    let to = identity(b).await?;
    ensure!(from != to, "stores have the same identity");
    let target = match b.db.get(logical.at(META)).await? {
        Some(value) if value.len() == 16 => anyhow::bail!("destination volume already exists"),
        Some(value) => Some(Route::decode(&value)?),
        None => None,
    };
    let (lineage, key, mut older, meta, base_token) = if head.len() == 16 {
        (from, logical, Vec::new(), head, 0)
    } else {
        match Route::decode(&head)? {
            Route::Moved(t) => {
                ensure!(
                    t.from == from && t.to == to,
                    "different destination owns this volume"
                );
                if target == Some(Route::Active(t)) {
                    return Ok(());
                }
                ensure!(
                    target == Some(Route::Prepared(t)),
                    "destination attempt mismatch"
                );
                open_ticket(b, t).await?;
                return set_route(b, logical, Route::Active(t)).await;
            }
            Route::Prepared(_) => anyhow::bail!("source has an unfinished incoming move"),
            Route::Active(t) => {
                ensure!(t.to == from, "invalid source store identity");
                let slot = Key(t.slot);
                let meta =
                    a.db.get(slot.at(META))
                        .await?
                        .context("missing source slot")?;
                ensure!(decode_metadata(&meta)?.0 == t.size, "source size changed");
                (t.lineage, slot, views(a, slot).await?, meta, t.token)
            }
        }
    };
    let (size, token) = decode_metadata(&meta)?;
    match target {
        None => {}
        Some(Route::Moved(t)) if t.lineage == lineage => {}
        Some(Route::Prepared(t)) if t.lineage == lineage && t.from == from && t.to == to => {}
        _ => anyhow::bail!("destination volume already exists or has another pending move"),
    }
    let ticket = Ticket {
        lineage,
        from,
        to,
        slot: rand::random(),
        size,
        token,
    };
    let slot = Key(ticket.slot);
    ensure!(b.db.get(slot.at(META)).await?.is_none(), "slot collision");
    // Only page commits advance the token. With no local delta we can
    // reuse the old runs without publishing a metadata-only SST or
    // accumulating empty levels on repeated moves.
    ensure!(token >= base_token, "source token regressed");
    let first = if token == base_token {
        None
    } else {
        Some(
            export(a, from, key)
                .await?
                .context("missing changed volume pages")?,
        )
    };
    let region = a.region.clone();
    let destination = b.region.clone();
    // Flatten origins. Never route reads through another VM or its database.
    older = tokio::task::spawn_blocking(move || -> Result<_> {
        for view in &mut older {
            for grant in &mut view.grants {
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
    if let Some(view) = first {
        older.insert(0, view);
    }
    ensure!(older.len() <= RUNS, "import run limit reached");
    let encoded = bincode::serialize(&older)?;
    ensure!(
        encoded.len() <= MAX_DESCRIPTOR,
        "import descriptor too large"
    );
    let mut batch = WriteBatch::new();
    if let Some(Route::Prepared(old)) = target {
        // A may have accepted more writes since an interrupted prepare.
        // Discard only the unreachable staging keys, never an active slot.
        batch.delete(descriptor(Key(old.slot)));
        batch.delete(Key(old.slot).at(META));
    }
    batch.put(slot.at(META), meta);
    batch.put(descriptor(slot), encoded);
    Route::Prepared(ticket).write(&mut batch, logical)?;
    b.commit(batch).await?;
    open_ticket(b, ticket).await?;
    #[cfg(test)]
    if _stop == Stop::Prepared {
        anyhow::bail!("injected stop after prepare");
    }
    set_route(a, logical, Route::Moved(ticket)).await?;
    #[cfg(test)]
    if _stop == Stop::Fenced {
        anyhow::bail!("injected stop after fence");
    }
    set_route(b, logical, Route::Active(ticket)).await
}

pub(crate) fn move_volume(source: &Path, destination: &Path, app: &str, name: &str) -> Result<()> {
    crate::unikernel_package::validate_app_name(app)?;
    crate::unikernel_volume::validate_volume_name(name)?;
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?
        .block_on(async {
            let src = Store::open(source, false).await?;
            let result = async {
                fs::create_dir_all(destination)?;
                let dst = Store::open(destination, true).await?;
                let result = transfer(&src.cell, &dst.cell, Key::new(app, name), Stop::Never).await;
                let closed = dst.close().await;
                result.and(closed)
            }
            .await;
            let closed = src.close().await;
            result.and(closed)
        })
}

#[cfg(test)]
mod tests {
    use super::super::tests::Scratch;
    use super::*;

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
        if let Some(root) = std::env::var_os(CHILD) {
            let path = Path::new(&root);
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?
                .block_on(async {
                    let a = Store::open(&path.join("a"), false).await?;
                    let b = Store::open(&path.join("b"), true).await?;
                    let err = transfer(&a.cell, &b.cell, Key::new(APP, NAME), Stop::Fenced)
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
            let store = Store::open(&a, true).await?;
            seed(&store, 32).await?;
            store.close().await
        })?;
        let status = std::process::Command::new(std::env::current_exe()?)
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
            assert_eq!(
                dst.cell.attach(APP, NAME).await?.page(18).await?.unwrap()[0],
                19
            );
            src.close().await?;
            dst.close().await
        })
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
