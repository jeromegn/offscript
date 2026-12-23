//! The host owns network I/O. Guest object identity, streams and promises stay in Wasm.
#[path = "host_fetch/blob.rs"]
mod blob;
#[cfg(not(offscript_compact))]
mod guest;
#[path = "host_fetch/integrity.rs"]
mod integrity;
#[path = "host_fetch/upload.rs"]
mod upload;
use crate::embedding::{Host, RealmId};
#[cfg(not(offscript_compact))]
pub(crate) use guest::configure;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
pub use upload::{FetchUpload, pull_fetch_upload};
use wasmtime::{
    AnyRef, ArrayRef, ArrayRefPre, AsContextMut, Caller, Instance, Linker, OwnedRooted, RootScope,
    Rooted, TypedFunc,
};

/// Opaque, process-unique ticket. Late completions may safely reach a retired Store's replacement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FetchId(u64);

impl FetchId {
    #[cfg(test)]
    pub(crate) fn from_raw(id: u64) -> Self {
        Self(id)
    }
}

/// The author-supplied scheduling hint. The host selects the actual priority.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FetchPriority {
    #[default]
    Auto,
    High,
    Low,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchRequest {
    pub url: String,
    pub method: String,
    /// Alternating normalized Request header names and values, including any
    /// body-derived Content-Type. The host supplies HTTP defaults and framing.
    pub headers: Vec<String>,
    pub mode: String,
    pub credentials: String,
    pub cache: String,
    pub redirect: String,
    pub referrer: String,
    pub referrer_policy: String,
    pub integrity: String,
    pub keepalive: bool,
    pub duplex: String,
    #[serde(default)]
    pub priority: FetchPriority,
    #[serde(skip)]
    pub body: Option<Vec<u8>>,
    /// A present body whose Fetch source is null, including after buffering or cloning.
    #[serde(skip)]
    pub body_source_is_stream: bool,
    /// The host accepted incremental delivery and can grant upload credit.
    #[serde(skip)]
    pub streaming_body: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FetchKind {
    Basic,
    Cors,
    Opaque,
    OpaqueRedirect,
}

#[derive(Debug)]
pub struct FetchHead {
    pub kind: FetchKind,
    pub status: u16,
    pub status_text: String,
    /// Final URL. None uses the request URL.
    pub url: Option<String>,
    pub redirected: bool,
    /// For CORS the host applies the safelist and exposed-header policy first.
    pub headers: Vec<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchEvent {
    /// One nonempty chunk of at most this many bytes may be sent.
    Pull(usize),
    Aborted,
    Cancelled,
    Collected,
    Retired,
}

#[derive(Debug)]
pub enum FetchReply<'a> {
    /// Complete, buffered answer. None and an empty slice have distinct Fetch semantics.
    Complete(FetchHead, Option<&'a [u8]>),
    Head(FetchHead),
    Chunk(&'a [u8]),
    End,
    NetworkError,
}

const MAX_CHUNK: usize = 64 * 1024;
type Bytes = Option<Rooted<ArrayRef>>;
type Deliver = TypedFunc<(Rooted<AnyRef>, i32, Bytes, Bytes), ()>;
struct Bridge {
    runtime: Instance,
    deliver: Deliver,
    bytes: ArrayRefPre,
}
struct Entry {
    bridge: Arc<Bridge>,
    packet: OwnedRooted<AnyRef>,
    realm: RealmId,
    buffered_request: Option<Box<FetchRequest>>,
    upload: Option<Box<upload::Upload>>,
    head_method: bool,
    streaming: bool,
    credit: usize,
}
#[derive(Default)]
pub(crate) struct Pending {
    // One cached ABI, no GC roots. The tree frees empty nodes as requests leave.
    bridge: Option<Arc<Bridge>>,
    entries: BTreeMap<FetchId, Entry>,
    registries: Vec<blob::Registry>,
    blob_lookup: Option<Box<blob::CachedLookup>>,
}
impl Pending {
    pub(crate) fn diagnostic_roots(&self, label: &mut impl FnMut(&AnyRef, String)) {
        for (id, entry) in &self.entries {
            label(&entry.packet, format!("pending fetch {} packet (host realm ID {})", id.0, entry.realm));
        }
        for registry in &self.registries { registry.diagnostic_root(label); }
    }
}

#[cfg(test)]
impl Pending {
    pub(crate) fn active_count(&self) -> usize {
        self.entries.len()
    }
}

fn bridge<T: Host>(c: &mut Caller<'_, T>) -> wasmtime::Result<Arc<Bridge>> {
    let runtime = c.offscript_instance();
    let state = c.data_mut().offscript_mut().init_fetches();
    if let Some(b) = &state.bridge {
        if b.runtime == runtime {
            return Ok(b.clone());
        }
    }
    let f = runtime
        .get_cached_func(&mut *c, export_key!("offscript.fetch.deliver"))
        .ok_or_else(|| wasmtime::format_err!("missing Fetch completion"))?;
    let ty = f
        .ty(&*c)
        .param(3)
        .unwrap()
        .unwrap_ref()
        .heap_type()
        .unwrap_concrete_array()
        .clone();
    let b = Arc::new(Bridge {
        runtime,
        deliver: f.typed(&*c)?,
        bytes: ArrayRefPre::new(&mut *c, ty),
    });
    c.data_mut()
        .offscript_mut()
        .pending_fetches()
        .unwrap()
        .bridge = Some(b.clone());
    Ok(b)
}
fn copy_bytes<T: Host>(c: &mut Caller<'_, T>, value: Rooted<AnyRef>) -> wasmtime::Result<Vec<u8>> {
    let a = value.unwrap_array(&*c)?;
    let n = a.len(&*c)?;
    c.data_mut().runtime_charge(n as usize)?;
    a.to_i8_vec_range(c, 0..n)
}
// Blob parts are immutable packed GC arrays or private, sentinel-owned linear ranges.
fn with_storage<T: Host>(
    c: &mut impl AsContextMut<Data = T>,
    runtime: Instance,
    memory: &mut Option<wasmtime::Memory>,
    storage: Rooted<AnyRef>,
    from: u32,
    n: u32,
    consume: impl FnOnce(&[u8]),
) -> wasmtime::Result<()> {
    let end = from
        .checked_add(n)
        .ok_or_else(|| wasmtime::format_err!("Fetch range overflow"))?;
    if let Some(array) = storage.as_array(&*c)? {
        return array.with_integer_bytes(c, from..end, consume);
    }
    if let Some(slot) = storage.as_i31(&*c)? {
        let backing = crate::external_buffers::backing_memory(c, runtime, slot.get_u32())
            .ok_or_else(|| wasmtime::format_err!("missing external buffer"))?;
        let bytes = backing
            .data(&*c)
            .get(from as usize..end as usize)
            .ok_or_else(|| wasmtime::format_err!("external upload range"))?;
        consume(bytes);
        return Ok(());
    }
    let record = storage.unwrap_struct(&*c)?;
    let address = record.field(&mut *c, 0)?.unwrap_i32() as u32 as usize;
    wasmtime::ensure!(
        end <= record.field(&mut *c, 1)?.unwrap_i32() as u32,
        "invalid Fetch linear range"
    );
    if memory.is_none() {
        *memory = runtime.get_cached_memory(&mut *c, export_key!("memory"));
    }
    let memory = memory.ok_or_else(|| wasmtime::format_err!("missing runtime memory"))?;
    let bytes = memory
        .data(&*c)
        .get(address..)
        .and_then(|s| s.get(from as usize..end as usize))
        .ok_or_else(|| wasmtime::format_err!("invalid Fetch storage"))?;
    consume(bytes);
    Ok(())
}
fn part_number<T: Host>(
    c: &mut impl AsContextMut<Data = T>,
    part: Rooted<ArrayRef>,
    i: u32,
) -> wasmtime::Result<u32> {
    Ok(part
        .get(&mut *c, i)?
        .unwrap_anyref()
        .unwrap()
        .unwrap_i31(&*c)?
        .get_u32())
}
fn string_upload<T: Host>(
    c: &mut Caller<'_, T>,
    descriptor: Rooted<ArrayRef>,
) -> wasmtime::Result<Vec<u8>> {
    let data = descriptor
        .get(&mut *c, 0)?
        .unwrap_anyref()
        .unwrap()
        .unwrap_array(&*c)?;
    let start = part_number(c, descriptor, 1)?;
    let count = part_number(c, descriptor, 2)?;
    let length = part_number(c, descriptor, 3)? as usize;
    let wide = part_number(c, descriptor, 4)? != 0;
    let range = start
        ..start
            .checked_add(count)
            .ok_or_else(|| wasmtime::format_err!("Fetch string overflow"))?;
    c.data_mut().runtime_charge(length)?;
    if !wide && length == count as usize {
        return data.to_i8_vec_range(c, range);
    }
    let mut out = String::with_capacity(length);
    if wide {
        data.with_i16_le_range(c, range, |bytes| {
            let units = bytes
                .chunks_exact(2)
                .map(|p| u16::from_le_bytes([p[0], p[1]]));
            out.extend(char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)));
        })?;
    } else {
        data.with_i8_range(c, range, |bytes| {
            out.extend(bytes.iter().copied().map(char::from))
        })?;
    }
    Ok(out.into_bytes())
}
fn snapshot_upload<T: Host>(
    c: &mut Caller<'_, T>,
    parts: Rooted<ArrayRef>,
) -> wasmtime::Result<Vec<u8>> {
    let list = parts
        .get(&mut *c, 0)?
        .unwrap_anyref()
        .unwrap()
        .unwrap_array(&*c)?;
    let count = part_number(c, parts, 1)?;
    let size = part_number(c, parts, 2)? as usize;
    c.data_mut().runtime_charge(size)?;
    let mut out = Vec::with_capacity(size);
    visit_parts(c, list, count, |bytes| out.extend_from_slice(bytes))?;
    Ok(out)
}
fn visit_parts<T: Host>(
    c: &mut Caller<'_, T>,
    list: Rooted<ArrayRef>,
    count: u32,
    mut consume: impl FnMut(&[u8]),
) -> wasmtime::Result<()> {
    let runtime = c.offscript_instance();
    let mut memory = None;
    for i in 0..count {
        let mut scope = RootScope::new(&mut *c);
        let part = list
            .get(&mut scope, i)?
            .unwrap_anyref()
            .unwrap()
            .unwrap_array(&scope)?;
        let storage = *part.get(&mut scope, 0)?.unwrap_anyref().unwrap();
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
// Guest pages form a forward list. Their combined capacity is at most the
// realm's limit. A single exact reservation moves the initialized ranges out.
fn buffered_upload<T: Host>(
    c: &mut Caller<'_, T>,
    value: Rooted<AnyRef>,
) -> wasmtime::Result<Vec<u8>> {
    let state = value.unwrap_array(&*c)?;
    let counts = state
        .get(&mut *c, 2)?
        .unwrap_anyref()
        .unwrap()
        .unwrap_array(&*c)?;
    let total = counts.get(&mut *c, 1)?.unwrap_i32() as usize;
    c.data_mut().runtime_charge(total)?;
    let mut bytes = Vec::with_capacity(total);
    let mut next = state.get(&mut *c, 0)?.unwrap_anyref().copied();
    while let Some(node) = next {
        let node = node.unwrap_array(&*c)?;
        let page = node
            .get(&mut *c, 1)?
            .unwrap_anyref()
            .unwrap()
            .unwrap_array(&*c)?;
        let n = (total - bytes.len()).min(page.len(&*c)? as usize) as u32;
        page.append_i8_range(&mut *c, 0..n, &mut bytes)?;
        next = node.get(&mut *c, 0)?.unwrap_anyref().copied();
    }
    Ok(bytes)
}
pub(crate) fn link<T: Host>(linker: &mut Linker<T>) -> wasmtime::Result<()> {
    linker.func_wrap("offscript:fetch", "integrity", integrity::verify::<T>)?;
    blob::link(linker)?;
    upload::link(linker)?;
    linker.func_wrap(
        "offscript:fetch",
        "start",
        |mut c: Caller<'_, T>,
         realm: i64,
         meta: Option<Rooted<AnyRef>>,
         upload: Option<Rooted<AnyRef>>,
         callback: Option<Rooted<AnyRef>>,
         paged: i32|
         -> wasmtime::Result<f64> {
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let packed = meta
                .ok_or_else(|| wasmtime::format_err!("missing Fetch metadata"))?
                .unwrap_array(&c)?;
            let n = packed.len(&c)?;
            c.data_mut().runtime_charge(n as usize)?;
            let Some(mut request) = packed.with_i8_range(&mut c, 0..n, FetchRequest::unpack)?
            else {
                return Ok(0.);
            };
            // The URL parser already normalized the scheme. Borrow it from the
            // dispatch record before taking a ticket or touching upload storage.
            let Some((scheme, _)) = request.url.split_once(':') else { return Ok(0.) };
            if !matches!(scheme, "http" | "https") && !c.data().allow_fetch_scheme(realm as u64, scheme) {
                return Ok(0.);
            }
            request.body_source_is_stream = paged == 2;
            request.streaming_body = request.body_source_is_stream
                && c.data().stream_fetch_upload(realm as u64, &request);
            let buffer = paged >= 2 && !request.streaming_body;
            request.body = upload
                .map(|u| {
                    if paged == 0 {
                        return copy_bytes(&mut c, u);
                    }
                    let descriptor = u.unwrap_array(&c)?;
                    match descriptor.len(&c)? {
                        3 => {
                            let storage = *descriptor.get(&mut c, 0)?.unwrap_anyref().unwrap();
                            let offset = part_number(&mut c, descriptor, 1)?;
                            let n = part_number(&mut c, descriptor, 2)?;
                            c.data_mut().runtime_charge(n as usize)?;
                            let mut out = Vec::with_capacity(n as usize);
                            let runtime = c.offscript_instance();
                            with_storage(
                                &mut c, runtime, &mut None, storage, offset, n, |bytes| out.extend_from_slice(bytes),
                            )?;
                            Ok(out)
                        }
                        4 => snapshot_upload(&mut c, descriptor),
                        5 => string_upload(&mut c, descriptor),
                        _ => wasmtime::bail!("invalid Fetch upload descriptor"),
                    }
                })
                .transpose()?;
            let mut entry = Entry {
                bridge: bridge(&mut c)?,
                packet: callback
                    .ok_or_else(|| wasmtime::format_err!("missing Fetch completion"))?
                    .to_owned_rooted(&mut c)?,
                realm: realm as u64,
                buffered_request: None,
                upload: request.streaming_body.then(Box::default),
                head_method: request.method == "HEAD",
                streaming: false,
                credit: 0,
            };
            let id = NEXT
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    (n < (1 << 53)).then_some(n + 1)
                })
                .map_err(|_| wasmtime::format_err!("fetch ticket space exhausted"))?;
            if buffer {
                entry.buffered_request = Some(Box::new(request));
            } else if !c.data_mut().start_fetch(realm as u64, FetchId(id), request) {
                return Ok(0.);
            }
            c.data_mut()
                .offscript_mut()
                .pending_fetches()
                .unwrap()
                .entries
                .insert(FetchId(id), entry);
            Ok(if buffer { -(id as f64) } else { id as f64 })
        },
    )?;
    linker.func_wrap(
        "offscript:fetch",
        "buffered",
        |mut c: Caller<'_, T>, id: f64, pages: Option<Rooted<AnyRef>>| -> wasmtime::Result<i32> {
            let id = FetchId(id as u64);
            let Some(entry) = c
                .data_mut()
                .offscript_mut()
                .pending_fetches()
                .and_then(|p| p.entries.get_mut(&id))
            else {
                return Ok(0);
            };
            let Some(mut request) = entry.buffered_request.take() else {
                return Ok(0);
            };
            let realm = entry.realm;
            // Remove before copying so an interrupted transfer releases its roots.
            let entry = c
                .data_mut()
                .offscript_mut()
                .pending_fetches()
                .unwrap()
                .entries
                .remove(&id)
                .unwrap();
            request.body = Some(buffered_upload(
                &mut c,
                pages.ok_or_else(|| wasmtime::format_err!("missing upload pages"))?,
            )?);
            if !c.data_mut().start_fetch(realm, id, *request) {
                return Ok(0);
            }
            c.data_mut()
                .offscript_mut()
                .pending_fetches()
                .unwrap()
                .entries
                .insert(id, entry);
            Ok(1)
        },
    )?;
    linker.func_wrap(
        "offscript:fetch",
        "event",
        |mut c: Caller<'_, T>, id: f64, op: i32, wanted: i32| -> i32 {
            let id = FetchId(id as u64);
            let Some(p) = c.data_mut().offscript_mut().pending_fetches() else {
                return 0;
            };
            let Some(e) = p.entries.get_mut(&id) else {
                return 0;
            };
            let realm = e.realm;
            if e.buffered_request.is_some() {
                if op == 4 {
                    p.entries.remove(&id);
                }
                return 0;
            }
            let event = match op {
                0 if e.streaming && e.credit == 0 && (1..=MAX_CHUNK as i32).contains(&wanted) => {
                    e.credit = wanted as usize;
                    FetchEvent::Pull(e.credit)
                }
                1 => FetchEvent::Aborted,
                2 => FetchEvent::Cancelled,
                3 => FetchEvent::Collected,
                _ => return 0,
            };
            if op != 0 {
                p.entries.remove(&id);
            }
            c.data_mut().fetch_event(realm, id, event);
            1
        },
    )?;
    linker.func_wrap(
        "offscript:fetch",
        "base",
        |mut c: Caller<'_, T>, realm: i64| -> wasmtime::Result<Option<Rooted<AnyRef>>> {
            let Some(url) = c.data().fetch_base_url(realm as u64) else {
                return Ok(None);
            };
            let abi = bridge(&mut c)?;
            c.data_mut().runtime_charge(url.len())?;
            Ok(Some(
                ArrayRef::new_from_i8_slice(&mut c, &abi.bytes, url.as_bytes())?.to_anyref(),
            ))
        },
    )?;
    linker.func_wrap(
        "offscript:fetch",
        "snapshot",
        |c: Caller<'_, T>, realm: i64| -> i32 {
            c.data()
                .fetch_snapshot_limit(realm as u64)
                .map_or(-1, |n| n.min(i32::MAX as usize) as i32)
        },
    )?;
    linker.func_wrap(
        "offscript:fetch",
        "limit",
        |c: Caller<'_, T>, realm: i64| -> i32 {
            c.data()
                .fetch_upload_limit(realm as u64)
                .min(i32::MAX as usize) as i32
        },
    )?;
    linker.func_wrap(
        "offscript:fetch",
        "local",
        |mut c: Caller<'_, T>, realm: i64, url: Option<Rooted<AnyRef>>| -> wasmtime::Result<i32> {
            let bytes = copy_bytes(
                &mut c,
                url.ok_or_else(|| wasmtime::format_err!("missing local URL"))?,
            )?;
            Ok(i32::from(c.data().allow_local_fetch(
                realm as u64,
                std::str::from_utf8(&bytes).map_err(|e| wasmtime::format_err!("{e}"))?,
            )))
        },
    )?;
    Ok(())
}

impl FetchRequest {
    fn unpack(mut bytes: &[u8]) -> Option<Self> {
        fn word(bytes: &mut &[u8]) -> Option<usize> {
            Some(u32::from_le_bytes(bytes.split_off(..4)?.try_into().ok()?) as usize)
        }
        fn string(bytes: &mut &[u8]) -> Option<String> {
            let n = word(bytes)?;
            Some(std::str::from_utf8(bytes.split_off(..n)?).ok()?.into())
        }
        let count = word(&mut bytes)?;
        let flags = *bytes.split_off_first()?;
        let priority = match flags >> 1 {
            0 => FetchPriority::Auto,
            1 => FetchPriority::High,
            2 => FetchPriority::Low,
            _ => return None,
        };
        let mut r = Self {
            url: string(&mut bytes)?,
            method: string(&mut bytes)?,
            mode: string(&mut bytes)?,
            credentials: string(&mut bytes)?,
            cache: string(&mut bytes)?,
            redirect: string(&mut bytes)?,
            referrer: string(&mut bytes)?,
            referrer_policy: string(&mut bytes)?,
            integrity: string(&mut bytes)?,
            duplex: string(&mut bytes)?,
            headers: Vec::new(),
            keepalive: flags & 1 != 0,
            priority,
            body: None,
            streaming_body: false,
            body_source_is_stream: false,
        };
        if count > bytes.len() / 4 || count % 2 != 0 {
            return None;
        }
        r.headers.reserve_exact(count);
        for _ in 0..count {
            r.headers.push(string(&mut bytes)?);
        }
        bytes.is_empty().then_some(r)
    }
}

impl FetchHead {
    fn hidden(&self) -> bool {
        matches!(self.kind, FetchKind::Opaque | FetchKind::OpaqueRedirect)
    }
    fn metadata(&self) -> wasmtime::Result<Vec<u8>> {
        let hidden = self.hidden();
        let status_text = if hidden { "" } else { &self.status_text };
        let opaque = self.kind == FetchKind::Opaque;
        let url = self.url.as_deref().filter(|_| !opaque);
        let headers = self.headers.iter().filter(|(name, _)| {
            !hidden
                && !name.eq_ignore_ascii_case("set-cookie")
                && !name.eq_ignore_ascii_case("set-cookie2")
        });
        let fields = std::iter::once(status_text)
            .chain(url)
            .chain(headers.flat_map(|(k, v)| [k.as_str(), v.as_str()]));
        let size = fields
            .clone()
            .try_fold(3usize, |n, s| n.checked_add(4)?.checked_add(s.len()));
        let size = size
            .filter(|&n| n <= i32::MAX as usize)
            .ok_or_else(|| wasmtime::format_err!("Fetch head too large"))?;
        let mut out = Vec::with_capacity(size);
        out.push(
            self.kind as u8
                | (u8::from(!opaque && self.redirected) << 2)
                | (u8::from(url.is_some()) << 3),
        );
        out.extend_from_slice(&(if hidden { 0 } else { self.status }).to_le_bytes());
        for s in fields {
            out.extend_from_slice(&(s.len() as u32).to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        Ok(out)
    }
}

/// Deliver between turns, then use the Store's ordinary microtask checkpoint.
/// Returns false for a ticket already completed, aborted, retired or belonging to another Store.
/// Out-of-order messages and excess chunks return an error without consuming the ticket.
pub fn deliver_fetch<T: Host>(
    store: &mut impl AsContextMut<Data = T>,
    id: FetchId,
    reply: FetchReply<'_>,
) -> wasmtime::Result<bool> {
    let mut scope = RootScope::new(store);
    let mut s = scope.as_context_mut();
    let Some(p) = s.data_mut().offscript_mut().pending_fetches() else {
        return Ok(false);
    };
    let Some(e) = p.entries.get(&id) else {
        return Ok(false);
    };
    if e.buffered_request.is_some() {
        return Ok(false);
    }
    let (mode, meta, bytes) = match reply {
        FetchReply::Complete(ref h, _) | FetchReply::Head(ref h) => {
            wasmtime::ensure!(!e.streaming, "duplicate Fetch head");
            let body = !e.head_method && !h.hidden() && !matches!(h.status, 204 | 205 | 304);
            if !h.hidden() && !(200..=999).contains(&h.status) {
                (0, None, None)
            } else {
                let stream = body && matches!(reply, FetchReply::Head(_));
                let bytes = match reply {
                    FetchReply::Complete(_, b) if body => b,
                    _ => None,
                };
                (if stream { 2 } else { 1 }, Some(h.metadata()?), bytes)
            }
        }
        FetchReply::Chunk(b) => {
            wasmtime::ensure!(
                e.streaming && !b.is_empty() && b.len() <= e.credit,
                "chunk requires pull credit and 1..={MAX_CHUNK} bytes"
            );
            (3, None, Some(b))
        }
        FetchReply::End => {
            wasmtime::ensure!(e.streaming, "body ended before head");
            (4, None, None)
        }
        FetchReply::NetworkError => (0, None, None),
    };
    let bridge = e.bridge.clone();
    let callback = e.packet.clone().to_rooted(&mut s);
    let mut allocate = |data: &[u8]| -> wasmtime::Result<Rooted<ArrayRef>> {
        wasmtime::ensure!(data.len() <= i32::MAX as usize, "Fetch buffer too large");
        s.data_mut().runtime_charge(data.len())?;
        ArrayRef::new_from_i8_slice(&mut s, &bridge.bytes, data)
    };
    let metadata = meta.as_deref().map(&mut allocate).transpose()?;
    let body = bytes.map(&mut allocate).transpose()?;
    let entries = &mut s
        .data_mut()
        .offscript_mut()
        .pending_fetches()
        .unwrap()
        .entries;
    if mode == 2 {
        let entry = entries.get_mut(&id).unwrap();
        entry.upload = None;
        entry.streaming = true
    } else if mode == 3 {
        entries.get_mut(&id).unwrap().credit = 0
    } else {
        entries.remove(&id);
    }
    if let Err(e) = bridge
        .deliver
        .call(&mut s, (callback, mode, metadata, body))
    {
        s.data_mut()
            .offscript_mut()
            .pending_fetches()
            .unwrap()
            .entries
            .remove(&id);
        return Err(e);
    }
    Ok(true)
}

/// Detach requests bearing this policy ID. Give independently retired documents unique IDs.
pub fn retire_fetches<T: Host>(
    store: &mut impl AsContextMut<Data = T>,
    realm: RealmId,
) -> wasmtime::Result<usize> {
    let mut scope = RootScope::new(store);
    let mut s = scope.as_context_mut();
    let Some(p) = s.data_mut().offscript_mut().pending_fetches() else {
        return Ok(0);
    };
    p.registries.retain(|registry| registry.owner != realm);
    if p.registries.is_empty() {
        p.registries = Vec::new();
    }
    let ids: Vec<_> = p
        .entries
        .iter()
        .filter_map(|(&id, e)| (e.realm == realm).then_some(id))
        .collect();
    for &id in &ids {
        // Retirement discards private stream state and subscriptions. Keep the
        // ticket retryable if the Store interrupts this idempotent cleanup.
        let mut scope = RootScope::new(&mut s);
        let mut context = scope.as_context_mut();
        let entry = &context
            .data_mut()
            .offscript_mut()
            .pending_fetches()
            .unwrap()
            .entries[&id];
        let notify_host = entry.buffered_request.is_none();
        let deliver = entry.bridge.deliver.clone();
        let packet = entry.packet.clone().to_rooted(&mut context);
        deliver.call(&mut context, (packet, 5, None, None))?;
        context
            .data_mut()
            .offscript_mut()
            .pending_fetches()
            .unwrap()
            .entries
            .remove(&id);
        if notify_host {
            context
                .data_mut()
                .fetch_event(realm, id, FetchEvent::Retired);
        }
    }
    Ok(ids.len())
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct Probe {
    pub starts: Vec<(RealmId, FetchId, FetchRequest)>,
    pub events: Vec<(RealmId, FetchId, FetchEvent)>,
    pub extra_scheme_realm: Option<RealmId>,
    pub scheme_checks: std::cell::RefCell<Vec<(RealmId, String)>>,
    pub share_blobs: bool,
    pub blob_checks: std::cell::RefCell<Vec<(RealmId, String, RealmId)>>,
    pub bases: BTreeMap<RealmId, String>,
    pub base_calls: std::cell::Cell<usize>,
    pub stream_uploads: bool,
    pub uploads: Vec<(RealmId, FetchId, FetchUpload)>,
    pub snapshot_limit: Option<usize>,
    pub limit: usize,
    pub deny_local: Option<RealmId>,
}

#[cfg(test)]
mod tests {
    use crate::embedding::{deliver_fetch, pull_fetch_upload, FetchReply, FetchUpload};

    fn driver(source: &str) -> (wasmtime::Store<crate::host::Host>, wasmtime::Instance) {
        use crate::units::{self, testing, Variant};
        let options = crate::JavascriptOptions { host_fetch: true, ..Default::default() };
        let linked = testing::linked(Variant::Script, options);
        let wasm = testing::units(Variant::Script, options, &[source]).remove(0);
        let module = wasmtime::Module::new(testing::engine(), wasm).unwrap();
        let mut store = wasmtime::Store::new(testing::engine(), crate::host::Host::default());
        store.data_mut().fetch_probe = Some(Default::default());
        let (runtime, unit) = units::instantiate(
            &mut store,
            &crate::host::linker(testing::engine()).unwrap(),
            &linked.module,
            &module,
        )
        .unwrap();
        unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
            .unwrap()
            .call(&mut store, ())
            .unwrap();
        (store, runtime)
    }

    /// Every upload piece size, including 2 bytes (the tagged `null`), must
    /// report "sent" so the guest waits for the next credit instead of reading
    /// again with no credit left.
    #[test]
    fn streaming_upload_piece_sizes() {
        let chunks: &[&[u8]] = &[&[1], &[2, 3], &[4, 5, 6], &[7, 8, 9, 10, 11], &[12, 13]];
        let expected: Vec<u8> = chunks.concat();
        let list = chunks
            .iter()
            .map(|c| format!("{c:?}"))
            .collect::<Vec<_>>()
            .join(",");
        for bytes in [false, true] {
            for credit in [1usize, 2, 3, 5, 65536] {
                let source = format!(
                    r#"
                    const body=new ReadableStream({{{kind}start(c){{for(const a of [{list}])c.enqueue(new Uint8Array(a));c.close()}}}});
                    fetch('https://upload.test/stream-upload',{{method:'POST',duplex:'half',body}})
                      .then(r=>console.log('status',r.status),e=>console.log('error',String(e)));
                    "#,
                    kind = if bytes { "type:'bytes'," } else { "" }
                );
                let (mut store, runtime) = driver(&source);
                let drain = runtime
                    .get_typed_func::<(), ()>(&mut store, "func/fs_promise_drain")
                    .unwrap();
                drain.call(&mut store, ()).unwrap();
                let (_, id, request) =
                    store.data_mut().fetch_probe.as_mut().unwrap().starts.pop().unwrap();
                assert!(request.streaming_body && request.body.is_none());
                let mut received = Vec::new();
                let mut pieces = Vec::new();
                loop {
                    assert!(
                        pull_fetch_upload(&mut store, id, credit).unwrap(),
                        "bytes={bytes} credit={credit}: upload ended early"
                    );
                    drain.call(&mut store, ()).unwrap_or_else(|e| {
                        panic!("bytes={bytes} credit={credit}: {e:?}")
                    });
                    let uploads = &mut store.data_mut().fetch_probe.as_mut().unwrap().uploads;
                    assert_eq!(uploads.len(), 1, "bytes={bytes} credit={credit}: one piece per credit");
                    match uploads.pop().unwrap().2 {
                        FetchUpload::Chunk(b) => {
                            assert!(!b.is_empty() && b.len() <= credit);
                            pieces.push(b.len());
                            received.extend_from_slice(&b);
                        }
                        FetchUpload::End => break,
                        FetchUpload::Failed => panic!("bytes={bytes} credit={credit}: upload failed"),
                    }
                }
                assert_eq!(received, expected, "bytes={bytes} credit={credit}");
                if credit == 65536 && !bytes {
                    assert_eq!(pieces, [1, 2, 3, 5, 2]);
                }
                if credit == 2 {
                    assert!(pieces.iter().all(|&n| n <= 2) && pieces.contains(&2));
                }
                let head = crate::embedding::FetchHead {
                    kind: crate::embedding::FetchKind::Basic,
                    status: 200,
                    status_text: String::new(),
                    url: None,
                    redirected: false,
                    headers: vec![],
                };
                deliver_fetch(&mut store, id, FetchReply::Complete(head, None)).unwrap();
                drain.call(&mut store, ()).unwrap();
                assert_eq!(store.data().stdout, b"status 200\n", "bytes={bytes} credit={credit}");
            }
        }
    }
}
