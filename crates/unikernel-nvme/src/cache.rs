//! Bounded write-back block cache (16 x 4 KiB) over a [`BlockDevice`], keyed by
//! 4 KiB-aligned device byte offset. FAT32 metadata and partial file blocks go
//! through it; aligned file data bypasses it (after invalidating overlaps).
//!
//! Dirty data is bounded by the cache itself: at most [`CACHE_SLOTS`] dirty
//! blocks (64 KiB). A miss on a full cache writes back the least recently used
//! block first, so a block that is written repeatedly between
//! [`BlockCache::flush`] calls reaches the device once per flush (or eviction),
//! not once per write.

use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::{BlockDevice, IoError};

pub const CACHE_BLOCK: usize = 4096;
pub const CACHE_SLOTS: usize = 16;

#[repr(C, align(4096))]
struct AlignedBlock([u8; CACHE_BLOCK]);

struct Slot {
    key: u64,
    dirty: bool,
    stamp: u32,
    data: Box<AlignedBlock>,
}

#[derive(Default)]
pub struct BlockCache {
    slots: Vec<Slot>,
    clock: u32,
    pub hits: u64,
    pub misses: u64,
    pub writebacks: u64,
}

#[inline]
fn valid_len(dev: &impl BlockDevice, key: u64) -> usize {
    let dev_bytes = dev.num_blocks() * dev.block_size() as u64;
    (dev_bytes.saturating_sub(key) as usize).min(CACHE_BLOCK)
}

impl BlockCache {
    pub fn new() -> Self {
        Self::default()
    }

    fn write_slot(dev: &mut impl BlockDevice, slot: &mut Slot) -> Result<(), IoError> {
        let len = valid_len(dev, slot.key);
        let bs = dev.block_size() as u64;
        dev.write_blocks(slot.key / bs, slot.data.0.get(..len).ok_or(IoError::Range)?)?;
        slot.dirty = false;
        Ok(())
    }

    /// The slot holding `key`, loading it (when `fill`) on a miss.
    fn slot(&mut self, dev: &mut impl BlockDevice, key: u64, fill: bool) -> Result<&mut Slot, IoError> {
        self.clock = self.clock.wrapping_add(1);
        let clock = self.clock;
        if let Some(i) = self.slots.iter().position(|s| s.key == key) {
            self.hits += 1;
            let slot = self.slots.get_mut(i).ok_or(IoError::Device)?;
            slot.stamp = clock;
            return Ok(slot);
        }
        self.misses += 1;
        if self.slots.len() < CACHE_SLOTS {
            self.slots.push(Slot {
                key: u64::MAX,
                dirty: false,
                stamp: 0,
                data: unsafe { Box::<AlignedBlock>::new_zeroed().assume_init() },
            });
        }
        // An empty (new or invalidated) slot, else the least recently used.
        let slot = self
            .slots
            .iter_mut()
            .max_by_key(|s| if s.key == u64::MAX { u32::MAX } else { clock.wrapping_sub(s.stamp) })
            .ok_or(IoError::Device)?;
        if slot.dirty {
            Self::write_slot(dev, slot)?;
            self.writebacks += 1;
        }
        slot.key = u64::MAX;
        if fill {
            let len = valid_len(dev, key);
            let bs = dev.block_size() as u64;
            dev.read_blocks(key / bs, slot.data.0.get_mut(..len).ok_or(IoError::Range)?)?;
        } else {
            slot.data.0.fill(0);
        }
        slot.key = key;
        slot.dirty = false;
        slot.stamp = clock;
        Ok(slot)
    }

    pub fn read(&mut self, dev: &mut impl BlockDevice, mut off: u64, buf: &mut [u8]) -> Result<(), IoError> {
        let mut done = 0;
        while done < buf.len() {
            let key = off & !(CACHE_BLOCK as u64 - 1);
            let inner = (off - key) as usize;
            let n = (CACHE_BLOCK - inner).min(buf.len() - done);
            let slot = self.slot(dev, key, true)?;
            let (Some(dst), Some(src)) = (buf.get_mut(done..done + n), slot.data.0.get(inner..inner + n)) else {
                return Err(IoError::Range);
            };
            dst.copy_from_slice(src);
            done += n;
            off += n as u64;
        }
        Ok(())
    }

    pub fn write(&mut self, dev: &mut impl BlockDevice, mut off: u64, data: &[u8]) -> Result<(), IoError> {
        let mut done = 0;
        while done < data.len() {
            let key = off & !(CACHE_BLOCK as u64 - 1);
            let inner = (off - key) as usize;
            let n = (CACHE_BLOCK - inner).min(data.len() - done);
            let whole = inner == 0 && n == CACHE_BLOCK;
            let slot = self.slot(dev, key, !whole)?;
            let (Some(dst), Some(src)) = (slot.data.0.get_mut(inner..inner + n), data.get(done..done + n)) else {
                return Err(IoError::Range);
            };
            dst.copy_from_slice(src);
            slot.dirty = true;
            done += n;
            off += n as u64;
        }
        Ok(())
    }

    /// Fill `len` bytes at `off` with zeroes.
    pub fn zero(&mut self, dev: &mut impl BlockDevice, mut off: u64, len: u64) -> Result<(), IoError> {
        let end = off + len;
        while off < end {
            let key = off & !(CACHE_BLOCK as u64 - 1);
            let inner = (off - key) as usize;
            let n = (CACHE_BLOCK - inner).min((end - off) as usize);
            let whole = inner == 0 && n == CACHE_BLOCK;
            let slot = self.slot(dev, key, !whole)?;
            slot.data.0.get_mut(inner..inner + n).ok_or(IoError::Range)?.fill(0);
            slot.dirty = true;
            off += n as u64;
        }
        Ok(())
    }

    /// Borrow the cached 4 KiB block at `key` (read-only).
    pub fn block(&mut self, dev: &mut impl BlockDevice, key: u64) -> Result<&[u8; CACHE_BLOCK], IoError> {
        Ok(&self.slot(dev, key, true)?.data.0)
    }

    /// Write back every dirty block (ascending device order).
    pub fn flush(&mut self, dev: &mut impl BlockDevice) -> Result<(), IoError> {
        loop {
            let next = self.slots.iter_mut().filter(|s| s.dirty).min_by_key(|s| s.key);
            let Some(slot) = next else {
                return Ok(());
            };
            Self::write_slot(dev, slot)?;
            self.writebacks += 1;
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.slots.iter().any(|s| s.dirty)
    }

    /// Dirty blocks held (never more than [`CACHE_SLOTS`]).
    pub fn dirty_blocks(&self) -> usize {
        self.slots.iter().filter(|s| s.dirty).count()
    }

    /// Write back and drop cached blocks overlapping `[off, off+len)` so a
    /// direct device transfer of that range stays coherent.
    pub fn invalidate(&mut self, dev: &mut impl BlockDevice, off: u64, len: u64) -> Result<(), IoError> {
        let end = off.saturating_add(len);
        for slot in &mut self.slots {
            if slot.key != u64::MAX && slot.key < end && slot.key + CACHE_BLOCK as u64 > off {
                if slot.dirty {
                    Self::write_slot(dev, slot)?;
                    self.writebacks += 1;
                }
                slot.key = u64::MAX;
            }
        }
        Ok(())
    }

    /// Drop every block (after flushing); frees the cache memory.
    pub fn clear(&mut self, dev: &mut impl BlockDevice) -> Result<(), IoError> {
        self.flush(dev)?;
        self.slots = Vec::new();
        Ok(())
    }
}
