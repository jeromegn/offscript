//! Virtual TCP/TLS, DNS, and filesystem host hooks for `node:net`, `node:tls`,
//! `node:dns`, and `node:fs`.
//!
//! All capabilities are **deny-by-default** on `crate::embedding::Host`:
//! - TCP/TLS connections return `false` (`ECONNREFUSED`) unless the embedder
//!   implements `Host::start_tcp_connect` (and optional `start_tcp_upgrade_tls`,
//!   `tcp_write`, `tcp_end`, `tcp_destroy`) and delivers events between turns
//!   via `deliver_tcp_connected`, `deliver_tcp_tls_upgraded`,
//!   `deliver_tcp_data`, `deliver_tcp_eof`, and `deliver_tcp_error`.
//! - DNS lookups return `Err(("ENOTFOUND", ...))` unless `Host::dns_lookup` is
//!   implemented (literal IPv4/IPv6 addresses resolve in guest JS without host
//!   access).
//! - Virtual FS operations return `Err(FsError::eacces(...))` unless the
//!   embedder implements `Host::fs_*`.
//!
//! Imports under `offscript:node` (removed when `node_compat` is disabled):
//! - `io_bind(bytes)`: records the runtime's `$ArrayBufferBytes` GC array type.
//! - `tcp_start(meta, meta_off, meta_len, callback) -> f64`: starts a virtual
//!   TCP/TLS connection, returning a positive `TcpId` (`<= 2^53 - 1`) or `0.0`
//!   when refused (recording `code\nmessage` in `NodeState::last_error`).
//! - `tcp_ctl(op, id, data, off, len) -> i32`:
//!   - `op == 1`: `tcp_write` (1 ok, 0 error)
//!   - `op == 2`: `tcp_end` (1)
//!   - `op == 3`: `tcp_destroy` (removes root and calls `Host::tcp_destroy`, 1)
//!   - `op == 4`: `start_tcp_upgrade_tls` (`data` = UTF-8 server name; 1 ok, 0 denied)
//! - `fs_call(op, meta, meta_off, meta_len, data, data_off, data_len) -> anyref`:
//!   virtual FS (`op 1..=9`), DNS (`op 20`), and HTTP listener address, reply,
//!   close, ref state, streaming and upgrades (`op 30..=38`, `40..=44`), returning `$ArrayBufferBytes`,
//!   `i31(0)` on void success, or `i31(-1)` with `code\nmessage` in `last_error`.
#[cfg(any(feature = "http", offscript_compact))]
#[path = "http_server.rs"]
pub(crate) mod http_server;
use crate::embedding::{Host, RealmId};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use wasmtime::{
    AnyRef, ArrayRef, ArrayRefPre, AsContextMut, Caller, Instance, Linker, OwnedRooted, RootScope,
    Rooted, TypedFunc, I31,
};

/// Maximum concurrent virtual TCP sockets per Store.
pub(crate) const MAX_TCP_SOCKETS: usize = 1024;
/// Maximum UTF-8 metadata payload per host call.
const MAX_META_BYTES: usize = 64 << 10;
/// Maximum virtual filesystem path length (bytes).
const MAX_PATH_BYTES: usize = 4096;
/// Maximum file payload read/written in a single virtual FS call (64 MiB).
const MAX_IO_BYTES: usize = 64 << 20;
/// Maximum bytes delivered per `offscript.node.tcp_deliver` guest call.
const MAX_DELIVER_CHUNK: usize = 64 << 10;

/// Process-unique virtual TCP socket ticket (`1..2^53`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TcpId(u64);

impl TcpId {
    /// Numeric identifier (fits losslessly in a JavaScript `number`).
    pub fn raw(self) -> u64 {
        self.0
    }
}

/// Parameters of a guest-initiated virtual TCP/TLS connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TcpConnectRequest {
    pub host: String,
    pub port: u16,
    /// When `Some`, the guest requested a direct TLS connection (`node:tls`)
    /// with this SNI server name.
    pub tls_server_name: Option<String>,
}

/// One resolved IP address returned by `Host::dns_lookup`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DnsRecord {
    pub address: String,
    /// `4` for IPv4, `6` for IPv6.
    pub family: u8,
}

/// Error returned by `Host::fs_*` virtual filesystem hooks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsError {
    /// POSIX error code (e.g. `"EACCES"`, `"ENOENT"`, `"EEXIST"`, `"EISDIR"`).
    pub code: String,
    pub message: String,
}

impl FsError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
    pub fn eacces(path: &str) -> Self {
        Self::new("EACCES", format!("EACCES: permission denied, '{path}'"))
    }
    pub fn enoent(path: &str) -> Self {
        Self::new("ENOENT", format!("ENOENT: no such file or directory, '{path}'"))
    }
    pub fn eexist(path: &str) -> Self {
        Self::new("EEXIST", format!("EEXIST: file already exists, '{path}'"))
    }
    pub fn eisdir(path: &str) -> Self {
        Self::new("EISDIR", format!("EISDIR: illegal operation on a directory, '{path}'"))
    }
    pub fn enotdir(path: &str) -> Self {
        Self::new("ENOTDIR", format!("ENOTDIR: not a directory, '{path}'"))
    }
    pub fn einval(message: impl Into<String>) -> Self {
        Self::new("EINVAL", message)
    }
    pub fn enotsup(message: impl Into<String>) -> Self {
        Self::new("ENOTSUP", message)
    }
}

/// File or directory metadata returned by `Host::fs_stat`.
#[derive(Clone, Debug, PartialEq)]
pub struct FsMetadata {
    pub is_file: bool,
    pub is_directory: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub mode: u32,
    pub atime_ms: f64,
    pub mtime_ms: f64,
    pub ctime_ms: f64,
    pub birthtime_ms: f64,
}

impl Default for FsMetadata {
    fn default() -> Self {
        Self {
            is_file: true,
            is_directory: false,
            is_symlink: false,
            size: 0,
            mode: 0o100644,
            atime_ms: 0.0,
            mtime_ms: 0.0,
            ctime_ms: 0.0,
            birthtime_ms: 0.0,
        }
    }
}

/// One directory entry returned by `Host::fs_readdir`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsDirEntry {
    pub name: String,
    pub is_file: bool,
    pub is_directory: bool,
    pub is_symlink: bool,
}

// Guest delivery event tags for `offscript.node.tcp_deliver`.
const EV_CONNECTED: i32 = 1;
const EV_DATA: i32 = 2;
const EV_EOF: i32 = 3;
const EV_ERROR: i32 = 4;
const EV_TLS_UPGRADED: i32 = 5;
const EV_RETIRED: i32 = 6;

// `tcp_ctl` ops.
const TCP_OP_WRITE: i32 = 1;
const TCP_OP_END: i32 = 2;
const TCP_OP_DESTROY: i32 = 3;
const TCP_OP_UPGRADE_TLS: i32 = 4;

// `fs_call` ops.
const FS_OP_READ_FILE: i32 = 1;
const FS_OP_WRITE_FILE: i32 = 2;
const FS_OP_MKDIR: i32 = 3;
const FS_OP_READDIR: i32 = 4;
const FS_OP_STAT: i32 = 5;
const FS_OP_UNLINK: i32 = 6;
const FS_OP_RM: i32 = 7;
const FS_OP_RENAME: i32 = 8;
const FS_OP_REALPATH: i32 = 9;
const FS_OP_DNS_LOOKUP: i32 = 20;

type OptBytes = Option<Rooted<ArrayRef>>;
type OptAny = Option<Rooted<AnyRef>>;

enum DeliverFn {
    Any(TypedFunc<(Rooted<AnyRef>, i32, OptAny, OptAny), ()>),
    Bytes(TypedFunc<(Rooted<AnyRef>, i32, OptBytes, OptBytes), ()>),
}

struct TcpBridge {
    runtime: Instance,
    deliver: DeliverFn,
    bytes: Arc<ArrayRefPre>,
}

struct TcpEntry {
    bridge: Arc<TcpBridge>,
    callback: OwnedRooted<AnyRef>,
    realm: RealmId,
}

/// Per-Store state for virtual TCP/TLS, DNS, and FS (`NodeState::io`).
#[derive(Default)]
pub(crate) struct IoState {
    bytes: Option<Arc<ArrayRefPre>>,
    bridge: Option<Arc<TcpBridge>>,
    sockets: BTreeMap<TcpId, TcpEntry>,
    #[cfg(any(feature = "http", offscript_compact))]
    listeners: Option<Box<http_server::Servers>>,
}

impl IoState {
    pub(crate) fn diagnostic_roots(&self, label: &mut impl FnMut(&AnyRef, String)) {
        for (id, entry) in &self.sockets {
            label(
                &entry.callback,
                format!("node tcp socket {} callback (host realm ID {})", id.0, entry.realm),
            );
        }
    }
}

fn next_tcp_id() -> wasmtime::Result<TcpId> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    wasmtime::ensure!(id > 0 && id < (1u64 << 53), "virtual TCP ticket space exhausted");
    Ok(TcpId(id))
}

fn decode_tcp_id(raw: f64) -> Option<TcpId> {
    if !raw.is_finite() || raw < 1.0 || raw >= (1u64 << 53) as f64 || raw.fract() != 0.0 {
        return None;
    }
    Some(TcpId(raw as u64))
}

fn store_error<T: Host>(caller: &mut Caller<'_, T>, code: &str, message: &str) {
    caller
        .data_mut()
        .offscript_mut()
        .node_state_mut()
        .set_last_error(format!("{code}\n{message}"));
}

pub(crate) fn fail_i31<T: Host>(
    caller: &mut Caller<'_, T>,
    code: &str,
    message: &str,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    store_error(caller, code, message);
    Ok(Some(AnyRef::from_i31(&mut *caller, I31::wrapping_i32(-1))))
}

pub(crate) fn read_guest_bytes<T: Host>(
    caller: &mut Caller<'_, T>,
    storage: Option<Rooted<AnyRef>>,
    offset: i32,
    length: i32,
    max_len: usize,
) -> wasmtime::Result<Vec<u8>> {
    with_guest_bytes(caller, storage, offset, length, max_len, <[u8]>::to_vec)
}

// A synchronous decoder can borrow the checked range. Only data that has
// to outlive the borrow (e.g. a response body sent to Hyper) needs a copy.
fn with_guest_bytes<T: Host, R>(
    caller: &mut Caller<'_, T>,
    storage: Option<Rooted<AnyRef>>,
    offset: i32,
    length: i32,
    max_len: usize,
    read: impl FnOnce(&[u8]) -> R,
) -> wasmtime::Result<R> {
    if offset < 0 || length < 0 {
        wasmtime::bail!("Node.js I/O negative range");
    }
    let count = length as usize;
    wasmtime::ensure!(count <= max_len, "Node.js I/O buffer exceeds limit");
    if count == 0 {
        return Ok(read(&[]));
    }
    let Some(storage) = storage else {
        wasmtime::bail!("Node.js I/O missing storage");
    };
    let from = offset as u32;
    let end = from
        .checked_add(length as u32)
        .ok_or_else(|| wasmtime::format_err!("Node.js I/O range overflow"))?;
    caller.data_mut().runtime_charge(count)?;
    if let Some(array) = storage.as_array(&*caller)? {
        wasmtime::ensure!(end <= array.len(&*caller)?, "Node.js I/O array range");
        return array.with_i8_range(&mut *caller, from..end, read);
    }
    let record = storage
        .unwrap_struct(&*caller)
        .map_err(|_| wasmtime::format_err!("Node.js I/O invalid storage"))?;
    let address = record.field(&mut *caller, 0)?.unwrap_i32() as u32 as usize;
    let total = record.field(&mut *caller, 1)?.unwrap_i32() as u32;
    wasmtime::ensure!(end <= total, "Node.js I/O linear range");
    let memory = caller
        .get_cached_export(export_key!("memory"))
        .and_then(wasmtime::Extern::into_memory)
        .ok_or_else(|| wasmtime::format_err!("missing runtime memory"))?;
    let slice = memory
        .data(&*caller)
        .get(address..)
        .and_then(|data| data.get(from as usize..end as usize))
        .ok_or_else(|| wasmtime::format_err!("Node.js I/O linear bounds"))?;
    Ok(read(slice))
}

pub(crate) fn alloc_guest_bytes<T: Host>(
    caller: &mut Caller<'_, T>,
    data: &[u8],
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    if data.len() > MAX_IO_BYTES {
        return fail_i31(caller, "EFBIG", "EFBIG: I/O output exceeds maximum size");
    }
    caller.data_mut().runtime_charge(data.len())?;
    let allocator = caller
        .data_mut()
        .offscript_mut()
        .node_state_mut()
        .io
        .bytes
        .clone()
        .ok_or_else(|| wasmtime::format_err!("Node.js I/O allocator not bound"))?;
    let result = ArrayRef::new_from_i8_slice(&mut *caller, &allocator, data);
    Ok(Some(result?.into()))
}

fn tcp_bridge<T: Host>(caller: &mut Caller<'_, T>) -> wasmtime::Result<Arc<TcpBridge>> {
    let runtime = caller.offscript_instance();
    if let Some(bridge) = &caller.data_mut().offscript_mut().node_state_mut().io.bridge {
        if bridge.runtime == runtime {
            return Ok(bridge.clone());
        }
    }
    let func = runtime
        .get_cached_func(&mut *caller, export_key!("offscript.node.tcp_deliver"))
        .ok_or_else(|| wasmtime::format_err!("missing offscript.node.tcp_deliver export"))?;
    let (deliver, bytes) =
        if let Ok(typed) = func.typed::<(Rooted<AnyRef>, i32, OptAny, OptAny), ()>(&*caller) {
            let bytes = caller
                .data_mut()
                .offscript_mut()
                .node_state_mut()
                .io
                .bytes
                .clone()
                .ok_or_else(|| wasmtime::format_err!("Node.js I/O allocator not bound"))?;
            (DeliverFn::Any(typed), bytes)
        } else {
            let ty = func
                .ty(&*caller)
                .param(3)
                .and_then(|p| p.unwrap_ref().heap_type().as_concrete_array().cloned())
                .ok_or_else(|| {
                    wasmtime::format_err!("invalid offscript.node.tcp_deliver signature")
                })?;
            let bytes = Arc::new(ArrayRefPre::new(&mut *caller, ty));
            (DeliverFn::Bytes(func.typed(&*caller)?), bytes)
        };
    let bridge = Arc::new(TcpBridge {
        runtime,
        deliver,
        bytes,
    });
    caller.data_mut().offscript_mut().node_state_mut().io.bridge = Some(bridge.clone());
    Ok(bridge)
}

/// Normalize a virtual POSIX path cleanly: reject NUL bytes, empty paths, and
/// oversize paths; resolve `.` and `..` segments; collapse repeated slashes;
/// ensure a leading `/`.
pub(crate) fn normalize_virtual_path(raw: &str) -> Result<String, FsError> {
    if raw.is_empty() {
        return Err(FsError::enoent(""));
    }
    if raw.len() > MAX_PATH_BYTES {
        return Err(FsError::new("ENAMETOOLONG", "ENAMETOOLONG: path exceeds limit"));
    }
    if raw.as_bytes().contains(&0) {
        return Err(FsError::einval("EINVAL: path must not contain null bytes"));
    }
    let mut parts: Vec<&str> = Vec::new();
    for segment in raw.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            seg => parts.push(seg),
        }
    }
    if parts.is_empty() {
        Ok("/".to_owned())
    } else {
        let mut out = String::with_capacity(raw.len().min(MAX_PATH_BYTES) + 1);
        for part in parts {
            out.push('/');
            out.push_str(part);
        }
        Ok(out)
    }
}

pub(crate) fn current_realm<T: Host>(caller: &mut Caller<'_, T>) -> RealmId {
    let runtime = caller.offscript_instance();
    crate::embedding::current_realm_id(caller, runtime).unwrap_or(0)
}

fn io_bind<T: Host>(mut caller: Caller<'_, T>, bytes: Option<Rooted<AnyRef>>) -> wasmtime::Result<()> {
    caller.data_mut().runtime_charge(0)?;
    if caller.data_mut().offscript_mut().node_state_mut().io.bytes.is_some() {
        return Ok(());
    }
    let array = bytes
        .and_then(|value| value.as_array(&caller).ok().flatten())
        .ok_or_else(|| wasmtime::format_err!("Node.js I/O bind expects byte array"))?;
    let ty = array.ty(&caller)?;
    let allocator = Arc::new(ArrayRefPre::new(&mut caller, ty));
    caller.data_mut().offscript_mut().node_state_mut().io.bytes = Some(allocator);
    Ok(())
}

fn tcp_start<T: Host>(
    mut caller: Caller<'_, T>,
    meta: Option<Rooted<AnyRef>>,
    meta_off: i32,
    meta_len: i32,
    callback: Option<Rooted<AnyRef>>,
) -> wasmtime::Result<f64> {
    caller.data_mut().runtime_charge(0)?;
    let Some(callback) = callback else {
        store_error(&mut caller, "EINVAL", "TCP connect missing callback");
        return Ok(0.0);
    };
    let meta_bytes = read_guest_bytes(&mut caller, meta, meta_off, meta_len, MAX_META_BYTES)?;
    // Listening uses an object, distinct from the outbound connect tuple.
    if meta_bytes.first() == Some(&b'{') {
        #[cfg(any(feature = "http", offscript_compact))]
        return http_server::listen(&mut caller, &meta_bytes, callback);
        #[cfg(not(any(feature = "http", offscript_compact)))]
        return Ok(0.0);
    }
    let (host, port, tls_server_name): (String, u16, Option<String>) =
        match serde_json::from_slice(&meta_bytes) {
            Ok(parsed) => parsed,
            Err(_) => {
                store_error(&mut caller, "EINVAL", "Invalid TCP connect parameters");
                return Ok(0.0);
            }
        };
    if host.is_empty() || host.len() > 1024 || host.as_bytes().contains(&0) {
        store_error(&mut caller, "EINVAL", "Invalid TCP host");
        return Ok(0.0);
    }
    if let Some(ref sni) = tls_server_name {
        if sni.len() > 1024 || sni.as_bytes().contains(&0) {
            store_error(&mut caller, "EINVAL", "Invalid TLS servername");
            return Ok(0.0);
        }
    }
    if caller.data_mut().offscript_mut().node_state_mut().io.sockets.len() >= MAX_TCP_SOCKETS {
        store_error(&mut caller, "EMFILE", "Too many open virtual TCP sockets");
        return Ok(0.0);
    }
    let bridge = tcp_bridge(&mut caller)?;
    let realm = current_realm(&mut caller);
    let id = next_tcp_id()?;
    let owned_callback = callback.to_owned_rooted(&mut caller)?;
    let request = TcpConnectRequest {
        host: host.clone(),
        port,
        tls_server_name,
    };
    caller.data_mut().offscript_mut().node_state_mut().io.sockets.insert(
        id,
        TcpEntry {
            bridge,
            callback: owned_callback,
            realm,
        },
    );
    if !caller.data_mut().start_tcp_connect(realm, id, request) {
        caller.data_mut().offscript_mut().node_state_mut().io.sockets.remove(&id);
        store_error(
            &mut caller,
            "ECONNREFUSED",
            &format!("connect ECONNREFUSED {host}:{port}"),
        );
        return Ok(0.0);
    }
    Ok(id.0 as f64)
}

fn tcp_ctl<T: Host>(
    mut caller: Caller<'_, T>,
    op: i32,
    raw_id: f64,
    data: Option<Rooted<AnyRef>>,
    offset: i32,
    length: i32,
) -> wasmtime::Result<i32> {
    caller.data_mut().runtime_charge(0)?;
    let Some(id) = decode_tcp_id(raw_id) else {
        return Ok(0);
    };
    let realm = current_realm(&mut caller);
    let owns = caller
        .data_mut()
        .offscript_mut()
        .node_state_mut()
        .io
        .sockets
        .get(&id)
        .is_some_and(|e| e.realm == realm);
    if !owns {
        return Ok(0);
    }
    match op {
        TCP_OP_WRITE => {
            let bytes = read_guest_bytes(&mut caller, data, offset, length, MAX_IO_BYTES)?;
            let ok = caller.data_mut().tcp_write(realm, id, &bytes);
            if !ok {
                store_error(&mut caller, "EPIPE", "write EPIPE");
            }
            Ok(i32::from(ok))
        }
        TCP_OP_END => {
            caller.data_mut().tcp_end(realm, id);
            Ok(1)
        }
        TCP_OP_DESTROY => {
            caller.data_mut().offscript_mut().node_state_mut().io.sockets.remove(&id);
            caller.data_mut().tcp_destroy(realm, id);
            Ok(1)
        }
        TCP_OP_UPGRADE_TLS => {
            let bytes = read_guest_bytes(&mut caller, data, offset, length, 1024)?;
            let Ok(server_name) = std::str::from_utf8(&bytes) else {
                store_error(&mut caller, "EINVAL", "Invalid TLS servername");
                return Ok(0);
            };
            if server_name.as_bytes().contains(&0) {
                store_error(&mut caller, "EINVAL", "Invalid TLS servername");
                return Ok(0);
            }
            let ok = caller.data_mut().start_tcp_upgrade_tls(realm, id, server_name);
            if !ok {
                store_error(
                    &mut caller,
                    "ENOTSUP",
                    "TLS upgrade is not supported by this host",
                );
            }
            Ok(i32::from(ok))
        }
        _ => Ok(0),
    }
}

fn fs_call<T: Host>(
    mut caller: Caller<'_, T>,
    op: i32,
    meta: Option<Rooted<AnyRef>>,
    meta_off: i32,
    meta_len: i32,
    data: Option<Rooted<AnyRef>>,
    data_off: i32,
    data_len: i32,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    caller.data_mut().runtime_charge(0)?;
    // Registration-time escape analysis is optional. Standalone runners
    // need neither a parser nor source text to use the ordinary listener.
    if op == 47 {
        #[cfg(all(feature = "http", not(offscript_compact)))]
        if caller
            .data_mut()
            .offscript_mut()
            .node_state_mut()
            .io
            .listeners
            .is_some()
            && let Some(plan) =
                with_guest_bytes(&mut caller, meta, meta_off, meta_len, 4096, |bytes| {
                    std::str::from_utf8(bytes)
                        .ok()
                        .and_then(super::http_analysis::classify)
                })?
        {
            return Ok(Some(AnyRef::from_i31(
                &mut caller,
                I31::wrapping_i32(plan as i32),
            )));
        }
        return Ok(None);
    }
    if op >= 100 {
        return super::sqlite_host::dispatch(
            caller, op, meta, meta_off, meta_len, data, data_off, data_len,
        );
    }
    #[cfg(any(feature = "http", offscript_compact))]
    if op == 50 && meta.is_none() && meta_len == 0 && meta_off > 0 {
        return http_server::reply_stream_head(
            &mut caller,
            meta_off as u32,
            data,
            data_off,
            data_len,
        );
    }
    #[cfg(any(feature = "http", offscript_compact))]
    if matches!(op, 31 | 35 | 46 | 48) {
        return http_server::reply(
            &mut caller,
            op,
            (meta, meta_off, meta_len),
            data,
            data_off,
            data_len,
        );
    }
    #[cfg(any(feature = "http", offscript_compact))]
    if matches!(op, 34 | 36 | 37 | 38 | 39) && meta.is_none() && meta_len == 0 && meta_off > 0 {
        return http_server::control_rid(
            &mut caller,
            op,
            meta_off as u32,
            data,
            data_off,
            data_len,
        );
    }
    let meta_bytes = read_guest_bytes(&mut caller, meta, meta_off, meta_len, MAX_META_BYTES)?;
    #[cfg(any(feature = "http", offscript_compact))]
    if matches!(op, 30..=39 | 40..=45 | 49) {
        return http_server::control(&mut caller, op, &meta_bytes, data, data_off, data_len);
    }
    let realm = current_realm(&mut caller);
    match op {
        FS_OP_READ_FILE => {
            let Ok(raw_path) = std::str::from_utf8(&meta_bytes) else {
                return fail_i31(&mut caller, "EINVAL", "Invalid UTF-8 path");
            };
            let path = match normalize_virtual_path(raw_path) {
                Ok(p) => p,
                Err(e) => return fail_i31(&mut caller, &e.code, &e.message),
            };
            match caller.data_mut().fs_read_file(realm, &path) {
                Ok(bytes) => alloc_guest_bytes(&mut caller, &bytes),
                Err(e) => fail_i31(&mut caller, &e.code, &e.message),
            }
        }
        FS_OP_WRITE_FILE => {
            let (raw_path, append): (String, bool) = match serde_json::from_slice(&meta_bytes) {
                Ok(v) => v,
                Err(_) => return fail_i31(&mut caller, "EINVAL", "Invalid writeFile metadata"),
            };
            let path = match normalize_virtual_path(&raw_path) {
                Ok(p) => p,
                Err(e) => return fail_i31(&mut caller, &e.code, &e.message),
            };
            let payload = read_guest_bytes(&mut caller, data, data_off, data_len, MAX_IO_BYTES)?;
            match caller.data_mut().fs_write_file(realm, &path, &payload, append) {
                Ok(()) => Ok(Some(AnyRef::from_i31(&mut caller, I31::wrapping_i32(0)))),
                Err(e) => fail_i31(&mut caller, &e.code, &e.message),
            }
        }
        FS_OP_MKDIR => {
            let (raw_path, recursive): (String, bool) = match serde_json::from_slice(&meta_bytes) {
                Ok(v) => v,
                Err(_) => return fail_i31(&mut caller, "EINVAL", "Invalid mkdir metadata"),
            };
            let path = match normalize_virtual_path(&raw_path) {
                Ok(p) => p,
                Err(e) => return fail_i31(&mut caller, &e.code, &e.message),
            };
            match caller.data_mut().fs_mkdir(realm, &path, recursive) {
                Ok(()) => Ok(Some(AnyRef::from_i31(&mut caller, I31::wrapping_i32(0)))),
                Err(e) => fail_i31(&mut caller, &e.code, &e.message),
            }
        }
        FS_OP_READDIR => {
            let Ok(raw_path) = std::str::from_utf8(&meta_bytes) else {
                return fail_i31(&mut caller, "EINVAL", "Invalid UTF-8 path");
            };
            let path = match normalize_virtual_path(raw_path) {
                Ok(p) => p,
                Err(e) => return fail_i31(&mut caller, &e.code, &e.message),
            };
            match caller.data_mut().fs_readdir(realm, &path) {
                Ok(entries) => {
                    let encoded: Vec<(String, u8)> = entries
                        .into_iter()
                        .map(|e| {
                            let bits = u8::from(e.is_file)
                                | (u8::from(e.is_directory) << 1)
                                | (u8::from(e.is_symlink) << 2);
                            (e.name, bits)
                        })
                        .collect();
                    let json = serde_json::to_vec(&encoded)?;
                    alloc_guest_bytes(&mut caller, &json)
                }
                Err(e) => fail_i31(&mut caller, &e.code, &e.message),
            }
        }
        FS_OP_STAT => {
            let (raw_path, follow): (String, bool) = match serde_json::from_slice(&meta_bytes) {
                Ok(v) => v,
                Err(_) => return fail_i31(&mut caller, "EINVAL", "Invalid stat metadata"),
            };
            let path = match normalize_virtual_path(&raw_path) {
                Ok(p) => p,
                Err(e) => return fail_i31(&mut caller, &e.code, &e.message),
            };
            match caller.data_mut().fs_stat(realm, &path, follow) {
                Ok(m) => {
                    let json = serde_json::to_vec(&(
                        m.is_file,
                        m.is_directory,
                        m.is_symlink,
                        m.size,
                        m.mode,
                        m.atime_ms,
                        m.mtime_ms,
                        m.ctime_ms,
                        m.birthtime_ms,
                    ))?;
                    alloc_guest_bytes(&mut caller, &json)
                }
                Err(e) => fail_i31(&mut caller, &e.code, &e.message),
            }
        }
        FS_OP_UNLINK => {
            let Ok(raw_path) = std::str::from_utf8(&meta_bytes) else {
                return fail_i31(&mut caller, "EINVAL", "Invalid UTF-8 path");
            };
            let path = match normalize_virtual_path(raw_path) {
                Ok(p) => p,
                Err(e) => return fail_i31(&mut caller, &e.code, &e.message),
            };
            match caller.data_mut().fs_unlink(realm, &path) {
                Ok(()) => Ok(Some(AnyRef::from_i31(&mut caller, I31::wrapping_i32(0)))),
                Err(e) => fail_i31(&mut caller, &e.code, &e.message),
            }
        }
        FS_OP_RM => {
            let (raw_path, recursive, force): (String, bool, bool) =
                match serde_json::from_slice(&meta_bytes) {
                    Ok(v) => v,
                    Err(_) => return fail_i31(&mut caller, "EINVAL", "Invalid rm metadata"),
                };
            let path = match normalize_virtual_path(&raw_path) {
                Ok(p) => p,
                Err(e) => return fail_i31(&mut caller, &e.code, &e.message),
            };
            match caller.data_mut().fs_rm(realm, &path, recursive, force) {
                Ok(()) => Ok(Some(AnyRef::from_i31(&mut caller, I31::wrapping_i32(0)))),
                Err(e) => fail_i31(&mut caller, &e.code, &e.message),
            }
        }
        FS_OP_RENAME => {
            let (raw_from, raw_to): (String, String) = match serde_json::from_slice(&meta_bytes) {
                Ok(v) => v,
                Err(_) => return fail_i31(&mut caller, "EINVAL", "Invalid rename metadata"),
            };
            let from = match normalize_virtual_path(&raw_from) {
                Ok(p) => p,
                Err(e) => return fail_i31(&mut caller, &e.code, &e.message),
            };
            let to = match normalize_virtual_path(&raw_to) {
                Ok(p) => p,
                Err(e) => return fail_i31(&mut caller, &e.code, &e.message),
            };
            match caller.data_mut().fs_rename(realm, &from, &to) {
                Ok(()) => Ok(Some(AnyRef::from_i31(&mut caller, I31::wrapping_i32(0)))),
                Err(e) => fail_i31(&mut caller, &e.code, &e.message),
            }
        }
        FS_OP_REALPATH => {
            let Ok(raw_path) = std::str::from_utf8(&meta_bytes) else {
                return fail_i31(&mut caller, "EINVAL", "Invalid UTF-8 path");
            };
            let path = match normalize_virtual_path(raw_path) {
                Ok(p) => p,
                Err(e) => return fail_i31(&mut caller, &e.code, &e.message),
            };
            match caller.data_mut().fs_realpath(realm, &path) {
                Ok(resolved) => alloc_guest_bytes(&mut caller, resolved.as_bytes()),
                Err(e) => fail_i31(&mut caller, &e.code, &e.message),
            }
        }
        FS_OP_DNS_LOOKUP => {
            let (hostname, family): (String, u8) = match serde_json::from_slice(&meta_bytes) {
                Ok(v) => v,
                Err(_) => return fail_i31(&mut caller, "EINVAL", "Invalid dns lookup metadata"),
            };
            if hostname.is_empty() || hostname.len() > 1024 || hostname.as_bytes().contains(&0) {
                return fail_i31(&mut caller, "EINVAL", "Invalid hostname");
            }
            match caller.data_mut().dns_lookup(realm, &hostname, family) {
                Ok(records) => {
                    let encoded: Vec<(String, u8)> =
                        records.into_iter().map(|r| (r.address, r.family)).collect();
                    let json = serde_json::to_vec(&encoded)?;
                    alloc_guest_bytes(&mut caller, &json)
                }
                Err((code, msg)) => fail_i31(&mut caller, &code, &msg),
            }
        }
        _ => fail_i31(&mut caller, "EINVAL", "Unknown Node.js I/O operation"),
    }
}

fn deliver_event<T: Host>(
    store: &mut impl AsContextMut<Data = T>,
    id: TcpId,
    event: i32,
    meta: Option<&[u8]>,
    bytes: Option<&[u8]>,
    remove_before: bool,
) -> wasmtime::Result<bool> {
    let mut scope = RootScope::new(store);
    let mut s = scope.as_context_mut();
    let Some(node) = s.data_mut().offscript_mut().node_state_opt_mut() else {
        return Ok(false);
    };
    let Some(entry) = node.io.sockets.get(&id) else {
        return Ok(false);
    };
    let bridge = entry.bridge.clone();
    let realm = entry.realm;
    let callback = entry.callback.clone().to_rooted(&mut s);
    let mut allocate = |data: &[u8]| -> wasmtime::Result<Rooted<ArrayRef>> {
        wasmtime::ensure!(data.len() <= i32::MAX as usize, "TCP buffer too large");
        s.data_mut().runtime_charge(data.len())?;
        ArrayRef::new_from_i8_slice(&mut s, &bridge.bytes, data)
    };
    let meta_arr = meta.map(&mut allocate).transpose()?;
    let bytes_arr = bytes.map(&mut allocate).transpose()?;
    if remove_before {
        if let Some(node) = s.data_mut().offscript_mut().node_state_opt_mut() {
            node.io.sockets.remove(&id);
        }
    }
    let result = match &bridge.deliver {
        DeliverFn::Any(deliver) => deliver.call(
            &mut s,
            (
                callback,
                event,
                meta_arr.map(Into::into),
                bytes_arr.map(Into::into),
            ),
        ),
        DeliverFn::Bytes(deliver) => deliver.call(&mut s, (callback, event, meta_arr, bytes_arr)),
    };
    if let Err(err) = result {
        let removed = s
            .data_mut()
            .offscript_mut()
            .node_state_opt_mut()
            .and_then(|node| node.io.sockets.remove(&id));
        if removed.is_some() {
            s.data_mut().tcp_destroy(realm, id);
        }
        return Err(err);
    }
    Ok(true)
}

/// Notify the guest that a virtual TCP (or direct TLS) socket connected.
/// Call between turns, then drain microtasks. Returns `false` for unknown/closed tickets.
pub fn deliver_tcp_connected<T: Host>(
    store: &mut impl AsContextMut<Data = T>,
    id: TcpId,
    local: Option<(&str, u16)>,
    remote: Option<(&str, u16)>,
) -> wasmtime::Result<bool> {
    let meta = serde_json::to_vec(&(
        local.map(|(a, _)| a),
        local.map(|(_, p)| p),
        remote.map(|(a, _)| a),
        remote.map(|(_, p)| p),
    ))?;
    deliver_event(store, id, EV_CONNECTED, Some(&meta), None, false)
}

/// Notify the guest that a STARTTLS upgrade (`Host::start_tcp_upgrade_tls`) completed.
pub fn deliver_tcp_tls_upgraded<T: Host>(
    store: &mut impl AsContextMut<Data = T>,
    id: TcpId,
    alpn: Option<&str>,
) -> wasmtime::Result<bool> {
    let meta = serde_json::to_vec(&alpn)?;
    deliver_event(store, id, EV_TLS_UPGRADED, Some(&meta), None, false)
}

/// Deliver incoming bytes from a virtual TCP/TLS socket to the guest `Socket`.
/// Large slices are delivered in bounded 64 KiB chunks.
pub fn deliver_tcp_data<T: Host>(
    store: &mut impl AsContextMut<Data = T>,
    id: TcpId,
    data: &[u8],
) -> wasmtime::Result<bool> {
    if data.is_empty() {
        return Ok(store
            .as_context_mut()
            .data_mut()
            .offscript_mut()
            .node_state_opt_mut()
            .is_some_and(|n| n.io.sockets.contains_key(&id)));
    }
    for chunk in data.chunks(MAX_DELIVER_CHUNK) {
        if !deliver_event(store, id, EV_DATA, None, Some(chunk), false)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Deliver clean remote EOF (`FIN`) on a virtual TCP/TLS socket.
pub fn deliver_tcp_eof<T: Host>(
    store: &mut impl AsContextMut<Data = T>,
    id: TcpId,
) -> wasmtime::Result<bool> {
    deliver_event(store, id, EV_EOF, None, None, false)
}

/// Deliver an error on a virtual TCP/TLS socket and release its guest callback root.
pub fn deliver_tcp_error<T: Host>(
    store: &mut impl AsContextMut<Data = T>,
    id: TcpId,
    code: &str,
    message: &str,
) -> wasmtime::Result<bool> {
    let meta = serde_json::to_vec(&(code, message))?;
    deliver_event(store, id, EV_ERROR, Some(&meta), None, true)
}

/// Detach and notify all virtual TCP sockets owned by `realm`.
/// Always removes every socket belonging to `realm` and invokes
/// `Host::tcp_destroy` on each, even if guest delivery fails (e.g. out of fuel).
pub fn retire_tcp_sockets<T: Host>(
    store: &mut impl AsContextMut<Data = T>,
    realm: RealmId,
) -> wasmtime::Result<usize> {
    let ids: Vec<TcpId> = {
        let mut s = store.as_context_mut();
        let Some(node) = s.data_mut().offscript_mut().node_state_opt_mut() else {
            return Ok(0);
        };
        node.io
            .sockets
            .iter()
            .filter_map(|(&id, e)| (e.realm == realm).then_some(id))
            .collect()
    };
    let mut retired = 0usize;
    let mut first_err: Option<wasmtime::Error> = None;
    for id in ids {
        match deliver_event(store, id, EV_RETIRED, None, None, true) {
            Ok(true) => {
                store.as_context_mut().data_mut().tcp_destroy(realm, id);
                retired += 1;
            }
            Ok(false) => {}
            Err(err) => {
                // Ensure the root is dropped and the host socket is torn down
                // even when guest execution traps during retirement.
                let mut s = store.as_context_mut();
                if let Some(node) = s.data_mut().offscript_mut().node_state_opt_mut() {
                    node.io.sockets.remove(&id);
                }
                s.data_mut().tcp_destroy(realm, id);
                retired += 1;
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }
    }
    if let Some(err) = first_err {
        return Err(err);
    }
    Ok(retired)
}

/// Link `offscript:node` virtual I/O imports.
pub(crate) fn link<T: Host>(linker: &mut Linker<T>) -> wasmtime::Result<()> {
    linker.func_wrap("offscript:node", "io_bind", io_bind::<T>)?;
    linker.func_wrap("offscript:node", "tcp_start", tcp_start::<T>)?;
    linker.func_wrap("offscript:node", "tcp_ctl", tcp_ctl::<T>)?;
    linker.func_wrap("offscript:node", "fs_call", fs_call::<T>)?;
    Ok(())
}
