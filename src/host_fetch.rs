//! The host owns network I/O. Guest object identity, streams and promises stay in Wasm.
mod blob;
mod guest;
use crate::embedding::{Host, RealmId};
pub(crate) use guest::configure;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use wasmtime::{
    AnyRef, ArrayRef, ArrayRefPre, AsContextMut, Caller, Instance, Linker, OwnedRooted, RootScope,
    Rooted, TypedFunc,
};

/// Opaque, process-unique ticket. Late completions may safely reach a retired Store's replacement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FetchId(u64);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchRequest {
    pub url: String,
    pub method: String,
    /// Alternating normalized names and values, as in the JavaScript hook.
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
    #[serde(skip)]
    pub body: Option<Vec<u8>>,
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
    buffering: bool,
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
fn bridge<T: Host>(c: &mut Caller<'_, T>) -> wasmtime::Result<Arc<Bridge>> {
    let runtime = c.ferroscript_instance();
    let state = c.data_mut().ferroscript_mut().init_fetches();
    if let Some(b) = &state.bridge {
        if b.runtime == runtime {
            return Ok(b.clone());
        }
    }
    let f = runtime
        .get_func(&mut *c, "ferroscript.fetch.deliver")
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
        .ferroscript_mut()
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
    blob::link(linker)?;
    linker.func_wrap(
        "ferroscript:fetch",
        "start",
        |mut c: Caller<'_, T>,
         realm: i64,
         meta: Option<Rooted<AnyRef>>,
         upload: Option<Rooted<AnyRef>>,
         callback: Option<Rooted<AnyRef>>,
         paged: i32|
         -> wasmtime::Result<f64> {
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let mut request = None;
            if let Some(meta) = meta {
                let bytes = copy_bytes(&mut c, meta)?;
                let Ok(mut parsed) = serde_json::from_slice::<FetchRequest>(&bytes) else {
                    return Ok(0.);
                };
                parsed.body = upload
                    .map(|u| {
                        if paged != 0 {
                            buffered_upload(&mut c, u)
                        } else {
                            copy_bytes(&mut c, u)
                        }
                    })
                    .transpose()?;
                request = Some(parsed);
            }
            let bridge = bridge(&mut c)?;
            let entry = Entry {
                bridge,
                packet: callback
                    .ok_or_else(|| wasmtime::format_err!("missing Fetch completion"))?
                    .to_owned_rooted(&mut c)?,
                realm: realm as u64,
                buffering: request.is_none(),
                head_method: request.as_ref().is_some_and(|r| r.method == "HEAD"),
                streaming: false,
                credit: 0,
            };
            let id = NEXT
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    (n < (1 << 53)).then_some(n + 1)
                })
                .map_err(|_| wasmtime::format_err!("fetch ticket space exhausted"))?;
            if request.is_some_and(|r| !c.data_mut().start_fetch(realm as u64, FetchId(id), r)) {
                return Ok(0.);
            }
            c.data_mut()
                .ferroscript_mut()
                .pending_fetches()
                .unwrap()
                .entries
                .insert(FetchId(id), entry);
            Ok(id as f64)
        },
    )?;
    linker.func_wrap(
        "ferroscript:fetch",
        "event",
        |mut c: Caller<'_, T>, id: f64, op: i32, wanted: i32| -> i32 {
            let id = FetchId(id as u64);
            let Some(p) = c.data_mut().ferroscript_mut().pending_fetches() else {
                return 0;
            };
            let Some(e) = p.entries.get_mut(&id) else {
                return 0;
            };
            let realm = e.realm;
            if e.buffering {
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
        "ferroscript:fetch",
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
        "ferroscript:fetch",
        "limit",
        |c: Caller<'_, T>, realm: i64| -> i32 {
            c.data()
                .fetch_upload_limit(realm as u64)
                .min(i32::MAX as usize) as i32
        },
    )?;
    linker.func_wrap(
        "ferroscript:fetch",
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Metadata<'a> {
    #[serde(rename = "type")]
    kind: FetchKind,
    status: u16,
    status_text: &'a str,
    url: Option<&'a str>,
    redirected: bool,
    headers: Vec<&'a str>,
}
impl FetchHead {
    fn hidden(&self) -> bool {
        matches!(self.kind, FetchKind::Opaque | FetchKind::OpaqueRedirect)
    }
    fn metadata(&self) -> wasmtime::Result<Vec<u8>> {
        let mut headers = Vec::with_capacity(if self.hidden() {
            0
        } else {
            self.headers.len() * 2
        });
        if !self.hidden() {
            for (name, value) in &self.headers {
                if !name.eq_ignore_ascii_case("set-cookie")
                    && !name.eq_ignore_ascii_case("set-cookie2")
                {
                    headers.extend([name.as_str(), value.as_str()]);
                }
            }
        }
        let opaque = self.kind == FetchKind::Opaque;
        serde_json::to_vec(&Metadata {
            kind: self.kind,
            status: if self.hidden() { 0 } else { self.status },
            status_text: if self.hidden() { "" } else { &self.status_text },
            url: if opaque { None } else { self.url.as_deref() },
            redirected: !opaque && self.redirected,
            headers,
        })
        .map_err(|e| wasmtime::format_err!("{e}"))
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
    let Some(p) = s.data_mut().ferroscript_mut().pending_fetches() else {
        return Ok(false);
    };
    let Some(e) = p.entries.get(&id) else {
        return Ok(false);
    };
    if e.buffering {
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
        .ferroscript_mut()
        .pending_fetches()
        .unwrap()
        .entries;
    if mode == 2 {
        entries.get_mut(&id).unwrap().streaming = true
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
            .ferroscript_mut()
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
    let Some(p) = s.data_mut().ferroscript_mut().pending_fetches() else {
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
        // Retirement only executes native unsubscribe/unwatch operations. Keep the
        // ticket retryable if the Store interrupts this idempotent cleanup.
        let mut scope = RootScope::new(&mut s);
        let mut context = scope.as_context_mut();
        let entry = &context
            .data_mut()
            .ferroscript_mut()
            .pending_fetches()
            .unwrap()
            .entries[&id];
        let notify_host = !entry.buffering;
        let deliver = entry.bridge.deliver.clone();
        let packet = entry.packet.clone().to_rooted(&mut context);
        deliver.call(&mut context, (packet, 5, None, None))?;
        context
            .data_mut()
            .ferroscript_mut()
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
    pub share_blobs: bool,
    pub blob_checks: std::cell::RefCell<Vec<(RealmId, String, RealmId)>>,
    pub bases: BTreeMap<RealmId, String>,
    pub base_calls: std::cell::Cell<usize>,
    pub limit: usize,
    pub deny_local: Option<RealmId>,
}
