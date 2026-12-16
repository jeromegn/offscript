//! High-density `VmShellPool`: cached `CpuId`, shared read-only Slot 1
//! `Arc<HostMapping>` bindings, parallel `std::thread::scope` VM creation, and
//! sub-50 µs zero-`KVM_CREATE_VM` Tenant Hot-Swap across live microVM shells.

use crate::snapshot::{
    MaterializedSlot1, MaterializedSnapshot, SLOT1_HOTSWAP_WINDOW, Slot1Target, SnapshotLayer,
    WarmVm, sha256_bytes,
};
use crate::{HostMapping, UnikernelImage};
use anyhow::{Context, Result, ensure};
use kvm_bindings::{CpuId, KVM_MAX_CPUID_ENTRIES};
use kvm_ioctls::Kvm;
use offscript_unikernel_abi::{HUGE_PAGE_SIZE, PAGE_SIZE, PT_SLOT1_COUNT, SLOT1_MAX_LEN};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Perf-gate reserved host cores that worker benchmarks stay off of.
const RESERVED_PERF_GATE_CORES: [usize; 4] = [2, 3, 18, 19];

/// Host-wide KVM handle + cached `KVM_GET_SUPPORTED_CPUID` table shared across
/// all microVMs in a pool (eliminating per-VM `KVM_GET_SUPPORTED_CPUID` ioctls).
pub struct SharedKvmContext {
    kvm: Arc<Kvm>,
    cpuid: Arc<CpuId>,
}

impl SharedKvmContext {
    pub fn new() -> Result<Self> {
        let kvm = Arc::new(Kvm::new().context("opening /dev/kvm")?);
        Self::from_kvm(kvm)
    }

    pub fn from_kvm(kvm: Arc<Kvm>) -> Result<Self> {
        let cpuid = Arc::new(
            kvm.get_supported_cpuid(KVM_MAX_CPUID_ENTRIES)
                .context("caching KVM_GET_SUPPORTED_CPUID")?,
        );
        Ok(Self { kvm, cpuid })
    }

    #[inline]
    pub fn kvm(&self) -> &Kvm {
        &self.kvm
    }

    #[inline]
    pub fn cpuid(&self) -> &CpuId {
        &self.cpuid
    }
}

/// Immutable per-tenant ES2025+ application bundle shared across any number of
/// live microVMs:
/// - 1 shared read-only sparse `MaterializedSlot1` `memfd` (for `<= 2 MiB` units,
///   enabling zero-`KVM_SET_USER_MEMORY_REGION` `MAP_FIXED` cross-tenant hot-swap)
///   or fallback `Arc<HostMapping>` (for `> 2 MiB` units),
/// - 1 shippable sparse `L1` delta layer (`SnapshotLayer`) on top of `L0`,
/// - 1 materialized `L0 + L1` CoW `memfd` template (`MaterializedSnapshot`) for O(1)
///   `MAP_PRIVATE` / `MAP_FIXED` hot-swap and `MADV_DONTNEED` idle reclaim.
pub struct TenantApp {
    pub name: String,
    pub unit_slot1_memfd: Option<Arc<MaterializedSlot1>>,
    pub unit_slot1_shared: Option<Arc<HostMapping>>,
    pub unit_len: usize,
    pub unit_sha256: [u8; 32],
    pub l1_layer: SnapshotLayer,
    pub l1_template: Arc<MaterializedSnapshot>,
}

impl TenantApp {
    pub fn from_cwasm_and_l1(
        name: impl Into<String>,
        cwasm_bytes: &[u8],
        l0_layer: &SnapshotLayer,
        l1_layer: SnapshotLayer,
    ) -> Result<Self> {
        ensure!(!cwasm_bytes.is_empty(), "TenantApp unit.cwasm is empty");
        let unit_sha256 = sha256_bytes(cwasm_bytes);
        ensure!(
            l1_layer.slot1_sha256 == unit_sha256,
            "TenantApp L1 layer slot1_sha256 does not match unit.cwasm"
        );
        let (unit_slot1_memfd, unit_slot1_shared) = if cwasm_bytes.len() <= SLOT1_HOTSWAP_WINDOW {
            (Some(Arc::new(MaterializedSlot1::from_bytes(cwasm_bytes)?)), None)
        } else {
            let slot1_len = cwasm_bytes
                .len()
                .max(PAGE_SIZE as usize)
                .next_multiple_of(
                    if cwasm_bytes.len() > (PT_SLOT1_COUNT as usize) * (HUGE_PAGE_SIZE as usize) {
                        HUGE_PAGE_SIZE as usize
                    } else {
                        PAGE_SIZE as usize
                    },
                );
            ensure!(
                (slot1_len as u64) <= SLOT1_MAX_LEN,
                "Slot 1 .cwasm ({slot1_len} B) exceeds 256 MiB"
            );
            let mut mapping = HostMapping::anonymous(slot1_len, false)?;
            mapping.as_mut_slice()[..cwasm_bytes.len()].copy_from_slice(cwasm_bytes);
            (None, Some(Arc::new(mapping)))
        };
        let l1_template = Arc::new(MaterializedSnapshot::from_layers(l0_layer, &[&l1_layer])?);
        Ok(Self {
            name: name.into(),
            unit_slot1_memfd,
            unit_slot1_shared,
            unit_len: cwasm_bytes.len(),
            unit_sha256,
            l1_layer,
            l1_template,
        })
    }

    #[inline]
    pub fn slot1_target(&self) -> Slot1Target<'_> {
        if let Some(ref memfd) = self.unit_slot1_memfd {
            Slot1Target::HotSwapWindow(memfd)
        } else {
            Slot1Target::Shared {
                mapping: Arc::clone(
                    self.unit_slot1_shared
                        .as_ref()
                        .expect("TenantApp missing Slot 1 backing"),
                ),
                cwasm_len: self.unit_len,
                sha256: self.unit_sha256,
            }
        }
    }
}

#[derive(Debug, Copy, Clone)]
pub struct HotSwapStats {
    pub swap_micros: u64,
    pub same_tenant: bool,
    pub scattered_pages: usize,
}

/// Parallel microVM shell spawner and sub-50 µs Tenant Hot-Swap coordinator.
pub struct VmShellPool;

impl VmShellPool {
    /// Spawn `total_vms` simultaneously live warm microVMs distributed round-robin
    /// across `tenants` (`tenant = tenants[vm_id % tenants.len()]`) using parallel
    /// worker threads pinned to available non-perf-gate cores.
    ///
    /// Every VM maps its tenant's materialized `L0 + L1` CoW `memfd` `MAP_PRIVATE`
    /// and binds the shared Slot 0 and tenant Slot 1 read-only (`0` Slot 0 hashing,
    /// `0` `KVM_GET_SUPPORTED_CPUID` ioctls, `0` per-VM Slot 1 copies).
    pub fn spawn_parallel(
        ctx: &SharedKvmContext,
        kernel: &UnikernelImage,
        tenants: &[Arc<TenantApp>],
        total_vms: usize,
        num_threads: usize,
    ) -> Result<(Vec<WarmVm>, Duration)> {
        ensure!(!tenants.is_empty(), "spawn_parallel requires at least one tenant");
        ensure!(total_vms > 0, "total_vms must be > 0");
        let workers = num_threads.clamp(1, total_vms);
        let cores = available_worker_cores(workers);

        let t0 = Instant::now();
        let shard_results: Vec<Result<Vec<(usize, WarmVm)>>> = std::thread::scope(|s| {
            let mut handles = Vec::with_capacity(workers);
            for w in 0..workers {
                let core_id = cores.get(w % cores.len().max(1)).copied();
                handles.push(s.spawn(move || -> Result<Vec<(usize, WarmVm)>> {
                    if let Some(c) = core_id {
                        pin_current_thread_to_core(c);
                    }
                    let count = (total_vms - w).div_ceil(workers);
                    let mut local = Vec::with_capacity(count);
                    let mut idx = w;
                    while idx < total_vms {
                        let tenant = &tenants[idx % tenants.len()];
                        let vm = WarmVm::restore_pooled(
                            ctx.kvm(),
                            ctx.cpuid(),
                            kernel,
                            &tenant.l1_template,
                            &[],
                            Some(tenant.slot1_target()),
                            [
                                (idx as u64).wrapping_add(1),
                                0x9e37_79b9_7f4a_7c15 ^ (idx as u64),
                                0xbf58_476d_1ce4_e5b9,
                                0x94d0_49bb_1331_11eb,
                            ],
                            (idx as u64) + 100,
                        )?;
                        local.push((idx, vm));
                        idx += workers;
                    }
                    Ok(local)
                }));
            }
            handles
                .into_iter()
                .map(|h| h.join().expect("spawn_parallel worker panicked"))
                .collect()
        });
        let elapsed = t0.elapsed();

        let mut indexed: Vec<Option<WarmVm>> = (0..total_vms).map(|_| None).collect();
        for res in shard_results {
            for (idx, vm) in res? {
                indexed[idx] = Some(vm);
            }
        }
        let vms: Vec<WarmVm> = indexed
            .into_iter()
            .map(|opt| opt.expect("missing spawned VM index"))
            .collect();
        Ok((vms, elapsed))
    }

    /// Spawn `total_vms` live microVMs all mapping the **single** host-wide `L0`
    /// `memfd` `MAP_PRIVATE` and scattering each tenant's sparse `L1` delta pages
    /// on top (maximizes cross-app physical CoW sharing even with thousands of
    /// distinct apps).
    pub fn spawn_parallel_layered_on_l0(
        ctx: &SharedKvmContext,
        kernel: &UnikernelImage,
        l0_template: &MaterializedSnapshot,
        tenants: &[Arc<TenantApp>],
        total_vms: usize,
        num_threads: usize,
    ) -> Result<(Vec<WarmVm>, Duration)> {
        ensure!(
            !tenants.is_empty(),
            "spawn_parallel_layered_on_l0 requires at least one tenant"
        );
        ensure!(total_vms > 0, "total_vms must be > 0");
        let workers = num_threads.clamp(1, total_vms);
        let cores = available_worker_cores(workers);

        let t0 = Instant::now();
        let shard_results: Vec<Result<Vec<(usize, WarmVm)>>> = std::thread::scope(|s| {
            let mut handles = Vec::with_capacity(workers);
            for w in 0..workers {
                let core_id = cores.get(w % cores.len().max(1)).copied();
                handles.push(s.spawn(move || -> Result<Vec<(usize, WarmVm)>> {
                    if let Some(c) = core_id {
                        pin_current_thread_to_core(c);
                    }
                    let count = (total_vms - w).div_ceil(workers);
                    let mut local = Vec::with_capacity(count);
                    let mut idx = w;
                    while idx < total_vms {
                        let tenant = &tenants[idx % tenants.len()];
                        let vm = WarmVm::restore_pooled(
                            ctx.kvm(),
                            ctx.cpuid(),
                            kernel,
                            l0_template,
                            &[&tenant.l1_layer],
                            Some(tenant.slot1_target()),
                            [
                                (idx as u64).wrapping_add(1),
                                0x9e37_79b9_7f4a_7c15 ^ (idx as u64),
                                0xbf58_476d_1ce4_e5b9,
                                0x94d0_49bb_1331_11eb,
                            ],
                            (idx as u64) + 100,
                        )?;
                        local.push((idx, vm));
                        idx += workers;
                    }
                    Ok(local)
                }));
            }
            handles
                .into_iter()
                .map(|h| h.join().expect("spawn_parallel_layered_on_l0 worker panicked"))
                .collect()
        });
        let elapsed = t0.elapsed();

        let mut indexed: Vec<Option<WarmVm>> = (0..total_vms).map(|_| None).collect();
        for res in shard_results {
            for (idx, vm) in res? {
                indexed[idx] = Some(vm);
            }
        }
        let vms: Vec<WarmVm> = indexed
            .into_iter()
            .map(|opt| opt.expect("missing spawned VM index"))
            .collect();
        Ok((vms, elapsed))
    }

    /// Sub-50 µs Tenant Hot-Swap on an existing live `WarmVm` shell using
    /// `MAP_PRIVATE | MAP_FIXED` onto `tenant.l1_template` (or delta reset when
    /// `vm` already hosts `tenant`). Zero `KVM_CREATE_VM` / `KVM_CREATE_VCPU`.
    pub fn hot_swap(
        vm: &mut WarmVm,
        tenant: &TenantApp,
        new_rng_seed: [u64; 4],
    ) -> Result<HotSwapStats> {
        let target = tenant.slot1_target();
        let t0 = Instant::now();
        let same_tenant = vm.hot_swap_fixed(&target, &tenant.l1_template, new_rng_seed)?;
        let swap_micros = t0.elapsed().as_micros() as u64;
        Ok(HotSwapStats {
            swap_micros,
            same_tenant,
            scattered_pages: 0,
        })
    }

    /// Layered Tenant Hot-Swap sharing a single host-wide `L0` `memfd` across
    /// distinct apps (`MAP_FIXED` to `l0_template` + scatter `tenant.l1_layer.pages`).
    pub fn hot_swap_layered(
        vm: &mut WarmVm,
        l0_template: &MaterializedSnapshot,
        tenant: &TenantApp,
        new_rng_seed: [u64; 4],
    ) -> Result<HotSwapStats> {
        let target = tenant.slot1_target();
        let same_tenant = vm.slot1_sha256() == tenant.unit_sha256;
        let t0 = Instant::now();
        let scattered_pages =
            vm.hot_swap_layered_on_l0(l0_template, &tenant.l1_layer, &target, new_rng_seed)?;
        let swap_micros = t0.elapsed().as_micros() as u64;
        Ok(HotSwapStats {
            swap_micros,
            same_tenant,
            scattered_pages,
        })
    }
}

/// Return up to `max_workers` CPU core IDs permitted by the current process's
/// `sched_getaffinity` mask, strictly excluding perf-gate cores `2, 3, 18, 19`.
pub fn available_worker_cores(max_workers: usize) -> Vec<usize> {
    let mut cores = Vec::new();
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        if libc::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mut set) == 0 {
            let max_cpus = std::mem::size_of::<libc::cpu_set_t>() * 8;
            for cpu in 0..max_cpus.min(1024) {
                if libc::CPU_ISSET(cpu, &set) && !RESERVED_PERF_GATE_CORES.contains(&cpu) {
                    cores.push(cpu);
                    if cores.len() >= max_workers {
                        break;
                    }
                }
            }
        }
    }
    if cores.is_empty() {
        cores.extend([0, 1, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13].into_iter().take(max_workers));
    }
    cores
}

pub fn pin_current_thread_to_core(core_id: usize) {
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        libc::CPU_ZERO(&mut set);
        libc::CPU_SET(core_id, &mut set);
        libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set);
    }
}

#[derive(Debug, Copy, Clone, Default)]
pub struct SmapsRollup {
    pub rss_kib: usize,
    pub pss_kib: usize,
    pub shared_clean_kib: usize,
    pub private_clean_kib: usize,
    pub private_dirty_kib: usize,
}

pub fn read_smaps_rollup() -> Option<SmapsRollup> {
    parse_smaps_rollup(&std::fs::read_to_string("/proc/self/smaps_rollup").ok()?)
}

pub fn read_smaps_rollup_for_pid(pid: i32) -> Option<SmapsRollup> {
    parse_smaps_rollup(&std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).ok()?)
}

fn parse_smaps_rollup(text: &str) -> Option<SmapsRollup> {
    let mut out = SmapsRollup::default();
    for line in text.lines() {
        let parse_val = |rest: &str| rest.split_whitespace().next()?.parse::<usize>().ok();
        if let Some(rest) = line.strip_prefix("Rss:") {
            out.rss_kib = parse_val(rest)?;
        } else if let Some(rest) = line.strip_prefix("Pss:") {
            out.pss_kib = parse_val(rest)?;
        } else if let Some(rest) = line.strip_prefix("Shared_Clean:") {
            out.shared_clean_kib = parse_val(rest)?;
        } else if let Some(rest) = line.strip_prefix("Private_Clean:") {
            out.private_clean_kib = parse_val(rest)?;
        } else if let Some(rest) = line.strip_prefix("Private_Dirty:") {
            out.private_dirty_kib = parse_val(rest)?;
        }
    }
    Some(out)
}

pub fn read_open_fd_count() -> Option<usize> {
    Some(std::fs::read_dir("/proc/self/fd").ok()?.count())
}

pub fn read_open_fd_count_for_pid(pid: i32) -> Option<usize> {
    Some(std::fs::read_dir(format!("/proc/{pid}/fd")).ok()?.count())
}

pub fn read_rlimit_nofile() -> usize {
    let mut rlim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut rlim) } == 0 {
        rlim.rlim_cur as usize
    } else {
        1024
    }
}

pub fn read_max_map_count() -> Option<usize> {
    std::fs::read_to_string("/proc/sys/vm/max_map_count")
        .ok()?
        .trim()
        .parse()
        .ok()
}
