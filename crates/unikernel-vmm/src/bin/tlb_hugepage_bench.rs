//! Host 2 MiB hugepage A/B benchmark: 4 KiB vs 2 MiB stage-2 (NPT/EPT) leaves.
//!
//! Four-way ablation on the same full-capability Slot 0 image
//! (`offscript-unikernel` + `runtime.cwasm` + RegExp/Normalizer/Temporal/Intl
//! engines + `FSI1` + `FSTZ1`):
//!
//! | arm               | Slot 0    | Slot 3                     | Slot 3 dirty log |
//! |-------------------|-----------|----------------------------|------------------|
//! | `disabled`        | 4 KiB     | 4 KiB CoW `memfd`          | on               |
//! | `shared-slot0`    | 2 MiB THP | 4 KiB CoW `memfd` (default)| on               |
//! | `private-4k-nolog`| 2 MiB THP | private 4 KiB, prefaulted  | off              |
//! | `full-compute-2m` | 2 MiB THP | private 2 MiB THP, prefaulted | off           |
//!
//! `disabled -> shared-slot0` isolates Slot 0 (code + read-only data) page size;
//! `shared-slot0 -> private-4k-nolog` isolates CoW + `KVM_MEM_LOG_DIRTY_PAGES`
//! write-protect fault costs at equal (4 KiB) page size; and
//! `private-4k-nolog -> full-compute-2m` isolates the Slot 3 2 MiB stage-1 x
//! stage-2 TLB effect with no dirty logging on either side.
//!
//! Scenarios (arms interleaved and rotated per repetition, single pinned core):
//! 1. Cold burst: freshly restored `L0` VMs each run one large-footprint ES2025+
//!    script (RegExp + Intl + Temporal + Normalizer + Promise + Map + GC). Every VM
//!    starts with an empty stage-2 table, so this measures NPT fault + walk cost.
//! 2. Round-robin: `rr_vms` live request-loop VMs served in turn, so each
//!    `KVM_RUN` starts with TLB and paging-structure caches full of other VMs'
//!    entries.
//! 3. One-shot `run_cwasm_once` boots (deserialize + instantiate from Slot 0).
//!
//! Usage (via `./scripts/agent-cargo.sh`):
//! ```bash
//! OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 OFFSCRIPT_AGENT_BUILD_MEMORY_MAX=8G \
//!   ./scripts/agent-cargo.sh run --manifest-path crates/unikernel-vmm/Cargo.toml \
//!   --bin tlb_hugepage_bench -- [cold_vms=48] [rr_vms=64] [rr_rounds=12] [reps=3]
//! ```

use anyhow::{Context, Result, ensure};
use offscript_unikernel_abi::{CALL_OFFSCRIPT_RUN, HOST_CAP_ALL, PAGE_SIZE, STATUS_OK};
use offscript_unikernel_vmm::host_capabilities::{load_default_intl_data_blob, pack_default_tzif_blob};
use offscript_unikernel_vmm::hugepages::{
    HostHugepageCaps, HugepageMode, HugepagePolicy, Slot3Backing, Stage2PageStats,
};
use offscript_unikernel_vmm::pool::{
    SharedKvmContext, TenantApp, available_worker_cores, pin_current_thread_to_core,
};
use offscript_unikernel_vmm::snapshot::{
    MaterializedSnapshot, SnapshotLayer, Slot1Target, WarmVm, sha256_bytes,
};
use offscript_unikernel_vmm::{
    HostMapping, RunRequest, UnikernelImage, precompile_for_unikernel,
    run_cwasm_once_with_slot3_backing,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

const COLD_JS: &str = r#"
const re = /(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})/g;
let text = "";
for (let i = 0; i < 200; i++) text += "evt" + i + " 2026-0" + (1 + (i % 9)) + "-1" + (i % 10) + "T0" + (i % 10) + ":3" + (i % 6) + " ";
let matches = 0, sum = 0;
for (const m of text.matchAll(re)) { matches++; sum += Number(m[2]) + Number(m[5]); }
const nf = new Intl.NumberFormat("en-US", { style: "currency", currency: "USD" });
const fmt = [];
for (let i = 0; i < 64; i++) fmt.push(nf.format(i * 1234.5));
const dtf = new Intl.DateTimeFormat("en-US", { timeZone: "America/New_York", year: "numeric", month: "2-digit", day: "2-digit" });
const day = dtf.format(new Date("2026-07-04T18:30:00Z"));
const zdt = Temporal.Instant.from("2026-07-04T12:00:00Z").toZonedDateTimeISO("Europe/London").toString();
const nfd = "\u00e9t\u00e9 caf\u00e9".normalize("NFD").length;
const map = new Map();
for (let i = 0; i < 4000; i++) map.set("k" + i, { i, s: String(i).padStart(6, "0") });
let acc = 0;
for (const [k, v] of map) acc += v.i + v.s.length;
const arrs = [];
for (let i = 0; i < 3000; i++) arrs.push(new Array(16).fill(i));
const sorted = Array.from({ length: 2000 }, (_, i) => (i * 7919) % 2003).sort((a, b) => a - b);
Promise.all([1, 2, 3].map(x => Promise.resolve(x * 2))).then(v => {
  console.log("cold:", matches, sum, fmt[63], day, zdt, nfd, acc, arrs.length, sorted[1999], v.join(","));
});
"#;

const RR_JS: &str = r#"
const nf = new Intl.NumberFormat("en-US", { maximumFractionDigits: 2 });
const re = /^(\w+)-(\d+)$/;
const cache = new Map();
let seq = 0;
__es.module_host = (op, req) => {
  seq += 1;
  const m = re.exec(req);
  const n = m ? Number(m[2]) : 0;
  const items = [];
  for (let i = 0; i < 400; i++) items.push({ id: i, v: (i * n) % 97 });
  items.sort((a, b) => a.v - b.v || a.id - b.id);
  let total = 0;
  for (const it of items) total += it.v;
  cache.set(seq % 64, items.slice(0, 8));
  const words = ("alpha beta gamma delta " + req).split(" ").map(w => w.toUpperCase()).join("-");
  return "rr:" + (m ? m[1] : "?") + ":" + nf.format(total / 3) + ":" + words.length + ":" + seq;
};
"#;

struct Stats {
    samples: Vec<u64>,
}

impl Stats {
    fn new() -> Self {
        Self { samples: Vec::new() }
    }
    fn push(&mut self, v: u64) {
        self.samples.push(v);
    }
    fn mean(&self) -> f64 {
        if self.samples.is_empty() {
            return 0.0;
        }
        self.samples.iter().sum::<u64>() as f64 / self.samples.len() as f64
    }
    fn pct(&self, num: usize, den: usize) -> u64 {
        let mut s = self.samples.clone();
        s.sort_unstable();
        if s.is_empty() {
            return 0;
        }
        s[((s.len() - 1) * num) / den]
    }
}

/// One ablation arm: Slot 0 page size plus Slot 3 backing for warm and
/// one-shot VMs.
struct Arm {
    name: &'static str,
    slot0_4k: bool,
    warm: Slot3Backing,
    oneshot: Slot3Backing,
}

const ARMS: [Arm; 4] = [
    Arm {
        name: "disabled",
        slot0_4k: true,
        warm: Slot3Backing::COW_4K,
        oneshot: Slot3Backing {
            private: true,
            policy: HugepagePolicy::Force4K,
            dirty_log: true,
            prefault: false,
        },
    },
    Arm {
        name: "shared-slot0",
        slot0_4k: false,
        warm: Slot3Backing::COW_4K,
        oneshot: Slot3Backing {
            private: true,
            policy: HugepagePolicy::Force4K,
            dirty_log: true,
            prefault: false,
        },
    },
    Arm {
        name: "private-4k-nolog",
        slot0_4k: false,
        warm: Slot3Backing::PRIVATE_4K_NO_LOG,
        oneshot: Slot3Backing::PRIVATE_4K_NO_LOG,
    },
    Arm {
        name: "full-compute-2m",
        slot0_4k: false,
        warm: Slot3Backing::PRIVATE_2M,
        oneshot: Slot3Backing::PRIVATE_2M,
    },
];
const N: usize = ARMS.len();

fn stats_n() -> [Stats; N] {
    std::array::from_fn(|_| Stats::new())
}

fn compile_split_unit(cli: &Path, cache_dir: &Path, name: &str, js: &str) -> Result<Vec<u8>> {
    let src = cache_dir.join(format!("{name}.js"));
    let out = cache_dir.join(format!("{name}.wasm"));
    std::fs::write(&src, js)?;
    let o = std::process::Command::new(cli)
        .env("XDG_CACHE_HOME", cache_dir)
        .args(["compile", "--link", "runtime"])
        .arg(&src)
        .arg("-o")
        .arg(&out)
        .output()
        .context("running offscript compile --link runtime")?;
    ensure!(
        o.status.success(),
        "offscript compile ({name}) failed:\n{}",
        String::from_utf8_lossy(&o.stderr)
    );
    precompile_for_unikernel(&std::fs::read(&out)?, 2 << 20)
}

fn shared_slot1(cwasm: &[u8]) -> Result<Slot1Target<'static>> {
    let len = cwasm.len().next_multiple_of(PAGE_SIZE as usize);
    let mut m = HostMapping::anonymous(len, false)?;
    m.as_mut_slice()[..cwasm.len()].copy_from_slice(cwasm);
    Ok(Slot1Target::Shared {
        mapping: Arc::new(m),
        cwasm_len: cwasm.len(),
        sha256: sha256_bytes(cwasm),
    })
}

fn fmt_st2(s: &Stage2PageStats) -> String {
    format!("4k={:>5} 2m={:>3}", s.pages_4k, s.pages_2m)
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let arg = |i: usize, d: usize| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    let cold_vms = arg(1, 48);
    let rr_vms = arg(2, 64);
    let rr_rounds = arg(3, 12);
    let reps = arg(4, 3);

    let core = available_worker_cores(1)[0];
    pin_current_thread_to_core(core);
    let caps = HostHugepageCaps::get();
    println!("=== Host 2 MiB Hugepage (THP x 2 MiB NPT) A/B Benchmark ===");
    println!("Host: {}", caps.summary());
    println!(
        "Config: cold_vms={cold_vms}, rr_vms={rr_vms}, rr_rounds={rr_rounds}, reps={reps}, pinned core={core}, load={}",
        std::fs::read_to_string("/proc/loadavg").unwrap_or_default().trim()
    );

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .context("repo root")?
        .to_path_buf();
    let cli = root.join("target/test262/offscript");
    let elf = std::fs::read(root.join("target/x86_64-unknown-none/test262/offscript-unikernel"))
        .context("reading unikernel ELF")?;
    let cache_dir = std::env::temp_dir().join(format!("offscript_tlb_bench_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cache_dir);
    std::fs::create_dir_all(&cache_dir)?;
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(cache_dir.clone());

    // ---------------------------------------------------------------------
    // Setup: full-capability Slot 0, L0 snapshot, tenant units
    // ---------------------------------------------------------------------
    let t_setup = Instant::now();
    let _ = compile_split_unit(&cli, &cache_dir, "seed", "console.log('seed');\n")?;
    let runtime_wasm_path = std::fs::read_dir(cache_dir.join("offscript/runtimes"))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| {
            let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            n.starts_with("runtime-v24-script-") && n.ends_with(".wasm") && !n.ends_with("-tier0-entry.wasm")
        })
        .context("finding runtime-v24-script-*.wasm")?;
    let pre = |p: PathBuf| -> Result<Vec<u8>> { precompile_for_unikernel(&std::fs::read(p)?, 2 << 20) };
    let pre_aux = |p: PathBuf| -> Result<Vec<u8>> {
        offscript_unikernel_vmm::precompile_aux_for_unikernel(&std::fs::read(p)?, 2 << 20)
    };
    let runtime_cwasm = pre(runtime_wasm_path)?;
    let regex_cwasm = pre_aux(root.join("src/regex_engine.wasm"))?;
    let norm_cwasm = pre_aux(root.join("src/normalizer.wasm"))?;
    let temporal_cwasm = pre_aux(root.join("src/temporal.wasm"))?;
    let intl_cwasm = pre_aux(root.join("src/intl.wasm"))?;
    let intl_data = load_default_intl_data_blob().context("FSI1 intl data")?;
    let tz_data = pack_default_tzif_blob().context("FSTZ1 tz data")?;
    let load = || {
        UnikernelImage::load_elf_with_capabilities(
            &elf,
            Some(&runtime_cwasm),
            [Some(&regex_cwasm), Some(&norm_cwasm), Some(&temporal_cwasm), Some(&intl_cwasm)],
            Some(&intl_data),
            Some(&tz_data),
            HOST_CAP_ALL,
        )
    };
    let image_2m = load()?;
    let image_4k = load()?.with_slot0_hugepage_mode(HugepageMode::Disabled)?;
    ensure!(image_2m.slot0_sha256 == image_4k.slot0_sha256);
    let image_for = |a: &Arm| -> &UnikernelImage { if a.slot0_4k { &image_4k } else { &image_2m } };
    for (label, img) in [("2 MiB THP", &image_2m), ("4 KiB    ", &image_4k)] {
        let s = img.slot0_smaps()?.context("Slot 0 VMA")?;
        println!(
            "Slot 0 [{label}] {} KiB at {:p}: Rss={} KiB AnonHugePages={} KiB VmFlags=[{}]",
            img.slot0.len() / 1024,
            img.slot0.as_ptr(),
            s.rss_kib,
            s.anon_huge_pages_kib,
            s.vm_flags
        );
    }
    println!(
        "  runtime.cwasm={} KiB regex={} KiB normalizer={} KiB temporal={} KiB intl={} KiB FSI1={} KiB FSTZ1={} KiB",
        runtime_cwasm.len() / 1024,
        regex_cwasm.len() / 1024,
        norm_cwasm.len() / 1024,
        temporal_cwasm.len() / 1024,
        intl_cwasm.len() / 1024,
        intl_data.len() / 1024,
        tz_data.len() / 1024
    );

    let ctx = SharedKvmContext::new()?;
    let slot3_size = 24 << 20;
    let l0_layer = WarmVm::capture_l0_base(ctx.kvm(), &image_2m, slot3_size, 2 << 20)?;
    let l0_zstd = l0_layer.to_bytes(true)?;
    let l0_sha = sha256_bytes(&l0_zstd);
    let l0_layer = SnapshotLayer::from_bytes(&l0_zstd)?;
    let l0_template = MaterializedSnapshot::from_layers(&l0_layer, &[])?;
    let cold_unit = compile_split_unit(&cli, &cache_dir, "cold", COLD_JS)?;
    let rr_unit = compile_split_unit(&cli, &cache_dir, "rr", RR_JS)?;
    let req = RunRequest {
        export_name: "wasi:cli/run@0.2.1#run",
        call_kind: CALL_OFFSCRIPT_RUN,
        gc_heap_initial_bytes: 2 << 20,
        slot3_size_bytes: slot3_size,
        ..Default::default()
    };
    let rr_tenant = {
        let mut b = WarmVm::restore_from_layers(ctx.kvm(), &image_2m, &l0_template, &[], Some(&rr_unit), [1, 2, 3, 4], 1)?;
        let (l1, _) = b.run_to_l1_checkpoint(&req, l0_sha, true)?;
        drop(b);
        Arc::new(TenantApp::from_cwasm_and_l1("rr", &rr_unit, &l0_layer, l1)?)
    };
    println!(
        "Setup {:.1} s: L0 = {} pages, cold unit = {} KiB, rr unit = {} KiB (L1 {} pages)\n",
        t_setup.elapsed().as_secs_f64(),
        l0_layer.pages.len(),
        cold_unit.len() / 1024,
        rr_unit.len() / 1024,
        rr_tenant.l1_layer.pages.len()
    );

    // Rotate the arm order every repetition so no arm always runs first/last.
    let rotate = |rep: usize| -> Vec<usize> {
        let mut v: Vec<usize> = (0..N).collect();
        v.rotate_left(rep % N);
        v
    };
    let speedups = |label: &str, mean: &[f64; N]| {
        println!(
            "  {label} ablation (mean KVM_RUN): Slot 0 2 MiB x{:.3} | CoW+dirty-log removal x{:.3} | Slot 3 2 MiB TLB x{:.3} | total x{:.3}",
            mean[0] / mean[1],
            mean[1] / mean[2],
            mean[2] / mean[3],
            mean[0] / mean[3],
        );
    };

    // ---------------------------------------------------------------------
    // 1. Cold-TLB newly spawned VM burst
    // ---------------------------------------------------------------------
    let mut cold_run = stats_n();
    let mut cold_spawn = stats_n();
    let mut cold_cycles = stats_n();
    let mut cold_st2 = [Stage2PageStats::default(); N];
    let mut cold_out: [Option<String>; N] = Default::default();
    let mut cold_slot3: [Option<String>; N] = Default::default();
    for rep in 0..reps {
        for ai in rotate(rep) {
            let arm = &ARMS[ai];
            for i in 0..cold_vms {
                let t0 = Instant::now();
                let mut vm = WarmVm::restore_pooled_with_slot3_backing(
                    ctx.kvm(),
                    ctx.cpuid(),
                    image_for(arm),
                    &l0_template,
                    &[],
                    Some(shared_slot1(&cold_unit)?),
                    [i as u64 + 1, 7, 8, 9],
                    i as u64 + 10,
                    arm.warm,
                )?;
                cold_spawn[ai].push(t0.elapsed().as_micros() as u64);
                let r = vm.run_to_completion(&req)?;
                ensure!(r.status == STATUS_OK, "cold VM failed ({}): {}", arm.name, r.console);
                match &cold_out[ai] {
                    None => cold_out[ai] = Some(r.console.clone()),
                    Some(o) => ensure!(*o == r.console, "nondeterministic cold output"),
                }
                cold_run[ai].push(r.kvm_run_micros);
                cold_cycles[ai].push(r.call_cycles);
                if rep == 0 && i == 0 {
                    cold_st2[ai] = vm.stage2_page_stats().unwrap_or_default();
                    cold_slot3[ai] = vm.slot3_smaps().ok().flatten().map(|s| {
                        format!(
                            "Rss={} KiB Private_Dirty={} KiB Anonymous={} KiB AnonHugePages={} KiB",
                            s.rss_kib, s.private_dirty_kib, s.anonymous_kib, s.anon_huge_pages_kib
                        )
                    });
                }
            }
        }
    }
    ensure!(
        cold_out.iter().all(|o| *o == cold_out[0]),
        "arms disagree on output: {cold_out:?}"
    );
    println!("Cold script output: {}", cold_out[0].as_deref().unwrap_or("").trim());
    println!(
        "\n[1] Cold-TLB burst: {} fresh L0 VMs/arm x 1 large-footprint ES2025+ script",
        cold_vms * reps
    );
    println!("  arm              | KVM_RUN p50   mean      p90  | spawn p50 | guest call Mcyc | stage-2 leaves (VM #0)");
    let base_cold = cold_run[0].mean();
    for (i, arm) in ARMS.iter().enumerate() {
        println!(
            "  {:<16} | {:>7} us {:>8.0} us {:>6} us | {:>6} us | {:>8.2}        | {}  speedup x{:.3}",
            arm.name,
            cold_run[i].pct(50, 100),
            cold_run[i].mean(),
            cold_run[i].pct(90, 100),
            cold_spawn[i].pct(50, 100),
            cold_cycles[i].mean() / 1e6,
            fmt_st2(&cold_st2[i]),
            base_cold / cold_run[i].mean(),
        );
    }
    speedups("cold", &std::array::from_fn(|i| cold_run[i].mean()));
    for (i, arm) in ARMS.iter().enumerate() {
        if let Some(s) = &cold_slot3[i] {
            println!("  Slot 3 VMA after cold run [{:<16}]: {s}", arm.name);
        }
    }

    // ---------------------------------------------------------------------
    // 2. Multi-VM round-robin TLB thrash across rr_vms live VMs
    // ---------------------------------------------------------------------
    let mut rr_run = stats_n();
    let mut rr_cycles = stats_n();
    let mut rr_wall_us = [0u64; N];
    let mut rr_reqs = [0u64; N];
    let mut rr_st2 = [Stage2PageStats::default(); N];
    for rep in 0..reps {
        for ai in rotate(rep) {
            let arm = &ARMS[ai];
            let mut vms = Vec::with_capacity(rr_vms);
            for i in 0..rr_vms {
                vms.push(WarmVm::restore_pooled_with_slot3_backing(
                    ctx.kvm(),
                    ctx.cpuid(),
                    image_for(arm),
                    &rr_tenant.l1_template,
                    &[],
                    Some(rr_tenant.slot1_target()),
                    [i as u64 + 1, 3, 5, 7],
                    i as u64 + 100,
                    arm.warm,
                )?);
            }
            // Warm-up: populate stage-2 tables and CoW pages for every VM.
            for _ in 0..2 {
                for vm in &mut vms {
                    vm.serve_request(b"warm-1")?;
                }
            }
            let t0 = Instant::now();
            for round in 0..rr_rounds {
                let payload = format!("item-{}", 3 + round % 5);
                for vm in &mut vms {
                    let r = vm.serve_request(payload.as_bytes())?;
                    ensure!(r.exits == 1 && r.response.starts_with("rr:item:"), "bad rr response {:?}", r.response);
                    rr_run[ai].push(r.kvm_run_micros);
                    rr_cycles[ai].push(r.call_cycles);
                }
            }
            rr_wall_us[ai] += t0.elapsed().as_micros() as u64;
            rr_reqs[ai] += (rr_rounds * rr_vms) as u64;
            if rep == 0 {
                rr_st2[ai] = vms[0].stage2_page_stats().unwrap_or_default();
            }
        }
    }
    println!(
        "\n[2] Round-robin across {rr_vms} live VMs ({} requests/arm; each KVM_RUN follows {} other VMs)",
        rr_reqs[0],
        rr_vms - 1
    );
    println!("  arm              | KVM_RUN p50  mean     p99  | guest call kcyc | throughput   | stage-2 leaves (VM #0)");
    let base_rr = rr_run[0].mean();
    for (i, arm) in ARMS.iter().enumerate() {
        println!(
            "  {:<16} | {:>6} us {:>7.1} us {:>5} us | {:>9.1}       | {:>7.0} req/s | {}  speedup x{:.3}",
            arm.name,
            rr_run[i].pct(50, 100),
            rr_run[i].mean(),
            rr_run[i].pct(99, 100),
            rr_cycles[i].mean() / 1e3,
            rr_reqs[i] as f64 / (rr_wall_us[i] as f64 / 1e6),
            fmt_st2(&rr_st2[i]),
            base_rr / rr_run[i].mean(),
        );
    }
    speedups("round-robin", &std::array::from_fn(|i| rr_run[i].mean()));

    // ---------------------------------------------------------------------
    // 3. One-shot boots (run_cwasm_once: deserialize + instantiate from Slot 0)
    // ---------------------------------------------------------------------
    let oneshot_n = cold_vms.max(8) / 2;
    let mut os_run = stats_n();
    let mut os_setup = stats_n();
    let mut os_st2 = [Stage2PageStats::default(); N];
    for rep in 0..reps {
        for ai in rotate(rep) {
            let arm = &ARMS[ai];
            for i in 0..oneshot_n {
                let r = run_cwasm_once_with_slot3_backing(
                    ctx.kvm(),
                    image_for(arm),
                    &cold_unit,
                    &RunRequest {
                        collect_stage2_stats: rep == 0 && i == 0,
                        ..req
                    },
                    arm.oneshot,
                )?;
                ensure!(r.status == STATUS_OK && Some(&r.console) == cold_out[0].as_ref(), "one-shot output mismatch: {}", r.console);
                os_run[ai].push(r.kvm_run_micros);
                os_setup[ai].push(r.vm_setup_micros);
                if let Some(s) = r.stage2_pages {
                    os_st2[ai] = s;
                }
            }
        }
    }
    println!(
        "\n[3] One-shot run_cwasm_once boots ({} per arm: deserialize runtime.cwasm from Slot 0 + run)",
        oneshot_n * reps
    );
    println!("  arm              | KVM_RUN p50   mean      | setup p50 | stage-2 leaves");
    let base_os = os_run[0].mean();
    for (i, arm) in ARMS.iter().enumerate() {
        println!(
            "  {:<16} | {:>7} us {:>8.0} us | {:>6} us | {}  speedup x{:.3}",
            arm.name,
            os_run[i].pct(50, 100),
            os_run[i].mean(),
            os_setup[i].pct(50, 100),
            fmt_st2(&os_st2[i]),
            base_os / os_run[i].mean(),
        );
    }
    speedups("one-shot", &std::array::from_fn(|i| os_run[i].mean()));
    Ok(())
}
