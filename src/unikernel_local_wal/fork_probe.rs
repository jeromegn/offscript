//! Storage experiments for docs/unikernel-volume-forks.md. No deploy path.
use super::{tests::Scratch, *};
use greff_wal::slatedb::{
    CloneSourceSpec, DbReader, DbReaderMode, DbReaderSnapshot,
    admin::{Admin, AdminBuilder},
    config::{CheckpointOptions, CheckpointScope},
};
use std::ops::Bound::{Excluded, Included};

async fn publish(db: &Db) -> Result<()> {
    db.flush_with_options(FlushOptions {
        flush_type: FlushType::MemTable,
    })
    .await?;
    Ok(())
}

fn newest_file(db: &Db, dir: &Path) -> std::path::PathBuf {
    let id = db.manifest().l0().front().unwrap().sst.id.value();
    let path = dir.join(format!("{id}.sst"));
    assert!(path.exists());
    path
}

// Overwrite just the neighbor. Check a second file created after the
// fork as a positive control that physical reclamation actually ran.
async fn collect_neighbor(
    db: &Db,
    admin: &Admin,
    neighbor: Key,
    old: &Path,
    expect_pinned: bool,
) -> Result<()> {
    let write = async |n: u8| -> Result<()> {
        db.put(neighbor.at(0), [n; BLOCK]).await?;
        publish(db).await
    };
    write(40).await?;
    let control = newest_file(db, old.parent().unwrap());
    for n in 41..=48 {
        write(n).await?;
    }
    // No further writes, isolated test directories only. Disable unrelated
    // collectors and shorten the minimum age for this test.
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let current = admin.read_manifest(None).await?.unwrap();
            let is_live = |p: &Path| {
                let name = p.file_stem().unwrap().to_str().unwrap();
                current
                    .all_sst_views()
                    .any(|v| v.sst.id.value().to_string() == name)
            };
            if !is_live(&control) && !is_live(old) {
                // All readers of old files have closed. Simulate expiration
                // of SlateDB's short compaction grace periods in this
                // disposable store. Leave permanent pins entirely alone.
                for cp in current
                    .checkpoints()
                    .iter()
                    .filter(|cp| cp.expire_time.is_some())
                {
                    admin
                        .refresh_checkpoint(cp.id, Some(Duration::ZERO))
                        .await?;
                }
                admin
                    .run_gc_once(GarbageCollectorOptions {
                        manifest_options: None,
                        wal_options: None,
                        wal_fence_options: None,
                        compactions_options: None,
                        detach_options: None,
                        compacted_options: Some(GarbageCollectorDirectoryOptions {
                            min_age: Duration::ZERO,
                            dry_run: false,
                            interval: None,
                        }),
                        ..Default::default()
                    })
                    .await?;
                if !control.try_exists()? {
                    eprintln!(
                        "GC: neighbor retained {}, control retained false",
                        old.try_exists()?
                    );
                    assert_eq!(old.try_exists()?, expect_pinned);
                    return Ok::<_, anyhow::Error>(());
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .context("old SSTs did not compact and GC")??;
    Ok(())
}

// Recheck on SlateDB upgrades. A change in retention could let us simplify
// migration even if the projected keys visible to readers stay identical.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "inspect the pinned SlateDB revision's clone retention"]
async fn projected_clone_pin() -> Result<()> {
    let dir = Scratch::new();
    let objects: Arc<dyn ObjectStore> = Arc::new(LocalFileSystem::new_with_prefix(dir.path())?);
    let parent = AdminBuilder::new("source", objects.clone()).build();
    let child = AdminBuilder::new("child", objects.clone()).build();
    let source = Db::builder("source", objects.clone())
        .with_settings(cell_settings())
        .build()
        .await?;
    let a = Key::new("moving", "data");
    let b = Key::new("other", "data");
    // Independent flushes, so even SSTs wholly outside A can be observed.
    for (key, byte) in [(a, 1u8), (b, 2)] {
        source.put(key.at(0), [byte; BLOCK]).await?;
        publish(&source).await?;
    }
    let old_file = newest_file(&source, &dir.path().join("source/compacted"));
    let cp = source
        .create_checkpoint(CheckpointScope::All, &CheckpointOptions::default())
        .await?;
    let range = (
        Included(Bytes::copy_from_slice(&a.at(0))),
        Excluded(Bytes::copy_from_slice(&a.at(META))),
    );
    child
        .create_clone_builder_from_source(
            CloneSourceSpec::with_checkpoint("source", cp.id).with_projection_range(range),
        )
        .build()
        .await?;
    parent.delete_checkpoint(cp.id).await?;
    let pins = parent.list_checkpoints(None).await?;
    let pin = pins
        .iter()
        .find(|p| p.manifest_id == cp.manifest_id && p.expire_time.is_none())
        .context("no persistent source pin")?;
    let full = parent.read_manifest(Some(pin.manifest_id)).await?.unwrap();
    let subset = child.read_manifest(None).await?.unwrap();
    eprintln!(
        "L0 SSTs: parent pinned {}, projected child {}",
        full.l0().len(),
        subset.l0().len()
    );
    assert_eq!((full.l0().len(), subset.l0().len()), (2, 1));
    collect_neighbor(&source, &parent, b, &old_file, true).await?;
    let base = DbReader::builder("source", objects.clone())
        .with_reader_mode(DbReaderMode::Checkpoint(pin.id))
        .build()
        .await?;
    assert_eq!(base.get(b.at(0)).await?.unwrap()[0], 2);
    base.close().await?;
    let fork = Db::open("child", objects).await?;
    assert!(fork.get(b.at(0)).await?.is_none());
    assert_eq!(fork.get(a.at(0)).await?.unwrap()[0], 1);
    fork.put(a.at(0), [3; BLOCK]).await?;
    assert_eq!(fork.get(a.at(0)).await?.unwrap()[0], 3);
    assert_eq!(source.get(a.at(0)).await?.unwrap()[0], 1);
    fork.close().await?;
    source.close().await?;
    Ok(())
}

// Read a block in the temporary two-layer view. A real attach would
// validate source identity and seal once per reader generation.
async fn read_page(dst: &Disk, base: &DbReaderSnapshot, index: u64) -> Result<Option<Bytes>> {
    ensure!(index < dst.size / BLOCK as u64);
    if let Some(page) = dst.cell.page(dst.key, index).await? {
        return Ok(Some(page));
    }
    let fence = dst.key.at(META - 1);
    let expected = dst.cell.db.get(fence).await?.context("no base")?;
    ensure!(
        base.get(fence).await?.as_ref() == Some(&expected),
        "stale base"
    );
    let value = base.get(dst.key.at(index)).await?;
    ensure!(value.as_ref().is_none_or(|v| v.len() == BLOCK));
    Ok(value)
}

// Two real local cells and an independent WAL reader. Only the probe uses
// the reserved key, and it handles one migration with no route service.
// The existing deployment writer does NOT consult this fence.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "cross-cell storage experiment with two independent Greff peers"]
async fn frozen_prefix_migration() -> Result<()> {
    use greff_wal::slatedb::{ErrorKind, IsolationLevel::SerializableSnapshot};
    let src_dir = Scratch::new();
    let dst_dir = Scratch::new();
    let src = Store::open_with(src_dir.path(), true, Duration::from_secs(3600)).await?;
    let dst = Store::open(dst_dir.path(), true).await?;
    let key = Key::new("moving", "data");
    let neighbor = Key::new("other", "data");
    let fence = key.at(META - 1);
    let bytes = 8 << 20;
    let page = BLOCK as u64;
    src.cell.create("moving", "data", bytes).await?;
    src.cell.create("other", "data", bytes).await?;
    let old = src.cell.attach("moving", "data").await?;
    let other = src.cell.attach("other", "data").await?;
    old.commit(old.own(&[
        (0, &[1; BLOCK]),
        (page, &[2; BLOCK]),
        (3 * page, &[3; BLOCK]),
        (7 * page, &[4; BLOCK]),
    ])?)
    .await?;
    publish(&src.cell.db).await?;
    other.commit(other.own(&[(0, &[33; BLOCK])])?).await?;
    publish(&src.cell.db).await?;
    let old_file = newest_file(
        &src.cell.db,
        &src_dir
            .path()
            .join(".local-wal/objects")
            .join(PREFIX)
            .join("compacted"),
    );
    let published = src.cell.db.manifest().last_l0_seq();
    old.commit(old.own(&[(0, &[9; BLOCK])])?).await?;
    let cut = metadata(bytes, old.token.load(Ordering::Acquire));
    drop(old);

    // Race a *participating* old writer against the seal. Its update
    // touches a different key, so it must validate the fence read.
    let stale = src.cell.db.begin(SerializableSnapshot)?;
    assert!(stale.get(fence).await?.is_none());
    stale.put(key.at(0), [88; BLOCK])?;
    let mut seal = WriteBatch::new();
    seal.put(fence, cut);
    src.cell.commit(seal).await?;
    assert!(matches!(stale.commit().await, Err(e) if matches!(e.kind(), ErrorKind::Transaction)));

    let objects: Arc<dyn ObjectStore> = Arc::new(LocalFileSystem::new_with_prefix(
        src_dir.path().join(".local-wal/objects"),
    )?);
    let service = Arc::new(PeerService::with_io_workers(src.peer.upgrade().unwrap(), 1));
    let wal = QuorumWal::with_transports(
        src.peer_config.clone(),
        vec![Arc::new(LocalTransport::new(service.clone()))],
        QuorumWalOptions::default(),
    )?
    .with_database_store(objects.clone(), PREFIX);
    let open = || {
        DbReader::builder(PREFIX, objects.clone())
            .with_reader_mode(DbReaderMode::FollowLatest)
            .with_db_cache_disabled()
            .with_wal_reader(Arc::new(wal.reader()))
            .build()
    };
    let reader = open().await?;
    let base = reader.snapshot().await?;
    assert_eq!(base.get(fence).await?.as_deref(), Some(cut.as_slice()));
    assert_eq!(
        base.get(key.at(META)).await?.as_deref(),
        Some(cut.as_slice())
    );
    assert_eq!(src.cell.db.manifest().last_l0_seq(), published);
    assert!(service.metrics().read_requests.load(Ordering::Relaxed) > 0);

    // Persist the dependency with an empty writable tip. Source identity
    // and the volume key are fixed by the fixture, not a portable token.
    let mut attach = WriteBatch::new();
    attach.put(key.at(META), metadata(bytes, 0));
    attach.put(fence, cut);
    dst.cell.commit(attach).await?;
    let live = dst.cell.attach("moving", "data").await?;
    assert!(dst.cell.page(key, 0).await?.is_none());
    let mut patched = read_page(&live, &base, 0).await?.unwrap().to_vec();
    assert_eq!(patched, [9; BLOCK]);
    patched[512..1024].fill(5);
    // A full zero page MUST mask the base. A missing key would expose it.
    live.commit(live.own(&[(0, &patched), (page, &[0; BLOCK])])?)
        .await?;
    other.commit(other.own(&[(0, &[66; BLOCK])])?).await?;
    assert_eq!(src.cell.page(key, 0).await?.unwrap()[512], 9);
    drop(base);
    reader.close().await?;
    drop(reader);
    drop(live);
    dst.close().await?;

    // No reader or open target keeps the base alive. Reclaim the other
    // tenant's physical file while the destination is sleeping.
    let admin = AdminBuilder::new(PREFIX, objects.clone()).build();
    collect_neighbor(&src.cell.db, &admin, neighbor, &old_file, false).await?;

    // Restart the target with the base still attached.
    let dst = Store::open(dst_dir.path(), false).await?;
    let live = dst.cell.attach("moving", "data").await?;
    let reader = open().await?;
    let base = reader.snapshot().await?;
    assert_eq!(
        dst.cell.db.get(fence).await?.as_deref(),
        Some(cut.as_slice())
    );
    assert_eq!(base.get(fence).await?.as_deref(), Some(cut.as_slice()));
    assert_eq!(base.get(neighbor.at(0)).await?.unwrap()[0], 48);
    assert_eq!(dst.cell.page(key, 0).await?.unwrap().as_ref(), patched);
    assert_eq!(
        read_page(&live, &base, 1).await?.unwrap().as_ref(),
        [0; BLOCK]
    );
    assert!(dst.cell.page(key, 3).await?.is_none());
    assert_eq!(read_page(&live, &base, 3).await?.unwrap()[0], 3);
    assert!(read_page(&live, &base, 2).await?.is_none());
    assert!(read_page(&live, &base, bytes / page).await.is_err());

    // Detach must never install stale data over a racing guest write.
    let copy = dst.cell.db.begin(SerializableSnapshot)?;
    assert!(copy.get(key.at(3)).await?.is_none());
    copy.put(key.at(3), base.get(key.at(3)).await?.unwrap())?;
    live.commit(live.own(&[(3 * page, &[55; BLOCK])])?).await?;
    assert!(matches!(copy.commit().await, Err(e) if matches!(e.kind(), ErrorKind::Transaction)));

    // Retry as one transaction for this four-page fixture. Copy only
    // allocated, unshadowed pages. Never scan the whole source cell.
    let copy = dst.cell.db.begin(SerializableSnapshot)?;
    let mut rows = base.scan(key.at(0)..key.at(bytes / page)).await?;
    let mut counts = (0, 0);
    while let Some(row) = rows.next().await? {
        counts.0 += 1;
        if copy.get(&row.key).await?.is_none() {
            copy.put_bytes(row.key, row.value)?;
            counts.1 += 1;
        }
    }
    assert_eq!(counts, (4, 1));
    copy.delete(fence)?;
    let handle = copy.commit().await?.unwrap();
    dst.cell.db.flush().await?;
    handle.await_durable().await?;
    drop(rows);
    drop(base);
    reader.close().await?;
    drop(reader);
    drop(wal);
    drop(service);
    drop(live);
    dst.close().await?;
    assert!(
        admin
            .list_checkpoints(None)
            .await?
            .iter()
            .all(|cp| cp.expire_time.is_some())
    );
    drop(other);
    src.close().await?;
    drop(src_dir);

    // Detached boot, with the source directory gone.
    let dst = Store::open(dst_dir.path(), false).await?;
    assert!(dst.cell.db.get(fence).await?.is_none());
    assert!(dst.cell.db.get(neighbor.at(0)).await?.is_none());
    assert_eq!(dst.cell.page(key, 0).await?.unwrap().as_ref(), patched);
    for (idx, byte) in [(1, 0), (3, 55), (7, 4)] {
        assert_eq!(
            dst.cell.page(key, idx).await?.unwrap().as_ref(),
            [byte; BLOCK]
        );
    }
    assert!(dst.cell.page(key, 2).await?.is_none());
    dst.close().await
}
