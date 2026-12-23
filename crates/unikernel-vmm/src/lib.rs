//! Co-designed `kvm-ioctls` microVM runner for `offscript-unikernel`.
//!
//! Enters 64-bit Long Mode directly on instruction #1 (`KVM_SET_SREGS` +
//! `KVM_SET_REGS`), maps shared kernel/runtime code read-only on 2 MiB
//! boundaries, executes precompiled `.cwasm` in-place from Slot 1, and handles
//! guest exits synchronously via `OUT dx, eax` (`kvm_run.io`) with zero VirtIO,
//! zero `eventfd`s, and zero extra `KVM_GET_REGS` ioctls on the hot path.

pub mod async_storage;
pub mod bare_image;
pub mod dynamic_host;
pub mod host_capabilities;
pub mod hugepages;
pub mod net_backend;
pub mod node_l0;
pub mod nvme_backend;
pub mod nvme_emu;
pub mod nvme_overlay;
pub mod pool;
pub mod ring_backend;
pub mod ring_emu;
pub mod snapshot;
pub mod virtio_net_emu;
pub mod wasi_host;

use anyhow::{Context, Result, bail, ensure};
pub use hugepages::{
    HostHugepageCaps, HugepageMode, HugepagePolicy, Slot3Backing, Stage2PageStats, VmaSmaps,
};
use kvm_bindings::{
    KVM_MAX_CPUID_ENTRIES, KVM_MEM_LOG_DIRTY_PAGES, KVM_MEM_READONLY, MsrList, Msrs,
    kvm_msr_entry, kvm_regs, kvm_userspace_memory_region, kvm_xcrs,
};
use kvm_ioctls::{Kvm, VcpuExit, VcpuFd, VmFd};
use object::elf::{PF_W, PT_LOAD};
use object::read::elf::{ElfFile64, FileHeader as _, ProgramHeader as _};
use object::Endianness;
use offscript_unikernel_abi::*;
use ring_backend::UnikernelBackend;
use std::os::fd::{AsRawFd as _, FromRawFd as _, RawFd};
use std::ptr;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use wasmtime::{Collector, Config, Engine, Inlining};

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
    /// `advise_hugepage == true` maps a 2 MiB-aligned `MADV_HUGEPAGE` range
    /// ([`HugepagePolicy::Huge2M`]); `false` is a single plain `mmap`.
    pub fn anonymous(len: usize, advise_hugepage: bool) -> Result<Self> {
        Self::anonymous_with_policy(
            len,
            if advise_hugepage {
                HugepagePolicy::Huge2M
            } else {
                HugepagePolicy::Default
            },
        )
    }

    /// Anonymous private mapping backed according to `policy` (see
    /// [`HugepagePolicy`]). Ranges shorter than 2 MiB never get THP.
    pub fn anonymous_with_policy(len: usize, policy: HugepagePolicy) -> Result<Self> {
        ensure!(len > 0 && len.is_multiple_of(PAGE_SIZE as usize), "unaligned mapping size {len}");
        let prot = libc::PROT_READ | libc::PROT_WRITE;
        let small = len < HUGE_PAGE_SIZE as usize;
        if !policy.wants_2m_alignment() || small {
            let raw = unsafe {
                libc::mmap(
                    ptr::null_mut(),
                    len,
                    prot,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                    -1,
                    0,
                )
            };
            if raw == libc::MAP_FAILED {
                bail!("mmap({len}) failed: {}", std::io::Error::last_os_error());
            }
            let ptr: *mut u8 = raw.cast();
            if !small
                && matches!(policy, HugepagePolicy::Small4K | HugepagePolicy::Force4K)
                && HostHugepageCaps::get().thp_enabled == hugepages::ThpEnabled::Always
            {
                let _ = hugepages::madvise_nohugepage(ptr, len);
            }
            return Ok(Self { ptr, len });
        }
        // 2 MiB-aligned host virtual base: required for THP and for KVM to
        // install 2 MiB stage-2 entries (`userspace_addr` ≡ `guest_phys_addr` mod 2 MiB).
        let ptr = hugepages::mmap_2m_aligned(len, prot, libc::MAP_PRIVATE, -1, 0)
            .map_err(|e| anyhow::anyhow!("2 MiB-aligned mmap({len}) failed: {e}"))?;
        // Best effort: kernels without THP reject these with EINVAL.
        let _ = match policy {
            HugepagePolicy::Huge2M => hugepages::madvise_hugepage(ptr, len),
            _ => hugepages::madvise_nohugepage(ptr, len),
        };
        Ok(Self { ptr, len })
    }

    /// Shared anonymous (shmem) mapping. A page the guest reads before the
    /// host writes it is a real shmem page rather than the zero page, so a
    /// device that pins guest pages (the CPL3 ring module) keeps seeing the
    /// host's later writes. Pages are freed with `MADV_REMOVE`, not
    /// `MADV_DONTNEED`.
    pub fn shared_anonymous(len: usize) -> Result<Self> {
        ensure!(len > 0 && len.is_multiple_of(PAGE_SIZE as usize), "unaligned mapping size {len}");
        let raw = unsafe {
            libc::mmap(
                ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if raw == libc::MAP_FAILED {
            bail!("shared mmap({len}) failed: {}", std::io::Error::last_os_error());
        }
        Ok(Self { ptr: raw.cast(), len })
    }

    /// A fresh `memfd` of `len` bytes mapped `MAP_SHARED` read-write
    /// (2 MiB-aligned and `MADV_HUGEPAGE` under [`HugepagePolicy::Huge2M`]).
    /// The mapping keeps the file alive; the descriptor is closed. Unlike a
    /// private mapping, its pages stay one page-cache copy across `fork()`
    /// and under read-only long-term pins (see [`alloc_slot0`]).
    pub fn shared_memfd(len: usize, policy: HugepagePolicy, name: &std::ffi::CStr) -> Result<Self> {
        ensure!(len > 0 && len.is_multiple_of(PAGE_SIZE as usize), "unaligned mapping size {len}");
        let fd = unsafe { libc::syscall(libc::SYS_memfd_create, name.as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            bail!("memfd_create({name:?}) failed: {}", std::io::Error::last_os_error());
        }
        // SAFETY: `fd` is a fresh descriptor owned here.
        let fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd as RawFd) };
        if unsafe { libc::ftruncate(fd.as_raw_fd(), len as libc::off_t) } != 0 {
            bail!("ftruncate({name:?}, {len}) failed: {}", std::io::Error::last_os_error());
        }
        let prot = libc::PROT_READ | libc::PROT_WRITE;
        let huge = policy.wants_2m_alignment() && len >= HUGE_PAGE_SIZE as usize;
        let ptr = if huge {
            hugepages::mmap_2m_aligned(len, prot, libc::MAP_SHARED, fd.as_raw_fd(), 0)
                .map_err(|e| anyhow::anyhow!("2 MiB-aligned shared mmap({name:?}, {len}) failed: {e}"))?
        } else {
            let raw = unsafe {
                libc::mmap(ptr::null_mut(), len, prot, libc::MAP_SHARED, fd.as_raw_fd(), 0)
            };
            if raw == libc::MAP_FAILED {
                bail!("shared mmap({name:?}, {len}) failed: {}", std::io::Error::last_os_error());
            }
            raw.cast()
        };
        if huge && matches!(policy, HugepagePolicy::Huge2M) {
            // Best effort: honoured where shmem THP is `advise` or wider;
            // `finish_slot0` collapses explicitly otherwise.
            let _ = hugepages::madvise_hugepage(ptr, len);
        }
        Ok(Self { ptr, len })
    }

    /// `/proc/self/smaps` record of the VMA backing this mapping.
    pub fn smaps(&self) -> std::io::Result<Option<VmaSmaps>> {
        hugepages::inspect_vma_smaps(self.ptr)
    }

    pub fn clone_cow_from(src: &[u8]) -> Result<Self> {
        let mut mapping = Self::anonymous(src.len(), false)?;
        mapping.as_mut_slice().copy_from_slice(src);
        Ok(mapping)
    }

    pub(crate) unsafe fn from_raw_parts(ptr: *mut u8, len: usize) -> Self {
        Self { ptr, len }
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
    /// Precomputed SHA-256 of `slot0` so spawning thousands of VMs never re-hashes Slot 0.
    pub slot0_sha256: [u8; 32],
    pub rw_init: Vec<u8>,
    pub rw_end_gpa: u64,
    /// Optional shared `runtime.cwasm` slice packed inside Slot 0 (`(gpa, len)`).
    pub runtime_cwasm: Option<(u64, u64)>,
    /// Optional shared lazy engine `.cwasm` slices in Slot 0 (`[regex, normalizer, temporal]`).
    pub engine_cwasm: [(u64, u64); 3],
    /// Optional shared lazy `intl.cwasm` engine slice in Slot 0 (engine index 3).
    pub intl_cwasm: Option<(u64, u64)>,
    /// Optional shared read-only `FSI1` ICU4X Intl payload blob in Slot 0.
    pub intl_data: Option<(u64, u64)>,
    /// `FSIC` locale index derived from `intl_data` (canonical tags + ICU4X
    /// fallback chains), letting the guest resolve `Intl` data with 0 VMEXITs.
    pub intl_canonical: Option<(u64, u64)>,
    /// Optional shared read-only `FSTZ1` indexed IANA TZif pack in Slot 0.
    pub tz_data: Option<(u64, u64)>,
    /// Optional shared read-only `compiler.cwasm` (`wasm32-wasip1` self-hosted compiler) in Slot 0.
    pub compiler_cwasm: Option<(u64, u64)>,
    /// Bitmask of host-enabled capabilities (`HOST_CAP_*`).
    pub host_cap_flags: u32,
    /// Host page size backing `slot0` (2 MiB THP unless [`HugepageMode::Disabled`]).
    pub slot0_hugepage_mode: HugepageMode,
    /// Address of the guest's CPL3 fault entry (`offscript_ring_fault_entry`),
    /// pre-registered with the ring backend so a snapshot taken on KVM can
    /// fault on the ring before the guest re-registers it; 0 if the ELF
    /// predates the ring backend (which then refuses it).
    pub ring_fault_entry: u64,
}

/// A fresh `ControlPage::rng_seed`: 256 bits from the operating system's
/// generator (`getrandom`). The guest CSPRNG (`offscript_unikernel_crypto::
/// csprng`) reseeds from it whenever it (or `resume_generation`) changes,
/// so every boot, restore and reset must write a new one. Never all zero
/// (zero means "no host seed" to the guest). Panics if the OS generator
/// fails: a VM must not start on a predictable seed.
pub fn fresh_rng_seed() -> [u64; 4] {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the operating system's random generator failed");
    let mut seed = [0u64; 4];
    for (w, b) in seed.iter_mut().zip(bytes.chunks_exact(8)) {
        *w = u64::from_le_bytes(b.try_into().unwrap());
    }
    if seed == [0; 4] {
        seed[0] = 1;
    }
    seed
}

/// `seed`, or [`fresh_rng_seed`] when it is all zero ("no host seed", which
/// would leave the guest to seed from `RDRAND` alone).
pub(crate) fn seed_or_fresh(seed: [u64; 4]) -> [u64; 4] {
    if seed == [0; 4] { fresh_rng_seed() } else { seed }
}

/// Slot 0 is a `MAP_SHARED` `memfd` when new microVMs run on the
/// `/dev/offscript-ring` module.
///
/// The module long-term pins (`FOLL_LONGTERM`) every page the guest touches,
/// and Linux unshares, that is copies, a page of a private mapping even for
/// a read-only long-term pin unless it is exclusively owned anonymous
/// memory. Private Slot 0 pages stop being exclusive after `fork()` (the
/// `density_bench` workers fork after loading the image), so each process
/// would end up with its own copy of every Slot 0 page its tenants read. A
/// shared mapping is not a CoW mapping: every process and every VM pins the
/// same page-cache pages. KVM needs no pins and keeps the private mapping.
fn slot0_shared_memfd() -> bool {
    matches!(ring_backend::selected_backend(), Ok(UnikernelBackend::Ring))
}

/// Allocate the shared Slot 0 host mapping for `mode`.
fn alloc_slot0(len: usize, mode: HugepageMode) -> Result<HostMapping> {
    if slot0_shared_memfd() {
        return HostMapping::shared_memfd(len, mode.slot0_policy(), c"offscript-slot0");
    }
    HostMapping::anonymous_with_policy(len, mode.slot0_policy())
}

/// After Slot 0 is populated: synchronously collapse any 2 MiB region whose
/// fault-time THP allocation fell back to 4 KiB pages (fragmented hosts),
/// retrying each failed region a few times. Runs once per image (not per VM);
/// already-huge regions return immediately. A shared `memfd` Slot 0 is
/// collapsed whatever `shmem_enabled` says (`MADV_COLLAPSE` ignores it).
fn finish_slot0(slot0: &HostMapping, mode: HugepageMode) {
    if mode.slot0_policy() == HugepagePolicy::Huge2M
        && (HostHugepageCaps::get().anon_thp_on_madvise() || slot0_shared_memfd())
    {
        hugepages::collapse_2m_regions(slot0.as_mut_ptr(), slot0.len(), 4);
    }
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
        Self::load_elf_with_capabilities(
            elf_bytes,
            runtime_cwasm_bytes,
            [
                engine_cwasm_bytes[0],
                engine_cwasm_bytes[1],
                engine_cwasm_bytes[2],
                None,
            ],
            None,
            None,
            HOST_CAP_ALL,
        )
    }

    /// Load the unikernel ELF and pack shared read-only `runtime.cwasm`, all 4
    /// lazy engine `.cwasm`s (`[regex, normalizer, temporal, intl]`), `FSI1`
    /// Intl payload data (plus its derived `FSIC` locale index), and `FSTZ1`
    /// IANA TZif zone data into Slot 0.
    pub fn load_elf_with_capabilities(
        elf_bytes: &[u8],
        runtime_cwasm_bytes: Option<&[u8]>,
        engine_cwasm_bytes: [Option<&[u8]>; 4],
        intl_data_bytes: Option<&[u8]>,
        tz_data_bytes: Option<&[u8]>,
        host_cap_flags: u32,
    ) -> Result<Self> {
        let elf = ElfFile64::<Endianness>::parse(elf_bytes)
            .context("parsing offscript-unikernel ELF64")?;
        let endian = elf.endian();
        let entry_rip = elf.elf_header().e_entry(endian);
        let ring_fault_entry = {
            use object::{Object as _, ObjectSymbol as _};
            elf.symbols()
                .find(|s| s.name() == Ok("offscript_ring_fault_entry"))
                .map_or(0, |s| s.address())
        };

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

        // Pack optional shared `.cwasm` and RO data blobs on 4 KiB boundaries after
        // the unikernel's 2 MiB-aligned end so `Module::deserialize_raw` gets page-aligned slices.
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
            place(engine_cwasm_bytes[3]),
        ];
        let intl_data_loc = place(intl_data_bytes);
        let tz_data_loc = place(tz_data_bytes);
        let intl_index = intl_data_bytes.and_then(offscript_intl_host::pack_slot0_locale_index);
        let intl_index_loc = place(intl_index.as_deref());

        let slot0_len = ((cursor + HUGE_PAGE_SIZE - 1) & !(HUGE_PAGE_SIZE - 1))
            .max(HUGE_PAGE_SIZE) as usize;
        ensure!(
            (slot0_len as u64) <= SLOT0_MAX_LEN,
            "Slot 0 image ({slot0_len} B) exceeds SLOT0_MAX_LEN"
        );
        let slot0_mode = HugepageMode::default();
        let mut slot0 = alloc_slot0(slot0_len, slot0_mode)?;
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
        let intl_cwasm = if let (Some((off, gpa, len)), Some(bytes)) = (eng_locs[3], engine_cwasm_bytes[3]) {
            slot0.as_mut_slice()[off..off + bytes.len()].copy_from_slice(bytes);
            Some((gpa, len))
        } else {
            None
        };
        let intl_data = if let (Some((off, gpa, len)), Some(bytes)) = (intl_data_loc, intl_data_bytes) {
            slot0.as_mut_slice()[off..off + bytes.len()].copy_from_slice(bytes);
            Some((gpa, len))
        } else {
            None
        };
        let tz_data = if let (Some((off, gpa, len)), Some(bytes)) = (tz_data_loc, tz_data_bytes) {
            slot0.as_mut_slice()[off..off + bytes.len()].copy_from_slice(bytes);
            Some((gpa, len))
        } else {
            None
        };
        let intl_canonical = if let (Some((off, gpa, len)), Some(bytes)) = (intl_index_loc, &intl_index) {
            slot0.as_mut_slice()[off..off + bytes.len()].copy_from_slice(bytes);
            Some((gpa, len))
        } else {
            None
        };

        finish_slot0(&slot0, slot0_mode);
        let slot0_sha256 = snapshot::sha256_bytes(slot0.as_slice());
        Ok(Self {
            entry_rip,
            slot0,
            slot0_sha256,
            rw_init,
            rw_end_gpa: KERNEL_RW_GPA + rw_span as u64,
            runtime_cwasm: rt_loc.map(|(_, gpa, len)| (gpa, len)),
            engine_cwasm,
            intl_cwasm,
            intl_data,
            intl_canonical,
            tz_data,
            compiler_cwasm: None,
            host_cap_flags,
            slot0_hugepage_mode: slot0_mode,
            ring_fault_entry,
        })
    }

    /// Re-back Slot 0 with the host page size of `mode` (one 24 MiB copy;
    /// contents and `slot0_sha256` are unchanged, so existing snapshots stay
    /// valid). Used for A/B runs; `SharedSlot0Only` and `FullCompute2M` share
    /// the same 2 MiB Slot 0 backing.
    pub fn with_slot0_hugepage_mode(mut self, mode: HugepageMode) -> Result<Self> {
        if mode.slot0_policy() == self.slot0_hugepage_mode.slot0_policy() {
            self.slot0_hugepage_mode = mode;
            return Ok(self);
        }
        let mut fresh = alloc_slot0(self.slot0.len(), mode)?;
        fresh.as_mut_slice().copy_from_slice(self.slot0.as_slice());
        finish_slot0(&fresh, mode);
        self.slot0 = fresh;
        self.slot0_hugepage_mode = mode;
        Ok(self)
    }

    /// `/proc/self/smaps` record of the shared Slot 0 VMA (`AnonHugePages`
    /// shows how much of it is backed by 2 MiB THPs).
    pub fn slot0_smaps(&self) -> std::io::Result<Option<VmaSmaps>> {
        self.slot0.smaps()
    }

    pub(crate) fn populate_slot0_control(&self, ctrl: &mut ControlPage) {
        if let Some((rt_gpa, rt_len)) = self.runtime_cwasm {
            ctrl.runtime_cwasm_gpa = rt_gpa;
            ctrl.runtime_cwasm_len = rt_len;
        }
        for i in 0..3 {
            ctrl.engine_cwasm_gpa[i] = self.engine_cwasm[i].0;
            ctrl.engine_cwasm_len[i] = self.engine_cwasm[i].1;
        }
        if let Some((gpa, len)) = self.intl_cwasm {
            ctrl.intl_cwasm_gpa = gpa;
            ctrl.intl_cwasm_len = len;
        }
        if let Some((gpa, len)) = self.intl_data {
            ctrl.intl_data_gpa = gpa;
            ctrl.intl_data_len = len;
        }
        if let Some((gpa, len)) = self.tz_data {
            ctrl.tz_data_gpa = gpa;
            ctrl.tz_data_len = len;
        }
        if let Some((gpa, len)) = self.intl_canonical {
            ctrl.intl_canonical_gpa = gpa;
            ctrl.intl_canonical_len = len;
        }
        if let Some((gpa, len)) = self.compiler_cwasm {
            ctrl.compiler_cwasm_gpa = gpa;
            ctrl.compiler_cwasm_len = len;
        }
        ctrl.host_cap_flags = self.host_cap_flags;
    }
}

/// Precompile Wasm (or WAT) to `.cwasm` for `x86_64-unknown-none` with hardware
/// `x86-64-v3` SIMD/FMA/AVX2 enabled, fixed GC heap (`0x0100_0000_0000`),
/// fixed primary linear memory (`0x0200_0000_0000`), and single-process Spectre
/// `cmov`s disabled.
pub fn precompile_for_unikernel(wasm_or_wat: &[u8], gc_heap_initial_bytes: u64) -> Result<Vec<u8>> {
    precompile_for_unikernel_full(wasm_or_wat, gc_heap_initial_bytes, true, true, true)
}

/// Precompile an auxiliary engine module (`regex_engine.wasm`,
/// `normalizer.wasm`, `temporal.wasm`, `intl.wasm`, or `compiler.wasm`) for
/// `x86_64-unknown-none`. Disables `unikernel_fixed_linear_memory` so the
/// module loads its memory base from `vmctx` and coexists with the main
/// runtime's primary linear memory at `0x0200_0000_0000`.
pub fn precompile_aux_for_unikernel(
    wasm_or_wat: &[u8],
    gc_heap_initial_bytes: u64,
) -> Result<Vec<u8>> {
    precompile_for_unikernel_full(wasm_or_wat, gc_heap_initial_bytes, true, false, true)
}

/// [`precompile_for_unikernel`] with an explicit GC layout: `fixed_gc_heap ==
/// false` matches a guest booted with [`FLAG_LEGACY_GC_LAYOUT`] (A/B only).
pub fn precompile_for_unikernel_with_gc_layout(
    wasm_or_wat: &[u8],
    gc_heap_initial_bytes: u64,
    fixed_gc_heap: bool,
) -> Result<Vec<u8>> {
    precompile_for_unikernel_full(wasm_or_wat, gc_heap_initial_bytes, fixed_gc_heap, true, true)
}

/// [`precompile_for_unikernel_with_gc_layout`] with explicit inlining:
/// `inlining == false` matches a guest booted with [`FLAG_NO_INLINING`] (A/B
/// only). The default, `Inlining::Yes` as in the host `runtime_config`, lets
/// Cranelift inline small helpers within a module.
pub fn precompile_for_unikernel_ab(
    wasm_or_wat: &[u8],
    gc_heap_initial_bytes: u64,
    fixed_gc_heap: bool,
    inlining: bool,
) -> Result<Vec<u8>> {
    precompile_for_unikernel_full(
        wasm_or_wat,
        gc_heap_initial_bytes,
        fixed_gc_heap,
        true,
        inlining,
    )
}

/// Full-knob precompiler for A/B measurements across `fixed_gc_heap`,
/// `fixed_linear_memory` (`FLAG_LEGACY_LINEAR_MEMORY`), and `inlining`.
pub fn precompile_for_unikernel_full(
    wasm_or_wat: &[u8],
    gc_heap_initial_bytes: u64,
    fixed_gc_heap: bool,
    fixed_linear_memory: bool,
    inlining: bool,
) -> Result<Vec<u8>> {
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
        // Must match the guest `Engine` (`Tunables` are checked on load).
        .unikernel_fixed_gc_heap(fixed_gc_heap)
        .unikernel_fixed_linear_memory(fixed_linear_memory)
        .compiler_inlining(if inlining { Inlining::Yes } else { Inlining::No })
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
    pub wasi: Option<&'a wasi_host::WasiConfig>,
    /// Host page size of the one-shot VM's private Slot 3 (Slot 0 follows
    /// `UnikernelImage::slot0_hugepage_mode`). `FullCompute2M` backs Slot 3
    /// with lazily faulted 2 MiB THPs and registers it without dirty logging,
    /// so `RunReport::dirty_slot3_pages` is 0 in that mode.
    pub hugepage_mode: HugepageMode,
    /// Read KVM `pages_{4k,2m,1g}` stage-2 counters before teardown into
    /// `RunReport::stage2_pages` (5 extra syscalls; off by default).
    pub collect_stage2_stats: bool,
    /// Extra one-shot `ControlPage::flags` (e.g. [`FLAG_LEGACY_GC_LAYOUT`]).
    pub extra_flags: u32,
    /// Attach the user-mode virtio-net device + switch (PCI `0xCF8..=0xCFF`
    /// and legacy I/O `BAR0` `0xC000..=0xC0FF`) for `FLAG_RING0_NET` guests.
    pub virtio_net: Option<&'a virtio_net_emu::VirtioNetEmulator>,
    /// Emulated PCIe NVMe controller (`/nvme`, `/dev/nvme0n1`; sets `FLAG_RING0_NVME`).
    pub nvme: Option<&'a std::sync::Mutex<nvme_emu::NvmeEmulator>>,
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
            wasi: None,
            hugepage_mode: HugepageMode::default(),
            collect_stage2_stats: false,
            extra_flags: 0,
            virtio_net: None,
            nvme: None,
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
    /// Installed stage-2 leaves at exit (only with `RunRequest::collect_stage2_stats`).
    pub stage2_pages: Option<Stage2PageStats>,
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
pub(crate) fn populate_boot_tables(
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

    // Slot 4 (0x3020_0000..0x3040_0000): Shared Guest RW + NX binary response egress slab.
    // `PD0[385]` lives in the already-populated boot page table (0 extra PT pages,
    // 0 extra host RSS/Private_Dirty when untouched).
    write_u64(
        slot3,
        PD0_GPA,
        (SLOT4_EGRESS_GPA >> 21) as usize,
        SLOT4_EGRESS_GPA | PTE_P | PTE_RW | PTE_PS | PTE_NX,
    );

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

/// Ring 0 64-bit boot `sregs`: paging at `PML4_GPA`, the flat GDT at
/// `GDT_GPA`, and `GS.base = TLS_GPA`.
pub(crate) fn apply_long_mode_sregs(sregs: &mut kvm_bindings::kvm_sregs) {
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
}

pub(crate) fn configure_vcpu_long_mode(kvm: &Kvm, vm: &VmFd, entry_rip: u64) -> Result<VcpuFd> {
    let vcpu = vm.create_vcpu(0).context("create_vcpu(0)")?;
    let cpuid = kvm
        .get_supported_cpuid(KVM_MAX_CPUID_ENTRIES)
        .context("get_supported_cpuid")?;
    vcpu.set_cpuid2(&cpuid).context("set_cpuid2")?;

    let mut sregs = vcpu.get_sregs().context("get_sregs")?;
    apply_long_mode_sregs(&mut sregs);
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
    run_cwasm_once_with_dynamic(kvm, kernel, cwasm_bytes, req, None)
}

/// Boot one fresh microVM with an optional host [`dynamic_host::DynamicCompilerBackend`]
/// attached for Ring-0 `eval` / `Function` / dynamic ES modules / tier-up JIT.
pub fn run_cwasm_once_with_dynamic(
    kvm: &Kvm,
    kernel: &UnikernelImage,
    cwasm_bytes: &[u8],
    req: &RunRequest<'_>,
    dynamic_backend: Option<Box<dyn dynamic_host::DynamicCompilerBackend>>,
) -> Result<RunReport> {
    let slot3_cfg = req.hugepage_mode.oneshot_slot3_backing();
    run_cwasm_once_inner(kvm, kernel, cwasm_bytes, req, dynamic_backend, slot3_cfg)
}

/// [`run_cwasm_once`] with an explicit Slot 3 [`Slot3Backing`] instead of the
/// one derived from `req.hugepage_mode` (ablation benchmarks). One-shot Slot 3
/// is always a private anonymous mapping, so `slot3_cfg.private` is ignored.
pub fn run_cwasm_once_with_slot3_backing(
    kvm: &Kvm,
    kernel: &UnikernelImage,
    cwasm_bytes: &[u8],
    req: &RunRequest<'_>,
    slot3_cfg: Slot3Backing,
) -> Result<RunReport> {
    run_cwasm_once_inner(kvm, kernel, cwasm_bytes, req, None, slot3_cfg)
}

/// Forward a [`virtio_net_emu::VirtioNetEmulator::request_shutdown`] to the
/// guest as `FLAG_SHUTDOWN` (Slot 2 is guest-read-only, host-writable).
fn virtio_net_shutdown_check(emu: &virtio_net_emu::VirtioNetEmulator, slot2: &mut HostMapping) {
    if emu.shutdown_requested() {
        let ctrl = slot2.as_mut_ptr() as *mut ControlPage;
        // SAFETY: Slot 2 page 0 holds the `ControlPage`; the vCPU is stopped.
        unsafe {
            let flags = ptr::read_volatile(&raw const (*ctrl).flags);
            ptr::write_volatile(&raw mut (*ctrl).flags, flags | FLAG_SHUTDOWN);
        }
    }
}

/// One-shot boot with an explicit Slot 3 backing (`slot3_cfg.private` is
/// implied: one-shot Slot 3 is always a private anonymous mapping).
pub(crate) fn run_cwasm_once_inner(
    kvm: &Kvm,
    kernel: &UnikernelImage,
    cwasm_bytes: &[u8],
    req: &RunRequest<'_>,
    dynamic_backend: Option<Box<dyn dynamic_host::DynamicCompilerBackend>>,
    slot3_cfg: Slot3Backing,
) -> Result<RunReport> {
    let t_setup = Instant::now();
    let vm = ring_backend::GuestVm::create(kvm, "a one-shot run")?;
    ensure!(
        !vm.is_ring() || (req.virtio_net.is_none() && req.nvme.is_none()),
        "virtio-net and NVMe use port I/O, which the CPL3 ring backend does not emulate \
         (set {}=kvm)",
        ring_backend::BACKEND_ENV
    );
    // The ring has no dirty log.
    let slot3_dirty_log = slot3_cfg.dirty_log && !vm.is_ring();

    let slot1_huge = cwasm_bytes.len() >= HUGE_PAGE_SIZE as usize;
    let slot1_len = cwasm_bytes
        .len()
        .max(PAGE_SIZE as usize)
        .next_multiple_of(if slot1_huge {
            HUGE_PAGE_SIZE as usize
        } else {
            PAGE_SIZE as usize
        });
    ensure!(
        (slot1_len as u64) <= SLOT1_MAX_LEN,
        ".cwasm ({slot1_len} B) exceeds 256 MiB Slot 1 window"
    );
    let mut slot1 = HostMapping::anonymous(slot1_len, slot1_huge)?;
    slot1.as_mut_slice()[..cwasm_bytes.len()].copy_from_slice(cwasm_bytes);

    // Slot 2: 2 MiB-backed so the guest's 2 MiB RO PDE stays strictly inside the KVM slot.
    let mut slot2 = vm.slot2_mapping()?;

    let slot3_len = req
        .slot3_size_bytes
        .max(4 << 20)
        .next_multiple_of(HUGE_PAGE_SIZE as usize);
    let mut slot3 = HostMapping::anonymous_with_policy(slot3_len, slot3_cfg.policy)?;
    if slot3_cfg.prefault {
        let _ = hugepages::madvise_populate_write(slot3.as_mut_ptr(), slot3_len);
    }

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

    let mut vcpu = ring_backend::GuestVcpu::boot(&vm, kvm, kernel)?;

    // Populate Guest-RO ControlPage in Slot 2 Page 0.
    let tsc_khz = vcpu.tsc_khz();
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
        ctrl.rng_seed = fresh_rng_seed();
        ctrl.args_f64 = req.args_f64;
        ctrl.call_kind = req.call_kind;
        let name_bytes = req.export_name.as_bytes();
        ensure!(name_bytes.len() <= ctrl.export_name.len(), "export name too long");
        ctrl.export_name_len = name_bytes.len() as u32;
        ctrl.export_name[..name_bytes.len()].copy_from_slice(name_bytes);
        ctrl.repeat_calls = req.repeat_calls;
        ctrl.flags |= req.extra_flags
            | vm.control_flags()
            | if req.nvme.is_some() { FLAG_RING0_NVME } else { 0 };
        kernel.populate_slot0_control(ctrl);
        if !req.wasi.is_some_and(wasi_host::WasiConfig::has_host_data) {
            ctrl.host_cap_flags &= !HOST_CAP_WASI_FS;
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
            flags: if slot3_dirty_log { KVM_MEM_LOG_DIRTY_PAGES } else { 0 },
            guest_phys_addr: SLOT3_GPA,
            memory_size: slot3.len() as u64,
            userspace_addr: slot3.as_mut_ptr() as u64,
        })
        .context("registering Slot 3 (Guest RW)")?;
    }
    let vm_setup_micros = t_setup.elapsed().as_micros() as u64;

    let mut console = String::new();
    let mut host_caps = host_capabilities::HostCapabilityState::new();
    host_caps.set_dynamic_backend(dynamic_backend);
    if let Some(cfg) = req.wasi {
        host_caps.wasi.set_config(cfg.clone());
    }
    let mut exits = 0u32;
    let mut nvme = req.nvme.map(|m| m.lock().unwrap_or_else(|e| e.into_inner()));
    let t_run = Instant::now();
    loop {
        exits += 1;
        match vcpu.run().context("vcpu.run()")? {
            VcpuExit::IoOut(port @ 0xcf8..=0xcff, data)
                if req.virtio_net.is_some() || nvme.is_some() =>
            {
                if let Some(emu) = req.virtio_net {
                    emu.pio_out(port, data, slot3.as_mut_slice(), SLOT3_GPA);
                    virtio_net_shutdown_check(emu, &mut slot2);
                }
                if let Some(n) = nvme.as_deref_mut() {
                    let _ = n.pio_out(port, data);
                }
            }
            VcpuExit::IoIn(port @ 0xcf8..=0xcff, data)
                if req.virtio_net.is_some() || nvme.is_some() =>
            {
                data.fill(0xff);
                let mut tmp = [0xffu8; 4];
                let len = data.len().min(4);
                if let Some(emu) = req.virtio_net {
                    emu.pio_in(port, &mut tmp[..len], slot3.as_mut_slice(), SLOT3_GPA);
                    for (d, &t) in data[..len].iter_mut().zip(&tmp[..len]) {
                        *d &= t;
                    }
                    virtio_net_shutdown_check(emu, &mut slot2);
                }
                if let Some(n) = nvme.as_deref_mut() {
                    tmp.fill(0xff);
                    let _ = n.pio_in(port, &mut tmp[..len]);
                    for (d, &t) in data[..len].iter_mut().zip(&tmp[..len]) {
                        *d &= t;
                    }
                }
            }
            VcpuExit::IoOut(port, data)
                if req.virtio_net.is_some()
                    && virtio_net_emu::VirtioNetEmulator::handles_port(port) =>
            {
                let emu = req.virtio_net.unwrap();
                emu.pio_out(port, data, slot3.as_mut_slice(), SLOT3_GPA);
                virtio_net_shutdown_check(emu, &mut slot2);
            }
            VcpuExit::IoIn(port, data)
                if req.virtio_net.is_some()
                    && virtio_net_emu::VirtioNetEmulator::handles_port(port) =>
            {
                let emu = req.virtio_net.unwrap();
                emu.pio_in(port, data, slot3.as_mut_slice(), SLOT3_GPA);
                virtio_net_shutdown_check(emu, &mut slot2);
            }
            // Modern virtio-net 1.0 (`BAR4`); other MMIO belongs to NVMe.
            VcpuExit::MmioRead(addr, data)
                if req.virtio_net.is_some_and(|e| e.handles_mmio(addr)) =>
            {
                let emu = req.virtio_net.unwrap();
                emu.mmio_read(addr, data, slot3.as_mut_slice(), SLOT3_GPA);
                virtio_net_shutdown_check(emu, &mut slot2);
            }
            VcpuExit::MmioWrite(addr, data)
                if req.virtio_net.is_some_and(|e| e.handles_mmio(addr)) =>
            {
                let emu = req.virtio_net.unwrap();
                emu.mmio_write(addr, data, slot3.as_mut_slice(), SLOT3_GPA);
                virtio_net_shutdown_check(emu, &mut slot2);
            }
            exit @ (VcpuExit::IoIn(..)
            | VcpuExit::IoOut(0xcf8..=0xcff, _)
            | VcpuExit::MmioRead(..)
            | VcpuExit::MmioWrite(..)) => {
                let ram = unsafe { nvme_emu::GuestRam::slot3(slot3.as_mut_ptr(), slot3.len()) };
                nvme_emu::service_exit(nvme.as_deref_mut(), exit, &ram)?;
            }
            VcpuExit::IoOut(port, data) => {
                if let Some(emu) = req.virtio_net {
                    emu.note_hypercall(port);
                }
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
                    HC_HOST_CALL => {
                        host_caps.handle_host_call(arg, slot2.as_mut_slice(), slot3.as_slice());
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

    let dirty_slot3_pages: usize = if slot3_dirty_log {
        vm.get_dirty_log(3, slot3.len())
            .unwrap_or_default()
            .iter()
            .map(|word| word.count_ones() as usize)
            .sum()
    } else {
        0
    };
    let stage2_pages = if req.collect_stage2_stats {
        vm.stage2_page_stats().ok()
    } else {
        None
    };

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
        stage2_pages,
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
        let kvm = crate::ring_backend::open_kvm().expect("opening /dev/kvm");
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
        let kvm = crate::ring_backend::open_kvm().expect("opening /dev/kvm");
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
        let kvm = crate::ring_backend::open_kvm().expect("opening /dev/kvm");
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
        let kvm = crate::ring_backend::open_kvm().expect("opening /dev/kvm");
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
        let kvm = crate::ring_backend::open_kvm().expect("opening /dev/kvm");
        let kernel = load_built_unikernel();

        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let root = manifest.parent().unwrap().parent().unwrap();
        let ts_source = std::fs::read_to_string(root.join("bench/native-typescript/loop.ts"))
            .expect("reading bench/native-typescript/loop.ts");
        let wasm = compile_with_offscript_cli("native_loop", "ts", &ts_source, &["--mode", "native"]);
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
            "Real Offscript Native TS (bench/native-typescript/loop.ts): wasm={} KiB, cwasm={} KiB, aot={} ms, dirty={} KiB, report={report:#?}",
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
        let kvm = crate::ring_backend::open_kvm().expect("opening /dev/kvm");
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
        let kvm = crate::ring_backend::open_kvm().expect("opening /dev/kvm");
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
            precompile_aux_for_unikernel(&regex_wasm, 2 << 20).expect("precompiling regex engine");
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

    // -----------------------------------------------------------------------
    // Phase 4: 3-Layer Shippable CoW Snapshots (L0 -> L1 -> L2) & Density
    // -----------------------------------------------------------------------

    struct SharedL0Fixture {
        kernel: UnikernelImage,
        cache_dir: PathBuf,
        l0_layer: snapshot::SnapshotLayer,
        l0_bytes_raw: Vec<u8>,
        l0_bytes_zstd: Vec<u8>,
        l0_sha256: [u8; 32],
        l0_template: snapshot::MaterializedSnapshot,
    }

    fn shared_l0_fixture() -> &'static SharedL0Fixture {
        static FIXTURE: std::sync::OnceLock<SharedL0Fixture> = std::sync::OnceLock::new();
        FIXTURE.get_or_init(|| {
            let kvm = crate::ring_backend::open_kvm().expect("opening /dev/kvm");
            let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
            let root = manifest.parent().unwrap().parent().unwrap();
            let cli = root.join("target/test262/offscript");
            let elf_bytes = std::fs::read(
                root.join("target/x86_64-unknown-none/test262/offscript-unikernel"),
            )
            .expect("reading built unikernel ELF");

            let pid = std::process::id();
            let cache_dir = std::env::temp_dir().join(format!("offscript_l0_fixture_{pid}"));
            let _ = std::fs::remove_dir_all(&cache_dir);
            std::fs::create_dir_all(&cache_dir).expect("creating L0 temp cache dir");

            // Compile a seed `--link runtime` script to populate the exact matching runtime.wasm.
            let seed_src = cache_dir.join("seed.js");
            let seed_out = cache_dir.join("seed.wasm");
            std::fs::write(&seed_src, "console.log('seed');\n").unwrap();
            let out = std::process::Command::new(&cli)
                .env("XDG_CACHE_HOME", &cache_dir)
                .args(["compile", "--link", "runtime"])
                .arg(&seed_src)
                .arg("-o")
                .arg(&seed_out)
                .output()
                .expect("running offscript compile --link runtime for L0 seed");
            assert!(
                out.status.success(),
                "seed compile failed:\n{}",
                String::from_utf8_lossy(&out.stderr)
            );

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
            let regex_wasm =
                std::fs::read(root.join("src/regex_engine.wasm")).expect("reading regex_engine.wasm");

            let runtime_cwasm = precompile_for_unikernel(&runtime_wasm, 2 << 20)
                .expect("precompiling shared runtime");
            let regex_cwasm = precompile_aux_for_unikernel(&regex_wasm, 2 << 20)
                .expect("precompiling regex engine");

            let kernel = UnikernelImage::load_elf_with_slot0_blobs(
                &elf_bytes,
                Some(&runtime_cwasm),
                [Some(&regex_cwasm), None, None],
            )
            .expect("packing shared Slot 0 for L0");

            let l0_layer =
                snapshot::WarmVm::capture_l0_base(&kvm, &kernel, 16 << 20, 2 << 20)
                    .expect("capturing L0 generic ES2025+ base snapshot");
            let l0_bytes_raw = l0_layer.to_bytes(false).expect("serializing raw L0");
            let l0_bytes_zstd = l0_layer.to_bytes(true).expect("serializing zstd L0");
            let l0_sha256 = snapshot::sha256_bytes(&l0_bytes_zstd);
            // Round-trip deserialize from compressed bytes to verify shippable format!
            let decoded_l0 =
                snapshot::SnapshotLayer::from_bytes(&l0_bytes_zstd).expect("deserializing L0");
            let l0_template = snapshot::MaterializedSnapshot::from_layers(&decoded_l0, &[])
                .expect("materializing L0 memfd template");

            SharedL0Fixture {
                kernel,
                cache_dir,
                l0_layer: decoded_l0,
                l0_bytes_raw,
                l0_bytes_zstd,
                l0_sha256,
                l0_template,
            }
        })
    }

    fn compile_split_unit(fixture: &SharedL0Fixture, name: &str, js_source: &str) -> Vec<u8> {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let root = manifest.parent().unwrap().parent().unwrap();
        let cli = root.join("target/test262/offscript");
        let src_path = fixture.cache_dir.join(format!("{name}.js"));
        let out_path = fixture.cache_dir.join(format!("{name}.wasm"));
        std::fs::write(&src_path, js_source).unwrap();
        let out = std::process::Command::new(&cli)
            .env("XDG_CACHE_HOME", &fixture.cache_dir)
            .args(["compile", "--link", "runtime"])
            .arg(&src_path)
            .arg("-o")
            .arg(&out_path)
            .output()
            .expect("running offscript compile --link runtime");
        assert!(
            out.status.success(),
            "offscript compile --link runtime ({name}) failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let wasm = std::fs::read(&out_path).expect("reading compiled unit.wasm");
        precompile_for_unikernel(&wasm, 2 << 20).expect("precompiling unit.cwasm")
    }

    fn read_smaps_rollup_kib() -> Option<(usize, usize)> {
        let text = std::fs::read_to_string("/proc/self/smaps_rollup").ok()?;
        let mut rss = 0usize;
        let mut pss = 0usize;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("Rss:") {
                rss = rest.split_whitespace().next()?.parse().ok()?;
            } else if let Some(rest) = line.strip_prefix("Pss:") {
                pss = rest.split_whitespace().next()?.parse().ok()?;
            }
        }
        Some((rss, pss))
    }

    #[test]
    fn kvm_l0_generic_es2025_base_snapshot_boots_two_distinct_tenant_apps() {
        let kvm = crate::ring_backend::open_kvm().expect("opening /dev/kvm");
        let fix = shared_l0_fixture();

        let unit_app1 = compile_split_unit(
            fix,
            "l0_app1",
            r#"
const m = /hello (\w+) (\d+)/.exec("hello layer0 2026");
const map = new Map([["pow", Math.pow(2, 12)], ["hypot", Math.hypot(6, 8)]]);
console.log("app1:", m[1], m[2], map.get("pow"), map.get("hypot"));
"#,
        );
        let unit_app2 = compile_split_unit(
            fix,
            "l0_app2",
            r#"
class Counter {
    #n = 10;
    inc(v) { this.#n += v; return this.#n; }
}
const c = new Counter();
const obj = { tag: "from-l0" };
const wr = new WeakRef(obj);
Promise.resolve(c.inc(32)).then(v => console.log("app2:", v, wr.deref().tag, Date.now() > 0));
"#,
        );

        let req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: 2 << 20,
            slot3_size_bytes: 16 << 20,
            ..Default::default()
        };

        let t1 = Instant::now();
        let mut vm1 = snapshot::WarmVm::restore_from_layers(
            &kvm,
            &fix.kernel,
            &fix.l0_template,
            &[],
            Some(&unit_app1),
            [11, 22, 33, 44],
            1,
        )
        .expect("restoring App 1 from L0");
        let setup1_us = t1.elapsed().as_micros() as u64;
        let rep1 = vm1.run_to_completion(&req).expect("running App 1 on L0");

        let t2 = Instant::now();
        let mut vm2 = snapshot::WarmVm::restore_from_layers(
            &kvm,
            &fix.kernel,
            &fix.l0_template,
            &[],
            Some(&unit_app2),
            [55, 66, 77, 88],
            2,
        )
        .expect("restoring App 2 from L0");
        let setup2_us = t2.elapsed().as_micros() as u64;
        let rep2 = vm2.run_to_completion(&req).expect("running App 2 on L0");

        eprintln!(
            "Layer 0 (L0) Generic ES2025+ Base Snapshot:\n  L0 pages={}, raw={} KiB, zstd={} KiB\n  App 1 (unit={} KiB, lazy RegExp): restore={} us, KVM_RUN={} us, dirty={} KiB (deser={} cyc, inst={} cyc, call={} cyc, demand_pf={}), exits={}\n  App 2 (unit={} KiB, Promise+WeakRef): restore={} us, KVM_RUN={} us, dirty={} KiB (deser={} cyc, inst={} cyc, call={} cyc, demand_pf={}), exits={}",
            fix.l0_layer.pages.len(),
            fix.l0_bytes_raw.len() / 1024,
            fix.l0_bytes_zstd.len() / 1024,
            unit_app1.len() / 1024,
            setup1_us,
            rep1.kvm_run_micros,
            rep1.dirty_slot3_pages * 4,
            rep1.deserialize_cycles,
            rep1.instantiate_cycles,
            rep1.call_cycles,
            rep1.demand_commits,
            rep1.exits,
            unit_app2.len() / 1024,
            setup2_us,
            rep2.kvm_run_micros,
            rep2.dirty_slot3_pages * 4,
            rep2.deserialize_cycles,
            rep2.instantiate_cycles,
            rep2.call_cycles,
            rep2.demand_commits,
            rep2.exits,
        );

        assert_eq!(rep1.status, STATUS_OK, "App 1 console: {}", rep1.console);
        assert_eq!(rep1.console, "app1: layer0 2026 4096 10\n");
        assert_eq!(rep1.exits, 1);

        assert_eq!(rep2.status, STATUS_OK, "App 2 console: {}", rep2.console);
        assert_eq!(rep2.console, "app2: 42 from-l0 true\n");
        assert_eq!(rep2.exits, 1);
        // Booting App 2 directly from L0 skips runtime deserialize + $install_globals completely
        // (~608 KiB private dirty vs ~2752 KiB cold start = >4.5x reduction).
        assert!(
            rep2.dirty_slot3_pages * 4 < 1024,
            "expected App 2 private dirty pages on L0 < 1024 KiB, got {} KiB",
            rep2.dirty_slot3_pages * 4
        );
    }

    #[test]
    fn kvm_l1_layered_custom_app_delta_snapshot_and_multiturn_request_loop() {
        let kvm = crate::ring_backend::open_kvm().expect("opening /dev/kvm");
        let fix = shared_l0_fixture();

        // Heavy custom app: builds a 500-entry Map table during $init (captured ONCE in L1!),
        // then handles requests via `__es.module_host` in zero-copy Slot 2 -> Slot 3 loop.
        let unit_app = compile_split_unit(
            fix,
            "l1_custom_app",
            r##"
const lookup = new Map();
for (let i = 0; i < 500; i++) {
    lookup.set("k" + i, i * i + 7);
}
let reqCount = 0;
__es.module_host = (op, req) => {
    reqCount += 1;
    const hit = lookup.get(req);
    return req + "=>" + (hit === undefined ? "miss" : hit) + "#" + reqCount;
};
"##,
        );

        let req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: 2 << 20,
            slot3_size_bytes: 16 << 20,
            ..Default::default()
        };

        // 1. Capture Layer 1 (L1) delta on top of L0 at HC_READY_FOR_REQUEST.
        let mut builder_vm = snapshot::WarmVm::restore_from_layers(
            &kvm,
            &fix.kernel,
            &fix.l0_template,
            &[],
            Some(&unit_app),
            [101, 202, 303, 404],
            1,
        )
        .expect("booting L1 builder from L0");
        let (l1_layer, init_console) = builder_vm
            .run_to_l1_checkpoint(&req, fix.l0_sha256, true)
            .expect("capturing L1 Post-$init delta");
        drop(builder_vm);

        let l1_bytes_raw = l1_layer.to_bytes(false).expect("serializing raw L1");
        let l1_bytes_zstd = l1_layer.to_bytes(true).expect("serializing zstd L1");
        let decoded_l1 =
            snapshot::SnapshotLayer::from_bytes(&l1_bytes_zstd).expect("deserializing L1");

        // 2. Restore `[L0, L1]` by layering sparse L1 directly onto shared `l0_memfd` (cross-app CoW!).
        let t_layered = Instant::now();
        let mut layered_vm = snapshot::WarmVm::restore_from_layers(
            &kvm,
            &fix.kernel,
            &fix.l0_template,
            &[&decoded_l1],
            Some(&unit_app),
            [9, 8, 7, 6],
            2,
        )
        .expect("restoring [L0, L1] layered onto L0 memfd");
        let layered_restore_us = t_layered.elapsed().as_micros() as u64;

        let r1 = layered_vm.serve_request(b"k12").expect("L1 req 1");
        let r2 = layered_vm.serve_request(b"k499").expect("L1 req 2");
        assert_eq!(r1.response, "k12=>151#1");
        assert_eq!(r2.response, "k499=>249008#2");
        assert_eq!(r1.exits, 1, "expected 1 VMEXIT per request turn");
        assert_eq!(r2.exits, 1, "expected 1 VMEXIT per request turn");
        layered_vm.shutdown().expect("clean shutdown");
        drop(layered_vm);

        // 3. Also materialize `[L0, L1]` into a dedicated app CoW template & verify fast delta reset!
        let l1_template =
            snapshot::MaterializedSnapshot::from_layers(&fix.l0_layer, &[&decoded_l1])
                .expect("materializing L0+L1 memfd template");
        let mut warm_vm = snapshot::WarmVm::restore_from_layers(
            &kvm,
            &fix.kernel,
            &l1_template,
            &[],
            Some(&unit_app),
            [1, 2, 3, 4],
            3,
        )
        .expect("restoring warm VM from materialized L0+L1");

        // Warm once, then measure steady-state back-to-back request latency + stateless delta reset!
        let first = warm_vm.serve_request(b"k10").expect("warm req 1");
        assert_eq!(first.response, "k10=>107#1");

        let mut req_latencies = Vec::with_capacity(20);
        let mut reset_latencies = Vec::with_capacity(20);
        let mut last_reset_pages = 0usize;
        for i in 0..20u64 {
            let t_rst = Instant::now();
            last_reset_pages = warm_vm
                .reset_to_template(&l1_template, [i + 1, i + 2, i + 3, i + 4])
                .expect("stateless delta reset");
            reset_latencies.push(t_rst.elapsed().as_micros() as u64);

            let rep = warm_vm.serve_request(b"k25").expect("post-reset req");
            // Stateless reset MUST restore `reqCount` back to 0 so every response ends in `#1`!
            assert_eq!(rep.response, "k25=>632#1");
            assert_eq!(rep.exits, 1);
            req_latencies.push(rep.kvm_run_micros);
        }
        req_latencies.sort_unstable();
        reset_latencies.sort_unstable();
        let p50_req = req_latencies[req_latencies.len() / 2];
        let p50_reset = reset_latencies[reset_latencies.len() / 2];

        eprintln!(
            "Layer 1 (L1) Custom-App Delta Snapshot (layered on L0):\n  L1 delta pages={}, raw={} KiB, zstd={} KiB (init_console={:?})\n  Layered [L0+L1] restore={} us, req1={} us ({} KiB dirty), req2={} us ({} KiB dirty)\n  Stateless delta reset p50={} us ({} pages), post-reset request p50={} us",
            decoded_l1.pages.len(),
            l1_bytes_raw.len() / 1024,
            l1_bytes_zstd.len() / 1024,
            init_console,
            layered_restore_us,
            r1.kvm_run_micros,
            r1.dirty_slot3_pages * 4,
            r2.kvm_run_micros,
            r2.dirty_slot3_pages * 4,
            p50_reset,
            last_reset_pages,
            p50_req,
        );

        // With the template attached to the ring module, a reset restores the
        // dirty pages in place and keeps every other page mapped, as on KVM.
        // Without it (a module that predates slot templates) a reset drops
        // every Slot 3 page and the next request re-faults (pins and copies)
        // each page it touches. `ring-emu` exits to the host on every fault.
        let backend = crate::ring_backend::selected_backend().unwrap();
        let template_reset = warm_vm.ring_template_dirty_reset();
        eprintln!("  ring template dirty reset: {template_reset}");
        if backend == UnikernelBackend::RingEmu {
            assert!(template_reset, "ring-emu implements slot templates");
        }
        if template_reset {
            assert!(
                last_reset_pages > 0,
                "a template reset restores the dirtied pages"
            );
        }
        // A dirty log counts a request's pages once, and the next reset
        // leaves the host's view of Slot 3 equal to the template.
        if template_reset || backend == UnikernelBackend::Kvm {
            let r = warm_vm
                .serve_request_measuring_dirty(b"k25")
                .expect("measured req");
            assert_eq!(
                r.response, "k25=>632#2",
                "the second request since the last reset"
            );
            assert!(r.dirty_slot3_pages > 0, "the request wrote Slot 3");
            assert_eq!(
                warm_vm.drain_dirty_slot3_pages().unwrap(),
                0,
                "nothing ran since the drain"
            );
            let restored = warm_vm
                .reset_to_template(&l1_template, [9, 8, 7, 6])
                .expect("reset after a measured request");
            assert!(
                restored >= r.dirty_slot3_pages,
                "{restored} < {}",
                r.dirty_slot3_pages
            );
            assert!(
                warm_vm.slot3_bytes() == l1_template.clean_slice(),
                "the reset must restore every dirtied page"
            );
        }
        let bar = match backend {
            UnikernelBackend::Kvm => 150,
            UnikernelBackend::Ring if template_reset => 150,
            _ => 450,
        };
        assert!(
            p50_req < bar,
            "expected L1 post-reset request p50 < {bar} us, got {p50_req} us"
        );
    }

    #[test]
    fn kvm_l2_cooperative_and_preemptive_mid_loop_suspend_resume_and_fork_entropy() {
        // Raw KVM VmFds and a mid-execution (preemptive) L2, which the ring refuses.
        if crate::ring_backend::selected_backend().unwrap().is_ring() {
            eprintln!("skipped on the ring backend (raw KVM VmFd, preemptive L2)");
            return;
        }
        let kvm = crate::ring_backend::open_kvm().expect("opening /dev/kvm");
        let fix = shared_l0_fixture();

        // --- Part A: Cooperative L2 suspend at HC_YIELD_ASYNC (Wasm GC + linear mem) ---
        let coop_wat = br#"
            (module
                (import "unikernel" "yield_async" (func $yield (param i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "work") (result i32)
                    (local $i i32)
                    (local $sum i32)
                    (loop $p1
                        (local.set $sum (i32.add (local.get $sum) (local.get $i)))
                        (local.set $i (i32.add (local.get $i) (i32.const 1)))
                        (br_if $p1 (i32.lt_s (local.get $i) (i32.const 500)))
                    )
                    (i32.store (i32.const 0) (local.get $sum))
                    ;; Cooperatively yield mid-function (`HC_YIELD_ASYNC`)!
                    (drop (call $yield (i32.const 77)))
                    (loop $p2
                        (local.set $sum (i32.add (local.get $sum) (local.get $i)))
                        (local.set $i (i32.add (local.get $i) (i32.const 1)))
                        (br_if $p2 (i32.lt_s (local.get $i) (i32.const 1000)))
                    )
                    ;; Verify memory survived suspend/resume across brand-new VmFd!
                    (if (i32.ne (i32.load (i32.const 0)) (i32.const 124750))
                        (then unreachable))
                    (local.get $sum)
                )
            )
        "#;
        let coop_cwasm = precompile_for_unikernel(coop_wat, 256 << 10).expect("precompile coop");
        // Capture clean boot template for coop module by running from L0 (or direct boot?):
        // We can run it cleanly by capturing a fresh L1 right after instantiate!
        let kernel_plain = load_built_unikernel();
        let coop_req = RunRequest {
            export_name: "work",
            call_kind: CALL_UNIT_TO_I32,
            gc_heap_initial_bytes: 256 << 10,
            slot3_size_bytes: 4 << 20,
            ..Default::default()
        };
        // First capture a clean L0-style base on plain kernel by running up to HC_READY_FOR_REQUEST:
        // Wait: reuse L0+JS for cooperative + preemptive, AND let's verify coop_cwasm with a 1-step suspend/resume!
        // Actually, capture a clean base for coop_cwasm using WarmVm on L0? No — `coop_cwasm` is standalone (no runtime.cwasm)!
        // Let's capture a quick L0-kind base for coop_cwasm via a minimal helper below, OR test BOTH cooperative
        // and preemptive on our full L0 ES2025+ stack!
        // Wait: we can ALSO run `coop_cwasm` standalone by suspending it from a fresh VM!
        {
            // Boot coop_cwasm in a fresh VM with FLAG_CHECKPOINT_L1 to get a clean base,
            // then run to HC_YIELD_ASYNC to capture L2!
            let vm = kvm.create_vm().unwrap();
            let slot1_len = coop_cwasm.len().next_multiple_of(PAGE_SIZE as usize);
            let mut slot1 = HostMapping::anonymous(slot1_len, false).unwrap();
            slot1.as_mut_slice()[..coop_cwasm.len()].copy_from_slice(&coop_cwasm);
            let slot2 = HostMapping::anonymous(HUGE_PAGE_SIZE as usize, false).unwrap();
            let slot3_len = 4 << 20;
            let mut slot3 = HostMapping::anonymous(slot3_len, true).unwrap();
            let off = (KERNEL_RW_GPA - SLOT3_GPA) as usize;
            slot3.as_mut_slice()[off..off + kernel_plain.rw_init.len()]
                .copy_from_slice(&kernel_plain.rw_init);
            populate_boot_tables(
                slot3.as_mut_slice(),
                kernel_plain.slot0.len(),
                slot1_len,
                slot2.len(),
                slot3_len,
            );
            let mut vcpu = configure_vcpu_long_mode(&kvm, &vm, kernel_plain.entry_rip).unwrap();
            {
                let ctrl = unsafe { &mut *(slot2.as_mut_ptr() as *mut ControlPage) };
                ctrl.magic = CONTROL_MAGIC;
                ctrl.cwasm_gpa = SLOT1_GPA;
                ctrl.cwasm_len = coop_cwasm.len() as u64;
                ctrl.slot3_gpa = SLOT3_GPA;
                ctrl.slot3_len = slot3_len as u64;
                ctrl.heap_start_gpa = kernel_plain.rw_end_gpa;
                ctrl.gc_heap_initial_bytes = 256 << 10;
                ctrl.tsc_khz = u64::from(vcpu.get_tsc_khz().unwrap_or(4_500_000));
                ctrl.call_kind = CALL_UNIT_TO_I32;
                ctrl.export_name_len = 4;
                ctrl.export_name[..4].copy_from_slice(b"work");
                ctrl.repeat_calls = 1;
            }
            unsafe {
                vm.set_user_memory_region(kvm_userspace_memory_region {
                    slot: 0,
                    flags: KVM_MEM_READONLY,
                    guest_phys_addr: SLOT0_GPA,
                    memory_size: kernel_plain.slot0.len() as u64,
                    userspace_addr: kernel_plain.slot0.as_ptr() as u64,
                })
                .unwrap();
                vm.set_user_memory_region(kvm_userspace_memory_region {
                    slot: 1,
                    flags: KVM_MEM_READONLY,
                    guest_phys_addr: SLOT1_GPA,
                    memory_size: slot1.len() as u64,
                    userspace_addr: slot1.as_ptr() as u64,
                })
                .unwrap();
                vm.set_user_memory_region(kvm_userspace_memory_region {
                    slot: 2,
                    flags: KVM_MEM_READONLY,
                    guest_phys_addr: SLOT2_GPA,
                    memory_size: slot2.len() as u64,
                    userspace_addr: slot2.as_ptr() as u64,
                })
                .unwrap();
                vm.set_user_memory_region(kvm_userspace_memory_region {
                    slot: 3,
                    flags: KVM_MEM_LOG_DIRTY_PAGES,
                    guest_phys_addr: SLOT3_GPA,
                    memory_size: slot3.len() as u64,
                    userspace_addr: slot3.as_mut_ptr() as u64,
                })
                .unwrap();
            }
            match vcpu.run().unwrap() {
                VcpuExit::IoOut(HC_YIELD_ASYNC, _) => {}
                other => panic!("expected HC_YIELD_ASYNC, got {other:?}"),
            }
            // Serialize full snapshot at HC_YIELD_ASYNC, DROP old VM, restore into fresh VM!
            let vcpu_snap = snapshot::VcpuSnapshot::capture_with_slot0(
                &vcpu,
                Some(kernel_plain.slot0.as_slice()),
                true,
            )
            .unwrap();
            let raw_s3 = slot3.as_slice();
            let mut pages = Vec::new();
            for idx in 0..(slot3_len / PAGE_SIZE as usize) {
                let p = &raw_s3[idx * 4096..(idx + 1) * 4096];
                if p.iter().any(|&b| b != 0) {
                    let mut arr = [0u8; 4096];
                    arr.copy_from_slice(p);
                    pages.push((idx as u32, arr));
                }
            }
            let coop_snap = snapshot::SnapshotLayer {
                kind: snapshot::SnapshotKind::L0Base,
                slot3_len: slot3_len as u64,
                slot0_sha256: snapshot::sha256_bytes(kernel_plain.slot0.as_slice()),
                slot1_sha256: snapshot::sha256_bytes(&coop_cwasm),
                parent_sha256: [0u8; 32],
                vcpu: vcpu_snap,
                pages,
            };
            let bytes = coop_snap.to_bytes(true).unwrap();
            drop(vcpu);
            drop(vm);
            drop(slot3);

            let decoded = snapshot::SnapshotLayer::from_bytes(&bytes).unwrap();
            let mat = snapshot::MaterializedSnapshot::from_layers(&decoded, &[]).unwrap();
            let mut resumed = snapshot::WarmVm::restore_from_layers(
                &kvm,
                &kernel_plain,
                &mat,
                &[],
                Some(&coop_cwasm),
                [7, 7, 7, 7],
                1,
            )
            .unwrap();
            let rep = resumed.resume_to_completion().unwrap();
            assert_eq!(rep.status, STATUS_OK, "coop resume console: {}", rep.console);
            // sum_{i=0..999} i = 499500
            assert_eq!(rep.result_i32(), 499_500);
            let _ = coop_req;
        }

        // --- Part B: Preemptive Mid-Loop L2 Suspend/Resume + Fork Entropy on ES2025+ JS ---
        // Runs a long deterministic JS loop (~15-30 ms), gets preemptively interrupted mid-loop
        // via `immediate_exit = 1` + `SIGUSR1`, serializes L2 delta to bytes, drops the VM,
        // restores TWO forked clones into fresh VmFds, and verifies BOTH finish the exact loop
        // checksum AND produce distinct `Math.random()` values via `resume_generation`!
        let unit_loop = compile_split_unit(
            fix,
            "l2_preempt_js",
            r#"
let acc = 0;
let obj = { v: 1 };
for (let i = 1; i <= 250000; i++) {
    acc = (acc + ((i * 7) ^ (acc >>> 3))) | 0;
    if ((i & 4095) === 0) {
        obj = { v: acc, step: i };
    }
}
const r1 = Math.random();
const r2 = Math.random();
console.log("preempt-done:" + acc + ":" + obj.step + ":" + r1 + ":" + r2);
"#,
        );

        let js_req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: 2 << 20,
            slot3_size_bytes: 16 << 20,
            ..Default::default()
        };

        let mut victim_vm = snapshot::WarmVm::restore_from_layers(
            &kvm,
            &fix.kernel,
            &fix.l0_template,
            &[],
            Some(&unit_loop),
            [0x1111, 0x2222, 0x3333, 0x4444],
            1,
        )
        .expect("restoring preemptive L2 victim from L0");

        let kicker_handle_slot = std::sync::Arc::new(std::sync::Mutex::new(None));
        let kicker_clone = kicker_handle_slot.clone();
        let outcome = victim_vm
            .run_until_suspend_or_done(Some(&js_req), fix.l0_sha256, |handle| {
                *kicker_clone.lock().unwrap() = Some(std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    handle.kick();
                }));
            })
            .expect("preemptive suspend");
        if let Some(t) = kicker_handle_slot.lock().unwrap().take() {
            let _ = t.join();
        }

        let (l2_layer, l2_dirty_pages) = match outcome {
            snapshot::SuspendOutcome::Suspended {
                layer,
                cooperative,
                dirty_pages,
                ..
            } => {
                assert!(!cooperative, "expected preemptive SIGUSR1 interrupt, got cooperative");
                (layer, dirty_pages)
            }
            snapshot::SuspendOutcome::Completed(r) => {
                panic!(
                    "expected preemptive mid-loop interrupt before completion, finished in {} us: {}",
                    r.kvm_run_micros, r.console
                );
            }
        };

        let l2_raw = l2_layer.to_bytes(false).expect("serializing raw L2");
        let l2_zstd = l2_layer.to_bytes(true).expect("serializing zstd L2");

        // Completely destroy original VmFd / VcpuFd / Slot 3!
        drop(victim_vm);

        // Deserialize L2 delta from bytes and fork TWO independent clones into fresh VmFds!
        let decoded_l2 =
            snapshot::SnapshotLayer::from_bytes(&l2_zstd).expect("deserializing L2 delta");

        let mut clone_a = snapshot::WarmVm::restore_from_layers(
            &kvm,
            &fix.kernel,
            &fix.l0_template,
            &[&decoded_l2],
            Some(&unit_loop),
            [0xaaaa_1111_2222_3333, 0x4444_5555_6666_7777, 0x8888_9999_aaaa_bbbb, 0xcccc_dddd_eeee_ffff],
            10,
        )
        .expect("restoring Clone A from [L0, L2]");
        let rep_a = clone_a.resume_to_completion().expect("resuming Clone A");

        let mut clone_b = snapshot::WarmVm::restore_from_layers(
            &kvm,
            &fix.kernel,
            &fix.l0_template,
            &[&decoded_l2],
            Some(&unit_loop),
            [0x9999_8888_7777_6666, 0x5555_4444_3333_2222, 0x1111_0000_ffff_eeee, 0xdddd_cccc_bbbb_aaaa],
            11,
        )
        .expect("restoring Clone B from [L0, L2]");
        let rep_b = clone_b.resume_to_completion().expect("resuming Clone B");

        eprintln!(
            "Layer 2 (L2) Preemptive Mid-Loop Suspend/Resume + Fork Entropy:\n  L2 delta pages={}, raw={} KiB, zstd={} KiB, saved RIP={:#x}\n  Clone A ({} us): {}\n  Clone B ({} us): {}",
            l2_dirty_pages,
            l2_raw.len() / 1024,
            l2_zstd.len() / 1024,
            decoded_l2.vcpu.regs.rip,
            rep_a.kvm_run_micros,
            rep_a.console.trim(),
            rep_b.kvm_run_micros,
            rep_b.console.trim(),
        );

        assert_eq!(rep_a.status, STATUS_OK, "Clone A: {}", rep_a.console);
        assert_eq!(rep_b.status, STATUS_OK, "Clone B: {}", rep_b.console);

        let parts_a: Vec<&str> = rep_a.console.trim().split(':').collect();
        let parts_b: Vec<&str> = rep_b.console.trim().split(':').collect();
        assert_eq!(parts_a.len(), 5, "unexpected Clone A output: {}", rep_a.console);
        assert_eq!(parts_b.len(), 5, "unexpected Clone B output: {}", rep_b.console);
        assert_eq!(parts_a[0], "preempt-done");
        assert_eq!(parts_b[0], "preempt-done");
        // Both resumed from the exact interrupted instruction and computed the exact same checksum!
        assert_eq!(parts_a[1], parts_b[1], "deterministic loop checksum diverged!");
        assert_eq!(parts_a[2], parts_b[2], "GC survivor step diverged!");
        // Both diverged Math.random() immediately after fork via `resume_generation`!
        let ra: f64 = parts_a[3].parse().unwrap();
        let rb: f64 = parts_b[3].parse().unwrap();
        assert!((0.0..1.0).contains(&ra) && (0.0..1.0).contains(&rb));
        assert_ne!(
            parts_a[3], parts_b[3],
            "forked clones produced identical Math.random() after resume!"
        );
    }

    #[test]
    fn kvm_high_density_cow_worker_pool_benchmark() {
        let kvm = std::sync::Arc::new(crate::ring_backend::open_kvm().expect("opening /dev/kvm"));
        let fix = shared_l0_fixture();

        let unit_app = compile_split_unit(
            fix,
            "density_app",
            r#"
const weights = new Map([["a", 3], ["b", 7], ["c", 11]]);
let hits = 0;
__es.module_host = (op, req) => {
    hits += 1;
    const w = weights.get(req) || 1;
    return req + ":" + (w * hits);
};
"#,
        );

        let req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: 2 << 20,
            slot3_size_bytes: 16 << 20,
            ..Default::default()
        };

        let mut builder = snapshot::WarmVm::restore_from_layers(
            &kvm,
            &fix.kernel,
            &fix.l0_template,
            &[],
            Some(&unit_app),
            [42, 43, 44, 45],
            1,
        )
        .expect("booting density app L1 builder");
        let (l1_layer, _) = builder
            .run_to_l1_checkpoint(&req, fix.l0_sha256, true)
            .expect("capturing density L1");
        drop(builder);

        let l1_template = std::sync::Arc::new(
            snapshot::MaterializedSnapshot::from_layers(&fix.l0_layer, &[&l1_layer])
                .expect("materializing density L0+L1 memfd"),
        );

        // Size VM pool safely inside process RLIMIT_NOFILE (each WarmVm holds 2 FDs: vm_fd + vcpu_fd).
        let mut rlim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        let nofile = if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut rlim) } == 0 {
            rlim.rlim_cur as usize
        } else {
            1024
        };
        let vm_count = ((nofile.saturating_sub(128)) / 2).clamp(64, 300);

        let smaps_before = read_smaps_rollup_kib();
        let t_spawn = Instant::now();
        let mut vms = Vec::with_capacity(vm_count);
        for i in 0..vm_count {
            let vm = snapshot::WarmVm::restore_from_layers(
                &kvm,
                &fix.kernel,
                &l1_template,
                &[],
                Some(&unit_app),
                [i as u64 + 1, 0x1234, 0x5678, 0x9abc],
                i as u64 + 10,
            )
            .expect("spawning CoW WarmVm");
            vms.push(vm);
        }
        let spawn_ms = t_spawn.elapsed().as_secs_f64() * 1000.0;
        let smaps_idle = read_smaps_rollup_kib();

        // Multiplex requests across all `vm_count` live VMs on a pinned 4-worker thread pool
        // (0 OS threads per idle VM!).
        let num_workers = 4usize.min(vm_count);
        let turns_per_vm = 4usize;
        let mut shards: Vec<Vec<snapshot::WarmVm>> = (0..num_workers).map(|_| Vec::new()).collect();
        for (idx, vm) in vms.into_iter().enumerate() {
            shards[idx % num_workers].push(vm);
        }

        let t_bench = Instant::now();
        let mut all_latencies_us: Vec<u64> = Vec::with_capacity(vm_count * turns_per_vm);
        let worker_results: Vec<Vec<u64>> = std::thread::scope(|s| {
            let mut handles = Vec::with_capacity(num_workers);
            for (worker_id, mut shard) in shards.into_iter().enumerate() {
                handles.push(s.spawn(move || {
                    // Pin worker thread to a dedicated CPU core (avoiding perf-gate cores 2, 3, 18, 19).
                    let core_id = [0usize, 1, 4, 5][worker_id % 4];
                    unsafe {
                        let mut set: libc::cpu_set_t = std::mem::zeroed();
                        libc::CPU_ZERO(&mut set);
                        libc::CPU_SET(core_id, &mut set);
                        libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set);
                    }
                    let mut lats = Vec::with_capacity(shard.len() * turns_per_vm);
                    for turn in 1..=turns_per_vm {
                        for vm in &mut shard {
                            let rep = vm.serve_request(b"b").expect("worker serve_request");
                            assert_eq!(rep.response, format!("b:{}", 7 * turn));
                            assert_eq!(rep.exits, 1);
                            lats.push(rep.kvm_run_micros);
                        }
                    }
                    // Keep VMs alive until parent samples post-active smaps!
                    (lats, shard)
                }));
            }
            let mut kept_shards = Vec::with_capacity(num_workers);
            let mut out = Vec::with_capacity(num_workers);
            for h in handles {
                let (lats, shard) = h.join().expect("worker join");
                out.push(lats);
                kept_shards.push(shard);
            }
            let smaps_active = read_smaps_rollup_kib();
            let bench_secs = t_bench.elapsed().as_secs_f64();
            let total_reqs = vm_count * turns_per_vm;
            let rps = (total_reqs as f64) / bench_secs;

            let (idle_rss_per_vm, idle_pss_per_vm) = match (smaps_before, smaps_idle) {
                (Some((r0, p0)), Some((r1, p1))) => (
                    r1.saturating_sub(r0) as f64 / vm_count as f64,
                    p1.saturating_sub(p0) as f64 / vm_count as f64,
                ),
                _ => (0.0, 0.0),
            };
            let (active_rss_per_vm, active_pss_per_vm) = match (smaps_before, smaps_active) {
                (Some((r0, p0)), Some((r2, p2))) => (
                    r2.saturating_sub(r0) as f64 / vm_count as f64,
                    p2.saturating_sub(p0) as f64 / vm_count as f64,
                ),
                _ => (0.0, 0.0),
            };
            eprintln!(
                "High-Density CoW Pool ({vm_count} live VMs on {num_workers} pinned workers, 0 idle threads/VM):\n  Spawn {vm_count} CoW VMs: {spawn_ms:.2} ms ({:.1} us/VM)\n  Host memory / VM (idle CoW):   RSS={idle_rss_per_vm:.1} KiB, PSS={idle_pss_per_vm:.1} KiB\n  Host memory / VM (post-4-req): RSS={active_rss_per_vm:.1} KiB, PSS={active_pss_per_vm:.1} KiB\n  Aggregate throughput: {total_reqs} reqs in {:.2} ms = {rps:.0} req/s",
                (spawn_ms * 1000.0) / vm_count as f64,
                bench_secs * 1000.0,
            );
            drop(kept_shards);
            out
        });

        for mut l in worker_results {
            all_latencies_us.append(&mut l);
        }
        all_latencies_us.sort_unstable();
        let p50 = all_latencies_us[all_latencies_us.len() / 2];
        let p99 = all_latencies_us[(all_latencies_us.len() * 99) / 100];
        eprintln!("  Request latency across {vm_count} live VMs: p50={p50} us, p99={p99} us");
        assert!(p50 < 200, "expected p50 request latency < 200 us, got {p50} us");
    }

    #[test]
    fn kvm_vm_shell_pool_parallel_spawn_and_sub50us_tenant_hotswap() {
        let ctx = pool::SharedKvmContext::new().expect("creating SharedKvmContext");
        let fix = shared_l0_fixture();

        let unit_alpha = compile_split_unit(
            fix,
            "pool_alpha",
            r#"
const weights = new Map([["x", 5], ["y", 9]]);
let hits = 0;
__es.module_host = (op, req) => {
    hits += 1;
    const w = weights.get(req) || 1;
    return "alpha:" + req + ":" + (w * hits) + ":" + Math.random().toFixed(6);
};
"#,
        );
        let unit_beta = compile_split_unit(
            fix,
            "pool_beta",
            r#"
const allow = new Set(["x", "z"]);
let seq = 0;
__es.module_host = (op, req) => {
    seq += 1;
    const ok = allow.has(req) ? 1 : 0;
    return "beta:" + req + ":" + (seq * 100 + ok) + ":" + Math.random().toFixed(6);
};
"#,
        );

        let req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: 2 << 20,
            slot3_size_bytes: 16 << 20,
            ..Default::default()
        };

        let build_tenant = |name: &str, unit: &[u8]| -> std::sync::Arc<pool::TenantApp> {
            let mut b = snapshot::WarmVm::restore_from_layers(
                ctx.kvm(),
                &fix.kernel,
                &fix.l0_template,
                &[],
                Some(unit),
                [7, 8, 9, 10],
                1,
            )
            .expect("booting tenant L1 builder");
            let (l1, _) = b
                .run_to_l1_checkpoint(&req, fix.l0_sha256, true)
                .expect("capturing tenant L1");
            drop(b);
            std::sync::Arc::new(
                pool::TenantApp::from_cwasm_and_l1(name, unit, &fix.l0_layer, l1)
                    .expect("building TenantApp"),
            )
        };

        let alpha = build_tenant("alpha", &unit_alpha);
        let beta = build_tenant("beta", &unit_beta);
        let tenants = [alpha.clone(), beta.clone()];

        // 1. Parallel pool spawn (128 VMs across 8 threads) with cached CpuId + shared Slot 1.
        let vm_count = 128usize;
        let (mut vms, spawn_dur) =
            pool::VmShellPool::spawn_parallel(&ctx, &fix.kernel, &tenants, vm_count, 8)
                .expect("parallel spawn");
        let amortized_us = spawn_dur.as_secs_f64() * 1e6 / (vm_count as f64);

        // Sanity-check both tenants on spawned shells.
        let r0 = vms[0].serve_request(b"x").expect("alpha req 1");
        assert!(r0.response.starts_with("alpha:x:5:"), "got {}", r0.response);
        let r0b = vms[0].serve_request(b"y").expect("alpha req 2");
        assert!(r0b.response.starts_with("alpha:y:18:"), "got {}", r0b.response);

        let r1 = vms[1].serve_request(b"x").expect("beta req 1");
        assert!(r1.response.starts_with("beta:x:101:"), "got {}", r1.response);

        // 2. Sub-50 us cross-tenant hot-swap (`MAP_FIXED` onto tenant L1 memfd) on live shell `vms[0]`.
        let mut swap_us = Vec::new();
        let mut swap_plus_req_us = Vec::new();
        let mut seen_rands = std::collections::HashSet::new();
        for iter in 0..24usize {
            let target = if iter % 2 == 0 { &beta } else { &alpha };
            let seed = [
                0x1000_0000 + iter as u64,
                0x2000_0000 ^ (iter as u64 * 17),
                0x3000_0000 + iter as u64 * 31,
                0x4000_0000 + iter as u64 * 73,
            ];
            let t_all = Instant::now();
            let stats = pool::VmShellPool::hot_swap(&mut vms[0], target, seed)
                .expect("cross-tenant hot_swap");
            assert!(!stats.same_tenant, "expected cross-tenant swap");
            let rep = vms[0].serve_request(b"x").expect("post-swap serve_request");
            let total_us = t_all.elapsed().as_micros() as u64;
            assert_eq!(rep.exits, 1);

            let expected_prefix = if iter % 2 == 0 {
                "beta:x:101:"
            } else {
                "alpha:x:5:"
            };
            assert!(
                rep.response.starts_with(expected_prefix),
                "iter {iter}: expected prefix {expected_prefix}, got {}",
                rep.response
            );
            let rand_part = rep.response.rsplit(':').next().unwrap().to_string();
            seen_rands.insert(rand_part);

            // Skip first 4 warmup swaps when evaluating steady-state hot-swap latency.
            if iter >= 4 {
                swap_us.push(stats.swap_micros);
                swap_plus_req_us.push(total_us);
            }
        }
        assert!(
            seen_rands.len() >= 20,
            "expected distinct Math.random() values across hot-swaps, got {} unique",
            seen_rands.len()
        );
        swap_us.sort_unstable();
        swap_plus_req_us.sort_unstable();
        let swap_p50 = swap_us[swap_us.len() / 2];
        let swap_p99 = swap_us[(swap_us.len() * 99) / 100];
        let total_p50 = swap_plus_req_us[swap_plus_req_us.len() / 2];

        // 3. Layered cross-tenant hot-swap sharing a SINGLE host-wide L0 memfd + sparse L1 scatter.
        let mut layered_us = Vec::new();
        for iter in 0..10usize {
            let target = if iter % 2 == 0 { &beta } else { &alpha };
            let seed = [900 + iter as u64, 901, 902, 903];
            let stats = pool::VmShellPool::hot_swap_layered(
                &mut vms[2],
                &fix.l0_template,
                target,
                seed,
            )
            .expect("layered hot_swap");
            let rep = vms[2].serve_request(b"x").expect("post-layered-swap req");
            let expected_prefix = if iter % 2 == 0 {
                "beta:x:101:"
            } else {
                "alpha:x:5:"
            };
            assert!(
                rep.response.starts_with(expected_prefix),
                "layered iter {iter}: expected {expected_prefix}, got {}",
                rep.response
            );
            if iter >= 2 {
                layered_us.push(stats.swap_micros);
            }
        }
        layered_us.sort_unstable();
        let layered_p50 = layered_us[layered_us.len() / 2];

        // 4. `reset_and_reclaim_idle` reverts Slot 3 back to clean L1 memfd + resets counter.
        let r_dirty = vms[1].serve_request(b"z").expect("beta req 2 before reclaim");
        assert!(
            r_dirty.response.starts_with("beta:z:201:"),
            "got {}",
            r_dirty.response
        );
        vms[1]
            .reset_and_reclaim_idle(&beta.l1_template, [0x77, 0x88, 0x99, 0xaa])
            .expect("reset_and_reclaim_idle");
        let r_after_reclaim = vms[1].serve_request(b"z").expect("beta req post-reclaim");
        assert!(
            r_after_reclaim.response.starts_with("beta:z:101:"),
            "expected seq reset to 1 after reclaim, got {}",
            r_after_reclaim.response
        );

        eprintln!(
            "VmShellPool + Tenant Hot-Swap:\n  Parallel spawn {vm_count} VMs (8 threads): {:.2} ms ({amortized_us:.1} us/VM)\n  Cross-tenant hot-swap (zero-mmap delta): p50={swap_p50} us, p99={swap_p99} us (swap+req p50={total_p50} us)\n  Cross-tenant hot-swap (L0+L1 zero-mmap delta, {} pages): p50={layered_p50} us",
            spawn_dur.as_secs_f64() * 1000.0,
            alpha.l1_layer.pages.len(),
        );

        assert!(
            amortized_us < 1000.0,
            "expected amortized parallel VM spawn < 1000 us/VM, got {amortized_us:.1} us/VM"
        );
        // ring-emu exits to the host for every ioctl and fault: it checks
        // behavior, not latency.
        if crate::ring_backend::selected_backend().unwrap() != UnikernelBackend::RingEmu {
            assert!(
                swap_p50 < 50,
                "expected cross-tenant hot-swap p50 < 50 us, got {swap_p50} us"
            );
        }
    }

    // -----------------------------------------------------------------------
    // Host 2 MiB hugepages: Slot 0 THP, stage-2 2 MiB leaves, CoW invariants
    // -----------------------------------------------------------------------

    fn stage2_probe_wat_cwasm() -> Vec<u8> {
        let wat = br#"
            (module
                (import "console" "print_f64" (func $print_f64 (param f64)))
                (memory (export "memory") 1)
                (func (export "compute") (param $a f64) (param $b f64) (result f64)
                    (local $ans f64)
                    (local.set $ans
                        (f64.add
                            (f64.mul (f64.ceil (local.get $a)) (f64.floor (local.get $b)))
                            (f64.sqrt (f64.const 144.0))))
                    (call $print_f64 (local.get $ans))
                    (local.get $ans)
                )
            )
        "#;
        precompile_for_unikernel(wat, 512 << 10).expect("precompiling stage-2 probe WAT")
    }

    #[test]
    fn kvm_stage2_hugepages_slot0_and_cow_pss_invariant() {
        let caps = HostHugepageCaps::get();
        eprintln!("Host hugepage capabilities: {}", caps.summary());
        let thp = caps.anon_thp_on_madvise();
        let exec_huge = caps.kvm_exec_hugepages_allowed();
        let kvm = crate::ring_backend::open_kvm().expect("opening /dev/kvm");
        let fix = shared_l0_fixture();
        let huge = HUGE_PAGE_SIZE as usize;

        // --- 1. Shared Slot 0 is 2 MiB-aligned and backed by THPs ----------------
        let slot0_kib = (fix.kernel.slot0.len() / 1024) as u64;
        assert_eq!(fix.kernel.slot0.as_ptr() as usize % huge, 0, "Slot 0 must be 2 MiB-aligned");
        assert_eq!(fix.kernel.slot0_hugepage_mode, HugepageMode::SharedSlot0Only);
        let s0 = fix.kernel.slot0_smaps().unwrap().expect("Slot 0 VMA in smaps");
        eprintln!(
            "Slot 0 ({slot0_kib} KiB): VMA {:#x}..{:#x} Size={} KiB Rss={} KiB AnonHugePages={} KiB THPeligible={:?} VmFlags=[{}]",
            s0.start, s0.end, s0.size_kib, s0.rss_kib, s0.anon_huge_pages_kib, s0.thp_eligible, s0.vm_flags
        );
        assert!(s0.has_vm_flag("hg"), "Slot 0 must carry MADV_HUGEPAGE: {s0:?}");
        // On the ring module Slot 0 is a shared memfd: its THPs are shmem
        // ones (`slot0_shared_memfd`; ring-emu keeps KVM's private mapping).
        let backend = crate::ring_backend::selected_backend().unwrap();
        if backend.is_ring() {
            if backend == UnikernelBackend::Ring {
                assert!(
                    s0.shmem_pmd_mapped_kib > 0,
                    "shared Slot 0 has no THP backing: {s0:?}"
                );
            } else if thp {
                assert!(
                    s0.anon_huge_pages_kib > 0,
                    "Slot 0 has no THP backing: {s0:?}"
                );
            }
            eprintln!("ring backend: no stage 2 to inspect, skipping the KVM stage-2 checks");
            return;
        }
        if thp {
            assert!(s0.anon_huge_pages_kib > 0, "Slot 0 has no THP backing: {s0:?}");
        }

        let elf_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/x86_64-unknown-none/test262/offscript-unikernel");
        let elf = std::fs::read(&elf_path).expect("reading unikernel ELF");
        let k2m = UnikernelImage::load_elf(&elf).unwrap();
        let k4k = UnikernelImage::load_elf(&elf)
            .unwrap()
            .with_slot0_hugepage_mode(HugepageMode::Disabled)
            .unwrap();
        assert_eq!(k4k.slot0_sha256, k2m.slot0_sha256);
        let s0_4k = k4k.slot0_smaps().unwrap().expect("4 KiB Slot 0 VMA");
        assert_eq!(s0_4k.anon_huge_pages_kib, 0, "Disabled Slot 0 must stay 4 KiB: {s0_4k:?}");
        assert!(s0_4k.has_vm_flag("nh"));

        // --- 2. KVM stage-2 leaf sizes (KVM_GET_STATS_FD pages_4k / pages_2m) -------
        let cwasm = stage2_probe_wat_cwasm();
        let run = |kernel: &UnikernelImage, mode: HugepageMode, cfg: Option<Slot3Backing>| {
            let req = RunRequest {
                export_name: "compute",
                call_kind: CALL_F64_PAIR_TO_F64,
                args_f64: [3.2, 7.9, 0.0, 0.0],
                slot3_size_bytes: 16 << 20,
                hugepage_mode: mode,
                collect_stage2_stats: true,
                ..Default::default()
            };
            let rep = match cfg {
                Some(c) => run_cwasm_once_inner(&kvm, kernel, &cwasm, &req, None, c),
                None => run_cwasm_once(&kvm, kernel, &cwasm, &req),
            }
            .expect("stage-2 probe run");
            assert_eq!(rep.status, STATUS_OK, "console: {}", rep.console);
            assert_eq!(rep.result_f64(), 40.0);
            (rep.stage2_pages.expect("KVM stats fd pages_{4k,2m}"), rep.dirty_slot3_pages)
        };
        let (st_off, _) = run(&k4k, HugepageMode::Disabled, None);
        let (st_s0, dirty_s0) = run(&k2m, HugepageMode::SharedSlot0Only, None);
        let (st_full, dirty_full) = run(&k2m, HugepageMode::FullCompute2M, None);
        // Ablation: same 2 MiB THP Slot 3, but with dirty logging left on.
        let (st_full_dirtylog, _) = run(
            &k2m,
            HugepageMode::SharedSlot0Only,
            Some(Slot3Backing {
                dirty_log: true,
                ..Slot3Backing::PRIVATE_2M
            }),
        );
        eprintln!(
            "Stage-2 leaves after one boot+call (4k / 2m):\n  Disabled              : {} / {}\n  SharedSlot0Only       : {} / {} (dirty={} pages)\n  FullCompute2M         : {} / {} (dirty log off: {} pages)\n  THP Slot 3 + dirty log: {} / {}",
            st_off.pages_4k, st_off.pages_2m,
            st_s0.pages_4k, st_s0.pages_2m, dirty_s0,
            st_full.pages_4k, st_full.pages_2m, dirty_full,
            st_full_dirtylog.pages_4k, st_full_dirtylog.pages_2m,
        );
        assert_eq!(dirty_full, 0, "FullCompute2M registers Slot 3 without dirty logging");
        assert!(dirty_s0 > 0);
        if caps.thp_enabled == hugepages::ThpEnabled::Madvise {
            assert_eq!(st_off.pages_2m, 0, "Disabled must not install 2 MiB stage-2 leaves");
        }
        if thp && exec_huge {
            assert!(st_s0.pages_2m >= 1, "Slot 0 code must be mapped by 2 MiB stage-2 leaves");
            assert!(st_s0.pages_4k < st_off.pages_4k, "2 MiB Slot 0 must replace 4 KiB leaves");
            assert!(
                st_full.pages_2m > st_s0.pages_2m,
                "FullCompute2M must add 2 MiB Slot 3 leaves ({st_full:?} vs {st_s0:?})"
            );
            assert_eq!(
                st_full_dirtylog.pages_2m, st_s0.pages_2m,
                "KVM_MEM_LOG_DIRTY_PAGES forces 4 KiB stage-2 leaves on Slot 3"
            );
        }

        // --- 3. Multi-tenant CoW Slot 3 keeps 4 KiB granularity ------------------
        let unit = compile_split_unit(
            fix,
            "hp_cow_unit",
            r#"
const weights = new Map([["a", 3], ["b", 7]]);
const warm = /(\w+)-(\d+)/.exec("warm-1");
let hits = 0;
__es.module_host = (op, req) => {
    hits += 1;
    const m = /(\w+)-(\d+)/.exec(req);
    const arr = [];
    for (let i = 0; i < 200; i++) arr.push({ i, sq: i * i });
    return "hp:" + m[1] + ":" + Number(m[2]) * weights.get("b") + ":" + arr[199].sq + ":" + hits + warm[1].length;
};
"#,
        );
        let expect = |hits: u32| format!("hp:hugepage:14336:39601:{hits}4");
        let req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: 2 << 20,
            slot3_size_bytes: 16 << 20,
            ..Default::default()
        };
        let mut builder = snapshot::WarmVm::restore_from_layers(
            &kvm, &fix.kernel, &fix.l0_template, &[], Some(&unit), [5, 6, 7, 8], 1,
        )
        .expect("booting hugepage tenant L1 builder");
        let (l1_layer, _) = builder
            .run_to_l1_checkpoint(&req, fix.l0_sha256, true)
            .expect("capturing hugepage tenant L1");
        drop(builder);
        let tenant = pool::TenantApp::from_cwasm_and_l1("hp", &unit, &fix.l0_layer, l1_layer)
            .expect("building hugepage TenantApp");
        let cpuid = crate::ring_backend::supported_cpuid(&kvm).unwrap();
        let restore = |mode: HugepageMode, seed: u64| {
            snapshot::WarmVm::restore_pooled_with_hugepages(
                &kvm,
                &cpuid,
                &fix.kernel,
                &tenant.l1_template,
                &[],
                Some(tenant.slot1_target()),
                [seed, 2, 3, 4],
                seed,
                mode,
            )
            .expect("restoring hugepage test VM")
        };

        let mut cow_vm = restore(HugepageMode::SharedSlot0Only, 1);
        let mut cow_peer = restore(HugepageMode::SharedSlot0Only, 2);
        let rep = cow_vm
            .serve_request_measuring_dirty(b"hugepage-2048")
            .expect("CoW VM request");
        assert_eq!(rep.response, expect(1));
        assert_eq!(rep.exits, 1);
        assert_eq!(cow_peer.serve_request(b"hugepage-2048").unwrap().response, expect(1));
        let cow = cow_vm.slot3_smaps().unwrap().expect("CoW Slot 3 VMA");
        let cow_st2 = cow_vm.stage2_page_stats().unwrap();
        eprintln!(
            "CoW Slot 3 after 1 JS request: Rss={} KiB Pss={} KiB Private_Dirty={} KiB Anonymous(CoW)={} KiB AnonHugePages={} KiB ShmemPmdMapped={} KiB, KVM dirty={} pages ({} KiB), stage-2 4k/2m={}/{}",
            cow.rss_kib, cow.pss_kib, cow.private_dirty_kib, cow.anonymous_kib,
            cow.anon_huge_pages_kib, cow.shmem_pmd_mapped_kib, rep.dirty_slot3_pages,
            rep.dirty_slot3_pages * 4, cow_st2.pages_4k, cow_st2.pages_2m,
        );
        assert_eq!(cow.size_kib, (cow_vm.slot3_len() / 1024) as u64, "Slot 3 VMA must be exact");
        assert_eq!(cow.anon_huge_pages_kib, 0, "CoW Slot 3 must never hold private THPs");
        assert!(
            cow.private_dirty_kib < 1200 && cow.anonymous_kib < 1200,
            "CoW Slot 3 owns {} KiB private / {} KiB CoW (> 1200 KiB means 2 MiB CoW copies)",
            cow.private_dirty_kib,
            cow.anonymous_kib
        );
        assert!(
            cow.anonymous_kib <= (rep.dirty_slot3_pages as u64) * 4 + 16,
            "CoW pages must track 4 KiB guest writes ({} KiB CoW vs {} dirty pages)",
            cow.anonymous_kib,
            rep.dirty_slot3_pages
        );

        // Deferred dirty log: stateful `serve_request` turns skip
        // `KVM_GET_DIRTY_LOG` (report 0 pages, no re-write-protect faults on
        // already-dirtied pages); KVM's bitmap accumulates until the reset.
        let turn1_us = rep.kvm_run_micros;
        let turn1_dirty = rep.dirty_slot3_pages;
        assert!(turn1_dirty > 0);
        let mut later_us = Vec::new();
        for turn in 2..=12u32 {
            let r = cow_vm.serve_request(b"hugepage-2048").expect("stateful turn");
            assert_eq!(r.response, expect(turn));
            assert_eq!(r.exits, 1);
            assert_eq!(r.dirty_slot3_pages, 0, "serve_request defers the dirty-log fetch");
            later_us.push(r.kvm_run_micros);
        }
        later_us.sort_unstable();
        let later_p50 = later_us[later_us.len() / 2];
        let reset_pages = cow_vm
            .reset_to_template(&tenant.l1_template, [4, 3, 2, 1])
            .expect("reset after deferred turns");
        eprintln!(
            "Deferred dirty log: turn 1 = {turn1_us} us ({turn1_dirty} pages, measured), turns 2..=12 p50 = {later_p50} us (0 fetches), reset restored {reset_pages} pages"
        );
        assert!(
            later_p50 < turn1_us,
            "turns 2+ ({later_p50} us) must be faster than turn 1 ({turn1_us} us)"
        );
        assert!(reset_pages >= turn1_dirty, "{reset_pages} < {turn1_dirty}");
        let clean = tenant.l1_template.clean_slice();
        let live = cow_vm.slot3_bytes();
        assert_eq!(live.len(), clean.len());
        let stale = (0..live.len() / PAGE_SIZE as usize)
            .filter(|&p| {
                let r = p * PAGE_SIZE as usize..(p + 1) * PAGE_SIZE as usize;
                live[r.clone()] != clean[r]
            })
            .count();
        assert_eq!(stale, 0, "reset must restore every page dirtied by deferred turns");
        let r = cow_vm
            .serve_request_measuring_dirty(b"hugepage-2048")
            .expect("post-reset request");
        assert_eq!(r.response, expect(1), "reset must roll back all 12 turns of state");
        assert!(r.dirty_slot3_pages > 0);
        assert_eq!(cow_vm.drain_dirty_slot3_pages().unwrap(), 0, "nothing ran since the drain");
        drop(cow_peer);

        // --- 4. FullCompute2M WarmVm: private THP Slot 3, reset, demotion -----------
        let mut full_vm = restore(HugepageMode::FullCompute2M, 3);
        assert_eq!(full_vm.hugepage_mode(), HugepageMode::FullCompute2M);
        let rep = full_vm
            .serve_request_measuring_dirty(b"hugepage-2048")
            .expect("FullCompute2M request");
        assert_eq!(rep.response, expect(1));
        assert_eq!(rep.dirty_slot3_pages, 0, "no dirty log in FullCompute2M");
        assert_eq!(full_vm.serve_request(b"hugepage-2048").unwrap().response, expect(2));
        let full = full_vm.slot3_smaps().unwrap().expect("THP Slot 3 VMA");
        let full_st2 = full_vm.stage2_page_stats().unwrap();
        eprintln!(
            "FullCompute2M Slot 3: VMA {} KiB Rss={} KiB AnonHugePages={} KiB Private_Dirty={} KiB, stage-2 4k/2m={}/{} (CoW VM: {}/{})",
            full.size_kib, full.rss_kib, full.anon_huge_pages_kib, full.private_dirty_kib,
            full_st2.pages_4k, full_st2.pages_2m, cow_st2.pages_4k, cow_st2.pages_2m,
        );
        assert!(full.has_vm_flag("hg"));
        if thp {
            assert!(full.anon_huge_pages_kib > 0, "FullCompute2M Slot 3 has no THP: {full:?}");
            assert!(full_st2.pages_2m > cow_st2.pages_2m, "{full_st2:?} vs {cow_st2:?}");
        }

        let reset_pages = full_vm
            .reset_to_template(&tenant.l1_template, [9, 9, 9, 9])
            .expect("FullCompute2M reset_to_template");
        assert_eq!(reset_pages, full_vm.slot3_len() / PAGE_SIZE as usize);
        assert_eq!(full_vm.serve_request(b"hugepage-2048").unwrap().response, expect(1));

        full_vm
            .reset_and_reclaim_idle(&tenant.l1_template, [7, 7, 7, 7])
            .expect("FullCompute2M reclaim");
        assert_eq!(full_vm.hugepage_mode(), HugepageMode::SharedSlot0Only);
        let demoted = full_vm.slot3_smaps().unwrap().expect("demoted Slot 3 VMA");
        assert_eq!(demoted.anon_huge_pages_kib, 0);
        assert_eq!(demoted.anonymous_kib, 0, "reclaim must drop all private pages");
        let rep = full_vm
            .serve_request_measuring_dirty(b"hugepage-2048")
            .expect("demoted VM request");
        assert_eq!(rep.response, expect(1));
        assert!(rep.dirty_slot3_pages > 0, "dirty logging must be back on");
        let demoted = full_vm.slot3_smaps().unwrap().expect("demoted Slot 3 VMA");
        assert!(demoted.anonymous_kib < 1200, "{demoted:?}");
    }

    #[test]
    fn kvm_spsc_ring_zero_vmexit_burst_fault_recovery_and_cross_tenant_hygiene() {
        let ctx = pool::SharedKvmContext::new().expect("creating SharedKvmContext");
        let fix = shared_l0_fixture();
        let unit_alpha = compile_split_unit(
            fix,
            "spsc_alpha",
            r#"
let hits = 0;
__es.module_host = (op, req) => {
    hits += 1;
    if (req === "boom") throw new Error("guest fault");
    if (req.startsWith("big:")) return "B".repeat(10000) + hits;
    return "alpha:" + req.length + ":" + hits;
};
"#,
        );
        let unit_beta = compile_split_unit(
            fix,
            "spsc_beta",
            r#"
let seen = 0;
__es.module_host = (op, req) => { seen += 1; return "beta:" + req + ":" + seen; };
"#,
        );
        let req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: 2 << 20,
            slot3_size_bytes: 16 << 20,
            ..Default::default()
        };
        let build_tenant = |name: &str, unit: &[u8]| -> std::sync::Arc<pool::TenantApp> {
            let mut b = snapshot::WarmVm::restore_from_layers(
                ctx.kvm(), &fix.kernel, &fix.l0_template, &[], Some(unit), [7, 8, 9, 10], 1,
            )
            .expect("booting tenant L1 builder");
            let (l1, _) = b.run_to_l1_checkpoint(&req, fix.l0_sha256, true).expect("capturing tenant L1");
            drop(b);
            std::sync::Arc::new(
                pool::TenantApp::from_cwasm_and_l1(name, unit, &fix.l0_layer, l1).expect("building TenantApp"),
            )
        };
        let alpha = build_tenant("spsc_alpha", &unit_alpha);
        let beta = build_tenant("spsc_beta", &unit_beta);
        let (mut vms, _) = pool::VmShellPool::spawn_parallel(&ctx, &fix.kernel, &[alpha.clone()], 1, 1)
            .expect("spawning SPSC shell");
        let mut vm = vms.pop().unwrap();

        let secret = vec![b'S'; 9000];
        let assert_clean = |vm: &snapshot::WarmVm, what: &str| {
            let (mailbox, request_id, ingress_len, flags, spin) = vm.spsc_debug_state();
            assert_eq!(
                (mailbox.resp_seq, mailbox.resp_len, mailbox.spin_hits, mailbox.parks),
                (0, 0, 0, 0),
                "{what}: SPSC mailbox not reset"
            );
            assert_eq!((request_id, ingress_len, spin), (0, 0, 0), "{what}: ring sequence not reset");
            assert_eq!(flags & FLAG_SPSC_RING, 0, "{what}: FLAG_SPSC_RING still armed");
            assert!(vm.ingress_window_is_zero(secret.len()), "{what}: stale Slot 2 ingress bytes");
        };
        let template = alpha.l1_template.clone();
        // One SPSC session: a 0-VMEXIT burst, a >4 KiB response, a guest fault, and recovery.
        let mut burst = |vm: &mut snapshot::WarmVm, tenant: &str| {
            let t = Instant::now();
            let (replies, stats) = vm
                .serve_spsc(
                    snapshot::spsc::SpscConfig::default(),
                    |ring| {
                        let mut out = Vec::new();
                        for _ in 0..400 {
                            out.push(ring.call(b"ping").expect("SPSC call").response);
                        }
                        out.push(ring.call(&secret).expect("SPSC secret").response);
                        if tenant == "alpha" {
                            out.push(ring.call(b"big:1").expect("SPSC big").response);
                            let fault = ring.call(b"boom");
                            assert!(fault.is_err(), "guest fault must fail its request");
                            out.push(ring.call(b"ping").expect("SPSC after fault").response);
                        }
                        out
                    },
                    |vm| vm.reset_to_template(&template, [1, 2, 3, 4]).map(|_| ()),
                )
                .expect("serve_spsc");
            let wall = t.elapsed();
            (replies, stats, wall)
        };

        let (replies, stats, wall) = burst(&mut vm, "alpha");
        assert_eq!(replies[0], "alpha:4:1");
        assert_eq!(replies[399], "alpha:4:400");
        assert_eq!(replies[400], "alpha:9000:401");
        assert_eq!(replies[401].len(), 10000 + 3);
        assert!(replies[401].starts_with("BBBB") && replies[401].ends_with("402"));
        // The fault reset the VM to its L1 template: `hits` restarts.
        assert_eq!(replies[402], "alpha:4:1");
        assert_eq!(stats.faults, 1);
        let fault_free_exits = stats.exits;
        eprintln!(
            "SPSC alpha: {} reqs in {:.2} ms, exits={} parks={} faults={} ({:.4} exits/req)",
            stats.requests,
            wall.as_secs_f64() * 1000.0,
            stats.exits,
            stats.parks,
            stats.faults,
            stats.exits as f64 / stats.requests as f64
        );
        assert!(fault_free_exits <= 8, "expected ~0 VMEXITs/request, got {fault_free_exits}");
        let (mailbox, request_id, ..) = vm.spsc_debug_state();
        assert_eq!((request_id, mailbox.resp_seq, mailbox.parks), (1, 1, 1));
        let classic = vm.serve_request(b"after").expect("classic after SPSC");
        assert_eq!((classic.response.as_str(), classic.exits), ("alpha:5:2", 1));

        // 1. Cross-tenant hot-swap must not leak tenant A's ring/ingress state.
        burst(&mut vm, "alpha");
        pool::VmShellPool::hot_swap(&mut vm, &beta, [5, 6, 7, 8]).expect("hot_swap to beta");
        assert_clean(&vm, "hot_swap_fixed");
        assert_eq!(vm.serve_request(b"x").unwrap().response, "beta:x:1");

        // 2. Layered hot-swap back to alpha.
        burst(&mut vm, "beta");
        pool::VmShellPool::hot_swap_layered(&mut vm, &fix.l0_template, &alpha, [9, 9, 9, 9])
            .expect("layered hot_swap to alpha");
        assert_clean(&vm, "hot_swap_layered_on_l0");
        assert_eq!(vm.serve_request(b"x").unwrap().response, "alpha:1:1");

        // 3. Stateless delta reset.
        burst(&mut vm, "alpha");
        vm.reset_to_template(&alpha.l1_template, [3, 3, 3, 3]).expect("reset_to_template");
        assert_clean(&vm, "reset_to_template");
        assert_eq!(vm.serve_request(b"yy").unwrap().response, "alpha:2:1");

        // 4. Idle reclaim.
        burst(&mut vm, "alpha");
        vm.reset_and_reclaim_idle(&alpha.l1_template, [4, 4, 4, 4]).expect("reset_and_reclaim_idle");
        assert_clean(&vm, "reset_and_reclaim_idle");
        assert_eq!(vm.serve_request(b"zzz").unwrap().response, "alpha:3:1");
        vm.shutdown().expect("clean shutdown");
    }

    #[test]
    fn kvm_hot_swap_layered_on_l0_isolation_and_zero_slot0_refaults() {
        let fix = shared_l0_fixture();
        let ctx = pool::SharedKvmContext::new().expect("SharedKvmContext");
        let unit_a = compile_split_unit(
            fix,
            "hotswap_a",
            r#"
let count = 0;
const bag = [];
__es.module_host = (op, req) => {
    count += 1;
    let sum = 0;
    for (let i = 0; i < 64; i++) {
        const arr = new Uint8Array(4096);
        arr[0] = (count + i) & 0xff;
        bag.push(arr);
        sum += arr[0];
    }
    return "A:" + req + ":" + count + ":" + bag.length + ":" + sum;
};
"#,
        );
        let unit_b = compile_split_unit(
            fix,
            "hotswap_b",
            r#"
let seq = 10;
const log = [];
__es.module_host = (op, req) => {
    seq += 2;
    let acc = 0;
    for (let i = 0; i < 48; i++) {
        const s = "B-" + seq + "-" + i + "-" + "x".repeat(2048);
        log.push(s);
        acc += s.length;
    }
    return "B:" + req + ":" + seq + ":" + log.length + ":" + acc;
};
"#,
        );
        let unit_c = compile_split_unit(
            fix,
            "hotswap_c",
            r#"
let total = 100;
const cache = new Map();
__es.module_host = (op, req) => {
    total += 3;
    for (let i = 0; i < 64; i++) {
        const v = new Int32Array(1024);
        v[0] = total + i;
        cache.set(req + ":" + total + ":" + i, v);
    }
    return "C:" + req + ":" + total + ":" + cache.size;
};
"#,
        );

        let req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: 2 << 20,
            slot3_size_bytes: 16 << 20,
            ..Default::default()
        };
        let build_tenant = |name: &str, unit: &[u8]| -> std::sync::Arc<pool::TenantApp> {
            let mut b = snapshot::WarmVm::restore_from_layers(
                ctx.kvm(),
                &fix.kernel,
                &fix.l0_template,
                &[],
                Some(unit),
                [17, 18, 19, 20],
                1,
            )
            .expect("booting tenant L1 builder");
            let (l1, _) = b
                .run_to_l1_checkpoint(&req, fix.l0_sha256, true)
                .expect("capturing tenant L1");
            drop(b);
            std::sync::Arc::new(
                pool::TenantApp::from_cwasm_and_l1(name, unit, &fix.l0_layer, l1)
                    .expect("building TenantApp"),
            )
        };

        let tenant_a = build_tenant("hotswap_a", &unit_a);
        let tenant_b = build_tenant("hotswap_b", &unit_b);
        let tenant_c = build_tenant("hotswap_c", &unit_c);

        let expect_a = |turn: usize, payload: &str| {
            let sum: usize = (0..64).map(|i| (turn + i) & 0xff).sum();
            format!("A:{payload}:{turn}:{}:{sum}", turn * 64)
        };
        let expect_b = |turn: usize, payload: &str| {
            let seq = 10 + 2 * turn;
            let acc: usize = (0..48)
                .map(|i| format!("B-{seq}-{i}-").len() + 2048)
                .sum();
            format!("B:{payload}:{seq}:{}:{acc}", turn * 48)
        };
        let expect_c = |turn: usize, payload: &str| {
            let total = 100 + 3 * turn;
            format!("C:{payload}:{total}:{}", turn * 64)
        };

        let (mut vms, _) =
            pool::VmShellPool::spawn_parallel(&ctx, &fix.kernel, &[tenant_a.clone()], 1, 1)
                .expect("spawning shell");
        let mut vm = vms.pop().unwrap();

        // Warm Tenant A with 2 state-mutating + GC-allocating turns.
        assert_eq!(vm.serve_request(b"init1").unwrap().response, expect_a(1, "init1"));
        assert_eq!(vm.serve_request(b"init2").unwrap().response, expect_a(2, "init2"));

        // Cycle A -> B -> C -> A -> B -> C -> A -> B:
        // first 3 swaps warm every tenant's L1 pages and resolve any one-shot probe;
        // subsequent steady-state swaps verify zero state bleed AND zero Slot 0 2 MiB refaults.
        let tenants = [&tenant_a, &tenant_b, &tenant_c];
        let sequence = [1usize, 2, 0, 1, 2, 0, 1];
        for (step, &tidx) in sequence.iter().enumerate() {
            let before_counts = vm.ring_hw_pf_counts();
            let stats = pool::VmShellPool::hot_swap_layered(
                &mut vm,
                &fix.l0_template,
                tenants[tidx],
                [0x100 + step as u64, 0x200, 0x300, 0x400],
            )
            .expect("hot_swap_layered_on_l0");
            let payload1 = format!("s{step}t1");
            let payload2 = format!("s{step}t2");
            let r1 = vm.serve_request(payload1.as_bytes()).expect("turn 1 after swap");
            let r2 = vm.serve_request(payload2.as_bytes()).expect("turn 2 after swap");
            let (exp1, exp2) = match tidx {
                0 => (expect_a(1, &payload1), expect_a(2, &payload2)),
                1 => (expect_b(1, &payload1), expect_b(2, &payload2)),
                _ => (expect_c(1, &payload1), expect_c(2, &payload2)),
            };
            assert_eq!(r1.response, exp1, "step {step} tenant {tidx} turn 1 isolation");
            assert_eq!(r2.response, exp2, "step {step} tenant {tidx} turn 2 state");

            if let (Some((pf0, m2_0)), Some((pf1, m2_1))) = (before_counts, vm.ring_hw_pf_counts()) {
                let surgical = vm.ring_surgical_mode_b_inval();
                let d_pf = pf1.saturating_sub(pf0);
                let d_2m = m2_1.saturating_sub(m2_0);
                eprintln!(
                    "layered swap step={step} tenant={tidx} swap_us={} req1_us={} surgical={surgical:?} d_pf={d_pf} d_2m={d_2m}",
                    stats.swap_micros, r1.kvm_run_micros
                );
                // After all 3 tenants have warmed the shell (step >= 3) and
                // surgical Mode-B invalidation is active (ring-emu or v3 ring),
                // Slot 0's 2 MiB leaves must NOT refault across swaps!
                if step >= 3 && surgical == Some(true) {
                    assert_eq!(
                        d_2m, 0,
                        "steady-state layered swap step {step} refaulted {d_2m} Slot 0 2 MiB leaves (d_pf={d_pf})"
                    );
                }
            }
        }
        vm.shutdown().expect("clean shutdown");
    }
}
