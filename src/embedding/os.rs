//! Composable operating-system services for `embedding::Host` implementations.
//!
//! `Host`'s `fs_*`, `dns_lookup`, process-state and fetch hooks deny by
//! default. A host that wants real OS access delegates the hooks it allows to
//! these building blocks, optionally behind its own policy (a read-only
//! wrapper, path filters, an IP allowlist):
//!
//! ```ignore
//! fn fs_read_file(&mut self, _: RealmId, path: &str) -> Result<Vec<u8>, FsError> {
//!     self.fs.read_file(path) // StdFs::rooted("/srv/app/data")?
//! }
//! ```
//!
//! - [`StdFs`]: `node:fs` over `std::fs`, either unrestricted or jailed below
//!   a root directory that symlinks cannot escape.
//! - [`StdDns`]: `node:dns` lookups over the system resolver.
//! - [`StdEnv`]: `process.env`, `process.cwd()`, `process.argv` and stdio.
//! - `HttpFetch` (`http` feature): outbound `fetch()` over `reqwest`.
use super::{DnsRecord, FsDirEntry, FsError, FsMetadata};
use std::io::{self, Read as _, Write as _};
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};

/// Default cap on one file read or write (matches the guest's 64 MiB limit).
pub const DEFAULT_MAX_IO_BYTES: usize = 64 << 20;

/// `node:fs` over the host filesystem.
///
/// Paths arrive as the guest's canonical absolute POSIX paths (`/a/b.txt`).
/// [`StdFs::unrestricted`] maps them to the same host paths.
/// [`StdFs::rooted`] maps `/` to its root directory and checks every path,
/// after resolving symlinks, against that root: an operation that would reach
/// outside it fails with `EACCES`, and errors and `realpath` report only the
/// guest's path. The check resolves paths before each operation; a process
/// that can concurrently replace directories inside the root with symlinks
/// can race it, so share a root only with cooperating writers.
#[derive(Clone, Debug)]
pub struct StdFs {
    root: Option<PathBuf>,
    max_io_bytes: usize,
}

/// A guest path resolved for one operation.
struct Resolved {
    /// The host path to operate on.
    host: PathBuf,
}

impl StdFs {
    /// Guest paths are host paths. Grant this only to trusted programs.
    pub fn unrestricted() -> Self {
        Self { root: None, max_io_bytes: DEFAULT_MAX_IO_BYTES }
    }

    /// Jail every guest path below `root` (canonicalized now; it must exist).
    pub fn rooted(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = std::fs::canonicalize(root.into())?;
        if !root.is_dir() {
            return Err(io::Error::new(io::ErrorKind::NotADirectory, "StdFs root is not a directory"));
        }
        Ok(Self { root: Some(root), max_io_bytes: DEFAULT_MAX_IO_BYTES })
    }

    /// Largest file `read_file` returns and `write_file` accepts.
    pub fn with_max_io_bytes(mut self, limit: usize) -> Self {
        self.max_io_bytes = limit;
        self
    }

    /// The jail's canonical root, if any.
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub fn max_io_bytes(&self) -> usize {
        self.max_io_bytes
    }

    /// The guest path's components, `.` and `..` applied lexically (never
    /// above `/`). The guest already canonicalizes; this is a second line.
    fn components(path: &str) -> Result<Vec<&str>, FsError> {
        if !path.starts_with('/') || path.contains('\0') {
            return Err(FsError::einval(format!("EINVAL: invalid path '{path}'")));
        }
        let mut parts = Vec::new();
        for part in path.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                part => parts.push(part),
            }
        }
        Ok(parts)
    }

    /// The host path for `path` without resolving symlinks.
    fn lexical(&self, path: &str) -> Result<PathBuf, FsError> {
        let parts = Self::components(path)?;
        let mut host = match &self.root {
            Some(root) => root.clone(),
            None => PathBuf::from("/"),
        };
        host.extend(parts);
        Ok(host)
    }

    fn inside(&self, host: &Path) -> bool {
        self.root.as_deref().is_none_or(|root| host.starts_with(root))
    }

    /// The path with every symlink followed; it must exist and stay inside.
    fn follow(&self, path: &str, syscall: &str) -> Result<Resolved, FsError> {
        let lexical = self.lexical(path)?;
        if self.root.is_none() {
            return Ok(Resolved { host: lexical });
        }
        let host = std::fs::canonicalize(&lexical).map_err(|e| map_io(&e, syscall, path))?;
        if !self.inside(&host) {
            return Err(eacces(syscall, path));
        }
        Ok(Resolved { host })
    }

    /// The entry itself (not followed): its parent directory resolved and
    /// checked, then its own name. The root itself is its own entry.
    fn entry(&self, path: &str, syscall: &str) -> Result<Resolved, FsError> {
        let lexical = self.lexical(path)?;
        let Some(root) = &self.root else {
            return Ok(Resolved { host: lexical });
        };
        if lexical == *root {
            return Ok(Resolved { host: root.clone() });
        }
        let (Some(parent), Some(name)) = (lexical.parent(), lexical.file_name()) else {
            return Err(eacces(syscall, path));
        };
        let parent = std::fs::canonicalize(parent).map_err(|e| map_io(&e, syscall, path))?;
        if !self.inside(&parent) {
            return Err(eacces(syscall, path));
        }
        Ok(Resolved { host: parent.join(name) })
    }

    /// An entry that will be written through: if it is a symlink its target
    /// must resolve inside the root (a dangling link is refused).
    fn writable(&self, path: &str, syscall: &str) -> Result<Resolved, FsError> {
        let resolved = self.entry(path, syscall)?;
        if self.root.is_some()
            && std::fs::symlink_metadata(&resolved.host).is_ok_and(|m| m.file_type().is_symlink())
        {
            let target = std::fs::canonicalize(&resolved.host).map_err(|_| eacces(syscall, path))?;
            if !self.inside(&target) {
                return Err(eacces(syscall, path));
            }
            return Ok(Resolved { host: target });
        }
        Ok(resolved)
    }

    fn too_large(&self, syscall: &str, path: &str) -> FsError {
        FsError::new(
            "EFBIG",
            format!("EFBIG: file too large (limit {} bytes), {syscall} '{path}'", self.max_io_bytes),
        )
    }

    pub fn read_file(&self, path: &str) -> Result<Vec<u8>, FsError> {
        let resolved = self.follow(path, "open")?;
        let file = std::fs::File::open(&resolved.host).map_err(|e| map_io(&e, "open", path))?;
        let metadata = file.metadata().map_err(|e| map_io(&e, "fstat", path))?;
        if metadata.is_dir() {
            return Err(err("EISDIR", "read", path));
        }
        let limit = self.max_io_bytes as u64;
        // Refuse before allocating; files that report no size (procfs,
        // pipes) are bounded by the read below.
        if metadata.len() > limit {
            return Err(self.too_large("read", path));
        }
        let mut bytes = Vec::with_capacity(metadata.len() as usize);
        file.take(limit + 1).read_to_end(&mut bytes).map_err(|e| map_io(&e, "read", path))?;
        if bytes.len() as u64 > limit {
            return Err(self.too_large("read", path));
        }
        Ok(bytes)
    }

    pub fn write_file(&self, path: &str, data: &[u8], append: bool) -> Result<(), FsError> {
        if data.len() > self.max_io_bytes {
            return Err(self.too_large("write", path));
        }
        let resolved = self.writable(path, "open")?;
        let mut options = std::fs::OpenOptions::new();
        options.create(true);
        if append { options.append(true); } else { options.write(true).truncate(true); }
        let mut file = options.open(&resolved.host).map_err(|e| map_io(&e, "open", path))?;
        file.write_all(data).map_err(|e| map_io(&e, "write", path))
    }

    pub fn mkdir(&self, path: &str, recursive: bool) -> Result<(), FsError> {
        if !recursive {
            let resolved = self.entry(path, "mkdir")?;
            return std::fs::create_dir(&resolved.host).map_err(|e| map_io(&e, "mkdir", path));
        }
        let lexical = self.lexical(path)?;
        let Some(root) = &self.root else {
            return std::fs::create_dir_all(&lexical).map_err(|e| map_io(&e, "mkdir", path));
        };
        // Resolve the deepest existing ancestor; the rest is created fresh.
        let mut existing = lexical.as_path();
        let mut missing = Vec::new();
        while std::fs::symlink_metadata(existing).is_err() {
            match (existing.parent(), existing.file_name()) {
                (Some(parent), Some(name)) if existing != root => {
                    missing.push(name.to_owned());
                    existing = parent;
                }
                _ => return Err(err("ENOENT", "mkdir", path)),
            }
        }
        let mut host = std::fs::canonicalize(existing).map_err(|e| map_io(&e, "mkdir", path))?;
        if !self.inside(&host) {
            return Err(eacces("mkdir", path));
        }
        if missing.is_empty() {
            return if host.is_dir() { Ok(()) } else { Err(err("EEXIST", "mkdir", path)) };
        }
        host.extend(missing.into_iter().rev());
        std::fs::create_dir_all(&host).map_err(|e| map_io(&e, "mkdir", path))
    }

    pub fn readdir(&self, path: &str) -> Result<Vec<FsDirEntry>, FsError> {
        let resolved = self.follow(path, "scandir")?;
        let entries = std::fs::read_dir(&resolved.host).map_err(|e| map_io(&e, "scandir", path))?;
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| map_io(&e, "scandir", path))?;
            let Ok(name) = entry.file_name().into_string() else { continue };
            let kind = entry.file_type().map_err(|e| map_io(&e, "scandir", path))?;
            out.push(FsDirEntry {
                name,
                is_file: kind.is_file(),
                is_directory: kind.is_dir(),
                is_symlink: kind.is_symlink(),
            });
        }
        out.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    pub fn stat(&self, path: &str, follow_symlinks: bool) -> Result<FsMetadata, FsError> {
        let (syscall, metadata) = if follow_symlinks {
            let resolved = self.follow(path, "stat")?;
            ("stat", std::fs::metadata(&resolved.host))
        } else {
            let resolved = self.entry(path, "lstat")?;
            ("lstat", std::fs::symlink_metadata(&resolved.host))
        };
        metadata.map(|m| metadata_of(&m)).map_err(|e| map_io(&e, syscall, path))
    }

    pub fn unlink(&self, path: &str) -> Result<(), FsError> {
        let resolved = self.entry(path, "unlink")?;
        match std::fs::symlink_metadata(&resolved.host) {
            Ok(m) if m.is_dir() => Err(err("EISDIR", "unlink", path)),
            _ => std::fs::remove_file(&resolved.host).map_err(|e| map_io(&e, "unlink", path)),
        }
    }

    /// `rm`/`rmdir`: a file, an empty directory, or (`recursive`) a tree;
    /// symlinks are removed, never followed. `force` ignores a missing path.
    pub fn rm(&self, path: &str, recursive: bool, force: bool) -> Result<(), FsError> {
        let resolved = match self.entry(path, "rm") {
            Err(e) if force && e.code == "ENOENT" => return Ok(()),
            other => other?,
        };
        if self.root.as_deref() == Some(resolved.host.as_path()) {
            return Err(eacces("rm", path));
        }
        let metadata = match std::fs::symlink_metadata(&resolved.host) {
            Err(e) if force && e.kind() == io::ErrorKind::NotFound => return Ok(()),
            other => other.map_err(|e| map_io(&e, "rm", path))?,
        };
        let result = if !metadata.is_dir() {
            std::fs::remove_file(&resolved.host)
        } else if recursive {
            std::fs::remove_dir_all(&resolved.host)
        } else {
            std::fs::remove_dir(&resolved.host)
        };
        result.map_err(|e| map_io(&e, "rm", path))
    }

    pub fn rename(&self, from: &str, to: &str) -> Result<(), FsError> {
        let source = self.entry(from, "rename")?;
        let target = self.entry(to, "rename")?;
        if self.root.is_some() && (self.root.as_deref() == Some(source.host.as_path()) || self.root.as_deref() == Some(target.host.as_path())) {
            return Err(eacces("rename", from));
        }
        std::fs::rename(&source.host, &target.host).map_err(|e| map_io(&e, "rename", from))
    }

    /// The path with symlinks resolved, as a guest path (inside the jail it
    /// is relative to the root: `/` is the root itself).
    pub fn realpath(&self, path: &str) -> Result<String, FsError> {
        let lexical = self.lexical(path)?;
        let host = std::fs::canonicalize(&lexical).map_err(|e| map_io(&e, "realpath", path))?;
        let Some(root) = &self.root else {
            return host.into_os_string().into_string().map_err(|_| FsError::einval("EINVAL: path is not UTF-8"));
        };
        let Ok(inner) = host.strip_prefix(root) else {
            return Err(eacces("realpath", path));
        };
        let mut out = String::with_capacity(inner.as_os_str().len() + 1);
        for component in inner.components() {
            let Component::Normal(name) = component else { continue };
            out.push('/');
            out.push_str(name.to_str().ok_or_else(|| FsError::einval("EINVAL: path is not UTF-8"))?);
        }
        if out.is_empty() {
            out.push('/');
        }
        Ok(out)
    }
}

fn millis(time: io::Result<std::time::SystemTime>) -> Option<f64> {
    let time = time.ok()?;
    Some(match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(after) => after.as_secs_f64() * 1000.0,
        Err(before) => -before.duration().as_secs_f64() * 1000.0,
    })
}

fn metadata_of(metadata: &std::fs::Metadata) -> FsMetadata {
    let kind = metadata.file_type();
    let mtime_ms = millis(metadata.modified()).unwrap_or(0.0);
    let atime_ms = millis(metadata.accessed()).unwrap_or(mtime_ms);
    #[cfg(unix)]
    let (mode, ctime_ms) = {
        use std::os::unix::fs::MetadataExt;
        (metadata.mode(), metadata.ctime() as f64 * 1000.0 + metadata.ctime_nsec() as f64 / 1e6)
    };
    #[cfg(not(unix))]
    let (mode, ctime_ms) = (
        if kind.is_dir() { 0o40755 } else if metadata.permissions().readonly() { 0o100444 } else { 0o100644 },
        mtime_ms,
    );
    FsMetadata {
        is_file: kind.is_file(),
        is_directory: kind.is_dir(),
        is_symlink: kind.is_symlink(),
        size: metadata.len(),
        mode,
        atime_ms,
        mtime_ms,
        ctime_ms,
        birthtime_ms: millis(metadata.created()).unwrap_or(ctime_ms),
    }
}

/// Node.js's description of each POSIX code it reports.
fn describe(code: &str) -> &'static str {
    match code {
        "ENOENT" => "no such file or directory",
        "EACCES" => "permission denied",
        "EPERM" => "operation not permitted",
        "EEXIST" => "file already exists",
        "EISDIR" => "illegal operation on a directory",
        "ENOTDIR" => "not a directory",
        "ENOTEMPTY" => "directory not empty",
        "EINVAL" => "invalid argument",
        "EROFS" => "read-only file system",
        "ENOSPC" => "no space left on device",
        "ELOOP" => "too many symbolic links encountered",
        "ENAMETOOLONG" => "name too long",
        "EBUSY" => "resource busy or locked",
        "EXDEV" => "cross-device link not permitted",
        "EMFILE" => "too many open files",
        "EFBIG" => "file too large",
        _ => "i/o error",
    }
}

fn err(code: &'static str, syscall: &str, path: &str) -> FsError {
    FsError::new(code, format!("{code}: {}, {syscall} '{path}'", describe(code)))
}

fn eacces(syscall: &str, path: &str) -> FsError {
    err("EACCES", syscall, path)
}

/// The POSIX code of an I/O error: its errno where there is one, else its
/// kind, else `EIO`.
pub fn io_error_code(error: &io::Error) -> &'static str {
    #[cfg(unix)]
    if let Some(errno) = error.raw_os_error() {
        let code = match errno {
            libc::ENOENT => "ENOENT",
            libc::EACCES => "EACCES",
            libc::EPERM => "EPERM",
            libc::EEXIST => "EEXIST",
            libc::EISDIR => "EISDIR",
            libc::ENOTDIR => "ENOTDIR",
            libc::ENOTEMPTY => "ENOTEMPTY",
            libc::EINVAL => "EINVAL",
            libc::EROFS => "EROFS",
            libc::ENOSPC => "ENOSPC",
            libc::ELOOP => "ELOOP",
            libc::ENAMETOOLONG => "ENAMETOOLONG",
            libc::EBUSY => "EBUSY",
            libc::EXDEV => "EXDEV",
            libc::EMFILE => "EMFILE",
            libc::EFBIG => "EFBIG",
            _ => "",
        };
        if !code.is_empty() {
            return code;
        }
    }
    use io::ErrorKind as K;
    match error.kind() {
        K::NotFound => "ENOENT",
        K::PermissionDenied => "EACCES",
        K::AlreadyExists => "EEXIST",
        K::IsADirectory => "EISDIR",
        K::NotADirectory => "ENOTDIR",
        K::DirectoryNotEmpty => "ENOTEMPTY",
        K::InvalidInput => "EINVAL",
        K::ReadOnlyFilesystem => "EROFS",
        K::StorageFull => "ENOSPC",
        K::ResourceBusy => "EBUSY",
        K::CrossesDevices => "EXDEV",
        K::FileTooLarge => "EFBIG",
        _ => "EIO",
    }
}

/// An `FsError` naming the guest's path (never the host's).
fn map_io(error: &io::Error, syscall: &str, path: &str) -> FsError {
    err(io_error_code(error), syscall, path)
}

/// `node:dns` lookups through the system resolver (`getaddrinfo`).
#[derive(Clone, Copy, Debug, Default)]
pub struct StdDns {
    filter: Option<fn(IpAddr) -> bool>,
}

impl StdDns {
    pub fn new() -> Self {
        Self::default()
    }

    /// Keep only addresses `allow` accepts; a name with none left is `EACCES`.
    pub fn with_ip_filter(mut self, allow: fn(IpAddr) -> bool) -> Self {
        self.filter = Some(allow);
        self
    }

    /// Resolve with the system resolver; `family` 4, 6 or 0 (any).
    /// Addresses keep the resolver's order without duplicates.
    pub fn lookup(hostname: &str, family: u8) -> Result<Vec<DnsRecord>, (String, String)> {
        Self::default().resolve(hostname, family)
    }

    /// As [`StdDns::lookup`], applying this resolver's filter.
    pub fn resolve(&self, hostname: &str, family: u8) -> Result<Vec<DnsRecord>, (String, String)> {
        use std::net::ToSocketAddrs;
        let not_found = || ("ENOTFOUND".to_owned(), format!("getaddrinfo ENOTFOUND {hostname}"));
        if hostname.is_empty() || hostname.contains('\0') {
            return Err(not_found());
        }
        let addresses = (hostname, 0u16).to_socket_addrs().map_err(|_| not_found())?;
        let mut records: Vec<DnsRecord> = Vec::new();
        let mut seen: Vec<IpAddr> = Vec::new();
        let mut blocked = false;
        for address in addresses {
            let ip = address.ip();
            let record_family = if ip.is_ipv4() { 4 } else { 6 };
            if (family == 4 || family == 6) && family != record_family {
                continue;
            }
            if seen.contains(&ip) {
                continue;
            }
            seen.push(ip);
            if self.filter.is_some_and(|allow| !allow(ip)) {
                blocked = true;
                continue;
            }
            records.push(DnsRecord { address: ip.to_string(), family: record_family });
        }
        if records.is_empty() {
            return Err(if blocked {
                ("EACCES".to_owned(), format!("getaddrinfo EACCES {hostname}"))
            } else {
                not_found()
            });
        }
        Ok(records)
    }
}

/// Process state for `node:process`: environment, working directory,
/// command line and standard output/error.
#[derive(Clone, Debug, Default)]
pub struct StdEnv {
    env: Vec<(String, String)>,
    cwd: Option<String>,
    argv: Vec<String>,
    stdio: bool,
}

impl StdEnv {
    /// Nothing exposed: no variables, `/` as the directory, no stdio sink.
    pub fn empty() -> Self {
        Self::default()
    }

    /// This process's UTF-8 environment variables, working directory and
    /// arguments, with stdio written to the process's stdout/stderr.
    pub fn inherit() -> Self {
        Self {
            env: std::env::vars_os()
                .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
                .collect(),
            cwd: std::env::current_dir().ok().and_then(|dir| dir.into_os_string().into_string().ok()),
            argv: std::env::args_os().filter_map(|arg| arg.into_string().ok()).collect(),
            stdio: true,
        }
    }

    pub fn with_env(mut self, env: impl IntoIterator<Item = (String, String)>) -> Self {
        self.env = env.into_iter().collect();
        self
    }

    pub fn with_var(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        let key = key.into();
        self.env.retain(|(k, _)| *k != key);
        self.env.push((key, value.into()));
        self
    }

    pub fn with_cwd(mut self, cwd: Option<String>) -> Self {
        self.cwd = cwd;
        self
    }

    /// `[execPath, scriptPath, ...args]`, as `Host::argv`.
    pub fn with_argv(mut self, argv: impl IntoIterator<Item = String>) -> Self {
        self.argv = argv.into_iter().collect();
        self
    }

    /// Write `process.stdout`/`process.stderr` to this process's streams.
    pub fn with_stdio(mut self, enabled: bool) -> Self {
        self.stdio = enabled;
        self
    }

    pub fn env_vars(&self) -> Vec<(String, String)> {
        self.env.clone()
    }

    pub fn cwd(&self) -> Option<String> {
        self.cwd.clone()
    }

    pub fn argv(&self) -> Vec<String> {
        self.argv.clone()
    }

    /// `Host::write_stdio`: `fd` 1 or 2 when stdio is enabled.
    pub fn write_stdio(&self, fd: u32, bytes: &[u8]) -> bool {
        if !self.stdio {
            return false;
        }
        match fd {
            1 => {
                let mut out = io::stdout().lock();
                out.write_all(bytes).and_then(|()| out.flush()).is_ok()
            }
            2 => {
                let mut out = io::stderr().lock();
                out.write_all(bytes).and_then(|()| out.flush()).is_ok()
            }
            _ => false,
        }
    }
}

#[cfg(any(feature = "http", offscript_compact))]
#[path = "os/http_fetch.rs"]
mod http_fetch;
#[cfg(any(feature = "http", offscript_compact))]
pub use http_fetch::{HttpFetch, IpFilter};

#[cfg(test)]
mod tests;
