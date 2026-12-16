//! Ring-0 `node:net` & `node:tls` socket bindings (`offscript:node::{tcp_start, tcp_ctl}`).
//!
//! The socket state machine lives in the kernel's network stack
//! (`offscript-unikernel-net::sockets`, installed with [`set_ring0_sockets`]
//! while `FLAG_RING0_NET` is set); this module is the JS side of it, with
//! the same wire contract as `src/node_compat/io_host.rs`:
//!
//! - `tcp_start(meta, off, len, callback) -> f64`: `meta` is the UTF-8 JSON
//!   `[host, port, servername | null]`; returns the socket id, or `0.0` with
//!   `code\nmessage` in the last-error slot.
//! - `tcp_ctl(op, id, data, off, len) -> i32`: `1` write, `2` end, `3`
//!   destroy, `4` STARTTLS upgrade (`data` = server name).
//! - Events reach JS through the runtime export `offscript.node.tcp_deliver
//!   (callback, event, meta?, bytes?)`: `EV_CONNECTED` (`[localAddress,
//!   localPort, remoteAddress, remotePort]`), `EV_DATA` (≤ 64 KiB chunks),
//!   `EV_EOF`, `EV_ERROR` (`[code, message]`, terminal), `EV_TLS_UPGRADED`
//!   (`alpn | null`), `EV_RETIRED`.
//!
//! Events are pumped by [`pump_sockets`] (registered as the
//! [`crate::timers`] socket poller on first use): the kernel stack is polled
//! and its events collected first, then delivered with the stack released,
//! since callbacks may write to or destroy sockets. After a snapshot resume
//! every socket is reported as `ECONNRESET` (its peer belonged to another
//! VM).

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt::Write as _;
use core::sync::atomic::{AtomicUsize, Ordering};
use offscript_unikernel_abi::{ControlPage, FLAG_RING0_NET, SLOT2_GPA};
use wasmtime::{
    AnyRef, ArrayRef, ArrayRefPre, AsContextMut, Caller, Instance, Linker, OwnedRooted, Result,
    RootScope, Rooted, Store, TypedFunc, format_err,
};

use crate::UnikernelHostState;

pub const EV_CONNECTED: i32 = 1;
pub const EV_DATA: i32 = 2;
pub const EV_EOF: i32 = 3;
pub const EV_ERROR: i32 = 4;
pub const EV_TLS_UPGRADED: i32 = 5;
pub const EV_RETIRED: i32 = 6;

const TCP_OP_WRITE: i32 = 1;
const TCP_OP_END: i32 = 2;
const TCP_OP_DESTROY: i32 = 3;
const TCP_OP_UPGRADE_TLS: i32 = 4;

const MAX_META_BYTES: usize = 4 << 10;
/// Largest single `socket.write` accepted (the kernel bounds queued bytes).
const MAX_WRITE_BYTES: usize = 16 << 20;
const MAX_DELIVER_CHUNK: usize = 64 << 10;
/// Device idle per pump step when no socket made progress.
const PUMP_IDLE_US: u64 = 1_000;

/// One kernel socket notification.
#[derive(Debug)]
pub enum SocketEvent {
    Connected {
        local: ([u8; 4], u16),
        remote: ([u8; 4], u16),
    },
    TlsUpgraded(Option<Vec<u8>>),
    Data(Vec<u8>),
    Eof,
    /// Terminal (`code`, `message`).
    Error(&'static str, String),
}

/// `(code, message)` of a refused operation.
pub type SocketError = (&'static str, String);

/// Kernel socket operations (the Ring-0 stack is not a dependency of this
/// crate; the kernel installs these with [`set_ring0_sockets`]).
pub struct Ring0SocketOps {
    pub connect: fn(host: &str, port: u16, servername: Option<&str>) -> Result<u64, SocketError>,
    pub write: fn(id: u64, data: &[u8]) -> bool,
    pub end: fn(id: u64),
    pub destroy: fn(id: u64),
    pub upgrade_tls: fn(id: u64, servername: &str) -> Result<(), SocketError>,
    /// Advance every socket, appending events; idles the device for at most
    /// `idle_us` when nothing is ready. Returns the open socket count.
    pub poll: fn(out: &mut Vec<(u64, SocketEvent)>, idle_us: u64) -> usize,
}

static RING0_SOCKETS: AtomicUsize = AtomicUsize::new(0);

/// Install (or remove) the kernel socket backend. Used only while
/// `ControlPage::flags` has [`FLAG_RING0_NET`].
pub fn set_ring0_sockets(ops: Option<&'static Ring0SocketOps>) {
    RING0_SOCKETS.store(ops.map_or(0, |o| o as *const _ as usize), Ordering::Release);
}

fn ring0_sockets() -> Option<&'static Ring0SocketOps> {
    let flags = unsafe {
        core::ptr::read_volatile(&raw const (*(SLOT2_GPA as *const ControlPage)).flags)
    };
    if flags & FLAG_RING0_NET == 0 {
        return None;
    }
    match RING0_SOCKETS.load(Ordering::Acquire) {
        0 => None,
        // SAFETY: only `set_ring0_sockets` stores non-zero values (`&'static`).
        p => Some(unsafe { &*(p as *const Ring0SocketOps) }),
    }
}

type OptBytes = Option<Rooted<ArrayRef>>;
type TcpDeliver = TypedFunc<(Rooted<AnyRef>, i32, OptBytes, OptBytes), ()>;

struct Bridge {
    runtime: Instance,
    deliver: TcpDeliver,
    bytes: ArrayRefPre,
}

struct Entry {
    callback: OwnedRooted<AnyRef>,
}

/// Per-store `node:net` / `node:tls` socket state.
#[derive(Default)]
pub struct NodeNetState {
    bridge: Option<Arc<Bridge>>,
    sockets: BTreeMap<u64, Entry>,
    /// Sockets whose connection did not survive a snapshot resume.
    reset: Vec<u64>,
    /// Kernel event scratch (reused; bounded after a burst).
    events: Vec<(u64, SocketEvent)>,
}

impl NodeNetState {
    /// Snapshot resume: the kernel drops its connections (see
    /// `ring0_net`); report each JS socket as reset on the next pump.
    pub fn invalidate_for_resume(&mut self) {
        self.reset.extend(self.sockets.keys().copied());
        self.reset.sort_unstable();
        self.reset.dedup();
    }

    /// JS sockets still open.
    pub fn len(&self) -> usize {
        self.sockets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sockets.is_empty()
    }
}

fn set_error(caller: &mut Caller<'_, UnikernelHostState>, code: &str, message: &str) {
    let mut s = String::with_capacity(code.len() + 1 + message.len());
    s.push_str(code);
    s.push('\n');
    s.push_str(message);
    caller.data_mut().node.set_last_error(s);
}

fn decode_id(raw: f64) -> Option<u64> {
    (raw.is_finite() && raw >= 1.0 && raw < (1u64 << 53) as f64 && (raw as u64) as f64 == raw)
        .then_some(raw as u64)
}

fn bridge(caller: &mut Caller<'_, UnikernelHostState>) -> Result<Arc<Bridge>> {
    let runtime = caller.offscript_instance();
    if let Some(b) = &caller.data().net_sockets.bridge
        && b.runtime == runtime
    {
        return Ok(b.clone());
    }
    let func = runtime
        .get_func(&mut *caller, "offscript.node.tcp_deliver")
        .ok_or_else(|| format_err!("missing offscript.node.tcp_deliver export"))?;
    let ty = func
        .ty(&*caller)
        .param(3)
        .and_then(|p| p.as_ref()?.heap_type().as_concrete_array().cloned())
        .ok_or_else(|| format_err!("invalid offscript.node.tcp_deliver signature"))?;
    let b = Arc::new(Bridge {
        runtime,
        deliver: func.typed(&*caller)?,
        bytes: ArrayRefPre::new(&mut *caller, ty),
    });
    caller.data_mut().net_sockets.bridge = Some(b.clone());
    Ok(b)
}

// ---------------------------------------------------------------------------
// Minimal JSON (no `serde` in the Ring-0 ELF)
// ---------------------------------------------------------------------------

struct Json<'a> {
    s: &'a [u8],
    i: usize,
}

impl Json<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(u8::is_ascii_whitespace) {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> Option<()> {
        self.ws();
        (self.s.get(self.i) == Some(&c)).then(|| self.i += 1)
    }

    fn string(&mut self) -> Option<String> {
        self.eat(b'"')?;
        let mut out = String::new();
        loop {
            let c = *self.s.get(self.i)?;
            self.i += 1;
            match c {
                b'"' => return Some(out),
                b'\\' => {
                    let e = *self.s.get(self.i)?;
                    self.i += 1;
                    out.push(match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hex = core::str::from_utf8(self.s.get(self.i..self.i + 4)?).ok()?;
                            self.i += 4;
                            char::from_u32(u32::from_str_radix(hex, 16).ok()?).unwrap_or('\u{fffd}')
                        }
                        _ => return None,
                    });
                }
                _ => {
                    // Copy the UTF-8 run up to the next quote / escape.
                    let start = self.i - 1;
                    while self.s.get(self.i).is_some_and(|&b| b != b'"' && b != b'\\') {
                        self.i += 1;
                    }
                    out.push_str(core::str::from_utf8(&self.s[start..self.i]).ok()?);
                }
            }
        }
    }

    fn number(&mut self) -> Option<f64> {
        self.ws();
        let start = self.i;
        while self
            .s
            .get(self.i)
            .is_some_and(|&b| b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E'))
        {
            self.i += 1;
        }
        core::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok()
    }

    fn null(&mut self) -> bool {
        self.ws();
        if self.s[self.i..].starts_with(b"null") {
            self.i += 4;
            true
        } else {
            false
        }
    }
}

/// `[host, port, servername | null]`.
fn parse_connect_meta(meta: &[u8]) -> Option<(String, u16, Option<String>)> {
    let mut j = Json { s: meta, i: 0 };
    j.eat(b'[')?;
    let host = j.string()?;
    j.eat(b',')?;
    let port = j.number()?;
    if !(0.0..=65535.0).contains(&port) || (port as u16) as f64 != port {
        return None;
    }
    let sni = if j.eat(b',').is_some() {
        if j.null() { None } else { Some(j.string()?) }
    } else {
        None
    };
    j.eat(b']')?;
    Some((host, port as u16, sni))
}

fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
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

fn ipv4(out: &mut String, ip: [u8; 4]) {
    let _ = write!(out, "\"{}.{}.{}.{}\"", ip[0], ip[1], ip[2], ip[3]);
}

/// Event metadata JSON (`None` for events without metadata).
fn event_meta(ev: &SocketEvent, out: &mut String) -> Option<()> {
    out.clear();
    match ev {
        SocketEvent::Connected { local, remote } => {
            out.push('[');
            ipv4(out, local.0);
            let _ = write!(out, ",{},", local.1);
            ipv4(out, remote.0);
            let _ = write!(out, ",{}]", remote.1);
        }
        SocketEvent::TlsUpgraded(alpn) => match alpn.as_deref().map(core::str::from_utf8) {
            Some(Ok(p)) => push_json_str(out, p),
            _ => out.push_str("null"),
        },
        SocketEvent::Error(code, msg) => {
            out.push('[');
            push_json_str(out, code);
            out.push(',');
            push_json_str(out, msg);
            out.push(']');
        }
        SocketEvent::Data(_) | SocketEvent::Eof => return None,
    }
    Some(())
}

// ---------------------------------------------------------------------------
// Delivery
// ---------------------------------------------------------------------------

/// Hand one event to JS; terminal events release the callback root first.
fn deliver(
    store: &mut Store<UnikernelHostState>,
    id: u64,
    event: i32,
    meta: Option<&[u8]>,
    bytes: Option<&[u8]>,
    terminal: bool,
) -> Result<bool> {
    let mut scope = RootScope::new(&mut *store);
    let mut s = scope.as_context_mut();
    let (bridge, callback) = {
        let st = &s.data().net_sockets;
        match (st.bridge.clone(), st.sockets.get(&id)) {
            (Some(b), Some(e)) => (b, e.callback.clone()),
            _ => return Ok(false),
        }
    };
    let callback = callback.to_rooted(&mut s);
    if terminal {
        s.data_mut().net_sockets.sockets.remove(&id);
    }
    let meta_arr = match meta {
        Some(m) => Some(ArrayRef::new_from_i8_slice(&mut s, &bridge.bytes, m)?),
        None => None,
    };
    let bytes_arr = match bytes {
        Some(b) => Some(ArrayRef::new_from_i8_slice(&mut s, &bridge.bytes, b)?),
        None => None,
    };
    bridge.deliver.call(&mut s, (callback, event, meta_arr, bytes_arr))?;
    Ok(true)
}

/// [`crate::timers::SocketPollerFn`]: poll the kernel sockets and deliver
/// their events (draining microtasks after each batch). `Ok(true)` while any
/// socket is open or an event was delivered.
pub fn pump_sockets(store: &mut Store<UnikernelHostState>, runtime: &Instance) -> Result<bool> {
    store.data_mut().sync_resume_generation();
    let mut delivered = false;
    let mut meta = String::new();
    // Sockets that did not survive a snapshot resume.
    let reset = core::mem::take(&mut store.data_mut().net_sockets.reset);
    for id in reset {
        let ev = SocketEvent::Error("ECONNRESET", String::from("read ECONNRESET"));
        event_meta(&ev, &mut meta);
        delivered |= deliver(store, id, EV_ERROR, Some(meta.as_bytes()), None, true)?;
    }
    let Some(ops) = ring0_sockets() else {
        return Ok(delivered);
    };
    if store.data().net_sockets.sockets.is_empty() && !delivered {
        // Background closes still progress (no JS left to notify).
        let mut none = Vec::new();
        (ops.poll)(&mut none, 0);
        return Ok(false);
    }
    let mut events = core::mem::take(&mut store.data_mut().net_sockets.events);
    let idle = if delivered { 0 } else { PUMP_IDLE_US };
    (ops.poll)(&mut events, idle);
    for (id, ev) in events.drain(..) {
        let ok = match &ev {
            SocketEvent::Data(d) => {
                let mut ok = true;
                for chunk in d.chunks(MAX_DELIVER_CHUNK) {
                    ok &= deliver(store, id, EV_DATA, None, Some(chunk), false)?;
                }
                ok
            }
            SocketEvent::Eof => deliver(store, id, EV_EOF, None, None, false)?,
            SocketEvent::Connected { .. } => {
                event_meta(&ev, &mut meta);
                deliver(store, id, EV_CONNECTED, Some(meta.as_bytes()), None, false)?
            }
            SocketEvent::TlsUpgraded(_) => {
                event_meta(&ev, &mut meta);
                deliver(store, id, EV_TLS_UPGRADED, Some(meta.as_bytes()), None, false)?
            }
            SocketEvent::Error(..) => {
                event_meta(&ev, &mut meta);
                deliver(store, id, EV_ERROR, Some(meta.as_bytes()), None, true)?
            }
        };
        if !ok {
            // JS already destroyed it.
            (ops.destroy)(id);
        }
        delivered = true;
    }
    if events.capacity() > 256 {
        events = Vec::new();
    }
    store.data_mut().net_sockets.events = events;
    if delivered
        && let Some(drain) = runtime
            .get_func(&mut *store, "func/fs_promise_drain")
            .or_else(|| runtime.get_func(&mut *store, "offscript.node.promise_drain"))
            .and_then(|f| f.typed::<(), ()>(&*store).ok())
    {
        drain.call(&mut *store, ())?;
    }
    Ok(delivered || !store.data().net_sockets.sockets.is_empty())
}

/// Detach every JS socket (`EV_RETIRED`) and close it in the kernel.
pub fn retire_all(store: &mut Store<UnikernelHostState>) -> Result<usize> {
    let ids: Vec<u64> = store.data().net_sockets.sockets.keys().copied().collect();
    let mut n = 0;
    for id in ids {
        if let Some(ops) = ring0_sockets() {
            (ops.destroy)(id);
        }
        n += usize::from(deliver(store, id, EV_RETIRED, None, None, true)?);
    }
    Ok(n)
}

// ---------------------------------------------------------------------------
// Imports
// ---------------------------------------------------------------------------

fn tcp_start(
    mut caller: Caller<'_, UnikernelHostState>,
    meta: Option<Rooted<AnyRef>>,
    off: i32,
    len: i32,
    callback: Option<Rooted<AnyRef>>,
) -> Result<f64> {
    let Some(callback) = callback else {
        set_error(&mut caller, "EINVAL", "TCP connect missing callback");
        return Ok(0.0);
    };
    let meta = crate::offscript_shims::read_guest_bytes(&mut caller, meta, off, len, MAX_META_BYTES)?;
    let Some((host, port, sni)) = parse_connect_meta(&meta) else {
        set_error(&mut caller, "EINVAL", "Invalid TCP connect parameters");
        return Ok(0.0);
    };
    if host.is_empty() || host.len() > 1024 || host.contains('\0') {
        set_error(&mut caller, "EINVAL", "Invalid TCP host");
        return Ok(0.0);
    }
    if sni.as_ref().is_some_and(|s| s.len() > 1024 || s.contains('\0')) {
        set_error(&mut caller, "EINVAL", "Invalid TLS servername");
        return Ok(0.0);
    }
    let Some(ops) = ring0_sockets() else {
        set_error(
            &mut caller,
            "ECONNREFUSED",
            &alloc::format!("connect ECONNREFUSED {host}:{port}"),
        );
        return Ok(0.0);
    };
    caller.data_mut().sync_resume_generation();
    bridge(&mut caller)?;
    match (ops.connect)(&host, port, sni.as_deref()) {
        Ok(id) => {
            let callback = callback.to_owned_rooted(&mut caller)?;
            caller
                .data_mut()
                .net_sockets
                .sockets
                .insert(id, Entry { callback });
            // Pumped between turns from now on.
            crate::timers::set_socket_poller(Some(pump_sockets));
            Ok(id as f64)
        }
        Err((code, msg)) => {
            set_error(&mut caller, code, &msg);
            Ok(0.0)
        }
    }
}

fn tcp_ctl(
    mut caller: Caller<'_, UnikernelHostState>,
    op: i32,
    raw_id: f64,
    data: Option<Rooted<AnyRef>>,
    off: i32,
    len: i32,
) -> Result<i32> {
    let Some(id) = decode_id(raw_id) else {
        return Ok(0);
    };
    if !caller.data().net_sockets.sockets.contains_key(&id) {
        return Ok(0);
    }
    let Some(ops) = ring0_sockets() else {
        return Ok(0);
    };
    match op {
        TCP_OP_WRITE => {
            let bytes =
                crate::offscript_shims::read_guest_bytes(&mut caller, data, off, len, MAX_WRITE_BYTES)?;
            let ok = (ops.write)(id, &bytes);
            if !ok {
                set_error(&mut caller, "EPIPE", "write EPIPE");
            }
            Ok(i32::from(ok))
        }
        TCP_OP_END => {
            (ops.end)(id);
            Ok(1)
        }
        TCP_OP_DESTROY => {
            caller.data_mut().net_sockets.sockets.remove(&id);
            (ops.destroy)(id);
            Ok(1)
        }
        TCP_OP_UPGRADE_TLS => {
            let bytes = crate::offscript_shims::read_guest_bytes(&mut caller, data, off, len, 1024)?;
            let Ok(name) = core::str::from_utf8(&bytes) else {
                set_error(&mut caller, "EINVAL", "Invalid TLS servername");
                return Ok(0);
            };
            if name.contains('\0') {
                set_error(&mut caller, "EINVAL", "Invalid TLS servername");
                return Ok(0);
            }
            match (ops.upgrade_tls)(id, name) {
                Ok(()) => Ok(1),
                Err((code, msg)) => {
                    set_error(&mut caller, code, &msg);
                    Ok(0)
                }
            }
        }
        _ => Ok(0),
    }
}

/// Link `offscript:node::{tcp_start, tcp_ctl}` imports when requested by a module.
pub fn link_node_tcp(
    linker: &mut Linker<UnikernelHostState>,
    wanted: &mut impl FnMut(&str, &str) -> bool,
) -> Result<()> {
    const N: &str = "offscript:node";
    if wanted(N, "tcp_start") {
        linker.func_wrap(N, "tcp_start", tcp_start)?;
    }
    if wanted(N, "tcp_ctl") {
        linker.func_wrap(N, "tcp_ctl", tcp_ctl)?;
    }
    Ok(())
}
