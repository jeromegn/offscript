//! Host 2 MiB hugepage (THP) policy for guest memory slots, plus ground-truth
//! inspection of what the kernel actually did.
//!
//! The guest maps Slot 0 (`0x0020_0000`) and its Slot 3 identity map above the
//! first 2 MiB with 2 MiB stage-1 PDEs, and demand-commits the Wasm GC heap and
//! linear memories (`>= 0x0100_0000_0000`) with 2 MiB stage-1 PDEs backed by
//! 2 MiB-aligned Slot 3 frames wherever a VMA covers a whole 2 MiB window
//! (`docs/unikernel-stage1-hugepages.md`). Whether a TLB miss also ends in a single
//! 2 MiB **stage-2** (NPT/EPT) entry is decided on the host by KVM's TDP MMU
//! (`kvm_mmu_hugepage_adjust` / `host_pfn_mapping_level`). It installs a 2 MiB
//! leaf only when all of the following hold:
//!
//! 1. the host virtual range is mapped by a PMD-level page (anonymous THP,
//!    shmem THP, or the huge zero page) in the host page tables;
//! 2. `userspace_addr` and `guest_phys_addr` agree modulo 2 MiB (every slot
//!    GPA here is 2 MiB-aligned, so the host pointer must be 2 MiB-aligned);
//! 3. the memslot does **not** have dirty logging enabled
//!    (`KVM_MEM_LOG_DIRTY_PAGES` forces 4 KiB stage-2 leaves for the whole slot);
//! 4. the iTLB-multihit workaround (`kvm.nx_huge_pages`) does not forbid
//!    executable huge pages.
//!
//! [`HugepageMode`] chooses which slots get 2 MiB host backing:
//!
//! - [`HugepageMode::SharedSlot0Only`] (default): Slot 0 is 2 MiB THP-backed
//!   once per host and shared by every VM (0 B per VM). Per-VM Slot 3 keeps
//!   4 KiB granularity: copy-on-write `memfd` mappings fault 4 KiB private
//!   pages, and dirty logging stays on for O(dirty) resets and snapshots.
//! - [`HugepageMode::FullCompute2M`]: additionally backs Slot 3 with private
//!   2 MiB THPs and registers it without dirty logging, so a dedicated
//!   single-tenant VM gets 2 MiB stage-1 x 2 MiB stage-2 on code and heap.
//!   Warm VMs prefault (and pay) the whole Slot 3 in private RSS; one-shot
//!   VMs fault THPs only for the 2 MiB regions they touch.
//! - [`HugepageMode::Disabled`]: forces 4 KiB host pages everywhere, for A/B
//!   measurements.
//!
//! Verification helpers read `/proc/self/smaps` ([`inspect_vma_smaps`]) and the
//! KVM binary statistics file descriptor ([`read_kvm_stage2_page_stats`],
//! `pages_4k` / `pages_2m` / `pages_1g`), so tests and benchmarks can check the
//! kernel's own counters.

use std::io;
use std::os::fd::RawFd;
use std::ptr;
use std::sync::OnceLock;

/// 2 MiB PMD hugepage size on x86-64.
pub const HUGE_2M: usize = 2 << 20;

/// `MADV_COLLAPSE` (Linux 6.1+): synchronously collapse a range into THPs,
/// independent of the sysfs `enabled` / `defrag` policy.
const MADV_COLLAPSE: libc::c_int = 25;
/// `MADV_POPULATE_WRITE` (Linux 5.14+): prefault a range writable in one call.
const MADV_POPULATE_WRITE: libc::c_int = 23;
/// `KVM_GET_STATS_FD` = `_IO(KVMIO, 0xce)`.
const KVM_GET_STATS_FD: libc::c_ulong = 0xae_ce;

// ---------------------------------------------------------------------------
// Modes and per-mapping policies
// ---------------------------------------------------------------------------

/// Which guest memory slots are backed by 2 MiB host pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum HugepageMode {
    /// 4 KiB host pages on every slot (A/B baseline).
    Disabled,
    /// 2 MiB THP on the host-wide shared Slot 0 image only; per-VM Slot 3
    /// keeps 4 KiB copy-on-write granularity and dirty logging.
    #[default]
    SharedSlot0Only,
    /// 2 MiB THP on Slot 0 and on a private, dirty-log-free Slot 3 for
    /// dedicated single-tenant VMs.
    FullCompute2M,
}

impl HugepageMode {
    pub const ALL: [HugepageMode; 3] = [
        HugepageMode::Disabled,
        HugepageMode::SharedSlot0Only,
        HugepageMode::FullCompute2M,
    ];

    /// Host backing policy for the shared Slot 0 image.
    #[inline]
    pub fn slot0_policy(self) -> HugepagePolicy {
        match self {
            HugepageMode::Disabled => HugepagePolicy::Force4K,
            HugepageMode::SharedSlot0Only | HugepageMode::FullCompute2M => HugepagePolicy::Huge2M,
        }
    }

    /// Host backing policy for a private (non-CoW) Slot 3.
    #[inline]
    pub fn private_slot3_policy(self) -> HugepagePolicy {
        match self {
            HugepageMode::Disabled => HugepagePolicy::Force4K,
            HugepageMode::SharedSlot0Only => HugepagePolicy::Small4K,
            HugepageMode::FullCompute2M => HugepagePolicy::Huge2M,
        }
    }

    /// Whether Slot 3 is registered with `KVM_MEM_LOG_DIRTY_PAGES`.
    ///
    /// Dirty logging makes KVM map the whole slot with 4 KiB stage-2 leaves,
    /// so it is dropped only in [`HugepageMode::FullCompute2M`].
    #[inline]
    pub fn slot3_dirty_log(self) -> bool {
        !matches!(self, HugepageMode::FullCompute2M)
    }

    /// Slot 3 backing of a snapshot-restored `WarmVm` in this mode.
    #[inline]
    pub fn warm_slot3_backing(self) -> Slot3Backing {
        match self {
            HugepageMode::Disabled | HugepageMode::SharedSlot0Only => Slot3Backing::COW_4K,
            HugepageMode::FullCompute2M => Slot3Backing::PRIVATE_2M,
        }
    }

    /// Slot 3 backing of a one-shot `run_cwasm_once` VM (always private).
    ///
    /// `FullCompute2M` one-shot VMs fault their THPs lazily
    /// ([`Slot3Backing::PRIVATE_2M_LAZY`]): prefaulting a 64 MiB Slot 3 cost
    /// 50-63 ms of setup for a < 1 ms faster run of an 18 MiB GC workload
    /// (`docs/unikernel-stage1-hugepages.md`). Warm VMs reuse Slot 3 and keep
    /// the prefault.
    #[inline]
    pub fn oneshot_slot3_backing(self) -> Slot3Backing {
        match self {
            HugepageMode::FullCompute2M => Slot3Backing::PRIVATE_2M_LAZY,
            other => Slot3Backing {
                private: true,
                policy: other.private_slot3_policy(),
                dirty_log: true,
                prefault: false,
            },
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            HugepageMode::Disabled => "disabled",
            HugepageMode::SharedSlot0Only => "shared-slot0",
            HugepageMode::FullCompute2M => "full-compute-2m",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "disabled" | "off" | "4k" => Some(HugepageMode::Disabled),
            "shared-slot0" | "shared_slot0_only" | "sharedslot0only" | "slot0" => {
                Some(HugepageMode::SharedSlot0Only)
            }
            "full-compute-2m" | "full_compute_2m" | "fullcompute2m" | "full" => {
                Some(HugepageMode::FullCompute2M)
            }
            _ => None,
        }
    }
}

impl std::fmt::Display for HugepageMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Host backing policy for a single anonymous mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HugepagePolicy {
    /// Single `mmap`, kernel-default page size, no `madvise`.
    Default,
    /// 4 KiB pages without an alignment requirement. Adds `MADV_NOHUGEPAGE`
    /// only when host THP is `[always]`; otherwise this is one `mmap`.
    Small4K,
    /// 2 MiB-aligned virtual range plus `MADV_NOHUGEPAGE`: 4 KiB host pages
    /// even under THP `[always]`, at the same alignment as [`Self::Huge2M`]
    /// so A/B runs differ only in page size.
    Force4K,
    /// 2 MiB-aligned virtual range plus `MADV_HUGEPAGE`.
    Huge2M,
}

impl HugepagePolicy {
    #[inline]
    pub fn wants_2m_alignment(self) -> bool {
        matches!(self, HugepagePolicy::Force4K | HugepagePolicy::Huge2M)
    }
}

/// Host backing of one VM's Slot 3. Normally derived from [`HugepageMode`];
/// exposed so benchmarks can separate page-size effects from copy-on-write and
/// dirty-logging fault costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Slot3Backing {
    /// Private anonymous copy of the template. `false` = `MAP_PRIVATE` CoW
    /// `memfd` mapping (snapshot-restored VMs only; one-shot VMs are always private).
    pub private: bool,
    /// Page policy of a private Slot 3 (ignored for CoW mappings).
    pub policy: HugepagePolicy,
    /// Register with `KVM_MEM_LOG_DIRTY_PAGES` (forces 4 KiB stage-2 leaves,
    /// re-write-protects dirtied pages on every `KVM_GET_DIRTY_LOG`).
    pub dirty_log: bool,
    /// `MADV_POPULATE_WRITE` a private Slot 3 before boot.
    pub prefault: bool,
}

impl Slot3Backing {
    /// Multi-tenant default: 4 KiB CoW `memfd` mapping with dirty logging.
    pub const COW_4K: Slot3Backing = Slot3Backing {
        private: false,
        policy: HugepagePolicy::Default,
        dirty_log: true,
        prefault: false,
    };
    /// `FullCompute2M`: private prefaulted 2 MiB THP without dirty logging.
    pub const PRIVATE_2M: Slot3Backing = Slot3Backing {
        private: true,
        policy: HugepagePolicy::Huge2M,
        dirty_log: false,
        prefault: true,
    };
    /// [`Self::PRIVATE_2M`] without the prefault: the host allocates (and
    /// zeroes) a 2 MiB THP only when the guest first touches that 2 MiB of
    /// Slot 3, instead of populating the whole slot before boot. Pairs with
    /// the guest's 2 MiB-aligned stage-1 frames for one-shot compute VMs.
    pub const PRIVATE_2M_LAZY: Slot3Backing = Slot3Backing {
        private: true,
        policy: HugepagePolicy::Huge2M,
        dirty_log: false,
        prefault: false,
    };
    /// Ablation: private prefaulted 4 KiB pages without dirty logging.
    pub const PRIVATE_4K_NO_LOG: Slot3Backing = Slot3Backing {
        private: true,
        policy: HugepagePolicy::Force4K,
        dirty_log: false,
        prefault: true,
    };
}

// ---------------------------------------------------------------------------
// Host capability probing
// ---------------------------------------------------------------------------

/// `/sys/kernel/mm/transparent_hugepage/enabled`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThpEnabled {
    Always,
    Madvise,
    Never,
    Unknown,
}

/// `/sys/kernel/mm/transparent_hugepage/shmem_enabled`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShmemThp {
    Always,
    WithinSize,
    Advise,
    Never,
    Deny,
    Force,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct HostHugepageCaps {
    pub thp_enabled: ThpEnabled,
    /// Raw selected `defrag` policy (`always`, `defer`, `defer+madvise`, `madvise`, `never`).
    pub thp_defrag: String,
    pub shmem_enabled: ShmemThp,
    /// `hpage_pmd_size` in KiB (normally 2048).
    pub hpage_pmd_kib: u64,
    /// `Hugepagesize:` from `/proc/meminfo` (hugetlbfs default size) in KiB.
    pub hugepagesize_kib: u64,
    pub use_zero_page: bool,
    /// `/sys/module/kvm/parameters/nx_huge_pages` (`Some(true)` forbids
    /// executable 2 MiB stage-2 mappings, e.g. on iTLB-multihit-affected CPUs).
    pub kvm_nx_huge_pages: Option<bool>,
}

impl HostHugepageCaps {
    /// Read the host's current THP configuration (uncached).
    pub fn probe() -> Self {
        let sys = |name: &str| {
            std::fs::read_to_string(format!("/sys/kernel/mm/transparent_hugepage/{name}"))
                .unwrap_or_default()
        };
        let thp_enabled = match selected_bracket(&sys("enabled")).as_deref() {
            Some("always") => ThpEnabled::Always,
            Some("madvise") => ThpEnabled::Madvise,
            Some("never") => ThpEnabled::Never,
            _ => ThpEnabled::Unknown,
        };
        let shmem_enabled = match selected_bracket(&sys("shmem_enabled")).as_deref() {
            Some("always") => ShmemThp::Always,
            Some("within_size") => ShmemThp::WithinSize,
            Some("advise") => ShmemThp::Advise,
            Some("never") => ShmemThp::Never,
            Some("deny") => ShmemThp::Deny,
            Some("force") => ShmemThp::Force,
            _ => ShmemThp::Unknown,
        };
        let thp_defrag = selected_bracket(&sys("defrag")).unwrap_or_default();
        let hpage_pmd_kib = sys("hpage_pmd_size")
            .trim()
            .parse::<u64>()
            .map_or(0, |b| b / 1024);
        let hugepagesize_kib = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|m| {
                m.lines()
                    .find_map(|l| l.strip_prefix("Hugepagesize:").and_then(parse_kib))
            })
            .unwrap_or(0);
        let use_zero_page = sys("use_zero_page").trim() == "1";
        let kvm_nx_huge_pages = std::fs::read_to_string("/sys/module/kvm/parameters/nx_huge_pages")
            .ok()
            .map(|s| {
                let s = s.trim();
                s.eq_ignore_ascii_case("y") || s == "1" || s.eq_ignore_ascii_case("force")
            });
        Self {
            thp_enabled,
            thp_defrag,
            shmem_enabled,
            hpage_pmd_kib,
            hugepagesize_kib,
            use_zero_page,
            kvm_nx_huge_pages,
        }
    }

    /// Process-wide cached probe (sysfs is read once).
    pub fn get() -> &'static HostHugepageCaps {
        static CAPS: OnceLock<HostHugepageCaps> = OnceLock::new();
        CAPS.get_or_init(Self::probe)
    }

    /// Anonymous THP is available to `MADV_HUGEPAGE` regions.
    #[inline]
    pub fn anon_thp_on_madvise(&self) -> bool {
        matches!(self.thp_enabled, ThpEnabled::Always | ThpEnabled::Madvise)
    }

    /// `memfd`/shmem page cache can be backed by THP (for `MADV_HUGEPAGE`
    /// mappings at least).
    #[inline]
    pub fn shmem_thp_possible(&self) -> bool {
        matches!(
            self.shmem_enabled,
            ShmemThp::Always | ShmemThp::WithinSize | ShmemThp::Advise | ShmemThp::Force
        )
    }

    /// Stage-2 2 MiB mappings of executable guest code are allowed.
    #[inline]
    pub fn kvm_exec_hugepages_allowed(&self) -> bool {
        self.kvm_nx_huge_pages != Some(true)
    }

    pub fn summary(&self) -> String {
        format!(
            "THP enabled={:?} defrag={} shmem_enabled={:?} hpage_pmd={} KiB Hugepagesize={} KiB use_zero_page={} kvm.nx_huge_pages={:?}",
            self.thp_enabled,
            self.thp_defrag,
            self.shmem_enabled,
            self.hpage_pmd_kib,
            self.hugepagesize_kib,
            self.use_zero_page,
            self.kvm_nx_huge_pages,
        )
    }
}

fn selected_bracket(s: &str) -> Option<String> {
    let start = s.find('[')?;
    let end = s[start..].find(']')? + start;
    Some(s[start + 1..end].to_string())
}

fn parse_kib(rest: &str) -> Option<u64> {
    rest.split_whitespace().next()?.parse().ok()
}

// ---------------------------------------------------------------------------
// madvise helpers
// ---------------------------------------------------------------------------

fn madvise(ptr: *mut u8, len: usize, advice: libc::c_int) -> io::Result<()> {
    if len == 0 {
        return Ok(());
    }
    // SAFETY: none of the advice values used here (HUGEPAGE, NOHUGEPAGE,
    // COLLAPSE, POPULATE_WRITE) changes the contents seen by the process.
    if unsafe { libc::madvise(ptr.cast(), len, advice) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `madvise(MADV_HUGEPAGE)`: allow THP for the range (needed under `[madvise]`).
pub fn madvise_hugepage(ptr: *mut u8, len: usize) -> io::Result<()> {
    madvise(ptr, len, libc::MADV_HUGEPAGE)
}

/// `madvise(MADV_NOHUGEPAGE)`: keep 4 KiB pages even under THP `[always]`.
pub fn madvise_nohugepage(ptr: *mut u8, len: usize) -> io::Result<()> {
    madvise(ptr, len, libc::MADV_NOHUGEPAGE)
}

/// `madvise(MADV_COLLAPSE)`: synchronously collapse populated 2 MiB-aligned
/// subranges into THPs (Linux 6.1+). Used once on the shared Slot 0 image to
/// recover regions whose fault-time THP allocation fell back to 4 KiB pages.
pub fn madvise_collapse(ptr: *mut u8, len: usize) -> io::Result<()> {
    madvise(ptr, len, MADV_COLLAPSE)
}

/// `MADV_COLLAPSE` each 2 MiB region of a 2 MiB-aligned range separately,
/// retrying failed regions up to `attempts` times (each attempt may run direct
/// compaction, which often fails on fragmented hosts). Already-huge regions
/// return immediately. Returns `(huge_regions, total_regions)`.
pub fn collapse_2m_regions(ptr: *mut u8, len: usize, attempts: u32) -> (usize, usize) {
    let total = len / HUGE_2M;
    let mut ok = 0usize;
    for r in 0..total {
        // SAFETY: stays within `ptr..ptr+len`.
        let region = unsafe { ptr.add(r * HUGE_2M) };
        if (0..attempts.max(1)).any(|_| madvise_collapse(region, HUGE_2M).is_ok()) {
            ok += 1;
        }
    }
    (ok, total)
}

/// `madvise(MADV_POPULATE_WRITE)`: prefault the whole range writable in one
/// syscall (THP-sized faults on `MADV_HUGEPAGE` regions).
pub fn madvise_populate_write(ptr: *mut u8, len: usize) -> io::Result<()> {
    madvise(ptr, len, MADV_POPULATE_WRITE)
}

// ---------------------------------------------------------------------------
// 2 MiB-aligned mmap
// ---------------------------------------------------------------------------

/// `mmap` `len` bytes at a 2 MiB-aligned host virtual address.
///
/// Fast path: one plain `mmap`. Linux places anonymous mappings whose length
/// is a multiple of 2 MiB on a PMD boundary when THP is enabled, so this often
/// succeeds with a single syscall. Otherwise it reserves `len + 2 MiB` of
/// `PROT_NONE` address space, maps the real range `MAP_FIXED` at the aligned
/// address inside, and trims the head and tail.
///
/// `fd < 0` means anonymous (`MAP_ANONYMOUS` is added).
pub fn mmap_2m_aligned(
    len: usize,
    prot: libc::c_int,
    flags: libc::c_int,
    fd: RawFd,
    offset: libc::off_t,
) -> io::Result<*mut u8> {
    if len == 0 {
        return Err(io::Error::from_raw_os_error(libc::EINVAL));
    }
    let flags = if fd < 0 {
        flags | libc::MAP_ANONYMOUS
    } else {
        flags
    };
    // SAFETY: fresh mapping at a kernel-chosen address.
    let raw = unsafe { libc::mmap(ptr::null_mut(), len, prot, flags, fd, offset) };
    if raw == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }
    if (raw as usize) & (HUGE_2M - 1) == 0 {
        return Ok(raw.cast());
    }
    // SAFETY: unmapping the mapping created above.
    unsafe { libc::munmap(raw, len) };

    let reserve = len + HUGE_2M;
    // SAFETY: address-space reservation only (no backing, no access).
    let base = unsafe {
        libc::mmap(
            ptr::null_mut(),
            reserve,
            libc::PROT_NONE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
            -1,
            0,
        )
    };
    if base == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }
    let base_addr = base as usize;
    let aligned = (base_addr + HUGE_2M - 1) & !(HUGE_2M - 1);
    // SAFETY: `aligned..aligned+len` lies inside our own reservation.
    let placed = unsafe {
        libc::mmap(
            aligned as *mut libc::c_void,
            len,
            prot,
            flags | libc::MAP_FIXED,
            fd,
            offset,
        )
    };
    if placed == libc::MAP_FAILED {
        let err = io::Error::last_os_error();
        // SAFETY: releasing our own reservation.
        unsafe { libc::munmap(base, reserve) };
        return Err(err);
    }
    let head = aligned - base_addr;
    let tail = reserve - head - len;
    // SAFETY: trimming unused parts of our own reservation.
    unsafe {
        if head > 0 {
            libc::munmap(base, head);
        }
        if tail > 0 {
            libc::munmap((aligned + len) as *mut libc::c_void, tail);
        }
    }
    Ok(aligned as *mut u8)
}

// ---------------------------------------------------------------------------
// /proc/self/smaps inspection
// ---------------------------------------------------------------------------

/// Kernel accounting for one VMA from `/proc/self/smaps` (all sizes in KiB).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VmaSmaps {
    pub start: usize,
    pub end: usize,
    pub size_kib: u64,
    pub kernel_page_size_kib: u64,
    pub rss_kib: u64,
    pub pss_kib: u64,
    pub shared_clean_kib: u64,
    pub shared_dirty_kib: u64,
    pub private_clean_kib: u64,
    pub private_dirty_kib: u64,
    pub anonymous_kib: u64,
    /// Anonymous memory mapped by PMD-level THPs.
    pub anon_huge_pages_kib: u64,
    /// shmem/`memfd` page cache mapped by PMDs.
    pub shmem_pmd_mapped_kib: u64,
    /// File page cache mapped by PMDs.
    pub file_pmd_mapped_kib: u64,
    /// `THPeligible:` (kernel 5.0+).
    pub thp_eligible: Option<bool>,
    /// Raw `VmFlags:` (`hg` = `MADV_HUGEPAGE`, `nh` = `MADV_NOHUGEPAGE`).
    pub vm_flags: String,
}

impl VmaSmaps {
    #[inline]
    pub fn has_vm_flag(&self, flag: &str) -> bool {
        self.vm_flags.split_whitespace().any(|f| f == flag)
    }

    /// PMD-mapped KiB of any kind (anon THP + shmem + file).
    #[inline]
    pub fn pmd_mapped_kib(&self) -> u64 {
        self.anon_huge_pages_kib + self.shmem_pmd_mapped_kib + self.file_pmd_mapped_kib
    }

    #[inline]
    pub fn contains(&self, addr: usize) -> bool {
        addr >= self.start && addr < self.end
    }
}

/// Parse `/proc/<pid>/smaps` text into one record per VMA.
pub fn parse_smaps(text: &str) -> Vec<VmaSmaps> {
    let mut out: Vec<VmaSmaps> = Vec::new();
    for line in text.lines() {
        if let Some((start, end)) = parse_vma_header(line) {
            out.push(VmaSmaps {
                start,
                end,
                ..Default::default()
            });
            continue;
        }
        let Some(cur) = out.last_mut() else { continue };
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let val = || parse_kib(rest).unwrap_or(0);
        match key {
            "Size" => cur.size_kib = val(),
            "KernelPageSize" => cur.kernel_page_size_kib = val(),
            "Rss" => cur.rss_kib = val(),
            "Pss" => cur.pss_kib = val(),
            "Shared_Clean" => cur.shared_clean_kib = val(),
            "Shared_Dirty" => cur.shared_dirty_kib = val(),
            "Private_Clean" => cur.private_clean_kib = val(),
            "Private_Dirty" => cur.private_dirty_kib = val(),
            "Anonymous" => cur.anonymous_kib = val(),
            "AnonHugePages" => cur.anon_huge_pages_kib = val(),
            "ShmemPmdMapped" => cur.shmem_pmd_mapped_kib = val(),
            "FilePmdMapped" => cur.file_pmd_mapped_kib = val(),
            "THPeligible" => cur.thp_eligible = Some(rest.trim() == "1"),
            "VmFlags" => cur.vm_flags = rest.trim().to_string(),
            _ => {}
        }
    }
    out
}

fn parse_vma_header(line: &str) -> Option<(usize, usize)> {
    let range = line.split_whitespace().next()?;
    let (a, b) = range.split_once('-')?;
    if a.is_empty() || b.is_empty() || !a.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some((
        usize::from_str_radix(a, 16).ok()?,
        usize::from_str_radix(b, 16).ok()?,
    ))
}

/// Return the `/proc/self/smaps` record of the VMA containing `addr`.
///
/// Note: the kernel may merge a mapping with an adjacent compatible anonymous
/// VMA, in which case the record covers more than the mapping itself; compare
/// `start`/`end` with the mapping to detect that.
pub fn inspect_vma_smaps(addr: *const u8) -> io::Result<Option<VmaSmaps>> {
    let text = std::fs::read_to_string("/proc/self/smaps")?;
    let a = addr as usize;
    Ok(parse_smaps(&text).into_iter().find(|v| v.contains(a)))
}

/// Return every `/proc/self/smaps` VMA overlapping `[addr, addr + len)`.
pub fn inspect_range_smaps(addr: *const u8, len: usize) -> io::Result<Vec<VmaSmaps>> {
    let text = std::fs::read_to_string("/proc/self/smaps")?;
    let (lo, hi) = (addr as usize, addr as usize + len);
    Ok(parse_smaps(&text)
        .into_iter()
        .filter(|v| v.start < hi && v.end > lo)
        .collect())
}

// ---------------------------------------------------------------------------
// KVM binary statistics: installed stage-2 leaf counts per level
// ---------------------------------------------------------------------------

/// Number of stage-2 (TDP/NPT/EPT) leaf entries currently installed in one VM,
/// by level (KVM `pages_4k` / `pages_2m` / `pages_1g` VM statistics).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stage2PageStats {
    pub pages_4k: u64,
    pub pages_2m: u64,
    pub pages_1g: u64,
}

impl Stage2PageStats {
    /// Guest memory covered by installed stage-2 leaves, in KiB.
    #[inline]
    pub fn mapped_kib(&self) -> u64 {
        self.pages_4k * 4 + self.pages_2m * 2048 + self.pages_1g * 1024 * 1024
    }
}

#[repr(C)]
#[derive(Default)]
struct KvmStatsHeader {
    flags: u32,
    name_size: u32,
    num_desc: u32,
    id_offset: u32,
    desc_offset: u32,
    data_offset: u32,
}

/// Read `pages_4k` / `pages_2m` / `pages_1g` through `KVM_GET_STATS_FD` on a
/// VM file descriptor (Linux 5.14+; no debugfs or root needed).
///
/// Costs one ioctl, three `pread`s, and one `close`. Meant for tests and
/// benchmarks, not for the request path.
pub fn read_kvm_stage2_page_stats(vm_fd: RawFd) -> io::Result<Stage2PageStats> {
    // SAFETY: `KVM_GET_STATS_FD` takes no argument and returns a new fd.
    let stats_fd = unsafe { libc::ioctl(vm_fd, KVM_GET_STATS_FD as _, 0) };
    if stats_fd < 0 {
        return Err(io::Error::last_os_error());
    }
    struct CloseFd(RawFd);
    impl Drop for CloseFd {
        fn drop(&mut self) {
            // SAFETY: closing the fd returned by `KVM_GET_STATS_FD`.
            unsafe { libc::close(self.0) };
        }
    }
    let _guard = CloseFd(stats_fd);

    let pread_exact = |buf: &mut [u8], off: u64| -> io::Result<()> {
        // SAFETY: `buf` is valid for `buf.len()` bytes.
        let n = unsafe { libc::pread(stats_fd, buf.as_mut_ptr().cast(), buf.len(), off as libc::off_t) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        if n as usize != buf.len() {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
        }
        Ok(())
    };

    let mut header = KvmStatsHeader::default();
    // SAFETY: `KvmStatsHeader` is plain `repr(C)` u32 fields.
    let header_bytes = unsafe {
        std::slice::from_raw_parts_mut(
            (&raw mut header).cast::<u8>(),
            std::mem::size_of::<KvmStatsHeader>(),
        )
    };
    pread_exact(header_bytes, 0)?;
    let _ = (header.flags, header.id_offset);

    // `struct kvm_stats_desc { u32 flags; s16 exponent; u16 size; u32 offset;
    //  u32 bucket_size; char name[name_size]; }`
    const DESC_FIXED: usize = 16;
    let desc_len = DESC_FIXED + header.name_size as usize;
    let mut descs = vec![0u8; desc_len * header.num_desc as usize];
    pread_exact(&mut descs, u64::from(header.desc_offset))?;

    let mut wanted: [(&str, Option<u32>); 3] = [("pages_4k", None), ("pages_2m", None), ("pages_1g", None)];
    let mut max_end = 0u32;
    for d in descs.chunks_exact(desc_len) {
        let size = u16::from_le_bytes([d[6], d[7]]);
        let offset = u32::from_le_bytes([d[8], d[9], d[10], d[11]]);
        let name_raw = &d[DESC_FIXED..];
        let name_len = name_raw.iter().position(|&b| b == 0).unwrap_or(name_raw.len());
        let Ok(name) = std::str::from_utf8(&name_raw[..name_len]) else {
            continue;
        };
        for w in &mut wanted {
            if w.0 == name && size >= 1 {
                w.1 = Some(offset);
                max_end = max_end.max(offset + 8);
            }
        }
    }
    if wanted.iter().all(|w| w.1.is_none()) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "KVM stats expose no pages_{4k,2m,1g}",
        ));
    }
    let mut data = vec![0u8; max_end as usize];
    pread_exact(&mut data, u64::from(header.data_offset))?;
    let read_u64 = |off: Option<u32>| {
        off.map_or(0, |o| {
            let o = o as usize;
            u64::from_le_bytes(data[o..o + 8].try_into().unwrap())
        })
    };
    Ok(Stage2PageStats {
        pages_4k: read_u64(wanted[0].1),
        pages_2m: read_u64(wanted[1].1),
        pages_1g: read_u64(wanted[2].1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_smaps_records_and_brackets() {
        let text = "\
7f0000000000-7f0001800000 rw-p 00000000 00:00 0 
Size:              24576 kB
KernelPageSize:        4 kB
Rss:               24576 kB
Pss:               12288 kB
Shared_Clean:          0 kB
Shared_Dirty:      24576 kB
Private_Clean:         0 kB
Private_Dirty:         0 kB
Anonymous:         24576 kB
AnonHugePages:     24576 kB
ShmemPmdMapped:        0 kB
FilePmdMapped:         0 kB
THPeligible:           1
VmFlags: rd wr mr mw me ac hg
7f0001800000-7f0002800000 rw-p 00000000 00:01 1234 /memfd:offscript-snap (deleted)
Size:              16384 kB
Rss:                 120 kB
Private_Dirty:       116 kB
THPeligible:           0
VmFlags: rd wr mr mw me
";
        let v = parse_smaps(text);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].start, 0x7f00_0000_0000);
        assert_eq!(v[0].anon_huge_pages_kib, 24576);
        assert_eq!(v[0].pss_kib, 12288);
        assert!(v[0].has_vm_flag("hg"));
        assert_eq!(v[0].thp_eligible, Some(true));
        assert_eq!(v[1].private_dirty_kib, 116);
        assert_eq!(v[1].thp_eligible, Some(false));
        assert!(!v[1].has_vm_flag("hg"));
        assert_eq!(selected_bracket("always [madvise] never").as_deref(), Some("madvise"));
        assert_eq!(HugepageMode::parse("full"), Some(HugepageMode::FullCompute2M));
        assert_eq!(HugepageMode::default(), HugepageMode::SharedSlot0Only);
    }

    #[test]
    fn aligned_anonymous_and_memfd_mappings_are_2m_aligned_and_thp_backed() {
        let caps = HostHugepageCaps::get();
        eprintln!("host: {}", caps.summary());
        let len = 8 * HUGE_2M;
        let p = mmap_2m_aligned(len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE, -1, 0)
            .expect("aligned anon mmap");
        assert_eq!(p as usize % HUGE_2M, 0);
        madvise_hugepage(p, len).unwrap();
        madvise_populate_write(p, len).unwrap();
        let _ = madvise_collapse(p, len);
        let vma = inspect_vma_smaps(p).unwrap().expect("VMA present");
        eprintln!("anon 16 MiB MADV_HUGEPAGE: {vma:?}");
        assert!(vma.has_vm_flag("hg"));
        if caps.anon_thp_on_madvise() {
            assert!(vma.anon_huge_pages_kib > 0, "expected THP backing: {vma:?}");
        }
        unsafe { libc::munmap(p.cast(), len) };

        // memfd MAP_PRIVATE at a 2 MiB-aligned address (reserve + MAP_FIXED path).
        let fd = unsafe { libc::syscall(libc::SYS_memfd_create, c"hp-test".as_ptr(), libc::MFD_CLOEXEC) } as RawFd;
        assert!(fd >= 0);
        assert_eq!(unsafe { libc::ftruncate(fd, len as libc::off_t) }, 0);
        let q = mmap_2m_aligned(len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE, fd, 0)
            .expect("aligned memfd mmap");
        assert_eq!(q as usize % HUGE_2M, 0);
        unsafe { *q.add(5 * 4096) = 7 };
        let vma = inspect_vma_smaps(q).unwrap().expect("memfd VMA present");
        assert_eq!(vma.start, q as usize);
        assert_eq!(vma.size_kib, (len / 1024) as u64);
        assert_eq!(vma.anon_huge_pages_kib, 0);
        assert!(vma.private_dirty_kib <= 8, "one 4 KiB CoW write: {vma:?}");
        unsafe {
            libc::munmap(q.cast(), len);
            libc::close(fd);
        }
    }
}

/// Bitmap of the 4 KiB pages of `[ptr, ptr + len)` that hold a private
/// anonymous copy, i.e. that were written since the range was mapped
/// `MAP_PRIVATE` over a file/`memfd` (or since its last `MADV_DONTNEED`):
/// `/proc/self/pagemap` entries that are present without the file/shared
/// bit (61), or swapped out. The ring backend's substitute for a dirty log.
pub fn private_cow_page_bitmap(ptr: *const u8, len: usize) -> io::Result<Vec<u64>> {
    use std::os::unix::fs::FileExt;
    const PRESENT: u64 = 1 << 63;
    const SWAPPED: u64 = 1 << 62;
    const FILE_OR_SHARED: u64 = 1 << 61;
    let page = 4096usize;
    let pages = len / page;
    let mut bitmap = vec![0u64; pages.div_ceil(64)];
    let pagemap = std::fs::File::open("/proc/self/pagemap")?;
    let first = (ptr as usize / page) as u64;
    let mut buf = vec![0u8; 512 * 8];
    let mut idx = 0usize;
    while idx < pages {
        let n = (pages - idx).min(512);
        pagemap.read_exact_at(&mut buf[..n * 8], (first + idx as u64) * 8)?;
        for (i, raw) in buf[..n * 8].chunks_exact(8).enumerate() {
            let e = u64::from_le_bytes(raw.try_into().unwrap());
            if (e & PRESENT != 0 && e & FILE_OR_SHARED == 0) || e & SWAPPED != 0 {
                let p = idx + i;
                bitmap[p / 64] |= 1u64 << (p % 64);
            }
        }
        idx += n;
    }
    Ok(bitmap)
}

