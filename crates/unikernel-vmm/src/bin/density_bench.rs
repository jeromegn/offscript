//! 5,000-Simultaneously-Live-VM Density, CoW Footprint, Reclaim & Multi-Core
//! Throughput Benchmark for `offscript-unikernel` (`VmShellPool`).
//!
//! Uses per-core sharded OS worker processes (`fork()`ed after single-threaded
//! `Slot 0` + `L0`/`L1` `memfd` setup) so all 5,000 live VMs share the exact
//! same physical `Slot 0` and `L0`/`L1` `memfd` pages across processes while
//! eliminating Linux kernel `mm->mmu_notifier_subscriptions` / `mm->mmap_lock`
//! O(N²) contention (each process owns `~250` `VmFd`s instead of `5,000` in one `mm`).
//!
//! Usage (via `./scripts/agent-cargo.sh`):
//! ```bash
//! OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 OFFSCRIPT_AGENT_BUILD_MEMORY_MAX=8G \
//!   OFFSCRIPT_AGENT_TEST_MEMORY_MAX=16G \
//!   ./scripts/agent-cargo.sh run --manifest-path crates/unikernel-vmm/Cargo.toml \
//!   --bin density_bench -- [vm_count] [num_workers] [turns_per_vm]
//! ```
//! Defaults: `vm_count = 5000`, `num_workers = 20` (`250` VMs/process), `turns_per_vm = 4` (`20,000` reqs).
//! Set `OFFSCRIPT_DENSITY_SMAPS_VMA=1` to print per-VMA `/proc/<pid>/smaps` deltas per phase.

use anyhow::{Context, Result, bail, ensure};
use offscript_unikernel_abi::{CALL_OFFSCRIPT_RUN, PAGE_SIZE};
use offscript_unikernel_vmm::pool::{
    SharedKvmContext, SmapsRollup, TenantApp, VmShellPool, available_worker_cores,
    pin_current_thread_to_core, read_max_map_count, read_open_fd_count_for_pid, read_rlimit_nofile,
    read_smaps_rollup_for_pid,
};
use offscript_unikernel_vmm::snapshot::{MaterializedSnapshot, SnapshotLayer, WarmVm, sha256_bytes};
use offscript_unikernel_vmm::{RunRequest, UnikernelImage, precompile_for_unikernel};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

struct TenantSpec {
    name: &'static str,
    js_source: &'static str,
    sample_payload: &'static [u8],
    expected_fn: fn(usize) -> String,
}

const TENANT_SPECS: [TenantSpec; 4] = [
    TenantSpec {
        name: "tenant_router",
        js_source: r#"
const routes = new Map([["/api/v1/users", 200], ["/api/v1/orders", 201], ["/health", 204]]);
let hits = 0;
__es.module_host = (op, req) => {
    hits += 1;
    const code = routes.get(req) || 404;
    return "router:" + code + ":" + hits;
};
"#,
        sample_payload: b"/api/v1/orders",
        expected_fn: |turn| format!("router:201:{turn}"),
    },
    TenantSpec {
        name: "tenant_pricing",
        js_source: r#"
const tiers = new Map([["pro", 49], ["ent", 199], ["free", 0]]);
let seq = 0;
__es.module_host = (op, req) => {
    seq += 1;
    const base = tiers.get(req) || 10;
    const total = Math.round(base * 1.15) + seq;
    return "price:" + req + ":" + total;
};
"#,
        sample_payload: b"pro",
        expected_fn: |turn| format!("price:pro:{}", 56 + turn),
    },
    TenantSpec {
        name: "tenant_ledger",
        js_source: r#"
const weights = [3, 5, 7, 11];
let count = 0;
__es.module_host = (op, req) => {
    count += 1;
    let sum = 0;
    for (let i = 0; i < weights.length; i++) sum += weights[i] * count;
    return "ledger:" + req + ":" + sum;
};
"#,
        sample_payload: b"acct42",
        expected_fn: |turn| format!("ledger:acct42:{}", 26 * turn),
    },
    TenantSpec {
        name: "tenant_allowlist",
        js_source: r#"
const allow = new Set(["alpha", "beta", "gamma"]);
let checks = 0;
__es.module_host = (op, req) => {
    checks += 1;
    const ok = allow.has(req) ? "ok" : "deny";
    return "allow:" + ok + ":" + checks;
};
"#,
        sample_payload: b"gamma",
        expected_fn: |turn| format!("allow:ok:{turn}"),
    },
];

fn compile_split_unit(cli: &Path, cache_dir: &Path, name: &str, js_source: &str) -> Result<Vec<u8>> {
    let src_path = cache_dir.join(format!("{name}.js"));
    let out_path = cache_dir.join(format!("{name}.wasm"));
    std::fs::write(&src_path, js_source).with_context(|| format!("writing {src_path:?}"))?;
    let out = std::process::Command::new(cli)
        .env("XDG_CACHE_HOME", cache_dir)
        .args(["compile", "--link", "runtime"])
        .arg(&src_path)
        .arg("-o")
        .arg(&out_path)
        .output()
        .context("running offscript compile --link runtime")?;
    ensure!(
        out.status.success(),
        "offscript compile --link runtime ({name}) failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let wasm = std::fs::read(&out_path).context("reading unit .wasm")?;
    precompile_for_unikernel(&wasm, 2 << 20).context("precompiling unit .cwasm")
}

fn percentile(sorted: &[u64], num: usize, den: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = ((sorted.len() - 1) * num) / den;
    sorted[idx]
}

fn vma_smaps_enabled() -> bool {
    std::env::var("OFFSCRIPT_DENSITY_SMAPS_VMA")
        .map(|v| !v.is_empty() && v != "0")
        .unwrap_or(false)
}

fn prefault_clean_view_pages(tpl: &MaterializedSnapshot, pages: &[(u32, [u8; 4096])]) {
    let slice = tpl.clean_slice();
    let page = PAGE_SIZE as usize;
    let mut acc = 0u8;
    for &(page_idx, _) in pages {
        if let Some(&b) = slice.get((page_idx as usize) * page) {
            acc ^= std::hint::black_box(b);
        }
    }
    std::hint::black_box(acc);
}

#[derive(Debug, Default, Clone)]
struct VmaGroupStats {
    vma_count: usize,
    rss_kib: i64,
    pss_kib: i64,
    priv_dirty_kib: i64,
    shared_dirty_kib: i64,
    shared_clean_kib: i64,
    priv_clean_kib: i64,
    anon_kib: i64,
    anon_huge_kib: i64,
    shmem_pmd_kib: i64,
}

type VmaSnapshot = BTreeMap<(String, String, usize), VmaGroupStats>;

fn read_vma_snapshot(pids: &[i32]) -> Result<VmaSnapshot> {
    let mut out: VmaSnapshot = BTreeMap::new();
    for &pid in pids {
        let text = std::fs::read_to_string(format!("/proc/{pid}/smaps"))
            .with_context(|| format!("reading /proc/{pid}/smaps"))?;
        let mut cur_key: Option<(String, String, usize)> = None;
        let mut cur = VmaGroupStats::default();
        let flush = |out: &mut VmaSnapshot, key: Option<(String, String, usize)>, st: VmaGroupStats| {
            if let Some(k) = key {
                let e = out.entry(k).or_default();
                e.vma_count += 1;
                e.rss_kib += st.rss_kib;
                e.pss_kib += st.pss_kib;
                e.priv_dirty_kib += st.priv_dirty_kib;
                e.shared_dirty_kib += st.shared_dirty_kib;
                e.shared_clean_kib += st.shared_clean_kib;
                e.priv_clean_kib += st.priv_clean_kib;
                e.anon_kib += st.anon_kib;
                e.anon_huge_kib += st.anon_huge_kib;
                e.shmem_pmd_kib += st.shmem_pmd_kib;
            }
        };
        for line in text.lines() {
            if let Some((range_and_perms, _)) = line.split_once(' ')
                && range_and_perms.contains('-')
                && !line.starts_with(char::is_whitespace)
                && !line.contains(": ")
            {
                flush(&mut out, cur_key.take(), std::mem::take(&mut cur));
                let mut parts = line.split_whitespace();
                let range = parts.next().unwrap_or("");
                let perms = parts.next().unwrap_or("").to_string();
                let _off = parts.next();
                let _dev = parts.next();
                let _ino = parts.next();
                let name = parts.collect::<Vec<_>>().join(" ");
                let name = if name.is_empty() { "[anon]".to_string() } else { name };
                let size_kib = range
                    .split_once('-')
                    .and_then(|(s, e)| {
                        let start = u64::from_str_radix(s, 16).ok()?;
                        let end = u64::from_str_radix(e, 16).ok()?;
                        Some(((end - start) / 1024) as usize)
                    })
                    .unwrap_or(0);
                cur_key = Some((name, perms, size_kib));
                continue;
            }
            let parse_val = |rest: &str| {
                rest.split_whitespace()
                    .next()
                    .and_then(|v| v.parse::<i64>().ok())
                    .unwrap_or(0)
            };
            if let Some(rest) = line.strip_prefix("Rss:") {
                cur.rss_kib = parse_val(rest);
            } else if let Some(rest) = line.strip_prefix("Pss:") {
                cur.pss_kib = parse_val(rest);
            } else if let Some(rest) = line.strip_prefix("Private_Dirty:") {
                cur.priv_dirty_kib = parse_val(rest);
            } else if let Some(rest) = line.strip_prefix("Shared_Dirty:") {
                cur.shared_dirty_kib = parse_val(rest);
            } else if let Some(rest) = line.strip_prefix("Shared_Clean:") {
                cur.shared_clean_kib = parse_val(rest);
            } else if let Some(rest) = line.strip_prefix("Private_Clean:") {
                cur.priv_clean_kib = parse_val(rest);
            } else if let Some(rest) = line.strip_prefix("Anonymous:") {
                cur.anon_kib = parse_val(rest);
            } else if let Some(rest) = line.strip_prefix("AnonHugePages:") {
                cur.anon_huge_kib = parse_val(rest);
            } else if let Some(rest) = line.strip_prefix("ShmemPmdMapped:") {
                cur.shmem_pmd_kib = parse_val(rest);
            }
        }
        flush(&mut out, cur_key.take(), cur);
    }
    Ok(out)
}

fn print_vma_diff(label: &str, base: &VmaSnapshot, cur: &VmaSnapshot) {
    println!("  [smaps VMA diff: {label}]");
    let mut keys: Vec<_> = base.keys().chain(cur.keys()).cloned().collect();
    keys.sort();
    keys.dedup();
    let mut rows = Vec::new();
    for k in keys {
        let b = base.get(&k).cloned().unwrap_or_default();
        let c = cur.get(&k).cloned().unwrap_or_default();
        let d_rss = c.rss_kib - b.rss_kib;
        let d_pss = c.pss_kib - b.pss_kib;
        let d_pd = c.priv_dirty_kib - b.priv_dirty_kib;
        let d_sd = c.shared_dirty_kib - b.shared_dirty_kib;
        let d_sc = c.shared_clean_kib - b.shared_clean_kib;
        let d_pc = c.priv_clean_kib - b.priv_clean_kib;
        let d_an = c.anon_kib - b.anon_kib;
        let d_ah = c.anon_huge_kib - b.anon_huge_kib;
        let d_sp = c.shmem_pmd_kib - b.shmem_pmd_kib;
        if d_rss != 0 || d_pss != 0 || d_pd != 0 || d_sd != 0 || d_an != 0 {
            rows.push((d_pd.abs(), d_pss.abs(), k, b.vma_count, c.vma_count, d_rss, d_pss, d_pd, d_sd, d_sc, d_pc, d_an, d_ah, d_sp));
        }
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    for (_, _, (name, perms, sz), bc, cc, d_rss, d_pss, d_pd, d_sd, d_sc, d_pc, d_an, d_ah, d_sp) in rows {
        println!(
            "    {perms} sz={sz:>7}K vmas={bc:>4}->{cc:<4} dRSS={d_rss:>7}K dPSS={d_pss:>7}K dPrivD={d_pd:>7}K dShrD={d_sd:>7}K dShrC={d_sc:>7}K dPrivC={d_pc:>6}K dAnon={d_an:>7}K dTHP={d_ah:>6}K dShm2M={d_sp:>6}K  {name}"
        );
    }
}

fn sum_smaps(pids: &[i32]) -> Result<SmapsRollup> {
    let mut tot = SmapsRollup::default();
    for &pid in pids {
        let s = read_smaps_rollup_for_pid(pid)
            .with_context(|| format!("reading /proc/{pid}/smaps_rollup"))?;
        tot.rss_kib += s.rss_kib;
        tot.pss_kib += s.pss_kib;
        tot.shared_clean_kib += s.shared_clean_kib;
        tot.private_clean_kib += s.private_clean_kib;
        tot.private_dirty_kib += s.private_dirty_kib;
    }
    Ok(tot)
}

fn sum_fds(pids: &[i32]) -> usize {
    pids.iter()
        .filter_map(|&pid| read_open_fd_count_for_pid(pid))
        .sum()
}

fn print_smaps_delta(label: &str, base: SmapsRollup, cur: SmapsRollup, vm_count: usize) {
    let d_rss = cur.rss_kib.saturating_sub(base.rss_kib);
    let d_pss = cur.pss_kib.saturating_sub(base.pss_kib);
    let d_priv_dirty = cur.private_dirty_kib.saturating_sub(base.private_dirty_kib);
    println!(
        "  {label:<26} delta: RSS={:>7.1} MiB, PSS={:>7.1} MiB (PrivDirty={:>7.1} MiB) | per-VM: RSS={:>6.1} KiB, PSS={:>6.1} KiB, PrivDirty={:>6.1} KiB",
        d_rss as f64 / 1024.0,
        d_pss as f64 / 1024.0,
        d_priv_dirty as f64 / 1024.0,
        d_rss as f64 / vm_count as f64,
        d_pss as f64 / vm_count as f64,
        d_priv_dirty as f64 / vm_count as f64,
    );
}

fn make_pipe() -> Result<(RawFd, RawFd)> {
    let mut fds = [0i32; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        bail!("pipe2 failed: {}", std::io::Error::last_os_error());
    }
    Ok((fds[0], fds[1]))
}

fn write_u64(f: &mut std::fs::File, v: u64) -> Result<()> {
    f.write_all(&v.to_le_bytes())?;
    Ok(())
}

fn read_u64(f: &mut std::fs::File) -> Result<u64> {
    let mut buf = [0u8; 8];
    f.read_exact(&mut buf)?;
    Ok(u64::from_le_bytes(buf))
}

fn write_u64_slice(f: &mut std::fs::File, xs: &[u64]) -> Result<()> {
    write_u64(f, xs.len() as u64)?;
    let bytes =
        unsafe { std::slice::from_raw_parts(xs.as_ptr().cast::<u8>(), std::mem::size_of_val(xs)) };
    f.write_all(bytes)?;
    Ok(())
}

fn read_u64_vec(f: &mut std::fs::File) -> Result<Vec<u64>> {
    let n = read_u64(f)? as usize;
    let mut out = vec![0u64; n];
    let bytes = unsafe {
        std::slice::from_raw_parts_mut(out.as_mut_ptr().cast::<u8>(), n * std::mem::size_of::<u64>())
    };
    f.read_exact(bytes)?;
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn run_worker_child(
    worker_id: usize,
    core_id: usize,
    vm_ids: Vec<usize>,
    turns_per_vm: usize,
    kernel: &UnikernelImage,
    l0_template: &MaterializedSnapshot,
    tenants: &[Arc<TenantApp>],
    mut cmd_rx: std::fs::File,
    mut rsp_tx: std::fs::File,
) -> Result<()> {
    pin_current_thread_to_core(core_id);
    let ctx = SharedKvmContext::new()?;

    // Signal ready for baseline smaps measurement.
    write_u64(&mut rsp_tx, 1)?;

    // Barrier 1 -> Phase A: spawn this worker's shard of live WarmVms.
    ensure!(read_u64(&mut cmd_rx)? == 1, "expected Phase A go");
    let mut vms: Vec<(usize, WarmVm)> = Vec::with_capacity(vm_ids.len());
    for &vm_id in &vm_ids {
        let tenant = &tenants[vm_id % tenants.len()];
        let vm = WarmVm::restore_pooled(
            ctx.kvm(),
            ctx.cpuid(),
            kernel,
            &tenant.l1_template,
            &[],
            Some(tenant.slot1_target()),
            [
                (vm_id as u64).wrapping_add(1),
                0x9e37_79b9_7f4a_7c15 ^ (vm_id as u64),
                0xbf58_476d_1ce4_e5b9,
                0x94d0_49bb_1331_11eb,
            ],
            (vm_id as u64) + 100,
        )?;
        vms.push((vm_id, vm));
    }
    write_u64(&mut rsp_tx, vms.len() as u64)?;

    // Barrier 2 -> Phase B: execute `turns_per_vm` live JS requests on every VM.
    ensure!(read_u64(&mut cmd_rx)? == 2, "expected Phase B go");
    let mut all_lats = Vec::with_capacity(vms.len() * turns_per_vm);
    let mut warm_lats = Vec::with_capacity(vms.len() * turns_per_vm.saturating_sub(1));
    let mut warm_wall_us = 0u64;
    for turn in 1..=turns_per_vm {
        let t_turn = Instant::now();
        for (vm_id, vm) in &mut vms {
            let spec = &TENANT_SPECS[*vm_id % TENANT_SPECS.len()];
            let rep = vm.serve_request(spec.sample_payload)?;
            let expected = (spec.expected_fn)(turn);
            ensure!(
                rep.response == expected,
                "worker {worker_id} vm {vm_id} ({}) turn {turn}: expected {expected:?}, got {:?}",
                spec.name,
                rep.response
            );
            ensure!(rep.exits == 1, "expected 1 VMEXIT, got {}", rep.exits);
            all_lats.push(rep.kvm_run_micros);
            if turn >= 2 {
                warm_lats.push(rep.kvm_run_micros);
            }
        }
        if turn >= 2 {
            warm_wall_us += t_turn.elapsed().as_micros() as u64;
        }
    }
    write_u64(&mut rsp_tx, warm_wall_us)?;
    write_u64_slice(&mut rsp_tx, &all_lats)?;
    write_u64_slice(&mut rsp_tx, &warm_lats)?;

    // Barrier 3 -> Phase C: reclaim private CoW pages across all VMs.
    ensure!(read_u64(&mut cmd_rx)? == 3, "expected Phase C go");
    for (vm_id, vm) in &mut vms {
        let tenant = &tenants[*vm_id % tenants.len()];
        vm.reset_and_reclaim_idle(
            &tenant.l1_template,
            [0xdead_0000 + *vm_id as u64, 0xbeef, 0xcafe, 0xbabe],
        )?;
    }
    write_u64(&mut rsp_tx, 3)?;

    // Barrier 4 -> Post-reclaim sanity + Phase D hot-swap (worker 0 only).
    ensure!(read_u64(&mut cmd_rx)? == 4, "expected Phase D go");
    if worker_id == 0 {
        // Sanity check 1 VM per tenant wakes cleanly at turn=1 after reclaim.
        let mut checked = [false; 4];
        for (vm_id, vm) in &mut vms {
            let tidx = *vm_id % TENANT_SPECS.len();
            if !checked[tidx] {
                let spec = &TENANT_SPECS[tidx];
                let rep = vm.serve_request(spec.sample_payload)?;
                let expected = (spec.expected_fn)(1);
                ensure!(
                    rep.response == expected,
                    "post-reclaim vm {vm_id} expected {expected:?}, got {:?}",
                    rep.response
                );
                checked[tidx] = true;
            }
        }
        if vms.len() >= TENANT_SPECS.len() {
            ensure!(
                checked.iter().all(|&c| c),
                "worker 0 post-reclaim sanity check missed tenants: {checked:?}"
            );
        }

        // Cross-tenant hot-swap benchmark on live shell `vms[0]` while all 5,000 VMs remain live.
        let (_, hot_vm) = &mut vms[0];
        let swap_iters = 200usize;
        let mut swap_only_us = Vec::with_capacity(swap_iters);
        let mut swap_plus_req_us = Vec::with_capacity(swap_iters);
        for iter in 0..(swap_iters + 16) {
            let tidx = (iter + 1) % tenants.len();
            let tenant = &tenants[tidx];
            let spec = &TENANT_SPECS[tidx];
            let seed = [0xaa00 + iter as u64, 0xbb00, 0xcc00, 0xdd00];
            let t_all = Instant::now();
            let stats = VmShellPool::hot_swap(hot_vm, tenant, seed)?;
            let rep = hot_vm.serve_request(spec.sample_payload)?;
            let total_us = t_all.elapsed().as_micros() as u64;
            ensure!(
                rep.response == (spec.expected_fn)(1),
                "hot-swap iter {iter} ({}) expected {}, got {}",
                spec.name,
                (spec.expected_fn)(1),
                rep.response
            );
            if iter >= 16 {
                swap_only_us.push(stats.swap_micros);
                swap_plus_req_us.push(total_us);
            }
        }

        let layered_iters = 40usize;
        let mut layered_swap_us = Vec::with_capacity(layered_iters);
        let mut layered_total_us = Vec::with_capacity(layered_iters);
        let mut scattered_sample = 0u64;
        for iter in 0..(layered_iters + 4) {
            let tidx = (iter + 2) % tenants.len();
            let tenant = &tenants[tidx];
            let spec = &TENANT_SPECS[tidx];
            let seed = [0xee00 + iter as u64, 0xff00, 0x1100, 0x2200];
            let t_all = Instant::now();
            let stats = VmShellPool::hot_swap_layered(hot_vm, l0_template, tenant, seed)?;
            let rep = hot_vm.serve_request(spec.sample_payload)?;
            let total_us = t_all.elapsed().as_micros() as u64;
            ensure!(
                rep.response == (spec.expected_fn)(1),
                "layered hot-swap iter {iter} ({}) expected {}, got {}",
                spec.name,
                (spec.expected_fn)(1),
                rep.response
            );
            scattered_sample = stats.scattered_pages as u64;
            if iter >= 4 {
                layered_swap_us.push(stats.swap_micros);
                layered_total_us.push(total_us);
            }
        }

        write_u64(&mut rsp_tx, scattered_sample)?;
        write_u64_slice(&mut rsp_tx, &swap_only_us)?;
        write_u64_slice(&mut rsp_tx, &swap_plus_req_us)?;
        write_u64_slice(&mut rsp_tx, &layered_swap_us)?;
        write_u64_slice(&mut rsp_tx, &layered_total_us)?;
    } else {
        write_u64(&mut rsp_tx, 4)?;
    }

    // Barrier 5 -> Teardown.
    ensure!(read_u64(&mut cmd_rx)? == 5, "expected teardown go");
    drop(vms);
    write_u64(&mut rsp_tx, 5)?;
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let vm_count: usize = args
        .get(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(5000);
    let requested_workers: usize = args
        .get(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(20);
    let turns_per_vm: usize = args
        .get(3)
        .and_then(|s| s.parse().ok())
        .unwrap_or(4);

    let nofile = read_rlimit_nofile();
    let max_map_count = read_max_map_count().unwrap_or(0);
    let worker_cores = available_worker_cores(requested_workers);
    let num_workers = worker_cores.len().clamp(1, vm_count);
    let vms_per_worker = vm_count.div_ceil(num_workers);
    let needed_fds = vms_per_worker * 2 + 128;
    ensure!(
        nofile >= needed_fds,
        "RLIMIT_NOFILE ({nofile}) is below needed {needed_fds} FDs/worker"
    );

    println!("=== Offscript Unikernel 5,000-Live-VM Density & Hot-Swap Benchmark ===");
    println!(
        "Host limits: RLIMIT_NOFILE={nofile}, vm.max_map_count={max_map_count}, worker_processes={num_workers} (~{vms_per_worker} VMs/proc on cores {worker_cores:?})"
    );
    println!(
        "Config: vm_count={vm_count}, tenants={}, turns_per_vm={turns_per_vm} (total_reqs={})",
        TENANT_SPECS.len(),
        vm_count * turns_per_vm
    );

    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest
        .parent()
        .and_then(|p| p.parent())
        .context("resolving repo root")?;
    let cli = root.join("target/test262/offscript");
    let elf_path = root.join("target/x86_64-unknown-none/test262/offscript-unikernel");
    ensure!(cli.exists(), "missing offscript CLI at {cli:?}");
    ensure!(elf_path.exists(), "missing unikernel ELF at {elf_path:?}");

    let pid = std::process::id();
    let cache_dir = std::env::temp_dir().join(format!("offscript_density_bench_{pid}"));
    let _ = std::fs::remove_dir_all(&cache_dir);
    std::fs::create_dir_all(&cache_dir)?;

    struct CleanupDir(PathBuf);
    impl Drop for CleanupDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = CleanupDir(cache_dir.clone());

    let t_setup = Instant::now();
    let elf_bytes = std::fs::read(&elf_path).context("reading unikernel ELF")?;
    let _ = compile_split_unit(&cli, &cache_dir, "seed", "console.log('seed');\n")?;
    let runtimes_dir = cache_dir.join("offscript/runtimes");
    let runtime_wasm_path = std::fs::read_dir(&runtimes_dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            name.starts_with("runtime-v24-script-")
                && name.ends_with(".wasm")
                && !name.ends_with("-tier0-entry.wasm")
        })
        .context("finding runtime-v24-script-*.wasm")?;
    let runtime_wasm = std::fs::read(&runtime_wasm_path)?;
    let regex_wasm = std::fs::read(root.join("src/regex_engine.wasm"))?;

    let runtime_cwasm = precompile_for_unikernel(&runtime_wasm, 2 << 20)?;
    let regex_cwasm = precompile_for_unikernel(&regex_wasm, 2 << 20)?;
    let kernel = UnikernelImage::load_elf_with_slot0_blobs(
        &elf_bytes,
        Some(&runtime_cwasm),
        [Some(&regex_cwasm), None, None],
    )?;

    let (l0_decoded, l0_zstd, l0_template, tenants) = {
        // Scope `SharedKvmContext` so zero `/dev/kvm` FDs remain open across `fork()`.
        let ctx = SharedKvmContext::new()?;
        let l0_layer = WarmVm::capture_l0_base(ctx.kvm(), &kernel, 16 << 20, 2 << 20)?;
        let l0_zstd = l0_layer.to_bytes(true)?;
        let l0_sha256 = sha256_bytes(&l0_zstd);
        let l0_decoded = SnapshotLayer::from_bytes(&l0_zstd)?;
        let l0_template = MaterializedSnapshot::from_layers(&l0_decoded, &[])?;

        let init_req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: 2 << 20,
            slot3_size_bytes: 16 << 20,
            ..Default::default()
        };

        let mut tenants: Vec<Arc<TenantApp>> = Vec::with_capacity(TENANT_SPECS.len());
        for spec in &TENANT_SPECS {
            let unit_cwasm = compile_split_unit(&cli, &cache_dir, spec.name, spec.js_source)?;
            let mut builder = WarmVm::restore_from_layers(
                ctx.kvm(),
                &kernel,
                &l0_template,
                &[],
                Some(&unit_cwasm),
                [11, 22, 33, 44],
                1,
            )?;
            let (l1_layer, _) = builder.run_to_l1_checkpoint(&init_req, l0_sha256, true)?;
            drop(builder);
            let app = Arc::new(TenantApp::from_cwasm_and_l1(
                spec.name,
                &unit_cwasm,
                &l0_decoded,
                l1_layer,
            )?);
            println!(
                "  Built TenantApp {:<18}: unit.cwasm={:>4} KiB, L1 delta={:>3} pages ({:>4} KiB raw)",
                app.name,
                app.unit_len / 1024,
                app.l1_layer.pages.len(),
                app.l1_layer.pages.len() * 4,
            );
            tenants.push(app);
        }
        (l0_decoded, l0_zstd, l0_template, tenants)
    };
    println!(
        "Setup complete in {:.2} s (Slot 0 = {} MiB RO, L0 = {} pages / {} KiB zstd)\n",
        t_setup.elapsed().as_secs_f64(),
        kernel.slot0.len() >> 20,
        l0_decoded.pages.len(),
        l0_zstd.len() / 1024,
    );
    // Prefault populated pages of each shared read-only `clean_view` in the
    // parent before `fork()` (matching `Slot 0`, whose pages are already mapped
    // in the parent). Without this, any worker that is the sole mapper of a
    // tenant's `clean_view` (e.g. `num_workers == 1`, or a page faulted by
    // only one worker) hits `mapcount == 1`, and Linux `/proc/<pid>/smaps`
    // classifies dirty tmpfs/shmem pages at `mapcount == 1` as `Private_Dirty`
    // even in a `PROT_READ | MAP_SHARED` VMA.
    prefault_clean_view_pages(&l0_template, &l0_decoded.pages);
    for app in &tenants {
        prefault_clean_view_pages(&app.l1_template, &l0_decoded.pages);
        prefault_clean_view_pages(&app.l1_template, &app.l1_layer.pages);
    }

    // Flush stdout before fork() so buffered lines are never duplicated.
    let _ = std::io::stdout().flush();

    // Partition VM IDs across worker processes in contiguous ranges so every
    // worker hosts a balanced mix of all tenants (modulo sharding with
    // `num_workers` a multiple of `TENANT_SPECS.len()` would pin each tenant
    // to a subset of workers—at `num_workers == 4`, a single worker per
    // tenant—leaving shared template `clean_view` pages at `mapcount == 1`,
    // which Linux `/proc/<pid>/smaps` accounts as `Private_Dirty`, and also
    // leaving worker 0 with only tenant 0 for Phase D's post-reclaim check).
    let mut worker_vm_ids: Vec<Vec<usize>> = (0..num_workers).map(|_| Vec::new()).collect();
    let base_vms = vm_count / num_workers;
    let extra_vms = vm_count % num_workers;
    let mut next_vm_id = 0usize;
    for (w, shard) in worker_vm_ids.iter_mut().enumerate() {
        let count = base_vms + usize::from(w < extra_vms);
        shard.extend(next_vm_id..next_vm_id + count);
        next_vm_id += count;
    }

    let mut child_pids = Vec::with_capacity(num_workers);
    let mut cmd_txs = Vec::with_capacity(num_workers);
    let mut rsp_rxs = Vec::with_capacity(num_workers);

    for w in 0..num_workers {
        let (c_rd, c_wr) = make_pipe()?;
        let (r_rd, r_wr) = make_pipe()?;
        let fork_pid = unsafe { libc::fork() };
        if fork_pid < 0 {
            bail!("fork() failed: {}", std::io::Error::last_os_error());
        }
        if fork_pid == 0 {
            // Child process: close parent's ends (and previously spawned siblings' ends).
            unsafe {
                libc::close(c_wr);
                libc::close(r_rd);
            }
            drop(cmd_txs);
            drop(rsp_rxs);
            let cmd_rx = unsafe { std::fs::File::from_raw_fd(c_rd) };
            let rsp_tx = unsafe { std::fs::File::from_raw_fd(r_wr) };
            let vm_ids = std::mem::take(&mut worker_vm_ids[w]);
            let res = run_worker_child(
                w,
                worker_cores[w],
                vm_ids,
                turns_per_vm,
                &kernel,
                &l0_template,
                &tenants,
                cmd_rx,
                rsp_tx,
            );
            if let Err(e) = res {
                eprintln!("worker {w} failed: {e:#}");
                std::process::exit(1);
            }
            std::process::exit(0);
        }
        // Parent process: close child's ends.
        unsafe {
            libc::close(c_rd);
            libc::close(r_wr);
        }
        child_pids.push(fork_pid);
        cmd_txs.push(unsafe { std::fs::File::from_raw_fd(c_wr) });
        rsp_rxs.push(unsafe { std::fs::File::from_raw_fd(r_rd) });
    }

    // Wait for all workers to open `/dev/kvm` and reach baseline.
    for rx in &mut rsp_rxs {
        ensure!(read_u64(rx)? == 1, "worker baseline sync failed");
    }
    let dump_vma_smaps = vma_smaps_enabled();
    let fds_before = sum_fds(&child_pids);
    let smaps_before = sum_smaps(&child_pids)?;
    let vmas_before = dump_vma_smaps
        .then(|| read_vma_snapshot(&child_pids))
        .transpose()?;

    // -----------------------------------------------------------------------
    // Phase A: Parallel 5,000-VM Spawn + L0+L1 Restore across all workers
    // -----------------------------------------------------------------------
    let t_spawn = Instant::now();
    for tx in &mut cmd_txs {
        write_u64(tx, 1)?;
    }
    let mut spawned_total = 0usize;
    for rx in &mut rsp_rxs {
        spawned_total += read_u64(rx)? as usize;
    }
    let spawn_dur = t_spawn.elapsed();
    ensure!(spawned_total == vm_count, "spawned {spawned_total} != {vm_count}");

    let fds_live = sum_fds(&child_pids);
    let smaps_idle = sum_smaps(&child_pids)?;
    let vmas_idle = dump_vma_smaps
        .then(|| read_vma_snapshot(&child_pids))
        .transpose()?;
    let spawn_ms = spawn_dur.as_secs_f64() * 1000.0;
    let amortized_us = spawn_dur.as_secs_f64() * 1e6 / vm_count as f64;
    println!(
        "[Phase A] Parallel {vm_count}-VM Shell Creation + L0+L1 Restore ({num_workers} pinned worker processes):"
    );
    println!(
        "  Wall time: {spawn_ms:.2} ms ({amortized_us:.1} us/VM amortized) | Open FDs across workers: {fds_before} -> {fds_live} (+{} FDs, 0 idle OS threads)",
        fds_live.saturating_sub(fds_before)
    );
    print_smaps_delta("Idle warm VMs:", smaps_before, smaps_idle, vm_count);
    if let (Some(base), Some(cur)) = (&vmas_before, &vmas_idle) {
        print_vma_diff("idle - before", base, cur);
    }

    // -----------------------------------------------------------------------
    // Phase B: Multi-Core Live JS Request Serving Across All 5,000 Live VMs
    // -----------------------------------------------------------------------
    let t_req = Instant::now();
    for tx in &mut cmd_txs {
        write_u64(tx, 2)?;
    }
    let mut all_lats = Vec::with_capacity(vm_count * turns_per_vm);
    let mut warm_lats = Vec::with_capacity(vm_count * turns_per_vm.saturating_sub(1));
    let mut max_warm_wall_us = 0u64;
    for rx in &mut rsp_rxs {
        let w_warm = read_u64(rx)?;
        max_warm_wall_us = max_warm_wall_us.max(w_warm);
        let mut a = read_u64_vec(rx)?;
        let mut w = read_u64_vec(rx)?;
        all_lats.append(&mut a);
        warm_lats.append(&mut w);
    }
    let req_secs = t_req.elapsed().as_secs_f64();
    let smaps_active = sum_smaps(&child_pids)?;
    let vmas_active = dump_vma_smaps
        .then(|| read_vma_snapshot(&child_pids))
        .transpose()?;

    all_lats.sort_unstable();
    warm_lats.sort_unstable();
    let total_reqs = vm_count * turns_per_vm;
    let rps_all = total_reqs as f64 / req_secs;
    let warm_reqs = warm_lats.len();
    let rps_warm = if max_warm_wall_us > 0 {
        (warm_reqs as f64) / (max_warm_wall_us as f64 / 1e6)
    } else {
        0.0
    };
    println!(
        "\n[Phase B] Multi-Core Request Serving ({total_reqs} live JS reqs across {vm_count} live VMs on {num_workers} pinned cores):"
    );
    println!(
        "  All turns (incl. Turn-1 CoW faults): {total_reqs} reqs in {:.2} ms = {rps_all:.0} req/s",
        req_secs * 1000.0
    );
    println!(
        "    Latency (KVM_RUN): p50={} us, p95={} us, p99={} us, p99.9={} us, max={} us",
        percentile(&all_lats, 50, 100),
        percentile(&all_lats, 95, 100),
        percentile(&all_lats, 99, 100),
        percentile(&all_lats, 999, 1000),
        all_lats.last().copied().unwrap_or(0),
    );
    if !warm_lats.is_empty() {
        println!(
            "  Warm steady-state turns (Turns 2..={turns_per_vm}): {warm_reqs} reqs in {:.2} ms = {rps_warm:.0} req/s",
            max_warm_wall_us as f64 / 1000.0
        );
        println!(
            "    Latency (KVM_RUN): p50={} us, p95={} us, p99={} us, p99.9={} us, max={} us",
            percentile(&warm_lats, 50, 100),
            percentile(&warm_lats, 95, 100),
            percentile(&warm_lats, 99, 100),
            percentile(&warm_lats, 999, 1000),
            warm_lats.last().copied().unwrap_or(0),
        );
    }
    print_smaps_delta("Post-requests VMs:", smaps_before, smaps_active, vm_count);
    if let (Some(base), Some(cur)) = (&vmas_before, &vmas_active) {
        print_vma_diff("active - before", base, cur);
    }

    // -----------------------------------------------------------------------
    // Phase C: Parallel Idle CoW Reclaim (`reset_and_reclaim_idle`)
    // -----------------------------------------------------------------------
    let t_reclaim = Instant::now();
    for tx in &mut cmd_txs {
        write_u64(tx, 3)?;
    }
    for rx in &mut rsp_rxs {
        ensure!(read_u64(rx)? == 3, "reclaim sync failed");
    }
    let reclaim_ms = t_reclaim.elapsed().as_secs_f64() * 1000.0;
    let smaps_reclaimed = sum_smaps(&child_pids)?;
    let vmas_reclaimed = dump_vma_smaps
        .then(|| read_vma_snapshot(&child_pids))
        .transpose()?;

    println!("\n[Phase C] Idle CoW Reclaim (`reset_and_reclaim_idle` across all {vm_count} live VMs):");
    println!(
        "  Reclaim wall time: {reclaim_ms:.2} ms ({:.1} us/VM amortized)",
        reclaim_ms * 1000.0 / vm_count as f64
    );
    print_smaps_delta("Post-reclaim VMs:", smaps_before, smaps_reclaimed, vm_count);
    if let (Some(base), Some(cur)) = (&vmas_before, &vmas_reclaimed) {
        print_vma_diff("reclaimed - before", base, cur);
    }

    // -----------------------------------------------------------------------
    // Phase D: Post-Reclaim Sanity + Sub-50 us Tenant Hot-Swap Benchmark
    // -----------------------------------------------------------------------
    for tx in &mut cmd_txs {
        write_u64(tx, 4)?;
    }
    let scattered_sample = read_u64(&mut rsp_rxs[0])?;
    let mut swap_only_us = read_u64_vec(&mut rsp_rxs[0])?;
    let mut swap_plus_req_us = read_u64_vec(&mut rsp_rxs[0])?;
    let mut layered_swap_us = read_u64_vec(&mut rsp_rxs[0])?;
    let mut layered_total_us = read_u64_vec(&mut rsp_rxs[0])?;
    for rx in &mut rsp_rxs[1..] {
        ensure!(read_u64(rx)? == 4, "phase D sync failed");
    }

    swap_only_us.sort_unstable();
    swap_plus_req_us.sort_unstable();
    layered_swap_us.sort_unstable();
    layered_total_us.sort_unstable();
    println!("  Post-reclaim sanity check: all 4 tenants served clean turn-1 requests.");
    println!(
        "\n[Phase D] Cross-Tenant Hot-Swap on Live WarmVm Shell (0 KVM_CREATE_VM / 0 KVM_CREATE_VCPU / 0 mmap):"
    );
    println!(
        "  Zero-mmap delta (L0+L1 template, {} swaps): swap p50={} us, p99={} us | swap+req p50={} us, p99={} us",
        swap_only_us.len(),
        percentile(&swap_only_us, 50, 100),
        percentile(&swap_only_us, 99, 100),
        percentile(&swap_plus_req_us, 50, 100),
        percentile(&swap_plus_req_us, 99, 100),
    );
    println!(
        "  Layered zero-mmap (1 shared L0 memfd + {scattered_sample}-page L1 delta, {} swaps): swap p50={} us, p99={} us | swap+req p50={} us, p99={} us",
        layered_swap_us.len(),
        percentile(&layered_swap_us, 50, 100),
        percentile(&layered_swap_us, 99, 100),
        percentile(&layered_total_us, 50, 100),
        percentile(&layered_total_us, 99, 100),
    );

    // -----------------------------------------------------------------------
    // Clean Parallel Teardown
    // -----------------------------------------------------------------------
    let t_drop = Instant::now();
    for tx in &mut cmd_txs {
        write_u64(tx, 5)?;
    }
    for rx in &mut rsp_rxs {
        ensure!(read_u64(rx)? == 5, "teardown sync failed");
    }
    for pid in child_pids {
        let mut status = 0i32;
        unsafe { libc::waitpid(pid, &mut status, 0) };
        ensure!(
            libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
            "worker pid {pid} exited abnormally (status={status})"
        );
    }
    println!(
        "\nClean parallel teardown of {vm_count} live VMs: {:.2} ms",
        t_drop.elapsed().as_secs_f64() * 1000.0
    );
    Ok(())
}
