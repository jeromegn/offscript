//! Engine-owned pure-Rust streaming codecs. No JavaScript-visible handle IDs.
use crate::embedding::Host;
use flate2::{Compress, Compression, Crc, Decompress, FlushCompress, FlushDecompress, Status};
use std::sync::{Arc, Mutex, atomic::Ordering::Relaxed};
use wasmtime::{AnyRef, ArrayRef, ArrayRefPre, Caller, ExternRef, I31, Linker, Rooted};

const CHUNK: usize = 65536;
const MAX_CONTEXTS: usize = 256;

struct Context {
    codec: Codec,
    output: Vec<u8>,
    allocator: Option<ArrayRefPre>,
    quota: Arc<super::Quota>,
}
impl Drop for Context {
    fn drop(&mut self) {
        self.quota.live.fetch_sub(1, Relaxed);
    }
}
type Handle = Arc<Mutex<Option<Context>>>;

struct Step {
    read: usize,
    written: usize,
    more: bool,
    error: bool,
    deferred: bool,
}
impl Step {
    fn new(read: usize, written: usize, more: bool) -> Self {
        Self {
            read,
            written,
            more,
            error: false,
            deferred: false,
        }
    }
    fn bad(read: usize, written: usize) -> Self {
        Self {
            read,
            written,
            more: false,
            error: true,
            deferred: false,
        }
    }
    fn after(read: usize, written: usize) -> Self {
        Self {
            deferred: true,
            ..Self::bad(read, written)
        }
    }
}

type BrEncoder = brotli::enc::encode::BrotliEncoderStateStruct<brotli::enc::StandardAlloc>;
type BrDecoder = brotli::BrotliState<
    brotli::HeapAlloc<u8>,
    brotli::HeapAlloc<u32>,
    brotli::HeapAlloc<brotli::HuffmanCode>,
>;
struct Encode {
    raw: Compress,
    gzip: bool,
    crc: Crc,
    header: usize,
    ended: bool,
    trailer: usize,
}
struct Decode {
    raw: Decompress,
    gzip: Option<Gzip>,
    crc: Crc,
    ended: bool,
}
struct BrotliEncode(BrEncoder);
impl Drop for BrotliEncode {
    fn drop(&mut self) {
        brotli::enc::encode::BrotliEncoderDestroyInstance(&mut self.0);
    }
}
enum Codec {
    Fresh(i32, i32),
    Ended,
    Encode(Encode),
    Decode(Decode),
    BrotliEncode(Box<BrotliEncode>),
    BrotliDecode(Box<BrDecoder>, bool),
}
impl Codec {
    fn new(format: i32, mode: i32) -> Self {
        Self::Fresh(format, mode)
    }
    fn initialize(format: i32, mode: i32) -> Self {
        if format == 3 {
            if mode == 0 {
                let mut encoder = BrEncoder::new(Default::default());
                // Finite RFC7932 window; no large-window extension. Quality is
                // implementation-defined. Avoid the enormous quality-11 search.
                encoder.params.quality = 5;
                encoder.params.lgwin = 20;
                return Self::BrotliEncode(Box::new(BrotliEncode(encoder)));
            }
            return Self::BrotliDecode(
                Box::new(BrDecoder::new_strict(
                    Default::default(),
                    Default::default(),
                    Default::default(),
                )),
                false,
            );
        }
        if mode == 0 {
            Self::Encode(Encode {
                raw: Compress::new(Compression::default(), format == 0),
                gzip: format == 2,
                crc: Crc::new(),
                header: 0,
                ended: false,
                trailer: 0,
            })
        } else {
            Self::Decode(Decode {
                raw: Decompress::new(format == 0),
                gzip: (format == 2).then(Gzip::default),
                crc: Crc::new(),
                ended: false,
            })
        }
    }
    fn finished(&self) -> bool {
        match self {
            Self::Ended => true,
            Self::Decode(s) => s.ended && s.gzip.as_ref().is_none_or(|g| g.trailer_at == 8),
            Self::BrotliDecode(_, ended) => *ended,
            _ => false,
        }
    }
    fn step(&mut self, input: &[u8], output: &mut [u8], finish: bool) -> Step {
        if let Self::Fresh(format, mode) = *self {
            if input.is_empty() && !finish {
                return Step::new(0, 0, false);
            }
            *self = Self::initialize(format, mode);
        }
        match self {
            Self::Fresh(..) => unreachable!(),
            Self::Ended => {
                if input.is_empty() {
                    Step::new(0, 0, false)
                } else {
                    Step::after(0, 0)
                }
            }
            Self::Encode(s) => s.step(input, output, finish),
            Self::Decode(s) => s.step(input, output, finish),
            Self::BrotliEncode(s) => {
                use brotli::enc::encode::BrotliEncoderOperation::{
                    BROTLI_OPERATION_FINISH, BROTLI_OPERATION_PROCESS,
                };
                let mut left = input.len();
                let mut read = 0;
                let mut room = output.len();
                let mut written = 0;
                let ok = s.0.compress_stream(
                    if finish {
                        BROTLI_OPERATION_FINISH
                    } else {
                        BROTLI_OPERATION_PROCESS
                    },
                    &mut left,
                    input,
                    &mut read,
                    &mut room,
                    output,
                    &mut written,
                    &mut None,
                    &mut |_, _, _, _| {},
                );
                if !ok {
                    Step::bad(read, 0)
                } else {
                    Step::new(
                        read,
                        written,
                        s.0.has_more_output() || (finish && !s.0.is_finished()) || left > 0,
                    )
                }
            }
            Self::BrotliDecode(s, ended) => {
                if *ended {
                    return if input.is_empty() {
                        Step::new(0, 0, false)
                    } else {
                        Step::after(0, 0)
                    };
                }
                let mut left = input.len();
                let mut read = 0;
                let mut room = output.len();
                let mut written = 0;
                let mut total = 0;
                let result = brotli::BrotliDecompressStream(
                    &mut left,
                    &mut read,
                    input,
                    &mut room,
                    &mut written,
                    output,
                    &mut total,
                    s,
                );
                match result {
                    brotli::BrotliResult::ResultSuccess => {
                        *ended = true;
                        if left > 0 {
                            Step::after(read, written)
                        } else {
                            Step::new(read, written, false)
                        }
                    }
                    brotli::BrotliResult::ResultFailure => Step::bad(read, 0),
                    brotli::BrotliResult::NeedsMoreInput if finish => Step::after(read, written),
                    brotli::BrotliResult::NeedsMoreInput => Step::new(read, written, false),
                    brotli::BrotliResult::NeedsMoreOutput => Step::new(read, written, true),
                }
            }
        }
    }
}
impl Encode {
    fn step(&mut self, input: &[u8], out: &mut [u8], finish: bool) -> Step {
        let mut written = 0;
        if self.gzip && self.header < 10 {
            let header = [31, 139, 8, 0, 0, 0, 0, 0, 0, 255];
            let n = (10 - self.header).min(out.len());
            out[..n].copy_from_slice(&header[self.header..self.header + n]);
            self.header += n;
            written += n;
        }
        let mut read = 0;
        if !self.ended {
            let before_in = self.raw.total_in();
            let before_out = self.raw.total_out();
            let result = self.raw.compress(
                input,
                &mut out[written..],
                if finish {
                    FlushCompress::Finish
                } else {
                    FlushCompress::None
                },
            );
            read = (self.raw.total_in() - before_in) as usize;
            written += (self.raw.total_out() - before_out) as usize;
            if self.gzip {
                self.crc.update(&input[..read]);
            }
            match result {
                Ok(Status::StreamEnd) => self.ended = true,
                Err(_) => return Step::bad(read, 0),
                _ => (),
            }
        }
        if self.gzip && self.ended && self.trailer < 8 {
            let mut trailer = [0; 8];
            trailer[..4].copy_from_slice(&self.crc.sum().to_le_bytes());
            trailer[4..].copy_from_slice(&self.crc.amount().to_le_bytes());
            let n = (8 - self.trailer).min(out.len() - written);
            out[written..written + n].copy_from_slice(&trailer[self.trailer..self.trailer + n]);
            self.trailer += n;
            written += n;
        }
        let more = read < input.len()
            || (finish && (!self.ended || (self.gzip && self.trailer < 8)))
            || written == out.len();
        Step::new(read, written, more)
    }
}

// RFC1952 incremental framing. Variable-length header fields are checked and
// discarded as they arrive; no name, comment or extra bytes are retained.
#[derive(Default)]
struct Gzip {
    fixed: [u8; 10],
    at: usize,
    stage: u8,
    flags: u8,
    extra: u16,
    header_crc: Crc,
    crc16: u16,
    trailer: [u8; 8],
    trailer_at: usize,
}
impl Gzip {
    fn advance(&mut self) {
        self.stage += 1;
        if self.stage == 1 && self.flags & 4 == 0 {
            self.stage = 3;
        }
        if self.stage == 3 && self.flags & 8 == 0 {
            self.stage = 4;
        }
        if self.stage == 4 && self.flags & 16 == 0 {
            self.stage = 5;
        }
        if self.stage == 5 && self.flags & 2 == 0 {
            self.stage = 6;
        }
        self.at = 0;
    }
    fn header(&mut self, input: &[u8]) -> Result<usize, ()> {
        let mut used = 0;
        let mut crc_start = 0;
        while self.stage < 6 && used < input.len() {
            if self.stage == 5 {
                self.header_crc.update(&input[crc_start..used]);
                crc_start = used + 1;
            }
            let byte = input[used];
            used += 1;
            match self.stage {
                0 => {
                    if (self.at == 0 && byte != 31)
                        || (self.at == 1 && byte != 139)
                        || (self.at == 2 && byte != 8)
                        || (self.at == 3 && byte & 224 != 0)
                    {
                        return Err(());
                    }
                    self.fixed[self.at] = byte;
                    self.at += 1;
                    if self.at == 10 {
                        if self.fixed[..3] != [31, 139, 8] || self.fixed[3] & 224 != 0 {
                            return Err(());
                        }
                        self.flags = self.fixed[3];
                        self.advance();
                    }
                }
                1 => {
                    if self.at == 0 {
                        self.extra = byte as u16;
                        self.at = 1;
                    } else {
                        self.extra |= (byte as u16) << 8;
                        self.advance();
                        if self.extra == 0 {
                            self.advance();
                        }
                    }
                }
                2 => {
                    self.extra -= 1;
                    if self.extra == 0 {
                        self.advance();
                    }
                }
                3 | 4 => {
                    if byte == 0 {
                        self.advance();
                    }
                }
                5 => {
                    if self.at == 0 {
                        self.crc16 = byte as u16;
                        self.at = 1;
                    } else {
                        self.crc16 |= (byte as u16) << 8;
                        if self.crc16 != self.header_crc.sum() as u16 {
                            return Err(());
                        }
                        self.advance();
                    }
                }
                _ => unreachable!(),
            }
        }
        self.header_crc.update(&input[crc_start..used]);
        Ok(used)
    }
    fn trailer(&mut self, input: &[u8], crc: &Crc) -> Result<usize, ()> {
        let n = (8 - self.trailer_at).min(input.len());
        self.trailer[self.trailer_at..self.trailer_at + n].copy_from_slice(&input[..n]);
        self.trailer_at += n;
        if self.trailer_at == 8
            && (self.trailer[..4] != crc.sum().to_le_bytes()
                || self.trailer[4..] != crc.amount().to_le_bytes())
        {
            return Err(());
        }
        Ok(n)
    }
}
impl Decode {
    fn step(&mut self, input: &[u8], out: &mut [u8], finish: bool) -> Step {
        let mut read = 0;
        let mut written = 0;
        if let Some(gzip) = &mut self.gzip {
            if gzip.stage < 6 {
                match gzip.header(input) {
                    Ok(n) => read = n,
                    Err(()) => return Step::bad(input.len(), 0),
                }
                if gzip.stage < 6 {
                    return if finish {
                        Step::after(read, 0)
                    } else {
                        Step::new(read, 0, false)
                    };
                }
            }
        }
        if !self.ended {
            let before_in = self.raw.total_in();
            let before_out = self.raw.total_out();
            // Finish is validated here, after draining all output. miniz's
            // Finish mode can reject when the output is only temporarily full.
            let result = self
                .raw
                .decompress(&input[read..], out, FlushDecompress::None);
            read += (self.raw.total_in() - before_in) as usize;
            written = (self.raw.total_out() - before_out) as usize;
            if self.gzip.is_some() {
                self.crc.update(&out[..written]);
            }
            match result {
                Ok(Status::StreamEnd) => self.ended = true,
                Err(_) => return Step::bad(read, 0),
                _ => (),
            }
        }
        if self.ended {
            if let Some(gzip) = &mut self.gzip {
                match gzip.trailer(&input[read..], &self.crc) {
                    Ok(n) => read += n,
                    Err(()) => return Step::bad(read, 0),
                }
                if gzip.trailer_at < 8 {
                    return if finish {
                        Step::after(read, written)
                    } else {
                        Step::new(read, written, false)
                    };
                }
            }
            if read != input.len() {
                return Step::after(read, written);
            }
            return Step::new(read, written, false);
        }
        if finish && written < out.len() && read == input.len() {
            return Step::after(read, written);
        }
        Step::new(read, written, written == out.len() || read < input.len())
    }
}

fn create<T: Host>(
    mut caller: Caller<'_, T>,
    format: i32,
    mode: i32,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    caller.data_mut().runtime_charge(0)?;
    if format == -1 {
        return Ok(Some(AnyRef::from_i31(&mut caller, I31::wrapping_u32(1))));
    }
    if !(0..=3).contains(&format) || !(0..=1).contains(&mode) {
        return Ok(None);
    }
    let quota = caller
        .data_mut()
        .ferroscript_mut()
        .compression
        .get_or_insert_with(|| Arc::new(super::Quota::default()))
        .clone();
    // Context bytes are outside the Wasm heap. Do not wait for the small
    // wrapper objects alone to create sufficient collector pressure.
    let live = quota.live.load(Relaxed);
    if live >= 16 && (quota.allocations.fetch_add(1, Relaxed) & 15 == 0 || live >= MAX_CONTEXTS) {
        caller.gc(None)?;
    }
    if quota
        .live
        .fetch_update(Relaxed, Relaxed, |n| (n < MAX_CONTEXTS).then_some(n + 1))
        .is_err()
    {
        return Ok(None);
    }
    let context = Context {
        codec: Codec::new(format, mode),
        output: Vec::new(),
        allocator: None,
        quota,
    };
    let handle: Handle = Arc::new(Mutex::new(Some(context)));
    let external = ExternRef::new(&mut caller, handle)?;
    Ok(Some(AnyRef::convert_extern(&mut caller, external)?))
}

fn process<T: Host>(
    mut caller: Caller<'_, T>,
    op: i32,
    handle: Option<Rooted<AnyRef>>,
    bytes: Option<Rooted<AnyRef>>,
    offset: i32,
    length: i32,
    result: i32,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    caller.data_mut().runtime_charge(0)?;
    let Some(handle) = handle else {
        return Ok(None);
    };
    let external = ExternRef::convert_any(&mut caller, handle)?;
    let handle = external
        .data(&caller)?
        .and_then(|data| data.downcast_ref::<Handle>())
        .cloned();
    let Some(handle) = handle else {
        return Ok(None);
    };
    let mut guard = handle.lock().unwrap_or_else(|e| e.into_inner());
    if op == 2 {
        *guard = None;
        return Ok(None);
    }
    let Some(context) = guard.as_mut() else {
        return Ok(None);
    };
    let Some(array) = bytes.and_then(|a| a.as_array(&caller).ok().flatten()) else {
        return Ok(None);
    };
    if !matches!(op, 0 | 1) {
        return Ok(None);
    }
    let size = if length < 0 {
        (-1_i64 - length as i64) as usize
    } else {
        length as usize
    };
    if size > CHUNK {
        return Ok(None);
    }
    let Some(memory) = caller.get_cached_export(export_key!("memory")).and_then(|e| e.into_memory()) else {
        return Ok(None);
    };
    let start = offset as u32 as usize;
    if context.output.is_empty() && !matches!(context.codec, Codec::Ended) && (size != 0 || op == 1)
    {
        context.output.resize(CHUNK, 0);
    }
    let step = if length < 0 {
        let Some(input) = memory.data(&caller).get(start..start + size) else {
            return Ok(None);
        };
        context.codec.step(input, &mut context.output, op == 1)
    } else {
        let input = array.to_i8_vec_range(&mut caller, start as u32..(start + size) as u32)?;
        context.codec.step(&input, &mut context.output, op == 1)
    };
    let step = if step.more && step.read == 0 && step.written == 0 {
        Step::bad(0, 0)
    } else {
        step
    };
    let mut status = [0; 8];
    status[..4].copy_from_slice(&(step.read as u32).to_le_bytes());
    status[4..].copy_from_slice(
        &(if step.error {
            if step.deferred { -2_i32 } else { -1_i32 }
        } else {
            i32::from(step.more)
        })
        .to_le_bytes(),
    );
    memory.write(&mut caller, result as u32 as usize, &status)?;
    let output = if step.written == 0 {
        // Buffered input commonly produces no output. An immediate sentinel
        // avoids an empty GC allocation and allocator metadata on every chunk.
        AnyRef::from_i31(&mut caller, I31::wrapping_u32(0))
    } else {
        if context.allocator.is_none() {
            let ty = array.ty(&caller)?;
            context.allocator = Some(ArrayRefPre::new(&mut caller, ty));
        }
        ArrayRef::new_from_i8_slice(
            &mut caller,
            context.allocator.as_ref().unwrap(),
            &context.output[..step.written],
        )?
        .to_anyref()
    };
    // Close/error eagerly releases all codec workspaces; externref death is
    // still the fallback for abandoned streams. No store-side roots exist.
    if step.error || (op == 1 && !step.more) {
        *guard = None;
    } else if !step.more && context.codec.finished() {
        // After a decoder reaches its checked end, only the trailing-input
        // guard is needed. Release even a Brotli window before writer.close().
        context.codec = Codec::Ended;
        context.output = Vec::new();
    }
    Ok(Some(output))
}

pub(super) fn link<T: Host>(linker: &mut Linker<T>) -> wasmtime::Result<()> {
    linker.func_wrap("ferroscript:compression", "create", create::<T>)?;
    linker.func_wrap("ferroscript:compression", "process", process::<T>)?;
    Ok(())
}

#[cfg(test)]
pub(super) fn layout() -> (usize, usize, usize, usize) {
    (
        std::mem::size_of::<Context>(),
        std::mem::size_of::<Codec>(),
        std::mem::size_of::<Mutex<Option<Context>>>(),
        std::mem::size_of::<super::Quota>(),
    )
}

#[cfg(all(test, target_os = "linux", target_env = "gnu"))]
mod memory_measurements {
    use super::*;
    fn allocated() -> usize {
        // SAFETY: mallinfo2 reads process allocator counters and takes no
        // pointers. This ignored probe runs alone with the test's System allocator.
        let info = unsafe { libc::mallinfo2() };
        info.uordblks + info.hblkhd
    }
    fn drive(
        codec: &mut Codec,
        input: &[u8],
        out: &mut [u8],
        finish: bool,
        collect: bool,
    ) -> (Vec<u8>, usize) {
        let mut position = 0;
        let mut bytes = Vec::new();
        let mut peak = allocated();
        loop {
            let end = (position + CHUNK).min(input.len());
            let step = codec.step(&input[position..end], out, finish && end == input.len());
            assert!(!step.error);
            position += step.read;
            if collect {
                bytes.extend_from_slice(&out[..step.written]);
            }
            peak = peak.max(allocated());
            if position == input.len() && !step.more {
                break;
            }
            assert!(step.read != 0 || step.written != 0, "stalled memory probe");
        }
        (bytes, peak)
    }
    #[test]
    #[ignore = "explicit host allocation census; run alone with --test-threads=1"]
    fn live_workspaces() {
        for (format, label) in [
            (0, "deflate"),
            (1, "deflate-raw"),
            (2, "gzip"),
            (3, "brotli"),
            (3, "brotli-window24"),
        ] {
            for kind in ["text", "random"] {
                let size = if label == "brotli-window24" {
                    17 << 20
                } else {
                    1 << 20
                };
                let mut input = vec![0; size];
                let mut random = 0x12345678u32;
                for (i, byte) in input.iter_mut().enumerate() {
                    random ^= random << 13;
                    random ^= random >> 17;
                    random ^= random << 5;
                    *byte = if kind == "text" {
                        b"Memory profile: server request data.\n"[i % 36]
                    } else {
                        random as u8
                    };
                }
                let encoded = {
                    let mut codec = Codec::initialize(format, 0);
                    if label == "brotli-window24" {
                        if let Codec::BrotliEncode(encoder) = &mut codec {
                            encoder.0.params.lgwin = 24;
                        }
                    }
                    drive(&mut codec, &input, &mut vec![0; CHUNK], true, true).0
                };
                for mode in [0, 1] {
                    // The engine encoder always uses window20; window24 is
                    // solely an external-input test of the decoder's maximum.
                    if label == "brotli-window24" && mode == 0 {
                        continue;
                    }
                    for count in [1, 8] {
                        let quota = Arc::new(super::super::Quota::default());
                        quota.live.store(count, Relaxed);
                        let mut active = Vec::with_capacity(count);
                        let baseline = allocated();
                        let mut peak = baseline;
                        for _ in 0..count {
                            let mut context = Context {
                                codec: Codec::new(format, mode),
                                output: vec![0; CHUNK],
                                allocator: None,
                                quota: quota.clone(),
                            };
                            let data = if mode == 0 {
                                &input[..]
                            } else {
                                &encoded[..encoded.len() - 1]
                            };
                            peak = peak.max(
                                drive(&mut context.codec, data, &mut context.output, false, false)
                                    .1,
                            );
                            assert!(!context.codec.finished());
                            active.push(context);
                        }
                        let live = allocated();
                        eprintln!(
                            "HOST_MEMORY {{\"format\":\"{label}\",\"kind\":\"{kind}\",\"mode\":{mode},\"streams\":{count},\"live_dynamic_bytes\":{},\"peak_dynamic_bytes_at_call_boundaries\":{}}}",
                            live.saturating_sub(baseline),
                            peak.saturating_sub(baseline)
                        );
                        drop(active);
                        assert_eq!(quota.live.load(Relaxed), 0);
                    }
                }
            }
        }
    }
}
