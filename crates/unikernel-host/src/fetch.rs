//! `#![no_std]` Async Outbound `fetch()` bridge over `HC_YIELD_ASYNC`.
//!
//! - Captures outbound `fetch()` requests from guest JS (`offscript:fetch::start`
//!   and `offscript:fetch::buffered`) without blocking inside the Wasm host call.
//! - After the current JS turn returns, [`pump_pending_fetches`] serializes each
//!   ready request into Slot 3 and yields with `HC_YIELD_ASYNC(desc_gpa)`.
//! - Because the pending `Promise`, async continuation closures, and `OwnedRooted`
//!   callback packet all live in Slot 3, the host VMM can capture an `L2` snapshot
//!   at `HC_YIELD_ASYNC`, **destroy the VM completely (`0` RAM while waiting)**,
//!   restore into a brand-new `WarmVm`, write the HTTP response to
//!   [`SLOT2_HOST_RESP_GPA`], and resume cleanly!
//! - With `FLAG_RING0_NET` set and a Ring-0 network backend installed
//!   ([`set_ring0_fetch`]; the kernel's `virtio-net` + `smoltcp` + `rustls`
//!   stack), each request is instead executed in the guest itself and its
//!   response delivered on the same microtask turn: 0 `HC_YIELD_ASYNC` and 0
//!   `HC_HOST_CALL` exits.

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ptr::read_volatile;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use offscript_unikernel_abi::{
    ASYNC_FETCH_REQ_MAGIC, ASYNC_FETCH_RESP_MAGIC, AsyncFetchRespHeader, AsyncFetchYieldDesc,
    ControlPage, FLAG_RING0_NET, HOST_CAP_FETCH, HOST_OP_CRYPTO_DIGEST, HostCallRequest, SLOT2_GPA,
    SLOT2_HOST_RESP_GPA, SLOT2_HOST_RESP_LEN,
};
use wasmtime::{
    AnyRef, ArrayRef, ArrayRefPre, AsContextMut, Caller, Instance, Linker, OwnedRooted, Result,
    RootScope, Rooted, Store, TypedFunc, bail, ensure, format_err,
};

use crate::UnikernelHostState;

const FETCH_UPLOAD_LIMIT: usize = 4 << 20;

type BytesArr = Option<Rooted<ArrayRef>>;
type DeliverFn = TypedFunc<(Rooted<AnyRef>, i32, BytesArr, BytesArr), ()>;

struct FetchBridge {
    runtime: Instance,
    deliver: DeliverFn,
    bytes: ArrayRefPre,
}

pub struct OutboundFetch {
    pub url: String,
    pub method: String,
    /// Alternating header name / value strings.
    pub headers: Vec<String>,
    pub body: Option<Vec<u8>>,
}

struct PendingEntry {
    id: u64,
    bridge: Arc<FetchBridge>,
    packet: OwnedRooted<AnyRef>,
    request: OutboundFetch,
    head_method: bool,
    awaiting_buffered_body: bool,
}

#[derive(Default)]
pub struct FetchState {
    bridge: Option<Arc<FetchBridge>>,
    entries: VecDeque<PendingEntry>,
}

impl FetchState {
    pub fn has_ready(&self) -> bool {
        self.entries.iter().any(|e| !e.awaiting_buffered_body)
    }

    fn pop_ready(&mut self) -> Option<PendingEntry> {
        let pos = self.entries.iter().position(|e| !e.awaiting_buffered_body)?;
        self.entries.remove(pos)
    }
}

fn get_bridge(c: &mut Caller<'_, UnikernelHostState>) -> Result<Arc<FetchBridge>> {
    let runtime = c.offscript_instance();
    if let Some(b) = &c.data().fetch.bridge {
        if b.runtime == runtime {
            return Ok(b.clone());
        }
    }
    let f = runtime
        .get_func(&mut *c, "offscript.fetch.deliver")
        .ok_or_else(|| format_err!("missing offscript.fetch.deliver export"))?;
    let ty = f
        .ty(&*c)
        .param(3)
        .ok_or_else(|| format_err!("missing deliver param 3"))?
        .unwrap_ref()
        .heap_type()
        .unwrap_concrete_array()
        .clone();
    let deliver = f.typed(&*c)?;
    let bytes = ArrayRefPre::new(&mut *c, ty);
    let b = Arc::new(FetchBridge {
        runtime,
        deliver,
        bytes,
    });
    c.data_mut().fetch.bridge = Some(b.clone());
    Ok(b)
}

fn unpack_request(mut bytes: &[u8]) -> Option<OutboundFetch> {
    fn word(bytes: &mut &[u8]) -> Option<usize> {
        let (head, rest) = bytes.split_at_checked(4)?;
        *bytes = rest;
        Some(u32::from_le_bytes(head.try_into().ok()?) as usize)
    }
    fn string(bytes: &mut &[u8]) -> Option<String> {
        let n = word(bytes)?;
        let (head, rest) = bytes.split_at_checked(n)?;
        *bytes = rest;
        Some(String::from(core::str::from_utf8(head).ok()?))
    }
    let header_count = word(&mut bytes)?;
    let (_flags, rest) = bytes.split_first()?;
    bytes = rest;
    let url = string(&mut bytes)?;
    let method = string(&mut bytes)?;
    // Skip mode, credentials, cache, redirect, referrer, referrer_policy, integrity, duplex.
    for _ in 0..8 {
        let _ = string(&mut bytes)?;
    }
    if header_count > bytes.len() / 4 || header_count % 2 != 0 {
        return None;
    }
    let mut headers = Vec::with_capacity(header_count);
    for _ in 0..header_count {
        headers.push(string(&mut bytes)?);
    }
    bytes.is_empty().then_some(OutboundFetch {
        url,
        method,
        headers,
        body: None,
    })
}

fn copy_bytes(c: &mut Caller<'_, UnikernelHostState>, value: Rooted<AnyRef>) -> Result<Vec<u8>> {
    let a = value.unwrap_array(&*c)?;
    let n = a.len(&*c)?;
    a.to_i8_vec_range(c, 0..n)
}

fn part_number(
    c: &mut impl AsContextMut<Data = UnikernelHostState>,
    part: Rooted<ArrayRef>,
    i: u32,
) -> Result<u32> {
    Ok(part
        .get(&mut *c, i)?
        .unwrap_anyref()
        .ok_or_else(|| format_err!("null part number"))?
        .unwrap_i31(&*c)?
        .get_u32())
}

fn with_storage(
    c: &mut impl AsContextMut<Data = UnikernelHostState>,
    runtime: Instance,
    memory: &mut Option<wasmtime::Memory>,
    storage: Rooted<AnyRef>,
    from: u32,
    n: u32,
    consume: impl FnOnce(&[u8]),
) -> Result<()> {
    let end = from
        .checked_add(n)
        .ok_or_else(|| format_err!("Fetch range overflow"))?;
    if let Some(array) = storage.as_array(&*c)? {
        return array.with_integer_bytes(c, from..end, consume);
    }
    let record = storage.unwrap_struct(&*c)?;
    let address = record.field(&mut *c, 0)?.unwrap_i32() as u32 as usize;
    ensure!(
        end <= record.field(&mut *c, 1)?.unwrap_i32() as u32,
        "invalid Fetch linear range"
    );
    if memory.is_none() {
        *memory = runtime.get_memory(&mut *c, "memory");
    }
    let memory = memory.ok_or_else(|| format_err!("missing runtime memory"))?;
    let bytes = memory
        .data(&*c)
        .get(address..)
        .and_then(|s| s.get(from as usize..end as usize))
        .ok_or_else(|| format_err!("invalid Fetch storage"))?;
    consume(bytes);
    Ok(())
}

fn visit_parts(
    c: &mut Caller<'_, UnikernelHostState>,
    list: Rooted<ArrayRef>,
    count: u32,
    mut consume: impl FnMut(&[u8]),
) -> Result<()> {
    let runtime = c.offscript_instance();
    let mut memory = None;
    for i in 0..count {
        let mut scope = RootScope::new(&mut *c);
        let part = list
            .get(&mut scope, i)?
            .unwrap_anyref()
            .ok_or_else(|| format_err!("null part"))?
            .unwrap_array(&scope)?;
        let storage = *part
            .get(&mut scope, 0)?
            .unwrap_anyref()
            .ok_or_else(|| format_err!("null part storage"))?;
        let offset = part_number(&mut scope, part, 1)?;
        let n = part_number(&mut scope, part, 2)?;
        with_storage(
            &mut scope,
            runtime,
            &mut memory,
            storage,
            offset,
            n,
            &mut consume,
        )?;
    }
    Ok(())
}

fn string_upload(c: &mut Caller<'_, UnikernelHostState>, desc: Rooted<ArrayRef>) -> Result<Vec<u8>> {
    let data = desc
        .get(&mut *c, 0)?
        .unwrap_anyref()
        .ok_or_else(|| format_err!("missing string data"))?
        .unwrap_array(&*c)?;
    let start = part_number(c, desc, 1)?;
    let count = part_number(c, desc, 2)?;
    let length = part_number(c, desc, 3)? as usize;
    let wide = part_number(c, desc, 4)? != 0;
    let range = start
        ..start
            .checked_add(count)
            .ok_or_else(|| format_err!("Fetch string overflow"))?;
    if !wide && length == count as usize {
        return data.to_i8_vec_range(c, range);
    }
    let mut out = String::with_capacity(length);
    if wide {
        data.with_i16_le_range(c, range, |bytes| {
            let units = bytes
                .chunks_exact(2)
                .map(|p| u16::from_le_bytes([p[0], p[1]]));
            out.extend(
                core::char::decode_utf16(units)
                    .map(|ch| ch.unwrap_or(core::char::REPLACEMENT_CHARACTER)),
            );
        })?;
    } else {
        data.with_i8_range(c, range, |bytes| {
            out.extend(bytes.iter().copied().map(char::from));
        })?;
    }
    Ok(out.into_bytes())
}

fn snapshot_upload(
    c: &mut Caller<'_, UnikernelHostState>,
    parts: Rooted<ArrayRef>,
) -> Result<Vec<u8>> {
    let list = parts
        .get(&mut *c, 0)?
        .unwrap_anyref()
        .ok_or_else(|| format_err!("missing snapshot list"))?
        .unwrap_array(&*c)?;
    let count = part_number(c, parts, 1)?;
    let size = part_number(c, parts, 2)? as usize;
    let mut out = Vec::with_capacity(size);
    visit_parts(c, list, count, |bytes| out.extend_from_slice(bytes))?;
    Ok(out)
}

fn buffered_upload(
    c: &mut Caller<'_, UnikernelHostState>,
    value: Rooted<AnyRef>,
) -> Result<Vec<u8>> {
    let state = value.unwrap_array(&*c)?;
    let counts = state
        .get(&mut *c, 2)?
        .unwrap_anyref()
        .ok_or_else(|| format_err!("missing buffered counts"))?
        .unwrap_array(&*c)?;
    let total = counts.get(&mut *c, 1)?.unwrap_i32() as usize;
    let mut bytes = Vec::with_capacity(total);
    let mut next = state.get(&mut *c, 0)?.unwrap_anyref().copied();
    while let Some(node) = next {
        let node = node.unwrap_array(&*c)?;
        let page = node
            .get(&mut *c, 1)?
            .unwrap_anyref()
            .ok_or_else(|| format_err!("missing buffered page"))?
            .unwrap_array(&*c)?;
        let n = (total - bytes.len()).min(page.len(&*c)? as usize) as u32;
        page.append_i8_range(&mut *c, 0..n, &mut bytes)?;
        next = node.get(&mut *c, 0)?.unwrap_anyref().copied();
    }
    Ok(bytes)
}

fn encode_base64_digest(digest: &[u8], out: &mut [u8; 88]) -> usize {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut n = 0;
    for part in digest.chunks(3) {
        let bits = (u32::from(part[0]) << 16)
            | (u32::from(*part.get(1).unwrap_or(&0)) << 8)
            | u32::from(*part.get(2).unwrap_or(&0));
        for i in 0..4 {
            out[n] = if i > part.len() {
                b'='
            } else {
                ABC[((bits >> (18 - 6 * i)) & 63) as usize]
            };
            n += 1;
        }
    }
    n
}

fn verify_integrity(
    mut c: Caller<'_, UnikernelHostState>,
    metadata_bytes: Option<Rooted<AnyRef>>,
    parts: Option<Rooted<AnyRef>>,
    count: u32,
    _size: f64,
) -> Result<i32> {
    let text = metadata_bytes
        .ok_or_else(|| format_err!("missing integrity metadata"))?
        .unwrap_array(&c)?;
    let n = text.len(&c)?;
    let meta = text.to_i8_vec_range(&mut c, 0..n)?;
    let mut strongest: u8 = 0;
    let mut candidates: Vec<(u8, &[u8])> = Vec::new();
    for token in meta.split(u8::is_ascii_whitespace) {
        if !token.iter().all(u8::is_ascii_graphic) {
            continue;
        }
        let Some(expr) = token.split(|&b| b == b'?').next() else {
            continue;
        };
        let Some(dash) = expr.iter().position(|&b| b == b'-') else {
            continue;
        };
        let alg = &expr[..dash];
        let hash_id = if alg.eq_ignore_ascii_case(b"sha256") {
            2u8
        } else if alg.eq_ignore_ascii_case(b"sha384") {
            3u8
        } else if alg.eq_ignore_ascii_case(b"sha512") {
            4u8
        } else {
            continue;
        };
        let val = &expr[dash + 1..];
        let end = val.iter().position(|&b| b == b'=').unwrap_or(val.len());
        if end == 0
            || val.len() - end > 2
            || !val[end..].iter().all(|&b| b == b'=')
            || !val[..end]
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_'))
        {
            continue;
        }
        strongest = strongest.max(hash_id);
        candidates.push((hash_id, val));
    }
    if strongest == 0 {
        return Ok(1);
    }
    let parts = parts
        .ok_or_else(|| format_err!("missing integrity body"))?
        .unwrap_array(&c)?;
    let mut body = Vec::new();
    visit_parts(&mut c, parts, count, |b| body.extend_from_slice(b))?;
    let host_call = c.data().callbacks.host_call;
    let req = HostCallRequest {
        op: HOST_OP_CRYPTO_DIGEST,
        arg0: u64::from(strongest),
        req_gpa: if body.is_empty() {
            0
        } else {
            body.as_ptr() as u64
        },
        req_len: body.len() as u32,
        ..Default::default()
    };
    let (resp, digest) = (host_call)(&req);
    if resp.status < 0 {
        return Ok(0);
    }
    let mut encoded = [0u8; 88];
    let elen = encode_base64_digest(digest, &mut encoded);
    let enc = &encoded[..elen];
    let matched = candidates.iter().any(|&(id, expected)| {
        if id != strongest {
            return false;
        }
        let actual = if expected.ends_with(b"=") {
            enc
        } else {
            enc.strip_suffix(b"==")
                .or_else(|| enc.strip_suffix(b"="))
                .unwrap_or(enc)
        };
        expected.len() == actual.len()
            && expected.iter().zip(actual).all(|(&e, &a)| {
                (match e {
                    b'-' => b'+',
                    b'_' => b'/',
                    _ => e,
                }) == a
            })
    });
    Ok(i32::from(matched))
}

pub fn link_fetch(
    linker: &mut Linker<UnikernelHostState>,
    wanted: &mut impl FnMut(&str, &str) -> bool,
) -> Result<()> {
    if wanted("offscript:fetch", "start") {
        linker.func_wrap(
            "offscript:fetch",
            "start",
            |mut c: Caller<'_, UnikernelHostState>,
             _realm: i64,
             meta: Option<Rooted<AnyRef>>,
             upload: Option<Rooted<AnyRef>>,
             callback: Option<Rooted<AnyRef>>,
             paged: i32|
             -> Result<f64> {
                static NEXT_ID: AtomicU64 = AtomicU64::new(1);
                if (c.data().host_cap_flags & HOST_CAP_FETCH) == 0 && ring0_fetch().is_none() {
                    return Ok(0.0);
                }
                let packed = meta
                    .ok_or_else(|| format_err!("missing Fetch metadata"))?
                    .unwrap_array(&c)?;
                let n = packed.len(&c)?;
                let Some(mut request) = packed.with_i8_range(&mut c, 0..n, unpack_request)? else {
                    return Ok(0.0);
                };
                let Some((scheme, _)) = request.url.split_once(':') else {
                    return Ok(0.0);
                };
                if !matches!(scheme, "http" | "https") {
                    return Ok(0.0);
                }
                let buffer_stream = paged >= 2;
                request.body = upload
                    .map(|u| {
                        if paged == 0 {
                            return copy_bytes(&mut c, u);
                        }
                        let descriptor = u.unwrap_array(&c)?;
                        match descriptor.len(&c)? {
                            3 => {
                                let storage = *descriptor
                                    .get(&mut c, 0)?
                                    .unwrap_anyref()
                                    .ok_or_else(|| format_err!("null slice storage"))?;
                                let offset = part_number(&mut c, descriptor, 1)?;
                                let n = part_number(&mut c, descriptor, 2)?;
                                let mut out = Vec::with_capacity(n as usize);
                                let runtime = c.offscript_instance();
                                with_storage(
                                    &mut c,
                                    runtime,
                                    &mut None,
                                    storage,
                                    offset,
                                    n,
                                    |bytes| out.extend_from_slice(bytes),
                                )?;
                                Ok(out)
                            }
                            4 => snapshot_upload(&mut c, descriptor),
                            5 => string_upload(&mut c, descriptor),
                            _ => bail!("invalid Fetch upload descriptor"),
                        }
                    })
                    .transpose()?;

                let bridge = get_bridge(&mut c)?;
                let packet = callback
                    .ok_or_else(|| format_err!("missing Fetch completion callback"))?
                    .to_owned_rooted(&mut c)?;
                let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
                let head_method = request.method == "HEAD";
                c.data_mut().fetch.entries.push_back(PendingEntry {
                    id,
                    bridge,
                    packet,
                    request,
                    head_method,
                    awaiting_buffered_body: buffer_stream,
                });
                Ok(if buffer_stream { -(id as f64) } else { id as f64 })
            },
        )?;
    }

    if wanted("offscript:fetch", "buffered") {
        linker.func_wrap(
            "offscript:fetch",
            "buffered",
            |mut c: Caller<'_, UnikernelHostState>,
             id: f64,
             pages: Option<Rooted<AnyRef>>|
             -> Result<i32> {
                let id = id as u64;
                let Some(pos) = c
                    .data()
                    .fetch
                    .entries
                    .iter()
                    .position(|e| e.id == id && e.awaiting_buffered_body)
                else {
                    return Ok(0);
                };
                let body = buffered_upload(
                    &mut c,
                    pages.ok_or_else(|| format_err!("missing upload pages"))?,
                )?;
                if let Some(entry) = c.data_mut().fetch.entries.get_mut(pos) {
                    entry.request.body = Some(body);
                    entry.awaiting_buffered_body = false;
                }
                Ok(1)
            },
        )?;
    }

    if wanted("offscript:fetch", "event") {
        linker.func_wrap(
            "offscript:fetch",
            "event",
            |mut c: Caller<'_, UnikernelHostState>, id: f64, op: i32, _wanted: i32| -> i32 {
                let id = id as u64;
                if let Some(pos) = c.data().fetch.entries.iter().position(|e| e.id == id) {
                    let awaiting = c.data().fetch.entries[pos].awaiting_buffered_body;
                    if awaiting {
                        if op == 4 {
                            c.data_mut().fetch.entries.remove(pos);
                        }
                        return 0;
                    }
                    if matches!(op, 1..=3) {
                        c.data_mut().fetch.entries.remove(pos);
                        return 1;
                    }
                }
                0
            },
        )?;
    }

    if wanted("offscript:fetch", "base") {
        linker.func_wrap(
            "offscript:fetch",
            "base",
            |_realm: i64| -> Option<Rooted<AnyRef>> { None },
        )?;
    }
    if wanted("offscript:fetch", "snapshot") {
        linker.func_wrap("offscript:fetch", "snapshot", |_realm: i64| -> i32 { -1 })?;
    }
    if wanted("offscript:fetch", "limit") {
        linker.func_wrap("offscript:fetch", "limit", |_realm: i64| -> i32 {
            FETCH_UPLOAD_LIMIT as i32
        })?;
    }
    if wanted("offscript:fetch", "local") {
        linker.func_wrap(
            "offscript:fetch",
            "local",
            |_realm: i64, _url: Option<Rooted<AnyRef>>| -> i32 { 0 },
        )?;
    }
    if wanted("offscript:fetch", "registry") {
        linker.func_wrap(
            "offscript:fetch",
            "registry",
            |_realm: i64, _reg: Option<Rooted<AnyRef>>, _add: i32| -> i32 { 1 },
        )?;
    }
    if wanted("offscript:fetch", "blob") {
        linker.func_wrap(
            "offscript:fetch",
            "blob",
            |_realm: i64,
             _url: Option<Rooted<AnyRef>>,
             _key: Option<Rooted<AnyRef>>|
             -> Option<Rooted<AnyRef>> { None },
        )?;
    }
    if wanted("offscript:fetch", "upload") {
        linker.func_wrap(
            "offscript:fetch",
            "upload",
            |_id: f64, _storage: Option<Rooted<AnyRef>>, _offset: i32, _n: i32| {},
        )?;
    }
    if wanted("offscript:fetch", "integrity") {
        linker.func_wrap("offscript:fetch", "integrity", verify_integrity)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Ring-0 network backend (`FLAG_RING0_NET`)
// ---------------------------------------------------------------------------

/// A response produced inside the guest by the Ring-0 network stack.
pub struct Ring0FetchResponse {
    pub status: u16,
    pub status_text: String,
    /// Final URL (after redirects).
    pub url: String,
    pub redirected: bool,
    /// Lower-case header names, in wire order.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// Executes one request to completion in Ring 0; `None` is a network error
/// (the `fetch()` promise rejects with a `TypeError`).
pub type Ring0FetchFn = fn(&OutboundFetch) -> Option<Ring0FetchResponse>;

/// Installed backend as a `fn` address (`0` = none). Zero-initialized, so it
/// lives in `.bss` and costs non-network VMs nothing.
static RING0_FETCH: AtomicUsize = AtomicUsize::new(0);

/// Install (or remove) the Ring-0 fetch backend. Requests use it only while
/// `ControlPage::flags` has [`FLAG_RING0_NET`].
pub fn set_ring0_fetch(f: Option<Ring0FetchFn>) {
    RING0_FETCH.store(f.map_or(0, |f| f as usize), Ordering::Release);
}

fn ring0_fetch() -> Option<Ring0FetchFn> {
    let flags = unsafe { read_volatile(&raw const (*(SLOT2_GPA as *const ControlPage)).flags) };
    if flags & FLAG_RING0_NET == 0 {
        return None;
    }
    match RING0_FETCH.load(Ordering::Acquire) {
        0 => None,
        // SAFETY: only `set_ring0_fetch` stores non-zero values, each a valid `Ring0FetchFn`.
        f => Some(unsafe { core::mem::transmute::<usize, Ring0FetchFn>(f) }),
    }
}

/// Offscript's `FetchHead::metadata()` wire format (byte-identical to the
/// VMM's `encode_fetch_head_metadata`): flags (`redirected` = bit 2, has-URL
/// = bit 3), `u16` status, then length-prefixed status text, URL and header
/// name/value pairs (`set-cookie` filtered, as for any `fetch()` response).
pub fn encode_fetch_head_metadata(resp: &Ring0FetchResponse, out: &mut Vec<u8>) {
    fn field(out: &mut Vec<u8>, s: &str) {
        out.extend_from_slice(&(s.len() as u32).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }
    out.clear();
    out.push((u8::from(resp.redirected) << 2) | (1 << 3));
    out.extend_from_slice(&resp.status.to_le_bytes());
    field(out, &resp.status_text);
    field(out, &resp.url);
    for (k, v) in &resp.headers {
        if k.eq_ignore_ascii_case("set-cookie") || k.eq_ignore_ascii_case("set-cookie2") {
            continue;
        }
        field(out, k);
        field(out, v);
    }
}

fn serialize_outbound_fetch(req: &OutboundFetch) -> Vec<u8> {
    let pair_count = req.headers.len() / 2;
    let body_len = req.body.as_ref().map_or(0, Vec::len);
    let cap = 16
        + req.url.len()
        + req.method.len()
        + req.headers.iter().map(|s| 4 + s.len()).sum::<usize>()
        + body_len;
    let mut out = Vec::with_capacity(cap);
    out.extend_from_slice(&(req.url.len() as u32).to_le_bytes());
    out.extend_from_slice(req.url.as_bytes());
    out.extend_from_slice(&(req.method.len() as u32).to_le_bytes());
    out.extend_from_slice(req.method.as_bytes());
    out.extend_from_slice(&(pair_count as u32).to_le_bytes());
    for i in 0..pair_count {
        let name = &req.headers[i * 2];
        let val = &req.headers[i * 2 + 1];
        out.extend_from_slice(&(name.len() as u32).to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&(val.len() as u32).to_le_bytes());
        out.extend_from_slice(val.as_bytes());
    }
    match &req.body {
        Some(b) => {
            out.extend_from_slice(&[1u8, 0, 0, 0]);
            out.extend_from_slice(&(b.len() as u32).to_le_bytes());
            out.extend_from_slice(b);
        }
        None => {
            out.extend_from_slice(&[0u8; 8]);
        }
    }
    out
}

/// Pump all pending outbound `fetch()` requests by yielding via `HC_YIELD_ASYNC`
/// and delivering each host-provided response from [`SLOT2_HOST_RESP_GPA`] back
/// into the guest runtime (`offscript.fetch.deliver` + `func/fs_promise_drain`).
pub fn pump_pending_fetches(
    store: &mut Store<UnikernelHostState>,
    runtime_inst: &Instance,
) -> Result<()> {
    if !store.data().fetch.has_ready() {
        return Ok(());
    }
    let drain = runtime_inst
        .get_func(&mut *store, "func/fs_promise_drain")
        .and_then(|f| f.typed::<(), ()>(&*store).ok());
    let ring0 = ring0_fetch();
    let mut meta_buf = Vec::new();

    while let Some(pending) = store.data_mut().fetch.pop_ready() {
        if let Some(run) = ring0 {
            // In-guest DNS + TCP + TLS + HTTP/1.1: no VM exit for the host.
            match run(&pending.request) {
                Some(resp) => {
                    encode_fetch_head_metadata(&resp, &mut meta_buf);
                    let body = (!pending.head_method && !matches!(resp.status, 204 | 205 | 304))
                        .then_some(&resp.body[..]);
                    deliver(store, &pending, 1, Some(&meta_buf), body)?;
                }
                None => deliver(store, &pending, 0, None, None)?,
            }
            if let Some(ref drain_fn) = drain {
                drain_fn.call(&mut *store, ())?;
            }
            continue;
        }

        let payload = serialize_outbound_fetch(&pending.request);
        let desc = AsyncFetchYieldDesc {
            magic: ASYNC_FETCH_REQ_MAGIC,
            flags: 0,
            fetch_id: pending.id,
            payload_gpa: payload.as_ptr() as u64,
            payload_len: payload.len() as u32,
            _pad: 0,
        };
        let yield_fn = store.data().callbacks.yield_async;
        // Cooperative `HC_YIELD_ASYNC` exit! Host may fulfill synchronously OR capture
        // an `L2` snapshot, destroy the VM completely, and resume a brand-new `WarmVm`
        // right at the instruction immediately following this `OUT dx, eax`.
        (yield_fn)((&desc as *const AsyncFetchYieldDesc) as u32);

        // Read delivered HTTP response from Slot 2 (`SLOT2_HOST_RESP_GPA`).
        let hdr = unsafe { read_volatile(SLOT2_HOST_RESP_GPA as *const AsyncFetchRespHeader) };
        let hdr_size = core::mem::size_of::<AsyncFetchRespHeader>();
        let max_payload = (SLOT2_HOST_RESP_LEN as usize).saturating_sub(hdr_size);

        let (mode, meta_slice, body_slice): (i32, Option<&[u8]>, Option<&[u8]>) =
            if hdr.magic == ASYNC_FETCH_RESP_MAGIC && hdr.fetch_id == pending.id && hdr.mode == 1 {
                let mlen = hdr.head_meta_len as usize;
                let blen = hdr.body_len as usize;
                if mlen.checked_add(blen).is_some_and(|tot| tot <= max_payload) {
                    let base = (SLOT2_HOST_RESP_GPA as usize + hdr_size) as *const u8;
                    let meta = unsafe { core::slice::from_raw_parts(base, mlen) };
                    let body = if hdr.has_body != 0 && !pending.head_method {
                        Some(unsafe { core::slice::from_raw_parts(base.add(mlen), blen) })
                    } else {
                        None
                    };
                    (1, Some(meta), body)
                } else {
                    (0, None, None)
                }
            } else {
                (0, None, None)
            };

        deliver(store, &pending, mode, meta_slice, body_slice)?;

        if let Some(ref drain_fn) = drain {
            drain_fn.call(&mut *store, ())?;
        }
    }
    Ok(())
}

/// Hand one completed request to `offscript.fetch.deliver` (`mode` 1 =
/// response with `meta` + optional body, 0 = network error).
fn deliver(
    store: &mut Store<UnikernelHostState>,
    pending: &PendingEntry,
    mode: i32,
    meta: Option<&[u8]>,
    body: Option<&[u8]>,
) -> Result<()> {
    let mut scope = RootScope::new(&mut *store);
    let mut ctx = scope.as_context_mut();
    let packet = pending.packet.to_rooted(&mut ctx);
    let meta_arr = match meta {
        Some(m) => Some(ArrayRef::new_from_i8_slice(
            &mut ctx,
            &pending.bridge.bytes,
            m,
        )?),
        None => None,
    };
    let body_arr = match body {
        Some(b) => Some(ArrayRef::new_from_i8_slice(
            &mut ctx,
            &pending.bridge.bytes,
            b,
        )?),
        None => None,
    };
    pending
        .bridge
        .deliver
        .call(&mut ctx, (packet, mode, meta_arr, body_arr))
}
