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
//! Slot templates and dirty logs (`OFFSCRIPT_RING_SET_SLOT_TEMPLATE`,
//! `RESET_DIRTY`, `GET_DIRTY_LOG`) follow the module too. An attached
//! template is registered as a read-only KVM slot of its own (a window
//! above `TEMPLATE_GPA`, kept registered for the next attach of the same
//! template, since a memslot update waits for an SRCU grace period), and a
//! clean page's shadow leaf points there (read-only);
//! the first write fills the slot's page from the template, and a reverse
//! map of the 4 KiB leaves of template slots moves every guest address
//! aliasing the page (the identity map, the GC heap and card table windows)
//! onto it and write-protects them again at reset.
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
use std::collections::HashMap;
use std::io;
use std::ptr::{self, NonNull};
use std::sync::Mutex;

/// Guest-physical and virtual base of the emulator region (KVM slot 8).
const EMU_GPA: u64 = 0x10_0000_0000;
const EMU_VA: u64 = 0xffff_ff80_0000_0000;
const EMU_LEN: usize = 4 << 20;
const EMU_KVM_SLOT: u32 = 8;

/// Guest-physical windows of slot templates: window `w` is KVM slot
/// `TEMPLATE_KVM_SLOT + w` at `TEMPLATE_GPA + w * TEMPLATE_GPA_STRIDE`.
/// One per ring slot, so a slot attaching a new template always finds a
/// window no other slot uses.
const TEMPLATE_GPA: u64 = 0x20_0000_0000;
const TEMPLATE_GPA_STRIDE: u64 = 0x8_0000_0000;
const TEMPLATE_KVM_SLOT: u32 = 16;
const TEMPLATE_WINDOWS: usize = OFFSCRIPT_RING_MAX_SLOTS as usize;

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
            emu.inval_all();
        } else if range.size > 0 && range.guest_virt_addr < USER_TOP {
            let start = range.guest_virt_addr & !(PAGE_SIZE - 1);
            let end = if range.size > USER_TOP {
                USER_TOP
            } else {
                range
                    .guest_virt_addr
                    .saturating_add(range.size)
                    .next_multiple_of(PAGE_SIZE)
                    .min(USER_TOP)
            };
            emu.inval_subrange(start, end);
        }
        Ok(())
    }

    fn set_slot_template(&self, template: &RingSlotTemplate) -> io::Result<()> {
        self.lock().set_slot_template(template)
    }

    fn reset_dirty(&self, reset: &mut RingResetDirty) -> io::Result<()> {
        self.lock().reset_dirty(reset)
    }

    fn get_dirty_log(&self, log: &RingDirtyLog) -> io::Result<()> {
        self.lock().get_dirty_log(log)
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

    fn surgical_mode_b_inval(&self) -> Option<bool> {
        Some(true)
    }
}

#[derive(Copy, Clone)]
struct Slot {
    idx: usize,
    gpa: u64,
    len: u64,
    host: *mut u8,
    flags: u32,
}

impl Slot {
    #[inline]
    fn writable(&self) -> bool {
        self.flags & OFFSCRIPT_RING_MEM_READONLY == 0
    }
}

/// Dirty log and template of one writable slot (1 bit per 4 KiB page).
#[derive(Default)]
struct Track {
    /// Pages the guest may have written since their bits were cleared.
    dirty: Vec<u64>,
    /// With a template: pages whose contents live in the slot's own memory
    /// (the module's pinned writable pages); every other page reads from the
    /// template. Always a superset of `dirty` once touched.
    own: Vec<u64>,
    /// With a template: pages that currently have a cached pstate (touched
    /// since attach, `RESET_RECLAIM`, or `INVAL_RANGE`), mirroring
    /// `offscript_ring.c`'s `t->pages` xarray. On first touch (`!seen`), a
    /// host-private anonymous page is adopted into `own` and logged dirty.
    seen: Vec<u64>,
    template: Option<Template>,
}

#[derive(Copy, Clone)]
struct Template {
    gpa: u64,
    size: u64,
    host: *const u8,
}

/// A registered template window. It outlives the attach (KVM only reads
/// it through a shadow leaf of the slot attached to it, and those are
/// dropped at every attach and detach).
#[derive(Copy, Clone)]
struct Window {
    host: u64,
    size: u64,
    last_use: u64,
}

#[inline]
fn bit(v: &[u64], i: u64) -> bool {
    v.get((i / 64) as usize)
        .is_some_and(|w| (w >> (i % 64)) & 1 != 0)
}

#[inline]
fn set_bit(v: &mut [u64], i: u64) {
    if let Some(w) = v.get_mut((i / 64) as usize) {
        *w |= 1 << (i % 64);
    }
}

#[inline]
fn clear_bit(v: &mut [u64], i: u64) {
    if let Some(w) = v.get_mut((i / 64) as usize) {
        *w &= !(1 << (i % 64));
    }
}

fn einval() -> io::Error {
    io::Error::from_raw_os_error(libc::EINVAL)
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
    tracks: [Track; OFFSCRIPT_RING_MAX_SLOTS as usize],
    /// Shadow 4 KiB leaves of template slots by target GPA page: `(table
    /// offset, index)`. Entries go stale when tables are dropped and are
    /// checked against the entry before use.
    rmap: HashMap<u64, Vec<(u32, u16)>>,
    windows: [Option<Window>; TEMPLATE_WINDOWS],
    window_clock: u64,
    guest_pml4: u64,
    in_handler: bool,
    pool_next: u64,
    pool_free: Vec<u64>,
    loaded_fs: u64,
    loaded_gs: u64,
    tsc_khz: u64,
    /// Open `/proc/self/pagemap` handle for `ring_hva_private` adoption checks.
    pagemap: Option<std::fs::File>,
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
            tracks: std::array::from_fn(|_| Track::default()),
            rmap: HashMap::new(),
            windows: [None; TEMPLATE_WINDOWS],
            window_clock: 0,
            guest_pml4: 0,
            in_handler: false,
            pool_next: OFF_POOL,
            pool_free: Vec::new(),
            loaded_fs: 0,
            loaded_gs: 0,
            tsc_khz,
            pagemap: std::fs::File::open("/proc/self/pagemap").ok(),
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
        // A replaced slot starts over: no template, no dirty bits.
        let idx = slot.slot as usize;
        self.detach_template(idx);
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
        let new = (slot.memory_size != 0).then_some(Slot {
            idx,
            gpa: slot.guest_phys_addr,
            len: slot.memory_size,
            host: slot.userspace_addr as *mut u8,
            flags: slot.flags,
        });
        let words = if new.is_some_and(|s| s.writable()) {
            (slot.memory_size / PAGE_SIZE).div_ceil(64) as usize
        } else {
            0
        };
        self.tracks[idx] = Track {
            dirty: vec![0; words],
            own: vec![0; words],
            seen: vec![0; words],
            template: None,
        };
        self.slots[idx] = new;
        self.flush_all();
        Ok(())
    }

    // -- templates and dirty logs -------------------------------------------

    /// Forget slot `idx`'s template (its window stays registered).
    fn detach_template(&mut self, idx: usize) {
        if self.tracks[idx].template.take().is_some() {
            self.tracks[idx].own.fill(0);
            self.tracks[idx].seen.fill(0);
        }
    }

    /// Mirror `offscript_ring.c:ring_hva_private`: is the host page at `hva`
    /// already private anonymous memory (never faulting anything in)?
    fn is_hva_private(&self, hva: usize) -> bool {
        use std::os::unix::fs::FileExt;
        const PRESENT: u64 = 1 << 63;
        const SWAPPED: u64 = 1 << 62;
        const FILE_OR_SHARED: u64 = 1 << 61;
        let Some(ref file) = self.pagemap else {
            return false;
        };
        let mut buf = [0u8; 8];
        let off = ((hva as u64) >> 12) * 8;
        if file.read_exact_at(&mut buf, off).is_err() {
            return false;
        }
        let e = u64::from_le_bytes(buf);
        (e & PRESENT != 0 && e & FILE_OR_SHARED == 0) || e & SWAPPED != 0
    }

    /// Mirror `offscript_ring.c:ring_ps_get(adopt=true)`: on first touch of a
    /// template slot page after attach, `RESET_RECLAIM`, or `INVAL_RANGE`, a
    /// slot page the VMM already holds as private anonymous memory is adopted
    /// as the slot's own page and logged dirty.
    fn ensure_template_pstate(&mut self, idx: usize, p: u64) {
        let Some(slot) = self.slots[idx] else { return };
        if self.tracks[idx].template.is_none() || bit(&self.tracks[idx].seen, p) {
            return;
        }
        set_bit(&mut self.tracks[idx].seen, p);
        let hva = slot.host as usize + (p * PAGE_SIZE) as usize;
        if !bit(&self.tracks[idx].own, p) && self.is_hva_private(hva) {
            set_bit(&mut self.tracks[idx].own, p);
            set_bit(&mut self.tracks[idx].dirty, p);
        }
    }

    /// Guest-physical base of a window registered for `host..+size`: an
    /// already registered one, else a free one, else the least recently
    /// used one no slot is attached to (re-registered).
    fn template_window(&mut self, host: u64, size: u64) -> io::Result<u64> {
        let gpa = |w: usize| TEMPLATE_GPA + w as u64 * TEMPLATE_GPA_STRIDE;
        self.window_clock += 1;
        let clock = self.window_clock;
        let hit = |w: &Option<Window>| w.is_some_and(|w| w.host == host && w.size == size);
        if let Some(w) = self.windows.iter().position(hit) {
            if let Some(window) = &mut self.windows[w] {
                window.last_use = clock;
            }
            return Ok(gpa(w));
        }
        let attached = |w: usize| {
            self.tracks
                .iter()
                .any(|t| t.template.is_some_and(|t| t.gpa == gpa(w)))
        };
        let w = (0..TEMPLATE_WINDOWS)
            .filter(|&w| !attached(w))
            .min_by_key(|&w| self.windows[w].map_or(0, |w| w.last_use))
            .ok_or_else(einval)?;
        let region = |memory_size, userspace_addr| kvm_userspace_memory_region {
            slot: TEMPLATE_KVM_SLOT + w as u32,
            flags: KVM_MEM_READONLY,
            guest_phys_addr: gpa(w),
            memory_size,
            userspace_addr,
        };
        // SAFETY: deleting a slot (size 0) maps nothing; the caller keeps a
        // template mapped while attached (the module's contract), and KVM
        // only reads a window through a leaf of the slot attached to it.
        unsafe {
            if self.windows[w].take().is_some() {
                self._vm
                    .set_user_memory_region(region(0, 0))
                    .map_err(kvm_err)?;
            }
            self._vm
                .set_user_memory_region(region(size, host))
                .map_err(kvm_err)?;
        }
        self.windows[w] = Some(Window {
            host,
            size,
            last_use: clock,
        });
        Ok(gpa(w))
    }

    fn set_slot_template(&mut self, t: &RingSlotTemplate) -> io::Result<()> {
        let idx = t.slot as usize;
        let slot = self.slots.get(idx).copied().flatten().ok_or_else(einval)?;
        let enable = t.flags & OFFSCRIPT_RING_TEMPLATE_ENABLE != 0;
        if !slot.writable() || t.flags & !OFFSCRIPT_RING_TEMPLATE_ENABLE != 0 {
            return Err(einval());
        }
        if enable
            && (t.template_size == 0
                || !t.template_size.is_multiple_of(PAGE_SIZE)
                || t.template_size > slot.len
                || t.template_size > TEMPLATE_GPA_STRIDE
                || t.template_userspace_addr == 0
                || !t.template_userspace_addr.is_multiple_of(PAGE_SIZE))
        {
            return Err(einval());
        }
        self.detach_template(idx);
        if enable {
            let gpa = self.template_window(t.template_userspace_addr, t.template_size)?;
            let track = &mut self.tracks[idx];
            // Match `offscript_ring.c:ring_set_template`: fresh pstate cache and
            // cleared dirty bitmap; host-private pages adopt lazily on touch.
            track.dirty.fill(0);
            track.own.fill(0);
            track.seen.fill(0);
            track.template = Some(Template {
                gpa,
                size: t.template_size,
                host: t.template_userspace_addr as *const u8,
            });
        }
        self.flush_all();
        Ok(())
    }

    fn reset_dirty(&mut self, r: &mut RingResetDirty) -> io::Result<()> {
        let idx = r.slot as usize;
        let slot = self.slots.get(idx).copied().flatten().ok_or_else(einval)?;
        let tpl = self.tracks[idx].template.ok_or_else(einval)?;
        if r.flags & !OFFSCRIPT_RING_RESET_RECLAIM != 0 {
            return Err(einval());
        }
        let reclaim = r.flags & OFFSCRIPT_RING_RESET_RECLAIM != 0;
        let mut count = 0u64;
        for w in 0..self.tracks[idx].dirty.len() {
            let mut bits = std::mem::take(&mut self.tracks[idx].dirty[w]);
            while bits != 0 {
                let p = w as u64 * 64 + u64::from(bits.trailing_zeros());
                bits &= bits - 1;
                let off = p * PAGE_SIZE;
                if reclaim {
                    self.rmap_update(slot.gpa + off, |_| 0);
                    clear_bit(&mut self.tracks[idx].own, p);
                    clear_bit(&mut self.tracks[idx].seen, p);
                } else {
                    self.rmap_update(slot.gpa + off, |e| e & !RW);
                    // SAFETY: page `p` lies inside the slot, and inside the
                    // template when `off < size`.
                    unsafe {
                        let dst = slot.host.add(off as usize);
                        if off < tpl.size {
                            ptr::copy_nonoverlapping(
                                tpl.host.add(off as usize),
                                dst,
                                PAGE_SIZE as usize,
                            );
                        } else {
                            ptr::write_bytes(dst, 0, PAGE_SIZE as usize);
                        }
                    }
                }
                count += 1;
            }
        }
        if reclaim {
            self.tracks[idx].own.fill(0);
            self.tracks[idx].seen.fill(0);
            self.flush_all();
        }
        r.pages_reset = count;
        Ok(())
    }

    fn get_dirty_log(&mut self, log: &RingDirtyLog) -> io::Result<()> {
        let idx = log.slot as usize;
        let slot = self.slots.get(idx).copied().flatten().ok_or_else(einval)?;
        let words = self.tracks[idx].dirty.len();
        if !slot.writable()
            || log.flags & !OFFSCRIPT_RING_DIRTY_CLEAR != 0
            || log.bitmap_userspace_addr == 0
            || log.bitmap_size < (words * 8) as u64
        {
            return Err(einval());
        }
        let out = log.bitmap_userspace_addr as *mut u64;
        for (i, &w) in self.tracks[idx].dirty.iter().enumerate() {
            // SAFETY: the caller's buffer holds `bitmap_size >= words * 8` bytes.
            unsafe { out.add(i).write_unaligned(w) };
        }
        if log.flags & OFFSCRIPT_RING_DIRTY_CLEAR == 0 {
            return Ok(());
        }
        // Write-protect the reported pages so the next write sets their bits.
        if self.tracks[idx].template.is_some() {
            for w in 0..words {
                let mut bits = std::mem::take(&mut self.tracks[idx].dirty[w]);
                while bits != 0 {
                    let p = w as u64 * 64 + u64::from(bits.trailing_zeros());
                    bits &= bits - 1;
                    self.rmap_update(slot.gpa + p * PAGE_SIZE, |e| e & !RW);
                }
            }
        } else if self.tracks[idx].dirty.iter().any(|&w| w != 0) {
            self.tracks[idx].dirty.fill(0);
            self.flush_all();
        }
        Ok(())
    }

    /// The guest writes page `p` of slot `idx` (a fault or a frame the
    /// emulator pushes): with a template, its first write fills the slot's
    /// page from the template and moves aliases off the template page.
    fn touch_for_write(&mut self, idx: usize, p: u64) {
        let Some(slot) = self.slots[idx] else { return };
        self.ensure_template_pstate(idx, p);
        let track = &mut self.tracks[idx];
        if let Some(tpl) = track.template
            && !bit(&track.own, p)
        {
            set_bit(&mut track.own, p);
            let off = p * PAGE_SIZE;
            if off < tpl.size {
                // SAFETY: page `p` lies inside the slot and the template.
                unsafe {
                    ptr::copy_nonoverlapping(
                        tpl.host.add(off as usize),
                        slot.host.add(off as usize),
                        PAGE_SIZE as usize,
                    );
                }
                self.rmap_update(tpl.gpa + off, |_| 0);
            }
        }
        set_bit(&mut self.tracks[idx].dirty, p);
    }

    /// Record the shadow leaf `(table, idx)` of a template slot mapping `page`.
    fn rmap_add(&mut self, page: u64, table: u64, idx: usize) {
        let r = self.region();
        let entry = (table as u32, idx as u16);
        let list = self.rmap.entry(page).or_default();
        list.retain(|&(t, i)| {
            let e = r.get(u64::from(t), usize::from(i));
            (t, i) != entry && e & P != 0 && e & PS == 0 && e & ADDR_MASK == page
        });
        list.push(entry);
    }

    /// Rewrite every live 4 KiB leaf that maps `page` with `f`.
    fn rmap_update(&mut self, page: u64, f: impl Fn(u64) -> u64) {
        let r = self.region();
        let Some(list) = self.rmap.get_mut(&page) else {
            return;
        };
        list.retain(|&(t, i)| {
            let e = r.get(u64::from(t), usize::from(i));
            if e & P == 0 || e & PS != 0 || e & ADDR_MASK != page {
                return false;
            }
            let n = f(e);
            r.set(u64::from(t), usize::from(i), n);
            n & P != 0
        });
        if list.is_empty() {
            self.rmap.remove(&page);
        }
    }

    // -- guest memory ------------------------------------------------------

    fn slot_covering(&self, gpa: u64, len: u64) -> Option<Slot> {
        self.slots
            .iter()
            .flatten()
            .find(|s| gpa >= s.gpa && gpa.checked_add(len).is_some_and(|end| end <= s.gpa + s.len))
            .copied()
    }

    /// The guest's view of `len` bytes at `gpa` (one page at most): the
    /// template while a template slot's page is clean, else slot memory.
    fn gpa_view(&mut self, gpa: u64, len: u64) -> Option<*const u8> {
        let s = self.slot_covering(gpa, len)?;
        let off = gpa - s.gpa;
        self.ensure_template_pstate(s.idx, off / PAGE_SIZE);
        let track = &self.tracks[s.idx];
        if let Some(tpl) = track.template
            && off < tpl.size
            && !bit(&track.own, off / PAGE_SIZE)
        {
            // SAFETY: in bounds of the template (`size` is page-aligned).
            return Some(unsafe { tpl.host.add(off as usize) });
        }
        // SAFETY: in bounds of the registered host range.
        Some(unsafe { s.host.add(off as usize) })
    }

    fn read_gpa_u64(&mut self, gpa: u64) -> Option<u64> {
        let p = self.gpa_view(gpa, 8)?;
        // SAFETY: 8 readable bytes (checked above).
        Some(unsafe { ptr::read_unaligned(p.cast::<u64>()) })
    }

    /// Walk the guest's own tables for `gva`.
    fn walk_guest(&mut self, gva: u64) -> Option<Leaf> {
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

    /// The slot and GPA behind `len <= 4 KiB - (gva % 4 KiB)` bytes at `gva`.
    fn guest_gpa(&mut self, gva: u64, len: u64, write: bool) -> Option<(Slot, u64)> {
        let leaf = self.walk_guest(gva)?;
        let gpa = leaf.base + (gva & (leaf.size - 1));
        let slot = self.slot_covering(gpa, len)?;
        if write && (!leaf.rw || !slot.writable()) {
            return None;
        }
        Some((slot, gpa))
    }

    /// Split `[gva, gva + len)` at page boundaries: `(va, offset, bytes)`.
    fn chunks(gva: u64, len: usize) -> impl Iterator<Item = Option<(u64, usize, usize)>> {
        let mut done = 0usize;
        std::iter::from_fn(move || {
            if done >= len {
                return None;
            }
            let Some(va) = gva.checked_add(done as u64) else {
                done = len;
                return Some(None);
            };
            let chunk = ((PAGE_SIZE - (va & (PAGE_SIZE - 1))) as usize).min(len - done);
            let item = (va, done, chunk);
            done += chunk;
            Some(Some(item))
        })
    }

    fn read_guest(&mut self, gva: u64, buf: &mut [u8]) -> Option<()> {
        for item in Self::chunks(gva, buf.len()) {
            let (va, off, n) = item?;
            let (_, gpa) = self.guest_gpa(va, n as u64, false)?;
            let p = self.gpa_view(gpa, n as u64)?;
            // SAFETY: `p` has `n` readable bytes; `off .. off + n` is in `buf`.
            unsafe { ptr::copy_nonoverlapping(p, buf.as_mut_ptr().add(off), n) }
        }
        Some(())
    }

    /// Write guest memory the way a guest store would (dirty bits, template
    /// copy-on-write).
    fn write_guest(&mut self, gva: u64, bytes: &[u8]) -> Option<()> {
        for item in Self::chunks(gva, bytes.len()) {
            let (va, off, n) = item?;
            let (slot, gpa) = self.guest_gpa(va, n as u64, true)?;
            self.touch_for_write(slot.idx, (gpa - slot.gpa) / PAGE_SIZE);
            // SAFETY: `n` writable bytes of slot memory at `gpa`.
            unsafe {
                ptr::copy_nonoverlapping(
                    bytes.as_ptr().add(off),
                    slot.host.add((gpa - slot.gpa) as usize),
                    n,
                )
            }
        }
        Some(())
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

    /// Install a leaf; returns the table and index it was written to.
    fn install(&mut self, gva: u64, size: u64, pte: u64) -> Option<(u64, usize)> {
        let pdpt = self.ensure_table(OFF_ROOT, ((gva >> 39) & 0x1ff) as usize)?;
        let pd = self.ensure_table(pdpt, ((gva >> 30) & 0x1ff) as usize)?;
        let pd_idx = ((gva >> 21) & 0x1ff) as usize;
        let old = self.region().get(pd, pd_idx);
        if size == HUGE {
            if old & P != 0 && old & PS == 0 {
                self.free_table(old);
            }
            self.region().set(pd, pd_idx, pte);
            Some((pd, pd_idx))
        } else {
            let pt = if old & P != 0 && old & PS == 0 {
                (old & ADDR_MASK) - EMU_GPA
            } else {
                let pt = self.alloc_table()?;
                self.region().set(pd, pd_idx, (EMU_GPA + pt) | P | RW | US);
                pt
            };
            let idx = ((gva >> 12) & 0x1ff) as usize;
            self.region().set(pt, idx, pte);
            Some((pt, idx))
        }
    }

    fn has_template(&self, slot: &Slot) -> bool {
        self.tracks[slot.idx].template.is_some()
    }

    /// Mirror the guest mapping of `gva` if it allows the faulting access.
    fn try_fill(&mut self, gva: u64, error_code: u64, run: &mut RingRun) -> Fill {
        let Some(leaf) = self.walk_guest(gva) else {
            return Fill::NotPresent;
        };
        let in_leaf = gva & (leaf.size - 1);
        let huge = leaf.base + (in_leaf & !(HUGE - 1));
        // Template slots track (and alias) every 4 KiB page on its own.
        let (gpa, size) = if leaf.size >= HUGE
            && self
                .slot_covering(huge, HUGE)
                .is_some_and(|s| !self.has_template(&s))
        {
            (huge, HUGE)
        } else {
            (leaf.base + (in_leaf & !(PAGE_SIZE - 1)), PAGE_SIZE)
        };
        let Some(slot) = self.slot_covering(gpa, size) else {
            return Fill::Violation;
        };
        let rw = leaf.rw && slot.writable();
        let nx = leaf.nx || slot.flags & OFFSCRIPT_RING_MEM_EXECUTABLE == 0;
        let write = error_code & PF_WRITE != 0;
        if (write && !rw) || (error_code & PF_FETCH != 0 && nx) {
            return Fill::Violation;
        }
        let p = (gpa - slot.gpa) / PAGE_SIZE;
        let (target, map_rw) = match self.tracks[slot.idx].template {
            Some(_) if write => {
                self.touch_for_write(slot.idx, p);
                (gpa, rw)
            }
            Some(tpl) => {
                self.ensure_template_pstate(slot.idx, p);
                let track = &self.tracks[slot.idx];
                if bit(&track.own, p) {
                    (gpa, rw && bit(&track.dirty, p))
                } else if p * PAGE_SIZE < tpl.size {
                    (tpl.gpa + p * PAGE_SIZE, false)
                } else {
                    (gpa, false)
                }
            }
            None => {
                // Without a template a writable leaf counts as written.
                if rw {
                    for q in p..p + size / PAGE_SIZE {
                        set_bit(&mut self.tracks[slot.idx].dirty, q);
                    }
                }
                (gpa, rw)
            }
        };
        let pte = target
            | P
            | US
            | if map_rw { RW } else { 0 }
            | if nx { NX } else { 0 }
            | if size == HUGE { PS } else { 0 };
        let va = gva & !(size - 1);
        let at = match self.install(va, size, pte) {
            Some(at) => at,
            None => {
                self.flush_all();
                match self.install(va, size, pte) {
                    Some(at) => at,
                    None => return Fill::Violation,
                }
            }
        };
        if self.has_template(&slot) {
            self.rmap_add(target, at.0, at.1);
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

    /// Drop every shadow table (dirty bits and template pages stay).
    fn flush_all(&mut self) {
        let r = self.region();
        for idx in 0..511 {
            r.set(OFF_ROOT, idx, 0);
        }
        self.pool_next = OFF_POOL;
        self.pool_free.clear();
        self.rmap.clear();
    }

    /// `INVAL_RANGE(all)` / `SET_GUEST_PML4`: [`Self::flush_all`], and the
    /// module drops its cached template pstates (`ring_tmpl_clear_all`),
    /// keeping the dirty bitmap; host-private pages adopt lazily on next touch.
    fn inval_all(&mut self) {
        self.flush_all();
        for track in &mut self.tracks {
            if track.template.is_some() {
                track.seen.fill(0);
                track.own.fill(0);
            }
        }
    }

    /// Surgical `INVAL_RANGE` for aligned `[start, end)` (`0 <= start <= end <= USER_TOP`),
    /// mirroring v3 `offscript_ring.c:ring_inval`.
    fn inval_subrange(&mut self, start: u64, end: u64) {
        if start >= end {
            return;
        }
        if start == 0 && end == USER_TOP {
            self.inval_all();
            return;
        }
        if self.guest_pml4 != 0 {
            for slot in self.slots.iter().flatten() {
                if self.tracks[slot.idx].template.is_none()
                    && end > slot.gpa
                    && start < slot.gpa + slot.len
                {
                    self.inval_all();
                    return;
                }
            }
        }
        self.drop_range(start, (end - start) / PAGE_SIZE);
        for idx in 0..OFFSCRIPT_RING_MAX_SLOTS as usize {
            let Some(slot) = self.slots[idx] else { continue };
            let Some(tpl) = self.tracks[idx].template else { continue };
            if end <= slot.gpa || start >= slot.gpa + slot.len {
                continue;
            }
            let p_lo = (start.max(slot.gpa) - slot.gpa) / PAGE_SIZE;
            let p_hi = (end.min(slot.gpa + slot.len) - slot.gpa) / PAGE_SIZE;
            for p in p_lo..p_hi {
                let off = p * PAGE_SIZE;
                self.rmap_update(slot.gpa + off, |_| 0);
                if off < tpl.size {
                    self.rmap_update(tpl.gpa + off, |_| 0);
                }
                clear_bit(&mut self.tracks[idx].own, p);
                clear_bit(&mut self.tracks[idx].seen, p);
            }
        }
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

    /// A memfd of `pages` pages where page `p` starts with `base + p`, its
    /// shared read-only view (the template) and a private CoW mapping (the
    /// slot), as `MaterializedSnapshot` maps them.
    fn template_memfd(pages: usize, base: u32) -> (std::os::fd::OwnedFd, HostMapping, HostMapping) {
        use std::os::fd::{AsRawFd, FromRawFd};
        let len = pages * PAGE_SIZE as usize;
        // SAFETY: plain syscalls on a fresh descriptor.
        unsafe {
            let fd = libc::syscall(
                libc::SYS_memfd_create,
                c"ring-emu-test".as_ptr(),
                libc::MFD_CLOEXEC,
            );
            assert!(fd >= 0);
            let fd = std::os::fd::OwnedFd::from_raw_fd(fd as i32);
            assert_eq!(libc::ftruncate(fd.as_raw_fd(), len as libc::off_t), 0);
            for p in 0..pages {
                let v = (base + p as u32).to_le_bytes();
                let off = (p * PAGE_SIZE as usize) as libc::off_t;
                assert_eq!(libc::pwrite(fd.as_raw_fd(), v.as_ptr().cast(), 4, off), 4);
            }
            let map = |prot, flags| {
                let raw = libc::mmap(ptr::null_mut(), len, prot, flags, fd.as_raw_fd(), 0);
                assert_ne!(raw, libc::MAP_FAILED);
                HostMapping::from_raw_parts(raw.cast(), len)
            };
            let view = map(libc::PROT_READ, libc::MAP_SHARED);
            let slot = map(libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE);
            (fd, view, slot)
        }
    }

    /// The template / dirty-log ioctls on a hand-built CPL3 guest whose data
    /// slot is mapped at two guest addresses (an identity window and an
    /// upper alias, like Slot 3's GC heap window).
    #[test]
    fn ring_emu_slot_template_aliases_dirty_log_and_resets() {
        use crate::ring_backend::GuestVm;
        use std::sync::Arc;
        let Ok(kvm) = Kvm::new() else {
            eprintln!("skipping: needs /dev/kvm");
            return;
        };
        const CODE_GPA: u64 = 0x10_0000;
        const PT_GPA: u64 = 0x20_0000;
        const DATA_GPA: u64 = 0x40_0000;
        const ALIAS: u64 = 0x0100_0000_0000;
        const PAGES: u64 = 16;
        let pg = |p: u64| p * PAGE_SIZE;
        let dev = Arc::new(RingEmulator::new(&kvm).unwrap());
        let vm = GuestVm::Ring(dev.clone());

        // Code: `mov eax, [rcx]; out dx, eax` at +0, `mov [rcx], eax; out dx, eax` at +0x10.
        let mut code = HostMapping::anonymous(PAGE_SIZE as usize, false).unwrap();
        code.as_mut_slice()[..3].copy_from_slice(&[0x8b, 0x01, 0xef]);
        code.as_mut_slice()[0x10..0x13].copy_from_slice(&[0x89, 0x01, 0xef]);
        // Guest tables: PML4, PDPT, PD, PT(code), PT(data), and PDPT/PD/PT of the alias.
        let mut tables = HostMapping::anonymous(8 * PAGE_SIZE as usize, false).unwrap();
        let mut t = |i: u64, idx: u64, v: u64| {
            let off = (pg(i) + idx * 8) as usize;
            tables.as_mut_slice()[off..off + 8].copy_from_slice(&v.to_le_bytes());
        };
        let up = P | RW | US;
        t(0, 0, (PT_GPA + pg(1)) | up);
        t(1, 0, (PT_GPA + pg(2)) | up);
        t(2, 0, (PT_GPA + pg(3)) | up);
        t(2, 2, (PT_GPA + pg(4)) | up);
        t(3, CODE_GPA / PAGE_SIZE, CODE_GPA | P | US);
        t(0, (ALIAS >> 39) & 0x1ff, (PT_GPA + pg(5)) | up);
        t(5, 0, (PT_GPA + pg(6)) | up);
        t(6, 0, (PT_GPA + pg(7)) | up);
        for p in 0..PAGES {
            t(4, p, (DATA_GPA + pg(p)) | up | NX);
            t(7, p, (DATA_GPA + pg(p)) | up | NX);
        }
        let (_fd_a, view_a, data) = template_memfd(PAGES as usize, 0xa000);
        let slot = |slot, flags, gpa, m: &HostMapping| RingMemSlot {
            slot,
            flags,
            guest_phys_addr: gpa,
            memory_size: m.len() as u64,
            userspace_addr: m.as_ptr() as u64,
        };
        let ro_x = OFFSCRIPT_RING_MEM_READONLY | OFFSCRIPT_RING_MEM_EXECUTABLE;
        dev.set_mem_slot(&slot(0, ro_x, CODE_GPA, &code)).unwrap();
        dev.set_mem_slot(&slot(2, 0, PT_GPA, &tables)).unwrap();
        dev.set_mem_slot(&slot(3, 0, DATA_GPA, &data)).unwrap();
        dev.set_guest_pml4(PT_GPA).unwrap();

        let run = std::cell::RefCell::new(Box::new(RingRun::default()));
        let call = |rip: u64, rcx: u64, rax: u64| -> (u32, u64) {
            let mut run = run.borrow_mut();
            run.regs = RingRegs {
                rip: CODE_GPA + rip,
                rcx,
                rax,
                rdx: 0x77,
                rsp: 0x7000,
                rflags: RING_RFLAGS_FIXED,
                ..Default::default()
            };
            dev.run(NonNull::from(&mut **run)).unwrap();
            assert_eq!(
                run.exit_reason, OFFSCRIPT_RING_EXIT_HYPERCALL,
                "fault at {:#x}",
                run.fault_addr
            );
            (run.hypercall_arg, run.hw_pf_resolved)
        };
        let read = |gva: u64| call(0, gva, 0).0;
        let id = |p: u64| DATA_GPA + pg(p);
        let alias = |p: u64| ALIAS + pg(p);
        let log = |clear: bool| vm.ring_dirty_log(3, data.len(), clear).unwrap().unwrap()[0];
        let host =
            |p: u64| u32::from_le_bytes(data.as_slice()[pg(p) as usize..][..4].try_into().unwrap());
        let own = |dev: &RingEmulator| dev.lock().tracks[3].own[0];

        // Without a template every writable leaf counts as dirty.
        assert_eq!(read(id(1)), 0xa001);
        assert_eq!(log(true), 1 << 1);
        assert!(vm.set_slot_template(3, Some(&view_a)).unwrap());

        // Reads map the template read-only: nothing is copied or dirtied.
        assert_eq!(read(id(3)), 0xa003);
        assert_eq!(read(alias(3)), 0xa003);
        assert_eq!((log(false), own(&dev)), (0, 0));

        // A write through one alias is seen through the other.
        let write = |gva: u64, v: u32| call(0x10, gva, u64::from(v));
        write(alias(3), 0x1234);
        assert_eq!(read(id(3)), 0x1234);
        assert_eq!(read(alias(3)), 0x1234);
        write(id(5), 0x5555);
        assert_eq!(read(alias(5)), 0x5555);
        assert_eq!(log(false), (1 << 3) | (1 << 5));
        assert_eq!((host(3), host(5), host(4)), (0x1234, 0x5555, 0xa004));

        // Fast reset: the dirty pages are restored in place, every leaf stays.
        assert_eq!(vm.reset_dirty(3, 0).unwrap(), 2);
        assert_eq!(log(false), 0);
        let (_, faults) = call(0, id(3), 0);
        for p in [3, 5] {
            assert_eq!(
                (read(id(p)), read(alias(p))),
                (0xa000 + p as u32, 0xa000 + p as u32)
            );
        }
        assert_eq!(
            call(0, id(3), 0).1,
            faults,
            "reads after a reset need no fault"
        );
        assert_eq!((host(3), host(5)), (0xa003, 0xa005));

        // The pages are write-protected again: the next write is logged.
        write(alias(3), 0x5678);
        assert_eq!(read(id(3)), 0x5678);
        assert_eq!(log(false), 1 << 3);
        assert_eq!(vm.reset_dirty(3, 0).unwrap(), 1);
        assert_eq!(read(alias(3)), 0xa003);

        // `DIRTY_CLEAR` reports, clears and write-protects.
        write(id(7), 7);
        assert_eq!(log(true), 1 << 7);
        assert_eq!(log(false), 0);
        write(alias(7), 8);
        assert_eq!(log(false), 1 << 7);
        assert_eq!(read(id(7)), 8);
        assert_eq!(vm.reset_dirty(3, 0).unwrap(), 1);
        assert_eq!(read(id(7)), 0xa007);

        // Reclaim forgets the dirty pages; the host then discards them.
        write(id(9), 9);
        assert_eq!(vm.reset_dirty(3, OFFSCRIPT_RING_RESET_RECLAIM).unwrap(), 1);
        assert_eq!(own(&dev) & (1 << 9), 0);
        // SAFETY: the slot mapping is live.
        assert_eq!(
            unsafe { libc::madvise(data.as_mut_ptr().cast(), data.len(), libc::MADV_DONTNEED) },
            0
        );
        dev.inval_all().unwrap();
        assert_eq!(own(&dev), 0, "INVAL drops the clean copies");
        assert_eq!(
            (read(id(9)), read(alias(9)), host(9)),
            (0xa009, 0xa009, 0xa009)
        );

        // Another template: remap the slot onto it and attach it.
        let (_fd_b, view_b, data_b) = template_memfd(PAGES as usize, 0xb000);
        // SAFETY: same length, replacing the live slot mapping in place.
        unsafe {
            use std::os::fd::AsRawFd;
            let raw = libc::mmap(
                data.as_mut_ptr().cast(),
                data.len(),
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_FIXED,
                _fd_b.as_raw_fd(),
                0,
            );
            assert_eq!(raw, data.as_mut_ptr().cast());
        }
        drop(data_b);
        assert!(vm.set_slot_template(3, Some(&view_b)).unwrap());
        assert_eq!(vm.reset_dirty(3, OFFSCRIPT_RING_RESET_RECLAIM).unwrap(), 0);
        dev.inval_all().unwrap();
        assert_eq!(
            (read(id(2)), read(alias(11)), host(2)),
            (0xb002, 0xb00b, 0xb002)
        );
        write(alias(4), 44);
        assert_eq!((read(id(4)), log(false)), (44, 1 << 4));

        // Detached, the slot's own memory is the guest's view again.
        assert!(vm.set_slot_template(3, None).unwrap());
        assert_eq!((read(id(4)), read(id(6))), (44, 0xb006));

        // Invalid requests.
        let einval =
            |r: io::Result<()>| assert_eq!(r.unwrap_err().raw_os_error(), Some(libc::EINVAL));
        einval(dev.set_slot_template(&RingSlotTemplate {
            slot: 3,
            flags: OFFSCRIPT_RING_TEMPLATE_ENABLE,
            template_userspace_addr: view_b.as_ptr() as u64,
            template_size: data.len() as u64 + PAGE_SIZE,
        }));
        einval(dev.set_slot_template(&RingSlotTemplate {
            slot: 0,
            flags: OFFSCRIPT_RING_TEMPLATE_ENABLE,
            template_userspace_addr: view_b.as_ptr() as u64,
            template_size: PAGE_SIZE,
        }));
        einval(dev.reset_dirty(&mut RingResetDirty {
            slot: 3,
            ..Default::default()
        }));
        let mut small = [0u8; 4];
        einval(dev.get_dirty_log(&RingDirtyLog {
            slot: 3,
            flags: 0,
            bitmap_userspace_addr: small.as_mut_ptr() as u64,
            bitmap_size: 4,
        }));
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
