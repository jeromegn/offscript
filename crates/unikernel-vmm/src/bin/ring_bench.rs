//! `KvmBackend` vs `RingBackend` (`/dev/offscript-ring`) on the same images.
//!
//! Workloads (each run alternates the backends, first backend rotated per
//! round, so host noise lands on both):
//!
//! - `js`: the ES2025 object-graph + GC stress script from
//!   `tests/fixed_gc_heap.rs` as a one-shot `run_cwasm_once` (64 MiB Slot 3).
//! - `card`: the Wasm GC card-marking stress module from the same file.
//! - `warm`: a request-loop VM restored from L0 + L1 serving a `module_host`
//!   map lookup; stateful turns, then `reset_to_template` + turn.
//!
//! Every measured region is wrapped in in-process perf counters (cycles,
//! instructions, and the AMD Zen `de_src_op_disp` op sources `decoder` 0x1aa,
//! `op_cache` 0x2aa, `loop_buffer` 0x4aa). With `perf_event_paranoid >= 2`
//! the counters fall back to user mode only: that still covers the CPL3 ring
//! tenant but not a CPL0 KVM guest, so the KVM column then shows only the
//! VMM's own user time. Run with `kernel.perf_event_paranoid=1` (or lower)
//! for a guest-inclusive KVM column; the mode is printed with the results.
//! `--kvm-pmu guest` opens the KVM column's counters with `exclude_host` (the
//! SVM Guest-Only bit), so they count the guest alone and leave out the VMM,
//! KVM's exits and host interrupts; the ring column is unchanged.
//!
//! ```bash
//! ./scripts/agent-cargo.sh build --manifest-path crates/unikernel-vmm/Cargo.toml --bin ring_bench
//! taskset -c 8 target/test262/ring_bench [--rounds N] [--only js,card,warm] [--backends kvm,ring]
//!     [--kvm-pmu all|guest]
//! ```
//! Needs `target/test262/offscript` (`agent-cargo.sh build --bin offscript`)
//! and the guest ELF (`cd crates/unikernel && ../../scripts/agent-cargo.sh
//! build --target x86_64-unknown-none`).

use anyhow::{Context, Result, bail, ensure};
use offscript_unikernel_abi::{CALL_OFFSCRIPT_RUN, CALL_UNIT_TO_I32, STATUS_OK};
use offscript_unikernel_vmm::ring_backend::{self, UnikernelBackend};
use offscript_unikernel_vmm::snapshot::{MaterializedSnapshot, SnapshotLayer, WarmVm, sha256_bytes};
use offscript_unikernel_vmm::{
    RunRequest, UnikernelImage, precompile_for_unikernel, precompile_for_unikernel_with_gc_layout,
    run_cwasm_once,
};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// `CARD_STRESS_WAT` in `tests/fixed_gc_heap.rs`.
const CARD_STRESS_WAT: &str = r#"
(module
  (type $Node (struct (field $id (mut i32)) (field $next (mut (ref null $Node))) (field $peer (mut (ref null $Node)))))
  (type $Nodes (array (mut (ref null $Node))))
  (func (export "card_stress") (result i32)
    (local $old (ref $Nodes)) (local $copy (ref $Nodes))
    (local $i i32) (local $round i32) (local $sum i32)
    (local $n (ref $Node)) (local $y (ref $Node))
    (local.set $old (array.new $Nodes (ref.null $Node) (i32.const 4096)))
    (local.set $copy (array.new $Nodes (ref.null $Node) (i32.const 4096)))
    (loop $fill
      (array.set $Nodes (local.get $old) (local.get $i)
        (struct.new $Node (local.get $i) (ref.null $Node) (ref.null $Node)))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $fill (i32.lt_u (local.get $i) (i32.const 4096))))
    (loop $rounds
      (local.set $i (i32.const 0))
      (loop $mutate
        (local.set $n (ref.as_non_null (array.get $Nodes (local.get $old) (local.get $i))))
        (local.set $y (struct.new $Node (i32.add (local.get $round) (local.get $i))
          (ref.null $Node) (ref.null $Node)))
        (struct.set $Node $next (local.get $n) (local.get $y))
        (struct.set $Node $peer (local.get $y) (local.get $n))
        (local.set $sum (i32.add (local.get $sum)
          (struct.get $Node $id (ref.as_non_null (struct.get $Node $next (local.get $n))))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br_if $mutate (i32.lt_u (local.get $i) (i32.const 4096))))
      (array.copy $Nodes $Nodes (local.get $copy) (i32.const 0)
        (local.get $old) (i32.const 0) (i32.const 4096))
      (local.set $round (i32.add (local.get $round) (i32.const 1)))
      (br_if $rounds (i32.lt_u (local.get $round) (i32.const 200))))
    (local.get $sum)))
"#;
const CARD_STRESS_SUM: i32 = 1_758_822_400;

/// `JS_GRAPH_STRESS` in `tests/fixed_gc_heap.rs`.
const JS_GRAPH_STRESS: &str = r#"
class Node {
  constructor(id, next) { this.id = id; this.next = next; this.payload = null; this.kids = []; }
}
function makeTree(d) { return d === 0 ? { l: null, r: null } : { l: makeTree(d - 1), r: makeTree(d - 1) }; }
function check(t) { return t.l === null ? 1 : 1 + check(t.l) + check(t.r); }

const ROUNDS = 40;
const t0 = Date.now();
const old = [];
for (let i = 0; i < 8192; i++) old.push(new Node(i, i ? old[i - 1] : null));
let sum = 0;
for (let round = 0; round < ROUNDS; round++) {
  for (let k = 0; k < 4; k++) sum += check(makeTree(12));
  for (let i = 0; i < old.length; i++) {
    const n = old[i];
    n.payload = { r: round, i };
    n.kids.push(n.payload);
    if (n.kids.length > 4) n.kids.shift();
  }
  const arr = old.slice(0, 2048);
  arr.copyWithin(0, 1024);
  arr.splice(100, 50, ...old.slice(0, 50));
  sum += arr[0].id + arr[100].id + arr[2047].id;
}
const wm = new WeakMap();
for (const n of old) wm.set(n, n.id * 2);
const fr = new FinalizationRegistry(() => {});
for (let i = 0; i < 1000; i++) fr.register({ i }, i);
let wsum = 0;
for (const n of old) wsum += wm.get(n);
let chain = 0;
for (let n = old[old.length - 1]; n; n = n.next) chain++;
let pay = 0;
for (const n of old) pay += n.payload.i + n.payload.r + n.kids.length + n.kids[0].r;
const ms = Date.now() - t0;
console.log("fixed-gc:", sum, wsum, chain, pay);
console.log("elapsed_ms=" + ms);
"#;
const JS_GRAPH_EXPECTED: &str = "fixed-gc: 1433400 67100672 8192 34197504";

/// Request-loop tenant (`density_bench`'s `tenant_router`).
const WARM_TENANT: &str = r#"
const routes = new Map([["/api/v1/users", 200], ["/api/v1/orders", 201], ["/health", 204]]);
let hits = 0;
__es.module_host = (op, req) => {
    hits += 1;
    const code = routes.get(req) || 404;
    return "router:" + code + ":" + hits;
};
"#;

// ---------------------------------------------------------------------------
// perf counters
// ---------------------------------------------------------------------------

/// `struct perf_event_attr` up to `config1` (`PERF_ATTR_SIZE_VER0`).
#[repr(C)]
#[derive(Default)]
struct PerfEventAttr {
    type_: u32,
    size: u32,
    config: u64,
    sample_period: u64,
    sample_type: u64,
    read_format: u64,
    flags: u64,
    wakeup_events: u32,
    bp_type: u32,
    config1: u64,
}

const PERF_TYPE_HARDWARE: u32 = 0;
const PERF_TYPE_RAW: u32 = 4;
const FLAG_DISABLED: u64 = 1 << 0;
const FLAG_EXCLUDE_KERNEL: u64 = 1 << 5;
const FLAG_EXCLUDE_HV: u64 = 1 << 6;
const FLAG_EXCLUDE_HOST: u64 = 1 << 19;
const READ_TOTAL_TIME_ENABLED: u64 = 1;
const READ_TOTAL_TIME_RUNNING: u64 = 2;
const IOC_ENABLE: libc::c_ulong = 0x2400;
const IOC_DISABLE: libc::c_ulong = 0x2401;
const IOC_RESET: libc::c_ulong = 0x2403;

const EVENTS: [(&str, u32, u64); 5] = [
    ("cycles", PERF_TYPE_HARDWARE, 0),
    ("instructions", PERF_TYPE_HARDWARE, 1),
    ("decoder", PERF_TYPE_RAW, 0x1aa),
    ("op_cache", PERF_TYPE_RAW, 0x2aa),
    ("loop_buffer", PERF_TYPE_RAW, 0x4aa),
];

struct Pmu {
    fds: Vec<Option<libc::c_int>>,
    user_only: bool,
    guest_only: bool,
}

#[derive(Clone, Copy, Default)]
struct Counts {
    /// cycles, instructions, decoder, op_cache, loop_buffer (scaled when multiplexed).
    v: [u64; 5],
    multiplexed: bool,
}

impl Counts {
    fn ipc(&self) -> f64 {
        self.v[1] as f64 / self.v[0].max(1) as f64
    }

    fn op_cache_pct(&self) -> f64 {
        let ops = self.v[2] + self.v[3] + self.v[4];
        100.0 * self.v[3] as f64 / ops.max(1) as f64
    }
}

impl Pmu {
    /// `guest_only` counts only while the thread runs a KVM guest.
    fn open(guest_only: bool) -> Pmu {
        let mut user_only = false;
        let mut fds = Vec::new();
        for &(name, type_, config) in &EVENTS {
            let mut attr = PerfEventAttr {
                type_,
                size: std::mem::size_of::<PerfEventAttr>() as u32,
                config,
                read_format: READ_TOTAL_TIME_ENABLED | READ_TOTAL_TIME_RUNNING,
                flags: FLAG_DISABLED
                    | FLAG_EXCLUDE_HV
                    | if user_only { FLAG_EXCLUDE_KERNEL } else { 0 }
                    | if guest_only { FLAG_EXCLUDE_HOST } else { 0 },
                ..Default::default()
            };
            let open = |attr: &PerfEventAttr| unsafe {
                libc::syscall(libc::SYS_perf_event_open, attr as *const PerfEventAttr, 0, -1, -1, 0) as libc::c_int
            };
            let mut fd = open(&attr);
            if fd < 0 && !user_only {
                user_only = true;
                attr.flags |= FLAG_EXCLUDE_KERNEL;
                fd = open(&attr);
            }
            if fd < 0 {
                eprintln!("pmu: {name} unavailable: {}", std::io::Error::last_os_error());
            }
            fds.push((fd >= 0).then_some(fd));
        }
        Pmu { fds, user_only, guest_only }
    }

    fn mode(&self) -> &'static str {
        match (self.user_only, self.guest_only) {
            (true, false) => "user mode only (perf_event_paranoid >= 2: CPL0 KVM guest not counted)",
            (true, true) => "guest user mode only (perf_event_paranoid >= 2: CPL0 KVM guest not counted)",
            (false, false) => "user + kernel + guest",
            (false, true) => "guest only (exclude_host)",
        }
    }

    fn start(&self) {
        for fd in self.fds.iter().flatten() {
            unsafe {
                libc::ioctl(*fd, IOC_RESET, 0);
                libc::ioctl(*fd, IOC_ENABLE, 0);
            }
        }
    }

    fn stop(&self) -> Counts {
        let mut c = Counts::default();
        for fd in self.fds.iter().flatten() {
            unsafe { libc::ioctl(*fd, IOC_DISABLE, 0) };
        }
        for (i, fd) in self.fds.iter().enumerate() {
            let Some(fd) = fd else { continue };
            let mut buf = [0u64; 3];
            let n = unsafe { libc::read(*fd, buf.as_mut_ptr().cast(), 24) };
            if n != 24 {
                continue;
            }
            let [value, enabled, running] = buf;
            c.v[i] = if running == 0 {
                0
            } else if running < enabled {
                c.multiplexed = true;
                (value as u128 * enabled as u128 / running as u128) as u64
            } else {
                value
            };
        }
        c
    }
}

// ---------------------------------------------------------------------------
// samples
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Samples {
    wall_us: Vec<u64>,
    setup_us: Vec<u64>,
    run_us: Vec<u64>,
    call_cycles: Vec<u64>,
    guest_us: Vec<u64>,
    pmu: Vec<Counts>,
    lat_us: Vec<u64>,
}

fn median(v: &[u64]) -> u64 {
    let mut v = v.to_vec();
    v.sort_unstable();
    v.get(v.len() / 2).copied().unwrap_or(0)
}

fn pct(v: &[u64], p: usize) -> u64 {
    let mut v = v.to_vec();
    v.sort_unstable();
    if v.is_empty() {
        return 0;
    }
    v[((v.len() - 1) * p) / 100]
}

fn median_counts(v: &[Counts]) -> Counts {
    // Median run by cycles keeps the counters of one run together.
    let mut idx: Vec<usize> = (0..v.len()).collect();
    idx.sort_unstable_by_key(|&i| v[i].v[0]);
    idx.get(idx.len() / 2).map(|&i| v[i]).unwrap_or_default()
}

fn report(workload: &str, backend: UnikernelBackend, s: &Samples) {
    let c = median_counts(&s.pmu);
    let mut line = format!(
        "{workload:<10} {:<5} wall {:>9.3} ms",
        backend.name(),
        median(&s.wall_us) as f64 / 1000.0
    );
    if !s.setup_us.is_empty() {
        line += &format!(
            " | setup {:>6} us run {:>7} us",
            median(&s.setup_us),
            median(&s.run_us)
        );
    }
    if !s.call_cycles.is_empty() {
        line += &format!(" | call {:>12} cyc", median(&s.call_cycles));
    }
    if !s.guest_us.is_empty() {
        line += &format!(" | script {:>8.3} ms", median(&s.guest_us) as f64 / 1000.0);
    }
    if !s.lat_us.is_empty() {
        line += &format!(
            " | turn p50 {} us p99 {} us (n={})",
            pct(&s.lat_us, 50),
            pct(&s.lat_us, 99),
            s.lat_us.len()
        );
    }
    line += &format!(
        " | cycles {} insns {} IPC {:.2} | op cache {:.1}% (dec {} oc {} lb {}){}",
        c.v[0],
        c.v[1],
        c.ipc(),
        c.op_cache_pct(),
        c.v[2],
        c.v[3],
        c.v[4],
        if c.multiplexed { " [multiplexed]" } else { "" }
    );
    println!("{line}");
}

// ---------------------------------------------------------------------------
// setup
// ---------------------------------------------------------------------------

fn repo_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().unwrap().parent().unwrap().to_path_buf()
}

fn offscript_compile(cli: &Path, cache: &Path, name: &str, source: &str, link: bool) -> Result<Vec<u8>> {
    let src = cache.join(format!("{name}.js"));
    let out = cache.join(format!("{name}.wasm"));
    std::fs::write(&src, source)?;
    let mut cmd = std::process::Command::new(cli);
    cmd.env("XDG_CACHE_HOME", cache).arg("compile");
    if link {
        cmd.args(["--link", "runtime"]);
    }
    let res = cmd.arg(&src).arg("-o").arg(&out).output().context("running offscript compile")?;
    ensure!(
        res.status.success(),
        "offscript compile {name} failed:\n{}",
        String::from_utf8_lossy(&res.stderr)
    );
    Ok(std::fs::read(&out)?)
}

fn script_us(console: &str) -> Option<u64> {
    console
        .lines()
        .find_map(|l| l.strip_prefix("elapsed_ms="))
        .and_then(|v| v.trim().parse::<f64>().ok())
        .map(|ms| (ms * 1000.0) as u64)
}

struct Warm {
    kernel: UnikernelImage,
    l1: MaterializedSnapshot,
    unit: Vec<u8>,
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut rounds = 5usize;
    let mut only = vec!["js".to_owned(), "card".to_owned(), "warm".to_owned()];
    let mut backends = vec![UnikernelBackend::Kvm, UnikernelBackend::Ring];
    let mut warm_turns = 2000usize;
    let mut kvm_guest_pmu = false;
    let mut i = 0;
    while i < args.len() {
        let val = args.get(i + 1).cloned().unwrap_or_default();
        match args[i].as_str() {
            "--rounds" => rounds = val.parse()?,
            "--only" => only = val.split(',').map(str::to_owned).collect(),
            "--warm-turns" => warm_turns = val.parse()?,
            "--kvm-pmu" => {
                kvm_guest_pmu = match val.as_str() {
                    "guest" => true,
                    "all" => false,
                    other => bail!("--kvm-pmu takes all or guest, not {other}"),
                }
            }
            "--backends" => {
                backends = val
                    .split(',')
                    .map(|b| match b {
                        "kvm" => Ok(UnikernelBackend::Kvm),
                        "ring" => Ok(UnikernelBackend::Ring),
                        "ring-emu" => Ok(UnikernelBackend::RingEmu),
                        other => bail!("unknown backend {other}"),
                    })
                    .collect::<Result<_>>()?
            }
            other => bail!(
                "unknown argument {other}; usage: ring_bench [--rounds N] [--only js,card,warm] \
                 [--backends kvm,ring] [--warm-turns N] [--kvm-pmu all|guest]"
            ),
        }
        i += 2;
    }

    let root = repo_root();
    let cli = root.join("target/test262/offscript");
    let elf_path = root.join("target/x86_64-unknown-none/test262/offscript-unikernel");
    ensure!(cli.exists(), "missing {cli:?} (agent-cargo.sh build --bin offscript)");
    let elf = std::fs::read(&elf_path).with_context(|| format!("reading {elf_path:?}"))?;
    let cache = std::env::temp_dir().join(format!("offscript_ring_bench_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cache);
    std::fs::create_dir_all(&cache)?;
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(cache.clone());

    let pmu = Pmu::open(false);
    let kvm_pmu = kvm_guest_pmu.then(|| Pmu::open(true));
    let pmu_for = |b: UnikernelBackend| match &kvm_pmu {
        Some(guest) if b == UnikernelBackend::Kvm => guest,
        _ => &pmu,
    };
    match &kvm_pmu {
        Some(guest) => println!(
            "ring_bench: rounds={rounds} backends={backends:?} pmu: {}; kvm: {}",
            pmu.mode(),
            guest.mode()
        ),
        None => println!("ring_bench: rounds={rounds} backends={backends:?} pmu: {}", pmu.mode()),
    }
    let want = |w: &str| only.iter().any(|o| o == w);

    // The ring backend puts Slot 0 in a shared memfd, so each backend gets its
    // own image (loaded under that backend).
    let plain_kernel = |b: UnikernelBackend| {
        ring_backend::with_backend(b, || UnikernelImage::load_elf(&elf)).context("loading unikernel ELF")
    };

    if want("js") || want("card") {
        let mut jobs: Vec<(&str, Vec<u8>, RunRequest<'static>)> = Vec::new();
        if want("js") {
            let wasm = offscript_compile(&cli, &cache, "graph", JS_GRAPH_STRESS, false)?;
            let req = RunRequest {
                export_name: "wasi:cli/run@0.2.1#run",
                call_kind: CALL_OFFSCRIPT_RUN,
                gc_heap_initial_bytes: 2 << 20,
                slot3_size_bytes: 64 << 20,
                ..Default::default()
            };
            jobs.push(("js_graph", precompile_for_unikernel_with_gc_layout(&wasm, 2 << 20, true)?, req));
        }
        if want("card") {
            let req = RunRequest {
                export_name: "card_stress",
                call_kind: CALL_UNIT_TO_I32,
                gc_heap_initial_bytes: 2 << 20,
                slot3_size_bytes: 32 << 20,
                ..Default::default()
            };
            jobs.push((
                "card",
                precompile_for_unikernel_with_gc_layout(CARD_STRESS_WAT.as_bytes(), 2 << 20, true)?,
                req,
            ));
        }
        let kernels: Vec<UnikernelImage> = backends.iter().map(|&b| plain_kernel(b)).collect::<Result<_>>()?;
        for (name, cwasm, req) in &jobs {
            let mut samples: Vec<Samples> = backends.iter().map(|_| Samples::default()).collect();
            // One untimed warm-up per backend (page cache, THP, module caches).
            for round in 0..=rounds {
                for k in 0..backends.len() {
                    let bi = (k + round) % backends.len();
                    let b = backends[bi];
                    let (report, wall, counts) = ring_backend::with_backend(b, || -> Result<_> {
                        let kvm = ring_backend::open_kvm()?;
                        let t = Instant::now();
                        let pmu = pmu_for(b);
                        pmu.start();
                        let r = run_cwasm_once(&kvm, &kernels[bi], cwasm, req);
                        let counts = pmu.stop();
                        Ok((r?, t.elapsed(), counts))
                    })?;
                    ensure!(report.status == STATUS_OK, "{name} on {}: {}", b.name(), report.console);
                    match *name {
                        "card" => ensure!(report.result_i32() == CARD_STRESS_SUM, "card result {}", report.result_i32()),
                        _ => ensure!(
                            report.console.lines().next() == Some(JS_GRAPH_EXPECTED),
                            "js_graph on {}: {}",
                            b.name(),
                            report.console
                        ),
                    }
                    if round == 0 {
                        continue;
                    }
                    let s = &mut samples[bi];
                    s.wall_us.push(wall.as_micros() as u64);
                    s.setup_us.push(report.vm_setup_micros);
                    s.run_us.push(report.kvm_run_micros);
                    s.call_cycles.push(report.call_cycles);
                    s.guest_us.extend(script_us(&report.console));
                    s.pmu.push(counts);
                }
            }
            for (bi, &b) in backends.iter().enumerate() {
                report(name, b, &samples[bi]);
            }
        }
    }

    if want("warm") {
        // Runtime + RegExp engine in Slot 0, L0 base, tenant L1 (as density_bench).
        let unit_wasm = offscript_compile(&cli, &cache, "tenant", WARM_TENANT, true)?;
        let unit = precompile_for_unikernel(&unit_wasm, 2 << 20)?;
        let runtime_wasm = std::fs::read_dir(cache.join("offscript/runtimes"))?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .find(|p| {
                let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                n.starts_with("runtime-v") && n.contains("-script-") && n.ends_with(".wasm")
                    && !n.ends_with("-tier0-entry.wasm")
            })
            .context("finding the cached script runtime")?;
        let runtime_cwasm = precompile_for_unikernel(&std::fs::read(runtime_wasm)?, 2 << 20)?;
        let regex_cwasm = offscript_unikernel_vmm::precompile_aux_for_unikernel(&std::fs::read(root.join("src/regex_engine.wasm"))?, 2 << 20)?;
        let init_req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: 2 << 20,
            slot3_size_bytes: 16 << 20,
            ..Default::default()
        };
        let mut warm: Vec<Warm> = Vec::new();
        for &b in &backends {
            warm.push(ring_backend::with_backend(b, || -> Result<Warm> {
                let kvm = ring_backend::open_kvm()?;
                let kernel =
                    UnikernelImage::load_elf_with_slot0_blobs(&elf, Some(&runtime_cwasm), [Some(&regex_cwasm), None, None])?;
                let l0 = WarmVm::capture_l0_base(&kvm, &kernel, 16 << 20, 2 << 20)?;
                let l0_bytes = l0.to_bytes(true)?;
                let l0_sha = sha256_bytes(&l0_bytes);
                let l0 = SnapshotLayer::from_bytes(&l0_bytes)?;
                let l0_template = MaterializedSnapshot::from_layers(&l0, &[])?;
                let mut builder =
                    WarmVm::restore_from_layers(&kvm, &kernel, &l0_template, &[], Some(&unit), [11, 22, 33, 44], 1)?;
                let (l1, _) = builder.run_to_l1_checkpoint(&init_req, l0_sha, true)?;
                drop(builder);
                let l1 = MaterializedSnapshot::from_layers(&l0, &[&l1])?;
                Ok(Warm { kernel, l1, unit: unit.clone() })
            })?);
        }
        let resets = (warm_turns / 10).max(10);
        let mut stateful: Vec<Samples> = backends.iter().map(|_| Samples::default()).collect();
        let mut reset: Vec<Samples> = backends.iter().map(|_| Samples::default()).collect();
        for round in 0..=rounds {
            for k in 0..backends.len() {
                let bi = (k + round) % backends.len();
                let b = backends[bi];
                let w = &warm[bi];
                let pmu = pmu_for(b);
                ring_backend::with_backend(b, || -> Result<()> {
                    let kvm = ring_backend::open_kvm()?;
                    let mut vm =
                        WarmVm::restore_from_layers(&kvm, &w.kernel, &w.l1, &[], Some(&w.unit), [5, 6, 7, 8], 2)?;
                    // Turn 1 takes the restore faults; measure from turn 2.
                    let first = vm.serve_request(b"/api/v1/orders")?;
                    ensure!(first.response == "router:201:1", "{}: {:?}", b.name(), first.response);
                    let mut lat = Vec::with_capacity(warm_turns);
                    let t = Instant::now();
                    pmu.start();
                    for turn in 2..warm_turns + 2 {
                        let r = vm.serve_request(b"/api/v1/orders")?;
                        lat.push(r.kvm_run_micros);
                        if turn == warm_turns + 1 {
                            ensure!(r.response == format!("router:201:{turn}"), "{}: {:?}", b.name(), r.response);
                        }
                    }
                    let counts = pmu.stop();
                    let wall = t.elapsed();
                    if round > 0 {
                        let s = &mut stateful[bi];
                        s.wall_us.push(wall.as_micros() as u64);
                        s.lat_us.extend(lat);
                        s.pmu.push(counts);
                    }
                    let mut lat = Vec::with_capacity(resets);
                    let t = Instant::now();
                    pmu.start();
                    for n in 0..resets {
                        let t_turn = Instant::now();
                        vm.reset_to_template(&w.l1, [9, 10, 11, n as u64])?;
                        let r = vm.serve_request(b"/api/v1/orders")?;
                        lat.push(t_turn.elapsed().as_micros() as u64);
                        ensure!(r.response == "router:201:1", "{} after reset: {:?}", b.name(), r.response);
                    }
                    let counts = pmu.stop();
                    let wall = t.elapsed();
                    if round > 0 {
                        let s = &mut reset[bi];
                        s.wall_us.push(wall.as_micros() as u64);
                        s.lat_us.extend(lat);
                        s.pmu.push(counts);
                    }
                    Ok(())
                })?;
            }
        }
        for (bi, &b) in backends.iter().enumerate() {
            report("warm", b, &stateful[bi]);
        }
        for (bi, &b) in backends.iter().enumerate() {
            report("reset+req", b, &reset[bi]);
        }
    }
    Ok(())
}
