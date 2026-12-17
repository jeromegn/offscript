//! 3-Layer Shippable CoW Snapshots (`L0 -> L1 -> L2`), Arbitrary Cooperative &
//! Preemptive VM Suspend/Resume, and Multi-Turn `WarmVm` Serving.
//!
//! - **Layer 0 (`L0`, Generic Base Runtime):** Built once per Offscript build
//!   with `Slot 0 = unikernel + runtime.cwasm [+ lazy engines]` and empty Slot 1.
//!   Pre-runs `func/fs_runtime_start` (`$install_globals` + JS preludes) and
//!   checkpoints at `HC_SNAPSHOT_L0_READY`. Materialized once into a sparse
//!   host `memfd` and mapped `MAP_PRIVATE` (CoW) across all tenants.
//! - **Layer 1 (`L1`, Per-App Post-`$init` Delta):** Booted on `L0` with a
//!   custom app's `unit.cwasm` in Slot 1, runs top-level `$init` up to
//!   `HC_READY_FOR_REQUEST`, and stores only the sparse 4 KiB Slot 3 pages
//!   dirtied *since `L0`* + vCPU state.
//! - **Layer 2 (`L2`, Cooperative or Preemptive Suspend Delta):** Captures
//!   lossless vCPU state (`REGS`, `SREGS`, `XSAVE`, `XCRS`, `MSRS`, `MP_STATE`,
//!   `VCPU_EVENTS`, virtual TSC) + sparse Slot 3 dirty pages at `HC_YIELD_ASYNC`
//!   or mid-execution via `kvm_run.immediate_exit = 1` + `SIGUSR1`.

use crate::nvme_backend::{PendingNvmeCompletion, PendingNvmeIo, PendingNvmeIoMeta};
use crate::nvme_emu::{NvmeDeviceSnapshot, NvmeDisk, NvmeEmulator};
use crate::hugepages::{
    self, HugepageMode, HugepagePolicy, Slot3Backing, Stage2PageStats, VmaSmaps,
};
use crate::ring_backend::{
    GuestVcpu, GuestVm, at_hypercall_boundary, kvm_regs_from_ring, ring_regs_from_kvm,
    synthesized_sregs,
};
use crate::{
    HostMapping, RunReport, RunRequest, UnikernelImage, fresh_rng_seed, populate_boot_tables,
    seed_or_fresh,
};
use anyhow::{Context, Result, bail, ensure};
use kvm_bindings::{
    KVM_MAX_CPUID_ENTRIES, KVM_MEM_LOG_DIRTY_PAGES, KVM_MEM_READONLY, Msrs, kvm_mp_state,
    kvm_msr_entry, kvm_regs, kvm_sregs, kvm_userspace_memory_region, kvm_vcpu_events, kvm_xcrs,
    kvm_xsave,
};
use kvm_ioctls::{Kvm, VcpuExit, VcpuFd, VmFd};
use offscript_unikernel_abi::*;
use sha2::{Digest, Sha256};
use std::os::fd::RawFd;
use std::ptr;
use std::sync::{Arc, Once};
use std::sync::atomic::{AtomicPtr, AtomicU8, AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Adaptive `0-VMEXIT` shared-memory SPSC request ring ([`WarmVm::serve_spsc`]).
pub mod spsc;

const SNAPSHOT_MAGIC: [u8; 8] = *b"OFFSSNP1";
const SNAPSHOT_VERSION: u32 = 1;
const SNAPSHOT_FLAG_ZSTD: u32 = 1 << 0;
/// The payload ends with an encoded [`NvmeDeviceSnapshot`] (`u32` length +
/// bytes) after the Slot 3 pages. Layers without NVMe never set it, so their
/// encoding is unchanged.
const SNAPSHOT_FLAG_HAS_NVME: u32 = 1 << 1;

const MSR_IA32_TSC: u32 = 0x0000_0010;
const MSR_FS_BASE: u32 = 0xc000_0100;
const MSR_GS_BASE: u32 = 0xc000_0101;
const MSR_KERNEL_GS_BASE: u32 = 0xc000_0102;

const CAPTURED_MSRS: [u32; 4] = [
    MSR_IA32_TSC,
    MSR_FS_BASE,
    MSR_GS_BASE,
    MSR_KERNEL_GS_BASE,
];

#[inline]
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().into()
}

#[repr(u32)]
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum SnapshotKind {
    L0Base = 0,
    L1AppDelta = 1,
    L2SuspendDelta = 2,
}

impl SnapshotKind {
    fn from_u32(v: u32) -> Result<Self> {
        match v {
            0 => Ok(Self::L0Base),
            1 => Ok(Self::L1AppDelta),
            2 => Ok(Self::L2SuspendDelta),
            other => bail!("unknown snapshot layer kind {other}"),
        }
    }
}

/// Zero-exit guest GC heap/nursery telemetry read from `OutputPage::spsc`.
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq)]
pub struct GcTelemetry {
    pub nursery_used: u32,
    pub nursery_capacity: u32,
    pub old_used: u32,
    pub capacity: u32,
    pub minor_collections: u32,
    pub full_collections: u32,
}

impl GcTelemetry {
    #[inline]
    pub fn total_collections(self) -> u32 {
        self.minor_collections.saturating_add(self.full_collections)
    }
}

/// Lossless architectural x86-64 KVM vCPU snapshot.
#[derive(Clone)]
pub struct VcpuSnapshot {
    pub regs: kvm_regs,
    pub sregs: kvm_sregs,
    pub xsave_region: [u32; 1024],
    pub xcrs: kvm_xcrs,
    pub mp_state: kvm_mp_state,
    pub vcpu_events: kvm_vcpu_events,
    pub msrs: Vec<(u32, u64)>,
    pub tsc_khz: u32,
    /// Emulated NVMe controller + disk checkpoint taken with this vCPU state
    /// (`SNAPSHOT_FLAG_HAS_NVME`). It lives here rather than on
    /// [`SnapshotLayer`] so `SnapshotLayer` struct literals stay source
    /// compatible, and so [`MaterializedSnapshot::top_vcpu`] carries it too.
    nvme: Option<Arc<NvmeDeviceSnapshot>>,
}

impl VcpuSnapshot {
    /// Capture vCPU state. If `advance_pio_out` is true and `regs.rip` still
    /// points at the 1-byte `out dx, eax` (`0xef`) instruction inside Slot 0
    /// (because KVM defers PIO completion until the next `KVM_RUN`), advance
    /// `regs.rip` by 1 so restoring into a fresh `VcpuFd` resumes cleanly at the
    /// instruction *after* the hypercall.
    pub fn capture_with_slot0(
        vcpu: &VcpuFd,
        slot0: Option<&[u8]>,
        advance_pio_out: bool,
    ) -> Result<Self> {
        let mut regs = vcpu.get_regs().context("get_regs")?;
        if advance_pio_out
            && let Some(s0) = slot0
            && regs.rip >= SLOT0_GPA
        {
            let off = (regs.rip - SLOT0_GPA) as usize;
            if s0.get(off) == Some(&0xef) {
                regs.rip += 1;
            }
        }
        let sregs = vcpu.get_sregs().context("get_sregs")?;
        let xsave = vcpu.get_xsave().context("get_xsave")?;
        let xcrs = vcpu.get_xcrs().context("get_xcrs")?;
        let mp_state = vcpu.get_mp_state().context("get_mp_state")?;
        let vcpu_events = vcpu.get_vcpu_events().context("get_vcpu_events")?;
        let tsc_khz = vcpu.get_tsc_khz().unwrap_or(4_500_000);

        let entries: Vec<kvm_msr_entry> = CAPTURED_MSRS
            .iter()
            .map(|&index| kvm_msr_entry {
                index,
                ..Default::default()
            })
            .collect();
        let mut msr_buf = Msrs::from_entries(&entries).context("allocating Msrs")?;
        let n = vcpu.get_msrs(&mut msr_buf).context("get_msrs")?;
        let msrs = msr_buf.as_slice()[..n]
            .iter()
            .map(|m| (m.index, m.data))
            .collect();

        Ok(Self {
            regs,
            sregs,
            xsave_region: xsave.region,
            xcrs,
            mp_state,
            vcpu_events,
            msrs,
            tsc_khz,
            nvme: None,
        })
    }

    /// NVMe checkpoint captured alongside this vCPU state, if any.
    pub fn nvme_snapshot(&self) -> Option<&NvmeDeviceSnapshot> {
        self.nvme.as_deref()
    }

    pub fn capture(vcpu: &VcpuFd) -> Result<Self> {
        Self::capture_with_slot0(vcpu, None, false)
    }

    /// [`Self::capture_with_slot0`] on either backend. A ring vCPU stops
    /// after its hypercall `syscall` (no port I/O left to complete); the
    /// module owns its FPU state and segment setup, so the capture records
    /// the Ring 0 boot segments and the reset FPU state, which is exact at a
    /// hypercall boundary (SysV leaves no XMM register live across a call)
    /// and is all a ring capture may be taken at.
    pub(crate) fn capture_guest(
        vcpu: &GuestVcpu,
        slot0: Option<&[u8]>,
        advance_pio_out: bool,
    ) -> Result<Self> {
        match vcpu {
            GuestVcpu::Kvm(v) => Self::capture_with_slot0(v, slot0, advance_pio_out),
            GuestVcpu::Ring(r) => {
                let regs = r.state().regs;
                if let Some(s0) = slot0 {
                    ensure!(
                        at_hypercall_boundary(s0, regs.rip),
                        "a ring vCPU can only be captured at a hypercall (rip={:#x})",
                        regs.rip
                    );
                }
                Ok(Self::from_ring(&regs, r.device().tsc_khz()))
            }
        }
    }

    fn from_ring(regs: &RingRegs, tsc_khz: u64) -> Self {
        // FXSAVE legacy area: FCW = 0x37f, MXCSR = 0x1f80; XSTATE_BV = 0
        // (every component in its init state).
        let mut xsave_region = [0u32; 1024];
        xsave_region[0] = 0x037f;
        xsave_region[6] = 0x1f80;
        let mut xcrs = kvm_xcrs::default();
        xcrs.nr_xcrs = 1;
        xcrs.xcrs[0].value = 0x7;
        // SAFETY: `rdtsc` is unprivileged; a KVM restore continues the TSC.
        let tsc = unsafe { core::arch::x86_64::_rdtsc() };
        Self {
            regs: kvm_regs_from_ring(regs),
            sregs: synthesized_sregs(regs.fs_base, regs.gs_base),
            xsave_region,
            xcrs,
            mp_state: kvm_mp_state::default(),
            vcpu_events: kvm_vcpu_events::default(),
            msrs: vec![
                (MSR_IA32_TSC, tsc),
                (MSR_FS_BASE, regs.fs_base),
                (MSR_GS_BASE, regs.gs_base),
                (MSR_KERNEL_GS_BASE, 0),
            ],
            tsc_khz: u32::try_from(tsc_khz).unwrap_or(u32::MAX),
            nvme: None,
        }
    }

    /// Load this state into `vcpu` ([`Self::apply_to_existing`] on KVM). The
    /// ring takes the GPRs, RIP, RFLAGS and FS/GS bases, and refuses a state
    /// that is not at a hypercall boundary (its live FPU/SSE registers
    /// cannot be restored through the module).
    pub(crate) fn apply_to_guest(&self, vcpu: &mut GuestVcpu, slot0: &[u8]) -> Result<()> {
        match vcpu {
            GuestVcpu::Kvm(v) => self.apply_to_existing(v),
            GuestVcpu::Ring(r) => {
                ensure!(
                    at_hypercall_boundary(slot0, self.regs.rip),
                    "snapshot rip {:#x} is not at a hypercall: the ring backend cannot \
                     restore its live FPU/SSE state",
                    self.regs.rip
                );
                r.state_mut().regs =
                    ring_regs_from_kvm(&self.regs, self.sregs.fs.base, self.sregs.gs.base);
                Ok(())
            }
        }
    }

    pub fn restore_into(&self, kvm: &Kvm, vm: &VmFd) -> Result<VcpuFd> {
        let cpuid = kvm
            .get_supported_cpuid(KVM_MAX_CPUID_ENTRIES)
            .context("get_supported_cpuid")?;
        self.restore_into_with_cpuid(vm, &cpuid)
    }

    pub fn restore_into_with_cpuid(
        &self,
        vm: &VmFd,
        cpuid: &kvm_bindings::CpuId,
    ) -> Result<VcpuFd> {
        let vcpu = vm.create_vcpu(0).context("create_vcpu(0)")?;
        vcpu.set_cpuid2(cpuid).context("set_cpuid2")?;
        self.apply_to_existing(&vcpu)?;
        Ok(vcpu)
    }

    pub fn apply_to_existing(&self, vcpu: &VcpuFd) -> Result<()> {
        vcpu.set_sregs(&self.sregs).context("set_sregs")?;
        let _ = vcpu.set_xcrs(&self.xcrs);
        let xsave = kvm_xsave {
            region: self.xsave_region,
            ..Default::default()
        };
        vcpu.set_xsave(&xsave).context("set_xsave")?;
        vcpu.set_regs(&self.regs).context("set_regs")?;
        if !self.msrs.is_empty() {
            if self.msrs.len() <= 8 {
                let mut stack_entries = [kvm_msr_entry::default(); 8];
                for (dst, &(index, data)) in stack_entries.iter_mut().zip(self.msrs.iter()) {
                    dst.index = index;
                    dst.data = data;
                }
                let msrs = Msrs::from_entries(&stack_entries[..self.msrs.len()])
                    .context("allocating Msrs")?;
                vcpu.set_msrs(&msrs).context("set_msrs")?;
            } else {
                let entries: Vec<kvm_msr_entry> = self
                    .msrs
                    .iter()
                    .map(|&(index, data)| kvm_msr_entry {
                        index,
                        data,
                        ..Default::default()
                    })
                    .collect();
                let msrs = Msrs::from_entries(&entries).context("allocating Msrs")?;
                vcpu.set_msrs(&msrs).context("set_msrs")?;
            }
        }
        vcpu.set_mp_state(self.mp_state).context("set_mp_state")?;
        vcpu.set_vcpu_events(&self.vcpu_events)
            .context("set_vcpu_events")?;
        Ok(())
    }

    fn encode(&self, out: &mut Vec<u8>) {
        push_pod(out, &self.regs);
        push_pod(out, &self.sregs);
        push_pod(out, &self.xsave_region);
        push_pod(out, &self.xcrs);
        push_pod(out, &self.mp_state);
        push_pod(out, &self.vcpu_events);
        out.extend_from_slice(&self.tsc_khz.to_le_bytes());
        out.extend_from_slice(&(self.msrs.len() as u32).to_le_bytes());
        for &(idx, val) in &self.msrs {
            out.extend_from_slice(&idx.to_le_bytes());
            out.extend_from_slice(&val.to_le_bytes());
        }
    }

    fn decode(cur: &mut &[u8]) -> Result<Self> {
        let regs: kvm_regs = read_pod(cur)?;
        let sregs: kvm_sregs = read_pod(cur)?;
        let xsave_region: [u32; 1024] = read_pod(cur)?;
        let xcrs: kvm_xcrs = read_pod(cur)?;
        let mp_state: kvm_mp_state = read_pod(cur)?;
        let vcpu_events: kvm_vcpu_events = read_pod(cur)?;
        let tsc_khz = read_u32(cur)?;
        let msr_count = read_u32(cur)? as usize;
        ensure!(msr_count <= 64, "excessive MSR count {msr_count}");
        let mut msrs = Vec::with_capacity(msr_count);
        for _ in 0..msr_count {
            let idx = read_u32(cur)?;
            let val = read_u64(cur)?;
            msrs.push((idx, val));
        }
        Ok(Self {
            regs,
            sregs,
            xsave_region,
            xcrs,
            mp_state,
            vcpu_events,
            msrs,
            tsc_khz,
            nvme: None,
        })
    }
}

/// One self-contained, shippable snapshot layer (`L0`, `L1`, or `L2`).
#[derive(Clone)]
pub struct SnapshotLayer {
    pub kind: SnapshotKind,
    pub slot3_len: u64,
    pub slot0_sha256: [u8; 32],
    pub slot1_sha256: [u8; 32],
    pub parent_sha256: [u8; 32],
    pub vcpu: VcpuSnapshot,
    /// Sparse 4 KiB Slot 3 pages: `(page_index, page_bytes)`.
    pub pages: Vec<(u32, [u8; 4096])>,
}

impl SnapshotLayer {
    pub fn to_bytes(&self, compress: bool) -> Result<Vec<u8>> {
        let mut raw = Vec::with_capacity(8192 + self.pages.len() * 4100);
        self.vcpu.encode(&mut raw);
        raw.extend_from_slice(&(self.pages.len() as u32).to_le_bytes());
        for (idx, page) in &self.pages {
            raw.extend_from_slice(&idx.to_le_bytes());
            raw.extend_from_slice(page);
        }
        let mut flags = 0u32;
        if let Some(nvme) = self.vcpu.nvme.as_deref() {
            let len = nvme.encoded_len();
            ensure!(len <= u32::MAX as usize, "NVMe snapshot too large");
            raw.reserve(4 + len);
            raw.extend_from_slice(&(len as u32).to_le_bytes());
            nvme.encode(&mut raw);
            flags |= SNAPSHOT_FLAG_HAS_NVME;
        }
        let payload_sha256 = sha256_bytes(&raw);
        let raw_len = raw.len();
        let body = if compress {
            flags |= SNAPSHOT_FLAG_ZSTD;
            zstd::bulk::compress(&raw, 3).context("zstd compress snapshot")?
        } else {
            raw
        };

        let mut out = Vec::with_capacity(172 + body.len());
        out.extend_from_slice(&SNAPSHOT_MAGIC);
        out.extend_from_slice(&SNAPSHOT_VERSION.to_le_bytes());
        out.extend_from_slice(&(self.kind as u32).to_le_bytes());
        out.extend_from_slice(&self.slot3_len.to_le_bytes());
        out.extend_from_slice(&self.slot0_sha256);
        out.extend_from_slice(&self.slot1_sha256);
        out.extend_from_slice(&self.parent_sha256);
        out.extend_from_slice(&payload_sha256);
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&(raw_len as u64).to_le_bytes());
        out.extend_from_slice(&(body.len() as u64).to_le_bytes());
        out.extend_from_slice(&body);
        Ok(out)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let mut cur = bytes;
        let magic = read_array::<8>(&mut cur)?;
        ensure!(magic == SNAPSHOT_MAGIC, "bad snapshot magic");
        let version = read_u32(&mut cur)?;
        ensure!(version == SNAPSHOT_VERSION, "unsupported snapshot version {version}");
        let kind = SnapshotKind::from_u32(read_u32(&mut cur)?)?;
        let slot3_len = read_u64(&mut cur)?;
        let slot0_sha256 = read_array::<32>(&mut cur)?;
        let slot1_sha256 = read_array::<32>(&mut cur)?;
        let parent_sha256 = read_array::<32>(&mut cur)?;
        let payload_sha256 = read_array::<32>(&mut cur)?;
        let flags = read_u32(&mut cur)?;
        let uncompressed_len = read_u64(&mut cur)? as usize;
        let compressed_len = read_u64(&mut cur)? as usize;
        ensure!(
            cur.len() == compressed_len,
            "snapshot truncated: expected {compressed_len} payload bytes, got {}",
            cur.len()
        );

        let raw = if (flags & SNAPSHOT_FLAG_ZSTD) != 0 {
            zstd::bulk::decompress(cur, uncompressed_len).context("zstd decompress snapshot")?
        } else {
            cur.to_vec()
        };
        ensure!(
            raw.len() == uncompressed_len,
            "snapshot uncompressed length mismatch"
        );
        ensure!(
            sha256_bytes(&raw) == payload_sha256,
            "snapshot payload SHA-256 mismatch"
        );

        let mut pcur = raw.as_slice();
        let mut vcpu = VcpuSnapshot::decode(&mut pcur)?;
        let page_count = read_u32(&mut pcur)? as usize;
        let max_pages = (slot3_len / PAGE_SIZE) as usize;
        ensure!(page_count <= max_pages, "page count {page_count} exceeds slot3");
        let mut pages = Vec::with_capacity(page_count);
        for _ in 0..page_count {
            let idx = read_u32(&mut pcur)?;
            ensure!((idx as usize) < max_pages, "page index {idx} out of range");
            let data = read_array::<4096>(&mut pcur)?;
            pages.push((idx, data));
        }
        if (flags & SNAPSHOT_FLAG_HAS_NVME) != 0 {
            let len = read_u32(&mut pcur)? as usize;
            ensure!(pcur.len() >= len, "snapshot NVMe section truncated");
            let (nvme, rest) = pcur.split_at(len);
            vcpu.nvme = Some(Arc::new(
                NvmeDeviceSnapshot::decode(nvme).context("decoding snapshot NVMe state")?,
            ));
            pcur = rest;
        }
        ensure!(pcur.is_empty(), "trailing bytes in snapshot payload");

        Ok(Self {
            kind,
            slot3_len,
            slot0_sha256,
            slot1_sha256,
            parent_sha256,
            vcpu,
            pages,
        })
    }
}

impl SnapshotLayer {
    /// Emulated NVMe controller + disk checkpoint carried by this layer
    /// (captured automatically when the `WarmVm` had NVMe attached).
    pub fn nvme_snapshot(&self) -> Option<&NvmeDeviceSnapshot> {
        self.vcpu.nvme_snapshot()
    }

    /// The storage backend's durable token at capture time (e.g. the
    /// `[u8; 8]` little-endian LSN): open or CoW-fork the backend there
    /// before [`WarmVm::attach_restored_nvme`].
    pub fn nvme_durable_token(&self) -> Option<&[u8]> {
        self.nvme_snapshot().map(NvmeDeviceSnapshot::durable_token)
    }

    /// Attach, replace or strip the layer's NVMe checkpoint.
    pub fn set_nvme_snapshot(&mut self, snap: Option<NvmeDeviceSnapshot>) {
        self.vcpu.nvme = snap.map(Arc::new);
    }
}

/// Fixed 2 MiB sparse `memfd` window for Slot 1 `unit.cwasm` images.
/// Because every split `--link runtime` tenant `.cwasm` fits comfortably inside
/// 2 MiB, pre-registering Slot 1 as a `2 MiB` read-only window lets cross-tenant
/// hot-swap replace Slot 1 in-place via `mmap(PROT_READ, MAP_PRIVATE | MAP_FIXED)`
/// with **zero `KVM_SET_USER_MEMORY_REGION` ioctls** (avoiding both
/// `synchronize_srcu_expedited` grace periods and `kvm_mmu_zap_all_fast`!).
pub const SLOT1_HOTSWAP_WINDOW: usize = HUGE_PAGE_SIZE as usize;

/// Sparse `memfd`-backed Slot 1 tenant image for O(1) cross-tenant hot-swap.
/// Mapped `KVM_MEM_READONLY` to the guest (enforced by hardware NPT) while
/// `MAP_PRIVATE` `PROT_READ | PROT_WRITE` on the host so zero-`mmap` delta
/// hot-swap can overwrite only `cwasm_bytes` (~32 KiB) in-place with zero
/// `KVM_SET_USER_MEMORY_REGION` ioctls and zero NPT invalidation.
pub struct MaterializedSlot1 {
    memfd: RawFd,
    pub window_len: usize,
    pub cwasm_len: usize,
    pub sha256: [u8; 32],
    pub cwasm_bytes: Vec<u8>,
}

unsafe impl Send for MaterializedSlot1 {}
unsafe impl Sync for MaterializedSlot1 {}

impl MaterializedSlot1 {
    pub fn from_bytes(cwasm_bytes: &[u8]) -> Result<Self> {
        ensure!(!cwasm_bytes.is_empty(), "MaterializedSlot1 cwasm_bytes is empty");
        ensure!(
            cwasm_bytes.len() <= SLOT1_HOTSWAP_WINDOW,
            "cwasm ({} B) exceeds SLOT1_HOTSWAP_WINDOW ({SLOT1_HOTSWAP_WINDOW} B)",
            cwasm_bytes.len()
        );
        let name = c"offscript-slot1";
        let fd = unsafe {
            libc::syscall(libc::SYS_memfd_create, name.as_ptr(), libc::MFD_CLOEXEC) as RawFd
        };
        if fd < 0 {
            bail!("memfd_create(slot1) failed: {}", std::io::Error::last_os_error());
        }
        if unsafe { libc::ftruncate(fd, SLOT1_HOTSWAP_WINDOW as libc::off_t) } != 0 {
            let err = std::io::Error::last_os_error();
            unsafe { libc::close(fd) };
            bail!("ftruncate(slot1 memfd) failed: {err}");
        }
        let mut written_total = 0usize;
        while written_total < cwasm_bytes.len() {
            let n = unsafe {
                libc::pwrite(
                    fd,
                    cwasm_bytes[written_total..].as_ptr().cast(),
                    cwasm_bytes.len() - written_total,
                    written_total as libc::off_t,
                )
            };
            if n <= 0 {
                let err = std::io::Error::last_os_error();
                unsafe { libc::close(fd) };
                bail!("pwrite(slot1 memfd) failed: {err}");
            }
            written_total += n as usize;
        }
        Ok(Self {
            memfd: fd,
            window_len: SLOT1_HOTSWAP_WINDOW,
            cwasm_len: cwasm_bytes.len(),
            sha256: sha256_bytes(cwasm_bytes),
            cwasm_bytes: cwasm_bytes.to_vec(),
        })
    }

    /// Host protection and flags of a Slot 1 window mapping.
    ///
    /// KVM: `MAP_PRIVATE` and writable, so an in-place delta hot-swap can
    /// overwrite the `unit.cwasm` bytes. The ring (`shared == true`):
    /// `MAP_SHARED` and read-only. The ring module long-term pins the pages
    /// the guest reads, and Linux copies a page-cache page of a private
    /// mapping for every such pin, i.e. once per VM. A shared mapping pins
    /// the one page-cache copy that every VM of the tenant maps. The host
    /// never writes it: ring hot-swaps remap instead.
    fn window_prot_flags(shared: bool) -> (libc::c_int, libc::c_int) {
        if shared {
            (libc::PROT_READ, libc::MAP_SHARED)
        } else {
            (libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE)
        }
    }

    pub fn map_ro(&self, shared: bool) -> Result<HostMapping> {
        let (prot, flags) = Self::window_prot_flags(shared);
        let raw = unsafe { libc::mmap(ptr::null_mut(), self.window_len, prot, flags, self.memfd, 0) };
        if raw == libc::MAP_FAILED {
            bail!(
                "mmap(slot1 memfd, shared={shared}) failed: {}",
                std::io::Error::last_os_error()
            );
        }
        Ok(unsafe { HostMapping::from_raw_parts(raw.cast(), self.window_len) })
    }

    pub fn remap_ro_fixed(&self, target_ptr: *mut u8, target_len: usize, shared: bool) -> Result<()> {
        ensure!(
            target_len == self.window_len,
            "remap_ro_fixed window mismatch ({target_len} vs {})",
            self.window_len
        );
        let (prot, flags) = Self::window_prot_flags(shared);
        let raw = unsafe {
            libc::mmap(
                target_ptr.cast(),
                self.window_len,
                prot,
                flags | libc::MAP_FIXED,
                self.memfd,
                0,
            )
        };
        if raw == libc::MAP_FAILED {
            bail!(
                "mmap(MAP_FIXED, slot1 memfd, shared={shared}) failed: {}",
                std::io::Error::last_os_error()
            );
        }
        ensure!(
            raw == target_ptr.cast(),
            "slot1 MAP_FIXED returned unexpected address"
        );
        Ok(())
    }

    #[inline]
    pub fn memfd(&self) -> RawFd {
        self.memfd
    }
}

impl Drop for MaterializedSlot1 {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.memfd);
        }
    }
}

/// Host `memfd`-backed CoW template materialized once per `L0` (or `L0 + L1`)
/// snapshot and mapped `MAP_PRIVATE` across thousands of tenant microVMs.
pub struct MaterializedSnapshot {
    memfd: RawFd,
    /// `PROT_READ`, `MAP_SHARED` view of the template `memfd`, mapped once
    /// per template: the host's copy source for resets, and on the ring the
    /// template every VM restored from it attaches to Slot 3
    /// (`OFFSCRIPT_RING_SET_SLOT_TEMPLATE`), which keeps it mapped.
    clean_view: Arc<HostMapping>,
    pub slot3_len: usize,
    pub slot0_sha256: [u8; 32],
    pub slot1_sha256: [u8; 32],
    /// Deterministic fingerprint of the underlying `L0` base layer so two
    /// templates sharing the same `L0` can zero-`mmap` delta hot-swap in-place.
    pub base_l0_hash: [u8; 32],
    /// Bitset of Slot 3 4 KiB page indices modified by `deltas` on top of `L0`
    /// (all-zeros for a pure `L0` template).
    pub delta_page_bitmap: Vec<u64>,
    pub top_vcpu: VcpuSnapshot,
    pub base_page_count: usize,
    /// Bitset of Slot 3 4 KiB pages written into the `memfd` by any layer
    /// (everything else reads as zero). Lets `FullCompute2M` copy only data.
    populated_page_bitmap: Vec<u64>,
}

unsafe impl Send for MaterializedSnapshot {}
unsafe impl Sync for MaterializedSnapshot {}

impl MaterializedSnapshot {
    /// Materialize `base` (`L0`) plus optional ordered delta layers (`[L1]`, `[L1, L2]`)
    /// into a single sparse Linux `memfd` for O(1) `MAP_PRIVATE` CoW cloning.
    pub fn from_layers(base: &SnapshotLayer, deltas: &[&SnapshotLayer]) -> Result<Self> {
        ensure!(
            base.kind == SnapshotKind::L0Base,
            "MaterializedSnapshot base layer must be L0Base"
        );
        let slot3_len = base.slot3_len as usize;
        let bitmap_words = (slot3_len / PAGE_SIZE as usize).div_ceil(64);
        let mut delta_page_bitmap = vec![0u64; bitmap_words];

        // Fingerprint the `L0` base layer once so any two templates sharing `L0`
        // can prove untouched `L0` pages are bit-for-bit identical.
        let mut base_hasher = Sha256::new();
        base_hasher.update(base.slot0_sha256);
        base_hasher.update(base.slot3_len.to_le_bytes());
        base_hasher.update((base.pages.len() as u64).to_le_bytes());
        base_hasher.update(base.vcpu.regs.rip.to_le_bytes());
        for (idx, data) in &base.pages {
            base_hasher.update(idx.to_le_bytes());
            base_hasher.update(data);
        }
        let base_l0_hash: [u8; 32] = base_hasher.finalize().into();

        let name = c"offscript-snap";
        let fd = unsafe {
            libc::syscall(libc::SYS_memfd_create, name.as_ptr(), libc::MFD_CLOEXEC) as RawFd
        };
        if fd < 0 {
            bail!("memfd_create failed: {}", std::io::Error::last_os_error());
        }
        if unsafe { libc::ftruncate(fd, slot3_len as libc::off_t) } != 0 {
            let err = std::io::Error::last_os_error();
            unsafe { libc::close(fd) };
            bail!("ftruncate(memfd, {slot3_len}) failed: {err}");
        }

        // Map `clean_view` R/W `MAP_SHARED` up front, copy `base` and `deltas`
        // directly into it (eliminating ~788 `pwrite` syscalls AND keeping
        // populated pages mapped in the parent at `mapcount >= 1` so Linux
        // `smaps` never misattributes shared read-only template pages as
        // `Private_Dirty`), then lock it down to `PROT_READ`.
        let view = unsafe {
            libc::mmap(
                ptr::null_mut(),
                slot3_len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        if view == libc::MAP_FAILED {
            let err = std::io::Error::last_os_error();
            unsafe { libc::close(fd) };
            bail!("mmap(clean_view) failed: {err}");
        }
        // SAFETY: a fresh `slot3_len`-byte mapping, unmapped by `HostMapping`.
        let mut clean_view_map = unsafe { HostMapping::from_raw_parts(view.cast(), slot3_len) };

        let mut populated_page_bitmap = vec![0u64; bitmap_words];
        let copy_layer =
            |dst: &mut [u8], populated: &mut [u64], layer: &SnapshotLayer| -> Result<()> {
                ensure!(
                    layer.slot3_len as usize == slot3_len,
                    "layer slot3_len mismatch"
                );
                ensure!(
                    layer.slot0_sha256 == base.slot0_sha256,
                    "layer slot0_sha256 mismatch"
                );
                for &(page_idx, ref data) in &layer.pages {
                    let idx = page_idx as usize;
                    let off = idx
                        .checked_mul(PAGE_SIZE as usize)
                        .context("layer page offset overflow")?;
                    let end = off
                        .checked_add(data.len())
                        .context("layer page end overflow")?;
                    ensure!(
                        end <= slot3_len,
                        "layer page {page_idx} out of bounds for slot3_len {slot3_len}"
                    );
                    dst[off..end].copy_from_slice(data);
                    if let Some(w) = populated.get_mut(idx / 64) {
                        *w |= 1u64 << (idx % 64);
                    }
                }
                Ok(())
            };

        if let Err(e) = copy_layer(clean_view_map.as_mut_slice(), &mut populated_page_bitmap, base)
        {
            drop(clean_view_map);
            unsafe { libc::close(fd) };
            return Err(e);
        }
        let mut top_vcpu = base.vcpu.clone();
        let mut slot1_sha256 = base.slot1_sha256;
        for delta in deltas {
            if let Err(e) =
                copy_layer(clean_view_map.as_mut_slice(), &mut populated_page_bitmap, delta)
            {
                drop(clean_view_map);
                unsafe { libc::close(fd) };
                return Err(e);
            }
            for &(page_idx, _) in &delta.pages {
                let idx = page_idx as usize;
                if let Some(w) = delta_page_bitmap.get_mut(idx / 64) {
                    *w |= 1u64 << (idx % 64);
                }
            }
            top_vcpu = delta.vcpu.clone();
            if delta.slot1_sha256 != [0u8; 32] {
                slot1_sha256 = delta.slot1_sha256;
            }
        }

        if unsafe { libc::mprotect(clean_view_map.as_mut_ptr().cast(), slot3_len, libc::PROT_READ) }
            != 0
        {
            let err = std::io::Error::last_os_error();
            drop(clean_view_map);
            unsafe { libc::close(fd) };
            bail!("mprotect(clean_view, PROT_READ) failed: {err}");
        }
        let clean_view = Arc::new(clean_view_map);

        Ok(Self {
            memfd: fd,
            clean_view,
            slot3_len,
            slot0_sha256: base.slot0_sha256,
            slot1_sha256,
            base_l0_hash,
            delta_page_bitmap,
            top_vcpu,
            base_page_count: base.pages.len(),
            populated_page_bitmap,
        })
    }

    /// Map a private Copy-on-Write Slot 3 slice backed by this template `memfd` (~2–3 µs).
    ///
    /// Deliberately one `mmap` with no 2 MiB alignment and no `madvise`:
    /// - KVM registers Slot 3 with `KVM_MEM_LOG_DIRTY_PAGES`, which forces
    ///   4 KiB stage-2 leaves for the whole slot, so alignment cannot produce
    ///   2 MiB NPT entries here;
    /// - CoW faults in a file-backed `MAP_PRIVATE` VMA always allocate 4 KiB
    ///   anonymous pages (anonymous THP needs an anonymous VMA, and a write to
    ///   a PMD-mapped shmem THP splits the PMD first), so a 4 KiB guest write
    ///   never becomes a 2 MiB private copy and `MADV_NOHUGEPAGE` would only
    ///   add a syscall per spawn.
    pub fn map_cow_slot3(&self) -> Result<HostMapping> {
        let raw = unsafe {
            libc::mmap(
                ptr::null_mut(),
                self.slot3_len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE,
                self.memfd,
                0,
            )
        };
        if raw == libc::MAP_FAILED {
            bail!(
                "mmap(MAP_PRIVATE, memfd, {}) failed: {}",
                self.slot3_len,
                std::io::Error::last_os_error()
            );
        }
        Ok(unsafe { HostMapping::from_raw_parts(raw.cast(), self.slot3_len) })
    }

    /// Map a private Slot 3 copy of this template on 2 MiB-aligned,
    /// prefaulted, `MADV_HUGEPAGE` anonymous memory ([`HugepageMode::FullCompute2M`]).
    ///
    /// Costs the whole `slot3_len` in private RSS and roughly one `slot3_len`
    /// zero-fill per spawn, in exchange for 2 MiB stage-2 mappings on the heap
    /// (when the slot is registered without dirty logging).
    pub fn map_private_huge_slot3(&self) -> Result<HostMapping> {
        self.map_private_slot3(HugepagePolicy::Huge2M, true)
    }

    /// Map a private anonymous Slot 3 copy of this template with `policy`,
    /// optionally prefaulted with one `MADV_POPULATE_WRITE`.
    ///
    /// Copies only the populated template pages (`populated_page_bitmap`); the
    /// rest is the anonymous zero fill.
    pub fn map_private_slot3(&self, policy: HugepagePolicy, prefault: bool) -> Result<HostMapping> {
        let mut mapping = HostMapping::anonymous_with_policy(self.slot3_len, policy)?;
        if prefault {
            // One syscall faults every 2 MiB region (as a THP for `Huge2M`,
            // with direct compaction under `defrag=madvise`) before the copy.
            let _ = hugepages::madvise_populate_write(mapping.as_mut_ptr(), self.slot3_len);
        }
        let clean = self.clean_slice();
        let dst = mapping.as_mut_slice();
        let page = PAGE_SIZE as usize;
        let total_pages = self.slot3_len / page;
        let is_set = |idx: usize| (self.populated_page_bitmap[idx / 64] >> (idx % 64)) & 1 != 0;
        let mut idx = 0usize;
        while idx < total_pages {
            if idx.is_multiple_of(64) && self.populated_page_bitmap[idx / 64] == 0 {
                idx += 64;
                continue;
            }
            if !is_set(idx) {
                idx += 1;
                continue;
            }
            let run_start = idx;
            while idx < total_pages && is_set(idx) {
                idx += 1;
            }
            let (lo, hi) = (run_start * page, idx * page);
            dst[lo..hi].copy_from_slice(&clean[lo..hi]);
        }
        // Recover any region whose THP allocation fell back to 4 KiB pages.
        if policy == HugepagePolicy::Huge2M
            && hugepages::HostHugepageCaps::get().anon_thp_on_madvise()
        {
            hugepages::collapse_2m_regions(mapping.as_mut_ptr(), self.slot3_len, 2);
        }
        Ok(mapping)
    }

    /// Slot 3 host mapping for `mode`, with `extra_deltas` scattered on top.
    pub fn map_slot3_for_mode(
        &self,
        mode: HugepageMode,
        extra_deltas: &[&SnapshotLayer],
    ) -> Result<HostMapping> {
        self.map_slot3_with_backing(mode.warm_slot3_backing(), extra_deltas)
    }

    /// Slot 3 host mapping for an explicit [`Slot3Backing`] (the caller applies
    /// `dirty_log` when registering the memslot).
    pub fn map_slot3_with_backing(
        &self,
        backing: Slot3Backing,
        extra_deltas: &[&SnapshotLayer],
    ) -> Result<HostMapping> {
        if !backing.private {
            return if extra_deltas.is_empty() {
                self.map_cow_slot3()
            } else {
                self.map_cow_with_deltas(extra_deltas)
            };
        }
        let mut mapping = self.map_private_slot3(backing.policy, backing.prefault)?;
        self.scatter_deltas(mapping.as_mut_slice(), extra_deltas)?;
        Ok(mapping)
    }

    fn scatter_deltas(&self, dst: &mut [u8], extra_deltas: &[&SnapshotLayer]) -> Result<()> {
        for delta in extra_deltas {
            ensure!(
                delta.slot0_sha256 == self.slot0_sha256,
                "delta slot0_sha256 mismatch"
            );
            ensure!(
                delta.slot3_len as usize == self.slot3_len,
                "delta slot3_len mismatch"
            );
            for (page_idx, data) in &delta.pages {
                let off = (*page_idx as usize) * (PAGE_SIZE as usize);
                dst[off..off + PAGE_SIZE as usize].copy_from_slice(data);
            }
        }
        Ok(())
    }

    /// Map `MAP_PRIVATE` CoW over `self` and scatter sparse delta layers on top,
    /// preserving physical CoW sharing of all untouched `L0` pages across apps.
    pub fn map_cow_with_deltas(&self, extra_deltas: &[&SnapshotLayer]) -> Result<HostMapping> {
        let mut mapping = self.map_cow_slot3()?;
        self.scatter_deltas(mapping.as_mut_slice(), extra_deltas)?;
        Ok(mapping)
    }

    #[inline]
    pub fn memfd(&self) -> RawFd {
        self.memfd
    }

    /// Atomically replace an existing Slot 3 VMA at `target_ptr` in-place with
    /// a fresh `MAP_PRIVATE` CoW mapping of `self.memfd` (zero KVM Slot 3
    /// memslot ioctl; Linux `mmu_notifier` invalidates old NPT entries).
    pub fn remap_cow_fixed(&self, target_ptr: *mut u8, target_len: usize) -> Result<()> {
        ensure!(
            target_len == self.slot3_len,
            "remap_cow_fixed slot3_len mismatch ({target_len} vs {})",
            self.slot3_len
        );
        remap_memfd_cow_fixed(self.memfd, target_ptr, target_len)
    }

    #[inline]
    pub fn clean_slice(&self) -> &[u8] {
        self.clean_view.as_slice()
    }

    /// The shared read-only view of this template ([`Self::clean_slice`]).
    #[inline]
    pub(crate) fn template_view(&self) -> &Arc<HostMapping> {
        &self.clean_view
    }

    /// NVMe checkpoint of the top layer this template was materialized from.
    pub fn nvme_snapshot(&self) -> Option<&NvmeDeviceSnapshot> {
        self.top_vcpu.nvme_snapshot()
    }
}

/// `MADV_DONTNEED` all of `map` (a CoW `memfd` mapping reverts to the file).
fn madvise_dontneed(map: &HostMapping) -> Result<()> {
    // SAFETY: the whole live mapping.
    let ret = unsafe { libc::madvise(map.as_mut_ptr().cast(), map.len(), libc::MADV_DONTNEED) };
    if ret != 0 {
        bail!(
            "madvise(MADV_DONTNEED) failed: {}",
            std::io::Error::last_os_error()
        );
    }
    Ok(())
}

/// `mmap(MAP_PRIVATE | MAP_FIXED)` `memfd` over `target_ptr..+len` in place.
fn remap_memfd_cow_fixed(memfd: RawFd, target_ptr: *mut u8, len: usize) -> Result<()> {
    let raw = unsafe {
        libc::mmap(
            target_ptr.cast(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_FIXED,
            memfd,
            0,
        )
    };
    if raw == libc::MAP_FAILED {
        bail!(
            "mmap(MAP_PRIVATE | MAP_FIXED, memfd, {len}) failed: {}",
            std::io::Error::last_os_error()
        );
    }
    ensure!(
        raw == target_ptr.cast(),
        "MAP_FIXED returned unexpected address"
    );
    Ok(())
}

/// Replace an existing `SLOT1_HOTSWAP_WINDOW` mapping in place with a writable
/// `MAP_SHARED | MAP_ANONYMOUS` shmem mapping so subsequent ring hot-swaps can
/// overwrite `unit.cwasm` via `memcpy` while the ring module's read-only
/// `FOLL_LONGTERM` pins stay coherent with host writes (no `INVAL_RANGE`).
fn remap_shared_anon_fixed(target_ptr: *mut u8, len: usize) -> Result<()> {
    let raw = unsafe {
        libc::mmap(
            target_ptr.cast(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED | libc::MAP_ANONYMOUS | libc::MAP_FIXED,
            -1,
            0,
        )
    };
    if raw == libc::MAP_FAILED {
        bail!(
            "mmap(MAP_SHARED | MAP_ANONYMOUS | MAP_FIXED, {len}) failed: {}",
            std::io::Error::last_os_error()
        );
    }
    ensure!(
        raw == target_ptr.cast(),
        "shared-anon MAP_FIXED returned unexpected address"
    );
    Ok(())
}

/// Upper bound of canonical user/tenant virtual addresses (`PML4[0..255]`).
const RING_USER_TOP: u64 = 1u64 << 47;
/// Lowest GVA of dynamic/lazy guest arenas (card table at `0x8000_0000`,
/// GC heap at `0x0100_0000_0000`, linear memory arenas above it).
const RING_LAZY_VMA_MIN: u64 = 0x8000_0000;

/// One 4-level guest page-table page inside Slot 3 and the GVA window it maps.
#[derive(Copy, Clone, Debug)]
struct GuestPtPage {
    page_idx: u32,
    /// `4` = PML4, `3` = PDPT, `2` = PD, `1` = PT.
    level: u8,
    gva_base: u64,
}

/// Stack-allocated accumulator for changed guest page-table GVA ranges during
/// an in-place ring swap or reset (zero heap allocations on the hot path).
#[derive(Default)]
struct PtInvalTracker {
    changed: bool,
    dir_changed: bool,
    full: bool,
    /// High-GVA ranges (`>= RING_LAZY_VMA_MIN`) invalidated via Mode-B
    /// `OFFSCRIPT_RING_INVAL_RANGE`.
    ranges: [(u64, u64); 8],
    len: usize,
    /// Contiguous Slot 1 range where `PTE_NX` narrowed (`0 -> 1`), flushed on
    /// guest resume via `RING_SYSCALL_INVLPG` so non-template Slot 1 never
    /// forces a Mode-B `INVAL_RANGE` fallback or `SET_GUEST_PML4`.
    slot1_narrow_lo: u64,
    slot1_narrow_hi: u64,
}

impl PtInvalTracker {
    fn record_changed_page(
        &mut self,
        page_idx: usize,
        old_page: &[u8],
        new_page: &[u8],
        pt_pages: &[GuestPtPage],
    ) {
        const PTE_P: u64 = 1 << 0;
        const PTE_RW: u64 = 1 << 1;
        const PTE_NX: u64 = 1 << 63;

        let mut matched = false;
        for pt in pt_pages {
            if pt.page_idx != page_idx as u32 {
                continue;
            }
            matched = true;
            if pt.level > 1 {
                self.dir_changed = true;
            }
            if self.full {
                self.changed = true;
                continue;
            }
            let is_slot1_pt = pt.level == 1
                && pt.gva_base >= SLOT1_GPA
                && pt.gva_base < SLOT1_GPA + SLOT1_MAX_LEN;
            if is_slot1_pt {
                let mut other_first = None;
                let mut other_last = 0usize;
                for (i, (a, b)) in old_page
                    .chunks_exact(8)
                    .zip(new_page.chunks_exact(8))
                    .enumerate()
                {
                    if a == b {
                        continue;
                    }
                    let old_e = u64::from_le_bytes(a.try_into().unwrap());
                    let new_e = u64::from_le_bytes(b.try_into().unwrap());
                    // Pure NX toggle on a present read-only Slot 1 page:
                    //  - NX 1->0 (widening): `#PF(INSTR)` updates the shadow leaf lazily.
                    //  - NX 0->1 (narrowing): zap via guest `RING_SYSCALL_INVLPG` on resume.
                    if (old_e & PTE_P) != 0
                        && (old_e & PTE_RW) == 0
                        && (old_e ^ new_e) == PTE_NX
                    {
                        if (new_e & PTE_NX) != 0 {
                            let lo = pt.gva_base + (i as u64) * PAGE_SIZE;
                            let hi = lo + PAGE_SIZE;
                            self.push_slot1_narrow(lo, hi);
                        }
                        continue;
                    }
                    if other_first.is_none() {
                        other_first = Some(i);
                    }
                    other_last = i;
                }
                if let Some(f) = other_first {
                    self.changed = true;
                    let lo = pt.gva_base + (f as u64) * PAGE_SIZE;
                    let hi = (pt.gva_base + (other_last as u64 + 1) * PAGE_SIZE).min(RING_USER_TOP);
                    self.push_range(lo, hi);
                }
                continue;
            }

            self.changed = true;
            let shift = 12 + 9 * (pt.level as u32 - 1);
            let entry_span = 1u64 << shift;
            let mut first = None;
            let mut last = 0usize;
            for (i, (a, b)) in old_page
                .chunks_exact(8)
                .zip(new_page.chunks_exact(8))
                .enumerate()
            {
                if a != b {
                    if first.is_none() {
                        first = Some(i);
                    }
                    last = i;
                }
            }
            if let Some(f) = first {
                let lo = pt
                    .gva_base
                    .saturating_add((f as u64).saturating_mul(entry_span));
                let hi = pt
                    .gva_base
                    .saturating_add((last as u64 + 1).saturating_mul(entry_span))
                    .min(RING_USER_TOP);
                self.push_range(lo, hi);
            }
        }
        if !matched {
            self.changed = true;
            self.full = true;
            self.dir_changed = true;
        }
    }

    fn push_slot1_narrow(&mut self, lo: u64, hi: u64) {
        self.changed = true;
        if self.slot1_narrow_hi == 0 {
            self.slot1_narrow_lo = lo;
            self.slot1_narrow_hi = hi;
        } else {
            let new_lo = self.slot1_narrow_lo.min(lo);
            let new_hi = self.slot1_narrow_hi.max(hi);
            // Keep guest `RING_SYSCALL_INVLPG` within the 512-page fast path.
            if new_hi - new_lo <= 512 * PAGE_SIZE {
                self.slot1_narrow_lo = new_lo;
                self.slot1_narrow_hi = new_hi;
            } else {
                self.push_range(new_lo, new_hi);
            }
        }
    }

    fn slot1_narrow_range(&self) -> Option<(u64, u32)> {
        if self.slot1_narrow_hi > self.slot1_narrow_lo {
            let pages = ((self.slot1_narrow_hi - self.slot1_narrow_lo) / PAGE_SIZE) as u32;
            Some((self.slot1_narrow_lo, pages))
        } else {
            None
        }
    }

    fn has_host_ranges(&self) -> bool {
        self.full || self.len > 0
    }

    fn push_range(&mut self, lo: u64, hi: u64) {
        if lo >= hi {
            return;
        }
        if lo == 0 && hi >= RING_USER_TOP {
            self.full = true;
            return;
        }
        for i in 0..self.len {
            let (a, b) = self.ranges[i];
            if lo <= b && hi >= a {
                self.ranges[i] = (a.min(lo), b.max(hi));
                if self.ranges[i].0 == 0 && self.ranges[i].1 >= RING_USER_TOP {
                    self.full = true;
                }
                return;
            }
        }
        if self.len < self.ranges.len() {
            self.ranges[self.len] = (lo, hi);
            self.len += 1;
        } else {
            self.full = true;
        }
    }

    /// True when every host-invalidated range lies above all registered guest
    /// slots (`>= RING_LAZY_VMA_MIN`, i.e. card table, GC heap, Wasm linear
    /// memory) so a surgical Mode-B `INVAL_RANGE` never overlaps a non-template
    /// slot (which falls back to full clear) or Slot 3's identity map (which
    /// would drop template `pstate`s).
    fn host_surgical_safe(&self) -> bool {
        if self.full {
            return false;
        }
        self.ranges[..self.len]
            .iter()
            .all(|&(lo, _hi)| lo >= RING_LAZY_VMA_MIN)
    }
}

/// Populate `bitmap` with every Slot 3 4 KiB page index reachable as a
/// 4-level guest page-table page (`PML4`, `PDPT`, `PD`, `PT`) starting from
/// `PML4_GPA` inside `slot3`, and record each table's `(page_idx, level,
/// gva_base)` in `pt_pages` for surgical GVA range invalidation.
fn collect_guest_pt_pages_into(
    slot3: &[u8],
    bitmap: &mut [u64],
    pt_pages: &mut Vec<GuestPtPage>,
) {
    const PTE_P: u64 = 1 << 0;
    const PTE_PS: u64 = 1 << 7;
    const ADDR_MASK: u64 = 0x000f_ffff_ffff_f000;

    bitmap.fill(0);
    pt_pages.clear();
    let slot3_len = slot3.len() as u64;
    let page_index_of = |gpa: u64| -> Option<usize> {
        let off = gpa.checked_sub(SLOT3_GPA)?;
        if off + PAGE_SIZE <= slot3_len && off.is_multiple_of(PAGE_SIZE) {
            Some((off / PAGE_SIZE) as usize)
        } else {
            None
        }
    };
    let mark = |bitmap: &mut [u64], idx: usize| -> bool {
        let w = &mut bitmap[idx / 64];
        let mask = 1u64 << (idx % 64);
        let already = (*w & mask) != 0;
        *w |= mask;
        !already
    };

    let Some(pml4_idx) = page_index_of(PML4_GPA) else {
        return;
    };
    mark(bitmap, pml4_idx);
    pt_pages.push(GuestPtPage {
        page_idx: pml4_idx as u32,
        level: 4,
        gva_base: 0,
    });

    let mut stack = [(0usize, 0u8, 0u64); 64];
    let mut sp = 0usize;
    stack[sp] = (pml4_idx, 4, 0);
    sp += 1;
    let mut overflow = Vec::new();
    while sp > 0 || !overflow.is_empty() {
        let (table_idx, level, gva_base) = if sp > 0 {
            sp -= 1;
            stack[sp]
        } else {
            overflow.pop().unwrap()
        };
        let shift = 12 + 9 * (level as u32 - 1);
        let max_entries = if level == 4 { 256 } else { 512 };
        let base = table_idx * PAGE_SIZE as usize;
        let table = &slot3[base..base + PAGE_SIZE as usize];
        for (i, entry_bytes) in table.chunks_exact(8).take(max_entries).enumerate() {
            let e = u64::from_le_bytes(entry_bytes.try_into().unwrap());
            if (e & PTE_P) == 0 {
                continue;
            }
            if level <= 3 && (e & PTE_PS) != 0 {
                continue;
            }
            let Some(child_idx) = page_index_of(e & ADDR_MASK) else {
                continue;
            };
            let child_gva = gva_base + ((i as u64) << shift);
            let child_level = level - 1;
            let fresh = mark(bitmap, child_idx);
            if pt_pages.len() < 1024 {
                pt_pages.push(GuestPtPage {
                    page_idx: child_idx as u32,
                    level: child_level,
                    gva_base: child_gva,
                });
            }
            if fresh && child_level > 1 {
                if sp < stack.len() {
                    stack[sp] = (child_idx, child_level, child_gva);
                    sp += 1;
                } else {
                    overflow.push((child_idx, child_level, child_gva));
                }
            }
        }
    }
}

impl Drop for MaterializedSnapshot {
    fn drop(&mut self) {
        // `clean_view` unmaps itself once no ring VM holds it.
        unsafe {
            libc::close(self.memfd);
        }
    }
}

// ---------------------------------------------------------------------------
// Async-Signal-Safe Preemptive `L2` Suspend (`SIGUSR1` + `immediate_exit = 1`)
// ---------------------------------------------------------------------------

const MAX_PREEMPT_SLOTS: usize = 64;

struct PreemptSlot {
    tid: AtomicU64,
    imm_ptr: AtomicPtr<u8>,
}

impl PreemptSlot {
    const fn new() -> Self {
        Self {
            tid: AtomicU64::new(0),
            imm_ptr: AtomicPtr::new(ptr::null_mut()),
        }
    }
}

static PREEMPT_SLOTS: [PreemptSlot; MAX_PREEMPT_SLOTS] =
    [const { PreemptSlot::new() }; MAX_PREEMPT_SLOTS];
static SIGUSR1_ONCE: Once = Once::new();

extern "C" fn sigusr1_preempt_handler(_sig: libc::c_int) {
    let me = unsafe { libc::pthread_self() as u64 };
    for slot in &PREEMPT_SLOTS {
        if slot.tid.load(Ordering::Acquire) == me {
            let p = slot.imm_ptr.load(Ordering::Acquire);
            if !p.is_null() {
                unsafe { ptr::write_volatile(p, 1u8) };
            }
            break;
        }
    }
}

fn ensure_sigusr1_handler() {
    SIGUSR1_ONCE.call_once(|| unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = sigusr1_preempt_handler as *const () as usize;
        // Critically omit SA_RESTART so ioctl(KVM_RUN) immediately returns EINTR.
        sa.sa_flags = 0;
        libc::sigemptyset(&mut sa.sa_mask);
        libc::sigaction(libc::SIGUSR1, &sa, ptr::null_mut());
    });
}

const PREEMPT_ARMED: u8 = 0;
const PREEMPT_KICKING: u8 = 1;
const PREEMPT_DISARMED: u8 = 2;

/// Thread-safe handle allowing an external thread (timer / orchestrator) to
/// preemptively interrupt a running vCPU mid-execution for lossless `L2` suspend.
/// Safe even if the target vCPU exits or unwinds before `kick()` runs.
#[derive(Clone)]
pub struct PreemptHandle {
    tid: libc::pthread_t,
    imm_ptr: usize,
    state: Arc<AtomicU8>,
}

unsafe impl Send for PreemptHandle {}
unsafe impl Sync for PreemptHandle {}

impl PreemptHandle {
    pub fn kick(&self) {
        if self
            .state
            .compare_exchange(
                PREEMPT_ARMED,
                PREEMPT_KICKING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            return;
        }
        if self.imm_ptr != 0 {
            unsafe { ptr::write_volatile(self.imm_ptr as *mut u8, 1u8) };
        }
        unsafe {
            libc::pthread_kill(self.tid, libc::SIGUSR1);
        }
        self.state.store(PREEMPT_ARMED, Ordering::Release);
    }
}

struct PreemptGuard {
    slot_idx: usize,
    state: Arc<AtomicU8>,
}

impl PreemptGuard {
    fn arm(imm_ptr: *mut u8) -> Result<(Self, PreemptHandle)> {
        ensure_sigusr1_handler();
        let tid = unsafe { libc::pthread_self() };
        let tid_u64 = tid as u64;
        let state = Arc::new(AtomicU8::new(PREEMPT_ARMED));
        for (i, slot) in PREEMPT_SLOTS.iter().enumerate() {
            if slot
                .tid
                .compare_exchange(0, tid_u64, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
            {
                slot.imm_ptr.store(imm_ptr, Ordering::Release);
                return Ok((
                    Self {
                        slot_idx: i,
                        state: state.clone(),
                    },
                    PreemptHandle {
                        tid,
                        imm_ptr: imm_ptr as usize,
                        state,
                    },
                ));
            }
        }
        bail!("no free PreemptSlot available")
    }
}

impl Drop for PreemptGuard {
    fn drop(&mut self) {
        // Transition ARMED -> DISARMED (waiting if an external thread is mid-kick)
        // so `kvm_run` can never be touched after `VcpuFd` exits or drops.
        while self
            .state
            .compare_exchange_weak(
                PREEMPT_ARMED,
                PREEMPT_DISARMED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            if self.state.load(Ordering::Acquire) == PREEMPT_DISARMED {
                break;
            }
            std::hint::spin_loop();
        }
        PREEMPT_SLOTS[self.slot_idx]
            .imm_ptr
            .store(ptr::null_mut(), Ordering::Release);
        PREEMPT_SLOTS[self.slot_idx].tid.store(0, Ordering::Release);
    }
}

// ---------------------------------------------------------------------------
// High-Level Snapshot Capture, Layered Restore, Suspend/Resume & Multi-Turn Serving
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub struct RequestReport {
    pub response: String,
    pub kvm_run_micros: u64,
    pub call_cycles: u64,
    pub dirty_slot3_pages: usize,
    pub exits: u32,
}

/// Host handler for guest outbound `fetch()` during a request turn
/// (`None` = network error).
pub type FetchHandlerFn<'a> = dyn FnMut(
        crate::host_capabilities::OutboundFetchRequest,
    ) -> Option<crate::host_capabilities::FetchResponseSpec>
    + 'a;

/// One piece of a request turn's response ([`WarmVm::serve_request_streaming`]).
/// Slices borrow guest memory and are valid only during the callback.
#[derive(Debug)]
pub enum HttpStreamEvent<'a> {
    /// Whole reply from the console: classic `STATUS\nname\tvalue\n\nbody`
    /// egress (or a raw handler's text), unchanged 1-`VMEXIT` path.
    Buffered(&'a [u8]),
    /// Status + `name\tvalue\n` header block, committed before the body.
    Head { status: u16, headers: &'a [u8] },
    /// Next body bytes, in order.
    Body(&'a [u8]),
    /// End of the body.
    Eof,
    /// The body failed after `Head` was committed (truncated response).
    Error,
}

/// Telemetry for one [`WarmVm::serve_request_streaming`] turn.
#[derive(Debug, Default, Clone)]
pub struct StreamTurnReport {
    pub kvm_run_micros: u64,
    pub call_cycles: u64,
    pub exits: u32,
    /// The reply came as `Head`/`Body`/`Eof` events (stream or `B` egress).
    pub streamed: bool,
    /// `HC_HTTP_STREAM_CHUNK` exits.
    pub stream_chunks: u32,
    /// Guest `fetch()` yields served during the turn.
    pub fetches: u32,
    pub body_bytes: u64,
    /// Guest physical-frame high watermark (monotonic over the VM's life).
    pub guest_heap_hwm_bytes: u64,
}

/// State carried across storage, network and response backpressure waits.
/// Only resume on the VM that started the turn.
#[derive(Default)]
pub struct HttpTurn {
    console: Vec<u8>,
    report: StreamTurnReport,
    slot4_len: usize,
    slot4_binary: bool,
}

pub enum HttpStep {
    Storage(PendingNvmeIo),
    Fetch(crate::host_capabilities::OutboundFetchRequest),
    Backpressure,
    Done,
}

impl HttpTurn {
    /// Take ownership of a flat console response once the turn is complete.
    /// Returns `None` when the turn streamed or wrote its reply into Slot 4
    /// (use [`Self::slot4_len`] / [`WarmVm::slot4_slice`] to read Slot 4 with
    /// zero intermediate copies).
    pub fn into_response(self) -> Option<Vec<u8>> {
        (!self.report.streamed && self.slot4_len == 0).then_some(self.console)
    }

    /// Byte length of the response placed in Slot 4 (`0` if console/streamed).
    #[inline]
    pub fn slot4_len(&self) -> usize {
        self.slot4_len
    }

    /// `true` when Slot 4 holds `FSB1` binary response frames (`HTTP_RESP_FLAG_BINARY_FRAME`).
    #[inline]
    pub fn slot4_binary(&self) -> bool {
        self.slot4_binary
    }

    /// Borrow a completed flat response slice (from Slot 4 if present, else `console`)
    /// without copying Slot 4 into a `Vec`.
    #[inline]
    pub fn response_slice<'a>(&'a self, vm: &'a WarmVm) -> Option<&'a [u8]> {
        if self.report.streamed {
            None
        } else if self.slot4_len > 0 {
            Some(vm.slot4_slice(self.slot4_len))
        } else {
            Some(&self.console)
        }
    }
}

/// Folds [`HttpStreamEvent`]s into classic egress text (`serve_request`).
#[derive(Default)]
pub struct CollectedResponse {
    bytes: Vec<u8>,
    errored: bool,
}

impl CollectedResponse {
    pub fn push(&mut self, ev: HttpStreamEvent<'_>) {
        match ev {
            HttpStreamEvent::Buffered(b) | HttpStreamEvent::Body(b) => self.bytes.extend_from_slice(b),
            HttpStreamEvent::Head { status, headers } => {
                self.bytes.extend_from_slice(status.to_string().as_bytes());
                self.bytes.push(b'\n');
                self.bytes.extend_from_slice(headers);
                self.bytes.push(b'\n');
            }
            HttpStreamEvent::Eof => {}
            HttpStreamEvent::Error => self.errored = true,
        }
    }

    /// Whether the guest reported a mid-body failure.
    pub fn errored(&self) -> bool {
        self.errored
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    pub fn into_string(self) -> String {
        match String::from_utf8(self.bytes) {
            Ok(s) => s,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        }
    }
}

/// Parse `B`-framed binary console egress ([`HTTP_EGRESS_PREFIX_BINARY`]):
/// `B` + `u32 head_len` + `STATUS\nname\tvalue\n...` + raw body. Strict (3-digit
/// status line) so a raw handler's text starting with `B` is never misread.
pub fn split_binary_egress(console: &[u8]) -> Option<(u16, &[u8], &[u8])> {
    let (&first, rest) = console.split_first()?;
    if first != HTTP_EGRESS_PREFIX_BINARY || rest.len() < 4 {
        return None;
    }
    let head_len = u32::from_le_bytes(rest[..4].try_into().ok()?) as usize;
    let rest = &rest[4..];
    let head = rest.get(..head_len)?;
    let body = &rest[head_len..];
    let nl = head.iter().position(|&b| b == b'\n')?;
    if nl != 3 || !head[..3].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let status = std::str::from_utf8(&head[..3]).ok()?.parse::<u16>().ok()?;
    Some((status, &head[nl + 1..], body))
}

fn read_stream_desc(slot3: &[u8], gpa: u32) -> Result<HttpStreamChunkDesc> {
    let bytes = slot3_range(slot3, u64::from(gpa), std::mem::size_of::<HttpStreamChunkDesc>() as u32)?;
    // SAFETY: plain-old-data `repr(C)` descriptor, bounds checked above.
    let desc = unsafe { ptr::read_unaligned(bytes.as_ptr() as *const HttpStreamChunkDesc) };
    ensure!(desc.magic == HTTP_STREAM_MAGIC, "bad HttpStreamChunkDesc magic {:#x}", desc.magic);
    Ok(desc)
}

/// Bounds-checked view of guest Slot 3 memory at `gpa .. gpa + len`.
fn slot3_range(slot3: &[u8], gpa: u64, len: u32) -> Result<&[u8]> {
    if len == 0 {
        return Ok(&[]);
    }
    let off = gpa
        .checked_sub(SLOT3_GPA)
        .context("HTTP stream range below Slot 3")? as usize;
    slot3
        .get(off..off.saturating_add(len as usize))
        .filter(|s| s.len() == len as usize)
        .context("HTTP stream range outside Slot 3")
}

pub enum SuspendOutcome {
    Suspended {
        layer: SnapshotLayer,
        cooperative: bool,
        dirty_pages: usize,
        console_so_far: String,
    },
    Completed(RunReport),
}

/// Slot 1 tenant image descriptor passed to `WarmVm::restore_pooled` and hot-swap.
pub enum Slot1Target<'a> {
    /// Fixed 2 MiB sparse `memfd` window enabling zero-`KVM_SET_USER_MEMORY_REGION`
    /// (`MAP_FIXED`) cross-tenant hot-swap without flushing Slot 0 NPT mappings.
    HotSwapWindow(&'a MaterializedSlot1),
    /// Arbitrary-size shared read-only mapping (`> 2 MiB` fallback).
    Shared {
        mapping: Arc<HostMapping>,
        cwasm_len: usize,
        sha256: [u8; 32],
    },
}

impl Slot1Target<'_> {
    #[inline]
    fn cwasm_len(&self) -> usize {
        match self {
            Self::HotSwapWindow(m) => m.cwasm_len,
            Self::Shared { cwasm_len, .. } => *cwasm_len,
        }
    }

    #[inline]
    fn sha256(&self) -> [u8; 32] {
        match self {
            Self::HotSwapWindow(m) => m.sha256,
            Self::Shared { sha256, .. } => *sha256,
        }
    }
}

enum Slot1Backing {
    HotSwapWindow(HostMapping),
    Shared(Arc<HostMapping>),
}

impl Slot1Backing {
    #[inline]
    fn as_ptr(&self) -> *const u8 {
        match self {
            Self::HotSwapWindow(m) => m.as_ptr(),
            Self::Shared(m) => m.as_ptr(),
        }
    }

    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::HotSwapWindow(m) => m.len(),
            Self::Shared(m) => m.len(),
        }
    }
}

/// Live or idle KVM microVM instance (consumes **0 OS threads** while idle).
pub struct WarmVm {
    vm: GuestVm,
    vcpu: GuestVcpu,
    slot1: Option<Slot1Backing>,
    slot1_written_len: usize,
    slot1_dirty_from_memfd: bool,
    slot2: HostMapping,
    last_ingress_len: usize,
    slot4: HostMapping,
    last_slot4_len: usize,
    slot4_touched: bool,
    slot3: HostMapping,
    slot3_memfd: RawFd,
    slot0_ptr: *const u8,
    slot0_len: usize,
    slot0_sha256: [u8; 32],
    slot1_sha256: [u8; 32],
    base_l0_hash: [u8; 32],
    slot3_len: usize,
    resume_generation: u64,
    request_seq: u32,
    dirty_log_dirty: bool,
    /// Bitset of Slot 3 4 KiB page indices currently differing from `L0` due to
    /// the active tenant's `L1` layer (enables zero-`mmap` cross-tenant delta hot-swap).
    diverged_from_l0_bitmap: Vec<u64>,
    /// Slot 3 pages dirtied since the last reset whose bits were already
    /// fetched (and so cleared) from KVM's bitmap. `serve_request` does not
    /// fetch; pages from those turns stay in KVM's bitmap (`dirty_log_dirty`)
    /// until `drain_dirty_log_into_pending` / `drain_dirty_slot3_pages`.
    pending_dirty_bitmap: Vec<u64>,
    base_host_cap_flags: u32,
    host_caps: crate::host_capabilities::HostCapabilityState,
    /// Slot 3 backing: `SharedSlot0Only`/`Disabled` = 4 KiB CoW `memfd` with
    /// dirty logging; `FullCompute2M` = private 2 MiB THP without dirty logging.
    hugepage_mode: HugepageMode,
    /// Slot 3 memslot has `KVM_MEM_LOG_DIRTY_PAGES`. When false, every reset
    /// conservatively treats all Slot 3 pages as dirty.
    slot3_dirty_log: bool,
    /// Slot 3 is a private anonymous copy (not a CoW `memfd` mapping).
    slot3_private: bool,
    /// Emulated PCIe NVMe controller (sets `FLAG_RING0_NVME` on every run).
    nvme: Option<Box<crate::nvme_emu::NvmeEmulator>>,
    /// Controller + disk state that `reset_to_template` rewinds `nvme` to
    /// (registered by `run_to_l1_checkpoint`, `attach_restored_nvme` or
    /// `set_nvme_template`; cleared whenever the emulator is replaced).
    nvme_template: Option<Arc<NvmeDeviceSnapshot>>,
    /// Slot 3 template attached to the ring module (after `vm` and `vcpu`, so
    /// the module lets go of it before the view can be unmapped).
    ring_template: RingTemplate,
    /// On the ring with a Slot 3 template attached: lazily allocated bitset of
    /// Slot 3 pages guaranteed to be private anonymous in the host mapping AND
    /// never backed by a read-only template-only `pstate` in the module
    /// (either already pinned as `ps->wpage` or absent from `t->pages` so
    /// first touch adopts them). Host writes to pages in this set are visible
    /// to the guest without `OFFSCRIPT_RING_INVAL_RANGE`.
    ring_private_pages: Vec<u64>,
    /// On the ring: lazily allocated bitset of Slot 3 pages currently used as
    /// guest page-table pages (walked from `PML4_GPA`).
    ring_guest_pt_bitmap: Vec<u64>,
    /// Guest page-table descriptors (`page_idx`, `level`, `gva_base`) matching
    /// `ring_guest_pt_bitmap` for surgical Mode-B GVA range invalidation.
    ring_guest_pt_pages: Vec<GuestPtPage>,
    /// Reusable scratch buffer for `OFFSCRIPT_RING_GET_DIRTY_LOG` (lazily
    /// allocated so idle VMs that never hot-swap pay 0 bytes).
    ring_dirty_scratch: Vec<u64>,
    /// One-shot `(hw_pf_resolved, hw_pf_2m_installed)` snapshot saved before a
    /// probe surgical Mode-B `INVAL_RANGE` to detect whether `/dev/offscript-ring`
    /// keeps Slot 0's 2 MiB leaves warm across Mode-B range invalidations.
    ring_surgical_probe: Option<(u64, u64)>,
    /// True once Slot 0 has at least one 2 MiB leaf installed on this ring VM
    /// and no full flush has dropped it since the last completed guest turn.
    ring_slot0_warm: bool,
}

/// Slot 3 template of a ring VM (`OFFSCRIPT_RING_SET_SLOT_TEMPLATE`).
enum RingTemplate {
    /// KVM, or a ring module without slot templates: resets drop the Slot 3
    /// CoW pages (`MADV_DONTNEED` or a remap) and `INVAL_RANGE` everything.
    Unavailable,
    /// None attached: Slot 3 holds pages no template has (e.g. a fresh boot).
    /// The next full reset onto a template attaches it.
    Detached,
    /// Attached to `view`, and every Slot 3 page not logged dirty in the
    /// module matches `view` (so `OFFSCRIPT_RING_RESET_DIRTY` restores Slot 3
    /// to exact `view` in place). The guest reads a page it has not written
    /// from the template, so the host writes only pages the guest wrote (the
    /// `OutputPage`) and invalidates before writing others.
    Armed(Arc<HostMapping>),
    /// Attached to an `L0`-sharing base template `view`, while Slot 3 also
    /// holds host-written delta pages (tracked by `diverged_from_l0_bitmap`
    /// and `ring_private_pages`). Untouched `L0` pages keep reading from
    /// `view` (0 private RSS), and `OFFSCRIPT_RING_GET_DIRTY_LOG(DIRTY_CLEAR)`
    /// tracks & write-protects dirty pages without zapping Slot 0 or clean
    /// `L0` leaves; resets/swaps restore delta/dirty pages in place instead
    /// of calling `OFFSCRIPT_RING_RESET_DIRTY`.
    ArmedDelta(Arc<HostMapping>),
}

impl RingTemplate {
    #[inline]
    fn is(&self, template: &MaterializedSnapshot) -> bool {
        matches!(self, Self::Armed(view) if Arc::ptr_eq(view, template.template_view()))
    }

    #[inline]
    fn has_kernel_template(&self) -> bool {
        matches!(self, Self::Armed(_) | Self::ArmedDelta(_))
    }

    #[inline]
    fn is_same_view(&self, template: &MaterializedSnapshot) -> bool {
        matches!(
            self,
            Self::Armed(view) | Self::ArmedDelta(view)
                if Arc::ptr_eq(view, template.template_view())
        )
    }

    #[inline]
    fn demote_to_delta(&mut self) {
        if let Self::Armed(view) = self {
            *self = Self::ArmedDelta(Arc::clone(view));
        }
    }
}

unsafe impl Send for WarmVm {}

impl WarmVm {
    pub(crate) fn slot2_mut(&mut self) -> &mut [u8] {
        self.slot2.as_mut_slice()
    }

    #[inline]
    pub(crate) fn record_host_resp_written(&mut self, written: usize) {
        self.host_caps.record_host_resp_written(written);
    }

    pub fn host_call_count(&self) -> u64 {
        self.host_caps.host_call_count
    }

    /// Attach (or replace) the emulated NVMe controller; later runs set
    /// `FLAG_RING0_NVME`. Returns the previous emulator.
    pub fn attach_nvme(
        &mut self,
        nvme: crate::nvme_emu::NvmeEmulator,
    ) -> Option<crate::nvme_emu::NvmeEmulator> {
        self.keep_nvme_dma_dirty();
        self.nvme_template = None;
        self.nvme.replace(Box::new(nvme)).map(|b| *b)
    }

    /// Restore the NVMe controller captured in the newest of `layers` that
    /// carries one (`L1`/`L2`, oldest first) onto `disk` — which the caller
    /// opened or CoW-forked at that layer's [`SnapshotLayer::nvme_durable_token`]
    /// — attach it and set `FLAG_RING0_NVME`. The newest `L1` checkpoint
    /// among `layers` becomes the [`Self::reset_to_template`] rewind target
    /// when `disk` supports rewinding. Returns `false` (and attaches a fresh
    /// controller on `disk`) when no layer carries NVMe state.
    pub fn attach_restored_nvme(&mut self, disk: NvmeDisk, layers: &[&SnapshotLayer]) -> Result<bool> {
        let state = layers.iter().rev().find_map(|l| l.vcpu.nvme.clone());
        let template = layers
            .iter()
            .rev()
            .filter(|l| l.kind == SnapshotKind::L1AppDelta)
            .find_map(|l| l.vcpu.nvme.clone());
        self.attach_restored_nvme_state(disk, state, template)
    }

    fn attach_restored_nvme_state(
        &mut self,
        disk: NvmeDisk,
        state: Option<Arc<NvmeDeviceSnapshot>>,
        template: Option<Arc<NvmeDeviceSnapshot>>,
    ) -> Result<bool> {
        let rewindable = disk.supports_rewind();
        let restored = state.is_some();
        let emu = match state.as_deref() {
            Some(snap) => NvmeEmulator::restore_from_snapshot(disk, snap)?,
            None => NvmeEmulator::new(disk),
        };
        self.attach_nvme(emu);
        self.nvme_template = template.filter(|_| rewindable);
        let ctrl = unsafe { &mut *(self.slot2.as_mut_ptr() as *mut ControlPage) };
        ctrl.flags |= FLAG_RING0_NVME;
        Ok(restored)
    }

    /// [`Self::restore_from_layers`] plus [`Self::attach_restored_nvme`]:
    /// the NVMe state comes from the newest of `extra_deltas` carrying one,
    /// else from `base_template`'s top layer, and `base_template`'s own NVMe
    /// checkpoint (if any) becomes the reset rewind target.
    #[allow(clippy::too_many_arguments)]
    pub fn restore_from_layers_with_nvme(
        kvm: &Kvm,
        kernel: &UnikernelImage,
        base_template: &MaterializedSnapshot,
        extra_deltas: &[&SnapshotLayer],
        cwasm_bytes: Option<&[u8]>,
        rng_seed: [u64; 4],
        resume_generation: u64,
        disk: NvmeDisk,
    ) -> Result<Self> {
        let mut vm = Self::restore_from_layers(
            kvm,
            kernel,
            base_template,
            extra_deltas,
            cwasm_bytes,
            rng_seed,
            resume_generation,
        )?;
        let base = base_template.top_vcpu.nvme.clone();
        let state = extra_deltas.iter().rev().find_map(|l| l.vcpu.nvme.clone()).or_else(|| base.clone());
        let template = base.or_else(|| {
            extra_deltas
                .iter()
                .rev()
                .filter(|l| l.kind == SnapshotKind::L1AppDelta)
                .find_map(|l| l.vcpu.nvme.clone())
        });
        vm.attach_restored_nvme_state(disk, state, template)?;
        Ok(vm)
    }

    /// The NVMe state [`Self::reset_to_template`] rewinds to.
    pub fn nvme_template(&self) -> Option<&NvmeDeviceSnapshot> {
        self.nvme_template.as_deref()
    }

    /// Register (or with `None`, clear) the NVMe state that
    /// [`Self::reset_to_template`] rewinds the controller and storage backend
    /// to. Clearing it keeps disk writes across resets.
    pub fn set_nvme_template(&mut self, template: Option<NvmeDeviceSnapshot>) {
        self.nvme_template = template.map(Arc::new);
    }

    /// Detach the NVMe controller after checking it is quiesced. Pages it
    /// wrote by DMA stay queued for the next reset.
    pub fn detach_nvme(&mut self) -> Result<Option<crate::nvme_emu::NvmeEmulator>> {
        if let Some(n) = &self.nvme {
            n.quiesce_check()?;
        }
        self.keep_nvme_dma_dirty();
        self.nvme_template = None;
        Ok(self.nvme.take().map(|b| *b))
    }

    fn keep_nvme_dma_dirty(&mut self) {
        if let Some(n) = self.nvme.as_deref_mut() {
            n.take_dma_dirty_into(&mut self.pending_dirty_bitmap);
        }
    }

    pub fn nvme(&self) -> Option<&crate::nvme_emu::NvmeEmulator> {
        self.nvme.as_deref()
    }

    pub fn nvme_mut(&mut self) -> Option<&mut crate::nvme_emu::NvmeEmulator> {
        self.nvme.as_deref_mut()
    }

    /// Disjoint mutable borrow of `WarmVm`'s execution components for
    /// non-blocking async schedulers (`crate::async_storage`).
    pub(crate) fn step_parts_mut(&mut self) -> WarmVmStepParts<'_> {
        WarmVmStepParts {
            control_flags: self.vm.control_flags(),
            vcpu: &mut self.vcpu,
            slot2: &mut self.slot2,
            slot3: &mut self.slot3,
            last_ingress_len: &mut self.last_ingress_len,
            request_seq: &mut self.request_seq,
            dirty_log_dirty: &mut self.dirty_log_dirty,
            host_caps: &mut self.host_caps,
            nvme: self.nvme.as_deref_mut(),
        }
    }

    /// Attach or replace the host-side [`crate::dynamic_host::DynamicCompilerBackend`]
    /// for Ring-0 `eval`, `new Function`, dynamic ES modules `import()`, `--lazy`,
    /// and Tier-0 -> Native Cranelift JIT tier-up.
    pub fn set_dynamic_backend(
        &mut self,
        backend: Option<Box<dyn crate::dynamic_host::DynamicCompilerBackend>>,
    ) {
        self.host_caps.set_dynamic_backend(backend);
    }

    /// Attach per-tenant WASI & `--node-compat` host configuration (args, env,
    /// cwd, sandboxed `--dir` preopens, stdin, script sources).
    pub fn set_wasi_config(&mut self, config: crate::wasi_host::WasiConfig) {
        self.host_caps.wasi.set_config(config);
        self.sync_control_wasi_cap();
    }

    #[inline]
    fn sync_control_wasi_cap(&mut self) {
        let ctrl = unsafe { &mut *(self.slot2.as_mut_ptr() as *mut ControlPage) };
        ctrl.host_cap_flags = if self.host_caps.wasi.has_host_data() {
            self.base_host_cap_flags
        } else {
            self.base_host_cap_flags & !HOST_CAP_WASI_FS
        };
    }

    /// Number of currently open host VFS descriptors held by this VM.
    pub fn wasi_open_fd_count(&self) -> usize {
        self.host_caps.wasi.open_fd_count()
    }
    /// Build a **Layer 0 (`L0`)** generic ES2025+ base snapshot from `kernel`
    /// (`Slot 0 = unikernel + runtime.cwasm [+ lazy engines]`, NO tenant Slot 1).
    pub fn capture_l0_base(
        kvm: &Kvm,
        kernel: &UnikernelImage,
        slot3_size_bytes: usize,
        gc_heap_initial_bytes: u64,
    ) -> Result<SnapshotLayer> {
        ensure!(
            kernel.runtime_cwasm.is_some(),
            "L0 capture requires Slot 0 runtime.cwasm"
        );
        let vm = GuestVm::create(kvm, "L0 capture")?;
        let mut slot2 = vm.slot2_mapping()?;
        let slot3_len = slot3_size_bytes
            .max(4 << 20)
            .next_multiple_of(HUGE_PAGE_SIZE as usize);
        let mut slot3 = HostMapping::anonymous(slot3_len, true)?;

        if !kernel.rw_init.is_empty() {
            let off = (KERNEL_RW_GPA - SLOT3_GPA) as usize;
            slot3.as_mut_slice()[off..off + kernel.rw_init.len()]
                .copy_from_slice(&kernel.rw_init);
        }
        // Pre-populate Slot 1 page tables (`0x2000_0000 .. 0x3000_0000`) inside L0
        // so ANY future tenant `unit.cwasm` (4 KiB..256 MiB) can map into Slot 1
        // on top of L0 with zero missing PTEs.
        populate_boot_tables(
            slot3.as_mut_slice(),
            kernel.slot0.len(),
            SLOT1_MAX_LEN as usize,
            slot2.len(),
            slot3_len,
        );

        let mut vcpu = GuestVcpu::boot(&vm, kvm, kernel)?;
        let tsc_khz = vcpu.tsc_khz();
        let wall_ns = now_wall_ns();
        {
            let ctrl = unsafe { &mut *(slot2.as_mut_ptr() as *mut ControlPage) };
            ctrl.magic = CONTROL_MAGIC;
            ctrl.cwasm_gpa = 0;
            ctrl.cwasm_len = 0;
            ctrl.slot3_gpa = SLOT3_GPA;
            ctrl.slot3_len = slot3_len as u64;
            ctrl.heap_start_gpa = kernel.rw_end_gpa;
            ctrl.gc_heap_initial_bytes = gc_heap_initial_bytes;
            ctrl.tsc_khz = tsc_khz;
            ctrl.wall_clock_ns = wall_ns;
            ctrl.rng_seed = fresh_rng_seed();
            ctrl.flags = FLAG_CHECKPOINT_L0 | vm.control_flags();
            kernel.populate_slot0_control(ctrl);
            ctrl.host_cap_flags &= !HOST_CAP_WASI_FS;
        }

        unsafe {
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: 0,
                flags: KVM_MEM_READONLY,
                guest_phys_addr: SLOT0_GPA,
                memory_size: kernel.slot0.len() as u64,
                userspace_addr: kernel.slot0.as_ptr() as u64,
            })?;
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: 2,
                flags: KVM_MEM_READONLY,
                guest_phys_addr: SLOT2_GPA,
                memory_size: slot2.len() as u64,
                userspace_addr: slot2.as_ptr() as u64,
            })?;
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: 3,
                flags: KVM_MEM_LOG_DIRTY_PAGES,
                guest_phys_addr: SLOT3_GPA,
                memory_size: slot3.len() as u64,
                userspace_addr: slot3.as_mut_ptr() as u64,
            })?;
        }

        let mut host_caps = crate::host_capabilities::HostCapabilityState::new();
        loop {
            match vcpu.run().context("vcpu.run() during L0 capture")? {
                VcpuExit::IoOut(HC_SNAPSHOT_L0_READY, _) => break,
                VcpuExit::IoOut(HC_HOST_CALL, data) => {
                    host_caps.handle_host_call(
                        decode_pio_arg(data),
                        slot2.as_mut_slice(),
                        slot3.as_slice(),
                    );
                }
                VcpuExit::IoOut(HC_CONSOLE_FLUSH, _) => {
                    let out = unsafe { &mut *(slot3.as_mut_ptr() as *mut OutputPage) };
                    out.console_len = 0;
                }
                VcpuExit::IoOut(HC_PANIC | HC_DONE, _) => {
                    let out = unsafe { &*(slot3.as_ptr() as *const OutputPage) };
                    let n = (out.console_len as usize).min(CONSOLE_BUF_CAP);
                    let msg = String::from_utf8_lossy(&out.console[..n]);
                    bail!("guest exited before HC_SNAPSHOT_L0_READY: {msg}");
                }
                other => bail!("unexpected VcpuExit during L0 capture: {other:?}"),
            }
        }

        let vcpu_snap = VcpuSnapshot::capture_guest(&vcpu, Some(kernel.slot0.as_slice()), true)?;
        let slot0_sha256 = kernel.slot0_sha256;

        // For L0, capture EVERY non-zero 4 KiB page of Slot 3 (includes both
        // host-populated boot page tables / `.data` and guest-written heap/stack).
        let raw_s3 = slot3.as_slice();
        let num_pages = slot3_len / PAGE_SIZE as usize;
        let mut pages = Vec::new();
        for idx in 0..num_pages {
            let off = idx * PAGE_SIZE as usize;
            let page_slice = &raw_s3[off..off + PAGE_SIZE as usize];
            if page_slice.iter().any(|&b| b != 0) {
                let mut arr = [0u8; 4096];
                arr.copy_from_slice(page_slice);
                pages.push((idx as u32, arr));
            }
        }

        Ok(SnapshotLayer {
            kind: SnapshotKind::L0Base,
            slot3_len: slot3_len as u64,
            slot0_sha256,
            slot1_sha256: [0u8; 32],
            parent_sha256: [0u8; 32],
            vcpu: vcpu_snap,
            pages,
        })
    }

    /// Boot a self-contained whole-program `.cwasm` in Slot 1 (no `L0` runtime
    /// in Slot 0) through `$init` up to `HC_READY_FOR_REQUEST` and capture a
    /// standalone base `SnapshotLayer` (`L1`) that workers restore from with
    /// [`Self::restore_pooled`].
    pub fn capture_l1_direct(
        kvm: &Kvm,
        kernel: &UnikernelImage,
        slot1: Slot1Target<'_>,
        req: &RunRequest<'_>,
        enable_request_loop: bool,
        gc_config: Option<(u64, u32, u32)>,
    ) -> Result<(SnapshotLayer, String)> {
        let (slot1_map, cwasm_len, slot1_sha256) = match slot1 {
            Slot1Target::Shared {
                mapping,
                cwasm_len,
                sha256,
            } => (mapping, cwasm_len, sha256),
            Slot1Target::HotSwapWindow(_) => {
                bail!("capture_l1_direct takes a shared Slot 1 mapping")
            }
        };
        ensure!(
            cwasm_len > 0 && cwasm_len <= slot1_map.len(),
            "Slot 1 holds no whole-program .cwasm"
        );
        ensure!(
            (slot1_map.len() as u64) <= SLOT1_MAX_LEN,
            "Slot 1 .cwasm exceeds 256 MiB"
        );

        let vm = GuestVm::create(kvm, "whole-program L1 capture")?;
        let mut slot2 = vm.slot2_mapping()?;
        let slot4 = vm.slot4_mapping()?;
        let slot3_len = req
            .slot3_size_bytes
            .max(4 << 20)
            .next_multiple_of(HUGE_PAGE_SIZE as usize);
        let mut slot3 = HostMapping::anonymous(slot3_len, true)?;

        if !kernel.rw_init.is_empty() {
            let off = (KERNEL_RW_GPA - SLOT3_GPA) as usize;
            slot3.as_mut_slice()[off..off + kernel.rw_init.len()]
                .copy_from_slice(&kernel.rw_init);
        }
        populate_boot_tables(
            slot3.as_mut_slice(),
            kernel.slot0.len(),
            slot1_map.len(),
            slot2.len(),
            slot3_len,
        );

        let mut vcpu = GuestVcpu::boot(&vm, kvm, kernel)?;
        let tsc_khz = vcpu.tsc_khz();
        let wall_ns = now_wall_ns();
        {
            let ctrl = unsafe { &mut *(slot2.as_mut_ptr() as *mut ControlPage) };
            ctrl.magic = CONTROL_MAGIC;
            ctrl.cwasm_gpa = SLOT1_GPA;
            ctrl.cwasm_len = cwasm_len as u64;
            ctrl.call_kind = req.call_kind;
            let name_bytes = req.export_name.as_bytes();
            let name_len = name_bytes.len().min(ctrl.export_name.len());
            ctrl.export_name[..name_len].copy_from_slice(&name_bytes[..name_len]);
            ctrl.export_name_len = name_len as u32;
            ctrl.repeat_calls = req.repeat_calls.max(1);
            ctrl.args_f64 = req.args_f64;
            ctrl.slot3_gpa = SLOT3_GPA;
            ctrl.slot3_len = slot3_len as u64;
            ctrl.heap_start_gpa = kernel.rw_end_gpa;
            ctrl.gc_heap_initial_bytes = req.gc_heap_initial_bytes;
            if let Some((target_heap_bytes, nursery_bytes, opt_flags)) = gc_config {
                ctrl.gc_heap_target_bytes = target_heap_bytes;
                ctrl.gc_nursery_bytes = nursery_bytes;
                ctrl.gc_opt_flags = opt_flags;
            }
            ctrl.tsc_khz = tsc_khz;
            ctrl.wall_clock_ns = wall_ns;
            ctrl.rng_seed = fresh_rng_seed();
            ctrl.flags = FLAG_CHECKPOINT_L1
                | FLAG_SLOT4_EGRESS
                | if enable_request_loop {
                    FLAG_REQUEST_LOOP
                } else {
                    0
                }
                | req.extra_flags
                | vm.control_flags();
            kernel.populate_slot0_control(ctrl);
            ctrl.host_cap_flags &= !HOST_CAP_WASI_FS;
        }

        unsafe {
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: 0,
                flags: KVM_MEM_READONLY,
                guest_phys_addr: SLOT0_GPA,
                memory_size: kernel.slot0.len() as u64,
                userspace_addr: kernel.slot0.as_ptr() as u64,
            })?;
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: 1,
                flags: KVM_MEM_READONLY,
                guest_phys_addr: SLOT1_GPA,
                memory_size: slot1_map.len() as u64,
                userspace_addr: slot1_map.as_ptr() as u64,
            })?;
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: 2,
                flags: KVM_MEM_READONLY,
                guest_phys_addr: SLOT2_GPA,
                memory_size: slot2.len() as u64,
                userspace_addr: slot2.as_ptr() as u64,
            })?;
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: 3,
                flags: 0,
                guest_phys_addr: SLOT3_GPA,
                memory_size: slot3.len() as u64,
                userspace_addr: slot3.as_mut_ptr() as u64,
            })?;
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: 4,
                flags: 0,
                guest_phys_addr: SLOT4_EGRESS_GPA,
                memory_size: slot4.len() as u64,
                userspace_addr: slot4.as_mut_ptr() as u64,
            })?;
        }

        let mut host_caps = crate::host_capabilities::HostCapabilityState::new();
        let mut console = String::new();
        loop {
            match vcpu
                .run()
                .context("vcpu.run() during whole-program L1 capture")?
            {
                VcpuExit::IoOut(HC_READY_FOR_REQUEST, _) => break,
                VcpuExit::IoOut(HC_HOST_CALL, data) => {
                    host_caps.handle_host_call(
                        decode_pio_arg(data),
                        slot2.as_mut_slice(),
                        slot3.as_slice(),
                    );
                }
                VcpuExit::IoOut(HC_CONSOLE_FLUSH, _) => {
                    let out = unsafe { &mut *(slot3.as_mut_ptr() as *mut OutputPage) };
                    let n = (out.console_len as usize).min(CONSOLE_BUF_CAP);
                    if n > 0 {
                        console.push_str(&String::from_utf8_lossy(&out.console[..n]));
                        out.console_len = 0;
                    }
                }
                VcpuExit::IoOut(HC_PANIC | HC_DONE, _) => {
                    let out = unsafe { &*(slot3.as_ptr() as *const OutputPage) };
                    let n = (out.console_len as usize).min(CONSOLE_BUF_CAP);
                    console.push_str(&String::from_utf8_lossy(&out.console[..n]));
                    bail!("guest exited before HC_READY_FOR_REQUEST: {console}");
                }
                other => bail!("unexpected VcpuExit during whole-program L1 capture: {other:?}"),
            }
        }
        {
            let out = unsafe { &mut *(slot3.as_mut_ptr() as *mut OutputPage) };
            let n = (out.console_len as usize).min(CONSOLE_BUF_CAP);
            if n > 0 {
                console.push_str(&String::from_utf8_lossy(&out.console[..n]));
                out.console_len = 0;
            }
        }

        let vcpu_snap = VcpuSnapshot::capture_guest(&vcpu, Some(kernel.slot0.as_slice()), true)?;
        let slot0_sha256 = kernel.slot0_sha256;

        let raw_s3 = slot3.as_slice();
        let num_pages = slot3_len / PAGE_SIZE as usize;
        let mut pages = Vec::new();
        for idx in 0..num_pages {
            let off = idx * PAGE_SIZE as usize;
            let page_slice = &raw_s3[off..off + PAGE_SIZE as usize];
            if page_slice.iter().any(|&b| b != 0) {
                let mut arr = [0u8; 4096];
                arr.copy_from_slice(page_slice);
                pages.push((idx as u32, arr));
            }
        }

        Ok((
            SnapshotLayer {
                kind: SnapshotKind::L0Base,
                slot3_len: slot3_len as u64,
                slot0_sha256,
                slot1_sha256,
                parent_sha256: [0u8; 32],
                vcpu: vcpu_snap,
                pages,
            },
            console,
        ))
    }

    /// Instantiate a fresh KVM microVM from a materialized `memfd` CoW base
    /// (`L0` or `L0 + L1`) plus optional additional sparse delta layers (`[L1]`, `[L2]`).
    pub fn restore_from_layers(
        kvm: &Kvm,
        kernel: &UnikernelImage,
        base_template: &MaterializedSnapshot,
        extra_deltas: &[&SnapshotLayer],
        cwasm_bytes: Option<&[u8]>,
        rng_seed: [u64; 4],
        resume_generation: u64,
    ) -> Result<Self> {
        Self::restore_from_layers_with_hugepages(
            kvm,
            kernel,
            base_template,
            extra_deltas,
            cwasm_bytes,
            rng_seed,
            resume_generation,
            HugepageMode::SharedSlot0Only,
        )
    }

    /// [`Self::restore_from_layers`] with an explicit Slot 3 [`HugepageMode`]
    /// (see [`Self::restore_pooled_with_hugepages`]).
    #[allow(clippy::too_many_arguments)]
    pub fn restore_from_layers_with_hugepages(
        kvm: &Kvm,
        kernel: &UnikernelImage,
        base_template: &MaterializedSnapshot,
        extra_deltas: &[&SnapshotLayer],
        cwasm_bytes: Option<&[u8]>,
        rng_seed: [u64; 4],
        resume_generation: u64,
        hugepage_mode: HugepageMode,
    ) -> Result<Self> {
        let cpuid = crate::ring_backend::supported_cpuid(kvm)?;
        let slot1 = if let Some(bytes) = cwasm_bytes.filter(|b| !b.is_empty()) {
            let slot1_len = bytes
                .len()
                .max(PAGE_SIZE as usize)
                .next_multiple_of(
                    if bytes.len() > (PT_SLOT1_COUNT as usize) * (HUGE_PAGE_SIZE as usize) {
                        HUGE_PAGE_SIZE as usize
                    } else {
                        PAGE_SIZE as usize
                    },
                );
            ensure!(
                (slot1_len as u64) <= SLOT1_MAX_LEN,
                "Slot 1 .cwasm exceeds 256 MiB"
            );
            let mut m = HostMapping::anonymous(slot1_len, false)?;
            m.as_mut_slice()[..bytes.len()].copy_from_slice(bytes);
            Some(Slot1Target::Shared {
                mapping: Arc::new(m),
                cwasm_len: bytes.len(),
                sha256: sha256_bytes(bytes),
            })
        } else {
            None
        };
        Self::restore_pooled_with_hugepages(
            kvm,
            &cpuid,
            kernel,
            base_template,
            extra_deltas,
            slot1,
            rng_seed,
            resume_generation,
            hugepage_mode,
        )
    }

    /// Pooled fast-path instantiation using a cached `CpuId`, precomputed
    /// `kernel.slot0_sha256`, and either a `MaterializedSlot1` hot-swap window or
    /// a shared `Arc<HostMapping>` (`0` per-VM Slot 0 hashing, `0`
    /// `KVM_GET_SUPPORTED_CPUID` ioctls, `0` Slot 1 copies).
    pub fn restore_pooled(
        kvm: &Kvm,
        cpuid: &kvm_bindings::CpuId,
        kernel: &UnikernelImage,
        base_template: &MaterializedSnapshot,
        extra_deltas: &[&SnapshotLayer],
        slot1: Option<Slot1Target<'_>>,
        rng_seed: [u64; 4],
        resume_generation: u64,
    ) -> Result<Self> {
        Self::restore_pooled_with_hugepages(
            kvm,
            cpuid,
            kernel,
            base_template,
            extra_deltas,
            slot1,
            rng_seed,
            resume_generation,
            HugepageMode::SharedSlot0Only,
        )
    }

    /// [`Self::restore_pooled`] with an explicit Slot 3 [`HugepageMode`].
    ///
    /// `FullCompute2M` gives the VM a private, prefaulted 2 MiB THP Slot 3
    /// registered without dirty logging (2 MiB stage-1 x 2 MiB stage-2 on the
    /// heap). Requests and resets work as usual; resets copy the whole slot
    /// from the template because no dirty log exists, and delta snapshots
    /// (`L1`/`L2`) are refused. `reclaim_idle_cow` / `reset_and_reclaim_idle`
    /// demote the VM back to a 4 KiB CoW Slot 3 with dirty logging.
    #[allow(clippy::too_many_arguments)]
    pub fn restore_pooled_with_hugepages(
        kvm: &Kvm,
        cpuid: &kvm_bindings::CpuId,
        kernel: &UnikernelImage,
        base_template: &MaterializedSnapshot,
        extra_deltas: &[&SnapshotLayer],
        slot1: Option<Slot1Target<'_>>,
        rng_seed: [u64; 4],
        resume_generation: u64,
        hugepage_mode: HugepageMode,
    ) -> Result<Self> {
        Self::restore_pooled_with_slot3_backing(
            kvm,
            cpuid,
            kernel,
            base_template,
            extra_deltas,
            slot1,
            rng_seed,
            resume_generation,
            hugepage_mode.warm_slot3_backing(),
        )
    }

    /// [`Self::restore_pooled`] with an explicit Slot 3 [`Slot3Backing`], for
    /// ablations that separate host page size from copy-on-write and dirty-log
    /// fault costs (e.g. [`Slot3Backing::PRIVATE_4K_NO_LOG`]). Any private
    /// backing behaves like `FullCompute2M` for resets, reclaim, and snapshots.
    #[allow(clippy::too_many_arguments)]
    pub fn restore_pooled_with_slot3_backing(
        kvm: &Kvm,
        cpuid: &kvm_bindings::CpuId,
        kernel: &UnikernelImage,
        base_template: &MaterializedSnapshot,
        extra_deltas: &[&SnapshotLayer],
        slot1: Option<Slot1Target<'_>>,
        rng_seed: [u64; 4],
        resume_generation: u64,
        slot3_backing: Slot3Backing,
    ) -> Result<Self> {
        // The guest reseeds whenever `rng_seed` differs from the one its
        // snapshot recorded, even at the snapshot's own generation (a shell
        // spawned from a template, a hibernated `L2` resuming): never restore
        // without one.
        let rng_seed = seed_or_fresh(rng_seed);
        let vm = GuestVm::create(kvm, "restore")?;
        // The ring has no dirty log: keep Slot 3 a CoW `memfd` mapping so a
        // reset is one `MADV_DONTNEED` + `OFFSCRIPT_RING_INVAL_RANGE`.
        let slot3_backing = if vm.is_ring() {
            Slot3Backing { dirty_log: false, ..Slot3Backing::COW_4K }
        } else {
            slot3_backing
        };
        let hugepage_mode = match (slot3_backing.private, slot3_backing.policy, kernel.slot0_hugepage_mode) {
            (true, HugepagePolicy::Huge2M, _) => HugepageMode::FullCompute2M,
            (_, _, HugepageMode::Disabled) => HugepageMode::Disabled,
            _ => HugepageMode::SharedSlot0Only,
        };
        let slot0_sha256 = kernel.slot0_sha256;
        ensure!(
            slot0_sha256 == base_template.slot0_sha256,
            "Slot 0 SHA-256 does not match snapshot base"
        );

        let top_vcpu = extra_deltas
            .last()
            .map(|d| &d.vcpu)
            .unwrap_or(&base_template.top_vcpu);

        let (slot1_backing, slot1_cwasm_len, slot1_sha256) = match slot1 {
            Some(Slot1Target::HotSwapWindow(m)) => {
                (Some(Slot1Backing::HotSwapWindow(m.map_ro(vm.is_ring())?)), m.cwasm_len, m.sha256)
            }
            Some(Slot1Target::Shared {
                mapping,
                cwasm_len,
                sha256,
            }) => (Some(Slot1Backing::Shared(mapping)), cwasm_len, sha256),
            None => (None, 0, [0u8; 32]),
        };
        if let Some(last) = extra_deltas.last()
            && last.slot1_sha256 != [0u8; 32]
        {
            ensure!(
                last.slot1_sha256 == slot1_sha256,
                "Slot 1 unit.cwasm SHA-256 does not match delta snapshot"
            );
        } else if base_template.slot1_sha256 != [0u8; 32] {
            ensure!(
                base_template.slot1_sha256 == slot1_sha256,
                "Slot 1 unit.cwasm SHA-256 does not match materialized template"
            );
        }

        let slot2 = vm.slot2_mapping()?;
        let slot4 = vm.slot4_mapping()?;
        let slot3 = base_template.map_slot3_with_backing(slot3_backing, extra_deltas)?;
        let slot3_dirty_log = slot3_backing.dirty_log;
        let slot3_private = slot3_backing.private;

        // Populate Slot 2 ControlPage with fresh entropy, resume_generation, and Slot 0/1 info.
        let wall_ns = now_wall_ns();
        {
            let ctrl = unsafe { &mut *(slot2.as_mut_ptr() as *mut ControlPage) };
            ctrl.magic = CONTROL_MAGIC;
            if slot1_cwasm_len > 0 {
                ctrl.cwasm_gpa = SLOT1_GPA;
                ctrl.cwasm_len = slot1_cwasm_len as u64;
                if kernel.runtime_cwasm.is_some() {
                    ctrl.call_kind = CALL_OFFSCRIPT_RUN;
                }
            }
            ctrl.slot3_gpa = SLOT3_GPA;
            ctrl.slot3_len = base_template.slot3_len as u64;
            ctrl.heap_start_gpa = kernel.rw_end_gpa;
            ctrl.tsc_khz = vm
                .ring_tsc_khz()
                .unwrap_or_else(|| u64::from(top_vcpu.tsc_khz.max(1_000_000)));
            ctrl.flags |= vm.control_flags();
            ctrl.wall_clock_ns = wall_ns;
            ctrl.rng_seed = rng_seed;
            ctrl.resume_generation = resume_generation;
            kernel.populate_slot0_control(ctrl);
            ctrl.host_cap_flags &= !HOST_CAP_WASI_FS;
        }

        let vcpu = GuestVcpu::restore(&vm, top_vcpu, cpuid, kernel)?;

        unsafe {
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: 0,
                flags: KVM_MEM_READONLY,
                guest_phys_addr: SLOT0_GPA,
                memory_size: kernel.slot0.len() as u64,
                userspace_addr: kernel.slot0.as_ptr() as u64,
            })?;
            if let Some(ref s1) = slot1_backing {
                vm.set_user_memory_region(kvm_userspace_memory_region {
                    slot: 1,
                    flags: KVM_MEM_READONLY,
                    guest_phys_addr: SLOT1_GPA,
                    memory_size: s1.len() as u64,
                    userspace_addr: s1.as_ptr() as u64,
                })?;
            }
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: 2,
                flags: KVM_MEM_READONLY,
                guest_phys_addr: SLOT2_GPA,
                memory_size: slot2.len() as u64,
                userspace_addr: slot2.as_ptr() as u64,
            })?;
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: 3,
                flags: if slot3_dirty_log { KVM_MEM_LOG_DIRTY_PAGES } else { 0 },
                guest_phys_addr: SLOT3_GPA,
                memory_size: slot3.len() as u64,
                userspace_addr: slot3.as_mut_ptr() as u64,
            })?;
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: 4,
                flags: 0,
                guest_phys_addr: SLOT4_EGRESS_GPA,
                memory_size: slot4.len() as u64,
                userspace_addr: slot4.as_mut_ptr() as u64,
            })?;
        }

        let bitmap_words = (base_template.slot3_len / PAGE_SIZE as usize).div_ceil(64);
        let mut diverged_from_l0_bitmap = base_template.delta_page_bitmap.clone();
        for delta in extra_deltas {
            for &(page_idx, _) in &delta.pages {
                let idx = page_idx as usize;
                if let Some(w) = diverged_from_l0_bitmap.get_mut(idx / 64) {
                    *w |= 1u64 << (idx % 64);
                }
            }
        }

        // On the ring, attach `base_template`'s shared read-only view whenever
        // Slot 3 is a CoW mapping of it. For pure template restores (`Armed`),
        // `OFFSCRIPT_RING_RESET_DIRTY` restores dirty pages in place. When
        // `extra_deltas` were scattered on top (`ArmedDelta`), those pages are
        // already private anonymous in the host mapping so the module adopts
        // them on first touch (`ring_hva_private`), while untouched `L0` pages
        // stay shared with the template and `GET_DIRTY_LOG(DIRTY_CLEAR)` tracks
        // writes without zapping Slot 0 or clean `L0` leaves.
        let (ring_template, ring_private_pages) = if !vm.is_ring() {
            (RingTemplate::Unavailable, Vec::new())
        } else if slot3_private {
            (RingTemplate::Detached, Vec::new())
        } else if vm.set_slot_template(3, Some(base_template.template_view()))? {
            if extra_deltas.is_empty() {
                (
                    RingTemplate::Armed(Arc::clone(base_template.template_view())),
                    Vec::new(),
                )
            } else {
                let mut priv_bits = vec![0u64; bitmap_words];
                for delta in extra_deltas {
                    for &(page_idx, _) in &delta.pages {
                        let idx = page_idx as usize;
                        if let Some(w) = priv_bits.get_mut(idx / 64) {
                            *w |= 1u64 << (idx % 64);
                        }
                    }
                }
                (
                    RingTemplate::ArmedDelta(Arc::clone(base_template.template_view())),
                    priv_bits,
                )
            }
        } else {
            (RingTemplate::Unavailable, Vec::new())
        };

        Ok(Self {
            vm,
            vcpu,
            slot1: slot1_backing,
            slot1_written_len: slot1_cwasm_len,
            slot1_dirty_from_memfd: false,
            slot2,
            last_ingress_len: 0,
            slot4,
            last_slot4_len: 0,
            slot4_touched: false,
            slot3,
            slot3_memfd: base_template.memfd(),
            slot0_ptr: kernel.slot0.as_ptr(),
            slot0_len: kernel.slot0.len(),
            slot0_sha256,
            slot1_sha256,
            base_l0_hash: base_template.base_l0_hash,
            slot3_len: base_template.slot3_len,
            resume_generation,
            request_seq: 0,
            dirty_log_dirty: false,
            diverged_from_l0_bitmap,
            pending_dirty_bitmap: vec![0u64; bitmap_words],
            base_host_cap_flags: kernel.host_cap_flags,
            host_caps: crate::host_capabilities::HostCapabilityState::new(),
            hugepage_mode,
            slot3_dirty_log,
            slot3_private,
            nvme: None,
            nvme_template: None,
            ring_template,
            ring_private_pages,
            ring_guest_pt_bitmap: Vec::new(),
            ring_guest_pt_pages: Vec::new(),
            ring_dirty_scratch: Vec::new(),
            ring_surgical_probe: None,
            ring_slot0_warm: false,
        })
    }

    /// An empty, writable Slot 1 mapping sized for a `cwasm_len`-byte
    /// `unit.cwasm` (rounded like every restore path rounds it). Fill it,
    /// then share it read-only through [`Slot1Target::Shared`].
    pub fn slot1_mapping(cwasm_len: usize) -> Result<HostMapping> {
        let huge = cwasm_len >= HUGE_PAGE_SIZE as usize;
        let align = if huge {
            HUGE_PAGE_SIZE as usize
        } else {
            PAGE_SIZE as usize
        };
        let len = cwasm_len.max(PAGE_SIZE as usize).next_multiple_of(align);
        ensure!((len as u64) <= SLOT1_MAX_LEN, "Slot 1 .cwasm ({len} B) exceeds 256 MiB");
        HostMapping::anonymous(len, huge)
    }

    /// Boot a fresh microVM from `kernel` + `cwasm` with no snapshot: the
    /// guest starts at the kernel entry point and, once
    /// [`Self::run_to_ready`] has run the app's `$init`, serves requests like
    /// a restored VM. Slot 3 is private anonymous memory (4 KiB, no dirty
    /// log), so the VM has no template to rewind to: [`Self::reset_to_template`]
    /// needs an explicit one, and delta snapshots are refused. Attach WASI,
    /// NVMe and dynamic backends before running it.
    ///
    /// `slot1` is shared read-only (one copy of a package's code serves every
    /// VM booted from it); its `sha256` may be zero, as nothing restores
    /// against it.
    pub fn boot_fresh(
        kvm: &Kvm,
        kernel: &UnikernelImage,
        slot1: Slot1Target<'_>,
        slot3_size_bytes: usize,
        rng_seed: [u64; 4],
        resume_generation: u64,
    ) -> Result<Self> {
        let (slot1, cwasm_len, slot1_sha256) = match slot1 {
            Slot1Target::Shared { mapping, cwasm_len, sha256 } => (mapping, cwasm_len, sha256),
            Slot1Target::HotSwapWindow(_) => bail!("boot_fresh takes a shared Slot 1 mapping"),
        };
        ensure!(cwasm_len > 0 && cwasm_len <= slot1.len(), "Slot 1 holds no unit.cwasm");
        ensure!((slot1.len() as u64) <= SLOT1_MAX_LEN, "Slot 1 .cwasm exceeds 256 MiB");
        let vm = GuestVm::create(kvm, "a fresh boot")?;
        let is_ring = vm.is_ring();
        let slot2 = vm.slot2_mapping()?;
        let slot4 = vm.slot4_mapping()?;
        let slot3_len = slot3_size_bytes.max(4 << 20).next_multiple_of(HUGE_PAGE_SIZE as usize);
        let mut slot3 = HostMapping::anonymous_with_policy(slot3_len, HugepagePolicy::Small4K)?;
        if !kernel.rw_init.is_empty() {
            let off = (KERNEL_RW_GPA - SLOT3_GPA) as usize;
            slot3.as_mut_slice()[off..off + kernel.rw_init.len()].copy_from_slice(&kernel.rw_init);
        }
        populate_boot_tables(slot3.as_mut_slice(), kernel.slot0.len(), slot1.len(), slot2.len(), slot3_len);

        let vcpu = GuestVcpu::boot(&vm, kvm, kernel)?;
        let tsc_khz = vcpu.tsc_khz();
        {
            let ctrl = unsafe { &mut *(slot2.as_mut_ptr() as *mut ControlPage) };
            ctrl.magic = CONTROL_MAGIC;
            ctrl.cwasm_gpa = SLOT1_GPA;
            ctrl.cwasm_len = cwasm_len as u64;
            if kernel.runtime_cwasm.is_some() {
                ctrl.call_kind = CALL_OFFSCRIPT_RUN;
            }
            ctrl.slot3_gpa = SLOT3_GPA;
            ctrl.slot3_len = slot3_len as u64;
            ctrl.heap_start_gpa = kernel.rw_end_gpa;
            ctrl.tsc_khz = tsc_khz;
            ctrl.wall_clock_ns = now_wall_ns();
            ctrl.rng_seed = rng_seed;
            ctrl.resume_generation = resume_generation;
            ctrl.flags |= vm.control_flags();
            kernel.populate_slot0_control(ctrl);
            ctrl.host_cap_flags &= !HOST_CAP_WASI_FS;
        }
        unsafe {
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: 0,
                flags: KVM_MEM_READONLY,
                guest_phys_addr: SLOT0_GPA,
                memory_size: kernel.slot0.len() as u64,
                userspace_addr: kernel.slot0.as_ptr() as u64,
            })?;
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: 1,
                flags: KVM_MEM_READONLY,
                guest_phys_addr: SLOT1_GPA,
                memory_size: slot1.len() as u64,
                userspace_addr: slot1.as_ptr() as u64,
            })?;
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: 2,
                flags: KVM_MEM_READONLY,
                guest_phys_addr: SLOT2_GPA,
                memory_size: slot2.len() as u64,
                userspace_addr: slot2.as_ptr() as u64,
            })?;
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: 3,
                flags: 0,
                guest_phys_addr: SLOT3_GPA,
                memory_size: slot3.len() as u64,
                userspace_addr: slot3.as_mut_ptr() as u64,
            })?;
            vm.set_user_memory_region(kvm_userspace_memory_region {
                slot: 4,
                flags: 0,
                guest_phys_addr: SLOT4_EGRESS_GPA,
                memory_size: slot4.len() as u64,
                userspace_addr: slot4.as_mut_ptr() as u64,
            })?;
        }
        let bitmap_words = (slot3_len / PAGE_SIZE as usize).div_ceil(64);
        Ok(Self {
            vm,
            vcpu,
            slot1: Some(Slot1Backing::Shared(slot1)),
            slot1_written_len: cwasm_len,
            slot1_dirty_from_memfd: false,
            slot2,
            last_ingress_len: 0,
            slot4,
            last_slot4_len: 0,
            slot4_touched: false,
            slot3,
            slot3_memfd: -1,
            slot0_ptr: kernel.slot0.as_ptr(),
            slot0_len: kernel.slot0.len(),
            slot0_sha256: kernel.slot0_sha256,
            slot1_sha256,
            base_l0_hash: [0u8; 32],
            slot3_len,
            resume_generation,
            request_seq: 0,
            dirty_log_dirty: false,
            diverged_from_l0_bitmap: vec![0u64; bitmap_words],
            pending_dirty_bitmap: vec![0u64; bitmap_words],
            base_host_cap_flags: kernel.host_cap_flags,
            host_caps: crate::host_capabilities::HostCapabilityState::new(),
            hugepage_mode: HugepageMode::SharedSlot0Only,
            slot3_dirty_log: false,
            slot3_private: true,
            nvme: None,
            nvme_template: None,
            ring_template: if is_ring {
                RingTemplate::Detached
            } else {
                RingTemplate::Unavailable
            },
            ring_private_pages: Vec::new(),
            ring_guest_pt_bitmap: Vec::new(),
            ring_guest_pt_pages: Vec::new(),
            ring_dirty_scratch: Vec::new(),
            ring_surgical_probe: None,
            ring_slot0_warm: false,
        })
    }

    #[inline]
    pub fn slot1_sha256(&self) -> [u8; 32] {
        self.slot1_sha256
    }

    #[inline]
    pub fn slot3_len(&self) -> usize {
        self.slot3_len
    }

    /// Host view of this VM's Slot 3 (tests compare it with a template).
    #[cfg(test)]
    pub(crate) fn slot3_bytes(&self) -> &[u8] {
        self.slot3.as_slice()
    }

    #[inline]
    pub fn resume_generation(&self) -> u64 {
        self.resume_generation
    }

    /// `true` when the ring module holds this VM's Slot 3 template, so
    /// [`Self::reset_to_template`] onto it restores only the dirty pages in
    /// place (`OFFSCRIPT_RING_RESET_DIRTY`) and keeps every other page
    /// mapped. Always `false` on KVM.
    #[inline]
    pub fn ring_template_dirty_reset(&self) -> bool {
        matches!(self.ring_template, RingTemplate::Armed(_))
    }

    /// Cumulative `(hw_pf_resolved, hw_pf_2m_installed)` counters on a ring VM
    /// (`None` on KVM).
    #[inline]
    pub fn ring_hw_pf_counts(&self) -> Option<(u64, u64)> {
        self.vcpu.ring_hw_pf_counts()
    }

    /// Whether the underlying ring backend uses surgical Mode-B `INVAL_RANGE`.
    #[cfg(test)]
    #[inline]
    pub(crate) fn ring_surgical_mode_b_inval(&self) -> Option<bool> {
        self.vm.surgical_mode_b_inval()
    }

    /// Resolve any pending one-shot surgical Mode-B `INVAL_RANGE` probe after a
    /// guest turn executes in Slot 0, and mark Slot 0 warm once 2 MiB leaves
    /// are installed.
    #[inline]
    pub(crate) fn finish_ring_turn(&mut self) {
        if let Some((_before_pf, before_2m)) = self.ring_surgical_probe.take()
            && let Some((_after_pf, after_2m)) = self.vcpu.ring_hw_pf_counts()
        {
            self.vm.set_surgical_mode_b_inval(after_2m == before_2m);
        }
        if !self.ring_slot0_warm
            && self
                .vcpu
                .ring_hw_pf_counts()
                .is_some_and(|(_, m2)| m2 > 0)
        {
            self.ring_slot0_warm = true;
        }
    }

    /// Current Slot 3 backing mode (`FullCompute2M` VMs report
    /// `SharedSlot0Only` after being demoted by an idle reclaim).
    #[inline]
    pub fn hugepage_mode(&self) -> HugepageMode {
        self.hugepage_mode
    }

    /// `/proc/self/smaps` record of this VM's Slot 3 host VMA.
    pub fn slot3_smaps(&self) -> std::io::Result<Option<VmaSmaps>> {
        self.slot3.smaps()
    }

    /// Installed stage-2 leaves of this VM by size (KVM binary stats).
    pub fn stage2_page_stats(&self) -> std::io::Result<Stage2PageStats> {
        self.vm.stage2_page_stats()
    }

    /// Bring Slot 3 back to a 4 KiB CoW `memfd` mapping with dirty logging
    /// after a `MAP_FIXED` remap (no-op for VMs that never left that state).
    fn after_slot3_cow_remap(&mut self) -> Result<()> {
        // The ring has no dirty log to enable; it drops its stale mappings.
        self.ring_surgical_probe = None;
        self.ring_slot0_warm = false;
        self.vm.backing_changed()?;
        if !self.slot3_dirty_log && !self.vm.is_ring() {
            unsafe {
                self.vm
                    .set_user_memory_region(kvm_userspace_memory_region {
                        slot: 3,
                        flags: KVM_MEM_LOG_DIRTY_PAGES,
                        guest_phys_addr: SLOT3_GPA,
                        memory_size: self.slot3_len as u64,
                        userspace_addr: self.slot3.as_mut_ptr() as u64,
                    })
                    .context("enabling Slot 3 dirty logging after CoW remap")?;
            }
            self.slot3_dirty_log = true;
            self.dirty_log_dirty = false;
            self.pending_dirty_bitmap.fill(0);
        }
        self.slot3_private = false;
        self.hugepage_mode = match self.hugepage_mode {
            HugepageMode::FullCompute2M => HugepageMode::SharedSlot0Only,
            other => other,
        };
        Ok(())
    }

    fn apply_request_to_control(&mut self, req: &RunRequest<'_>, extra_flags: u32) -> Result<()> {
        if let Some(cfg) = req.wasi {
            self.host_caps.wasi.set_config(cfg.clone());
        }
        self.sync_control_wasi_cap();
        let ctrl = unsafe { &mut *(self.slot2.as_mut_ptr() as *mut ControlPage) };
        ctrl.gc_heap_initial_bytes = req.gc_heap_initial_bytes;
        ctrl.args_f64 = req.args_f64;
        ctrl.call_kind = req.call_kind;
        let name_bytes = req.export_name.as_bytes();
        ensure!(
            name_bytes.len() <= ctrl.export_name.len(),
            "export name too long"
        );
        ctrl.export_name_len = name_bytes.len() as u32;
        ctrl.export_name[..name_bytes.len()].copy_from_slice(name_bytes);
        ctrl.repeat_calls = req.repeat_calls;
        ctrl.flags = extra_flags
            | self.vm.control_flags()
            | if self.nvme.is_some() { FLAG_RING0_NVME } else { 0 };
        Ok(())
    }

    /// Run a restored `L0` VM through the tenant app's `$init` up to
    /// `HC_READY_FOR_REQUEST` and capture its sparse **Layer 1 (`L1`)** delta!
    pub fn run_to_l1_checkpoint(
        &mut self,
        req: &RunRequest<'_>,
        parent_sha256: [u8; 32],
        enable_request_loop: bool,
    ) -> Result<(SnapshotLayer, String)> {
        let flags = FLAG_CHECKPOINT_L1
            | if enable_request_loop {
                FLAG_REQUEST_LOOP
            } else {
                0
            };
        self.apply_request_to_control(req, flags)?;
        // Clear dirty log right before guest execution so L1 contains ONLY writes
        // since L0; earlier (deferred) writes go to `pending_dirty_bitmap`.
        if self.slot3_dirty_log {
            self.fetch_dirty_log_into_pending()?;
        }
        self.dirty_log_dirty = true;
        let console = self.run_until_ready("L1 capture")?;

        let layer = self.capture_delta_layer(SnapshotKind::L1AppDelta, parent_sha256, true)?;
        // Stateless turns served from this checkpoint roll the disk back with RAM.
        if let (Some(snap), Some(n)) = (&layer.vcpu.nvme, self.nvme.as_deref())
            && n.disk().supports_rewind()
        {
            self.nvme_template = Some(snap.clone());
        }
        Ok((layer, console))
    }

    /// Run a [`Self::boot_fresh`] VM through the app's `$init` up to
    /// `HC_READY_FOR_REQUEST` (no snapshot is taken) and leave it parked in
    /// the request loop. Returns the flushed console output; the unflushed
    /// tail stays in the `OutputPage` until the first request turn
    /// ([`Self::take_console_tail`] drains it).
    pub fn run_to_ready(&mut self, req: &RunRequest<'_>) -> Result<String> {
        self.begin_ready(req)?;
        self.run_until_ready("$init")
    }

    /// Start $init without capturing a template, including on a volume-backed L0.
    pub fn begin_ready(&mut self, req: &RunRequest<'_>) -> Result<()> {
        self.apply_request_to_control(req, FLAG_REQUEST_LOOP)?;
        self.dirty_log_dirty = true;
        Ok(())
    }

    /// Configure guest GC heap target size, generational nursery override, and
    /// `GC_OPT_*` flags in `ControlPage` (Slot 2). Persists across
    /// `reset_to_template` calls on the same VM.
    pub fn set_gc_runtime_config(
        &mut self,
        target_heap_bytes: u64,
        nursery_bytes: u32,
        opt_flags: u32,
    ) {
        let ctrl = unsafe { &mut *(self.slot2.as_mut_ptr() as *mut ControlPage) };
        ctrl.gc_heap_target_bytes = target_heap_bytes;
        ctrl.gc_nursery_bytes = nursery_bytes;
        ctrl.gc_opt_flags = opt_flags;
    }

    /// Zero-exit guest GC telemetry published into `OutputPage` at the end of
    /// the last turn (or `L1` checkpoint).
    pub fn gc_telemetry(&self) -> GcTelemetry {
        let spsc = unsafe { ptr::read_volatile(&raw const (*(self.slot3.as_ptr() as *const OutputPage)).spsc) };
        GcTelemetry {
            nursery_used: spsc.gc_nursery_used,
            nursery_capacity: spsc.gc_nursery_capacity,
            old_used: spsc.gc_old_used,
            capacity: spsc.gc_capacity,
            minor_collections: spsc.gc_minor_collections,
            full_collections: spsc.gc_full_collections,
        }
    }

    /// The console bytes the guest has buffered but not flushed yet.
    pub fn take_console_tail(&mut self) -> Result<String> {
        let out = unsafe { &mut *(self.slot3.as_mut_ptr() as *mut OutputPage) };
        if out.console_len == 0 {
            return Ok(String::new());
        }
        let n = (out.console_len as usize).min(CONSOLE_BUF_CAP);
        let tail = String::from_utf8_lossy(&out.console[..n]).into_owned();
        out.console_len = 0;
        self.ring_host_wrote_slot3_page(0)?;
        Ok(tail)
    }

    fn run_until_ready(&mut self, what: &str) -> Result<String> {
        let mut console = String::new();
        while let Some(io) = self.step_ready(&mut console, what)? {
            self.finish_io_blocking(io)?;
        }
        Ok(console)
    }

    fn finish_io_blocking(&mut self, io: PendingNvmeIo) -> Result<()> {
        let mut pending = Some(io);
        while let Some(io) = pending {
            pending = self.resume_storage(crate::nvme_emu::block_on_pending_io(io))?;
        }
        Ok(())
    }

    /// Complete a storage wait with the vCPU stopped. Drain chained SQEs
    /// before re-entering the guest.
    pub fn resume_storage(&mut self, (meta, completion): (PendingNvmeIoMeta, PendingNvmeCompletion))
        -> Result<Option<PendingNvmeIo>>
    {
        let nvme = self.nvme.as_deref_mut().context("storage completion without NVMe")?;
        // SAFETY: the VM is exclusively borrowed and its Slot 3 mapping is live.
        let ram = unsafe { crate::nvme_emu::GuestRam::slot3(self.slot3.as_mut_ptr(), self.slot3.len()) };
        nvme.complete_pending_io(meta, completion, &ram);
        Ok(nvme.take_pending_io())
    }

    /// Run until the guest is ready (None) or needs storage.
    pub fn step_ready(&mut self, console: &mut String, what: &str) -> Result<Option<PendingNvmeIo>> {
        loop {
            match self.vcpu.run().with_context(|| format!("vcpu.run() during {what}"))? {
                VcpuExit::IoOut(HC_READY_FOR_REQUEST, _) => {
                    self.finish_ring_turn();
                    break;
                }
                exit @ (VcpuExit::IoIn(..)
                | VcpuExit::IoOut(0xcf8..=0xcff, _)
                | VcpuExit::MmioRead(..)
                | VcpuExit::MmioWrite(..)) => {
                    let ram = unsafe {
                        crate::nvme_emu::GuestRam::slot3(self.slot3.as_mut_ptr(), self.slot3.len())
                    };
                    if let Some(io) = crate::nvme_emu::service_exit_async(self.nvme.as_deref_mut(), exit, &ram)? {
                        return Ok(Some(io));
                    }
                }
                VcpuExit::IoOut(HC_HOST_CALL, data) => {
                    self.host_caps.handle_host_call(
                        decode_pio_arg(data),
                        self.slot2.as_mut_slice(),
                        self.slot3.as_slice(),
                    );
                }
                VcpuExit::IoOut(HC_CONSOLE_FLUSH, data) => {
                    let arg = decode_pio_arg(data);
                    let out = unsafe { &mut *(self.slot3.as_mut_ptr() as *mut OutputPage) };
                    let n = (arg as usize).min(CONSOLE_BUF_CAP);
                    console.push_str(&String::from_utf8_lossy(&out.console[..n]));
                    out.console_len = 0;
                }
                VcpuExit::IoOut(HC_PANIC | HC_DONE, _) => {
                    let out = unsafe { &*(self.slot3.as_ptr() as *const OutputPage) };
                    let n = (out.console_len as usize).min(CONSOLE_BUF_CAP);
                    console.push_str(&String::from_utf8_lossy(&out.console[..n]));
                    bail!("guest exited before HC_READY_FOR_REQUEST ({what}): {console}");
                }
                other => bail!("unexpected VcpuExit during {what}: {other:?}"),
            }
        }
        Ok(None)
    }

    /// Run an `L0`-restored VM directly to completion (`HC_DONE`) with zero per-app snapshot.
    pub fn run_to_completion(&mut self, req: &RunRequest<'_>) -> Result<RunReport> {
        self.apply_request_to_control(req, 0)?;
        self.resume_to_completion()
    }

    /// Resume a restored/suspended VM directly from its saved `RIP` until `HC_DONE`.
    pub fn resume_to_completion(&mut self) -> Result<RunReport> {
        let mut console = String::new();
        let mut exits = 0u32;
        self.dirty_log_dirty = true;
        let t_run = Instant::now();
        loop {
            exits += 1;
            match self.vcpu.run() {
                Ok(exit @ (VcpuExit::IoIn(..)
                | VcpuExit::IoOut(0xcf8..=0xcff, _)
                | VcpuExit::MmioRead(..)
                | VcpuExit::MmioWrite(..))) => {
                    let ram = unsafe {
                        crate::nvme_emu::GuestRam::slot3(self.slot3.as_mut_ptr(), self.slot3.len())
                    };
                    crate::nvme_emu::service_exit(self.nvme.as_deref_mut(), exit, &ram)?;
                }
                Ok(VcpuExit::IoOut(port, data)) => {
                    let arg = decode_pio_arg(data);
                    match port {
                        HC_CONSOLE_FLUSH => {
                            let out =
                                unsafe { &mut *(self.slot3.as_mut_ptr() as *mut OutputPage) };
                            let n = (arg as usize).min(CONSOLE_BUF_CAP);
                            console.push_str(&String::from_utf8_lossy(&out.console[..n]));
                            out.console_len = 0;
                        }
                        HC_HOST_CALL => {
                            self.host_caps.handle_host_call(
                                arg,
                                self.slot2.as_mut_slice(),
                                self.slot3.as_slice(),
                            );
                        }
                        HC_DONE | HC_PANIC => {
                            self.finish_ring_turn();
                            break;
                        }
                        HC_READY_FOR_REQUEST | HC_YIELD_ASYNC => {}
                        other => bail!("unexpected guest PIO port {other:#x} (arg={arg:#x})"),
                    }
                }
                Ok(VcpuExit::Hlt) => {
                    self.finish_ring_turn();
                    break;
                }
                Ok(VcpuExit::Intr) => {
                    self.vcpu.set_kvm_immediate_exit(0);
                    continue;
                }
                Err(e) if e.errno() == libc::EINTR => {
                    self.vcpu.set_kvm_immediate_exit(0);
                    continue;
                }
                Ok(VcpuExit::Shutdown) => {
                    let regs = self.vcpu.get_regs().ok();
                    let sregs = self.vcpu.get_sregs().ok();
                    bail!("guest triple-fault / shutdown: regs={regs:?} sregs={sregs:?}");
                }
                Ok(other) => bail!("unexpected VcpuExit: {other:?}"),
                Err(e) => bail!("vcpu.run() failed: {e}"),
            }
        }
        let kvm_run_micros = t_run.elapsed().as_micros() as u64;
        let out = unsafe { &*(self.slot3.as_ptr() as *const OutputPage) };
        let tail_len = (out.console_len as usize).min(CONSOLE_BUF_CAP);
        if tail_len > 0 {
            console.push_str(&String::from_utf8_lossy(&out.console[..tail_len]));
        }
        let dirty_slot3_pages = self.drain_dirty_slot3_pages().unwrap_or(0);

        Ok(RunReport {
            status: out.status,
            result_bits: out.result_bits,
            console,
            guest_heap_hwm_bytes: out.heap_hwm_bytes,
            dirty_slot3_pages,
            vm_setup_micros: 0,
            kvm_run_micros,
            deserialize_cycles: out.deserialize_cycles,
            instantiate_cycles: out.instantiate_cycles,
            call_cycles: out.call_cycles,
            trap_count: out.trap_count,
            demand_commits: out.demand_commits,
            exits,
            stage2_pages: None,
        })
    }

    /// Run until either cooperative suspend (`HC_YIELD_ASYNC`), preemptive
    /// interrupt (`SIGUSR1` + `immediate_exit`), or completion (`HC_DONE`).
    /// `on_armed` receives a [`PreemptHandle`] right before `KVM_RUN` begins.
    pub fn run_until_suspend_or_done<F>(
        &mut self,
        req: Option<&RunRequest<'_>>,
        parent_sha256: [u8; 32],
        on_armed: F,
    ) -> Result<SuspendOutcome>
    where
        F: FnOnce(PreemptHandle),
    {
        if let Some(r) = req {
            self.apply_request_to_control(r, 0)?;
        }
        // Clear the dirty log so an `L2` layer holds only this run's writes;
        // earlier (deferred) writes go to `pending_dirty_bitmap`.
        if self.slot3_dirty_log {
            self.fetch_dirty_log_into_pending()?;
        }
        self.dirty_log_dirty = true;

        let (_guard, handle) = PreemptGuard::arm(self.vcpu.immediate_exit_ptr())?;
        on_armed(handle);

        let mut console = String::new();
        let mut exits = 0u32;
        let t_run = Instant::now();
        loop {
            exits += 1;
            match self.vcpu.run() {
                Ok(exit @ (VcpuExit::IoIn(..)
                | VcpuExit::IoOut(0xcf8..=0xcff, _)
                | VcpuExit::MmioRead(..)
                | VcpuExit::MmioWrite(..))) => {
                    let ram = unsafe {
                        crate::nvme_emu::GuestRam::slot3(self.slot3.as_mut_ptr(), self.slot3.len())
                    };
                    crate::nvme_emu::service_exit(self.nvme.as_deref_mut(), exit, &ram)?;
                }
                Ok(VcpuExit::IoOut(HC_YIELD_ASYNC, _)) => {
                    self.finish_ring_turn();
                    let layer = self.capture_delta_layer(
                        SnapshotKind::L2SuspendDelta,
                        parent_sha256,
                        true,
                    )?;
                    let dirty_pages = layer.pages.len();
                    return Ok(SuspendOutcome::Suspended {
                        layer,
                        cooperative: true,
                        dirty_pages,
                        console_so_far: console,
                    });
                }
                Ok(VcpuExit::Intr) => {
                    self.vcpu.set_kvm_immediate_exit(0);
                    let layer = self.capture_delta_layer(
                        SnapshotKind::L2SuspendDelta,
                        parent_sha256,
                        false,
                    )?;
                    let dirty_pages = layer.pages.len();
                    return Ok(SuspendOutcome::Suspended {
                        layer,
                        cooperative: false,
                        dirty_pages,
                        console_so_far: console,
                    });
                }
                Err(e) if e.errno() == libc::EINTR => {
                    self.vcpu.set_kvm_immediate_exit(0);
                    let layer = self.capture_delta_layer(
                        SnapshotKind::L2SuspendDelta,
                        parent_sha256,
                        false,
                    )?;
                    let dirty_pages = layer.pages.len();
                    return Ok(SuspendOutcome::Suspended {
                        layer,
                        cooperative: false,
                        dirty_pages,
                        console_so_far: console,
                    });
                }
                Ok(VcpuExit::IoOut(HC_CONSOLE_FLUSH, data)) => {
                    let arg = decode_pio_arg(data);
                    let out = unsafe { &mut *(self.slot3.as_mut_ptr() as *mut OutputPage) };
                    let n = (arg as usize).min(CONSOLE_BUF_CAP);
                    console.push_str(&String::from_utf8_lossy(&out.console[..n]));
                    out.console_len = 0;
                }
                Ok(VcpuExit::IoOut(HC_HOST_CALL, data)) => {
                    self.host_caps.handle_host_call(
                        decode_pio_arg(data),
                        self.slot2.as_mut_slice(),
                        self.slot3.as_slice(),
                    );
                }
                Ok(VcpuExit::IoOut(HC_DONE | HC_PANIC, _)) | Ok(VcpuExit::Hlt) => {
                    self.finish_ring_turn();
                    let kvm_run_micros = t_run.elapsed().as_micros() as u64;
                    let out = unsafe { &*(self.slot3.as_ptr() as *const OutputPage) };
                    let tail_len = (out.console_len as usize).min(CONSOLE_BUF_CAP);
                    if tail_len > 0 {
                        console.push_str(&String::from_utf8_lossy(&out.console[..tail_len]));
                    }
                    let dirty_slot3_pages = self.drain_dirty_slot3_pages().unwrap_or(0);
                    return Ok(SuspendOutcome::Completed(RunReport {
                        status: out.status,
                        result_bits: out.result_bits,
                        console,
                        guest_heap_hwm_bytes: out.heap_hwm_bytes,
                        dirty_slot3_pages,
                        vm_setup_micros: 0,
                        kvm_run_micros,
                        deserialize_cycles: out.deserialize_cycles,
                        instantiate_cycles: out.instantiate_cycles,
                        call_cycles: out.call_cycles,
                        trap_count: out.trap_count,
                        demand_commits: out.demand_commits,
                        exits,
                        stage2_pages: None,
                    }));
                }
                Ok(other) => bail!("unexpected VcpuExit in run_until_suspend_or_done: {other:?}"),
                Err(e) => bail!("vcpu.run() failed: {e}"),
            }
        }
    }

    /// Serve one synchronous request turn over zero-copy Slot 2 `SLOT2_INGRESS_GPA`
    /// -> Slot 3 `OutputPage` in **1 `VMEXIT`** (`HC_HTTP_RESPONSE`).
    ///
    /// Streamed (`HC_HTTP_STREAM_CHUNK`) and `B`-framed binary responses are
    /// folded back into classic `STATUS\nname\tvalue\n\nbody` text; body bytes
    /// that are not UTF-8 become U+FFFD here; use
    /// [`Self::serve_request_streaming`] for lossless bytes. Guest `fetch()`
    /// yields get a network error (no fetch handler).
    pub fn serve_request(&mut self, ingress: &[u8]) -> Result<RequestReport> {
        let mut collected = CollectedResponse::default();
        let rep = self.serve_request_streaming(ingress, None, &mut |ev| collected.push(ev))?;
        Ok(RequestReport {
            response: collected.into_string(),
            kvm_run_micros: rep.kvm_run_micros,
            call_cycles: rep.call_cycles,
            dirty_slot3_pages: 0,
            exits: rep.exits,
        })
    }

    /// Serve one request turn, delivering the response as [`HttpStreamEvent`]s
    /// while the guest produces it: `Head` + `Body` chunks arrive over
    /// `HC_HTTP_STREAM_CHUNK` exits (byte bodies, `ReadableStream`/SSE bodies,
    /// text over `CONSOLE_BUF_CAP`) before the turn completes. Small text
    /// replies stay one console `Buffered` event (1 `VMEXIT`).
    ///
    /// Guest outbound `fetch()` yields (`HC_YIELD_ASYNC`) call `fetch`
    /// (`None` reply or handler = network error) and resume the same turn.
    pub fn serve_request_streaming(
        &mut self,
        ingress: &[u8],
        fetch: Option<&mut FetchHandlerFn<'_>>,
        on_event: &mut dyn FnMut(HttpStreamEvent<'_>),
    ) -> Result<StreamTurnReport> {
        self.begin_http(ingress)?;
        self.run_request_turn(fetch, on_event)
    }

    /// Borrow the first `len` bytes of Slot 4's shared egress slab.
    #[inline]
    pub fn slot4_slice(&self, len: usize) -> &[u8] {
        let n = len.min(self.slot4.len());
        &self.slot4.as_slice()[..n]
    }

    /// Post one request before calling `step_http`. Ingress is copied once.
    pub fn begin_http(&mut self, ingress: &[u8]) -> Result<()> {
        ensure!(
            ingress.len() <= SLOT2_INGRESS_MAX_LEN as usize,
            "ingress payload ({} B) exceeds the Slot 2 ingress window ({} B)",
            ingress.len(),
            SLOT2_INGRESS_MAX_LEN
        );
        self.request_seq = self.request_seq.wrapping_add(1);
        {
            let s2 = self.slot2.as_mut_slice();
            let off = PAGE_SIZE as usize;
            s2[off..off + ingress.len()].copy_from_slice(ingress);
            self.last_ingress_len = self.last_ingress_len.max(ingress.len());
            let ctrl = unsafe { &mut *(self.slot2.as_mut_ptr() as *mut ControlPage) };
            ctrl.ingress_len = ingress.len() as u32;
            ctrl.request_id = self.request_seq;
            ctrl.flags = FLAG_REQUEST_LOOP
                | FLAG_SLOT4_EGRESS
                | self.vm.control_flags()
                | if self.nvme.is_some() { FLAG_RING0_NVME } else { 0 };
        }
        self.dirty_log_dirty = true;
        Ok(())
    }

    /// Encode one request or batch directly into Slot 2's ingress window
    /// (`0..SLOT2_INGRESS_MAX_LEN`) without an intermediate host `Vec` copy.
    /// `encode` returns `Ok(len)` on success, or `Err(written_high_water)` if
    /// the request would not fit (leaving the VM untouched while recording any
    /// touched prefix for hygiene zeroing).
    pub fn begin_http_write<F>(&mut self, encode: F) -> Result<bool>
    where
        F: FnOnce(&mut [u8]) -> std::result::Result<usize, usize>,
    {
        let off = PAGE_SIZE as usize;
        let max = SLOT2_INGRESS_MAX_LEN as usize;
        let s2 = self.slot2.as_mut_slice();
        let len = match encode(&mut s2[off..off + max]) {
            Ok(len) => len,
            Err(written) => {
                self.last_ingress_len = self.last_ingress_len.max(written.min(max));
                return Ok(false);
            }
        };
        ensure!(
            len <= max,
            "ingress payload ({len} B) exceeds the Slot 2 ingress window ({max} B)"
        );
        self.request_seq = self.request_seq.wrapping_add(1);
        self.last_ingress_len = self.last_ingress_len.max(len);
        let ctrl = unsafe { &mut *(self.slot2.as_mut_ptr() as *mut ControlPage) };
        ctrl.ingress_len = len as u32;
        ctrl.request_id = self.request_seq;
        ctrl.flags = FLAG_REQUEST_LOOP
            | FLAG_SLOT4_EGRESS
            | self.vm.control_flags()
            | if self.nvme.is_some() { FLAG_RING0_NVME } else { 0 };
        self.dirty_log_dirty = true;
        Ok(true)
    }

    /// Resume a request turn that the guest handed off from the SPSC ring
    /// (its `\0H` marker reply; see `docs/unikernel-http-streaming.md`) after
    /// [`Self::serve_spsc`] detached. Same events as
    /// [`Self::serve_request_streaming`]; no new ingress is posted.
    pub fn continue_request_streaming(
        &mut self,
        fetch: Option<&mut FetchHandlerFn<'_>>,
        on_event: &mut dyn FnMut(HttpStreamEvent<'_>),
    ) -> Result<StreamTurnReport> {
        {
            let ctrl = unsafe { &mut *(self.slot2.as_mut_ptr() as *mut ControlPage) };
            ctrl.flags = FLAG_REQUEST_LOOP
                | FLAG_SLOT4_EGRESS
                | self.vm.control_flags()
                | if self.nvme.is_some() { FLAG_RING0_NVME } else { 0 };
        }
        self.run_request_turn(fetch, on_event)
    }

    fn run_request_turn(
        &mut self,
        mut fetch: Option<&mut FetchHandlerFn<'_>>,
        on_event: &mut dyn FnMut(HttpStreamEvent<'_>),
    ) -> Result<StreamTurnReport> {
        let mut turn = HttpTurn::default();
        let t0 = Instant::now();
        loop {
            match self.step_http(&mut turn, &mut |event| { on_event(event); true })? {
                HttpStep::Storage(io) => self.finish_io_blocking(io)?,
                HttpStep::Fetch(req) => {
                    let id = req.fetch_id;
                    let reply = fetch.as_deref_mut().and_then(|f| f(req));
                    self.resume_http_fetch(id, reply.as_ref())?;
                }
                HttpStep::Backpressure => unreachable!(),
                HttpStep::Done => break,
            }
        }
        if !turn.report.streamed {
            let slice = if turn.slot4_len > 0 {
                self.slot4_slice(turn.slot4_len)
            } else {
                &turn.console
            };
            on_event(HttpStreamEvent::Buffered(slice));
        }
        turn.report.kvm_run_micros = t0.elapsed().as_micros() as u64;
        Ok(turn.report)
    }

    pub fn resume_http_fetch(&mut self, id: u64, reply: Option<&crate::host_capabilities::FetchResponseSpec>) -> Result<()> {
        // Oversized for Slot 2: the guest sees a network error.
        crate::host_capabilities::stage_async_fetch_response(self, id, reply)
            .or_else(|_| crate::host_capabilities::stage_async_fetch_response(self, id, None))
    }

    /// Run a binary-safe turn until completion or a wait. An event callback
    /// returning false pauses after the current descriptor (including EOF).
    /// Flat bytes stay in the turn so the caller can take the Vec directly.
    pub fn step_http(
        &mut self,
        turn: &mut HttpTurn,
        on_event: &mut dyn FnMut(HttpStreamEvent<'_>) -> bool,
    ) -> Result<HttpStep> {
        let HttpTurn {
            console,
            report,
            slot4_len,
            slot4_binary,
        } = turn;
        self.dirty_log_dirty = true;
        loop {
            report.exits += 1;
            match self.vcpu.run().context("vcpu.run() in serve_request")? {
                exit @ (VcpuExit::IoIn(..)
                | VcpuExit::IoOut(0xcf8..=0xcff, _)
                | VcpuExit::MmioRead(..)
                | VcpuExit::MmioWrite(..)) => {
                    let ram = unsafe {
                        crate::nvme_emu::GuestRam::slot3(self.slot3.as_mut_ptr(), self.slot3.len())
                    };
                    if let Some(io) = crate::nvme_emu::service_exit_async(self.nvme.as_deref_mut(), exit, &ram)? {
                        return Ok(HttpStep::Storage(io));
                    }
                }
                VcpuExit::IoOut(HC_HTTP_RESPONSE, data) => {
                    let arg = decode_pio_arg(data);
                    let out = unsafe { &mut *(self.slot3.as_mut_ptr() as *mut OutputPage) };
                    if (arg & HTTP_RESP_FLAG_SLOT4) != 0 {
                        let n = ((arg & HTTP_RESP_LEN_MASK) as usize).min(self.slot4.len());
                        *slot4_len = n;
                        *slot4_binary = (arg & HTTP_RESP_FLAG_BINARY_FRAME) != 0;
                        if n > 0 {
                            self.last_slot4_len = self.last_slot4_len.max(n);
                            self.slot4_touched = true;
                        }
                    } else {
                        let n = ((arg & HTTP_RESP_LEN_MASK) as usize).min(CONSOLE_BUF_CAP);
                        console.extend_from_slice(&out.console[..n]);
                    }
                    out.console_len = 0;
                    self.finish_ring_turn();
                    break;
                }
                VcpuExit::IoOut(HC_HTTP_STREAM_CHUNK, data) => {
                    let mut ready = true;
                    let desc_gpa = decode_pio_arg(data);
                    report.stream_chunks += 1;
                    report.streamed = true;
                    let slot3 = self.slot3.as_slice();
                    let desc = read_stream_desc(slot3, desc_gpa)?;
                    if desc.flags & HTTP_STREAM_FLAG_HEAD != 0 {
                        let headers = slot3_range(slot3, desc.headers_gpa, desc.headers_len)?;
                        ready &= on_event(HttpStreamEvent::Head {
                            status: u16::try_from(desc.status).unwrap_or(500),
                            headers,
                        });
                    }
                    if desc.flags & HTTP_STREAM_FLAG_BODY != 0 && desc.body_len > 0 {
                        let body = slot3_range(slot3, desc.body_gpa, desc.body_len)?;
                        report.body_bytes += body.len() as u64;
                        ready &= on_event(HttpStreamEvent::Body(body));
                    }
                    if desc.flags & HTTP_STREAM_FLAG_ERROR != 0 {
                        ready &= on_event(HttpStreamEvent::Error);
                    } else if desc.flags & HTTP_STREAM_FLAG_EOF != 0 {
                        ready &= on_event(HttpStreamEvent::Eof);
                    }
                    if !ready {
                        self.finish_ring_turn();
                        return Ok(HttpStep::Backpressure);
                    }
                }
                VcpuExit::IoOut(HC_YIELD_ASYNC, data) => {
                    let arg = decode_pio_arg(data);
                    if let Some(req) =
                        crate::host_capabilities::extract_async_fetch_from_slot3(arg, self.slot3.as_slice())?
                    {
                        report.fetches += 1;
                        self.finish_ring_turn();
                        return Ok(HttpStep::Fetch(req));
                    }
                }
                VcpuExit::IoOut(HC_CONSOLE_FLUSH, data) => {
                    let arg = decode_pio_arg(data);
                    let out = unsafe { &mut *(self.slot3.as_mut_ptr() as *mut OutputPage) };
                    let n = (arg as usize).min(CONSOLE_BUF_CAP);
                    console.extend_from_slice(&out.console[..n]);
                    out.console_len = 0;
                }
                VcpuExit::IoOut(HC_HOST_CALL, data) => {
                    self.host_caps.handle_host_call(
                        decode_pio_arg(data),
                        self.slot2.as_mut_slice(),
                        self.slot3.as_slice(),
                    );
                }
                VcpuExit::IoOut(HC_PANIC | HC_DONE, _) => {
                    let out = unsafe { &*(self.slot3.as_ptr() as *const OutputPage) };
                    let n = (out.console_len as usize).min(CONSOLE_BUF_CAP);
                    console.extend_from_slice(&out.console[..n]);
                    bail!(
                        "guest crashed/exited during serve_request: {}",
                        String::from_utf8_lossy(console)
                    );
                }
                other => bail!("unexpected VcpuExit in serve_request: {other:?}"),
            }
        }
        let out = unsafe { &*(self.slot3.as_ptr() as *const OutputPage) };
        report.call_cycles = out.call_cycles;
        report.guest_heap_hwm_bytes = out.heap_hwm_bytes;
        // The Slot 3 dirty log is NOT fetched here: KVM's bitmap keeps
        // accumulating across turns until `reset_to_template` / `hot_swap_*` /
        // `drain_dirty_slot3_pages` reads it. Fetching it per turn costs one
        // `KVM_GET_DIRTY_LOG` and re-write-protects every dirtied page, so the
        // next turn takes a stage-2 write fault on each of them again.
        if !report.streamed && !*slot4_binary {
            let raw: &[u8] = if *slot4_len > 0 {
                &self.slot4.as_slice()[..*slot4_len]
            } else {
                console.as_slice()
            };
            if let Some((status, headers, body)) = split_binary_egress(raw) {
                on_event(HttpStreamEvent::Head { status, headers });
                if !body.is_empty() {
                    report.body_bytes += body.len() as u64;
                    on_event(HttpStreamEvent::Body(body));
                }
                on_event(HttpStreamEvent::Eof);
                report.streamed = true;
                *slot4_len = 0;
            }
        }
        Ok(HttpStep::Done)
    }

    /// [`Self::serve_request`] plus a dirty-log drain, so `dirty_slot3_pages`
    /// reports the Slot 3 pages dirtied since the previous drain (this turn,
    /// plus any earlier `serve_request` turns that were not measured). Costs
    /// one `KVM_GET_DIRTY_LOG` and re-write-protects the reported pages.
    pub fn serve_request_measuring_dirty(&mut self, ingress: &[u8]) -> Result<RequestReport> {
        let mut rep = self.serve_request(ingress)?;
        rep.dirty_slot3_pages = self.drain_dirty_slot3_pages()?;
        Ok(rep)
    }

    /// Fetch-and-clear KVM's Slot 3 dirty log into `pending_dirty_bitmap`
    /// (consumed by the next reset / hot-swap) and return the number of pages
    /// dirtied since the previous fetch. Returns `0` without an ioctl when
    /// nothing ran since then or Slot 3 has no dirty logging (`FullCompute2M`).
    ///
    /// On the ring the module's log is not cleared between drains, so a page
    /// counts once per reset.
    pub fn drain_dirty_slot3_pages(&mut self) -> Result<usize> {
        if self.ring_template.has_kernel_template() {
            if !self.dirty_log_dirty {
                return Ok(0);
            }
            self.dirty_log_dirty = false;
            let count = |b: &[u64]| b.iter().map(|w| w.count_ones() as usize).sum::<usize>();
            let before = count(&self.pending_dirty_bitmap);
            if matches!(self.ring_template, RingTemplate::Armed(_)) {
                // On an exact template, the module's log only grows until the
                // next reset (no device DMA on the ring), so it is read over
                // the pending bitmap in place with zero allocations.
                ensure!(
                    self.vm
                        .ring_dirty_log_into(3, &mut self.pending_dirty_bitmap, false)?,
                    "the ring module has no Slot 3 dirty log"
                );
            } else {
                let words = self.pending_dirty_bitmap.len();
                if self.ring_dirty_scratch.len() != words {
                    self.ring_dirty_scratch.resize(words, 0);
                }
                ensure!(
                    self.vm
                        .ring_dirty_log_into(3, &mut self.ring_dirty_scratch, false)?,
                    "the ring module has no Slot 3 dirty log"
                );
                for (acc, &w) in self
                    .pending_dirty_bitmap
                    .iter_mut()
                    .zip(&self.ring_dirty_scratch)
                {
                    *acc |= w;
                }
                if self.ring_private_pages.len() == words {
                    for (priv_w, &w) in self
                        .ring_private_pages
                        .iter_mut()
                        .zip(&self.ring_dirty_scratch)
                    {
                        *priv_w |= w;
                    }
                }
            }
            return Ok(count(&self.pending_dirty_bitmap).saturating_sub(before));
        }
        if !self.slot3_dirty_log || !self.dirty_log_dirty {
            return Ok(0);
        }
        let dirty_bitmap = self.fetch_dirty_log_into_pending()?;
        Ok(dirty_bitmap.iter().map(|w| w.count_ones() as usize).sum())
    }

    /// `KVM_GET_DIRTY_LOG` on Slot 3 (which clears KVM's bitmap), OR-ed into
    /// `pending_dirty_bitmap`. Every Slot 3 dirty-log fetch goes through here
    /// so no dirtied page is lost before the next reset.
    fn fetch_dirty_log_into_pending(&mut self) -> Result<Vec<u64>> {
        let mut dirty_bitmap = self
            .vm
            .get_dirty_log(3, self.slot3_len)
            .context("KVM_GET_DIRTY_LOG on Slot 3")?;
        // Device DMA writes bypass KVM's dirty log.
        if let Some(n) = self.nvme.as_deref_mut() {
            n.take_dma_dirty_into(&mut dirty_bitmap);
        }
        self.dirty_log_dirty = false;
        for (acc, &w) in self.pending_dirty_bitmap.iter_mut().zip(&dirty_bitmap) {
            *acc |= w;
        }
        Ok(dirty_bitmap)
    }

    /// Stateless fast delta reset: restore ONLY the 4 KiB pages dirtied during
    /// the last request from `template`'s clean view + reset vCPU registers +
    /// bump `resume_generation` and `rng_seed` in `< 20 µs`.
    ///
    /// With a registered NVMe template ([`Self::nvme_template`]) the NVMe
    /// controller and its storage backend are rewound to it as well
    /// (unflushed writes dropped, backend rewound to the template's durable
    /// token), so a failed or finished turn leaves no trace on disk either.
    pub fn reset_to_template(
        &mut self,
        template: &MaterializedSnapshot,
        new_rng_seed: [u64; 4],
    ) -> Result<usize> {
        if let Some(snap) = self.nvme_template.clone() {
            self.rewind_nvme(&snap)?;
        }
        self.reset_slot3_and_vcpu(template, new_rng_seed)
    }

    /// [`Self::reset_to_template`] rewinding NVMe to an explicit checkpoint
    /// `nvme` instead of the registered template.
    pub fn reset_to_template_with_nvme(
        &mut self,
        template: &MaterializedSnapshot,
        new_rng_seed: [u64; 4],
        nvme: &NvmeDeviceSnapshot,
    ) -> Result<usize> {
        self.rewind_nvme(nvme)?;
        self.reset_slot3_and_vcpu(template, new_rng_seed)
    }

    fn rewind_nvme(&mut self, snap: &NvmeDeviceSnapshot) -> Result<()> {
        let Some(n) = self.nvme.as_deref_mut() else {
            bail!("NVMe rewind requested but no NVMe controller is attached");
        };
        // Pages the device DMA'd this turn must still be reset.
        n.take_dma_dirty_into(&mut self.pending_dirty_bitmap);
        n.rewind_to_snapshot(snap)
    }

    fn reset_slot3_and_vcpu(
        &mut self,
        template: &MaterializedSnapshot,
        new_rng_seed: [u64; 4],
    ) -> Result<usize> {
        if self.vm.is_ring() {
            return self.reset_ring_slot3_and_vcpu(template, new_rng_seed);
        }
        self.drain_dirty_log_into_pending()?;
        let clean = template.clean_slice();
        let dst = self.slot3.as_mut_slice();
        let mut reset_pages = 0usize;
        for (word_idx, slot) in self.pending_dirty_bitmap.iter_mut().enumerate() {
            let mut w = *slot;
            *slot = 0;
            while w != 0 {
                let bit = w.trailing_zeros() as usize;
                let page_idx = word_idx * 64 + bit;
                let off = page_idx * PAGE_SIZE as usize;
                if off + PAGE_SIZE as usize <= self.slot3_len {
                    dst[off..off + PAGE_SIZE as usize]
                        .copy_from_slice(&clean[off..off + PAGE_SIZE as usize]);
                    reset_pages += 1;
                }
                w &= w - 1;
            }
        }
        let slot0 = self.slot0();
        template.top_vcpu.apply_to_guest(&mut self.vcpu, slot0)?;
        self.host_caps.reset(self.slot2.as_mut_slice());
        self.sync_control_wasi_cap();
        self.reset_spsc_ring()?;
        self.resume_generation = self.resume_generation.wrapping_add(1);
        let ctrl = unsafe { &mut *(self.slot2.as_mut_ptr() as *mut ControlPage) };
        ctrl.resume_generation = self.resume_generation;
        ctrl.rng_seed = seed_or_fresh(new_rng_seed);
        ctrl.wall_clock_ns = now_wall_ns();
        ctrl.ring_inval_gva = 0;
        ctrl.ring_inval_pages = 0;
        Ok(reset_pages)
    }

    /// Lazily initialize the ring in-place hot-swap tracking bitmaps so idle
    /// VMs that never hot-swap pay zero extra memory.
    fn ensure_ring_hotswap_bitmaps(&mut self) {
        let words = self.pending_dirty_bitmap.len();
        if self.ring_private_pages.len() != words {
            self.ring_private_pages.resize(words, 0);
        }
        if self.ring_dirty_scratch.len() != words {
            self.ring_dirty_scratch.resize(words, 0);
        }
        if self.ring_guest_pt_bitmap.len() != words {
            self.ring_guest_pt_bitmap.resize(words, 0);
            collect_guest_pt_pages_into(
                self.slot3.as_slice(),
                &mut self.ring_guest_pt_bitmap,
                &mut self.ring_guest_pt_pages,
            );
        }
    }

    /// Issue contiguous `OFFSCRIPT_RING_INVAL_RANGE` calls covering every set
    /// bit in `self.ring_dirty_scratch` (Slot 3 GPA runs).
    fn ring_inval_slot3_bitmap(&self) -> Result<()> {
        let total_pages = self.slot3_len / PAGE_SIZE as usize;
        let mut run_start: Option<usize> = None;
        for (word_idx, &word) in self.ring_dirty_scratch.iter().enumerate() {
            let base = word_idx * 64;
            if word == 0 {
                if let Some(start) = run_start.take() {
                    let end = base.min(total_pages);
                    if end > start {
                        self.vm.inval_gva_range(
                            SLOT3_GPA + (start as u64) * PAGE_SIZE,
                            ((end - start) as u64) * PAGE_SIZE,
                        )?;
                    }
                }
                continue;
            }
            if word == !0u64 {
                if run_start.is_none() {
                    run_start = Some(base);
                }
                continue;
            }
            for bit in 0..64 {
                let page_idx = base + bit;
                if page_idx >= total_pages {
                    break;
                }
                if (word & (1u64 << bit)) != 0 {
                    if run_start.is_none() {
                        run_start = Some(page_idx);
                    }
                } else if let Some(start) = run_start.take() {
                    self.vm.inval_gva_range(
                        SLOT3_GPA + (start as u64) * PAGE_SIZE,
                        ((page_idx - start) as u64) * PAGE_SIZE,
                    )?;
                }
            }
        }
        if let Some(start) = run_start
            && total_pages > start
        {
            self.vm.inval_gva_range(
                SLOT3_GPA + (start as u64) * PAGE_SIZE,
                ((total_pages - start) as u64) * PAGE_SIZE,
            )?;
        }
        Ok(())
    }

    /// Apply the minimal ring invalidation required after an in-place reset or
    /// cross-tenant swap:
    /// - `need_full_inval` (e.g. Slot 1 VMA replaced): full `INVAL_RANGE(all)`.
    /// - Otherwise, when Mode-B surgical `INVAL_RANGE` is supported (v3 `.ko`
    ///   or `ring-emu`, or during the one-shot probe on `/dev/offscript-ring`):
    ///   invalidate only contiguous `newly_private` Slot 3 GPA runs (recorded
    ///   in `self.ring_dirty_scratch`) and/or `pt_tracker`'s changed high GVA
    ///   ranges, keeping Slot 0's 2 MiB leaves and untouched Slot 3 pages warm.
    /// - On v2 `/dev/offscript-ring` (`Some(false)`): use `backing_changed()`
    ///   if any Slot 3 page became newly private, or `guest_pt_changed()`
    ///   (`SET_GUEST_PML4`, which keeps `t->pages` pinned) if only guest PTs
    ///   changed.
    fn finish_ring_in_place_inval(
        &mut self,
        need_full_inval: bool,
        has_newly_private: bool,
        pt_tracker: &PtInvalTracker,
        allow_guest_slot1_invlpg: bool,
    ) -> Result<()> {
        {
            let ctrl = unsafe { &mut *(self.slot2.as_mut_ptr() as *mut ControlPage) };
            ctrl.ring_inval_gva = 0;
            ctrl.ring_inval_pages = 0;
        }
        if need_full_inval {
            self.ring_surgical_probe = None;
            self.ring_slot0_warm = false;
            return self.vm.backing_changed();
        }
        let slot1_narrow = pt_tracker.slot1_narrow_range();
        let guest_handles_slot1 = allow_guest_slot1_invlpg && slot1_narrow.is_some();
        let need_host_pt =
            pt_tracker.has_host_ranges() || (slot1_narrow.is_some() && !allow_guest_slot1_invlpg);

        let write_guest_slot1_inval = |slot2: &mut HostMapping| {
            if guest_handles_slot1
                && let Some((gva, pages)) = slot1_narrow
            {
                let ctrl = unsafe { &mut *(slot2.as_mut_ptr() as *mut ControlPage) };
                ctrl.ring_inval_gva = gva;
                ctrl.ring_inval_pages = pages;
            }
        };

        if !has_newly_private && !need_host_pt {
            write_guest_slot1_inval(&mut self.slot2);
            return Ok(());
        }
        let host_pt_surgical = !need_host_pt
            || (pt_tracker.host_surgical_safe()
                && !(slot1_narrow.is_some() && !allow_guest_slot1_invlpg));
        match self.vm.surgical_mode_b_inval() {
            Some(true) => {
                if has_newly_private {
                    self.ring_inval_slot3_bitmap()?;
                }
                if need_host_pt {
                    if host_pt_surgical {
                        for &(lo, hi) in &pt_tracker.ranges[..pt_tracker.len] {
                            self.vm.inval_gva_range(lo, hi - lo)?;
                        }
                        write_guest_slot1_inval(&mut self.slot2);
                    } else {
                        self.ring_surgical_probe = None;
                        self.ring_slot0_warm = false;
                        self.vm.guest_pt_changed()?;
                    }
                } else {
                    write_guest_slot1_inval(&mut self.slot2);
                }
                Ok(())
            }
            Some(false) => {
                self.ring_surgical_probe = None;
                self.ring_slot0_warm = false;
                if has_newly_private {
                    self.vm.backing_changed()
                } else {
                    self.vm.guest_pt_changed()
                }
            }
            None => {
                let counts = self.vcpu.ring_hw_pf_counts();
                if host_pt_surgical && self.ring_slot0_warm && counts.is_some_and(|(_, m2)| m2 > 0)
                {
                    self.ring_surgical_probe = counts;
                    if has_newly_private {
                        self.ring_inval_slot3_bitmap()?;
                    }
                    if need_host_pt {
                        for &(lo, hi) in &pt_tracker.ranges[..pt_tracker.len] {
                            self.vm.inval_gva_range(lo, hi - lo)?;
                        }
                    }
                    write_guest_slot1_inval(&mut self.slot2);
                    Ok(())
                } else {
                    self.ring_surgical_probe = None;
                    self.ring_slot0_warm = false;
                    if has_newly_private {
                        self.vm.backing_changed()
                    } else {
                        self.vm.guest_pt_changed()
                    }
                }
            }
        }
    }

    /// Fetch and clear the ring module's Slot 3 dirty log (write-protecting
    /// dirty leaves while keeping `Slot 0` and clean `L0` pages warm), OR-ing
    /// reported pages into both `pending_dirty_bitmap` and `ring_private_pages`
    /// (every logged dirty page is guaranteed to be pinned as `ps->wpage`).
    fn ring_drain_dirty_clear_into_pending(&mut self) -> Result<()> {
        self.ensure_ring_hotswap_bitmaps();
        if self.dirty_log_dirty {
            ensure!(
                self.vm
                    .ring_dirty_log_into(3, &mut self.ring_dirty_scratch, true)?,
                "the ring module has no Slot 3 dirty log"
            );
            self.dirty_log_dirty = false;
            for ((pending, priv_w), &w) in self
                .pending_dirty_bitmap
                .iter_mut()
                .zip(self.ring_private_pages.iter_mut())
                .zip(&self.ring_dirty_scratch)
            {
                *pending |= w;
                *priv_w |= w;
            }
        }
        Ok(())
    }

    /// [`Self::reset_slot3_and_vcpu`] on the ring. With `template` attached
    /// to the module ([`Self::ring_template_dirty_reset`]) one
    /// `OFFSCRIPT_RING_RESET_DIRTY` copies the template back over the pages
    /// the guest dirtied and write-protects them; every other page stays
    /// mapped. When the shell is in `ArmedDelta` mode on the same `L0` base
    /// (e.g. after a zero-remap cross-tenant hot-swap), drains the dirty log
    /// with `OFFSCRIPT_RING_DIRTY_CLEAR` and restores only the dirty/delta
    /// pages in place. Otherwise [`Self::ring_reload_slot3`] discards every
    /// private page and the next run re-faults from the template. Returns the
    /// pages restored (0 for a reload).
    fn reset_ring_slot3_and_vcpu(
        &mut self,
        template: &MaterializedSnapshot,
        new_rng_seed: [u64; 4],
    ) -> Result<usize> {
        ensure!(
            template.slot3_len == self.slot3_len,
            "reset template Slot 3 is {} bytes, the VM's is {}",
            template.slot3_len,
            self.slot3_len
        );
        let mut has_newly_private = false;
        let mut pt_tracker = PtInvalTracker::default();
        let reset_pages = if self.ring_template.is(template)
            && !self.slot3_private
            && self.slot3_memfd == template.memfd()
        {
            self.pending_dirty_bitmap.fill(0);
            self.dirty_log_dirty = false;
            self.vm.reset_dirty(3, 0)? as usize
        } else if self.ring_template.has_kernel_template()
            && !self.slot3_private
            && self.base_l0_hash == template.base_l0_hash
            && (template.slot1_sha256 == [0u8; 32] || template.slot1_sha256 == self.slot1_sha256)
        {
            self.ring_drain_dirty_clear_into_pending()?;
            let clean = template.clean_slice();
            let dst = self.slot3.as_mut_slice();
            let mut count = 0usize;
            for word_idx in 0..self.diverged_from_l0_bitmap.len() {
                let prev = self.diverged_from_l0_bitmap[word_idx];
                let dirty = self.pending_dirty_bitmap[word_idx];
                let next = template.delta_page_bitmap[word_idx];
                self.pending_dirty_bitmap[word_idx] = 0;
                self.diverged_from_l0_bitmap[word_idx] = next;
                let to_write = if prev == next {
                    dirty
                } else {
                    prev | dirty | next
                };
                if to_write == 0 {
                    continue;
                }
                let newly_private = to_write & !self.ring_private_pages[word_idx];
                if newly_private != 0 {
                    if !has_newly_private {
                        self.ring_dirty_scratch.fill(0);
                        has_newly_private = true;
                    }
                    self.ring_private_pages[word_idx] |= newly_private;
                    self.ring_dirty_scratch[word_idx] |= newly_private;
                }
                let pt_mask = self.ring_guest_pt_bitmap[word_idx];
                let mut w = to_write;
                while w != 0 {
                    let bit = w.trailing_zeros() as usize;
                    let page_idx = word_idx * 64 + bit;
                    let off = page_idx * PAGE_SIZE as usize;
                    if off + PAGE_SIZE as usize <= self.slot3_len {
                        let src_page = &clean[off..off + PAGE_SIZE as usize];
                        let dst_page = &mut dst[off..off + PAGE_SIZE as usize];
                        if (pt_mask & (1u64 << bit)) != 0 && dst_page != src_page {
                            pt_tracker.record_changed_page(
                                page_idx,
                                dst_page,
                                src_page,
                                &self.ring_guest_pt_pages,
                            );
                        }
                        dst_page.copy_from_slice(src_page);
                        count += 1;
                    }
                    w &= w - 1;
                }
            }
            if pt_tracker.dir_changed {
                collect_guest_pt_pages_into(
                    self.slot3.as_slice(),
                    &mut self.ring_guest_pt_bitmap,
                    &mut self.ring_guest_pt_pages,
                );
            }
            self.ring_template.demote_to_delta();
            count
        } else {
            self.ring_reload_slot3(template)?;
            self.pending_dirty_bitmap.fill(0);
            self.dirty_log_dirty = false;
            0
        };
        let slot0 = self.slot0();
        template.top_vcpu.apply_to_guest(&mut self.vcpu, slot0)?;
        self.host_caps.reset(self.slot2.as_mut_slice());
        self.sync_control_wasi_cap();
        self.reset_spsc_ring()?;
        self.resume_generation = self.resume_generation.wrapping_add(1);
        let ctrl = unsafe { &mut *(self.slot2.as_mut_ptr() as *mut ControlPage) };
        ctrl.resume_generation = self.resume_generation;
        ctrl.rng_seed = seed_or_fresh(new_rng_seed);
        ctrl.wall_clock_ns = now_wall_ns();
        self.finish_ring_in_place_inval(false, has_newly_private, &pt_tracker, false)?;
        Ok(reset_pages)
    }

    /// Ring Slot 3 back to exactly `template`: unpin and forget the dirty
    /// pages of an attached template (`OFFSCRIPT_RING_RESET_RECLAIM`),
    /// discard the private pages (`MADV_DONTNEED`, or a `MAP_FIXED` remap
    /// onto another template's `memfd`), attach `template` if the module
    /// supports it, and drop every mapping (`INVAL_RANGE`).
    fn ring_reload_slot3(&mut self, template: &MaterializedSnapshot) -> Result<()> {
        ensure!(
            template.slot3_len == self.slot3_len,
            "reset template Slot 3 is {} bytes, the VM's is {}",
            template.slot3_len,
            self.slot3_len
        );
        let attached_any = self.ring_template.has_kernel_template();
        let attached_same_view = self.ring_template.is_same_view(template);
        if attached_any {
            self.vm.reset_dirty(3, OFFSCRIPT_RING_RESET_RECLAIM)?;
        }
        let same_backing = !self.slot3_private && self.slot3_memfd == template.memfd();
        if same_backing {
            madvise_dontneed(&self.slot3)?;
        } else {
            template.remap_cow_fixed(self.slot3.as_mut_ptr(), self.slot3_len)?;
            self.slot3_memfd = template.memfd();
        }
        self.base_l0_hash = template.base_l0_hash;
        self.diverged_from_l0_bitmap
            .copy_from_slice(&template.delta_page_bitmap);
        self.ring_private_pages.fill(0);
        if attached_same_view {
            self.ring_template = RingTemplate::Armed(Arc::clone(template.template_view()));
        } else if !matches!(self.ring_template, RingTemplate::Unavailable) {
            if self
                .vm
                .set_slot_template(3, Some(template.template_view()))?
            {
                self.ring_template = RingTemplate::Armed(Arc::clone(template.template_view()));
                // Forget pages logged before this template was attached.
                self.vm.reset_dirty(3, OFFSCRIPT_RING_RESET_RECLAIM)?;
            } else {
                self.ring_template = RingTemplate::Unavailable;
            }
        }
        if !self.ring_guest_pt_bitmap.is_empty() {
            // Read from `template.clean_slice()` (already mapped) rather than
            // `self.slot3` right after `MADV_DONTNEED`, avoiding minor faults.
            collect_guest_pt_pages_into(
                template.clean_slice(),
                &mut self.ring_guest_pt_bitmap,
                &mut self.ring_guest_pt_pages,
            );
        }
        self.ring_surgical_probe = None;
        self.ring_slot0_warm = false;
        if same_backing {
            self.vm.backing_changed()
        } else {
            self.after_slot3_cow_remap()
        }
    }

    /// Detach the ring Slot 3 template before the host writes Slot 3 pages
    /// the template does not hold (the guest would not see them).
    fn detach_ring_template(&mut self) -> Result<()> {
        if self.ring_template.has_kernel_template() {
            self.ring_surgical_probe = None;
            self.ring_slot0_warm = false;
            self.vm.set_slot_template(3, None)?;
            self.ring_template = RingTemplate::Detached;
        }
        Ok(())
    }

    /// Slot 0 bytes (shared kernel image; outlives the VM).
    #[inline]
    fn slot0(&self) -> &'static [u8] {
        // SAFETY: Slot 0 is the `UnikernelImage`'s shared mapping, which the
        // owner keeps alive for every VM restored from it.
        unsafe { std::slice::from_raw_parts(self.slot0_ptr, self.slot0_len) }
    }

    /// Reclaim private CoW pages on an idle VM via `madvise(MADV_DONTNEED)`,
    /// reverting them back to the shared `memfd` backing (0 private RSS).
    ///
    /// A `FullCompute2M` VM (private THP Slot 3) is instead remapped onto its
    /// template `memfd` and switched back to dirty-logged 4 KiB CoW.
    ///
    /// A ring VM with its template attached first unpins its dirty pages
    /// (`OFFSCRIPT_RING_RESET_RECLAIM`); the template stays attached.
    pub fn reclaim_idle_cow(&mut self) -> Result<()> {
        if self.slot3_private {
            remap_memfd_cow_fixed(self.slot3_memfd, self.slot3.as_mut_ptr(), self.slot3_len)?;
            self.ring_private_pages.fill(0);
            return self.after_slot3_cow_remap();
        }
        if self.ring_template.has_kernel_template() {
            self.vm.reset_dirty(3, OFFSCRIPT_RING_RESET_RECLAIM)?;
        }
        madvise_dontneed(&self.slot3)?;
        self.ring_private_pages.fill(0);
        self.ring_surgical_probe = None;
        self.ring_slot0_warm = false;
        self.vm.backing_changed()
    }

    /// Reclaim ALL private CoW Slot 3 pages (plus Slot 2 ingress pages beyond
    /// `ControlPage`) via `MADV_DONTNEED` (or `MAP_FIXED` if the shell was
    /// previously delta-hot-swapped from another tenant's `memfd`) AND reset
    /// vCPU architectural state + `resume_generation`/`rng_seed` back to
    /// `template`, leaving the VM warm at idle CoW footprint (~48 KiB PSS/VM).
    pub fn reset_and_reclaim_idle(
        &mut self,
        template: &MaterializedSnapshot,
        new_rng_seed: [u64; 4],
    ) -> Result<()> {
        ensure!(
            template.slot0_sha256 == self.slot0_sha256,
            "reset_and_reclaim_idle slot0_sha256 mismatch"
        );
        if let Some(snap) = self.nvme_template.clone() {
            self.rewind_nvme(&snap)?;
        }
        if self.vm.is_ring() {
            self.ring_reload_slot3(template)?;
        } else if self.slot3_memfd == template.memfd() {
            self.reclaim_idle_cow()?;
        } else {
            template.remap_cow_fixed(self.slot3.as_mut_ptr(), self.slot3_len)?;
            self.slot3_memfd = template.memfd();
            self.base_l0_hash = template.base_l0_hash;
            self.after_slot3_cow_remap()?;
        }
        self.diverged_from_l0_bitmap
            .copy_from_slice(&template.delta_page_bitmap);
        // Also discard any touched Slot 2 ingress pages beyond page 0 (`ControlPage`).
        if self.slot2.len() > PAGE_SIZE as usize {
            self.vm.discard_slot2(&mut self.slot2, PAGE_SIZE as usize)?;
            self.last_ingress_len = 0;
        }
        // Discard any touched Slot 4 shmem pages back to 0 KiB RSS (including
        // turns that overflowed Slot 4 and fell back to streaming).
        if self.slot4_touched || self.dirty_log_dirty {
            self.vm.discard_slot4(&mut self.slot4)?;
            self.last_slot4_len = 0;
            self.slot4_touched = false;
        }
        let slot0 = self.slot0();
        template.top_vcpu.apply_to_guest(&mut self.vcpu, slot0)?;
        self.host_caps.clear_state_only();
        self.reset_spsc_ring_checking(Some(template.clean_slice()))?;
        self.resume_generation = self.resume_generation.wrapping_add(1);
        let ctrl = unsafe { &mut *(self.slot2.as_mut_ptr() as *mut ControlPage) };
        ctrl.resume_generation = self.resume_generation;
        ctrl.rng_seed = seed_or_fresh(new_rng_seed);
        ctrl.wall_clock_ns = now_wall_ns();
        ctrl.ring_inval_gva = 0;
        ctrl.ring_inval_pages = 0;
        self.pending_dirty_bitmap.fill(0);
        // The ring's log was reset with Slot 3 (`OFFSCRIPT_RING_RESET_RECLAIM`).
        if self.dirty_log_dirty && !self.vm.is_ring() {
            let _ = self.vm.get_dirty_log(3, self.slot3_len);
        }
        self.dirty_log_dirty = false;
        Ok(())
    }

    /// Reclaim private CoW pages in Slot 1 on a shell that was previously
    /// delta-hot-swapped via in-place `memcpy`, re-anchoring Slot 1 back to
    /// `slot1`'s read-only shared `memfd` (`0` private Slot 1 RSS).
    pub fn reclaim_slot1_cow(&mut self, slot1: &Slot1Target<'_>) -> Result<()> {
        if !self.slot1_dirty_from_memfd {
            return Ok(());
        }
        if let (Some(Slot1Backing::HotSwapWindow(map)), Slot1Target::HotSwapWindow(mat)) =
            (self.slot1.as_mut(), slot1)
        {
            mat.remap_ro_fixed(map.as_mut_ptr(), map.len(), self.vm.is_ring())?;
            self.slot1_written_len = mat.cwasm_len;
            self.slot1_dirty_from_memfd = false;
            self.slot1_sha256 = mat.sha256;
            self.ring_surgical_probe = None;
            self.ring_slot0_warm = false;
            self.vm.backing_changed()?;
        }
        Ok(())
    }

    fn drain_dirty_log_into_pending(&mut self) -> Result<()> {
        if !self.slot3_dirty_log {
            // No dirty log (`FullCompute2M`): every page may differ from the template.
            let pages = self.slot3_len / PAGE_SIZE as usize;
            for (i, w) in self.pending_dirty_bitmap.iter_mut().enumerate() {
                let remaining = pages.saturating_sub(i * 64);
                *w = if remaining >= 64 { !0 } else { (1u64 << remaining) - 1 };
            }
            self.dirty_log_dirty = false;
            return Ok(());
        }
        if self.dirty_log_dirty {
            self.fetch_dirty_log_into_pending()?;
        }
        Ok(())
    }

    fn zero_stale_ingress(&mut self) {
        if self.last_ingress_len > 0 {
            let off = PAGE_SIZE as usize;
            let len = self.last_ingress_len.min(self.slot2.len().saturating_sub(off));
            self.slot2.as_mut_slice()[off..off + len].fill(0);
            self.last_ingress_len = 0;
        }
    }

    fn zero_stale_slot4(&mut self) {
        if self.last_slot4_len > 0 {
            let len = self.last_slot4_len.min(self.slot4.len());
            self.slot4.as_mut_slice()[..len].fill(0);
            self.last_slot4_len = 0;
        }
    }

    /// Cross-tenant / cross-request hygiene for the `0-VMEXIT` SPSC ring: zero
    /// stale Slot 2 ingress bytes, zero stale Slot 4 egress bytes, rewind the
    /// host->guest sequence (`request_id`), disarm `FLAG_SPSC_RING`, and clear
    /// the guest->host `OutputPage::spsc` mailbox, so the next request/tenant
    /// never observes ring bytes or sequence state from the previous one. The
    /// mailbox is read before writing so already-clean (idle-reclaimed) Slot 3
    /// pages are not CoW-dirtied.
    fn reset_spsc_ring(&mut self) -> Result<()> {
        self.reset_spsc_ring_checking(None)
    }

    fn reset_spsc_ring_checking(&mut self, clean_slot3: Option<&[u8]>) -> Result<()> {
        self.zero_stale_ingress();
        self.zero_stale_slot4();
        self.request_seq = 0;
        let ctrl = unsafe { &mut *(self.slot2.as_mut_ptr() as *mut ControlPage) };
        ctrl.request_id = 0;
        ctrl.ingress_len = 0;
        ctrl.spsc_spin_us = 0;
        ctrl.flags &= !FLAG_SPSC_RING;
        let mailbox = unsafe { &raw mut (*(self.slot3.as_mut_ptr() as *mut OutputPage)).spsc };
        let current = match clean_slot3 {
            Some(clean) => {
                debug_assert!(clean.len() >= std::mem::size_of::<OutputPage>());
                unsafe {
                    ptr::read_volatile(&raw const (*(clean.as_ptr() as *const OutputPage)).spsc)
                }
            }
            None => unsafe { ptr::read_volatile(mailbox) },
        };
        let dirty = current.resp_seq != 0
            || current.resp_len != 0
            || current.spin_hits != 0
            || current.parks != 0;
        if dirty {
            unsafe {
                ptr::write_volatile(&raw mut (*mailbox).resp_seq, 0);
                ptr::write_volatile(&raw mut (*mailbox).resp_len, 0);
                ptr::write_volatile(&raw mut (*mailbox).spin_hits, 0);
                ptr::write_volatile(&raw mut (*mailbox).parks, 0);
            }
            self.ring_host_wrote_slot3_page(0)?;
        }
        Ok(())
    }

    /// The host wrote Slot 3 page `page_idx` behind the guest. On the ring
    /// with a template attached, a page the guest has not written (and that is
    /// not already in `ring_private_pages`) may still read from the template's
    /// shared view: invalidate just that 4 KiB Slot 3 page on v3 `.ko` /
    /// `ring-emu` (keeping Slot 0 and all other Slot 3 pages warm) or fall
    /// back to `backing_changed()` on v2 `.ko` so the guest's next touch
    /// adopts the host's private page. Pages already tracked in
    /// `ring_private_pages` share `ps->wpage` with the host and need no
    /// invalidation.
    fn ring_host_wrote_slot3_page(&mut self, page_idx: usize) -> Result<()> {
        if !self.ring_template.has_kernel_template() {
            return Ok(());
        }
        if let Some(w) = self.ring_private_pages.get_mut(page_idx / 64) {
            let mask = 1u64 << (page_idx % 64);
            if (*w & mask) != 0 {
                return Ok(());
            }
            *w |= mask;
        }
        if self.vm.surgical_mode_b_inval() == Some(true) {
            return self
                .vm
                .inval_gva_range(SLOT3_GPA + (page_idx as u64) * PAGE_SIZE, PAGE_SIZE);
        }
        self.ring_surgical_probe = None;
        self.ring_slot0_warm = false;
        self.vm.backing_changed()
    }

    /// Replace Slot 1 for a cross-tenant hot-swap.
    /// - Fast zero-`mmap` path (`prefer_inplace_memcpy == true` and both shell &
    ///   target use `SLOT1_HOTSWAP_WINDOW`):
    ///   - On KVM: copies `cwasm_bytes` (~32 KiB) in-place into the `MAP_PRIVATE`
    ///     window and zeros any tail up to `old_len` (**0 syscalls, 0 `mmap_lock`,
    ///     0 NPT flush**, while KVM enforces `KVM_MEM_READONLY` on the guest!).
    ///   - On the ring: on the shell's first cross-tenant swap, transitions the
    ///     window once to `MAP_SHARED | MAP_ANONYMOUS` (`PROT_READ | PROT_WRITE`)
    ///     so subsequent swaps copy `cwasm_bytes` in-place while the module's
    ///     read-only `FOLL_LONGTERM` pins stay coherent with host writes
    ///     (**0 syscalls, 0 `mmap`, 0 `INVAL_RANGE`**).
    /// - Fallback path: `MAP_FIXED` onto `mat.memfd()` or `KVM_SET_USER_MEMORY_REGION`.
    ///
    /// Returns `Ok(true)` when Slot 1's backing VMA/pages changed (requiring
    /// `INVAL_RANGE` on the ring), or `Ok(false)` when updated in place.
    fn swap_slot1(&mut self, target: &Slot1Target<'_>, prefer_inplace_memcpy: bool) -> Result<bool> {
        let ring = self.vm.is_ring();
        if let (Some(Slot1Backing::HotSwapWindow(map)), Slot1Target::HotSwapWindow(mat)) =
            (self.slot1.as_mut(), target)
        {
            if prefer_inplace_memcpy {
                let new_len = mat.cwasm_bytes.len();
                if ring && !self.slot1_dirty_from_memfd {
                    // Transition once from read-only shared memfd (0 idle RSS)
                    // to a writable `MAP_SHARED | MAP_ANONYMOUS` window.
                    remap_shared_anon_fixed(map.as_mut_ptr(), map.len())?;
                    map.as_mut_slice()[..new_len].copy_from_slice(&mat.cwasm_bytes);
                    self.slot1_written_len = new_len;
                    self.slot1_dirty_from_memfd = true;
                    self.slot1_sha256 = mat.sha256;
                    return Ok(true);
                }
                let dst = map.as_mut_slice();
                dst[..new_len].copy_from_slice(&mat.cwasm_bytes);
                if self.slot1_written_len > new_len {
                    dst[new_len..self.slot1_written_len].fill(0);
                }
                self.slot1_written_len = new_len;
                self.slot1_dirty_from_memfd = true;
                self.slot1_sha256 = mat.sha256;
                return Ok(false);
            }
            mat.remap_ro_fixed(map.as_mut_ptr(), map.len(), ring)?;
            self.slot1_written_len = mat.cwasm_len;
            self.slot1_dirty_from_memfd = false;
            self.slot1_sha256 = mat.sha256;
            return Ok(true);
        }

        // General fallback (e.g. > 2 MiB Slot 1 image or shell initially had no Slot 1).
        if self.slot1.is_some() {
            unsafe {
                self.vm
                    .set_user_memory_region(kvm_userspace_memory_region {
                        slot: 1,
                        flags: 0,
                        guest_phys_addr: SLOT1_GPA,
                        memory_size: 0,
                        userspace_addr: 0,
                    })
                    .context("deleting old Slot 1 memslot during hot-swap")?;
            }
        }
        let (new_backing, new_len, new_sha) = match target {
            Slot1Target::HotSwapWindow(mat) => (
                Slot1Backing::HotSwapWindow(mat.map_ro(ring)?),
                mat.cwasm_len,
                mat.sha256,
            ),
            Slot1Target::Shared {
                mapping,
                cwasm_len,
                sha256,
            } => (
                Slot1Backing::Shared(Arc::clone(mapping)),
                *cwasm_len,
                *sha256,
            ),
        };
        unsafe {
            self.vm
                .set_user_memory_region(kvm_userspace_memory_region {
                    slot: 1,
                    flags: KVM_MEM_READONLY,
                    guest_phys_addr: SLOT1_GPA,
                    memory_size: new_backing.len() as u64,
                    userspace_addr: new_backing.as_ptr() as u64,
                })
                .context("setting new Slot 1 memslot during hot-swap")?;
        }
        self.slot1 = Some(new_backing);
        self.slot1_written_len = new_len;
        self.slot1_dirty_from_memfd = false;
        self.slot1_sha256 = new_sha;
        Ok(true)
    }

    /// Sub-50 µs Tenant Hot-Swap on an existing live `VmFd`/`VcpuFd` shell:
    /// - **Same tenant:** runs O(dirty pages) `reset_to_template` and returns `Ok(true)`.
    /// - **Different tenant sharing the same `L0` base:** Zero-`mmap`, zero-`KVM_SET_USER_MEMORY_REGION`
    ///   in-place delta swap! Overwrites Slot 1 `unit.cwasm` (~32 KiB) in-place,
    ///   copies ONLY the union of `(old L1 | old guest dirty | new L1)` 4 KiB pages
    ///   from `template.clean_slice()` (erasing 100% of Tenant A's pages back to `L0`
    ///   or `L1_B` while keeping ALL ~530+ shared `L0` NPT/shadow entries + Slot 0
    ///   entries 100% HOT in hardware!), restores `template.top_vcpu`, zeros stale
    ///   Slot 2 ingress bytes, and bumps `resume_generation` + `rng_seed`.
    /// - **Different `L0` base fallback:** replaces Slot 1 & Slot 3 via `MAP_FIXED`.
    /// Returns `Ok(same_tenant)`.
    pub fn hot_swap_fixed(
        &mut self,
        slot1: &Slot1Target<'_>,
        template: &MaterializedSnapshot,
        new_rng_seed: [u64; 4],
    ) -> Result<bool> {
        let target_sha = slot1.sha256();
        ensure!(
            template.slot0_sha256 == self.slot0_sha256,
            "hot_swap_fixed slot0_sha256 mismatch"
        );
        ensure!(
            template.slot1_sha256 == [0u8; 32] || template.slot1_sha256 == target_sha,
            "hot_swap_fixed slot1_sha256 mismatch with template"
        );
        if self.slot1_sha256 == target_sha {
            self.reset_to_template(template, new_rng_seed)?;
            return Ok(true);
        }

        let can_zero_mmap = self.base_l0_hash == template.base_l0_hash
            && self.slot3_len == template.slot3_len
            && matches!(
                (&self.slot1, slot1),
                (Some(Slot1Backing::HotSwapWindow(_)), Slot1Target::HotSwapWindow(_))
            );
        let ring_in_place = can_zero_mmap
            && self.vm.is_ring()
            && !self.slot3_private
            && self.ring_template.has_kernel_template();

        let mut need_full_inval =
            self.swap_slot1(slot1, can_zero_mmap && (!self.vm.is_ring() || ring_in_place))?;
        let mut has_newly_private = false;
        let mut pt_tracker = PtInvalTracker::default();

        if can_zero_mmap && !self.vm.is_ring() {
            self.drain_dirty_log_into_pending()?;
            let clean = template.clean_slice();
            let dst = self.slot3.as_mut_slice();
            for word_idx in 0..self.diverged_from_l0_bitmap.len() {
                let prev = self.diverged_from_l0_bitmap[word_idx];
                let dirty = self.pending_dirty_bitmap[word_idx];
                let next = template.delta_page_bitmap[word_idx];
                self.pending_dirty_bitmap[word_idx] = 0;
                self.diverged_from_l0_bitmap[word_idx] = next;
                let mut w = prev | dirty | next;
                while w != 0 {
                    let bit = w.trailing_zeros() as usize;
                    let page_idx = word_idx * 64 + bit;
                    let off = page_idx * PAGE_SIZE as usize;
                    if off + PAGE_SIZE as usize <= self.slot3_len {
                        dst[off..off + PAGE_SIZE as usize]
                            .copy_from_slice(&clean[off..off + PAGE_SIZE as usize]);
                    }
                    w &= w - 1;
                }
            }
        } else if ring_in_place {
            self.ring_drain_dirty_clear_into_pending()?;
            let clean = template.clean_slice();
            let dst = self.slot3.as_mut_slice();
            for word_idx in 0..self.diverged_from_l0_bitmap.len() {
                let prev = self.diverged_from_l0_bitmap[word_idx];
                let dirty = self.pending_dirty_bitmap[word_idx];
                let next = template.delta_page_bitmap[word_idx];
                self.pending_dirty_bitmap[word_idx] = 0;
                self.diverged_from_l0_bitmap[word_idx] = next;
                let to_write = prev | dirty | next;
                if to_write == 0 {
                    continue;
                }
                let newly_private = to_write & !self.ring_private_pages[word_idx];
                if newly_private != 0 {
                    if !has_newly_private {
                        self.ring_dirty_scratch.fill(0);
                        has_newly_private = true;
                    }
                    self.ring_private_pages[word_idx] |= newly_private;
                    self.ring_dirty_scratch[word_idx] |= newly_private;
                }
                let pt_mask = self.ring_guest_pt_bitmap[word_idx];
                let mut w = to_write;
                while w != 0 {
                    let bit = w.trailing_zeros() as usize;
                    let page_idx = word_idx * 64 + bit;
                    let off = page_idx * PAGE_SIZE as usize;
                    if off + PAGE_SIZE as usize <= self.slot3_len {
                        let src_page = &clean[off..off + PAGE_SIZE as usize];
                        let dst_page = &mut dst[off..off + PAGE_SIZE as usize];
                        if (pt_mask & (1u64 << bit)) != 0 && dst_page != src_page {
                            pt_tracker.record_changed_page(
                                page_idx,
                                dst_page,
                                src_page,
                                &self.ring_guest_pt_pages,
                            );
                        }
                        dst_page.copy_from_slice(src_page);
                    }
                    w &= w - 1;
                }
            }
            if pt_tracker.dir_changed {
                collect_guest_pt_pages_into(
                    self.slot3.as_slice(),
                    &mut self.ring_guest_pt_bitmap,
                    &mut self.ring_guest_pt_pages,
                );
            }
            self.ring_template.demote_to_delta();
        } else if self.vm.is_ring() {
            // Fallback (different L0 base or module without slot templates):
            // reload Slot 3 onto the new template.
            self.ring_reload_slot3(template)?;
            self.pending_dirty_bitmap.fill(0);
            self.dirty_log_dirty = false;
            // `ring_reload_slot3` already dropped every mapping.
            need_full_inval = false;
        } else {
            template.remap_cow_fixed(self.slot3.as_mut_ptr(), self.slot3_len)?;
            self.slot3_memfd = template.memfd();
            self.base_l0_hash = template.base_l0_hash;
            self.after_slot3_cow_remap()?;
            self.diverged_from_l0_bitmap
                .copy_from_slice(&template.delta_page_bitmap);
            self.pending_dirty_bitmap.fill(0);
            if self.dirty_log_dirty {
                let _ = self.vm.get_dirty_log(3, self.slot3_len);
                self.dirty_log_dirty = false;
            }
        }

        let slot0 = self.slot0();

        template.top_vcpu.apply_to_guest(&mut self.vcpu, slot0)?;
        self.reset_spsc_ring()?;
        self.host_caps.reset(self.slot2.as_mut_slice());
        self.sync_control_wasi_cap();

        self.resume_generation = self.resume_generation.wrapping_add(1);
        let ctrl = unsafe { &mut *(self.slot2.as_mut_ptr() as *mut ControlPage) };
        ctrl.cwasm_gpa = SLOT1_GPA;
        ctrl.cwasm_len = slot1.cwasm_len() as u64;
        ctrl.ingress_len = 0;
        ctrl.resume_generation = self.resume_generation;
        ctrl.rng_seed = seed_or_fresh(new_rng_seed);
        ctrl.wall_clock_ns = now_wall_ns();
        ctrl.flags = FLAG_REQUEST_LOOP | FLAG_SLOT4_EGRESS | self.vm.control_flags();
        self.finish_ring_in_place_inval(need_full_inval, has_newly_private, &pt_tracker, true)?;
        Ok(false)
    }

    /// Layered Tenant Hot-Swap sharing a **single host-wide `L0` `memfd`** across
    /// arbitrarily many different custom apps (no per-app `memfd` required):
    /// when `self` shares `l0_template`, performs a zero-`mmap` in-place delta
    /// swap — scatters `l1_layer.pages`, restores ONLY non-overlapping pages
    /// dirtied by the previous tenant from `l0_template.clean_slice()`, restores
    /// `l1_layer.vcpu`, and bumps `resume_generation` + `rng_seed`.
    /// Returns the number of scattered 4 KiB `L1` delta pages.
    pub fn hot_swap_layered_on_l0(
        &mut self,
        l0_template: &MaterializedSnapshot,
        l1_layer: &SnapshotLayer,
        slot1: &Slot1Target<'_>,
        new_rng_seed: [u64; 4],
    ) -> Result<usize> {
        let target_sha = slot1.sha256();
        ensure!(
            l0_template.slot0_sha256 == self.slot0_sha256
                && l1_layer.slot0_sha256 == self.slot0_sha256,
            "hot_swap_layered_on_l0 slot0_sha256 mismatch"
        );
        ensure!(
            l1_layer.slot1_sha256 == target_sha,
            "hot_swap_layered_on_l0 slot1_sha256 mismatch"
        );
        ensure!(
            l1_layer.slot3_len as usize == self.slot3_len,
            "hot_swap_layered_on_l0 slot3_len mismatch"
        );

        let can_zero_mmap = self.base_l0_hash == l0_template.base_l0_hash
            && self.slot3_len == l0_template.slot3_len
            && matches!(
                (&self.slot1, slot1),
                (Some(Slot1Backing::HotSwapWindow(_)), Slot1Target::HotSwapWindow(_))
            );
        let ring_in_place = can_zero_mmap
            && self.vm.is_ring()
            && !self.slot3_private
            && self.ring_template.has_kernel_template();

        let mut need_full_inval = if self.slot1_sha256 != target_sha {
            self.swap_slot1(slot1, can_zero_mmap && (!self.vm.is_ring() || ring_in_place))?
        } else {
            false
        };
        let mut has_newly_private = false;
        let mut pt_tracker = PtInvalTracker::default();

        if can_zero_mmap && !self.vm.is_ring() {
            self.drain_dirty_log_into_pending()?;
            for (d, p) in self
                .diverged_from_l0_bitmap
                .iter_mut()
                .zip(self.pending_dirty_bitmap.iter_mut())
            {
                *d |= *p;
                *p = 0;
            }
            let dst = self.slot3.as_mut_slice();
            // 1. Copy target L1 pages and clear their bits so we don't double-copy them from L0.
            for &(page_idx, ref data) in &l1_layer.pages {
                let idx = page_idx as usize;
                let off = idx * PAGE_SIZE as usize;
                if off + PAGE_SIZE as usize <= self.slot3_len {
                    dst[off..off + PAGE_SIZE as usize].copy_from_slice(data);
                    if let Some(w) = self.diverged_from_l0_bitmap.get_mut(idx / 64) {
                        *w &= !(1u64 << (idx % 64));
                    }
                }
            }
            // 2. Restore any remaining old-tenant dirty/L1 pages back to clean L0.
            let clean_l0 = l0_template.clean_slice();
            for (word_idx, slot) in self.diverged_from_l0_bitmap.iter_mut().enumerate() {
                let mut w = *slot;
                *slot = 0;
                while w != 0 {
                    let bit = w.trailing_zeros() as usize;
                    let page_idx = word_idx * 64 + bit;
                    let off = page_idx * PAGE_SIZE as usize;
                    if off + PAGE_SIZE as usize <= self.slot3_len {
                        dst[off..off + PAGE_SIZE as usize]
                            .copy_from_slice(&clean_l0[off..off + PAGE_SIZE as usize]);
                    }
                    w &= w - 1;
                }
            }
            // 3. Record target L1 pages as the active diverged set.
            for &(page_idx, _) in &l1_layer.pages {
                let idx = page_idx as usize;
                if let Some(w) = self.diverged_from_l0_bitmap.get_mut(idx / 64) {
                    *w |= 1u64 << (idx % 64);
                }
            }
        } else if ring_in_place {
            self.ring_drain_dirty_clear_into_pending()?;
            for (d, p) in self
                .diverged_from_l0_bitmap
                .iter_mut()
                .zip(self.pending_dirty_bitmap.iter_mut())
            {
                *d |= *p;
                *p = 0;
            }
            let dst = self.slot3.as_mut_slice();
            // 1. Copy target L1 pages and clear their bits so we don't double-copy them from L0.
            for &(page_idx, ref data) in &l1_layer.pages {
                let idx = page_idx as usize;
                let off = idx * PAGE_SIZE as usize;
                if off + PAGE_SIZE as usize <= self.slot3_len {
                    let word_idx = idx / 64;
                    let mask = 1u64 << (idx % 64);
                    if (self.ring_private_pages[word_idx] & mask) == 0 {
                        if !has_newly_private {
                            self.ring_dirty_scratch.fill(0);
                            has_newly_private = true;
                        }
                        self.ring_private_pages[word_idx] |= mask;
                        self.ring_dirty_scratch[word_idx] |= mask;
                    }
                    let dst_page = &mut dst[off..off + PAGE_SIZE as usize];
                    if (self.ring_guest_pt_bitmap[word_idx] & mask) != 0 && dst_page != data {
                        pt_tracker.record_changed_page(
                            idx,
                            dst_page,
                            data,
                            &self.ring_guest_pt_pages,
                        );
                    }
                    dst_page.copy_from_slice(data);
                    if let Some(w) = self.diverged_from_l0_bitmap.get_mut(word_idx) {
                        *w &= !mask;
                    }
                }
            }
            // 2. Restore any remaining old-tenant dirty/L1 pages back to clean L0.
            let clean_l0 = l0_template.clean_slice();
            for (word_idx, slot) in self.diverged_from_l0_bitmap.iter_mut().enumerate() {
                let mut w = *slot;
                *slot = 0;
                if w == 0 {
                    continue;
                }
                let newly_private = w & !self.ring_private_pages[word_idx];
                if newly_private != 0 {
                    if !has_newly_private {
                        self.ring_dirty_scratch.fill(0);
                        has_newly_private = true;
                    }
                    self.ring_private_pages[word_idx] |= newly_private;
                    self.ring_dirty_scratch[word_idx] |= newly_private;
                }
                let pt_mask = self.ring_guest_pt_bitmap[word_idx];
                while w != 0 {
                    let bit = w.trailing_zeros() as usize;
                    let page_idx = word_idx * 64 + bit;
                    let off = page_idx * PAGE_SIZE as usize;
                    if off + PAGE_SIZE as usize <= self.slot3_len {
                        let src_page = &clean_l0[off..off + PAGE_SIZE as usize];
                        let dst_page = &mut dst[off..off + PAGE_SIZE as usize];
                        if (pt_mask & (1u64 << bit)) != 0 && dst_page != src_page {
                            pt_tracker.record_changed_page(
                                page_idx,
                                dst_page,
                                src_page,
                                &self.ring_guest_pt_pages,
                            );
                        }
                        dst_page.copy_from_slice(src_page);
                    }
                    w &= w - 1;
                }
            }
            // 3. Record target L1 pages as the active diverged set.
            for &(page_idx, _) in &l1_layer.pages {
                let idx = page_idx as usize;
                if let Some(w) = self.diverged_from_l0_bitmap.get_mut(idx / 64) {
                    *w |= 1u64 << (idx % 64);
                }
            }
            if pt_tracker.dir_changed {
                collect_guest_pt_pages_into(
                    self.slot3.as_slice(),
                    &mut self.ring_guest_pt_bitmap,
                    &mut self.ring_guest_pt_pages,
                );
            }
            self.ring_template.demote_to_delta();
        } else {
            self.detach_ring_template()?;
            l0_template.remap_cow_fixed(self.slot3.as_mut_ptr(), self.slot3_len)?;
            self.slot3_memfd = l0_template.memfd();
            self.base_l0_hash = l0_template.base_l0_hash;
            self.after_slot3_cow_remap()?;
            self.diverged_from_l0_bitmap.fill(0);
            self.ring_private_pages.fill(0);
            let dst = self.slot3.as_mut_slice();
            for &(page_idx, ref data) in &l1_layer.pages {
                let idx = page_idx as usize;
                let off = idx * PAGE_SIZE as usize;
                dst[off..off + PAGE_SIZE as usize].copy_from_slice(data);
                if let Some(w) = self.diverged_from_l0_bitmap.get_mut(idx / 64) {
                    *w |= 1u64 << (idx % 64);
                }
            }
            // Re-arm `l0_template` on the ring so subsequent layered swaps stay
            // zero-remap in `ArmedDelta` mode.
            if self.vm.is_ring() && !matches!(self.ring_template, RingTemplate::Unavailable) {
                if self
                    .vm
                    .set_slot_template(3, Some(l0_template.template_view()))?
                {
                    let words = self.pending_dirty_bitmap.len();
                    self.ring_private_pages.resize(words, 0);
                    self.ring_private_pages
                        .copy_from_slice(&self.diverged_from_l0_bitmap);
                    self.ring_template =
                        RingTemplate::ArmedDelta(Arc::clone(l0_template.template_view()));
                    if !self.ring_guest_pt_bitmap.is_empty() {
                        collect_guest_pt_pages_into(
                            self.slot3.as_slice(),
                            &mut self.ring_guest_pt_bitmap,
                            &mut self.ring_guest_pt_pages,
                        );
                    }
                    need_full_inval = false;
                } else {
                    self.ring_template = RingTemplate::Unavailable;
                    need_full_inval = true;
                }
            } else {
                need_full_inval = self.vm.is_ring();
            }
            self.pending_dirty_bitmap.fill(0);
            if self.dirty_log_dirty && !self.vm.is_ring() {
                let _ = self.vm.get_dirty_log(3, self.slot3_len);
            }
            self.dirty_log_dirty = false;
        }

        let slot0 = self.slot0();

        l1_layer.vcpu.apply_to_guest(&mut self.vcpu, slot0)?;
        self.reset_spsc_ring()?;
        self.host_caps.reset(self.slot2.as_mut_slice());
        self.sync_control_wasi_cap();

        self.resume_generation = self.resume_generation.wrapping_add(1);
        let ctrl = unsafe { &mut *(self.slot2.as_mut_ptr() as *mut ControlPage) };
        ctrl.cwasm_gpa = SLOT1_GPA;
        ctrl.cwasm_len = slot1.cwasm_len() as u64;
        ctrl.ingress_len = 0;
        ctrl.resume_generation = self.resume_generation;
        ctrl.rng_seed = seed_or_fresh(new_rng_seed);
        ctrl.wall_clock_ns = now_wall_ns();
        ctrl.flags = FLAG_REQUEST_LOOP | FLAG_SLOT4_EGRESS | self.vm.control_flags();
        let allow_guest_slot1_invlpg = l1_layer.kind == SnapshotKind::L1AppDelta;
        self.finish_ring_in_place_inval(
            need_full_inval,
            has_newly_private,
            &pt_tracker,
            allow_guest_slot1_invlpg,
        )?;
        Ok(l1_layer.pages.len())
    }

    /// Cleanly shut down a waiting `FLAG_REQUEST_LOOP` VM (`HC_DONE`).
    pub fn shutdown(&mut self) -> Result<()> {
        let ctrl = unsafe { &mut *(self.slot2.as_mut_ptr() as *mut ControlPage) };
        ctrl.flags = FLAG_REQUEST_LOOP | FLAG_SHUTDOWN | self.vm.control_flags();
        match self.vcpu.run().context("vcpu.run() on shutdown")? {
            VcpuExit::IoOut(HC_DONE, _) | VcpuExit::Hlt => Ok(()),
            other => bail!("unexpected exit on shutdown: {other:?}"),
        }
    }

    fn capture_delta_layer(
        &mut self,
        kind: SnapshotKind,
        parent_sha256: [u8; 32],
        advance_pio_out: bool,
    ) -> Result<SnapshotLayer> {
        // The ring has no dirty log; its Slot 3 stays a CoW `memfd` mapping
        // whose written pages are exactly its private (anonymous) pages.
        let ring_cow = self.vm.is_ring() && !self.slot3_private;
        ensure!(
            self.slot3_dirty_log || ring_cow,
            "delta snapshots need Slot 3 dirty logging (or, on the CPL3 ring backend, a CoW \
             Slot 3); restore with HugepageMode::SharedSlot0Only (FullCompute2M and fresh-boot \
             VMs have neither)"
        );
        // NVMe first: it may commit an overlay above `max_snapshot_overlay_bytes`.
        let nvme = match self.nvme.as_deref_mut() {
            Some(n) => Some(Arc::new(n.capture_snapshot().context("NVMe snapshot")?)),
            None => None,
        };
        let slot0 = unsafe { std::slice::from_raw_parts(self.slot0_ptr, self.slot0_len) };
        let mut vcpu_snap = VcpuSnapshot::capture_guest(&self.vcpu, Some(slot0), advance_pio_out)?;
        vcpu_snap.nvme = nvme;
        // Fetching clears KVM's bitmap; also record the pages as pending so a
        // later reset / hot-swap of this VM still restores them. The ring
        // module's log (kept until the next reset) holds every page written
        // since Slot 3 was last the template; without one, the private pages
        // are the written ones.
        let dirty_bitmap = if matches!(self.ring_template, RingTemplate::Armed(_)) {
            self.vm
                .ring_dirty_log(3, self.slot3_len, false)?
                .context("the ring module has no Slot 3 dirty log")?
        } else if ring_cow {
            hugepages::private_cow_page_bitmap(self.slot3.as_ptr(), self.slot3_len)
                .context("/proc/self/pagemap for a ring delta snapshot")?
        } else {
            self.fetch_dirty_log_into_pending()
                .context("dirty log for delta snapshot")?
        };
        let raw_s3 = self.slot3.as_slice();
        let mut pages = Vec::new();
        for (word_idx, &word) in dirty_bitmap.iter().enumerate() {
            let mut w = word;
            while w != 0 {
                let bit = w.trailing_zeros() as usize;
                let page_idx = word_idx * 64 + bit;
                let off = page_idx * PAGE_SIZE as usize;
                if off + PAGE_SIZE as usize <= self.slot3_len {
                    let mut arr = [0u8; 4096];
                    arr.copy_from_slice(&raw_s3[off..off + PAGE_SIZE as usize]);
                    pages.push((page_idx as u32, arr));
                }
                w &= w - 1;
            }
        }

        Ok(SnapshotLayer {
            kind,
            slot3_len: self.slot3_len as u64,
            slot0_sha256: self.slot0_sha256,
            slot1_sha256: self.slot1_sha256,
            parent_sha256,
            vcpu: vcpu_snap,
            pages,
        })
    }
}

#[inline]
fn decode_pio_arg(data: &[u8]) -> u32 {
    match data.len() {
        4 => u32::from_le_bytes(data.try_into().unwrap()),
        2 => u16::from_le_bytes(data.try_into().unwrap()) as u32,
        1 => data[0] as u32,
        _ => 0,
    }
}

#[inline]
fn now_wall_ns() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64)
}

fn push_pod<T: Copy>(out: &mut Vec<u8>, val: &T) {
    let bytes =
        unsafe { std::slice::from_raw_parts((val as *const T).cast::<u8>(), std::mem::size_of::<T>()) };
    out.extend_from_slice(bytes);
}

fn read_pod<T: Copy>(cur: &mut &[u8]) -> Result<T> {
    let n = std::mem::size_of::<T>();
    ensure!(cur.len() >= n, "unexpected EOF reading POD struct ({n} B)");
    let mut val = std::mem::MaybeUninit::<T>::uninit();
    unsafe {
        ptr::copy_nonoverlapping(cur.as_ptr(), val.as_mut_ptr().cast::<u8>(), n);
        *cur = &cur[n..];
        Ok(val.assume_init())
    }
}

fn read_array<const N: usize>(cur: &mut &[u8]) -> Result<[u8; N]> {
    ensure!(cur.len() >= N, "unexpected EOF reading [{N}] bytes");
    let mut arr = [0u8; N];
    arr.copy_from_slice(&cur[..N]);
    *cur = &cur[N..];
    Ok(arr)
}

fn read_u32(cur: &mut &[u8]) -> Result<u32> {
    Ok(u32::from_le_bytes(read_array::<4>(cur)?))
}

fn read_u64(cur: &mut &[u8]) -> Result<u64> {
    Ok(u64::from_le_bytes(read_array::<8>(cur)?))
}

/// Disjoint mutable view of [`WarmVm`] execution fields for `crate::async_storage`.
pub(crate) struct WarmVmStepParts<'a> {
    pub vcpu: &'a mut GuestVcpu,
    /// `FLAG_CPL3_RING` on the ring backend (OR-ed into every flags write).
    pub control_flags: u32,
    pub slot2: &'a mut HostMapping,
    pub slot3: &'a mut HostMapping,
    pub last_ingress_len: &'a mut usize,
    pub request_seq: &'a mut u32,
    pub dirty_log_dirty: &'a mut bool,
    pub host_caps: &'a mut crate::host_capabilities::HostCapabilityState,
    pub nvme: Option<&'a mut crate::nvme_emu::NvmeEmulator>,
}

#[cfg(test)]
mod nvme_layer_tests {
    use super::*;
    use crate::nvme_emu::{NvmeBlockBackend, NvmeOverlayConfig, SnapshotTokenBuf};

    fn layer(kind: SnapshotKind) -> SnapshotLayer {
        let mut page = [0u8; 4096];
        page[..4].copy_from_slice(b"page");
        SnapshotLayer {
            kind,
            slot3_len: 8 << 20,
            slot0_sha256: [1; 32],
            slot1_sha256: [2; 32],
            parent_sha256: [3; 32],
            vcpu: VcpuSnapshot {
                regs: kvm_regs { rip: 0x1234, ..Default::default() },
                sregs: Default::default(),
                xsave_region: [7; 1024],
                xcrs: Default::default(),
                mp_state: Default::default(),
                vcpu_events: Default::default(),
                msrs: vec![(MSR_FS_BASE, 9)],
                tsc_khz: 3_000_000,
                nvme: None,
            },
            pages: vec![(5, page)],
        }
    }

    /// The pre-NVMe `OFFSSNP1` encoder, verbatim.
    fn legacy_bytes(l: &SnapshotLayer) -> Vec<u8> {
        let mut raw = Vec::new();
        l.vcpu.encode(&mut raw);
        raw.extend_from_slice(&(l.pages.len() as u32).to_le_bytes());
        for (idx, page) in &l.pages {
            raw.extend_from_slice(&idx.to_le_bytes());
            raw.extend_from_slice(page);
        }
        let mut out = Vec::new();
        out.extend_from_slice(&SNAPSHOT_MAGIC);
        out.extend_from_slice(&SNAPSHOT_VERSION.to_le_bytes());
        out.extend_from_slice(&(l.kind as u32).to_le_bytes());
        out.extend_from_slice(&l.slot3_len.to_le_bytes());
        out.extend_from_slice(&l.slot0_sha256);
        out.extend_from_slice(&l.slot1_sha256);
        out.extend_from_slice(&l.parent_sha256);
        out.extend_from_slice(&sha256_bytes(&raw));
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(raw.len() as u64).to_le_bytes());
        out.extend_from_slice(&(raw.len() as u64).to_le_bytes());
        out.extend_from_slice(&raw);
        out
    }

    struct Lsn(u64);
    impl NvmeBlockBackend for Lsn {
        type SnapshotToken = [u8; 8];
        fn size(&self) -> u64 {
            1 << 20
        }
        fn read_at(&self, _: u64, buf: &mut [u8]) -> std::io::Result<()> {
            buf.fill(0);
            Ok(())
        }
        fn commit_batch(&mut self, _: &[(u64, &[u8])]) -> std::io::Result<()> {
            self.0 += 1;
            Ok(())
        }
        fn durable_token(&self) -> [u8; 8] {
            self.0.to_le_bytes()
        }
        fn rewind_to_token(&mut self, t: &[u8]) -> std::io::Result<()> {
            self.0 = u64::from_le_bytes(t.try_into().unwrap());
            Ok(())
        }
    }

    #[test]
    fn layers_without_nvme_encode_exactly_as_before() {
        let l = layer(SnapshotKind::L2SuspendDelta);
        assert_eq!(l.to_bytes(false).unwrap(), legacy_bytes(&l));
        let back = SnapshotLayer::from_bytes(&legacy_bytes(&l)).unwrap();
        assert!(back.nvme_snapshot().is_none() && back.nvme_durable_token().is_none());
        assert_eq!(back.pages, l.pages);
    }

    #[test]
    fn nvme_state_rides_inside_the_digest_covered_payload() {
        let disk = NvmeDisk::from_backend_with_config(Lsn(41), NvmeOverlayConfig::default()).unwrap();
        let mut emu = NvmeEmulator::new(disk);
        let snap = emu.capture_snapshot().unwrap();
        assert_eq!(snap.durable_token, SnapshotTokenBuf::from_slice(&41u64.to_le_bytes()));
        let mut l = layer(SnapshotKind::L1AppDelta);
        l.set_nvme_snapshot(Some(snap.clone()));
        for compress in [false, true] {
            let bytes = l.to_bytes(compress).unwrap();
            let back = SnapshotLayer::from_bytes(&bytes).unwrap();
            assert_eq!(back.nvme_snapshot(), Some(&snap));
            assert_eq!(back.nvme_durable_token(), Some(&41u64.to_le_bytes()[..]));
            assert_eq!(back.vcpu.regs.rip, 0x1234);
        }
        // Flipping a payload byte breaks the SHA-256 check.
        let mut bytes = l.to_bytes(false).unwrap();
        let n = bytes.len();
        bytes[n - 3] ^= 0xff;
        assert!(SnapshotLayer::from_bytes(&bytes).is_err());
        l.set_nvme_snapshot(None);
        assert_eq!(l.to_bytes(false).unwrap(), legacy_bytes(&l));
    }
}
