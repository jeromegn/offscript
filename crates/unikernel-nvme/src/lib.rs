//! `#![no_std]` Ring-0 PCIe NVMe 1.4 poll-mode driver, raw block device, and
//! persistent FAT32 filesystem for Offscript unikernels.
//!
//! - [`pci`]: Type-1 config space scan (`0xCF8`/`0xCFC`) for class `01:08:02`,
//!   BAR0 decode/assignment, Memory Space + Bus Master + INTx Disable.
//! - [`nvme`]: controller bring-up, admin + I/O queue pair, phase-tag polling,
//!   zero-copy PRP1/PRP2/PRP-list DMA with a 16 KiB bounce buffer.
//! - [`fat32`]: VFAT (LFN) FAT32 over any [`BlockDevice`] with a bounded
//!   16 x 4 KiB block cache ([`cache`]) and an auto-formatter.
//! - [`NvmeSystem`]: the Ring-0 singleton behind `/dev/nvme0n1` and `/nvme`.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod cache;
pub mod fat32;
pub mod nvme;
pub mod pci;
#[cfg(test)]
mod qtest;

use alloc::vec;
use alloc::vec::Vec;

pub use fat32::{DirEntry, Fat32, FsError, OpenFlags, Opened, Stat};
pub use nvme::{Controller, ControllerInfo, DmaRegion, Hal, NvmeError};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum IoError {
    /// Device / controller failure.
    Device,
    /// Access outside the device.
    Range,
}

/// A block-addressed storage device.
pub trait BlockDevice {
    /// Logical block size in bytes (512 or 4096).
    fn block_size(&self) -> usize;
    fn num_blocks(&self) -> u64;
    /// Read whole blocks (`buf.len() % block_size == 0`).
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), IoError>;
    /// Write whole blocks (`data.len() % block_size == 0`).
    fn write_blocks(&mut self, lba: u64, data: &[u8]) -> Result<(), IoError>;
    /// Commit volatile caches to stable media.
    fn flush(&mut self) -> Result<(), IoError>;
    /// Read several whole-block extents `(lba, buf)`. Devices with a command
    /// queue submit them together (NVMe: up to 32 commands per doorbell);
    /// the default reads them one by one.
    fn read_scatter(&mut self, reqs: &mut [(u64, &mut [u8])]) -> Result<(), IoError> {
        for (lba, buf) in reqs.iter_mut() {
            self.read_blocks(*lba, buf)?;
        }
        Ok(())
    }
    /// Write several whole-block extents `(lba, data)`; see [`Self::read_scatter`].
    fn write_scatter(&mut self, reqs: &[(u64, &[u8])]) -> Result<(), IoError> {
        for (lba, data) in reqs {
            self.write_blocks(*lba, data)?;
        }
        Ok(())
    }
}

/// Read `buf.len()` bytes at byte offset `off` (any alignment); aligned whole
/// blocks go straight into `buf`, partial head/tail blocks via `scratch`.
pub fn read_bytes(dev: &mut impl BlockDevice, off: u64, buf: &mut [u8], scratch: &mut Vec<u8>) -> Result<(), IoError> {
    let bs = dev.block_size();
    let end = off.checked_add(buf.len() as u64).ok_or(IoError::Range)?;
    if end > dev.num_blocks() * bs as u64 {
        return Err(IoError::Range);
    }
    scratch.resize(bs, 0);
    let mut pos = off;
    let mut done = 0usize;
    while done < buf.len() {
        let inner = (pos % bs as u64) as usize;
        let lba = pos / bs as u64;
        let left = buf.len() - done;
        if inner == 0 && left >= bs {
            let n = left / bs * bs;
            dev.read_blocks(lba, buf.get_mut(done..done + n).ok_or(IoError::Range)?)?;
            done += n;
            pos += n as u64;
        } else {
            dev.read_blocks(lba, scratch)?;
            let n = (bs - inner).min(left);
            let (Some(dst), Some(src)) = (buf.get_mut(done..done + n), scratch.get(inner..inner + n)) else {
                return Err(IoError::Range);
            };
            dst.copy_from_slice(src);
            done += n;
            pos += n as u64;
        }
    }
    Ok(())
}

/// Write `data` at byte offset `off` (any alignment), read-modify-writing
/// partial head/tail blocks through `scratch`.
pub fn write_bytes(dev: &mut impl BlockDevice, off: u64, data: &[u8], scratch: &mut Vec<u8>) -> Result<(), IoError> {
    let bs = dev.block_size();
    let end = off.checked_add(data.len() as u64).ok_or(IoError::Range)?;
    if end > dev.num_blocks() * bs as u64 {
        return Err(IoError::Range);
    }
    scratch.resize(bs, 0);
    let mut pos = off;
    let mut done = 0usize;
    while done < data.len() {
        let inner = (pos % bs as u64) as usize;
        let lba = pos / bs as u64;
        let left = data.len() - done;
        if inner == 0 && left >= bs {
            let n = left / bs * bs;
            dev.write_blocks(lba, data.get(done..done + n).ok_or(IoError::Range)?)?;
            done += n;
            pos += n as u64;
        } else {
            let n = (bs - inner).min(left);
            dev.read_blocks(lba, scratch)?;
            let (Some(dst), Some(src)) = (scratch.get_mut(inner..inner + n), data.get(done..done + n)) else {
                return Err(IoError::Range);
            };
            dst.copy_from_slice(src);
            dev.write_blocks(lba, scratch)?;
            done += n;
            pos += n as u64;
        }
    }
    Ok(())
}

/// RAM-backed [`BlockDevice`] (unit tests, host-side image preparation).
pub struct MemDisk {
    pub data: Vec<u8>,
    bs: usize,
    pub flushes: u64,
}

impl MemDisk {
    pub fn new(bytes: usize, block_size: usize) -> Self {
        Self {
            data: vec![0u8; bytes / block_size * block_size],
            bs: block_size,
            flushes: 0,
        }
    }
}

impl BlockDevice for MemDisk {
    fn block_size(&self) -> usize {
        self.bs
    }
    fn num_blocks(&self) -> u64 {
        (self.data.len() / self.bs) as u64
    }
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), IoError> {
        let off = lba as usize * self.bs;
        let src = self.data.get(off..off + buf.len()).ok_or(IoError::Range)?;
        buf.copy_from_slice(src);
        Ok(())
    }
    fn write_blocks(&mut self, lba: u64, data: &[u8]) -> Result<(), IoError> {
        let off = lba as usize * self.bs;
        let dst = self.data.get_mut(off..off + data.len()).ok_or(IoError::Range)?;
        dst.copy_from_slice(data);
        Ok(())
    }
    fn flush(&mut self) -> Result<(), IoError> {
        self.flushes += 1;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Ring-0 platform glue
// ---------------------------------------------------------------------------

/// Ring-0 services the unikernel provides (`vm_traps::map_mmio_uc`,
/// `vm_traps::ensure_dma_phys`).
#[derive(Copy, Clone)]
pub struct Platform {
    /// Map `[phys, phys+len)` uncacheable (`PCD | PWT | NX`), returning its virtual address.
    pub map_mmio_uc: fn(u64, usize) -> Option<*mut u8>,
    /// Physical address of a virtual address for DMA (`true` = device writes),
    /// demand-committing lazy Wasm pages.
    pub dma_phys: fn(u64, bool) -> Option<u64>,
}

/// [`Hal`] over an uncacheable BAR0 mapping and the Slot 3 heap.
pub struct Ring0Hal {
    bar: *mut u8,
    dma_phys: fn(u64, bool) -> Option<u64>,
}

const DMA_ALIGN: usize = 4096;

impl Hal for Ring0Hal {
    #[inline]
    fn mmio_read32(&mut self, off: usize) -> u32 {
        unsafe { core::ptr::read_volatile(self.bar.add(off) as *const u32) }
    }
    #[inline]
    fn mmio_write32(&mut self, off: usize, val: u32) {
        unsafe { core::ptr::write_volatile(self.bar.add(off) as *mut u32, val) }
    }
    fn dma_alloc(&mut self, pages: usize) -> Option<DmaRegion> {
        let len = pages * nvme::PAGE;
        let layout = core::alloc::Layout::from_size_align(len, DMA_ALIGN).ok()?;
        let virt = unsafe { alloc::alloc::alloc_zeroed(layout) };
        if virt.is_null() {
            return None;
        }
        let phys = (self.dma_phys)(virt as u64, true);
        // The driver hands the device one base address: require physical contiguity.
        let contiguous = phys.is_some_and(|p| {
            (1..pages).all(|i| (self.dma_phys)(virt as u64 + (i * nvme::PAGE) as u64, true) == Some(p + (i * nvme::PAGE) as u64))
        });
        if !contiguous {
            unsafe { alloc::alloc::dealloc(virt, layout) };
            return None;
        }
        Some(DmaRegion { virt, phys: phys?, len })
    }
    fn dma_free(&mut self, region: DmaRegion) {
        if let Ok(layout) = core::alloc::Layout::from_size_align(region.len, DMA_ALIGN) {
            unsafe { alloc::alloc::dealloc(region.virt, layout) };
        }
    }
    #[inline]
    fn dma_translate(&mut self, virt: usize, device_writes: bool) -> Option<u64> {
        (self.dma_phys)(virt as u64, device_writes)
    }
}

pub type Ring0Controller = Controller<Ring0Hal>;

enum Backing {
    Raw(Ring0Controller),
    Fs(Fat32<Ring0Controller>),
    Gone,
}

/// Result of the lazy `/nvme` mount.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum MountState {
    NotTried,
    Mounted { formatted: bool },
    Failed(FsError),
}

/// Raw tail left outside an auto-formatted FAT32 volume for `/dev/nvme0n1`
/// block engines: `capacity / 16`, clamped to `1 MiB ..= 1 GiB`, 1 MiB aligned.
pub fn raw_tail_bytes(capacity: u64) -> u64 {
    ((capacity / 16).clamp(1 << 20, 1 << 30)) & !((1 << 20) - 1)
}

/// The probed controller plus the (lazily mounted) `/nvme` volume.
pub struct NvmeSystem {
    backing: Backing,
    pub mount: MountState,
    pub bar0_phys: u64,
    pub pci: Option<pci::PciFunction>,
    capacity: u64,
    block_size: usize,
    scratch: Vec<u8>,
}

impl NvmeSystem {
    /// Probe PCI for the first NVMe controller (or use `bar0_override`),
    /// map BAR0 uncacheable and bring the controller up.
    #[cfg(target_arch = "x86_64")]
    pub fn probe(platform: &Platform, bar0_override: u64) -> Result<Self, NvmeError> {
        let mut cfg = pci::PortIo;
        let func = pci::find_nvme(&mut cfg, 4);
        let fallback = if bar0_override != 0 { bar0_override } else { pci::DEFAULT_BAR0_GPA };
        let (bar0, size) = match func {
            Some(f) => pci::enable_bar0(&mut cfg, f.bdf, fallback).ok_or(NvmeError::Namespace)?,
            None if bar0_override != 0 => (bar0_override, 0x4000),
            None => return Err(NvmeError::Namespace),
        };
        let bar0 = if bar0_override != 0 { bar0_override } else { bar0 };
        let map_len = (size as usize).clamp(0x2000, 0x4000);
        let bar = (platform.map_mmio_uc)(bar0, map_len).ok_or(NvmeError::Dma)?;
        let hal = Ring0Hal {
            bar,
            dma_phys: platform.dma_phys,
        };
        let ctrl = Controller::init(hal)?;
        Ok(Self::from_controller(ctrl, bar0, func))
    }

    pub fn from_controller(ctrl: Ring0Controller, bar0_phys: u64, pci: Option<pci::PciFunction>) -> Self {
        let capacity = ctrl.capacity_bytes();
        let block_size = ctrl.block_size();
        Self {
            backing: Backing::Raw(ctrl),
            mount: MountState::NotTried,
            bar0_phys,
            pci,
            capacity,
            block_size,
            scratch: Vec::new(),
        }
    }

    pub fn capacity(&self) -> u64 {
        self.capacity
    }

    pub fn block_size(&self) -> usize {
        self.block_size
    }

    pub fn controller(&mut self) -> Option<&mut Ring0Controller> {
        match &mut self.backing {
            Backing::Raw(c) => Some(c),
            Backing::Fs(fs) => Some(fs.device()),
            Backing::Gone => None,
        }
    }

    /// The `/nvme` FAT32 volume, mounting (and auto-formatting a blank
    /// namespace) on first use. A failed mount is remembered.
    pub fn fs(&mut self, serial: u32) -> Result<&mut Fat32<Ring0Controller>, FsError> {
        if let MountState::Failed(e) = self.mount {
            return Err(e);
        }
        if let Backing::Raw(_) = self.backing {
            let Backing::Raw(mut ctrl) = core::mem::replace(&mut self.backing, Backing::Gone) else {
                return Err(FsError::Io);
            };
            let mut formatted = false;
            let base = match fat32::probe(&mut ctrl) {
                Ok(Some(base)) => Ok(base),
                Ok(None) => {
                    let vol = (self.capacity - raw_tail_bytes(self.capacity)) & !((1 << 20) - 1);
                    formatted = true;
                    fat32::format(&mut ctrl, 0, vol, serial).map(|_| 0)
                }
                Err(e) => Err(e),
            };
            let mounted = match base {
                Ok(b) => Fat32::mount(ctrl, b),
                Err(e) => Err((ctrl, e)),
            };
            match mounted {
                Ok(fs) => {
                    self.backing = Backing::Fs(fs);
                    self.mount = MountState::Mounted { formatted };
                }
                Err((ctrl, e)) => {
                    self.backing = Backing::Raw(ctrl);
                    self.mount = MountState::Failed(e);
                    return Err(e);
                }
            }
        }
        match &mut self.backing {
            Backing::Fs(fs) => Ok(fs),
            _ => Err(FsError::Io),
        }
    }

    /// Read from the raw namespace (`/dev/nvme0n1`). Returns bytes read
    /// (short at end of device, 0 at/after the end).
    pub fn raw_read(&mut self, off: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        if off >= self.capacity || buf.is_empty() {
            return Ok(0);
        }
        let n = ((self.capacity - off) as usize).min(buf.len());
        let scratch = &mut self.scratch;
        match &mut self.backing {
            Backing::Raw(c) => read_bytes(c, off, &mut buf[..n], scratch)?,
            Backing::Fs(fs) => {
                fs.invalidate_raw(off, n as u64).map_err(|_| IoError::Device)?;
                read_bytes(fs.device(), off, &mut buf[..n], scratch)?
            }
            Backing::Gone => return Err(IoError::Device),
        }
        Ok(n)
    }

    /// Write to the raw namespace. Writes past the end are truncated; a write
    /// starting at/after the end returns `Err(Range)` (`ENOSPC`).
    pub fn raw_write(&mut self, off: u64, data: &[u8]) -> Result<usize, IoError> {
        if data.is_empty() {
            return Ok(0);
        }
        if off >= self.capacity {
            return Err(IoError::Range);
        }
        let n = ((self.capacity - off) as usize).min(data.len());
        let scratch = &mut self.scratch;
        match &mut self.backing {
            Backing::Raw(c) => write_bytes(c, off, &data[..n], scratch)?,
            Backing::Fs(fs) => {
                fs.invalidate_raw(off, n as u64).map_err(|_| IoError::Device)?;
                write_bytes(fs.device(), off, &data[..n], scratch)?
            }
            Backing::Gone => return Err(IoError::Device),
        }
        Ok(n)
    }

    /// `fsync` on any NVMe-backed file: write back the FS cache + NVMe `Flush`.
    pub fn sync(&mut self) -> Result<(), IoError> {
        match &mut self.backing {
            Backing::Raw(c) => c.flush().map_err(Into::into),
            Backing::Fs(fs) => fs.sync().map_err(|_| IoError::Device),
            Backing::Gone => Err(IoError::Device),
        }
    }

    /// Write back dirty FS metadata (op boundary), without a device flush.
    pub fn writeback(&mut self) -> Result<(), FsError> {
        match &mut self.backing {
            Backing::Fs(fs) => fs.writeback(),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_granular_raw_io_round_trips() {
        let mut d = MemDisk::new(1 << 20, 512);
        let mut scratch = Vec::new();
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        write_bytes(&mut d, 777, &data, &mut scratch).unwrap();
        let mut back = vec![0u8; 5000];
        read_bytes(&mut d, 777, &mut back, &mut scratch).unwrap();
        assert_eq!(back, data);
        assert!(d.data[..777].iter().all(|&b| b == 0));
        assert!(d.data[5777..6144].iter().all(|&b| b == 0));
        assert_eq!(read_bytes(&mut d, (1 << 20) - 10, &mut back[..11], &mut scratch), Err(IoError::Range));
    }

    #[test]
    fn raw_tail_policy() {
        assert_eq!(raw_tail_bytes(64 << 20), 4 << 20);
        assert_eq!(raw_tail_bytes(8 << 20), 1 << 20);
        assert_eq!(raw_tail_bytes(1 << 40), 1 << 30);
    }
}
