//! Sector-masked 4 KiB unflushed NVMe write overlay & device snapshot codec
//! (Track ST-1).
//!
//! [`NvmeWriteOverlay`] absorbs guest writes to a custom
//! [`crate::nvme_backend::NvmeBlockBackend`] between `NVMe Flush` commands:
//!
//! - Pages are keyed by 4 KiB frame (`byte_offset >> 12`). Each page holds a
//!   `sector_mask: u8` (bit `s` = 512 B sector `s` is dirty) and one
//!   `Box<[u8; 4096]>`. Staging a 512 B or 4 KiB LBA write copies the bytes
//!   and sets mask bits: no read-before-write against the backend, and
//!   rewriting a hot WAL/FAT/B-tree block overwrites the same page in place
//!   (the dirty byte count only grows for sectors that were clean).
//! - Reads served entirely by dirty sectors never reach the backend; partly
//!   dirty reads call the backend once and patch the dirty sectors on top
//!   (synchronously or inside the returned future).
//! - A flush walks the pages in ascending order and hands the backend
//!   sorted, non-overlapping, maximal contiguous runs (adjacent sectors and
//!   adjacent pages coalesced).
//!
//! [`NvmeDeviceSnapshot`] is the portable controller + disk checkpoint stored
//! inside `OFFSSNP1` snapshot layers: controller/queue registers, the
//! backend's durable token at capture time, and the dirty sectors that were
//! still unflushed.

use crate::nvme_backend::{ErasedNvmeBackend, ReadCompletion, SnapshotTokenBuf, StoragePoll};
use anyhow::{Result, bail, ensure};
use std::cell::Cell;
use std::collections::BTreeMap;

/// Overlay page (and dirty-tracking frame) size.
pub const OVERLAY_PAGE_SIZE: usize = 4096;
/// Dirty-tracking granularity (one NVMe 512 B LBA).
pub const OVERLAY_SECTOR_SIZE: usize = 512;
/// Sectors per overlay page (`sector_mask` width).
pub const SECTORS_PER_PAGE: usize = OVERLAY_PAGE_SIZE / OVERLAY_SECTOR_SIZE;
/// Admin queue + I/O queue pairs the emulated controller supports.
pub const NVME_MAX_QUEUES: usize = 5;

const PAGE_SHIFT: u32 = 12;
const SECTOR_SHIFT: u32 = 9;
const SECTOR: u64 = OVERLAY_SECTOR_SIZE as u64;

/// One dirty 4 KiB frame. Only sectors whose `sector_mask` bit is set hold
/// guest data; the rest of `data` is never read.
struct OverlayPage {
    sector_mask: u8,
    // Sectors touched again while a background commit owns the old bytes.
    #[cfg(feature = "async-storage")]
    redirtied: u8,
    data: Box<[u8; OVERLAY_PAGE_SIZE]>,
}

impl OverlayPage {
    fn new() -> Self {
        // `vec!` zero-allocates straight on the heap (no 4 KiB stack temporary).
        let data: Box<[u8]> = vec![0u8; OVERLAY_PAGE_SIZE].into_boxed_slice();
        Self {
            sector_mask: 0,
            #[cfg(feature = "async-storage")]
            redirtied: 0,
            data: data.try_into().expect("4 KiB page"),
        }
    }
}

/// Mask of sectors `first..first + count` within one page (`count <= 8`).
#[inline]
fn sector_bits(first: usize, count: usize) -> u8 {
    (((1u16 << count) - 1) << first) as u8
}

/// Overlay counters (cumulative for the overlay's lifetime).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvmeOverlayStats {
    /// Write segments staged into the overlay.
    pub staged_writes: u64,
    pub staged_bytes: u64,
    /// Sectors rewritten while already dirty (churn absorbed in place).
    pub rewritten_sectors: u64,
    /// Reads served entirely from dirty sectors (`0` backend calls).
    pub read_full_hits: u64,
    /// Reads that called the backend once and patched dirty sectors on top.
    pub read_partial: u64,
    /// Reads forwarded untouched to the backend.
    pub read_passthrough: u64,
    /// `commit_batch` calls issued for `NVMe Flush`.
    pub flush_commits: u64,
    /// `commit_batch` calls issued because `max_unflushed_bytes` was reached.
    pub spill_commits: u64,
    /// `commit_batch` calls issued at snapshot capture
    /// (`dirty > max_snapshot_overlay_bytes`).
    pub snapshot_commits: u64,
    /// Single writes larger than `max_unflushed_bytes`, committed directly.
    pub write_through_commits: u64,
    /// Commits triggered by the maximum age of unflushed data.
    pub background_commits: u64,
    /// Bytes and runs handed to the backend by all commits above.
    pub committed_bytes: u64,
    pub committed_runs: u64,
    /// High-water marks of dirty sector bytes and resident page bytes.
    pub peak_dirty_bytes: u64,
    pub peak_resident_bytes: u64,
}

/// Why the overlay is being committed (for [`NvmeOverlayStats`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommitReason {
    Flush,
    Spill,
    Snapshot,
    WriteThrough,
    #[cfg(feature = "async-storage")]
    Background,
}

/// How much of a byte range the overlay holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayCoverage {
    /// No sector of the range is dirty.
    None,
    /// Every sector touched by the range is dirty.
    Full,
    /// Some sectors are dirty.
    Partial,
}

/// Sector-masked 4 KiB unflushed write overlay (see the module docs).
#[derive(Default)]
pub struct NvmeWriteOverlay {
    pages: BTreeMap<u64, OverlayPage>,
    dirty_sectors: usize,
    #[cfg(feature = "async-storage")]
    writing_back: bool,
    stats: NvmeOverlayStats,
    // The read path takes `&self` (`NvmeDisk::poll_read_at`).
    read_full_hits: Cell<u64>,
    read_partial: Cell<u64>,
    read_passthrough: Cell<u64>,
}

impl NvmeWriteOverlay {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    /// Unique dirty sectors * 512.
    #[inline]
    pub fn dirty_bytes(&self) -> usize {
        self.dirty_sectors * OVERLAY_SECTOR_SIZE
    }

    /// Host memory held by page buffers (`pages * 4096`; equals
    /// [`Self::dirty_bytes`] for 4 KiB-aligned traffic).
    #[inline]
    pub fn resident_bytes(&self) -> usize {
        self.pages.len() * OVERLAY_PAGE_SIZE
    }

    #[inline]
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn stats(&self) -> NvmeOverlayStats {
        NvmeOverlayStats {
            read_full_hits: self.read_full_hits.get(),
            read_partial: self.read_partial.get(),
            read_passthrough: self.read_passthrough.get(),
            ..self.stats
        }
    }

    /// Drop every dirty page (after a successful commit, or a rewind).
    pub fn clear(&mut self) {
        self.pages.clear();
        self.dirty_sectors = 0;
    }

    #[cfg(feature = "async-storage")]
    pub(crate) fn begin_writeback(&mut self) {
        debug_assert!(!self.writing_back);
        self.writing_back = true;
    }

    /// The pending commit already owns its bytes. Keep the full live view
    /// until it lands, then retire just the sectors it still covers.
    #[cfg(feature = "async-storage")]
    pub(crate) fn finish_writeback(&mut self, ok: bool, more_writes: bool) {
        self.writing_back = false;
        if !more_writes {
            if ok {
                self.clear();
            }
            return;
        }
        self.dirty_sectors = 0;
        self.pages.retain(|_, page| {
            if ok {
                page.sector_mask = page.redirtied;
            }
            page.redirtied = 0;
            self.dirty_sectors += page.sector_mask.count_ones() as usize;
            page.sector_mask != 0
        });
    }

    /// Whether staging `len` bytes at `off` keeps [`Self::resident_bytes`]
    /// `<= cap`. Only counts frames not already present when the cheap upper
    /// bound does not fit.
    pub fn fits_after_stage(&self, off: u64, len: usize, cap: usize) -> bool {
        if len == 0 {
            return true;
        }
        let first = off >> PAGE_SHIFT;
        let last = (off + len as u64 - 1) >> PAGE_SHIFT;
        let span = (last - first + 1) as usize;
        let resident = self.resident_bytes();
        if resident + span * OVERLAY_PAGE_SIZE <= cap {
            return true;
        }
        let present = self.pages.range(first..=last).count();
        resident + (span - present) * OVERLAY_PAGE_SIZE <= cap
    }

    /// Stage a sector-aligned write: copy the bytes and set the mask bits.
    /// Never reads the backend.
    pub fn stage(&mut self, off: u64, data: &[u8]) -> std::io::Result<()> {
        let mut src = data;
        self.stage_from(off, data.len(), |dst| {
            dst.copy_from_slice(&src[..dst.len()]);
            src = &src[dst.len()..];
        })
    }

    /// The complete write must be sector aligned. Its source fragments
    /// may split sectors. Fill each destination span in increasing order.
    pub(crate) fn stage_from(&mut self, off: u64, len: usize, mut fill: impl FnMut(&mut [u8])) -> std::io::Result<()> {
        if off % SECTOR != 0 || len % OVERLAY_SECTOR_SIZE != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "NVMe overlay writes must be 512 B aligned",
            ));
        }
        let mut pos = off;
        let mut remaining = len;
        while remaining != 0 {
            let page_idx = pos >> PAGE_SHIFT;
            let in_page = (pos & (OVERLAY_PAGE_SIZE as u64 - 1)) as usize;
            let n = (OVERLAY_PAGE_SIZE - in_page).min(remaining);
            let mask = sector_bits(in_page >> SECTOR_SHIFT, n >> SECTOR_SHIFT);
            let page = self.pages.entry(page_idx).or_insert_with(OverlayPage::new);
            fill(&mut page.data[in_page..in_page + n]);
            self.dirty_sectors += (mask & !page.sector_mask).count_ones() as usize;
            self.stats.rewritten_sectors += u64::from((mask & page.sector_mask).count_ones());
            page.sector_mask |= mask;
            #[cfg(feature = "async-storage")]
            if self.writing_back {
                page.redirtied |= mask;
            }
            pos += n as u64;
            remaining -= n;
        }
        self.stats.staged_writes += 1;
        self.stats.staged_bytes += len as u64;
        self.note_peaks();
        Ok(())
    }

    #[inline]
    fn note_peaks(&mut self) {
        self.stats.peak_dirty_bytes = self.stats.peak_dirty_bytes.max(self.dirty_bytes() as u64);
        self.stats.peak_resident_bytes =
            self.stats.peak_resident_bytes.max(self.resident_bytes() as u64);
    }

    /// Mask of the sectors of page `page_idx` inside `first_sector..=last_sector`.
    #[inline]
    fn wanted_mask(page_idx: u64, first_sector: u64, last_sector: u64) -> u8 {
        let page_first = page_idx * SECTORS_PER_PAGE as u64;
        let lo = first_sector.max(page_first) - page_first;
        let hi = last_sector.min(page_first + SECTORS_PER_PAGE as u64 - 1) - page_first;
        sector_bits(lo as usize, (hi - lo + 1) as usize)
    }

    /// How much of `off..off + len` the overlay holds.
    pub fn coverage(&self, off: u64, len: usize) -> OverlayCoverage {
        if self.pages.is_empty() || len == 0 {
            return OverlayCoverage::None;
        }
        let first_sector = off >> SECTOR_SHIFT;
        let last_sector = (off + len as u64 - 1) >> SECTOR_SHIFT;
        let total = last_sector - first_sector + 1;
        let first_page = first_sector / SECTORS_PER_PAGE as u64;
        let last_page = last_sector / SECTORS_PER_PAGE as u64;
        let mut covered = 0u64;
        for (&idx, page) in self.pages.range(first_page..=last_page) {
            let want = Self::wanted_mask(idx, first_sector, last_sector);
            covered += u64::from((page.sector_mask & want).count_ones());
        }
        if covered == 0 {
            OverlayCoverage::None
        } else if covered == total {
            OverlayCoverage::Full
        } else {
            OverlayCoverage::Partial
        }
    }

    /// Visit every dirty byte span overlapping `off..off + len` as
    /// `(offset into the range, bytes)`, coalescing adjacent dirty sectors
    /// within a page.
    fn for_each_dirty_span(&self, off: u64, len: usize, mut f: impl FnMut(usize, &[u8])) {
        if len == 0 {
            return;
        }
        let end = off + len as u64;
        let first_sector = off >> SECTOR_SHIFT;
        let last_sector = (end - 1) >> SECTOR_SHIFT;
        let first_page = first_sector / SECTORS_PER_PAGE as u64;
        let last_page = last_sector / SECTORS_PER_PAGE as u64;
        for (&idx, page) in self.pages.range(first_page..=last_page) {
            let mut m = page.sector_mask & Self::wanted_mask(idx, first_sector, last_sector);
            let page_base = idx << PAGE_SHIFT;
            while m != 0 {
                let s = m.trailing_zeros() as usize;
                let n = (m >> s).trailing_ones() as usize;
                m &= !sector_bits(s, n);
                let span_start = (page_base + (s * OVERLAY_SECTOR_SIZE) as u64).max(off);
                let span_end = (page_base + ((s + n) * OVERLAY_SECTOR_SIZE) as u64).min(end);
                let src = (span_start - page_base) as usize;
                let cnt = (span_end - span_start) as usize;
                f((span_start - off) as usize, &page.data[src..src + cnt]);
            }
        }
    }

    /// Copy every dirty byte overlapping `off..off + buf.len()` into `buf`.
    pub fn patch_into(&self, off: u64, buf: &mut [u8]) {
        self.for_each_dirty_span(off, buf.len(), |dst, src| {
            buf[dst..dst + src.len()].copy_from_slice(src);
        });
    }

    /// Read through the overlay into `buf` (pointing into guest Slot 3).
    pub(crate) fn poll_read_through(
        &self,
        backend: &dyn ErasedNvmeBackend,
        off: u64,
        buf: &mut [u8],
    ) -> StoragePoll<ReadCompletion> {
        let coverage = self.coverage(off, buf.len());
        match coverage {
            OverlayCoverage::None => {
                self.read_passthrough.set(self.read_passthrough.get() + 1);
                return backend.poll_read_at(off, buf);
            }
            OverlayCoverage::Full => {
                self.read_full_hits.set(self.read_full_hits.get() + 1);
                self.patch_into(off, buf);
                return StoragePoll::Ready(Ok(ReadCompletion::FilledInPlace));
            }
            OverlayCoverage::Partial => self.read_partial.set(self.read_partial.get() + 1),
        }
        match backend.poll_read_at(off, buf) {
            StoragePoll::Ready(Ok(ReadCompletion::FilledInPlace)) => {
                self.patch_into(off, buf);
                StoragePoll::Ready(Ok(ReadCompletion::FilledInPlace))
            }
            StoragePoll::Ready(Ok(ReadCompletion::Bytes(bytes))) => {
                if bytes.len() != buf.len() {
                    return StoragePoll::Ready(Err(short_read(bytes.len(), buf.len())));
                }
                buf.copy_from_slice(&bytes);
                self.patch_into(off, buf);
                StoragePoll::Ready(Ok(ReadCompletion::FilledInPlace))
            }
            StoragePoll::Ready(Err(e)) => StoragePoll::Ready(Err(e)),
            StoragePoll::Pending(fut) => {
                // The future is `'static`: snapshot the dirty spans now (the
                // controller processes no further commands until it retires).
                let mut spans: Vec<(usize, usize)> = Vec::new();
                let mut bytes: Vec<u8> = Vec::new();
                self.for_each_dirty_span(off, buf.len(), |dst, src| {
                    spans.push((dst, src.len()));
                    bytes.extend_from_slice(src);
                });
                let expected = buf.len();
                StoragePoll::Pending(Box::pin(async move {
                    match fut.await? {
                        ReadCompletion::Bytes(mut out) => {
                            if out.len() != expected {
                                return Err(short_read(out.len(), expected));
                            }
                            let mut src = 0;
                            for (dst, n) in spans {
                                out[dst..dst + n].copy_from_slice(&bytes[src..src + n]);
                                src += n;
                            }
                            Ok(ReadCompletion::Bytes(out))
                        }
                        ReadCompletion::FilledInPlace => Err(std::io::Error::other(
                            "async NVMe backend read completed in place, but the overlay must patch it",
                        )),
                    }
                }))
            }
        }
    }

    /// Call `f` with the overlay's dirty data as sorted, non-overlapping,
    /// maximal contiguous `(byte_offset, bytes)` runs. Single-segment runs
    /// borrow the page buffers; runs spanning several segments (adjacent
    /// pages) are coalesced into one contiguous buffer. Does not clear.
    pub fn with_commit_runs<R>(&self, f: impl FnOnce(&[(u64, &[u8])]) -> R) -> R {
        // (run offset, first segment, segment count, bytes)
        let mut runs: Vec<(u64, usize, usize, usize)> = Vec::new();
        let mut segments: Vec<&[u8]> = Vec::new();
        let mut run_end = u64::MAX;
        for (&idx, page) in &self.pages {
            let mut m = page.sector_mask;
            while m != 0 {
                let s = m.trailing_zeros() as usize;
                let n = (m >> s).trailing_ones() as usize;
                m &= !sector_bits(s, n);
                let off = (idx << PAGE_SHIFT) + (s * OVERLAY_SECTOR_SIZE) as u64;
                let seg = &page.data[s * OVERLAY_SECTOR_SIZE..(s + n) * OVERLAY_SECTOR_SIZE];
                match runs.last_mut() {
                    Some(run) if off == run_end => {
                        run.2 += 1;
                        run.3 += seg.len();
                    }
                    _ => runs.push((off, segments.len(), 1, seg.len())),
                }
                run_end = off + seg.len() as u64;
                segments.push(seg);
            }
        }
        let joined_len: usize = runs.iter().filter(|r| r.2 > 1).map(|r| r.3).sum();
        let mut joined = Vec::with_capacity(joined_len);
        for &(_, first, count, _) in runs.iter().filter(|r| r.2 > 1) {
            for seg in &segments[first..first + count] {
                joined.extend_from_slice(seg);
            }
        }
        let mut refs: Vec<(u64, &[u8])> = Vec::with_capacity(runs.len());
        let mut cursor = 0;
        for &(off, first, count, len) in &runs {
            if count == 1 {
                refs.push((off, segments[first]));
            } else {
                refs.push((off, &joined[cursor..cursor + len]));
                cursor += len;
            }
        }
        f(&refs)
    }

    /// Record a commit of the current contents (or of a `write_through`
    /// write of `bytes`) for the stats.
    pub(crate) fn note_commit(&mut self, reason: CommitReason, runs: usize, bytes: usize) {
        match reason {
            CommitReason::Flush => self.stats.flush_commits += 1,
            CommitReason::Spill => self.stats.spill_commits += 1,
            CommitReason::Snapshot => self.stats.snapshot_commits += 1,
            CommitReason::WriteThrough => self.stats.write_through_commits += 1,
            #[cfg(feature = "async-storage")]
            CommitReason::Background => self.stats.background_commits += 1,
        }
        self.stats.committed_runs += runs as u64;
        self.stats.committed_bytes += bytes as u64;
    }

    /// Dirty sectors as a compact snapshot (`dirty_bytes()` of data, exact capacity).
    pub fn snapshot(&self) -> NvmeOverlaySnapshot {
        let mut pages = Vec::with_capacity(self.pages.len());
        let mut data = Vec::with_capacity(self.dirty_bytes());
        for (&idx, page) in &self.pages {
            pages.push((idx, page.sector_mask));
            let mut m = page.sector_mask;
            while m != 0 {
                let s = m.trailing_zeros() as usize;
                let n = (m >> s).trailing_ones() as usize;
                m &= !sector_bits(s, n);
                data.extend_from_slice(&page.data[s * OVERLAY_SECTOR_SIZE..(s + n) * OVERLAY_SECTOR_SIZE]);
            }
        }
        NvmeOverlaySnapshot { pages, data }
    }

    /// Replace the overlay's contents with `snap`.
    pub fn load_snapshot(&mut self, snap: &NvmeOverlaySnapshot) {
        self.clear();
        for (idx, mask, bytes) in snap.iter() {
            let page = self.pages.entry(idx).or_insert_with(OverlayPage::new);
            scatter_sectors(mask, bytes, &mut page.data[..]);
            page.sector_mask = mask;
            self.dirty_sectors += mask.count_ones() as usize;
        }
        self.note_peaks();
    }
}

fn short_read(got: usize, want: usize) -> std::io::Error {
    std::io::Error::other(format!("NVMe backend returned {got} bytes for a {want}-byte read"))
}

/// Copy the dense dirty-sector bytes of `mask` into their sector slots of a 4 KiB page.
fn scatter_sectors(mask: u8, mut dense: &[u8], page: &mut [u8]) {
    let mut m = mask;
    while m != 0 {
        let s = m.trailing_zeros() as usize;
        let n = (m >> s).trailing_ones() as usize;
        m &= !sector_bits(s, n);
        let len = n * OVERLAY_SECTOR_SIZE;
        page[s * OVERLAY_SECTOR_SIZE..s * OVERLAY_SECTOR_SIZE + len].copy_from_slice(&dense[..len]);
        dense = &dense[len..];
    }
}

/// Unflushed dirty sectors captured into a snapshot: ascending
/// `(page_idx, sector_mask)` entries plus their dirty sectors packed densely
/// (`popcount(mask) * 512` bytes per page, in sector order).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NvmeOverlaySnapshot {
    pages: Vec<(u64, u8)>,
    data: Vec<u8>,
}

impl NvmeOverlaySnapshot {
    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Dirty sector bytes carried (unique sectors * 512).
    pub fn dirty_bytes(&self) -> usize {
        self.data.len()
    }

    /// `(page_idx, sector_mask, dirty_sector_bytes)` in ascending page order.
    pub fn iter(&self) -> impl Iterator<Item = (u64, u8, &[u8])> + '_ {
        let mut rest = self.data.as_slice();
        self.pages.iter().map(move |&(idx, mask)| {
            let (head, tail) = rest.split_at(mask.count_ones() as usize * OVERLAY_SECTOR_SIZE);
            rest = tail;
            (idx, mask, head)
        })
    }

    /// Contiguous `(byte_offset, bytes)` runs, for applying the overlay to a
    /// backing that writes in place (file / memory).
    pub(crate) fn for_each_run(&self, mut f: impl FnMut(u64, &[u8]) -> std::io::Result<()>) -> std::io::Result<()> {
        for (idx, mask, mut dense) in self.iter() {
            let mut m = mask;
            while m != 0 {
                let s = m.trailing_zeros() as usize;
                let n = (m >> s).trailing_ones() as usize;
                m &= !sector_bits(s, n);
                let len = n * OVERLAY_SECTOR_SIZE;
                f((idx << PAGE_SHIFT) + (s * OVERLAY_SECTOR_SIZE) as u64, &dense[..len])?;
                dense = &dense[len..];
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Controller + device snapshot

/// Submission queue registers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvmeSqState {
    pub base: u64,
    pub size: u32,
    pub head: u32,
    pub tail: u32,
    pub cqid: u16,
}

/// Completion queue registers (`phase` = tag of the next posted entry).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvmeCqState {
    pub base: u64,
    pub size: u32,
    pub head: u32,
    pub tail: u32,
    pub phase: bool,
}

/// Lossless `NvmeEmulator` controller state: PCI config space, controller
/// registers and every admin / I/O queue ring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvmeControllerState {
    pub lba_shift: u32,
    pub serial: [u8; 20],
    pub cf8: u32,
    pub command: u16,
    pub bar0: u64,
    pub bar0_sizing: [bool; 2],
    pub cc: u32,
    pub csts: u32,
    pub aqa: u32,
    pub asq: u64,
    pub acq: u64,
    pub intms: u32,
    pub sqs: [Option<NvmeSqState>; NVME_MAX_QUEUES],
    pub cqs: [Option<NvmeCqState>; NVME_MAX_QUEUES],
}

const MAX_QUEUE_ENTRIES: u32 = 1024;

impl NvmeControllerState {
    /// Reject states the emulator could never have produced.
    pub fn validate(&self) -> Result<()> {
        ensure!(matches!(self.lba_shift, 9 | 12), "NVMe snapshot: bad LBA shift {}", self.lba_shift);
        for (qid, sq) in self.sqs.iter().enumerate() {
            if let Some(sq) = sq {
                ensure!(
                    (2..=MAX_QUEUE_ENTRIES).contains(&sq.size) && sq.head < sq.size && sq.tail < sq.size,
                    "NVMe snapshot: bad SQ{qid} geometry"
                );
                ensure!(
                    usize::from(sq.cqid) < NVME_MAX_QUEUES && self.cqs[usize::from(sq.cqid)].is_some(),
                    "NVMe snapshot: SQ{qid} targets a missing CQ{}",
                    sq.cqid
                );
            }
        }
        for (qid, cq) in self.cqs.iter().enumerate() {
            if let Some(cq) = cq {
                ensure!(
                    (2..=MAX_QUEUE_ENTRIES).contains(&cq.size) && cq.head < cq.size && cq.tail < cq.size,
                    "NVMe snapshot: bad CQ{qid} geometry"
                );
            }
        }
        Ok(())
    }
}

/// Portable NVMe controller + disk checkpoint carried by `L1`/`L2` snapshot layers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NvmeDeviceSnapshot {
    pub controller: NvmeControllerState,
    /// Namespace size (must match the disk it is restored onto).
    pub disk_size: u64,
    /// The backend's `durable_token()` at capture time (empty for file /
    /// memory backings).
    pub durable_token: SnapshotTokenBuf,
    /// Dirty sectors that were still unflushed at capture time (empty when
    /// the capture committed them, or for file / memory backings).
    pub unflushed_overlay: NvmeOverlaySnapshot,
}

const NVME_SNAPSHOT_MAGIC: [u8; 8] = *b"OFFSNVM1";
const NVME_SNAPSHOT_VERSION: u32 = 1;
/// Fixed part of the encoding (everything but queues, token and overlay).
const FIXED_LEN: usize = 8 + 4 + 8 + 4 + 20 + 4 + 2 + 8 + 1 + 4 * 3 + 8 * 2 + 4 + 2;
const SQ_LEN: usize = 8 + 4 * 3 + 2;
const CQ_LEN: usize = 8 + 4 * 3 + 1;
const MAX_TOKEN_LEN: usize = 4096;

impl NvmeDeviceSnapshot {
    /// Backend token bytes (`[u8; 8]` LSN for a `u64`-token backend).
    pub fn durable_token(&self) -> &[u8] {
        self.durable_token.as_slice()
    }

    /// Unflushed bytes carried inline.
    pub fn unflushed_bytes(&self) -> usize {
        self.unflushed_overlay.dirty_bytes()
    }

    pub fn encoded_len(&self) -> usize {
        let c = &self.controller;
        FIXED_LEN
            + c.sqs.iter().flatten().count() * SQ_LEN
            + c.cqs.iter().flatten().count() * CQ_LEN
            + 4
            + self.durable_token.len()
            + 4
            + self.unflushed_overlay.pages.len() * 9
            + 8
            + self.unflushed_overlay.data.len()
    }

    /// Append the little-endian encoding to `out`.
    pub fn encode(&self, out: &mut Vec<u8>) {
        out.reserve(self.encoded_len());
        let c = &self.controller;
        out.extend_from_slice(&NVME_SNAPSHOT_MAGIC);
        out.extend_from_slice(&NVME_SNAPSHOT_VERSION.to_le_bytes());
        out.extend_from_slice(&self.disk_size.to_le_bytes());
        out.extend_from_slice(&c.lba_shift.to_le_bytes());
        out.extend_from_slice(&c.serial);
        out.extend_from_slice(&c.cf8.to_le_bytes());
        out.extend_from_slice(&c.command.to_le_bytes());
        out.extend_from_slice(&c.bar0.to_le_bytes());
        out.push(u8::from(c.bar0_sizing[0]) | (u8::from(c.bar0_sizing[1]) << 1));
        for v in [c.cc, c.csts, c.aqa] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&c.asq.to_le_bytes());
        out.extend_from_slice(&c.acq.to_le_bytes());
        out.extend_from_slice(&c.intms.to_le_bytes());
        let presence = |bits: [bool; NVME_MAX_QUEUES]| {
            bits.iter().enumerate().fold(0u8, |m, (i, &b)| m | (u8::from(b) << i))
        };
        out.push(presence(c.sqs.map(|q| q.is_some())));
        out.push(presence(c.cqs.map(|q| q.is_some())));
        for sq in c.sqs.iter().flatten() {
            out.extend_from_slice(&sq.base.to_le_bytes());
            for v in [sq.size, sq.head, sq.tail] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&sq.cqid.to_le_bytes());
        }
        for cq in c.cqs.iter().flatten() {
            out.extend_from_slice(&cq.base.to_le_bytes());
            for v in [cq.size, cq.head, cq.tail] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.push(u8::from(cq.phase));
        }
        let token = self.durable_token.as_slice();
        out.extend_from_slice(&(token.len() as u32).to_le_bytes());
        out.extend_from_slice(token);
        let ov = &self.unflushed_overlay;
        out.extend_from_slice(&(ov.pages.len() as u32).to_le_bytes());
        for &(idx, mask) in &ov.pages {
            out.extend_from_slice(&idx.to_le_bytes());
            out.push(mask);
        }
        out.extend_from_slice(&(ov.data.len() as u64).to_le_bytes());
        out.extend_from_slice(&ov.data);
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.encoded_len());
        self.encode(&mut out);
        out
    }

    /// Decode and validate an encoding produced by [`Self::encode`].
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut cur = Cursor(bytes);
        ensure!(cur.array::<8>()? == NVME_SNAPSHOT_MAGIC, "bad NVMe snapshot magic");
        let version = cur.u32()?;
        ensure!(version == NVME_SNAPSHOT_VERSION, "unsupported NVMe snapshot version {version}");
        let disk_size = cur.u64()?;
        ensure!(disk_size % SECTOR == 0, "NVMe snapshot: disk size {disk_size} not 512 B aligned");
        let lba_shift = cur.u32()?;
        let serial = cur.array::<20>()?;
        let cf8 = cur.u32()?;
        let command = u16::from_le_bytes(cur.array::<2>()?);
        let bar0 = cur.u64()?;
        let sizing = cur.u8()?;
        let (cc, csts, aqa) = (cur.u32()?, cur.u32()?, cur.u32()?);
        let (asq, acq) = (cur.u64()?, cur.u64()?);
        let intms = cur.u32()?;
        let (sq_bits, cq_bits) = (cur.u8()?, cur.u8()?);
        ensure!(
            sq_bits >> NVME_MAX_QUEUES == 0 && cq_bits >> NVME_MAX_QUEUES == 0,
            "NVMe snapshot: queue ids beyond {NVME_MAX_QUEUES}"
        );
        let mut sqs = [None; NVME_MAX_QUEUES];
        for (i, slot) in sqs.iter_mut().enumerate() {
            if sq_bits & (1 << i) != 0 {
                let base = cur.u64()?;
                let (size, head, tail) = (cur.u32()?, cur.u32()?, cur.u32()?);
                let cqid = u16::from_le_bytes(cur.array::<2>()?);
                *slot = Some(NvmeSqState { base, size, head, tail, cqid });
            }
        }
        let mut cqs = [None; NVME_MAX_QUEUES];
        for (i, slot) in cqs.iter_mut().enumerate() {
            if cq_bits & (1 << i) != 0 {
                let base = cur.u64()?;
                let (size, head, tail) = (cur.u32()?, cur.u32()?, cur.u32()?);
                let phase = match cur.u8()? {
                    0 => false,
                    1 => true,
                    other => bail!("NVMe snapshot: bad CQ{i} phase {other}"),
                };
                *slot = Some(NvmeCqState { base, size, head, tail, phase });
            }
        }
        let controller = NvmeControllerState {
            lba_shift,
            serial,
            cf8,
            command,
            bar0,
            bar0_sizing: [sizing & 1 != 0, sizing & 2 != 0],
            cc,
            csts,
            aqa,
            asq,
            acq,
            intms,
            sqs,
            cqs,
        };
        controller.validate()?;
        let token_len = cur.u32()? as usize;
        ensure!(token_len <= MAX_TOKEN_LEN, "NVMe snapshot: token of {token_len} B");
        let durable_token = SnapshotTokenBuf::from_slice(cur.take(token_len)?);
        let page_count = cur.u32()? as usize;
        let max_pages = disk_size.div_ceil(OVERLAY_PAGE_SIZE as u64);
        ensure!(page_count as u64 <= max_pages, "NVMe snapshot: {page_count} overlay pages");
        ensure!(cur.0.len() >= page_count * 9, "NVMe snapshot truncated (overlay index)");
        let mut pages = Vec::with_capacity(page_count);
        let mut want_data = 0usize;
        let mut prev: Option<u64> = None;
        for _ in 0..page_count {
            let idx = cur.u64()?;
            let mask = cur.u8()?;
            ensure!(mask != 0, "NVMe snapshot: empty overlay page {idx}");
            ensure!(prev.is_none_or(|p| idx > p), "NVMe snapshot: overlay pages out of order");
            let page_end = (idx << PAGE_SHIFT) + (8 - mask.leading_zeros() as u64) * SECTOR;
            ensure!(idx < max_pages && page_end <= disk_size, "NVMe snapshot: overlay page {idx} beyond disk");
            prev = Some(idx);
            want_data += mask.count_ones() as usize * OVERLAY_SECTOR_SIZE;
            pages.push((idx, mask));
        }
        let data_len = cur.u64()? as usize;
        ensure!(data_len == want_data, "NVMe snapshot: overlay holds {data_len} B, masks need {want_data} B");
        let data = cur.take(data_len)?.to_vec();
        ensure!(cur.0.is_empty(), "trailing bytes in NVMe snapshot");
        Ok(Self {
            controller,
            disk_size,
            durable_token,
            unflushed_overlay: NvmeOverlaySnapshot { pages, data },
        })
    }
}

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        ensure!(self.0.len() >= n, "NVMe snapshot truncated");
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Ok(head)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("N bytes"))
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.array()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sector(fill: u8) -> Vec<u8> {
        vec![fill; OVERLAY_SECTOR_SIZE]
    }

    #[test]
    fn sector_masked_staging_rewrites_in_place() {
        let mut ov = NvmeWriteOverlay::new();
        assert!(ov.is_empty());
        for i in 0..100u8 {
            ov.stage(512, &sector(i)).unwrap();
            ov.stage(8192, &vec![i; 4096]).unwrap();
        }
        assert_eq!(ov.dirty_bytes(), 512 + 4096);
        assert_eq!(ov.resident_bytes(), 2 * 4096);
        let s = ov.stats();
        assert_eq!(s.staged_writes, 200);
        assert_eq!(s.rewritten_sectors, 99 * 9);
        assert_eq!(s.peak_dirty_bytes, 4608);
        assert!(ov.stage(100, &sector(1)).is_err());
        assert!(ov.stage(512, &[0u8; 100]).is_err());
    }

    #[test]
    fn coverage_and_patching() {
        let mut ov = NvmeWriteOverlay::new();
        ov.stage(4096 + 1024, &[7u8; 1024]).unwrap(); // sectors 10, 11
        ov.stage(8192, &[9u8; 4096]).unwrap(); // page 2
        assert_eq!(ov.coverage(0, 4096), OverlayCoverage::None);
        assert_eq!(ov.coverage(4096 + 1024, 1024), OverlayCoverage::Full);
        assert_eq!(ov.coverage(4096 + 1024, 512 + 4096 + 2048), OverlayCoverage::Partial);
        assert_eq!(ov.coverage(4096 + 1536, 512 + 4096), OverlayCoverage::Partial);
        assert_eq!(ov.coverage(4096 + 1536, 512), OverlayCoverage::Full);
        assert_eq!(ov.coverage(8192 + 100, 50), OverlayCoverage::Full);
        let mut buf = vec![0xaau8; 8192];
        ov.patch_into(4096, &mut buf);
        assert!(buf[..1024].iter().all(|&b| b == 0xaa));
        assert!(buf[1024..2048].iter().all(|&b| b == 7));
        assert!(buf[2048..4096].iter().all(|&b| b == 0xaa));
        assert!(buf[4096..].iter().all(|&b| b == 9));
        // Unaligned window into a dirty sector.
        let mut small = [0u8; 10];
        ov.patch_into(4096 + 1030, &mut small);
        assert_eq!(small, [7u8; 10]);
    }

    #[test]
    fn commit_runs_are_sorted_coalesced_and_borrow_single_segments() {
        let mut ov = NvmeWriteOverlay::new();
        // Written out of order: sectors 6,7 of page 0 + all of page 1 + sector
        // 0 of page 2 form one run; page 5 sector 3 and page 9 stand alone.
        ov.stage(9 * 4096, &sector(4)).unwrap();
        ov.stage(4096, &vec![2u8; 4096]).unwrap();
        ov.stage(5 * 4096 + 1536, &sector(3)).unwrap();
        ov.stage(3072, &vec![1u8; 1024]).unwrap();
        ov.stage(2 * 4096, &sector(5)).unwrap();
        let runs: Vec<(u64, Vec<u8>)> = ov.with_commit_runs(|runs| runs.iter().map(|(o, b)| (*o, b.to_vec())).collect());
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].0, 3072);
        assert_eq!(runs[0].1.len(), 1024 + 4096 + 512);
        assert!(runs[0].1[..1024].iter().all(|&b| b == 1));
        assert!(runs[0].1[1024..5120].iter().all(|&b| b == 2));
        assert!(runs[0].1[5120..].iter().all(|&b| b == 5));
        assert_eq!((runs[1].0, runs[1].1.len()), (5 * 4096 + 1536, 512));
        assert_eq!((runs[2].0, runs[2].1.len()), (9 * 4096, 512));
        // Gaps between sectors in one page split runs.
        let mut ov = NvmeWriteOverlay::new();
        ov.stage(0, &sector(1)).unwrap();
        ov.stage(1024, &sector(2)).unwrap();
        let offs: Vec<u64> = ov.with_commit_runs(|r| r.iter().map(|x| x.0).collect());
        assert_eq!(offs, [0, 1024]);
        assert_eq!(NvmeWriteOverlay::new().with_commit_runs(|r| r.len()), 0);
    }

    #[test]
    fn fits_after_stage_counts_only_new_frames() {
        let mut ov = NvmeWriteOverlay::new();
        ov.stage(0, &vec![0u8; 8192]).unwrap();
        assert!(ov.fits_after_stage(0, 8192, 8192));
        assert!(!ov.fits_after_stage(4096, 8192, 8192));
        assert!(ov.fits_after_stage(4096, 8192, 12288));
        assert!(!ov.fits_after_stage(1 << 20, 512, 0));
        assert!(ov.fits_after_stage(1 << 20, 0, 0));
    }

    #[test]
    fn overlay_snapshot_round_trips_through_device_codec() {
        let mut ov = NvmeWriteOverlay::new();
        ov.stage(512, &sector(0x11)).unwrap();
        ov.stage(1536, &vec![0x22; 1024]).unwrap();
        ov.stage(40960, &vec![0x33; 8192]).unwrap();
        let snap = ov.snapshot();
        assert_eq!(snap.page_count(), 3);
        assert_eq!(snap.dirty_bytes(), ov.dirty_bytes());
        let mut controller = NvmeControllerState { lba_shift: 9, serial: *b"OFFSNVME            ", ..Default::default() };
        controller.cc = 0x46_0001;
        controller.csts = 1;
        controller.sqs[0] = Some(NvmeSqState { base: 0x1000, size: 32, head: 3, tail: 3, cqid: 0 });
        controller.cqs[0] = Some(NvmeCqState { base: 0x2000, size: 32, head: 2, tail: 3, phase: true });
        controller.sqs[1] = Some(NvmeSqState { base: 0x3000, size: 64, head: 63, tail: 63, cqid: 1 });
        controller.cqs[1] = Some(NvmeCqState { base: 0x4000, size: 64, head: 0, tail: 0, phase: false });
        let dev = NvmeDeviceSnapshot {
            controller,
            disk_size: 1 << 20,
            durable_token: SnapshotTokenBuf::from_slice(&42u64.to_le_bytes()),
            unflushed_overlay: snap,
        };
        let bytes = dev.to_bytes();
        assert_eq!(bytes.len(), dev.encoded_len());
        let back = NvmeDeviceSnapshot::decode(&bytes).unwrap();
        assert_eq!(back, dev);
        assert_eq!(back.durable_token(), &42u64.to_le_bytes());
        let mut restored = NvmeWriteOverlay::new();
        restored.load_snapshot(&back.unflushed_overlay);
        assert_eq!(restored.dirty_bytes(), ov.dirty_bytes());
        let mut a = vec![0u8; 49152];
        let mut b = vec![0u8; 49152];
        ov.patch_into(0, &mut a);
        restored.patch_into(0, &mut b);
        assert_eq!(a, b);
        // Corruption is rejected.
        assert!(NvmeDeviceSnapshot::decode(&bytes[..bytes.len() - 1]).is_err());
        let mut bad = bytes.clone();
        bad[0] ^= 1;
        assert!(NvmeDeviceSnapshot::decode(&bad).is_err());
        let mut wrong_cq = dev.clone();
        wrong_cq.controller.sqs[1].as_mut().unwrap().cqid = 3;
        assert!(NvmeDeviceSnapshot::decode(&wrong_cq.to_bytes()).is_err());
    }
}
