//! App volumes: storage the runtime attaches to an app's unikernel at start.
//!
//! A package (`.offspkg`) is stateless: at most it *declares* that it needs a
//! volume at `/nvme` of some minimum size. The volume itself belongs to the
//! app (the deployment identity), outlives package versions, and is created
//! explicitly with `offscript vm volume create`, never implicitly by a
//! deploy: a mistyped app name must not silently produce an empty volume.
//!
//! File backend layout under a state directory:
//!
//! ```text
//! <state>/<app>/volumes/<name>/volume.json   metadata (size, format, created)
//! <state>/<app>/volumes/<name>/volume.img    sparse NVMe namespace, FAT32-formatted
//! <state>/<app>/volumes/<name>.lock          flock: held while a process has it attached
//! ```
//!
//! The lock file sits beside the volume directory so a deploy using a custom
//! block backend (no `volume.img`) still takes the same host-local lock.

use crate::unikernel_package::validate_app_name;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

/// Smallest volume (MiB): the FAT32 volume plus the 1 MiB raw tail.
pub const MIN_VOLUME_MB: u64 = 4;
/// Largest volume (MiB).
pub const MAX_VOLUME_MB: u64 = 1 << 20;
/// Volume metadata file inside the volume directory.
pub const META_FILE: &str = "volume.json";
/// Volume image inside the volume directory.
pub const IMAGE_FILE: &str = "volume.img";
const FORMAT_FAT32: &str = "fat32";
/// The NVMe controller's LBA size.
const BLOCK: usize = 512;

/// Default `--state-dir`: `$XDG_STATE_HOME/offscript/deploy` or
/// `~/.local/state/offscript/deploy`.
pub fn default_state_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_STATE_HOME").filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(dir).join("offscript/deploy"));
    }
    let home = std::env::var_os("HOME").context("HOME is not set; pass --state-dir")?;
    Ok(PathBuf::from(home).join(".local/state/offscript/deploy"))
}

/// Volume names follow app names: a DNS label.
pub fn validate_volume_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 63
            && !name.starts_with('-')
            && !name.ends_with('-')
            && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
        "invalid volume name `{name}`: use 1-63 lower-case letters, digits or `-`"
    );
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumeMeta {
    pub name: String,
    /// NVMe namespace size (= `volume.img` length).
    pub size_bytes: u64,
    /// Filesystem the host formatted it with (`fat32`).
    pub format: String,
    pub created_at_unix: u64,
    pub offscript_version: String,
}

/// A volume found on disk.
#[derive(Debug, Clone, Serialize)]
pub struct Volume {
    pub app: String,
    #[serde(flatten)]
    pub meta: VolumeMeta,
    pub dir: PathBuf,
    /// Bytes the sparse image occupies on the host.
    pub allocated_bytes: u64,
}

impl Volume {
    pub fn image_path(&self) -> PathBuf {
        self.dir.join(IMAGE_FILE)
    }
}

/// `<state>/<app>/volumes`.
pub fn volumes_dir(state_dir: &Path, app: &str) -> PathBuf {
    state_dir.join(app).join("volumes")
}

/// `<state>/<app>/volumes/<name>`.
pub fn volume_dir(state_dir: &Path, app: &str, name: &str) -> PathBuf {
    volumes_dir(state_dir, app).join(name)
}

fn lock_path(state_dir: &Path, app: &str, name: &str) -> PathBuf {
    volumes_dir(state_dir, app).join(format!("{name}.lock"))
}

/// Read an existing volume. `Ok(None)`: there is no volume `name` for `app`.
pub fn open(state_dir: &Path, app: &str, name: &str) -> Result<Option<Volume>> {
    validate_app_name(app)?;
    validate_volume_name(name)?;
    let dir = volume_dir(state_dir, app, name);
    let meta_bytes = match fs::read(dir.join(META_FILE)) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", dir.join(META_FILE).display())),
    };
    let meta: VolumeMeta = serde_json::from_slice(&meta_bytes)
        .with_context(|| format!("parsing {}", dir.join(META_FILE).display()))?;
    ensure!(meta.name == name, "{} names volume `{}`", dir.join(META_FILE).display(), meta.name);
    let img = dir.join(IMAGE_FILE);
    let md = fs::metadata(&img).with_context(|| format!("volume `{name}` of app `{app}` has no {}", img.display()))?;
    ensure!(
        md.len() == meta.size_bytes,
        "{} is {} bytes but {} records {}",
        img.display(),
        md.len(),
        META_FILE,
        meta.size_bytes
    );
    use std::os::unix::fs::MetadataExt;
    Ok(Some(Volume { app: app.to_owned(), meta, dir, allocated_bytes: md.blocks() * 512 }))
}

/// Create and format a new volume. Fails if it already exists.
pub fn create(state_dir: &Path, app: &str, name: &str, size_mb: u64) -> Result<Volume> {
    validate_app_name(app)?;
    validate_volume_name(name)?;
    ensure!(
        (MIN_VOLUME_MB..=MAX_VOLUME_MB).contains(&size_mb),
        "--size-mb must be between {MIN_VOLUME_MB} and {MAX_VOLUME_MB}"
    );
    let size = size_mb << 20;
    let parent = volumes_dir(state_dir, app);
    fs::create_dir_all(&parent).with_context(|| format!("creating {}", parent.display()))?;
    let dir = parent.join(name);
    ensure!(
        !dir.exists(),
        "app `{app}` already has a volume `{name}` ({}); destroy it first to replace it",
        dir.display()
    );
    // Build it beside the final path, then rename: a crash leaves only a
    // dot-directory that `list` ignores, never a half-formatted volume.
    let tmp = parent.join(format!(".{name}.creating-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let res = (|| -> Result<()> {
        fs::create_dir(&tmp)?;
        let img = File::options().read(true).write(true).create_new(true).open(tmp.join(IMAGE_FILE))?;
        img.set_len(size)?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let mut h = Sha256::new();
        h.update(app.as_bytes());
        h.update([0]);
        h.update(name.as_bytes());
        h.update(now.as_nanos().to_le_bytes());
        let serial = u32::from_le_bytes(h.finalize()[..4].try_into().unwrap());
        format_fat32(&img, size, serial)?;
        img.sync_all()?;
        let meta = VolumeMeta {
            name: name.to_owned(),
            size_bytes: size,
            format: FORMAT_FAT32.to_owned(),
            created_at_unix: now.as_secs(),
            offscript_version: env!("CARGO_PKG_VERSION").to_owned(),
        };
        let mut f = File::create_new(tmp.join(META_FILE))?;
        f.write_all(&serde_json::to_vec_pretty(&meta)?)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = res {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e.context(format!("creating volume `{name}` of app `{app}`")));
    }
    // `rename(2)` onto an existing non-empty directory fails, so two
    // concurrent creates cannot both win.
    if let Err(e) = fs::rename(&tmp, &dir) {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e).with_context(|| format!("app `{app}` already has a volume `{name}`"));
    }
    if let Ok(d) = File::open(&parent) {
        let _ = d.sync_all();
    }
    open(state_dir, app, name)?.context("volume vanished after creation")
}

/// Every volume under `state_dir` (optionally one app's), sorted.
pub fn list(state_dir: &Path, app: Option<&str>) -> Result<Vec<Volume>> {
    let mut out = Vec::new();
    let apps: Vec<String> = match app {
        Some(a) => {
            validate_app_name(a)?;
            vec![a.to_owned()]
        }
        None => match fs::read_dir(state_dir) {
            Ok(rd) => rd
                .filter_map(|e| e.ok())
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| validate_app_name(n).is_ok())
                .collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e).with_context(|| format!("reading {}", state_dir.display())),
        },
    };
    for app in apps {
        let Ok(rd) = fs::read_dir(volumes_dir(state_dir, &app)) else { continue };
        for e in rd.filter_map(|e| e.ok()) {
            let Ok(name) = e.file_name().into_string() else { continue };
            if validate_volume_name(&name).is_err() || !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            if let Some(v) = open(state_dir, &app, &name)? {
                out.push(v);
            }
        }
    }
    out.sort_by(|a, b| (&a.app, &a.meta.name).cmp(&(&b.app, &b.meta.name)));
    Ok(out)
}

/// Delete a volume and its data. Fails while any process has it attached.
pub fn destroy(state_dir: &Path, app: &str, name: &str) -> Result<VolumeMeta> {
    let vol = open(state_dir, app, name)?
        .with_context(|| format!("app `{app}` has no volume `{name}` in {}", state_dir.display()))?;
    let _lock = VolumeLock::acquire(state_dir, app, name)?;
    // Rename first so a concurrent `open` sees either the whole volume or none.
    let doomed = volumes_dir(state_dir, app).join(format!(".{name}.destroying-{}", std::process::id()));
    fs::rename(&vol.dir, &doomed).with_context(|| format!("removing {}", vol.dir.display()))?;
    fs::remove_dir_all(&doomed).with_context(|| format!("removing {}", doomed.display()))?;
    Ok(vol.meta)
}

/// Exclusive, host-local attachment of one app volume (`flock(LOCK_EX)` on
/// `<name>.lock`). Released when dropped or when the process exits, so a
/// `kill -9` never leaves a stale lock. Remote block backends shared by
/// several hosts need their own lease on top of this.
#[derive(Debug)]
pub struct VolumeLock {
    _file: File,
    path: PathBuf,
}

impl VolumeLock {
    pub fn acquire(state_dir: &Path, app: &str, name: &str) -> Result<Self> {
        validate_app_name(app)?;
        validate_volume_name(name)?;
        let path = lock_path(state_dir, app, name);
        if let Some(p) = path.parent() {
            fs::create_dir_all(p).with_context(|| format!("creating {}", p.display()))?;
        }
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .with_context(|| format!("opening {}", path.display()))?;
        // SAFETY: `flock` on a file descriptor this function owns.
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
                let mut holder = String::new();
                let _ = file.read_to_string(&mut holder);
                let holder = holder.trim();
                bail!(
                    "volume `{name}` of app `{app}` is attached by another process{} ({}); \
                     a volume can be attached to one unikernel at a time",
                    if holder.is_empty() { String::new() } else { format!(" (pid {holder})") },
                    path.display()
                );
            }
            return Err(err).with_context(|| format!("locking {}", path.display()));
        }
        // Record the holder for the error above (diagnostic only).
        let _ = file.set_len(0);
        let _ = file.rewind();
        let _ = writeln!(file, "{}", std::process::id());
        Ok(Self { _file: file, path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

// ---------------------------------------------------------------------------
// Host FAT32 formatting
// ---------------------------------------------------------------------------

/// [`offscript_unikernel_nvme::BlockDevice`] over a host file (512 B blocks).
pub struct FileBlockDevice<'a> {
    file: &'a File,
    blocks: u64,
}

impl<'a> FileBlockDevice<'a> {
    pub fn new(file: &'a File, bytes: u64) -> Self {
        Self { file, blocks: bytes / BLOCK as u64 }
    }
}

impl offscript_unikernel_nvme::BlockDevice for FileBlockDevice<'_> {
    fn block_size(&self) -> usize {
        BLOCK
    }

    fn num_blocks(&self) -> u64 {
        self.blocks
    }

    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), offscript_unikernel_nvme::IoError> {
        self.file.read_exact_at(buf, lba * BLOCK as u64).map_err(|_| offscript_unikernel_nvme::IoError::Device)
    }

    fn write_blocks(&mut self, lba: u64, data: &[u8]) -> Result<(), offscript_unikernel_nvme::IoError> {
        self.file.write_all_at(data, lba * BLOCK as u64).map_err(|_| offscript_unikernel_nvme::IoError::Device)
    }

    fn flush(&mut self) -> Result<(), offscript_unikernel_nvme::IoError> {
        Ok(())
    }
}

/// FAT32 volume bytes the guest uses on a `capacity`-byte namespace (the
/// rest is the raw `/dev/nvme0n1` tail), as its own auto-format does.
pub fn guest_volume_bytes(capacity: u64) -> u64 {
    (capacity - offscript_unikernel_nvme::raw_tail_bytes(capacity)) & !((1 << 20) - 1)
}

/// Format `file` (a `capacity`-byte namespace) exactly as the guest would.
pub fn format_fat32(file: &File, capacity: u64, serial: u32) -> Result<()> {
    let mut dev = FileBlockDevice::new(file, capacity);
    offscript_unikernel_nvme::fat32::format(&mut dev, 0, guest_volume_bytes(capacity), serial)
        .map_err(|e| anyhow::anyhow!("FAT32 format: {e:?}"))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// `offscript vm volume`
// ---------------------------------------------------------------------------

pub const VOLUME_HELP: &str = "\
  offscript vm volume create <app> --size-mb MB [--name NAME] [--state-dir DIR] [--json]
  offscript vm volume create <app> --local-wal --size-mb MB [--name NAME] [--state-dir DIR] (feature unikernel-local-wal)
  offscript vm volume move <app> --local-wal --state-dir FROM --to-state-dir TO [--name NAME]
                      Drains only this app on the source. Both local WAL deploys can
                      stay up. Keep the source objects accessible for cold reads.
  offscript vm volume gateway --local-wal --state-dir DIR --socket PATH
  offscript vm volume move <app> --local-wal --state-dir FROM --to-peer BUCKET_ID [--name NAME]
                      Uses a private forwarded gateway socket. See docs/unikernel-wal-peers.md.
  offscript vm volume list [<app>] [--state-dir DIR] [--json]
  offscript vm volume destroy <app> [--name NAME] --yes [--state-dir DIR]
                      App volumes (default name `data`), attached at /nvme by `vm deploy` when a
                      package declares `--volume`. Never created implicitly; `destroy` deletes
                      the data and refuses while a deploy has the volume attached.
";

fn human_mb(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / (1u64 << 20) as f64)
}

/// `offscript vm volume <create|move|gateway|list|destroy> ...`.
pub fn run_cli(mut args: impl Iterator<Item = String>) -> Result<()> {
    let sub = args.next().context("usage: offscript vm volume <create|move|gateway|list|destroy> ...")?;
    let mut positional = Vec::new();
    let mut size_mb = None;
    let mut name = crate::unikernel_package::DEFAULT_VOLUME_NAME.to_owned();
    let mut state_dir = None;
    let mut json = false;
    #[cfg(feature = "unikernel-local-wal")]
    let mut local_wal = false;
    #[cfg(feature = "unikernel-local-wal")]
    let mut destination = None;
    #[cfg(feature = "unikernel-local-wal")]
    let mut peer = None;
    #[cfg(feature = "unikernel-local-wal")]
    let mut socket = None;
    let mut yes = false;
    while let Some(arg) = args.next() {
        let mut value = |flag: &str| args.next().with_context(|| format!("{flag} requires a value"));
        match arg.as_str() {
            "--size-mb" => {
                let v = value(&arg)?;
                size_mb = Some(v.parse::<u64>().with_context(|| format!("--size-mb expects MiB, got `{v}`"))?);
            }
            #[cfg(feature = "unikernel-local-wal")]
            "--local-wal" => {
                ensure!(
                    matches!(sub.as_str(), "create" | "move" | "gateway"),
                    "--local-wal requires create, move or gateway"
                );
                local_wal = true;
            }
            #[cfg(feature = "unikernel-local-wal")]
            "--to-peer" => {
                ensure!(sub == "move", "--to-peer requires move");
                let id = value(&arg)?;
                ensure!(
                    id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()),
                    "expected a 32-digit hex bucket ID"
                );
                peer = Some(u128::from_str_radix(&id, 16)?);
            }
            #[cfg(feature = "unikernel-local-wal")]
            "--socket" => {
                ensure!(sub == "gateway", "--socket requires gateway");
                socket = Some(PathBuf::from(value(&arg)?));
            }
            #[cfg(feature = "unikernel-local-wal")]
            "--to-state-dir" => {
                ensure!(sub == "move", "--to-state-dir requires move");
                destination = Some(PathBuf::from(value(&arg)?));
            }
            "--name" => name = value(&arg)?,
            "--state-dir" => state_dir = Some(PathBuf::from(value(&arg)?)),
            "--json" => json = true,
            "--yes" => yes = true,
            s if s.starts_with('-') => bail!("unknown `vm volume {sub}` flag {s}"),
            _ => positional.push(arg),
        }
    }
    #[cfg(feature = "unikernel-local-wal")]
    if sub == "gateway" {
        ensure!(local_wal && positional.is_empty() && !json && !yes && size_mb.is_none(),
            "usage: vm volume gateway --local-wal --state-dir DIR --socket PATH");
        let state = state_dir.context("gateway requires --state-dir")?;
        let socket = socket.context("gateway requires --socket")?;
        return crate::unikernel_local_wal::run_gateway(&state, &socket);
    }
    #[cfg(feature = "unikernel-local-wal")]
    if sub == "move" {
        ensure!(local_wal && positional.len() == 1 && !json && !yes && size_mb.is_none(),
            "usage: vm volume move <app> --local-wal --state-dir FROM (--to-state-dir TO | --to-peer ID) [--name NAME]");
        let src = state_dir.context("move requires --state-dir")?;
        if let Some(to) = peer {
            ensure!(destination.is_none(), "choose one of --to-peer or --to-state-dir");
            crate::unikernel_local_wal::move_to_peer(&src, to, &positional[0], &name)?;
            println!(
                "moved {}/{name} to {to:032x}. Keep origin gateways accessible for cold reads.",
                positional[0]
            );
            return Ok(());
        }
        let dst = destination.context("move requires --to-state-dir or --to-peer")?;
        let app = &positional[0];
        crate::unikernel_local_wal::move_volume(&src, &dst, app, &name)?;
        println!("moved {app}/{name} to {}. Keep {} accessible for remote reads.", dst.display(), src.display());
        return Ok(());
    }
    let state_dir = match state_dir {
        Some(d) => d,
        None => default_state_dir()?,
    };
    let one_app = |positional: &[String]| -> Result<String> {
        ensure!(positional.len() == 1, "`vm volume {sub}` takes exactly one app name");
        Ok(positional[0].clone())
    };
    match sub.as_str() {
        "create" => {
            let app = one_app(&positional)?;
            let size_mb = size_mb.context("`vm volume create` requires --size-mb MB")?;
            #[cfg(feature = "unikernel-local-wal")]
            if local_wal {
                ensure!(!json, "--local-wal has no JSON output yet");
                crate::unikernel_local_wal::create_volume(&state_dir, &app, &name, size_mb)?;
                println!("created local WAL volume {app}/{name} ({size_mb} MiB) in {}", state_dir.display());
                return Ok(());
            }
            let v = create(&state_dir, &app, &name, size_mb)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                println!(
                    "created volume `{}` for app `{app}`: {} {} at {}",
                    v.meta.name,
                    human_mb(v.meta.size_bytes),
                    v.meta.format,
                    v.dir.display()
                );
            }
        }
        "list" => {
            ensure!(positional.len() <= 1, "`vm volume list` takes at most one app name");
            ensure!(size_mb.is_none() && !yes, "`vm volume list` takes no --size-mb or --yes");
            let vols = list(&state_dir, positional.first().map(String::as_str))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&vols)?);
            } else if vols.is_empty() {
                println!("no volumes in {}", state_dir.display());
            } else {
                println!("{:<24} {:<12} {:>12} {:>12}  {}", "APP", "VOLUME", "SIZE", "USED(host)", "PATH");
                for v in vols {
                    println!(
                        "{:<24} {:<12} {:>12} {:>12}  {}",
                        v.app,
                        v.meta.name,
                        human_mb(v.meta.size_bytes),
                        human_mb(v.allocated_bytes),
                        v.dir.display()
                    );
                }
            }
        }
        "destroy" => {
            let app = one_app(&positional)?;
            let vol = open(&state_dir, &app, &name)?
                .with_context(|| format!("app `{app}` has no volume `{name}` in {}", state_dir.display()))?;
            ensure!(
                yes,
                "refusing to destroy volume `{name}` of app `{app}` ({}) and all its data without --yes",
                human_mb(vol.meta.size_bytes)
            );
            destroy(&state_dir, &app, &name)?;
            println!("destroyed volume `{name}` of app `{app}`");
        }
        other => bail!("unknown `vm volume` command `{other}` (create, list, destroy)"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("offscript_volume_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn create_list_lock_and_destroy() {
        let state = scratch("lifecycle");
        assert!(list(&state, None).unwrap().is_empty(), "a missing state dir has no volumes");
        assert!(open(&state, "app", "data").unwrap().is_none());
        assert!(create(&state, "App", "data", 16).is_err(), "app names are DNS labels");
        assert!(create(&state, "app", "da_ta", 16).is_err(), "volume names are DNS labels");
        assert!(create(&state, "app", "data", MIN_VOLUME_MB - 1).is_err());

        let v = create(&state, "app", "data", 16).unwrap();
        assert_eq!((v.meta.size_bytes, v.meta.format.as_str()), (16 << 20, "fat32"));
        assert!(v.allocated_bytes < 2 << 20, "sparse: {} bytes allocated", v.allocated_bytes);
        let err = format!("{:#}", create(&state, "app", "data", 16).unwrap_err());
        assert!(err.contains("already has a volume `data`"), "{err}");

        // Formatted exactly like the guest's own auto-format: a FAT32 BPB.
        let img = File::open(v.image_path()).unwrap();
        let mut boot = [0u8; 512];
        img.read_exact_at(&mut boot, 0).unwrap();
        assert_eq!(&boot[510..], &[0x55, 0xaa]);
        assert_eq!(&boot[82..90], b"FAT32   ");

        create(&state, "other", "data", 8).unwrap();
        let all: Vec<_> = list(&state, None).unwrap().into_iter().map(|v| (v.app, v.meta.name)).collect();
        assert_eq!(all, [("app".to_owned(), "data".to_owned()), ("other".to_owned(), "data".to_owned())]);
        assert_eq!(list(&state, Some("other")).unwrap().len(), 1);

        // One holder at a time (flock conflicts across open file
        // descriptions, so this holds within one process too).
        let lock = VolumeLock::acquire(&state, "app", "data").unwrap();
        let err = format!("{:#}", VolumeLock::acquire(&state, "app", "data").unwrap_err());
        assert!(err.contains("attached by another process") && err.contains(&format!("pid {}", std::process::id())), "{err}");
        assert!(destroy(&state, "app", "data").is_err(), "destroy refuses an attached volume");
        drop(lock);
        destroy(&state, "app", "data").unwrap();
        assert!(open(&state, "app", "data").unwrap().is_none());
        assert!(destroy(&state, "app", "data").is_err());
        assert_eq!(list(&state, None).unwrap().len(), 1);

        let err = format!("{:#}", run_cli(["destroy", "other", "--state-dir"].map(String::from).into_iter().chain([state.display().to_string()])).unwrap_err());
        assert!(err.contains("without --yes"), "{err}");
        run_cli(["destroy", "other", "--yes", "--state-dir"].map(String::from).into_iter().chain([state.display().to_string()])).unwrap();
        assert!(list(&state, None).unwrap().is_empty());
        let _ = fs::remove_dir_all(&state);
    }
}
