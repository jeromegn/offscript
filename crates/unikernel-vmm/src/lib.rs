//! Co-designed `kvm-ioctls` microVM runner for `offscript-unikernel`.
//!
//! Enters 64-bit Long Mode directly on instruction #1 (`KVM_SET_SREGS` +
//! `KVM_SET_REGS`), maps shared kernel/runtime code read-only on 2 MiB
//! boundaries, executes precompiled `.cwasm` in-place from Slot 1, and handles
//! guest exits synchronously via `OUT dx, eax` (`kvm_run.io`) with zero VirtIO,
//! zero `eventfd`s, and zero extra `KVM_GET_REGS` ioctls on the hot path.

use anyhow::{Context, Result, bail, ensure};
use kvm_bindings::{
    KVM_MAX_CPUID_ENTRIES, KVM_MEM_LOG_DIRTY_PAGES, KVM_MEM_READONLY, MsrList, Msrs,
    kvm_msr_entry, kvm_regs, kvm_userspace_memory_region, kvm_xcrs,
};
use kvm_ioctls::{Kvm, VcpuExit, VcpuFd, VmFd};
use object::elf::{PF_W, PT_LOAD};
use object::read::elf::{ElfFile64, FileHeader as _, ProgramHeader as _};
use object::Endianness;
use offscript_unikernel_abi::*;
use std::ptr;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use wasmtime::{Collector, Config, Engine};

const PTE_P: u64 = 1 << 0;
const PTE_RW: u64 = 1 << 1;
const PTE_PS: u64 = 1 << 7;
const PTE_NX: u64 = 1 << 63;

const CR0_PE: u64 = 1 << 0;
const CR0_MP: u64 = 1 << 1;
const CR0_ET: u64 = 1 << 4;
const CR0_NE: u64 = 1 << 5;
const CR0_WP: u64 = 1 << 16;
const CR0_PG: u64 = 1 << 31;

const CR4_PAE: u64 = 1 << 5;
const CR4_PGE: u64 = 1 << 7;
const CR4_OSFXSR: u64 = 1 << 9;
const CR4_OSXMMEXCPT: u64 = 1 << 10;
const CR4_FSGSBASE: u64 = 1 << 16;
const CR4_OSXSAVE: u64 = 1 << 18;

const EFER_SCE: u64 = 1 << 0;
const EFER_LME: u64 = 1 << 8;
const EFER_LMA: u64 = 1 << 10;
const EFER_NXE: u64 = 1 << 11;

const MSR_GS_BASE: u32 = 0xc000_0101;

/// Anonymous page-aligned `mmap` wrapper (supports 2 MiB THP alignment for Slot 0/3).
pub struct HostMapping {
    ptr: *mut u8,
    len: usize,
}

unsafe impl Send for HostMapping {}
unsafe impl Sync for HostMapping {}

impl HostMapping {
    pub fn anonymous(len: usize, advise_hugepage: bool) -> Result<Self> {
        ensure!(len > 0 && len.is_multiple_of(PAGE_SIZE as usize), "unaligned mapping size {len}");
        // Over-allocate by 2 MiB when hugepage alignment is requested so the
        // returned base pointer is 2 MiB-aligned in host virtual memory too
        // (required for Linux THP / KVM 2 MiB NPT hugepage promotion!).
        let align = if advise_hugepage && len >= HUGE_PAGE_SIZE as usize {
            HUGE_PAGE_SIZE as usize
        } else {
            PAGE_SIZE as usize
        };
        let reserve = len + align;
        let raw = unsafe {
            libc::mmap(
                ptr::null_mut(),
                reserve,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if raw == libc::MAP_FAILED {
            bail!("mmap({reserve}) failed: {}", std::io::Error::last_os_error());
        }
        let raw_addr = raw as usize;
        let aligned_addr = (raw_addr + align - 1) & !(align - 1);
        let prefix = aligned_addr - raw_addr;
        if prefix > 0 {
            unsafe {
                libc::munmap(raw, prefix);
            }
        }
        let suffix = reserve - prefix - len;
        if suffix > 0 {
            unsafe {
                libc::munmap((aligned_addr + len) as *mut libc::c_void, suffix);
            }
        }
        let ptr = aligned_addr as *mut u8;
        if advise_hugepage && len >= HUGE_PAGE_SIZE as usize {
            unsafe {
                libc::madvise(ptr.cast(), len, libc::MADV_HUGEPAGE);
            }
        }
        Ok(Self { ptr, len })
    }

    pub fn clone_cow_from(src: &[u8]) -> Result<Self> {
        let mut mapping = Self::anonymous(src.len(), false)?;
        mapping.as_mut_slice().copy_from_slice(src);
        Ok(mapping)
    }

    #[inline]
    pub fn as_ptr(&self) -> *const u8 {
        self.ptr
    }

    #[inline]
    pub fn as_mut_ptr(&self) -> *mut u8 {
        self.ptr
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

impl Drop for HostMapping {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.ptr.cast(), self.len);
        }
    }
}

/// Parsed Ring-0 `offscript-unikernel` ELF image, split cleanly into:
/// - immutable Slot 0 image (`0x0020_0000`, shared across all VMs on the host!,
///   optionally containing 2 MiB-aligned `runtime.cwasm` and lazy engine `.cwasm`s), and
/// - per-VM initial `.data` template (`0x4020_0000`) + `__unikernel_bss_end`.
pub struct UnikernelImage {
    pub entry_rip: u64,
    pub slot0: HostMapping,
    pub rw_init: Vec<u8>,
    pub rw_end_gpa: u64,
    /// Optional shared `runtime.cwasm` slice packed inside Slot 0 (`(gpa, len)`).
    pub runtime_cwasm: Option<(u64, u64)>,
    /// Optional shared lazy engine `.cwasm` slices in Slot 0 (`[regex, normalizer, temporal]`).
    pub engine_cwasm: [(u64, u64); 3],
}

impl UnikernelImage {
    pub fn load_elf(elf_bytes: &[u8]) -> Result<Self> {
        Self::load_elf_with_slot0_blobs(elf_bytes, None, [None, None, None])
    }

    /// Load the unikernel ELF and optionally pack immutable `runtime.cwasm` and
    /// lazy engine `.cwasm` blobs (`[regex, normalizer, temporal]`) into the
    /// same read-only 2 MiB-hugepage Slot 0 mapping shared across all microVMs.
    pub fn load_elf_with_slot0_blobs(
        elf_bytes: &[u8],
        runtime_cwasm_bytes: Option<&[u8]>,
        engine_cwasm_bytes: [Option<&[u8]>; 3],
    ) -> Result<Self> {
        let elf = ElfFile64::<Endianness>::parse(elf_bytes)
            .context("parsing offscript-unikernel ELF64")?;
        let endian = elf.endian();
        let entry_rip = elf.elf_header().e_entry(endian);

        let mut slot0_end = SLOT0_GPA;
        let mut rw_filesz_end = KERNEL_RW_GPA;
        let mut rw_end = KERNEL_RW_GPA;
        for phdr in elf.elf_program_headers() {
            if phdr.p_type(endian) != PT_LOAD {
                continue;
            }
            let vaddr = phdr.p_vaddr(endian);
            let memsz = phdr.p_memsz(endian);
            let filesz = phdr.p_filesz(endian);
            if memsz == 0 {
                continue;
            }
            if (phdr.p_flags(endian) & PF_W) == object::elf::ProgramFlags(0) {
                ensure!(
                    vaddr >= SLOT0_GPA && vaddr + memsz <= SLOT0_GPA + SLOT0_MAX_LEN,
                    "RO PT_LOAD {vaddr:#x}..{:#x} outside Slot 0",
                    vaddr + memsz
                );
                slot0_end = slot0_end.max(vaddr + memsz);
            } else {
                ensure!(
                    vaddr >= KERNEL_RW_GPA,
                    "RW PT_LOAD {vaddr:#x} below KERNEL_RW_GPA"
                );
                rw_filesz_end = rw_filesz_end.max(vaddr + filesz);
                rw_end = rw_end.max(vaddr + memsz);
            }
        }

        // Pack optional shared `.cwasm` blobs on 4 KiB boundaries after the
        // unikernel's 2 MiB-aligned end so `Module::deserialize_raw` gets page-aligned slices.
        let mut cursor = ((slot0_end - SLOT0_GPA + HUGE_PAGE_SIZE - 1) & !(HUGE_PAGE_SIZE - 1))
            .max(HUGE_PAGE_SIZE);
        let mut place = |blob: Option<&[u8]>| -> Option<(usize, u64, u64)> {
            let bytes = blob?;
            if bytes.is_empty() {
                return None;
            }
            let off = cursor as usize;
            let gpa = SLOT0_GPA + cursor;
            let len = bytes.len() as u64;
            cursor = (cursor + len + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
            Some((off, gpa, len))
        };

        let rt_loc = place(runtime_cwasm_bytes);
        let eng_locs = [
            place(engine_cwasm_bytes[0]),
            place(engine_cwasm_bytes[1]),
            place(engine_cwasm_bytes[2]),
        ];

        let slot0_len = ((cursor + HUGE_PAGE_SIZE - 1) & !(HUGE_PAGE_SIZE - 1))
            .max(HUGE_PAGE_SIZE) as usize;
        ensure!(
            (slot0_len as u64) <= SLOT0_MAX_LEN,
            "Slot 0 image ({slot0_len} B) exceeds SLOT0_MAX_LEN"
        );
        let mut slot0 = HostMapping::anonymous(slot0_len, true)?;
        let rw_filesz_span = (rw_filesz_end - KERNEL_RW_GPA) as usize;
        let rw_span = ((rw_end - KERNEL_RW_GPA + PAGE_SIZE - 1) & !(PAGE_SIZE - 1)) as usize;
        let mut rw_init = vec![0u8; rw_filesz_span];

        for phdr in elf.elf_program_headers() {
            if phdr.p_type(endian) != PT_LOAD || phdr.p_filesz(endian) == 0 {
                continue;
            }
            let vaddr = phdr.p_vaddr(endian);
            let data = phdr
                .data(endian, elf_bytes)
                .map_err(|_| anyhow::anyhow!("invalid PT_LOAD slice"))?;
            if (phdr.p_flags(endian) & PF_W) == object::elf::ProgramFlags(0) {
                let off = (vaddr - SLOT0_GPA) as usize;
                slot0.as_mut_slice()[off..off + data.len()].copy_from_slice(data);
            } else {
                let off = (vaddr - KERNEL_RW_GPA) as usize;
                rw_init[off..off + data.len()].copy_from_slice(data);
            }
        }

        if let (Some((off, _, _)), Some(bytes)) = (rt_loc, runtime_cwasm_bytes) {
            slot0.as_mut_slice()[off..off + bytes.len()].copy_from_slice(bytes);
        }
        let mut engine_cwasm = [(0u64, 0u64); 3];
        for i in 0..3 {
            if let (Some((off, gpa, len)), Some(bytes)) = (eng_locs[i], engine_cwasm_bytes[i]) {
                slot0.as_mut_slice()[off..off + bytes.len()].copy_from_slice(bytes);
                engine_cwasm[i] = (gpa, len);
            }
        }

        Ok(Self {
            entry_rip,
            slot0,
            rw_init,
            rw_end_gpa: KERNEL_RW_GPA + rw_span as u64,
            runtime_cwasm: rt_loc.map(|(_, gpa, len)| (gpa, len)),
            engine_cwasm,
        })
    }
}

/// Precompile Wasm (or WAT) to `.cwasm` for `x86_64-unknown-none` with hardware
/// `x86-64-v3` SIMD/FMA/AVX2 enabled and single-process Spectre `cmov`s disabled.
pub fn precompile_for_unikernel(wasm_or_wat: &[u8], gc_heap_initial_bytes: u64) -> Result<Vec<u8>> {
    let mut config = Config::new();
    config
        .target("x86_64-unknown-none")
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .wasm_exceptions(true)
        .collector(Collector::Generational)
        .gc_heap_initial_size(gc_heap_initial_bytes)
        .offscript_host_entries_for_exports_only(true)
        .gc_heap_reservation(4 << 30)
        .gc_heap_guard_size(2 << 30)
        .gc_heap_reservation_for_growth(2 << 20)
        .memory_init_cow(false)
        .memory_reservation(4 << 30)
        .memory_guard_size(2 << 30)
        .memory_reservation_for_growth(2 << 20)
        .signals_based_traps(true);

    unsafe {
        // Hardware NPT/EPT already isolates each tenant VM; strip Cranelift's
        // single-process Spectre `cmov` bounds-check dependency chains.
        config.cranelift_flag_set("enable_heap_access_spectre_mitigation", "false");
        config.cranelift_flag_set("enable_table_access_spectre_mitigation", "false");
        for flag in [
            "has_sse3",
            "has_ssse3",
            "has_sse41",
            "has_sse42",
            "has_popcnt",
            "has_cmpxchg16b",
            "has_avx",
            "has_avx2",
            "has_fma",
            "has_bmi1",
            "has_bmi2",
            "has_lzcnt",
        ] {
            config.cranelift_flag_enable(flag);
        }
    }

    let engine = Engine::new(&config).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    engine
        .precompile_module(wasm_or_wat)
        .map_err(|e| anyhow::anyhow!("{e:#}"))
}

pub struct RunRequest<'a> {
    pub export_name: &'a str,
    pub call_kind: u32,
    pub args_f64: [f64; 4],
    pub repeat_calls: u32,
    pub gc_heap_initial_bytes: u64,
    pub slot3_size_bytes: usize,
}

impl<'a> Default for RunRequest<'a> {
    fn default() -> Self {
        Self {
            export_name: "main",
            call_kind: CALL_UNIT_TO_F64,
            args_f64: [0.0; 4],
            repeat_calls: 1,
            gc_heap_initial_bytes: 512 << 10,
            slot3_size_bytes: 16 << 20,
        }
    }
}

#[derive(Debug)]
pub struct RunReport {
    pub status: u32,
    pub result_bits: u64,
    pub console: String,
    pub guest_heap_hwm_bytes: u64,
    pub dirty_slot3_pages: usize,
    pub vm_setup_micros: u64,
    pub kvm_run_micros: u64,
    pub deserialize_cycles: u64,
    pub instantiate_cycles: u64,
    pub call_cycles: u64,
    pub trap_count: u32,
    pub demand_commits: u32,
    pub exits: u32,
}

impl RunReport {
    pub fn result_f64(&self) -> f64 {
        f64::from_bits(self.result_bits)
    }

    pub fn result_i32(&self) -> i32 {
        self.result_bits as i32
    }
}

/// Write initial 4-level guest page tables + GDT into `slot3` so `KVM_RUN`
/// starts directly in 64-bit Long Mode with NULL guard, stack guard, 4 KiB
/// `W^X` PTEs on Slot 1, and 2 MiB hugepages on Slots 0, 2, and 3.
fn populate_boot_tables(
    slot3: &mut [u8],
    slot0_len: usize,
    slot1_len: usize,
    slot2_len: usize,
    slot3_len: usize,
) {
    let write_u64 = |buf: &mut [u8], gpa: u64, index: usize, val: u64| {
        let off = (gpa - SLOT3_GPA) as usize + index * 8;
        buf[off..off + 8].copy_from_slice(&val.to_le_bytes());
    };

    // PML4[0] -> PDPT
    write_u64(slot3, PML4_GPA, 0, PDPT_GPA | PTE_P | PTE_RW);
    // PDPT[0] -> PD0 (0..1 GiB), PDPT[1] -> PD1 (1..2 GiB)
    write_u64(slot3, PDPT_GPA, 0, PD0_GPA | PTE_P | PTE_RW);
    write_u64(slot3, PDPT_GPA, 1, PD1_GPA | PTE_P | PTE_RW);

    // Slot 0 (0x0020_0000..): 2 MiB RX hugepages (PD0[0] stays 0 = 2 MiB NULL guard).
    let slot0_2m = slot0_len.div_ceil(HUGE_PAGE_SIZE as usize);
    for i in 0..slot0_2m {
        let gpa = SLOT0_GPA + (i as u64) * HUGE_PAGE_SIZE;
        let pd_idx = (gpa >> 21) as usize;
        write_u64(slot3, PD0_GPA, pd_idx, gpa | PTE_P | PTE_PS);
    }

    // Slot 1 (0x2000_0000..): first 16 MiB as 4 KiB PTEs initially RO + NX;
    // any bytes beyond 16 MiB as 2 MiB RO + NX PDEs split on demand by Ring0CodeMemory.
    let slot1_4k = slot1_len.div_ceil(PAGE_SIZE as usize);
    let slot1_pts = slot1_4k.div_ceil(512).min(PT_SLOT1_COUNT as usize);
    for pt_i in 0..slot1_pts {
        let pt_gpa = PT_SLOT1_POOL_GPA + (pt_i as u64) * PAGE_SIZE;
        write_u64(slot3, PD0_GPA, 256 + pt_i, pt_gpa | PTE_P);
    }
    for page_i in 0..slot1_4k.min((PT_SLOT1_COUNT as usize) * 512) {
        let gpa = SLOT1_GPA + (page_i as u64) * PAGE_SIZE;
        write_u64(slot3, PT_SLOT1_POOL_GPA, page_i, gpa | PTE_P | PTE_NX);
    }
    let slot1_2m_total = slot1_len.div_ceil(HUGE_PAGE_SIZE as usize);
    for huge_i in (PT_SLOT1_COUNT as usize)..slot1_2m_total {
        let gpa = SLOT1_GPA + (huge_i as u64) * HUGE_PAGE_SIZE;
        write_u64(slot3, PD0_GPA, 256 + huge_i, gpa | PTE_P | PTE_PS | PTE_NX);
    }

    // Slot 2 (0x3000_0000..): Guest RO + NX (2 MiB PDEs if >= 2 MiB, or 2 MiB covering page).
    let slot2_2m = slot2_len.div_ceil(HUGE_PAGE_SIZE as usize).max(1);
    for i in 0..slot2_2m {
        let gpa = SLOT2_GPA + (i as u64) * HUGE_PAGE_SIZE;
        let pd_idx = (gpa >> 21) as usize;
        write_u64(slot3, PD0_GPA, pd_idx, gpa | PTE_P | PTE_PS | PTE_NX);
    }

    // Slot 3 first 2 MiB (`0x4000_0000..0x4020_0000`): 4 KiB PT so `STACK_GUARD_GPA`
    // (`0x4001_0000`) is unmapped hardware guard page.
    write_u64(slot3, PD1_GPA, 0, PT_SLOT3_LOW_GPA | PTE_P | PTE_RW | PTE_NX);
    let guard_idx = ((STACK_GUARD_GPA - SLOT3_GPA) >> 12) as usize;
    for p in 0..512usize {
        if p == guard_idx {
            continue;
        }
        let gpa = SLOT3_GPA + (p as u64) * PAGE_SIZE;
        write_u64(slot3, PT_SLOT3_LOW_GPA, p, gpa | PTE_P | PTE_RW | PTE_NX);
    }

    // Slot 3 `0x4020_0000..`: 2 MiB RW + NX hugepages for `.data`/`.bss` + heaps.
    let slot3_2m = slot3_len / (HUGE_PAGE_SIZE as usize);
    for j in 1..slot3_2m {
        let gpa = SLOT3_GPA + (j as u64) * HUGE_PAGE_SIZE;
        write_u64(slot3, PD1_GPA, j, gpa | PTE_P | PTE_RW | PTE_PS | PTE_NX);
    }

    // 64-bit GDT at `GDT_GPA`: [0] null, [1] 0x08 64-bit CS, [2] 0x10 64-bit DS.
    write_u64(slot3, GDT_GPA, 0, 0);
    write_u64(slot3, GDT_GPA, 1, 0x00af_9b00_0000_ffff);
    write_u64(slot3, GDT_GPA, 2, 0x00cf_9300_0000_ffff);
}

fn configure_vcpu_long_mode(kvm: &Kvm, vm: &VmFd, entry_rip: u64) -> Result<VcpuFd> {
    let vcpu = vm.create_vcpu(0).context("create_vcpu(0)")?;
    let cpuid = kvm
        .get_supported_cpuid(KVM_MAX_CPUID_ENTRIES)
        .context("get_supported_cpuid")?;
    vcpu.set_cpuid2(&cpuid).context("set_cpuid2")?;

    let mut sregs = vcpu.get_sregs().context("get_sregs")?;
    sregs.cr3 = PML4_GPA;
    sregs.cr4 =
        CR4_PAE | CR4_PGE | CR4_OSFXSR | CR4_OSXMMEXCPT | CR4_FSGSBASE | CR4_OSXSAVE;
    sregs.cr0 = CR0_PE | CR0_MP | CR0_ET | CR0_NE | CR0_WP | CR0_PG;
    sregs.efer = EFER_SCE | EFER_LME | EFER_LMA | EFER_NXE;

    sregs.gdt.base = GDT_GPA;
    sregs.gdt.limit = 23;

    sregs.cs.base = 0;
    sregs.cs.limit = 0xffff_ffff;
    sregs.cs.selector = GDT_KERNEL_CS;
    sregs.cs.type_ = 0xb;
    sregs.cs.present = 1;
    sregs.cs.dpl = 0;
    sregs.cs.db = 0;
    sregs.cs.s = 1;
    sregs.cs.l = 1;
    sregs.cs.g = 1;

    let mut data_seg = sregs.ds;
    data_seg.base = 0;
    data_seg.limit = 0xffff_ffff;
    data_seg.selector = GDT_KERNEL_DS;
    data_seg.type_ = 0x3;
    data_seg.present = 1;
    data_seg.dpl = 0;
    data_seg.db = 1;
    data_seg.s = 1;
    data_seg.l = 0;
    data_seg.g = 1;

    sregs.ds = data_seg;
    sregs.es = data_seg;
    sregs.fs = data_seg;
    sregs.ss = data_seg;
    let mut gs_seg = data_seg;
    gs_seg.base = TLS_GPA;
    sregs.gs = gs_seg;

    vcpu.set_sregs(&sregs).context("set_sregs")?;

    // Enable x87 + SSE + AVX in XCR0 so AVX/AVX2/FMA instructions in `.cwasm` execute natively.
    let mut xcrs = kvm_xcrs::default();
    xcrs.nr_xcrs = 1;
    xcrs.xcrs[0].xcr = 0;
    xcrs.xcrs[0].value = 0x7;
    let _ = vcpu.set_xcrs(&xcrs);

    let msrs = Msrs::from_entries(&[kvm_msr_entry {
        index: MSR_GS_BASE,
        data: TLS_GPA,
        ..Default::default()
    }])
    .context("allocating Msrs")?;
    vcpu.set_msrs(&msrs).context("set_msrs(MSR_GS_BASE)")?;

    let regs = kvm_regs {
        rip: entry_rip,
        rsp: STACK_TOP_GPA,
        rflags: 0x2,
        ..Default::default()
    };
    vcpu.set_regs(&regs).context("set_regs")?;

    // Keep unused MsrList import quiet while retaining kvm_bindings compatibility.
    let _ = core::mem::size_of::<MsrList>();
    Ok(vcpu)
}

/// Boot one fresh microVM from `kernel` + `cwasm_bytes`, execute `req`, and
/// return cycle-accurate guest telemetry + dirty Slot 3 page count.
pub fn run_cwasm_once(
    kvm: &Kvm,
    kernel: &UnikernelImage,
    cwasm_bytes: &[u8],
    req: &RunRequest<'_>,
) -> Result<RunReport> {
    let t_setup = Instant::now();
    let vm = kvm.create_vm().context("kvm.create_vm")?;

    let slot1_len = cwasm_bytes
        .len()
        .max(PAGE_SIZE as usize)
        .next_multiple_of(if cwasm_bytes.len() > (PT_SLOT1_COUNT as usize) * (HUGE_PAGE_SIZE as usize) {
            HUGE_PAGE_SIZE as usize
        } else {
            PAGE_SIZE as usize
        });
    ensure!(
        (slot1_len as u64) <= SLOT1_MAX_LEN,
        ".cwasm ({slot1_len} B) exceeds 256 MiB Slot 1 window"
    );
    let mut slot1 = HostMapping::anonymous(slot1_len, false)?;
    slot1.as_mut_slice()[..cwasm_bytes.len()].copy_from_slice(cwasm_bytes);

    // Slot 2: 2 MiB-backed so the guest's 2 MiB RO PDE stays strictly inside the KVM slot.
    let slot2_len = HUGE_PAGE_SIZE as usize;
    let slot2 = HostMapping::anonymous(slot2_len, false)?;

    let slot3_len = req
        .slot3_size_bytes
        .max(4 << 20)
        .next_multiple_of(HUGE_PAGE_SIZE as usize);
    let mut slot3 = HostMapping::anonymous(slot3_len, true)?;

    // Copy unikernel `.data` template into `0x4020_0000` and build boot tables.
    if !kernel.rw_init.is_empty() {
        let off = (KERNEL_RW_GPA - SLOT3_GPA) as usize;
        slot3.as_mut_slice()[off..off + kernel.rw_init.len()].copy_from_slice(&kernel.rw_init);
    }
    populate_boot_tables(
        slot3.as_mut_slice(),
        kernel.slot0.len(),
        slot1.len(),
        slot2.len(),
        slot3_len,
    );

    let mut vcpu = configure_vcpu_long_mode(kvm, &vm, kernel.entry_rip)?;

    // Populate Guest-RO ControlPage in Slot 2 Page 0.
    let tsc_khz = u64::from(vcpu.get_tsc_khz().unwrap_or(4_500_000));
    let wall_ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    {
        let ctrl = unsafe { &mut *(slot2.as_mut_ptr() as *mut ControlPage) };
        ctrl.magic = CONTROL_MAGIC;
        ctrl.cwasm_gpa = SLOT1_GPA;
        ctrl.cwasm_len = cwasm_bytes.len() as u64;
        ctrl.slot3_gpa = SLOT3_GPA;
        ctrl.slot3_len = slot3_len as u64;
        ctrl.heap_start_gpa = kernel.rw_end_gpa;
        ctrl.gc_heap_initial_bytes = req.gc_heap_initial_bytes;
        ctrl.tsc_khz = tsc_khz;
        ctrl.wall_clock_ns = wall_ns;
        ctrl.rng_seed = [
            0x243f_6a88_85a3_08d3 ^ wall_ns,
            0x1319_8a2e_0370_7344,
            0xa409_3822_299f_31d0,
            0x082e_fa98_ec4e_6c89,
        ];
        ctrl.args_f64 = req.args_f64;
        ctrl.call_kind = req.call_kind;
        let name_bytes = req.export_name.as_bytes();
        ensure!(name_bytes.len() <= ctrl.export_name.len(), "export name too long");
        ctrl.export_name_len = name_bytes.len() as u32;
        ctrl.export_name[..name_bytes.len()].copy_from_slice(name_bytes);
        ctrl.repeat_calls = req.repeat_calls;
        if let Some((rt_gpa, rt_len)) = kernel.runtime_cwasm {
            ctrl.runtime_cwasm_gpa = rt_gpa;
            ctrl.runtime_cwasm_len = rt_len;
        }
        for i in 0..3 {
            ctrl.engine_cwasm_gpa[i] = kernel.engine_cwasm[i].0;
            ctrl.engine_cwasm_len[i] = kernel.engine_cwasm[i].1;
        }
    }

    // Register the 4 KVM memory slots (0..2 = KVM_MEM_READONLY; 3 = RW + dirty log).
    unsafe {
        vm.set_user_memory_region(kvm_userspace_memory_region {
            slot: 0,
            flags: KVM_MEM_READONLY,
            guest_phys_addr: SLOT0_GPA,
            memory_size: kernel.slot0.len() as u64,
            userspace_addr: kernel.slot0.as_ptr() as u64,
        })
        .context("registering Slot 0 (kernel RO)")?;

        vm.set_user_memory_region(kvm_userspace_memory_region {
            slot: 1,
            flags: KVM_MEM_READONLY,
            guest_phys_addr: SLOT1_GPA,
            memory_size: slot1.len() as u64,
            userspace_addr: slot1.as_ptr() as u64,
        })
        .context("registering Slot 1 (.cwasm RO)")?;

        vm.set_user_memory_region(kvm_userspace_memory_region {
            slot: 2,
            flags: KVM_MEM_READONLY,
            guest_phys_addr: SLOT2_GPA,
            memory_size: slot2.len() as u64,
            userspace_addr: slot2.as_ptr() as u64,
        })
        .context("registering Slot 2 (ControlPage RO)")?;

        vm.set_user_memory_region(kvm_userspace_memory_region {
            slot: 3,
            flags: KVM_MEM_LOG_DIRTY_PAGES,
            guest_phys_addr: SLOT3_GPA,
            memory_size: slot3.len() as u64,
            userspace_addr: slot3.as_mut_ptr() as u64,
        })
        .context("registering Slot 3 (Guest RW)")?;
    }
    let vm_setup_micros = t_setup.elapsed().as_micros() as u64;

    let mut console = String::new();
    let mut exits = 0u32;
    let t_run = Instant::now();
    loop {
        exits += 1;
        match vcpu.run().context("vcpu.run()")? {
            VcpuExit::IoOut(port, data) => {
                let arg = match data.len() {
                    4 => u32::from_le_bytes(data.try_into().unwrap()),
                    2 => u16::from_le_bytes(data.try_into().unwrap()) as u32,
                    1 => data[0] as u32,
                    _ => 0,
                };
                match port {
                    HC_CONSOLE_FLUSH => {
                        let out = unsafe { &mut *(slot3.as_mut_ptr() as *mut OutputPage) };
                        let n = (arg as usize).min(CONSOLE_BUF_CAP);
                        console.push_str(&String::from_utf8_lossy(&out.console[..n]));
                        out.console_len = 0;
                    }
                    HC_DONE | HC_PANIC => {
                        break;
                    }
                    HC_READY_FOR_REQUEST => {
                        // Continue immediately in one-shot mode.
                    }
                    other => bail!("unexpected guest PIO port {other:#x} (arg={arg:#x})"),
                }
            }
            VcpuExit::Hlt => break,
            VcpuExit::Shutdown => {
                let regs = vcpu.get_regs().ok();
                let sregs = vcpu.get_sregs().ok();
                bail!("guest triple-fault / shutdown: regs={regs:?} sregs={sregs:?}");
            }
            other => bail!("unexpected VcpuExit: {other:?}"),
        }
    }
    let kvm_run_micros = t_run.elapsed().as_micros() as u64;

    let out = unsafe { &*(slot3.as_ptr() as *const OutputPage) };
    let tail_len = (out.console_len as usize).min(CONSOLE_BUF_CAP);
    if tail_len > 0 {
        console.push_str(&String::from_utf8_lossy(&out.console[..tail_len]));
    }

    let dirty_bitmap = vm
        .get_dirty_log(3, slot3.len())
        .unwrap_or_default();
    let dirty_slot3_pages: usize = dirty_bitmap
        .iter()
        .map(|word| word.count_ones() as usize)
        .sum();

    Ok(RunReport {
        status: out.status,
        result_bits: out.result_bits,
        console,
        guest_heap_hwm_bytes: out.heap_hwm_bytes,
        dirty_slot3_pages,
        vm_setup_micros,
        kvm_run_micros,
        deserialize_cycles: out.deserialize_cycles,
        instantiate_cycles: out.instantiate_cycles,
        call_cycles: out.call_cycles,
        trap_count: out.trap_count,
        demand_commits: out.demand_commits,
        exits,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn load_built_unikernel() -> UnikernelImage {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let root = manifest.parent().unwrap().parent().unwrap();
        let elf_path = root.join("target/x86_64-unknown-none/test262/offscript-unikernel");
        let bytes = std::fs::read(&elf_path).unwrap_or_else(|e| {
            panic!(
                "missing built unikernel ELF at {}: {e}",
                elf_path.display()
            )
        });
        UnikernelImage::load_elf(&bytes).expect("loading unikernel ELF")
    }

    #[test]
    fn kvm_boots_64bit_and_executes_aot_simd_float_math_and_host_hooks() {
        let kvm = Kvm::new().expect("opening /dev/kvm");
        let kernel = load_built_unikernel();

        let wat = br#"
            (module
                (import "console" "print_f64" (func $print_f64 (param f64)))
                (import "offscript:js" "now" (func $now (result f64)))
                (import "offscript:js" "random" (func $random (result f64)))
                (memory (export "memory") 1)
                (func (export "compute") (param $a f64) (param $b f64) (result f64)
                    (local $t0 f64)
                    (local $r f64)
                    (local $ans f64)
                    (local.set $t0 (call $now))
                    (local.set $r (call $random))
                    ;; Exercises SSE4.1 roundsd (`ceil`/`floor`) + `sqrt` with zero float libcalls
                    (local.set $ans
                        (f64.add
                            (f64.mul (f64.ceil (local.get $a)) (f64.floor (local.get $b)))
                            (f64.sqrt (f64.const 144.0))))
                    (call $print_f64 (local.get $ans))
                    ;; Verify clock > 0 and random in [0, 1)
                    (if (f64.le (local.get $t0) (f64.const 0.0)) (then unreachable))
                    (if (f64.lt (local.get $r) (f64.const 0.0)) (then unreachable))
                    (if (f64.ge (local.get $r) (f64.const 1.0)) (then unreachable))
                    (local.get $ans)
                )
            )
        "#;

        let cwasm = precompile_for_unikernel(wat, 512 << 10).expect("precompiling WAT");
        let req = RunRequest {
            export_name: "compute",
            call_kind: CALL_F64_PAIR_TO_F64,
            args_f64: [3.2, 7.9, 0.0, 0.0], // ceil(3.2)*floor(7.9) + 12 = 4*7 + 12 = 40.0
            ..Default::default()
        };

        let report = run_cwasm_once(&kvm, &kernel, &cwasm, &req).expect("running microVM");
        eprintln!("SIMD/float report: {report:#?}");

        assert_eq!(report.status, STATUS_OK, "console: {}", report.console);
        assert_eq!(report.result_f64(), 40.0);
        assert_eq!(report.console.trim(), "40");
        assert_eq!(report.exits, 1, "expected single HC_DONE exit with 0 intermediate VMEXITs");
    }

    #[test]
    fn kvm_executes_wasm_gc_structs_arrays_and_generational_collection() {
        let kvm = Kvm::new().expect("opening /dev/kvm");
        let kernel = load_built_unikernel();

        // Allocates 25,000 GC structs + boxed f64 arrays inside a 512 KiB initial
        // Generational GC heap, forcing multiple nursery collections in Ring 0.
        let wat = br#"
            (module
                (type $Vec2 (struct (field $x f64) (field $y f64)))
                (type $Scratch (array (mut f64)))

                (func (export "gc_stress") (result f64)
                    (local $i i32)
                    (local $acc f64)
                    (local $keep (ref null $Vec2))
                    (local $tmp (ref $Vec2))
                    (local $arr (ref $Scratch))

                    (local.set $keep (struct.new $Vec2 (f64.const 1.0) (f64.const 2.0)))
                    (loop $again
                        (local.set $tmp
                            (struct.new $Vec2
                                (f64.convert_i32_s (local.get $i))
                                (f64.const 0.5)))
                        (local.set $arr
                            (array.new $Scratch (f64.const 1.25) (i32.const 8)))
                        (local.set $acc
                            (f64.add
                                (local.get $acc)
                                (f64.add
                                    (struct.get $Vec2 $y (local.get $tmp))
                                    (array.get $Scratch (local.get $arr) (i32.const 3)))))
                        ;; Periodically promote a survivor so nursery survival + card paths run.
                        (if (i32.eqz (i32.and (local.get $i) (i32.const 63)))
                            (then (local.set $keep (local.get $tmp))))
                        (local.set $i (i32.add (local.get $i) (i32.const 1)))
                        (br_if $again (i32.lt_s (local.get $i) (i32.const 25000)))
                    )
                    ;; 25000 * (0.5 + 1.25) + keep.x (24960.0) = 43750.0 + 24960.0 = 68710.0
                    (f64.add
                        (local.get $acc)
                        (struct.get $Vec2 $x (ref.as_non_null (local.get $keep))))
                )
            )
        "#;

        let cwasm = precompile_for_unikernel(wat, 512 << 10).expect("precompiling Wasm GC WAT");
        let req = RunRequest {
            export_name: "gc_stress",
            call_kind: CALL_UNIT_TO_F64,
            gc_heap_initial_bytes: 512 << 10,
            ..Default::default()
        };

        let report = run_cwasm_once(&kvm, &kernel, &cwasm, &req).expect("running Wasm GC microVM");
        eprintln!("Wasm GC Generational stress report: {report:#?}");

        assert_eq!(report.status, STATUS_OK, "console: {}", report.console);
        assert_eq!(report.result_f64(), 68_710.0);
        assert_eq!(report.exits, 1);
    }

    #[test]
    fn kvm_shared_slot0_multi_tenant_burst_latency_and_footprint() {
        let kvm = Kvm::new().expect("opening /dev/kvm");
        let kernel = load_built_unikernel();

        // Native-TypeScript-shaped Wasm GC closure (`call_ref` + captured struct env).
        let wat = br#"
            (module
                (rec
                    (type $Fn (func (param (ref $Closure) f64) (result f64)))
                    (type $Closure (sub final (struct (field $code (ref $Fn)) (field $scale f64) (field $bias f64))))
                )
                (elem declare func $apply_linear)
                (func $apply_linear (type $Fn) (param $env (ref $Closure)) (param $x f64) (result f64)
                    (f64.add
                        (f64.mul (local.get $x) (struct.get $Closure $scale (local.get $env)))
                        (struct.get $Closure $bias (local.get $env)))
                )
                (func (export "main") (result f64)
                    (local $c (ref $Closure))
                    (local $i i32)
                    (local $sum f64)
                    (local.set $c
                        (struct.new $Closure (ref.func $apply_linear) (f64.const 2.5) (f64.const 1.0)))
                    (loop $loop
                        (local.set $sum
                            (f64.add
                                (local.get $sum)
                                (call_ref $Fn
                                    (local.get $c)
                                    (f64.convert_i32_s (local.get $i))
                                    (struct.get $Closure $code (local.get $c)))))
                        (local.set $i (i32.add (local.get $i) (i32.const 1)))
                        (br_if $loop (i32.lt_s (local.get $i) (i32.const 1000)))
                    )
                    (local.get $sum)
                )
            )
        "#;

        let cwasm = precompile_for_unikernel(wat, 256 << 10).expect("precompiling closure WAT");
        let req = RunRequest {
            export_name: "main",
            call_kind: CALL_UNIT_TO_F64,
            gc_heap_initial_bytes: 256 << 10,
            slot3_size_bytes: 4 << 20,
            ..Default::default()
        };

        let mut setup_us = Vec::with_capacity(20);
        let mut run_us = Vec::with_capacity(20);
        let mut dirty_kib = 0usize;
        let mut hwm_kib = 0u64;
        // sum_{i=0..999} (2.5 * i + 1.0) = 2.5 * (999 * 1000 / 2) + 1000 = 1_249_750.0
        for _ in 0..20 {
            let r = run_cwasm_once(&kvm, &kernel, &cwasm, &req).expect("burst microVM run");
            assert_eq!(r.status, STATUS_OK, "console: {}", r.console);
            assert_eq!(r.result_f64(), 1_249_750.0);
            setup_us.push(r.vm_setup_micros);
            run_us.push(r.kvm_run_micros);
            dirty_kib = r.dirty_slot3_pages * 4;
            hwm_kib = r.guest_heap_hwm_bytes / 1024;
        }
        setup_us.sort_unstable();
        run_us.sort_unstable();
        let p50_setup = setup_us[setup_us.len() / 2];
        let p50_run = run_us[run_us.len() / 2];
        eprintln!(
            "20-VM burst (shared Slot 0 = {} KiB RO): setup p50={} us, KVM_RUN p50={} us, total p50={} us, dirty Slot 3={} KiB, guest heap HWM={} KiB",
            kernel.slot0.len() / 1024,
            p50_setup,
            p50_run,
            p50_setup + p50_run,
            dirty_kib,
            hwm_kib
        );
        assert!(
            dirty_kib < 600,
            "expected < 600 KiB dirty Slot 3 RAM, got {dirty_kib} KiB"
        );
    }

    #[test]
    fn kvm_ring0_idt_traps_recover_oob_div0_unreachable_and_stack_overflow_with_zero_vmexits() {
        let kvm = Kvm::new().expect("opening /dev/kvm");
        let kernel = load_built_unikernel();

        let wat = br#"
            (module
                (import "unikernel" "catch_trap" (func $catch_trap (param i32) (result i32)))
                (memory (export "memory") 1)
                (global $zero (mut i32) (i32.const 0))
                (global $neg1 (mut i32) (i32.const -1))
                (global $oob_addr (mut i32) (i32.const 0x20000))

                ;; 0: Out-of-bounds linear memory load -> #PF in 2 GiB virtual guard
                (func (export "trap_oob")
                    (drop (i32.load (global.get $oob_addr)))
                )

                ;; 1: Integer divide by zero -> #DE
                (func (export "trap_div0")
                    (drop (i32.div_s (i32.const 42) (global.get $zero)))
                )

                ;; 2: Explicit unreachable -> #UD
                (func (export "trap_unreachable")
                    unreachable
                )

                ;; 3: Stack overflow -> Wasmtime stack limit #UD
                (func $recurse (export "trap_stack")
                    (call $recurse)
                    (drop (i32.const 1))
                )

                ;; 4: Signed division overflow (INT32_MIN / -1) -> #DE / #UD
                (func (export "trap_div_overflow")
                    (drop (i32.div_s (i32.const -2147483648) (global.get $neg1)))
                )

                (func (export "run_all_traps") (result i32)
                    (local $r0 i32)
                    (local $r1 i32)
                    (local $r2 i32)
                    (local $r3 i32)
                    (local $r4 i32)
                    ;; Touch valid linear memory page 0 first (triggers lazy demand-commit #PF).
                    (i32.store (i32.const 64) (i32.const 12345))
                    (local.set $r0 (call $catch_trap (i32.const 0)))
                    (local.set $r1 (call $catch_trap (i32.const 1)))
                    (local.set $r2 (call $catch_trap (i32.const 2)))
                    (local.set $r3 (call $catch_trap (i32.const 3)))
                    (local.set $r4 (call $catch_trap (i32.const 4)))
                    ;; Verify state survived all 5 hardware trap recoveries!
                    (if (i32.ne (i32.load (i32.const 64)) (i32.const 12345))
                        (then (return (i32.const -100))))
                    ;; Encode results: r0*10000 + r1*1000 + r2*100 + r3*10 + r4 == 12345
                    (i32.add
                        (i32.mul (local.get $r0) (i32.const 10000))
                        (i32.add
                            (i32.mul (local.get $r1) (i32.const 1000))
                            (i32.add
                                (i32.mul (local.get $r2) (i32.const 100))
                                (i32.add
                                    (i32.mul (local.get $r3) (i32.const 10))
                                    (local.get $r4)))))
                )
            )
        "#;

        let cwasm = precompile_for_unikernel(wat, 256 << 10).expect("precompiling trap WAT");
        let req = RunRequest {
            export_name: "run_all_traps",
            call_kind: CALL_UNIT_TO_I32,
            gc_heap_initial_bytes: 256 << 10,
            slot3_size_bytes: 4 << 20,
            ..Default::default()
        };

        let report = run_cwasm_once(&kvm, &kernel, &cwasm, &req).expect("running trap microVM");
        eprintln!("Ring-0 IDT trap recovery report: {report:#?}");

        assert_eq!(report.status, STATUS_OK, "console: {}", report.console);
        assert_eq!(report.result_i32(), 12345, "trap code encoding mismatch");
        assert_eq!(
            report.exits, 1,
            "all 5 hardware Wasm traps must resolve in Ring-0 IDT with 0 VMEXITs"
        );
        assert_eq!(report.trap_count, 5, "expected exactly 5 hardware traps");
    }

    fn compile_with_offscript_cli(
        name: &str,
        ext: &str,
        source: &str,
        extra_args: &[&str],
    ) -> Vec<u8> {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let root = manifest.parent().unwrap().parent().unwrap();
        let cli = root.join("target/test262/offscript");
        assert!(
            cli.exists(),
            "missing offscript CLI binary at {} (build with `./scripts/agent-cargo.sh build --bin offscript`)",
            cli.display()
        );
        let pid = std::process::id();
        let tmp_dir = std::env::temp_dir();
        let src_path = tmp_dir.join(format!("offscript_unikernel_{name}_{pid}.{ext}"));
        let wasm_path = tmp_dir.join(format!("offscript_unikernel_{name}_{pid}.wasm"));
        std::fs::write(&src_path, source).expect("writing temp source file");

        let output = std::process::Command::new(&cli)
            .arg("compile")
            .arg(&src_path)
            .arg("-o")
            .arg(&wasm_path)
            .args(extra_args)
            .output()
            .expect("invoking offscript compile");
        let _ = std::fs::remove_file(&src_path);
        assert!(
            output.status.success(),
            "offscript compile failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let bytes = std::fs::read(&wasm_path).expect("reading compiled .wasm");
        let _ = std::fs::remove_file(&wasm_path);
        bytes
    }

    #[test]
    fn kvm_executes_real_offscript_native_typescript() {
        let kvm = Kvm::new().expect("opening /dev/kvm");
        let kernel = load_built_unikernel();

        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let root = manifest.parent().unwrap().parent().unwrap();
        let ts_source = std::fs::read_to_string(root.join("examples/loop.ts"))
            .expect("reading examples/loop.ts");
        let wasm = compile_with_offscript_cli("native_loop", "ts", &ts_source, &[]);
        let t_aot = Instant::now();
        let cwasm = precompile_for_unikernel(&wasm, 512 << 10).expect("precompiling native TS");
        let aot_ms = t_aot.elapsed().as_millis();

        let req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: 512 << 10,
            slot3_size_bytes: 4 << 20,
            ..Default::default()
        };

        let report = run_cwasm_once(&kvm, &kernel, &cwasm, &req)
            .expect("running real Offscript Native TS in KVM microVM");
        eprintln!(
            "Real Offscript Native TS (examples/loop.ts): wasm={} KiB, cwasm={} KiB, aot={} ms, dirty={} KiB, report={report:#?}",
            wasm.len() / 1024,
            cwasm.len() / 1024,
            aot_ms,
            report.dirty_slot3_pages * 4,
        );

        assert_eq!(report.status, STATUS_OK, "console: {}", report.console);
        assert_eq!(report.result_i32(), 0);
        assert_eq!(report.console, "loop: 100\n");
        assert_eq!(report.exits, 1);
        assert!(
            report.dirty_slot3_pages * 4 < 600,
            "Native TS dirty RAM should be < 600 KiB, got {} KiB",
            report.dirty_slot3_pages * 4
        );
    }

    #[test]
    fn kvm_executes_real_offscript_es2025_javascript_promises_weakref_math_and_regexp() {
        let kvm = Kvm::new().expect("opening /dev/kvm");
        let kernel = load_built_unikernel();

        let js_source = r#"
class Accumulator {
    #sum = 0;
    add(x) { this.#sum += x; return this; }
    get total() { return this.#sum; }
}
const acc = new Accumulator();
for (let i = 1; i <= 100; i++) acc.add(i);

const m = new Map([["a", Math.pow(2, 10)], ["b", Math.hypot(3, 4)]]);
const wrObj = { label: "alive" };
const wr = new WeakRef(wrObj);
const wm = new WeakMap();
wm.set(wrObj, 42);

let caught = "";
try {
    throw new RangeError("boom");
} catch (e) {
    caught = e.name + ":" + e.message;
}

const re = /hello (\w+) (\d+)/.exec("hello unikernel 2026");
const trig = Math.round((Math.sin(Math.PI / 6) + Math.cos(Math.PI / 3)) * 1000) / 1000;
const nowOk = Date.now() > 0;
const rng = Math.random();
const rngOk = rng >= 0 && rng < 1;

Promise.resolve(acc.total).then(v => {
    console.log(
        "es2025:",
        v,
        m.get("a"),
        m.get("b"),
        wr.deref().label,
        wm.get(wrObj),
        caught,
        re[1],
        re[2],
        trig,
        nowOk,
        rngOk
    );
});
"#;

        let wasm = compile_with_offscript_cli("es2025_full", "js", js_source, &[]);
        let t_aot = Instant::now();
        let cwasm = precompile_for_unikernel(&wasm, 2 << 20).expect("precompiling ES2025 JS");
        let aot_ms = t_aot.elapsed().as_millis();

        let req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: 2 << 20,
            slot3_size_bytes: 16 << 20,
            ..Default::default()
        };

        let report = run_cwasm_once(&kvm, &kernel, &cwasm, &req)
            .expect("running real Offscript ES2025 JS in KVM microVM");
        eprintln!(
            "Real Offscript ES2025 JS (+RegExp/WeakRef/Promise/Math): wasm={} KiB, cwasm={} KiB, aot={} ms, dirty={} KiB, report={report:#?}",
            wasm.len() / 1024,
            cwasm.len() / 1024,
            aot_ms,
            report.dirty_slot3_pages * 4,
        );

        assert_eq!(report.status, STATUS_OK, "console: {}", report.console);
        assert_eq!(report.result_i32(), 0);
        assert_eq!(
            report.console,
            "es2025: 5050 1024 5 alive 42 RangeError:boom unikernel 2026 1 true true\n"
        );
        assert_eq!(report.exits, 1);
    }

    #[test]
    fn kvm_executes_split_link_runtime_with_shared_slot0_runtime_and_lazy_regex_engine() {
        let kvm = Kvm::new().expect("opening /dev/kvm");
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let root = manifest.parent().unwrap().parent().unwrap();
        let cli = root.join("target/test262/offscript");
        let elf_bytes =
            std::fs::read(root.join("target/x86_64-unknown-none/test262/offscript-unikernel"))
                .expect("reading built unikernel ELF");

        // Compile a tiny `--link runtime` tenant script into an isolated XDG_CACHE_HOME
        // so we capture the exact matching `runtime-v24-script-*.wasm` produced by this CLI.
        let pid = std::process::id();
        let cache_dir = std::env::temp_dir().join(format!("offscript_split_cache_{pid}"));
        let _ = std::fs::remove_dir_all(&cache_dir);
        std::fs::create_dir_all(&cache_dir).expect("creating temp cache dir");

        let src_a = std::env::temp_dir().join(format!("offscript_split_a_{pid}.js"));
        let unit_a_path = std::env::temp_dir().join(format!("offscript_split_a_{pid}.wasm"));
        std::fs::write(
            &src_a,
            "const m = /hello (\\w+) (\\d+)/.exec('hello unikernel 2026');\nconsole.log('tenant-a:', m[1], m[2], Math.pow(3, 4));\n",
        )
        .unwrap();

        let src_b = std::env::temp_dir().join(format!("offscript_split_b_{pid}.js"));
        let unit_b_path = std::env::temp_dir().join(format!("offscript_split_b_{pid}.wasm"));
        std::fs::write(
            &src_b,
            "Promise.resolve([10, 20, 30].reduce((a, b) => a + b, 0)).then(s => console.log('tenant-b:', s));\n",
        )
        .unwrap();

        for (src, out) in [(&src_a, &unit_a_path), (&src_b, &unit_b_path)] {
            let status = std::process::Command::new(&cli)
                .env("XDG_CACHE_HOME", &cache_dir)
                .args(["compile", "--link", "runtime"])
                .arg(src)
                .arg("-o")
                .arg(out)
                .output()
                .expect("running offscript compile --link runtime");
            assert!(
                status.status.success(),
                "offscript compile --link runtime failed:\n{}",
                String::from_utf8_lossy(&status.stderr)
            );
        }

        let runtimes_dir = cache_dir.join("offscript/runtimes");
        let runtime_wasm_path = std::fs::read_dir(&runtimes_dir)
            .expect("reading cached runtimes dir")
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .find(|p| {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                name.starts_with("runtime-v24-script-")
                    && name.ends_with(".wasm")
                    && !name.ends_with("-tier0-entry.wasm")
            })
            .expect("finding cached runtime-v24-script-*.wasm");

        let runtime_wasm = std::fs::read(&runtime_wasm_path).expect("reading runtime.wasm");
        let regex_wasm = std::fs::read(root.join("src/regex_engine.wasm")).expect("reading regex_engine.wasm");
        let unit_a_wasm = std::fs::read(&unit_a_path).expect("reading unit A .wasm");
        let unit_b_wasm = std::fs::read(&unit_b_path).expect("reading unit B .wasm");

        let _ = std::fs::remove_file(&src_a);
        let _ = std::fs::remove_file(&unit_a_path);
        let _ = std::fs::remove_file(&src_b);
        let _ = std::fs::remove_file(&unit_b_path);
        let _ = std::fs::remove_dir_all(&cache_dir);

        // Precompile shared Slot 0 runtime + lazy regex engine ONCE, plus tiny per-tenant units.
        let runtime_cwasm =
            precompile_for_unikernel(&runtime_wasm, 2 << 20).expect("precompiling shared runtime");
        let regex_cwasm =
            precompile_for_unikernel(&regex_wasm, 2 << 20).expect("precompiling regex engine");
        let unit_a_cwasm =
            precompile_for_unikernel(&unit_a_wasm, 2 << 20).expect("precompiling tenant A unit");
        let unit_b_cwasm =
            precompile_for_unikernel(&unit_b_wasm, 2 << 20).expect("precompiling tenant B unit");

        let shared_kernel = UnikernelImage::load_elf_with_slot0_blobs(
            &elf_bytes,
            Some(&runtime_cwasm),
            [Some(&regex_cwasm), None, None],
        )
        .expect("packing shared Slot 0 unikernel + runtime.cwasm + regex_engine.cwasm");

        let req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: 2 << 20,
            slot3_size_bytes: 16 << 20,
            ..Default::default()
        };

        // Tenant A uses RegExp -> lazily loads `regex_engine.cwasm` in-place from Slot 0!
        let rep_a = run_cwasm_once(&kvm, &shared_kernel, &unit_a_cwasm, &req)
            .expect("running split Tenant A (lazy RegExp)");
        // Tenant B does NOT use RegExp -> never instantiates `regex_engine.cwasm`!
        let rep_b = run_cwasm_once(&kvm, &shared_kernel, &unit_b_cwasm, &req)
            .expect("running split Tenant B (Promise, no RegExp)");

        eprintln!(
            "Split --link runtime (shared Slot 0 = {} MiB RO, regex.cwasm = {} KiB):\n  Tenant A (unit={} KiB, lazy RegExp): kvm_run={} us, dirty={} KiB, demand_commits={}, exits={}\n  Tenant B (unit={} KiB, no RegExp):   kvm_run={} us, dirty={} KiB, demand_commits={}, exits={}",
            shared_kernel.slot0.len() >> 20,
            regex_cwasm.len() / 1024,
            unit_a_cwasm.len() / 1024,
            rep_a.kvm_run_micros,
            rep_a.dirty_slot3_pages * 4,
            rep_a.demand_commits,
            rep_a.exits,
            unit_b_cwasm.len() / 1024,
            rep_b.kvm_run_micros,
            rep_b.dirty_slot3_pages * 4,
            rep_b.demand_commits,
            rep_b.exits,
        );

        assert_eq!(rep_a.status, STATUS_OK, "Tenant A console: {}", rep_a.console);
        assert_eq!(rep_a.console, "tenant-a: unikernel 2026 81\n");
        assert_eq!(rep_a.exits, 1);

        assert_eq!(rep_b.status, STATUS_OK, "Tenant B console: {}", rep_b.console);
        assert_eq!(rep_b.console, "tenant-b: 60\n");
        assert_eq!(rep_b.exits, 1);
    }
}
