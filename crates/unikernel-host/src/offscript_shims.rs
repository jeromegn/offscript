//! `#![no_std]` Offscript app shims, `--node-compat` (`offscript:node`) host
//! bridge, and single-vCPU `SharedArrayBuffer` + `Atomics` for Ring-0 microVMs.
//!
//! - **`offscript:js`:** `script_source` (via `HOST_OP_SCRIPT_SOURCE`),
//!   `stack_capture`, `stack_format`, `tier0_profile_source`.
//! - **`offscript:node`:** `text`/`take` (`process.env`, `process.cwd()`,
//!   `process.argv`, `last_error`), 0-`VMEXIT` `RDTSC` `hrtime`, `write_std`,
//!   0-`VMEXIT` `zlib_crc32`, host-backed `zlib_*` + `crypto_*` over
//!   `HC_HOST_CALL`, and unified `/tmp` (0-`VMEXIT`) + `--dir` (`HC_HOST_CALL`)
//!   `fs_call`.
//! - **Single-vCPU `SharedArrayBuffer` & `Atomics`:** Pure `#![no_std]` Ring-0
//!   implementation of `offscript.shared.{alloc,host,memory,copy}` (0 `VMEXIT`s,
//!   0 `wasm_threads` requirement, L0-snapshot safe).

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt::Write as _;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use offscript_unikernel_abi::*;
use wasmtime::{
    AnyRef, ArrayRef, ArrayRefPre, ArrayType, Caller, Extern, ExternRef, FieldType, Func, FuncType,
    HeapType, I31, Instance, Linker, Mutability, RefType, Result, Rooted, StorageType, Store, Val,
    ValType, bail, ensure, format_err,
};

use crate::UnikernelHostState;
use crate::tz::HostCallFn;
use crate::{csprng, deflate, hw_crypto};
use crate::wasi::{TmpKind, WasiState};

const MAX_TEXT_BYTES: usize = 16 << 20;
const MAX_IO_BYTES: usize = 8 << 20;
const MAX_META_BYTES: usize = 64 << 10;
const WRITE_CHUNK: usize = 64 << 10;

// ---------------------------------------------------------------------------
// Minimal `#![no_std]` JSON helpers (zero `serde_json` bloat in Ring-0 ELF!)
// ---------------------------------------------------------------------------

fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn parse_json_str(bytes: &[u8], i: &mut usize) -> Option<String> {
    while *i < bytes.len() && bytes[*i].is_ascii_whitespace() {
        *i += 1;
    }
    if *i >= bytes.len() || bytes[*i] != b'"' {
        return None;
    }
    *i += 1;
    let mut out = String::new();
    while *i < bytes.len() {
        let b = bytes[*i];
        *i += 1;
        if b == b'"' {
            return Some(out);
        }
        if b == b'\\' {
            if *i >= bytes.len() {
                return None;
            }
            let esc = bytes[*i];
            *i += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'b' => out.push('\x08'),
                b'f' => out.push('\x0c'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'u' => {
                    if *i + 4 > bytes.len() {
                        return None;
                    }
                    let hex = core::str::from_utf8(&bytes[*i..*i + 4]).ok()?;
                    let code = u32::from_str_radix(hex, 16).ok()?;
                    *i += 4;
                    if let Some(c) = char::from_u32(code) {
                        out.push(c);
                    }
                }
                _ => return None,
            }
        } else if b < 0x80 {
            out.push(b as char);
        } else {
            // Copy valid UTF-8 sequence starting at `*i - 1`.
            let start = *i - 1;
            let rest = core::str::from_utf8(&bytes[start..]).ok()?;
            let ch = rest.chars().next()?;
            out.push(ch);
            *i = start + ch.len_utf8();
        }
    }
    None
}

fn skip_ws(bytes: &[u8], i: &mut usize) {
    while *i < bytes.len() && bytes[*i].is_ascii_whitespace() {
        *i += 1;
    }
}

fn expect_byte(bytes: &[u8], i: &mut usize, expected: u8) -> Option<()> {
    skip_ws(bytes, i);
    if *i < bytes.len() && bytes[*i] == expected {
        *i += 1;
        Some(())
    } else {
        None
    }
}

fn parse_json_bool(bytes: &[u8], i: &mut usize) -> Option<bool> {
    skip_ws(bytes, i);
    if bytes[*i..].starts_with(b"true") {
        *i += 4;
        Some(true)
    } else if bytes[*i..].starts_with(b"false") {
        *i += 5;
        Some(false)
    } else {
        None
    }
}

fn parse_json_str_bool(meta: &[u8]) -> Option<(String, bool)> {
    let mut i = 0;
    expect_byte(meta, &mut i, b'[')?;
    let s = parse_json_str(meta, &mut i)?;
    expect_byte(meta, &mut i, b',')?;
    let b = parse_json_bool(meta, &mut i)?;
    expect_byte(meta, &mut i, b']')?;
    Some((s, b))
}

fn parse_json_str_bool_bool(meta: &[u8]) -> Option<(String, bool, bool)> {
    let mut i = 0;
    expect_byte(meta, &mut i, b'[')?;
    let s = parse_json_str(meta, &mut i)?;
    expect_byte(meta, &mut i, b',')?;
    let b1 = parse_json_bool(meta, &mut i)?;
    expect_byte(meta, &mut i, b',')?;
    let b2 = parse_json_bool(meta, &mut i)?;
    expect_byte(meta, &mut i, b']')?;
    Some((s, b1, b2))
}

fn parse_json_str_str(meta: &[u8]) -> Option<(String, String)> {
    let mut i = 0;
    expect_byte(meta, &mut i, b'[')?;
    let s1 = parse_json_str(meta, &mut i)?;
    expect_byte(meta, &mut i, b',')?;
    let s2 = parse_json_str(meta, &mut i)?;
    expect_byte(meta, &mut i, b']')?;
    Some((s1, s2))
}

fn normalize_virtual_path(raw: &str) -> core::result::Result<String, (&'static str, &'static str)> {
    if raw.is_empty() {
        return Err(("ENOENT", "ENOENT: no such file or directory, ''"));
    }
    if raw.len() > 4096 {
        return Err(("ENAMETOOLONG", "ENAMETOOLONG: path exceeds limit"));
    }
    if raw.as_bytes().contains(&0) {
        return Err(("EINVAL", "EINVAL: path must not contain null bytes"));
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in raw.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    if parts.is_empty() {
        Ok(String::from("/"))
    } else {
        let mut out = String::with_capacity(raw.len().min(4096) + 1);
        for p in parts {
            out.push('/');
            out.push_str(p);
        }
        Ok(out)
    }
}

fn tmpfs_subpath(norm_abs: &str) -> Option<&str> {
    if norm_abs == "/tmp" {
        Some("")
    } else {
        norm_abs.strip_prefix("/tmp/")
    }
}

fn wasi_err_to_posix(code: i32) -> (&'static str, &'static str) {
    match code {
        crate::wasi::ENOENT => ("ENOENT", "ENOENT: no such file or directory"),
        crate::wasi::EEXIST => ("EEXIST", "EEXIST: file already exists"),
        crate::wasi::EISDIR => ("EISDIR", "EISDIR: illegal operation on a directory"),
        crate::wasi::ENOTDIR => ("ENOTDIR", "ENOTDIR: not a directory"),
        crate::wasi::ENOTEMPTY => ("ENOTEMPTY", "ENOTEMPTY: directory not empty"),
        crate::wasi::ENOSPC => ("ENOSPC", "ENOSPC: no space left on device"),
        crate::wasi::EINVAL => ("EINVAL", "EINVAL: invalid argument"),
        crate::wasi::EPERM => ("EPERM", "EPERM: operation not permitted"),
        _ => ("EACCES", "EACCES: permission denied"),
    }
}

// ---------------------------------------------------------------------------
// Per-Store `--node-compat` State
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct NodeHostState {
    hrtime_origin_tsc: Option<u64>,
    pending_text: Vec<u8>,
    last_error: Option<String>,
    bytes_pre: Option<ArrayRefPre>,
}

impl NodeHostState {
    pub fn invalidate_for_resume(&mut self) {
        self.hrtime_origin_tsc = None;
        self.pending_text.clear();
        self.last_error = None;
    }

    pub fn set_last_error(&mut self, msg: String) {
        self.last_error = Some(msg);
    }

    pub fn take_last_error(&mut self) -> Option<String> {
        self.last_error.take()
    }
}

struct NodeZlibHandle {
    ctx_id: AtomicU32,
    host_call: HostCallFn,
}

impl Drop for NodeZlibHandle {
    fn drop(&mut self) {
        let id = self.ctx_id.swap(0, Ordering::Relaxed);
        if id != 0 {
            let req = HostCallRequest {
                op: HOST_OP_NODE_ZLIB_CLOSE,
                arg0: u64::from(id),
                ..Default::default()
            };
            let _ = (self.host_call)(&req);
        }
    }
}

struct NodeCryptoHandle {
    handle_id: AtomicU32,
    host_call: HostCallFn,
}

impl Drop for NodeCryptoHandle {
    fn drop(&mut self) {
        let id = self.handle_id.swap(0, Ordering::Relaxed);
        if id != 0 {
            let req = HostCallRequest {
                op: HOST_OP_NODE_CRYPTO_DROP,
                arg0: u64::from(id),
                ..Default::default()
            };
            let _ = (self.host_call)(&req);
        }
    }
}

// `node:crypto` hash ops (src/node_compat/mod_crypto.js `OP_HASH_*`, `OP_RELEASE`).
const NODE_HASH_CREATE: i32 = 1;
const NODE_HASH_UPDATE: i32 = 2;
const NODE_HASH_DIGEST: i32 = 3;
const NODE_HASH_COPY: i32 = 4;
const NODE_HASH_ONESHOT: i32 = 5;
const NODE_RANDOM_BYTES: i32 = 9;
const NODE_CRYPTO_RELEASE: i32 = 31;
/// `randomBytes` limit per call (the same as the VMM's handler, `wasi_host.rs`).
const NODE_RANDOM_MAX_BYTES: usize = 512 << 10;

/// `node:crypto` `randomBytes` (op 9; also the source of `randomUUID` and
/// `randomInt`) from the guest CSPRNG: 0 VMEXITs, and the bytes never come
/// from outside the VM. `meta` is the decimal size.
fn node_random_in_guest(
    caller: &mut Caller<'_, UnikernelHostState>,
    meta: Option<Rooted<AnyRef>>,
    meta_off: i32,
    meta_len: i32,
) -> Result<Option<Rooted<AnyRef>>> {
    let text = read_guest_bytes(caller, meta, meta_off, meta_len, 20)?;
    let Some(size) = core::str::from_utf8(&text).ok().and_then(|s| s.parse::<usize>().ok()) else {
        return node_fail_code_msg(caller, "ERR_INVALID_ARG_VALUE", "Invalid randomBytes size");
    };
    if size > NODE_RANDOM_MAX_BYTES {
        return node_fail_code_msg(caller, "ERR_OUT_OF_RANGE", "randomBytes size out of range");
    }
    let mut small = [0u8; 64];
    let mut large = Vec::new();
    let bytes = if size <= small.len() {
        &mut small[..size]
    } else {
        large.resize(size, 0);
        &mut large[..]
    };
    csprng::fill(bytes);
    let r = alloc_guest_bytes(caller, bytes, meta);
    hw_crypto::zeroize(bytes);
    r
}

/// The `hw_crypto` hash id of a `node:crypto` digest name, spelled as the
/// host's `HashAlg::from_name` accepts it. Other digests (SHA-224, ...) stay
/// on the host.
fn guest_hash_alg(name: &[u8]) -> Option<u8> {
    let is = |a: &str, b: &str| name.eq_ignore_ascii_case(a.as_bytes()) || name.eq_ignore_ascii_case(b.as_bytes());
    if is("sha1", "sha-1") {
        Some(1)
    } else if is("sha256", "sha-256") {
        Some(2)
    } else if is("sha384", "sha-384") {
        Some(3)
    } else if is("sha512", "sha-512") {
        Some(4)
    } else {
        None
    }
}

/// A `node:crypto` `Hash` computed in Ring 0 (`hw_crypto::Hasher`): its
/// create / update / digest / copy take no `HC_HOST_CALL`, and the GC owns
/// the state (no host handle to drop). `None` once digested or released.
struct GuestNodeHash {
    busy: AtomicBool,
    state: UnsafeCell<Option<hw_crypto::Hasher>>,
}

// SAFETY: `state` is only reached through `with`, which `busy` serializes.
unsafe impl Sync for GuestNodeHash {}

impl GuestNodeHash {
    fn with<R>(&self, f: impl FnOnce(&mut Option<hw_crypto::Hasher>) -> R) -> R {
        while self.busy.swap(true, Ordering::Acquire) {
            core::hint::spin_loop();
        }
        // SAFETY: `busy` grants exclusive access until it is released below;
        // `f` only runs hasher code, which does not unwind.
        let out = f(unsafe { &mut *self.state.get() });
        self.busy.store(false, Ordering::Release);
        out
    }
}

fn new_guest_hash(
    caller: &mut Caller<'_, UnikernelHostState>,
    hasher: hw_crypto::Hasher,
) -> Result<Option<Rooted<AnyRef>>> {
    let hash = GuestNodeHash { busy: AtomicBool::new(false), state: UnsafeCell::new(Some(hasher)) };
    let ext = ExternRef::new(&mut *caller, hash)?;
    Ok(Some(AnyRef::convert_extern(&mut *caller, ext)?))
}

fn guest_hash<'a>(
    caller: &'a Caller<'_, UnikernelHostState>,
    ext: Rooted<ExternRef>,
) -> Result<Option<&'a GuestNodeHash>> {
    Ok(ext.data(caller)?.and_then(|d| d.downcast_ref::<GuestNodeHash>()))
}

/// Serve a hash op in Ring 0 when it is one: `Ok(None)` leaves the call to
/// the host (another op, another digest, or a host handle).
#[allow(clippy::too_many_arguments)]
fn node_hash_in_guest(
    caller: &mut Caller<'_, UnikernelHostState>,
    op: i32,
    handle: Option<Rooted<AnyRef>>,
    meta: Option<Rooted<AnyRef>>,
    meta_off: i32,
    meta_len: i32,
    a: Option<Rooted<AnyRef>>,
    a_off: i32,
    a_len: i32,
) -> Result<Option<Option<Rooted<AnyRef>>>> {
    match op {
        NODE_HASH_CREATE | NODE_HASH_ONESHOT => {
            if handle.is_some() {
                return Ok(None);
            }
            let name = read_guest_bytes(caller, meta, meta_off, meta_len, MAX_META_BYTES)?;
            let Some(mut hasher) = guest_hash_alg(&name).and_then(hw_crypto::Hasher::new) else {
                return Ok(None);
            };
            if op == NODE_HASH_CREATE {
                return new_guest_hash(caller, hasher).map(Some);
            }
            hasher.update(&read_guest_bytes(caller, a, a_off, a_len, MAX_IO_BYTES)?);
            let mut out = [0u8; 64];
            let n = hasher.finalize(&mut out);
            alloc_guest_bytes(caller, &out[..n], a.or(meta)).map(Some)
        }
        NODE_HASH_UPDATE | NODE_HASH_DIGEST | NODE_HASH_COPY | NODE_CRYPTO_RELEASE => {
            let Some(h) = handle else { return Ok(None) };
            if h.is_i31(&*caller)? {
                return Ok(None);
            }
            let ext = ExternRef::convert_any(&mut *caller, h)?;
            if guest_hash(caller, ext)?.is_none() {
                return Ok(None);
            }
            // Read the input before borrowing the state from the store.
            let data = if op == NODE_HASH_UPDATE {
                read_guest_bytes(caller, a, a_off, a_len, MAX_IO_BYTES)?
            } else {
                Vec::new()
            };
            let Some(state) = guest_hash(caller, ext)? else { return Ok(None) };
            let finalized = |caller: &mut Caller<'_, UnikernelHostState>| {
                node_fail_code_msg(caller, "ERR_CRYPTO_HASH_FINALIZED", "Digest already called").map(Some)
            };
            match op {
                NODE_HASH_UPDATE => {
                    if state.with(|s| s.as_mut().map(|h| h.update(&data)).is_some()) {
                        Ok(Some(None))
                    } else {
                        finalized(caller)
                    }
                }
                NODE_HASH_DIGEST => {
                    let Some(hasher) = state.with(Option::take) else { return finalized(caller) };
                    let mut out = [0u8; 64];
                    let n = hasher.finalize(&mut out);
                    alloc_guest_bytes(caller, &out[..n], None).map(Some)
                }
                NODE_HASH_COPY => {
                    let Some(copy) = state.with(|s| s.clone()) else { return finalized(caller) };
                    new_guest_hash(caller, copy).map(Some)
                }
                _ => {
                    state.with(|s| *s = None);
                    Ok(Some(None))
                }
            }
        }
        _ => Ok(None),
    }
}

// IEEE CRC-32 table (1 KiB RO) for 0-VMEXIT `zlib.crc32`.
const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut n = 0usize;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if (c & 1) != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
};

// ---------------------------------------------------------------------------
// Guest GC / Linear Byte Array Helpers
// ---------------------------------------------------------------------------

pub(crate) fn read_guest_bytes(
    caller: &mut Caller<'_, UnikernelHostState>,
    storage: Option<Rooted<AnyRef>>,
    offset: i32,
    length: i32,
    max_len: usize,
) -> Result<Vec<u8>> {
    ensure!(offset >= 0 && length >= 0, "node I/O negative range");
    let count = length as usize;
    ensure!(count <= max_len, "node I/O buffer exceeds limit");
    if count == 0 {
        return Ok(Vec::new());
    }
    let storage = storage.ok_or_else(|| format_err!("node I/O missing storage"))?;
    let from = offset as u32;
    let end = from
        .checked_add(length as u32)
        .ok_or_else(|| format_err!("node I/O range overflow"))?;
    if let Some(array) = storage.as_array(&*caller)? {
        ensure!(end <= array.len(&*caller)?, "node I/O array range");
        return array.to_i8_vec_range(&mut *caller, from..end);
    }
    let record = storage
        .unwrap_struct(&*caller)
        .map_err(|_| format_err!("node I/O invalid storage"))?;
    let address = record.field(&mut *caller, 0)?.unwrap_i32() as u32 as usize;
    let total = record.field(&mut *caller, 1)?.unwrap_i32() as u32;
    ensure!(end <= total, "node I/O linear range");
    let memory = caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .ok_or_else(|| format_err!("missing runtime memory"))?;
    let slice = memory
        .data(&*caller)
        .get(address..)
        .and_then(|d| d.get(from as usize..end as usize))
        .ok_or_else(|| format_err!("node I/O linear bounds"))?;
    Ok(slice.to_vec())
}

/// The concrete array type of parameter `index` of runtime export `name`.
fn export_param_array_type(caller: &mut Caller<'_, UnikernelHostState>, name: &str, index: usize) -> Option<ArrayType> {
    caller
        .get_export(name)
        .and_then(Extern::into_func)
        .and_then(|f| f.ty(&*caller).param(index)?.as_ref()?.heap_type().as_concrete_array().cloned())
}

/// Take the cached byte-array allocator (`ArrayRefPre` is not `Clone`),
/// building it on first use; the caller puts it back after allocating.
///
/// Results must be the runtime's `ArrayBufferBytes`: `fs_node_wrap_host_result`
/// wraps only that type as a `Uint8Array`. It is distinct from the
/// structurally equal `StringBytes` (`[mut i8]`) in the runtime's recursion
/// group, so the type comes from a signature that names it: the binds' arrays
/// (`bind_fn` in `link_node_compat` overrides the cache), then
/// `offscript.node.tcp_deliver`.
/// A hint (a request's own storage) can be `StringBytes` when the JS side
/// passed a string, so it is a fallback only.
fn take_bytes_pre(
    caller: &mut Caller<'_, UnikernelHostState>,
    hint_storage: Option<Rooted<AnyRef>>,
) -> Result<ArrayRefPre> {
    if let Some(pre) = caller.data_mut().node.bytes_pre.take() {
        return Ok(pre);
    }
    let ty = if let Some(ty) = export_param_array_type(caller, "offscript.node.tcp_deliver", 2) {
        ty
    } else if let Some(s) = hint_storage
        && let Some(arr) = s.as_array(&*caller)?
    {
        arr.ty(&*caller)?
    } else if let Some(ty) = export_param_array_type(caller, "func/fs_string_from_ascii_bytes", 0) {
        ty
    } else {
        ArrayType::new(
            caller.engine(),
            FieldType::new(Mutability::Var, StorageType::I8),
        )
    };
    Ok(ArrayRefPre::new(&mut *caller, ty))
}

pub(crate) fn alloc_guest_bytes(
    caller: &mut Caller<'_, UnikernelHostState>,
    data: &[u8],
    hint: Option<Rooted<AnyRef>>,
) -> Result<Option<Rooted<AnyRef>>> {
    let pre = take_bytes_pre(caller, hint)?;
    let arr = ArrayRef::new_from_i8_slice(&mut *caller, &pre, data);
    caller.data_mut().node.bytes_pre = Some(pre);
    Ok(Some(arr?.to_anyref()))
}

fn node_fail_i31(
    caller: &mut Caller<'_, UnikernelHostState>,
    code: i32,
    msg: &str,
) -> Result<Option<Rooted<AnyRef>>> {
    caller.data_mut().node.set_last_error(String::from(msg));
    Ok(Some(AnyRef::from_i31(
        &mut *caller,
        I31::wrapping_i32(code),
    )))
}

fn node_fail_code_msg(
    caller: &mut Caller<'_, UnikernelHostState>,
    code: &str,
    msg: &str,
) -> Result<Option<Rooted<AnyRef>>> {
    caller
        .data_mut()
        .node
        .set_last_error(alloc::format!("{code}\n{msg}"));
    Ok(Some(AnyRef::from_i31(&mut *caller, I31::wrapping_i32(-1))))
}

fn host_call_buf(
    state: &UnikernelHostState,
    mut req: HostCallRequest,
    buf: &[u8],
) -> (HostCallResponse, &'static [u8]) {
    if !buf.is_empty() {
        req.req_gpa = buf.as_ptr() as u64;
        req.req_len = buf.len() as u32;
    }
    (state.callbacks.host_call)(&req)
}

// ---------------------------------------------------------------------------
// Single-vCPU `SharedArrayBuffer` & `Atomics` (0 VMEXITs!)
// ---------------------------------------------------------------------------

const SAB_HEADER: u32 = 16;
const SAB_FIRST_BLOCK: u32 = 64;
const SAB_ALIGN: u32 = 16;
const SAB_MAX_ARENA: usize = 16 << 20;

const SHARED_HOST_BASE: i32 = 0;
const SHARED_HOST_MAX: i32 = 1;
const SHARED_HOST_WAIT32: i32 = 2;
const SHARED_HOST_WAIT64: i32 = 3;
const SHARED_HOST_NOTIFY: i32 = 4;
const SHARED_HOST_WAIT_ASYNC32: i32 = 5;
const SHARED_HOST_WAIT_ASYNC64: i32 = 6;
const SHARED_HOST_POLL: i32 = 7;
const SHARED_HOST_TIMER: i32 = 8;
const SHARED_HOST_CLOCK: i32 = 9;
const SHARED_HOST_LENGTH: i32 = 10;
const SHARED_HOST_GROW: i32 = 11;

struct SabHandle {
    start: u32,
    len: u32,
    max: i64,
}

struct PendingWait {
    id: u32,
    address: u32, // u32::MAX for timers
    deadline_ns: Option<u64>,
    notified: bool,
}

pub struct SharedMemState {
    arena: Vec<u8>,
    end: u32,
    free: BTreeMap<u32, u32>,
    pending: Vec<PendingWait>,
    clock_origin_tsc: Option<u64>,
    clock_epoch_micros: i64,
}

impl Default for SharedMemState {
    fn default() -> Self {
        Self::new()
    }
}

impl SharedMemState {
    pub fn new() -> Self {
        Self {
            arena: Vec::new(),
            end: SAB_FIRST_BLOCK,
            free: BTreeMap::new(),
            pending: Vec::new(),
            clock_origin_tsc: None,
            clock_epoch_micros: 0,
        }
    }

    pub fn adjust_for_resume(&mut self, elapsed_wall_ns: u64) {
        self.clock_origin_tsc = None;
        for pw in &mut self.pending {
            if let Some(d) = &mut pw.deadline_ns {
                *d = d.saturating_sub(elapsed_wall_ns);
            }
        }
    }

    pub fn has_pending_waiters(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn has_ready_waiter(&self, now_monotonic_ns: u64) -> bool {
        self.pending
            .iter()
            .any(|p| p.notified || p.deadline_ns.is_some_and(|d| d <= now_monotonic_ns))
    }

    pub fn next_deadline_ns(&self) -> Option<u64> {
        self.pending.iter().filter_map(|p| p.deadline_ns).min()
    }

    fn alloc_block(&mut self, byte_len: u32, max: Option<u32>) -> Option<SabHandle> {
        let cap = max.unwrap_or(byte_len);
        let aligned_cap = cap.checked_add(SAB_ALIGN - 1)? & !(SAB_ALIGN - 1);
        let total_size = SAB_HEADER.checked_add(aligned_cap)?;
        let found = self
            .free
            .iter()
            .find(|(_, sz)| **sz >= total_size)
            .map(|(&s, &sz)| (s, sz));
        let start = if let Some((s, sz)) = found {
            self.free.remove(&s);
            if sz > total_size {
                self.free.insert(s + total_size, sz - total_size);
            }
            self.arena[s as usize..(s + total_size) as usize].fill(0);
            s
        } else {
            let s = self.end;
            let new_end = s.checked_add(total_size)?;
            if (new_end as usize) > SAB_MAX_ARENA {
                return None;
            }
            if self.arena.len() < new_end as usize {
                self.arena.resize(new_end as usize, 0);
            }
            self.end = new_end;
            s
        };
        let off = start as usize;
        self.arena[off..off + 4].copy_from_slice(&byte_len.to_le_bytes());
        self.arena[off + 4..off + 8].copy_from_slice(&cap.to_le_bytes());
        Some(SabHandle {
            start,
            len: byte_len,
            max: max.map_or(-1, i64::from),
        })
    }

    fn read_le(&self, addr: usize, width: usize) -> Result<u64> {
        let end = addr
            .checked_add(width)
            .ok_or_else(|| format_err!("shared memory overflow"))?;
        let slice = self
            .arena
            .get(addr..end)
            .ok_or_else(|| format_err!("shared memory out of bounds"))?;
        Ok(match width {
            1 => u64::from(slice[0]),
            2 => u64::from(u16::from_le_bytes(slice.try_into().unwrap())),
            4 => u64::from(u32::from_le_bytes(slice.try_into().unwrap())),
            8 => u64::from_le_bytes(slice.try_into().unwrap()),
            _ => bail!("invalid shared width"),
        })
    }

    fn write_le(&mut self, addr: usize, width: usize, val: u64) -> Result<()> {
        let end = addr
            .checked_add(width)
            .ok_or_else(|| format_err!("shared memory overflow"))?;
        let slice = self
            .arena
            .get_mut(addr..end)
            .ok_or_else(|| format_err!("shared memory out of bounds"))?;
        match width {
            1 => slice[0] = val as u8,
            2 => slice.copy_from_slice(&(val as u16).to_le_bytes()),
            4 => slice.copy_from_slice(&(val as u32).to_le_bytes()),
            8 => slice.copy_from_slice(&val.to_le_bytes()),
            _ => bail!("invalid shared width"),
        }
        Ok(())
    }

    fn op(&mut self, code: i32, address: i32, a: i64, b: i64) -> Result<i64> {
        let operation = (code as u32) >> 2;
        let width_idx = (code as u32) & 3;
        let width = 1usize << width_idx;
        let addr = address as u32 as usize;
        let mask: u64 = match width {
            1 => 0xff,
            2 => 0xffff,
            4 => 0xffff_ffff,
            _ => u64::MAX,
        };
        match operation {
            0 | 2 => Ok(self.read_le(addr, width)? as i64),
            1 | 3 => {
                self.write_le(addr, width, a as u64)?;
                Ok(0)
            }
            4..=9 => {
                let old = self.read_le(addr, width)?;
                let av = (a as u64) & mask;
                let next = match operation {
                    4 => old.wrapping_add(av),
                    5 => old.wrapping_sub(av),
                    6 => old & av,
                    7 => old | av,
                    8 => old ^ av,
                    9 => av,
                    _ => unreachable!(),
                } & mask;
                self.write_le(addr, width, next)?;
                Ok(old as i64)
            }
            10 => {
                let old = self.read_le(addr, width)?;
                let expected = (a as u64) & mask;
                if old == expected {
                    self.write_le(addr, width, (b as u64) & mask)?;
                }
                Ok(old as i64)
            }
            11 => {
                let src = a as u32 as usize;
                let len = b as u32 as usize;
                let src_end = src
                    .checked_add(len)
                    .ok_or_else(|| format_err!("shared copy overflow"))?;
                let dst_end = addr
                    .checked_add(len)
                    .ok_or_else(|| format_err!("shared copy overflow"))?;
                ensure!(
                    src_end <= self.arena.len() && dst_end <= self.arena.len(),
                    "shared memory.copy out of bounds"
                );
                self.arena.copy_within(src..src_end, addr);
                Ok(0)
            }
            12 => {
                let val = a as u8;
                let len = b as u32 as usize;
                let end = addr
                    .checked_add(len)
                    .ok_or_else(|| format_err!("shared fill overflow"))?;
                ensure!(end <= self.arena.len(), "shared memory.fill out of bounds");
                self.arena[addr..end].fill(val);
                Ok(0)
            }
            13 => Ok(self.arena.len() as i64),
            _ => bail!("unknown shared memory op {operation}"),
        }
    }
}

/// Install single-vCPU Ring-0 `SharedArrayBuffer` & `Atomics` callbacks onto
/// `offscript.shared.{alloc,host,memory,copy}` globals when present.
pub fn enable_shared_memory(
    store: &mut Store<UnikernelHostState>,
    instance: &Instance,
) -> Result<()> {
    let Some(alloc_g) = instance.get_global(&mut *store, "offscript.shared.alloc") else {
        return Ok(());
    };
    if matches!(alloc_g.get(&mut *store), Val::FuncRef(Some(_))) {
        return Ok(());
    }
    let Some(host_g) = instance.get_global(&mut *store, "offscript.shared.host") else {
        return Ok(());
    };
    let Some(mem_g) = instance.get_global(&mut *store, "offscript.shared.memory") else {
        return Ok(());
    };
    let Some(copy_g) = instance.get_global(&mut *store, "offscript.shared.copy") else {
        return Ok(());
    };

    let alloc_fn = Func::wrap(
        &mut *store,
        |mut caller: Caller<'_, UnikernelHostState>,
         byte_len: i32,
         max_len: i32|
         -> Result<Option<Rooted<AnyRef>>> {
            let max = (max_len >= 0).then_some(max_len as u32);
            let Some(handle) = caller
                .data_mut()
                .shared
                .alloc_block(byte_len as u32, max)
            else {
                return Ok(None);
            };
            let ext = ExternRef::new(&mut caller, Arc::new(handle))?;
            Ok(Some(AnyRef::convert_extern(&mut caller, ext)?))
        },
    );

    let host_fn = Func::wrap(
        &mut *store,
        |mut caller: Caller<'_, UnikernelHostState>,
         op: i32,
         handle: Option<Rooted<AnyRef>>,
         a: i64,
         b: i64,
         c: f64|
         -> Result<i64> {
            if op == SHARED_HOST_CLOCK {
                let state = caller.data_mut();
                if a == 0 {
                    let tsc = (state.callbacks.read_tsc)();
                    let origin = *state.shared.clock_origin_tsc.get_or_insert(tsc);
                    let delta = tsc.saturating_sub(origin);
                    let ns = (delta as u128 * 1_000_000u128) / (state.tsc_khz as u128);
                    return Ok(ns.min(i64::MAX as u128) as i64);
                } else {
                    if state.shared.clock_epoch_micros == 0 {
                        state.shared.clock_epoch_micros = state.now_ns() / 1000;
                    }
                    return Ok(state.shared.clock_epoch_micros);
                }
            }

            let get_sab = |caller: &mut Caller<'_, UnikernelHostState>,
                           h: Option<Rooted<AnyRef>>|
             -> Result<Arc<SabHandle>> {
                let h = h.ok_or_else(|| format_err!("missing SharedArrayBuffer handle"))?;
                let ext = ExternRef::convert_any(&mut *caller, h)?;
                ext.data(&*caller)?
                    .and_then(|d| d.downcast_ref::<Arc<SabHandle>>())
                    .cloned()
                    .ok_or_else(|| format_err!("invalid SharedArrayBuffer handle"))
            };

            match op {
                SHARED_HOST_BASE => {
                    let h = get_sab(&mut caller, handle)?;
                    Ok(i64::from(h.start + SAB_HEADER))
                }
                SHARED_HOST_LENGTH => {
                    let h = get_sab(&mut caller, handle)?;
                    let off = h.start as usize;
                    let len = caller
                        .data()
                        .shared
                        .read_le(off, 4)
                        .unwrap_or(u64::from(h.len));
                    Ok(len as i64)
                }
                SHARED_HOST_MAX => {
                    let h = get_sab(&mut caller, handle)?;
                    Ok(h.max)
                }
                SHARED_HOST_WAIT32 | SHARED_HOST_WAIT64 => {
                    let addr = a as u32 as usize;
                    let wide = op == SHARED_HOST_WAIT64;
                    let cur = caller.data().shared.read_le(addr, if wide { 8 } else { 4 })?;
                    let equal = if wide {
                        cur as i64 == b
                    } else {
                        cur as i32 == b as i32
                    };
                    if !equal {
                        return Ok(1); // "not-equal"
                    }
                    // Single-vCPU: nobody else can notify while blocked; timed-out.
                    Ok(2)
                }
                SHARED_HOST_NOTIFY => {
                    let addr = a as u32;
                    let mut count = b.max(0);
                    let mut woken = 0i64;
                    for pw in &mut caller.data_mut().shared.pending {
                        if count <= 0 {
                            break;
                        }
                        if pw.address == addr && !pw.notified {
                            pw.notified = true;
                            woken += 1;
                            count -= 1;
                        }
                    }
                    Ok(woken)
                }
                SHARED_HOST_WAIT_ASYNC32 | SHARED_HOST_WAIT_ASYNC64 => {
                    let addr = a as u32;
                    let id = (a >> 32) as u32;
                    let wide = op == SHARED_HOST_WAIT_ASYNC64;
                    let cur = caller
                        .data()
                        .shared
                        .read_le(addr as usize, if wide { 8 } else { 4 })?;
                    let equal = if wide {
                        cur as i64 == b
                    } else {
                        cur as i32 == b as i32
                    };
                    if !equal {
                        return Ok(1); // "not-equal"
                    }
                    if c == 0.0 {
                        return Ok(2); // "timed-out"
                    }
                    let deadline_ns = if c.is_finite() && c > 0.0 {
                        let now = caller.data_mut().monotonic_ns();
                        Some(now.saturating_add((c.min(1e12) * 1_000_000.0) as u64))
                    } else {
                        None
                    };
                    let pending = &mut caller.data_mut().shared.pending;
                    if pending.len() < 4096 {
                        pending.push(PendingWait {
                            id,
                            address: addr,
                            deadline_ns,
                            notified: false,
                        });
                    }
                    Ok(0)
                }
                SHARED_HOST_TIMER => {
                    let id = a as u32;
                    if b == 1 {
                        caller
                            .data_mut()
                            .shared
                            .pending
                            .retain(|p| !(p.id == id && p.address == u32::MAX));
                        return Ok(0);
                    }
                    let now = caller.data_mut().monotonic_ns();
                    let delta = (c.clamp(0.0, 1e12) * 1_000_000.0) as u64;
                    let pending = &mut caller.data_mut().shared.pending;
                    if pending.len() < 4096 {
                        pending.push(PendingWait {
                            id,
                            address: u32::MAX,
                            deadline_ns: Some(now.saturating_add(delta)),
                            notified: false,
                        });
                    }
                    Ok(0)
                }
                SHARED_HOST_POLL => {
                    if let Some(pos) = caller
                        .data()
                        .shared
                        .pending
                        .iter()
                        .position(|p| p.notified)
                    {
                        let pw = caller.data_mut().shared.pending.remove(pos);
                        return Ok((pw.id as i64) * 4);
                    }
                    let now = caller.data_mut().monotonic_ns();
                    if let Some(pos) = caller
                        .data()
                        .shared
                        .pending
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| p.deadline_ns.is_some_and(|d| d <= now))
                        .min_by_key(|(_, p)| p.deadline_ns)
                        .map(|(i, _)| i)
                    {
                        let pw = caller.data_mut().shared.pending.remove(pos);
                        return Ok((pw.id as i64) * 4 + 2);
                    }
                    Ok(-1)
                }
                SHARED_HOST_GROW => Ok(-1),
                _ => bail!("unknown shared memory host op {op}"),
            }
        },
    );

    let mem_fn = Func::wrap(
        &mut *store,
        |mut caller: Caller<'_, UnikernelHostState>,
         code: i32,
         address: i32,
         a: i64,
         b: i64|
         -> Result<i64> { caller.data_mut().shared.op(code, address, a, b) },
    );

    let bytes_arr_ty = instance
        .get_func(&mut *store, "func/fs_string_from_ascii_bytes")
        .and_then(|f| {
            f.ty(&*store)
                .param(0)?
                .as_ref()?
                .heap_type()
                .as_concrete_array()
                .cloned()
        })
        .unwrap_or_else(|| {
            ArrayType::new(
                store.engine(),
                FieldType::new(Mutability::Var, StorageType::I8),
            )
        });
    let copy_ty = FuncType::new(
        store.engine(),
        [
            ValType::I32,
            ValType::Ref(RefType::new(false, HeapType::ConcreteArray(bytes_arr_ty))),
            ValType::I32,
            ValType::I32,
            ValType::I32,
        ],
        [],
    );
    let copy_fn = Func::new(
        &mut *store,
        copy_ty,
        |mut caller, params, _results| -> Result<()> {
            let direction = params[0].unwrap_i32();
            let bytes = params[1]
                .unwrap_anyref()
                .ok_or_else(|| format_err!("shared copy null bytes"))?
                .as_array(&caller)?
                .ok_or_else(|| format_err!("shared copy not array"))?;
            let offset = params[2].unwrap_i32() as u32;
            let address = params[3].unwrap_i32() as u32 as usize;
            let length = params[4].unwrap_i32() as u32;
            if length == 0 {
                return Ok(());
            }
            let end_arr = offset
                .checked_add(length)
                .ok_or_else(|| format_err!("shared copy array overflow"))?;
            let end_mem = address
                .checked_add(length as usize)
                .ok_or_else(|| format_err!("shared copy mem overflow"))?;
            ensure!(
                end_mem <= caller.data().shared.arena.len(),
                "shared copy arena out of bounds"
            );
            if direction != 0 {
                let tmp = bytes.to_i8_vec_range(&mut caller, offset..end_arr)?;
                caller.data_mut().shared.arena[address..end_mem].copy_from_slice(&tmp);
            } else {
                let tmp = caller.data().shared.arena[address..end_mem].to_vec();
                for (i, &byte) in tmp.iter().enumerate() {
                    bytes.set(&mut caller, offset + i as u32, Val::I32(i32::from(byte)))?;
                }
            }
            Ok(())
        },
    );

    alloc_g.set(&mut *store, Val::FuncRef(Some(alloc_fn)))?;
    host_g.set(&mut *store, Val::FuncRef(Some(host_fn)))?;
    mem_g.set(&mut *store, Val::FuncRef(Some(mem_fn)))?;
    copy_g.set(&mut *store, Val::FuncRef(Some(copy_fn)))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Demand-Linked `offscript:js` Diagnostics & `offscript:node` Shims
// ---------------------------------------------------------------------------

pub fn link_offscript_js_extras(
    linker: &mut Linker<UnikernelHostState>,
    wanted: &mut impl FnMut(&str, &str) -> bool,
) -> Result<()> {
    if wanted("offscript:js", "script_source") {
        linker.func_wrap(
            "offscript:js",
            "script_source",
            |mut caller: Caller<'_, UnikernelHostState>,
             low: i32,
             high: i32,
             length: i32,
             start: i32,
             destination: i32,
             count: i32|
             -> Result<i32> {
                if (caller.data().host_cap_flags & HOST_CAP_SYNC_CALL) == 0 {
                    return crate::dynamic::fetch_script_source(
                        &mut caller,
                        low,
                        high,
                        length,
                        start,
                        destination,
                        count,
                    );
                }
                let (Ok(start_u), Ok(count_u), Ok(dest_u)) = (
                    u32::try_from(start),
                    u32::try_from(count),
                    usize::try_from(destination),
                ) else {
                    return Ok(-1);
                };
                if count_u == 0 {
                    return Ok(0);
                }
                let hash = u64::from(low as u32) | (u64::from(high as u32) << 32);
                let req = HostCallRequest {
                    op: HOST_OP_SCRIPT_SOURCE,
                    arg0: hash,
                    arg1: u64::from(length as u32) | (u64::from(start_u) << 32),
                    arg2: u64::from(count_u),
                    ..Default::default()
                };
                let (resp, payload) = (caller.data().callbacks.host_call)(&req);
                if resp.status < 0 || payload.len() != (count_u as usize) * 2 {
                    return crate::dynamic::fetch_script_source(
                        &mut caller,
                        low,
                        high,
                        length,
                        start,
                        destination,
                        count,
                    );
                }
                let Some(mem) = caller.get_export("memory").and_then(Extern::into_memory) else {
                    return Ok(-1);
                };
                if mem.write(&mut caller, dest_u, payload).is_err() {
                    return Ok(-1);
                }
                Ok(count)
            },
        )?;
    }
    if wanted("offscript:js", "stack_capture") {
        linker.func_wrap(
            "offscript:js",
            "stack_capture",
            |_: i32, _: i32, _: i32, _: i32| -> i32 { -1 },
        )?;
    }
    if wanted("offscript:js", "stack_format") {
        linker.func_wrap(
            "offscript:js",
            "stack_format",
            |_: i32, _: i32, _: i32| -> i32 { 0 },
        )?;
    }
    if wanted("offscript:js", "tier0_profile_source") {
        linker.func_wrap(
            "offscript:js",
            "tier0_profile_source",
            |_: i64, _: i64| -> i64 { 0 },
        )?;
    }
    Ok(())
}

/// Demand-link all `offscript:node` (`--node-compat`) host imports.
pub fn link_node_compat(
    linker: &mut Linker<UnikernelHostState>,
    wanted: &mut impl FnMut(&str, &str) -> bool,
) -> Result<()> {
    const N: &str = "offscript:node";

    if wanted(N, "text") {
        linker.func_wrap(
            N,
            "text",
            |mut caller: Caller<'_, UnikernelHostState>, kind: i32| -> Result<i32> {
                caller.data_mut().sync_resume_generation();
                let value: Option<String> = match kind {
                    0 => {
                        let env = WasiState::ensure_environ(caller.data_mut());
                        if env.is_empty() {
                            None
                        } else {
                            let mut json = String::from("[");
                            for (idx, entry) in env.iter().enumerate() {
                                if idx > 0 {
                                    json.push(',');
                                }
                                let s = String::from_utf8_lossy(entry);
                                let (k, v) = s.split_once('=').unwrap_or((&s, ""));
                                json.push('[');
                                push_json_str(&mut json, k);
                                json.push(',');
                                push_json_str(&mut json, v);
                                json.push(']');
                            }
                            json.push(']');
                            Some(json)
                        }
                    }
                    1 => WasiState::ensure_cwd(caller.data_mut()).map(String::from),
                    2 => caller.data_mut().node.take_last_error(),
                    3 => {
                        let args = WasiState::ensure_args(caller.data_mut());
                        if args.is_empty() {
                            None
                        } else {
                            let mut json = String::from("[");
                            for (idx, a) in args.iter().enumerate() {
                                if idx > 0 {
                                    json.push(',');
                                }
                                let s = String::from_utf8_lossy(a);
                                push_json_str(&mut json, &s);
                            }
                            json.push(']');
                            Some(json)
                        }
                    }
                    _ => None,
                };
                caller.data_mut().node.pending_text.clear();
                let Some(value) = value else {
                    return Ok(-1);
                };
                let mut units = 0usize;
                let (mut wide, mut ascii) = (false, true);
                for u in value.encode_utf16() {
                    units += 1;
                    wide |= u > 0xff;
                    ascii &= u < 0x80;
                }
                ensure!(units * 2 <= MAX_TEXT_BYTES, "node host text too large");
                let mut bytes = Vec::with_capacity(units * 2);
                for u in value.encode_utf16() {
                    bytes.extend_from_slice(&u.to_le_bytes());
                }
                caller.data_mut().node.pending_text = bytes;
                Ok(((units as i32) << 2) | i32::from(wide) | (i32::from(ascii) << 1))
            },
        )?;
    }

    if wanted(N, "take") {
        linker.func_wrap(
            N,
            "take",
            |mut caller: Caller<'_, UnikernelHostState>,
             units: Option<Rooted<AnyRef>>|
             -> Result<()> {
                let pending = core::mem::take(&mut caller.data_mut().node.pending_text);
                let array = units
                    .and_then(|u| u.as_array(&caller).ok().flatten())
                    .ok_or_else(|| format_err!("node text target"))?;
                ensure!(
                    (array.len(&caller)? as usize) * 2 == pending.len(),
                    "node text length mismatch"
                );
                array.offscript_write_i16_bytes(&mut caller, 0, &pending)
            },
        )?;
    }

    // Zero-VMEXIT RDTSC monotonic `process.hrtime` / `process.hrtime.bigint()`.
    if wanted(N, "hrtime") {
        linker.func_wrap(
            N,
            "hrtime",
            |mut caller: Caller<'_, UnikernelHostState>| -> i64 {
                let state = caller.data_mut();
                state.sync_resume_generation();
                let tsc = (state.callbacks.read_tsc)();
                let origin = *state.node.hrtime_origin_tsc.get_or_insert(tsc);
                let delta = tsc.saturating_sub(origin);
                let ns = (delta as u128 * 1_000_000u128) / (state.tsc_khz as u128);
                ns.min(i64::MAX as u128) as i64
            },
        )?;
    }

    if wanted(N, "write_std") {
        linker.func_wrap(
            N,
            "write_std",
            |mut caller: Caller<'_, UnikernelHostState>,
             fd: i32,
             storage: Option<Rooted<AnyRef>>,
             offset: i32,
             length: i32|
             -> Result<i32> {
                if !matches!(fd, 1 | 2) || offset < 0 || length < 0 {
                    return Ok(0);
                }
                let Some(storage) = storage else {
                    return Ok(0);
                };
                let (from, count) = (offset as u32, length as u32);
                let end = from
                    .checked_add(count)
                    .ok_or_else(|| format_err!("node write_std range"))?;
                let write_fn = caller.data().callbacks.write_console;
                if let Some(array) = storage.as_array(&caller)? {
                    ensure!(end <= array.len(&caller)?, "node write_std array range");
                    if count == 0 {
                        return Ok(1);
                    }
                    let mut chunk = Vec::with_capacity((count as usize).min(WRITE_CHUNK));
                    let mut at = from;
                    while at < end {
                        let next = end.min(at.saturating_add(WRITE_CHUNK as u32));
                        chunk.clear();
                        array.with_i8_range(&mut caller, at..next, |b| {
                            chunk.extend_from_slice(b)
                        })?;
                        write_fn(&chunk);
                        at = next;
                    }
                    return Ok(1);
                }
                let Ok(record) = storage.unwrap_struct(&caller) else {
                    return Ok(0);
                };
                let address = record.field(&mut caller, 0)?.unwrap_i32() as u32 as usize;
                ensure!(
                    end <= record.field(&mut caller, 1)?.unwrap_i32() as u32,
                    "node write_std linear range"
                );
                let memory = caller
                    .get_export("memory")
                    .and_then(Extern::into_memory)
                    .ok_or_else(|| format_err!("missing runtime memory"))?;
                let bytes = memory
                    .data(&caller)
                    .get(address..)
                    .and_then(|d| d.get(from as usize..end as usize))
                    .ok_or_else(|| format_err!("node write_std linear bounds"))?;
                write_fn(bytes);
                Ok(1)
            },
        )?;
    }

    // --- `node:zlib` ---
    // The runtime binds with its empty `ArrayBufferBytes`: authoritative for
    // host results, so it replaces whatever an earlier call cached.
    let bind_fn = |mut caller: Caller<'_, UnikernelHostState>,
                   bytes: Option<Rooted<AnyRef>>|
     -> Result<()> {
        if let Some(arr) = bytes.and_then(|b| b.as_array(&caller).ok().flatten()) {
            let ty = arr.ty(&caller)?;
            let pre = ArrayRefPre::new(&mut caller, ty);
            caller.data_mut().node.bytes_pre = Some(pre);
        }
        Ok(())
    };
    if wanted(N, "zlib_bind") {
        linker.func_wrap(N, "zlib_bind", bind_fn)?;
    }
    if wanted(N, "crypto_bind") {
        linker.func_wrap(N, "crypto_bind", bind_fn)?;
    }
    if wanted(N, "io_bind") {
        linker.func_wrap(N, "io_bind", bind_fn)?;
    }

    if wanted(N, "zlib_crc32") {
        linker.func_wrap(
            N,
            "zlib_crc32",
            |mut caller: Caller<'_, UnikernelHostState>,
             init: i32,
             storage: Option<Rooted<AnyRef>>,
             offset: i32,
             length: i32|
             -> Result<i32> {
                let data = read_guest_bytes(&mut caller, storage, offset, length, MAX_IO_BYTES)?;
                let mut crc = !(init as u32);
                for &byte in &data {
                    crc = CRC_TABLE[((crc ^ u32::from(byte)) & 0xff) as usize] ^ (crc >> 8);
                }
                Ok(!crc as i32)
            },
        )?;
    }

    if wanted(N, "zlib_oneshot") {
        linker.func_wrap(
            N,
            "zlib_oneshot",
            |mut caller: Caller<'_, UnikernelHostState>,
             kind: i32,
             level: i32,
             window_bits: i32,
             max_out: i64,
             storage: Option<Rooted<AnyRef>>,
             offset: i32,
             length: i32|
             -> Result<Option<Rooted<AnyRef>>> {
                if (caller.data().host_cap_flags & HOST_CAP_NODE) == 0 {
                    return node_fail_i31(&mut caller, -7, "node:zlib unavailable");
                }
                let data = read_guest_bytes(&mut caller, storage, offset, length, MAX_IO_BYTES)?;
                // `deflateSync` / `inflateSync` (raw too) in Ring 0, with the
                // host's bytes; anything else, or a failure, asks the host.
                let limit = if max_out <= 0 { usize::MAX } else { max_out as usize };
                let host_limit = (SLOT2_HOST_RESP_LEN as usize).saturating_sub(64);
                if let Some(out) = deflate::node_oneshot(kind, level, &data, limit.min(host_limit)) {
                    return alloc_guest_bytes(&mut caller, &out, storage);
                }
                let packed = (kind as u16 as u64)
                    | ((level as i16 as u16 as u64) << 16)
                    | ((window_bits as i16 as u16 as u64) << 32);
                let req = HostCallRequest {
                    op: HOST_OP_NODE_ZLIB_ONESHOT,
                    arg0: packed,
                    arg1: max_out as u64,
                    ..Default::default()
                };
                let (resp, payload) = host_call_buf(caller.data(), req, &data);
                if resp.status < 0 {
                    let msg = core::str::from_utf8(payload).unwrap_or("zlib error");
                    return node_fail_i31(&mut caller, resp.status, msg);
                }
                alloc_guest_bytes(&mut caller, payload, storage)
            },
        )?;
    }

    if wanted(N, "zlib_create") {
        linker.func_wrap(
            N,
            "zlib_create",
            |mut caller: Caller<'_, UnikernelHostState>,
             kind: i32,
             level: i32,
             window_bits: i32,
             max_out: i64|
             -> Result<Option<Rooted<AnyRef>>> {
                if (caller.data().host_cap_flags & HOST_CAP_NODE) == 0 {
                    return node_fail_i31(&mut caller, -7, "node:zlib unavailable");
                }
                let packed = (kind as u16 as u64)
                    | ((level as i16 as u16 as u64) << 16)
                    | ((window_bits as i16 as u16 as u64) << 32);
                let req = HostCallRequest {
                    op: HOST_OP_NODE_ZLIB_CREATE,
                    arg0: packed,
                    arg1: max_out as u64,
                    ..Default::default()
                };
                let host_call = caller.data().callbacks.host_call;
                let (resp, payload) = (host_call)(&req);
                if resp.status < 0 {
                    let msg = core::str::from_utf8(payload).unwrap_or("zlib create error");
                    return node_fail_i31(&mut caller, resp.status, msg);
                }
                let h = Arc::new(NodeZlibHandle {
                    ctx_id: AtomicU32::new(resp.out0 as u32),
                    host_call,
                });
                let ext = ExternRef::new(&mut caller, h)?;
                Ok(Some(AnyRef::convert_extern(&mut caller, ext)?))
            },
        )?;
    }

    if wanted(N, "zlib_push") {
        linker.func_wrap(
            N,
            "zlib_push",
            |mut caller: Caller<'_, UnikernelHostState>,
             handle: Option<Rooted<AnyRef>>,
             flush: i32,
             storage: Option<Rooted<AnyRef>>,
             offset: i32,
             length: i32|
             -> Result<Option<Rooted<AnyRef>>> {
                let Some(h) = handle else {
                    return node_fail_i31(&mut caller, -6, "zlib binding closed");
                };
                if h.is_i31(&caller)? {
                    return node_fail_i31(&mut caller, -6, "zlib binding closed");
                }
                let ext = ExternRef::convert_any(&mut caller, h)?;
                let Some(zh) = ext
                    .data(&caller)?
                    .and_then(|d| d.downcast_ref::<Arc<NodeZlibHandle>>())
                    .cloned()
                else {
                    return node_fail_i31(&mut caller, -6, "zlib binding closed");
                };
                let id = zh.ctx_id.load(Ordering::Relaxed);
                if id == 0 {
                    return node_fail_i31(&mut caller, -6, "zlib binding closed");
                }
                let data = read_guest_bytes(&mut caller, storage, offset, length, MAX_IO_BYTES)?;
                let req = HostCallRequest {
                    op: HOST_OP_NODE_ZLIB_PUSH,
                    arg0: u64::from(id),
                    arg1: flush as u32 as u64,
                    ..Default::default()
                };
                let (resp, payload) = host_call_buf(caller.data(), req, &data);
                if resp.status < 0 {
                    zh.ctx_id.store(0, Ordering::Relaxed);
                    let msg = core::str::from_utf8(payload).unwrap_or("zlib error");
                    return node_fail_i31(&mut caller, resp.status, msg);
                }
                if resp.out0 != 0 {
                    zh.ctx_id.store(0, Ordering::Relaxed);
                }
                alloc_guest_bytes(&mut caller, payload, storage)
            },
        )?;
    }

    if wanted(N, "zlib_close") {
        linker.func_wrap(
            N,
            "zlib_close",
            |mut caller: Caller<'_, UnikernelHostState>,
             handle: Option<Rooted<AnyRef>>|
             -> Result<()> {
                let Some(h) = handle else { return Ok(()) };
                if h.is_i31(&caller)? {
                    return Ok(());
                }
                let ext = ExternRef::convert_any(&mut caller, h)?;
                if let Some(zh) = ext
                    .data(&caller)?
                    .and_then(|d| d.downcast_ref::<Arc<NodeZlibHandle>>())
                    .cloned()
                {
                    let id = zh.ctx_id.swap(0, Ordering::Relaxed);
                    if id != 0 {
                        let req = HostCallRequest {
                            op: HOST_OP_NODE_ZLIB_CLOSE,
                            arg0: u64::from(id),
                            ..Default::default()
                        };
                        let _ = (caller.data().callbacks.host_call)(&req);
                    }
                }
                Ok(())
            },
        )?;
    }

    // --- `node:crypto` ---
    if wanted(N, "crypto_call") {
        linker.func_wrap(
            N,
            "crypto_call",
            |mut caller: Caller<'_, UnikernelHostState>,
             op: i32,
             handle: Option<Rooted<AnyRef>>,
             meta: Option<Rooted<AnyRef>>,
             meta_off: i32,
             meta_len: i32,
             a: Option<Rooted<AnyRef>>,
             a_off: i32,
             a_len: i32,
             b: Option<Rooted<AnyRef>>,
             b_off: i32,
             b_len: i32|
             -> Result<Option<Rooted<AnyRef>>> {
                if (caller.data().host_cap_flags & HOST_CAP_NODE) == 0 {
                    return node_fail_code_msg(
                        &mut caller,
                        "ERR_CRYPTO_UNAVAILABLE",
                        "node:crypto disabled",
                    );
                }
                if op == NODE_RANDOM_BYTES {
                    return node_random_in_guest(&mut caller, meta, meta_off, meta_len);
                }
                if let Some(result) = node_hash_in_guest(
                    &mut caller, op, handle, meta, meta_off, meta_len, a, a_off, a_len,
                )? {
                    return Ok(result);
                }
                let meta_bytes =
                    read_guest_bytes(&mut caller, meta, meta_off, meta_len, MAX_META_BYTES)?;
                let a_bytes = read_guest_bytes(&mut caller, a, a_off, a_len, MAX_IO_BYTES)?;
                let b_bytes = read_guest_bytes(&mut caller, b, b_off, b_len, MAX_IO_BYTES)?;

                let handle_id: u32 = if let Some(h) = handle {
                    if !h.is_i31(&caller)? {
                        let ext = ExternRef::convert_any(&mut caller, h)?;
                        ext.data(&caller)?
                            .and_then(|d| d.downcast_ref::<Arc<NodeCryptoHandle>>())
                            .map_or(0, |ch| ch.handle_id.load(Ordering::Relaxed))
                    } else {
                        0
                    }
                } else {
                    0
                };

                let mut packed =
                    Vec::with_capacity(meta_bytes.len() + a_bytes.len() + b_bytes.len());
                packed.extend_from_slice(&meta_bytes);
                packed.extend_from_slice(&a_bytes);
                packed.extend_from_slice(&b_bytes);

                let req = HostCallRequest {
                    op: HOST_OP_NODE_CRYPTO_CALL,
                    arg0: (op as u32 as u64) | (u64::from(handle_id) << 32),
                    arg1: (meta_bytes.len() as u64) | ((a_bytes.len() as u64) << 32),
                    arg2: b_bytes.len() as u64,
                    ..Default::default()
                };
                let host_call = caller.data().callbacks.host_call;
                let (resp, payload) = host_call_buf(caller.data(), req, &packed);
                let hint = a.or(b).or(meta);
                match resp.out0 {
                    0 => Ok(None), // Void
                    1 => Ok(Some(AnyRef::from_i31(
                        &mut caller,
                        I31::wrapping_i32(resp.out1 as i32),
                    ))),
                    2 => alloc_guest_bytes(&mut caller, payload, hint),
                    3 => {
                        let ch = Arc::new(NodeCryptoHandle {
                            handle_id: AtomicU32::new(resp.out1 as u32),
                            host_call,
                        });
                        let ext = ExternRef::new(&mut caller, ch)?;
                        Ok(Some(AnyRef::convert_extern(&mut caller, ext)?))
                    }
                    _ => {
                        let msg = core::str::from_utf8(payload)
                            .unwrap_or("ERR_CRYPTO_OPERATION_FAILED\ncrypto error");
                        caller.data_mut().node.set_last_error(String::from(msg));
                        Ok(Some(AnyRef::from_i31(
                            &mut caller,
                            I31::wrapping_i32(-1),
                        )))
                    }
                }
            },
        )?;
    }

    // --- `node:net` / `node:tls` / `node:fs` ---
    crate::net_sockets::link_node_tcp(linker, wanted)?;

    if wanted(N, "fs_call") {
        linker.func_wrap(
            N,
            "fs_call",
            |mut caller: Caller<'_, UnikernelHostState>,
             op: i32,
             meta: Option<Rooted<AnyRef>>,
             meta_off: i32,
             meta_len: i32,
             data: Option<Rooted<AnyRef>>,
             data_off: i32,
             data_len: i32|
             -> Result<Option<Rooted<AnyRef>>> {
                if op >= 100 {
                    return node_fail_code_msg(
                        &mut caller,
                        "ENOTSUP",
                        "ENOTSUP: native sqlite host not enabled",
                    );
                }
                let meta_bytes =
                    read_guest_bytes(&mut caller, meta, meta_off, meta_len, MAX_META_BYTES)?;
                if op == FS_OP_FD_READ
                    && let Some(res) = nvme_read_into(&mut caller, &meta_bytes, data, data_off, data_len)?
                {
                    return Ok(res);
                }
                let mut data_bytes =
                    read_guest_bytes(&mut caller, data, data_off, data_len, MAX_IO_BYTES)?;
                let hint = data.or(meta);

                // Ensure preopens are inspected so we know whether `/tmp` is host-mounted.
                WasiState::ensure_preopens(caller.data_mut());
                let use_guest_tmpfs = !caller.data().wasi.host_mounts_tmp();

                if let Some(res) = try_node_fs_nvme(&mut caller, op, &meta_bytes, &mut data_bytes, hint)? {
                    return Ok(res);
                }
                if use_guest_tmpfs {
                    if let Some(res) = try_node_fs_tmpfs(&mut caller, op, &meta_bytes, &data_bytes, hint)? {
                        return Ok(res);
                    }
                }

                if (caller.data().host_cap_flags & HOST_CAP_WASI_FS) == 0 {
                    return node_fail_code_msg(
                        &mut caller,
                        "EACCES",
                        "EACCES: filesystem capability disabled",
                    );
                }

                let mut packed = Vec::with_capacity(meta_bytes.len() + data_bytes.len());
                packed.extend_from_slice(&meta_bytes);
                packed.extend_from_slice(&data_bytes);
                let req = HostCallRequest {
                    op: HOST_OP_NODE_FS_CALL,
                    arg0: op as u32 as u64,
                    arg1: meta_bytes.len() as u64,
                    ..Default::default()
                };
                let (resp, payload) = host_call_buf(caller.data(), req, &packed);
                match resp.out0 {
                    0 => Ok(Some(AnyRef::from_i31(&mut caller, I31::wrapping_i32(0)))),
                    1 => alloc_guest_bytes(&mut caller, payload, hint),
                    _ => {
                        let msg = core::str::from_utf8(payload)
                            .unwrap_or("EACCES\nEACCES: permission denied");
                        caller.data_mut().node.set_last_error(String::from(msg));
                        Ok(Some(AnyRef::from_i31(
                            &mut caller,
                            I31::wrapping_i32(-1),
                        )))
                    }
                }
            },
        )?;
    }

    Ok(())
}

// `node:fs` native descriptor ops (`src/node_compat/mod_fs.js`): only NVMe
// paths open natively; anything else answers -1 so JS keeps its virtual fds.
const FS_OP_FD_OPEN: i32 = 10;
const FS_OP_FD_READ: i32 = 11;
const FS_OP_FD_WRITE: i32 = 12;
const FS_OP_FD_SYNC: i32 = 13;
const FS_OP_FD_CLOSE: i32 = 14;

fn nvme_err_to_posix(code: i32) -> (&'static str, &'static str) {
    match code {
        crate::wasi::EBADF => ("EBADF", "EBADF: bad file descriptor"),
        crate::wasi::EFBIG => ("EFBIG", "EFBIG: file too large"),
        crate::wasi::EIO => ("EIO", "EIO: i/o error"),
        crate::wasi::ENAMETOOLONG => ("ENAMETOOLONG", "ENAMETOOLONG: name too long"),
        crate::wasi::EXDEV => ("EXDEV", "EXDEV: cross-device link not permitted"),
        10 => ("EBUSY", "EBUSY: resource busy or locked"),
        c => wasi_err_to_posix(c),
    }
}

fn node_nvme_result(
    caller: &mut Caller<'_, UnikernelHostState>,
    r: core::result::Result<i32, i32>,
) -> Result<Option<Option<Rooted<AnyRef>>>> {
    Ok(Some(match r {
        Ok(v) => Some(AnyRef::from_i31(&mut *caller, I31::wrapping_i32(v))),
        Err(e) => {
            let (c, m) = nvme_err_to_posix(e);
            node_fail_code_msg(caller, c, m)?
        }
    }))
}

/// Parse up to three space-separated decimal integers (`"fd pos len"`).
fn parse_nvme_fd_meta(meta: &[u8]) -> Option<[i64; 3]> {
    let s = core::str::from_utf8(meta).ok()?;
    let mut out = [0i64; 3];
    for (i, part) in s.split(' ').enumerate() {
        *out.get_mut(i)? = part.parse().ok()?;
    }
    Some(out)
}

/// `readSync` fast path: `FS_OP_FD_READ` with a non-null `data` view over a
/// large (linear-memory, `LinearBytes`) buffer fills that view in place and
/// answers the byte count instead of a fresh byte array. Returning bytes
/// makes JS copy a GC array into linear memory, which Wasm can only do one
/// byte at a time (`fs_storage_copy_bytes`: 4 MiB in ~33 ms); this is one
/// host `memcpy`. `Ok(None)`: no target, or a GC-array target (JS copies
/// those with `array.copy`), so the call answers bytes as before.
fn nvme_read_into(
    caller: &mut Caller<'_, UnikernelHostState>,
    meta: &[u8],
    data: Option<Rooted<AnyRef>>,
    data_off: i32,
    data_len: i32,
) -> Result<Option<Option<Rooted<AnyRef>>>> {
    let Some(storage) = data else { return Ok(None) };
    if storage.as_array(&*caller)?.is_some() {
        return Ok(None);
    }
    let Ok(record) = storage.unwrap_struct(&*caller) else { return Ok(None) };
    ensure!(data_off >= 0 && data_len >= 0, "node I/O negative range");
    let address = record.field(&mut *caller, 0)?.unwrap_i32() as u32 as usize;
    let total = record.field(&mut *caller, 1)?.unwrap_i32() as u32 as usize;
    let Some([fd, pos, want]) = parse_nvme_fd_meta(meta) else {
        return node_nvme_result(caller, Err(crate::wasi::EINVAL));
    };
    let want = (want.max(0) as usize).min(data_len as usize).min(MAX_IO_BYTES);
    let start = data_off as usize;
    ensure!(start.checked_add(want).is_some_and(|end| end <= total), "node I/O linear range");
    let bytes = match crate::wasi::nvme_node_pread(caller.data_mut(), fd as i32, pos.max(0) as u64, want) {
        Ok(bytes) => bytes,
        Err(e) => return node_nvme_result(caller, Err(e)),
    };
    let memory = caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .ok_or_else(|| format_err!("missing runtime memory"))?;
    let at = address + start;
    memory
        .data_mut(&mut *caller)
        .get_mut(at..at + bytes.len())
        .ok_or_else(|| format_err!("node I/O linear bounds"))?
        .copy_from_slice(&bytes);
    node_nvme_result(caller, Ok(bytes.len() as i32))
}

/// 0-`VMEXIT` `node:fs` against the Ring-0 NVMe namespace (`/nvme` FAT32
/// volume, `/dev/nvme0n1`). `Ok(None)` = not an NVMe path (or no device).
fn try_node_fs_nvme(
    caller: &mut Caller<'_, UnikernelHostState>,
    op: i32,
    meta: &[u8],
    data: &mut [u8],
    hint: Option<Rooted<AnyRef>>,
) -> Result<Option<Option<Rooted<AnyRef>>>> {
    use crate::wasi::{NvmeMutation, NvmePath, nvme_classify};
    if (FS_OP_FD_READ..=FS_OP_FD_CLOSE).contains(&op) {
        let Some([fd, a, b]) = parse_nvme_fd_meta(meta) else {
            return node_nvme_result(caller, Err(crate::wasi::EINVAL));
        };
        let fd = fd as i32;
        let state = caller.data_mut();
        return match op {
            FS_OP_FD_READ => {
                let len = (b.max(0) as usize).min(MAX_IO_BYTES);
                match crate::wasi::nvme_node_pread(state, fd, a.max(0) as u64, len) {
                    Ok(bytes) => Ok(Some(alloc_guest_bytes(caller, &bytes, hint)?)),
                    Err(e) => node_nvme_result(caller, Err(e)),
                }
            }
            FS_OP_FD_WRITE => {
                // The request bytes are this call's own copy: DMA straight from them.
                let pos = (a >= 0).then_some(a as u64);
                let r = crate::wasi::nvme_node_pwrite(state, fd, pos, data).map(|n| n as i32);
                node_nvme_result(caller, r)
            }
            _ => {
                let rc = crate::wasi::nvme_node_sync_close(state, fd, op != FS_OP_FD_SYNC);
                node_nvme_result(caller, if rc == 0 { Ok(0) } else { Err(rc) })
            }
        };
    }
    let (raw, raw2, flag_a, flag_b, flags_str) = match op {
        1 | 4 | 6 | 9 => match core::str::from_utf8(meta) {
            Ok(r) => (String::from(r), None, false, false, None),
            Err(_) => return Ok(None),
        },
        2 | 3 | 5 => match parse_json_str_bool(meta) {
            Some((r, b)) => (r, None, b, false, None),
            None => return Ok(None),
        },
        7 => match parse_json_str_bool_bool(meta) {
            Some((r, a, b)) => (r, None, a, b, None),
            None => return Ok(None),
        },
        8 => match parse_json_str_str(meta) {
            Some((a, b)) => (a, Some(b), false, false, None),
            None => return Ok(None),
        },
        FS_OP_FD_OPEN => match parse_json_str_str(meta) {
            Some((a, f)) => (a, None, false, false, Some(f)),
            None => return node_nvme_result(caller, Err(crate::wasi::EINVAL)),
        },
        _ => return Ok(None),
    };
    let not_native = |caller: &mut Caller<'_, UnikernelHostState>| {
        if op == FS_OP_FD_OPEN {
            node_nvme_result(caller, Err(crate::wasi::ENOSYS))
        } else {
            Ok(None)
        }
    };
    let Ok(norm) = normalize_virtual_path(&raw) else {
        return not_native(caller);
    };
    let Some(target) = nvme_classify(&norm) else {
        return not_native(caller);
    };
    if crate::wasi::nvme_system(caller.data_mut()).is_none() {
        return not_native(caller);
    }
    let state = caller.data_mut();
    let r: core::result::Result<i32, i32> = match op {
        1 => match crate::wasi::nvme_node_read_file(state, &target, MAX_IO_BYTES) {
            Ok(bytes) => return Ok(Some(alloc_guest_bytes(caller, &bytes, hint)?)),
            Err(e) => Err(e),
        },
        2 => crate::wasi::nvme_node_write_file(state, &target, data, flag_a).map(|()| 0),
        3 => match target {
            NvmePath::Volume(p) => {
                crate::wasi::nvme_mutate(state, p, NvmeMutation::Mkdir { recursive: flag_a }).map(|()| 0)
            }
            _ if flag_a => Ok(0),
            _ => Err(crate::wasi::EEXIST),
        },
        4 => {
            let listed = match target {
                NvmePath::Volume(p) => crate::wasi::nvme_list(state, false, p),
                NvmePath::DevDir => crate::wasi::nvme_list(state, true, ""),
                NvmePath::Raw => Err(crate::wasi::ENOTDIR),
            };
            match listed {
                Ok(rows) => {
                    let mut json = String::from("[");
                    for (i, (name, _, ty)) in rows.iter().enumerate() {
                        if i > 0 {
                            json.push(',');
                        }
                        let bits: u8 = if *ty == crate::wasi::FILETYPE_DIRECTORY { 2 } else { 1 };
                        json.push('[');
                        push_json_str(&mut json, name);
                        let _ = write!(json, ",{bits}]");
                    }
                    json.push(']');
                    return Ok(Some(alloc_guest_bytes(caller, json.as_bytes(), hint)?));
                }
                Err(e) => Err(e),
            }
        }
        5 => match crate::wasi::nvme_node_stat(state, &target) {
            Ok((is_dir, is_blk, size, mtime, ctime)) => {
                let mode: u32 = if is_dir {
                    0o040755
                } else if is_blk {
                    0o060660
                } else {
                    0o100644
                };
                let is_file = !is_dir && !is_blk;
                let (m, c) = (mtime as f64 / 1e6, ctime as f64 / 1e6);
                let json = node_stat_json(is_file, is_dir, size, mode, [m, m, c]);
                return Ok(Some(alloc_guest_bytes(caller, json.as_bytes(), hint)?));
            }
            Err(e) => Err(e),
        },
        6 => match target {
            NvmePath::Volume(p) => crate::wasi::nvme_mutate(state, p, NvmeMutation::Unlink).map(|()| 0),
            _ => Err(crate::wasi::EPERM),
        },
        7 => match target {
            NvmePath::Volume(p) => {
                let r = if flag_a {
                    crate::wasi::nvme_mutate(state, p, NvmeMutation::RemoveAll)
                } else {
                    match crate::wasi::nvme_node_stat(state, &target) {
                        Ok((true, ..)) => crate::wasi::nvme_mutate(state, p, NvmeMutation::Rmdir),
                        Ok(_) => crate::wasi::nvme_mutate(state, p, NvmeMutation::Unlink),
                        Err(e) => Err(e),
                    }
                };
                match r {
                    Err(crate::wasi::ENOENT) if flag_b => Ok(0),
                    r => r.map(|()| 0),
                }
            }
            _ => Err(crate::wasi::EPERM),
        },
        8 => {
            let to = raw2.as_deref().map(normalize_virtual_path);
            match (target, to) {
                (NvmePath::Volume(from), Some(Ok(to))) => match nvme_classify(&to) {
                    Some(NvmePath::Volume(to)) => {
                        crate::wasi::nvme_mutate(state, from, NvmeMutation::Rename(to)).map(|()| 0)
                    }
                    _ => Err(crate::wasi::EXDEV),
                },
                (_, Some(Ok(_))) => Err(crate::wasi::EPERM),
                _ => Err(crate::wasi::EINVAL),
            }
        }
        9 => match crate::wasi::nvme_node_stat(state, &target) {
            Ok(_) => return Ok(Some(alloc_guest_bytes(caller, norm.as_bytes(), hint)?)),
            Err(e) => Err(e),
        },
        _ => crate::wasi::nvme_node_open(state, &target, flags_str.as_deref().unwrap_or("r")),
    };
    node_nvme_result(caller, r)
}

/// `node:fs` stat row: `[is_file, is_dir, is_sym, size, mode, atime, mtime, ctime, birthtime]` (ms).
fn node_stat_json(is_file: bool, is_dir: bool, size: u64, mode: u32, [a, m, c]: [f64; 3]) -> String {
    alloc::format!("[{is_file},{is_dir},false,{size},{mode},{a},{m},{c},{c}]")
}

/// Fast 0-`VMEXIT` `node:fs` execution against the guest's `/tmp` tmpfs.
/// Returns `Ok(Some(result))` if handled (target is `/tmp` or `/tmp/...`),
/// or `Ok(None)` if the target path is outside `/tmp` and should go to host `--dir`.
fn try_node_fs_tmpfs(
    caller: &mut Caller<'_, UnikernelHostState>,
    op: i32,
    meta: &[u8],
    data: &[u8],
    hint: Option<Rooted<AnyRef>>,
) -> Result<Option<Option<Rooted<AnyRef>>>> {
    let now = caller.data_mut().now_ns().max(0) as u64;
    match op {
        1 => {
            // READ_FILE: meta = raw path
            let Ok(raw) = core::str::from_utf8(meta) else {
                return Ok(None);
            };
            let Ok(norm) = normalize_virtual_path(raw) else {
                return Ok(None);
            };
            let Some(sub) = tmpfs_subpath(&norm) else {
                return Ok(None);
            };
            let bytes = match caller.data().wasi.tmpfs.get(sub) {
                Some(n) => match &n.kind {
                    TmpKind::File(b) => b.clone(),
                    TmpKind::Dir => {
                        return Ok(Some(node_fail_code_msg(
                            caller,
                            "EISDIR",
                            "EISDIR: illegal operation on a directory",
                        )?));
                    }
                },
                None => {
                    return Ok(Some(node_fail_code_msg(
                        caller,
                        "ENOENT",
                        "ENOENT: no such file or directory",
                    )?));
                }
            };
            Ok(Some(alloc_guest_bytes(caller, &bytes, hint)?))
        }
        2 => {
            // WRITE_FILE: meta = [path, append]
            let Some((raw, append)) = parse_json_str_bool(meta) else {
                return Ok(None);
            };
            let Ok(norm) = normalize_virtual_path(&raw) else {
                return Ok(None);
            };
            let Some(sub) = tmpfs_subpath(&norm) else {
                return Ok(None);
            };
            if sub.is_empty() {
                return Ok(Some(node_fail_code_msg(
                    caller,
                    "EISDIR",
                    "EISDIR: illegal operation on a directory",
                )?));
            }
            let oflags = if append { 1 } else { 1 | 8 }; // CREAT | (TRUNC if !append)
            if let Err(e) = caller.data_mut().wasi.tmpfs.open(sub, oflags, now) {
                let (c, m) = wasi_err_to_posix(e);
                return Ok(Some(node_fail_code_msg(caller, c, m)?));
            }
            let off = if append {
                match caller.data().wasi.tmpfs.get(sub) {
                    Some(n) => match &n.kind {
                        TmpKind::File(b) => b.len() as u64,
                        TmpKind::Dir => 0,
                    },
                    None => 0,
                }
            } else {
                0
            };
            if let Err(e) = caller.data_mut().wasi.tmpfs.write_at(sub, off, data, now) {
                let (c, m) = wasi_err_to_posix(e);
                return Ok(Some(node_fail_code_msg(caller, c, m)?));
            }
            Ok(Some(Some(AnyRef::from_i31(
                &mut *caller,
                I31::wrapping_i32(0),
            ))))
        }
        3 => {
            // MKDIR: meta = [path, recursive]
            let Some((raw, recursive)) = parse_json_str_bool(meta) else {
                return Ok(None);
            };
            let Ok(norm) = normalize_virtual_path(&raw) else {
                return Ok(None);
            };
            let Some(sub) = tmpfs_subpath(&norm) else {
                return Ok(None);
            };
            if let Err(e) = caller.data_mut().wasi.tmpfs.mkdir(sub, recursive, now) {
                let (c, m) = wasi_err_to_posix(e);
                return Ok(Some(node_fail_code_msg(caller, c, m)?));
            }
            Ok(Some(Some(AnyRef::from_i31(
                &mut *caller,
                I31::wrapping_i32(0),
            ))))
        }
        4 => {
            // READDIR: meta = raw path -> JSON [[name, bits], ...]
            let Ok(raw) = core::str::from_utf8(meta) else {
                return Ok(None);
            };
            let Ok(norm) = normalize_virtual_path(raw) else {
                return Ok(None);
            };
            let Some(sub) = tmpfs_subpath(&norm) else {
                return Ok(None);
            };
            let children = match caller.data().wasi.tmpfs.list_children(sub) {
                Ok(c) => c,
                Err(e) => {
                    let (c, m) = wasi_err_to_posix(e);
                    return Ok(Some(node_fail_code_msg(caller, c, m)?));
                }
            };
            let mut json = String::from("[");
            for (i, (name, _, ty)) in children.iter().enumerate() {
                if i > 0 {
                    json.push(',');
                }
                let bits: u8 = if *ty == crate::wasi::FILETYPE_DIRECTORY {
                    2
                } else {
                    1
                };
                json.push('[');
                push_json_str(&mut json, name);
                let _ = write!(json, ",{bits}]");
            }
            json.push(']');
            Ok(Some(alloc_guest_bytes(caller, json.as_bytes(), hint)?))
        }
        5 => {
            // STAT: meta = [path, follow] -> JSON [is_file, is_dir, is_sym, size, mode, atime, mtime, ctime, birthtime]
            let Some((raw, _follow)) = parse_json_str_bool(meta) else {
                return Ok(None);
            };
            let Ok(norm) = normalize_virtual_path(&raw) else {
                return Ok(None);
            };
            let Some(sub) = tmpfs_subpath(&norm) else {
                return Ok(None);
            };
            let Some(node) = caller.data().wasi.tmpfs.get(sub) else {
                return Ok(Some(node_fail_code_msg(
                    caller,
                    "ENOENT",
                    "ENOENT: no such file or directory",
                )?));
            };
            let (is_file, is_dir, size, mode) = match &node.kind {
                TmpKind::File(b) => (true, false, b.len() as u64, 0o100644u32),
                TmpKind::Dir => (false, true, 0u64, 0o040755u32),
            };
            let atime_ms = (node.atim as f64) / 1_000_000.0;
            let mtime_ms = (node.mtim as f64) / 1_000_000.0;
            let ctime_ms = (node.ctim as f64) / 1_000_000.0;
            let json = node_stat_json(is_file, is_dir, size, mode, [atime_ms, mtime_ms, ctime_ms]);
            Ok(Some(alloc_guest_bytes(caller, json.as_bytes(), hint)?))
        }
        6 => {
            // UNLINK: meta = raw path
            let Ok(raw) = core::str::from_utf8(meta) else {
                return Ok(None);
            };
            let Ok(norm) = normalize_virtual_path(raw) else {
                return Ok(None);
            };
            let Some(sub) = tmpfs_subpath(&norm) else {
                return Ok(None);
            };
            if let Err(e) = caller.data_mut().wasi.tmpfs.unlink(sub) {
                let (c, m) = wasi_err_to_posix(e);
                return Ok(Some(node_fail_code_msg(caller, c, m)?));
            }
            Ok(Some(Some(AnyRef::from_i31(
                &mut *caller,
                I31::wrapping_i32(0),
            ))))
        }
        7 => {
            // RM: meta = [path, recursive, force]
            let Some((raw, recursive, force)) = parse_json_str_bool_bool(meta) else {
                return Ok(None);
            };
            let Ok(norm) = normalize_virtual_path(&raw) else {
                return Ok(None);
            };
            let Some(sub) = tmpfs_subpath(&norm) else {
                return Ok(None);
            };
            if let Err(e) = caller.data_mut().wasi.tmpfs.rm(sub, recursive, force) {
                let (c, m) = wasi_err_to_posix(e);
                return Ok(Some(node_fail_code_msg(caller, c, m)?));
            }
            Ok(Some(Some(AnyRef::from_i31(
                &mut *caller,
                I31::wrapping_i32(0),
            ))))
        }
        8 => {
            // RENAME: meta = [from, to]
            let Some((r1, r2)) = parse_json_str_str(meta) else {
                return Ok(None);
            };
            let (Ok(n1), Ok(n2)) = (normalize_virtual_path(&r1), normalize_virtual_path(&r2))
            else {
                return Ok(None);
            };
            let (Some(s1), Some(s2)) = (tmpfs_subpath(&n1), tmpfs_subpath(&n2)) else {
                return Ok(None);
            };
            if let Err(e) = caller.data_mut().wasi.tmpfs.rename(s1, s2) {
                let (c, m) = wasi_err_to_posix(e);
                return Ok(Some(node_fail_code_msg(caller, c, m)?));
            }
            Ok(Some(Some(AnyRef::from_i31(
                &mut *caller,
                I31::wrapping_i32(0),
            ))))
        }
        9 => {
            // REALPATH: meta = raw path
            let Ok(raw) = core::str::from_utf8(meta) else {
                return Ok(None);
            };
            let Ok(norm) = normalize_virtual_path(raw) else {
                return Ok(None);
            };
            let Some(sub) = tmpfs_subpath(&norm) else {
                return Ok(None);
            };
            if caller.data().wasi.tmpfs.get(sub).is_none() {
                return Ok(Some(node_fail_code_msg(
                    caller,
                    "ENOENT",
                    "ENOENT: no such file or directory",
                )?));
            }
            Ok(Some(alloc_guest_bytes(caller, norm.as_bytes(), hint)?))
        }
        _ => Ok(None),
    }
}
