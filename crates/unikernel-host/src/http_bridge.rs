//! Multi-turn Ring-0 JS/HTTP request & response bridge (`__es.module_host`).
//!
//! One request turn is a short conversation with the HTTP epilogue that
//! `offscript vm` appends to handler modules (`VM_HTTP_EPILOGUE`,
//! `docs/unikernel-http-streaming.md`):
//!
//! | op  | argument            | result |
//! | --- | ------------------- | ------ |
//! | 102 | `ArrayBuffer` body  | stashes the raw body of the next `B` request |
//! | 100 | request string      | egress string, `\0P` (pending) or `\0B` + head (byte body follows) |
//! | 101 | —                   | poll a pending handler: same results as 100 |
//! | 103 | —                   | next body chunk: `Uint8Array`, `\0P`, `\0E` (end) or `\0X` + error |
//! | 104 | —                   | abandon the in-flight request (stalled or failed host side) |
//!
//! The common case (a settled UTF-8 `Response`) stays one `module_host(100)`
//! call with one bulk string copy. Pending handlers and stream reads pump
//! [`crate::timers::step_async_event_loop`] between polls and sleep until the
//! next guest timer deadline when nothing else can progress (bounded by
//! [`HTTP_TIMER_WAIT_BUDGET_NS`] per turn). Byte bodies cross
//! as `Uint8Array`s whose backing storage the host reads in bulk (one `memcpy`
//! per chunk) and ingress bodies as an `ArrayBuffer` the host builds around a
//! single `i8` array copy.

use alloc::vec::Vec;
use offscript_unikernel_abi::{
    HTTP_EGRESS_PREFIX_BINARY, HTTP_INGRESS_PREFIX_BINARY, HTTP_STREAM_FLAG_BODY,
    HTTP_STREAM_FLAG_EOF, HTTP_STREAM_FLAG_ERROR, HTTP_STREAM_FLAG_HEAD,
};
use wasmtime::{AnyRef, Instance, Result, Rooted, Store, Val, bail, ensure, format_err};

use crate::UnikernelHostState;

/// Largest body slice staged in guest RAM before it is flushed as one
/// [`HttpEgress::chunk`]. Bounds the guest copy of a multi-MiB body and the
/// Slot 3 pages a streamed response dirties.
pub const HTTP_STREAM_STAGE_MAX: usize = 128 * 1024;

const OP_REQUEST: i32 = 100;
const OP_POLL: i32 = 101;
const OP_STASH_BODY: i32 = 102;
const OP_NEXT_CHUNK: i32 = 103;
const OP_ABANDON: i32 = 104;

const TEXT_500: &[u8] = b"500\ncontent-type\ttext/plain;charset=UTF-8\n\n";

/// Longest one request turn sleeps on guest timers (`setTimeout` & co.)
/// before an unsettled handler is reported as stalled. Bounds turns whose
/// promise never settles while an unrelated `setInterval` keeps ticking.
pub const HTTP_TIMER_WAIT_BUDGET_NS: u64 = 30_000_000_000;

/// Per-turn timer-wait bookkeeping for [`JsRequestBridge::pump`].
#[derive(Default)]
struct TimerWait {
    slept_ns: u64,
    /// A deadline already due at the previous pump: if it is still pending
    /// after a poll, the runtime is not consuming it and waiting cannot help.
    due: Option<u64>,
}

/// Where a request's response goes besides the classic egress buffer.
pub trait HttpEgress {
    /// `true`: deliver byte bodies incrementally through [`Self::chunk`].
    /// `false`: buffer the whole response as classic egress
    /// (`STATUS\nname\tvalue\n...\n` + raw body bytes).
    fn streaming(&self) -> bool;

    /// Largest `B`-framed egress ([`HTTP_EGRESS_PREFIX_BINARY`]) the caller
    /// accepts in place of a stream for a byte body that completed within the
    /// turn (`0` = always stream). Only consulted while streaming.
    fn inline_binary_limit(&self) -> usize {
        0
    }

    /// Send a byte body that completed within the turn and is valid UTF-8 as
    /// classic text egress (`STATUS\nheaders\n\nbody`) instead of `B`
    /// framing or chunks: for transports that only carry text without exits
    /// (the SPSC ring). Only consulted while streaming.
    fn utf8_bytes_as_text(&self) -> bool {
        false
    }

    /// Called before an operation that may leave the guest mid-request
    /// (async pump with pending host fetches or sockets, [`Self::chunk`]).
    /// `false`: the turn can no longer take exits and is dropped (the
    /// bridge abandons it and reports [`DispatchOutcome::Dropped`]).
    fn before_exit(&mut self) -> bool {
        true
    }

    /// Whether [`Self::before_exit`] refused, dropping the turn.
    fn dropped(&self) -> bool {
        false
    }

    /// One `HttpStreamChunkDesc` worth of response: `flags` are
    /// `HTTP_STREAM_FLAG_*`; `headers` (`name\tvalue\n`*) is valid with
    /// `HTTP_STREAM_FLAG_HEAD`, `body` with `HTTP_STREAM_FLAG_BODY`. Both
    /// slices live in identity-mapped guest RAM (Rust heap).
    fn chunk(&mut self, flags: u32, status: u32, headers: &[u8], body: &[u8]) -> Result<()>;
}

/// Buffer-only egress (no streaming, never exits mid-request on its own).
pub struct BufferedEgress;

impl HttpEgress for BufferedEgress {
    fn streaming(&self) -> bool {
        false
    }
    fn chunk(&mut self, _: u32, _: u32, _: &[u8], _: &[u8]) -> Result<()> {
        bail!("BufferedEgress does not stream")
    }
}

/// How [`JsRequestBridge::dispatch_ingress`] delivered the response.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DispatchOutcome {
    /// `out` holds classic egress (text, or raw bytes after the blank line).
    Egress,
    /// `out` holds `B`-framed binary egress (fits `inline_binary_limit`).
    BinaryEgress,
    /// Every byte went through [`HttpEgress::chunk`]; `out` is empty.
    Streamed,
    /// The egress refused to leave the guest ([`HttpEgress::before_exit`]):
    /// the turn was abandoned and nothing more is sent for it.
    Dropped,
}

/// Cached Wasmtime handle set for zero-lookup multi-turn JS request dispatch
/// through `rt_inst`'s `func/fs_module_host` (`__es.module_host(100, reqStr)`).
pub struct JsRequestBridge {
    runtime: Instance,
    make_string: wasmtime::Func,
    units_pre: wasmtime::ArrayRefPre,
    module_host: wasmtime::TypedFunc<(i32, Option<Rooted<AnyRef>>), Option<Rooted<AnyRef>>>,
    str_len: wasmtime::TypedFunc<Option<Rooted<AnyRef>>, i32>,
    str_code: wasmtime::TypedFunc<(Option<Rooted<AnyRef>>, i32), i32>,
    bulk: Option<BulkStrings>,
    views: Option<ByteViews>,
}

/// Bulk (one-`memcpy`) string crossings via the runtime's host-crossing
/// helpers (`fs_string_from_ascii_bytes`, `fs_string_flat`, `fs_string_start`),
/// replacing one Wasm call per UTF-16 unit on each request and response.
struct BulkStrings {
    from_ascii: wasmtime::Func,
    bytes_pre: wasmtime::ArrayRefPre,
    flat: wasmtime::Func,
    start: wasmtime::Func,
    string_ty: wasmtime::HeapType,
}

impl BulkStrings {
    fn try_new(store: &mut wasmtime::Store<UnikernelHostState>, runtime: &Instance) -> Option<Self> {
        let from_ascii = runtime.get_func(&mut *store, "func/fs_string_from_ascii_bytes")?;
        let flat = runtime.get_func(&mut *store, "func/fs_string_flat")?;
        let start = runtime.get_func(&mut *store, "func/fs_string_start")?;
        let ty = from_ascii.ty(&*store);
        let bytes_ty = ty.param(0)?.as_ref()?.heap_type().as_concrete_array()?.clone();
        if !bytes_ty.element_type().is_i8() {
            return None;
        }
        let string_ty = ty.result(0)?.as_ref()?.heap_type().clone();
        if !string_ty.is_concrete() {
            return None;
        }
        let bytes_pre = wasmtime::ArrayRefPre::new(&mut *store, bytes_ty);
        Some(Self {
            from_ascii,
            bytes_pre,
            flat,
            start,
            string_ty,
        })
    }

    /// Wrap ASCII `text` as a runtime string with one allocation + `memcpy`.
    fn ascii_string(
        &self,
        store: &mut wasmtime::RootScope<&mut wasmtime::Store<UnikernelHostState>>,
        text: &[u8],
    ) -> Result<Rooted<AnyRef>> {
        let bytes = wasmtime::ArrayRef::new_from_i8_slice(&mut *store, &self.bytes_pre, text)?;
        let mut made = [Val::AnyRef(None)];
        self.from_ascii.call(
            &mut *store,
            &[Val::AnyRef(Some(bytes.to_anyref())), Val::I32(text.len() as i32)],
            &mut made,
        )?;
        match made[0] {
            Val::AnyRef(Some(s)) => Ok(s),
            _ => bail!("fs_string_from_ascii_bytes returned null"),
        }
    }

    /// Append a flat/rope `$String` as UTF-8 with one bulk range borrow.
    /// Returns `false` (nothing written) for other values (e.g. static literals).
    fn append_utf8(
        &self,
        store: &mut wasmtime::RootScope<&mut wasmtime::Store<UnikernelHostState>>,
        val: Rooted<AnyRef>,
        str_len: &wasmtime::TypedFunc<Option<Rooted<AnyRef>>, i32>,
        out: &mut Vec<u8>,
    ) -> Result<bool> {
        if !val.matches_ty(&*store, &self.string_ty)? {
            return Ok(false);
        }
        let len = str_len.call(&mut *store, Some(val))?.max(0) as usize;
        let arg = [Val::AnyRef(Some(val))];
        let mut res = [Val::I32(0)];
        self.start.call(&mut *store, &arg, &mut res)?;
        let start = res[0].unwrap_i32().max(0) as u32;
        let mut data = [Val::AnyRef(None)];
        self.flat.call(&mut *store, &arg, &mut data)?;
        let Some(arr) = data[0].unwrap_anyref().and_then(|a| a.as_array(&*store).ok().flatten()) else {
            return Ok(false);
        };
        let end = start
            .checked_add(len as u32)
            .ok_or_else(|| format_err!("string range overflow"))?;
        if arr.ty(&*store)?.element_type().is_i8() {
            arr.with_i8_range(&mut *store, start..end, |b| {
                if b.is_ascii() {
                    out.extend_from_slice(b);
                } else {
                    // One-byte (Latin-1) units: widen to UTF-8.
                    out.reserve(b.len() + b.len() / 2);
                    for &c in b {
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(char::from(c).encode_utf8(&mut buf).as_bytes());
                    }
                }
            })?;
        } else {
            arr.with_i16_le_range(&mut *store, start..end, |b| {
                out.reserve(b.len());
                let units = b.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]]));
                for ch in core::char::decode_utf16(units) {
                    let c = ch.unwrap_or(core::char::REPLACEMENT_CHARACTER);
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
            })?;
        }
        Ok(true)
    }
}

// Field indices of the runtime's GC layouts (crates/wasm-runtime/src/wasm.rs),
// checked once by `ByteViews::try_new` and on every access.
const OBJECT_FIELDS: usize = 9;
const OBJECT_VALUE: usize = 8;
const BUFFER_STORAGE: usize = 0;
const BUFFER_DETACHED: usize = 3;
const VIEW_BUFFER: usize = 0;
const VIEW_OFFSET: usize = 1;
const VIEW_LENGTH: usize = 2;
const VIEW_FLAGS: usize = 3;
const VIEW_OWNER: usize = 4;
/// `Uint8ArrayRecord.length_tracking` bits: length-tracking (0), DataView (3),
/// 2/4-byte elements (4, 5).
const VIEW_TRACKING: i32 = 1;
const VIEW_NOT_BYTES: i32 = 8 | 16 | 32;

/// Bulk `ArrayBuffer` / `Uint8Array` crossings without per-byte calls: the host
/// wraps one `i8` array copy as an `ArrayBuffer` (ingress) and borrows a
/// view's backing storage — a GC byte array or a `LinearBytes` run of the
/// runtime's linear memory — for one `memcpy` (egress).
struct ByteViews {
    new_buffer: wasmtime::Func,
    object_ty: wasmtime::StructType,
    record_pre: wasmtime::StructRefPre,
    storage_pre: wasmtime::ArrayRefPre,
    memory: Option<wasmtime::Memory>,
}

impl ByteViews {
    fn try_new(store: &mut Store<UnikernelHostState>, runtime: &Instance) -> Result<Option<Self>> {
        let Some(new_buffer) = runtime.get_func(&mut *store, "func/fs_uint8array_new_buffer") else {
            return Ok(None);
        };
        let memory = runtime.get_memory(&mut *store, "memory");
        let mut scope = wasmtime::RootScope::new(&mut *store);
        // Probe an empty `ArrayBuffer` for the Object / ArrayBufferRecord / storage types.
        let mut made = [Val::AnyRef(None)];
        new_buffer.call(&mut scope, &[Val::I32(0)], &mut made)?;
        let Some(obj) = made[0].unwrap_anyref().and_then(|a| a.as_struct(&scope).ok().flatten())
        else {
            return Ok(None);
        };
        let object_ty = obj.ty(&scope)?;
        if object_ty.fields().len() != OBJECT_FIELDS {
            return Ok(None);
        }
        let Some(record) = obj
            .field(&mut scope, OBJECT_VALUE)?
            .unwrap_anyref()
            .and_then(|a| a.as_struct(&scope).ok().flatten())
        else {
            return Ok(None);
        };
        let record_ty = record.ty(&scope)?;
        if record_ty.fields().len() != 4 {
            return Ok(None);
        }
        let Some(storage) = record
            .field(&mut scope, BUFFER_STORAGE)?
            .unwrap_anyref()
            .and_then(|a| a.as_array(&scope).ok().flatten())
        else {
            return Ok(None);
        };
        let storage_ty = storage.ty(&scope)?;
        if !storage_ty.element_type().is_i8() {
            return Ok(None);
        }
        let record_pre = wasmtime::StructRefPre::new(&mut scope, record_ty);
        let storage_pre = wasmtime::ArrayRefPre::new(&mut scope, storage_ty);
        Ok(Some(Self {
            new_buffer,
            object_ty,
            record_pre,
            storage_pre,
            memory,
        }))
    }

    /// A fixed-length `ArrayBuffer` holding a copy of `bytes` (one `memcpy`).
    fn array_buffer(
        &self,
        scope: &mut wasmtime::RootScope<&mut Store<UnikernelHostState>>,
        bytes: &[u8],
    ) -> Result<Rooted<AnyRef>> {
        let len = i32::try_from(bytes.len()).map_err(|_| format_err!("request body too large"))?;
        let storage = wasmtime::ArrayRef::new_from_i8_slice(&mut *scope, &self.storage_pre, bytes)?;
        let record = wasmtime::StructRef::new(
            &mut *scope,
            &self.record_pre,
            &[
                Val::AnyRef(Some(storage.to_anyref())),
                Val::I32(len),
                Val::I32(0),
                Val::I32(0),
            ],
        )?;
        let mut made = [Val::AnyRef(None)];
        self.new_buffer.call(&mut *scope, &[Val::I32(0)], &mut made)?;
        let obj = made[0]
            .unwrap_anyref()
            .ok_or_else(|| format_err!("fs_uint8array_new_buffer returned null"))?
            .unwrap_struct(&*scope)?;
        obj.set_field(&mut *scope, OBJECT_VALUE, Val::AnyRef(Some(record.to_anyref())))?;
        Ok(obj.to_anyref())
    }

    /// `Some(view)` when `val` is a runtime `Object` (the epilogue only ever
    /// returns `Uint8Array`s or strings from the byte-body ops).
    fn as_object(
        &self,
        scope: &mut wasmtime::RootScope<&mut Store<UnikernelHostState>>,
        val: Rooted<AnyRef>,
    ) -> Result<Option<Rooted<wasmtime::StructRef>>> {
        let Some(obj) = val.as_struct(&*scope)? else {
            return Ok(None);
        };
        Ok(obj.matches_ty(&*scope, &self.object_ty)?.then_some(obj))
    }

    /// Borrow the bytes of a `Uint8Array` for one synchronous read.
    fn with_view_bytes<R>(
        &self,
        scope: &mut wasmtime::RootScope<&mut Store<UnikernelHostState>>,
        obj: Rooted<wasmtime::StructRef>,
        read: impl FnOnce(&[u8]) -> R,
    ) -> Result<R> {
        fn struct_field(
            scope: &mut wasmtime::RootScope<&mut Store<UnikernelHostState>>,
            s: Rooted<wasmtime::StructRef>,
            i: usize,
        ) -> Result<Option<Rooted<wasmtime::StructRef>>> {
            match s.field(&mut *scope, i)?.unwrap_anyref() {
                Some(a) => a.as_struct(&*scope),
                None => Ok(None),
            }
        }
        fn i32_field(
            scope: &mut wasmtime::RootScope<&mut Store<UnikernelHostState>>,
            s: Rooted<wasmtime::StructRef>,
            i: usize,
        ) -> Result<i32> {
            s.field(&mut *scope, i)?
                .i32()
                .ok_or_else(|| format_err!("unexpected typed-array layout"))
        }
        let view = struct_field(scope, obj, OBJECT_VALUE)?
            .ok_or_else(|| format_err!("body chunk is not a Uint8Array"))?;
        ensure!(view.ty(&*scope)?.fields().len() == 5, "body chunk is not a Uint8Array");
        let flags = i32_field(scope, view, VIEW_FLAGS)?;
        ensure!(flags & VIEW_NOT_BYTES == 0, "body chunk is not a Uint8Array");
        let offset = i32_field(scope, view, VIEW_OFFSET)?.max(0) as u32;
        let owner = match struct_field(scope, view, VIEW_OWNER)? {
            Some(owner) => owner,
            None => {
                let buffer = struct_field(scope, view, VIEW_BUFFER)?
                    .ok_or_else(|| format_err!("Uint8Array without a buffer"))?;
                struct_field(scope, buffer, OBJECT_VALUE)?
                    .ok_or_else(|| format_err!("Uint8Array over an unsupported buffer"))?
            }
        };
        ensure!(owner.ty(&*scope)?.fields().len() == 4, "Uint8Array over an unsupported buffer");
        ensure!(i32_field(scope, owner, BUFFER_DETACHED)? == 0, "Uint8Array buffer is detached");
        let storage = owner
            .field(&mut *scope, BUFFER_STORAGE)?
            .unwrap_anyref()
            .copied()
            .ok_or_else(|| format_err!("ArrayBuffer without storage"))?;
        if let Some(array) = storage.as_array(&*scope)? {
            let available = array.len(&*scope)?;
            let width = match array.ty(&*scope)?.element_type() {
                wasmtime::StorageType::I8 => 1,
                wasmtime::StorageType::I16 => 2,
                wasmtime::StorageType::ValType(wasmtime::ValType::I32) => 4,
                wasmtime::StorageType::ValType(wasmtime::ValType::I64) => 8,
                _ => bail!("ArrayBuffer storage is not bytes"),
            };
            let total = available.saturating_mul(width);
            let len = if flags & VIEW_TRACKING != 0 {
                total.saturating_sub(offset)
            } else {
                i32_field(scope, view, VIEW_LENGTH)?.max(0) as u32
            };
            let end = offset
                .checked_add(len)
                .filter(|&e| e <= total)
                .ok_or_else(|| format_err!("Uint8Array out of bounds"))?;
            return array.with_integer_bytes(&mut *scope, offset..end, read);
        }
        // `LinearBytes { address, length, sentinel }`: a run of the runtime's linear memory.
        let linear = storage
            .as_struct(&*scope)?
            .ok_or_else(|| format_err!("ArrayBuffer storage is not bytes"))?;
        ensure!(linear.ty(&*scope)?.fields().len() == 3, "external ArrayBuffer storage is unsupported");
        let address = i32_field(scope, linear, 0)? as u32 as usize;
        let total = i32_field(scope, linear, 1)?.max(0) as u32;
        let len = if flags & VIEW_TRACKING != 0 {
            total.saturating_sub(offset)
        } else {
            i32_field(scope, view, VIEW_LENGTH)?.max(0) as u32
        };
        ensure!(
            offset.checked_add(len).is_some_and(|e| e <= total),
            "Uint8Array out of bounds"
        );
        let memory = self.memory.ok_or_else(|| format_err!("missing runtime memory"))?;
        let start = address + offset as usize;
        let bytes = memory
            .data(&*scope)
            .get(start..start + len as usize)
            .ok_or_else(|| format_err!("invalid linear ArrayBuffer storage"))?;
        Ok(read(bytes))
    }
}

/// One `module_host` result, read out of the GC heap.
enum Reply {
    /// Classic egress text (already in `out`).
    Egress,
    Pending,
    /// `\0B` + head: a byte body follows (head is `out[2..]`).
    Bytes,
    /// Body chunk bytes were consumed by the reader callback.
    Chunk,
    Eof,
    /// `\0X` + message (message is `out[2..]`).
    Failed,
}

impl JsRequestBridge {
    pub fn try_new(
        store: &mut wasmtime::Store<UnikernelHostState>,
        runtime: &Instance,
    ) -> Result<Option<Self>> {
        let Some(make_string) = runtime.get_func(&mut *store, "func/fs_string_from_units") else {
            return Ok(None);
        };
        let Some(units_type) = make_string
            .ty(&*store)
            .param(0)
            .and_then(|ty| ty.as_ref()?.heap_type().as_concrete_array().cloned())
        else {
            return Ok(None);
        };
        let Some(mh_func) = runtime.get_func(&mut *store, "func/fs_module_host") else {
            return Ok(None);
        };
        let Some(len_func) = runtime.get_func(&mut *store, "func/fs_regex_string_length") else {
            return Ok(None);
        };
        let Some(code_func) = runtime.get_func(&mut *store, "func/fs_regex_string_code") else {
            return Ok(None);
        };
        let units_pre = wasmtime::ArrayRefPre::new(&mut *store, units_type);
        let module_host = mh_func.typed(&*store)?;
        let str_len = len_func.typed(&*store)?;
        let str_code = code_func.typed(&*store)?;
        let bulk = BulkStrings::try_new(&mut *store, runtime);
        let views = ByteViews::try_new(&mut *store, runtime)?;
        Ok(Some(Self {
            runtime: *runtime,
            make_string,
            units_pre,
            module_host,
            str_len,
            str_code,
            bulk,
            views,
        }))
    }

    #[inline]
    pub fn runtime_instance(&self) -> &Instance {
        &self.runtime
    }

    /// Whether binary (`B`) ingress and byte-body egress are available.
    #[inline]
    pub fn supports_bytes(&self) -> bool {
        self.views.is_some()
    }

    /// Buffered dispatch of a UTF-8 request string (classic egress in `out`).
    pub fn dispatch(
        &self,
        store: &mut wasmtime::Store<UnikernelHostState>,
        req_utf8: &str,
        out: &mut Vec<u8>,
    ) -> Result<()> {
        self.dispatch_ingress(store, req_utf8.as_bytes(), out, &mut BufferedEgress)?;
        Ok(())
    }

    /// Run one request turn for `ingress` (`L`/`E`/JSON framing, or binary
    /// [`HTTP_INGRESS_PREFIX_BINARY`] framing), driving pending handlers and
    /// byte bodies to completion through `egress`.
    pub fn dispatch_ingress(
        &self,
        store: &mut Store<UnikernelHostState>,
        ingress: &[u8],
        out: &mut Vec<u8>,
        egress: &mut dyn HttpEgress,
    ) -> Result<DispatchOutcome> {
        match self.turn(store, ingress, out, egress) {
            Err(_) if egress.dropped() => {
                self.abandon(store)?;
                out.clear();
                Ok(DispatchOutcome::Dropped)
            }
            other => other,
        }
    }

    fn turn(
        &self,
        store: &mut Store<UnikernelHostState>,
        ingress: &[u8],
        out: &mut Vec<u8>,
        egress: &mut dyn HttpEgress,
    ) -> Result<DispatchOutcome> {
        out.clear();
        let mut reply = {
            let mut scope = wasmtime::RootScope::new(&mut *store);
            let req = if ingress.first() == Some(&HTTP_INGRESS_PREFIX_BINARY) && ingress.len() >= 5 {
                let head_len = u32::from_le_bytes([ingress[1], ingress[2], ingress[3], ingress[4]]) as usize;
                let body_at = 5usize
                    .checked_add(head_len)
                    .filter(|&e| e <= ingress.len())
                    .ok_or_else(|| format_err!("binary ingress head exceeds payload"))?;
                let views = self
                    .views
                    .as_ref()
                    .ok_or_else(|| format_err!("runtime lacks ArrayBuffer host crossings"))?;
                let buffer = views.array_buffer(&mut scope, &ingress[body_at..])?;
                self.module_host.call(&mut scope, (OP_STASH_BODY, Some(buffer)))?;
                // `B` + `METHOD\tURL\n` + headers: the epilogue takes the body from the stash.
                let mut head = Vec::with_capacity(head_len + 1);
                head.push(b'B');
                head.extend_from_slice(&ingress[5..body_at]);
                self.make_text(&mut scope, &head)?
            } else {
                self.make_text(&mut scope, ingress)?
            };
            let resp = self.module_host.call(&mut scope, (OP_REQUEST, Some(req)))?;
            self.read_reply(&mut scope, resp, out, &mut |_| {})?
        };
        let mut wait = TimerWait::default();
        loop {
            match reply {
                Reply::Egress => return Ok(DispatchOutcome::Egress),
                Reply::Pending => {
                    if !self.pump(store, egress, &mut wait)? {
                        // Idle event loop: one final drain + poll, then give up.
                        reply = self.call_op(store, OP_POLL, out, &mut |_| {})?;
                        if matches!(reply, Reply::Pending) {
                            self.abandon(store)?;
                            out.clear();
                            out.extend_from_slice(TEXT_500);
                            out.extend_from_slice(
                                b"async response stalled: the handler's promise is pending with no fetch or I/O in flight and no timer due within the turn's wait budget",
                            );
                            return Ok(DispatchOutcome::Egress);
                        }
                        continue;
                    }
                    reply = self.call_op(store, OP_POLL, out, &mut |_| {})?;
                }
                Reply::Bytes => {
                    out.drain(..2);
                    return self.byte_body(store, out, egress, &mut wait);
                }
                Reply::Chunk | Reply::Eof | Reply::Failed => {
                    self.abandon(store)?;
                    out.clear();
                    out.extend_from_slice(TEXT_500);
                    out.extend_from_slice(b"unexpected HTTP bridge reply");
                    return Ok(DispatchOutcome::Egress);
                }
            }
        }
    }

    /// Pump the async event loop once; `false` when nothing was left to do.
    /// Advance the guest event loop for a pending turn. `false` = idle: no
    /// fetch or socket progressed and no timer is due within the budget.
    fn pump(
        &self,
        store: &mut Store<UnikernelHostState>,
        egress: &mut dyn HttpEgress,
        wait: &mut TimerWait,
    ) -> Result<bool> {
        // Fetch completions, non-spinning host timer sleeps, and sockets may
        // exit to the host, so detach the SPSC ring first when active.
        if (crate::timers::has_pending_async_work(store.data())
            || crate::timers::socket_poller().is_some())
            && !egress.before_exit()
        {
            bail!("request turn dropped before an exit");
        }
        if crate::timers::step_async_event_loop(store, &self.runtime)? {
            return Ok(true);
        }
        // Guest timers live in the shared-host table and fire from the
        // epilogue's drain once due: sleep until the earliest deadline.
        let Some(deadline) = store.data().shared.next_deadline_ns() else {
            return Ok(false);
        };
        let state = store.data_mut();
        let now = state.monotonic_ns();
        if deadline <= now {
            let stuck = wait.due == Some(deadline);
            wait.due = Some(deadline);
            return Ok(!stuck);
        }
        let delta = deadline - now;
        if wait.slept_ns.saturating_add(delta) > HTTP_TIMER_WAIT_BUDGET_NS {
            return Ok(false);
        }
        wait.slept_ns += delta;
        wait.due = None;
        let cycles = (delta as u128 * state.tsc_khz() as u128 / 1_000_000) as u64;
        let target = (state.callbacks.read_tsc)().saturating_add(cycles);
        (state.callbacks.sleep_until_tsc)(target);
        Ok(true)
    }

    fn abandon(&self, store: &mut Store<UnikernelHostState>) -> Result<()> {
        let mut scope = wasmtime::RootScope::new(&mut *store);
        self.module_host.call(&mut scope, (OP_ABANDON, None))?;
        Ok(())
    }

    fn call_op(
        &self,
        store: &mut Store<UnikernelHostState>,
        op: i32,
        out: &mut Vec<u8>,
        on_bytes: &mut dyn FnMut(&[u8]),
    ) -> Result<Reply> {
        out.clear();
        let mut scope = wasmtime::RootScope::new(&mut *store);
        let resp = self.module_host.call(&mut scope, (op, None))?;
        self.read_reply(&mut scope, resp, out, on_bytes)
    }

    /// Stream (or buffer) the byte body that follows a `\0B` head in `out`.
    fn byte_body(
        &self,
        store: &mut Store<UnikernelHostState>,
        out: &mut Vec<u8>,
        egress: &mut dyn HttpEgress,
        wait: &mut TimerWait,
    ) -> Result<DispatchOutcome> {
        let streaming = egress.streaming();
        let status_end = out.iter().position(|&b| b == b'\n').unwrap_or(out.len());
        let status = core::str::from_utf8(&out[..status_end])
            .ok()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(200);
        let head_len = out.len();
        if !streaming {
            // Classic egress: head + blank line + raw body bytes.
            out.push(b'\n');
        }
        let mut stream = StreamState {
            status,
            status_end,
            head_len,
            staged: Vec::new(),
            head_sent: false,
            streaming,
        };
        let mut msg = Vec::new();
        loop {
            let reply = {
                let mut scope = wasmtime::RootScope::new(&mut *store);
                let resp = self.module_host.call(&mut scope, (OP_NEXT_CHUNK, None))?;
                let mut failed = None;
                let reply = self.read_reply(&mut scope, resp, &mut msg, &mut |bytes| {
                    if let Err(e) = stream.push(out, bytes, egress) {
                        failed = Some(e);
                    }
                })?;
                if let Some(e) = failed {
                    return Err(e);
                }
                reply
            };
            match reply {
                Reply::Chunk => {}
                Reply::Pending => {
                    // Commit the head (and anything staged) before waiting.
                    stream.flush(out, egress, 0)?;
                    if !self.pump(store, egress, wait)? {
                        let mut failed = None;
                        let again = self.call_op(store, OP_NEXT_CHUNK, &mut msg, &mut |bytes| {
                            if let Err(e) = stream.push(out, bytes, egress) {
                                failed = Some(e);
                            }
                        })?;
                        if let Some(e) = failed {
                            return Err(e);
                        }
                        if matches!(again, Reply::Pending) {
                            self.abandon(store)?;
                            return stream.fail(out, egress, b"response body stream stalled");
                        }
                        if let Some(done) = stream.after(again, out, egress, &msg)? {
                            return Ok(done);
                        }
                    }
                }
                other => {
                    if let Some(done) = stream.after(other, out, egress, &msg)? {
                        return Ok(done);
                    }
                }
            }
        }
    }

    /// Make a runtime string from UTF-8 request bytes (bulk for ASCII).
    fn make_text(
        &self,
        scope: &mut wasmtime::RootScope<&mut Store<UnikernelHostState>>,
        text: &[u8],
    ) -> Result<Rooted<AnyRef>> {
        if let Some(bulk) = &self.bulk
            && text.is_ascii()
        {
            return bulk.ascii_string(scope, text);
        }
        let text = core::str::from_utf8(text).map_err(|_| format_err!("non-UTF-8 JS request ingress"))?;
        let units_vals: Vec<Val> = text.encode_utf16().map(|u| Val::I32(u as i32)).collect();
        let arr = wasmtime::ArrayRef::new_fixed(&mut *scope, &self.units_pre, &units_vals)?;
        let mut made = [Val::AnyRef(None)];
        self.make_string
            .call(&mut *scope, &[Val::AnyRef(Some(arr.to_anyref()))], &mut made)?;
        match made[0] {
            Val::AnyRef(Some(s)) => Ok(s),
            _ => bail!("fs_string_from_units returned null"),
        }
    }

    /// Classify one `module_host` result: strings land in `out` (UTF-8),
    /// `Uint8Array` bytes go to `on_bytes`.
    fn read_reply(
        &self,
        scope: &mut wasmtime::RootScope<&mut Store<UnikernelHostState>>,
        resp: Option<Rooted<AnyRef>>,
        out: &mut Vec<u8>,
        on_bytes: &mut dyn FnMut(&[u8]),
    ) -> Result<Reply> {
        out.clear();
        let Some(val) = resp else {
            return Ok(Reply::Egress);
        };
        let is_string = match &self.bulk {
            Some(bulk) => bulk.append_utf8(scope, val, &self.str_len, out)?,
            None => false,
        };
        if !is_string {
            if let Some(views) = &self.views
                && let Some(obj) = views.as_object(scope, val)?
            {
                views.with_view_bytes(scope, obj, |b| on_bytes(b))?;
                return Ok(Reply::Chunk);
            }
            let len = self.str_len.call(&mut *scope, Some(val))?.max(0) as usize;
            let mut utf16 = Vec::with_capacity(len);
            for i in 0..len {
                utf16.push(self.str_code.call(&mut *scope, (Some(val), i as i32))? as u16);
            }
            for ch in core::char::decode_utf16(utf16) {
                let c = ch.unwrap_or(core::char::REPLACEMENT_CHARACTER);
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
        Ok(match out.as_slice() {
            [0, b'P', ..] => Reply::Pending,
            [0, b'B', ..] => Reply::Bytes,
            [0, b'E', ..] => Reply::Eof,
            [0, b'X', ..] => Reply::Failed,
            _ => Reply::Egress,
        })
    }
}

/// Byte-body delivery state for one response.
struct StreamState {
    status: u32,
    /// End of the status line / length of the head within `out`.
    status_end: usize,
    head_len: usize,
    staged: Vec<u8>,
    head_sent: bool,
    streaming: bool,
}

impl StreamState {
    fn headers<'a>(&self, out: &'a [u8]) -> &'a [u8] {
        let from = (self.status_end + 1).min(self.head_len);
        &out[from..self.head_len]
    }

    fn push(&mut self, out: &mut Vec<u8>, mut bytes: &[u8], egress: &mut dyn HttpEgress) -> Result<()> {
        if !self.streaming {
            out.extend_from_slice(bytes);
            return Ok(());
        }
        while !bytes.is_empty() {
            let room = HTTP_STREAM_STAGE_MAX - self.staged.len();
            let take = room.min(bytes.len());
            if self.staged.capacity() == 0 {
                self.staged.reserve(bytes.len().min(HTTP_STREAM_STAGE_MAX));
            }
            self.staged.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if self.staged.len() == HTTP_STREAM_STAGE_MAX {
                self.flush(out, egress, 0)?;
            }
        }
        Ok(())
    }

    /// Emit staged bytes (and the head, once) with `extra` flags.
    fn flush(&mut self, out: &[u8], egress: &mut dyn HttpEgress, extra: u32) -> Result<()> {
        if !self.streaming {
            return Ok(());
        }
        let mut flags = extra;
        if !self.head_sent {
            flags |= HTTP_STREAM_FLAG_HEAD;
        }
        if !self.staged.is_empty() {
            flags |= HTTP_STREAM_FLAG_BODY;
        }
        if flags == 0 {
            return Ok(());
        }
        if !egress.before_exit() {
            bail!("request turn dropped before a stream chunk");
        }
        egress.chunk(flags, self.status, self.headers(out), &self.staged)?;
        self.head_sent = true;
        self.staged.clear();
        Ok(())
    }

    /// Handle a terminal (or unexpected) chunk reply.
    fn after(
        &mut self,
        reply: Reply,
        out: &mut Vec<u8>,
        egress: &mut dyn HttpEgress,
        msg: &[u8],
    ) -> Result<Option<DispatchOutcome>> {
        match reply {
            Reply::Chunk | Reply::Pending => Ok(None),
            Reply::Eof => self.finish(out, egress).map(Some),
            Reply::Failed => self.fail(out, egress, msg.get(2..).unwrap_or(&[])).map(Some),
            Reply::Egress | Reply::Bytes => {
                self.fail(out, egress, b"unexpected HTTP bridge reply").map(Some)
            }
        }
    }

    fn finish(&mut self, out: &mut Vec<u8>, egress: &mut dyn HttpEgress) -> Result<DispatchOutcome> {
        if !self.streaming {
            return Ok(DispatchOutcome::Egress);
        }
        if !self.head_sent {
            if egress.utf8_bytes_as_text() && core::str::from_utf8(&self.staged).is_ok() {
                // Same bytes as the pre-stream text path: `head` + blank line + body.
                out.truncate(self.head_len);
                out.push(b'\n');
                out.extend_from_slice(&self.staged);
                self.staged = Vec::new();
                return Ok(DispatchOutcome::Egress);
            }
            let framed = 5 + self.head_len + self.staged.len();
            if framed <= egress.inline_binary_limit() {
                // Small body completed within the turn: one `B`-framed egress.
                let mut framed_out = Vec::with_capacity(framed);
                framed_out.push(HTTP_EGRESS_PREFIX_BINARY);
                framed_out.extend_from_slice(&(self.head_len as u32).to_le_bytes());
                framed_out.extend_from_slice(&out[..self.head_len]);
                framed_out.extend_from_slice(&self.staged);
                *out = framed_out;
                self.staged = Vec::new();
                return Ok(DispatchOutcome::BinaryEgress);
            }
        }
        self.flush(out, egress, HTTP_STREAM_FLAG_EOF)?;
        out.clear();
        self.staged = Vec::new();
        Ok(DispatchOutcome::Streamed)
    }

    fn fail(&mut self, out: &mut Vec<u8>, egress: &mut dyn HttpEgress, msg: &[u8]) -> Result<DispatchOutcome> {
        self.staged = Vec::new();
        if !self.streaming || !self.head_sent {
            // Nothing committed yet: a plain 500.
            out.clear();
            out.extend_from_slice(TEXT_500);
            out.extend_from_slice(b"response body failed: ");
            out.extend_from_slice(msg);
            return Ok(DispatchOutcome::Egress);
        }
        if !egress.before_exit() {
            bail!("request turn dropped before a stream chunk");
        }
        egress.chunk(
            HTTP_STREAM_FLAG_ERROR | HTTP_STREAM_FLAG_EOF,
            self.status,
            &[],
            &[],
        )?;
        out.clear();
        Ok(DispatchOutcome::Streamed)
    }
}
