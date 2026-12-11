//! PCI Type-1 configuration space access (`0xCF8` / `0xCFC`) and the NVMe
//! function scan used by the Ring-0 driver.

/// PCI class code of an NVM Express controller (`01:08:02`).
pub const NVME_CLASS: u8 = 0x01;
pub const NVME_SUBCLASS: u8 = 0x08;
pub const NVME_PROG_IF: u8 = 0x02;

pub const CONFIG_ADDRESS_PORT: u16 = 0xcf8;
pub const CONFIG_DATA_PORT: u16 = 0xcfc;

/// PCI command register bits.
pub const CMD_MEMORY_SPACE: u16 = 1 << 1;
pub const CMD_BUS_MASTER: u16 = 1 << 2;
pub const CMD_INTX_DISABLE: u16 = 1 << 10;

/// Default physical address assigned to an unprogrammed BAR0 (firmware-less
/// boots such as QEMU `qtest`). Matches the `unikernel-vmm` NVMe emulator.
pub const DEFAULT_BAR0_GPA: u64 = 0xfe00_0000;

/// Configuration space accessor (port I/O in Ring 0, `qtest` in host tests).
pub trait ConfigAccess {
    fn read32(&mut self, bdf: Bdf, offset: u8) -> u32;
    fn write32(&mut self, bdf: Bdf, offset: u8, value: u32);
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Bdf {
    pub bus: u8,
    pub dev: u8,
    pub func: u8,
}

impl Bdf {
    /// `CONFIG_ADDRESS` value for dword `offset` (enable bit 31).
    #[inline]
    pub fn config_address(self, offset: u8) -> u32 {
        0x8000_0000
            | (u32::from(self.bus) << 16)
            | (u32::from(self.dev & 0x1f) << 11)
            | (u32::from(self.func & 0x7) << 8)
            | u32::from(offset & 0xfc)
    }
}

/// Legacy x86 port I/O mechanism #1. Only valid in Ring 0 (or with IOPL).
pub struct PortIo;

#[cfg(target_arch = "x86_64")]
impl ConfigAccess for PortIo {
    fn read32(&mut self, bdf: Bdf, offset: u8) -> u32 {
        let value: u32;
        unsafe {
            core::arch::asm!("out dx, eax", in("dx") CONFIG_ADDRESS_PORT, in("eax") bdf.config_address(offset), options(nostack, preserves_flags));
            core::arch::asm!("in eax, dx", in("dx") CONFIG_DATA_PORT, out("eax") value, options(nostack, preserves_flags));
        }
        value
    }

    fn write32(&mut self, bdf: Bdf, offset: u8, value: u32) {
        unsafe {
            core::arch::asm!("out dx, eax", in("dx") CONFIG_ADDRESS_PORT, in("eax") bdf.config_address(offset), options(nostack, preserves_flags));
            core::arch::asm!("out dx, eax", in("dx") CONFIG_DATA_PORT, in("eax") value, options(nostack, preserves_flags));
        }
    }
}

/// An NVMe PCI function found by [`find_nvme`].
#[derive(Copy, Clone, Debug)]
pub struct PciFunction {
    pub bdf: Bdf,
    pub vendor_id: u16,
    pub device_id: u16,
}

/// Scan buses `0..=max_bus`, devices `0..32`, functions `0..8` for the first
/// NVM Express controller (class `01:08:02`).
pub fn find_nvme(cfg: &mut impl ConfigAccess, max_bus: u8) -> Option<PciFunction> {
    for bus in 0..=max_bus {
        for dev in 0..32u8 {
            let f0 = Bdf { bus, dev, func: 0 };
            let id0 = cfg.read32(f0, 0x00);
            if id0 & 0xffff == 0xffff || id0 == 0 {
                continue;
            }
            let header = (cfg.read32(f0, 0x0c) >> 16) & 0xff;
            let funcs = if header & 0x80 != 0 { 8 } else { 1 };
            for func in 0..funcs {
                let bdf = Bdf { bus, dev, func };
                let id = if func == 0 { id0 } else { cfg.read32(bdf, 0x00) };
                if id & 0xffff == 0xffff || id == 0 {
                    continue;
                }
                let class = cfg.read32(bdf, 0x08);
                if (class >> 24) as u8 == NVME_CLASS
                    && (class >> 16) as u8 == NVME_SUBCLASS
                    && (class >> 8) as u8 == NVME_PROG_IF
                {
                    return Some(PciFunction {
                        bdf,
                        vendor_id: id as u16,
                        device_id: (id >> 16) as u16,
                    });
                }
            }
        }
    }
    None
}

/// Decode (and, when firmware left it unprogrammed, assign `fallback`) the
/// memory BAR0 of `bdf`, then enable Memory Space + Bus Master + INTx Disable
/// (pure poll mode). Returns `(bar0_phys, bar0_size)`.
pub fn enable_bar0(cfg: &mut impl ConfigAccess, bdf: Bdf, fallback: u64) -> Option<(u64, u64)> {
    let cmd_status = cfg.read32(bdf, 0x04);
    let cmd = cmd_status as u16;
    // Disable decoding while sizing the BAR (write-only the command half so
    // RW1C status bits are left untouched).
    cfg.write32(bdf, 0x04, u32::from(cmd & !(CMD_MEMORY_SPACE | CMD_BUS_MASTER)));

    let lo = cfg.read32(bdf, 0x10);
    if lo & 1 != 0 {
        // I/O BAR: not an NVMe register BAR.
        cfg.write32(bdf, 0x04, u32::from(cmd));
        return None;
    }
    let is64 = (lo >> 1) & 0x3 == 0x2;
    let hi = if is64 { cfg.read32(bdf, 0x14) } else { 0 };

    cfg.write32(bdf, 0x10, 0xffff_ffff);
    let size_lo = cfg.read32(bdf, 0x10) & !0xf;
    let size_hi = if is64 {
        cfg.write32(bdf, 0x14, 0xffff_ffff);
        cfg.read32(bdf, 0x14)
    } else {
        0xffff_ffff
    };
    let mask = (u64::from(size_hi) << 32) | u64::from(size_lo);
    let size = (!mask).wrapping_add(1);

    let mut base = (u64::from(hi) << 32) | u64::from(lo & !0xf);
    if base == 0 {
        base = fallback;
    }
    cfg.write32(bdf, 0x10, (base as u32 & !0xf) | (lo & 0xf));
    if is64 {
        cfg.write32(bdf, 0x14, (base >> 32) as u32);
    }
    let new_cmd = (cmd | CMD_MEMORY_SPACE | CMD_BUS_MASTER | CMD_INTX_DISABLE) & !0;
    cfg.write32(bdf, 0x04, u32::from(new_cmd));
    if base == 0 || size == 0 {
        return None;
    }
    Some((base, size))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Software config space with one NVMe function at 00:04.0 behind a
    /// non-NVMe multifunction device at 00:01.
    struct FakeCfg {
        regs: HashMap<(u8, u8, u8, u8), u32>,
        bar_size: u64,
    }

    impl ConfigAccess for FakeCfg {
        fn read32(&mut self, bdf: Bdf, offset: u8) -> u32 {
            *self.regs.get(&(bdf.bus, bdf.dev, bdf.func, offset)).unwrap_or(&0xffff_ffff)
        }
        fn write32(&mut self, bdf: Bdf, offset: u8, value: u32) {
            let mut v = value;
            if (offset == 0x10 || offset == 0x14) && (bdf.dev, bdf.func) == (4, 0) {
                let mask = !(self.bar_size - 1);
                if offset == 0x10 {
                    v = (value & mask as u32 & !0xf) | 0x4;
                } else {
                    v = value & (mask >> 32) as u32;
                }
            }
            self.regs.insert((bdf.bus, bdf.dev, bdf.func, offset), v);
        }
    }

    fn fake() -> FakeCfg {
        let mut regs = HashMap::new();
        regs.insert((0, 1, 0, 0x00), 0x7000_8086);
        regs.insert((0, 1, 0, 0x08), 0x0601_0000);
        regs.insert((0, 1, 0, 0x0c), 0x0080_0000);
        regs.insert((0, 1, 1, 0x00), 0x7010_8086);
        regs.insert((0, 1, 1, 0x08), 0x0101_8000);
        regs.insert((0, 4, 0, 0x00), 0x0010_1b36);
        regs.insert((0, 4, 0, 0x04), 0x0010_0000);
        regs.insert((0, 4, 0, 0x08), 0x0108_0202);
        regs.insert((0, 4, 0, 0x0c), 0);
        regs.insert((0, 4, 0, 0x10), 0x4);
        regs.insert((0, 4, 0, 0x14), 0);
        FakeCfg { regs, bar_size: 0x4000 }
    }

    #[test]
    fn config_address_encoding() {
        let bdf = Bdf { bus: 3, dev: 31, func: 7 };
        assert_eq!(bdf.config_address(0x13), 0x8003_ff10);
    }

    #[test]
    fn scan_finds_nvme_and_assigns_unprogrammed_bar() {
        let mut cfg = fake();
        let f = find_nvme(&mut cfg, 4).expect("nvme function");
        assert_eq!(f.bdf, Bdf { bus: 0, dev: 4, func: 0 });
        assert_eq!((f.vendor_id, f.device_id), (0x1b36, 0x0010));
        let (base, size) = enable_bar0(&mut cfg, f.bdf, DEFAULT_BAR0_GPA).unwrap();
        assert_eq!(base, DEFAULT_BAR0_GPA);
        assert_eq!(size, 0x4000);
        let cmd = cfg.read32(f.bdf, 0x04) as u16;
        assert_eq!(cmd & 0x406, 0x406);
        // Status half (upper 16 bits) is never written back.
        assert_eq!(cfg.read32(f.bdf, 0x04) >> 16, 0);
    }
}
