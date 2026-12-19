//! Non-`VMRUN` backend: run the unmodified unikernel ELF at CPL3 under the
//! `/dev/offscript-ring` Linux module (`offscript_ring.ko`) instead of KVM.
//!
//! The ring module needs no VMX/SVM, so the unikernel also runs on hosts
//! where nested virtualization is unavailable. The ABI is
//! [`offscript_unikernel_abi::ring`]; the guest takes its CPL3 paths while
//! [`FLAG_CPL3_RING`] is set in the `ControlPage` (see
//! `crates/unikernel/src/ring.rs`).
//!
//! # Backend selection
//!
//! `OFFSCRIPT_UNIKERNEL_BACKEND` picks the backend for every one-shot run
//! ([`crate::run_cwasm_once`]) and every [`crate::snapshot::WarmVm`]:
//!
//! - `auto` (default): the ring module when `/dev/offscript-ring` opens and
//!   speaks [`OFFSCRIPT_RING_ABI_VERSION`], otherwise KVM. Package deployment
//!   requests KVM for tenants with NVMe volumes;
//! - `kvm`, `ring`: force one (`ring` fails when the device is missing);
//! - `ring-emu`: the ring ABI emulated on KVM ([`crate::ring_emu`]), which
//!   runs the guest at CPL3 behind a shadow MMU so the CPL3 guest paths and
//!   this host loop can be tested without the module.
//!
//! [`with_backend`] overrides the choice for one thread (tests).
//!
//! # Integration
//!
//! [`GuestVm`] and [`GuestVcpu`] wrap a KVM `VmFd`/`VcpuFd` or a ring context
//! behind the subset of the `kvm-ioctls` API the exit loops use, and report
//! ring exits as KVM [`VcpuExit`]s (a hypercall is `IoOut(port, arg)`), so the
//! one-shot and warm-VM loops are shared. Differences on the ring:
//!
//! - port I/O devices (virtio-net, NVMe) are refused;
//! - Slot 3 of a warm VM restored from a [`crate::snapshot::MaterializedSnapshot`]
//!   gets that template's shared read-only view attached
//!   (`OFFSCRIPT_RING_SET_SLOT_TEMPLATE`): the module maps clean pages from
//!   it, logs guest writes, and a reset restores only the dirty pages in
//!   place (`OFFSCRIPT_RING_RESET_DIRTY`), keeping every other page mapped.
//!   [`GuestVm::get_dirty_log`] reads the module's log
//!   (`OFFSCRIPT_RING_GET_DIRTY_LOG`). A module without these ioctls
//!   (`ENOTTY`) gets the fallback: every page reported dirty, resets drop
//!   the Slot 3 CoW pages (`MADV_DONTNEED` or a remap onto the template)
//!   followed by `OFFSCRIPT_RING_INVAL_RANGE`, and delta snapshots read the
//!   private pages from `/proc/self/pagemap`;
//! - the module owns the tenant FPU state and has no ioctl for it, so a
//!   snapshot is only taken or restored at a hypercall boundary (where the
//!   SysV ABI leaves no XMM state live).

use crate::snapshot::VcpuSnapshot;
use crate::{HostMapping, Stage2PageStats, UnikernelImage};
use anyhow::{Context, Result, bail, ensure};
use kvm_bindings::{
    KVM_MEM_READONLY, kvm_regs, kvm_segment, kvm_sregs, kvm_userspace_memory_region,
};
use kvm_ioctls::{Kvm, VcpuExit, VcpuFd, VmFd};
use offscript_unikernel_abi::*;
use std::cell::Cell;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

/// Device node of `offscript_ring.ko`.
pub const RING_DEVICE_PATH: &str = "/dev/offscript-ring";
/// Environment variable selecting the backend (`auto`, `kvm`, `ring`, `ring-emu`).
pub const BACKEND_ENV: &str = "OFFSCRIPT_UNIKERNEL_BACKEND";

// ---------------------------------------------------------------------------
// Backend selection
// ---------------------------------------------------------------------------

/// Hypervisor backend of a microVM.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum UnikernelBackend {
    /// `KVM_RUN` (Ring 0 guest).
    Kvm,
    /// `/dev/offscript-ring` (CPL3 guest).
    Ring,
    /// The ring ABI emulated on KVM (tests).
    RingEmu,
}

impl UnikernelBackend {
    /// `true` for both ring variants (the guest runs with `FLAG_CPL3_RING`).
    #[inline]
    pub fn is_ring(self) -> bool {
        !matches!(self, Self::Kvm)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Kvm => "kvm",
            Self::Ring => "ring",
            Self::RingEmu => "ring-emu",
        }
    }
}

thread_local! {
    static BACKEND_OVERRIDE: Cell<Option<UnikernelBackend>> = const { Cell::new(None) };
}

/// Run `f` with [`selected_backend`] forced to `backend` on this thread.
pub fn with_backend<R>(backend: UnikernelBackend, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<UnikernelBackend>);
    impl Drop for Restore {
        fn drop(&mut self) {
            BACKEND_OVERRIDE.set(self.0);
        }
    }
    let _restore = Restore(BACKEND_OVERRIDE.replace(Some(backend)));
    f()
}

/// A snapshot of the caller's backend choice. Pass this across worker
/// boundaries so that a thread-local override remains an explicit request.
#[derive(Clone, Copy, Debug)]
pub struct BackendSelection {
    default: UnikernelBackend,
    automatic: bool,
}

impl BackendSelection {
    /// The default for a guest without port I/O devices.
    pub fn backend(self) -> UnikernelBackend {
        self.default
    }

    /// PCI configuration, NVMe and virtio-net require Ring 0. Only an
    /// automatic selection may switch away from the caller's default.
    pub fn for_port_io(self) -> Result<UnikernelBackend> {
        ensure!(
            self.automatic || !self.default.is_ring(),
            "virtio-net and NVMe require KVM port I/O, unsupported by the explicitly selected `{}` backend (set {BACKEND_ENV}=kvm)",
            self.default.name()
        );
        Ok(UnikernelBackend::Kvm)
    }

    /// Open the handle used by this selection and indicate whether it is
    /// real. Mixed deployments must reject PCI tenants during admission if a
    /// ring-only host has only the API-compatible placeholder.
    pub fn open_kvm(self) -> Result<(Kvm, bool)> {
        match Kvm::new() {
            Ok(kvm) => Ok((kvm, true)),
            Err(_) if self.default == UnikernelBackend::Ring => {
                let fd = unsafe { libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
                ensure!(fd >= 0, "opening /dev/null: {}", io::Error::last_os_error());
                // SAFETY: `fd` is a fresh descriptor owned by the returned `Kvm`.
                Ok((unsafe { Kvm::from_raw_fd(fd) }, false))
            }
            Err(e) => Err(e).context("opening /dev/kvm"),
        }
    }
}

/// Capture the [`with_backend`] override or the process-wide environment choice.
pub fn backend_selection() -> Result<BackendSelection> {
    if let Some(default) = BACKEND_OVERRIDE.get() {
        return Ok(BackendSelection { default, automatic: false });
    }
    static SELECTED: OnceLock<Result<BackendSelection, String>> = OnceLock::new();
    SELECTED.get_or_init(select_from_env).clone().map_err(anyhow::Error::msg)
}

/// The backend new microVMs use: the [`with_backend`] override, else
/// `OFFSCRIPT_UNIKERNEL_BACKEND` (resolved once per process).
pub fn selected_backend() -> Result<UnikernelBackend> {
    Ok(backend_selection()?.backend())
}

fn select_from_env() -> Result<BackendSelection, String> {
    let value = std::env::var(BACKEND_ENV).unwrap_or_default();
    let default = match value.trim() {
        "" | "auto" => if OffscriptRingDevice::open().is_ok() {
            UnikernelBackend::Ring
        } else {
            UnikernelBackend::Kvm
        },
        "kvm" => UnikernelBackend::Kvm,
        "ring" => {
            OffscriptRingDevice::open().map_err(|e| format!("{BACKEND_ENV}=ring: {e:#}"))?;
            UnikernelBackend::Ring
        }
        "ring-emu" => UnikernelBackend::RingEmu,
        other => return Err(format!(
            "unknown {BACKEND_ENV}={other:?} (expected auto, kvm, ring or ring-emu)"
        )),
    };
    Ok(BackendSelection { default, automatic: matches!(value.trim(), "" | "auto") })
}

/// Open `/dev/kvm`, or (when the ring module is selected and the host has
/// no KVM) a placeholder handle that is never used for an ioctl: ring
/// microVMs take a `&Kvm` only for API compatibility.
pub fn open_kvm() -> Result<Kvm> {
    Ok(backend_selection()?.open_kvm()?.0)
}

/// `KVM_GET_SUPPORTED_CPUID`, or an empty list on the ring (which has no
/// CPUID to configure).
pub fn supported_cpuid(kvm: &Kvm) -> Result<kvm_bindings::CpuId> {
    if selected_backend()?.is_ring() {
        return kvm_bindings::CpuId::new(0).map_err(|e| anyhow::anyhow!("CpuId::new: {e:?}"));
    }
    kvm.get_supported_cpuid(kvm_bindings::KVM_MAX_CPUID_ENTRIES)
        .context("get_supported_cpuid")
}

// ---------------------------------------------------------------------------
// Device
// ---------------------------------------------------------------------------

/// One `/dev/offscript-ring` context (one guest address space + vCPU).
pub trait RingDevice: Send + Sync {
    fn set_mem_slot(&self, slot: &RingMemSlot) -> Result<()>;
    fn set_guest_pml4(&self, gpa: u64) -> Result<()>;
    fn inval_range(&self, range: &RingInvalRange) -> Result<()>;
    /// One `OFFSCRIPT_RING_RUN` on `run` (the [`Self::run_page`] when there
    /// is one). `EINTR` is returned as an error.
    fn run(&self, run: NonNull<RingRun>) -> io::Result<()>;
    /// The `mmap`ed run page, if the device has one.
    fn run_page(&self) -> Option<NonNull<RingRun>>;
    /// TSC frequency the guest sees through `rdtsc`.
    fn tsc_khz(&self) -> u64;

    /// Drop every tenant mapping (after the host replaced slot backing).
    fn inval_all(&self) -> Result<()> {
        self.inval_range(&RingInvalRange {
            guest_virt_addr: 0,
            size: RING_INVAL_ALL,
        })
    }

    /// `OFFSCRIPT_RING_SET_SLOT_TEMPLATE`. Devices without slot templates
    /// fail every template / dirty-log call with `ENOTTY`.
    fn set_slot_template(&self, _template: &RingSlotTemplate) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(libc::ENOTTY))
    }

    /// `OFFSCRIPT_RING_RESET_DIRTY`; fills `reset.pages_reset`.
    fn reset_dirty(&self, _reset: &mut RingResetDirty) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(libc::ENOTTY))
    }

    /// `OFFSCRIPT_RING_GET_DIRTY_LOG` into `log.bitmap_userspace_addr`.
    fn get_dirty_log(&self, _log: &RingDirtyLog) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(libc::ENOTTY))
    }

    /// Whether `OFFSCRIPT_RING_INVAL_RANGE` with a sub-range in Mode B zaps
    /// only that GVA range without clearing Slot 0 or template `pstate`s:
    /// `Some(true)` = surgical, `Some(false)` = upgrades to full clear (use
    /// `SET_GUEST_PML4` instead to preserve `t->pages` pins), `None` = probe
    /// once on first Mode-B PT change.
    fn surgical_mode_b_inval(&self) -> Option<bool> {
        Some(false)
    }

    /// Record the outcome of the one-shot Mode-B surgical `INVAL_RANGE` probe.
    fn set_surgical_mode_b_inval(&self, _surgical: bool) {}
}

/// Process-wide probe cache for `/dev/offscript-ring` Mode-B surgical
/// `INVAL_RANGE`: `0` = unknown, `1` = surgical, `2` = upgrades to full clear.
static RING_KMOD_SURGICAL_INVAL: AtomicU8 = AtomicU8::new(0);

/// `true` for the errors of a module that predates slot templates (an
/// unknown ioctl is `ENOTTY`; some builds answer `EINVAL`).
pub(crate) fn template_ioctl_unsupported(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::ENOTTY | libc::EINVAL))
}

/// `/dev/offscript-ring`.
pub struct OffscriptRingDevice {
    fd: OwnedFd,
    run_page: Option<NonNull<RingRun>>,
}

// SAFETY: the run page is only touched through `RingVcpu`, which is `&mut`;
// the ioctls are thread-safe in the module.
unsafe impl Send for OffscriptRingDevice {}
unsafe impl Sync for OffscriptRingDevice {}

impl OffscriptRingDevice {
    pub fn open() -> Result<Self> {
        // SAFETY: plain `open(2)` of a NUL-terminated path.
        let fd = unsafe {
            libc::open(
                c"/dev/offscript-ring".as_ptr(),
                libc::O_RDWR | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error()).context("opening /dev/offscript-ring");
        }
        // SAFETY: `fd` is fresh and owned from here on.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        // SAFETY: `_IO` ioctl without an argument.
        let version = unsafe { libc::ioctl(fd.as_raw_fd(), OFFSCRIPT_RING_GET_API_VERSION as _) };
        ensure!(
            version == OFFSCRIPT_RING_ABI_VERSION as i32,
            "/dev/offscript-ring speaks ABI {version}, this build needs {OFFSCRIPT_RING_ABI_VERSION}"
        );
        // SAFETY: shared mapping of the module's run page; unmapped on drop.
        let page = unsafe {
            libc::mmap(
                ptr::null_mut(),
                OFFSCRIPT_RING_RUN_MMAP_LEN,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        let run_page = if page == libc::MAP_FAILED {
            None
        } else {
            NonNull::new(page.cast::<RingRun>())
        };
        Ok(Self { fd, run_page })
    }

    fn ioctl<T>(&self, request: u32, arg: *const T, what: &str) -> Result<()> {
        self.ioctl_io(request, arg)
            .with_context(|| format!("{what} ioctl"))
    }

    fn ioctl_io<T>(&self, request: u32, arg: *const T) -> io::Result<()> {
        // SAFETY: `request` encodes `size_of::<T>()`; `arg` is valid for it
        // (and for writes when the request is `_IOWR`).
        let ret = unsafe { libc::ioctl(self.fd.as_raw_fd(), request as _, arg) };
        if ret < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for OffscriptRingDevice {
    fn drop(&mut self) {
        if let Some(page) = self.run_page {
            // SAFETY: mapped in `open` with this length.
            unsafe { libc::munmap(page.as_ptr().cast(), OFFSCRIPT_RING_RUN_MMAP_LEN) };
        }
    }
}

impl RingDevice for OffscriptRingDevice {
    fn set_mem_slot(&self, slot: &RingMemSlot) -> Result<()> {
        self.ioctl(
            OFFSCRIPT_RING_SET_MEM_SLOT,
            slot,
            "OFFSCRIPT_RING_SET_MEM_SLOT",
        )
    }

    fn set_guest_pml4(&self, gpa: u64) -> Result<()> {
        self.ioctl(
            OFFSCRIPT_RING_SET_GUEST_PML4,
            &gpa,
            "OFFSCRIPT_RING_SET_GUEST_PML4",
        )
    }

    fn inval_range(&self, range: &RingInvalRange) -> Result<()> {
        self.ioctl(
            OFFSCRIPT_RING_INVAL_RANGE,
            range,
            "OFFSCRIPT_RING_INVAL_RANGE",
        )
    }

    fn run(&self, run: NonNull<RingRun>) -> io::Result<()> {
        // SAFETY: the run page (mmap mode) or `run` stays valid and
        // exclusively ours for the duration of the ioctl.
        let ret = unsafe {
            if self.run_page == Some(run) {
                libc::ioctl(self.fd.as_raw_fd(), OFFSCRIPT_RING_RUN_MMAP as _, 0usize)
            } else {
                libc::ioctl(self.fd.as_raw_fd(), OFFSCRIPT_RING_RUN as _, run.as_ptr())
            }
        };
        if ret < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    fn run_page(&self) -> Option<NonNull<RingRun>> {
        self.run_page
    }

    fn tsc_khz(&self) -> u64 {
        host_tsc_khz()
    }

    fn set_slot_template(&self, template: &RingSlotTemplate) -> io::Result<()> {
        self.ioctl_io(OFFSCRIPT_RING_SET_SLOT_TEMPLATE, template)
    }

    fn reset_dirty(&self, reset: &mut RingResetDirty) -> io::Result<()> {
        self.ioctl_io(OFFSCRIPT_RING_RESET_DIRTY, reset)
    }

    fn get_dirty_log(&self, log: &RingDirtyLog) -> io::Result<()> {
        self.ioctl_io(OFFSCRIPT_RING_GET_DIRTY_LOG, log)
    }

    fn surgical_mode_b_inval(&self) -> Option<bool> {
        match RING_KMOD_SURGICAL_INVAL.load(Ordering::Relaxed) {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        }
    }

    fn set_surgical_mode_b_inval(&self, surgical: bool) {
        let val = if surgical { 1 } else { 2 };
        let _ = RING_KMOD_SURGICAL_INVAL.compare_exchange(
            0,
            val,
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
    }
}

/// Open the device for `backend` (`kvm` hosts the `ring-emu` emulator).
pub(crate) fn open_device(backend: UnikernelBackend, kvm: &Kvm) -> Result<Arc<dyn RingDevice>> {
    Ok(match backend {
        UnikernelBackend::Ring => Arc::new(OffscriptRingDevice::open()?),
        UnikernelBackend::RingEmu => Arc::new(crate::ring_emu::RingEmulator::new(kvm)?),
        UnikernelBackend::Kvm => bail!("open_device on the KVM backend"),
    })
}

/// Host TSC frequency for ring guests (`rdtsc` at CPL3 reads the host TSC),
/// measured once per process against `CLOCK_MONOTONIC` (median of 3 x 2 ms).
pub fn host_tsc_khz() -> u64 {
    static KHZ: OnceLock<u64> = OnceLock::new();
    *KHZ.get_or_init(|| {
        let mut samples = [0u64; 3];
        for s in &mut samples {
            let t0 = Instant::now();
            // SAFETY: `rdtsc` is unprivileged on Linux.
            let c0 = unsafe { core::arch::x86_64::_rdtsc() };
            while t0.elapsed().as_micros() < 2_000 {
                std::hint::spin_loop();
            }
            let c1 = unsafe { core::arch::x86_64::_rdtsc() };
            let ns = t0.elapsed().as_nanos().max(1) as u64;
            *s = (c1.wrapping_sub(c0)).saturating_mul(1_000_000) / ns;
        }
        samples.sort_unstable();
        samples[1].max(1_000_000)
    })
}

// ---------------------------------------------------------------------------
// vCPU
// ---------------------------------------------------------------------------

/// A fault the module did not vector to the guest's CPL3 handler.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RingFault {
    pub vector: u32,
    pub error_code: u64,
    pub addr: u64,
    pub rip: u64,
}

/// One `OFFSCRIPT_RING_RUN` result.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RingExit {
    Hypercall {
        port: u16,
        arg: u32,
    },
    Hlt,
    /// Signal or `immediate_exit`: run again to continue.
    Intr,
    /// `OFFSCRIPT_RING_EXIT_FAULT`: no CPL3 handler, or a fault inside it.
    Fault(RingFault),
    /// `OFFSCRIPT_RING_EXIT_EXCEPTION`: a vector the module never vectors.
    Exception(RingFault),
}

/// The vCPU of a ring context: its [`RingRun`] state (the device's `mmap`ed
/// page, or a private copy for `OFFSCRIPT_RING_RUN`).
pub struct RingVcpu {
    dev: Arc<dyn RingDevice>,
    run: NonNull<RingRun>,
    _owned: Option<Box<RingRun>>,
    /// Little-endian `hypercall_arg` of the last exit, lent out as `IoOut` data.
    arg_bytes: [u8; 4],
    last_fault: Option<RingFault>,
}

// SAFETY: `run` points into `_owned` or the device's page; both move with `self`.
unsafe impl Send for RingVcpu {}

impl RingVcpu {
    pub fn new(dev: Arc<dyn RingDevice>) -> Self {
        let (run, owned) = match dev.run_page() {
            Some(page) => (page, None),
            None => {
                let mut b = Box::new(RingRun::default());
                (NonNull::from(&mut *b), Some(b))
            }
        };
        // SAFETY: `run` is valid for writes (see above).
        unsafe { run.as_ptr().write(RingRun::default()) };
        Self {
            dev,
            run,
            _owned: owned,
            arg_bytes: [0; 4],
            last_fault: None,
        }
    }

    #[inline]
    pub fn state(&self) -> &RingRun {
        // SAFETY: valid for the life of `self`; only `&mut self` mutates it.
        unsafe { self.run.as_ref() }
    }

    #[inline]
    pub fn state_mut(&mut self) -> &mut RingRun {
        // SAFETY: as in `state`.
        unsafe { self.run.as_mut() }
    }

    #[inline]
    pub fn device(&self) -> &Arc<dyn RingDevice> {
        &self.dev
    }

    /// Fault the last [`RingExit::Fault`] / [`RingExit::Exception`] reported.
    pub fn last_fault(&self) -> Option<RingFault> {
        self.last_fault
    }

    /// Boot state: `rip = entry`, the kernel stack, `gs_base = TLS_GPA`, and
    /// the CPL3 fault entry pre-registered so a snapshot resumed on the ring
    /// (which never ran the guest's own registration) can fault.
    pub fn boot(&mut self, entry_rip: u64, fault_entry: u64) {
        let run = self.state_mut();
        *run = RingRun::default();
        run.regs.rip = entry_rip;
        run.regs.rsp = STACK_TOP_GPA;
        run.regs.rflags = RING_RFLAGS_FIXED;
        run.regs.gs_base = TLS_GPA;
        run.cpl3_fault_handler_rip = fault_entry;
    }

    pub fn run(&mut self) -> Result<RingExit> {
        match self.dev.run(self.run) {
            Ok(()) => {}
            Err(e) if e.raw_os_error() == Some(libc::EINTR) => return Ok(RingExit::Intr),
            Err(e) => return Err(e).context("OFFSCRIPT_RING_RUN"),
        }
        let r = self.state();
        let fault = RingFault {
            vector: r.exception_vector,
            error_code: r.exception_error_code,
            addr: r.fault_addr,
            rip: r.regs.rip,
        };
        Ok(match r.exit_reason {
            OFFSCRIPT_RING_EXIT_HYPERCALL => RingExit::Hypercall {
                port: r.hypercall_port,
                arg: r.hypercall_arg,
            },
            OFFSCRIPT_RING_EXIT_HLT => RingExit::Hlt,
            OFFSCRIPT_RING_EXIT_INTR => RingExit::Intr,
            OFFSCRIPT_RING_EXIT_FAULT => {
                self.last_fault = Some(fault);
                RingExit::Fault(fault)
            }
            OFFSCRIPT_RING_EXIT_EXCEPTION => {
                self.last_fault = Some(fault);
                RingExit::Exception(fault)
            }
            other => bail!("OFFSCRIPT_RING_RUN returned unknown exit_reason {other}"),
        })
    }

    /// [`Self::run`] reported as a KVM exit: a hypercall is
    /// `IoOut(port, arg)`, `EXIT_INTR` is `EINTR`, and an unhandled fault is
    /// `Shutdown` (logged with its vector and address).
    fn run_kvm_exit(&mut self) -> Result<VcpuExit<'_>, kvm_ioctls::Error> {
        let exit = match self.run() {
            Ok(exit) => exit,
            Err(e) => {
                eprintln!("ring backend: {e:#}");
                let errno = e
                    .downcast_ref::<io::Error>()
                    .and_then(io::Error::raw_os_error)
                    .unwrap_or(libc::EIO);
                return Err(kvm_ioctls::Error::new(errno));
            }
        };
        Ok(match exit {
            RingExit::Hypercall { port, arg } => {
                self.arg_bytes = arg.to_le_bytes();
                VcpuExit::IoOut(port, &self.arg_bytes)
            }
            RingExit::Hlt => VcpuExit::Hlt,
            RingExit::Intr => return Err(kvm_ioctls::Error::new(libc::EINTR)),
            RingExit::Fault(f) | RingExit::Exception(f) => {
                eprintln!(
                    "ring backend: unhandled CPL3 fault vector={} error={:#x} addr={:#x} rip={:#x}",
                    f.vector, f.error_code, f.addr, f.rip
                );
                VcpuExit::Shutdown
            }
        })
    }

    #[inline]
    pub fn immediate_exit_ptr(&mut self) -> *mut u8 {
        // SAFETY: field of the live run state.
        unsafe { &raw mut (*self.run.as_ptr()).immediate_exit }
    }
}

// ---------------------------------------------------------------------------
// Register conversions and synthesized KVM state
// ---------------------------------------------------------------------------

pub(crate) fn kvm_regs_from_ring(r: &RingRegs) -> kvm_regs {
    kvm_regs {
        rax: r.rax,
        rbx: r.rbx,
        rcx: r.rcx,
        rdx: r.rdx,
        rsi: r.rsi,
        rdi: r.rdi,
        rsp: r.rsp,
        rbp: r.rbp,
        r8: r.r8,
        r9: r.r9,
        r10: r.r10,
        r11: r.r11,
        r12: r.r12,
        r13: r.r13,
        r14: r.r14,
        r15: r.r15,
        rip: r.rip,
        rflags: r.rflags,
    }
}

pub(crate) fn ring_regs_from_kvm(r: &kvm_regs, fs_base: u64, gs_base: u64) -> RingRegs {
    RingRegs {
        rax: r.rax,
        rbx: r.rbx,
        rcx: r.rcx,
        rdx: r.rdx,
        rsi: r.rsi,
        rdi: r.rdi,
        rsp: r.rsp,
        rbp: r.rbp,
        r8: r.r8,
        r9: r.r9,
        r10: r.r10,
        r11: r.r11,
        r12: r.r12,
        r13: r.r13,
        r14: r.r14,
        r15: r.r15,
        rip: r.rip,
        rflags: r.rflags,
        fs_base,
        gs_base,
    }
}

/// The Ring 0 long-mode `sregs` a fresh KVM vCPU boots with
/// ([`crate::configure_vcpu_long_mode`]), for vCPU state captured on the ring.
pub(crate) fn synthesized_sregs(fs_base: u64, gs_base: u64) -> kvm_sregs {
    let mut s = kvm_sregs {
        tr: kvm_segment {
            limit: 0xffff,
            type_: 0xb,
            present: 1,
            ..Default::default()
        },
        ldt: kvm_segment {
            limit: 0xffff,
            type_: 0x2,
            present: 1,
            ..Default::default()
        },
        apic_base: 0xfee0_0900,
        ..Default::default()
    };
    s.idt.limit = 0xffff;
    crate::apply_long_mode_sregs(&mut s);
    s.fs.base = fs_base;
    s.gs.base = gs_base;
    s
}

/// `true` when `rip` directly follows a hypercall instruction (`out dx, eax`
/// or `syscall`) in Slot 0, i.e. no XMM state is live (SysV: all
/// caller-saved) and the state can move between KVM and the ring.
pub(crate) fn at_hypercall_boundary(slot0: &[u8], rip: u64) -> bool {
    let Some(off) = rip.checked_sub(SLOT0_GPA).map(|o| o as usize) else {
        return false;
    };
    (off >= 1 && slot0.get(off - 1) == Some(&0xef))
        || (off >= 2 && slot0.get(off - 2..off) == Some(&[0x0f, 0x05]))
}

// ---------------------------------------------------------------------------
// Backend-neutral VM / vCPU used by the one-shot and warm-VM loops
// ---------------------------------------------------------------------------

/// Slot flags for the module: Slots 0/1 are code, Slots 2 and 4 are never
/// executed (Slot 2 is RO control/ingress, Slot 4 is RW shared egress), and
/// Slot 3 also holds JIT code (the guest's W^X PTEs keep its data NX).
fn ring_mem_slot(region: &kvm_userspace_memory_region) -> RingMemSlot {
    let mut flags = 0;
    if region.flags & KVM_MEM_READONLY != 0 {
        flags |= OFFSCRIPT_RING_MEM_READONLY;
    }
    if region.slot != 2 && region.slot != 4 {
        flags |= OFFSCRIPT_RING_MEM_EXECUTABLE;
    }
    RingMemSlot {
        slot: region.slot,
        flags,
        guest_phys_addr: region.guest_phys_addr,
        memory_size: region.memory_size,
        userspace_addr: region.userspace_addr,
    }
}

/// A microVM's address space: a KVM VM or a ring context.
pub(crate) enum GuestVm {
    Kvm(VmFd),
    Ring(Arc<dyn RingDevice>),
}

impl GuestVm {
    /// A new VM on the [`selected_backend`].
    pub(crate) fn create(kvm: &Kvm, what: &str) -> Result<Self> {
        match selected_backend()? {
            UnikernelBackend::Kvm => Ok(Self::Kvm(
                kvm.create_vm()
                    .with_context(|| format!("create_vm for {what}"))?,
            )),
            backend => Ok(Self::Ring(
                open_device(backend, kvm)
                    .with_context(|| format!("{} context for {what}", backend.name()))?,
            )),
        }
    }

    #[inline]
    pub(crate) fn is_ring(&self) -> bool {
        matches!(self, Self::Ring(_))
    }

    /// `KVM_SET_USER_MEMORY_REGION`, or `OFFSCRIPT_RING_SET_MEM_SLOT` plus
    /// `SET_GUEST_PML4` (Slot 3 holds the guest tables) and an invalidation
    /// of every mirrored mapping.
    ///
    /// # Safety
    /// As `VmFd::set_user_memory_region`: the host range stays mapped while
    /// registered.
    pub(crate) unsafe fn set_user_memory_region(
        &self,
        region: kvm_userspace_memory_region,
    ) -> Result<()> {
        match self {
            // SAFETY: forwarded contract.
            Self::Kvm(vm) => unsafe { vm.set_user_memory_region(region) }.map_err(Into::into),
            Self::Ring(dev) => {
                dev.set_mem_slot(&ring_mem_slot(&region))?;
                if region.slot == 3 && region.memory_size != 0 {
                    dev.set_guest_pml4(PML4_GPA)?;
                }
                dev.inval_all()
            }
        }
    }

    /// Fetch and clear the dirty bitmap of `slot` (`KVM_GET_DIRTY_LOG`, or
    /// `OFFSCRIPT_RING_GET_DIRTY_LOG` with `OFFSCRIPT_RING_DIRTY_CLEAR`). A
    /// ring module without a dirty log reports every page.
    pub(crate) fn get_dirty_log(&self, slot: u32, memory_size: usize) -> Result<Vec<u64>> {
        match self {
            Self::Kvm(vm) => vm.get_dirty_log(slot, memory_size).map_err(Into::into),
            Self::Ring(_) => Ok(self
                .ring_dirty_log(slot, memory_size, true)?
                .unwrap_or_else(|| all_pages_bitmap(memory_size))),
        }
    }

    /// The ring module's dirty bitmap of `slot` (`clear`: also clear and
    /// write-protect the reported pages), or `None` when the device has no
    /// dirty log (or this is KVM).
    pub(crate) fn ring_dirty_log(
        &self,
        slot: u32,
        memory_size: usize,
        clear: bool,
    ) -> Result<Option<Vec<u64>>> {
        if !self.is_ring() {
            return Ok(None);
        }
        let mut bitmap = vec![0u64; (memory_size / PAGE_SIZE as usize).div_ceil(64)];
        Ok(self
            .ring_dirty_log_into(slot, &mut bitmap, clear)?
            .then_some(bitmap))
    }

    /// [`Self::ring_dirty_log`] into `bitmap` (one bit per page of the
    /// slot), which is overwritten. `Ok(false)`: no dirty log.
    pub(crate) fn ring_dirty_log_into(
        &self,
        slot: u32,
        bitmap: &mut [u64],
        clear: bool,
    ) -> Result<bool> {
        let Self::Ring(dev) = self else {
            return Ok(false);
        };
        let log = RingDirtyLog {
            slot,
            flags: if clear { OFFSCRIPT_RING_DIRTY_CLEAR } else { 0 },
            bitmap_userspace_addr: bitmap.as_mut_ptr() as u64,
            bitmap_size: size_of_val(bitmap) as u64,
        };
        match dev.get_dirty_log(&log) {
            Ok(()) => Ok(true),
            Err(e) if template_ioctl_unsupported(&e) => Ok(false),
            Err(e) => Err(e).context("OFFSCRIPT_RING_GET_DIRTY_LOG"),
        }
    }

    /// Attach `template` (a read-only `MAP_SHARED` view of the slot's clean
    /// contents) to ring `slot`, or detach it with `None`. `Ok(false)`: the
    /// module has no slot templates (or this is KVM).
    pub(crate) fn set_slot_template(
        &self,
        slot: u32,
        template: Option<&HostMapping>,
    ) -> Result<bool> {
        let Self::Ring(dev) = self else {
            return Ok(false);
        };
        let arg = RingSlotTemplate {
            slot,
            flags: if template.is_some() {
                OFFSCRIPT_RING_TEMPLATE_ENABLE
            } else {
                0
            },
            template_userspace_addr: template.map_or(0, |t| t.as_ptr() as u64),
            template_size: template.map_or(0, |t| t.len() as u64),
        };
        match dev.set_slot_template(&arg) {
            Ok(()) => Ok(true),
            Err(e) if template_ioctl_unsupported(&e) => Ok(false),
            Err(e) => Err(e).context("OFFSCRIPT_RING_SET_SLOT_TEMPLATE"),
        }
    }

    /// `OFFSCRIPT_RING_RESET_DIRTY` on a ring slot with a template: restore
    /// its dirty pages in place (`flags = 0`) or unpin and forget them
    /// ([`OFFSCRIPT_RING_RESET_RECLAIM`]). Returns the page count.
    pub(crate) fn reset_dirty(&self, slot: u32, flags: u32) -> Result<u64> {
        let Self::Ring(dev) = self else {
            bail!("OFFSCRIPT_RING_RESET_DIRTY on a KVM VM");
        };
        let mut arg = RingResetDirty {
            slot,
            flags,
            pages_reset: 0,
        };
        dev.reset_dirty(&mut arg)
            .context("OFFSCRIPT_RING_RESET_DIRTY")?;
        Ok(arg.pages_reset)
    }

    /// Drop the ring's mappings after the host replaced or discarded slot
    /// pages (`MAP_FIXED`, `MADV_DONTNEED`); KVM follows the host page
    /// tables through its MMU notifier and needs nothing.
    #[inline]
    pub(crate) fn backing_changed(&self) -> Result<()> {
        match self {
            Self::Kvm(_) => Ok(()),
            Self::Ring(dev) => dev.inval_all(),
        }
    }

    /// Flush mirrored shadow page-table leaves after guest page tables in
    /// Slot 3 changed, while keeping Slot 3's pinned template `pstate` cache
    /// intact (`OFFSCRIPT_RING_SET_GUEST_PML4` zaps shadow leaves without
    /// unpinning `t->pages`). KVM flushes its guest TLB via `set_sregs`.
    #[inline]
    pub(crate) fn guest_pt_changed(&self) -> Result<()> {
        match self {
            Self::Kvm(_) => Ok(()),
            Self::Ring(dev) => dev.set_guest_pml4(PML4_GPA),
        }
    }

    /// Surgically invalidate `[guest_virt_addr, guest_virt_addr + size)` via
    /// `OFFSCRIPT_RING_INVAL_RANGE`.
    #[inline]
    pub(crate) fn inval_gva_range(&self, guest_virt_addr: u64, size: u64) -> Result<()> {
        match self {
            Self::Kvm(_) => Ok(()),
            Self::Ring(dev) => dev.inval_range(&RingInvalRange {
                guest_virt_addr,
                size,
            }),
        }
    }

    #[inline]
    pub(crate) fn surgical_mode_b_inval(&self) -> Option<bool> {
        match self {
            Self::Kvm(_) => Some(false),
            Self::Ring(dev) => dev.surgical_mode_b_inval(),
        }
    }

    #[inline]
    pub(crate) fn set_surgical_mode_b_inval(&self, surgical: bool) {
        if let Self::Ring(dev) = self {
            dev.set_surgical_mode_b_inval(surgical);
        }
    }

    /// The 2 MiB Slot 2 (`ControlPage` + ingress/response windows) mapping.
    /// The host rewrites Slot 2 between runs. KVM follows the host page tables,
    /// but the ring module pins the page a guest read faults in: with a private
    /// mapping a never-written page is the shared zero page, and the host's
    /// next write CoWs it away from the pinned copy. A shared mapping keeps one
    /// page per offset, so host writes stay visible without an `INVAL`.
    pub(crate) fn slot2_mapping(&self) -> Result<HostMapping> {
        let len = crate::HUGE_PAGE_SIZE as usize;
        match self {
            Self::Kvm(_) => HostMapping::anonymous(len, false),
            Self::Ring(_) => HostMapping::shared_anonymous(len),
        }
    }

    /// Free `[off, len)` of the Slot 2 mapping from [`Self::slot2_mapping`]
    /// (later reads see zeros) and drop the ring's pins of the old pages.
    pub(crate) fn discard_slot2(&self, slot2: &mut HostMapping, off: usize) -> Result<()> {
        if off >= slot2.len() {
            return Ok(());
        }
        let advice = if self.is_ring() {
            libc::MADV_REMOVE
        } else {
            libc::MADV_DONTNEED
        };
        // SAFETY: `[off, len)` lies inside the live mapping.
        let rc = unsafe {
            libc::madvise(
                slot2.as_mut_ptr().add(off).cast(),
                slot2.len() - off,
                advice,
            )
        };
        if rc != 0 {
            bail!(
                "madvise(Slot 2 discard) failed: {}",
                io::Error::last_os_error()
            );
        }
        self.backing_changed()
    }

    /// The 2 MiB Slot 4 (`SLOT4_EGRESS_GPA`) shared Guest-RW / Host-RW egress
    /// slab (`MAP_SHARED | MAP_ANONYMOUS`): 0 FDs, 0 KiB RSS / `Private_Dirty`
    /// while untouched, 4 KiB demand paging on write, and coherent between
    /// guest writes and host reads/hygiene-zeroing without `INVAL_RANGE`.
    pub(crate) fn slot4_mapping(&self) -> Result<HostMapping> {
        HostMapping::shared_anonymous(SLOT4_EGRESS_LEN as usize)
    }

    /// Punch Slot 4's shmem pages back to the OS (`MADV_REMOVE`, 0 KiB RSS)
    /// and drop any ring pins pointing to the old pages.
    pub(crate) fn discard_slot4(&self, slot4: &mut HostMapping) -> Result<()> {
        // SAFETY: `slot4` is a live `MAP_SHARED | MAP_ANONYMOUS` mapping.
        let rc = unsafe { libc::madvise(slot4.as_mut_ptr().cast(), slot4.len(), libc::MADV_REMOVE) };
        if rc != 0 {
            bail!(
                "madvise(Slot 4 discard) failed: {}",
                io::Error::last_os_error()
            );
        }
        self.backing_changed()
    }

    pub(crate) fn stage2_page_stats(&self) -> io::Result<Stage2PageStats> {
        match self {
            Self::Kvm(vm) => crate::hugepages::read_kvm_stage2_page_stats(vm.as_raw_fd()),
            Self::Ring(_) => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the ring backend has no stage-2 page tables",
            )),
        }
    }

    /// `FLAG_CPL3_RING` on the ring, else 0: OR-ed into every
    /// `ControlPage::flags` the host writes.
    #[inline]
    pub(crate) fn control_flags(&self) -> u32 {
        if self.is_ring() { FLAG_CPL3_RING } else { 0 }
    }

    /// TSC frequency for `ControlPage::tsc_khz` on the ring.
    pub(crate) fn ring_tsc_khz(&self) -> Option<u64> {
        match self {
            Self::Kvm(_) => None,
            Self::Ring(dev) => Some(dev.tsc_khz()),
        }
    }
}

/// Every page of a `memory_size`-byte slot, as a dirty bitmap.
fn all_pages_bitmap(memory_size: usize) -> Vec<u64> {
    let pages = memory_size / PAGE_SIZE as usize;
    let mut bitmap = vec![!0u64; pages.div_ceil(64)];
    if pages % 64 != 0
        && let Some(last) = bitmap.last_mut()
    {
        *last = (1u64 << (pages % 64)) - 1;
    }
    bitmap
}

fn ring_capable(kernel: &UnikernelImage) -> Result<()> {
    ensure!(
        kernel.ring_fault_entry != 0,
        "the unikernel ELF has no `offscript_ring_fault_entry` symbol (built before the \
         CPL3 ring backend, or stripped); rebuild it or set {BACKEND_ENV}=kvm"
    );
    Ok(())
}

/// A microVM's vCPU (see [`GuestVm`]).
pub(crate) enum GuestVcpu {
    Kvm(VcpuFd),
    Ring(RingVcpu),
}

impl GuestVcpu {
    /// Fresh boot at the kernel entry point.
    pub(crate) fn boot(vm: &GuestVm, kvm: &Kvm, kernel: &UnikernelImage) -> Result<Self> {
        match vm {
            GuestVm::Kvm(vm) => Ok(Self::Kvm(crate::configure_vcpu_long_mode(
                kvm,
                vm,
                kernel.entry_rip,
            )?)),
            GuestVm::Ring(dev) => {
                ring_capable(kernel)?;
                let mut vcpu = RingVcpu::new(Arc::clone(dev));
                vcpu.boot(kernel.entry_rip, kernel.ring_fault_entry);
                Ok(Self::Ring(vcpu))
            }
        }
    }

    /// A vCPU resuming `snap`.
    pub(crate) fn restore(
        vm: &GuestVm,
        snap: &VcpuSnapshot,
        cpuid: &kvm_bindings::CpuId,
        kernel: &UnikernelImage,
    ) -> Result<Self> {
        match vm {
            GuestVm::Kvm(vm) => Ok(Self::Kvm(snap.restore_into_with_cpuid(vm, cpuid)?)),
            GuestVm::Ring(dev) => {
                ring_capable(kernel)?;
                let mut vcpu = Self::Ring(RingVcpu::new(Arc::clone(dev)));
                if let Self::Ring(r) = &mut vcpu {
                    r.boot(kernel.entry_rip, kernel.ring_fault_entry);
                }
                snap.apply_to_guest(&mut vcpu, kernel.slot0.as_slice())?;
                Ok(vcpu)
            }
        }
    }

    pub(crate) fn tsc_khz(&self) -> u64 {
        match self {
            Self::Kvm(v) => u64::from(v.get_tsc_khz().unwrap_or(4_500_000)),
            Self::Ring(r) => r.dev.tsc_khz(),
        }
    }

    /// Cumulative `(hw_pf_resolved, hw_pf_2m_installed)` counters on a ring
    /// vCPU (`None` on KVM).
    #[inline]
    pub(crate) fn ring_hw_pf_counts(&self) -> Option<(u64, u64)> {
        match self {
            Self::Kvm(_) => None,
            Self::Ring(r) => {
                let s = r.state();
                Some((s.hw_pf_resolved, s.hw_pf_2m_installed))
            }
        }
    }

    #[inline]
    pub(crate) fn run(&mut self) -> Result<VcpuExit<'_>, kvm_ioctls::Error> {
        match self {
            Self::Kvm(v) => v.run(),
            Self::Ring(r) => r.run_kvm_exit(),
        }
    }

    #[inline]
    pub(crate) fn set_kvm_immediate_exit(&mut self, val: u8) {
        match self {
            Self::Kvm(v) => v.set_kvm_immediate_exit(val),
            Self::Ring(r) => r.state_mut().immediate_exit = val,
        }
    }

    /// Byte a signal handler sets to stop the next/current run.
    #[inline]
    pub(crate) fn immediate_exit_ptr(&mut self) -> *mut u8 {
        match self {
            Self::Kvm(v) => &raw mut v.get_kvm_run().immediate_exit,
            Self::Ring(r) => r.immediate_exit_ptr(),
        }
    }

    pub(crate) fn get_regs(&self) -> Result<kvm_regs, kvm_ioctls::Error> {
        match self {
            Self::Kvm(v) => v.get_regs(),
            Self::Ring(r) => Ok(kvm_regs_from_ring(&r.state().regs)),
        }
    }

    pub(crate) fn get_sregs(&self) -> Result<kvm_sregs, kvm_ioctls::Error> {
        match self {
            Self::Kvm(v) => v.get_sregs(),
            Self::Ring(r) => {
                let regs = &r.state().regs;
                let mut s = synthesized_sregs(regs.fs_base, regs.gs_base);
                if let Some(f) = r.last_fault {
                    s.cr2 = f.addr;
                }
                Ok(s)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_slot_flags_follow_the_slot_roles() {
        let region = |slot, flags| kvm_userspace_memory_region {
            slot,
            flags,
            guest_phys_addr: 0,
            memory_size: 0x1000,
            userspace_addr: 0,
        };
        let ro_x = OFFSCRIPT_RING_MEM_READONLY | OFFSCRIPT_RING_MEM_EXECUTABLE;
        assert_eq!(ring_mem_slot(&region(0, KVM_MEM_READONLY)).flags, ro_x);
        assert_eq!(ring_mem_slot(&region(1, KVM_MEM_READONLY)).flags, ro_x);
        assert_eq!(
            ring_mem_slot(&region(2, KVM_MEM_READONLY)).flags,
            OFFSCRIPT_RING_MEM_READONLY
        );
        assert_eq!(
            ring_mem_slot(&region(3, 0)).flags,
            OFFSCRIPT_RING_MEM_EXECUTABLE
        );
        assert_eq!(ring_mem_slot(&region(4, 0)).flags, 0);
    }

    #[test]
    fn hypercall_boundary_detects_out_and_syscall() {
        let mut slot0 = vec![0x90u8; 64];
        slot0[10] = 0xef;
        slot0[20] = 0x0f;
        slot0[21] = 0x05;
        assert!(at_hypercall_boundary(&slot0, SLOT0_GPA + 11));
        assert!(at_hypercall_boundary(&slot0, SLOT0_GPA + 22));
        assert!(!at_hypercall_boundary(&slot0, SLOT0_GPA + 30));
        assert!(!at_hypercall_boundary(&slot0, SLOT0_GPA - 4));
    }

    #[test]
    fn regs_round_trip_between_ring_and_kvm() {
        let ring = RingRegs {
            rax: 1,
            rbx: 2,
            rcx: 3,
            rdx: 4,
            rsi: 5,
            rdi: 6,
            rsp: 7,
            rbp: 8,
            r8: 9,
            r9: 10,
            r10: 11,
            r11: 12,
            r12: 13,
            r13: 14,
            r14: 15,
            r15: 16,
            rip: 17,
            rflags: 0x202,
            fs_base: 19,
            gs_base: 20,
        };
        let kvm = kvm_regs_from_ring(&ring);
        assert_eq!(ring_regs_from_kvm(&kvm, 19, 20), ring);
    }

    #[test]
    fn dirty_log_of_a_ring_vm_reports_every_page() {
        struct Nop;
        impl RingDevice for Nop {
            fn set_mem_slot(&self, _: &RingMemSlot) -> Result<()> {
                Ok(())
            }
            fn set_guest_pml4(&self, _: u64) -> Result<()> {
                Ok(())
            }
            fn inval_range(&self, _: &RingInvalRange) -> Result<()> {
                Ok(())
            }
            fn run(&self, _: NonNull<RingRun>) -> io::Result<()> {
                Ok(())
            }
            fn run_page(&self) -> Option<NonNull<RingRun>> {
                None
            }
            fn tsc_khz(&self) -> u64 {
                1
            }
        }
        let vm = GuestVm::Ring(Arc::new(Nop));
        let log = vm.get_dirty_log(3, 70 * 4096).unwrap();
        assert_eq!(log, vec![!0u64, (1 << 6) - 1]);
        assert_eq!(vm.control_flags(), FLAG_CPL3_RING);
        // A module without slot templates (`ENOTTY`) falls back cleanly.
        assert!(vm.ring_dirty_log(3, 70 * 4096, false).unwrap().is_none());
        let view = HostMapping::anonymous(4096, false).unwrap();
        assert!(!vm.set_slot_template(3, Some(&view)).unwrap());
        assert!(vm.reset_dirty(3, 0).is_err());
    }
}
