//! `ring-emu`: the `/dev/offscript-ring` ABI emulated on KVM, so the guest's
//! CPL3 paths and the host ring loop are testable without `offscript_ring.ko`
//! (`OFFSCRIPT_UNIKERNEL_BACKEND=ring-emu`, or
//! [`crate::ring_backend::with_backend`]).
//!
//! The tenant runs at CPL3 in a KVM vCPU whose `CR3` is a shadow page table
//! built here from the guest's own tables at `PML4_GPA`, the way the module
//! mirrors them into its kernel-owned `CR3`: leaves are installed lazily on a
//! `#PF` whose guest PTE allows the access (with the slot's `READONLY` /
//! `EXECUTABLE` limits applied), and `RING_SYSCALL_INVLPG`, `FAULT_RETURN`'s
//! sync address and `OFFSCRIPT_RING_INVAL_RANGE` drop them. A CPL0 stub in an
//! emulator-private region (upper half, supervisor-only) turns every
//! `syscall` and CPL3 exception into a port-I/O exit to this file and resumes
//! the tenant with `IRETQ`. Fault vectoring (a [`RingFaultFrame`] below the
//! red zone), `out dx, eax` / `hlt` as hypercall / HLT exits, and RFLAGS
//! sanitizing follow the module.
//!
//! Every syscall and fault exits to the host here, so it is far slower than
//! the module: it checks behavior, not performance.

use crate::HostMapping;
use crate::ring_backend::{RingDevice, ring_regs_from_kvm};
use anyhow::{Context, Result, ensure};
use kvm_bindings::{
    KVM_MAX_CPUID_ENTRIES, KVM_MEM_READONLY, Msrs, kvm_msr_entry, kvm_regs, kvm_segment,
    kvm_userspace_memory_region, kvm_xcrs,
};
use kvm_ioctls::{Kvm, VcpuExit, VcpuFd, VmFd};
use offscript_unikernel_abi::*;
use std::io;
use std::ptr::{self, NonNull};
use std::sync::Mutex;

/// Guest-physical and virtual base of the emulator region (KVM slot 8).
const EMU_GPA: u64 = 0x10_0000_0000;
const EMU_VA: u64 = 0xffff_ff80_0000_0000;
const EMU_LEN: usize = 4 << 20;
const EMU_KVM_SLOT: u32 = 8;

// Region layout (offsets).
const OFF_ROOT: u64 = 0x0000;
const OFF_PDPT: u64 = 0x1000;
const OFF_PD: u64 = 0x2000;
const OFF_GDT: u64 = 0x3000;
const OFF_IDT: u64 = 0x4000;
const OFF_TSS: u64 = 0x5000;
const OFF_CODE: u64 = 0x6000;
const OFF_STACK_TOP: u64 = 0x1_0000;
const OFF_POOL: u64 = 0x1_0000;

// Stub code layout inside `OFF_CODE`.
const CODE_EXC_STRIDE: u64 = 8;
const CODE_SYSCALL: u64 = 0x100;
const CODE_RESUME: u64 = 0x110;
const RESUME_STUB: [u8; 9] = [
    0x0f, 0x20, 0xd8, // mov rax, cr3
    0x0f, 0x22, 0xd8, // mov cr3, rax (full non-global TLB flush)
    0x58, // pop rax
    0x48, 0xcf, // iretq
];

const PORT_EXC_BASE: u16 = 0xc0;
const PORT_SYSCALL: u16 = 0xe0;

const SEL_KCODE: u16 = 0x08;
const SEL_KDATA: u16 = 0x10;
const SEL_UDATA: u16 = 0x18 | 3;
const SEL_UCODE: u16 = 0x20 | 3;
const SEL_TSS: u16 = 0x28;

const P: u64 = 1 << 0;
const RW: u64 = 1 << 1;
const US: u64 = 1 << 2;
const PS: u64 = 1 << 7;
const NX: u64 = 1 << 63;
const ADDR_MASK: u64 = 0x000f_ffff_ffff_f000;
const HUGE: u64 = HUGE_PAGE_SIZE;
const USER_TOP: u64 = 0x0000_8000_0000_0000;

const MSR_STAR: u32 = 0xc000_0081;
const MSR_LSTAR: u32 = 0xc000_0082;
const MSR_SFMASK: u32 = 0xc000_0084;

const PF_PRESENT: u64 = 1 << 0;
const PF_WRITE: u64 = 1 << 1;
const PF_USER: u64 = 1 << 2;
const PF_FETCH: u64 = 1 << 4;

/// KVM-hosted [`RingDevice`].
pub struct RingEmulator {
    emu: Mutex<Emu>,
}

impl RingEmulator {
    pub fn new(kvm: &Kvm) -> Result<Self> {
        Ok(Self {
            emu: Mutex::new(Emu::new(kvm)?),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Emu> {
        self.emu.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl RingDevice for RingEmulator {
    fn set_mem_slot(&self, slot: &RingMemSlot) -> Result<()> {
        self.lock().set_mem_slot(slot)
    }

    fn set_guest_pml4(&self, gpa: u64) -> Result<()> {
        let mut emu = self.lock();
        emu.guest_pml4 = gpa;
        emu.flush_all();
        Ok(())
    }

    fn inval_range(&self, range: &RingInvalRange) -> Result<()> {
        let mut emu = self.lock();
        if range.size == RING_INVAL_ALL {
            emu.flush_all();
        } else {
            emu.drop_range(range.guest_virt_addr, range.size.div_ceil(PAGE_SIZE));
        }
        Ok(())
    }

    fn run(&self, run: NonNull<RingRun>) -> io::Result<()> {
        // SAFETY: the caller owns `run` for the duration of the call.
        let run = unsafe { &mut *run.as_ptr() };
        self.lock().run(run)
    }

    fn run_page(&self) -> Option<NonNull<RingRun>> {
        None
    }

    fn tsc_khz(&self) -> u64 {
        self.lock().tsc_khz
    }
}

#[derive(Copy, Clone)]
struct Slot {
    gpa: u64,
    len: u64,
    host: *mut u8,
    flags: u32,
}

/// A guest leaf mapping.
#[derive(Copy, Clone, Debug)]
struct Leaf {
    base: u64,
    size: u64,
    rw: bool,
    nx: bool,
}

enum Fill {
    Filled,
    NotPresent,
    Violation,
}

/// Owned form of the KVM exits the stub produces.
enum KvmStop {
    Port(u16),
    Intr,
    Other(String),
}

struct Emu {
    _vm: VmFd,
    vcpu: VcpuFd,
    region: HostMapping,
    slots: [Option<Slot>; OFFSCRIPT_RING_MAX_SLOTS as usize],
    guest_pml4: u64,
    in_handler: bool,
    pool_next: u64,
    pool_free: Vec<u64>,
    loaded_fs: u64,
    loaded_gs: u64,
    tsc_khz: u64,
}

// SAFETY: raw slot pointers refer to host mappings the owner keeps alive
// while registered (the `set_user_memory_region` contract).
unsafe impl Send for Emu {}

#[inline]
fn bytes_of<T: Copy>(v: &T) -> &[u8] {
    // SAFETY: `T` is a `repr(C)` POD ABI struct.
    unsafe { std::slice::from_raw_parts((v as *const T).cast(), size_of::<T>()) }
}

fn has_error_code(vector: u64) -> bool {
    matches!(vector, 8 | 10 | 11 | 12 | 13 | 14 | 17 | 21 | 29 | 30)
}

fn segment(selector: u16, type_: u8, dpl: u8, code64: bool) -> kvm_segment {
    kvm_segment {
        base: 0,
        limit: 0xffff_ffff,
        selector,
        type_,
        present: 1,
        dpl,
        db: u8::from(!code64),
        s: 1,
        l: u8::from(code64),
        g: 1,
        ..Default::default()
    }
}

impl Emu {
    fn new(kvm: &Kvm) -> Result<Self> {
        let vm = kvm.create_vm().context("ring-emu: create_vm")?;
        let region = HostMapping::anonymous(EMU_LEN, false)?;
        let emu_region = Region(region.as_mut_ptr());

        // Supervisor-only mapping of the region at `EMU_VA` (PML4[511]).
        emu_region.set(OFF_ROOT, 511, (EMU_GPA + OFF_PDPT) | P | RW);
        emu_region.set(OFF_PDPT, 0, (EMU_GPA + OFF_PD) | P | RW);
        emu_region.set(OFF_PD, 0, EMU_GPA | P | RW | PS);
        emu_region.set(OFF_PD, 1, (EMU_GPA + HUGE) | P | RW | PS);

        // GDT: null, kernel code/data, user data/code, 64-bit TSS.
        let tss_base = EMU_VA + OFF_TSS;
        let tss_limit = 0x67u64;
        emu_region.set(OFF_GDT, 1, 0x00af_9b00_0000_ffff);
        emu_region.set(OFF_GDT, 2, 0x00cf_9300_0000_ffff);
        emu_region.set(OFF_GDT, 3, 0x00cf_f300_0000_ffff);
        emu_region.set(OFF_GDT, 4, 0x00af_fb00_0000_ffff);
        emu_region.set(
            OFF_GDT,
            5,
            (tss_limit & 0xffff)
                | ((tss_base & 0xff_ffff) << 16)
                | (0x89 << 40)
                | (((tss_limit >> 16) & 0xf) << 48)
                | (((tss_base >> 24) & 0xff) << 56),
        );
        emu_region.set(OFF_GDT, 6, tss_base >> 32);

        // TSS: RSP0 = stub stack; I/O bitmap offset past the limit (all CPL3
        // port I/O faults, as IOPL is 0).
        emu_region.write_bytes(OFF_TSS + 4, &(EMU_VA + OFF_STACK_TOP).to_le_bytes());
        emu_region.write_bytes(OFF_TSS + 102, &0x68u16.to_le_bytes());

        // Exception stubs: `[push 0;] out PORT_EXC_BASE + v, al; ud2`.
        for v in 0..32u64 {
            let mut stub = Vec::with_capacity(8);
            if !has_error_code(v) {
                stub.extend_from_slice(&[0x6a, 0x00]);
            }
            stub.extend_from_slice(&[0xe6, PORT_EXC_BASE as u8 + v as u8, 0x0f, 0x0b]);
            emu_region.write_bytes(OFF_CODE + v * CODE_EXC_STRIDE, &stub);
            let handler = EMU_VA + OFF_CODE + v * CODE_EXC_STRIDE;
            emu_region.set(
                OFF_IDT,
                (2 * v) as usize,
                (handler & 0xffff)
                    | (u64::from(SEL_KCODE) << 16)
                    | (0x8e << 40)
                    | (((handler >> 16) & 0xffff) << 48),
            );
            emu_region.set(OFF_IDT, (2 * v + 1) as usize, handler >> 32);
        }
        emu_region.write_bytes(
            OFF_CODE + CODE_SYSCALL,
            &[0xe6, PORT_SYSCALL as u8, 0x0f, 0x0b],
        );
        emu_region.write_bytes(OFF_CODE + CODE_RESUME, &RESUME_STUB);

        // SAFETY: `region` lives in `Emu` for as long as the VM.
        unsafe {
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: EMU_KVM_SLOT,
                flags: 0,
                guest_phys_addr: EMU_GPA,
                memory_size: EMU_LEN as u64,
                userspace_addr: region.as_mut_ptr() as u64,
            })
            .context("ring-emu: registering the emulator region")?;
        }

        let vcpu = vm.create_vcpu(0).context("ring-emu: create_vcpu")?;
        let cpuid = kvm
            .get_supported_cpuid(KVM_MAX_CPUID_ENTRIES)
            .context("ring-emu: get_supported_cpuid")?;
        vcpu.set_cpuid2(&cpuid).context("ring-emu: set_cpuid2")?;

        let mut sregs = vcpu.get_sregs().context("ring-emu: get_sregs")?;
        sregs.cr0 = (1 << 0) | (1 << 1) | (1 << 4) | (1 << 5) | (1 << 16) | (1 << 31);
        sregs.cr3 = EMU_GPA + OFF_ROOT;
        // PAE, OSFXSR, OSXMMEXCPT, FSGSBASE, OSXSAVE (no PGE: a CR3 reload
        // flushes everything; no SMEP/SMAP).
        sregs.cr4 = (1 << 5) | (1 << 9) | (1 << 10) | (1 << 16) | (1 << 18);
        sregs.efer = (1 << 0) | (1 << 8) | (1 << 10) | (1 << 11);
        sregs.gdt.base = EMU_VA + OFF_GDT;
        sregs.gdt.limit = 7 * 8 - 1;
        sregs.idt.base = EMU_VA + OFF_IDT;
        sregs.idt.limit = 32 * 16 - 1;
        sregs.cs = segment(SEL_KCODE, 0xb, 0, true);
        sregs.ss = segment(SEL_KDATA, 0x3, 0, false);
        // DPL-3 data selectors survive `IRETQ` to CPL3 unchanged (no null
        // selector, so no vendor-specific FS/GS base clearing).
        let udata = segment(SEL_UDATA, 0x3, 3, false);
        sregs.ds = udata;
        sregs.es = udata;
        sregs.fs = udata;
        sregs.gs = udata;
        sregs.tr = kvm_segment {
            base: tss_base,
            limit: tss_limit as u32,
            selector: SEL_TSS,
            type_: 0xb,
            present: 1,
            ..Default::default()
        };
        vcpu.set_sregs(&sregs).context("ring-emu: set_sregs")?;

        let mut xcrs = kvm_xcrs::default();
        xcrs.nr_xcrs = 1;
        xcrs.xcrs[0].xcr = 0;
        xcrs.xcrs[0].value = 0x7;
        let _ = vcpu.set_xcrs(&xcrs);

        let msr = |index, data| kvm_msr_entry {
            index,
            data,
            ..Default::default()
        };
        let msrs = Msrs::from_entries(&[
            msr(MSR_STAR, u64::from(SEL_KCODE) << 32),
            msr(MSR_LSTAR, EMU_VA + OFF_CODE + CODE_SYSCALL),
            // TF, IF, DF, NT, AC.
            msr(MSR_SFMASK, 0x4_4700),
        ])
        .context("ring-emu: Msrs")?;
        vcpu.set_msrs(&msrs).context("ring-emu: set_msrs")?;
        let tsc_khz = u64::from(vcpu.get_tsc_khz().unwrap_or(4_500_000));

        Ok(Self {
            _vm: vm,
            vcpu,
            region,
            slots: [None; OFFSCRIPT_RING_MAX_SLOTS as usize],
            guest_pml4: 0,
            in_handler: false,
            pool_next: OFF_POOL,
            pool_free: Vec::new(),
            loaded_fs: 0,
            loaded_gs: 0,
            tsc_khz,
        })
    }

    #[inline]
    fn region(&self) -> Region {
        Region(self.region.as_mut_ptr())
    }

    fn set_mem_slot(&mut self, slot: &RingMemSlot) -> Result<()> {
        ensure!(
            slot.slot < OFFSCRIPT_RING_MAX_SLOTS,
            "ring-emu: slot {} out of range",
            slot.slot
        );
        // SAFETY: forwarded `set_user_memory_region` contract.
        unsafe {
            self._vm
                .set_user_memory_region(kvm_userspace_memory_region {
                    slot: slot.slot,
                    flags: if slot.flags & OFFSCRIPT_RING_MEM_READONLY != 0 {
                        KVM_MEM_READONLY
                    } else {
                        0
                    },
                    guest_phys_addr: slot.guest_phys_addr,
                    memory_size: slot.memory_size,
                    userspace_addr: slot.userspace_addr,
                })
                .context("ring-emu: set_user_memory_region")?;
        }
        self.slots[slot.slot as usize] = (slot.memory_size != 0).then_some(Slot {
            gpa: slot.guest_phys_addr,
            len: slot.memory_size,
            host: slot.userspace_addr as *mut u8,
            flags: slot.flags,
        });
        self.flush_all();
        Ok(())
    }

    // -- guest memory ------------------------------------------------------

    fn slot_covering(&self, gpa: u64, len: u64) -> Option<Slot> {
        self.slots
            .iter()
            .flatten()
            .find(|s| gpa >= s.gpa && gpa.checked_add(len).is_some_and(|end| end <= s.gpa + s.len))
            .copied()
    }

    fn gpa_ptr(&self, gpa: u64, len: u64) -> Option<*mut u8> {
        let s = self.slot_covering(gpa, len)?;
        // SAFETY: in bounds of the registered host range.
        Some(unsafe { s.host.add((gpa - s.gpa) as usize) })
    }

    fn read_gpa_u64(&self, gpa: u64) -> Option<u64> {
        let p = self.gpa_ptr(gpa, 8)?;
        // SAFETY: 8 readable bytes (checked above).
        Some(unsafe { ptr::read_unaligned(p.cast::<u64>()) })
    }

    /// Walk the guest's own tables for `gva`.
    fn walk_guest(&self, gva: u64) -> Option<Leaf> {
        if gva >= USER_TOP {
            return None;
        }
        let mut table = self.guest_pml4 & ADDR_MASK;
        let (mut rw, mut nx) = (true, false);
        for shift in [39u32, 30, 21, 12] {
            let e = self.read_gpa_u64(table + ((gva >> shift) & 0x1ff) * 8)?;
            if e & P == 0 {
                return None;
            }
            rw &= e & RW != 0;
            nx |= e & NX != 0;
            if shift == 12 || (shift != 39 && e & PS != 0) {
                let size = 1u64 << shift;
                return Some(Leaf {
                    base: e & ADDR_MASK & !(size - 1),
                    size,
                    rw,
                    nx,
                });
            }
            table = e & ADDR_MASK;
        }
        None
    }

    /// Host pointer for `len <= 4 KiB - (gva % 4 KiB)` bytes at `gva`.
    fn guest_ptr(&self, gva: u64, len: u64, write: bool) -> Option<*mut u8> {
        let leaf = self.walk_guest(gva)?;
        let gpa = leaf.base + (gva & (leaf.size - 1));
        let slot = self.slot_covering(gpa, len)?;
        if write && (!leaf.rw || slot.flags & OFFSCRIPT_RING_MEM_READONLY != 0) {
            return None;
        }
        self.gpa_ptr(gpa, len)
    }

    fn copy_guest(
        &self,
        gva: u64,
        len: usize,
        write: bool,
        mut f: impl FnMut(*mut u8, usize, usize),
    ) -> Option<()> {
        let mut done = 0usize;
        while done < len {
            let va = gva.checked_add(done as u64)?;
            let chunk = ((PAGE_SIZE - (va & (PAGE_SIZE - 1))) as usize).min(len - done);
            let p = self.guest_ptr(va, chunk as u64, write)?;
            f(p, done, chunk);
            done += chunk;
        }
        Some(())
    }

    fn read_guest(&self, gva: u64, buf: &mut [u8]) -> Option<()> {
        let dst = buf.as_mut_ptr();
        self.copy_guest(gva, buf.len(), false, |p, off, n| {
            // SAFETY: `p` has `n` readable bytes; `dst + off .. + n` is in `buf`.
            unsafe { ptr::copy_nonoverlapping(p, dst.add(off), n) }
        })
    }

    fn write_guest(&self, gva: u64, bytes: &[u8]) -> Option<()> {
        self.copy_guest(gva, bytes.len(), true, |p, off, n| {
            // SAFETY: `p` has `n` writable bytes.
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr().add(off), p, n) }
        })
    }

    // -- shadow page tables ------------------------------------------------

    fn alloc_table(&mut self) -> Option<u64> {
        let off = match self.pool_free.pop() {
            Some(off) => off,
            None if self.pool_next + PAGE_SIZE <= EMU_LEN as u64 => {
                let off = self.pool_next;
                self.pool_next += PAGE_SIZE;
                off
            }
            None => return None,
        };
        self.region().zero_page(off);
        Some(off)
    }

    fn free_table(&mut self, entry: u64) {
        self.pool_free.push((entry & ADDR_MASK) - EMU_GPA);
    }

    fn ensure_table(&mut self, table: u64, idx: usize) -> Option<u64> {
        let e = self.region().get(table, idx);
        if e & P != 0 {
            return Some((e & ADDR_MASK) - EMU_GPA);
        }
        let child = self.alloc_table()?;
        self.region()
            .set(table, idx, (EMU_GPA + child) | P | RW | US);
        Some(child)
    }

    fn install(&mut self, gva: u64, size: u64, pte: u64) -> Option<()> {
        let pdpt = self.ensure_table(OFF_ROOT, ((gva >> 39) & 0x1ff) as usize)?;
        let pd = self.ensure_table(pdpt, ((gva >> 30) & 0x1ff) as usize)?;
        let pd_idx = ((gva >> 21) & 0x1ff) as usize;
        let old = self.region().get(pd, pd_idx);
        if size == HUGE {
            if old & P != 0 && old & PS == 0 {
                self.free_table(old);
            }
            self.region().set(pd, pd_idx, pte);
        } else {
            let pt = if old & P != 0 && old & PS == 0 {
                (old & ADDR_MASK) - EMU_GPA
            } else {
                let pt = self.alloc_table()?;
                self.region().set(pd, pd_idx, (EMU_GPA + pt) | P | RW | US);
                pt
            };
            self.region().set(pt, ((gva >> 12) & 0x1ff) as usize, pte);
        }
        Some(())
    }

    /// Mirror the guest mapping of `gva` if it allows the faulting access.
    fn try_fill(&mut self, gva: u64, error_code: u64, run: &mut RingRun) -> Fill {
        let Some(leaf) = self.walk_guest(gva) else {
            return Fill::NotPresent;
        };
        let in_leaf = gva & (leaf.size - 1);
        let huge = leaf.base + (in_leaf & !(HUGE - 1));
        let (gpa, size) = if leaf.size >= HUGE && self.slot_covering(huge, HUGE).is_some() {
            (huge, HUGE)
        } else {
            (leaf.base + (in_leaf & !(PAGE_SIZE - 1)), PAGE_SIZE)
        };
        let Some(slot) = self.slot_covering(gpa, size) else {
            return Fill::Violation;
        };
        let rw = leaf.rw && slot.flags & OFFSCRIPT_RING_MEM_READONLY == 0;
        let nx = leaf.nx || slot.flags & OFFSCRIPT_RING_MEM_EXECUTABLE == 0;
        if (error_code & PF_WRITE != 0 && !rw) || (error_code & PF_FETCH != 0 && nx) {
            return Fill::Violation;
        }
        let pte = gpa
            | P
            | US
            | if rw { RW } else { 0 }
            | if nx { NX } else { 0 }
            | if size == HUGE { PS } else { 0 };
        let va = gva & !(size - 1);
        if self.install(va, size, pte).is_none() {
            self.flush_all();
            if self.install(va, size, pte).is_none() {
                return Fill::Violation;
            }
        }
        run.hw_pf_resolved += 1;
        if size == HUGE {
            run.hw_pf_2m_installed += 1;
        }
        Fill::Filled
    }

    /// Drop the mirrored leaves over `[start, start + pages * 4 KiB)`.
    fn drop_range(&mut self, start: u64, pages: u64) {
        let end = start
            .saturating_add(pages.saturating_mul(PAGE_SIZE))
            .min(USER_TOP);
        let mut va = start & !(PAGE_SIZE - 1);
        let next = |va: u64, size: u64| (va & !(size - 1)).checked_add(size);
        let r = self.region();
        while va < end {
            let e4 = r.get(OFF_ROOT, ((va >> 39) & 0x1ff) as usize);
            if e4 & P == 0 {
                let Some(n) = next(va, 1 << 39) else { break };
                va = n;
                continue;
            }
            let pdpt = (e4 & ADDR_MASK) - EMU_GPA;
            let e3 = r.get(pdpt, ((va >> 30) & 0x1ff) as usize);
            if e3 & P == 0 {
                let Some(n) = next(va, 1 << 30) else { break };
                va = n;
                continue;
            }
            let pd = (e3 & ADDR_MASK) - EMU_GPA;
            let pd_idx = ((va >> 21) & 0x1ff) as usize;
            let e2 = r.get(pd, pd_idx);
            if e2 & P == 0 || e2 & PS != 0 {
                r.set(pd, pd_idx, 0);
                let Some(n) = next(va, HUGE) else { break };
                va = n;
                continue;
            }
            if va & (HUGE - 1) == 0 && end - va >= HUGE {
                self.free_table(e2);
                r.set(pd, pd_idx, 0);
                va += HUGE;
                continue;
            }
            r.set((e2 & ADDR_MASK) - EMU_GPA, ((va >> 12) & 0x1ff) as usize, 0);
            va += PAGE_SIZE;
        }
    }

    fn flush_all(&mut self) {
        let r = self.region();
        for idx in 0..511 {
            r.set(OFF_ROOT, idx, 0);
        }
        self.pool_next = OFF_POOL;
        self.pool_free.clear();
    }

    // -- execution -----------------------------------------------------------

    /// Point the vCPU at the CPL0 resume stub, which flushes the TLB and
    /// `IRETQ`s to `user`.
    fn resume(&mut self, user: &RingRegs) -> io::Result<()> {
        let frame = OFF_STACK_TOP - 48;
        let r = self.region();
        r.set(frame, 0, user.rax);
        r.set(frame, 1, user.rip);
        r.set(frame, 2, u64::from(SEL_UCODE));
        r.set(
            frame,
            3,
            (user.rflags & RING_RFLAGS_GUEST_MASK) | RING_RFLAGS_FIXED,
        );
        r.set(frame, 4, user.rsp);
        r.set(frame, 5, u64::from(SEL_UDATA));
        let regs = kvm_regs {
            rax: user.rax,
            rbx: user.rbx,
            rcx: user.rcx,
            rdx: user.rdx,
            rsi: user.rsi,
            rdi: user.rdi,
            rsp: EMU_VA + frame,
            rbp: user.rbp,
            r8: user.r8,
            r9: user.r9,
            r10: user.r10,
            r11: user.r11,
            r12: user.r12,
            r13: user.r13,
            r14: user.r14,
            r15: user.r15,
            rip: EMU_VA + OFF_CODE + CODE_RESUME,
            rflags: 0x2,
        };
        self.vcpu.set_regs(&regs).map_err(kvm_err)?;
        if user.fs_base != self.loaded_fs || user.gs_base != self.loaded_gs {
            let mut s = self.vcpu.get_sregs().map_err(kvm_err)?;
            s.fs.base = user.fs_base;
            s.gs.base = user.gs_base;
            self.vcpu.set_sregs(&s).map_err(kvm_err)?;
            self.loaded_fs = user.fs_base;
            self.loaded_gs = user.gs_base;
        }
        Ok(())
    }

    fn kvm_run(&mut self) -> KvmStop {
        match self.vcpu.run() {
            Ok(VcpuExit::IoOut(port, _)) => KvmStop::Port(port),
            Ok(other) => KvmStop::Other(format!("{other:?}")),
            Err(e) if e.errno() == libc::EINTR => KvmStop::Intr,
            Err(e) => KvmStop::Other(format!("KVM_RUN: {e}")),
        }
    }

    fn run(&mut self, run: &mut RingRun) -> io::Result<()> {
        run.exit_reason = OFFSCRIPT_RING_EXIT_NONE;
        let mut user = run.regs;
        if unsafe { ptr::read_volatile(&raw const run.immediate_exit) } != 0 {
            run.exit_reason = OFFSCRIPT_RING_EXIT_INTR;
            return Ok(());
        }
        self.resume(&user)?;
        loop {
            if unsafe { ptr::read_volatile(&raw const run.immediate_exit) } != 0 {
                return self.exit_intr(run, user);
            }
            match self.kvm_run() {
                KvmStop::Port(PORT_SYSCALL) => {
                    if let Some(next) = self.on_syscall(run)? {
                        user = next;
                        self.resume(&user)?;
                    } else {
                        return Ok(());
                    }
                }
                KvmStop::Port(port) if (PORT_EXC_BASE..PORT_EXC_BASE + 32).contains(&port) => {
                    match self.on_exception(u64::from(port - PORT_EXC_BASE), run)? {
                        Some(next) => {
                            user = next;
                            self.resume(&user)?;
                        }
                        None => return Ok(()),
                    }
                }
                KvmStop::Intr => {
                    let regs = self.vcpu.get_regs().map_err(kvm_err)?;
                    let sregs = self.vcpu.get_sregs().map_err(kvm_err)?;
                    if sregs.cs.selector & 3 == 3 {
                        return self.exit_intr(
                            run,
                            ring_regs_from_kvm(&regs, sregs.fs.base, sregs.gs.base),
                        );
                    }
                    let resume_rip = EMU_VA + OFF_CODE + CODE_RESUME;
                    if (resume_rip..resume_rip + RESUME_STUB.len() as u64).contains(&regs.rip) {
                        return self.exit_intr(run, user);
                    }
                    // Inside an exception/syscall stub: let it reach its `out`.
                }
                KvmStop::Port(port) => {
                    return Err(io::Error::other(format!(
                        "ring-emu: unexpected port {port:#x}"
                    )));
                }
                KvmStop::Other(what) => {
                    let regs = self.vcpu.get_regs().ok();
                    return Err(io::Error::other(format!("ring-emu: {what} regs={regs:?}")));
                }
            }
        }
    }

    fn exit_intr(&mut self, run: &mut RingRun, user: RingRegs) -> io::Result<()> {
        run.regs = user;
        run.exit_reason = OFFSCRIPT_RING_EXIT_INTR;
        Ok(())
    }

    /// A `syscall` from the tenant; `Some(regs)` resumes it, `None` exits.
    fn on_syscall(&mut self, run: &mut RingRun) -> io::Result<Option<RingRegs>> {
        let regs = self.vcpu.get_regs().map_err(kvm_err)?;
        let mut user = ring_regs_from_kvm(&regs, self.loaded_fs, self.loaded_gs);
        user.rip = regs.rcx;
        user.rflags = regs.r11;
        match regs.rax as u32 {
            RING_SYSCALL_HYPERCALL => {
                run.regs = user;
                run.exit_reason = OFFSCRIPT_RING_EXIT_HYPERCALL;
                run.hypercall_port = regs.rdi as u16;
                run.hypercall_arg = regs.rsi as u32;
                Ok(None)
            }
            RING_SYSCALL_INVLPG => {
                self.drop_range(regs.rdi, regs.rsi);
                user.rax = 0;
                Ok(Some(user))
            }
            RING_SYSCALL_SET_FAULT_HANDLER => {
                run.cpl3_fault_handler_rip = regs.rdi;
                user.rax = 0;
                Ok(Some(user))
            }
            RING_SYSCALL_FAULT_RETURN => {
                let mut frame = RingFaultFrame::default();
                // SAFETY: `RingFaultFrame` is POD; any bytes are valid.
                let buf = unsafe {
                    std::slice::from_raw_parts_mut(
                        (&raw mut frame).cast::<u8>(),
                        size_of::<RingFaultFrame>(),
                    )
                };
                if self.read_guest(regs.rdi, buf).is_none() {
                    return self.exit_fault(
                        run,
                        user,
                        OFFSCRIPT_RING_EXIT_FAULT,
                        14,
                        PF_USER,
                        regs.rdi,
                    );
                }
                if regs.rsi != 0 {
                    self.drop_range(regs.rsi & !(PAGE_SIZE - 1), 1);
                }
                self.in_handler = false;
                Ok(Some(frame.regs))
            }
            _ => self.exit_fault(run, user, OFFSCRIPT_RING_EXIT_EXCEPTION, 13, 0, 0),
        }
    }

    /// A CPL3 exception; `Some(regs)` resumes the tenant, `None` exits.
    fn on_exception(&mut self, vector: u64, run: &mut RingRun) -> io::Result<Option<RingRegs>> {
        let regs = self.vcpu.get_regs().map_err(kvm_err)?;
        let sregs = self.vcpu.get_sregs().map_err(kvm_err)?;
        // Stub stack: [error, rip, cs, rflags, rsp, ss].
        let r = self.region();
        let sp = regs.rsp.wrapping_sub(EMU_VA);
        ensure_io(sp.is_multiple_of(8) && sp + 48 <= OFF_STACK_TOP, || {
            format!("ring-emu: exception {vector} with stub rsp {:#x}", regs.rsp)
        })?;
        let [error_code, rip, cs, rflags, rsp] = [0, 1, 2, 3, 4].map(|i| r.get(sp, i));
        if cs & 3 != 3 {
            return Err(io::Error::other(format!(
                "ring-emu: CPL0 exception {vector} at {rip:#x} error={error_code:#x} cr2={:#x}",
                sregs.cr2
            )));
        }
        let mut user = ring_regs_from_kvm(&regs, self.loaded_fs, self.loaded_gs);
        user.rip = rip;
        user.rsp = rsp;
        user.rflags = rflags;
        match vector {
            14 => {
                let cr2 = sregs.cr2;
                match self.try_fill(cr2, error_code, run) {
                    Fill::Filled => Ok(Some(user)),
                    Fill::NotPresent => {
                        self.vector(run, user, 14, (error_code & !PF_PRESENT) | PF_USER, cr2)
                    }
                    Fill::Violation => {
                        self.vector(run, user, 14, error_code | PF_PRESENT | PF_USER, cr2)
                    }
                }
            }
            13 => {
                let mut insn = [0u8; 1];
                match self.read_guest(user.rip, &mut insn).map(|()| insn[0]) {
                    // `out dx, eax`: the Ring 0 hypercall instruction.
                    Some(0xef) => {
                        user.rip += 1;
                        run.regs = user;
                        run.exit_reason = OFFSCRIPT_RING_EXIT_HYPERCALL;
                        run.hypercall_port = user.rdx as u16;
                        run.hypercall_arg = user.rax as u32;
                        Ok(None)
                    }
                    Some(0xf4) => {
                        user.rip += 1;
                        run.regs = user;
                        run.exit_reason = OFFSCRIPT_RING_EXIT_HLT;
                        Ok(None)
                    }
                    _ => self.vector(run, user, 13, error_code, 0),
                }
            }
            v => self.vector(run, user, v, error_code, 0),
        }
    }

    /// Enter the CPL3 fault handler with a [`RingFaultFrame`], or exit.
    fn vector(
        &mut self,
        run: &mut RingRun,
        user: RingRegs,
        vector: u64,
        error_code: u64,
        cr2: u64,
    ) -> io::Result<Option<RingRegs>> {
        if !matches!(vector, 0 | 6 | 14) {
            return self.exit_fault(
                run,
                user,
                OFFSCRIPT_RING_EXIT_EXCEPTION,
                vector,
                error_code,
                cr2,
            );
        }
        let handler = run.cpl3_fault_handler_rip;
        if handler == 0 || self.in_handler {
            return self.exit_fault(
                run,
                user,
                OFFSCRIPT_RING_EXIT_FAULT,
                vector,
                error_code,
                cr2,
            );
        }
        let frame_addr =
            (user.rsp.wrapping_sub(128) & !15).wrapping_sub(size_of::<RingFaultFrame>() as u64);
        let frame = RingFaultFrame {
            vector,
            error_code,
            cr2,
            reserved: 0,
            regs: user,
        };
        if self.write_guest(frame_addr, bytes_of(&frame)).is_none() {
            return self.exit_fault(
                run,
                user,
                OFFSCRIPT_RING_EXIT_FAULT,
                vector,
                error_code,
                cr2,
            );
        }
        self.in_handler = true;
        run.cpl3_faults_vectored += 1;
        let mut entry = user;
        entry.rdi = frame_addr;
        entry.rsp = frame_addr - 8;
        entry.rip = handler;
        entry.rflags = RING_RFLAGS_FIXED;
        Ok(Some(entry))
    }

    fn exit_fault(
        &mut self,
        run: &mut RingRun,
        user: RingRegs,
        reason: u32,
        vector: u64,
        error_code: u64,
        addr: u64,
    ) -> io::Result<Option<RingRegs>> {
        run.regs = user;
        run.exit_reason = reason;
        run.exception_vector = vector as u32;
        run.exception_error_code = error_code;
        run.fault_addr = addr;
        Ok(None)
    }
}

fn kvm_err(e: kvm_ioctls::Error) -> io::Error {
    io::Error::from_raw_os_error(e.errno())
}

fn ensure_io(cond: bool, msg: impl FnOnce() -> String) -> io::Result<()> {
    if cond {
        Ok(())
    } else {
        Err(io::Error::other(msg()))
    }
}

/// The emulator region viewed as `u64` table entries.
#[derive(Copy, Clone)]
struct Region(*mut u8);

impl Region {
    #[inline]
    fn get(self, table: u64, idx: usize) -> u64 {
        debug_assert!(table as usize + idx * 8 + 8 <= EMU_LEN);
        // SAFETY: inside the `EMU_LEN` region (tables and frames are in bounds).
        unsafe { ptr::read_volatile(self.0.add(table as usize + idx * 8).cast::<u64>()) }
    }

    #[inline]
    fn set(self, table: u64, idx: usize, val: u64) {
        debug_assert!(table as usize + idx * 8 + 8 <= EMU_LEN);
        // SAFETY: as in `get`.
        unsafe { ptr::write_volatile(self.0.add(table as usize + idx * 8).cast::<u64>(), val) }
    }

    fn write_bytes(self, off: u64, bytes: &[u8]) {
        assert!(off as usize + bytes.len() <= EMU_LEN);
        // SAFETY: bounds checked above.
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), self.0.add(off as usize), bytes.len()) }
    }

    fn zero_page(self, off: u64) {
        assert!(off as usize + PAGE_SIZE as usize <= EMU_LEN);
        // SAFETY: bounds checked above.
        unsafe { ptr::write_bytes(self.0.add(off as usize), 0, PAGE_SIZE as usize) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ring_backend::{UnikernelBackend, with_backend};
    use crate::{RunRequest, UnikernelImage, precompile_for_unikernel, run_cwasm_once};
    use std::path::PathBuf;

    fn load_built_unikernel() -> Option<UnikernelImage> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        for profile in ["test262", "release"] {
            let elf = root
                .join("target/x86_64-unknown-none")
                .join(profile)
                .join("offscript-unikernel");
            if let Ok(bytes) = std::fs::read(&elf) {
                return Some(UnikernelImage::load_elf(&bytes).expect("loading unikernel ELF"));
            }
        }
        None
    }

    fn on_both<T>(f: impl Fn() -> T) -> [T; 2] {
        [
            with_backend(UnikernelBackend::Kvm, &f),
            with_backend(UnikernelBackend::RingEmu, &f),
        ]
    }

    #[test]
    fn ring_emu_boots_at_cpl3_with_hypercalls_host_calls_and_float_math() {
        let (Ok(kvm), Some(kernel)) = (Kvm::new(), load_built_unikernel()) else {
            eprintln!("skipping: needs /dev/kvm and the built unikernel ELF");
            return;
        };
        assert_ne!(
            kernel.ring_fault_entry, 0,
            "ELF lacks offscript_ring_fault_entry"
        );
        let wat = br#"
            (module
                (import "console" "print_f64" (func $print_f64 (param f64)))
                (import "offscript:js" "now" (func $now (result f64)))
                (func (export "compute") (param $a f64) (param $b f64) (result f64)
                    (local $ans f64)
                    (if (f64.le (call $now) (f64.const 0.0)) (then unreachable))
                    (local.set $ans (f64.add (f64.mul (f64.ceil (local.get $a)) (f64.floor (local.get $b)))
                                             (f64.sqrt (f64.const 144.0))))
                    (call $print_f64 (local.get $ans))
                    (local.get $ans)))
        "#;
        let cwasm = precompile_for_unikernel(wat, 512 << 10).unwrap();
        let req = RunRequest {
            export_name: "compute",
            call_kind: CALL_F64_PAIR_TO_F64,
            args_f64: [3.2, 7.9, 0.0, 0.0],
            ..Default::default()
        };
        for (backend, report) in ["kvm", "ring-emu"].iter().zip(on_both(|| {
            run_cwasm_once(&kvm, &kernel, &cwasm, &req).unwrap()
        })) {
            assert_eq!(report.status, STATUS_OK, "{backend}: {}", report.console);
            assert_eq!(report.result_f64(), 40.0, "{backend}");
            assert_eq!(report.console.trim(), "40", "{backend}");
            assert_eq!(report.exits, 1, "{backend}: one HC_DONE exit");
        }
    }

    #[test]
    fn ring_emu_demand_commits_lazy_memory_and_matches_kvm_self_test() {
        let (Ok(kvm), Some(kernel)) = (Kvm::new(), load_built_unikernel()) else {
            eprintln!("skipping: needs /dev/kvm and the built unikernel ELF");
            return;
        };
        for disable_2m in [false, true] {
            let req = RunRequest {
                call_kind: CALL_VM_SELFTEST,
                slot3_size_bytes: 32 << 20,
                extra_flags: if disable_2m {
                    FLAG_DISABLE_STAGE1_2M
                } else {
                    0
                },
                ..Default::default()
            };
            let [kvm_report, ring_report] =
                on_both(|| run_cwasm_once(&kvm, &kernel, &[0u8; 64], &req).unwrap());
            eprintln!(
                "ring-emu self-test (2M={}): {}",
                !disable_2m,
                ring_report.console.trim()
            );
            assert_eq!(ring_report.status, STATUS_OK, "{}", ring_report.console);
            assert_eq!(ring_report.result_i32(), 0, "{}", ring_report.console);
            assert!(
                ring_report.console.contains("vm self-test ok"),
                "{}",
                ring_report.console
            );
            assert_eq!(ring_report.demand_commits, kvm_report.demand_commits);
        }
    }

    #[test]
    fn ring_emu_vectors_wasm_traps_through_the_cpl3_fault_entry() {
        let (Ok(kvm), Some(kernel)) = (Kvm::new(), load_built_unikernel()) else {
            eprintln!("skipping: needs /dev/kvm and the built unikernel ELF");
            return;
        };
        // `#UD` (`unreachable`), `#DE` (`i32.div_s` by 0) and a guard-page
        // `#PF` (out-of-bounds load) each become a Wasm trap.
        for body in [
            "unreachable",
            "(drop (i32.div_s (i32.const 1) (i32.trunc_f64_s (local.get $a))))",
            "(drop (i32.load (i32.const 0x7ffffff0)))",
        ] {
            let wat = format!(
                r#"(module (memory 1)
                    (func (export "trap") (param $a f64) (param $b f64) (result f64)
                        {body}
                        (f64.const 1)))"#
            );
            let cwasm = precompile_for_unikernel(wat.as_bytes(), 512 << 10).unwrap();
            let req = RunRequest {
                export_name: "trap",
                call_kind: CALL_F64_PAIR_TO_F64,
                ..Default::default()
            };
            let [kvm_report, ring_report] =
                on_both(|| run_cwasm_once(&kvm, &kernel, &cwasm, &req).unwrap());
            eprintln!(
                "trap `{body}`: kvm={:?} ring-emu={:?}",
                kvm_report.console.trim(),
                ring_report.console.trim()
            );
            assert_ne!(kvm_report.status, STATUS_OK);
            assert_eq!(
                ring_report.status, kvm_report.status,
                "{}",
                ring_report.console
            );
            assert_eq!(ring_report.console, kvm_report.console);
            assert_eq!(ring_report.trap_count, kvm_report.trap_count);
        }
    }
}
