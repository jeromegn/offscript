//! Ring-0 `#![no_std]` `deflate` / `deflate-raw` / `gzip` codecs for
//! `CompressionStream` / `DecompressionStream`.
//!
//! A step-for-step port of the host VMM's `CompressionCodec`
//! (`crates/unikernel-vmm/src/host_capabilities.rs`, itself mirroring
//! `src/web_compression_host.rs`) over the same `miniz_oxide` streaming API
//! that the host's `flate2` `rust_backend` drives, so compressed bytes, status
//! codes, and chunk boundaries are identical to the `HC_HOST_CALL` path.
//! CRC-32 runs on `PCLMULQDQ` folding (table tail / fallback).
//!
//! State is allocated lazily on the first non-empty step and freed as soon as
//! the stream ends or fails, so an idle or finished stream holds no codec
//! memory. Callers bound the number of live codecs per store
//! ([`MAX_GUEST_CODECS`]); `brotli` and streams past the cap use the host.

use alloc::boxed::Box;
use miniz_oxide::deflate::core::CompressorOxide;
use miniz_oxide::deflate::stream::deflate;
use miniz_oxide::inflate::stream::{InflateState, inflate};
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};

use crate::hw_crypto::crc32;

/// Live in-guest codecs per store. A compressor holds ~230 KiB of LZ/hash
/// state and a decompressor ~43 KiB (window + tables), so the cap bounds
/// codec memory to ~1 MiB per store; further streams use `HC_HOST_CALL`.
pub const MAX_GUEST_CODECS: usize = 4;

/// Output chunk per step (matches the host's `COMP_CHUNK`).
pub const CHUNK: usize = 65536;

/// `flate2::Compression::default()`.
const LEVEL: u8 = 6;

#[derive(Default, Clone, Copy)]
struct Crc {
    sum: u32,
    amount: u32,
}

impl Crc {
    #[inline]
    fn update(&mut self, data: &[u8]) {
        self.sum = crc32(self.sum, data);
        self.amount = self.amount.wrapping_add(data.len() as u32);
    }
}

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

/// `Ok(true)` = stream end, `Ok(false)` = progress / buffer error, `Err` = data error.
#[inline]
fn classify(status: Result<MZStatus, MZError>) -> Result<bool, ()> {
    match status {
        Ok(MZStatus::StreamEnd) => Ok(true),
        Ok(MZStatus::Ok) | Err(MZError::Buf) => Ok(false),
        _ => Err(()),
    }
}

struct Encode {
    raw: Box<CompressorOxide>,
    gzip: bool,
    crc: Crc,
    header: usize,
    ended: bool,
    trailer: usize,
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
            let flush = if finish {
                MZFlush::Finish
            } else {
                MZFlush::None
            };
            let res = deflate(&mut self.raw, input, &mut out[written..], flush);
            read = res.bytes_consumed;
            written += res.bytes_written;
            if self.gzip {
                self.crc.update(&input[..read]);
            }
            match classify(res.status) {
                Ok(true) => self.ended = true,
                Err(()) => return Step::bad(read, 0),
                Ok(false) => (),
            }
        }
        if self.gzip && self.ended && self.trailer < 8 {
            let mut trailer = [0u8; 8];
            trailer[..4].copy_from_slice(&self.crc.sum.to_le_bytes());
            trailer[4..].copy_from_slice(&self.crc.amount.to_le_bytes());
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
                        self.flags = self.fixed[3];
                        self.advance();
                    }
                }
                1 => {
                    if self.at == 0 {
                        self.extra = u16::from(byte);
                        self.at = 1;
                    } else {
                        self.extra |= u16::from(byte) << 8;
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
                        self.crc16 = u16::from(byte);
                        self.at = 1;
                    } else {
                        self.crc16 |= u16::from(byte) << 8;
                        if self.crc16 != self.header_crc.sum as u16 {
                            return Err(());
                        }
                        self.advance();
                    }
                }
                _ => return Err(()),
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
            && (self.trailer[..4] != crc.sum.to_le_bytes()
                || self.trailer[4..] != crc.amount.to_le_bytes())
        {
            return Err(());
        }
        Ok(n)
    }
}

struct Decode {
    raw: Box<InflateState>,
    gzip: Option<Gzip>,
    crc: Crc,
    ended: bool,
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
            let res = inflate(&mut self.raw, &input[read..], out, MZFlush::None);
            read += res.bytes_consumed;
            written = res.bytes_written;
            if self.gzip.is_some() {
                self.crc.update(&out[..written]);
            }
            match classify(res.status) {
                Ok(true) => self.ended = true,
                Err(()) => return Step::bad(read, 0),
                Ok(false) => (),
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

/// One `deflate` (`0`), `deflate-raw` (`1`) or `gzip` (`2`) stream.
pub struct GuestCodec(State);

enum State {
    Fresh(u8, bool),
    Ended,
    Encode(Encode),
    Decode(Decode),
}

impl GuestCodec {
    /// `format` in `0..=2`, `decompress` = `mode == 1`. Allocates nothing
    /// until the first non-empty step.
    pub fn new(format: u8, decompress: bool) -> Self {
        Self(State::Fresh(format, decompress))
    }

    /// One `HOST_OP_COMPRESS_STEP` equivalent: returns `(status, read, written,
    /// over)` with the host's status codes (`0` done, `1` more, `-1` error,
    /// `-2` deferred error); `over` means the stream is finished or failed and
    /// the caller drops it.
    pub fn step(
        &mut self,
        input: &[u8],
        output: &mut [u8],
        finish: bool,
    ) -> (i32, usize, usize, bool) {
        let step = self.0.step(input, output, finish);
        let step = if step.more && step.read == 0 && step.written == 0 {
            Step::bad(0, 0)
        } else {
            step
        };
        let status = if step.error {
            if step.deferred { -2 } else { -1 }
        } else {
            i32::from(step.more)
        };
        let over = step.error || (finish && !step.more);
        if !over && !step.more && self.0.finished() {
            // Release codec memory as soon as the stream has ended.
            self.0 = State::Ended;
        }
        (status, step.read, step.written, over)
    }
}

impl State {
    fn initialize(format: u8, decompress: bool) -> Self {
        let data_format = if format == 0 {
            DataFormat::Zlib
        } else {
            DataFormat::Raw
        };
        if decompress {
            Self::Decode(Decode {
                raw: InflateState::new_boxed(data_format),
                gzip: (format == 2).then(Gzip::default),
                crc: Crc::default(),
                ended: false,
            })
        } else {
            let mut raw: Box<CompressorOxide> = Box::default();
            raw.set_format_and_level(data_format, LEVEL);
            Self::Encode(Encode {
                raw,
                gzip: format == 2,
                crc: Crc::default(),
                header: 0,
                ended: false,
                trailer: 0,
            })
        }
    }

    fn finished(&self) -> bool {
        match self {
            Self::Ended => true,
            Self::Decode(s) => s.ended && s.gzip.as_ref().is_none_or(|g| g.trailer_at == 8),
            _ => false,
        }
    }

    fn step(&mut self, input: &[u8], output: &mut [u8], finish: bool) -> Step {
        if let Self::Fresh(format, decompress) = *self {
            if input.is_empty() && !finish {
                return Step::new(0, 0, false);
            }
            *self = Self::initialize(format, decompress);
        }
        match self {
            Self::Fresh(..) => Step::bad(0, 0),
            Self::Ended => {
                if input.is_empty() {
                    Step::new(0, 0, false)
                } else {
                    Step::after(0, 0)
                }
            }
            Self::Encode(s) => s.step(input, output, finish),
            Self::Decode(s) => s.step(input, output, finish),
        }
    }
}
