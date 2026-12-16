//! Self-contained `#![no_std]` FAT32 (VFAT long file names) over any
//! [`BlockDevice`], with a bounded 16 x 4 KiB write-back block cache.
//!
//! Paths are `/`-separated and relative to the volume root (`""` = root).
//! Names match case-insensitively (ASCII) and are stored case-preserving: an
//! 8.3-compatible single-case name uses the `NTRes` case bits only, anything
//! else gets VFAT LFN entries (up to 255 UTF-16 units) plus a `~N` short name.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::cache::{BlockCache, CACHE_BLOCK};
use crate::{BlockDevice, IoError};

const ATTR_READ_ONLY: u8 = 0x01;
const ATTR_VOLUME_ID: u8 = 0x08;
const ATTR_DIRECTORY: u8 = 0x10;
const ATTR_ARCHIVE: u8 = 0x20;
const ATTR_LFN: u8 = 0x0f;
const NTRES_LOWER_BASE: u8 = 0x08;
const NTRES_LOWER_EXT: u8 = 0x10;

const FAT_MASK: u32 = 0x0fff_ffff;
const FAT_EOC: u32 = 0x0fff_ffff;
const FAT_BAD: u32 = 0x0fff_fff7;
const MAX_FILE_SIZE: u64 = u32::MAX as u64;
const MAX_NAME_UNITS: usize = 255;
const DIRENT: u64 = 32;
const MAX_HANDLES: usize = 256;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FsError {
    NotFound,
    Exists,
    NotDir,
    IsDir,
    NotEmpty,
    NoSpace,
    InvalidName,
    NameTooLong,
    TooBig,
    BadHandle,
    Invalid,
    Busy,
    NotFat32,
    Io,
}

impl From<IoError> for FsError {
    fn from(_: IoError) -> Self {
        FsError::Io
    }
}

pub type FsResult<T> = Result<T, FsError>;

/// POSIX-style open flags understood by [`Fat32::open`].
#[derive(Copy, Clone, Debug, Default)]
pub struct OpenFlags {
    pub read: bool,
    pub write: bool,
    pub create: bool,
    pub truncate: bool,
    pub exclusive: bool,
    pub append: bool,
    pub directory: bool,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Stat {
    pub is_dir: bool,
    pub size: u64,
    /// Inode-like identity: `(dir_cluster << 32) | entry_index` (root = 1).
    pub ino: u64,
    pub mtime_ns: u64,
    pub ctime_ns: u64,
    pub atime_ns: u64,
    pub read_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub ino: u64,
}

pub enum Opened {
    File(u32),
    Dir,
}

/// Location of an SFN entry: directory (first cluster) + entry index.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct Loc {
    dir: u32,
    index: u32,
}

#[derive(Clone, Debug)]
struct Found {
    loc: Option<Loc>,
    /// Index of the first LFN entry belonging to this file (== loc.index if none).
    first_index: u32,
    raw: [u8; 32],
    name: String,
}

impl Found {
    fn is_dir(&self) -> bool {
        self.raw[11] & ATTR_DIRECTORY != 0
    }
    fn cluster(&self) -> u32 {
        (u32::from(u16::from_le_bytes([self.raw[20], self.raw[21]])) << 16)
            | u32::from(u16::from_le_bytes([self.raw[26], self.raw[27]]))
    }
    fn size(&self) -> u32 {
        u32::from_le_bytes(self.raw[28..32].try_into().unwrap())
    }
}

/// Caller buffer for `Fat32::file_io`: borrowed mutably for reads, and
/// only ever read through for writes (so `&[u8]` sources stay sound).
#[derive(Copy, Clone)]
struct IoBuf {
    ptr: *mut u8,
    len: usize,
}

impl IoBuf {
    #[inline]
    fn sub(self, at: usize, len: usize) -> IoBuf {
        debug_assert!(at + len <= self.len);
        IoBuf { ptr: unsafe { self.ptr.add(at) }, len }
    }
    #[inline]
    unsafe fn as_slice<'a>(self) -> &'a [u8] {
        unsafe { core::slice::from_raw_parts(self.ptr, self.len) }
    }
    #[inline]
    unsafe fn as_mut_slice<'a>(self) -> &'a mut [u8] {
        unsafe { core::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

/// Direct (cache-bypassing) extents gathered per file operation: one device
/// batch, i.e. one NVMe SQ doorbell for up to 32 non-contiguous cluster runs.
const SCATTER_MAX: usize = 32;

/// Stack-only scatter list (no heap allocation per operation).
struct Scatter {
    entries: [(u64, IoBuf); SCATTER_MAX],
    len: usize,
}

impl Scatter {
    fn new() -> Self {
        Scatter {
            entries: [(0, IoBuf { ptr: core::ptr::null_mut(), len: 0 }); SCATTER_MAX],
            len: 0,
        }
    }

    /// Extend the last extent when `buf` continues it on the device and in memory.
    fn merge(&mut self, lba: u64, buf: IoBuf, bs: u64) -> bool {
        let Some((last_lba, last)) = self.len.checked_sub(1).and_then(|i| self.entries.get_mut(i)) else {
            return false;
        };
        if *last_lba + (last.len as u64) / bs == lba && last.ptr.wrapping_add(last.len) == buf.ptr {
            last.len += buf.len;
            return true;
        }
        false
    }

    fn push(&mut self, lba: u64, buf: IoBuf) {
        if let Some(slot) = self.entries.get_mut(self.len) {
            *slot = (lba, buf);
            self.len += 1;
        }
    }
}

struct Node {
    loc: Loc,
    first_cluster: u32,
    size: u32,
    refs: u32,
    unlinked: bool,
    /// Chain cursor cache: cluster number of the `cur_index`-th cluster.
    cur_index: u32,
    cur_cluster: u32,
    mtime_ns: u64,
    ctime_ns: u64,
}

#[derive(Copy, Clone)]
struct Handle {
    node: u32,
    write: bool,
    read: bool,
    append: bool,
}

pub struct Fat32<D: BlockDevice> {
    dev: D,
    cache: BlockCache,
    cluster_bytes: u32,
    fat_start: u64,
    fat_bytes: u64,
    num_fats: u32,
    data_start: u64,
    /// Number of data clusters (valid cluster numbers are `2..total+2`).
    total_clusters: u32,
    root_cluster: u32,
    fsinfo_off: Option<u64>,
    free_count: u32,
    next_free: u32,
    fsinfo_dirty: bool,
    nodes: Vec<Option<Node>>,
    handles: Vec<Option<Handle>>,
}

// ---------------------------------------------------------------------------
// Time conversion (UTC civil <-> Unix days, Howard Hinnant's algorithms)
// ---------------------------------------------------------------------------

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `(date, time, tenths)` FAT timestamp for Unix nanoseconds.
pub fn fat_timestamp(unix_ns: u64) -> (u16, u16, u8) {
    let secs = (unix_ns / 1_000_000_000) as i64;
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    if !(1980..=2107).contains(&y) {
        return (0x21, 0, 0); // 1980-01-01
    }
    let sod = secs.rem_euclid(86_400);
    let date = (((y - 1980) as u16) << 9) | ((m as u16) << 5) | d as u16;
    let time = (((sod / 3600) as u16) << 11) | ((((sod / 60) % 60) as u16) << 5) | (((sod % 60) / 2) as u16);
    let tenths = ((sod % 2) * 100 + ((unix_ns / 10_000_000) % 100) as i64) as u8;
    (date, time, tenths)
}

pub fn unix_ns_from_fat(date: u16, time: u16) -> u64 {
    if date == 0 {
        return 0;
    }
    let y = 1980 + i64::from(date >> 9);
    let m = u32::from((date >> 5) & 0xf).clamp(1, 12);
    let d = u32::from(date & 0x1f).max(1);
    let days = days_from_civil(y, m, d);
    let sod = i64::from(time >> 11) * 3600 + i64::from((time >> 5) & 0x3f) * 60 + i64::from(time & 0x1f) * 2;
    ((days * 86_400 + sod).max(0) as u64) * 1_000_000_000
}

// ---------------------------------------------------------------------------
// Name handling
// ---------------------------------------------------------------------------

fn lfn_checksum(sfn: &[u8; 11]) -> u8 {
    sfn.iter().fold(0u8, |sum, &c| sum.rotate_right(1).wrapping_add(c))
}

fn valid_sfn_char(c: u8) -> bool {
    c.is_ascii_uppercase()
        || c.is_ascii_digit()
        || b"!#$%&'()-@^_`{}~".contains(&c)
}

fn valid_lfn_name(name: &str) -> FsResult<()> {
    if name.is_empty() || name == "." || name == ".." {
        return Err(FsError::InvalidName);
    }
    if name.encode_utf16().count() > MAX_NAME_UNITS {
        return Err(FsError::NameTooLong);
    }
    if name
        .chars()
        .any(|c| (c as u32) < 0x20 || "\"*/:<>?\\|".contains(c))
    {
        return Err(FsError::InvalidName);
    }
    Ok(())
}

/// Exact 8.3 encoding (+ `NTRes` case bits) when `name` needs no LFN.
fn exact_short_name(name: &str) -> Option<([u8; 11], u8)> {
    let bytes = name.as_bytes();
    let (base, ext) = match name.rsplit_once('.') {
        Some(("", _)) => return None,
        Some((b, e)) => (b.as_bytes(), e.as_bytes()),
        None => (bytes, &b""[..]),
    };
    if base.is_empty() || base.len() > 8 || ext.len() > 3 || base.contains(&b'.') {
        return None;
    }
    if name.ends_with('.') {
        return None;
    }
    let mut out = [b' '; 11];
    let mut ntres = 0u8;
    for (part, dst, flag) in [(base, 0usize, NTRES_LOWER_BASE), (ext, 8usize, NTRES_LOWER_EXT)] {
        let has_lower = part.iter().any(u8::is_ascii_lowercase);
        let has_upper = part.iter().any(u8::is_ascii_uppercase);
        if has_lower && has_upper {
            return None;
        }
        if has_lower {
            ntres |= flag;
        }
        for (i, &c) in part.iter().enumerate() {
            let u = c.to_ascii_uppercase();
            if !valid_sfn_char(u) {
                return None;
            }
            out[dst + i] = u;
        }
    }
    if out[0] == 0xe5 {
        out[0] = 0x05;
    }
    Some((out, ntres))
}

/// Display name of a short entry (honouring `NTRes` lowercase bits).
fn short_display(raw: &[u8; 32]) -> String {
    let mut s = String::new();
    let lower_base = raw[12] & NTRES_LOWER_BASE != 0;
    let lower_ext = raw[12] & NTRES_LOWER_EXT != 0;
    for (i, &c) in raw[..8].iter().enumerate() {
        if c == b' ' {
            break;
        }
        let c = if i == 0 && c == 0x05 { 0xe5 } else { c };
        s.push(if lower_base { c.to_ascii_lowercase() } else { c } as char);
    }
    if raw[8] != b' ' {
        s.push('.');
        for &c in &raw[8..11] {
            if c == b' ' {
                break;
            }
            s.push(if lower_ext { c.to_ascii_lowercase() } else { c } as char);
        }
    }
    s
}

/// Basis for a generated `~N` short name (uppercased, invalid chars -> `_`).
fn short_basis(name: &str) -> ([u8; 8], usize, [u8; 3], usize) {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, ext),
        _ => (name, ""),
    };
    let mut base = [b' '; 8];
    let mut blen = 0;
    for c in stem.chars() {
        if c == ' ' || c == '.' {
            continue;
        }
        if blen == 8 {
            break;
        }
        let u = if c.is_ascii() { (c as u8).to_ascii_uppercase() } else { b'_' };
        base[blen] = if valid_sfn_char(u) { u } else { b'_' };
        blen += 1;
    }
    if blen == 0 {
        base[0] = b'_';
        blen = 1;
    }
    let mut e = [b' '; 3];
    let mut elen = 0;
    for c in ext.chars() {
        if c == ' ' || c == '.' {
            continue;
        }
        if elen == 3 {
            break;
        }
        let u = if c.is_ascii() { (c as u8).to_ascii_uppercase() } else { b'_' };
        e[elen] = if valid_sfn_char(u) { u } else { b'_' };
        elen += 1;
    }
    (base, blen, e, elen)
}

fn names_equal(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.eq_ignore_ascii_case(b)
}

fn split_parent(path: &str) -> (&str, &str) {
    let path = path.trim_end_matches('/');
    path.rsplit_once('/').unwrap_or(("", path))
}

fn components(path: &str) -> impl Iterator<Item = &str> {
    path.split('/').filter(|s| !s.is_empty() && *s != ".")
}

// ---------------------------------------------------------------------------
// Formatting
// ---------------------------------------------------------------------------

/// Geometry chosen by [`format`].
#[derive(Copy, Clone, Debug)]
pub struct FormatInfo {
    pub bytes_per_sector: u32,
    pub cluster_bytes: u32,
    pub clusters: u32,
    pub fat_sectors: u32,
    pub reserved_sectors: u32,
}

/// Format `[base, base + volume_bytes)` of `dev` as an empty FAT32 volume.
/// Cluster size starts at 4 KiB, shrinks (to 512 B) so small volumes keep
/// the spec minimum of 65525 clusters, and grows (to 32 KiB) for huge ones.
pub fn format(dev: &mut impl BlockDevice, base: u64, volume_bytes: u64, serial: u32) -> FsResult<FormatInfo> {
    let bps = dev.block_size().max(512) as u32;
    if base % u64::from(bps) != 0 || bps > 4096 {
        return Err(FsError::Invalid);
    }
    let total_sectors = (volume_bytes / u64::from(bps)).min(u64::from(u32::MAX)) as u32;
    if u64::from(total_sectors) * u64::from(bps) < 1 << 20 {
        return Err(FsError::NoSpace);
    }
    let mut cluster_bytes: u32 = 4096.max(bps);
    let approx = |cb: u32| (u64::from(total_sectors) * u64::from(bps)) / u64::from(cb);
    while cluster_bytes > bps && approx(cluster_bytes) < 65_525 + 1024 {
        cluster_bytes /= 2;
    }
    while cluster_bytes < 32768 && approx(cluster_bytes) > 0x0fff_ff00 {
        cluster_bytes *= 2;
    }
    let spc = cluster_bytes / bps;
    let mut reserved: u32 = 32;
    let fat_sectors = loop {
        let mut fat: u32 = 1;
        for _ in 0..8 {
            let data = total_sectors.saturating_sub(reserved + 2 * fat);
            let clusters = data / spc;
            fat = ((u64::from(clusters) + 2) * 4).div_ceil(u64::from(bps)) as u32;
        }
        // Align the data region (cluster 2) to 4 KiB for direct cluster DMA.
        let data_start = (u64::from(reserved) + 2 * u64::from(fat)) * u64::from(bps);
        if (base + data_start) % 4096 == 0 || bps >= 4096 {
            break fat;
        }
        reserved += 1;
    };
    let data_sectors = total_sectors - reserved - 2 * fat_sectors;
    // The FAT must index every cluster (+2 reserved entries).
    let clusters = (data_sectors / spc).min(fat_sectors * (bps / 4) - 2);
    if clusters < 16 {
        return Err(FsError::NoSpace);
    }

    let mut cache = BlockCache::new();
    let mut boot = [0u8; 512];
    boot[0..3].copy_from_slice(&[0xeb, 0x58, 0x90]);
    boot[3..11].copy_from_slice(b"OFFSCRPT");
    boot[11..13].copy_from_slice(&(bps as u16).to_le_bytes());
    boot[13] = spc as u8;
    boot[14..16].copy_from_slice(&(reserved as u16).to_le_bytes());
    boot[16] = 2;
    boot[21] = 0xf8;
    boot[24..26].copy_from_slice(&32u16.to_le_bytes());
    boot[26..28].copy_from_slice(&64u16.to_le_bytes());
    boot[28..32].copy_from_slice(&((base / u64::from(bps)) as u32).to_le_bytes());
    boot[32..36].copy_from_slice(&total_sectors.to_le_bytes());
    boot[36..40].copy_from_slice(&fat_sectors.to_le_bytes());
    boot[44..48].copy_from_slice(&2u32.to_le_bytes());
    boot[48..50].copy_from_slice(&1u16.to_le_bytes());
    boot[50..52].copy_from_slice(&6u16.to_le_bytes());
    boot[64] = 0x80;
    boot[66] = 0x29;
    boot[67..71].copy_from_slice(&serial.to_le_bytes());
    boot[71..82].copy_from_slice(b"NO NAME    ");
    boot[82..90].copy_from_slice(b"FAT32   ");
    boot[510] = 0x55;
    boot[511] = 0xaa;
    let mut fsinfo = [0u8; 512];
    fsinfo[0..4].copy_from_slice(&0x4161_5252u32.to_le_bytes());
    fsinfo[484..488].copy_from_slice(&0x6141_7272u32.to_le_bytes());
    fsinfo[488..492].copy_from_slice(&(clusters - 1).to_le_bytes());
    fsinfo[492..496].copy_from_slice(&3u32.to_le_bytes());
    fsinfo[508..512].copy_from_slice(&0xaa55_0000u32.to_le_bytes());
    let sec = |n: u32| base + u64::from(n) * u64::from(bps);
    // Reserved region (incl. sector padding beyond 512 B) starts zeroed.
    cache.zero(dev, base, u64::from(reserved) * u64::from(bps))?;
    for (s, data) in [(0, &boot), (1, &fsinfo), (6, &boot), (7, &fsinfo)] {
        cache.write(dev, sec(s), data)?;
    }
    // Both FATs.
    let fat_bytes = u64::from(fat_sectors) * u64::from(bps);
    let fat0 = sec(reserved);
    cache.flush(dev)?;
    zero_range(dev, &mut cache, fat0, 2 * fat_bytes)?;
    let mut head = [0u8; 12];
    head[0..4].copy_from_slice(&0x0fff_fff8u32.to_le_bytes());
    head[4..8].copy_from_slice(&0x0fff_ffffu32.to_le_bytes());
    head[8..12].copy_from_slice(&FAT_EOC.to_le_bytes());
    cache.write(dev, fat0, &head)?;
    cache.write(dev, fat0 + fat_bytes, &head)?;
    // Root directory cluster.
    let data_start = fat0 + 2 * fat_bytes;
    cache.zero(dev, data_start, u64::from(cluster_bytes))?;
    cache.flush(dev)?;
    dev.flush()?;
    Ok(FormatInfo {
        bytes_per_sector: bps,
        cluster_bytes,
        clusters,
        fat_sectors,
        reserved_sectors: reserved,
    })
}

/// Zero `[off, off+len)` using direct 64 KiB writes for the aligned middle.
fn zero_range(dev: &mut impl BlockDevice, cache: &mut BlockCache, off: u64, len: u64) -> FsResult<()> {
    let end = off + len;
    let head_end = off.next_multiple_of(CACHE_BLOCK as u64).min(end);
    cache.zero(dev, off, head_end - off)?;
    let mid_end = (end / CACHE_BLOCK as u64) * CACHE_BLOCK as u64;
    if mid_end > head_end {
        cache.invalidate(dev, head_end, mid_end - head_end)?;
        let zeros = vec![0u8; 64 << 10];
        let bs = dev.block_size() as u64;
        let mut cur = head_end;
        while cur < mid_end {
            let n = (mid_end - cur).min(zeros.len() as u64) as usize;
            dev.write_blocks(cur / bs, &zeros[..n])?;
            cur += n as u64;
        }
    }
    if end > mid_end.max(head_end) {
        let start = mid_end.max(head_end);
        cache.zero(dev, start, end - start)?;
    }
    Ok(())
}

/// Locate a FAT32 volume on `dev`: a superfloppy boot sector at LBA 0 or the
/// first MBR partition of type `0x0B`/`0x0C`. `Ok(None)` = blank first 4 KiB.
pub fn probe(dev: &mut impl BlockDevice) -> FsResult<Option<u64>> {
    let mut first = vec![0u8; CACHE_BLOCK.max(dev.block_size())];
    let bs = dev.block_size();
    let n = first.len().min((dev.num_blocks() as usize).saturating_mul(bs));
    dev.read_blocks(0, &mut first[..n])?;
    if first.iter().all(|&b| b == 0) {
        return Ok(None);
    }
    let Some(sector0) = first.first_chunk::<512>() else {
        return Err(FsError::NotFat32);
    };
    if is_fat32_boot(sector0) {
        return Ok(Some(0));
    }
    if sector0[510] == 0x55 && sector0[511] == 0xaa {
        let (entries, _) = sector0[446..510].as_chunks::<16>();
        for e in entries {
            if matches!(e[4], 0x0b | 0x0c) {
                let lba = u32::from_le_bytes([e[8], e[9], e[10], e[11]]);
                return Ok(Some(u64::from(lba) * bs as u64));
            }
        }
    }
    Err(FsError::NotFat32)
}

fn is_fat32_boot(b: &[u8; 512]) -> bool {
    let bps = u16::from_le_bytes([b[11], b[12]]);
    let spc = b[13];
    b[510] == 0x55
        && b[511] == 0xaa
        && matches!(b[0], 0xeb | 0xe9)
        && matches!(bps, 512 | 1024 | 2048 | 4096)
        && spc != 0
        && spc.is_power_of_two()
        && u16::from_le_bytes([b[14], b[15]]) != 0
        && b[16] != 0
        && u16::from_le_bytes([b[17], b[18]]) == 0
        && u16::from_le_bytes([b[22], b[23]]) == 0
        && u32::from_le_bytes(b[36..40].try_into().unwrap()) != 0
}

// ---------------------------------------------------------------------------
// Volume
// ---------------------------------------------------------------------------

#[cold]
#[inline(never)]
fn stale_node() -> ! {
    panic!("fat32: stale node")
}

impl<D: BlockDevice> Fat32<D> {
    /// Live node `ni` (handles keep their node alive; a miss is a driver bug).
    #[inline]
    fn node(&self, ni: usize) -> &Node {
        match self.nodes.get(ni) {
            Some(Some(n)) => n,
            _ => stale_node(),
        }
    }

    #[inline]
    fn node_mut(&mut self, ni: usize) -> &mut Node {
        match self.nodes.get_mut(ni) {
            Some(Some(n)) => n,
            _ => stale_node(),
        }
    }

    /// Mount the FAT32 volume starting at device byte offset `base`.
    pub fn mount(mut dev: D, base: u64) -> Result<Self, (D, FsError)> {
        let mut cache = BlockCache::new();
        let mut b = [0u8; 512];
        if let Err(e) = cache.read(&mut dev, base, &mut b) {
            return Err((dev, e.into()));
        }
        if !is_fat32_boot(&b) {
            return Err((dev, FsError::NotFat32));
        }
        let bps = u32::from(u16::from_le_bytes([b[11], b[12]]));
        let spc = u32::from(b[13]);
        let reserved = u32::from(u16::from_le_bytes([b[14], b[15]]));
        let num_fats = u32::from(b[16]);
        let tot16 = u32::from(u16::from_le_bytes([b[19], b[20]]));
        let tot32 = u32::from_le_bytes(b[32..36].try_into().unwrap());
        let total_sectors = if tot16 != 0 { tot16 } else { tot32 };
        let fat_sectors = u32::from_le_bytes(b[36..40].try_into().unwrap());
        let root_cluster = u32::from_le_bytes(b[44..48].try_into().unwrap());
        let fsinfo_sec = u32::from(u16::from_le_bytes([b[48], b[49]]));
        let data_sectors = total_sectors.saturating_sub(reserved + num_fats * fat_sectors);
        let total_clusters = (data_sectors / spc).min((fat_sectors * bps / 4).saturating_sub(2));
        let vol_end = base + u64::from(total_sectors) * u64::from(bps);
        if vol_end > dev.num_blocks() * dev.block_size() as u64 || total_clusters == 0 {
            return Err((dev, FsError::NotFat32));
        }
        let fat_start = base + u64::from(reserved) * u64::from(bps);
        let fat_bytes = u64::from(fat_sectors) * u64::from(bps);
        let mut fs = Self {
            dev,
            cache,
            cluster_bytes: bps * spc,
            fat_start,
            fat_bytes,
            num_fats,
            data_start: fat_start + u64::from(num_fats) * fat_bytes,
            total_clusters,
            root_cluster,
            fsinfo_off: None,
            free_count: u32::MAX,
            next_free: 2,
            fsinfo_dirty: false,
            nodes: Vec::new(),
            handles: Vec::new(),
        };
        if fsinfo_sec != 0 && fsinfo_sec != 0xffff && fsinfo_sec < reserved {
            let off = base + u64::from(fsinfo_sec) * u64::from(bps);
            let mut fi = [0u8; 512];
            if fs.cache.read(&mut fs.dev, off, &mut fi).is_ok()
                && u32::from_le_bytes(fi[0..4].try_into().unwrap()) == 0x4161_5252
                && u32::from_le_bytes(fi[484..488].try_into().unwrap()) == 0x6141_7272
            {
                fs.fsinfo_off = Some(off);
                let free = u32::from_le_bytes(fi[488..492].try_into().unwrap());
                let next = u32::from_le_bytes(fi[492..496].try_into().unwrap());
                if free <= fs.total_clusters {
                    fs.free_count = free;
                }
                if fs.valid_cluster(next) {
                    fs.next_free = next;
                }
            }
        }
        if !fs.valid_cluster(root_cluster) {
            return Err((fs.dev, FsError::NotFat32));
        }
        Ok(fs)
    }

    pub fn device(&mut self) -> &mut D {
        &mut self.dev
    }

    /// Flush the cache and return the device.
    pub fn unmount(mut self) -> (D, FsResult<()>) {
        let res = self.sync();
        let Self { dev, .. } = self;
        (dev, res)
    }

    pub fn cluster_bytes(&self) -> u32 {
        self.cluster_bytes
    }

    pub fn free_clusters(&self) -> Option<u32> {
        (self.free_count != u32::MAX).then_some(self.free_count)
    }

    /// Write back dirty cache blocks + FSInfo (no device flush).
    ///
    /// File writes ([`Self::write_at`]) leave the blocks they dirty (the
    /// directory entry's size and mtime, FAT chains, FSInfo, partial data
    /// blocks) in the cache; callers write back at their boundaries, and
    /// [`Self::sync`] does so before the device flush. Between boundaries at
    /// most [`crate::cache::CACHE_SLOTS`] blocks are dirty: eviction writes
    /// the least recently used one back.
    pub fn writeback(&mut self) -> FsResult<()> {
        if self.fsinfo_dirty {
            if let Some(off) = self.fsinfo_off {
                let mut v = [0u8; 8];
                v[0..4].copy_from_slice(&self.free_count.to_le_bytes());
                v[4..8].copy_from_slice(&self.next_free.to_le_bytes());
                self.cache.write(&mut self.dev, off + 488, &v)?;
            }
            self.fsinfo_dirty = false;
        }
        self.cache.flush(&mut self.dev)?;
        Ok(())
    }

    /// `fsync`: write back everything, then NVMe `Flush`.
    pub fn sync(&mut self) -> FsResult<()> {
        self.writeback()?;
        self.dev.flush()?;
        Ok(())
    }

    /// Anything [`Self::writeback`] would write.
    pub fn is_dirty(&self) -> bool {
        self.fsinfo_dirty || self.cache.is_dirty()
    }

    /// Dirty cache blocks (at most [`crate::cache::CACHE_SLOTS`]).
    pub fn dirty_blocks(&self) -> usize {
        self.cache.dirty_blocks()
    }

    /// Drop cached blocks overlapping a raw device range written behind our back.
    pub fn invalidate_raw(&mut self, off: u64, len: u64) -> FsResult<()> {
        self.cache.invalidate(&mut self.dev, off, len)?;
        Ok(())
    }

    pub fn cache_stats(&self) -> (u64, u64, u64) {
        (self.cache.hits, self.cache.misses, self.cache.writebacks)
    }

    // --- FAT access ---------------------------------------------------------

    #[inline]
    fn valid_cluster(&self, c: u32) -> bool {
        c >= 2 && c < self.total_clusters + 2
    }

    fn fat_get(&mut self, c: u32) -> FsResult<u32> {
        let mut b = [0u8; 4];
        self.cache.read(&mut self.dev, self.fat_start + u64::from(c) * 4, &mut b)?;
        Ok(u32::from_le_bytes(b) & FAT_MASK)
    }

    fn fat_set(&mut self, c: u32, v: u32) -> FsResult<()> {
        let off = u64::from(c) * 4;
        let mut b = [0u8; 4];
        self.cache.read(&mut self.dev, self.fat_start + off, &mut b)?;
        let old = u32::from_le_bytes(b);
        let new = (old & !FAT_MASK) | (v & FAT_MASK);
        for i in 0..u64::from(self.num_fats) {
            self.cache
                .write(&mut self.dev, self.fat_start + i * self.fat_bytes + off, &new.to_le_bytes())?;
        }
        Ok(())
    }

    #[inline]
    fn is_eoc(v: u32) -> bool {
        v >= 0x0fff_fff8 || v < 2 || v == FAT_BAD
    }

    #[inline]
    fn cluster_off(&self, c: u32) -> u64 {
        self.data_start + u64::from(c - 2) * u64::from(self.cluster_bytes)
    }

    /// Allocate one free cluster (next-fit from `hint`), mark it EOC.
    fn alloc_cluster(&mut self, hint: u32) -> FsResult<u32> {
        if self.free_count == 0 {
            return Err(FsError::NoSpace);
        }
        let end = self.total_clusters + 2;
        let start = if self.valid_cluster(hint) { hint } else { self.next_free };
        let mut c = if self.valid_cluster(start) { start } else { 2 };
        let mut scanned = 0u32;
        while scanned < self.total_clusters {
            // Scan the rest of this cached 4 KiB FAT block in one borrow.
            let key = (self.fat_start + u64::from(c) * 4) & !(CACHE_BLOCK as u64 - 1);
            let stop = (((key + CACHE_BLOCK as u64 - self.fat_start) / 4) as u32).min(end);
            let fat_start = self.fat_start;
            let blk = self.cache.block(&mut self.dev, key)?;
            let found = (c..stop).find(|&x| {
                let p = (fat_start + u64::from(x) * 4 - key) as usize;
                u32::from_le_bytes(blk[p..p + 4].try_into().unwrap()) & FAT_MASK == 0
            });
            if let Some(f) = found {
                self.fat_set(f, FAT_EOC)?;
                if self.free_count != u32::MAX {
                    self.free_count -= 1;
                }
                self.next_free = if f + 1 < end { f + 1 } else { 2 };
                self.fsinfo_dirty = true;
                return Ok(f);
            }
            scanned += stop - c;
            c = if stop >= end { 2 } else { stop };
        }
        Err(FsError::NoSpace)
    }

    fn free_chain(&mut self, mut c: u32) -> FsResult<()> {
        let mut guard = 0u32;
        while self.valid_cluster(c) && guard <= self.total_clusters {
            let next = self.fat_get(c)?;
            self.fat_set(c, 0)?;
            if self.free_count != u32::MAX {
                self.free_count += 1;
            }
            self.fsinfo_dirty = true;
            if Self::is_eoc(next) {
                break;
            }
            c = next;
            guard += 1;
        }
        Ok(())
    }

    /// Cluster number of the `index`-th cluster of the chain starting at `first`.
    fn nth_cluster(&mut self, first: u32, index: u32) -> FsResult<Option<u32>> {
        let mut c = first;
        for _ in 0..index {
            if !self.valid_cluster(c) {
                return Ok(None);
            }
            let n = self.fat_get(c)?;
            if Self::is_eoc(n) {
                return Ok(None);
            }
            c = n;
        }
        Ok(self.valid_cluster(c).then_some(c))
    }

    // --- Directory scanning ---------------------------------------------------

    fn dir_first(&self, dir: u32) -> u32 {
        if dir == 0 { self.root_cluster } else { dir }
    }

    /// Byte offset of entry `index` in directory `dir`, allocating (zeroed)
    /// clusters past the end when `extend`.
    fn dirent_off(&mut self, dir: u32, index: u32, extend: bool) -> FsResult<Option<u64>> {
        let per_cluster = self.cluster_bytes / DIRENT as u32;
        let ci = index / per_cluster;
        let mut c = self.dir_first(dir);
        for _ in 0..ci {
            let n = self.fat_get(c)?;
            if Self::is_eoc(n) {
                if !extend {
                    return Ok(None);
                }
                let fresh = self.alloc_cluster(c + 1)?;
                let (off, cb) = (self.cluster_off(fresh), u64::from(self.cluster_bytes));
                self.cache.zero(&mut self.dev, off, cb)?;
                self.fat_set(c, fresh)?;
                c = fresh;
            } else {
                c = n;
            }
        }
        Ok(Some(self.cluster_off(c) + u64::from(index % per_cluster) * DIRENT))
    }

    fn read_dirent(&mut self, off: u64) -> FsResult<[u8; 32]> {
        let mut raw = [0u8; 32];
        self.cache.read(&mut self.dev, off, &mut raw)?;
        Ok(raw)
    }

    /// Walk directory `dir`; `visit(found)` returns `true` to stop. Also
    /// reports, via `free_run`, the first run of `need` free slots.
    fn scan_dir(
        &mut self,
        dir: u32,
        need: u32,
        mut visit: impl FnMut(&Found) -> bool,
    ) -> FsResult<(Option<Found>, Option<u32>, u32)> {
        let per_cluster = self.cluster_bytes / DIRENT as u32;
        let mut c = self.dir_first(dir);
        let mut index = 0u32;
        let mut lfn: Vec<u16> = Vec::new();
        let mut lfn_sum = 0u8;
        let mut lfn_start = 0u32;
        let mut lfn_next = 0u8;
        let mut run_start = 0u32;
        let mut run_len = 0u32;
        let mut free_at: Option<u32> = None;
        let mut guard = 0u32;
        loop {
            let base = self.cluster_off(c);
            for k in 0..per_cluster {
                let raw = self.read_dirent(base + u64::from(k) * DIRENT)?;
                let idx = index + k;
                if raw[0] == 0x00 {
                    // End of directory: every following slot is free.
                    if free_at.is_none() {
                        free_at = Some(if run_len > 0 { run_start } else { idx });
                    }
                    return Ok((None, free_at, idx));
                }
                if raw[0] == 0xe5 {
                    if run_len == 0 {
                        run_start = idx;
                    }
                    run_len += 1;
                    if run_len >= need && free_at.is_none() {
                        free_at = Some(run_start);
                    }
                    lfn.clear();
                    continue;
                }
                run_len = 0;
                if raw[11] & 0x3f == ATTR_LFN {
                    let ord = raw[0];
                    let seq = ord & 0x1f;
                    if ord & 0x40 != 0 {
                        lfn.clear();
                        lfn.resize(usize::from(seq) * 13, 0xffff);
                        lfn_sum = raw[13];
                        lfn_start = idx;
                        lfn_next = seq;
                    }
                    if seq == 0 || seq != lfn_next || raw[13] != lfn_sum || lfn.is_empty() {
                        lfn.clear();
                        continue;
                    }
                    let at = usize::from(seq - 1) * 13;
                    let mut units = [0u16; 13];
                    for (j, p) in [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30].iter().enumerate() {
                        units[j] = u16::from_le_bytes([raw[*p], raw[*p + 1]]);
                    }
                    lfn[at..at + 13].copy_from_slice(&units);
                    lfn_next = seq - 1;
                    continue;
                }
                if raw[11] & ATTR_VOLUME_ID != 0 {
                    lfn.clear();
                    continue;
                }
                let sfn: [u8; 11] = raw[..11].try_into().unwrap();
                let name = if !lfn.is_empty() && lfn_next == 0 && lfn_checksum(&sfn) == lfn_sum {
                    let end = lfn.iter().position(|&u| u == 0 || u == 0xffff).unwrap_or(lfn.len());
                    String::from_utf16_lossy(&lfn[..end])
                } else {
                    lfn_start = idx;
                    short_display(&raw)
                };
                let first_index = if lfn.is_empty() { idx } else { lfn_start };
                lfn.clear();
                let found = Found {
                    loc: Some(Loc { dir, index: idx }),
                    first_index,
                    raw,
                    name,
                };
                if visit(&found) {
                    return Ok((Some(found), free_at, idx + 1));
                }
            }
            index += per_cluster;
            let n = self.fat_get(c)?;
            if Self::is_eoc(n) || guard > self.total_clusters {
                if free_at.is_none() && run_len > 0 {
                    free_at = Some(run_start);
                }
                return Ok((None, free_at, index));
            }
            c = n;
            guard += 1;
        }
    }

    fn find(&mut self, dir: u32, name: &str) -> FsResult<Option<Found>> {
        let (f, _, _) = self.scan_dir(dir, 1, |f| {
            !(f.name == "." || f.name == "..") && names_equal(&f.name, name)
        })?;
        Ok(f)
    }

    fn root_found(&self) -> Found {
        let mut raw = [0u8; 32];
        raw[11] = ATTR_DIRECTORY;
        raw[20..22].copy_from_slice(&((self.root_cluster >> 16) as u16).to_le_bytes());
        raw[26..28].copy_from_slice(&(self.root_cluster as u16).to_le_bytes());
        Found {
            loc: None,
            first_index: 0,
            raw,
            name: String::new(),
        }
    }

    /// Resolve `path` (relative to root) to its directory entry.
    fn resolve(&mut self, path: &str) -> FsResult<Found> {
        let mut stack: Vec<Found> = vec![self.root_found()];
        for comp in components(path) {
            if comp == ".." {
                if stack.len() > 1 {
                    stack.pop();
                }
                continue;
            }
            let cur = stack.last().unwrap();
            if !cur.is_dir() {
                return Err(FsError::NotDir);
            }
            let dir = cur.cluster();
            let dir = if dir == self.root_cluster { 0 } else { dir };
            match self.find(dir, comp)? {
                Some(f) => stack.push(f),
                None => return Err(FsError::NotFound),
            }
        }
        Ok(stack.pop().unwrap())
    }

    /// Resolve the parent directory of `path`; returns `(dir_cluster, leaf)`.
    fn resolve_parent<'p>(&mut self, path: &'p str) -> FsResult<(u32, &'p str)> {
        let (parent, leaf) = split_parent(path);
        if leaf.is_empty() || leaf == "." || leaf == ".." {
            return Err(FsError::Invalid);
        }
        let p = self.resolve(parent)?;
        if !p.is_dir() {
            return Err(FsError::NotDir);
        }
        let c = p.cluster();
        Ok((if p.loc.is_none() || c == self.root_cluster { 0 } else { c }, leaf))
    }

    // --- Directory mutation ---------------------------------------------------

    fn write_entry_at(&mut self, dir: u32, index: u32, raw: &[u8; 32]) -> FsResult<()> {
        let off = self.dirent_off(dir, index, true)?.ok_or(FsError::Io)?;
        self.cache.write(&mut self.dev, off, raw)?;
        Ok(())
    }

    /// Insert `name` into `dir` with SFN template `tmpl` (name/ntres filled
    /// here). Returns the SFN entry location.
    fn insert_entry(&mut self, dir: u32, name: &str, mut tmpl: [u8; 32]) -> FsResult<Loc> {
        valid_lfn_name(name)?;
        let exact = exact_short_name(name);
        let units: Vec<u16> = name.encode_utf16().collect();
        let lfn_count = if exact.is_some() { 0 } else { units.len().div_ceil(13) as u32 };
        let need = lfn_count + 1;

        // Collect existing short names to pick a unique `~N` tail; also detect duplicates.
        let mut shorts: Vec<[u8; 11]> = Vec::new();
        let mut dup = false;
        let (_, free_at, end_index) = self.scan_dir(dir, need, |f| {
            shorts.push(f.raw[..11].try_into().unwrap());
            if names_equal(&f.name, name) {
                dup = true;
                return true;
            }
            false
        })?;
        if dup {
            return Err(FsError::Exists);
        }
        let (sfn, ntres) = match exact {
            Some((s, nt)) if !shorts.contains(&s) => (s, nt),
            Some(_) => return Err(FsError::Exists),
            None => {
                let (base, blen, ext, _) = short_basis(name);
                let mut chosen = None;
                for n in 1..1_000_000u32 {
                    let mut tail = [0u8; 8];
                    let mut t = n;
                    let mut tl = 0;
                    while t > 0 {
                        tail[tl] = b'0' + (t % 10) as u8;
                        t /= 10;
                        tl += 1;
                    }
                    let keep = blen.min(8 - (tl + 1));
                    let mut s = [b' '; 11];
                    s[..keep].copy_from_slice(&base[..keep]);
                    s[keep] = b'~';
                    for j in 0..tl {
                        s[keep + 1 + j] = tail[tl - 1 - j];
                    }
                    s[8..11].copy_from_slice(&ext);
                    if !shorts.contains(&s) {
                        chosen = Some(s);
                        break;
                    }
                }
                (chosen.ok_or(FsError::NoSpace)?, 0)
            }
        };
        tmpl[..11].copy_from_slice(&sfn);
        tmpl[12] = ntres;

        let start = free_at.unwrap_or(end_index);
        let sum = lfn_checksum(&sfn);
        for i in 0..lfn_count {
            let seq = lfn_count - i; // descending
            let mut e = [0u8; 32];
            e[0] = seq as u8 | if i == 0 { 0x40 } else { 0 };
            e[11] = ATTR_LFN;
            e[13] = sum;
            let at = (seq as usize - 1) * 13;
            for (j, p) in [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30].iter().enumerate() {
                let u = match units.get(at + j) {
                    Some(&u) => u,
                    None if at + j == units.len() => 0,
                    None => 0xffff,
                };
                e[*p..*p + 2].copy_from_slice(&u.to_le_bytes());
            }
            self.write_entry_at(dir, start + i, &e)?;
        }
        let loc = Loc {
            dir,
            index: start + lfn_count,
        };
        self.write_entry_at(dir, loc.index, &tmpl)?;
        Ok(loc)
    }

    /// Mark the entries `[first_index, loc.index]` deleted.
    fn remove_entries(&mut self, loc: Loc, first_index: u32) -> FsResult<()> {
        for i in first_index..=loc.index {
            if let Some(off) = self.dirent_off(loc.dir, i, false)? {
                self.cache.write(&mut self.dev, off, &[0xe5])?;
            }
        }
        Ok(())
    }

    /// Rewrite an entry in place. An unchanged entry (same size, and an
    /// mtime in the same 2 s FAT tick) leaves its block clean.
    fn update_entry(&mut self, loc: Loc, f: impl FnOnce(&mut [u8; 32])) -> FsResult<()> {
        let off = self.dirent_off(loc.dir, loc.index, false)?.ok_or(FsError::Io)?;
        let old = self.read_dirent(off)?;
        let mut raw = old;
        f(&mut raw);
        if raw != old {
            self.cache.write(&mut self.dev, off, &raw)?;
        }
        Ok(())
    }

    fn new_dirent(attr: u8, cluster: u32, now_ns: u64) -> [u8; 32] {
        let (date, time, tenths) = fat_timestamp(now_ns);
        let mut raw = [0u8; 32];
        raw[11] = attr;
        raw[13] = tenths;
        raw[14..16].copy_from_slice(&time.to_le_bytes());
        raw[16..18].copy_from_slice(&date.to_le_bytes());
        raw[18..20].copy_from_slice(&date.to_le_bytes());
        raw[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
        raw[22..24].copy_from_slice(&time.to_le_bytes());
        raw[24..26].copy_from_slice(&date.to_le_bytes());
        raw[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
        raw
    }

    fn stat_of(&self, f: &Found) -> Stat {
        let r = &f.raw;
        let wtime = u16::from_le_bytes([r[22], r[23]]);
        let wdate = u16::from_le_bytes([r[24], r[25]]);
        let ctime = u16::from_le_bytes([r[14], r[15]]);
        let cdate = u16::from_le_bytes([r[16], r[17]]);
        let adate = u16::from_le_bytes([r[18], r[19]]);
        let mtime_ns = unix_ns_from_fat(wdate, wtime);
        Stat {
            is_dir: f.is_dir(),
            size: if f.is_dir() { 0 } else { u64::from(f.size()) },
            ino: f
                .loc
                .map_or(1, |l| (u64::from(self.dir_first(l.dir)) << 32) | u64::from(l.index)),
            mtime_ns,
            ctime_ns: unix_ns_from_fat(cdate, ctime).max(mtime_ns.min(1)),
            atime_ns: unix_ns_from_fat(adate, 0),
            read_only: r[11] & ATTR_READ_ONLY != 0,
        }
    }

    // --- Public path API --------------------------------------------------------

    pub fn stat(&mut self, path: &str) -> FsResult<Stat> {
        let f = self.resolve(path)?;
        let mut st = self.stat_of(&f);
        // Open nodes may hold newer size / mtime than the cached entry.
        if let Some(loc) = f.loc {
            if let Some(n) = self.nodes.iter().flatten().find(|n| n.loc == loc && !n.unlinked) {
                st.size = u64::from(n.size);
                st.mtime_ns = st.mtime_ns.max(n.mtime_ns);
            }
        }
        Ok(st)
    }

    pub fn exists(&mut self, path: &str) -> bool {
        self.resolve(path).is_ok()
    }

    pub fn read_dir(&mut self, path: &str) -> FsResult<Vec<DirEntry>> {
        let d = self.resolve(path)?;
        if !d.is_dir() {
            return Err(FsError::NotDir);
        }
        let c = d.cluster();
        let dir = if d.loc.is_none() || c == self.root_cluster { 0 } else { c };
        let root = self.root_cluster;
        let mut out = Vec::new();
        self.scan_dir(dir, 1, |f| {
            if f.name != "." && f.name != ".." {
                let loc = f.loc.unwrap();
                out.push(DirEntry {
                    name: f.name.clone(),
                    is_dir: f.is_dir(),
                    size: if f.is_dir() { 0 } else { u64::from(f.size()) },
                    ino: (u64::from(if loc.dir == 0 { root } else { loc.dir }) << 32) | u64::from(loc.index),
                });
            }
            false
        })?;
        for e in &mut out {
            let loc = Loc {
                dir: if (e.ino >> 32) as u32 == root { 0 } else { (e.ino >> 32) as u32 },
                index: e.ino as u32,
            };
            if let Some(n) = self.nodes.iter().flatten().find(|n| n.loc == loc && !n.unlinked) {
                e.size = u64::from(n.size);
            }
        }
        Ok(out)
    }

    pub fn mkdir(&mut self, path: &str, now_ns: u64) -> FsResult<()> {
        let (dir, leaf) = self.resolve_parent(path)?;
        if self.find(dir, leaf)?.is_some() {
            return Err(FsError::Exists);
        }
        let c = self.alloc_cluster(self.next_free)?;
        let off = self.cluster_off(c);
        self.cache.zero(&mut self.dev, off, u64::from(self.cluster_bytes))?;
        let mut dot = Self::new_dirent(ATTR_DIRECTORY, c, now_ns);
        dot[..11].copy_from_slice(b".          ");
        let mut dotdot = Self::new_dirent(ATTR_DIRECTORY, dir, now_ns);
        dotdot[..11].copy_from_slice(b"..         ");
        self.cache.write(&mut self.dev, off, &dot)?;
        self.cache.write(&mut self.dev, off + DIRENT, &dotdot)?;
        let tmpl = Self::new_dirent(ATTR_DIRECTORY, c, now_ns);
        if let Err(e) = self.insert_entry(dir, leaf, tmpl) {
            let _ = self.free_chain(c);
            return Err(e);
        }
        Ok(())
    }

    /// `mkdir -p`.
    pub fn mkdir_all(&mut self, path: &str, now_ns: u64) -> FsResult<()> {
        let mut prefix = String::new();
        for comp in components(path) {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(comp);
            match self.resolve(&prefix) {
                Ok(f) if f.is_dir() => {}
                Ok(_) => return Err(FsError::NotDir),
                Err(FsError::NotFound) => self.mkdir(&prefix, now_ns)?,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn dir_is_empty(&mut self, cluster: u32) -> FsResult<bool> {
        let (f, _, _) = self.scan_dir(cluster, 1, |f| f.name != "." && f.name != "..")?;
        Ok(f.is_none())
    }

    pub fn rmdir(&mut self, path: &str) -> FsResult<()> {
        let f = self.resolve(path)?;
        let Some(loc) = f.loc else {
            return Err(FsError::Busy);
        };
        if !f.is_dir() {
            return Err(FsError::NotDir);
        }
        if !self.dir_is_empty(f.cluster())? {
            return Err(FsError::NotEmpty);
        }
        self.remove_entries(loc, f.first_index)?;
        self.free_chain(f.cluster())
    }

    pub fn unlink(&mut self, path: &str) -> FsResult<()> {
        let f = self.resolve(path)?;
        let Some(loc) = f.loc else {
            return Err(FsError::IsDir);
        };
        if f.is_dir() {
            return Err(FsError::IsDir);
        }
        self.remove_entries(loc, f.first_index)?;
        let mut first = f.cluster();
        if let Some(n) = self.nodes.iter_mut().flatten().find(|n| n.loc == loc && !n.unlinked) {
            // Keep data alive for open handles; freed on last close.
            n.unlinked = true;
            first = 0;
        }
        if first != 0 {
            self.free_chain(first)?;
        }
        Ok(())
    }

    /// `rm -r` style removal.
    pub fn remove_all(&mut self, path: &str) -> FsResult<()> {
        let f = self.resolve(path)?;
        if !f.is_dir() {
            return self.unlink(path);
        }
        for e in self.read_dir(path)? {
            let child = if path.is_empty() { e.name.clone() } else { alloc::format!("{path}/{}", e.name) };
            self.remove_all(&child)?;
        }
        if f.loc.is_none() { Ok(()) } else { self.rmdir(path) }
    }

    pub fn rename(&mut self, from: &str, to: &str, now_ns: u64) -> FsResult<()> {
        let src = self.resolve(from)?;
        let Some(src_loc) = src.loc else {
            return Err(FsError::Busy);
        };
        let from_n: String = components(from).collect::<Vec<_>>().join("/");
        let to_n: String = components(to).collect::<Vec<_>>().join("/");
        if from_n.eq_ignore_ascii_case(&to_n) && from_n == to_n {
            return Ok(());
        }
        if src.is_dir() && to_n.len() > from_n.len() && to_n.as_bytes()[from_n.len()] == b'/'
            && to_n[..from_n.len()].eq_ignore_ascii_case(&from_n)
        {
            return Err(FsError::Invalid);
        }
        let (dst_dir, leaf) = self.resolve_parent(to)?;
        valid_lfn_name(leaf)?;
        if let Some(existing) = self.find(dst_dir, leaf)? {
            let same = existing.loc == Some(src_loc);
            if !same {
                match (src.is_dir(), existing.is_dir()) {
                    (false, true) => return Err(FsError::IsDir),
                    (true, false) => return Err(FsError::NotDir),
                    (true, true) => {
                        if !self.dir_is_empty(existing.cluster())? {
                            return Err(FsError::NotEmpty);
                        }
                        self.rmdir(&to_n)?;
                    }
                    (false, false) => self.unlink(&to_n)?,
                }
            }
        }
        // Re-read the source (its slots may have moved when `to` was removed).
        let src = self.resolve(from)?;
        let src_loc = src.loc.unwrap();
        let mut tmpl = src.raw;
        let (date, time, _) = fat_timestamp(now_ns);
        tmpl[18..20].copy_from_slice(&date.to_le_bytes());
        let _ = time;
        // Remove first so a case-only rename in the same directory succeeds.
        self.remove_entries(src_loc, src.first_index)?;
        let new_loc = match self.insert_entry(dst_dir, leaf, tmpl) {
            Ok(l) => l,
            Err(e) => {
                // Restore the original entries' first bytes on failure.
                let raw = src.raw;
                self.write_entry_at(src_loc.dir, src_loc.index, &raw)?;
                return Err(e);
            }
        };
        if src.is_dir() && dst_dir != src_loc.dir {
            let c = src.cluster();
            let parent = dst_dir;
            let off = self.cluster_off(c) + DIRENT;
            let mut dd = self.read_dirent(off)?;
            if &dd[..2] == b".." {
                dd[20..22].copy_from_slice(&((parent >> 16) as u16).to_le_bytes());
                dd[26..28].copy_from_slice(&(parent as u16).to_le_bytes());
                self.cache.write(&mut self.dev, off, &dd)?;
            }
        }
        for n in self.nodes.iter_mut().flatten() {
            if n.loc == src_loc && !n.unlinked {
                n.loc = new_loc;
            }
        }
        Ok(())
    }

    // --- Files ------------------------------------------------------------------

    pub fn open(&mut self, path: &str, flags: OpenFlags, now_ns: u64) -> FsResult<Opened> {
        let found = match self.resolve(path) {
            Ok(f) => {
                if flags.create && flags.exclusive {
                    return Err(FsError::Exists);
                }
                f
            }
            Err(FsError::NotFound) if flags.create && !flags.directory => {
                let (dir, leaf) = self.resolve_parent(path)?;
                let tmpl = Self::new_dirent(ATTR_ARCHIVE, 0, now_ns);
                self.insert_entry(dir, leaf, tmpl)?;
                self.resolve(path)?
            }
            Err(e) => return Err(e),
        };
        if found.is_dir() {
            if flags.write || flags.truncate {
                return Err(FsError::IsDir);
            }
            return Ok(Opened::Dir);
        }
        if flags.directory {
            return Err(FsError::NotDir);
        }
        let loc = found.loc.ok_or(FsError::IsDir)?;
        let node = match self.nodes.iter().position(|n| n.as_ref().is_some_and(|n| n.loc == loc && !n.unlinked)) {
            Some(i) => i,
            None => {
                let st = self.stat_of(&found);
                let n = Node {
                    loc,
                    first_cluster: found.cluster(),
                    size: found.size(),
                    refs: 0,
                    unlinked: false,
                    cur_index: 0,
                    cur_cluster: found.cluster(),
                    mtime_ns: st.mtime_ns,
                    ctime_ns: st.ctime_ns,
                };
                match self.nodes.iter().position(Option::is_none) {
                    Some(i) => {
                        self.nodes[i] = Some(n);
                        i
                    }
                    None => {
                        self.nodes.push(Some(n));
                        self.nodes.len() - 1
                    }
                }
            }
        };
        let h = Handle {
            node: node as u32,
            write: flags.write,
            read: flags.read || !flags.write,
            append: flags.append,
        };
        let hid = match self.handles.iter().position(Option::is_none) {
            Some(i) => {
                self.handles[i] = Some(h);
                i
            }
            None if self.handles.len() < MAX_HANDLES => {
                self.handles.push(Some(h));
                self.handles.len() - 1
            }
            None => {
                self.release_node(node)?;
                return Err(FsError::Busy);
            }
        };
        self.node_mut(node).refs += 1;
        if flags.truncate && flags.write {
            self.set_len(hid as u32, 0, now_ns)?;
        }
        Ok(Opened::File(hid as u32))
    }

    fn release_node(&mut self, node: usize) -> FsResult<()> {
        let Some(n) = self.nodes[node].as_mut() else {
            return Ok(());
        };
        if n.refs > 0 {
            return Ok(());
        }
        let (unlinked, first) = (n.unlinked, n.first_cluster);
        self.nodes[node] = None;
        if unlinked && first != 0 {
            self.free_chain(first)?;
        }
        Ok(())
    }

    pub fn close(&mut self, h: u32) -> FsResult<()> {
        let hd = self
            .handles
            .get_mut(h as usize)
            .and_then(Option::take)
            .ok_or(FsError::BadHandle)?;
        let node = hd.node as usize;
        if let Some(n) = self.nodes[node].as_mut() {
            n.refs = n.refs.saturating_sub(1);
        }
        self.release_node(node)
    }

    /// Close every handle (stateless reset).
    pub fn close_all(&mut self) -> FsResult<()> {
        for h in 0..self.handles.len() {
            if self.handles[h].is_some() {
                self.close(h as u32)?;
            }
        }
        Ok(())
    }

    pub fn open_handles(&self) -> usize {
        self.handles.iter().flatten().count()
    }

    fn handle(&self, h: u32) -> FsResult<Handle> {
        self.handles
            .get(h as usize)
            .and_then(|x| *x)
            .ok_or(FsError::BadHandle)
    }

    pub fn handle_size(&self, h: u32) -> FsResult<u64> {
        let hd = self.handle(h)?;
        Ok(u64::from(self.node(hd.node as usize).size))
    }

    pub fn fstat(&mut self, h: u32) -> FsResult<Stat> {
        let hd = self.handle(h)?;
        let n = self.node(hd.node as usize);
        Ok(Stat {
            is_dir: false,
            size: u64::from(n.size),
            ino: (u64::from(self.dir_first(n.loc.dir)) << 32) | u64::from(n.loc.index),
            mtime_ns: n.mtime_ns,
            ctime_ns: n.ctime_ns,
            atime_ns: n.mtime_ns,
            read_only: false,
        })
    }

    /// Locate the cluster holding byte `pos` of node `ni`, optionally
    /// allocating clusters up to and including it.
    fn seek_cluster(&mut self, ni: usize, pos: u64, alloc: bool) -> FsResult<Option<u32>> {
        let cb = u64::from(self.cluster_bytes);
        let want = (pos / cb) as u32;
        let (mut idx, mut c, first) = {
            let n = self.node(ni);
            if n.first_cluster != 0 && n.cur_index <= want && self.valid_cluster(n.cur_cluster) {
                (n.cur_index, n.cur_cluster, n.first_cluster)
            } else {
                (0, n.first_cluster, n.first_cluster)
            }
        };
        if first == 0 {
            if !alloc {
                return Ok(None);
            }
            let fresh = self.alloc_cluster(self.next_free)?;
            let n = self.node_mut(ni);
            n.first_cluster = fresh;
            let loc = n.loc;
            self.update_entry(loc, |raw| {
                raw[20..22].copy_from_slice(&((fresh >> 16) as u16).to_le_bytes());
                raw[26..28].copy_from_slice(&(fresh as u16).to_le_bytes());
            })?;
            idx = 0;
            c = fresh;
        }
        while idx < want {
            let next = self.fat_get(c)?;
            let next = if Self::is_eoc(next) {
                if !alloc {
                    return Ok(None);
                }
                let fresh = self.alloc_cluster(c + 1)?;
                self.fat_set(c, fresh)?;
                fresh
            } else {
                next
            };
            c = next;
            idx += 1;
        }
        let n = self.node_mut(ni);
        n.cur_index = idx;
        n.cur_cluster = c;
        Ok(Some(c))
    }

    /// Transfer between a file region and `buf`, merging physically contiguous
    /// clusters; 4 KiB-aligned spans go straight to the device, and the
    /// direct spans of a fragmented chain are submitted together
    /// ([`BlockDevice::read_scatter`] / [`BlockDevice::write_scatter`]).
    fn file_io(&mut self, ni: usize, pos: u64, buf: IoBuf, write: bool) -> FsResult<()> {
        let mut batch = Scatter::new();
        let r = self.file_io_batched(ni, pos, buf, write, &mut batch);
        // Submit what was gathered even after an error: earlier spans may
        // already be accounted for (e.g. allocated clusters for a write).
        let flushed = self.flush_scatter(&mut batch, write);
        r.and(flushed)
    }

    fn file_io_batched(&mut self, ni: usize, mut pos: u64, buf: IoBuf, write: bool, batch: &mut Scatter) -> FsResult<()> {
        let cb = u64::from(self.cluster_bytes);
        let mut done = 0usize;
        while done < buf.len {
            let Some(mut c) = self.seek_cluster(ni, pos, write)? else {
                return Err(FsError::Io);
            };
            let in_cluster = pos % cb;
            let mut span = (cb - in_cluster).min((buf.len - done) as u64);
            let dev_off = self.cluster_off(c) + in_cluster;
            // Extend across physically contiguous clusters.
            while (done as u64 + span) < buf.len as u64 {
                let next = self.fat_get(c)?;
                let next = if Self::is_eoc(next) {
                    if !write {
                        break;
                    }
                    if self.valid_cluster(c + 1) && self.fat_get(c + 1)? == 0 {
                        self.fat_set(c + 1, FAT_EOC)?;
                        self.fat_set(c, c + 1)?;
                        if self.free_count != u32::MAX {
                            self.free_count -= 1;
                        }
                        self.fsinfo_dirty = true;
                        c + 1
                    } else {
                        break;
                    }
                } else {
                    next
                };
                if next != c + 1 {
                    break;
                }
                c = next;
                let n = self.node_mut(ni);
                n.cur_index += 1;
                n.cur_cluster = c;
                span += cb.min(buf.len as u64 - done as u64 - span);
            }
            self.data_io(dev_off, buf.sub(done, span as usize), write, batch)?;
            done += span as usize;
            pos += span;
        }
        Ok(())
    }

    /// Submit the gathered direct spans (one device batch).
    fn flush_scatter(&mut self, batch: &mut Scatter, write: bool) -> FsResult<()> {
        let n = core::mem::take(&mut batch.len);
        let Some(entries) = batch.entries.get(..n) else {
            return Err(FsError::Io);
        };
        if n == 0 {
            return Ok(());
        }
        if write {
            let mut reqs: [(u64, &[u8]); SCATTER_MAX] = [(0, &[]); SCATTER_MAX];
            for (r, &(lba, b)) in reqs.iter_mut().zip(entries) {
                // Write transfers only ever read through the pointer.
                *r = (lba, unsafe { b.as_slice() });
            }
            self.dev.write_scatter(reqs.get(..n).ok_or(FsError::Io)?)?;
        } else {
            let mut reqs: [(u64, &mut [u8]); SCATTER_MAX] = core::array::from_fn(|_| (0, &mut [][..]));
            for (r, &(lba, b)) in reqs.iter_mut().zip(entries) {
                // Disjoint sub-ranges of the caller's read buffer.
                *r = (lba, unsafe { b.as_mut_slice() });
            }
            self.dev.read_scatter(reqs.get_mut(..n).ok_or(FsError::Io)?)?;
        }
        Ok(())
    }

    fn cached_io(&mut self, off: u64, buf: IoBuf, write: bool) -> FsResult<()> {
        if write {
            self.cache.write(&mut self.dev, off, unsafe { buf.as_slice() })?;
        } else {
            self.cache.read(&mut self.dev, off, unsafe { buf.as_mut_slice() })?;
        }
        Ok(())
    }

    /// Partial 4 KiB blocks go through the cache now; the aligned middle is
    /// queued in `batch` (its cached copies written back and dropped first).
    /// Queued spans never share a 4 KiB block with any cached access, since
    /// clusters are disjoint and only whole blocks inside a span are queued.
    fn data_io(&mut self, off: u64, buf: IoBuf, write: bool, batch: &mut Scatter) -> FsResult<()> {
        let blk = CACHE_BLOCK as u64;
        let end = off + buf.len as u64;
        let mid_start = off.next_multiple_of(blk);
        let mid_end = end / blk * blk;
        if mid_end <= mid_start {
            return self.cached_io(off, buf, write);
        }
        let head = (mid_start - off) as usize;
        let mid = (mid_end - mid_start) as usize;
        if head > 0 {
            self.cached_io(off, buf.sub(0, head), write)?;
        }
        self.cache.invalidate(&mut self.dev, mid_start, mid as u64)?;
        let bs = self.dev.block_size() as u64;
        let m = buf.sub(head, mid);
        let lba = mid_start / bs;
        if !batch.merge(lba, m, bs) {
            if batch.len == SCATTER_MAX {
                self.flush_scatter(batch, write)?;
            }
            batch.push(lba, m);
        }
        if head + mid < buf.len {
            self.cached_io(mid_end, buf.sub(head + mid, buf.len - head - mid), write)?;
        }
        Ok(())
    }

    pub fn read_at(&mut self, h: u32, pos: u64, buf: &mut [u8]) -> FsResult<usize> {
        let hd = self.handle(h)?;
        if !hd.read {
            return Err(FsError::BadHandle);
        }
        let ni = hd.node as usize;
        let size = u64::from(self.node(ni).size);
        if pos >= size || buf.is_empty() {
            return Ok(0);
        }
        let n = ((size - pos) as usize).min(buf.len());
        self.file_io(ni, pos, IoBuf { ptr: buf.as_mut_ptr(), len: n }, false)?;
        Ok(n)
    }

    /// Write `data` at `pos` (or at EOF for append handles / `pos == None`).
    /// Returns `(bytes_written, end_offset)`.
    pub fn write_at(&mut self, h: u32, pos: Option<u64>, data: &[u8], now_ns: u64) -> FsResult<(usize, u64)> {
        let hd = self.handle(h)?;
        if !hd.write {
            return Err(FsError::BadHandle);
        }
        let ni = hd.node as usize;
        let size = u64::from(self.node(ni).size);
        let pos = if hd.append { size } else { pos.unwrap_or(size) };
        let end = pos.checked_add(data.len() as u64).ok_or(FsError::TooBig)?;
        if end > MAX_FILE_SIZE {
            return Err(FsError::TooBig);
        }
        if pos > size {
            self.zero_fill(ni, size, pos)?;
        }
        if !data.is_empty() {
            // Write transfers only ever read through the pointer.
            self.file_io(ni, pos, IoBuf { ptr: data.as_ptr() as *mut u8, len: data.len() }, true)?;
        }
        let new_size = size.max(end) as u32;
        self.touch(ni, new_size, now_ns)?;
        Ok((data.len(), end))
    }

    fn zero_fill(&mut self, ni: usize, from: u64, to: u64) -> FsResult<()> {
        let zeros = [0u8; 4096];
        let mut p = from;
        while p < to {
            let n = ((to - p) as usize).min(zeros.len());
            self.file_io(ni, p, IoBuf { ptr: zeros.as_ptr() as *mut u8, len: n }, true)?;
            p += n as u64;
        }
        Ok(())
    }

    fn touch(&mut self, ni: usize, new_size: u32, now_ns: u64) -> FsResult<()> {
        let n = self.node_mut(ni);
        n.size = new_size;
        n.mtime_ns = now_ns;
        let (loc, unlinked) = (n.loc, n.unlinked);
        if unlinked {
            return Ok(());
        }
        let (date, time, _) = fat_timestamp(now_ns);
        self.update_entry(loc, |raw| {
            raw[11] |= ATTR_ARCHIVE;
            raw[18..20].copy_from_slice(&date.to_le_bytes());
            raw[22..24].copy_from_slice(&time.to_le_bytes());
            raw[24..26].copy_from_slice(&date.to_le_bytes());
            raw[28..32].copy_from_slice(&new_size.to_le_bytes());
        })
    }

    /// `ftruncate`: shrink (freeing clusters) or zero-extend.
    pub fn set_len(&mut self, h: u32, len: u64, now_ns: u64) -> FsResult<()> {
        let hd = self.handle(h)?;
        if !hd.write {
            return Err(FsError::BadHandle);
        }
        if len > MAX_FILE_SIZE {
            return Err(FsError::TooBig);
        }
        let ni = hd.node as usize;
        let (size, first, loc) = {
            let n = self.node(ni);
            (u64::from(n.size), n.first_cluster, n.loc)
        };
        if len > size {
            self.zero_fill(ni, size, len)?;
        } else if len < size {
            let cb = u64::from(self.cluster_bytes);
            if len == 0 {
                if first != 0 {
                    self.free_chain(first)?;
                }
                let n = self.node_mut(ni);
                n.first_cluster = 0;
                n.cur_index = 0;
                n.cur_cluster = 0;
                self.update_entry(loc, |raw| {
                    raw[20..22].fill(0);
                    raw[26..28].fill(0);
                })?;
            } else {
                let keep = len.div_ceil(cb) as u32;
                if let Some(last) = self.nth_cluster(first, keep - 1)? {
                    let next = self.fat_get(last)?;
                    if !Self::is_eoc(next) {
                        self.fat_set(last, FAT_EOC)?;
                        self.free_chain(next)?;
                    }
                }
                let n = self.node_mut(ni);
                n.cur_index = 0;
                n.cur_cluster = first;
            }
        }
        self.touch(ni, len as u32, now_ns)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MemDisk;
    use std::format;
    use std::string::ToString;

    const NOW: u64 = 1_765_400_000 * 1_000_000_000;

    fn fresh(bytes: usize, bs: usize) -> Fat32<MemDisk> {
        let mut d = MemDisk::new(bytes, bs);
        format(&mut d, 0, bytes as u64, 0x1234_5678).unwrap();
        Fat32::mount(d, 0).map_err(|(_, e)| e).unwrap()
    }

    fn rw() -> OpenFlags {
        OpenFlags { read: true, write: true, create: true, ..Default::default() }
    }

    fn file(fs: &mut Fat32<MemDisk>, path: &str, flags: OpenFlags) -> u32 {
        match fs.open(path, flags, NOW).unwrap() {
            Opened::File(h) => h,
            Opened::Dir => panic!("{path} is a dir"),
        }
    }

    fn read_all(fs: &mut Fat32<MemDisk>, path: &str) -> Vec<u8> {
        let h = file(fs, path, OpenFlags { read: true, ..Default::default() });
        let size = fs.handle_size(h).unwrap() as usize;
        let mut v = vec![0u8; size];
        assert_eq!(fs.read_at(h, 0, &mut v).unwrap(), size);
        fs.close(h).unwrap();
        v
    }

    #[test]
    fn timestamps_round_trip() {
        let (d, t, _) = fat_timestamp(NOW);
        let back = unix_ns_from_fat(d, t);
        assert!(NOW - back < 2_000_000_000);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(days_from_civil(2000, 3, 1), 11017);
    }

    #[test]
    fn short_and_long_names() {
        assert_eq!(exact_short_name("db").unwrap().0, *b"DB         ");
        assert_eq!(exact_short_name("README.TXT").unwrap(), (*b"README  TXT", 0));
        assert_eq!(exact_short_name("log.txt").unwrap().1, NTRES_LOWER_BASE | NTRES_LOWER_EXT);
        assert!(exact_short_name("records.json").is_none());
        assert!(exact_short_name("MixedCase").is_none());
        assert!(exact_short_name("a.b.c").is_none());
        assert!(exact_short_name(".hidden").is_none());
        assert_eq!(lfn_checksum(b"RECORD~1JSO"), lfn_checksum(b"RECORD~1JSO"));
        assert!(valid_lfn_name("a:b").is_err());
        assert_eq!(valid_lfn_name(&"x".repeat(256)), Err(FsError::NameTooLong));
        assert!(valid_lfn_name(&"x".repeat(255)).is_ok());
    }

    #[test]
    fn create_write_read_append_overwrite_unlink() {
        let mut fs = fresh(64 << 20, 512);
        fs.mkdir("db", NOW).unwrap();
        let h = file(&mut fs, "db/records.json", rw());
        fs.write_at(h, None, b"{\"a\":1}", NOW).unwrap();
        fs.close(h).unwrap();
        assert_eq!(read_all(&mut fs, "db/records.json"), b"{\"a\":1}");

        // Append through an O_APPEND handle ignores the requested offset.
        let h = file(&mut fs, "db/records.json", OpenFlags { write: true, append: true, ..Default::default() });
        let (_, end) = fs.write_at(h, Some(0), b"\n{\"b\":2}", NOW).unwrap();
        assert_eq!(end, 15);
        fs.close(h).unwrap();
        assert_eq!(read_all(&mut fs, "db/records.json"), b"{\"a\":1}\n{\"b\":2}");

        // Overwrite in the middle, then O_TRUNC.
        let h = file(&mut fs, "db/records.json", OpenFlags { read: true, write: true, ..Default::default() });
        fs.write_at(h, Some(2), b"Z", NOW).unwrap();
        fs.close(h).unwrap();
        assert_eq!(read_all(&mut fs, "db/records.json"), b"{\"Z\":1}\n{\"b\":2}");
        let h = file(&mut fs, "db/records.json", OpenFlags { write: true, truncate: true, ..Default::default() });
        assert_eq!(fs.handle_size(h).unwrap(), 0);
        fs.close(h).unwrap();

        // O_EXCL on an existing file.
        let r = fs.open("db/records.json", OpenFlags { write: true, create: true, exclusive: true, ..Default::default() }, NOW);
        assert!(matches!(r, Err(FsError::Exists)));

        let before = fs.free_clusters().unwrap();
        let big: Vec<u8> = (0..300_000u32).map(|i| (i * 7 + i / 4096) as u8).collect();
        let h = file(&mut fs, "db/big.bin", rw());
        fs.write_at(h, Some(0), &big, NOW).unwrap();
        fs.close(h).unwrap();
        assert_eq!(read_all(&mut fs, "db/big.bin"), big);
        assert!(fs.free_clusters().unwrap() < before);
        fs.unlink("db/big.bin").unwrap();
        assert_eq!(fs.free_clusters().unwrap(), before);
        assert_eq!(fs.stat("db/big.bin"), Err(FsError::NotFound));
    }

    #[test]
    fn lfn_directory_listing_case_insensitive_and_many_entries() {
        let mut fs = fresh(64 << 20, 4096);
        fs.mkdir_all("Data/Nested Dir/deeper", NOW).unwrap();
        let long = format!("{}-{}.json", "a very long file name with Spaces", "x".repeat(150));
        let names = ["UPPER.TXT", "lower.txt", "Mixed.Case.Name.md", long.as_str()];
        for n in names {
            let h = file(&mut fs, &format!("Data/Nested Dir/{n}"), rw());
            fs.write_at(h, None, n.as_bytes(), NOW).unwrap();
            fs.close(h).unwrap();
        }
        // Enough files to spill the directory into more clusters.
        for i in 0..300 {
            let h = file(&mut fs, &format!("data/nested dir/deeper/file-number-{i:04}.dat"), rw());
            fs.write_at(h, None, &[i as u8; 3], NOW).unwrap();
            fs.close(h).unwrap();
        }
        let mut listed: Vec<String> = fs.read_dir("Data/Nested Dir").unwrap().into_iter().map(|e| e.name).collect();
        listed.sort();
        let mut want: Vec<String> = names.iter().map(|s| s.to_string()).chain(["deeper".to_string()]).collect();
        want.sort();
        assert_eq!(listed, want);
        assert_eq!(read_all(&mut fs, &format!("DATA/nested DIR/{}", long.to_uppercase())), long.as_bytes());
        let deeper = fs.read_dir("Data/Nested Dir/deeper").unwrap();
        assert_eq!(deeper.len(), 300);
        assert_eq!(read_all(&mut fs, "Data/Nested Dir/deeper/file-number-0299.dat"), [43u8; 3]);
        // Duplicate create (different case) is EEXIST.
        assert_eq!(fs.mkdir("data", NOW), Err(FsError::Exists));
        assert_eq!(fs.rmdir("Data"), Err(FsError::NotEmpty));
    }

    #[test]
    fn rename_move_and_replace() {
        let mut fs = fresh(48 << 20, 512);
        fs.mkdir_all("a/b", NOW).unwrap();
        fs.mkdir("c", NOW).unwrap();
        for (p, d) in [("a/one.txt", "1"), ("a/two.txt", "2")] {
            let h = file(&mut fs, p, rw());
            fs.write_at(h, None, d.as_bytes(), NOW).unwrap();
            fs.close(h).unwrap();
        }
        fs.rename("a/one.txt", "c/Renamed File.txt", NOW).unwrap();
        assert_eq!(read_all(&mut fs, "c/renamed file.txt"), b"1");
        fs.rename("a/two.txt", "c/Renamed File.txt", NOW).unwrap(); // replace
        assert_eq!(read_all(&mut fs, "c/Renamed File.txt"), b"2");
        assert_eq!(fs.stat("a/two.txt"), Err(FsError::NotFound));
        fs.rename("a/b", "c/b2", NOW).unwrap(); // move a directory: `..` must follow
        let h = file(&mut fs, "c/b2/../b2/x", rw());
        fs.close(h).unwrap();
        assert!(fs.stat("c/b2/x").is_ok());
        assert_eq!(fs.rename("c", "c/b2/inside", NOW), Err(FsError::Invalid));
        fs.rename("c/Renamed File.txt", "c/RENAMED FILE.TXT", NOW).unwrap(); // case-only
        let names: Vec<String> = fs.read_dir("c").unwrap().into_iter().map(|e| e.name).collect();
        assert!(names.contains(&"RENAMED FILE.TXT".to_string()), "{names:?}");
    }

    #[test]
    fn sparse_write_truncate_and_persistence_across_remount() {
        let mut fs = fresh(40 << 20, 512);
        let h = file(&mut fs, "sparse.bin", rw());
        fs.write_at(h, Some(10_000), b"END", NOW).unwrap();
        let mut b = vec![0xffu8; 10_003];
        fs.read_at(h, 0, &mut b).unwrap();
        assert!(b[..10_000].iter().all(|&x| x == 0));
        assert_eq!(&b[10_000..], b"END");
        fs.set_len(h, 5000, NOW).unwrap();
        fs.set_len(h, 6000, NOW).unwrap();
        let mut b = vec![0xffu8; 6000];
        fs.read_at(h, 0, &mut b).unwrap();
        assert!(b.iter().all(|&x| x == 0));
        fs.close(h).unwrap();
        let free = fs.free_clusters();
        let (disk, r) = fs.unmount();
        r.unwrap();
        let mut fs = Fat32::mount(disk, 0).map_err(|(_, e)| e).unwrap();
        assert_eq!(fs.stat("sparse.bin").unwrap().size, 6000);
        assert_eq!(fs.free_clusters(), free);
    }

    #[test]
    fn unlinked_open_file_survives_until_close() {
        let mut fs = fresh(40 << 20, 512);
        let h = file(&mut fs, "tmp.dat", rw());
        fs.write_at(h, None, &[9u8; 9000], NOW).unwrap();
        let free = fs.free_clusters().unwrap();
        fs.unlink("tmp.dat").unwrap();
        assert_eq!(fs.free_clusters().unwrap(), free);
        let mut b = [0u8; 9000];
        assert_eq!(fs.read_at(h, 0, &mut b).unwrap(), 9000);
        assert!(b.iter().all(|&x| x == 9));
        fs.close(h).unwrap();
        assert!(fs.free_clusters().unwrap() > free);
    }

    #[test]
    fn probe_detects_blank_superfloppy_and_mbr() {
        let mut d = MemDisk::new(8 << 20, 512);
        assert_eq!(probe(&mut d).unwrap(), None);
        format(&mut d, 0, 8 << 20, 1).unwrap();
        assert_eq!(probe(&mut d).unwrap(), Some(0));
        let mut d = MemDisk::new(8 << 20, 512);
        let mut mbr = [0u8; 512];
        mbr[446 + 4] = 0x0c;
        mbr[446 + 8..446 + 12].copy_from_slice(&2048u32.to_le_bytes());
        mbr[510] = 0x55;
        mbr[511] = 0xaa;
        d.write_blocks(0, &mbr).unwrap();
        format(&mut d, 1 << 20, 7 << 20, 2).unwrap();
        assert_eq!(probe(&mut d).unwrap(), Some(1 << 20));
        let mut fs = Fat32::mount(d, 1 << 20).map_err(|(_, e)| e).unwrap();
        fs.mkdir("x", NOW).unwrap();
        assert!(fs.stat("x").unwrap().is_dir);
    }

    #[test]
    fn fills_volume_then_reports_enospc() {
        let mut fs = fresh(2 << 20, 512);
        let h = file(&mut fs, "fill", rw());
        let chunk = vec![1u8; 64 << 10];
        let mut err = None;
        for _ in 0..64 {
            if let Err(e) = fs.write_at(h, None, &chunk, NOW) {
                err = Some(e);
                break;
            }
        }
        assert_eq!(err, Some(FsError::NoSpace));
        fs.close(h).unwrap();
        fs.unlink("fill").unwrap();
        let h = file(&mut fs, "again", rw());
        fs.write_at(h, None, &chunk, NOW).unwrap();
        fs.close(h).unwrap();
    }
}

#[cfg(test)]
mod scatter_tests {
    use super::*;
    use crate::{IoError, MemDisk};
    use std::vec::Vec;

    const NOW: u64 = 1_765_400_000 * 1_000_000_000;

    /// Records every device call so tests can count batches.
    struct Counting {
        disk: MemDisk,
        scatter_reads: Vec<usize>,
        scatter_writes: Vec<usize>,
        block_reads: usize,
    }

    impl BlockDevice for Counting {
        fn block_size(&self) -> usize {
            self.disk.block_size()
        }
        fn num_blocks(&self) -> u64 {
            self.disk.num_blocks()
        }
        fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), IoError> {
            self.block_reads += 1;
            self.disk.read_blocks(lba, buf)
        }
        fn write_blocks(&mut self, lba: u64, data: &[u8]) -> Result<(), IoError> {
            self.disk.write_blocks(lba, data)
        }
        fn flush(&mut self) -> Result<(), IoError> {
            self.disk.flush()
        }
        fn read_scatter(&mut self, reqs: &mut [(u64, &mut [u8])]) -> Result<(), IoError> {
            self.scatter_reads.push(reqs.len());
            reqs.iter_mut().try_for_each(|(l, b)| self.disk.read_blocks(*l, b))
        }
        fn write_scatter(&mut self, reqs: &[(u64, &[u8])]) -> Result<(), IoError> {
            self.scatter_writes.push(reqs.len());
            reqs.iter().try_for_each(|(l, d)| self.disk.write_blocks(*l, d))
        }
    }

    fn pattern(seed: usize, len: usize) -> Vec<u8> {
        (0..len).map(|i| ((i * 7 + seed * 13) % 251) as u8).collect()
    }

    /// Two files written cluster by cluster in turn: each chain alternates,
    /// so a whole-file read touches 40 separate 4 KiB runs.
    #[test]
    fn fragmented_chain_reads_and_writes_in_qd32_batches() {
        let mut d = MemDisk::new(64 << 20, 4096);
        format(&mut d, 0, 64 << 20, 7).unwrap();
        let dev = Counting { disk: d, scatter_reads: Vec::new(), scatter_writes: Vec::new(), block_reads: 0 };
        let mut fs = Fat32::mount(dev, 0).map_err(|(_, e)| e).unwrap();
        assert_eq!(fs.cluster_bytes(), 4096);
        let rw = OpenFlags { read: true, write: true, create: true, ..Default::default() };
        let Opened::File(a) = fs.open("a.bin", rw, NOW).unwrap() else { panic!() };
        let Opened::File(b) = fs.open("b.bin", rw, NOW).unwrap() else { panic!() };
        let (pa, pb) = (pattern(1, 40 * 4096), pattern(2, 40 * 4096));
        for i in 0..40 {
            let r = i * 4096..(i + 1) * 4096;
            fs.write_at(a, None, &pa[r.clone()], NOW).unwrap();
            fs.write_at(b, None, &pb[r], NOW).unwrap();
        }
        fs.writeback().unwrap();

        // Whole-file read of the fragmented chain: 40 runs = 32 + 8.
        fs.device().scatter_reads.clear();
        let mut back = vec![0u8; pa.len()];
        assert_eq!(fs.read_at(a, 0, &mut back).unwrap(), pa.len());
        assert_eq!(back, pa);
        assert_eq!(fs.device().scatter_reads, vec![32, 8]);
        // Unaligned window: cached head/tail, 9 direct runs in one batch.
        fs.device().scatter_reads.clear();
        let mut win = vec![0u8; 10 * 4096];
        assert_eq!(fs.read_at(b, 4096 + 100, &mut win).unwrap(), win.len());
        assert_eq!(&win[..], &pb[4096 + 100..4096 + 100 + win.len()]);
        assert_eq!(fs.device().scatter_reads, vec![9]);

        // Overwrite across the fragmented chain: one write batch per 32 runs.
        fs.device().scatter_writes.clear();
        let pc = pattern(3, 40 * 4096);
        fs.write_at(a, Some(0), &pc, NOW).unwrap();
        assert_eq!(fs.device().scatter_writes, vec![32, 8]);
        let mut back = vec![0u8; pc.len()];
        fs.read_at(a, 0, &mut back).unwrap();
        assert_eq!(back, pc);
        let mut back_b = vec![0u8; pb.len()];
        fs.read_at(b, 0, &mut back_b).unwrap();
        assert_eq!(back_b, pb, "neighbouring chain untouched");

        // A contiguous file is one merged extent.
        let Opened::File(c) = fs.open("c.bin", rw, NOW).unwrap() else { panic!() };
        let pd = pattern(4, 64 * 4096);
        fs.write_at(c, None, &pd, NOW).unwrap();
        fs.device().scatter_reads.clear();
        let mut back = vec![0u8; pd.len()];
        fs.read_at(c, 0, &mut back).unwrap();
        assert_eq!(back, pd);
        assert_eq!(fs.device().scatter_reads, vec![1]);
        for h in [a, b, c] {
            fs.close(h).unwrap();
        }
        // Persisted state survives a remount.
        let (dev, r) = fs.unmount();
        r.unwrap();
        let mut fs = Fat32::mount(dev, 0).map_err(|(_, e)| e).unwrap();
        let Opened::File(a) = fs.open("a.bin", OpenFlags { read: true, ..Default::default() }, NOW).unwrap() else {
            panic!()
        };
        let mut back = vec![0u8; pc.len()];
        fs.read_at(a, 0, &mut back).unwrap();
        assert_eq!(back, pc);
    }
}

#[cfg(test)]
mod writeback_tests {
    use super::*;
    use crate::cache::CACHE_SLOTS;
    use crate::{IoError, MemDisk};
    use std::collections::BTreeMap;
    use std::vec::Vec;

    const NOW: u64 = 1_765_400_000 * 1_000_000_000;
    /// Large enough for 4 KiB clusters (the deploy's 1 GiB volumes use them too).
    const VOLUME: usize = 288 << 20;

    /// A volatile write cache: every write since the last `flush` can be
    /// lost ([`Self::power_loss`]); counts writes per 4 KiB block per
    /// flush interval.
    struct Volatile {
        disk: MemDisk,
        undo: Vec<(u64, Vec<u8>)>,
        interval: BTreeMap<u64, u32>,
        rewrites: u32,
        writes: u32,
        flushes: u32,
    }

    impl Volatile {
        fn power_loss(mut self) -> MemDisk {
            while let Some((lba, old)) = self.undo.pop() {
                self.disk.write_blocks(lba, &old).unwrap();
            }
            self.disk
        }
    }

    impl BlockDevice for Volatile {
        fn block_size(&self) -> usize {
            self.disk.block_size()
        }
        fn num_blocks(&self) -> u64 {
            self.disk.num_blocks()
        }
        fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), IoError> {
            self.disk.read_blocks(lba, buf)
        }
        fn write_blocks(&mut self, lba: u64, data: &[u8]) -> Result<(), IoError> {
            let mut old = vec![0u8; data.len()];
            self.disk.read_blocks(lba, &mut old)?;
            self.undo.push((lba, old));
            let bs = self.disk.block_size() as u64;
            for b in 0..(data.len() as u64).div_ceil(4096) {
                let n = self.interval.entry((lba * bs) / 4096 + b).or_default();
                *n += 1;
                if *n > 1 {
                    self.rewrites += 1;
                }
            }
            self.writes += 1;
            self.disk.write_blocks(lba, data)
        }
        fn flush(&mut self) -> Result<(), IoError> {
            self.undo.clear();
            self.interval.clear();
            self.flushes += 1;
            self.disk.flush()
        }
    }

    fn fresh() -> Fat32<Volatile> {
        let mut d = MemDisk::new(VOLUME, 512);
        format(&mut d, 0, VOLUME as u64, 9).unwrap();
        let dev = Volatile { disk: d, undo: Vec::new(), interval: BTreeMap::new(), rewrites: 0, writes: 0, flushes: 0 };
        let fs = Fat32::mount(dev, 0).map_err(|(_, e)| e).unwrap();
        assert_eq!(fs.cluster_bytes(), 4096);
        fs
    }

    fn open(fs: &mut Fat32<impl BlockDevice>, path: &str) -> u32 {
        let rw = OpenFlags { read: true, write: true, create: true, ..Default::default() };
        let Opened::File(h) = fs.open(path, rw, NOW).unwrap() else { panic!("{path} is a dir") };
        h
    }

    fn contents(fs: &mut Fat32<impl BlockDevice>, path: &str) -> Vec<u8> {
        let Opened::File(h) = fs.open(path, OpenFlags { read: true, ..Default::default() }, NOW).unwrap() else {
            panic!()
        };
        let mut out = vec![0u8; fs.handle_size(h).unwrap() as usize];
        fs.read_at(h, 0, &mut out).unwrap();
        fs.close(h).unwrap();
        out
    }

    fn record(i: usize) -> Vec<u8> {
        (0..4104).map(|j| ((i * 31 + j * 7) % 251) as u8).collect()
    }

    /// A rollback-journal-like burst: unaligned 4104 B records plus aligned
    /// page writes, growing the file. File writes leave the entry, FAT and
    /// FSInfo in the cache, so nothing is written twice before the flush,
    /// and a power loss before `sync` loses the burst but never what an
    /// earlier `sync` covered.
    #[test]
    fn file_writes_defer_metadata_to_sync_without_same_block_rewrites() {
        let mut fs = fresh();
        let j = open(&mut fs, "db-journal");
        let page = vec![0x5au8; 4096];
        fs.write_at(j, Some(0), &page, NOW).unwrap();
        fs.sync().unwrap();
        let synced = contents(&mut fs, "db-journal");

        let (w0, f0) = (fs.device().writes, fs.device().flushes);
        let mut want = synced.clone();
        let mut pos = 512u64;
        for i in 0..12 {
            let r = record(i);
            fs.write_at(j, Some(pos), &r, NOW + i as u64).unwrap();
            want.resize(want.len().max(pos as usize + r.len()), 0);
            want[pos as usize..pos as usize + r.len()].copy_from_slice(&r);
            pos += r.len() as u64;
        }
        let aligned = pos.next_multiple_of(4096);
        fs.write_at(j, Some(aligned), &page, NOW).unwrap();
        want.resize(aligned as usize, 0);
        want.extend_from_slice(&page);
        // Only the aligned page went straight to the device so far, plus the
        // partial blocks that finished (each once).
        assert!(fs.is_dirty());
        assert!(fs.dirty_blocks() <= CACHE_SLOTS);
        assert_eq!(fs.device().flushes, f0);
        assert_eq!(fs.device().rewrites, 0, "same-block rewrites before the flush");
        let before_sync = fs.device().writes - w0;
        assert!(before_sync <= 13, "{before_sync} device writes for 13 file writes");

        fs.sync().unwrap();
        assert!(!fs.is_dirty());
        assert_eq!(fs.device().rewrites, 0, "same-block rewrites in the flush interval");
        assert_eq!(fs.device().flushes, f0 + 1);
        // 51 KiB of journal + entry + FAT1 + FAT2 + FSInfo, each written once.
        let total = fs.device().writes - w0;
        assert!(total <= 18, "{total} device writes");

        // A burst after the sync is lost on power loss; the synced state is intact.
        fs.write_at(j, None, &record(99), NOW).unwrap();
        let Fat32 { dev, .. } = fs;
        let mut fs = Fat32::mount(dev.power_loss(), 0).map_err(|(_, e)| e).unwrap();
        assert_eq!(contents(&mut fs, "db-journal"), want);
    }

    /// An in-place overwrite that keeps the size within the same 2 s FAT
    /// mtime tick dirties no metadata at all.
    #[test]
    fn in_place_overwrite_leaves_metadata_clean() {
        let mut fs = fresh();
        let h = open(&mut fs, "db");
        fs.write_at(h, Some(0), &vec![1u8; 4 * 4096], NOW).unwrap();
        fs.sync().unwrap();
        let w0 = fs.device().writes;
        fs.write_at(h, Some(4096), &vec![2u8; 4096], NOW + 1_000_000).unwrap();
        assert!(!fs.is_dirty(), "unchanged entry must stay clean");
        assert_eq!(fs.device().writes, w0 + 1, "one direct data write");
        fs.sync().unwrap();
        assert_eq!(fs.device().writes, w0 + 1, "sync writes no metadata");
        // A later tick does update the entry (once, at the sync).
        fs.write_at(h, Some(0), &vec![3u8; 4096], NOW + 5_000_000_000).unwrap();
        assert!(fs.is_dirty());
        fs.sync().unwrap();
        assert_eq!(fs.device().writes, w0 + 3);
    }

    /// Scattered partial-block writes never hold more than `CACHE_SLOTS`
    /// dirty blocks: eviction writes back the oldest, each block once.
    #[test]
    fn dirty_blocks_are_bounded_by_the_cache() {
        let mut fs = fresh();
        let h = open(&mut fs, "big");
        fs.set_len(h, 200 * 4096, NOW).unwrap();
        fs.sync().unwrap();
        let w0 = fs.device().writes;
        for i in 0..200u64 {
            fs.write_at(h, Some(i * 4096 + 100), &[i as u8; 10], NOW).unwrap();
            assert!(fs.dirty_blocks() <= CACHE_SLOTS, "{} dirty blocks", fs.dirty_blocks());
        }
        let written = fs.device().writes - w0;
        assert!(written >= 200 - CACHE_SLOTS as u32, "only {written} evictions");
        fs.sync().unwrap();
        assert_eq!(fs.device().rewrites, 0);
        assert!(fs.device().writes - w0 <= 201, "each block written once (+ entry)");
        let (dev, r) = fs.unmount();
        r.unwrap();
        let mut fs = Fat32::mount(dev.power_loss(), 0).map_err(|(_, e)| e).unwrap();
        let back = contents(&mut fs, "big");
        for i in 0..200usize {
            assert_eq!(&back[i * 4096 + 100..i * 4096 + 110], &[i as u8; 10]);
        }
    }

    /// The WASI layer writes back after close, rename, truncate and
    /// directory operations: unsynced file writes before them reach the
    /// device with them (a process kill keeps them), and the namespace
    /// results are unchanged.
    #[test]
    fn close_rename_truncate_write_back_with_earlier_file_writes() {
        let mut fs = fresh();
        let a = open(&mut fs, "a.txt");
        fs.write_at(a, None, b"alpha", NOW).unwrap();
        fs.close(a).unwrap();
        let b = open(&mut fs, "b.txt");
        fs.write_at(b, None, &vec![7u8; 9000], NOW).unwrap();
        fs.rename("b.txt", "c.txt", NOW).unwrap();
        let d = open(&mut fs, "d.bin");
        fs.write_at(d, None, &vec![9u8; 3 * 4096], NOW).unwrap();
        fs.set_len(d, 5000, NOW).unwrap();
        fs.mkdir("sub", NOW).unwrap();
        let free = fs.free_clusters();
        assert!(fs.is_dirty());
        fs.writeback().unwrap();
        assert!(!fs.is_dirty());
        assert_eq!(fs.device().flushes, 0, "write-back alone issues no flush");

        // What the host sees after a process kill: every written block.
        let Fat32 { dev, .. } = fs;
        let mut fs = Fat32::mount(dev.disk, 0).map_err(|(_, e)| e).unwrap();
        assert_eq!(contents(&mut fs, "a.txt"), b"alpha");
        assert_eq!(contents(&mut fs, "c.txt"), vec![7u8; 9000]);
        assert_eq!(fs.stat("b.txt"), Err(FsError::NotFound));
        assert_eq!(contents(&mut fs, "d.bin"), vec![9u8; 5000]);
        assert!(fs.stat("sub").unwrap().is_dir);
        assert_eq!(fs.free_clusters(), free);
    }
}
