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
//! | 101 | "" on final poll   | poll a pending handler: same results as 100 |
//! | 111 | "" on final poll   | fast poll, same idle marker as 101 |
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
use core::cell::{Cell, RefCell};
use offscript_unikernel_abi::{
    HTTP_EGRESS_BIN_MAGIC, HTTP_EGRESS_FLAG_IN_FLIGHT, HTTP_EGRESS_PREFIX_BINARY,
    HTTP_INGRESS_BIN_MAGIC, HTTP_INGRESS_PACKET_BATCH_MAGIC, HTTP_INGRESS_PREFIX_BINARY,
    HTTP_METHOD_CUSTOM, HTTP_METHOD_DELETE, HTTP_METHOD_GET, HTTP_METHOD_HEAD,
    HTTP_METHOD_OPTIONS, HTTP_METHOD_PATCH, HTTP_METHOD_POST, HTTP_METHOD_PUT,
    HTTP_REQ_FLAG_BINARY_BODY, HTTP_REQ_FLAG_HAS_HEADERS, HTTP_REQ_FLAG_HAS_TEXT_BODY,
    HTTP_REQ_FLAG_LAZY, HTTP_REQ_FLAG_TEXT_ASCII, HTTP_STREAM_FLAG_BODY, HTTP_STREAM_FLAG_EOF,
    HTTP_STREAM_FLAG_ERROR, HTTP_STREAM_FLAG_HEAD,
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
const OP_FAST_POLL: i32 = 111;
/// Single-call ASCII binary batch (`1..=32` requests) writing `FSB1` straight
/// into a reusable JS `Uint8Array` (1 Wasm entry + 1 bulk copy to Slot 4).
const OP_FAST_BATCH: i32 = 112;
/// Resume the in-flight deferred request from an `OP_FAST_BATCH` turn.
const OP_FAST_RESUME: i32 = 113;
const FAST_BATCH_MAX: usize = 32;
/// Tag bit marking zero-rope fast requests in `module_host(op, arg)`:
/// bits 0..=2 = method_code, bit 3 = lazy, bit 4 = binary_body,
/// bit 5 = has_headers, bit 6 = has_text_body, bits 8..=23 = url_len.
const OP_FAST_TAG: i32 = 1 << 24;

const FS_STRING_START_MASK: i32 = 0x1fff_ffff;
const FS_STRING_ASCII_FLAG: i32 = 1 << 29;
/// Shallow 1-byte ropes are walked straight into Slot 4 with zero GC allocation;
/// larger and mixed ropes try the runtime UTF-8 encoder before flattening.
const ROPE_DIRECT_MAX_DEPTH: i32 = 4;

const TEXT_500: &[u8] = b"500\ncontent-type\ttext/plain;charset=UTF-8\n\n";
const TEXT_PLAIN_CT: &[u8] = b"text/plain;charset=UTF-8";
const STALL_MSG: &[u8] = b"async response stalled: the handler's promise is pending with no fetch or I/O in flight and no timer due within the turn's wait budget";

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

    /// Optional writable Slot 4 shared response egress slab (`SLOT4_EGRESS_LEN` bytes).
    /// Returns `None` when Slot 4 is not mapped or unavailable for this egress.
    fn slot4_egress_mut(&mut self) -> Option<&mut [u8]> {
        None
    }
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
    /// Complete `FSB1` binary response frame(s) written directly into Slot 4 `0..len`.
    Slot4Binary(usize),
    /// Every byte went through [`HttpEgress::chunk`]; `out` is empty.
    Streamed,
    /// The egress refused to leave the guest ([`HttpEgress::before_exit`]):
    /// the turn was abandoned and nothing more is sent for it.
    Dropped,
}

/// In-flight state left behind by a `\0FSQ` binary batch turn, resumed on the
/// follow-up `C` turn.
enum DeferredFast {
    JsDeferred,
    PendingFast,
    PendingClassic,
    BytesHead(Vec<u8>),
    Overflow {
        status: u16,
        headers: Vec<(Vec<u8>, Vec<u8>)>,
        body: Vec<u8>,
    },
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
    /// Auto-detected support for `OP_FAST_TAG` and the response tuple in `VM_HTTP_EPILOGUE`
    /// (`None` until first `\0FSQ` turn; `Some(false)` for pre-Lane-3 `.cwasm`s).
    fast_epilogue: Cell<Option<bool>>,
    deferred: RefCell<Option<DeferredFast>>,
}

// ---------------------------------------------------------------------------
// Fast SWAR UTF-8 Encoders (direct to Slot 4 slice or classic Vec)
// ---------------------------------------------------------------------------

trait Utf8Sink {
    fn push_byte(&mut self, b: u8) -> bool;
    fn push_slice(&mut self, s: &[u8]) -> bool;
}

struct SliceSink<'a> {
    buf: &'a mut [u8],
    pos: usize,
}

impl Utf8Sink for SliceSink<'_> {
    #[inline(always)]
    fn push_byte(&mut self, b: u8) -> bool {
        if self.pos < self.buf.len() {
            self.buf[self.pos] = b;
            self.pos += 1;
            true
        } else {
            false
        }
    }

    #[inline(always)]
    fn push_slice(&mut self, s: &[u8]) -> bool {
        let end = self.pos + s.len();
        if end <= self.buf.len() {
            self.buf[self.pos..end].copy_from_slice(s);
            self.pos = end;
            true
        } else {
            false
        }
    }
}

impl Utf8Sink for Vec<u8> {
    #[inline(always)]
    fn push_byte(&mut self, b: u8) -> bool {
        self.push(b);
        true
    }

    #[inline(always)]
    fn push_slice(&mut self, s: &[u8]) -> bool {
        self.extend_from_slice(s);
        true
    }
}

#[inline]
fn first_non_ascii(s: &[u8]) -> usize {
    let mut i = 0;
    let chunks = s.len() & !7;
    while i < chunks {
        let w = u64::from_ne_bytes(s[i..i + 8].try_into().unwrap());
        if (w & 0x8080_8080_8080_8080) != 0 {
            while i < s.len() && s[i] < 0x80 {
                i += 1;
            }
            return i;
        }
        i += 8;
    }
    while i < s.len() && s[i] < 0x80 {
        i += 1;
    }
    i
}

/// Encode 1-byte Latin-1 units as UTF-8 into `sink`, bulk-copying ASCII runs
/// via 8-byte SWAR scans. Returns `false` if a fixed-capacity sink overflowed.
#[inline]
fn write_latin1_utf8<S: Utf8Sink>(sink: &mut S, mut src: &[u8]) -> bool {
    while !src.is_empty() {
        let ascii = first_non_ascii(src);
        if ascii > 0 {
            if !sink.push_slice(&src[..ascii]) {
                return false;
            }
            src = &src[ascii..];
            if src.is_empty() {
                break;
            }
        }
        let b = src[0];
        if !sink.push_slice(&[0xC0 | (b >> 6), 0x80 | (b & 0x3F)]) {
            return false;
        }
        src = &src[1..];
    }
    true
}

/// Encode UTF-16 LE bytes as UTF-8 into `sink` (matching `char::decode_utf16`
/// with U+FFFD for unpaired surrogates), using a 4-unit SWAR ASCII fast path.
#[inline]
fn write_utf16_le_utf8<S: Utf8Sink>(sink: &mut S, src_le: &[u8]) -> bool {
    let mut i = 0usize;
    let len = src_le.len() & !1;
    while i < len {
        if i + 8 <= len {
            let w = u64::from_le_bytes(src_le[i..i + 8].try_into().unwrap());
            if (w & 0xff80_ff80_ff80_ff80) == 0 {
                let bytes = [w as u8, (w >> 16) as u8, (w >> 32) as u8, (w >> 48) as u8];
                if !sink.push_slice(&bytes) {
                    return false;
                }
                i += 8;
                continue;
            }
        }
        let u = u16::from_le_bytes([src_le[i], src_le[i + 1]]);
        i += 2;
        if u < 0x80 {
            if !sink.push_byte(u as u8) {
                return false;
            }
        } else if u < 0x800 {
            if !sink.push_slice(&[0xC0 | (u >> 6) as u8, 0x80 | (u & 0x3F) as u8]) {
                return false;
            }
        } else if (0xD800..=0xDBFF).contains(&u) {
            if i + 2 <= len {
                let lo = u16::from_le_bytes([src_le[i], src_le[i + 1]]);
                if (0xDC00..=0xDFFF).contains(&lo) {
                    i += 2;
                    let cp = 0x10000 + (((u - 0xD800) as u32) << 10) + ((lo - 0xDC00) as u32);
                    if !sink.push_slice(&[
                        0xF0 | (cp >> 18) as u8,
                        0x80 | ((cp >> 12) & 0x3F) as u8,
                        0x80 | ((cp >> 6) & 0x3F) as u8,
                        0x80 | (cp & 0x3F) as u8,
                    ]) {
                        return false;
                    }
                    continue;
                }
            }
            if !sink.push_slice(&[0xEF, 0xBF, 0xBD]) {
                return false;
            }
        } else if (0xDC00..=0xDFFF).contains(&u) {
            if !sink.push_slice(&[0xEF, 0xBF, 0xBD]) {
                return false;
            }
        } else if !sink.push_slice(&[
            0xE0 | (u >> 12) as u8,
            0x80 | ((u >> 6) & 0x3F) as u8,
            0x80 | (u & 0x3F) as u8,
        ]) {
            return false;
        }
    }
    true
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum WriteResult {
    /// Value was a runtime string and was written completely.
    Written,
    /// Value was a runtime string, but the fixed-capacity sink ran out of room.
    Overflow,
    /// Value is not a recognized runtime string struct (`String` / `StaticString`).
    NotString,
}

/// Bulk (one-`memcpy`) string & GC struct crossings via the runtime's concrete
/// GC types (`String`, `StaticString`, `Array`, `Number`) and helpers
/// (`fs_string_from_ascii_bytes`, `fs_string_flat`).
struct BulkStrings {
    from_ascii: wasmtime::Func,
    bytes_pre: wasmtime::ArrayRefPre,
    bytes_ty: wasmtime::ArrayType,
    flat: wasmtime::Func,
    rope_utf8: Option<(wasmtime::TypedFunc<Option<Rooted<AnyRef>>, i32>, wasmtime::Global)>,
    string_struct_ty: wasmtime::StructType,
    string_pre: Option<wasmtime::StructRefPre>,
    static_string_ty: Option<wasmtime::StructType>,
    array_ty: Option<wasmtime::StructType>,
    number_ty: Option<wasmtime::StructType>,
    memory: Option<wasmtime::Memory>,
}

impl BulkStrings {
    fn try_new(store: &mut wasmtime::Store<UnikernelHostState>, runtime: &Instance) -> Option<Self> {
        let from_ascii = runtime.get_func(&mut *store, "func/fs_string_from_ascii_bytes")?;
        let flat = runtime.get_func(&mut *store, "func/fs_string_flat")?;
        let ty = from_ascii.ty(&*store);
        let bytes_ty = ty.param(0)?.as_ref()?.heap_type().as_concrete_array()?.clone();
        if !bytes_ty.element_type().is_i8() {
            return None;
        }
        let string_struct_ty = ty.result(0)?.as_ref()?.heap_type().as_concrete_struct()?.clone();
        if string_struct_ty.fields().len() < 3 {
            return None;
        }
        let string_pre = if string_struct_ty.fields().len() == 3 {
            let f0 = string_struct_ty.field(0)?.element_type().is_val_type();
            let f1 = matches!(
                string_struct_ty.field(1)?.element_type(),
                wasmtime::StorageType::ValType(wasmtime::ValType::I32)
            );
            let f2 = matches!(
                string_struct_ty.field(2)?.element_type(),
                wasmtime::StorageType::ValType(wasmtime::ValType::I32)
            );
            (f0 && f1 && f2).then(|| wasmtime::StructRefPre::new(&mut *store, string_struct_ty.clone()))
        } else {
            None
        };
        let static_string_ty = runtime
            .get_func(&mut *store, "func/convert_static_string_to_string")
            .and_then(|f| {
                f.ty(&*store)
                    .param(0)?
                    .as_ref()?
                    .heap_type()
                    .as_concrete_struct()
                    .cloned()
            })
            .filter(|t| t.fields().len() == 2);
        let array_ty = runtime
            .get_func(&mut *store, "func/create_array")
            .and_then(|f| {
                f.ty(&*store)
                    .result(0)?
                    .as_ref()?
                    .heap_type()
                    .as_concrete_struct()
                    .cloned()
            })
            .filter(|t| t.fields().len() == 6);
        let number_ty = runtime
            .get_func(&mut *store, "func/new_number")
            .and_then(|f| {
                f.ty(&*store)
                    .result(0)?
                    .as_ref()?
                    .heap_type()
                    .as_concrete_struct()
                    .cloned()
            })
            .filter(|t| t.fields().len() == 1);
        let memory = runtime.get_memory(&mut *store, "memory");
        let rope_utf8 = runtime
            .get_typed_func::<Option<Rooted<AnyRef>>, i32>(&mut *store, "func/fs_rope_utf8_scratch")
            .ok()
            .zip(runtime.get_global(&mut *store, "global/fs_egress_utf8_scratch"));
        let bytes_pre = wasmtime::ArrayRefPre::new(&mut *store, bytes_ty.clone());
        Some(Self {
            from_ascii,
            bytes_pre,
            bytes_ty,
            flat,
            rope_utf8,
            string_struct_ty,
            string_pre,
            static_string_ty,
            array_ty,
            number_ty,
            memory,
        })
    }

    /// Wrap ASCII `text` as a runtime string with one allocation + `memcpy`
    /// and zero Wasm calls when `string_pre` is available.
    fn ascii_string(
        &self,
        store: &mut wasmtime::RootScope<&mut wasmtime::Store<UnikernelHostState>>,
        text: &[u8],
    ) -> Result<Rooted<AnyRef>> {
        let bytes = wasmtime::ArrayRef::new_from_i8_slice(&mut *store, &self.bytes_pre, text)?;
        if let Some(ref pre) = self.string_pre {
            let s = wasmtime::StructRef::new(
                &mut *store,
                pre,
                &[
                    Val::AnyRef(Some(bytes.to_anyref())),
                    Val::I32(FS_STRING_ASCII_FLAG),
                    Val::I32(text.len() as i32),
                ],
            )?;
            return Ok(s.to_anyref());
        }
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

    /// Wrap concatenated ASCII byte slices as one flat `$String` with a single
    /// GC allocation and zero Wasm calls.
    fn ascii_string_from_slices(
        &self,
        store: &mut wasmtime::RootScope<&mut wasmtime::Store<UnikernelHostState>>,
        parts: &[&[u8]],
        total_len: i32,
    ) -> Result<Rooted<AnyRef>> {
        let bytes = wasmtime::ArrayRef::new_from_i8_slices(&mut *store, &self.bytes_pre, parts)?;
        if let Some(ref pre) = self.string_pre {
            let s = wasmtime::StructRef::new(
                &mut *store,
                pre,
                &[
                    Val::AnyRef(Some(bytes.to_anyref())),
                    Val::I32(FS_STRING_ASCII_FLAG),
                    Val::I32(total_len),
                ],
            )?;
            return Ok(s.to_anyref());
        }
        let mut made = [Val::AnyRef(None)];
        self.from_ascii.call(
            &mut *store,
            &[Val::AnyRef(Some(bytes.to_anyref())), Val::I32(total_len)],
            &mut made,
        )?;
        match made[0] {
            Val::AnyRef(Some(s)) => Ok(s),
            _ => bail!("fs_string_from_ascii_bytes returned null"),
        }
    }

    #[inline]
    fn as_array_struct(
        &self,
        scope: &mut wasmtime::RootScope<&mut Store<UnikernelHostState>>,
        val: Rooted<AnyRef>,
    ) -> Result<Option<Rooted<wasmtime::StructRef>>> {
        let Some(ref arr_ty) = self.array_ty else {
            return Ok(None);
        };
        let Some(s) = val.as_struct(&*scope)? else {
            return Ok(None);
        };
        Ok(s.matches_ty(&*scope, arr_ty)?.then_some(s))
    }

    #[inline]
    fn read_status(
        &self,
        scope: &mut wasmtime::RootScope<&mut Store<UnikernelHostState>>,
        val: Option<Rooted<AnyRef>>,
    ) -> Result<u16> {
        let Some(val) = val else {
            return Ok(200);
        };
        // Fast path: Offscript's patched Wasmtime encodes small-integer `Number`s
        // as immediate refs with low bits `10` (`VMGcRef::is_i31()` is true for
        // non-heap immediates, so `to_raw()` never exposes a heap ref).
        if val.is_i31(&*scope)? {
            let raw = val.to_raw(&mut *scope)?;
            if (raw & 0b11) == 0b10 {
                let n = (raw as i32) >> 2;
                return Ok(if (100..=599).contains(&n) { n as u16 } else { 200 });
            }
            return Ok(200);
        }
        if let Some(ref num_ty) = self.number_ty
            && let Some(s) = val.as_struct(&*scope)?
            && s.matches_ty(&*scope, num_ty)?
            && let Some(f) = s.field(&mut *scope, 0)?.f64()
        {
            return Ok(if (100.0..=599.0).contains(&f) { f as u16 } else { 200 });
        }
        Ok(200)
    }

    /// Write a `$String` or `$StaticString` directly as UTF-8 into `sink` with
    /// zero Wasm calls for flat strings, static literals, and shallow 1-byte ropes.
    fn write_string_utf8<S: Utf8Sink>(
        &self,
        scope: &mut wasmtime::RootScope<&mut Store<UnikernelHostState>>,
        val: Rooted<AnyRef>,
        sink: &mut S,
    ) -> Result<WriteResult> {
        let Some(s) = val.as_struct(&*scope)? else {
            return Ok(WriteResult::NotString);
        };
        if s.matches_ty(&*scope, &self.string_struct_ty)? {
            return self.write_gc_string(scope, val, s, sink);
        }
        if let Some(ref static_ty) = self.static_string_ty
            && s.matches_ty(&*scope, static_ty)?
        {
            return self.write_static_string(scope, s, sink);
        }
        Ok(WriteResult::NotString)
    }

    #[inline]
    fn write_static_string<S: Utf8Sink>(
        &self,
        scope: &mut wasmtime::RootScope<&mut Store<UnikernelHostState>>,
        s: Rooted<wasmtime::StructRef>,
        sink: &mut S,
    ) -> Result<WriteResult> {
        let length = s.field(&mut *scope, 1)?.unwrap_i32().max(0) as usize;
        if length == 0 {
            return Ok(WriteResult::Written);
        }
        let Some(memory) = self.memory else {
            return Ok(WriteResult::NotString);
        };
        let offset = s.field(&mut *scope, 0)?.unwrap_i32() as u32 as usize;
        let byte_len = length.saturating_mul(2);
        let Some(bytes) = memory.data(&*scope).get(offset..offset.saturating_add(byte_len)) else {
            bail!("StaticString out of linear memory bounds");
        };
        Ok(if write_utf16_le_utf8(sink, bytes) {
            WriteResult::Written
        } else {
            WriteResult::Overflow
        })
    }

    fn write_gc_string<S: Utf8Sink>(
        &self,
        scope: &mut wasmtime::RootScope<&mut Store<UnikernelHostState>>,
        val: Rooted<AnyRef>,
        s: Rooted<wasmtime::StructRef>,
        sink: &mut S,
    ) -> Result<WriteResult> {
        let length = s.field(&mut *scope, 2)?.unwrap_i32().max(0) as u32;
        if length == 0 {
            return Ok(WriteResult::Written);
        }
        let data = s.field(&mut *scope, 0)?.unwrap_anyref().copied();
        if let Some(arr) = data.and_then(|d| d.as_array(&*scope).ok().flatten()) {
            let info = s.field(&mut *scope, 1)?.unwrap_i32();
            return self.write_flat_array(scope, arr, info, length, sink);
        }
        // Copy small Latin-1 trees directly. The bounded runtime encoder
        // can also write mixed-width trees and signals any required fallback.
        if let Some(rope) = data.and_then(|d| d.as_struct(&*scope).ok().flatten()) {
            let rope_info = rope.field(&mut *scope, 2)?.unwrap_i32();
            if (rope_info & 1) == 0 && (rope_info >> 2) <= ROPE_DIRECT_MAX_DEPTH {
                return self.write_shallow_one_byte_rope(scope, rope, sink);
            }
            if let Some((ref encode_fn, ref scratch_global)) = self.rope_utf8 {
                let written = encode_fn.call(&mut *scope, Some(val))?;
                if written >= 0
                    && let Some(arr) = scratch_global
                        .get(&mut *scope)
                        .anyref()
                        .flatten()
                        .and_then(|a| a.as_array(&*scope).ok().flatten())
                {
                    let mut ok = true;
                    if written > 0 {
                        arr.with_i8_range(&mut *scope, 0..(written as u32), |b| {
                            ok = sink.push_slice(b);
                        })?;
                    }
                    return Ok(if ok {
                        WriteResult::Written
                    } else {
                        WriteResult::Overflow
                    });
                }
            }
        }
        let mut flat_out = [Val::AnyRef(None)];
        self.flat.call(&mut *scope, &[Val::AnyRef(Some(val))], &mut flat_out)?;
        let Some(arr) = flat_out[0]
            .unwrap_anyref()
            .and_then(|a| a.as_array(&*scope).ok().flatten())
        else {
            return Ok(WriteResult::NotString);
        };
        let info = s.field(&mut *scope, 1)?.unwrap_i32();
        self.write_flat_array(scope, arr, info, length, sink)
    }

    #[inline]
    fn write_flat_array<S: Utf8Sink>(
        &self,
        scope: &mut wasmtime::RootScope<&mut Store<UnikernelHostState>>,
        arr: Rooted<wasmtime::ArrayRef>,
        info: i32,
        length: u32,
        sink: &mut S,
    ) -> Result<WriteResult> {
        let start = (info & FS_STRING_START_MASK) as u32;
        let end = start
            .checked_add(length)
            .ok_or_else(|| format_err!("string range overflow"))?;
        let mut ok = true;
        if arr.matches_ty(&*scope, &self.bytes_ty)? {
            let is_ascii = (info & FS_STRING_ASCII_FLAG) != 0;
            arr.with_i8_range(&mut *scope, start..end, |b| {
                ok = if is_ascii {
                    sink.push_slice(b)
                } else {
                    write_latin1_utf8(sink, b)
                };
            })?;
        } else {
            arr.with_i16_le_range(&mut *scope, start..end, |b| {
                ok = write_utf16_le_utf8(sink, b);
            })?;
        }
        Ok(if ok {
            WriteResult::Written
        } else {
            WriteResult::Overflow
        })
    }

    fn write_shallow_one_byte_rope<S: Utf8Sink>(
        &self,
        scope: &mut wasmtime::RootScope<&mut Store<UnikernelHostState>>,
        root: Rooted<wasmtime::StructRef>,
        sink: &mut S,
    ) -> Result<WriteResult> {
        // Depth <= ROPE_DIRECT_MAX_DEPTH (4), so right-spine stack never exceeds 8 entries.
        let mut stack: [Option<Rooted<AnyRef>>; 16] = [None; 16];
        let mut sp = 0usize;
        let left = root.field(&mut *scope, 0)?.unwrap_anyref().copied();
        let right = root.field(&mut *scope, 1)?.unwrap_anyref().copied();
        if let Some(r) = right {
            stack[sp] = Some(r);
            sp += 1;
        }
        let mut cur = left;
        while let Some(node) = cur {
            let Some(ns) = node.as_struct(&*scope)? else {
                return Ok(WriteResult::NotString);
            };
            if ns.matches_ty(&*scope, &self.string_struct_ty)? {
                let len = ns.field(&mut *scope, 2)?.unwrap_i32().max(0) as u32;
                if len > 0 {
                    let data = ns.field(&mut *scope, 0)?.unwrap_anyref().copied();
                    if let Some(arr) = data.and_then(|d| d.as_array(&*scope).ok().flatten()) {
                        let info = ns.field(&mut *scope, 1)?.unwrap_i32();
                        match self.write_flat_array(scope, arr, info, len, sink)? {
                            WriteResult::Written => {}
                            other => return Ok(other),
                        }
                    } else if let Some(rope) = data.and_then(|d| d.as_struct(&*scope).ok().flatten())
                        && sp < stack.len()
                    {
                        let l = rope.field(&mut *scope, 0)?.unwrap_anyref().copied();
                        let r = rope.field(&mut *scope, 1)?.unwrap_anyref().copied();
                        if let Some(r) = r {
                            stack[sp] = Some(r);
                            sp += 1;
                        }
                        cur = l;
                        continue;
                    } else {
                        match self.write_gc_string(scope, node, ns, sink)? {
                            WriteResult::Written => {}
                            other => return Ok(other),
                        }
                    }
                }
            } else if let Some(ref static_ty) = self.static_string_ty
                && ns.matches_ty(&*scope, static_ty)?
            {
                match self.write_static_string(scope, ns, sink)? {
                    WriteResult::Written => {}
                    other => return Ok(other),
                }
            } else {
                return Ok(WriteResult::NotString);
            }
            if sp == 0 {
                break;
            }
            sp -= 1;
            cur = stack[sp].take();
        }
        Ok(WriteResult::Written)
    }

    /// Append a flat/rope `$String` or `$StaticString` as UTF-8 into `out`.
    /// Returns `false` (nothing written) for non-string values.
    fn append_utf8(
        &self,
        store: &mut wasmtime::RootScope<&mut wasmtime::Store<UnikernelHostState>>,
        val: Rooted<AnyRef>,
        out: &mut Vec<u8>,
    ) -> Result<bool> {
        Ok(matches!(
            self.write_string_utf8(store, val, out)?,
            WriteResult::Written
        ))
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
            fast_epilogue: Cell::new(None),
            deferred: RefCell::new(None),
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

    /// Run one request turn for `ingress` (`\0FSQ` binary batch/single framing,
    /// `L`/`E`/`M`/`C`/JSON framing, or binary [`HTTP_INGRESS_PREFIX_BINARY`]
    /// framing), driving pending handlers and byte bodies to completion through
    /// `egress`.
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
        if ingress.len() >= 8 && ingress[..4] == HTTP_INGRESS_BIN_MAGIC {
            return self.dispatch_binary_batch(store, ingress, out, egress);
        }
        if ingress == b"C" && self.deferred.borrow().is_some() {
            let deferred = self.deferred.borrow_mut().take().unwrap();
            return self.resume_deferred_fast(store, deferred, out, egress);
        }
        // Any non-`C` request abandons stale deferred batch state if any.
        *self.deferred.borrow_mut() = None;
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
                        reply = self.call_op(store, OP_POLL, true, out, &mut |_| {})?;
                        if matches!(reply, Reply::Pending) {
                            self.abandon(store)?;
                            out.clear();
                            out.extend_from_slice(TEXT_500);
                            out.extend_from_slice(STALL_MSG);
                            return Ok(DispatchOutcome::Egress);
                        }
                        continue;
                    }
                    reply = self.call_op(store, OP_POLL, false, out, &mut |_| {})?;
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

    /// Zero-rope binary batch/single ingress (`\0FSQ`) -> `Slot 4` (`FSB1`)
    /// binary response frames. Eliminates JS string-rope concatenation, decimal
    /// framing, and `HC_HTTP_STREAM_CHUNK` exits for settled responses up to
    /// `SLOT4_EGRESS_LEN` (`2 MiB`). Auto-detects pre-Lane-3 epilogues on first
    /// call and falls back cleanly without double-invoking handlers.
    fn dispatch_binary_batch(
        &self,
        store: &mut Store<UnikernelHostState>,
        ingress: &[u8],
        out: &mut Vec<u8>,
        egress: &mut dyn HttpEgress,
    ) -> Result<DispatchOutcome> {
        *self.deferred.borrow_mut() = None;
        let count = u16::from_le_bytes([ingress[4], ingress[5]]) as usize;
        if count == 0 {
            let slot4 = egress
                .slot4_egress_mut()
                .ok_or_else(|| format_err!("binary HTTP batch requires Slot 4 egress"))?;
            ensure!(slot4.len() >= 8, "Slot 4 egress too small");
            slot4[0..4].copy_from_slice(&HTTP_EGRESS_BIN_MAGIC);
            slot4[4..6].copy_from_slice(&0u16.to_le_bytes());
            slot4[6] = 0;
            slot4[7] = 0;
            return Ok(DispatchOutcome::Slot4Binary(8));
        }

        if count <= FAST_BATCH_MAX
            && self.fast_epilogue.get() != Some(false)
            && self.bulk.is_some()
            && let Some(outcome) =
                self.try_dispatch_single_call_batch(store, ingress, count, out, egress)?
        {
            return Ok(outcome);
        }

        let mut in_pos = 8usize;
        let mut s4_pos = 8usize;
        let mut done: u16 = 0;
        let mut in_flight = false;

        for _idx in 0..count {
            ensure!(in_pos + 12 <= ingress.len(), "truncated \\0FSQ record header");
            let req_flags = ingress[in_pos];
            let method_code = ingress[in_pos + 1];
            let url_len = u16::from_le_bytes([ingress[in_pos + 2], ingress[in_pos + 3]]);
            let text_len = u32::from_le_bytes([
                ingress[in_pos + 4],
                ingress[in_pos + 5],
                ingress[in_pos + 6],
                ingress[in_pos + 7],
            ]) as usize;
            let bin_body_len = u32::from_le_bytes([
                ingress[in_pos + 8],
                ingress[in_pos + 9],
                ingress[in_pos + 10],
                ingress[in_pos + 11],
            ]) as usize;
            in_pos += 12;
            let text_end = in_pos
                .checked_add(text_len)
                .filter(|&e| e <= ingress.len())
                .ok_or_else(|| format_err!("\\0FSQ text_len out of bounds"))?;
            let bin_end = text_end
                .checked_add(bin_body_len)
                .filter(|&e| e <= ingress.len())
                .ok_or_else(|| format_err!("\\0FSQ bin_body_len out of bounds"))?;
            let text_bytes = &ingress[in_pos..text_end];
            let bin_body = &ingress[text_end..bin_end];
            in_pos = bin_end;

            let use_fast = self.fast_epilogue.get() != Some(false)
                && self.bulk.as_ref().is_some_and(|b| b.array_ty.is_some());

            if use_fast {
                enum FastStep {
                    Written(usize),
                    Pending,
                    Bytes(Vec<u8>),
                    Overflow {
                        status: u16,
                        headers: Vec<(Vec<u8>, Vec<u8>)>,
                        body: Vec<u8>,
                    },
                    LegacyEpilogue,
                }

                let step = {
                    let mut scope = wasmtime::RootScope::new(&mut *store);
                    if (req_flags & HTTP_REQ_FLAG_BINARY_BODY) != 0 {
                        let views = self
                            .views
                            .as_ref()
                            .ok_or_else(|| format_err!("runtime lacks ArrayBuffer host crossings"))?;
                        let buffer = views.array_buffer(&mut scope, bin_body)?;
                        self.module_host.call(&mut scope, (OP_STASH_BODY, Some(buffer)))?;
                    }
                    let req_str = self.make_text(&mut scope, text_bytes)?;
                    let op = OP_FAST_TAG
                        | (i32::from(method_code) & 7)
                        | ((i32::from(req_flags) & 0x0f) << 3)
                        | ((i32::from(url_len) & 0xffff) << 8);
                    let resp = self.module_host.call(&mut scope, (op, Some(req_str)))?;
                    let bulk = self.bulk.as_ref().unwrap();
                    if let Some(val) = resp
                        && let Some(arr) = bulk.as_array_struct(&mut scope, val)?
                    {
                        if self.fast_epilogue.get().is_none() {
                            self.fast_epilogue.set(Some(true));
                        }
                        let slot4 = egress
                            .slot4_egress_mut()
                            .ok_or_else(|| format_err!("binary HTTP batch requires Slot 4 egress"))?;
                        match self.write_fast_out_frame(&mut scope, arr, slot4, s4_pos)? {
                            Some(next_pos) => FastStep::Written(next_pos),
                            None => {
                                let (status, headers, body) = self.extract_fast_out(&mut scope, arr)?;
                                FastStep::Overflow { status, headers, body }
                            }
                        }
                    } else {
                        out.clear();
                        let reply = self.read_reply(&mut scope, resp, out, &mut |_| {})?;
                        match reply {
                            Reply::Pending => {
                                if self.fast_epilogue.get().is_none() {
                                    self.fast_epilogue.set(Some(true));
                                }
                                FastStep::Pending
                            }
                            Reply::Bytes => {
                                if self.fast_epilogue.get().is_none() {
                                    self.fast_epilogue.set(Some(true));
                                }
                                out.drain(..2);
                                FastStep::Bytes(core::mem::take(out))
                            }
                            _ => {
                                // Old `VM_HTTP_EPILOGUE` failed JSON.parse before invoking `handler`
                                // and returned a classic `"500\n..."` string: latch fallback.
                                self.fast_epilogue.set(Some(false));
                                FastStep::LegacyEpilogue
                            }
                        }
                    }
                };

                match step {
                    FastStep::Written(next_pos) => {
                        s4_pos = next_pos;
                        done += 1;
                        continue;
                    }
                    FastStep::Pending => {
                        if count == 1 {
                            return self.drive_pending_fast(store, out, egress);
                        }
                        *self.deferred.borrow_mut() = Some(DeferredFast::PendingFast);
                        in_flight = true;
                        break;
                    }
                    FastStep::Bytes(head) => {
                        if count == 1 {
                            *out = head;
                            let mut wait = TimerWait::default();
                            return self.byte_body(store, out, egress, &mut wait);
                        }
                        *self.deferred.borrow_mut() = Some(DeferredFast::BytesHead(head));
                        in_flight = true;
                        break;
                    }
                    FastStep::Overflow { status, headers, body } => {
                        if count == 1 {
                            return self.stream_overflow_response(status, &headers, &body, egress);
                        }
                        *self.deferred.borrow_mut() =
                            Some(DeferredFast::Overflow { status, headers, body });
                        in_flight = true;
                        break;
                    }
                    FastStep::LegacyEpilogue => {
                        // Fall through to the classic compatibility path below for this record.
                    }
                }
            }

            // Backwards-compatibility fallback for pre-Lane-3 `.cwasm` snapshots.
            let reply = {
                let mut scope = wasmtime::RootScope::new(&mut *store);
                let classic_text = build_classic_ingress_text(req_flags, method_code, text_bytes);
                if (req_flags & HTTP_REQ_FLAG_BINARY_BODY) != 0 {
                    let views = self
                        .views
                        .as_ref()
                        .ok_or_else(|| format_err!("runtime lacks ArrayBuffer host crossings"))?;
                    let buffer = views.array_buffer(&mut scope, bin_body)?;
                    self.module_host.call(&mut scope, (OP_STASH_BODY, Some(buffer)))?;
                }
                let req_str = self.make_text(&mut scope, &classic_text)?;
                let resp = self.module_host.call(&mut scope, (OP_REQUEST, Some(req_str)))?;
                self.read_reply(&mut scope, resp, out, &mut |_| {})?
            };
            match reply {
                Reply::Egress => {
                    let slot4 = egress
                        .slot4_egress_mut()
                        .ok_or_else(|| format_err!("binary HTTP batch requires Slot 4 egress"))?;
                    if let Some(next_pos) = write_classic_egress_as_fsb1_frame(out, slot4, s4_pos) {
                        s4_pos = next_pos;
                        done += 1;
                    } else {
                        let (status, headers, body) = parse_classic_egress_owned(out);
                        if count == 1 {
                            return self.stream_overflow_response(status, &headers, &body, egress);
                        }
                        *self.deferred.borrow_mut() =
                            Some(DeferredFast::Overflow { status, headers, body });
                        in_flight = true;
                        break;
                    }
                }
                Reply::Pending => {
                    if count == 1 {
                        return self.drive_pending_classic_to_slot4(store, out, egress);
                    }
                    *self.deferred.borrow_mut() = Some(DeferredFast::PendingClassic);
                    in_flight = true;
                    break;
                }
                Reply::Bytes => {
                    out.drain(..2);
                    if count == 1 {
                        let mut wait = TimerWait::default();
                        return self.byte_body(store, out, egress, &mut wait);
                    }
                    *self.deferred.borrow_mut() =
                        Some(DeferredFast::BytesHead(core::mem::take(out)));
                    in_flight = true;
                    break;
                }
                Reply::Chunk | Reply::Eof | Reply::Failed => {
                    self.abandon(store)?;
                    let slot4 = egress
                        .slot4_egress_mut()
                        .ok_or_else(|| format_err!("binary HTTP batch requires Slot 4 egress"))?;
                    if let Some(next_pos) = write_error_fsb1_frame(
                        500,
                        b"unexpected HTTP bridge reply",
                        slot4,
                        s4_pos,
                    ) {
                        s4_pos = next_pos;
                        done += 1;
                    }
                }
            }
        }

        let slot4 = egress
            .slot4_egress_mut()
            .ok_or_else(|| format_err!("binary HTTP batch requires Slot 4 egress"))?;
        slot4[0..4].copy_from_slice(&HTTP_EGRESS_BIN_MAGIC);
        slot4[4..6].copy_from_slice(&done.to_le_bytes());
        slot4[6] = if in_flight { HTTP_EGRESS_FLAG_IN_FLIGHT } else { 0 };
        slot4[7] = 0;
        Ok(DispatchOutcome::Slot4Binary(s4_pos))
    }

    /// Single-call ASCII binary batch (`1..=FAST_BATCH_MAX` requests, no binary
    /// bodies): packs all requests into one pure-ASCII `$String` (`0` Wasm calls
    /// via `ArrayRef::new_from_i8_slices` + `StructRef::new`), enters Wasm ONCE
    /// (`OP_FAST_BATCH`), and copies the `Uint8Array` `FSB1` slab into Slot 4
    /// with ONE `memcpy`. Returns `Ok(None)` when any record needs binary-body
    /// stashing, non-ASCII decoding, or legacy pre-Lane-3 epilogue fallback.
    fn try_dispatch_single_call_batch(
        &self,
        store: &mut Store<UnikernelHostState>,
        ingress: &[u8],
        count: usize,
        out: &mut Vec<u8>,
        egress: &mut dyn HttpEgress,
    ) -> Result<Option<DispatchOutcome>> {
        let mut hdr_buf = [0u8; 2 + FAST_BATCH_MAX * 8];
        let mut parts: [&[u8]; 1 + FAST_BATCH_MAX] = [&[]; 1 + FAST_BATCH_MAX];
        hdr_buf[0] = 0; // `\0` sentinel: old epilogue fails JSON.parse before invoking handler.
        hdr_buf[1] = count as u8;
        let hdr_len = 2 + count * 8;
        let mut total_len = hdr_len;
        let mut in_pos = 8usize;

        for idx in 0..count {
            if in_pos + 12 > ingress.len() {
                return Ok(None);
            }
            let req_flags = ingress[in_pos];
            let method_code = ingress[in_pos + 1];
            let url_len = u16::from_le_bytes([ingress[in_pos + 2], ingress[in_pos + 3]]) as usize;
            let text_len = u32::from_le_bytes([
                ingress[in_pos + 4],
                ingress[in_pos + 5],
                ingress[in_pos + 6],
                ingress[in_pos + 7],
            ]) as usize;
            let bin_body_len = u32::from_le_bytes([
                ingress[in_pos + 8],
                ingress[in_pos + 9],
                ingress[in_pos + 10],
                ingress[in_pos + 11],
            ]) as usize;
            in_pos += 12;
            if (req_flags & HTTP_REQ_FLAG_BINARY_BODY) != 0
                || bin_body_len != 0
                || text_len >= (1 << 21)
            {
                return Ok(None);
            }
            let Some(text_end) = in_pos.checked_add(text_len).filter(|&e| e <= ingress.len()) else {
                return Ok(None);
            };
            let text_bytes = &ingress[in_pos..text_end];
            if (req_flags & HTTP_REQ_FLAG_TEXT_ASCII) == 0 && !text_bytes.is_ascii() {
                return Ok(None);
            }
            let o = 2 + idx * 8;
            hdr_buf[o] = req_flags & 0x7f;
            hdr_buf[o + 1] = method_code & 0x7f;
            hdr_buf[o + 2] = (url_len & 0x7f) as u8;
            hdr_buf[o + 3] = ((url_len >> 7) & 0x7f) as u8;
            hdr_buf[o + 4] = ((url_len >> 14) & 0x03) as u8;
            hdr_buf[o + 5] = (text_len & 0x7f) as u8;
            hdr_buf[o + 6] = ((text_len >> 7) & 0x7f) as u8;
            hdr_buf[o + 7] = ((text_len >> 14) & 0x7f) as u8;
            parts[1 + idx] = text_bytes;
            total_len += text_len;
            in_pos = text_end;
        }
        parts[0] = &hdr_buf[..hdr_len];

        let total_i32 = i32::try_from(total_len).map_err(|_| format_err!("batch too large"))?;
        let bulk = self.bulk.as_ref().unwrap();

        enum BatchStep {
            Slot4Written { len: usize, in_flight: bool },
            Pending,
            Bytes(Vec<u8>),
            Overflow {
                status: u16,
                headers: Vec<(Vec<u8>, Vec<u8>)>,
                body: Vec<u8>,
            },
            LegacyEpilogue,
        }

        let step = {
            let mut scope = wasmtime::RootScope::new(&mut *store);
            let batch_str = bulk.ascii_string_from_slices(&mut scope, &parts[..=count], total_i32)?;
            let resp = self.module_host.call(&mut scope, (OP_FAST_BATCH, Some(batch_str)))?;
            if let Some(val) = resp {
                let slot4 = egress
                    .slot4_egress_mut()
                    .ok_or_else(|| format_err!("binary HTTP batch requires Slot 4 egress"))?;
                let mut sink = SliceSink { buf: slot4, pos: 0 };
                match bulk.write_string_utf8(&mut scope, val, &mut sink)? {
                    WriteResult::Written => {
                        let len = sink.pos;
                        if len >= 5 && &sink.buf[..5] == b"FSB2;" {
                            if self.fast_epilogue.get().is_none() {
                                self.fast_epilogue.set(Some(true));
                            }
                            let hdr = &sink.buf[5..len];
                            let semi = hdr.iter().position(|&b| b == b';').unwrap_or(0);
                            let in_flight = semi > 0 && hdr[semi - 1] == b'+';
                            BatchStep::Slot4Written { len, in_flight }
                        } else if len >= 2 && sink.buf[0] == 0 && sink.buf[1] == b'P' {
                            sink.buf[..len].fill(0);
                            if self.fast_epilogue.get().is_none() {
                                self.fast_epilogue.set(Some(true));
                            }
                            BatchStep::Pending
                        } else if len >= 2 && sink.buf[0] == 0 && sink.buf[1] == b'B' {
                            let head = sink.buf[2..len].to_vec();
                            sink.buf[..len].fill(0);
                            if self.fast_epilogue.get().is_none() {
                                self.fast_epilogue.set(Some(true));
                            }
                            BatchStep::Bytes(head)
                        } else {
                            sink.buf[..len].fill(0);
                            self.fast_epilogue.set(Some(false));
                            BatchStep::LegacyEpilogue
                        }
                    }
                    WriteResult::Overflow => {
                        sink.buf[..sink.pos].fill(0);
                        out.clear();
                        if bulk.append_utf8(&mut scope, val, out)?
                            && let Some(rest) = out.strip_prefix(b"FSB2;1;\n")
                        {
                            if self.fast_epilogue.get().is_none() {
                                self.fast_epilogue.set(Some(true));
                            }
                            let (status, headers, body) = parse_classic_egress_owned(rest);
                            BatchStep::Overflow { status, headers, body }
                        } else {
                            self.fast_epilogue.set(Some(false));
                            BatchStep::LegacyEpilogue
                        }
                    }
                    WriteResult::NotString => {
                        self.fast_epilogue.set(Some(false));
                        BatchStep::LegacyEpilogue
                    }
                }
            } else {
                self.fast_epilogue.set(Some(false));
                BatchStep::LegacyEpilogue
            }
        };

        match step {
            BatchStep::Slot4Written { len, in_flight } => {
                if in_flight {
                    *self.deferred.borrow_mut() = Some(DeferredFast::JsDeferred);
                }
                Ok(Some(DispatchOutcome::Slot4Binary(len)))
            }
            BatchStep::Pending => Ok(Some(self.drive_pending_fast(store, out, egress)?)),
            BatchStep::Bytes(head) => {
                *out = head;
                let mut wait = TimerWait::default();
                Ok(Some(self.byte_body(store, out, egress, &mut wait)?))
            }
            BatchStep::Overflow { status, headers, body } => {
                Ok(Some(self.stream_overflow_response(status, &headers, &body, egress)?))
            }
            BatchStep::LegacyEpilogue => Ok(None),
        }
    }

    fn resume_deferred_fast(
        &self,
        store: &mut Store<UnikernelHostState>,
        deferred: DeferredFast,
        out: &mut Vec<u8>,
        egress: &mut dyn HttpEgress,
    ) -> Result<DispatchOutcome> {
        match deferred {
            DeferredFast::JsDeferred => {
                enum ResumeStep {
                    Written(usize),
                    Pending,
                    Bytes(Vec<u8>),
                    Overflow {
                        status: u16,
                        headers: Vec<(Vec<u8>, Vec<u8>)>,
                        body: Vec<u8>,
                    },
                    Error(&'static [u8]),
                }
                let step = {
                    let mut scope = wasmtime::RootScope::new(&mut *store);
                    let resp = self.module_host.call(&mut scope, (OP_FAST_RESUME, None))?;
                    let bulk = self.bulk.as_ref();
                    if let Some(val) = resp
                        && let Some(bulk) = bulk
                        && let Some(arr) = bulk.as_array_struct(&mut scope, val)?
                    {
                        let slot4 = egress
                            .slot4_egress_mut()
                            .ok_or_else(|| format_err!("binary HTTP reply requires Slot 4 egress"))?;
                        match self.write_fast_out_frame(&mut scope, arr, slot4, 8)? {
                            Some(end) => {
                                slot4[0..4].copy_from_slice(&HTTP_EGRESS_BIN_MAGIC);
                                slot4[4..6].copy_from_slice(&1u16.to_le_bytes());
                                slot4[6] = 0;
                                slot4[7] = 0;
                                ResumeStep::Written(end)
                            }
                            None => {
                                let (status, headers, body) = self.extract_fast_out(&mut scope, arr)?;
                                ResumeStep::Overflow { status, headers, body }
                            }
                        }
                    } else if let Some(val) = resp
                        && let Some(bulk) = bulk
                    {
                        let slot4 = egress
                            .slot4_egress_mut()
                            .ok_or_else(|| format_err!("binary HTTP reply requires Slot 4 egress"))?;
                        let mut sink = SliceSink { buf: slot4, pos: 0 };
                        match bulk.write_string_utf8(&mut scope, val, &mut sink)? {
                            WriteResult::Written => {
                                let len = sink.pos;
                                if len >= 8 && &sink.buf[..8] == b"FSB2;1;\n" {
                                    ResumeStep::Written(len)
                                } else if len >= 2 && sink.buf[0] == 0 && sink.buf[1] == b'P' {
                                    sink.buf[..len].fill(0);
                                    ResumeStep::Pending
                                } else if len >= 2 && sink.buf[0] == 0 && sink.buf[1] == b'B' {
                                    let head = sink.buf[2..len].to_vec();
                                    sink.buf[..len].fill(0);
                                    ResumeStep::Bytes(head)
                                } else {
                                    sink.buf[..len].fill(0);
                                    ResumeStep::Error(b"unexpected HTTP bridge reply")
                                }
                            }
                            WriteResult::Overflow => {
                                sink.buf[..sink.pos].fill(0);
                                out.clear();
                                if bulk.append_utf8(&mut scope, val, out)?
                                    && let Some(rest) = out.strip_prefix(b"FSB2;1;\n")
                                {
                                    let (status, headers, body) = parse_classic_egress_owned(rest);
                                    ResumeStep::Overflow { status, headers, body }
                                } else {
                                    ResumeStep::Error(b"unexpected HTTP bridge reply")
                                }
                            }
                            WriteResult::NotString => ResumeStep::Error(b"unexpected HTTP bridge reply"),
                        }
                    } else {
                        out.clear();
                        match self.read_reply(&mut scope, resp, out, &mut |_| {})? {
                            Reply::Pending => ResumeStep::Pending,
                            Reply::Bytes => {
                                out.drain(..2);
                                ResumeStep::Bytes(core::mem::take(out))
                            }
                            _ => ResumeStep::Error(b"unexpected HTTP bridge reply"),
                        }
                    }
                };
                match step {
                    ResumeStep::Written(end) => Ok(DispatchOutcome::Slot4Binary(end)),
                    ResumeStep::Pending => self.drive_pending_fast(store, out, egress),
                    ResumeStep::Bytes(head) => {
                        *out = head;
                        let mut wait = TimerWait::default();
                        self.byte_body(store, out, egress, &mut wait)
                    }
                    ResumeStep::Overflow { status, headers, body } => {
                        self.stream_overflow_response(status, &headers, &body, egress)
                    }
                    ResumeStep::Error(msg) => {
                        self.abandon(store)?;
                        write_single_error_slot4(500, msg, out, egress)
                    }
                }
            }
            DeferredFast::PendingFast => self.drive_pending_fast(store, out, egress),
            DeferredFast::PendingClassic => self.drive_pending_classic_to_slot4(store, out, egress),
            DeferredFast::BytesHead(head) => {
                *out = head;
                let mut wait = TimerWait::default();
                self.byte_body(store, out, egress, &mut wait)
            }
            DeferredFast::Overflow { status, headers, body } => {
                if let Some(slot4) = egress.slot4_egress_mut()
                    && let Some(end) = write_owned_fsb1_frame(status, &headers, &body, slot4, 8)
                {
                    slot4[0..4].copy_from_slice(&HTTP_EGRESS_BIN_MAGIC);
                    slot4[4..6].copy_from_slice(&1u16.to_le_bytes());
                    slot4[6] = 0;
                    slot4[7] = 0;
                    return Ok(DispatchOutcome::Slot4Binary(end));
                }
                self.stream_overflow_response(status, &headers, &body, egress)
            }
        }
    }

    fn drive_pending_fast(
        &self,
        store: &mut Store<UnikernelHostState>,
        out: &mut Vec<u8>,
        egress: &mut dyn HttpEgress,
    ) -> Result<DispatchOutcome> {
        let mut wait = TimerWait::default();
        loop {
            let progressed = self.pump(store, egress, &mut wait)?;
            enum PollStep {
                Written(usize),
                Pending,
                Bytes(Vec<u8>),
                Overflow {
                    status: u16,
                    headers: Vec<(Vec<u8>, Vec<u8>)>,
                    body: Vec<u8>,
                },
                Error(&'static [u8]),
            }
            let step = {
                let mut scope = wasmtime::RootScope::new(&mut *store);
                let idle = if progressed { None } else { Some(self.make_text(&mut scope, b"")?) };
                let resp = self.module_host.call(&mut scope, (OP_FAST_POLL, idle))?;
                let bulk = self.bulk.as_ref();
                if let Some(val) = resp
                    && let Some(bulk) = bulk
                    && let Some(arr) = bulk.as_array_struct(&mut scope, val)?
                {
                    let slot4 = egress
                        .slot4_egress_mut()
                        .ok_or_else(|| format_err!("binary HTTP reply requires Slot 4 egress"))?;
                    match self.write_fast_out_frame(&mut scope, arr, slot4, 8)? {
                        Some(end) => {
                            slot4[0..4].copy_from_slice(&HTTP_EGRESS_BIN_MAGIC);
                            slot4[4..6].copy_from_slice(&1u16.to_le_bytes());
                            slot4[6] = 0;
                            slot4[7] = 0;
                            PollStep::Written(end)
                        }
                        None => {
                            let (status, headers, body) = self.extract_fast_out(&mut scope, arr)?;
                            PollStep::Overflow { status, headers, body }
                        }
                    }
                } else {
                    out.clear();
                    match self.read_reply(&mut scope, resp, out, &mut |_| {})? {
                        Reply::Pending => PollStep::Pending,
                        Reply::Bytes => {
                            out.drain(..2);
                            PollStep::Bytes(core::mem::take(out))
                        }
                        _ => PollStep::Error(b"unexpected HTTP bridge reply"),
                    }
                }
            };
            match step {
                PollStep::Written(end) => return Ok(DispatchOutcome::Slot4Binary(end)),
                PollStep::Pending => {
                    if !progressed {
                        self.abandon(store)?;
                        return write_single_error_slot4(500, STALL_MSG, out, egress);
                    }
                }
                PollStep::Bytes(head) => {
                    *out = head;
                    return self.byte_body(store, out, egress, &mut wait);
                }
                PollStep::Overflow { status, headers, body } => {
                    return self.stream_overflow_response(status, &headers, &body, egress);
                }
                PollStep::Error(msg) => {
                    self.abandon(store)?;
                    return write_single_error_slot4(500, msg, out, egress);
                }
            }
        }
    }

    fn drive_pending_classic_to_slot4(
        &self,
        store: &mut Store<UnikernelHostState>,
        out: &mut Vec<u8>,
        egress: &mut dyn HttpEgress,
    ) -> Result<DispatchOutcome> {
        let mut wait = TimerWait::default();
        loop {
            let progressed = self.pump(store, egress, &mut wait)?;
            let reply = self.call_op(store, OP_POLL, !progressed, out, &mut |_| {})?;
            match reply {
                Reply::Egress => {
                    if let Some(slot4) = egress.slot4_egress_mut()
                        && let Some(end) = write_classic_egress_as_fsb1_frame(out, slot4, 8)
                    {
                        slot4[0..4].copy_from_slice(&HTTP_EGRESS_BIN_MAGIC);
                        slot4[4..6].copy_from_slice(&1u16.to_le_bytes());
                        slot4[6] = 0;
                        slot4[7] = 0;
                        return Ok(DispatchOutcome::Slot4Binary(end));
                    }
                    return Ok(DispatchOutcome::Egress);
                }
                Reply::Pending => {
                    if !progressed {
                        self.abandon(store)?;
                        return write_single_error_slot4(500, STALL_MSG, out, egress);
                    }
                }
                Reply::Bytes => {
                    out.drain(..2);
                    return self.byte_body(store, out, egress, &mut wait);
                }
                Reply::Chunk | Reply::Eof | Reply::Failed => {
                    self.abandon(store)?;
                    return write_single_error_slot4(500, b"unexpected HTTP bridge reply", out, egress);
                }
            }
        }
    }

    fn write_fast_out_frame(
        &self,
        scope: &mut wasmtime::RootScope<&mut Store<UnikernelHostState>>,
        fast_out: Rooted<wasmtime::StructRef>,
        dst: &mut [u8],
        pos: usize,
    ) -> Result<Option<usize>> {
        if pos + 8 > dst.len() {
            return Ok(None);
        }
        let bulk = self.bulk.as_ref().unwrap();
        let Some(elems) = fast_out
            .field(&mut *scope, 0)?
            .unwrap_anyref()
            .and_then(|a| a.as_array(&*scope).ok().flatten())
        else {
            bail!("FAST_OUT missing element storage");
        };
        let len = fast_out.field(&mut *scope, 1)?.unwrap_i32();
        ensure!(len >= 3, "FAST_OUT length {len} < 3");
        let status_val = elems.get(&mut *scope, 0)?.unwrap_anyref().copied();
        let headers_val = elems.get(&mut *scope, 1)?.unwrap_anyref().copied();
        let body_val = elems.get(&mut *scope, 2)?.unwrap_anyref().copied();

        let status = bulk.read_status(scope, status_val)?;
        let mut sink = SliceSink { buf: dst, pos: pos + 8 };
        let mut header_count: u16 = 0;

        macro_rules! overflow {
            () => {{
                sink.buf[pos..sink.pos].fill(0);
                return Ok(None);
            }};
        }

        if let Some(hval) = headers_val
            && let Some(h_struct) = bulk.as_array_struct(scope, hval)?
            && let Some(h_elems) = h_struct
                .field(&mut *scope, 0)?
                .unwrap_anyref()
                .and_then(|a| a.as_array(&*scope).ok().flatten())
        {
            let h_len = (h_struct.field(&mut *scope, 1)?.unwrap_i32().max(0) as usize) & !1;
            let pairs = (h_len / 2).min(u16::MAX as usize);
            header_count = pairs as u16;
            for i in 0..pairs {
                let hdr_start = sink.pos;
                if hdr_start + 4 > sink.buf.len() {
                    overflow!();
                }
                sink.pos += 4;
                let k_start = sink.pos;
                if let Some(kv) = h_elems.get(&mut *scope, (i * 2) as u32)?.unwrap_anyref().copied()
                    && !self.write_any_string(scope, kv, &mut sink)?
                {
                    overflow!();
                }
                let k_len = sink.pos - k_start;
                if k_len > u16::MAX as usize {
                    overflow!();
                }
                let v_start = sink.pos;
                if let Some(vv) = h_elems.get(&mut *scope, (i * 2 + 1) as u32)?.unwrap_anyref().copied()
                    && !self.write_any_string(scope, vv, &mut sink)?
                {
                    overflow!();
                }
                let v_len = sink.pos - v_start;
                if v_len > u16::MAX as usize {
                    overflow!();
                }
                sink.buf[hdr_start..hdr_start + 2].copy_from_slice(&(k_len as u16).to_le_bytes());
                sink.buf[hdr_start + 2..hdr_start + 4].copy_from_slice(&(v_len as u16).to_le_bytes());
            }
        }

        let body_start = sink.pos;
        if let Some(bval) = body_val
            && !self.write_any_string(scope, bval, &mut sink)?
        {
            overflow!();
        }
        let body_len = (sink.pos - body_start) as u32;
        sink.buf[pos..pos + 2].copy_from_slice(&status.to_le_bytes());
        sink.buf[pos + 2..pos + 4].copy_from_slice(&header_count.to_le_bytes());
        sink.buf[pos + 4..pos + 8].copy_from_slice(&body_len.to_le_bytes());
        Ok(Some(sink.pos))
    }

    fn extract_fast_out(
        &self,
        scope: &mut wasmtime::RootScope<&mut Store<UnikernelHostState>>,
        fast_out: Rooted<wasmtime::StructRef>,
    ) -> Result<(u16, Vec<(Vec<u8>, Vec<u8>)>, Vec<u8>)> {
        let bulk = self.bulk.as_ref().unwrap();
        let elems = fast_out
            .field(&mut *scope, 0)?
            .unwrap_anyref()
            .and_then(|a| a.as_array(&*scope).ok().flatten())
            .ok_or_else(|| format_err!("FAST_OUT missing element storage"))?;
        let status_val = elems.get(&mut *scope, 0)?.unwrap_anyref().copied();
        let status = bulk.read_status(scope, status_val)?;
        let mut headers = Vec::new();
        if let Some(hval) = elems.get(&mut *scope, 1)?.unwrap_anyref().copied()
            && let Some(h_struct) = bulk.as_array_struct(scope, hval)?
            && let Some(h_elems) = h_struct
                .field(&mut *scope, 0)?
                .unwrap_anyref()
                .and_then(|a| a.as_array(&*scope).ok().flatten())
        {
            let h_len = (h_struct.field(&mut *scope, 1)?.unwrap_i32().max(0) as usize) & !1;
            let pairs = h_len / 2;
            headers.reserve(pairs);
            for i in 0..pairs {
                let mut k = Vec::new();
                let mut v = Vec::new();
                if let Some(kv) = h_elems.get(&mut *scope, (i * 2) as u32)?.unwrap_anyref().copied() {
                    let _ = self.write_any_string(scope, kv, &mut k)?;
                }
                if let Some(vv) = h_elems.get(&mut *scope, (i * 2 + 1) as u32)?.unwrap_anyref().copied() {
                    let _ = self.write_any_string(scope, vv, &mut v)?;
                }
                headers.push((k, v));
            }
        }
        let mut body = Vec::new();
        if let Some(bval) = elems.get(&mut *scope, 2)?.unwrap_anyref().copied() {
            let _ = self.write_any_string(scope, bval, &mut body)?;
        }
        Ok((status, headers, body))
    }

    /// Write any JS string (`$String`, `$StaticString`, or slow fallback) as UTF-8
    /// into `sink`. Returns `Ok(false)` only when a fixed-capacity sink overflowed.
    #[inline]
    fn write_any_string<S: Utf8Sink>(
        &self,
        scope: &mut wasmtime::RootScope<&mut Store<UnikernelHostState>>,
        val: Rooted<AnyRef>,
        sink: &mut S,
    ) -> Result<bool> {
        if let Some(bulk) = &self.bulk {
            match bulk.write_string_utf8(scope, val, sink)? {
                WriteResult::Written => return Ok(true),
                WriteResult::Overflow => return Ok(false),
                WriteResult::NotString => {}
            }
        }
        let len = self.str_len.call(&mut *scope, Some(val))?.max(0) as usize;
        if len == 0 {
            return Ok(true);
        }
        let mut utf16_le = Vec::with_capacity(len * 2);
        for i in 0..len {
            let u = self.str_code.call(&mut *scope, (Some(val), i as i32))? as u16;
            utf16_le.extend_from_slice(&u.to_le_bytes());
        }
        Ok(write_utf16_le_utf8(sink, &utf16_le))
    }

    fn stream_overflow_response(
        &self,
        status: u16,
        headers: &[(Vec<u8>, Vec<u8>)],
        body: &[u8],
        egress: &mut dyn HttpEgress,
    ) -> Result<DispatchOutcome> {
        let mut head = Vec::new();
        for (k, v) in headers {
            head.extend_from_slice(k);
            head.push(b'\t');
            head.extend_from_slice(v);
            head.push(b'\n');
        }
        if !egress.before_exit() {
            bail!("request turn dropped before streaming overflow response");
        }
        if body.is_empty() {
            egress.chunk(HTTP_STREAM_FLAG_HEAD | HTTP_STREAM_FLAG_EOF, u32::from(status), &head, &[])?;
            return Ok(DispatchOutcome::Streamed);
        }
        let mut off = 0usize;
        while off < body.len() {
            let end = (off + HTTP_STREAM_STAGE_MAX).min(body.len());
            let mut flags = HTTP_STREAM_FLAG_BODY;
            if off == 0 {
                flags |= HTTP_STREAM_FLAG_HEAD;
            }
            if end == body.len() {
                flags |= HTTP_STREAM_FLAG_EOF;
            }
            egress.chunk(
                flags,
                u32::from(status),
                if off == 0 { &head } else { &[] },
                &body[off..end],
            )?;
            off = end;
        }
        Ok(DispatchOutcome::Streamed)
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
        *self.deferred.borrow_mut() = None;
        let mut scope = wasmtime::RootScope::new(&mut *store);
        self.module_host.call(&mut scope, (OP_ABANDON, None))?;
        Ok(())
    }

    fn call_op(
        &self,
        store: &mut Store<UnikernelHostState>,
        op: i32,
        final_poll: bool,
        out: &mut Vec<u8>,
        on_bytes: &mut dyn FnMut(&[u8]),
    ) -> Result<Reply> {
        out.clear();
        let mut scope = wasmtime::RootScope::new(&mut *store);
        // The idle marker requests a diagnostic only in place of a stall.
        // Older epilogues ignore this argument and keep the generic error.
        let idle = if final_poll { Some(self.make_text(&mut scope, b"")?) } else { None };
        let resp = self.module_host.call(&mut scope, (op, idle))?;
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
                        let again = self.call_op(store, OP_NEXT_CHUNK, false, &mut msg, &mut |bytes| {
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
            Some(bulk) => bulk.append_utf8(scope, val, out)?,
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

fn build_classic_ingress_text(req_flags: u8, method_code: u8, text_bytes: &[u8]) -> Vec<u8> {
    let prefix = if (req_flags & HTTP_REQ_FLAG_BINARY_BODY) != 0 {
        HTTP_INGRESS_PREFIX_BINARY
    } else if (req_flags & HTTP_REQ_FLAG_LAZY) != 0 {
        b'L'
    } else {
        b'E'
    };
    let mut out = Vec::with_capacity(text_bytes.len() + 12);
    out.push(prefix);
    if method_code == HTTP_METHOD_CUSTOM {
        let stripped = text_bytes.strip_prefix(b"\x01").unwrap_or(text_bytes);
        out.extend_from_slice(stripped);
    } else {
        let method: &[u8] = match method_code {
            HTTP_METHOD_GET => b"GET",
            HTTP_METHOD_POST => b"POST",
            HTTP_METHOD_PUT => b"PUT",
            HTTP_METHOD_DELETE => b"DELETE",
            HTTP_METHOD_HEAD => b"HEAD",
            HTTP_METHOD_OPTIONS => b"OPTIONS",
            HTTP_METHOD_PATCH => b"PATCH",
            _ => b"GET",
        };
        out.extend_from_slice(method);
        out.push(b'\t');
        out.extend_from_slice(text_bytes);
    }
    let has_headers = (req_flags & HTTP_REQ_FLAG_HAS_HEADERS) != 0;
    let has_text_body = (req_flags & HTTP_REQ_FLAG_HAS_TEXT_BODY) != 0;
    if !has_headers && !has_text_body {
        out.extend_from_slice(b"\n\n");
    } else if !has_text_body {
        out.push(b'\n');
    }
    out
}

fn parse_classic_egress_slices(raw: &[u8]) -> (u16, &[u8], &[u8]) {
    if let Some(nl) = raw.iter().position(|&b| b == b'\n')
        && let Some(status) = core::str::from_utf8(&raw[..nl])
            .ok()
            .and_then(|s| s.parse::<u16>().ok())
    {
        let rest = &raw[nl + 1..];
        let mut pos = 0usize;
        while pos < rest.len() {
            let eol = rest[pos..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(rest.len(), |e| pos + e);
            if eol == pos {
                return (status, &rest[..pos], rest.get(pos + 1..).unwrap_or(&[]));
            }
            pos = eol + 1;
        }
        return (status, rest, &[]);
    }
    (200, b"content-type\ttext/plain;charset=UTF-8\n", raw)
}

fn write_classic_egress_as_fsb1_frame(raw: &[u8], dst: &mut [u8], pos: usize) -> Option<usize> {
    if pos + 8 > dst.len() {
        return None;
    }
    let (status, headers_block, body) = parse_classic_egress_slices(raw);
    let mut cur = pos + 8;
    let mut header_count: u16 = 0;
    for line in headers_block.split(|&b| b == b'\n') {
        if line.is_empty() {
            continue;
        }
        let Some(tab) = line.iter().position(|&b| b == b'\t') else {
            continue;
        };
        let k = &line[..tab];
        let v = &line[tab + 1..];
        if k.len() > u16::MAX as usize || v.len() > u16::MAX as usize {
            dst[pos..cur].fill(0);
            return None;
        }
        let need = 4 + k.len() + v.len();
        if cur + need > dst.len() || header_count == u16::MAX {
            dst[pos..cur].fill(0);
            return None;
        }
        dst[cur..cur + 2].copy_from_slice(&(k.len() as u16).to_le_bytes());
        dst[cur + 2..cur + 4].copy_from_slice(&(v.len() as u16).to_le_bytes());
        cur += 4;
        dst[cur..cur + k.len()].copy_from_slice(k);
        cur += k.len();
        dst[cur..cur + v.len()].copy_from_slice(v);
        cur += v.len();
        header_count += 1;
    }
    if cur + body.len() > dst.len() {
        dst[pos..cur].fill(0);
        return None;
    }
    dst[cur..cur + body.len()].copy_from_slice(body);
    cur += body.len();
    dst[pos..pos + 2].copy_from_slice(&status.to_le_bytes());
    dst[pos + 2..pos + 4].copy_from_slice(&header_count.to_le_bytes());
    dst[pos + 4..pos + 8].copy_from_slice(&(body.len() as u32).to_le_bytes());
    Some(cur)
}

fn parse_classic_egress_owned(raw: &[u8]) -> (u16, Vec<(Vec<u8>, Vec<u8>)>, Vec<u8>) {
    let (status, headers_block, body) = parse_classic_egress_slices(raw);
    let mut headers = Vec::new();
    for line in headers_block.split(|&b| b == b'\n') {
        if let Some(tab) = line.iter().position(|&b| b == b'\t') {
            headers.push((line[..tab].to_vec(), line[tab + 1..].to_vec()));
        }
    }
    (status, headers, body.to_vec())
}

fn write_owned_fsb1_frame(
    status: u16,
    headers: &[(Vec<u8>, Vec<u8>)],
    body: &[u8],
    dst: &mut [u8],
    pos: usize,
) -> Option<usize> {
    if pos + 8 > dst.len() || headers.len() > u16::MAX as usize {
        return None;
    }
    let mut cur = pos + 8;
    for (k, v) in headers {
        if k.len() > u16::MAX as usize || v.len() > u16::MAX as usize {
            dst[pos..cur].fill(0);
            return None;
        }
        let need = 4 + k.len() + v.len();
        if cur + need > dst.len() {
            dst[pos..cur].fill(0);
            return None;
        }
        dst[cur..cur + 2].copy_from_slice(&(k.len() as u16).to_le_bytes());
        dst[cur + 2..cur + 4].copy_from_slice(&(v.len() as u16).to_le_bytes());
        cur += 4;
        dst[cur..cur + k.len()].copy_from_slice(k);
        cur += k.len();
        dst[cur..cur + v.len()].copy_from_slice(v);
        cur += v.len();
    }
    if cur + body.len() > dst.len() {
        dst[pos..cur].fill(0);
        return None;
    }
    dst[cur..cur + body.len()].copy_from_slice(body);
    cur += body.len();
    dst[pos..pos + 2].copy_from_slice(&status.to_le_bytes());
    dst[pos + 2..pos + 4].copy_from_slice(&(headers.len() as u16).to_le_bytes());
    dst[pos + 4..pos + 8].copy_from_slice(&(body.len() as u32).to_le_bytes());
    Some(cur)
}

fn write_error_fsb1_frame(status: u16, msg: &[u8], dst: &mut [u8], pos: usize) -> Option<usize> {
    let k = b"content-type";
    let v = TEXT_PLAIN_CT;
    let need = 8 + 4 + k.len() + v.len() + msg.len();
    if pos + need > dst.len() {
        return None;
    }
    dst[pos..pos + 2].copy_from_slice(&status.to_le_bytes());
    dst[pos + 2..pos + 4].copy_from_slice(&1u16.to_le_bytes());
    dst[pos + 4..pos + 8].copy_from_slice(&(msg.len() as u32).to_le_bytes());
    let mut cur = pos + 8;
    dst[cur..cur + 2].copy_from_slice(&(k.len() as u16).to_le_bytes());
    dst[cur + 2..cur + 4].copy_from_slice(&(v.len() as u16).to_le_bytes());
    cur += 4;
    dst[cur..cur + k.len()].copy_from_slice(k);
    cur += k.len();
    dst[cur..cur + v.len()].copy_from_slice(v);
    cur += v.len();
    dst[cur..cur + msg.len()].copy_from_slice(msg);
    Some(cur + msg.len())
}

fn write_single_error_slot4(
    status: u16,
    msg: &[u8],
    out: &mut Vec<u8>,
    egress: &mut dyn HttpEgress,
) -> Result<DispatchOutcome> {
    if let Some(slot4) = egress.slot4_egress_mut()
        && let Some(end) = write_error_fsb1_frame(status, msg, slot4, 8)
    {
        slot4[0..4].copy_from_slice(&HTTP_EGRESS_BIN_MAGIC);
        slot4[4..6].copy_from_slice(&1u16.to_le_bytes());
        slot4[6] = 0;
        slot4[7] = 0;
        return Ok(DispatchOutcome::Slot4Binary(end));
    }
    out.clear();
    out.extend_from_slice(TEXT_500);
    out.extend_from_slice(msg);
    Ok(DispatchOutcome::Egress)
}

// ---------------------------------------------------------------------------
// Direct `Variant::Http` (`offscript.http.dispatch`) Batched Slot 2 -> Slot 4 Bridge
// ---------------------------------------------------------------------------

/// Frame capacity for `Variant::Http` modules (`src/http/guest.rs::FRAME_CAPACITY`).
pub const VARIANT_HTTP_FRAME_CAPACITY: usize = 2 * 1024 * 1024;
const VARIANT_HTTP_HEADER_SIZE: usize = 20;
const VARIANT_HTTP_MAX_METADATA: usize = 64 * 1024;
const VARIANT_HTTP_COMPACT: u32 = 1 << 31;
const VARIANT_HTTP_BULK_BODY: u32 = 1 << 30;
const VARIANT_HTTP_BULK_THRESHOLD: usize = 1024;

struct VariantBulkTransfer {
    version: i32,
    dispatch_ref: wasmtime::TypedFunc<Rooted<wasmtime::ArrayRef>, i32>,
    allocator: wasmtime::ArrayRefPre,
    head: wasmtime::Global,
    count: wasmtime::Global,
}

enum DeferredVariantTurn {
    None,
    /// Completed `FSB1` frame bytes that overflowed the remaining Slot 4 batch window.
    ReadyFrame(Vec<u8>),
    /// A stream needs the entire Slot 4 window. The response head has
    /// already been decoded and all WasmGC output roots have been released.
    PendingStream {
        req_id: u32,
        timers: Vec<(u32, u64)>,
        commands: Vec<VariantCmd>,
    },
    /// Request `req_id` yielded inside a multi-request batch on guest `setTimeout`s.
    PendingTimers {
        req_id: u32,
        timers: Vec<(u32, u64)>,
    },
}

/// Guest-side driver for whole-program `Variant::Http` (`offscript.http.dispatch`)
/// modules (and raw `offscript.http.dispatch` WAT modules).
///
/// Serves `1..=32` pre-framed `FSQ2` requests from Slot 2 directly into Wasm
/// linear memory (`fs_http_in`) or `BulkTransfer` GC arrays (`>= 1 KiB`),
/// writing wire responses from `fs_http_out` / `$fs_http_bulk_head` straight
/// into Slot 4 `FSB1` frames with zero per-request host allocations and zero
/// UTF-16 request slicing.
pub struct VariantHttpBridge {
    dispatch: wasmtime::TypedFunc<i32, i32>,
    mem: wasmtime::Memory,
    in_global: wasmtime::Global,
    out_global: wasmtime::Global,
    out_len_global: wasmtime::Global,
    fixed_io: Option<(usize, usize)>,
    bulk: Option<VariantBulkTransfer>,
    deferred: RefCell<DeferredVariantTurn>,
}

#[inline(always)]
fn read_u32_le(buf: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]])
}

#[inline(always)]
fn is_hop_by_hop_header(name: &[u8]) -> bool {
    matches!(
        name,
        b"connection"
            | b"keep-alive"
            | b"transfer-encoding"
            | b"content-length"
            | b"te"
            | b"trailer"
            | b"upgrade"
    )
}

/// Transcode `Variant::Http` compact header pairs (`[u32 count]([u32 klen][k][u32 vlen][utf8_latin1(v)])*`)
/// directly into `FSB1` header records at `dst[cur..]`, returning `(new_cur, kept_count)`.
#[inline]
fn write_variant_headers_to_fsb1(
    mut meta: &[u8],
    has_headers: bool,
    dst: &mut [u8],
    mut cur: usize,
) -> Option<(usize, u16)> {
    if !has_headers {
        return meta.is_empty().then_some((cur, 0));
    }
    if meta.len() < 4 {
        return None;
    }
    let raw_count = read_u32_le(meta, 0) as usize;
    meta = &meta[4..];
    if raw_count > 256 {
        return None;
    }
    let mut kept = 0u16;
    for _ in 0..raw_count {
        if meta.len() < 4 {
            return None;
        }
        let klen = read_u32_le(meta, 0) as usize;
        meta = &meta[4..];
        if klen > meta.len() || klen > u16::MAX as usize {
            return None;
        }
        let (k, rest) = meta.split_at(klen);
        if rest.len() < 4 {
            return None;
        }
        let vlen = read_u32_le(rest, 0) as usize;
        meta = &rest[4..];
        if vlen > meta.len() {
            return None;
        }
        let (v, tail) = meta.split_at(vlen);
        meta = tail;
        if is_hop_by_hop_header(k) {
            continue;
        }
        if v.is_ascii() {
            if vlen > u16::MAX as usize {
                return None;
            }
            let end = cur.checked_add(4 + klen + vlen)?;
            if end > dst.len() {
                return None;
            }
            dst[cur..cur + 2].copy_from_slice(&(klen as u16).to_le_bytes());
            dst[cur + 2..cur + 4].copy_from_slice(&(vlen as u16).to_le_bytes());
            dst[cur + 4..cur + 4 + klen].copy_from_slice(k);
            dst[cur + 4 + klen..end].copy_from_slice(v);
            cur = end;
        } else {
            let text = core::str::from_utf8(v).ok()?;
            let hdr_at = cur;
            let k_start = cur.checked_add(4)?;
            let v_start = k_start.checked_add(klen)?;
            if v_start > dst.len() {
                return None;
            }
            dst[hdr_at..hdr_at + 2].copy_from_slice(&(klen as u16).to_le_bytes());
            dst[k_start..v_start].copy_from_slice(k);
            cur = v_start;
            for ch in text.chars() {
                let b = u8::try_from(ch as u32).ok()?;
                if cur >= dst.len() {
                    return None;
                }
                dst[cur] = b;
                cur += 1;
            }
            let decoded_len = cur - v_start;
            if decoded_len > u16::MAX as usize {
                return None;
            }
            dst[hdr_at + 2..hdr_at + 4].copy_from_slice(&(decoded_len as u16).to_le_bytes());
        }
        kept += 1;
    }
    meta.is_empty().then_some((cur, kept))
}

impl VariantHttpBridge {
    pub fn try_new(store: &mut Store<UnikernelHostState>, instance: &Instance) -> Result<Option<Self>> {
        let (Some(disp), Some(mem), Some(in_g), Some(out_g), Some(len_g)) = (
            instance.get_func(&mut *store, "offscript.http.dispatch"),
            instance.get_memory(&mut *store, "memory"),
            instance.get_global(&mut *store, "fs_http_in"),
            instance.get_global(&mut *store, "fs_http_out"),
            instance.get_global(&mut *store, "fs_http_out_len"),
        ) else {
            return Ok(None);
        };

        if let Ok(ready_fn) = instance.get_typed_func::<(), i32>(&mut *store, "offscript.http.ready") {
            let ready = ready_fn.call(&mut *store, ())?;
            ensure!(
                ready == 1,
                "serve() must register a handler before startup completes"
            );
        }

        let mut fixed_io = None;
        if in_g.get(&mut *store).i32() == Some(0)
            && out_g.get(&mut *store).i32() == Some(0)
            && matches!(in_g.ty(&*store).mutability(), wasmtime::Mutability::Var)
            && matches!(out_g.ty(&*store).mutability(), wasmtime::Mutability::Var)
        {
            let input = mem.data_size(&*store);
            let output = input + VARIANT_HTTP_FRAME_CAPACITY;
            mem.grow(&mut *store, (2 * VARIANT_HTTP_FRAME_CAPACITY / 65536) as u64)?;
            in_g.set(&mut *store, Val::I32(input as i32))?;
            out_g.set(&mut *store, Val::I32(output as i32))?;
            fixed_io = Some((input, output));
        }

        let compact_packets = instance
            .get_global(&mut *store, "offscript.http.packet_version")
            .is_some_and(|g| g.get(&mut *store).i32() == Some(2));
        let bulk_version = instance
            .get_global(&mut *store, "fs_http_bulk_version")
            .and_then(|g| g.get(&mut *store).i32());
        let bulk = if compact_packets && matches!(bulk_version, Some(1 | 2)) {
            if let (Some(func), Some(head), Some(count), Some(enabled)) = (
                instance.get_func(&mut *store, "offscript.http.dispatch_ref"),
                instance.get_global(&mut *store, "fs_http_bulk_head"),
                instance.get_global(&mut *store, "fs_http_bulk_count"),
                instance.get_global(&mut *store, "fs_http_bulk_enabled"),
            ) {
                let arr_ty = func
                    .ty(&*store)
                    .param(0)
                    .and_then(|t| t.as_ref().and_then(|r| r.heap_type().as_concrete_array()).cloned())
                    .filter(|a| a.element_type().is_i8());
                if let Some(arr_ty) = arr_ty
                    && let Ok(dispatch_ref) =
                        func.typed::<Rooted<wasmtime::ArrayRef>, i32>(&*store)
                {
                    let allocator = wasmtime::ArrayRefPre::new(&mut *store, arr_ty);
                    enabled.set(&mut *store, Val::I32(1))?;
                    Some(VariantBulkTransfer {
                        version: bulk_version.unwrap(),
                        dispatch_ref,
                        allocator,
                        head,
                        count,
                    })
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let bridge = Self {
            dispatch: disp.typed(&*store)?,
            mem,
            in_global: in_g,
            out_global: out_g,
            out_len_global: len_g,
            fixed_io,
            bulk,
            deferred: RefCell::new(DeferredVariantTurn::None),
        };

        // Arm guest `setTimeout` emission before L1 capture so `__fsTimersReady = true`
        // is frozen into the L1 template, and drain any immediate startup timers (`delay == 0`).
        if compact_packets {
            let mut start_pkt = [0u8; 24];
            start_pkt[0..4].copy_from_slice(&(9 | VARIANT_HTTP_COMPACT).to_le_bytes());
            start_pkt[12..16].copy_from_slice(&4u32.to_le_bytes());
            let mut out_len = bridge.call_packet(store, &start_pkt)?;
            let mut pending_startup = Vec::new();
            let mut rounds = 0usize;
            while out_len > 0 && rounds < 64 {
                rounds += 1;
                for cmd in bridge.decode_output_commands(store, out_len)? {
                    match cmd {
                        VariantCmd::TimerStart { timer_id, delay_ms } => {
                            pending_startup.push((timer_id, delay_ms));
                        }
                        VariantCmd::TimerClear { timer_id } => {
                            pending_startup.retain(|(id, _)| *id != timer_id);
                        }
                        _ => {}
                    }
                }
                if let Some(pos) = pending_startup.iter().position(|(_, d)| *d == 0) {
                    let (tid, _) = pending_startup.remove(pos);
                    let mut fire = [0u8; 24];
                    fire[0..4].copy_from_slice(&(8 | VARIANT_HTTP_COMPACT).to_le_bytes());
                    fire[4..8].copy_from_slice(&tid.to_le_bytes());
                    fire[12..16].copy_from_slice(&4u32.to_le_bytes());
                    out_len = bridge.call_packet(store, &fire)?;
                } else {
                    break;
                }
            }
            for (tid, _) in pending_startup {
                bridge.cancel_timer_id(store, tid);
            }
            bridge.clear_bulk_roots(store)?;
        }

        Ok(Some(bridge))
    }

    #[inline(always)]
    fn io_offsets(&self, store: &mut Store<UnikernelHostState>) -> (usize, usize) {
        if let Some(pair) = self.fixed_io {
            return pair;
        }
        let in_off = self.in_global.get(&mut *store).i32().unwrap_or(0) as u32 as usize;
        let out_off = self.out_global.get(&mut *store).i32().unwrap_or(0) as u32 as usize;
        (in_off, out_off)
    }

    #[inline]
    fn clear_bulk_roots(&self, store: &mut Store<UnikernelHostState>) -> Result<()> {
        if let Some(bulk) = &self.bulk {
            bulk.head.set(&mut *store, Val::AnyRef(None))?;
            bulk.count.set(&mut *store, Val::I32(0))?;
        }
        Ok(())
    }

    #[inline]
    fn call_packet(&self, store: &mut Store<UnikernelHostState>, pkt: &[u8]) -> Result<usize> {
        let res = if let Some(bulk) = self
            .bulk
            .as_ref()
            .filter(|_| pkt.len() >= VARIANT_HTTP_BULK_THRESHOLD)
        {
            let mut scope = wasmtime::RootScope::new(&mut *store);
            let arr = wasmtime::ArrayRef::new_from_i8_slice(&mut scope, &bulk.allocator, pkt)?;
            bulk.dispatch_ref.call(&mut scope, arr)
        } else {
            let (in_off, _) = self.io_offsets(store);
            if !pkt.is_empty() {
                let data = self.mem.data_mut(&mut *store);
                let dst = data
                    .get_mut(in_off..in_off + pkt.len())
                    .ok_or_else(|| format_err!("fs_http_in out of bounds"))?;
                dst.copy_from_slice(pkt);
            }
            self.dispatch.call(&mut *store, pkt.len() as i32)
        };
        match res {
            Ok(len) => {
                let n = usize::try_from(len).map_err(|_| format_err!("negative HTTP output size"))?;
                ensure!(n <= VARIANT_HTTP_FRAME_CAPACITY, "HTTP output exceeds frame capacity");
                Ok(n)
            }
            Err(e) => {
                let _ = self.clear_bulk_roots(store);
                Err(e)
            }
        }
    }

    /// Borrow the single checked GC byte range just long enough to copy
    /// into the slot or the owned frame for one deferred reply.
    #[inline]
    fn with_single_bulk_body(
        &self,
        store: &mut Store<UnikernelHostState>,
        expected_len: usize,
        copy: impl FnOnce(&[u8]),
    ) -> Result<()> {
        let bulk = self
            .bulk
            .as_ref()
            .ok_or_else(|| format_err!("unexpected bulk HTTP body"))?;
        let copy_res = (|| -> Result<()> {
            let mut scope = wasmtime::RootScope::new(&mut *store);
            let count = bulk.count.get(&mut scope).i32().unwrap_or(0);
            ensure!(count == 1, "expected 1 bulk HTTP body, found {count}");
            let root = bulk
                .head
                .get(&mut scope)
                .anyref()
                .and_then(|o| o.copied())
                .ok_or_else(|| format_err!("missing bulk HTTP root"))?;
            let node = root
                .as_struct(&scope)?
                .ok_or_else(|| format_err!("invalid bulk HTTP node"))?;
            let array = node
                .field(&mut scope, 0)?
                .anyref()
                .flatten()
                .ok_or_else(|| format_err!("missing bulk HTTP array"))?
                .as_array(&scope)?
                .ok_or_else(|| format_err!("bulk HTTP body is not an array"))?;
            let range = if bulk.version == 1 {
                0..array.len(&scope)?
            } else {
                let off = node
                    .field(&mut scope, 2)?
                    .i32()
                    .ok_or_else(|| format_err!("bulk offset"))? as u32;
                let len = node
                    .field(&mut scope, 3)?
                    .i32()
                    .ok_or_else(|| format_err!("bulk length"))? as u32;
                off..off
                    .checked_add(len)
                    .ok_or_else(|| format_err!("bulk range overflow"))?
            };
            ensure!(
                (range.end - range.start) as usize == expected_len,
                "bulk HTTP body length mismatch"
            );
            array.with_i8_range(&mut scope, range, copy)
        })();
        let _ = self.clear_bulk_roots(store);
        copy_res
    }

    /// Collect all `bulk_count` bulk output bodies for the general multi-packet path.
    fn collect_bulk_bodies(
        &self,
        store: &mut Store<UnikernelHostState>,
    ) -> Result<Vec<Vec<u8>>> {
        let Some(bulk) = &self.bulk else {
            return Ok(Vec::new());
        };
        let count = bulk.count.get(&mut *store).i32().unwrap_or(0).max(0) as usize;
        if count == 0 {
            return Ok(Vec::new());
        }
        let res = (|| -> Result<Vec<Vec<u8>>> {
            let mut scope = wasmtime::RootScope::new(&mut *store);
            let mut head = bulk.head.get(&mut scope).anyref().and_then(|o| o.copied());
            let mut out = Vec::with_capacity(count);
            while let Some(root) = head {
                ensure!(out.len() < count, "corrupt bulk HTTP list");
                let node = root
                    .as_struct(&scope)?
                    .ok_or_else(|| format_err!("invalid bulk HTTP node"))?;
                let array = node
                    .field(&mut scope, 0)?
                    .anyref()
                    .flatten()
                    .ok_or_else(|| format_err!("missing bulk HTTP array"))?
                    .as_array(&scope)?
                    .ok_or_else(|| format_err!("bulk HTTP body is not an array"))?;
                let range = if bulk.version == 1 {
                    0..array.len(&scope)?
                } else {
                    let off = node
                        .field(&mut scope, 2)?
                        .i32()
                        .ok_or_else(|| format_err!("bulk offset"))? as u32;
                    let len = node
                        .field(&mut scope, 3)?
                        .i32()
                        .ok_or_else(|| format_err!("bulk length"))? as u32;
                    off..off
                        .checked_add(len)
                        .ok_or_else(|| format_err!("bulk range overflow"))?
                };
                out.push(array.to_i8_vec_range(&mut scope, range)?);
                head = node.field(&mut scope, 1)?.anyref().and_then(|o| o.copied());
            }
            ensure!(out.len() == count, "missing bulk HTTP bodies");
            out.reverse();
            Ok(out)
        })();
        let _ = self.clear_bulk_roots(store);
        res
    }

    /// Buffered classic dispatch (`FLAG_RING0_NET` or raw WAT `offscript.http.dispatch` tests).
    pub fn dispatch_raw_buffered(
        &self,
        store: &mut Store<UnikernelHostState>,
        ingress: &[u8],
        resp_buf: &mut Vec<u8>,
    ) -> Result<()> {
        resp_buf.clear();
        let _ = self.call_packet(store, ingress)?;
        let (_, out_off) = self.io_offsets(store);
        let out_len = self.out_len_global.get(&mut *store).i32().unwrap_or(0).max(0) as usize;
        if out_len > 0 {
            let data = self.mem.data(&*store);
            let end = out_off
                .checked_add(out_len)
                .ok_or_else(|| format_err!("fs_http_out overflow"))?;
            let slice = data
                .get(out_off..end)
                .ok_or_else(|| format_err!("fs_http_out out of bounds"))?;
            resp_buf.extend_from_slice(slice);
        }
        let _ = self.clear_bulk_roots(store);
        Ok(())
    }

    /// Streaming / Slot 4 request-loop entry point.
    ///
    /// - `FSQ2` (`HTTP_INGRESS_PACKET_BATCH_MAGIC`): executes `1..=32` pre-framed
    ///   `Variant::Http` request packets and writes `FSB1` directly into Slot 4.
    /// - `b"C"` while a deferred batch request is active: finishes and returns
    ///   the deferred request's `FSB1` frame in Slot 4.
    /// - Raw non-`FSQ2` payloads: preserves raw `fs_http_out` passthrough for
    ///   hand-written WAT `offscript.http.dispatch` tests.
    #[inline]
    pub fn dispatch_streaming(
        &self,
        store: &mut Store<UnikernelHostState>,
        ingress: &[u8],
        resp_buf: &mut Vec<u8>,
        egress: &mut dyn HttpEgress,
        console_cap: usize,
    ) -> Result<(DispatchOutcome, Option<usize>)> {
        resp_buf.clear();
        if ingress.len() >= 8 && ingress[..4] == HTTP_INGRESS_PACKET_BATCH_MAGIC {
            let outcome = self.dispatch_fsq2(store, ingress, resp_buf, egress)?;
            return Ok((outcome, None));
        }
        if ingress == b"C" && !matches!(*self.deferred.borrow(), DeferredVariantTurn::None) {
            let outcome = self.resume_deferred(store, resp_buf, egress)?;
            return Ok((outcome, None));
        }

        // Legacy / raw WAT `offscript.http.dispatch` passthrough.
        let _ = self.call_packet(store, ingress)?;
        let (_, out_off) = self.io_offsets(store);
        let out_len = self.out_len_global.get(&mut *store).i32().unwrap_or(0).max(0) as usize;
        if out_len == 0 {
            let _ = self.clear_bulk_roots(store);
            return Ok((DispatchOutcome::Streamed, None));
        }
        let data = self.mem.data(&*store);
        let end = out_off
            .checked_add(out_len)
            .ok_or_else(|| format_err!("fs_http_out overflow"))?;
        let slice = data
            .get(out_off..end)
            .ok_or_else(|| format_err!("fs_http_out out of bounds"))?;
        if out_len > console_cap
            && let Some(s4) = egress.slot4_egress_mut()
            && out_len <= s4.len()
        {
            s4[..out_len].copy_from_slice(slice);
            let _ = self.clear_bulk_roots(store);
            return Ok((DispatchOutcome::Egress, Some(out_len)));
        }
        resp_buf.extend_from_slice(slice);
        let _ = self.clear_bulk_roots(store);
        Ok((DispatchOutcome::Egress, None))
    }

    #[inline]
    fn dispatch_fsq2(
        &self,
        store: &mut Store<UnikernelHostState>,
        ingress: &[u8],
        out: &mut Vec<u8>,
        egress: &mut dyn HttpEgress,
    ) -> Result<DispatchOutcome> {
        *self.deferred.borrow_mut() = DeferredVariantTurn::None;
        let count = u16::from_le_bytes([ingress[4], ingress[5]]) as usize;
        if count == 0 || count > 1024 {
            return write_single_error_slot4(400, b"invalid FSQ2 batch count", out, egress);
        }
        let Some(slot4) = egress.slot4_egress_mut() else {
            return write_single_error_slot4(500, b"FSQ2 requires Slot 4 egress", out, egress);
        };
        if slot4.len() < 64 {
            return write_single_error_slot4(500, b"Slot 4 egress buffer too small", out, egress);
        }

        let (_, out_off) = self.io_offsets(store);
        let mut in_pos = 8usize;
        let mut s4_pos = 8usize;
        let mut done = 0u16;
        let mut in_flight = false;

        for idx in 0..count {
            if in_pos + 4 > ingress.len() {
                return write_single_error_slot4(400, b"truncated FSQ2 batch record", out, egress);
            }
            let pkt_len = read_u32_le(ingress, in_pos) as usize;
            in_pos += 4;
            let Some(pkt) = ingress.get(in_pos..in_pos + pkt_len) else {
                return write_single_error_slot4(400, b"truncated FSQ2 packet payload", out, egress);
            };
            in_pos += pkt_len;
            if pkt.len() < 24 {
                return write_single_error_slot4(400, b"malformed FSQ2 request packet", out, egress);
            }
            let req_id = read_u32_le(pkt, 4);

            let out_len = match self.call_packet(store, pkt) {
                Ok(n) => n,
                Err(_) => {
                    self.abandon_request(store, req_id);
                    if let Some(next) = write_error_fsb1_frame(500, b"HTTP guest trap", slot4, s4_pos) {
                        s4_pos = next;
                        done += 1;
                        continue;
                    }
                    let mut stashed = alloc::vec![0u8; 64];
                    if let Some(n) = write_error_fsb1_frame(500, b"HTTP guest trap", &mut stashed, 0) {
                        stashed.truncate(n);
                        *self.deferred.borrow_mut() = DeferredVariantTurn::ReadyFrame(stashed);
                        in_flight = true;
                    }
                    break;
                }
            };

            // Fast Path 1 & 2: single complete `kind = 1 | COMPACT` response in `fs_http_out`.
            let fast = {
                let data = self.mem.data(&*store);
                data.get(out_off..out_off + out_len).and_then(|frame| {
                    if frame.len() < 24 {
                        return None;
                    }
                    let wire_kind = read_u32_le(frame, 0);
                    let pkt_id = read_u32_le(frame, 4);
                    let status = read_u32_le(frame, 8);
                    let ml = read_u32_le(frame, 12) as usize;
                    let bl = read_u32_le(frame, 16) as usize;
                    let is_bulk = (wire_kind & VARIANT_HTTP_BULK_BODY) != 0;
                    let base_kind = wire_kind & !VARIANT_HTTP_BULK_BODY;
                    if base_kind != (1 | VARIANT_HTTP_COMPACT)
                        || pkt_id != req_id
                        || !(200..=599).contains(&status)
                        || !(4..=VARIANT_HTTP_MAX_METADATA).contains(&ml)
                    {
                        return None;
                    }
                    let expected_end = VARIANT_HTTP_HEADER_SIZE + ml + if is_bulk { 4 } else { bl };
                    if expected_end != frame.len() {
                        return None;
                    }
                    if is_bulk && read_u32_le(frame, VARIANT_HTTP_HEADER_SIZE + ml) != 0 {
                        return None;
                    }
                    let flags = read_u32_le(frame, 20);
                    if (flags & !4) != (8 | 16) {
                        return None;
                    }
                    let has_headers = (flags & 4) != 0;
                    let meta_body = &frame[24..VARIANT_HTTP_HEADER_SIZE + ml];
                    let write_head = |dst: &mut [u8]| {
                        let (body_pos, kept) =
                            write_variant_headers_to_fsb1(meta_body, has_headers, dst, 8)?;
                        dst[..2].copy_from_slice(&(status as u16).to_le_bytes());
                        dst[2..4].copy_from_slice(&kept.to_le_bytes());
                        dst[4..8].copy_from_slice(&(bl as u32).to_le_bytes());
                        Some(body_pos)
                    };
                    // FSB1 header lengths never exceed the compact input.
                    // A deferred response needs just one owned frame. Avoid
                    // decoding the same packet and cloning its body again.
                    let bound = 8 + meta_body.len() + bl;
                    if bound > slot4.len() - s4_pos {
                        if idx == 0 || bound > slot4.len() - 8 {
                            return None;
                        }
                        let mut owned = Vec::with_capacity(bound);
                        owned.resize(8 + meta_body.len(), 0);
                        let body_pos = write_head(&mut owned)?;
                        owned.truncate(body_pos);
                        if !is_bulk {
                            owned.extend_from_slice(&frame[VARIANT_HTTP_HEADER_SIZE + ml..expected_end]);
                        }
                        return Some(Err((owned, is_bulk, bl)));
                    }
                    let body_pos = s4_pos + write_head(&mut slot4[s4_pos..])?;
                    let frame_end = body_pos + bl;
                    if !is_bulk && bl > 0 {
                        slot4[body_pos..frame_end]
                            .copy_from_slice(&frame[VARIANT_HTTP_HEADER_SIZE + ml..expected_end]);
                    }
                    Some(Ok((body_pos, frame_end, is_bulk, bl)))
                })
            };

            match fast {
                Some(Ok((body_pos, frame_end, is_bulk, bl))) => {
                    if is_bulk {
                        self.with_single_bulk_body(store, bl, |src| {
                            slot4[body_pos..frame_end].copy_from_slice(src);
                        })?;
                    }
                    // Stop at a settled boundary when another frame this
                    // size would force a second turn. The host requeues the
                    // untouched suffix in order. Mixed sizes can still need
                    // the ordinary deferred-frame path.
                    let frame_len = frame_end - s4_pos;
                    s4_pos = frame_end;
                    done += 1;
                    if slot4.len() - frame_end < frame_len {
                        break;
                    }
                    continue;
                }
                Some(Err((mut stashed, is_bulk, bl))) => {
                    if is_bulk {
                        self.with_single_bulk_body(store, bl, |src| stashed.extend_from_slice(src))?;
                    }
                    *self.deferred.borrow_mut() = DeferredVariantTurn::ReadyFrame(stashed);
                    in_flight = true;
                    break;
                }
                _ => {
                    // General path: multi-chunk (`> 64 KiB`), `setTimeout` (`kind = 9`), or `__fsFail` (`kind = 6`).
                    let commands = self.decode_output_commands(store, out_len)?;
                    match self.finish_general_request(
                        store,
                        req_id,
                        commands,
                        Vec::new(),
                        idx > 0,
                        slot4,
                        s4_pos,
                    )? {
                        GeneralStep::Completed(next_pos) => {
                            s4_pos = next_pos;
                            done += 1;
                        }
                        GeneralStep::Deferred(turn) => {
                            *self.deferred.borrow_mut() = turn;
                            in_flight = true;
                            break;
                        }
                    }
                }
            }
        }

        slot4[0..4].copy_from_slice(&HTTP_EGRESS_BIN_MAGIC);
        slot4[4..6].copy_from_slice(&done.to_le_bytes());
        slot4[6] = if in_flight { HTTP_EGRESS_FLAG_IN_FLIGHT } else { 0 };
        slot4[7] = 0;
        Ok(DispatchOutcome::Slot4Binary(s4_pos))
    }

    fn resume_deferred(
        &self,
        store: &mut Store<UnikernelHostState>,
        out: &mut Vec<u8>,
        egress: &mut dyn HttpEgress,
    ) -> Result<DispatchOutcome> {
        let taken = core::mem::replace(&mut *self.deferred.borrow_mut(), DeferredVariantTurn::None);
        let Some(slot4) = egress.slot4_egress_mut() else {
            return write_single_error_slot4(500, b"Slot 4 unavailable on resume", out, egress);
        };
        let end = match taken {
            DeferredVariantTurn::None => {
                return write_single_error_slot4(500, b"no deferred request in flight", out, egress);
            }
            DeferredVariantTurn::ReadyFrame(frame) => {
                if 8 + frame.len() > slot4.len() {
                    return write_single_error_slot4(500, b"response exceeds 2 MiB Slot 4", out, egress);
                }
                slot4[8..8 + frame.len()].copy_from_slice(&frame);
                8 + frame.len()
            }
            DeferredVariantTurn::PendingStream { req_id, timers, commands } => {
                match self.finish_general_request(store, req_id, commands, timers, false, slot4, 8)? {
                    GeneralStep::Completed(end) => end,
                    GeneralStep::Deferred(_) => bail!("unexpected deferral during stream resume"),
                }
            }
            DeferredVariantTurn::PendingTimers { req_id, timers } => {
                self.drive_pending_timers_to_fsb1(store, req_id, timers, slot4, 8)?
            }
        };
        slot4[0..4].copy_from_slice(&HTTP_EGRESS_BIN_MAGIC);
        slot4[4..6].copy_from_slice(&1u16.to_le_bytes());
        slot4[6..8].fill(0);
        Ok(DispatchOutcome::Slot4Binary(end))
    }

    fn cancel_timer_id(&self, store: &mut Store<UnikernelHostState>, timer_id: u32) {
        let mut pkt = [0u8; 24];
        pkt[0..4].copy_from_slice(&(10 | VARIANT_HTTP_COMPACT).to_le_bytes());
        pkt[4..8].copy_from_slice(&timer_id.to_le_bytes());
        pkt[12..16].copy_from_slice(&4u32.to_le_bytes());
        let _ = self.call_packet(store, &pkt);
        let _ = self.clear_bulk_roots(store);
    }

    fn cancel_timers(&self, store: &mut Store<UnikernelHostState>, timers: &[(u32, u64)]) {
        for &(tid, _) in timers {
            self.cancel_timer_id(store, tid);
        }
    }

    fn abandon_request(&self, store: &mut Store<UnikernelHostState>, req_id: u32) {
        let mut pkt = [0u8; 24];
        pkt[0..4].copy_from_slice(&(7 | VARIANT_HTTP_COMPACT).to_le_bytes());
        pkt[4..8].copy_from_slice(&req_id.to_le_bytes());
        pkt[12..16].copy_from_slice(&4u32.to_le_bytes());
        let _ = self.call_packet(store, &pkt);
        let _ = self.clear_bulk_roots(store);
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_general_request(
        &self,
        store: &mut Store<UnikernelHostState>,
        req_id: u32,
        mut commands: Vec<VariantCmd>,
        mut timers: Vec<(u32, u64)>,
        allow_defer: bool,
        dst: &mut [u8],
        frame_start: usize,
    ) -> Result<GeneralStep> {
        let mut state = ResponseAccum::WaitingHead;
        let mut slept_ns = 0u64;

        'turn: loop {
            // An incomplete head has no final size. Once a pull has consumed
            // a chunk, replaying the request could repeat user-visible effects.
            // Flush earlier replies first and continue the same stream with a
            // fresh slot. The one deferred command batch is frame-bounded.
            if allow_defer && matches!(state, ResponseAccum::WaitingHead)
                && commands.iter().any(|cmd| matches!(cmd,
                    VariantCmd::ResponseHead { id, complete: false, .. } if *id == req_id
                ))
            {
                return Ok(GeneralStep::Deferred(DeferredVariantTurn::PendingStream {
                    req_id, timers, commands,
                }));
            }
            for cmd in commands {
                match cmd {
                    VariantCmd::ResponseHead {
                        id,
                        status,
                        complete,
                        meta_headers,
                        body,
                    } if id == req_id => {
                        let Some((body_pos, kept)) = write_variant_headers_to_fsb1(
                            &meta_headers,
                            !meta_headers.is_empty(),
                            dst,
                            frame_start + 8,
                        ) else {
                            self.cancel_timers(store, &timers);
                            if !complete {
                                self.abandon_request(store, req_id);
                            }
                            return self.overflow_or_err(
                                allow_defer && complete,
                                status,
                                &meta_headers,
                                &body,
                                dst,
                                frame_start,
                            );
                        };
                        let Some(after_body) = body_pos.checked_add(body.len()) else {
                            self.cancel_timers(store, &timers);
                            if !complete {
                                self.abandon_request(store, req_id);
                            }
                            return self.overflow_or_err(
                                false,
                                status,
                                &meta_headers,
                                &body,
                                dst,
                                frame_start,
                            );
                        };
                        if after_body > dst.len() {
                            self.cancel_timers(store, &timers);
                            if !complete {
                                self.abandon_request(store, req_id);
                            }
                            return self.overflow_or_err(
                                allow_defer && complete,
                                status,
                                &meta_headers,
                                &body,
                                dst,
                                frame_start,
                            );
                        }
                        if !body.is_empty() {
                            dst[body_pos..after_body].copy_from_slice(&body);
                        }
                        dst[frame_start..frame_start + 2].copy_from_slice(&status.to_le_bytes());
                        dst[frame_start + 2..frame_start + 4].copy_from_slice(&kept.to_le_bytes());
                        if complete {
                            self.cancel_timers(store, &timers);
                            dst[frame_start + 4..frame_start + 8]
                                .copy_from_slice(&(body.len() as u32).to_le_bytes());
                            return Ok(GeneralStep::Completed(after_body));
                        }
                        state = ResponseAccum::Streaming {
                            cur: after_body,
                            total_bl: body.len(),
                        };
                    }
                    VariantCmd::BodyChunk { id, chunk } if id == req_id => {
                        if let ResponseAccum::Streaming { cur, total_bl } = &mut state {
                            let Some(end) = cur.checked_add(chunk.len()) else {
                                self.cancel_timers(store, &timers);
                                self.abandon_request(store, req_id);
                                return Ok(GeneralStep::Completed(
                                    write_error_fsb1_frame(500, b"HTTP response overflow", dst, frame_start)
                                        .unwrap_or(frame_start),
                                ));
                            };
                            if end > dst.len() {
                                self.cancel_timers(store, &timers);
                                self.abandon_request(store, req_id);
                                return Ok(GeneralStep::Completed(
                                    write_error_fsb1_frame(500, b"HTTP response exceeds 2 MiB Slot 4", dst, frame_start)
                                        .unwrap_or(frame_start),
                                ));
                            }
                            dst[*cur..end].copy_from_slice(&chunk);
                            *cur = end;
                            *total_bl += chunk.len();
                        }
                    }
                    VariantCmd::BodyEof { id } if id == req_id => {
                        if let ResponseAccum::Streaming { cur, total_bl } = state {
                            self.cancel_timers(store, &timers);
                            dst[frame_start + 4..frame_start + 8]
                                .copy_from_slice(&(total_bl as u32).to_le_bytes());
                            return Ok(GeneralStep::Completed(cur));
                        }
                    }
                    VariantCmd::Fail { id, message } if id == req_id => {
                        self.cancel_timers(store, &timers);
                        self.abandon_request(store, req_id);
                        if let Some(end) = write_error_fsb1_frame(500, &message, dst, frame_start) {
                            return Ok(GeneralStep::Completed(end));
                        }
                        let mut full = alloc::vec![0u8; 64 + message.len()];
                        if let Some(n) = write_error_fsb1_frame(500, &message, &mut full, 0) {
                            full.truncate(n);
                            return Ok(GeneralStep::Deferred(DeferredVariantTurn::ReadyFrame(full)));
                        }
                        bail!("Slot 4 full while writing error frame");
                    }
                    VariantCmd::TimerStart { timer_id, delay_ms } => {
                        let now = store.data_mut().monotonic_ns();
                        let due = now.saturating_add(delay_ms.saturating_mul(1_000_000));
                        timers.push((timer_id, due));
                    }
                    VariantCmd::TimerClear { timer_id } => {
                        timers.retain(|(id, _)| *id != timer_id);
                    }
                    VariantCmd::OutboundFetch { fetch_id } => {
                        // Outbound `fetch()` apps compile via `Variant::Script + VM_HTTP_EPILOGUE`;
                        // reject cleanly rather than stalling if reached dynamically.
                        let mut err_pkt = Vec::with_capacity(64);
                        let msg = b"outbound fetch requires Variant::Script runtime";
                        err_pkt.resize(24, 0);
                        err_pkt[0..4].copy_from_slice(&(5 | VARIANT_HTTP_COMPACT).to_le_bytes());
                        err_pkt[4..8].copy_from_slice(&fetch_id.to_le_bytes());
                        err_pkt[20..24].copy_from_slice(&32u32.to_le_bytes());
                        err_pkt.extend_from_slice(&(msg.len() as u32).to_le_bytes());
                        err_pkt.extend_from_slice(msg);
                        let ml = (err_pkt.len() - 20) as u32;
                        err_pkt[12..16].copy_from_slice(&ml.to_le_bytes());
                        let len = self.call_packet(store, &err_pkt)?;
                        commands = self.decode_output_commands(store, len)?;
                        continue 'turn;
                    }
                    _ => {}
                }
            }

            // If we are mid-body (`complete == false`, body > 64 KiB), pull the next chunk (`kind = 6`).
            if matches!(state, ResponseAccum::Streaming { .. }) {
                let mut pull = [0u8; 24];
                pull[0..4].copy_from_slice(&(6 | VARIANT_HTTP_COMPACT).to_le_bytes());
                pull[4..8].copy_from_slice(&req_id.to_le_bytes());
                pull[12..16].copy_from_slice(&4u32.to_le_bytes());
                let len = self.call_packet(store, &pull)?;
                if len > 0 {
                    commands = self.decode_output_commands(store, len)?;
                    continue;
                }
            }

            // Otherwise drive the earliest scheduled guest timer (`kind = 8`).
            if timers.is_empty() {
                self.abandon_request(store, req_id);
                let end = write_error_fsb1_frame(500, STALL_MSG, dst, frame_start)
                    .ok_or_else(|| format_err!("Slot 4 overflow writing stall error"))?;
                return Ok(GeneralStep::Completed(end));
            }
            if allow_defer && matches!(state, ResponseAccum::WaitingHead) {
                return Ok(GeneralStep::Deferred(DeferredVariantTurn::PendingTimers {
                    req_id,
                    timers,
                }));
            }
            let (earliest_idx, &(timer_id, due_ns)) = timers
                .iter()
                .enumerate()
                .min_by_key(|(_, (_, due))| *due)
                .unwrap();
            timers.swap_remove(earliest_idx);
            let now = store.data_mut().monotonic_ns();
            if due_ns > now {
                let wait = due_ns - now;
                if slept_ns.saturating_add(wait) > HTTP_TIMER_WAIT_BUDGET_NS {
                    self.cancel_timers(store, &timers);
                    self.abandon_request(store, req_id);
                    let end = write_error_fsb1_frame(500, STALL_MSG, dst, frame_start)
                        .ok_or_else(|| format_err!("Slot 4 overflow writing timeout error"))?;
                    return Ok(GeneralStep::Completed(end));
                }
                crate::timers::wait_ns(store.data_mut(), wait);
                slept_ns += wait;
            }
            let mut fire = [0u8; 24];
            fire[0..4].copy_from_slice(&(8 | VARIANT_HTTP_COMPACT).to_le_bytes());
            fire[4..8].copy_from_slice(&timer_id.to_le_bytes());
            fire[12..16].copy_from_slice(&4u32.to_le_bytes());
            let len = self.call_packet(store, &fire)?;
            commands = self.decode_output_commands(store, len)?;
        }
    }

    fn drive_pending_timers_to_fsb1(
        &self,
        store: &mut Store<UnikernelHostState>,
        req_id: u32,
        mut timers: Vec<(u32, u64)>,
        dst: &mut [u8],
        frame_start: usize,
    ) -> Result<usize> {
        if timers.is_empty() {
            self.abandon_request(store, req_id);
            return write_error_fsb1_frame(500, STALL_MSG, dst, frame_start)
                .ok_or_else(|| format_err!("Slot 4 overflow"));
        }
        let (earliest_idx, &(timer_id, due_ns)) = timers
            .iter()
            .enumerate()
            .min_by_key(|(_, (_, due))| *due)
            .unwrap();
        timers.swap_remove(earliest_idx);
        let now = store.data_mut().monotonic_ns();
        if due_ns > now {
            let wait = due_ns - now;
            if wait > HTTP_TIMER_WAIT_BUDGET_NS {
                self.cancel_timers(store, &timers);
                self.abandon_request(store, req_id);
                return write_error_fsb1_frame(500, STALL_MSG, dst, frame_start)
                    .ok_or_else(|| format_err!("Slot 4 overflow"));
            }
            crate::timers::wait_ns(store.data_mut(), wait);
        }
        let mut fire = [0u8; 24];
        fire[0..4].copy_from_slice(&(8 | VARIANT_HTTP_COMPACT).to_le_bytes());
        fire[4..8].copy_from_slice(&timer_id.to_le_bytes());
        fire[12..16].copy_from_slice(&4u32.to_le_bytes());
        let out_len = self.call_packet(store, &fire)?;
        // Re-inject any remaining timers if the first timer spawned another step before completion.
        let commands = self.decode_output_commands(store, out_len)?;
        match self.finish_general_request(store, req_id, commands, timers, false, dst, frame_start)? {
            GeneralStep::Completed(end) => Ok(end),
            GeneralStep::Deferred(_) => bail!("unexpected deferral during single-request resume"),
        }
    }

    fn overflow_or_err(
        &self,
        allow_defer: bool,
        status: u16,
        meta_headers: &[u8],
        body: &[u8],
        dst: &mut [u8],
        frame_start: usize,
    ) -> Result<GeneralStep> {
        let needed = 8usize
            .saturating_add(meta_headers.len())
            .saturating_add(body.len())
            .saturating_add(64);
        if allow_defer && needed <= dst.len() {
            let mut full = alloc::vec![0u8; needed];
            if let Some((bp, kp)) =
                write_variant_headers_to_fsb1(meta_headers, !meta_headers.is_empty(), &mut full, 8)
                && bp + body.len() <= full.len()
            {
                full[bp..bp + body.len()].copy_from_slice(body);
                full[0..2].copy_from_slice(&status.to_le_bytes());
                full[2..4].copy_from_slice(&kp.to_le_bytes());
                full[4..8].copy_from_slice(&(body.len() as u32).to_le_bytes());
                full.truncate(bp + body.len());
                return Ok(GeneralStep::Deferred(DeferredVariantTurn::ReadyFrame(full)));
            }
        }
        if let Some(end) =
            write_error_fsb1_frame(500, b"HTTP response exceeds 2 MiB Slot 4", dst, frame_start)
        {
            return Ok(GeneralStep::Completed(end));
        }
        if allow_defer {
            let mut full = alloc::vec![0u8; 96];
            if let Some(n) =
                write_error_fsb1_frame(500, b"HTTP response exceeds 2 MiB Slot 4", &mut full, 0)
            {
                full.truncate(n);
                return Ok(GeneralStep::Deferred(DeferredVariantTurn::ReadyFrame(full)));
            }
        }
        bail!("HTTP response exceeds 2 MiB Slot 4 capacity")
    }

    fn decode_output_commands(
        &self,
        store: &mut Store<UnikernelHostState>,
        out_len: usize,
    ) -> Result<Vec<VariantCmd>> {
        if out_len == 0 {
            let _ = self.clear_bulk_roots(store);
            return Ok(Vec::new());
        }
        let (_, out_off) = self.io_offsets(store);
        let raw_envelope = self
            .mem
            .data(&*store)
            .get(out_off..out_off + out_len)
            .ok_or_else(|| format_err!("fs_http_out out of bounds"))?
            .to_vec();
        let mut bulk_bodies = self.collect_bulk_bodies(store)?.into_iter().enumerate();
        let mut cmds = Vec::new();
        let mut s = raw_envelope.as_slice();
        while !s.is_empty() {
            ensure!(s.len() >= VARIANT_HTTP_HEADER_SIZE, "truncated HTTP packet");
            let wire_kind = read_u32_le(s, 0);
            let id = read_u32_le(s, 4);
            let aux = read_u32_le(s, 8);
            let ml = read_u32_le(s, 12) as usize;
            let bl = read_u32_le(s, 16) as usize;
            ensure!(
                (wire_kind & VARIANT_HTTP_COMPACT) != 0 && (4..=VARIANT_HTTP_MAX_METADATA).contains(&ml),
                "unsupported non-compact HTTP packet"
            );
            let is_bulk = (wire_kind & VARIANT_HTTP_BULK_BODY) != 0;
            let kind = wire_kind & !(VARIANT_HTTP_COMPACT | VARIANT_HTTP_BULK_BODY);
            let end = VARIANT_HTTP_HEADER_SIZE + ml + if is_bulk { 4 } else { bl };
            ensure!(end <= s.len(), "truncated HTTP packet payload");
            let meta = &s[VARIANT_HTTP_HEADER_SIZE..VARIANT_HTTP_HEADER_SIZE + ml];
            let flags = read_u32_le(meta, 0);
            let body = if is_bulk {
                let slot = read_u32_le(s, VARIANT_HTTP_HEADER_SIZE + ml) as usize;
                let (index, bytes) = bulk_bodies.next().ok_or_else(|| format_err!("missing bulk body"))?;
                ensure!(slot == index, "invalid bulk slot");
                ensure!(bytes.len() == bl, "bulk HTTP body length mismatch");
                bytes
            } else {
                s[VARIANT_HTTP_HEADER_SIZE + ml..end].to_vec()
            };
            s = &s[end..];

            match kind {
                1 => {
                    let complete = (flags & 16) != 0;
                    let meta_headers = if (flags & 4) != 0 {
                        meta[4..].to_vec()
                    } else {
                        Vec::new()
                    };
                    cmds.push(VariantCmd::ResponseHead {
                        id,
                        status: (aux as u16).clamp(200, 599),
                        complete,
                        meta_headers,
                        body,
                    });
                }
                2 => cmds.push(VariantCmd::OutboundFetch { fetch_id: id }),
                6 => {
                    let message = if (flags & 32) != 0 && meta.len() >= 8 {
                        let elen = (read_u32_le(meta, 4) as usize).min(meta.len() - 8);
                        meta[8..8 + elen].to_vec()
                    } else {
                        b"Guest error".to_vec()
                    };
                    cmds.push(VariantCmd::Fail { id, message });
                }
                7 => cmds.push(VariantCmd::BodyChunk { id, chunk: body }),
                8 => cmds.push(VariantCmd::BodyEof { id }),
                9 => {
                    let delay_ms = if (flags & 64) != 0 && meta.len() >= 12 {
                        let d = f64::from_le_bytes(meta[meta.len() - 8..].try_into().unwrap());
                        if d.is_finite() && d > 0.0 {
                            d as u64
                        } else {
                            0
                        }
                    } else {
                        0
                    };
                    cmds.push(VariantCmd::TimerStart {
                        timer_id: id,
                        delay_ms,
                    });
                }
                10 => cmds.push(VariantCmd::TimerClear { timer_id: id }),
                _ => {}
            }
        }
        Ok(cmds)
    }
}

enum ResponseAccum {
    WaitingHead,
    Streaming { cur: usize, total_bl: usize },
}

enum GeneralStep {
    Completed(usize),
    Deferred(DeferredVariantTurn),
}

enum VariantCmd {
    ResponseHead {
        id: u32,
        status: u16,
        complete: bool,
        meta_headers: Vec<u8>,
        body: Vec<u8>,
    },
    OutboundFetch {
        fetch_id: u32,
    },
    Fail {
        id: u32,
        message: Vec<u8>,
    },
    BodyChunk {
        id: u32,
        chunk: Vec<u8>,
    },
    BodyEof {
        id: u32,
    },
    TimerStart {
        timer_id: u32,
        delay_ms: u64,
    },
    TimerClear {
        timer_id: u32,
    },
}
