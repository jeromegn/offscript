//! `#![no_std]` WASI Preview 1 + WASI 0.2 core shims and capability-gated VFS
//! for Ring-0 Wasmtime AoT unikernels.
//!
//! - **Zero-`VMEXIT` fast paths:** `clock_res_get`, `clock_time_get` (RDTSC),
//!   `random_get` (`xoshiro256**`), `sched_yield`, `args_*`/`environ_*` (cached
//!   per `resume_generation`), stdio (`0`/`1`/`2`), and bounded in-guest `/tmp`
//!   tmpfs (`MAX_TMPFS_BYTES = 4 MiB`, `MAX_OPEN_FDS = 128`).
//! - **Sandboxed host `--dir` preopens:** Forwarded over `HC_HOST_CALL`
//!   (`0x0600..=0x0626`) to `crates/unikernel-vmm/src/wasi_host.rs` with strict
//!   path confinement (`ENOTCAPABLE` on traversal escape).
//! - **Clean exit:** `proc_exit(code)` returns `Err(WasiProcExit(code))` so the
//!   unikernel catches it cleanly at the call boundary instead of trapping.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use offscript_unikernel_abi::*;
use offscript_unikernel_nvme::{Fat32, FsError, NvmeSystem, Opened, Ring0Controller};
use wasmtime::{Caller, Extern, Linker, Memory, Result};

use crate::UnikernelHostState;

// WASI Preview 1 errno values.
pub const ESUCCESS: i32 = 0;
pub const EACCES: i32 = 2;
pub const EBADF: i32 = 8;
pub const EEXIST: i32 = 20;
pub const EFAULT: i32 = 21;
pub const EFBIG: i32 = 22;
pub const EINVAL: i32 = 28;
pub const EIO: i32 = 29;
pub const EISDIR: i32 = 31;
pub const EMFILE: i32 = 33;
pub const ENAMETOOLONG: i32 = 37;
pub const ENOENT: i32 = 44;
pub const ENOSPC: i32 = 51;
pub const ENOSYS: i32 = 52;
pub const ENOTDIR: i32 = 54;
pub const ENOTEMPTY: i32 = 55;
pub const EPERM: i32 = 63;
pub const ESPIPE: i32 = 70;
pub const EXDEV: i32 = 75;
pub const ENOTCAPABLE: i32 = 76;

// WASI file types.
pub const FILETYPE_UNKNOWN: u8 = 0;
pub const FILETYPE_BLOCK_DEVICE: u8 = 1;
pub const FILETYPE_CHARACTER_DEVICE: u8 = 2;
pub const FILETYPE_DIRECTORY: u8 = 3;
pub const FILETYPE_REGULAR_FILE: u8 = 4;
pub const FILETYPE_SYMBOLIC_LINK: u8 = 7;

// WASI oflags / fdflags / fstflags.
const OFLAGS_CREAT: u16 = 1 << 0;
const OFLAGS_DIRECTORY: u16 = 1 << 1;
const OFLAGS_EXCL: u16 = 1 << 2;
const OFLAGS_TRUNC: u16 = 1 << 3;

const FDFLAGS_APPEND: u16 = 1 << 0;

const FSTFLAGS_ATIM: u16 = 1 << 0;
const FSTFLAGS_ATIM_NOW: u16 = 1 << 1;
const FSTFLAGS_MTIM: u16 = 1 << 2;
const FSTFLAGS_MTIM_NOW: u16 = 1 << 3;

const ALL_RIGHTS: u64 = 0x1fff_ffff;
const MAX_OPEN_FDS: usize = 128;
const MAX_TMPFS_BYTES: usize = 4 << 20;
const MAX_TMPFS_NODES: usize = 1024;
const MAX_PATH_LEN: usize = 4096;
const MAX_HOST_IO_CHUNK: usize = 512 << 10;

/// Clean WASI `proc_exit(code)` error downcast at the Ring-0 entry boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WasiProcExit(pub i32);

impl core::fmt::Display for WasiProcExit {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "proc_exit({})", self.0)
    }
}

impl core::error::Error for WasiProcExit {}

// ---------------------------------------------------------------------------
// Bounded In-Guest `/tmp` TmpFs (0 VMEXITs!)
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub(crate) enum TmpKind {
    File(Vec<u8>),
    Dir,
}

#[derive(Clone)]
pub(crate) struct TmpNode {
    pub ino: u64,
    pub kind: TmpKind,
    pub atim: u64,
    pub mtim: u64,
    pub ctim: u64,
}

pub(crate) struct TmpFs {
    nodes: BTreeMap<String, TmpNode>,
    total_bytes: usize,
    next_ino: u64,
}

impl Default for TmpFs {
    fn default() -> Self {
        Self::new()
    }
}

impl TmpFs {
    pub(crate) fn new() -> Self {
        let mut nodes = BTreeMap::new();
        nodes.insert(
            String::new(),
            TmpNode {
                ino: 1,
                kind: TmpKind::Dir,
                atim: 0,
                mtim: 0,
                ctim: 0,
            },
        );
        Self {
            nodes,
            total_bytes: 0,
            next_ino: 2,
        }
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::new();
    }

    fn alloc_ino(&mut self) -> u64 {
        let id = self.next_ino;
        self.next_ino = self.next_ino.wrapping_add(1).max(2);
        id
    }

    /// Resolve a relative path from `base` (normalized without leading/trailing `/`,
    /// empty string = `/tmp` root). Rejects `..` escapes above root with `ENOTCAPABLE`.
    pub(crate) fn resolve_rel(base: &str, rel: &str) -> core::result::Result<String, i32> {
        if rel.len() > MAX_PATH_LEN || rel.as_bytes().contains(&0) {
            return Err(EINVAL);
        }
        if rel.starts_with('/') {
            return Err(ENOTCAPABLE);
        }
        let mut parts: Vec<&str> = Vec::new();
        if !base.is_empty() {
            for p in base.split('/') {
                if !p.is_empty() {
                    parts.push(p);
                }
            }
        }
        for seg in rel.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    if parts.pop().is_none() {
                        return Err(ENOTCAPABLE);
                    }
                }
                s => parts.push(s),
            }
        }
        Ok(parts.join("/"))
    }

    fn parent_of(norm: &str) -> Option<&str> {
        if norm.is_empty() {
            return None;
        }
        match norm.rfind('/') {
            Some(idx) => Some(&norm[..idx]),
            None => Some(""),
        }
    }

    fn ensure_parent_dir(&self, norm: &str) -> core::result::Result<(), i32> {
        let Some(parent) = Self::parent_of(norm) else {
            return Ok(());
        };
        match self.nodes.get(parent) {
            Some(n) if matches!(n.kind, TmpKind::Dir) => Ok(()),
            Some(_) => Err(ENOTDIR),
            None => Err(ENOENT),
        }
    }

    pub(crate) fn get(&self, norm: &str) -> Option<&TmpNode> {
        self.nodes.get(norm)
    }

    pub(crate) fn get_mut(&mut self, norm: &str) -> Option<&mut TmpNode> {
        self.nodes.get_mut(norm)
    }

    pub(crate) fn open(
        &mut self,
        norm: &str,
        oflags: u16,
        now: u64,
    ) -> core::result::Result<u8, i32> {
        let want_dir = (oflags & OFLAGS_DIRECTORY) != 0;
        let creat = (oflags & OFLAGS_CREAT) != 0;
        let excl = (oflags & OFLAGS_EXCL) != 0;
        let trunc = (oflags & OFLAGS_TRUNC) != 0;

        if let Some(node) = self.nodes.get_mut(norm) {
            if creat && excl {
                return Err(EEXIST);
            }
            match &mut node.kind {
                TmpKind::Dir => {
                    if trunc {
                        return Err(EISDIR);
                    }
                    Ok(FILETYPE_DIRECTORY)
                }
                TmpKind::File(buf) => {
                    if want_dir {
                        return Err(ENOTDIR);
                    }
                    if trunc {
                        self.total_bytes = self.total_bytes.saturating_sub(buf.len());
                        buf.clear();
                        node.mtim = now;
                        node.ctim = now;
                    }
                    Ok(FILETYPE_REGULAR_FILE)
                }
            }
        } else {
            if !creat || want_dir {
                return Err(ENOENT);
            }
            self.ensure_parent_dir(norm)?;
            if self.nodes.len() >= MAX_TMPFS_NODES {
                return Err(ENOSPC);
            }
            let ino = self.alloc_ino();
            self.nodes.insert(
                String::from(norm),
                TmpNode {
                    ino,
                    kind: TmpKind::File(Vec::new()),
                    atim: now,
                    mtim: now,
                    ctim: now,
                },
            );
            Ok(FILETYPE_REGULAR_FILE)
        }
    }

    pub(crate) fn write_at(
        &mut self,
        norm: &str,
        offset: u64,
        data: &[u8],
        now: u64,
    ) -> core::result::Result<usize, i32> {
        let off = usize::try_from(offset).map_err(|_| EFBIG)?;
        let end = off.checked_add(data.len()).ok_or(EFBIG)?;
        let cur_len = match self.nodes.get(norm) {
            Some(TmpNode {
                kind: TmpKind::File(b),
                ..
            }) => b.len(),
            Some(_) => return Err(EISDIR),
            None => return Err(ENOENT),
        };
        let growth = end.saturating_sub(cur_len);
        if self.total_bytes.saturating_add(growth) > MAX_TMPFS_BYTES {
            return Err(ENOSPC);
        }
        let node = self.nodes.get_mut(norm).ok_or(ENOENT)?;
        let TmpKind::File(buf) = &mut node.kind else {
            return Err(EISDIR);
        };
        if end > buf.len() {
            buf.resize(end, 0);
            self.total_bytes += growth;
        }
        buf[off..end].copy_from_slice(data);
        node.mtim = now;
        node.ctim = now;
        Ok(data.len())
    }

    pub(crate) fn truncate(
        &mut self,
        norm: &str,
        new_size: u64,
        now: u64,
    ) -> core::result::Result<(), i32> {
        let sz = usize::try_from(new_size).map_err(|_| EFBIG)?;
        let cur_len = match self.nodes.get(norm) {
            Some(TmpNode {
                kind: TmpKind::File(b),
                ..
            }) => b.len(),
            Some(_) => return Err(EISDIR),
            None => return Err(ENOENT),
        };
        if sz > cur_len {
            let growth = sz - cur_len;
            if self.total_bytes.saturating_add(growth) > MAX_TMPFS_BYTES {
                return Err(ENOSPC);
            }
            self.total_bytes += growth;
        } else {
            self.total_bytes = self.total_bytes.saturating_sub(cur_len - sz);
        }
        if let Some(node) = self.nodes.get_mut(norm) {
            if let TmpKind::File(buf) = &mut node.kind {
                buf.resize(sz, 0);
                node.mtim = now;
                node.ctim = now;
            }
        }
        Ok(())
    }

    pub(crate) fn mkdir(
        &mut self,
        norm: &str,
        recursive: bool,
        now: u64,
    ) -> core::result::Result<(), i32> {
        if norm.is_empty() {
            return if recursive { Ok(()) } else { Err(EEXIST) };
        }
        if recursive {
            let mut cur = String::new();
            for part in norm.split('/') {
                if !cur.is_empty() {
                    cur.push('/');
                }
                cur.push_str(part);
                if let Some(existing) = self.nodes.get(&cur) {
                    if !matches!(existing.kind, TmpKind::Dir) {
                        return Err(EEXIST);
                    }
                    continue;
                }
                if self.nodes.len() >= MAX_TMPFS_NODES {
                    return Err(ENOSPC);
                }
                let ino = self.alloc_ino();
                self.nodes.insert(
                    cur.clone(),
                    TmpNode {
                        ino,
                        kind: TmpKind::Dir,
                        atim: now,
                        mtim: now,
                        ctim: now,
                    },
                );
            }
            return Ok(());
        }
        if self.nodes.contains_key(norm) {
            return Err(EEXIST);
        }
        self.ensure_parent_dir(norm)?;
        if self.nodes.len() >= MAX_TMPFS_NODES {
            return Err(ENOSPC);
        }
        let ino = self.alloc_ino();
        self.nodes.insert(
            String::from(norm),
            TmpNode {
                ino,
                kind: TmpKind::Dir,
                atim: now,
                mtim: now,
                ctim: now,
            },
        );
        Ok(())
    }

    pub(crate) fn unlink(&mut self, norm: &str) -> core::result::Result<(), i32> {
        match self.nodes.get(norm) {
            None => Err(ENOENT),
            Some(TmpNode {
                kind: TmpKind::Dir, ..
            }) => Err(EISDIR),
            Some(_) => {
                if let Some(TmpNode {
                    kind: TmpKind::File(b),
                    ..
                }) = self.nodes.remove(norm)
                {
                    self.total_bytes = self.total_bytes.saturating_sub(b.len());
                }
                Ok(())
            }
        }
    }

    pub(crate) fn rmdir(&mut self, norm: &str) -> core::result::Result<(), i32> {
        if norm.is_empty() {
            return Err(EPERM);
        }
        match self.nodes.get(norm) {
            None => return Err(ENOENT),
            Some(TmpNode {
                kind: TmpKind::File(_),
                ..
            }) => return Err(ENOTDIR),
            Some(_) => {}
        }
        let prefix = alloc::format!("{norm}/");
        if self.nodes.keys().any(|k| k.starts_with(&prefix)) {
            return Err(ENOTEMPTY);
        }
        self.nodes.remove(norm);
        Ok(())
    }

    pub(crate) fn rm(
        &mut self,
        norm: &str,
        recursive: bool,
        force: bool,
    ) -> core::result::Result<(), i32> {
        if norm.is_empty() {
            return Err(EPERM);
        }
        let Some(node) = self.nodes.get(norm) else {
            return if force { Ok(()) } else { Err(ENOENT) };
        };
        if matches!(node.kind, TmpKind::File(_)) {
            return self.unlink(norm);
        }
        if !recursive {
            return Err(EISDIR);
        }
        let prefix = alloc::format!("{norm}/");
        let keys: Vec<String> = self
            .nodes
            .keys()
            .filter(|k| k.as_str() == norm || k.starts_with(&prefix))
            .cloned()
            .collect();
        for k in keys {
            if let Some(TmpNode {
                kind: TmpKind::File(b),
                ..
            }) = self.nodes.remove(&k)
            {
                self.total_bytes = self.total_bytes.saturating_sub(b.len());
            }
        }
        Ok(())
    }

    pub(crate) fn rename(&mut self, old: &str, new: &str) -> core::result::Result<(), i32> {
        if old.is_empty() || new.is_empty() {
            return Err(EPERM);
        }
        if !self.nodes.contains_key(old) {
            return Err(ENOENT);
        }
        self.ensure_parent_dir(new)?;
        if old == new {
            return Ok(());
        }
        let old_prefix = alloc::format!("{old}/");
        if new.starts_with(&old_prefix) {
            return Err(EINVAL);
        }
        let is_dir = matches!(self.nodes.get(old), Some(TmpNode { kind: TmpKind::Dir, .. }));
        if let Some(dst) = self.nodes.get(new) {
            if is_dir && !matches!(dst.kind, TmpKind::Dir) {
                return Err(ENOTDIR);
            }
            if !is_dir && matches!(dst.kind, TmpKind::Dir) {
                return Err(EISDIR);
            }
            if is_dir {
                let new_prefix = alloc::format!("{new}/");
                if self.nodes.keys().any(|k| k.starts_with(&new_prefix)) {
                    return Err(ENOTEMPTY);
                }
            }
        }
        if let Some(TmpNode {
            kind: TmpKind::File(b),
            ..
        }) = self.nodes.remove(new)
        {
            self.total_bytes = self.total_bytes.saturating_sub(b.len());
        }
        let moving: Vec<String> = self
            .nodes
            .keys()
            .filter(|k| k.as_str() == old || k.starts_with(&old_prefix))
            .cloned()
            .collect();
        for k in moving {
            if let Some(node) = self.nodes.remove(&k) {
                let new_k = if k == old {
                    String::from(new)
                } else {
                    alloc::format!("{new}/{}", &k[old_prefix.len()..])
                };
                self.nodes.insert(new_k, node);
            }
        }
        Ok(())
    }

    pub(crate) fn list_children(&self, dir: &str) -> core::result::Result<Vec<(String, u64, u8)>, i32> {
        match self.nodes.get(dir) {
            Some(TmpNode {
                kind: TmpKind::Dir, ..
            }) => {}
            Some(_) => return Err(ENOTDIR),
            None => return Err(ENOENT),
        }
        let mut out = Vec::new();
        for (k, node) in &self.nodes {
            if k.is_empty() {
                continue;
            }
            let child = if dir.is_empty() {
                if k.contains('/') {
                    continue;
                }
                k.as_str()
            } else {
                let Some(rest) = k.strip_prefix(dir).and_then(|r| r.strip_prefix('/')) else {
                    continue;
                };
                if rest.contains('/') {
                    continue;
                }
                rest
            };
            let ty = match node.kind {
                TmpKind::Dir => FILETYPE_DIRECTORY,
                TmpKind::File(_) => FILETYPE_REGULAR_FILE,
            };
            out.push((String::from(child), node.ino, ty));
        }
        Ok(out)
    }

    pub(crate) fn encode_filestat(node: &TmpNode) -> [u8; 64] {
        let mut out = [0u8; 64];
        let (ft, sz) = match &node.kind {
            TmpKind::Dir => (FILETYPE_DIRECTORY, 0u64),
            TmpKind::File(b) => (FILETYPE_REGULAR_FILE, b.len() as u64),
        };
        out[0..8].copy_from_slice(&1u64.to_le_bytes()); // dev
        out[8..16].copy_from_slice(&node.ino.to_le_bytes());
        out[16] = ft;
        out[24..32].copy_from_slice(&1u64.to_le_bytes()); // nlink
        out[32..40].copy_from_slice(&sz.to_le_bytes());
        out[40..48].copy_from_slice(&node.atim.to_le_bytes());
        out[48..56].copy_from_slice(&node.mtim.to_le_bytes());
        out[56..64].copy_from_slice(&node.ctim.to_le_bytes());
        out
    }
}

// ---------------------------------------------------------------------------
// Per-Store WASI & VFS State
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum OpenFd {
    Stdio(u8),
    TmpPreopen {
        guest_path: String,
    },
    TmpDir {
        norm_path: String,
    },
    TmpFile {
        norm_path: String,
        cursor: u64,
        fdflags: u16,
    },
    HostPreopen {
        host_fd: u32,
        guest_path: String,
    },
    HostHandle {
        host_fd: u32,
        filetype: u8,
        fdflags: u16,
    },
    /// `/nvme` FAT32 directory (`dev = false`, `path` relative to the volume)
    /// or the `/dev` directory holding `nvme0n1` (`dev = true`).
    NvmeDir {
        path: String,
        dev: bool,
        preopen: bool,
    },
    /// `/nvme` FAT32 file handle, or the raw `/dev/nvme0n1` namespace (`raw`).
    NvmeFile {
        handle: u32,
        cursor: u64,
        fdflags: u16,
        raw: bool,
    },
}

pub struct WasiState {
    args_cache: Option<Vec<Vec<u8>>>,
    env_cache: Option<Vec<Vec<u8>>>,
    cwd_cache: Option<Option<String>>,
    preopens_loaded: bool,
    host_mounts_tmp: bool,
    pub(crate) tmpfs: TmpFs,
    fds: Vec<Option<OpenFd>>,
    pub(crate) nvme: NvmeState,
}

impl Default for WasiState {
    fn default() -> Self {
        Self::new()
    }
}

impl WasiState {
    pub fn new() -> Self {
        let fds = vec![
            Some(OpenFd::Stdio(0)),
            Some(OpenFd::Stdio(1)),
            Some(OpenFd::Stdio(2)),
        ];
        Self {
            args_cache: None,
            env_cache: None,
            cwd_cache: None,
            preopens_loaded: false,
            host_mounts_tmp: false,
            tmpfs: TmpFs::new(),
            fds,
            nvme: NvmeState::default(),
        }
    }

    /// Clear cached host args/env/cwd, `/tmp` tmpfs, and open FDs whenever the
    /// host bumps `resume_generation` (stateless reset / cross-tenant hot-swap).
    pub fn invalidate_for_resume(&mut self) {
        self.args_cache = None;
        self.env_cache = None;
        self.cwd_cache = None;
        self.preopens_loaded = false;
        self.host_mounts_tmp = false;
        self.tmpfs.clear();
        // Drop the Ring-0 NVMe driver + mount (cache is clean at op boundaries);
        // the next access re-probes against the (possibly new) controller.
        self.nvme = NvmeState::default();
        self.fds.truncate(3);
        self.fds[0] = Some(OpenFd::Stdio(0));
        self.fds[1] = Some(OpenFd::Stdio(1));
        self.fds[2] = Some(OpenFd::Stdio(2));
    }

    pub(crate) fn host_mounts_tmp(&self) -> bool {
        self.host_mounts_tmp
    }

    fn alloc_fd(&mut self, entry: OpenFd) -> core::result::Result<i32, i32> {
        for (i, slot) in self.fds.iter_mut().enumerate().skip(3) {
            if slot.is_none() {
                *slot = Some(entry);
                return Ok(i as i32);
            }
        }
        if self.fds.len() >= MAX_OPEN_FDS {
            return Err(EMFILE);
        }
        let fd = self.fds.len() as i32;
        self.fds.push(Some(entry));
        Ok(fd)
    }

    fn parse_string_list(payload: &[u8]) -> Vec<Vec<u8>> {
        if payload.len() < 4 {
            return Vec::new();
        }
        let count = u32::from_le_bytes(payload[0..4].try_into().unwrap()) as usize;
        let mut off = 4usize;
        let mut out = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            if off + 4 > payload.len() {
                break;
            }
            let len = u32::from_le_bytes(payload[off..off + 4].try_into().unwrap()) as usize;
            off += 4;
            if off + len > payload.len() {
                break;
            }
            out.push(payload[off..off + len].to_vec());
            off += len;
        }
        out
    }

    pub(crate) fn ensure_args(state: &mut UnikernelHostState) -> &[Vec<u8>] {
        state.sync_resume_generation();
        if state.wasi.args_cache.is_none() {
            let list = if (state.host_cap_flags & HOST_CAP_WASI_FS) != 0 {
                let req = HostCallRequest {
                    op: HOST_OP_WASI_GET_ARGS,
                    ..Default::default()
                };
                let (resp, payload) = (state.callbacks.host_call)(&req);
                if resp.status >= 0 {
                    Self::parse_string_list(payload)
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            state.wasi.args_cache = Some(list);
        }
        state.wasi.args_cache.as_deref().unwrap_or(&[])
    }

    pub(crate) fn ensure_environ(state: &mut UnikernelHostState) -> &[Vec<u8>] {
        state.sync_resume_generation();
        if state.wasi.env_cache.is_none() {
            let list = if (state.host_cap_flags & HOST_CAP_WASI_FS) != 0 {
                let req = HostCallRequest {
                    op: HOST_OP_WASI_GET_ENVIRON,
                    ..Default::default()
                };
                let (resp, payload) = (state.callbacks.host_call)(&req);
                if resp.status >= 0 {
                    Self::parse_string_list(payload)
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            state.wasi.env_cache = Some(list);
        }
        state.wasi.env_cache.as_deref().unwrap_or(&[])
    }

    pub(crate) fn ensure_cwd(state: &mut UnikernelHostState) -> Option<&str> {
        state.sync_resume_generation();
        if state.wasi.cwd_cache.is_none() {
            let cwd = if (state.host_cap_flags & HOST_CAP_WASI_FS) != 0 {
                let req = HostCallRequest {
                    op: HOST_OP_NODE_GET_CWD,
                    ..Default::default()
                };
                let (resp, payload) = (state.callbacks.host_call)(&req);
                if resp.status >= 0 {
                    core::str::from_utf8(payload).ok().map(String::from)
                } else {
                    None
                }
            } else {
                None
            };
            state.wasi.cwd_cache = Some(cwd);
        }
        state.wasi.cwd_cache.as_ref().and_then(|o| o.as_deref())
    }

    pub(crate) fn ensure_preopens(state: &mut UnikernelHostState) {
        state.sync_resume_generation();
        if state.wasi.preopens_loaded {
            return;
        }
        state.wasi.preopens_loaded = true;
        let mut host_has_tmp = false;
        if (state.host_cap_flags & HOST_CAP_WASI_FS) != 0 {
            let req = HostCallRequest {
                op: HOST_OP_WASI_GET_PREOPENS,
                ..Default::default()
            };
            let (resp, payload) = (state.callbacks.host_call)(&req);
            if resp.status >= 0 && payload.len() >= 4 {
                let count = u32::from_le_bytes(payload[0..4].try_into().unwrap()) as usize;
                let mut off = 4usize;
                for _ in 0..count {
                    if off + 8 > payload.len() {
                        break;
                    }
                    let host_fd = u32::from_le_bytes(payload[off..off + 4].try_into().unwrap());
                    let path_len =
                        u32::from_le_bytes(payload[off + 4..off + 8].try_into().unwrap()) as usize;
                    off += 8;
                    if off + path_len > payload.len() {
                        break;
                    }
                    if let Ok(gp) = core::str::from_utf8(&payload[off..off + path_len]) {
                        let gp_trim = gp.trim_end_matches('/');
                        if gp_trim == "/tmp" || gp_trim == "tmp" {
                            host_has_tmp = true;
                        }
                        let _ = state.wasi.alloc_fd(OpenFd::HostPreopen {
                            host_fd,
                            guest_path: String::from(gp),
                        });
                    }
                    off += path_len;
                }
            }
        }
        state.wasi.host_mounts_tmp = host_has_tmp;
        if !host_has_tmp {
            let _ = state.wasi.alloc_fd(OpenFd::TmpPreopen {
                guest_path: String::from("/tmp"),
            });
        }
        if nvme_system(state).is_some() {
            for dev in [false, true] {
                let _ = state.wasi.alloc_fd(OpenFd::NvmeDir {
                    path: String::new(),
                    dev,
                    preopen: true,
                });
            }
        }
    }
}


// ---------------------------------------------------------------------------
// Ring-0 NVMe: `/nvme` FAT32 + raw `/dev/nvme0n1` (0 `HC_HOST_CALL`s)
// ---------------------------------------------------------------------------

pub(crate) const NVME_DEV_NAME: &str = "nvme0n1";
const EBUSY: i32 = 10;
/// `fd_write | fd_allocate | fd_filestat_set_size` rights.
const RIGHTS_WRITE_MASK: u64 = (1 << 6) | (1 << 8) | (1 << 22);

/// Lazily probed Ring-0 NVMe driver (dropped on `resume_generation` changes).
#[derive(Default)]
pub(crate) struct NvmeState {
    probed: bool,
    sys: Option<Box<NvmeSystem>>,
}

/// Absolute guest path classification for `node:fs`.
pub(crate) enum NvmePath<'a> {
    /// Path inside the `/nvme` volume (`""` = volume root).
    Volume(&'a str),
    /// `/dev/nvme0n1`.
    Raw,
    /// `/dev`.
    DevDir,
}

pub(crate) fn nvme_classify(abs: &str) -> Option<NvmePath<'_>> {
    match abs {
        "/nvme" => Some(NvmePath::Volume("")),
        "/dev/nvme0n1" => Some(NvmePath::Raw),
        "/dev" => Some(NvmePath::DevDir),
        _ => abs.strip_prefix("/nvme/").map(NvmePath::Volume),
    }
}

pub(crate) fn nvme_errno(e: FsError) -> i32 {
    match e {
        FsError::NotFound => ENOENT,
        FsError::Exists => EEXIST,
        FsError::NotDir => ENOTDIR,
        FsError::IsDir => EISDIR,
        FsError::NotEmpty => ENOTEMPTY,
        FsError::NoSpace => ENOSPC,
        FsError::InvalidName | FsError::Invalid => EINVAL,
        FsError::NameTooLong => ENAMETOOLONG,
        FsError::TooBig => EFBIG,
        FsError::BadHandle => EBADF,
        FsError::Busy => EBUSY,
        FsError::NotFat32 | FsError::Io => EIO,
    }
}

/// The Ring-0 NVMe controller, probed on first use when the host set
/// `FLAG_RING0_NVME` (PCI scan, or `ControlPage::nvme_bar0_gpa`).
pub(crate) fn nvme_system(state: &mut UnikernelHostState) -> Option<&mut NvmeSystem> {
    if !state.wasi.nvme.probed {
        state.wasi.nvme.probed = true;
        let ctrl = SLOT2_GPA as *const ControlPage;
        let flags = unsafe { core::ptr::read_volatile(&raw const (*ctrl).flags) };
        if flags & FLAG_RING0_NVME != 0 {
            let bar = unsafe { core::ptr::read_volatile(&raw const (*ctrl).nvme_bar0_gpa) };
            let platform = offscript_unikernel_nvme::Platform {
                map_mmio_uc: state.callbacks.map_mmio_uc,
                dma_phys: state.callbacks.ensure_dma_phys,
            };
            match NvmeSystem::probe(&platform, bar) {
                Ok(sys) => state.wasi.nvme.sys = Some(Box::new(sys)),
                Err(e) => state.write_console(e.message().as_bytes()),
            }
        }
    }
    state.wasi.nvme.sys.as_deref_mut()
}

/// The `/nvme` FAT32 volume (mounted, or auto-formatted when blank, on first use).
pub(crate) fn nvme_volume(
    state: &mut UnikernelHostState,
) -> core::result::Result<&mut Fat32<Ring0Controller>, i32> {
    let t = state.now_ns() as u64;
    let sys = nvme_system(state).ok_or(ENOENT)?;
    sys.fs((t ^ (t >> 32)) as u32).map_err(nvme_errno)
}

fn nvme_io_errno(e: offscript_unikernel_nvme::IoError) -> i32 {
    match e {
        offscript_unikernel_nvme::IoError::Range => ENOSPC,
        offscript_unikernel_nvme::IoError::Device => EIO,
    }
}

/// Transfer between an NVMe file and Wasm memory `(ptr, len)` segments,
/// DMAing straight into/out of linear memory where blocks align. Returns
/// `(bytes, end_offset)`. The metadata a write dirties (entry size and mtime,
/// FAT, FSInfo) and its partial blocks stay in the FS cache until the next
/// `fsync`, path operation, close, or [`nvme_writeback`] boundary.
#[allow(clippy::too_many_arguments)]
pub(crate) fn nvme_transfer(
    state: &mut UnikernelHostState,
    handle: u32,
    raw: bool,
    mut pos: u64,
    append: bool,
    mem: &mut [u8],
    specs: &[(usize, usize)],
    write: bool,
    now: u64,
) -> core::result::Result<(usize, u64), i32> {
    let mut total = 0usize;
    if raw {
        let sys = nvme_system(state).ok_or(EIO)?;
        for &(ptr, len) in specs {
            let seg = mem.get_mut(ptr..ptr.saturating_add(len)).ok_or(EFAULT)?;
            let r = if write { sys.raw_write(pos, seg) } else { sys.raw_read(pos, seg) };
            let n = match r {
                Ok(n) => n,
                Err(_) if total > 0 => break,
                Err(e) => return Err(nvme_io_errno(e)),
            };
            total += n;
            pos += n as u64;
            if n < len {
                break;
            }
        }
        return Ok((total, pos));
    }
    let fs = nvme_volume(state)?;
    for &(ptr, len) in specs {
        let seg = mem.get_mut(ptr..ptr.saturating_add(len)).ok_or(EFAULT)?;
        let r = if write {
            fs.write_at(handle, if append { None } else { Some(pos) }, seg, now)
        } else {
            fs.read_at(handle, pos, seg).map(|n| (n, pos + n as u64))
        };
        match r {
            Ok((n, end)) => {
                total += n;
                pos = end;
                if n < len {
                    break;
                }
            }
            Err(_) if total > 0 => break,
            Err(e) => return Err(nvme_errno(e)),
        }
    }
    Ok((total, pos))
}

fn nvme_stat_bytes(ft: u8, ino: u64, size: u64, mtime: u64, ctime: u64) -> [u8; 64] {
    let mut out = [0u8; 64];
    out[0..8].copy_from_slice(&0x6e76_6d65u64.to_le_bytes()); // dev "nvme"
    out[8..16].copy_from_slice(&ino.to_le_bytes());
    out[16] = ft;
    out[24..32].copy_from_slice(&1u64.to_le_bytes());
    out[32..40].copy_from_slice(&size.to_le_bytes());
    out[40..48].copy_from_slice(&mtime.to_le_bytes());
    out[48..56].copy_from_slice(&mtime.to_le_bytes());
    out[56..64].copy_from_slice(&ctime.to_le_bytes());
    out
}

/// WASI filestat of an NVMe path (`dev` = inside `/dev`).
pub(crate) fn nvme_path_stat(
    state: &mut UnikernelHostState,
    dev: bool,
    norm: &str,
) -> core::result::Result<[u8; 64], i32> {
    if dev {
        return match norm {
            "" => Ok(nvme_stat_bytes(FILETYPE_DIRECTORY, 2, 0, 0, 0)),
            NVME_DEV_NAME => {
                let cap = nvme_system(state).ok_or(ENOENT)?.capacity();
                Ok(nvme_stat_bytes(FILETYPE_BLOCK_DEVICE, 3, cap, 0, 0))
            }
            _ => Err(ENOENT),
        };
    }
    let st = nvme_volume(state)?.stat(norm).map_err(nvme_errno)?;
    let ft = if st.is_dir { FILETYPE_DIRECTORY } else { FILETYPE_REGULAR_FILE };
    Ok(nvme_stat_bytes(ft, st.ino, st.size, st.mtime_ns, st.ctime_ns))
}

fn nvme_fd_stat(state: &mut UnikernelHostState, entry: &OpenFd) -> core::result::Result<[u8; 64], i32> {
    match entry {
        OpenFd::NvmeDir { path, dev, .. } => nvme_path_stat(state, *dev, path),
        OpenFd::NvmeFile { raw: true, .. } => nvme_path_stat(state, true, NVME_DEV_NAME),
        OpenFd::NvmeFile { handle, .. } => {
            let st = nvme_volume(state)?.fstat(*handle).map_err(nvme_errno)?;
            Ok(nvme_stat_bytes(FILETYPE_REGULAR_FILE, st.ino, st.size, st.mtime_ns, st.ctime_ns))
        }
        _ => Err(EBADF),
    }
}

/// Directory listing `(name, ino, filetype)` of an NVMe directory.
pub(crate) fn nvme_list(
    state: &mut UnikernelHostState,
    dev: bool,
    norm: &str,
) -> core::result::Result<Vec<(String, u64, u8)>, i32> {
    if dev {
        nvme_system(state).ok_or(ENOENT)?;
        return Ok(vec![(String::from(NVME_DEV_NAME), 3, FILETYPE_BLOCK_DEVICE)]);
    }
    let entries = nvme_volume(state)?.read_dir(norm).map_err(nvme_errno)?;
    Ok(entries
        .into_iter()
        .map(|e| {
            let ft = if e.is_dir { FILETYPE_DIRECTORY } else { FILETYPE_REGULAR_FILE };
            (e.name, e.ino, ft)
        })
        .collect())
}

/// `path_open` below an NVMe directory.
#[allow(clippy::too_many_arguments)]
fn nvme_path_open(
    state: &mut UnikernelHostState,
    base: &str,
    dev: bool,
    rel: &str,
    oflags: u16,
    rights: u64,
    fdflags: u16,
    now: u64,
) -> core::result::Result<OpenFd, i32> {
    let norm = TmpFs::resolve_rel(base, rel)?;
    let creat = oflags & OFLAGS_CREAT != 0;
    if dev {
        return match norm.as_str() {
            "" => Ok(OpenFd::NvmeDir { path: norm, dev: true, preopen: false }),
            NVME_DEV_NAME if oflags & OFLAGS_DIRECTORY != 0 => Err(ENOTDIR),
            NVME_DEV_NAME if creat && oflags & OFLAGS_EXCL != 0 => Err(EEXIST),
            NVME_DEV_NAME => {
                nvme_system(state).ok_or(ENOENT)?;
                Ok(OpenFd::NvmeFile { handle: 0, cursor: 0, fdflags, raw: true })
            }
            _ if creat => Err(EPERM),
            _ => Err(ENOENT),
        };
    }
    let trunc = oflags & OFLAGS_TRUNC != 0;
    let directory = oflags & OFLAGS_DIRECTORY != 0;
    let flags = offscript_unikernel_nvme::OpenFlags {
        read: true,
        // Directory opens (`opendir`) carry inheritable write rights only.
        write: !directory
            && (rights & RIGHTS_WRITE_MASK != 0 || creat || trunc || fdflags & FDFLAGS_APPEND != 0),
        create: creat,
        truncate: trunc,
        exclusive: oflags & OFLAGS_EXCL != 0,
        append: false,
        directory,
    };
    let fs = nvme_volume(state)?;
    let opened = fs.open(&norm, flags, now).map_err(nvme_errno)?;
    fs.writeback().map_err(nvme_errno)?;
    Ok(match opened {
        Opened::File(handle) => OpenFd::NvmeFile { handle, cursor: 0, fdflags, raw: false },
        Opened::Dir => OpenFd::NvmeDir { path: norm, dev: false, preopen: false },
    })
}

/// Mutating path operations on the `/nvme` volume (op boundary write-back).
pub(crate) enum NvmeMutation<'a> {
    Mkdir { recursive: bool },
    Rmdir,
    Unlink,
    RemoveAll,
    Rename(&'a str),
}

pub(crate) fn nvme_mutate(
    state: &mut UnikernelHostState,
    norm: &str,
    op: NvmeMutation<'_>,
) -> core::result::Result<(), i32> {
    let now = state.now_ns().max(0) as u64;
    let fs = nvme_volume(state)?;
    let r = match op {
        NvmeMutation::Mkdir { recursive: false } => fs.mkdir(norm, now),
        NvmeMutation::Mkdir { recursive: true } => fs.mkdir_all(norm, now),
        NvmeMutation::Rmdir => fs.rmdir(norm),
        NvmeMutation::Unlink => fs.unlink(norm),
        NvmeMutation::RemoveAll => fs.remove_all(norm),
        NvmeMutation::Rename(to) => fs.rename(norm, to, now),
    };
    let wb = fs.writeback();
    r.and(wb).map_err(nvme_errno)
}

fn nvme_close(state: &mut UnikernelHostState, entry: &OpenFd) {
    if let OpenFd::NvmeFile { handle, raw: false, .. } = entry {
        if let Some(sys) = state.wasi.nvme.sys.as_deref_mut() {
            if let Ok(fs) = sys.fs(0) {
                let _ = fs.close(*handle);
                let _ = fs.writeback();
            }
        }
    }
}

/// `node:fs` stat of an NVMe path: `(is_dir, is_block_device, size, mtime_ns, ctime_ns)`.
pub(crate) fn nvme_node_stat(
    state: &mut UnikernelHostState,
    target: &NvmePath<'_>,
) -> core::result::Result<(bool, bool, u64, u64, u64), i32> {
    let b = match target {
        NvmePath::Volume(p) => nvme_path_stat(state, false, p)?,
        NvmePath::Raw => nvme_path_stat(state, true, NVME_DEV_NAME)?,
        NvmePath::DevDir => nvme_path_stat(state, true, "")?,
    };
    let [_, _, _, _, size, _, mtime, ctime] =
        <[[u8; 8]; 8]>::try_from(b.as_chunks::<8>().0).map_or([0; 8], |c| c.map(u64::from_le_bytes));
    Ok((b[16] == FILETYPE_DIRECTORY, b[16] == FILETYPE_BLOCK_DEVICE, size, mtime, ctime))
}

/// Whole-file `readFileSync` of an NVMe path (bounded by `max`).
pub(crate) fn nvme_node_read_file(
    state: &mut UnikernelHostState,
    target: &NvmePath<'_>,
    max: usize,
) -> core::result::Result<Vec<u8>, i32> {
    match target {
        NvmePath::DevDir => Err(EISDIR),
        NvmePath::Raw => {
            let sys = nvme_system(state).ok_or(ENOENT)?;
            let cap = sys.capacity();
            if cap > max as u64 {
                return Err(EFBIG);
            }
            let mut out = vec![0u8; cap as usize];
            sys.raw_read(0, &mut out).map_err(nvme_io_errno)?;
            Ok(out)
        }
        NvmePath::Volume(p) => {
            let fs = nvme_volume(state)?;
            let flags = offscript_unikernel_nvme::OpenFlags { read: true, ..Default::default() };
            let Opened::File(h) = fs.open(p, flags, 0).map_err(nvme_errno)? else {
                return Err(EISDIR);
            };
            let size = fs.handle_size(h).map_err(nvme_errno)?;
            let r = if size > max as u64 {
                Err(FsError::TooBig)
            } else {
                let mut out = vec![0u8; size as usize];
                fs.read_at(h, 0, &mut out).map(|_| out)
            };
            let _ = fs.close(h);
            r.map_err(nvme_errno)
        }
    }
}

/// Whole-file `writeFileSync` / `appendFileSync` of an NVMe path.
pub(crate) fn nvme_node_write_file(
    state: &mut UnikernelHostState,
    target: &NvmePath<'_>,
    data: &[u8],
    append: bool,
) -> core::result::Result<(), i32> {
    let now = state.now_ns().max(0) as u64;
    match target {
        NvmePath::DevDir => Err(EISDIR),
        NvmePath::Raw if append => Err(EINVAL),
        NvmePath::Raw => {
            let sys = nvme_system(state).ok_or(ENOENT)?;
            sys.raw_write(0, data).map(|_| ()).map_err(nvme_io_errno)
        }
        NvmePath::Volume(p) => {
            let fs = nvme_volume(state)?;
            let flags = offscript_unikernel_nvme::OpenFlags {
                write: true,
                create: true,
                truncate: !append,
                ..Default::default()
            };
            let Opened::File(h) = fs.open(p, flags, now).map_err(nvme_errno)? else {
                return Err(EISDIR);
            };
            let r = fs.write_at(h, if append { None } else { Some(0) }, data, now);
            let c = fs.close(h);
            let wb = fs.writeback();
            r.map(|_| ()).and(c).and(wb).map_err(nvme_errno)
        }
    }
}

/// `node:fs` native descriptor open (`fs.openSync`): a WASI fd backed by an
/// NVMe file or the raw namespace. `flags` is Node's flag string.
pub(crate) fn nvme_node_open(
    state: &mut UnikernelHostState,
    target: &NvmePath<'_>,
    flags: &str,
) -> core::result::Result<i32, i32> {
    let plus = flags.contains('+');
    let (write, create, truncate, append) = match flags.trim_end_matches('+').trim_end_matches('s') {
        "r" => (plus, false, false, false),
        "w" | "wx" => (true, true, true, false),
        "a" | "ax" => (true, true, false, true),
        _ => return Err(EINVAL),
    };
    let fdflags = if append { FDFLAGS_APPEND } else { 0 };
    let entry = match target {
        NvmePath::DevDir => return Err(EISDIR),
        NvmePath::Raw => {
            nvme_system(state).ok_or(ENOENT)?;
            OpenFd::NvmeFile { handle: 0, cursor: 0, fdflags, raw: true }
        }
        NvmePath::Volume(p) => {
            let now = state.now_ns().max(0) as u64;
            let fs = nvme_volume(state)?;
            let f = offscript_unikernel_nvme::OpenFlags {
                read: true,
                write,
                create,
                truncate,
                exclusive: flags.contains('x'),
                append: false,
                directory: false,
            };
            let Opened::File(handle) = fs.open(p, f, now).map_err(nvme_errno)? else {
                return Err(EISDIR);
            };
            fs.writeback().map_err(nvme_errno)?;
            OpenFd::NvmeFile { handle, cursor: 0, fdflags, raw: false }
        }
    };
    state.wasi.alloc_fd(entry.clone()).inspect_err(|_| nvme_close(state, &entry))
}

fn nvme_node_entry(state: &UnikernelHostState, fd: i32) -> core::result::Result<(u32, bool, u16), i32> {
    match usize::try_from(fd).ok().and_then(|i| state.wasi.fds.get(i)).and_then(|o| o.as_ref()) {
        Some(OpenFd::NvmeFile { handle, raw, fdflags, .. }) => Ok((*handle, *raw, *fdflags)),
        _ => Err(EBADF),
    }
}

/// Positional read on a native `node:fs` NVMe descriptor.
pub(crate) fn nvme_node_pread(
    state: &mut UnikernelHostState,
    fd: i32,
    pos: u64,
    len: usize,
) -> core::result::Result<Vec<u8>, i32> {
    let (handle, raw, _) = nvme_node_entry(state, fd)?;
    let mut out = vec![0u8; len];
    let spec = [(0usize, len)];
    let (n, _) = nvme_transfer(state, handle, raw, pos, false, &mut out, &spec, false, 0)?;
    out.truncate(n);
    Ok(out)
}

/// Positional (or, with `pos = None` / `O_APPEND`, end-of-file) write.
pub(crate) fn nvme_node_pwrite(
    state: &mut UnikernelHostState,
    fd: i32,
    pos: Option<u64>,
    data: &mut [u8],
) -> core::result::Result<usize, i32> {
    let (handle, raw, fdflags) = nvme_node_entry(state, fd)?;
    let now = state.now_ns().max(0) as u64;
    let append = pos.is_none() || fdflags & FDFLAGS_APPEND != 0;
    let spec = [(0usize, data.len())];
    let (n, _) = nvme_transfer(state, handle, raw, pos.unwrap_or(0), append && !raw, data, &spec, true, now)?;
    Ok(n)
}

/// `fsyncSync` / `closeSync` on a native `node:fs` NVMe descriptor.
pub(crate) fn nvme_node_sync_close(state: &mut UnikernelHostState, fd: i32, close: bool) -> i32 {
    if let Err(e) = nvme_node_entry(state, fd) {
        return e;
    }
    if !close {
        return nvme_sync(state);
    }
    match state.wasi.fds.get_mut(fd as usize).and_then(Option::take) {
        Some(entry) => {
            nvme_close(state, &entry);
            ESUCCESS
        }
        None => EBADF,
    }
}

/// `fsync` / `fdatasync` on any NVMe descriptor: write-back + NVMe `Flush`.
fn nvme_sync(state: &mut UnikernelHostState) -> i32 {
    match nvme_system(state) {
        Some(sys) => match sys.sync() {
            Ok(()) => ESUCCESS,
            Err(e) => nvme_io_errno(e),
        },
        None => EIO,
    }
}

/// Write back the `/nvme` volume's dirty cache blocks (no device flush) at a
/// point where the host may stop, snapshot, reset or detach the VM: the end
/// of a request turn, the `HC_READY_FOR_REQUEST` checkpoint, guest exit.
/// File writes leave their metadata dirty in the cache, so this keeps the
/// disk current at those points, as writing back after every write did.
/// Free when the volume is unused or clean; a failure leaves the blocks
/// dirty for the next `fsync` to report.
pub fn nvme_writeback(state: &mut UnikernelHostState) {
    if let Some(sys) = state.wasi.nvme.sys.as_deref_mut() {
        let _ = sys.writeback();
    }
}

// ---------------------------------------------------------------------------
// Memory Helpers
// ---------------------------------------------------------------------------

fn get_memory(caller: &mut Caller<'_, UnikernelHostState>) -> Option<Memory> {
    caller.get_export("memory").and_then(Extern::into_memory)
}

fn read_bytes(
    caller: &Caller<'_, UnikernelHostState>,
    mem: Memory,
    ptr: i32,
    len: i32,
    max: usize,
) -> core::result::Result<Vec<u8>, i32> {
    if ptr < 0 || len < 0 || (len as usize) > max {
        return Err(EINVAL);
    }
    let start = ptr as usize;
    let end = start.checked_add(len as usize).ok_or(EFAULT)?;
    let slice = mem.data(caller).get(start..end).ok_or(EFAULT)?;
    Ok(slice.to_vec())
}

fn read_path(
    caller: &Caller<'_, UnikernelHostState>,
    mem: Memory,
    ptr: i32,
    len: i32,
) -> core::result::Result<String, i32> {
    let bytes = read_bytes(caller, mem, ptr, len, MAX_PATH_LEN)?;
    String::from_utf8(bytes).map_err(|_| EINVAL)
}

fn write_u32(
    caller: &mut Caller<'_, UnikernelHostState>,
    mem: Memory,
    ptr: i32,
    val: u32,
) -> core::result::Result<(), i32> {
    let start = usize::try_from(ptr).map_err(|_| EFAULT)?;
    mem.write(caller, start, &val.to_le_bytes())
        .map_err(|_| EFAULT)
}

fn write_u64(
    caller: &mut Caller<'_, UnikernelHostState>,
    mem: Memory,
    ptr: i32,
    val: u64,
) -> core::result::Result<(), i32> {
    let start = usize::try_from(ptr).map_err(|_| EFAULT)?;
    mem.write(caller, start, &val.to_le_bytes())
        .map_err(|_| EFAULT)
}

fn write_slice(
    caller: &mut Caller<'_, UnikernelHostState>,
    mem: Memory,
    ptr: i32,
    bytes: &[u8],
) -> core::result::Result<(), i32> {
    let start = usize::try_from(ptr).map_err(|_| EFAULT)?;
    mem.write(caller, start, bytes).map_err(|_| EFAULT)
}

fn read_iovs_list(
    caller: &Caller<'_, UnikernelHostState>,
    mem: Memory,
    iovs: i32,
    count: i32,
) -> core::result::Result<Vec<(usize, usize)>, i32> {
    if iovs < 0 || count < 0 || count > 1024 {
        return Err(EINVAL);
    }
    let data = mem.data(caller);
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..(count as usize) {
        let base = (iovs as usize).checked_add(i * 8).ok_or(EFAULT)?;
        let entry = data.get(base..base + 8).ok_or(EFAULT)?;
        let ptr = u32::from_le_bytes(entry[0..4].try_into().unwrap()) as usize;
        let len = u32::from_le_bytes(entry[4..8].try_into().unwrap()) as usize;
        let end = ptr.checked_add(len).ok_or(EFAULT)?;
        if end > data.len() {
            return Err(EFAULT);
        }
        out.push((ptr, len));
    }
    Ok(out)
}

fn host_call_with_bytes(
    state: &UnikernelHostState,
    mut req: HostCallRequest,
    payload: &[u8],
) -> (HostCallResponse, &'static [u8]) {
    if !payload.is_empty() {
        req.req_gpa = payload.as_ptr() as u64;
        req.req_len = payload.len() as u32;
    }
    (state.callbacks.host_call)(&req)
}

fn is_nvme_fd(state: &UnikernelHostState, fd: i32) -> bool {
    matches!(
        usize::try_from(fd).ok().and_then(|i| state.wasi.fds.get(i)).and_then(|o| o.as_ref()),
        Some(OpenFd::NvmeFile { .. } | OpenFd::NvmeDir { .. })
    )
}

fn set_nvme_cursor(caller: &mut Caller<'_, UnikernelHostState>, fd: i32, pos: u64) {
    if let Some(Some(OpenFd::NvmeFile { cursor, .. })) = caller.data_mut().wasi.fds.get_mut(fd as usize) {
        *cursor = pos;
    }
}

fn nvme_file_size(state: &mut UnikernelHostState, handle: u32, raw: bool) -> core::result::Result<u64, i32> {
    if raw {
        return Ok(nvme_system(state).ok_or(EIO)?.capacity());
    }
    nvme_volume(state)?.handle_size(handle).map_err(nvme_errno)
}

// ---------------------------------------------------------------------------
// Core WASI Syscall Implementations
// ---------------------------------------------------------------------------

fn wasi_fd_write_impl(
    mut caller: Caller<'_, UnikernelHostState>,
    fd: i32,
    iovs: i32,
    count: i32,
    written_ptr: i32,
    pwrite_offset: Option<u64>,
) -> Result<i32> {
    let Some(mem) = get_memory(&mut caller) else {
        return Ok(EFAULT);
    };
    let specs = match read_iovs_list(&caller, mem, iovs, count) {
        Ok(s) => s,
        Err(e) => return Ok(e),
    };
    WasiState::ensure_preopens(caller.data_mut());
    let entry = match usize::try_from(fd)
        .ok()
        .and_then(|i| caller.data().wasi.fds.get(i))
        .and_then(|o| o.clone())
    {
        Some(e) => e,
        None => return Ok(EBADF),
    };

    match entry {
        OpenFd::Stdio(1) | OpenFd::Stdio(2) => {
            if pwrite_offset.is_some() {
                return Ok(ESPIPE);
            }
            let write_fn = caller.data().callbacks.write_console;
            let data = mem.data(&caller);
            let mut total = 0usize;
            for (ptr, len) in specs {
                if len > 0 {
                    write_fn(&data[ptr..ptr + len]);
                }
                total += len;
            }
            let _ = write_u32(&mut caller, mem, written_ptr, total as u32);
            Ok(ESUCCESS)
        }
        OpenFd::Stdio(_) => Ok(EBADF),
        OpenFd::TmpPreopen { .. }
        | OpenFd::TmpDir { .. }
        | OpenFd::HostPreopen { .. }
        | OpenFd::NvmeDir { .. } => Ok(EISDIR),
        OpenFd::NvmeFile {
            handle,
            cursor,
            fdflags,
            raw,
        } => {
            let now = caller.data_mut().now_ns().max(0) as u64;
            let append = pwrite_offset.is_none() && fdflags & FDFLAGS_APPEND != 0;
            let pos = pwrite_offset.unwrap_or(cursor);
            let (data, state) = mem.data_and_store_mut(&mut caller);
            match nvme_transfer(state, handle, raw, pos, append, data, &specs, true, now) {
                Ok((n, end)) => {
                    if pwrite_offset.is_none() {
                        set_nvme_cursor(&mut caller, fd, end);
                    }
                    let _ = write_u32(&mut caller, mem, written_ptr, n as u32);
                    Ok(ESUCCESS)
                }
                Err(e) => Ok(e),
            }
        }
        OpenFd::TmpFile {
            norm_path,
            mut cursor,
            fdflags,
        } => {
            let now = caller.data_mut().now_ns().max(0) as u64;
            let mut bytes = Vec::new();
            {
                let data = mem.data(&caller);
                for (ptr, len) in specs {
                    bytes.extend_from_slice(&data[ptr..ptr + len]);
                }
            }
            let target_off = if let Some(poff) = pwrite_offset {
                poff
            } else if (fdflags & FDFLAGS_APPEND) != 0 {
                match caller.data().wasi.tmpfs.get(&norm_path) {
                    Some(TmpNode {
                        kind: TmpKind::File(b),
                        ..
                    }) => b.len() as u64,
                    _ => cursor,
                }
            } else {
                cursor
            };
            match caller
                .data_mut()
                .wasi
                .tmpfs
                .write_at(&norm_path, target_off, &bytes, now)
            {
                Ok(n) => {
                    if pwrite_offset.is_none() {
                        cursor = target_off.saturating_add(n as u64);
                        if let Some(Some(OpenFd::TmpFile { cursor: c, .. })) =
                            caller.data_mut().wasi.fds.get_mut(fd as usize)
                        {
                            *c = cursor;
                        }
                    }
                    let _ = write_u32(&mut caller, mem, written_ptr, n as u32);
                    Ok(ESUCCESS)
                }
                Err(e) => Ok(e),
            }
        }
        OpenFd::HostHandle { host_fd, .. } => {
            let mut bytes = Vec::new();
            {
                let data = mem.data(&caller);
                for (ptr, len) in specs {
                    bytes.extend_from_slice(&data[ptr..ptr + len]);
                }
            }
            let mut total_written = 0usize;
            let mut cur_off = pwrite_offset;
            let mut pos = 0usize;
            while pos < bytes.len() || (bytes.is_empty() && pos == 0) {
                let end = (pos + MAX_HOST_IO_CHUNK).min(bytes.len());
                let chunk = &bytes[pos..end];
                let req = match cur_off {
                    Some(off) => HostCallRequest {
                        op: HOST_OP_WASI_PWRITE,
                        arg0: u64::from(host_fd),
                        arg1: off,
                        ..Default::default()
                    },
                    None => HostCallRequest {
                        op: HOST_OP_WASI_WRITE,
                        arg0: u64::from(host_fd),
                        ..Default::default()
                    },
                };
                let (resp, _) = host_call_with_bytes(caller.data(), req, chunk);
                if resp.status != 0 {
                    return Ok(resp.status);
                }
                let n = resp.out0 as usize;
                total_written += n;
                pos += n;
                if let Some(ref mut o) = cur_off {
                    *o += n as u64;
                }
                if chunk.is_empty() || n < chunk.len() {
                    break;
                }
            }
            let _ = write_u32(&mut caller, mem, written_ptr, total_written as u32);
            Ok(ESUCCESS)
        }
    }
}

fn wasi_fd_read_impl(
    mut caller: Caller<'_, UnikernelHostState>,
    fd: i32,
    iovs: i32,
    count: i32,
    nread_ptr: i32,
    pread_offset: Option<u64>,
) -> Result<i32> {
    let Some(mem) = get_memory(&mut caller) else {
        return Ok(EFAULT);
    };
    let specs = match read_iovs_list(&caller, mem, iovs, count) {
        Ok(s) => s,
        Err(e) => return Ok(e),
    };
    let total_want: usize = specs.iter().map(|&(_, l)| l).sum();
    WasiState::ensure_preopens(caller.data_mut());
    let entry = match usize::try_from(fd)
        .ok()
        .and_then(|i| caller.data().wasi.fds.get(i))
        .and_then(|o| o.clone())
    {
        Some(e) => e,
        None => return Ok(EBADF),
    };

    match entry {
        OpenFd::Stdio(0) => {
            if pread_offset.is_some() {
                return Ok(ESPIPE);
            }
            if total_want == 0 || (caller.data().host_cap_flags & HOST_CAP_WASI_FS) == 0 {
                let _ = write_u32(&mut caller, mem, nread_ptr, 0);
                return Ok(ESUCCESS);
            }
            let req = HostCallRequest {
                op: HOST_OP_WASI_STDIN_READ,
                arg0: total_want.min(MAX_HOST_IO_CHUNK) as u64,
                ..Default::default()
            };
            let (resp, payload) = (caller.data().callbacks.host_call)(&req);
            if resp.status < 0 {
                let _ = write_u32(&mut caller, mem, nread_ptr, 0);
                return Ok(ESUCCESS);
            }
            let mut copied = 0usize;
            for (ptr, len) in specs {
                let take = len.min(payload.len().saturating_sub(copied));
                if take == 0 {
                    break;
                }
                let _ = write_slice(&mut caller, mem, ptr as i32, &payload[copied..copied + take]);
                copied += take;
            }
            let _ = write_u32(&mut caller, mem, nread_ptr, copied as u32);
            Ok(ESUCCESS)
        }
        OpenFd::Stdio(_) => Ok(EBADF),
        OpenFd::TmpPreopen { .. }
        | OpenFd::TmpDir { .. }
        | OpenFd::HostPreopen { .. }
        | OpenFd::NvmeDir { .. } => Ok(EISDIR),
        OpenFd::NvmeFile {
            handle,
            cursor,
            raw,
            ..
        } => {
            let pos = pread_offset.unwrap_or(cursor);
            let (data, state) = mem.data_and_store_mut(&mut caller);
            match nvme_transfer(state, handle, raw, pos, false, data, &specs, false, 0) {
                Ok((n, end)) => {
                    if pread_offset.is_none() {
                        set_nvme_cursor(&mut caller, fd, end);
                    }
                    let _ = write_u32(&mut caller, mem, nread_ptr, n as u32);
                    Ok(ESUCCESS)
                }
                Err(e) => Ok(e),
            }
        }
        OpenFd::TmpFile {
            norm_path,
            mut cursor,
            ..
        } => {
            let start = pread_offset.unwrap_or(cursor) as usize;
            let bytes = match caller.data().wasi.tmpfs.get(&norm_path) {
                Some(TmpNode {
                    kind: TmpKind::File(b),
                    ..
                }) => {
                    if start >= b.len() {
                        Vec::new()
                    } else {
                        let end = start.saturating_add(total_want).min(b.len());
                        b[start..end].to_vec()
                    }
                }
                Some(_) => return Ok(EISDIR),
                None => return Ok(ENOENT),
            };
            let mut copied = 0usize;
            for (ptr, len) in specs {
                let take = len.min(bytes.len().saturating_sub(copied));
                if take == 0 {
                    break;
                }
                let _ = write_slice(&mut caller, mem, ptr as i32, &bytes[copied..copied + take]);
                copied += take;
            }
            if pread_offset.is_none() {
                cursor = (start + copied) as u64;
                if let Some(Some(OpenFd::TmpFile { cursor: c, .. })) =
                    caller.data_mut().wasi.fds.get_mut(fd as usize)
                {
                    *c = cursor;
                }
            }
            let _ = write_u32(&mut caller, mem, nread_ptr, copied as u32);
            Ok(ESUCCESS)
        }
        OpenFd::HostHandle { host_fd, .. } => {
            let want = total_want.min(MAX_HOST_IO_CHUNK);
            let req = match pread_offset {
                Some(off) => HostCallRequest {
                    op: HOST_OP_WASI_PREAD,
                    arg0: u64::from(host_fd),
                    arg1: want as u64,
                    arg2: off,
                    ..Default::default()
                },
                None => HostCallRequest {
                    op: HOST_OP_WASI_READ,
                    arg0: u64::from(host_fd),
                    arg1: want as u64,
                    ..Default::default()
                },
            };
            let (resp, payload) = (caller.data().callbacks.host_call)(&req);
            if resp.status != 0 {
                return Ok(resp.status);
            }
            let mut copied = 0usize;
            for (ptr, len) in specs {
                let take = len.min(payload.len().saturating_sub(copied));
                if take == 0 {
                    break;
                }
                let _ = write_slice(&mut caller, mem, ptr as i32, &payload[copied..copied + take]);
                copied += take;
            }
            let _ = write_u32(&mut caller, mem, nread_ptr, copied as u32);
            Ok(ESUCCESS)
        }
    }
}

fn dir_base_info(
    state: &mut UnikernelHostState,
    fd: i32,
) -> core::result::Result<DirTarget, i32> {
    WasiState::ensure_preopens(state);
    let entry = usize::try_from(fd)
        .ok()
        .and_then(|i| state.wasi.fds.get(i))
        .and_then(|o| o.clone())
        .ok_or(EBADF)?;
    match entry {
        OpenFd::TmpPreopen { .. } => Ok(DirTarget::Tmp(String::new())),
        OpenFd::TmpDir { norm_path } => Ok(DirTarget::Tmp(norm_path)),
        OpenFd::HostPreopen { host_fd, .. } => Ok(DirTarget::Host(host_fd)),
        OpenFd::NvmeDir { path, dev, .. } => Ok(DirTarget::Nvme { path, dev }),
        OpenFd::HostHandle {
            host_fd,
            filetype: FILETYPE_DIRECTORY,
            ..
        } => Ok(DirTarget::Host(host_fd)),
        _ => Err(ENOTDIR),
    }
}

enum DirTarget {
    Tmp(String),
    Host(u32),
    Nvme { path: String, dev: bool },
}

// ---------------------------------------------------------------------------
// Shared-Trampoline Registration Helpers (minimizes Ring-0 ELF `.text` size!)
// ---------------------------------------------------------------------------

macro_rules! def_wrap {
    ($name:ident, ($($arg:ty),*) -> $ret:ty) => {
        #[inline(never)]
        fn $name(
            linker: &mut Linker<UnikernelHostState>,
            m: &str,
            n: &str,
            f: fn(Caller<'_, UnikernelHostState>, $($arg),*) -> $ret,
        ) -> Result<()> {
            linker.func_wrap(m, n, f)?;
            Ok(())
        }
    };
}

def_wrap!(wrap_0_i32, () -> i32);
def_wrap!(wrap_0_i64, () -> i64);
def_wrap!(wrap_1_i32, (i32) -> i32);
def_wrap!(wrap_1_res_unit, (i32) -> Result<()>);
def_wrap!(wrap_2_i32, (i32, i32) -> i32);
def_wrap!(wrap_2_res_i32, (i32, i32) -> Result<i32>);
def_wrap!(wrap_3_res_i32, (i32, i32, i32) -> Result<i32>);
def_wrap!(wrap_4_res_i32, (i32, i32, i32, i32) -> Result<i32>);
def_wrap!(wrap_5_res_i32, (i32, i32, i32, i32, i32) -> Result<i32>);
def_wrap!(wrap_6_res_i32, (i32, i32, i32, i32, i32, i32) -> Result<i32>);
def_wrap!(wrap_i32_i64_i32_res_i32, (i32, i64, i32) -> Result<i32>);
def_wrap!(wrap_i32_i64_i64_i32_i32, (i32, i64, i64, i32) -> i32);

// ---------------------------------------------------------------------------
// Demand-Linked WASI Preview 1 + WASI 0.2 Core Registration
// ---------------------------------------------------------------------------

pub fn link_wasi(
    linker: &mut Linker<UnikernelHostState>,
    wanted: &mut impl FnMut(&str, &str) -> bool,
) -> Result<()> {
    const W: &str = "wasi_snapshot_preview1";

    // --- Clocks (0 VMEXITs!) ---
    if wanted(W, "clock_res_get") {
        wrap_2_res_i32(linker, W, "clock_res_get", |mut caller, clock_id, out_ptr| {
            let Some(mem) = get_memory(&mut caller) else {
                return Ok(EFAULT);
            };
            if !matches!(clock_id, 0..=3) {
                return Ok(EINVAL);
            }
            if write_u64(&mut caller, mem, out_ptr, 1).is_err() {
                return Ok(EFAULT);
            }
            Ok(ESUCCESS)
        })?;
    }

    if wanted(W, "clock_time_get") {
        wrap_i32_i64_i32_res_i32(
            linker,
            W,
            "clock_time_get",
            |mut caller, clock_id, _precision, out_ptr| {
                let Some(mem) = get_memory(&mut caller) else {
                    return Ok(EFAULT);
                };
                let ns = match clock_id {
                    0 => caller.data_mut().now_ns().max(0) as u64,
                    1..=3 => caller.data_mut().monotonic_ns(),
                    _ => return Ok(EINVAL),
                };
                if write_u64(&mut caller, mem, out_ptr, ns).is_err() {
                    return Ok(EFAULT);
                }
                Ok(ESUCCESS)
            },
        )?;
    }

    // --- Random (0 VMEXITs! xoshiro256** seeded per clone/fork) ---
    if wanted(W, "random_get") {
        wrap_2_res_i32(linker, W, "random_get", |mut caller, buf_ptr, buf_len| {
            let Some(mem) = get_memory(&mut caller) else {
                return Ok(EFAULT);
            };
            let Ok(start) = usize::try_from(buf_ptr) else {
                return Ok(EFAULT);
            };
            let Ok(len) = usize::try_from(buf_len) else {
                return Ok(EINVAL);
            };
            let Some(end) = start.checked_add(len) else {
                return Ok(EFAULT);
            };
            if end > mem.data_size(&caller) {
                return Ok(EFAULT);
            }
            let mut tmp = vec![0u8; len];
            caller.data_mut().fill_random_bytes(&mut tmp);
            let _ = mem.write(&mut caller, start, &tmp);
            Ok(ESUCCESS)
        })?;
    }

    // --- Args & Environ (lazily fetched once per resume_generation -> 0 VMEXITs thereafter) ---
    if wanted(W, "args_sizes_get") {
        wrap_2_res_i32(linker, W, "args_sizes_get", |mut caller, argc_ptr, buf_size_ptr| {
            let Some(mem) = get_memory(&mut caller) else {
                return Ok(EFAULT);
            };
            let args = WasiState::ensure_args(caller.data_mut());
            let count = args.len() as u32;
            let buf_size: u32 = args.iter().map(|a| (a.len() + 1) as u32).sum();
            if write_u32(&mut caller, mem, argc_ptr, count).is_err()
                || write_u32(&mut caller, mem, buf_size_ptr, buf_size).is_err()
            {
                return Ok(EFAULT);
            }
            Ok(ESUCCESS)
        })?;
    }

    if wanted(W, "args_get") {
        wrap_2_res_i32(linker, W, "args_get", |mut caller, argv_ptr, argv_buf_ptr| {
            let Some(mem) = get_memory(&mut caller) else {
                return Ok(EFAULT);
            };
            let args = WasiState::ensure_args(caller.data_mut()).to_vec();
            let mut cur_ptr = argv_ptr;
            let mut cur_buf = argv_buf_ptr;
            for arg in &args {
                if write_u32(&mut caller, mem, cur_ptr, cur_buf as u32).is_err() {
                    return Ok(EFAULT);
                }
                cur_ptr += 4;
                if write_slice(&mut caller, mem, cur_buf, arg).is_err()
                    || write_slice(&mut caller, mem, cur_buf + arg.len() as i32, &[0]).is_err()
                {
                    return Ok(EFAULT);
                }
                cur_buf += (arg.len() + 1) as i32;
            }
            Ok(ESUCCESS)
        })?;
    }

    if wanted(W, "environ_sizes_get") {
        wrap_2_res_i32(
            linker,
            W,
            "environ_sizes_get",
            |mut caller, count_ptr, buf_size_ptr| {
                let Some(mem) = get_memory(&mut caller) else {
                    return Ok(EFAULT);
                };
                let env = WasiState::ensure_environ(caller.data_mut());
                let count = env.len() as u32;
                let buf_size: u32 = env.iter().map(|e| (e.len() + 1) as u32).sum();
                if write_u32(&mut caller, mem, count_ptr, count).is_err()
                    || write_u32(&mut caller, mem, buf_size_ptr, buf_size).is_err()
                {
                    return Ok(EFAULT);
                }
                Ok(ESUCCESS)
            },
        )?;
    }

    if wanted(W, "environ_get") {
        wrap_2_res_i32(linker, W, "environ_get", |mut caller, env_ptr, env_buf_ptr| {
            let Some(mem) = get_memory(&mut caller) else {
                return Ok(EFAULT);
            };
            let env = WasiState::ensure_environ(caller.data_mut()).to_vec();
            let mut cur_ptr = env_ptr;
            let mut cur_buf = env_buf_ptr;
            for entry in &env {
                if write_u32(&mut caller, mem, cur_ptr, cur_buf as u32).is_err() {
                    return Ok(EFAULT);
                }
                cur_ptr += 4;
                if write_slice(&mut caller, mem, cur_buf, entry).is_err()
                    || write_slice(&mut caller, mem, cur_buf + entry.len() as i32, &[0]).is_err()
                {
                    return Ok(EFAULT);
                }
                cur_buf += (entry.len() + 1) as i32;
            }
            Ok(ESUCCESS)
        })?;
    }

    // --- Process & Scheduling ---
    if wanted(W, "proc_exit") {
        wrap_1_res_unit(linker, W, "proc_exit", |_caller, code| {
            Err(wasmtime::Error::new(WasiProcExit(code)))
        })?;
    }

    if wanted(W, "proc_raise") {
        wrap_1_i32(linker, W, "proc_raise", |_caller, _sig| ENOSYS)?;
    }

    if wanted(W, "sched_yield") {
        wrap_0_i32(linker, W, "sched_yield", |_caller| ESUCCESS)?;
    }

    if wanted(W, "poll_oneoff") {
        wrap_4_res_i32(
            linker,
            W,
            "poll_oneoff",
            |mut caller, in_ptr, out_ptr, nsubscriptions, nevents_ptr| {
                let Some(mem) = get_memory(&mut caller) else {
                    return Ok(EFAULT);
                };
                let Ok(nsub) = usize::try_from(nsubscriptions) else {
                    return Ok(EINVAL);
                };
                if nsub == 0 {
                    return Ok(EINVAL);
                }
                let subs = match read_bytes(&caller, mem, in_ptr, (nsub * 48) as i32, 48 * 256) {
                    Ok(b) => b,
                    Err(e) => return Ok(e),
                };
                let mut events = Vec::with_capacity(nsub * 32);
                for i in 0..nsub {
                    let s = &subs[i * 48..(i + 1) * 48];
                    let userdata = u64::from_le_bytes(s[0..8].try_into().unwrap());
                    let tag = s[8];
                    let mut ev = [0u8; 32];
                    ev[0..8].copy_from_slice(&userdata.to_le_bytes());
                    ev[10] = tag;
                    if tag == 0 {
                        let timeout = u64::from_le_bytes(s[24..32].try_into().unwrap());
                        let flags = u16::from_le_bytes(s[40..42].try_into().unwrap());
                        let now = caller.data_mut().monotonic_ns();
                        let target = if (flags & 1) != 0 {
                            timeout
                        } else {
                            now.saturating_add(timeout.min(50_000_000))
                        };
                        while caller.data_mut().monotonic_ns() < target {
                            core::hint::spin_loop();
                        }
                    } else {
                        ev[16..24].copy_from_slice(&1u64.to_le_bytes());
                    }
                    events.extend_from_slice(&ev);
                }
                if write_slice(&mut caller, mem, out_ptr, &events).is_err()
                    || write_u32(&mut caller, mem, nevents_ptr, nsub as u32).is_err()
                {
                    return Ok(EFAULT);
                }
                Ok(ESUCCESS)
            },
        )?;
    }

    // --- Preopens ---
    if wanted(W, "fd_prestat_get") {
        wrap_2_res_i32(linker, W, "fd_prestat_get", |mut caller, fd, buf_ptr| {
            let Some(mem) = get_memory(&mut caller) else {
                return Ok(EFAULT);
            };
            WasiState::ensure_preopens(caller.data_mut());
            let name_len = match usize::try_from(fd)
                .ok()
                .and_then(|i| caller.data().wasi.fds.get(i))
                .and_then(|o| o.as_ref())
            {
                Some(OpenFd::TmpPreopen { guest_path })
                | Some(OpenFd::HostPreopen { guest_path, .. }) => guest_path.len() as u32,
                Some(OpenFd::NvmeDir { preopen: true, dev, .. }) => if *dev { 4 } else { 5 },
                _ => return Ok(EBADF),
            };
            let mut buf = [0u8; 8];
            buf[0] = 0;
            buf[4..8].copy_from_slice(&name_len.to_le_bytes());
            if write_slice(&mut caller, mem, buf_ptr, &buf).is_err() {
                return Ok(EFAULT);
            }
            Ok(ESUCCESS)
        })?;
    }

    if wanted(W, "fd_prestat_dir_name") {
        wrap_3_res_i32(
            linker,
            W,
            "fd_prestat_dir_name",
            |mut caller, fd, path_ptr, path_len| {
                let Some(mem) = get_memory(&mut caller) else {
                    return Ok(EFAULT);
                };
                WasiState::ensure_preopens(caller.data_mut());
                let guest_path = match usize::try_from(fd)
                    .ok()
                    .and_then(|i| caller.data().wasi.fds.get(i))
                    .and_then(|o| o.as_ref())
                {
                    Some(OpenFd::TmpPreopen { guest_path })
                    | Some(OpenFd::HostPreopen { guest_path, .. }) => guest_path.clone(),
                    Some(OpenFd::NvmeDir { preopen: true, dev, .. }) => {
                        String::from(if *dev { "/dev" } else { "/nvme" })
                    }
                    _ => return Ok(EBADF),
                };
                let Ok(cap) = usize::try_from(path_len) else {
                    return Ok(EINVAL);
                };
                let bytes = guest_path.as_bytes();
                let take = bytes.len().min(cap);
                if write_slice(&mut caller, mem, path_ptr, &bytes[..take]).is_err() {
                    return Ok(EFAULT);
                }
                Ok(ESUCCESS)
            },
        )?;
    }

    // --- FD I/O & Metadata ---
    if wanted(W, "fd_write") {
        wrap_4_res_i32(linker, W, "fd_write", |caller, fd, iovs, count, written| {
            wasi_fd_write_impl(caller, fd, iovs, count, written, None)
        })?;
    }

    if wanted(W, "fd_pwrite") {
        linker.func_wrap(
            W,
            "fd_pwrite",
            |caller: Caller<'_, UnikernelHostState>,
             fd: i32,
             iovs: i32,
             count: i32,
             offset: i64,
             written: i32|
             -> Result<i32> {
                let Ok(off) = u64::try_from(offset) else {
                    return Ok(EINVAL);
                };
                wasi_fd_write_impl(caller, fd, iovs, count, written, Some(off))
            },
        )?;
    }

    if wanted(W, "fd_read") {
        wrap_4_res_i32(linker, W, "fd_read", |caller, fd, iovs, count, nread| {
            wasi_fd_read_impl(caller, fd, iovs, count, nread, None)
        })?;
    }

    if wanted(W, "fd_pread") {
        linker.func_wrap(
            W,
            "fd_pread",
            |caller: Caller<'_, UnikernelHostState>,
             fd: i32,
             iovs: i32,
             count: i32,
             offset: i64,
             nread: i32|
             -> Result<i32> {
                let Ok(off) = u64::try_from(offset) else {
                    return Ok(EINVAL);
                };
                wasi_fd_read_impl(caller, fd, iovs, count, nread, Some(off))
            },
        )?;
    }

    if wanted(W, "fd_close") {
        wrap_1_i32(linker, W, "fd_close", |mut caller, fd| {
            WasiState::ensure_preopens(caller.data_mut());
            let Ok(idx) = usize::try_from(fd) else {
                return EBADF;
            };
            if idx < 3 {
                return ESUCCESS;
            }
            let entry = caller
                .data_mut()
                .wasi
                .fds
                .get_mut(idx)
                .and_then(|s| s.take());
            match entry {
                None => EBADF,
                Some(OpenFd::HostHandle { host_fd, .. }) => {
                    let req = HostCallRequest {
                        op: HOST_OP_WASI_CLOSE,
                        arg0: u64::from(host_fd),
                        ..Default::default()
                    };
                    let _ = (caller.data().callbacks.host_call)(&req);
                    ESUCCESS
                }
                Some(e @ OpenFd::NvmeFile { .. }) => {
                    nvme_close(caller.data_mut(), &e);
                    ESUCCESS
                }
                Some(_) => ESUCCESS,
            }
        })?;
    }

    if wanted(W, "fd_seek") {
        linker.func_wrap(
            W,
            "fd_seek",
            |mut caller: Caller<'_, UnikernelHostState>,
             fd: i32,
             offset: i64,
             whence: i32,
             newoffset_ptr: i32|
             -> Result<i32> {
                let Some(mem) = get_memory(&mut caller) else {
                    return Ok(EFAULT);
                };
                WasiState::ensure_preopens(caller.data_mut());
                let entry = match usize::try_from(fd)
                    .ok()
                    .and_then(|i| caller.data().wasi.fds.get(i))
                    .and_then(|o| o.clone())
                {
                    Some(e) => e,
                    None => return Ok(EBADF),
                };
                match entry {
                    OpenFd::Stdio(_) => Ok(ESPIPE),
                    OpenFd::TmpFile {
                        norm_path, cursor, ..
                    } => {
                        let size = match caller.data().wasi.tmpfs.get(&norm_path) {
                            Some(TmpNode {
                                kind: TmpKind::File(b),
                                ..
                            }) => b.len() as i64,
                            _ => return Ok(ENOENT),
                        };
                        let base = match whence {
                            0 => 0i64,
                            1 => cursor as i64,
                            2 => size,
                            _ => return Ok(EINVAL),
                        };
                        let Some(new_pos) = base.checked_add(offset).filter(|&v| v >= 0) else {
                            return Ok(EINVAL);
                        };
                        if let Some(Some(OpenFd::TmpFile { cursor: c, .. })) =
                            caller.data_mut().wasi.fds.get_mut(fd as usize)
                        {
                            *c = new_pos as u64;
                        }
                        if write_u64(&mut caller, mem, newoffset_ptr, new_pos as u64).is_err() {
                            return Ok(EFAULT);
                        }
                        Ok(ESUCCESS)
                    }
                    OpenFd::NvmeFile {
                        handle, cursor, raw, ..
                    } => {
                        let base = match whence {
                            0 => 0i64,
                            1 => cursor as i64,
                            2 => match nvme_file_size(caller.data_mut(), handle, raw) {
                                Ok(sz) => sz as i64,
                                Err(e) => return Ok(e),
                            },
                            _ => return Ok(EINVAL),
                        };
                        let Some(new_pos) = base.checked_add(offset).filter(|&v| v >= 0) else {
                            return Ok(EINVAL);
                        };
                        set_nvme_cursor(&mut caller, fd, new_pos as u64);
                        if write_u64(&mut caller, mem, newoffset_ptr, new_pos as u64).is_err() {
                            return Ok(EFAULT);
                        }
                        Ok(ESUCCESS)
                    }
                    OpenFd::HostHandle { host_fd, .. } => {
                        let req = HostCallRequest {
                            op: HOST_OP_WASI_SEEK,
                            arg0: u64::from(host_fd),
                            arg1: offset as u64,
                            arg2: whence as u32 as u64,
                            ..Default::default()
                        };
                        let (resp, _) = (caller.data().callbacks.host_call)(&req);
                        if resp.status != 0 {
                            return Ok(resp.status);
                        }
                        if write_u64(&mut caller, mem, newoffset_ptr, resp.out0).is_err() {
                            return Ok(EFAULT);
                        }
                        Ok(ESUCCESS)
                    }
                    _ => Ok(EISDIR),
                }
            },
        )?;
    }

    if wanted(W, "fd_tell") {
        wrap_2_res_i32(linker, W, "fd_tell", |mut caller, fd, offset_ptr| {
            let Some(mem) = get_memory(&mut caller) else {
                return Ok(EFAULT);
            };
            WasiState::ensure_preopens(caller.data_mut());
            let entry = match usize::try_from(fd)
                .ok()
                .and_then(|i| caller.data().wasi.fds.get(i))
                .and_then(|o| o.clone())
            {
                Some(e) => e,
                None => return Ok(EBADF),
            };
            match entry {
                OpenFd::Stdio(_) => Ok(ESPIPE),
                OpenFd::TmpFile { cursor, .. } | OpenFd::NvmeFile { cursor, .. } => {
                    if write_u64(&mut caller, mem, offset_ptr, cursor).is_err() {
                        return Ok(EFAULT);
                    }
                    Ok(ESUCCESS)
                }
                OpenFd::HostHandle { host_fd, .. } => {
                    let req = HostCallRequest {
                        op: HOST_OP_WASI_TELL,
                        arg0: u64::from(host_fd),
                        ..Default::default()
                    };
                    let (resp, _) = (caller.data().callbacks.host_call)(&req);
                    if resp.status != 0 {
                        return Ok(resp.status);
                    }
                    if write_u64(&mut caller, mem, offset_ptr, resp.out0).is_err() {
                        return Ok(EFAULT);
                    }
                    Ok(ESUCCESS)
                }
                _ => Ok(EISDIR),
            }
        })?;
    }

    if wanted(W, "fd_fdstat_get") {
        wrap_2_res_i32(linker, W, "fd_fdstat_get", |mut caller, fd, buf_ptr| {
            let Some(mem) = get_memory(&mut caller) else {
                return Ok(EFAULT);
            };
            WasiState::ensure_preopens(caller.data_mut());
            let (filetype, fdflags) = match usize::try_from(fd)
                .ok()
                .and_then(|i| caller.data().wasi.fds.get(i))
                .and_then(|o| o.as_ref())
            {
                Some(OpenFd::Stdio(_)) => (FILETYPE_CHARACTER_DEVICE, 0u16),
                Some(OpenFd::TmpPreopen { .. })
                | Some(OpenFd::TmpDir { .. })
                | Some(OpenFd::HostPreopen { .. }) => (FILETYPE_DIRECTORY, 0u16),
                Some(OpenFd::TmpFile { fdflags, .. }) => (FILETYPE_REGULAR_FILE, *fdflags),
                Some(OpenFd::NvmeDir { .. }) => (FILETYPE_DIRECTORY, 0u16),
                Some(OpenFd::NvmeFile { fdflags, raw, .. }) => {
                    (if *raw { FILETYPE_BLOCK_DEVICE } else { FILETYPE_REGULAR_FILE }, *fdflags)
                }
                Some(OpenFd::HostHandle {
                    filetype, fdflags, ..
                }) => (*filetype, *fdflags),
                None => return Ok(EBADF),
            };
            let mut stat = [0u8; 24];
            stat[0] = filetype;
            stat[2..4].copy_from_slice(&fdflags.to_le_bytes());
            stat[8..16].copy_from_slice(&ALL_RIGHTS.to_le_bytes());
            stat[16..24].copy_from_slice(&ALL_RIGHTS.to_le_bytes());
            if write_slice(&mut caller, mem, buf_ptr, &stat).is_err() {
                return Ok(EFAULT);
            }
            Ok(ESUCCESS)
        })?;
    }

    if wanted(W, "fd_fdstat_set_flags") {
        wrap_2_i32(linker, W, "fd_fdstat_set_flags", |mut caller, fd, flags| {
            WasiState::ensure_preopens(caller.data_mut());
            let Ok(idx) = usize::try_from(fd) else {
                return EBADF;
            };
            let Some(Some(entry)) = caller.data_mut().wasi.fds.get_mut(idx) else {
                return EBADF;
            };
            match entry {
                OpenFd::TmpFile { fdflags, .. } | OpenFd::NvmeFile { fdflags, .. } => {
                    *fdflags = flags as u16;
                    ESUCCESS
                }
                OpenFd::HostHandle {
                    host_fd, fdflags, ..
                } => {
                    let hfd = *host_fd;
                    *fdflags = flags as u16;
                    let req = HostCallRequest {
                        op: HOST_OP_WASI_FD_FDSTAT_SET_FLAGS,
                        arg0: u64::from(hfd),
                        arg1: flags as u16 as u64,
                        ..Default::default()
                    };
                    (caller.data().callbacks.host_call)(&req).0.status
                }
                _ => ESUCCESS,
            }
        })?;
    }

    if wanted(W, "fd_fdstat_set_rights") {
        linker.func_wrap(
            W,
            "fd_fdstat_set_rights",
            |mut caller: Caller<'_, UnikernelHostState>,
             fd: i32,
             _base: i64,
             _inheriting: i64|
             -> i32 {
                WasiState::ensure_preopens(caller.data_mut());
                if usize::try_from(fd)
                    .ok()
                    .and_then(|i| caller.data().wasi.fds.get(i))
                    .and_then(|o| o.as_ref())
                    .is_some()
                {
                    ESUCCESS
                } else {
                    EBADF
                }
            },
        )?;
    }

    if wanted(W, "fd_filestat_get") {
        wrap_2_res_i32(linker, W, "fd_filestat_get", |mut caller, fd, buf_ptr| {
            let Some(mem) = get_memory(&mut caller) else {
                return Ok(EFAULT);
            };
            WasiState::ensure_preopens(caller.data_mut());
            let entry = match usize::try_from(fd)
                .ok()
                .and_then(|i| caller.data().wasi.fds.get(i))
                .and_then(|o| o.clone())
            {
                Some(e) => e,
                None => return Ok(EBADF),
            };
            let stat = match entry {
                OpenFd::Stdio(s) => {
                    let mut b = [0u8; 64];
                    b[8..16].copy_from_slice(&u64::from(s + 1).to_le_bytes());
                    b[16] = FILETYPE_CHARACTER_DEVICE;
                    b[24..32].copy_from_slice(&1u64.to_le_bytes());
                    b
                }
                OpenFd::TmpPreopen { .. } => {
                    let Some(node) = caller.data().wasi.tmpfs.get("") else {
                        return Ok(ENOENT);
                    };
                    TmpFs::encode_filestat(node)
                }
                OpenFd::TmpDir { norm_path } | OpenFd::TmpFile { norm_path, .. } => {
                    let Some(node) = caller.data().wasi.tmpfs.get(&norm_path) else {
                        return Ok(ENOENT);
                    };
                    TmpFs::encode_filestat(node)
                }
                e @ (OpenFd::NvmeDir { .. } | OpenFd::NvmeFile { .. }) => {
                    match nvme_fd_stat(caller.data_mut(), &e) {
                        Ok(b) => b,
                        Err(code) => return Ok(code),
                    }
                }
                OpenFd::HostPreopen { host_fd, .. } | OpenFd::HostHandle { host_fd, .. } => {
                    let req = HostCallRequest {
                        op: HOST_OP_WASI_FD_FILESTAT_GET,
                        arg0: u64::from(host_fd),
                        ..Default::default()
                    };
                    let (resp, payload) = (caller.data().callbacks.host_call)(&req);
                    if resp.status != 0 {
                        return Ok(resp.status);
                    }
                    if payload.len() < 64 {
                        return Ok(EIO);
                    }
                    let mut b = [0u8; 64];
                    b.copy_from_slice(&payload[..64]);
                    b
                }
            };
            if write_slice(&mut caller, mem, buf_ptr, &stat).is_err() {
                return Ok(EFAULT);
            }
            Ok(ESUCCESS)
        })?;
    }

    if wanted(W, "fd_filestat_set_size") {
        linker.func_wrap(
            W,
            "fd_filestat_set_size",
            |mut caller: Caller<'_, UnikernelHostState>, fd: i32, size: i64| -> i32 {
                let Ok(sz) = u64::try_from(size) else {
                    return EINVAL;
                };
                WasiState::ensure_preopens(caller.data_mut());
                let entry = match usize::try_from(fd)
                    .ok()
                    .and_then(|i| caller.data().wasi.fds.get(i))
                    .and_then(|o| o.clone())
                {
                    Some(e) => e,
                    None => return EBADF,
                };
                match entry {
                    OpenFd::TmpFile { norm_path, .. } => {
                        let now = caller.data_mut().now_ns().max(0) as u64;
                        match caller.data_mut().wasi.tmpfs.truncate(&norm_path, sz, now) {
                            Ok(()) => ESUCCESS,
                            Err(e) => e,
                        }
                    }
                    OpenFd::NvmeFile { handle, raw: false, .. } => {
                        let now = caller.data_mut().now_ns().max(0) as u64;
                        match nvme_volume(caller.data_mut()) {
                            Ok(fs) => match fs.set_len(handle, sz, now).and_then(|()| fs.writeback()) {
                                Ok(()) => ESUCCESS,
                                Err(e) => nvme_errno(e),
                            },
                            Err(e) => e,
                        }
                    }
                    OpenFd::HostHandle { host_fd, .. } => {
                        let req = HostCallRequest {
                            op: HOST_OP_WASI_FD_FILESTAT_SET_SIZE,
                            arg0: u64::from(host_fd),
                            arg1: sz,
                            ..Default::default()
                        };
                        (caller.data().callbacks.host_call)(&req).0.status
                    }
                    _ => EINVAL,
                }
            },
        )?;
    }

    if wanted(W, "fd_filestat_set_times") {
        wrap_i32_i64_i64_i32_i32(
            linker,
            W,
            "fd_filestat_set_times",
            |mut caller, fd, atim, mtim, fst_flags| {
                WasiState::ensure_preopens(caller.data_mut());
                let entry = match usize::try_from(fd)
                    .ok()
                    .and_then(|i| caller.data().wasi.fds.get(i))
                    .and_then(|o| o.clone())
                {
                    Some(e) => e,
                    None => return EBADF,
                };
                match entry {
                    OpenFd::TmpPreopen { .. } => ESUCCESS,
                    OpenFd::TmpDir { norm_path } | OpenFd::TmpFile { norm_path, .. } => {
                        let now = caller.data_mut().now_ns().max(0) as u64;
                        let f = fst_flags as u16;
                        if let Some(n) = caller.data_mut().wasi.tmpfs.get_mut(&norm_path) {
                            if (f & FSTFLAGS_ATIM_NOW) != 0 {
                                n.atim = now;
                            } else if (f & FSTFLAGS_ATIM) != 0 {
                                n.atim = atim as u64;
                            }
                            if (f & FSTFLAGS_MTIM_NOW) != 0 {
                                n.mtim = now;
                            } else if (f & FSTFLAGS_MTIM) != 0 {
                                n.mtim = mtim as u64;
                            }
                            ESUCCESS
                        } else {
                            ENOENT
                        }
                    }
                    OpenFd::HostPreopen { host_fd, .. } | OpenFd::HostHandle { host_fd, .. } => {
                        let req = HostCallRequest {
                            op: HOST_OP_WASI_FD_FILESTAT_SET_TIMES,
                            flags: fst_flags as u16 as u32,
                            arg0: u64::from(host_fd),
                            arg1: atim as u64,
                            arg2: mtim as u64,
                            ..Default::default()
                        };
                        (caller.data().callbacks.host_call)(&req).0.status
                    }
                    OpenFd::NvmeDir { .. } | OpenFd::NvmeFile { .. } => ESUCCESS,
                    OpenFd::Stdio(_) => EINVAL,
                }
            },
        )?;
    }

    if wanted(W, "fd_readdir") {
        linker.func_wrap(
            W,
            "fd_readdir",
            |mut caller: Caller<'_, UnikernelHostState>,
             fd: i32,
             buf_ptr: i32,
             buf_len: i32,
             cookie: i64,
             bufused_ptr: i32|
             -> Result<i32> {
                let Some(mem) = get_memory(&mut caller) else {
                    return Ok(EFAULT);
                };
                let Ok(cap) = usize::try_from(buf_len) else {
                    return Ok(EINVAL);
                };
                let Ok(start_cookie) = u64::try_from(cookie) else {
                    return Ok(EINVAL);
                };
                let target = match dir_base_info(caller.data_mut(), fd) {
                    Ok(t) => t,
                    Err(e) => return Ok(e),
                };
                match target {
                    DirTarget::Tmp(_) | DirTarget::Nvme { .. } => {
                        let listed = match &target {
                            DirTarget::Tmp(base) => caller.data().wasi.tmpfs.list_children(base),
                            DirTarget::Nvme { path, dev } => nvme_list(caller.data_mut(), *dev, path),
                            DirTarget::Host(_) => Err(EBADF),
                        };
                        let children = match listed {
                            Ok(c) => c,
                            Err(e) => return Ok(e),
                        };
                        let mut out = Vec::with_capacity(cap.min(4096));
                        for (idx, (name, ino, ty)) in children.iter().enumerate() {
                            let next_cookie = (idx + 1) as u64;
                            if (idx as u64) < start_cookie {
                                continue;
                            }
                            let nb = name.as_bytes();
                            let mut hdr = [0u8; 24];
                            hdr[0..8].copy_from_slice(&next_cookie.to_le_bytes());
                            hdr[8..16].copy_from_slice(&ino.to_le_bytes());
                            hdr[16..20].copy_from_slice(&(nb.len() as u32).to_le_bytes());
                            hdr[20] = *ty;
                            let rem = cap.saturating_sub(out.len());
                            if rem == 0 {
                                break;
                            }
                            let hdr_take = rem.min(24);
                            out.extend_from_slice(&hdr[..hdr_take]);
                            let rem2 = cap.saturating_sub(out.len());
                            let name_take = rem2.min(nb.len());
                            out.extend_from_slice(&nb[..name_take]);
                            if out.len() >= cap {
                                break;
                            }
                        }
                        if write_slice(&mut caller, mem, buf_ptr, &out).is_err()
                            || write_u32(&mut caller, mem, bufused_ptr, out.len() as u32).is_err()
                        {
                            return Ok(EFAULT);
                        }
                        Ok(ESUCCESS)
                    }
                    DirTarget::Host(host_fd) => {
                        let req = HostCallRequest {
                            op: HOST_OP_WASI_FD_READDIR,
                            arg0: u64::from(host_fd),
                            arg1: start_cookie,
                            arg2: cap.min(MAX_HOST_IO_CHUNK) as u64,
                            ..Default::default()
                        };
                        let (resp, payload) = (caller.data().callbacks.host_call)(&req);
                        if resp.status != 0 {
                            return Ok(resp.status);
                        }
                        let n = payload.len().min(cap);
                        if write_slice(&mut caller, mem, buf_ptr, &payload[..n]).is_err()
                            || write_u32(&mut caller, mem, bufused_ptr, n as u32).is_err()
                        {
                            return Ok(EFAULT);
                        }
                        Ok(ESUCCESS)
                    }
                }
            },
        )?;
    }

    if wanted(W, "fd_sync") {
        wrap_1_i32(linker, W, "fd_sync", |mut caller, fd| {
            WasiState::ensure_preopens(caller.data_mut());
            if is_nvme_fd(caller.data(), fd) {
                return nvme_sync(caller.data_mut());
            }
            match usize::try_from(fd)
                .ok()
                .and_then(|i| caller.data().wasi.fds.get(i))
                .and_then(|o| o.as_ref())
            {
                None => EBADF,
                Some(OpenFd::HostHandle { host_fd, .. }) => {
                    let req = HostCallRequest {
                        op: HOST_OP_WASI_FD_SYNC,
                        flags: 0,
                        arg0: u64::from(*host_fd),
                        ..Default::default()
                    };
                    (caller.data().callbacks.host_call)(&req).0.status
                }
                Some(_) => ESUCCESS,
            }
        })?;
    }

    if wanted(W, "fd_datasync") {
        wrap_1_i32(linker, W, "fd_datasync", |mut caller, fd| {
            WasiState::ensure_preopens(caller.data_mut());
            if is_nvme_fd(caller.data(), fd) {
                return nvme_sync(caller.data_mut());
            }
            match usize::try_from(fd)
                .ok()
                .and_then(|i| caller.data().wasi.fds.get(i))
                .and_then(|o| o.as_ref())
            {
                None => EBADF,
                Some(OpenFd::HostHandle { host_fd, .. }) => {
                    let req = HostCallRequest {
                        op: HOST_OP_WASI_FD_SYNC,
                        flags: 1,
                        arg0: u64::from(*host_fd),
                        ..Default::default()
                    };
                    (caller.data().callbacks.host_call)(&req).0.status
                }
                Some(_) => ESUCCESS,
            }
        })?;
    }

    if wanted(W, "fd_advise") {
        wrap_i32_i64_i64_i32_i32(linker, W, "fd_advise", |_c, _fd, _off, _len, _adv| ESUCCESS)?;
    }

    if wanted(W, "fd_allocate") {
        linker.func_wrap(
            W,
            "fd_allocate",
            |mut caller: Caller<'_, UnikernelHostState>, fd: i32, off: i64, len: i64| -> i32 {
                let (Ok(o), Ok(l)) = (u64::try_from(off), u64::try_from(len)) else {
                    return EINVAL;
                };
                WasiState::ensure_preopens(caller.data_mut());
                let entry = match usize::try_from(fd)
                    .ok()
                    .and_then(|i| caller.data().wasi.fds.get(i))
                    .and_then(|o| o.clone())
                {
                    Some(e) => e,
                    None => return EBADF,
                };
                match entry {
                    OpenFd::TmpFile { norm_path, .. } => {
                        let Some(end) = o.checked_add(l) else {
                            return EFBIG;
                        };
                        let cur = match caller.data().wasi.tmpfs.get(&norm_path) {
                            Some(TmpNode {
                                kind: TmpKind::File(b),
                                ..
                            }) => b.len() as u64,
                            _ => return EBADF,
                        };
                        if end > cur {
                            let now = caller.data_mut().now_ns().max(0) as u64;
                            match caller.data_mut().wasi.tmpfs.truncate(&norm_path, end, now) {
                                Ok(()) => ESUCCESS,
                                Err(e) => e,
                            }
                        } else {
                            ESUCCESS
                        }
                    }
                    OpenFd::NvmeFile { handle, raw: false, .. } => {
                        let Some(end) = o.checked_add(l) else {
                            return EFBIG;
                        };
                        let now = caller.data_mut().now_ns().max(0) as u64;
                        match nvme_volume(caller.data_mut()) {
                            Ok(fs) => {
                                let r = match fs.handle_size(handle) {
                                    Ok(cur) if end > cur => fs.set_len(handle, end, now).and_then(|()| fs.writeback()),
                                    Ok(_) => Ok(()),
                                    Err(e) => Err(e),
                                };
                                r.map_or_else(nvme_errno, |()| ESUCCESS)
                            }
                            Err(e) => e,
                        }
                    }
                    OpenFd::HostHandle { host_fd, .. } => {
                        let req = HostCallRequest {
                            op: HOST_OP_WASI_FD_ALLOCATE,
                            arg0: u64::from(host_fd),
                            arg1: o,
                            arg2: l,
                            ..Default::default()
                        };
                        (caller.data().callbacks.host_call)(&req).0.status
                    }
                    _ => EINVAL,
                }
            },
        )?;
    }

    if wanted(W, "fd_renumber") {
        wrap_2_i32(linker, W, "fd_renumber", |mut caller, from, to| {
            WasiState::ensure_preopens(caller.data_mut());
            let (Ok(f), Ok(t)) = (usize::try_from(from), usize::try_from(to)) else {
                return EBADF;
            };
            if f == t {
                return if caller.data().wasi.fds.get(f).and_then(|o| o.as_ref()).is_some() {
                    ESUCCESS
                } else {
                    EBADF
                };
            }
            if t >= MAX_OPEN_FDS {
                return EBADF;
            }
            let Some(src) = caller.data_mut().wasi.fds.get_mut(f).and_then(|s| s.take()) else {
                return EBADF;
            };
            if caller.data().wasi.fds.len() <= t {
                caller.data_mut().wasi.fds.resize(t + 1, None);
            }
            match caller.data_mut().wasi.fds[t].replace(src) {
                Some(OpenFd::HostHandle { host_fd, .. }) => {
                    let req = HostCallRequest {
                        op: HOST_OP_WASI_CLOSE,
                        arg0: u64::from(host_fd),
                        ..Default::default()
                    };
                    let _ = (caller.data().callbacks.host_call)(&req);
                }
                Some(e @ OpenFd::NvmeFile { .. }) => nvme_close(caller.data_mut(), &e),
                _ => {}
            }
            ESUCCESS
        })?;
    }

    // --- Path Operations ---
    if wanted(W, "path_open") {
        linker.func_wrap(
            W,
            "path_open",
            |mut caller: Caller<'_, UnikernelHostState>,
             dir_fd: i32,
             dirflags: i32,
             path_ptr: i32,
             path_len: i32,
             oflags: i32,
             rights_base: i64,
             _rights_inheriting: i64,
             fdflags: i32,
             opened_fd_ptr: i32|
             -> Result<i32> {
                let Some(mem) = get_memory(&mut caller) else {
                    return Ok(EFAULT);
                };
                let rel = match read_path(&caller, mem, path_ptr, path_len) {
                    Ok(p) => p,
                    Err(e) => return Ok(e),
                };
                let target = match dir_base_info(caller.data_mut(), dir_fd) {
                    Ok(t) => t,
                    Err(e) => return Ok(e),
                };
                match target {
                    DirTarget::Tmp(base) => {
                        let norm = match TmpFs::resolve_rel(&base, &rel) {
                            Ok(n) => n,
                            Err(e) => return Ok(e),
                        };
                        let now = caller.data_mut().now_ns().max(0) as u64;
                        let ft = match caller
                            .data_mut()
                            .wasi
                            .tmpfs
                            .open(&norm, oflags as u16, now)
                        {
                            Ok(ft) => ft,
                            Err(e) => return Ok(e),
                        };
                        let entry = if ft == FILETYPE_DIRECTORY {
                            OpenFd::TmpDir { norm_path: norm }
                        } else {
                            OpenFd::TmpFile {
                                norm_path: norm,
                                cursor: 0,
                                fdflags: fdflags as u16,
                            }
                        };
                        let new_fd = match caller.data_mut().wasi.alloc_fd(entry) {
                            Ok(fd) => fd,
                            Err(e) => return Ok(e),
                        };
                        if write_u32(&mut caller, mem, opened_fd_ptr, new_fd as u32).is_err() {
                            return Ok(EFAULT);
                        }
                        Ok(ESUCCESS)
                    }
                    DirTarget::Nvme { path, dev } => {
                        let now = caller.data_mut().now_ns().max(0) as u64;
                        let entry = match nvme_path_open(
                            caller.data_mut(),
                            &path,
                            dev,
                            &rel,
                            oflags as u16,
                            rights_base as u64,
                            fdflags as u16,
                            now,
                        ) {
                            Ok(e) => e,
                            Err(e) => return Ok(e),
                        };
                        let new_fd = match caller.data_mut().wasi.alloc_fd(entry.clone()) {
                            Ok(fd) => fd,
                            Err(e) => {
                                nvme_close(caller.data_mut(), &entry);
                                return Ok(e);
                            }
                        };
                        if write_u32(&mut caller, mem, opened_fd_ptr, new_fd as u32).is_err() {
                            return Ok(EFAULT);
                        }
                        Ok(ESUCCESS)
                    }
                    DirTarget::Host(host_dir_fd) => {
                        let packed_flags = u64::from(oflags as u16)
                            | (u64::from(fdflags as u16) << 16)
                            | (u64::from(dirflags as u32) << 32);
                        let req = HostCallRequest {
                            op: HOST_OP_WASI_OPEN,
                            arg0: u64::from(host_dir_fd),
                            arg1: packed_flags,
                            arg2: rights_base as u64,
                            ..Default::default()
                        };
                        let (resp, _) = host_call_with_bytes(caller.data(), req, rel.as_bytes());
                        if resp.status != 0 {
                            return Ok(resp.status);
                        }
                        let new_fd = match caller.data_mut().wasi.alloc_fd(OpenFd::HostHandle {
                            host_fd: resp.out0 as u32,
                            filetype: resp.out1 as u8,
                            fdflags: fdflags as u16,
                        }) {
                            Ok(fd) => fd,
                            Err(e) => {
                                let close_req = HostCallRequest {
                                    op: HOST_OP_WASI_CLOSE,
                                    arg0: resp.out0,
                                    ..Default::default()
                                };
                                let _ = (caller.data().callbacks.host_call)(&close_req);
                                return Ok(e);
                            }
                        };
                        if write_u32(&mut caller, mem, opened_fd_ptr, new_fd as u32).is_err() {
                            return Ok(EFAULT);
                        }
                        Ok(ESUCCESS)
                    }
                }
            },
        )?;
    }

    if wanted(W, "path_filestat_get") {
        wrap_5_res_i32(
            linker,
            W,
            "path_filestat_get",
            |mut caller, dir_fd, flags, path_ptr, path_len, buf_ptr| {
                let Some(mem) = get_memory(&mut caller) else {
                    return Ok(EFAULT);
                };
                let rel = match read_path(&caller, mem, path_ptr, path_len) {
                    Ok(p) => p,
                    Err(e) => return Ok(e),
                };
                let target = match dir_base_info(caller.data_mut(), dir_fd) {
                    Ok(t) => t,
                    Err(e) => return Ok(e),
                };
                let stat = match target {
                    DirTarget::Tmp(base) => {
                        let norm = match TmpFs::resolve_rel(&base, &rel) {
                            Ok(n) => n,
                            Err(e) => return Ok(e),
                        };
                        let Some(node) = caller.data().wasi.tmpfs.get(&norm) else {
                            return Ok(ENOENT);
                        };
                        TmpFs::encode_filestat(node)
                    }
                    DirTarget::Nvme { path, dev } => {
                        let stat = TmpFs::resolve_rel(&path, &rel)
                            .and_then(|norm| nvme_path_stat(caller.data_mut(), dev, &norm));
                        match stat {
                            Ok(b) => b,
                            Err(e) => return Ok(e),
                        }
                    }
                    DirTarget::Host(host_dir_fd) => {
                        let req = HostCallRequest {
                            op: HOST_OP_WASI_PATH_FILESTAT_GET,
                            arg0: u64::from(host_dir_fd),
                            arg1: flags as u32 as u64,
                            ..Default::default()
                        };
                        let (resp, payload) =
                            host_call_with_bytes(caller.data(), req, rel.as_bytes());
                        if resp.status != 0 {
                            return Ok(resp.status);
                        }
                        if payload.len() < 64 {
                            return Ok(EIO);
                        }
                        let mut b = [0u8; 64];
                        b.copy_from_slice(&payload[..64]);
                        b
                    }
                };
                if write_slice(&mut caller, mem, buf_ptr, &stat).is_err() {
                    return Ok(EFAULT);
                }
                Ok(ESUCCESS)
            },
        )?;
    }

    if wanted(W, "path_filestat_set_times") {
        linker.func_wrap(
            W,
            "path_filestat_set_times",
            |mut caller: Caller<'_, UnikernelHostState>,
             dir_fd: i32,
             flags: i32,
             path_ptr: i32,
             path_len: i32,
             atim: i64,
             mtim: i64,
             fst_flags: i32|
             -> Result<i32> {
                let Some(mem) = get_memory(&mut caller) else {
                    return Ok(EFAULT);
                };
                let rel = match read_path(&caller, mem, path_ptr, path_len) {
                    Ok(p) => p,
                    Err(e) => return Ok(e),
                };
                let target = match dir_base_info(caller.data_mut(), dir_fd) {
                    Ok(t) => t,
                    Err(e) => return Ok(e),
                };
                match target {
                    DirTarget::Tmp(base) => {
                        let norm = match TmpFs::resolve_rel(&base, &rel) {
                            Ok(n) => n,
                            Err(e) => return Ok(e),
                        };
                        let now = caller.data_mut().now_ns().max(0) as u64;
                        let f = fst_flags as u16;
                        if let Some(n) = caller.data_mut().wasi.tmpfs.get_mut(&norm) {
                            if (f & FSTFLAGS_ATIM_NOW) != 0 {
                                n.atim = now;
                            } else if (f & FSTFLAGS_ATIM) != 0 {
                                n.atim = atim as u64;
                            }
                            if (f & FSTFLAGS_MTIM_NOW) != 0 {
                                n.mtim = now;
                            } else if (f & FSTFLAGS_MTIM) != 0 {
                                n.mtim = mtim as u64;
                            }
                            Ok(ESUCCESS)
                        } else {
                            Ok(ENOENT)
                        }
                    }
                    DirTarget::Nvme { path, dev } => Ok(TmpFs::resolve_rel(&path, &rel)
                        .and_then(|norm| nvme_path_stat(caller.data_mut(), dev, &norm))
                        .map_or_else(|e| e, |_| ESUCCESS)),
                    DirTarget::Host(host_dir_fd) => {
                        let req = HostCallRequest {
                            op: HOST_OP_WASI_PATH_FILESTAT_SET_TIMES,
                            flags: (flags as u16 as u32) | ((fst_flags as u16 as u32) << 16),
                            arg0: u64::from(host_dir_fd),
                            arg1: atim as u64,
                            arg2: mtim as u64,
                            ..Default::default()
                        };
                        Ok(host_call_with_bytes(caller.data(), req, rel.as_bytes()).0.status)
                    }
                }
            },
        )?;
    }

    if wanted(W, "path_create_directory") {
        wrap_3_res_i32(
            linker,
            W,
            "path_create_directory",
            |mut caller, dir_fd, path_ptr, path_len| {
                let Some(mem) = get_memory(&mut caller) else {
                    return Ok(EFAULT);
                };
                let rel = match read_path(&caller, mem, path_ptr, path_len) {
                    Ok(p) => p,
                    Err(e) => return Ok(e),
                };
                match dir_base_info(caller.data_mut(), dir_fd) {
                    Err(e) => Ok(e),
                    Ok(DirTarget::Tmp(base)) => {
                        let norm = match TmpFs::resolve_rel(&base, &rel) {
                            Ok(n) => n,
                            Err(e) => return Ok(e),
                        };
                        let now = caller.data_mut().now_ns().max(0) as u64;
                        Ok(match caller.data_mut().wasi.tmpfs.mkdir(&norm, false, now) {
                            Ok(()) => ESUCCESS,
                            Err(e) => e,
                        })
                    }
                    Ok(DirTarget::Nvme { dev: true, .. }) => Ok(EPERM),
                    Ok(DirTarget::Nvme { path, .. }) => Ok(match TmpFs::resolve_rel(&path, &rel) {
                        Ok(norm) => nvme_mutate(caller.data_mut(), &norm, NvmeMutation::Mkdir { recursive: false })
                            .map_or_else(|e| e, |()| ESUCCESS),
                        Err(e) => e,
                    }),
                    Ok(DirTarget::Host(host_dir_fd)) => {
                        let req = HostCallRequest {
                            op: HOST_OP_WASI_PATH_CREATE_DIR,
                            arg0: u64::from(host_dir_fd),
                            ..Default::default()
                        };
                        Ok(host_call_with_bytes(caller.data(), req, rel.as_bytes()).0.status)
                    }
                }
            },
        )?;
    }

    if wanted(W, "path_remove_directory") {
        wrap_3_res_i32(
            linker,
            W,
            "path_remove_directory",
            |mut caller, dir_fd, path_ptr, path_len| {
                let Some(mem) = get_memory(&mut caller) else {
                    return Ok(EFAULT);
                };
                let rel = match read_path(&caller, mem, path_ptr, path_len) {
                    Ok(p) => p,
                    Err(e) => return Ok(e),
                };
                match dir_base_info(caller.data_mut(), dir_fd) {
                    Err(e) => Ok(e),
                    Ok(DirTarget::Tmp(base)) => {
                        let norm = match TmpFs::resolve_rel(&base, &rel) {
                            Ok(n) => n,
                            Err(e) => return Ok(e),
                        };
                        Ok(match caller.data_mut().wasi.tmpfs.rmdir(&norm) {
                            Ok(()) => ESUCCESS,
                            Err(e) => e,
                        })
                    }
                    Ok(DirTarget::Nvme { dev: true, .. }) => Ok(EPERM),
                    Ok(DirTarget::Nvme { path, .. }) => Ok(match TmpFs::resolve_rel(&path, &rel) {
                        Ok(norm) => nvme_mutate(caller.data_mut(), &norm, NvmeMutation::Rmdir)
                            .map_or_else(|e| e, |()| ESUCCESS),
                        Err(e) => e,
                    }),
                    Ok(DirTarget::Host(host_dir_fd)) => {
                        let req = HostCallRequest {
                            op: HOST_OP_WASI_PATH_REMOVE_DIR,
                            arg0: u64::from(host_dir_fd),
                            ..Default::default()
                        };
                        Ok(host_call_with_bytes(caller.data(), req, rel.as_bytes()).0.status)
                    }
                }
            },
        )?;
    }

    if wanted(W, "path_unlink_file") {
        wrap_3_res_i32(
            linker,
            W,
            "path_unlink_file",
            |mut caller, dir_fd, path_ptr, path_len| {
                let Some(mem) = get_memory(&mut caller) else {
                    return Ok(EFAULT);
                };
                let rel = match read_path(&caller, mem, path_ptr, path_len) {
                    Ok(p) => p,
                    Err(e) => return Ok(e),
                };
                match dir_base_info(caller.data_mut(), dir_fd) {
                    Err(e) => Ok(e),
                    Ok(DirTarget::Tmp(base)) => {
                        let norm = match TmpFs::resolve_rel(&base, &rel) {
                            Ok(n) => n,
                            Err(e) => return Ok(e),
                        };
                        Ok(match caller.data_mut().wasi.tmpfs.unlink(&norm) {
                            Ok(()) => ESUCCESS,
                            Err(e) => e,
                        })
                    }
                    Ok(DirTarget::Nvme { dev: true, .. }) => Ok(EPERM),
                    Ok(DirTarget::Nvme { path, .. }) => Ok(match TmpFs::resolve_rel(&path, &rel) {
                        Ok(norm) => nvme_mutate(caller.data_mut(), &norm, NvmeMutation::Unlink)
                            .map_or_else(|e| e, |()| ESUCCESS),
                        Err(e) => e,
                    }),
                    Ok(DirTarget::Host(host_dir_fd)) => {
                        let req = HostCallRequest {
                            op: HOST_OP_WASI_PATH_UNLINK,
                            arg0: u64::from(host_dir_fd),
                            ..Default::default()
                        };
                        Ok(host_call_with_bytes(caller.data(), req, rel.as_bytes()).0.status)
                    }
                }
            },
        )?;
    }

    if wanted(W, "path_rename") {
        wrap_6_res_i32(
            linker,
            W,
            "path_rename",
            |mut caller, old_fd, old_ptr, old_len, new_fd, new_ptr, new_len| {
                let Some(mem) = get_memory(&mut caller) else {
                    return Ok(EFAULT);
                };
                let old_rel = match read_path(&caller, mem, old_ptr, old_len) {
                    Ok(p) => p,
                    Err(e) => return Ok(e),
                };
                let new_rel = match read_path(&caller, mem, new_ptr, new_len) {
                    Ok(p) => p,
                    Err(e) => return Ok(e),
                };
                let t_old = match dir_base_info(caller.data_mut(), old_fd) {
                    Ok(t) => t,
                    Err(e) => return Ok(e),
                };
                let t_new = match dir_base_info(caller.data_mut(), new_fd) {
                    Ok(t) => t,
                    Err(e) => return Ok(e),
                };
                match (t_old, t_new) {
                    (DirTarget::Tmp(b1), DirTarget::Tmp(b2)) => {
                        let n1 = match TmpFs::resolve_rel(&b1, &old_rel) {
                            Ok(n) => n,
                            Err(e) => return Ok(e),
                        };
                        let n2 = match TmpFs::resolve_rel(&b2, &new_rel) {
                            Ok(n) => n,
                            Err(e) => return Ok(e),
                        };
                        Ok(match caller.data_mut().wasi.tmpfs.rename(&n1, &n2) {
                            Ok(()) => ESUCCESS,
                            Err(e) => e,
                        })
                    }
                    (DirTarget::Nvme { path: b1, dev: false }, DirTarget::Nvme { path: b2, dev: false }) => {
                        let n1 = match TmpFs::resolve_rel(&b1, &old_rel) {
                            Ok(n) => n,
                            Err(e) => return Ok(e),
                        };
                        let n2 = match TmpFs::resolve_rel(&b2, &new_rel) {
                            Ok(n) => n,
                            Err(e) => return Ok(e),
                        };
                        Ok(nvme_mutate(caller.data_mut(), &n1, NvmeMutation::Rename(&n2))
                            .map_or_else(|e| e, |()| ESUCCESS))
                    }
                    (DirTarget::Host(h1), DirTarget::Host(h2)) => {
                        let mut buf = Vec::with_capacity(4 + old_rel.len() + new_rel.len());
                        buf.extend_from_slice(&(old_rel.len() as u32).to_le_bytes());
                        buf.extend_from_slice(old_rel.as_bytes());
                        buf.extend_from_slice(new_rel.as_bytes());
                        let req = HostCallRequest {
                            op: HOST_OP_WASI_PATH_RENAME,
                            arg0: u64::from(h1),
                            arg1: u64::from(h2),
                            ..Default::default()
                        };
                        Ok(host_call_with_bytes(caller.data(), req, &buf).0.status)
                    }
                    _ => Ok(EXDEV),
                }
            },
        )?;
    }

    if wanted(W, "path_readlink") {
        wrap_6_res_i32(
            linker,
            W,
            "path_readlink",
            |mut caller, dir_fd, path_ptr, path_len, buf_ptr, buf_len, bufused_ptr| {
                let Some(mem) = get_memory(&mut caller) else {
                    return Ok(EFAULT);
                };
                let rel = match read_path(&caller, mem, path_ptr, path_len) {
                    Ok(p) => p,
                    Err(e) => return Ok(e),
                };
                let Ok(cap) = usize::try_from(buf_len) else {
                    return Ok(EINVAL);
                };
                match dir_base_info(caller.data_mut(), dir_fd) {
                    Err(e) => Ok(e),
                    Ok(DirTarget::Tmp(_) | DirTarget::Nvme { .. }) => Ok(EINVAL),
                    Ok(DirTarget::Host(host_dir_fd)) => {
                        let req = HostCallRequest {
                            op: HOST_OP_WASI_PATH_READLINK,
                            arg0: u64::from(host_dir_fd),
                            arg1: cap.min(MAX_PATH_LEN) as u64,
                            ..Default::default()
                        };
                        let (resp, payload) =
                            host_call_with_bytes(caller.data(), req, rel.as_bytes());
                        if resp.status != 0 {
                            return Ok(resp.status);
                        }
                        let n = payload.len().min(cap);
                        if write_slice(&mut caller, mem, buf_ptr, &payload[..n]).is_err()
                            || write_u32(&mut caller, mem, bufused_ptr, n as u32).is_err()
                        {
                            return Ok(EFAULT);
                        }
                        Ok(ESUCCESS)
                    }
                }
            },
        )?;
    }

    if wanted(W, "path_symlink") {
        wrap_5_res_i32(
            linker,
            W,
            "path_symlink",
            |mut caller, target_ptr, target_len, dir_fd, link_ptr, link_len| {
                let Some(mem) = get_memory(&mut caller) else {
                    return Ok(EFAULT);
                };
                let target_str = match read_path(&caller, mem, target_ptr, target_len) {
                    Ok(p) => p,
                    Err(e) => return Ok(e),
                };
                let link_str = match read_path(&caller, mem, link_ptr, link_len) {
                    Ok(p) => p,
                    Err(e) => return Ok(e),
                };
                match dir_base_info(caller.data_mut(), dir_fd) {
                    Err(e) => Ok(e),
                    Ok(DirTarget::Tmp(_) | DirTarget::Nvme { .. }) => Ok(ENOSYS),
                    Ok(DirTarget::Host(host_dir_fd)) => {
                        let mut buf = Vec::with_capacity(4 + target_str.len() + link_str.len());
                        buf.extend_from_slice(&(target_str.len() as u32).to_le_bytes());
                        buf.extend_from_slice(target_str.as_bytes());
                        buf.extend_from_slice(link_str.as_bytes());
                        let req = HostCallRequest {
                            op: HOST_OP_WASI_PATH_SYMLINK,
                            arg0: u64::from(host_dir_fd),
                            ..Default::default()
                        };
                        Ok(host_call_with_bytes(caller.data(), req, &buf).0.status)
                    }
                }
            },
        )?;
    }

    if wanted(W, "path_link") {
        linker.func_wrap(
            W,
            "path_link",
            |_: i32, _: i32, _: i32, _: i32, _: i32, _: i32, _: i32| -> i32 { ENOSYS },
        )?;
    }

    if wanted(W, "sock_accept") {
        wrap_3_res_i32(linker, W, "sock_accept", |_c, _, _, _| Ok(ENOSYS))?;
    }
    if wanted(W, "sock_recv") {
        wrap_6_res_i32(linker, W, "sock_recv", |_c, _, _, _, _, _, _| Ok(ENOSYS))?;
    }
    if wanted(W, "sock_send") {
        wrap_5_res_i32(linker, W, "sock_send", |_c, _, _, _, _, _| Ok(ENOSYS))?;
    }
    if wanted(W, "sock_shutdown") {
        wrap_2_i32(linker, W, "sock_shutdown", |_c, _, _| ENOSYS)?;
    }

    // -----------------------------------------------------------------------
    // WASI 0.2 Core Imports (`@0.2.1`)
    // -----------------------------------------------------------------------
    // Clock pollables live in a bounded table in `TimerState` (0 `VMEXIT`s to
    // subscribe / test). `poll` and `[method]pollable.block` park once per
    // earliest deadline via `timers::wait_ns` (host sleep or `HC_YIELD_ASYNC`;
    // `PAUSE` only on bare metal, for sub-50 µs residuals, or on old hosts).
    if wanted("wasi:io/poll@0.2.1", "poll") {
        linker.func_wrap(
            "wasi:io/poll@0.2.1",
            "poll",
            |mut caller: Caller<'_, UnikernelHostState>,
             in_ptr: i32,
             len: i32,
             out: i32|
             -> Result<()> {
                crate::timers::wasi_poll(&mut caller, in_ptr, len, out)
            },
        )?;
    }
    if wanted("wasi:io/poll@0.2.1", "[method]pollable.ready") {
        linker.func_wrap(
            "wasi:io/poll@0.2.1",
            "[method]pollable.ready",
            |mut caller: Caller<'_, UnikernelHostState>, handle: i32| -> i32 {
                let state = caller.data_mut();
                match state.timers.pollable_deadline(handle as u32) {
                    Some(d) => i32::from(crate::timers::pollable_now(state) >= d),
                    None => 1,
                }
            },
        )?;
    }
    if wanted("wasi:io/poll@0.2.1", "[method]pollable.block") {
        linker.func_wrap(
            "wasi:io/poll@0.2.1",
            "[method]pollable.block",
            |mut caller: Caller<'_, UnikernelHostState>, handle: i32| {
                let state = caller.data_mut();
                while let Some(d) = state.timers.pollable_deadline(handle as u32) {
                    let now = crate::timers::pollable_now(state);
                    if now >= d {
                        break;
                    }
                    crate::timers::wait_ns(state, d - now);
                }
            },
        )?;
    }
    if wanted("wasi:io/poll@0.2.1", "[resource-drop]pollable") {
        linker.func_wrap(
            "wasi:io/poll@0.2.1",
            "[resource-drop]pollable",
            |mut caller: Caller<'_, UnikernelHostState>, handle: i32| {
                caller.data_mut().timers.drop_pollable(handle as u32);
            },
        )?;
    }
    if wanted("wasi:clocks/monotonic-clock@0.2.1", "now") {
        wrap_0_i64(linker, "wasi:clocks/monotonic-clock@0.2.1", "now", |mut c| {
            c.data_mut().monotonic_ns() as i64
        })?;
    }
    if wanted("wasi:clocks/monotonic-clock@0.2.1", "resolution") {
        wrap_0_i64(linker, "wasi:clocks/monotonic-clock@0.2.1", "resolution", |_| 1)?;
    }
    if wanted("wasi:clocks/monotonic-clock@0.2.1", "subscribe-duration") {
        linker.func_wrap(
            "wasi:clocks/monotonic-clock@0.2.1",
            "subscribe-duration",
            |mut caller: Caller<'_, UnikernelHostState>, duration: i64| -> Result<i32> {
                let state = caller.data_mut();
                let deadline = crate::timers::pollable_now(state).saturating_add(duration.max(0) as u64);
                crate::timers::subscribe_pollable(state, deadline)
            },
        )?;
    }
    if wanted("wasi:clocks/monotonic-clock@0.2.1", "subscribe-instant") {
        linker.func_wrap(
            "wasi:clocks/monotonic-clock@0.2.1",
            "subscribe-instant",
            |mut caller: Caller<'_, UnikernelHostState>, instant: i64| -> Result<i32> {
                let state = caller.data_mut();
                // Monotonic instant -> wall-anchored deadline (continuous
                // across `L2` restores, unlike the monotonic origin).
                let mono = state.monotonic_ns();
                let now = crate::timers::pollable_now(state);
                let deadline = now.saturating_add((instant.max(0) as u64).saturating_sub(mono));
                crate::timers::subscribe_pollable(state, deadline)
            },
        )?;
    }
    if wanted("wasi:clocks/wall-clock@0.2.1", "now") {
        wrap_1_res_unit(linker, "wasi:clocks/wall-clock@0.2.1", "now", |mut caller, out_ptr| {
            let ns = caller.data_mut().now_ns().max(0) as u64;
            if let Some(mem) = get_memory(&mut caller) {
                let _ = write_u64(&mut caller, mem, out_ptr, ns / 1_000_000_000);
                let _ = write_u32(&mut caller, mem, out_ptr + 8, (ns % 1_000_000_000) as u32);
            }
            Ok(())
        })?;
    }
    if wanted("wasi:clocks/wall-clock@0.2.1", "resolution") {
        wrap_1_res_unit(
            linker,
            "wasi:clocks/wall-clock@0.2.1",
            "resolution",
            |mut caller, out_ptr| {
                if let Some(mem) = get_memory(&mut caller) {
                    let _ = write_u64(&mut caller, mem, out_ptr, 0);
                    let _ = write_u32(&mut caller, mem, out_ptr + 8, 1);
                }
                Ok(())
            },
        )?;
    }
    if wanted("wasi:random/random@0.2.1", "get-random-u64") {
        wrap_0_i64(linker, "wasi:random/random@0.2.1", "get-random-u64", |mut c| {
            c.data_mut().next_random_u64() as i64
        })?;
    }
    if wanted("wasi:random/random@0.2.1", "get-random-bytes") {
        linker.func_wrap(
            "wasi:random/random@0.2.1",
            "get-random-bytes",
            |mut caller: Caller<'_, UnikernelHostState>, len: i64, out_ptr: i32| -> Result<()> {
                if let Some(mem) = get_memory(&mut caller) {
                    let n = (len.max(0) as usize).min(65536);
                    let mut buf = vec![0u8; n];
                    caller.data_mut().fill_random_bytes(&mut buf);
                    let _ = write_slice(&mut caller, mem, out_ptr, &buf);
                }
                Ok(())
            },
        )?;
    }
    if wanted("wasi:cli/environment@0.2.1", "get-arguments") {
        wrap_1_res_unit(
            linker,
            "wasi:cli/environment@0.2.1",
            "get-arguments",
            |mut caller, out_ptr| {
                let _ = WasiState::ensure_args(caller.data_mut());
                if let Some(mem) = get_memory(&mut caller) {
                    let _ = write_u32(&mut caller, mem, out_ptr, 0);
                    let _ = write_u32(&mut caller, mem, out_ptr + 4, 0);
                }
                Ok(())
            },
        )?;
    }
    if wanted("wasi:cli/environment@0.2.1", "get-environment") {
        wrap_1_res_unit(
            linker,
            "wasi:cli/environment@0.2.1",
            "get-environment",
            |mut caller, out_ptr| {
                let _ = WasiState::ensure_environ(caller.data_mut());
                if let Some(mem) = get_memory(&mut caller) {
                    let _ = write_u32(&mut caller, mem, out_ptr, 0);
                    let _ = write_u32(&mut caller, mem, out_ptr + 4, 0);
                }
                Ok(())
            },
        )?;
    }
    if wanted("wasi:cli/environment@0.2.1", "initial-cwd") {
        wrap_1_res_unit(
            linker,
            "wasi:cli/environment@0.2.1",
            "initial-cwd",
            |mut caller, out_ptr| {
                if let Some(mem) = get_memory(&mut caller) {
                    let _ = write_u32(&mut caller, mem, out_ptr, 0);
                }
                Ok(())
            },
        )?;
    }
    if wanted("wasi:cli/exit@0.2.1", "exit") {
        wrap_1_res_unit(linker, "wasi:cli/exit@0.2.1", "exit", |_c, status| {
            Err(wasmtime::Error::new(WasiProcExit(if status == 0 { 0 } else { 1 })))
        })?;
    }

    Ok(())
}
