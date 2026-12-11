//! Host-side Ring-0 capability handlers, Slot 0 RO data packers (`FSTZ1` IANA TZif
//! & `FSI1` ICU4X Intl), synchronous `HC_HOST_CALL` RPC dispatcher (Web Crypto,
//! Web Compression, Intl & TZ fallbacks), and Async `fetch()` `L2` hibernation helpers.

use crate::snapshot::{MaterializedSnapshot, SnapshotLayer, WarmVm};
use aes::cipher::{
    BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, StreamCipher, block_padding::Pkcs7,
};
use aes_gcm::{AeadInOut, AesGcm, KeyInit as GcmKeyInit, aead::inout::InOutBuf};
use anyhow::{Context, Result, ensure};
use flate2::{Compress, Compression, Crc, Decompress, FlushCompress, FlushDecompress, Status};
use hmac::Mac;
use offscript_unikernel_abi::*;
use sha2::Digest;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const SLOT2_HOST_RESP_OFF: usize = (SLOT2_HOST_RESP_GPA - SLOT2_GPA) as usize;
const MAX_HOST_REQ_BYTES: usize = 2 << 20;
const MAX_HOST_RESP_PAYLOAD: usize = (SLOT2_HOST_RESP_LEN as usize) - std::mem::size_of::<HostCallResponse>();
const COMP_CHUNK: usize = 65536;

// ---------------------------------------------------------------------------
// Async event loop protocol (Track DW-1; mirrors `unikernel-host::timers`)
// ---------------------------------------------------------------------------

/// `HC_HOST_CALL` op: the guest waits up to `arg0` ns for a timer; `arg1`
/// bit 0 = it may park at `HC_YIELD_ASYNC` instead. Mirrors
/// `offscript_unikernel_host::timers::HOST_OP_TIMER_WAIT`.
pub const HOST_OP_TIMER_WAIT: u32 = 0x0700;
/// [`HOST_OP_TIMER_WAIT`] status: slept inline (`out0` = elapsed ns).
pub const TIMER_WAIT_STATUS_SLEPT: i32 = 0;
/// [`HOST_OP_TIMER_WAIT`] status: park at `HC_YIELD_ASYNC` with a timer-only batch.
pub const TIMER_WAIT_STATUS_YIELD: i32 = 1;
/// [`AsyncBatchYieldDesc::flags`]: timer-only wait; sleep `sleep_ns` and deliver no responses.
pub const AYLD_FLAG_TIMER_ONLY: u32 = 1 << 0;
/// [`AsyncBatchRespHeader::flags`]: more completed responses are queued on the host.
pub const ARSP_FLAG_MORE: u32 = 1 << 0;
/// [`AsyncBatchRespHeader::flags`]: the host holds no outstanding or queued fetches.
pub const ARSP_FLAG_IDLE: u32 = 1 << 1;
/// Upper bound on fetches per [`AsyncBatchYieldDesc`].
pub const MAX_BATCH_FETCHES: usize = 64;
/// Upper bound on fetches one VM may have outstanding on a host executor;
/// excess requests fail with a network error.
pub const MAX_OUTSTANDING_FETCHES: usize = 256;
/// Longest single inline [`HOST_OP_TIMER_WAIT`] sleep (the guest asks again).
const MAX_INLINE_TIMER_SLEEP_NS: u64 = 100_000_000;
const MAX_COMPRESS_CONTEXTS: usize = 256;

// ---------------------------------------------------------------------------
// Shared Read-Only Slot 0 Packers: IANA TZif (`FSTZ1`) & ICU4X Intl (`FSI1`)
// ---------------------------------------------------------------------------

/// Default curated IANA zone set packed into Slot 0 (`KVM_MEM_READONLY`, ~90 KiB).
/// Any zone outside this list seamlessly falls back to host `jiff` via `HC_HOST_CALL`.
pub const DEFAULT_SLOT0_ZONES: &[&str] = &[
    "UTC",
    "Etc/UTC",
    "Etc/GMT",
    "GMT",
    "America/New_York",
    "America/Chicago",
    "America/Denver",
    "America/Los_Angeles",
    "America/Phoenix",
    "America/Anchorage",
    "America/Toronto",
    "America/Vancouver",
    "America/Mexico_City",
    "America/Sao_Paulo",
    "America/Argentina/Buenos_Aires",
    "America/Bogota",
    "America/Lima",
    "America/Santiago",
    "Europe/London",
    "Europe/Dublin",
    "Europe/Lisbon",
    "Europe/Paris",
    "Europe/Berlin",
    "Europe/Amsterdam",
    "Europe/Brussels",
    "Europe/Zurich",
    "Europe/Vienna",
    "Europe/Madrid",
    "Europe/Rome",
    "Europe/Stockholm",
    "Europe/Oslo",
    "Europe/Copenhagen",
    "Europe/Helsinki",
    "Europe/Warsaw",
    "Europe/Prague",
    "Europe/Athens",
    "Europe/Istanbul",
    "Europe/Moscow",
    "Asia/Tokyo",
    "Asia/Seoul",
    "Asia/Shanghai",
    "Asia/Hong_Kong",
    "Asia/Taipei",
    "Asia/Singapore",
    "Asia/Bangkok",
    "Asia/Jakarta",
    "Asia/Manila",
    "Asia/Kolkata",
    "Asia/Calcutta",
    "Asia/Dubai",
    "Asia/Riyadh",
    "Asia/Jerusalem",
    "Australia/Sydney",
    "Australia/Melbourne",
    "Australia/Brisbane",
    "Australia/Perth",
    "Australia/Adelaide",
    "Pacific/Auckland",
    "Pacific/Honolulu",
    "Africa/Cairo",
    "Africa/Johannesburg",
    "Africa/Lagos",
    "Africa/Nairobi",
    "US/Eastern",
    "US/Central",
    "US/Mountain",
    "US/Pacific",
];

fn find_zoneinfo_dir() -> Option<PathBuf> {
    let candidates = std::env::var_os("TZDIR")
        .map(PathBuf::from)
        .into_iter()
        .chain(
            [
                "/etc/zoneinfo",
                "/usr/share/zoneinfo",
                "/usr/lib/zoneinfo",
                "/usr/share/lib/zoneinfo",
            ]
            .map(PathBuf::from),
        );
    candidates.into_iter().find(|p| p.is_dir())
}

fn read_tzdata_links(dir: &Path) -> HashMap<String, String> {
    let mut links = HashMap::new();
    if let Ok(text) = std::fs::read_to_string(dir.join("tzdata.zi")) {
        for line in text.lines() {
            let mut words = line.split_ascii_whitespace();
            if let (Some("L"), Some(target), Some(link)) = (words.next(), words.next(), words.next())
            {
                links.insert(link.to_ascii_lowercase(), target.to_owned());
            }
        }
    }
    links
}

/// Pack the curated default IANA `TZif` zones from the host's system zoneinfo
/// directory into the zero-copy Slot 0 `FSTZ1` binary table.
pub fn pack_default_tzif_blob() -> Result<Vec<u8>> {
    pack_tzif_blob(DEFAULT_SLOT0_ZONES)
}

/// Pack the named IANA `TZif` zones from `$TZDIR` / `/etc/zoneinfo` / `/usr/share/zoneinfo`
/// into an `FSTZ1` binary blob suitable for read-only Slot 0 sharing across all microVMs.
pub fn pack_tzif_blob(zone_names: &[&str]) -> Result<Vec<u8>> {
    let dir = find_zoneinfo_dir()
        .context("could not locate system zoneinfo directory ($TZDIR or /etc/zoneinfo or /usr/share/zoneinfo)")?;
    let links = read_tzdata_links(&dir);

    // Collect requested zones plus any link targets so primary_idx resolves inside the pack.
    let mut wanted: BTreeMap<String, String> = BTreeMap::new();
    let mut queue: Vec<String> = zone_names.iter().map(|s| (*s).to_owned()).collect();
    while let Some(name) = queue.pop() {
        let lower = name.to_ascii_lowercase();
        if wanted.contains_key(&lower) {
            continue;
        }
        let path = dir.join(&name);
        if !path.is_file() {
            continue;
        }
        if let Some(target) = links.get(&lower) {
            if !wanted.contains_key(&target.to_ascii_lowercase()) {
                queue.push(target.clone());
            }
        }
        wanted.insert(lower, name);
    }

    // `wanted` is already sorted by ASCII-lowercased key (`BTreeMap<String, String>`).
    let entries_list: Vec<(String, String)> = wanted.into_iter().collect();
    let idx_by_lower: HashMap<&str, usize> = entries_list
        .iter()
        .enumerate()
        .map(|(i, (lower, _))| (lower.as_str(), i))
        .collect();

    // Load and deduplicate TZif bytes by content so aliases share the exact same bytes.
    let mut tzif_pool: Vec<Vec<u8>> = Vec::new();
    let mut tzif_dedup: HashMap<Vec<u8>, usize> = HashMap::new();
    let mut zone_meta: Vec<(&str, usize, usize)> = Vec::with_capacity(entries_list.len());

    for (i, (lower, canonical)) in entries_list.iter().enumerate() {
        let raw = std::fs::read(dir.join(canonical))
            .with_context(|| format!("reading TZif for {canonical}"))?;
        let pool_idx = match tzif_dedup.get(&raw) {
            Some(&idx) => idx,
            None => {
                let idx = tzif_pool.len();
                tzif_dedup.insert(raw.clone(), idx);
                tzif_pool.push(raw);
                idx
            }
        };
        let primary_idx = links
            .get(lower.as_str())
            .and_then(|target| idx_by_lower.get(target.to_ascii_lowercase().as_str()).copied())
            .unwrap_or(i);
        zone_meta.push((canonical.as_str(), primary_idx, pool_idx));
    }

    let zone_count = zone_meta.len();
    let header_and_table = 16 + zone_count * 24;
    let mut out = vec![0u8; header_and_table];
    out[0..4].copy_from_slice(&TZ_PACK_MAGIC);
    out[4..8].copy_from_slice(&TZ_PACK_VERSION.to_le_bytes());
    out[8..12].copy_from_slice(&(zone_count as u32).to_le_bytes());

    // Append deduplicated TZif blobs first (4-byte aligned).
    let mut tzif_offsets: Vec<(u32, u32)> = Vec::with_capacity(tzif_pool.len());
    for blob in &tzif_pool {
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        let off = out.len() as u32;
        out.extend_from_slice(blob);
        tzif_offsets.push((off, blob.len() as u32));
    }

    // Append canonical names and fill the 24-byte sorted index entries.
    for (i, &(name, primary_idx, pool_idx)) in zone_meta.iter().enumerate() {
        let name_off = out.len() as u32;
        let name_len = name.len() as u32;
        out.extend_from_slice(name.as_bytes());
        let (tzif_off, tzif_len) = tzif_offsets[pool_idx];
        let flags: u32 = u32::from(name.eq_ignore_ascii_case("UTC"));

        let at = 16 + i * 24;
        out[at..at + 4].copy_from_slice(&name_off.to_le_bytes());
        out[at + 4..at + 8].copy_from_slice(&name_len.to_le_bytes());
        out[at + 8..at + 12].copy_from_slice(&(primary_idx as u32).to_le_bytes());
        out[at + 12..at + 16].copy_from_slice(&tzif_off.to_le_bytes());
        out[at + 16..at + 20].copy_from_slice(&tzif_len.to_le_bytes());
        out[at + 20..at + 24].copy_from_slice(&flags.to_le_bytes());
    }

    Ok(out)
}

/// Return the embedded immutable `FSI1` `intl-data.bin` slice directly from
/// `offscript-intl-host` with zero heap allocation or disk I/O.
#[inline]
pub fn default_intl_data_blob_ref() -> &'static [u8] {
    offscript_intl_host::raw_data_blob()
}

/// Locate the `FSI1` `intl-data.bin` payload blob (respecting `OFFSCRIPT_INTL_DATA_PATH`
/// override if set, otherwise returning the embedded `offscript-intl-host` blob).
pub fn load_default_intl_data_blob() -> Option<Vec<u8>> {
    if let Ok(path) = std::env::var("OFFSCRIPT_INTL_DATA_PATH") {
        if let Ok(bytes) = std::fs::read(&path) {
            if bytes.starts_with(b"FSI1") {
                return Some(bytes);
            }
        }
    }
    let embedded = default_intl_data_blob_ref();
    if embedded.starts_with(b"FSI1") {
        return Some(embedded.to_vec());
    }
    None
}

// ---------------------------------------------------------------------------
// Host Time Zone Fallback Database (`jiff`, mirrors `src/temporal.rs`)
// ---------------------------------------------------------------------------

struct HostTzDb {
    zones: jiff::tz::TimeZoneDatabase,
    links: HashMap<String, String>,
}

fn host_tz_db() -> Option<&'static HostTzDb> {
    static DB: OnceLock<Option<HostTzDb>> = OnceLock::new();
    DB.get_or_init(|| {
        let dir = find_zoneinfo_dir()?;
        let zones = jiff::tz::TimeZoneDatabase::from_dir(&dir).ok()?;
        let links = read_tzdata_links(&dir);
        Some(HostTzDb { zones, links })
    })
    .as_ref()
}

const CYCLE: i64 = 12_622_780_800;
const LOW: i64 = -300_000_000_000;
const HIGH: i64 = 200_000_000_000;

fn tz_fold(seconds: i64) -> (i64, i64) {
    if seconds > HIGH {
        let shift = ((seconds - HIGH) / CYCLE + 1) * CYCLE;
        (seconds - shift, shift)
    } else if seconds < LOW {
        (LOW, 0)
    } else {
        (seconds, 0)
    }
}

fn tz_ts(seconds: i64) -> jiff::Timestamp {
    jiff::Timestamp::from_second(seconds).unwrap_or(jiff::Timestamp::UNIX_EPOCH)
}

fn jiff_offset(zone: &jiff::tz::TimeZone, seconds: i64) -> i32 {
    zone.to_offset(tz_ts(tz_fold(seconds).0)).seconds()
}

fn jiff_transition(zone: &jiff::tz::TimeZone, seconds: i64, next: bool) -> Option<i64> {
    const LIMIT: i64 = 8_640_000_000_000;
    let (folded, shift) = tz_fold(seconds);
    if seconds < LOW && !next {
        return None;
    }
    let changes = |at: &jiff::tz::TimeZoneTransition| {
        let second = at.timestamp().as_second();
        zone.to_offset(tz_ts(second - 1)) != at.offset()
    };
    let found = if next {
        let start = if seconds < LOW { LOW } else { folded };
        zone.following(tz_ts(start))
            .filter(|at| at.timestamp().as_second() > start)
            .find(changes)?
            .timestamp()
            .as_second()
            + shift
    } else {
        zone.preceding(tz_ts(folded))
            .filter(|at| at.timestamp().as_second() < folded)
            .find(changes)?
            .timestamp()
            .as_second()
            + shift
    };
    (-LIMIT..=LIMIT).contains(&found).then_some(found)
}

fn jiff_candidates(zone: &jiff::tz::TimeZone, local: i64) -> (i32, [i64; 3]) {
    if local < LOW {
        return (1, [i64::from(jiff_offset(zone, LOW)), 0, 0]);
    }
    let (folded, shift) = tz_fold(local);
    let datetime = jiff::tz::Offset::UTC.to_datetime(tz_ts(folded));
    match zone.to_ambiguous_timestamp(datetime).offset() {
        jiff::tz::AmbiguousOffset::Unambiguous { offset } => (1, [i64::from(offset.seconds()), 0, 0]),
        jiff::tz::AmbiguousOffset::Fold { before, after } => {
            (2, [i64::from(before.seconds()), i64::from(after.seconds()), 0])
        }
        jiff::tz::AmbiguousOffset::Gap { before, after } => {
            let earliest = folded - i64::from(after.seconds());
            let at = zone
                .following(tz_ts(earliest))
                .map(|at| at.timestamp().as_second())
                .find(|&second| second > earliest)
                .unwrap_or(earliest);
            (0, [i64::from(before.seconds()), i64::from(after.seconds()), at + shift])
        }
    }
}

// ---------------------------------------------------------------------------
// Host Streaming Web Compression Codecs (mirrors `src/web_compression_host.rs`)
// ---------------------------------------------------------------------------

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

struct BrotliEncode(BrEncoder);
impl Drop for BrotliEncode {
    fn drop(&mut self) {
        brotli::enc::encode::BrotliEncoderDestroyInstance(&mut self.0);
    }
}

struct Encode {
    raw: Compress,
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
            let mut trailer = [0u8; 8];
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

    fn header(&mut self, input: &[u8]) -> std::result::Result<usize, ()> {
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

    fn trailer(&mut self, input: &[u8], crc: &Crc) -> std::result::Result<usize, ()> {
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

struct Decode {
    raw: Decompress,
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
            let before_in = self.raw.total_in();
            let before_out = self.raw.total_out();
            let result = self.raw.decompress(&input[read..], out, FlushDecompress::None);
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

enum CompressionCodec {
    Fresh(i32, i32),
    Ended,
    Encode(Encode),
    Decode(Decode),
    BrotliEncode(Box<BrotliEncode>),
    BrotliDecode(Box<BrDecoder>, bool),
}

impl CompressionCodec {
    fn initialize(format: i32, mode: i32) -> Self {
        if format == 3 {
            if mode == 0 {
                let mut encoder = BrEncoder::new(Default::default());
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

// ---------------------------------------------------------------------------
// Stateless Web Crypto Operations (100% L2-Snapshot Safe!)
// ---------------------------------------------------------------------------

fn crypto_digest(hash_id: u8, data: &[u8]) -> std::result::Result<Vec<u8>, i32> {
    match hash_id {
        1 => Ok(sha1::Sha1::digest(data).to_vec()),
        2 => Ok(sha2::Sha256::digest(data).to_vec()),
        3 => Ok(sha2::Sha384::digest(data).to_vec()),
        4 => Ok(sha2::Sha512::digest(data).to_vec()),
        _ => Err(28),
    }
}

fn crypto_hmac_sign(hash_id: u8, key: &[u8], data: &[u8]) -> std::result::Result<Vec<u8>, i32> {
    macro_rules! mac {
        ($t:ty) => {{
            let mut h = hmac::Hmac::<$t>::new_from_slice(key).map_err(|_| 3)?;
            h.update(data);
            Ok(h.finalize().into_bytes().to_vec())
        }};
    }
    match hash_id {
        1 => mac!(sha1::Sha1),
        2 => mac!(sha2::Sha256),
        3 => mac!(sha2::Sha384),
        4 => mac!(sha2::Sha512),
        _ => Err(28),
    }
}

fn crypto_hmac_verify(
    hash_id: u8,
    key: &[u8],
    data: &[u8],
    sig: &[u8],
) -> std::result::Result<bool, i32> {
    macro_rules! mac {
        ($t:ty) => {{
            let mut h = hmac::Hmac::<$t>::new_from_slice(key).map_err(|_| 3)?;
            h.update(data);
            Ok(h.verify_slice(sig).is_ok())
        }};
    }
    match hash_id {
        1 => mac!(sha1::Sha1),
        2 => mac!(sha2::Sha256),
        3 => mac!(sha2::Sha384),
        4 => mac!(sha2::Sha512),
        _ => Err(28),
    }
}

fn crypto_aes_gcm(
    key: &[u8],
    decrypt: bool,
    data: &[u8],
    iv: &[u8],
    aad: &[u8],
    tag_bits: u32,
) -> std::result::Result<Vec<u8>, i32> {
    if iv.is_empty() || !matches!(tag_bits, 32 | 64 | 96 | 104 | 112 | 120 | 128) {
        return Err(3);
    }
    let tag_len = (tag_bits as usize) / 8;
    let payload_len = if decrypt {
        data.len().checked_sub(tag_len).ok_or(3)?
    } else {
        data.len()
    };
    let out_len = if decrypt {
        payload_len
    } else {
        payload_len.checked_add(tag_len).ok_or(3)?
    };
    let mut out = vec![0u8; out_len];

    macro_rules! run_gcm {
        ($aes:ty, $n:ty, $t:ty) => {{
            let cipher = AesGcm::<$aes, $n, $t>::new_from_slice(key).map_err(|_| 30)?;
            let nonce = aes_gcm::Nonce::<$n>::try_from(iv).map_err(|_| 3)?;
            if decrypt {
                let tag = aes_gcm::Tag::<$t>::try_from(&data[payload_len..]).map_err(|_| 3)?;
                let buf = InOutBuf::new(&data[..payload_len], &mut out[..payload_len]).map_err(|_| 3)?;
                cipher.decrypt_inout_detached(&nonce, aad, buf, &tag).map_err(|_| 3)?;
            } else {
                let buf = InOutBuf::new(data, &mut out[..payload_len]).map_err(|_| 3)?;
                let tag = cipher.encrypt_inout_detached(&nonce, aad, buf).map_err(|_| 3)?;
                out[payload_len..out_len].copy_from_slice(&tag);
            }
            Ok(out)
        }};
    }

    // General tag sizes (96/104/112/120/128/64/32 bits) for 12-byte and 16-byte IVs.
    use aes_gcm::aead::consts::{U4, U8, U12, U13, U14, U15, U16};
    if iv.len() == 12 && tag_bits == 128 {
        return match key.len() {
            16 => run_gcm!(aes::Aes128, U12, U16),
            24 => run_gcm!(aes::Aes192, U12, U16),
            32 => run_gcm!(aes::Aes256, U12, U16),
            _ => Err(30),
        };
    }
    macro_rules! dispatch_tag {
        ($aes:ty, $n:ty) => {
            match tag_bits {
                32 => run_gcm!($aes, $n, U4),
                64 => run_gcm!($aes, $n, U8),
                96 => run_gcm!($aes, $n, U12),
                104 => run_gcm!($aes, $n, U13),
                112 => run_gcm!($aes, $n, U14),
                120 => run_gcm!($aes, $n, U15),
                128 => run_gcm!($aes, $n, U16),
                _ => Err(3),
            }
        };
    }
    macro_rules! dispatch_iv {
        ($aes:ty) => {
            match iv.len() {
                12 => dispatch_tag!($aes, U12),
                16 => dispatch_tag!($aes, U16),
                _ => Err(28),
            }
        };
    }
    match key.len() {
        16 => dispatch_iv!(aes::Aes128),
        24 => dispatch_iv!(aes::Aes192),
        32 => dispatch_iv!(aes::Aes256),
        _ => Err(30),
    }
}

fn crypto_aes_cbc(
    key: &[u8],
    decrypt: bool,
    data: &[u8],
    iv: &[u8],
) -> std::result::Result<Vec<u8>, i32> {
    if iv.len() != 16 || (decrypt && (data.is_empty() || !data.len().is_multiple_of(16))) {
        return Err(3);
    }
    let mut out = vec![0u8; data.len() + 16];
    macro_rules! run {
        ($aes:ty) => {{
            let len = if decrypt {
                cbc::Decryptor::<$aes>::new_from_slices(key, iv)
                    .map_err(|_| 3)?
                    .decrypt_padded_b2b::<Pkcs7>(data, &mut out)
                    .map(|s| s.len())
                    .map_err(|_| 3)?
            } else {
                cbc::Encryptor::<$aes>::new_from_slices(key, iv)
                    .map_err(|_| 3)?
                    .encrypt_padded_b2b::<Pkcs7>(data, &mut out)
                    .map(|s| s.len())
                    .map_err(|_| 3)?
            };
            out.truncate(len);
            Ok(out)
        }};
    }
    match key.len() {
        16 => run!(aes::Aes128),
        24 => run!(aes::Aes192),
        32 => run!(aes::Aes256),
        _ => Err(30),
    }
}

fn crypto_aes_ctr(
    key: &[u8],
    data: &[u8],
    iv: &[u8],
    bits: u32,
) -> std::result::Result<Vec<u8>, i32> {
    if iv.len() != 16 || bits == 0 || bits > 128 {
        return Err(3);
    }
    let blocks = data.len().div_ceil(16) as u128;
    let counter = u128::from_be_bytes(iv.try_into().map_err(|_| 3)?);
    let (first, reset) = if bits == 128 {
        (data.len(), 0)
    } else {
        let limit = 1u128 << bits;
        if blocks > limit {
            return Err(3);
        }
        let until = limit - (counter & (limit - 1));
        (
            if until >= blocks {
                data.len()
            } else {
                (until as usize) * 16
            },
            counter & !(limit - 1),
        )
    };
    let mut out = vec![0u8; data.len()];
    macro_rules! run {
        ($aes:ty) => {{
            let mut cipher = ctr::Ctr128BE::<$aes>::new_from_slices(key, iv).map_err(|_| 3)?;
            cipher
                .try_apply_keystream_b2b(&data[..first], &mut out[..first])
                .map_err(|_| 3)?;
            if first < data.len() {
                let mut cipher =
                    ctr::Ctr128BE::<$aes>::new_from_slices(key, &reset.to_be_bytes())
                        .map_err(|_| 3)?;
                cipher
                    .try_apply_keystream_b2b(&data[first..], &mut out[first..])
                    .map_err(|_| 3)?;
            }
            Ok(out)
        }};
    }
    match key.len() {
        16 => run!(aes::Aes128),
        24 => run!(aes::Aes192),
        32 => run!(aes::Aes256),
        _ => Err(30),
    }
}

fn crypto_aes_kw(key: &[u8], decrypt: bool, data: &[u8]) -> std::result::Result<Vec<u8>, i32> {
    if !data.len().is_multiple_of(8) || data.len() < if decrypt { 24 } else { 16 } {
        return Err(3);
    }
    let mut out = vec![0u8; if decrypt { data.len() - 8 } else { data.len() + 8 }];
    macro_rules! run {
        ($kw:ty) => {{
            let k = <$kw>::new_from_slice(key).map_err(|_| 30)?;
            let len = if decrypt {
                k.unwrap_key(data, &mut out).map(|s| s.len()).map_err(|_| 3)?
            } else {
                k.wrap_key(data, &mut out).map(|s| s.len()).map_err(|_| 3)?
            };
            out.truncate(len);
            Ok(out)
        }};
    }
    match key.len() {
        16 => run!(aes_kw::KwAes128),
        24 => run!(aes_kw::KwAes192),
        32 => run!(aes_kw::KwAes256),
        _ => Err(30),
    }
}

fn crypto_kdf(
    kind: u8,
    hash_id: u8,
    key: &[u8],
    salt: &[u8],
    info: &[u8],
    iterations: u32,
    requested: usize,
) -> std::result::Result<Vec<u8>, i32> {
    let mut out = vec![0u8; requested];
    if kind == 10 {
        macro_rules! run_hkdf {
            ($h:ty) => {{
                let hk = hkdf::Hkdf::<$h>::new(Some(salt), key);
                hk.expand(info, &mut out).map_err(|_| 3)?;
                Ok(out)
            }};
        }
        return match hash_id {
            1 => run_hkdf!(sha1::Sha1),
            2 => run_hkdf!(sha2::Sha256),
            3 => run_hkdf!(sha2::Sha384),
            4 => run_hkdf!(sha2::Sha512),
            _ => Err(28),
        };
    }
    if kind == 11 {
        if iterations == 0 {
            return Err(3);
        }
        macro_rules! run_pbkdf2 {
            ($h:ty) => {{
                pbkdf2::pbkdf2_hmac::<$h>(key, salt, iterations, &mut out);
                Ok(out)
            }};
        }
        return match hash_id {
            1 => run_pbkdf2!(sha1::Sha1),
            2 => run_pbkdf2!(sha2::Sha256),
            3 => run_pbkdf2!(sha2::Sha384),
            4 => run_pbkdf2!(sha2::Sha512),
            _ => Err(28),
        };
    }
    Err(29)
}

// ---------------------------------------------------------------------------
// Per-VM Host Capability Dispatcher (`HC_HOST_CALL`)
// ---------------------------------------------------------------------------

struct FallbackZoneEntry {
    name: String,
    primary_id: i32,
    zone: jiff::tz::TimeZone,
}

#[derive(Default)]
pub struct HostCapabilityState {
    next_compress_id: u32,
    compress_contexts: BTreeMap<u32, CompressionCodec>,
    compress_scratch: Vec<u8>,
    tz_zones: Vec<FallbackZoneEntry>,
    tz_ids: HashMap<String, i32>,
    last_host_resp_len: usize,
    pub host_call_count: u64,
    dynamic_backend: Option<Box<dyn crate::dynamic_host::DynamicCompilerBackend>>,
    pending_dynamic_transfer: Option<(u64, Vec<u8>)>,
    next_dynamic_transfer_id: u64,
    pub wasi: crate::wasi_host::WasiHostState,
    /// The current run loop parks guests at `HC_YIELD_ASYNC` for timer waits
    /// ([`HOST_OP_TIMER_WAIT`] answers [`TIMER_WAIT_STATUS_YIELD`]); `false`
    /// sleeps inline in the host call (blocking run loops).
    async_timer_yield: bool,
    /// [`HOST_OP_TIMER_WAIT`] calls served by sleeping inline.
    pub timer_inline_sleeps: u64,
}

impl HostCapabilityState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_dynamic_backend(
        &mut self,
        backend: Option<Box<dyn crate::dynamic_host::DynamicCompilerBackend>>,
    ) {
        self.pending_dynamic_transfer = None;
        self.dynamic_backend = backend;
    }

    /// Whether guest timer waits park at `HC_YIELD_ASYNC` (async schedulers,
    /// `L2` hibernation drivers) or sleep inline inside `HC_HOST_CALL`.
    pub fn set_async_timer_yield(&mut self, enabled: bool) {
        self.async_timer_yield = enabled;
    }

    pub fn async_timer_yield(&self) -> bool {
        self.async_timer_yield
    }

    #[inline]
    pub(crate) fn record_host_resp_written(&mut self, written: usize) {
        if written > self.last_host_resp_len {
            self.last_host_resp_len = written;
        }
    }

    /// Clear per-VM streaming compression/fallback state without touching `slot2`
    /// (used when `slot2[PAGE_SIZE..]` was already discarded via `MADV_DONTNEED`).
    #[inline]
    pub(crate) fn clear_state_only(&mut self) {
        if !self.compress_contexts.is_empty() {
            self.compress_contexts.clear();
        }
        self.next_compress_id = 0;
        if self.compress_scratch.capacity() > COMP_CHUNK {
            self.compress_scratch = Vec::new();
        } else {
            self.compress_scratch.clear();
        }
        if !self.tz_zones.is_empty() {
            self.tz_zones.clear();
            self.tz_ids.clear();
        }
        self.pending_dynamic_transfer = None;
        if let Some(backend) = self.dynamic_backend.as_mut() {
            backend.reset_vm_state();
        }
        self.last_host_resp_len = 0;
        self.host_call_count = 0;
        self.wasi.clear_state_only();
    }

    /// Zero any touched bytes in `SLOT2_HOST_RESP_GPA` and release per-tenant
    /// host capability state across stateless resets or cross-tenant hot-swaps.
    /// Zero cost (`0` bytes touched, `0` frees) when no host calls or fetches ran.
    #[inline]
    pub(crate) fn reset(&mut self, slot2: &mut [u8]) {
        if self.last_host_resp_len > 0 {
            let max_len = slot2.len().saturating_sub(SLOT2_HOST_RESP_OFF);
            let clear_len = self.last_host_resp_len.min(max_len);
            slot2[SLOT2_HOST_RESP_OFF..SLOT2_HOST_RESP_OFF + clear_len].fill(0);
        }
        self.clear_state_only();
    }

    fn tz_get_or_insert(&mut self, name: &str) -> Option<(i32, i32, String, String)> {
        if name.is_empty()
            || name.len() > 256
            || !name.bytes().all(|b| b.is_ascii_graphic())
            || name.starts_with('/')
            || name.contains("..")
        {
            return None;
        }
        let key = name.to_ascii_lowercase();
        if let Some(&id) = self.tz_ids.get(&key) {
            let entry = &self.tz_zones[id as usize];
            let primary_name = self.tz_zones[entry.primary_id as usize].name.clone();
            return Some((id, entry.primary_id, entry.name.clone(), primary_name));
        }
        let db = host_tz_db()?;
        let zone = db.zones.get(name).ok()?;
        let normalized = zone.iana_name().unwrap_or(name).to_owned();
        let id = self.tz_zones.len() as i32;
        self.tz_ids.insert(key.clone(), id);
        self.tz_zones.push(FallbackZoneEntry {
            name: normalized.clone(),
            primary_id: id,
            zone,
        });
        let mut primary_id = id;
        let mut primary_name = normalized.clone();
        if let Some(target) = db.links.get(&key) {
            let target = target.clone();
            if !target.eq_ignore_ascii_case(name) {
                if let Some((pid, _, pname, _)) = self.tz_get_or_insert(&target) {
                    self.tz_zones[id as usize].primary_id = pid;
                    primary_id = pid;
                    primary_name = pname;
                }
            }
        }
        Some((id, primary_id, normalized, primary_name))
    }

    /// Handle one synchronous `HC_HOST_CALL` (`OUT dx=0x0106, eax=desc_gpa`).
    /// Copies the request descriptor and input slice once from Slot 3 (eliminating
    /// TOCTOU double-fetch) and writes `HostCallResponse` + payload to Slot 2.
    pub fn handle_host_call(&mut self, desc_gpa: u32, slot2: &mut [u8], slot3: &[u8]) {
        self.host_call_count = self.host_call_count.wrapping_add(1);
        let desc_u64 = u64::from(desc_gpa);
        let desc_size = std::mem::size_of::<HostCallRequest>();
        if desc_u64 < SLOT3_GPA {
            let n = write_host_resp(slot2, HostCallResponse { status: -1, ..Default::default() }, &[]);
            self.record_host_resp_written(n);
            return;
        }
        let desc_off = (desc_u64 - SLOT3_GPA) as usize;
        if desc_off.checked_add(desc_size).is_none_or(|e| e > slot3.len()) {
            let n = write_host_resp(slot2, HostCallResponse { status: -1, ..Default::default() }, &[]);
            self.record_host_resp_written(n);
            return;
        }
        // Copy descriptor once onto host stack.
        let mut req = HostCallRequest::default();
        unsafe {
            std::ptr::copy_nonoverlapping(
                slot3.as_ptr().add(desc_off),
                (&raw mut req).cast::<u8>(),
                desc_size,
            );
        }

        // Copy input bytes once into host memory (if any).
        let req_bytes: Vec<u8> = if req.req_len == 0 {
            Vec::new()
        } else {
            let rlen = req.req_len as usize;
            if rlen > MAX_HOST_REQ_BYTES || req.req_gpa < SLOT3_GPA {
                let n = write_host_resp(slot2, HostCallResponse { status: -3, ..Default::default() }, &[]);
                self.record_host_resp_written(n);
                return;
            }
            let roff = (req.req_gpa - SLOT3_GPA) as usize;
            let Some(slice) = slot3.get(roff..roff.saturating_add(rlen)) else {
                let n = write_host_resp(slot2, HostCallResponse { status: -3, ..Default::default() }, &[]);
                self.record_host_resp_written(n);
                return;
            };
            slice.to_vec()
        };

        let (resp, payload) = self.dispatch(&req, &req_bytes);
        let n = write_host_resp(slot2, resp, &payload);
        self.record_host_resp_written(n);
    }

    fn dispatch(&mut self, req: &HostCallRequest, req_bytes: &[u8]) -> (HostCallResponse, Vec<u8>) {
        match req.op {
            HOST_OP_INTL_DATA_LEN => {
                let Ok(id) = std::str::from_utf8(req_bytes) else {
                    return (HostCallResponse { status: -2, ..Default::default() }, Vec::new());
                };
                match offscript_intl_host::serve(req.arg0 as u32, id, (req.flags & 1) != 0) {
                    Ok(payload) => (
                        HostCallResponse {
                            status: payload.bytes.len() as i32,
                            out0: payload.checksum.unwrap_or(0),
                            out1: u64::from(payload.checksum.is_some()),
                            ..Default::default()
                        },
                        payload.bytes.to_vec(),
                    ),
                    Err(code) => (HostCallResponse { status: code, ..Default::default() }, Vec::new()),
                }
            }
            HOST_OP_INTL_LOCALE_OP => {
                let Ok(input) = std::str::from_utf8(req_bytes) else {
                    return (HostCallResponse { status: -1, ..Default::default() }, Vec::new());
                };
                let op = req.arg0 as u32 as i32;
                let res = match op {
                    0 => offscript_intl_host::canonicalize(input),
                    1 => Some(offscript_intl_host::default_locale().to_string()),
                    2 => offscript_intl_host::best_available(input),
                    3 => offscript_intl_host::maximize(input),
                    4 => offscript_intl_host::minimize(input),
                    5 => offscript_intl_host::time_zone(input),
                    6 => input.split_once('\x1e').and_then(|(name, epoch)| {
                        let off = offscript_intl_host::time_zone_offset(name, epoch.parse().ok()?)?;
                        Some(off.to_string())
                    }),
                    7 => offscript_intl_host::collations(input),
                    8 => offscript_intl_host::region_time_zones(input),
                    9 => offscript_intl_host::text_direction(input),
                    10 => offscript_intl_host::supported_values(input),
                    11 => Some(offscript_intl_host::segmenter_dictionaries().to_string()),
                    _ => None,
                };
                match res {
                    Some(s) => {
                        let bytes = s.into_bytes();
                        (
                            HostCallResponse {
                                status: bytes.len() as i32,
                                ..Default::default()
                            },
                            bytes,
                        )
                    }
                    None => (HostCallResponse { status: -1, ..Default::default() }, Vec::new()),
                }
            }
            HOST_OP_TZ_GET => {
                let Ok(name) = std::str::from_utf8(req_bytes) else {
                    return (HostCallResponse { status: -1, ..Default::default() }, Vec::new());
                };
                match self.tz_get_or_insert(name) {
                    Some((id, primary_id, norm, pname)) => {
                        let mut out = Vec::with_capacity(2 + norm.len() + pname.len());
                        out.extend_from_slice(&(norm.len() as u16).to_le_bytes());
                        out.extend_from_slice(norm.as_bytes());
                        out.extend_from_slice(pname.as_bytes());
                        (
                            HostCallResponse {
                                status: id,
                                out0: primary_id as u64,
                                ..Default::default()
                            },
                            out,
                        )
                    }
                    None => (HostCallResponse { status: -1, ..Default::default() }, Vec::new()),
                }
            }
            HOST_OP_TZ_OFFSET => {
                let id = req.arg0 as usize;
                let seconds = req.arg1 as i64;
                let Some(entry) = self.tz_zones.get(id) else {
                    return (
                        HostCallResponse { status: i32::MIN, ..Default::default() },
                        Vec::new(),
                    );
                };
                let info = entry.zone.to_offset_info(tz_ts(tz_fold(seconds).0));
                let off = info.offset().seconds();
                let abbr = info.abbreviation().as_bytes().to_vec();
                (HostCallResponse { status: off, ..Default::default() }, abbr)
            }
            HOST_OP_TZ_CANDIDATES => {
                let id = req.arg0 as usize;
                let local = req.arg1 as i64;
                let Some(entry) = self.tz_zones.get(id) else {
                    return (HostCallResponse { status: -1, ..Default::default() }, Vec::new());
                };
                let (count, words) = jiff_candidates(&entry.zone, local);
                (
                    HostCallResponse {
                        status: count,
                        out0: words[0] as u64,
                        out1: words[1] as u64,
                        out2: words[2] as u64,
                        ..Default::default()
                    },
                    Vec::new(),
                )
            }
            HOST_OP_TZ_TRANSITION => {
                let id = req.arg0 as usize;
                let seconds = req.arg1 as i64;
                let next = req.flags != 0;
                let Some(entry) = self.tz_zones.get(id) else {
                    return (HostCallResponse { status: 0, ..Default::default() }, Vec::new());
                };
                match jiff_transition(&entry.zone, seconds, next) {
                    Some(t) => (
                        HostCallResponse {
                            status: 1,
                            out0: t as u64,
                            ..Default::default()
                        },
                        Vec::new(),
                    ),
                    None => (HostCallResponse { status: 0, ..Default::default() }, Vec::new()),
                }
            }
            HOST_OP_COMPRESS_CREATE => {
                let format = req.arg0 as i32;
                let mode = req.arg1 as i32;
                if !(0..=3).contains(&format)
                    || !(0..=1).contains(&mode)
                    || self.compress_contexts.len() >= MAX_COMPRESS_CONTEXTS
                {
                    return (HostCallResponse { status: -1, ..Default::default() }, Vec::new());
                }
                self.next_compress_id = self.next_compress_id.wrapping_add(1).max(1);
                let id = self.next_compress_id;
                self.compress_contexts
                    .insert(id, CompressionCodec::Fresh(format, mode));
                (
                    HostCallResponse {
                        status: 0,
                        out0: u64::from(id),
                        ..Default::default()
                    },
                    Vec::new(),
                )
            }
            HOST_OP_COMPRESS_STEP => {
                let ctx_id = req.arg0 as u32;
                let op = req.arg1 as i32;
                if req_bytes.len() > COMP_CHUNK || !matches!(op, 0 | 1) {
                    return (HostCallResponse { status: -1, ..Default::default() }, Vec::new());
                }
                let Some(codec) = self.compress_contexts.get_mut(&ctx_id) else {
                    return (HostCallResponse { status: -1, ..Default::default() }, Vec::new());
                };
                if self.compress_scratch.len() < COMP_CHUNK {
                    self.compress_scratch.resize(COMP_CHUNK, 0);
                }
                let step = codec.step(req_bytes, &mut self.compress_scratch[..COMP_CHUNK], op == 1);
                let step = if step.more && step.read == 0 && step.written == 0 {
                    Step::bad(0, 0)
                } else {
                    step
                };
                let status_code = if step.error {
                    if step.deferred { -2 } else { -1 }
                } else {
                    i32::from(step.more)
                };
                let out_bytes = self.compress_scratch[..step.written].to_vec();
                if step.error || (op == 1 && !step.more) {
                    self.compress_contexts.remove(&ctx_id);
                } else if !step.more && codec.finished() {
                    *codec = CompressionCodec::Ended;
                }
                (
                    HostCallResponse {
                        status: status_code,
                        out0: step.read as u64,
                        ..Default::default()
                    },
                    out_bytes,
                )
            }
            HOST_OP_COMPRESS_DROP => {
                let ctx_id = req.arg0 as u32;
                self.compress_contexts.remove(&ctx_id);
                (HostCallResponse { status: 0, ..Default::default() }, Vec::new())
            }
            HOST_OP_CRYPTO_RANDOM => {
                let len = req.arg0 as usize;
                if len > 65536 {
                    return (HostCallResponse { status: -3, ..Default::default() }, Vec::new());
                }
                let mut out = vec![0u8; len];
                if getrandom::fill(&mut out).is_err() {
                    return (HostCallResponse { status: -3, ..Default::default() }, Vec::new());
                }
                (HostCallResponse { status: 0, ..Default::default() }, out)
            }
            HOST_OP_CRYPTO_DIGEST => match crypto_digest(req.arg0 as u8, req_bytes) {
                Ok(digest) => (HostCallResponse { status: 0, ..Default::default() }, digest),
                Err(code) => (HostCallResponse { status: -code, ..Default::default() }, Vec::new()),
            },
            HOST_OP_CRYPTO_HMAC_SIGN => {
                let hash_id = req.arg0 as u8;
                let key_len = req.arg1 as usize;
                if key_len > req_bytes.len() {
                    return (HostCallResponse { status: -3, ..Default::default() }, Vec::new());
                }
                let (key, data) = req_bytes.split_at(key_len);
                match crypto_hmac_sign(hash_id, key, data) {
                    Ok(sig) => (HostCallResponse { status: 0, ..Default::default() }, sig),
                    Err(code) => (HostCallResponse { status: -code, ..Default::default() }, Vec::new()),
                }
            }
            HOST_OP_CRYPTO_HMAC_VERIFY => {
                let hash_id = req.arg0 as u8;
                let key_len = req.arg1 as usize;
                let sig_len = req.arg2 as usize;
                let Some(data_start) = key_len.checked_add(sig_len) else {
                    return (HostCallResponse { status: -3, ..Default::default() }, Vec::new());
                };
                if data_start > req_bytes.len() {
                    return (HostCallResponse { status: -3, ..Default::default() }, Vec::new());
                }
                let key = &req_bytes[..key_len];
                let sig = &req_bytes[key_len..data_start];
                let data = &req_bytes[data_start..];
                match crypto_hmac_verify(hash_id, key, data, sig) {
                    Ok(valid) => (
                        HostCallResponse {
                            status: 0,
                            out0: u64::from(valid),
                            ..Default::default()
                        },
                        Vec::new(),
                    ),
                    Err(code) => (HostCallResponse { status: -code, ..Default::default() }, Vec::new()),
                }
            }
            HOST_OP_CRYPTO_CIPHER => {
                let kind = (req.arg0 & 0xff) as u8;
                let hash_id = ((req.arg0 >> 8) & 0xff) as u8;
                let decrypt = ((req.arg0 >> 16) & 1) != 0;
                let param = (req.arg0 >> 32) as u32;
                let key_len = (req.arg1 & 0xffff_ffff) as usize;
                let iv_len = (req.arg1 >> 32) as usize;
                let aad_len = (req.arg2 & 0xffff_ffff) as usize;
                let requested = (req.arg2 >> 32) as usize;

                let Some(iv_end) = key_len.checked_add(iv_len) else {
                    return (HostCallResponse { status: -3, ..Default::default() }, Vec::new());
                };
                let Some(aad_end) = iv_end.checked_add(aad_len) else {
                    return (HostCallResponse { status: -3, ..Default::default() }, Vec::new());
                };
                if aad_end > req_bytes.len() {
                    return (HostCallResponse { status: -3, ..Default::default() }, Vec::new());
                }
                let key = &req_bytes[..key_len];
                let iv = &req_bytes[key_len..iv_end];
                let aad = &req_bytes[iv_end..aad_end];
                let data = &req_bytes[aad_end..];

                let res = match kind {
                    6 => crypto_aes_gcm(key, decrypt, data, iv, aad, param),
                    7 => crypto_aes_cbc(key, decrypt, data, iv),
                    8 => crypto_aes_ctr(key, data, iv, param),
                    9 => crypto_aes_kw(key, decrypt, data),
                    10 | 11 if !decrypt => crypto_kdf(kind, hash_id, key, data, iv, param, requested),
                    _ => Err(29),
                };
                match res {
                    Ok(out) => (HostCallResponse { status: 0, ..Default::default() }, out),
                    Err(code) => (HostCallResponse { status: -code, ..Default::default() }, Vec::new()),
                }
            }
            HOST_OP_TIMER_WAIT => {
                if self.async_timer_yield && (req.arg1 & 1) != 0 {
                    return (HostCallResponse { status: TIMER_WAIT_STATUS_YIELD, ..Default::default() }, Vec::new());
                }
                // Blocking run loop: sleep here, bounded so preemption and
                // shutdown stay responsive; the guest re-checks and asks again.
                let ns = req.arg0.min(MAX_INLINE_TIMER_SLEEP_NS);
                let t0 = std::time::Instant::now();
                std::thread::sleep(std::time::Duration::from_nanos(ns));
                self.timer_inline_sleeps += 1;
                (
                    HostCallResponse {
                        status: TIMER_WAIT_STATUS_SLEPT,
                        out0: t0.elapsed().as_nanos() as u64,
                        ..Default::default()
                    },
                    Vec::new(),
                )
            }
            0x0500..=0x05ff => self.dispatch_dynamic(req, req_bytes),
            0x0600..=0x06ff => self.wasi.dispatch(req, req_bytes),
            _ => (HostCallResponse { status: -28, ..Default::default() }, Vec::new()),
        }
    }

    fn dispatch_dynamic(
        &mut self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> (HostCallResponse, Vec<u8>) {
        if req.op == HOST_OP_DYNAMIC_READ_CHUNK {
            let transfer_id = req.arg0;
            let offset = req.arg1 as usize;
            let want = (req.arg2 as usize).min(MAX_HOST_RESP_PAYLOAD);
            let Some((active_id, ref buf)) = self.pending_dynamic_transfer else {
                return (HostCallResponse { status: -3, ..Default::default() }, Vec::new());
            };
            if active_id != transfer_id || offset >= buf.len() {
                return (HostCallResponse { status: -3, ..Default::default() }, Vec::new());
            }
            let end = offset.saturating_add(want).min(buf.len());
            let chunk = buf[offset..end].to_vec();
            let done = end >= buf.len();
            if done {
                self.pending_dynamic_transfer = None;
            }
            return (
                HostCallResponse {
                    status: 0,
                    out0: end as u64,
                    ..Default::default()
                },
                chunk,
            );
        }
        if req.op == HOST_OP_DYNAMIC_RELEASE && req.arg0 == 0 {
            if self
                .pending_dynamic_transfer
                .as_ref()
                .is_some_and(|(id, _)| *id == req.arg1)
            {
                self.pending_dynamic_transfer = None;
            }
            return (HostCallResponse { status: 0, ..Default::default() }, Vec::new());
        }
        let Some(backend) = self.dynamic_backend.as_mut() else {
            return (HostCallResponse { status: -28, ..Default::default() }, Vec::new());
        };
        let (resp, payload) = backend.handle_dynamic_call(req, req_bytes);
        if resp.status == 0 && payload.len() > MAX_HOST_RESP_PAYLOAD {
            let total = payload.len();
            self.next_dynamic_transfer_id = self.next_dynamic_transfer_id.wrapping_add(1).max(1);
            let id = self.next_dynamic_transfer_id;
            let first = payload[..MAX_HOST_RESP_PAYLOAD].to_vec();
            self.pending_dynamic_transfer = Some((id, payload));
            return (
                HostCallResponse {
                    status: 1,
                    resp_len: first.len() as u32,
                    out0: total as u64,
                    out1: id,
                    out2: 0,
                },
                first,
            );
        }
        (resp, payload)
    }
}

fn write_host_resp(slot2: &mut [u8], mut resp: HostCallResponse, payload: &[u8]) -> usize {
    let hdr_size = std::mem::size_of::<HostCallResponse>();
    let n = payload.len().min(MAX_HOST_RESP_PAYLOAD);
    if payload.len() > MAX_HOST_RESP_PAYLOAD {
        resp.status = -3;
        resp.resp_len = 0;
    } else {
        resp.resp_len = n as u32;
    }
    let dst = &mut slot2[SLOT2_HOST_RESP_OFF..];
    unsafe {
        std::ptr::copy_nonoverlapping(
            (&raw const resp).cast::<u8>(),
            dst.as_mut_ptr(),
            hdr_size,
        );
    }
    if resp.resp_len > 0 {
        dst[hdr_size..hdr_size + n].copy_from_slice(&payload[..n]);
        hdr_size + n
    } else {
        hdr_size
    }
}

// ---------------------------------------------------------------------------
// Async Outbound `fetch()` Request Extraction & Response Delivery (incl. L2 Hibernation!)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundFetchRequest {
    pub fetch_id: u64,
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct FetchResponseSpec {
    pub status: u16,
    pub status_text: String,
    pub url: Option<String>,
    pub redirected: bool,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

impl FetchResponseSpec {
    pub fn ok_json(json: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            status_text: String::from("OK"),
            url: None,
            redirected: false,
            headers: vec![(String::from("content-type"), String::from("application/json"))],
            body: Some(json.into()),
        }
    }
}

fn parse_serialized_outbound_fetch(fetch_id: u64, mut bytes: &[u8]) -> Result<OutboundFetchRequest> {
    fn read_u32(b: &mut &[u8]) -> Result<u32> {
        ensure!(b.len() >= 4, "truncated fetch u32");
        let v = u32::from_le_bytes(b[..4].try_into().unwrap());
        *b = &b[4..];
        Ok(v)
    }
    fn read_str(b: &mut &[u8]) -> Result<String> {
        let n = read_u32(b)? as usize;
        ensure!(b.len() >= n, "truncated fetch string");
        let s = std::str::from_utf8(&b[..n])
            .context("invalid UTF-8 in outbound fetch")?
            .to_owned();
        *b = &b[n..];
        Ok(s)
    }
    let url = read_str(&mut bytes)?;
    let method = read_str(&mut bytes)?;
    let pair_count = read_u32(&mut bytes)? as usize;
    ensure!(pair_count <= 4096, "excessive fetch header count");
    let mut headers = Vec::with_capacity(pair_count);
    for _ in 0..pair_count {
        let name = read_str(&mut bytes)?;
        let val = read_str(&mut bytes)?;
        headers.push((name, val));
    }
    ensure!(bytes.len() >= 8, "truncated fetch body header");
    let has_body = bytes[0] != 0;
    let body_len = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    bytes = &bytes[8..];
    ensure!(bytes.len() >= body_len, "truncated fetch body");
    let body = if has_body {
        Some(bytes[..body_len].to_vec())
    } else {
        None
    };
    Ok(OutboundFetchRequest {
        fetch_id,
        url,
        method,
        headers,
        body,
    })
}

/// Extract an outbound `fetch()` request directly from a live Slot 3 slice at
/// `HC_YIELD_ASYNC` (a legacy `"FTCH"` descriptor or a one-request `"AYLD"` batch).
pub fn extract_async_fetch_from_slot3(
    desc_gpa: u32,
    slot3: &[u8],
) -> Result<Option<OutboundFetchRequest>> {
    Ok(single_fetch(decode_async_yield_from_slot3(desc_gpa, slot3)?))
}

/// Extract an outbound `fetch()` request directly from a hibernated `L2` snapshot stack
/// (`[base, deltas...]`) **even after the original `WarmVm` has been completely dropped!**
/// Accepts a legacy `"FTCH"` descriptor or a one-request `"AYLD"` batch.
pub fn extract_async_fetch_from_snapshot(
    base: &MaterializedSnapshot,
    deltas: &[&SnapshotLayer],
) -> Result<Option<OutboundFetchRequest>> {
    Ok(single_fetch(decode_async_yield_from_snapshot(base, deltas)?))
}

/// Encode [`FetchResponseSpec`] into Offscript's exact `FetchHead::metadata()` wire format.
pub fn encode_fetch_head_metadata(spec: &FetchResponseSpec) -> Result<Vec<u8>> {
    // kind = Basic (0), redirected bit = bit 2, has_url bit = bit 3.
    let url = spec.url.as_deref();
    let headers = spec.headers.iter().filter(|(name, _)| {
        !name.eq_ignore_ascii_case("set-cookie") && !name.eq_ignore_ascii_case("set-cookie2")
    });
    let mut out = Vec::with_capacity(64);
    let flags = (u8::from(spec.redirected) << 2) | (u8::from(url.is_some()) << 3);
    out.push(flags);
    out.extend_from_slice(&spec.status.to_le_bytes());
    let push_field = |buf: &mut Vec<u8>, s: &str| {
        buf.extend_from_slice(&(s.len() as u32).to_le_bytes());
        buf.extend_from_slice(s.as_bytes());
    };
    push_field(&mut out, &spec.status_text);
    if let Some(u) = url {
        push_field(&mut out, u);
    }
    for (k, v) in headers {
        push_field(&mut out, k);
        push_field(&mut out, v);
    }
    Ok(out)
}

/// Write an outbound `fetch()` response into `slot2` (`SLOT2_HOST_RESP_GPA`) before resuming
/// a guest suspended at `HC_YIELD_ASYNC`. Pass `reply = None` to deliver a `NetworkError`.
pub fn stage_async_fetch_response_into_slot2(
    slot2: &mut [u8],
    fetch_id: u64,
    reply: Option<&FetchResponseSpec>,
) -> Result<()> {
    let hdr_size = std::mem::size_of::<AsyncFetchRespHeader>();
    let max_payload = (SLOT2_HOST_RESP_LEN as usize) - hdr_size;
    let dst = &mut slot2[SLOT2_HOST_RESP_OFF..];

    let (hdr, meta, body) = match reply {
        Some(spec) if (200..=999).contains(&spec.status) => {
            let meta = encode_fetch_head_metadata(spec)?;
            let allow_body = !matches!(spec.status, 204 | 205 | 304);
            let body = if allow_body {
                spec.body.as_deref()
            } else {
                None
            };
            let blen = body.map_or(0, <[u8]>::len);
            ensure!(
                meta.len().saturating_add(blen) <= max_payload,
                "async fetch response ({} B) exceeds Slot 2 response buffer",
                meta.len() + blen
            );
            (
                AsyncFetchRespHeader {
                    magic: ASYNC_FETCH_RESP_MAGIC,
                    mode: 1,
                    fetch_id,
                    head_meta_len: meta.len() as u32,
                    body_len: blen as u32,
                    has_body: u32::from(body.is_some()),
                    _pad: 0,
                },
                meta,
                body,
            )
        }
        _ => (
            AsyncFetchRespHeader {
                magic: ASYNC_FETCH_RESP_MAGIC,
                mode: 0,
                fetch_id,
                head_meta_len: 0,
                body_len: 0,
                has_body: 0,
                _pad: 0,
            },
            Vec::new(),
            None,
        ),
    };

    unsafe {
        std::ptr::copy_nonoverlapping((&raw const hdr).cast::<u8>(), dst.as_mut_ptr(), hdr_size);
    }
    if !meta.is_empty() {
        dst[hdr_size..hdr_size + meta.len()].copy_from_slice(&meta);
    }
    let mut total_written = hdr_size + meta.len();
    if let Some(b) = body {
        if !b.is_empty() {
            let off = hdr_size + meta.len();
            dst[off..off + b.len()].copy_from_slice(b);
            total_written += b.len();
        }
    }
    let _ = total_written;
    Ok(())
}

/// Stage an async `fetch()` response into a restored (or live) [`WarmVm`]'s Slot 2
/// response buffer right before calling `vm.resume_to_completion()`.
pub fn stage_async_fetch_response(
    vm: &mut WarmVm,
    fetch_id: u64,
    reply: Option<&FetchResponseSpec>,
) -> Result<()> {
    let approx = std::mem::size_of::<AsyncFetchRespHeader>()
        + reply.map_or(0, |r| {
            64 + r.status_text.len()
                + r.url.as_ref().map_or(0, String::len)
                + r.headers.iter().map(|(k, v)| 8 + k.len() + v.len()).sum::<usize>()
                + r.body.as_ref().map_or(0, Vec::len)
        });
    stage_async_fetch_response_into_slot2(vm.slot2_mut(), fetch_id, reply)?;
    vm.record_host_resp_written(approx.min(SLOT2_HOST_RESP_LEN as usize));
    Ok(())
}

// ---------------------------------------------------------------------------
// Batched `HC_YIELD_ASYNC` (`"AYLD"` / `"ARSP"`): concurrent fetches + timers
// ---------------------------------------------------------------------------

/// A guest's batched `HC_YIELD_ASYNC` request ([`AsyncBatchYieldDesc`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsyncBatchRequest {
    /// Echo in [`AsyncBatchRespHeader::_pad`] so the guest accepts the reply.
    pub token: u32,
    pub flags: u32,
    /// Host wakes the guest after at most this long (`0` = when fetches complete).
    pub sleep_ns: u64,
    /// New requests (earlier ones may still be outstanding on the host).
    pub fetches: Vec<OutboundFetchRequest>,
}

impl AsyncBatchRequest {
    /// Timer-only wait: sleep `sleep_ns`, deliver no responses.
    pub fn timer_only(&self) -> bool {
        self.flags & AYLD_FLAG_TIMER_ONLY != 0
    }
}

/// What a guest asked for at `HC_YIELD_ASYNC`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AsyncYieldRequest {
    /// Legacy single request (`"FTCH"`, answered with [`stage_async_fetch_response`]).
    Fetch(OutboundFetchRequest),
    /// Batched fetches and/or timer wait (`"AYLD"`, answered with an `"ARSP"` batch).
    Batch(AsyncBatchRequest),
    /// No descriptor: a cooperative yield; resume as-is.
    Cooperative,
}

/// Guest memory view for decoding descriptors: a live Slot 3 or `[L0, deltas]`.
enum GuestMem<'a> {
    Live(&'a [u8]),
    Layers {
        clean: &'a [u8],
        pages: HashMap<u32, &'a [u8; 4096]>,
    },
}

impl<'a> GuestMem<'a> {
    fn read(&self, gpa: u64, len: usize) -> Result<std::borrow::Cow<'a, [u8]>> {
        ensure!(gpa >= SLOT3_GPA, "GPA {gpa:#x} below Slot 3");
        let start = (gpa - SLOT3_GPA) as usize;
        let end = start.checked_add(len).context("GPA range overflow")?;
        match self {
            Self::Live(slot3) => Ok(std::borrow::Cow::Borrowed(
                slot3.get(start..end).context("GPA range exceeds Slot 3")?,
            )),
            Self::Layers { clean, pages } => {
                ensure!(end <= clean.len(), "GPA range exceeds Slot 3");
                let mut out = Vec::with_capacity(len);
                let mut cur = start;
                while cur < end {
                    let page_idx = (cur / 4096) as u32;
                    let in_page = cur % 4096;
                    let take = (4096 - in_page).min(end - cur);
                    match pages.get(&page_idx) {
                        Some(page) => out.extend_from_slice(&page[in_page..in_page + take]),
                        None => out.extend_from_slice(&clean[cur..cur + take]),
                    }
                    cur += take;
                }
                Ok(std::borrow::Cow::Owned(out))
            }
        }
    }

    fn read_pod<T: Copy + Default>(&self, gpa: u64) -> Result<T> {
        let bytes = self.read(gpa, std::mem::size_of::<T>())?;
        let mut v = T::default();
        // SAFETY: `T` is a `repr(C)` POD ABI struct and `bytes` has its size.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), (&raw mut v).cast::<u8>(), bytes.len());
        }
        Ok(v)
    }

    fn decode(&self, desc_gpa: u64) -> Result<AsyncYieldRequest> {
        if desc_gpa < SLOT3_GPA || self.read(desc_gpa, 32).is_err() {
            return Ok(AsyncYieldRequest::Cooperative);
        }
        let magic: u32 = self.read_pod(desc_gpa)?;
        match magic {
            ASYNC_FETCH_REQ_MAGIC => {
                let d: AsyncFetchYieldDesc = self.read_pod(desc_gpa)?;
                let payload = self.read(d.payload_gpa, d.payload_len as usize)?;
                Ok(AsyncYieldRequest::Fetch(parse_serialized_outbound_fetch(d.fetch_id, &payload)?))
            }
            ASYNC_BATCH_REQ_MAGIC => {
                let b: AsyncBatchYieldDesc = self.read_pod(desc_gpa)?;
                let n = b.fetch_count as usize;
                ensure!(n <= MAX_BATCH_FETCHES, "async batch of {n} fetches exceeds {MAX_BATCH_FETCHES}");
                let mut fetches = Vec::with_capacity(n);
                let dsz = std::mem::size_of::<AsyncFetchYieldDesc>() as u64;
                for i in 0..n as u64 {
                    let d: AsyncFetchYieldDesc = self.read_pod(b.fetches_gpa + i * dsz)?;
                    ensure!(d.magic == ASYNC_FETCH_REQ_MAGIC, "bad fetch descriptor #{i} in async batch");
                    let payload = self.read(d.payload_gpa, d.payload_len as usize)?;
                    fetches.push(parse_serialized_outbound_fetch(d.fetch_id, &payload)?);
                }
                Ok(AsyncYieldRequest::Batch(AsyncBatchRequest {
                    token: b._pad,
                    flags: b.flags,
                    sleep_ns: b.sleep_ns,
                    fetches,
                }))
            }
            _ => Ok(AsyncYieldRequest::Cooperative),
        }
    }
}

/// Decode the `HC_YIELD_ASYNC` descriptor at `desc_gpa` in a live Slot 3.
pub fn decode_async_yield_from_slot3(desc_gpa: u32, slot3: &[u8]) -> Result<AsyncYieldRequest> {
    GuestMem::Live(slot3).decode(u64::from(desc_gpa))
}

/// Decode the `HC_YIELD_ASYNC` descriptor of a hibernated `[base, deltas...]`
/// stack (the top layer's `rax`), even after the `WarmVm` was dropped.
pub fn decode_async_yield_from_snapshot(
    base: &MaterializedSnapshot,
    deltas: &[&SnapshotLayer],
) -> Result<AsyncYieldRequest> {
    let top_vcpu = deltas.last().map(|d| &d.vcpu).unwrap_or(&base.top_vcpu);
    let desc_gpa = top_vcpu.regs.rax as u32 as u64;
    let mut pages: HashMap<u32, &[u8; 4096]> = HashMap::new();
    for delta in deltas {
        for (idx, data) in &delta.pages {
            pages.insert(*idx, data);
        }
    }
    GuestMem::Layers {
        clean: base.clean_slice(),
        pages,
    }
    .decode(desc_gpa)
}

/// Legacy view: a single `"FTCH"` request, or the only request of a batch.
fn single_fetch(req: AsyncYieldRequest) -> Option<OutboundFetchRequest> {
    match req {
        AsyncYieldRequest::Fetch(f) => Some(f),
        AsyncYieldRequest::Batch(mut b) if b.fetches.len() == 1 => b.fetches.pop(),
        _ => None,
    }
}

/// One completed request for an `"ARSP"` batch (`reply = None`: `NetworkError`).
pub type AsyncFetchReply = (u64, Option<FetchResponseSpec>);

fn meta_len(spec: &FetchResponseSpec) -> usize {
    let headers: usize = spec
        .headers
        .iter()
        .filter(|(k, _)| !k.eq_ignore_ascii_case("set-cookie") && !k.eq_ignore_ascii_case("set-cookie2"))
        .map(|(k, v)| 8 + k.len() + v.len())
        .sum();
    3 + 4 + spec.status_text.len() + spec.url.as_ref().map_or(0, |u| 4 + u.len()) + headers
}

/// Bytes one record occupies in Slot 2 (header + meta + body, 8-aligned).
fn record_len(reply: &Option<FetchResponseSpec>) -> usize {
    let hdr = std::mem::size_of::<AsyncFetchRespHeader>();
    let payload = match reply {
        Some(spec) if (200..=999).contains(&spec.status) => {
            let body = if matches!(spec.status, 204 | 205 | 304) { 0 } else { spec.body.as_ref().map_or(0, Vec::len) };
            meta_len(spec) + body
        }
        _ => 0,
    };
    (hdr + payload + 7) & !7
}

/// Write one record at `dst[0..]`; returns its 8-aligned length.
fn write_record(dst: &mut [u8], fetch_id: u64, reply: &Option<FetchResponseSpec>) -> Result<usize> {
    let hdr_size = std::mem::size_of::<AsyncFetchRespHeader>();
    let mut hdr = AsyncFetchRespHeader {
        magic: ASYNC_FETCH_RESP_MAGIC,
        fetch_id,
        ..Default::default()
    };
    let mut off = hdr_size;
    if let Some(spec) = reply.as_ref().filter(|s| (200..=999).contains(&s.status)) {
        let meta = encode_fetch_head_metadata(spec)?;
        dst[off..off + meta.len()].copy_from_slice(&meta);
        off += meta.len();
        hdr.mode = 1;
        hdr.head_meta_len = meta.len() as u32;
        if let Some(body) = spec.body.as_deref().filter(|_| !matches!(spec.status, 204 | 205 | 304)) {
            dst[off..off + body.len()].copy_from_slice(body);
            off += body.len();
            hdr.body_len = body.len() as u32;
            hdr.has_body = 1;
        }
    }
    // SAFETY: `AsyncFetchRespHeader` is a 32-byte `repr(C)` POD struct.
    unsafe {
        std::ptr::copy_nonoverlapping((&raw const hdr).cast::<u8>(), dst.as_mut_ptr(), hdr_size);
    }
    Ok((off + 7) & !7)
}

/// Pack an `"ARSP"` batch into `slot2` (`SLOT2_HOST_RESP_GPA`): as many
/// complete records from the front of `replies` as fit in the 1 MiB window
/// (always at least one; a single response too large for the window becomes a
/// `NetworkError`). Unsent replies stay queued (`ARSP_FLAG_MORE`) for the
/// guest's next yield. `ARSP_FLAG_IDLE` is set when nothing remains queued and
/// `outstanding == 0`. Returns the bytes written.
pub fn stage_async_batch_into_slot2(
    slot2: &mut [u8],
    token: u32,
    elapsed_ns: u64,
    replies: &mut std::collections::VecDeque<AsyncFetchReply>,
    outstanding: usize,
) -> Result<usize> {
    let hdr_size = std::mem::size_of::<AsyncBatchRespHeader>();
    let window = SLOT2_HOST_RESP_LEN as usize;
    let dst = &mut slot2[SLOT2_HOST_RESP_OFF..SLOT2_HOST_RESP_OFF + window];
    let mut off = hdr_size;
    let mut count = 0u32;
    while let Some((fetch_id, reply)) = replies.front() {
        let need = record_len(reply);
        if off + need > window {
            if count > 0 {
                break;
            }
            // Can never fit: fail this request rather than wedge the guest.
            let id = *fetch_id;
            replies.pop_front();
            off += write_record(&mut dst[off..], id, &None)?;
            count += 1;
            continue;
        }
        let (fetch_id, reply) = replies.pop_front().expect("front checked");
        off += write_record(&mut dst[off..], fetch_id, &reply)?;
        count += 1;
    }
    let mut flags = 0;
    if !replies.is_empty() {
        flags |= ARSP_FLAG_MORE;
    } else if outstanding == 0 {
        flags |= ARSP_FLAG_IDLE;
    }
    let hdr = AsyncBatchRespHeader {
        magic: ASYNC_BATCH_RESP_MAGIC,
        resp_count: count,
        flags,
        _pad: token,
        elapsed_ns,
    };
    // SAFETY: `AsyncBatchRespHeader` is a 24-byte `repr(C)` POD struct.
    unsafe {
        std::ptr::copy_nonoverlapping((&raw const hdr).cast::<u8>(), dst.as_mut_ptr(), hdr_size);
    }
    Ok(off)
}

/// [`stage_async_batch_into_slot2`] on a restored (or live) [`WarmVm`] right
/// before resuming it (e.g. after `L2` hibernation).
pub fn stage_async_batch_response(
    vm: &mut WarmVm,
    token: u32,
    elapsed_ns: u64,
    replies: &mut std::collections::VecDeque<AsyncFetchReply>,
    outstanding: usize,
) -> Result<()> {
    let written = stage_async_batch_into_slot2(vm.slot2_mut(), token, elapsed_ns, replies, outstanding)?;
    vm.record_host_resp_written(written);
    Ok(())
}

/// Let `vm`'s guest park at `HC_YIELD_ASYNC` for timer waits (needed for
/// `L2` hibernation mid-timer with [`WarmVm::run_until_suspend_or_done`]);
/// `false` (the default) makes the host sleep inline in `HC_HOST_CALL`.
pub fn set_async_timer_yield(vm: &mut WarmVm, enabled: bool) {
    vm.step_parts_mut().host_caps.set_async_timer_yield(enabled);
}

/// Blocking outbound `fetch()` implementation for [`BlockingAsyncHost`].
pub type BlockingFetchFn =
    std::sync::Arc<dyn Fn(&OutboundFetchRequest) -> Option<FetchResponseSpec> + Send + Sync>;

/// Counters of a [`BlockingAsyncHost`].
#[derive(Debug, Clone, Copy, Default)]
pub struct BlockingAsyncStats {
    pub batch_yields: u64,
    pub legacy_yields: u64,
    pub timer_only_yields: u64,
    pub fetches: u64,
    pub max_batch: usize,
    pub fetch_threads: u64,
    pub wait_micros: u64,
}

/// Host side of the batched async protocol for blocking VMM loops: runs each
/// batch's fetches in parallel (one thread per request when `N > 1` or when a
/// timer may cut the wait short; inline for a lone request), sleeps for
/// timer-only yields, and keeps unfinished requests running across yields so
/// a timer can wake the guest first (`AbortSignal.timeout`).
pub struct BlockingAsyncHost {
    handler: BlockingFetchFn,
    tx: std::sync::mpsc::Sender<AsyncFetchReply>,
    rx: std::sync::mpsc::Receiver<AsyncFetchReply>,
    outstanding: usize,
    ready: std::collections::VecDeque<AsyncFetchReply>,
    pub stats: BlockingAsyncStats,
}

/// After the first completion, wait this fraction of the elapsed time
/// (clamped to `[1 ms, 10 ms]`) for siblings so `Promise.all` lands in one batch.
pub(crate) fn coalesce_grace(elapsed: std::time::Duration) -> std::time::Duration {
    (elapsed / 8).clamp(std::time::Duration::from_millis(1), std::time::Duration::from_millis(10))
}

impl BlockingAsyncHost {
    pub fn new(handler: BlockingFetchFn) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            handler,
            tx,
            rx,
            outstanding: 0,
            ready: std::collections::VecDeque::new(),
            stats: BlockingAsyncStats::default(),
        }
    }

    /// Requests still running on host threads.
    pub fn outstanding(&self) -> usize {
        self.outstanding
    }

    fn collect(&mut self, reply: AsyncFetchReply) {
        self.outstanding -= 1;
        self.ready.push_back(reply);
    }

    /// Serve a legacy `"FTCH"` yield inline and stage its `"FRSP"` response.
    pub fn serve_fetch(&mut self, slot2: &mut [u8], req: OutboundFetchRequest) -> Result<usize> {
        self.stats.legacy_yields += 1;
        self.stats.fetches += 1;
        let t0 = std::time::Instant::now();
        let reply = (self.handler)(&req);
        self.stats.wait_micros += t0.elapsed().as_micros() as u64;
        // An oversized body becomes a network error instead of failing the VM.
        match stage_async_fetch_response_into_slot2(slot2, req.fetch_id, reply.as_ref()) {
            Ok(()) => Ok(record_len(&reply)),
            Err(_) => {
                stage_async_fetch_response_into_slot2(slot2, req.fetch_id, None)?;
                Ok(std::mem::size_of::<AsyncFetchRespHeader>())
            }
        }
    }

    /// Serve one `"AYLD"` yield and stage the `"ARSP"` reply into `slot2`.
    /// Returns the bytes written.
    pub fn serve_batch(&mut self, slot2: &mut [u8], req: AsyncBatchRequest) -> Result<usize> {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        let deadline = (req.sleep_ns > 0).then(|| start + Duration::from_nanos(req.sleep_ns));
        let n = req.fetches.len();
        self.stats.batch_yields += 1;
        self.stats.fetches += n as u64;
        self.stats.max_batch = self.stats.max_batch.max(n);
        let timer_only = req.timer_only();
        if timer_only {
            self.stats.timer_only_yields += 1;
        }
        let inline = n == 1 && self.outstanding == 0 && self.ready.is_empty() && deadline.is_none();
        for f in req.fetches {
            if inline {
                let reply = (self.handler)(&f);
                self.ready.push_back((f.fetch_id, reply));
                continue;
            }
            if self.outstanding >= MAX_OUTSTANDING_FETCHES {
                self.ready.push_back((f.fetch_id, None));
                continue;
            }
            let fetch_id = f.fetch_id;
            let handler = self.handler.clone();
            let tx = self.tx.clone();
            let spawned = std::thread::Builder::new().name("vm-fetch".into()).spawn(move || {
                let reply = handler(&f);
                let _ = tx.send((f.fetch_id, reply));
            });
            match spawned {
                Ok(_) => {
                    self.outstanding += 1;
                    self.stats.fetch_threads += 1;
                }
                Err(_) => self.ready.push_back((fetch_id, None)),
            }
        }

        if timer_only {
            if let Some(d) = deadline {
                std::thread::sleep(d.saturating_duration_since(Instant::now()));
            }
        } else {
            while let Ok(r) = self.rx.try_recv() {
                self.collect(r);
            }
            while self.ready.is_empty() && self.outstanding > 0 {
                let got = match deadline {
                    Some(d) => {
                        let left = d.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            break;
                        }
                        self.rx.recv_timeout(left).ok()
                    }
                    None => self.rx.recv().ok(),
                };
                match got {
                    Some(r) => self.collect(r),
                    None => break,
                }
            }
            if !self.ready.is_empty() && self.outstanding > 0 {
                // Coalesce siblings finishing together (`Promise.all`).
                let mut until = Instant::now() + coalesce_grace(start.elapsed());
                if let Some(d) = deadline {
                    until = until.min(d);
                }
                while self.outstanding > 0 {
                    let left = until.saturating_duration_since(Instant::now());
                    match self.rx.recv_timeout(left) {
                        Ok(r) => self.collect(r),
                        Err(_) => break,
                    }
                }
            }
        }
        let elapsed = start.elapsed();
        self.stats.wait_micros += elapsed.as_micros() as u64;
        if timer_only {
            // Keep completed replies for the guest's next fetch yield.
            let mut none = std::collections::VecDeque::new();
            return stage_async_batch_into_slot2(slot2, req.token, elapsed.as_nanos() as u64, &mut none, 1);
        }
        stage_async_batch_into_slot2(
            slot2,
            req.token,
            elapsed.as_nanos() as u64,
            &mut self.ready,
            self.outstanding,
        )
    }
}
