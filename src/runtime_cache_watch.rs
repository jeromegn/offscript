//! A tier-up can publish hundreds of Wasmtime modules and then replace
//! each with its learned layout. Avoid stat'ing every file after every
//! publication. No persistent index and no changes to the read path.
use super::{FileStore, STORED_FILES, STORED_PREFIX, UNIT_BYTES, UNIT_PREFIX};
use rustix::fs::{AtFlags, fstat, fstatfs, inotify, statat};
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::Mutex;

#[derive(PartialEq)]
struct Directory {
    device: u64,
    inode: u64,
    pid: u32,
}

struct Watch {
    directory: Directory,
    events: OwnedFd,
    files: usize,
    bytes: u64,
}

impl Watch {
    fn start(store: &FileStore, directory: Directory) -> Option<Self> {
        use inotify::{CreateFlags as C, WatchFlags as W};
        // Remote changes to a network filesystem can be invisible to
        // inotify. Restrict this to known local filesystems.
        let kind = fstatfs(&store.directory).ok()?.f_type as u32;
        if ![
            libc::EXT4_SUPER_MAGIC as u32,
            libc::XFS_SUPER_MAGIC as u32,
            libc::BTRFS_SUPER_MAGIC as u32,
            libc::TMPFS_MAGIC as u32,
        ]
        .contains(&kind)
        {
            return None;
        }
        let events = inotify::init(C::NONBLOCK | C::CLOEXEC).ok()?;
        inotify::add_watch(
            &events,
            format!("/proc/self/fd/{}", store.directory.as_raw_fd()),
            W::ONLYDIR | W::MOVED_TO | W::CREATE | W::CLOSE_WRITE | W::DELETE_SELF | W::MOVE_SELF,
        )
        .ok()?;
        // Install first. A concurrent publication can only be double counted.
        Some(Watch {
            directory,
            events,
            files: 0,
            bytes: 0,
        })
    }

    /// Cache files are immutable and published by rename. Charge the entire
    /// incoming file, including other processes' writes. Never subtract for
    /// replacement or deletion. This can only bring the next scan forward.
    fn update(&mut self, store: &FileStore) -> Option<()> {
        let mut buf = [MaybeUninit::uninit(); 2048];
        let mut reader = inotify::Reader::new(&self.events, &mut buf);
        // Bound work on the publishing thread even under sustained churn.
        for _ in 0..512 {
            let event = match reader.next() {
                Ok(event) => event,
                Err(rustix::io::Errno::AGAIN) => return Some(()),
                Err(_) => return None,
            };
            // Queue overflow and removal of the watch have no file name.
            let name = event.file_name()?;
            let unit = name.to_bytes().starts_with(UNIT_PREFIX.as_bytes());
            if !unit && !name.to_bytes().starts_with(STORED_PREFIX.as_bytes()) {
                continue; // Includes temporary files.
            }
            if !event.events().contains(inotify::ReadFlags::MOVED_TO) {
                return None; // An unexpected writer. Re-establish totals.
            }
            if unit {
                match statat(&store.directory, name, AtFlags::SYMLINK_NOFOLLOW) {
                    Ok(stat) => self.bytes = self.bytes.checked_add(stat.st_size as u64)?,
                    Err(rustix::io::Errno::NOENT) => (),
                    Err(_) => return None,
                }
            } else {
                self.files = self.files.checked_add(1)?;
            }
        }
        None
    }
}

static STATE: Mutex<(u8, Option<Watch>)> = Mutex::new((0, None));

/// An idle server must not keep queueing other processes' publications.
/// If a publisher currently owns the lock, leave its active watch alone.
/// The next writer after a release starts with a full accounting scan.
pub(crate) fn release() {
    let Ok(mut state) = STATE.try_lock() else {
        return;
    };
    let watch = state.1.take();
    drop(state);
    drop(watch);
}

/// At most one watcher per process, shared across workers and reopened
/// FileStores. One-off script runs need no additional kernel resources.
pub(super) fn within_limits(store: &FileStore) -> bool {
    let Ok(mut state) = STATE.lock() else {
        return false;
    };
    if state.0 < 4 {
        state.0 += 1;
        return false;
    }
    enforce(store, &mut state.1)
}

fn enforce(store: &FileStore, slot: &mut Option<Watch>) -> bool {
    let Ok(stat) = fstat(&store.directory) else {
        return false;
    };
    let directory = Directory {
        device: stat.st_dev as u64,
        inode: stat.st_ino as u64,
        pid: std::process::id(),
    };
    let mut watch = if let Some(mut active) = slot.take()
        && active.directory == directory
        && active.update(store).is_some()
    {
        if active.files <= STORED_FILES && active.bytes <= UNIT_BYTES {
            *slot = Some(active);
            return true;
        }
        active
    } else {
        // Replace a lost stream before scanning, so one scan suffices.
        let Some(watch) = Watch::start(store, directory) else {
            return false;
        };
        watch
    };
    if let Some((files, bytes)) = store.scan_and_evict(watch.bytes > UNIT_BYTES) {
        watch.files = files;
        watch.bytes = bytes;
        *slot = Some(watch);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn publications_by_another_writer_and_lost_events() -> anyhow::Result<()> {
        let root = std::env::current_dir()?
            .join("target")
            .join(format!("runtime-watch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = FileStore::in_root(&root)?;
        let dir = root.join("runtimes");
        let mut slot = None;
        if !enforce(&store, &mut slot) {
            // Some filesystems and sandboxes only support full scans.
            return fs::remove_dir_all(root).map_err(Into::into);
        }
        let publish = |name: &str, size| -> std::io::Result<()> {
            let temporary = dir.join(".other.tmp");
            fs::File::create(&temporary)?.set_len(size)?;
            fs::rename(&temporary, dir.join(name))
        };
        publish("unit-a", 12)?;
        publish("runtime-a", 1)?;
        let another = FileStore::in_root(&root)?;
        assert!(enforce(&another, &mut slot));
        let watch = slot.as_ref().unwrap();
        assert_eq!((watch.files, watch.bytes), (1, 12));
        // A replacement is charged in full. Pressure consults the actual
        // totals before evicting anything, even for a very large entry.
        publish("unit-a", UNIT_BYTES)?;
        assert!(enforce(&store, &mut slot));
        assert_eq!(slot.as_ref().unwrap().bytes, UNIT_BYTES);
        assert!(dir.join("unit-a").exists());
        publish("unit-b", 1)?;
        assert!(enforce(&store, &mut slot));
        assert!(slot.as_ref().unwrap().bytes <= UNIT_BYTES);
        assert!(!dir.join("unit-a").exists() || !dir.join("unit-b").exists());
        // A file created in place is outside the cache publication protocol.
        // The event stream cannot be used again until the next complete scan.
        fs::write(dir.join("unit-c"), b"direct")?;
        assert!(enforce(&another, &mut slot));
        assert!(slot.as_ref().unwrap().bytes <= UNIT_BYTES);
        // Three events per publication exceed a single drain's 512-event
        // budget. A fresh watch and scan must charge the final size once.
        for _ in 0..200 {
            publish("runtime-a", 1)?;
        }
        publish("unit-c", 64)?;
        assert!(enforce(&store, &mut slot));
        let watch = slot.unwrap();
        assert_eq!(watch.files, 1);
        assert!(watch.bytes <= UNIT_BYTES);
        assert_eq!(watch.bytes, 64 + u64::from(dir.join("unit-b").exists()));
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
