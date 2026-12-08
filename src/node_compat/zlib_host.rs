//! `node:zlib` host codecs: the `offscript:node` `zlib_*` imports.
//!
//! Pure-Rust gzip/zlib/raw-deflate (`flate2`, miniz backend) and Brotli
//! (`brotli`) behind the `web-compression` Cargo feature. Without it every
//! codec import reports `ERR_UNAVAILABLE` and `zlib_crc32` uses a table.
//!
//! Imports (all charge `Host::runtime_charge` before reading guest bytes or
//! allocating output):
//! - `zlib_oneshot(kind, level, window_bits, max_out, storage, offset, len)`:
//!   the whole input with `Z_FINISH`; an `ArrayBufferBytes` array or
//!   `i31(-code)`.
//! - `zlib_create(kind, level, window_bits, max_out)`: a streaming context
//!   (an externref) or `i31(-code)`.
//! - `zlib_push(handle, flush, storage, offset, len)`: the bytes produced
//!   (possibly empty) or `i31(-code)`. An error, or a completed `Z_FINISH`,
//!   releases the context.
//! - `zlib_close(handle)`: releases the context now rather than at collection.
//! - `zlib_crc32(init, storage, offset, len)`: IEEE CRC-32 continuing `init`.
//! - `zlib_bind(bytes)`: records the runtime's `ArrayBufferBytes` type, so
//!   output can be allocated before any GC-array input has been seen (inputs
//!   in `LinearBytes` carry no array type).
//!
//! `storage` is an `ArrayBufferBytes` GC array or a `LinearBytes` record (as
//! for `write_std`), or null for no input. Each failure stores a message for
//! `NodeState::set_last_error`.
//!
//! Output is bounded: `max_out <= 0` means `DEFAULT_MAX_OUTPUT`, and no
//! request exceeds `HARD_MAX_OUTPUT`. A stream's limit applies to each
//! `zlib_push` (Node.js streams have no total limit). Output grows in at most 64 KiB codec steps into a buffer whose
//! capacity never exceeds the remaining limit plus one byte, so a
//! decompression bomb fails before it allocates past the limit.
use crate::embedding::Host;
use wasmtime::{AnyRef, ArrayRef, AsContextMut, Caller, I31, Linker, Rooted};

/// Live streaming contexts per Store.
#[cfg_attr(not(feature = "web-compression"), allow(dead_code))]
pub(crate) const MAX_ZLIB_CONTEXTS: usize = 256;
/// Output limit when the caller passes `max_out <= 0`.
#[cfg_attr(not(feature = "web-compression"), allow(dead_code))]
const DEFAULT_MAX_OUTPUT: usize = 64 << 20;
/// Output limit ceiling, whatever the caller requests.
#[cfg_attr(not(feature = "web-compression"), allow(dead_code))]
const HARD_MAX_OUTPUT: usize = 256 << 20;
/// Guest bytes read per step, and the largest output step.
const CHUNK: usize = 64 << 10;

// Error codes; the imports return `i31(-code)`.
/// Corrupt input (`Z_DATA_ERROR`).
#[cfg_attr(not(feature = "web-compression"), allow(dead_code))]
pub(crate) const ERR_DATA: i32 = 1;
/// The output limit was reached (`ERR_BUFFER_TOO_LARGE`).
#[cfg_attr(not(feature = "web-compression"), allow(dead_code))]
pub(crate) const ERR_LIMIT: i32 = 2;
/// The input ended inside a stream (`Z_BUF_ERROR`, "unexpected end of file").
#[cfg_attr(not(feature = "web-compression"), allow(dead_code))]
pub(crate) const ERR_TRUNCATED: i32 = 3;
/// Unknown kind, level or flush value.
#[cfg_attr(not(feature = "web-compression"), allow(dead_code))]
pub(crate) const ERR_ARGUMENT: i32 = 4;
/// `MAX_ZLIB_CONTEXTS` streams are live.
#[cfg_attr(not(feature = "web-compression"), allow(dead_code))]
pub(crate) const ERR_QUOTA: i32 = 5;
/// The handle is closed, finished or not a zlib context.
#[cfg_attr(not(feature = "web-compression"), allow(dead_code))]
pub(crate) const ERR_CLOSED: i32 = 6;
/// Built without the `web-compression` feature.
#[cfg_attr(feature = "web-compression", allow(dead_code))]
pub(crate) const ERR_UNAVAILABLE: i32 = 7;
/// A zlib stream needs a preset dictionary (`Z_NEED_DICT`).
#[cfg_attr(not(feature = "web-compression"), allow(dead_code))]
pub(crate) const ERR_NEED_DICT: i32 = 8;
/// Corrupt Brotli input.
#[cfg_attr(not(feature = "web-compression"), allow(dead_code))]
pub(crate) const ERR_BROTLI: i32 = 9;

#[cfg(feature = "web-compression")]
pub(crate) use enabled::ZlibState;
#[cfg(not(feature = "web-compression"))]
pub(crate) use disabled::ZlibState;

/// Record `message` as the Store's last Node.js error.
fn store_error<T: Host>(caller: &mut Caller<'_, T>, message: &str) {
    caller.data_mut().offscript_mut().node_state_mut().set_last_error(message.to_owned());
}

/// `i31(-code)`, after recording `message`.
fn fail<T: Host>(
    caller: &mut Caller<'_, T>,
    code: i32,
    message: &str,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    store_error(caller, message);
    Ok(Some(AnyRef::from_i31(&mut *caller, I31::wrapping_i32(-code))))
}

/// A validated input range.
enum Input {
    Empty,
    /// `ArrayBufferBytes`, `from..end`.
    Gc(Rooted<ArrayRef>, u32, u32),
    /// Runtime memory, absolute `start..end`.
    Linear(wasmtime::Memory, usize, usize),
}
impl Input {
    fn len(&self) -> usize {
        match self {
            Self::Empty => 0,
            Self::Gc(_, from, end) => (end - from) as usize,
            Self::Linear(_, start, end) => end - start,
        }
    }
    #[cfg_attr(not(feature = "web-compression"), allow(dead_code))]
    fn array(&self) -> Option<&Rooted<ArrayRef>> {
        match self {
            Self::Gc(array, ..) => Some(array),
            _ => None,
        }
    }
}

/// `length` bytes of `storage` from `offset` (an `ArrayBufferBytes` array or
/// a `LinearBytes` record). A malformed range is a runtime bug: it traps.
fn input<T: Host>(
    caller: &mut Caller<'_, T>,
    storage: Option<Rooted<AnyRef>>,
    offset: i32,
    length: i32,
) -> wasmtime::Result<Input> {
    wasmtime::ensure!(offset >= 0 && length >= 0, "node:zlib input range");
    let Some(storage) = storage else {
        wasmtime::ensure!(length == 0, "node:zlib input range");
        return Ok(Input::Empty);
    };
    let (from, count) = (offset as u32, length as u32);
    let end = from.checked_add(count).ok_or_else(|| wasmtime::format_err!("node:zlib input range"))?;
    if let Some(array) = storage.as_array(&*caller)? {
        wasmtime::ensure!(end <= array.len(&*caller)?, "node:zlib input range");
        return Ok(Input::Gc(array, from, end));
    }
    if count == 0 {
        return Ok(Input::Empty);
    }
    // LinearBytes { address, length, sentinel }: bytes in runtime memory.
    let record = storage
        .unwrap_struct(&*caller)
        .map_err(|_| wasmtime::format_err!("node:zlib input storage"))?;
    let address = record.field(&mut *caller, 0)?.unwrap_i32() as u32 as usize;
    wasmtime::ensure!(
        end <= record.field(&mut *caller, 1)?.unwrap_i32() as u32,
        "node:zlib linear range"
    );
    let memory = caller
        .get_cached_export(export_key!("memory"))
        .and_then(wasmtime::Extern::into_memory)
        .ok_or_else(|| wasmtime::format_err!("missing runtime memory"))?;
    let start = address
        .checked_add(from as usize)
        .ok_or_else(|| wasmtime::format_err!("node:zlib linear range"))?;
    let end = start
        .checked_add(count as usize)
        .ok_or_else(|| wasmtime::format_err!("node:zlib linear range"))?;
    Ok(Input::Linear(memory, start, end))
}

/// Feed `input` to `update` in `CHUNK` pieces, charging each before it is read.
fn read_chunks<T: Host>(
    caller: &mut Caller<'_, T>,
    input: &Input,
    mut update: impl FnMut(&[u8]),
) -> wasmtime::Result<()> {
    match input {
        Input::Empty => Ok(()),
        Input::Gc(array, from, end) => {
            let mut at = *from;
            while at < *end {
                let next = (*end).min(at.saturating_add(CHUNK as u32));
                caller.data_mut().runtime_charge((next - at) as usize)?;
                array.with_i8_range(&mut *caller, at..next, &mut update)?;
                at = next;
            }
            Ok(())
        }
        Input::Linear(memory, start, end) => {
            let (data, host) = memory.data_and_store_mut(caller.as_context_mut());
            let data = data
                .get(*start..*end)
                .ok_or_else(|| wasmtime::format_err!("node:zlib linear range"))?;
            for piece in data.chunks(CHUNK) {
                host.runtime_charge(piece.len())?;
                update(piece);
            }
            Ok(())
        }
    }
}

/// IEEE CRC-32 of a range, continuing `init` (Node.js `zlib.crc32`).
fn crc32<T: Host>(
    mut caller: Caller<'_, T>,
    init: i32,
    storage: Option<Rooted<AnyRef>>,
    offset: i32,
    length: i32,
) -> wasmtime::Result<i32> {
    caller.data_mut().runtime_charge(0)?;
    let input = input(&mut caller, storage, offset, length)?;
    #[cfg(feature = "web-compression")]
    {
        let mut crc = flate2::Crc::new();
        read_chunks(&mut caller, &input, |bytes| crc.update(bytes))?;
        let sum = if init == 0 {
            crc.sum()
        } else {
            crc32_combine(init as u32, crc.sum(), input.len() as u64)
        };
        Ok(sum as i32)
    }
    #[cfg(not(feature = "web-compression"))]
    {
        let _ = input.len();
        let mut crc = !(init as u32);
        read_chunks(&mut caller, &input, |bytes| {
            for &byte in bytes {
                crc = CRC_TABLE[((crc ^ byte as u32) & 0xff) as usize] ^ (crc >> 8);
            }
        })?;
        Ok(!crc as i32)
    }
}

const CRC_POLY: u32 = 0xedb8_8320;

/// Byte-at-a-time table; only the build without `flate2` needs it.
#[cfg(not(feature = "web-compression"))]
const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { CRC_POLY ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
};

/// `a(x) * b(x) mod p(x)`, reflected (zlib's `multmodp`). `a` is nonzero.
#[cfg_attr(not(feature = "web-compression"), allow(dead_code))]
const fn multmodp(a: u32, mut b: u32) -> u32 {
    let mut m = 1u32 << 31;
    let mut p = 0;
    loop {
        if a & m != 0 {
            p ^= b;
            if a & (m - 1) == 0 {
                break;
            }
        }
        m >>= 1;
        b = if b & 1 != 0 { (b >> 1) ^ CRC_POLY } else { b >> 1 };
    }
    p
}

/// `x^(2^k) mod p(x)`.
#[cfg_attr(not(feature = "web-compression"), allow(dead_code))]
const X2N: [u32; 32] = {
    let mut table = [0u32; 32];
    let mut p = 1u32 << 30; // x^1
    table[0] = p;
    let mut n = 1;
    while n < 32 {
        p = multmodp(p, p);
        table[n] = p;
        n += 1;
    }
    table
};

/// The CRC-32 of `A || B` from `crc(A)`, `crc(B)` and `len(B)`.
#[cfg_attr(not(feature = "web-compression"), allow(dead_code))]
fn crc32_combine(first: u32, second: u32, mut length: u64) -> u32 {
    // x^(8 * length) mod p(x): bytes to bits is k = 3.
    let mut power = 1u32 << 31;
    let mut k = 3;
    while length != 0 {
        if length & 1 != 0 {
            power = multmodp(X2N[k & 31], power);
        }
        length >>= 1;
        k += 1;
    }
    multmodp(power, first) ^ second
}

/// Link the zlib imports under `offscript:node`.
pub(crate) fn link<T: Host>(linker: &mut Linker<T>) -> wasmtime::Result<()> {
    #[cfg(feature = "web-compression")]
    use enabled::{bind, close, create, oneshot, push};
    #[cfg(not(feature = "web-compression"))]
    use disabled::{bind, close, create, oneshot, push};
    linker.func_wrap("offscript:node", "zlib_oneshot", oneshot::<T>)?;
    linker.func_wrap("offscript:node", "zlib_create", create::<T>)?;
    linker.func_wrap("offscript:node", "zlib_push", push::<T>)?;
    linker.func_wrap("offscript:node", "zlib_close", close::<T>)?;
    linker.func_wrap("offscript:node", "zlib_crc32", crc32::<T>)?;
    linker.func_wrap("offscript:node", "zlib_bind", bind::<T>)?;
    Ok(())
}

#[cfg(not(feature = "web-compression"))]
mod disabled {
    use super::*;

    /// Per-Store zlib state (`NodeState::zlib`); empty without codecs.
    #[derive(Default)]
    pub(crate) struct ZlibState;

    const MESSAGE: &str = "node:zlib codecs are unavailable (built without the web-compression feature)";

    pub(super) fn oneshot<T: Host>(
        mut caller: Caller<'_, T>,
        _kind: i32,
        _level: i32,
        _window_bits: i32,
        _max_out: i64,
        _storage: Option<Rooted<AnyRef>>,
        _offset: i32,
        _length: i32,
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        caller.data_mut().runtime_charge(0)?;
        fail(&mut caller, ERR_UNAVAILABLE, MESSAGE)
    }
    pub(super) fn create<T: Host>(
        mut caller: Caller<'_, T>,
        _kind: i32,
        _level: i32,
        _window_bits: i32,
        _max_out: i64,
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        caller.data_mut().runtime_charge(0)?;
        fail(&mut caller, ERR_UNAVAILABLE, MESSAGE)
    }
    pub(super) fn push<T: Host>(
        mut caller: Caller<'_, T>,
        _handle: Option<Rooted<AnyRef>>,
        _flush: i32,
        _storage: Option<Rooted<AnyRef>>,
        _offset: i32,
        _length: i32,
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        caller.data_mut().runtime_charge(0)?;
        fail(&mut caller, ERR_UNAVAILABLE, MESSAGE)
    }
    pub(super) fn close<T: Host>(
        mut caller: Caller<'_, T>,
        _handle: Option<Rooted<AnyRef>>,
    ) -> wasmtime::Result<()> {
        caller.data_mut().runtime_charge(0)
    }
    pub(super) fn bind<T: Host>(
        mut caller: Caller<'_, T>,
        _bytes: Option<Rooted<AnyRef>>,
    ) -> wasmtime::Result<()> {
        caller.data_mut().runtime_charge(0)
    }
}

#[cfg(feature = "web-compression")]
mod enabled {
    use super::codec::{Codec, Failure, Flush, Progress};
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use std::sync::{Arc, Mutex};
    use wasmtime::{ArrayRefPre, ExternRef};

    /// Per-Store zlib state (`NodeState::zlib`).
    #[derive(Default)]
    pub(crate) struct ZlibState {
        /// Live contexts; each context decrements it when dropped.
        live: Arc<AtomicUsize>,
        /// Contexts created, to pace collections while many are live.
        created: usize,
        /// The runtime's `ArrayBufferBytes` allocator.
        bytes: Option<ArrayRefPre>,
    }

    struct Context {
        codec: Codec,
        /// Output limit of each push.
        limit: usize,
        live: Arc<AtomicUsize>,
    }
    impl Drop for Context {
        fn drop(&mut self) {
            self.live.fetch_sub(1, Relaxed);
        }
    }
    type Handle = Arc<Mutex<Option<Context>>>;

    /// Smallest useful free output space; below it the buffer grows.
    const MIN_SPARE: usize = 64;
    /// Steps without progress before a codec is declared stuck.
    const MAX_STALLS: u32 = 4;

    fn limit(max_out: i64) -> usize {
        if max_out <= 0 {
            DEFAULT_MAX_OUTPUT
        } else {
            (max_out as u64).min(HARD_MAX_OUTPUT as u64) as usize
        }
    }

    enum Stop {
        Fail(Failure),
        Trap(wasmtime::Error),
    }
    impl From<wasmtime::Error> for Stop {
        fn from(error: wasmtime::Error) -> Self {
            Self::Trap(error)
        }
    }
    impl From<Failure> for Stop {
        fn from(failure: Failure) -> Self {
            Self::Fail(failure)
        }
    }

    /// Where a codec's input comes from: charging and stepping over a range.
    trait Feed {
        fn charge(&mut self, bytes: usize) -> wasmtime::Result<()>;
        fn step(
            &mut self,
            range: std::ops::Range<usize>,
            codec: &mut Codec,
            flush: Flush,
            out: &mut Vec<u8>,
        ) -> Result<Progress, Stop>;
    }
    struct GcFeed<'a, 'b, T: 'static> {
        caller: &'a mut Caller<'b, T>,
        /// The array and its first byte; ranges are relative.
        array: Option<(Rooted<ArrayRef>, u32)>,
    }
    impl<T: Host> Feed for GcFeed<'_, '_, T> {
        fn charge(&mut self, bytes: usize) -> wasmtime::Result<()> {
            self.caller.data_mut().runtime_charge(bytes)
        }
        fn step(
            &mut self,
            range: std::ops::Range<usize>,
            codec: &mut Codec,
            flush: Flush,
            out: &mut Vec<u8>,
        ) -> Result<Progress, Stop> {
            match &self.array {
                Some((array, base)) if !range.is_empty() => {
                    let range = base + range.start as u32..base + range.end as u32;
                    Ok(array.with_i8_range(&mut *self.caller, range, |bytes| codec.step(bytes, flush, out))??)
                }
                _ => Ok(codec.step(&[], flush, out)?),
            }
        }
    }
    struct LinearFeed<'a, T> {
        data: &'a [u8],
        host: &'a mut T,
    }
    impl<T: Host> Feed for LinearFeed<'_, T> {
        fn charge(&mut self, bytes: usize) -> wasmtime::Result<()> {
            self.host.runtime_charge(bytes)
        }
        fn step(
            &mut self,
            range: std::ops::Range<usize>,
            codec: &mut Codec,
            flush: Flush,
            out: &mut Vec<u8>,
        ) -> Result<Progress, Stop> {
            Ok(codec.step(&self.data[range], flush, out)?)
        }
    }

    /// Ensure useful free space in `out` without its capacity passing
    /// `limit + 1` (one byte past the limit proves the overflow). The first
    /// allocation is sized from `hint`; later ones double.
    fn reserve(
        feed: &mut impl Feed,
        out: &mut Vec<u8>,
        limit: usize,
        hint: usize,
    ) -> Result<(), Stop> {
        if out.len() > limit {
            return Err(Failure::limit().into());
        }
        let capacity = out.capacity();
        let ceiling = limit + 1;
        if capacity - out.len() >= MIN_SPARE || capacity >= ceiling {
            return Ok(());
        }
        let target = if capacity == 0 {
            hint.clamp(256, CHUNK)
        } else {
            capacity.saturating_mul(2)
        };
        let target = target.max(out.len() + MIN_SPARE).min(ceiling);
        if target > capacity {
            feed.charge(target - capacity)?;
            out.reserve_exact(target - out.len());
        }
        Ok(())
    }

    /// Run `codec` over `length` input bytes with `flush`, appending to `out`.
    fn pump(
        feed: &mut impl Feed,
        codec: &mut Codec,
        length: usize,
        flush: Flush,
        out: &mut Vec<u8>,
        limit: usize,
        hint: usize,
    ) -> Result<(), Stop> {
        let mut at = 0;
        let mut charged = 0;
        let mut stalls = 0;
        loop {
            reserve(feed, out, limit, hint)?;
            let next = length.min(at + CHUNK);
            let last = next == length;
            if next > charged {
                feed.charge(next - charged)?;
                charged = next;
            }
            let before = out.len();
            let progress = feed.step(at..next, codec, if last { flush } else { Flush::None }, out)?;
            at += progress.read;
            if out.len() > limit {
                return Err(Failure::limit().into());
            }
            if progress.done && at == next {
                if last {
                    break;
                }
                stalls = 0;
                continue;
            }
            if progress.read == 0 && out.len() == before {
                stalls += 1;
                if stalls > MAX_STALLS {
                    return Err(Failure::data(ERR_DATA, "compression stream stalled").into());
                }
            } else {
                stalls = 0;
            }
        }
        if flush == Flush::Finish && !codec.complete() {
            return Err(Failure::truncated().into());
        }
        Ok(())
    }

    /// Run `codec` over a guest input range.
    fn drive<T: Host>(
        caller: &mut Caller<'_, T>,
        codec: &mut Codec,
        input: &Input,
        flush: Flush,
        out: &mut Vec<u8>,
        limit: usize,
        hint: usize,
    ) -> Result<(), Stop> {
        let length = input.len();
        match input {
            Input::Linear(memory, start, end) => {
                let (data, host) = memory.data_and_store_mut(caller.as_context_mut());
                let data = data
                    .get(*start..*end)
                    .ok_or_else(|| wasmtime::format_err!("node:zlib linear range"))?;
                pump(&mut LinearFeed { data, host }, codec, length, flush, out, limit, hint)
            }
            Input::Gc(array, from, _) => {
                let mut feed = GcFeed { caller, array: Some((*array, *from)) };
                pump(&mut feed, codec, length, flush, out, limit, hint)
            }
            Input::Empty => {
                let mut feed = GcFeed { caller, array: None };
                pump(&mut feed, codec, 0, flush, out, limit, hint)
            }
        }
    }

    /// First output allocation for `length` input bytes.
    fn hint(codec: &Codec, length: usize) -> usize {
        if codec.compresses() {
            length / 2 + MIN_SPARE
        } else {
            length.saturating_mul(4)
        }
    }

    /// `bytes` as a new `ArrayBufferBytes` array.
    fn bytes<T: Host>(
        caller: &mut Caller<'_, T>,
        bytes: &[u8],
        array: Option<&Rooted<ArrayRef>>,
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        caller.data_mut().runtime_charge(bytes.len())?;
        let mut allocator = caller.data_mut().offscript_mut().node_state_mut().zlib.bytes.take();
        if allocator.is_none() {
            let ty = match array {
                Some(array) => Some(array.ty(&*caller)?),
                // No GC-array input yet (LinearBytes or none) and no
                // zlib_bind: StringBytes is the same canonical
                // `(array (mut i8))` type as ArrayBufferBytes.
                None => caller
                    .get_cached_export(export_key!("func/fs_string_from_ascii_bytes"))
                    .and_then(wasmtime::Extern::into_func)
                    .and_then(|make| make.ty(&*caller).param(0)?.as_ref()?.heap_type().as_concrete_array().cloned()),
            };
            if let Some(ty) = ty {
                allocator = Some(ArrayRefPre::new(&mut *caller, ty));
            }
        }
        let allocator = allocator.ok_or_else(|| {
            wasmtime::format_err!("node:zlib has no ArrayBufferBytes type (call zlib_bind first)")
        })?;
        let result = ArrayRef::new_from_i8_slice(&mut *caller, &allocator, bytes);
        caller.data_mut().offscript_mut().node_state_mut().zlib.bytes = Some(allocator);
        Ok(Some(result?.to_anyref()))
    }

    pub(super) fn bind<T: Host>(
        mut caller: Caller<'_, T>,
        bytes: Option<Rooted<AnyRef>>,
    ) -> wasmtime::Result<()> {
        caller.data_mut().runtime_charge(0)?;
        if caller.data_mut().offscript_mut().node_state_mut().zlib.bytes.is_some() {
            return Ok(());
        }
        let Some(array) = bytes.and_then(|bytes| bytes.as_array(&caller).ok().flatten()) else {
            return Ok(());
        };
        let ty = array.ty(&caller)?;
        let allocator = ArrayRefPre::new(&mut caller, ty);
        caller.data_mut().offscript_mut().node_state_mut().zlib.bytes = Some(allocator);
        Ok(())
    }

    pub(super) fn oneshot<T: Host>(
        mut caller: Caller<'_, T>,
        kind: i32,
        level: i32,
        window_bits: i32,
        max_out: i64,
        storage: Option<Rooted<AnyRef>>,
        offset: i32,
        length: i32,
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        caller.data_mut().runtime_charge(0)?;
        let input = input(&mut caller, storage, offset, length)?;
        let mut codec = match Codec::new(kind, level, window_bits) {
            Ok(codec) => codec,
            Err(failure) => return fail(&mut caller, failure.code, failure.message),
        };
        codec.size_hint(input.len());
        let mut out = Vec::new();
        let hint = hint(&codec, input.len());
        match drive(&mut caller, &mut codec, &input, Flush::Finish, &mut out, limit(max_out), hint) {
            Ok(()) => {}
            Err(Stop::Fail(failure)) => return fail(&mut caller, failure.code, failure.message),
            Err(Stop::Trap(error)) => return Err(error),
        }
        // Release the codec's workspaces before the output copy.
        drop(codec);
        bytes(&mut caller, &out, input.array())
    }

    pub(super) fn create<T: Host>(
        mut caller: Caller<'_, T>,
        kind: i32,
        level: i32,
        window_bits: i32,
        max_out: i64,
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        caller.data_mut().runtime_charge(0)?;
        if let Err(failure) = Codec::check(kind, level, window_bits) {
            return fail(&mut caller, failure.code, failure.message);
        }
        let state = &mut caller.data_mut().offscript_mut().node_state_mut().zlib;
        state.created = state.created.wrapping_add(1);
        let (live, created) = (state.live.clone(), state.created);
        // Codec workspaces live outside the GC heap; their small wrappers
        // alone create little collector pressure, so collect while many live.
        let count = live.load(Relaxed);
        if count >= 16 && (created & 15 == 0 || count >= MAX_ZLIB_CONTEXTS) {
            caller.gc(None)?;
        }
        if live
            .try_update(Relaxed, Relaxed, |n| (n < MAX_ZLIB_CONTEXTS).then_some(n + 1))
            .is_err()
        {
            return fail(&mut caller, ERR_QUOTA, "too many live zlib streams");
        }
        let codec = match Codec::new(kind, level, window_bits) {
            Ok(codec) => codec,
            Err(failure) => {
                live.fetch_sub(1, Relaxed);
                return fail(&mut caller, failure.code, failure.message);
            }
        };
        let context = Context { codec, limit: limit(max_out), live };
        let handle: Handle = Arc::new(Mutex::new(Some(context)));
        let external = ExternRef::new(&mut caller, handle)?;
        Ok(Some(AnyRef::convert_extern(&mut caller, external)?))
    }

    fn handle<T: Host>(
        caller: &mut Caller<'_, T>,
        handle: Option<Rooted<AnyRef>>,
    ) -> wasmtime::Result<Option<Handle>> {
        let Some(handle) = handle else { return Ok(None) };
        if handle.is_i31(&*caller)? {
            return Ok(None);
        }
        let external = ExternRef::convert_any(&mut *caller, handle)?;
        Ok(external
            .data(&*caller)?
            .and_then(|data| data.downcast_ref::<Handle>())
            .cloned())
    }

    pub(super) fn push<T: Host>(
        mut caller: Caller<'_, T>,
        handle: Option<Rooted<AnyRef>>,
        flush: i32,
        storage: Option<Rooted<AnyRef>>,
        offset: i32,
        length: i32,
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        caller.data_mut().runtime_charge(0)?;
        let Some(handle) = self::handle(&mut caller, handle)? else {
            return fail(&mut caller, ERR_CLOSED, "zlib binding closed");
        };
        let Some(flush) = Flush::from_i32(flush) else {
            return fail(&mut caller, ERR_ARGUMENT, "invalid flush value");
        };
        let input = input(&mut caller, storage, offset, length)?;
        let mut guard = handle.lock().unwrap_or_else(|error| error.into_inner());
        let Some(context) = guard.as_mut() else {
            drop(guard);
            return fail(&mut caller, ERR_CLOSED, "zlib binding closed");
        };
        let hint = hint(&context.codec, input.len());
        let mut out = Vec::new();
        match drive(&mut caller, &mut context.codec, &input, flush, &mut out, context.limit, hint) {
            Ok(()) => {
                if flush == Flush::Finish {
                    // The stream is complete: release its workspaces and slot.
                    *guard = None;
                }
            }
            Err(Stop::Fail(failure)) => {
                *guard = None;
                drop(guard);
                return fail(&mut caller, failure.code, failure.message);
            }
            Err(Stop::Trap(error)) => return Err(error),
        }
        drop(guard);
        bytes(&mut caller, &out, input.array())
    }

    pub(super) fn close<T: Host>(
        mut caller: Caller<'_, T>,
        handle: Option<Rooted<AnyRef>>,
    ) -> wasmtime::Result<()> {
        caller.data_mut().runtime_charge(0)?;
        if let Some(handle) = self::handle(&mut caller, handle)? {
            // Drop outside the lock: codec teardown frees large workspaces.
            let context = handle.lock().unwrap_or_else(|error| error.into_inner()).take();
            drop(context);
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn layout() -> (usize, usize) {
        (std::mem::size_of::<Context>(), std::mem::size_of::<Codec>())
    }
}

// BEGIN CODEC (pure Rust; no wasmtime types)
#[cfg(feature = "web-compression")]
mod codec {
    use super::{
        CHUNK, ERR_ARGUMENT, ERR_BROTLI, ERR_CLOSED, ERR_DATA, ERR_LIMIT, ERR_NEED_DICT,
        ERR_TRUNCATED,
    };
    use flate2::{Compress, Compression, Crc, Decompress, FlushCompress, FlushDecompress, Status};

    /// A codec failure reported to the guest.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Failure {
        pub(crate) code: i32,
        pub(crate) message: &'static str,
    }
    impl Failure {
        pub(crate) const fn data(code: i32, message: &'static str) -> Self {
            Self { code, message }
        }
        pub(crate) const fn limit() -> Self {
            Self::data(ERR_LIMIT, "output limit exceeded")
        }
        pub(crate) const fn truncated() -> Self {
            Self::data(ERR_TRUNCATED, "unexpected end of file")
        }
        const fn header() -> Self {
            Self::data(ERR_DATA, "incorrect header check")
        }
        const fn closed() -> Self {
            Self::data(ERR_CLOSED, "write after end")
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Flush {
        None,
        Sync,
        Full,
        Finish,
    }
    impl Flush {
        /// zlib flush values; `Z_PARTIAL_FLUSH` and `Z_BLOCK` act as sync.
        pub(crate) fn from_i32(value: i32) -> Option<Self> {
            Some(match value {
                0 => Self::None,
                1 | 2 | 5 => Self::Sync,
                3 => Self::Full,
                4 => Self::Finish,
                _ => return None,
            })
        }
    }

    /// One step: `read` input bytes were consumed; `done` when the input is
    /// consumed and the flush is complete (otherwise output space ran out).
    #[derive(Debug, Clone, Copy)]
    pub(crate) struct Progress {
        pub(crate) read: usize,
        pub(crate) done: bool,
    }

    const GZIP: i32 = 0;
    const GUNZIP: i32 = 1;
    const DEFLATE: i32 = 2;
    const INFLATE: i32 = 3;
    const DEFLATE_RAW: i32 = 4;
    const INFLATE_RAW: i32 = 5;
    const UNZIP: i32 = 6;
    const BROTLI_ENCODE: i32 = 7;
    const BROTLI_DECODE: i32 = 8;
    const ZSTD_ENCODE: i32 = 9;
    const ZSTD_DECODE: i32 = 10;

    const BROTLI_DEFAULT_QUALITY: i32 = 5;
    const BROTLI_DEFAULT_WINDOW: i32 = 22;
    const ZSTD_DEFAULT_LEVEL: i32 = 3;
    const ZSTD_MIN_LEVEL: i32 = -131_072;
    const ZSTD_MAX_LEVEL: i32 = 22;
    const ZSTD_MAX_WINDOW_LOG: u32 = 27;

    type BrEncoder = brotli::enc::encode::BrotliEncoderStateStruct<brotli::enc::StandardAlloc>;
    type BrDecoder = brotli::BrotliState<
        brotli::HeapAlloc<u8>,
        brotli::HeapAlloc<u32>,
        brotli::HeapAlloc<brotli::HuffmanCode>,
    >;

    pub(crate) enum Codec {
        Deflate(Box<Deflate>),
        Inflate(Box<Inflate>),
        BrotliEncode(Box<BrotliEncode>),
        BrotliDecode(Box<BrotliDecode>),
        ZstdEncode(Box<ZstdEncode>),
        ZstdDecode(Box<ZstdDecode>),
    }

    impl Codec {
        /// Validate arguments without allocating workspaces.
        pub(crate) fn check(kind: i32, level: i32, window_bits: i32) -> Result<(), Failure> {
            let invalid = Failure::data(ERR_ARGUMENT, "invalid zlib parameters");
            match kind {
                GZIP | DEFLATE | DEFLATE_RAW if !(-1..=9).contains(&level) => Err(invalid),
                GZIP..=UNZIP if !(window_bits == -1 || window_bits == 0 || (8..=15).contains(&window_bits)) => {
                    Err(invalid)
                }
                ZSTD_ENCODE if !(ZSTD_MIN_LEVEL..=ZSTD_MAX_LEVEL).contains(&level) => Err(invalid),
                ZSTD_ENCODE | ZSTD_DECODE
                    if !(window_bits <= 0 || (10..=(ZSTD_MAX_WINDOW_LOG as i32)).contains(&window_bits)) =>
                {
                    Err(invalid)
                }
                GZIP..=ZSTD_DECODE => Ok(()),
                _ => Err(invalid),
            }
        }

        pub(crate) fn new(kind: i32, level: i32, window_bits: i32) -> Result<Self, Failure> {
            Self::check(kind, level, window_bits)?;
            Ok(match kind {
                GZIP | DEFLATE | DEFLATE_RAW => {
                    let level = if level < 0 { 6 } else { level as u32 };
                    // Deflate with a 32 KiB window; windowBits only selects
                    // the framing (miniz has no smaller windows).
                    Self::Deflate(Box::new(Deflate {
                        raw: Compress::new(Compression::new(level), kind == DEFLATE),
                        gzip: kind == GZIP,
                        // RFC1952 XFL as zlib writes it.
                        xfl: if level == 9 { 2 } else if level < 2 { 4 } else { 0 },
                        started: false,
                        crc: Crc::new(),
                        finished: false,
                    }))
                }
                GUNZIP | INFLATE | INFLATE_RAW | UNZIP => Self::Inflate(Box::new(Inflate {
                    raw: Decompress::new(kind == INFLATE),
                    wrap: match kind {
                        GUNZIP => Wrap::Gzip,
                        INFLATE => Wrap::Zlib,
                        INFLATE_RAW => Wrap::Raw,
                        _ => Wrap::Detect,
                    },
                    phase: match kind {
                        GUNZIP => Phase::Header,
                        UNZIP => Phase::Detect,
                        _ => Phase::Body,
                    },
                    header: GzipHeader::default(),
                    crc: Crc::new(),
                    trailer: [0; 8],
                    trailer_at: 0,
                    cmf: 0,
                })),
                BROTLI_ENCODE => {
                    let mut state = BrEncoder::new(Default::default());
                    state.params.quality = if level < 0 { BROTLI_DEFAULT_QUALITY } else { level.min(11) };
                    state.params.lgwin =
                        if window_bits <= 0 { BROTLI_DEFAULT_WINDOW } else { window_bits.clamp(10, 24) };
                    Self::BrotliEncode(Box::new(BrotliEncode { state, finished: false }))
                }
                BROTLI_DECODE => Self::BrotliDecode(Box::new(BrotliDecode {
                    state: BrDecoder::new_strict(Default::default(), Default::default(), Default::default()),
                    ended: false,
                })),
                ZSTD_ENCODE => {
                    let effective_level = if level == 0 { ZSTD_DEFAULT_LEVEL } else { level };
                    let mut encoder = zstd::stream::raw::Encoder::new(effective_level)
                        .map_err(|_| Failure::data(ERR_ARGUMENT, "zstd encoder initialization failed"))?;
                    if window_bits > 0 {
                        encoder
                            .set_parameter(zstd::stream::raw::CParameter::WindowLog(window_bits as u32))
                            .map_err(|_| Failure::data(ERR_ARGUMENT, "invalid zstd windowLog"))?;
                    }
                    Self::ZstdEncode(Box::new(ZstdEncode { encoder, finished: false }))
                }
                _ => {
                    let mut decoder = zstd::stream::raw::Decoder::new()
                        .map_err(|_| Failure::data(ERR_ARGUMENT, "zstd decoder initialization failed"))?;
                    let max_log = if window_bits > 0 { window_bits as u32 } else { ZSTD_MAX_WINDOW_LOG };
                    decoder
                        .set_parameter(zstd::stream::raw::DParameter::WindowLogMax(max_log))
                        .map_err(|_| Failure::data(ERR_ARGUMENT, "invalid zstd windowLogMax"))?;
                    Self::ZstdDecode(Box::new(ZstdDecode { decoder, started: false, at_boundary: false }))
                }
            })
        }

        /// Whether this codec compresses (sizes the first output buffer).
        pub(crate) fn compresses(&self) -> bool {
            matches!(self, Self::Deflate(_) | Self::BrotliEncode(_) | Self::ZstdEncode(_))
        }

        /// The whole input is `length` bytes (one-shot use): a Brotli encoder
        /// shrinks its window to fit, as `BrotliEncoderCompress` does, and a
        /// Zstd encoder pledges its source size in the frame header.
        pub(crate) fn size_hint(&mut self, length: usize) {
            match self {
                Self::BrotliEncode(encoder) => {
                    let params = &mut encoder.state.params;
                    params.size_hint = length;
                    let mut lgwin = 10;
                    while lgwin < params.lgwin && (1usize << lgwin) - 16 < length {
                        lgwin += 1;
                    }
                    params.lgwin = lgwin;
                }
                Self::ZstdEncode(encoder) => {
                    let _ = encoder.encoder.set_pledged_src_size(Some(length as u64));
                }
                _ => {}
            }
        }

        /// The stream reached a valid end (checked after `Z_FINISH`).
        pub(crate) fn complete(&self) -> bool {
            match self {
                Self::Deflate(s) => s.finished,
                Self::Inflate(s) => matches!(s.phase, Phase::Between | Phase::Done),
                Self::BrotliEncode(s) => s.finished,
                Self::BrotliDecode(s) => s.ended,
                Self::ZstdEncode(s) => s.finished,
                Self::ZstdDecode(s) => s.at_boundary,
            }
        }

        /// Consume input and produce output into `out`'s spare capacity. The
        /// codec never grows `out` beyond a gzip header or trailer.
        pub(crate) fn step(&mut self, input: &[u8], flush: Flush, out: &mut Vec<u8>) -> Result<Progress, Failure> {
            match self {
                Self::Deflate(s) => s.step(input, flush, out),
                Self::Inflate(s) => s.step(input, out),
                Self::BrotliEncode(s) => s.step(input, flush, out),
                Self::BrotliDecode(s) => s.step(input, out),
                Self::ZstdEncode(s) => s.step(input, flush, out),
                Self::ZstdDecode(s) => s.step(input, out),
            }
        }
    }

    pub(crate) struct Deflate {
        raw: Compress,
        gzip: bool,
        xfl: u8,
        started: bool,
        crc: Crc,
        finished: bool,
    }
    impl Deflate {
        fn step(&mut self, input: &[u8], flush: Flush, out: &mut Vec<u8>) -> Result<Progress, Failure> {
            if self.finished {
                return if input.is_empty() { Ok(Progress { read: 0, done: true }) } else { Err(Failure::closed()) };
            }
            if self.gzip && !self.started {
                // mtime 0, OS 3 (Unix), as Node.js writes it.
                out.extend_from_slice(&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, self.xfl, 3]);
            }
            self.started = true;
            let mode = match flush {
                Flush::None => FlushCompress::None,
                Flush::Sync => FlushCompress::Sync,
                Flush::Full => FlushCompress::Full,
                Flush::Finish => FlushCompress::Finish,
            };
            let before = self.raw.total_in();
            let status = self
                .raw
                .compress_vec(input, out, mode)
                .map_err(|_| Failure::data(ERR_DATA, "compression failed"))?;
            let read = (self.raw.total_in() - before) as usize;
            if self.gzip {
                self.crc.update(&input[..read]);
            }
            if status == Status::StreamEnd {
                self.finished = true;
                if self.gzip {
                    out.extend_from_slice(&self.crc.sum().to_le_bytes());
                    out.extend_from_slice(&self.crc.amount().to_le_bytes());
                }
                return Ok(Progress { read, done: read == input.len() });
            }
            let full = out.len() == out.capacity();
            Ok(Progress { read, done: read == input.len() && !full && flush != Flush::Finish })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Wrap {
        Detect,
        Zlib,
        Raw,
        Gzip,
    }
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Phase {
        /// `unzip` before its first byte.
        Detect,
        /// A gzip member header.
        Header,
        Body,
        /// A gzip member's CRC32 and ISIZE.
        Trailer,
        /// After a gzip member: another member, or ignored trailing bytes.
        Between,
        /// Trailing bytes after the stream are ignored (as Node.js does).
        Done,
    }

    pub(crate) struct Inflate {
        raw: Decompress,
        wrap: Wrap,
        phase: Phase,
        header: GzipHeader,
        crc: Crc,
        trailer: [u8; 8],
        trailer_at: usize,
        /// The zlib header's first byte, once seen.
        cmf: u8,
    }
    impl Inflate {
        /// Validate the 2-byte zlib header as its bytes arrive, so its errors
        /// match zlib's; miniz reports only a generic failure.
        fn check_zlib_header(&mut self, rest: &[u8]) -> Result<(), Failure> {
            let position = self.raw.total_in() as usize;
            for (index, &byte) in rest.iter().take(2usize.saturating_sub(position)).enumerate() {
                if position + index == 0 {
                    self.cmf = byte;
                    if byte & 0x0f != 8 || byte >> 4 > 7 {
                        return Err(Failure::header());
                    }
                } else {
                    if ((self.cmf as u16) << 8 | byte as u16) % 31 != 0 {
                        return Err(Failure::header());
                    }
                    if byte & 0x20 != 0 {
                        return Err(Failure::data(ERR_NEED_DICT, "Missing dictionary"));
                    }
                }
            }
            Ok(())
        }

        fn step(&mut self, input: &[u8], out: &mut Vec<u8>) -> Result<Progress, Failure> {
            let mut read = 0;
            loop {
                let rest = &input[read..];
                match self.phase {
                    Phase::Detect => {
                        let Some(&first) = rest.first() else { break };
                        // Node.js decides on the first byte; a lone 0x1f that
                        // is not gzip fails the gzip header check.
                        if first == 0x1f {
                            self.wrap = Wrap::Gzip;
                            self.phase = Phase::Header;
                        } else {
                            self.wrap = Wrap::Zlib;
                            self.raw.reset(true);
                            self.phase = Phase::Body;
                        }
                    }
                    Phase::Header => {
                        read += self.header.feed(rest)?;
                        if !self.header.done() {
                            break;
                        }
                        self.phase = Phase::Body;
                    }
                    Phase::Body => {
                        if self.wrap == Wrap::Zlib {
                            self.check_zlib_header(rest)?;
                        }
                        let before = self.raw.total_in();
                        let start = out.len();
                        let status = self.raw.decompress_vec(rest, out, FlushDecompress::None);
                        read += (self.raw.total_in() - before) as usize;
                        if self.wrap == Wrap::Gzip {
                            self.crc.update(&out[start..]);
                        }
                        match status {
                            Err(error) if error.needs_dictionary().is_some() => {
                                return Err(Failure::data(ERR_NEED_DICT, "Missing dictionary"));
                            }
                            Err(_) => return Err(Failure::data(ERR_DATA, "invalid compressed data")),
                            Ok(Status::StreamEnd) => {
                                self.phase = if self.wrap == Wrap::Gzip { Phase::Trailer } else { Phase::Done };
                            }
                            Ok(_) => {
                                let full = out.len() == out.capacity();
                                return Ok(Progress { read, done: read == input.len() && !full });
                            }
                        }
                    }
                    Phase::Trailer => {
                        let n = (8 - self.trailer_at).min(rest.len());
                        self.trailer[self.trailer_at..self.trailer_at + n].copy_from_slice(&rest[..n]);
                        self.trailer_at += n;
                        read += n;
                        if self.trailer_at < 8 {
                            break;
                        }
                        if self.trailer[..4] != self.crc.sum().to_le_bytes() {
                            return Err(Failure::data(ERR_DATA, "incorrect data check"));
                        }
                        if self.trailer[4..] != self.crc.amount().to_le_bytes() {
                            return Err(Failure::data(ERR_DATA, "incorrect length check"));
                        }
                        self.phase = Phase::Between;
                    }
                    Phase::Between => {
                        let Some(&first) = rest.first() else { break };
                        if first == 0x1f {
                            // Another member (multi-member gzip).
                            self.raw.reset(false);
                            self.crc = Crc::new();
                            self.header = GzipHeader::default();
                            self.trailer_at = 0;
                            self.phase = Phase::Header;
                        } else {
                            self.phase = Phase::Done;
                        }
                    }
                    Phase::Done => {
                        read = input.len();
                        break;
                    }
                }
            }
            Ok(Progress { read, done: true })
        }
    }

    // RFC1952 member header, parsed incrementally; optional fields are
    // checked and discarded as they arrive.
    const FIXED: u8 = 0;
    const XLEN: u8 = 1;
    const EXTRA: u8 = 2;
    const NAME: u8 = 3;
    const COMMENT: u8 = 4;
    const HCRC: u8 = 5;
    const HEADER_DONE: u8 = 6;

    #[derive(Default)]
    struct GzipHeader {
        stage: u8,
        at: u16,
        flags: u8,
        xlen: u16,
        crc: Crc,
        hcrc: u16,
    }
    impl GzipHeader {
        fn done(&self) -> bool {
            self.stage == HEADER_DONE
        }
        fn advance(&mut self) {
            self.at = 0;
            loop {
                self.stage += 1;
                let present = match self.stage {
                    XLEN => self.flags & 4 != 0,
                    EXTRA => self.flags & 4 != 0 && self.xlen != 0,
                    NAME => self.flags & 8 != 0,
                    COMMENT => self.flags & 16 != 0,
                    HCRC => self.flags & 2 != 0,
                    _ => true,
                };
                if present {
                    break;
                }
            }
        }
        fn feed(&mut self, input: &[u8]) -> Result<usize, Failure> {
            let mut i = 0;
            // Bytes before the header CRC are hashed in bulk.
            let mut hashed = 0;
            while self.stage < HEADER_DONE && i < input.len() {
                match self.stage {
                    FIXED => {
                        let byte = input[i];
                        let ok = match self.at {
                            0 => byte == 0x1f,
                            1 => byte == 0x8b,
                            2 => byte == 8,
                            3 => byte & 0xe0 == 0,
                            _ => true,
                        };
                        if !ok {
                            return Err(Failure::header());
                        }
                        if self.at == 3 {
                            self.flags = byte;
                        }
                        i += 1;
                        self.at += 1;
                        if self.at == 10 {
                            self.advance();
                        }
                    }
                    XLEN => {
                        let byte = input[i] as u16;
                        i += 1;
                        if self.at == 0 {
                            self.xlen = byte;
                            self.at = 1;
                        } else {
                            self.xlen |= byte << 8;
                            self.advance();
                        }
                    }
                    EXTRA => {
                        let n = ((self.xlen - self.at) as usize).min(input.len() - i);
                        i += n;
                        self.at += n as u16;
                        if self.at == self.xlen {
                            self.advance();
                        }
                    }
                    NAME | COMMENT => match input[i..].iter().position(|&byte| byte == 0) {
                        Some(end) => {
                            i += end + 1;
                            self.advance();
                        }
                        None => i = input.len(),
                    },
                    _ => {
                        if hashed != usize::MAX {
                            self.crc.update(&input[hashed..i]);
                            hashed = usize::MAX;
                        }
                        let byte = input[i] as u16;
                        i += 1;
                        if self.at == 0 {
                            self.hcrc = byte;
                            self.at = 1;
                        } else {
                            self.hcrc |= byte << 8;
                            if self.hcrc != self.crc.sum() as u16 {
                                return Err(Failure::data(ERR_DATA, "header crc mismatch"));
                            }
                            self.advance();
                        }
                    }
                }
            }
            if hashed != usize::MAX {
                self.crc.update(&input[hashed..i]);
            }
            Ok(i)
        }
    }

    pub(crate) struct BrotliEncode {
        state: BrEncoder,
        finished: bool,
    }
    impl Drop for BrotliEncode {
        fn drop(&mut self) {
            brotli::enc::encode::BrotliEncoderDestroyInstance(&mut self.state);
        }
    }

    /// Zero-filled free space of `out` (at most `CHUNK`) for a codec that
    /// writes slices; returns its start. Truncate afterwards.
    fn open_spare(out: &mut Vec<u8>) -> usize {
        let start = out.len();
        let room = (out.capacity() - start).min(CHUNK);
        out.resize(start + room, 0);
        start
    }

    impl BrotliEncode {
        fn step(&mut self, input: &[u8], flush: Flush, out: &mut Vec<u8>) -> Result<Progress, Failure> {
            use brotli::enc::encode::BrotliEncoderOperation::{
                BROTLI_OPERATION_FINISH, BROTLI_OPERATION_FLUSH, BROTLI_OPERATION_PROCESS,
            };
            if self.finished {
                return if input.is_empty() { Ok(Progress { read: 0, done: true }) } else { Err(Failure::closed()) };
            }
            let operation = match flush {
                Flush::None => BROTLI_OPERATION_PROCESS,
                Flush::Sync | Flush::Full => BROTLI_OPERATION_FLUSH,
                Flush::Finish => BROTLI_OPERATION_FINISH,
            };
            let start = open_spare(out);
            let mut available_in = input.len();
            let mut read = 0;
            let mut available_out = out.len() - start;
            let mut written = 0;
            let ok = self.state.compress_stream(
                operation,
                &mut available_in,
                input,
                &mut read,
                &mut available_out,
                &mut out[start..],
                &mut written,
                &mut None,
                &mut |_, _, _, _| {},
            );
            out.truncate(start + written);
            if !ok {
                return Err(Failure::data(ERR_DATA, "compression failed"));
            }
            if flush == Flush::Finish && self.state.is_finished() {
                self.finished = true;
            }
            let done = read == input.len()
                && !self.state.has_more_output()
                && (flush != Flush::Finish || self.finished);
            Ok(Progress { read, done })
        }
    }

    pub(crate) struct BrotliDecode {
        state: BrDecoder,
        ended: bool,
    }
    impl BrotliDecode {
        fn step(&mut self, input: &[u8], out: &mut Vec<u8>) -> Result<Progress, Failure> {
            if self.ended {
                // Bytes after the stream are ignored, as Node.js does.
                return Ok(Progress { read: input.len(), done: true });
            }
            let start = open_spare(out);
            let mut available_in = input.len();
            let mut read = 0;
            let mut available_out = out.len() - start;
            let mut written = 0;
            let mut total = 0;
            let result = brotli::BrotliDecompressStream(
                &mut available_in,
                &mut read,
                input,
                &mut available_out,
                &mut written,
                &mut out[start..],
                &mut total,
                &mut self.state,
            );
            out.truncate(start + written);
            match result {
                brotli::BrotliResult::ResultSuccess => {
                    self.ended = true;
                    Ok(Progress { read: input.len(), done: true })
                }
                brotli::BrotliResult::ResultFailure => Err(Failure::data(ERR_BROTLI, "Decompression failed")),
                brotli::BrotliResult::NeedsMoreInput => Ok(Progress { read, done: read == input.len() }),
                brotli::BrotliResult::NeedsMoreOutput => Ok(Progress { read, done: false }),
            }
        }
    }

    pub(crate) struct ZstdEncode {
        encoder: zstd::stream::raw::Encoder<'static>,
        finished: bool,
    }
    impl ZstdEncode {
        fn step(&mut self, input: &[u8], flush: Flush, out: &mut Vec<u8>) -> Result<Progress, Failure> {
            use zstd::stream::raw::{InBuffer, Operation, OutBuffer};
            if self.finished {
                return if input.is_empty() { Ok(Progress { read: 0, done: true }) } else { Err(Failure::closed()) };
            }
            let start = open_spare(out);
            let mut in_buf = InBuffer::around(input);
            let mut out_buf = OutBuffer::around(&mut out[start..]);
            if !input.is_empty() {
                self.encoder
                    .run(&mut in_buf, &mut out_buf)
                    .map_err(|_| Failure::data(ERR_DATA, "zstd compression failed"))?;
            }
            let read = in_buf.pos();
            let done = if read == input.len() {
                match flush {
                    Flush::None => true,
                    Flush::Sync | Flush::Full => {
                        let rem = self
                            .encoder
                            .flush(&mut out_buf)
                            .map_err(|_| Failure::data(ERR_DATA, "zstd flush failed"))?;
                        rem == 0
                    }
                    Flush::Finish => {
                        let rem = self
                            .encoder
                            .finish(&mut out_buf, true)
                            .map_err(|_| Failure::data(ERR_DATA, "zstd finish failed"))?;
                        if rem == 0 {
                            self.finished = true;
                        }
                        self.finished
                    }
                }
            } else {
                false
            };
            let written = out_buf.pos();
            out.truncate(start + written);
            Ok(Progress { read, done })
        }
    }

    pub(crate) struct ZstdDecode {
        decoder: zstd::stream::raw::Decoder<'static>,
        started: bool,
        at_boundary: bool,
    }
    impl ZstdDecode {
        fn map_decode_error(err: &std::io::Error) -> Failure {
            let msg = err.to_string();
            let static_msg = if msg.contains("Unknown frame descriptor") {
                "Unknown frame descriptor"
            } else if msg.contains("checksum") {
                "Restored data doesn't match checksum"
            } else if msg.contains("Window size") || msg.contains("window") {
                "Frame requires too much memory for decoding"
            } else {
                "zstd decompression failed"
            };
            Failure::data(ERR_DATA, static_msg)
        }

        fn step(&mut self, input: &[u8], out: &mut Vec<u8>) -> Result<Progress, Failure> {
            use zstd::stream::raw::{InBuffer, Operation, OutBuffer};
            if input.is_empty() && (!self.started || self.at_boundary) {
                return Ok(Progress { read: 0, done: true });
            }
            let start = open_spare(out);
            let cap = out.len() - start;
            let mut in_buf = InBuffer::around(input);
            let mut out_buf = OutBuffer::around(&mut out[start..]);
            let rem = self.decoder.run(&mut in_buf, &mut out_buf).map_err(|e| Self::map_decode_error(&e))?;
            let read = in_buf.pos();
            let written = out_buf.pos();
            out.truncate(start + written);
            if read > 0 || written > 0 {
                self.started = true;
            }
            self.at_boundary = self.started && rem == 0;
            let full = written == cap;
            let done = read == input.len() && (rem == 0 || !full);
            Ok(Progress { read, done })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Drive like the host: growing output, `CHUNK` input windows.
        fn run(codec: &mut Codec, input: &[u8], flush: Flush, limit: usize) -> Result<Vec<u8>, Failure> {
            let mut out = Vec::new();
            let mut at = 0;
            let mut stalls = 0;
            loop {
                if out.len() > limit {
                    return Err(Failure::limit());
                }
                if out.capacity() - out.len() < 64 && out.capacity() < limit + 1 {
                    let target = (out.capacity() * 2).max(out.len() + 64).max(256).min(limit + 1);
                    out.reserve_exact(target - out.len());
                }
                let next = input.len().min(at + CHUNK);
                let last = next == input.len();
                let before = out.len();
                let p = codec.step(&input[at..next], if last { flush } else { Flush::None }, &mut out)?;
                at += p.read;
                if out.len() > limit {
                    return Err(Failure::limit());
                }
                if p.done && at == next {
                    if last {
                        break;
                    }
                    continue;
                }
                if p.read == 0 && out.len() == before {
                    stalls += 1;
                    assert!(stalls < 5, "stalled");
                } else {
                    stalls = 0;
                }
            }
            if flush == Flush::Finish && !codec.complete() {
                return Err(Failure::truncated());
            }
            Ok(out)
        }
        fn oneshot(kind: i32, input: &[u8]) -> Result<Vec<u8>, Failure> {
            let level = if kind == ZSTD_ENCODE { ZSTD_DEFAULT_LEVEL } else { -1 };
            let mut codec = Codec::new(kind, level, -1)?;
            codec.size_hint(input.len());
            run(&mut codec, input, Flush::Finish, 64 << 20)
        }
        fn sample(size: usize) -> Vec<u8> {
            let mut x = 0x1234_5678u32;
            (0..size)
                .map(|i| {
                    x ^= x << 13;
                    x ^= x >> 17;
                    x ^= x << 5;
                    if i % 3 == 0 { x as u8 } else { b"node zlib sample text "[i % 22] }
                })
                .collect()
        }

        #[test]
        fn roundtrips() {
            for size in [0, 1, 100, 70_000, 300_000] {
                let data = sample(size);
                for (enc, dec) in [
                    (GZIP, GUNZIP),
                    (DEFLATE, INFLATE),
                    (DEFLATE_RAW, INFLATE_RAW),
                    (BROTLI_ENCODE, BROTLI_DECODE),
                    (ZSTD_ENCODE, ZSTD_DECODE),
                    (GZIP, UNZIP),
                    (DEFLATE, UNZIP),
                ] {
                    let packed = oneshot(enc, &data).unwrap();
                    assert_eq!(oneshot(dec, &packed).unwrap(), data, "{enc}->{dec} size {size}");
                    // One byte at a time, then finish.
                    let mut codec = Codec::new(dec, -1, -1).unwrap();
                    let mut got = Vec::new();
                    for byte in &packed {
                        got.extend(run(&mut codec, std::slice::from_ref(byte), Flush::None, usize::MAX - 1).unwrap());
                    }
                    got.extend(run(&mut codec, &[], Flush::Finish, usize::MAX - 1).unwrap());
                    assert_eq!(got, data, "bytewise {enc}->{dec} size {size}");
                    // Truncation is an error.
                    if !packed.is_empty() {
                        let cut = &packed[..packed.len() - 1];
                        assert_eq!(oneshot(dec, cut).unwrap_err().code, ERR_TRUNCATED, "{enc}->{dec} truncated");
                    }
                }
            }
        }

        #[test]
        fn gzip_framing() {
            let one = oneshot(GZIP, b"hello world").unwrap();
            assert_eq!(&one[..10], &[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3]);
            let mut two = one.clone();
            two.extend_from_slice(&one);
            assert_eq!(oneshot(GUNZIP, &two).unwrap(), b"hello worldhello world");
            let mut garbage = one.clone();
            garbage.extend_from_slice(b"garbage");
            assert_eq!(oneshot(GUNZIP, &garbage).unwrap(), b"hello world");
            let mut bad = one.clone();
            bad.extend_from_slice(&[0x1f, 0]);
            assert_eq!(oneshot(GUNZIP, &bad).unwrap_err().message, "incorrect header check");
            let mut crc = one.clone();
            let n = crc.len();
            crc[n - 8] ^= 1;
            assert_eq!(oneshot(GUNZIP, &crc).unwrap_err().message, "incorrect data check");
            assert_eq!(oneshot(GUNZIP, b"abcdefghijklmn").unwrap_err().message, "incorrect header check");
            assert_eq!(oneshot(INFLATE, b"abc").unwrap_err().message, "incorrect header check");
            assert_eq!(oneshot(INFLATE, &[]).unwrap_err().code, ERR_TRUNCATED);
            assert_eq!(oneshot(UNZIP, &[]).unwrap_err().code, ERR_TRUNCATED);
            assert_eq!(oneshot(BROTLI_DECODE, &[]).unwrap_err().code, ERR_TRUNCATED);
            assert_eq!(oneshot(BROTLI_DECODE, &[0xff; 6]).unwrap_err().code, ERR_BROTLI);
            // FHCRC, FEXTRA, FNAME, FCOMMENT (gzip -N style header).
            let body = oneshot(DEFLATE_RAW, b"abc").unwrap();
            let mut header = vec![0x1f, 0x8b, 8, 2 | 4 | 8 | 16, 0, 0, 0, 0, 0, 3, 3, 0, b'x', b'y', b'z', b'n', 0, b'c', 0];
            let mut hc = Crc::new();
            hc.update(&header);
            header.extend_from_slice(&(hc.sum() as u16).to_le_bytes());
            header.extend_from_slice(&body);
            let mut c = Crc::new();
            c.update(b"abc");
            header.extend_from_slice(&c.sum().to_le_bytes());
            header.extend_from_slice(&3u32.to_le_bytes());
            assert_eq!(oneshot(GUNZIP, &header).unwrap(), b"abc");
            let mut codec = Codec::new(GUNZIP, -1, -1).unwrap();
            let mut got = Vec::new();
            for byte in &header {
                got.extend(run(&mut codec, std::slice::from_ref(byte), Flush::None, 1 << 20).unwrap());
            }
            got.extend(run(&mut codec, &[], Flush::Finish, 1 << 20).unwrap());
            assert_eq!(got, b"abc");
        }

        #[test]
        fn limits_and_flushes() {
            let zeros = vec![0u8; 8 << 20];
            for (enc, dec) in [(GZIP, GUNZIP), (BROTLI_ENCODE, BROTLI_DECODE), (ZSTD_ENCODE, ZSTD_DECODE)] {
                let bomb = oneshot(enc, &zeros).unwrap();
                let mut codec = Codec::new(dec, -1, -1).unwrap();
                assert_eq!(run(&mut codec, &bomb, Flush::Finish, 1 << 20).unwrap_err().code, ERR_LIMIT);
                let mut codec = Codec::new(dec, -1, -1).unwrap();
                assert_eq!(run(&mut codec, &bomb, Flush::Finish, 8 << 20).unwrap().len(), 8 << 20);
            }
            // Sync flush makes everything so far decodable.
            for (enc, dec) in [
                (DEFLATE, INFLATE),
                (GZIP, GUNZIP),
                (BROTLI_ENCODE, BROTLI_DECODE),
                (ZSTD_ENCODE, ZSTD_DECODE),
            ] {
                let level = if enc == ZSTD_ENCODE { ZSTD_DEFAULT_LEVEL } else { -1 };
                let mut encoder = Codec::new(enc, level, -1).unwrap();
                let first = run(&mut encoder, b"partial ", Flush::Sync, 1 << 20).unwrap();
                let mut decoder = Codec::new(dec, -1, -1).unwrap();
                assert_eq!(run(&mut decoder, &first, Flush::Sync, 1 << 20).unwrap(), b"partial ");
                let rest = run(&mut encoder, b"rest", Flush::Finish, 1 << 20).unwrap();
                assert_eq!(run(&mut decoder, &rest, Flush::Finish, 1 << 20).unwrap(), b"rest");
                assert!(encoder.complete() && decoder.complete());
                assert_eq!(encoder.step(b"x", Flush::None, &mut Vec::with_capacity(64)).unwrap_err().code, ERR_CLOSED);
            }
            // Zstd multi-frame, empty input, and invalid data.
            let frame = oneshot(ZSTD_ENCODE, b"hello world").unwrap();
            let mut two_frames = frame.clone();
            two_frames.extend_from_slice(&frame);
            assert_eq!(oneshot(ZSTD_DECODE, &two_frames).unwrap(), b"hello worldhello world");
            assert_eq!(oneshot(ZSTD_DECODE, &[]).unwrap_err().code, ERR_TRUNCATED);
            assert_eq!(oneshot(ZSTD_DECODE, b"not a zstd frame").unwrap_err().code, ERR_DATA);
            assert!(Codec::new(42, -1, -1).is_err());
            assert!(Codec::new(GZIP, 10, -1).is_err());
            assert!(Codec::new(ZSTD_ENCODE, 23, -1).is_err());
        }

        #[test]
        fn crc_combine() {
            let mut a = Crc::new();
            a.update(b"hello ");
            let mut b = Crc::new();
            b.update(b"world");
            let mut ab = Crc::new();
            ab.update(b"hello world");
            assert_eq!(super::super::crc32_combine(a.sum(), b.sum(), 5), ab.sum());
            assert_eq!(ab.sum(), 222957957);
        }
    }
}
// END CODEC

#[cfg(all(test, feature = "web-compression"))]
#[test]
fn context_layout() {
    let (context, codec) = enabled::layout();
    assert!(context <= 64 && codec <= 16, "context {context}, codec {codec}");
}
