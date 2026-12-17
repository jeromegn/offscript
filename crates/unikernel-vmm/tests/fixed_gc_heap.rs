//! `Config::unikernel_fixed_gc_heap`: the GC heap at `0x0100_0000_0000` and the
//! generational card table at `0x8000_0000`, so compiled code materializes the
//! heap base as a constant and a card mark is `shr r, 9; mov byte [r], 1`
//! (`card_table_biased == 0`). See `docs/unikernel-fixed-gc-heap.md`.
//!
//! 1. Codegen: the fixed `.cwasm` bakes in `movabs r, 0x10000000000`, emits the
//!    two-instruction card mark, and has a smaller `.text` than the legacy
//!    (`vmctx`-loaded) layout for the same module.
//! 2. Ring 0: a Wasm GC old-to-young mutation + `array.copy` card stress and an
//!    ES2025 JS object-graph GC stress produce identical, verified results in
//!    both layouts (A/B on the same ELF via `FLAG_LEGACY_GC_LAYOUT`), with
//!    per-layout `call_cycles` medians for the benchmark in the doc.
//! 3. 2 MiB stage-1 pages for the lazily committed Wasm heap
//!    (`docs/unikernel-stage1-hugepages.md`): the guest lazy-memory self-test
//!    (`CALL_VM_SELFTEST`: PDE splits, unmap, remap, frame recycling), a
//!    stage-1 x stage-2 page-size ablation of the JS GC stress against host
//!    userspace, and the unchanged small-VM footprint.
//! 4. Guest/host JS throughput parity (`docs/unikernel-js-throughput-parity.md`):
//!    an ablation of the guest configuration levers (Offscript's GC heap
//!    policy via `FLAG_STOCK_GC_POLICY`, `Inlining::Yes` via
//!    `FLAG_NO_INLINING`, the initial GC heap, whole module vs `L0` + split
//!    `--link runtime` unit) against host `offscript run`.

use kvm_ioctls::Kvm;
use offscript_unikernel_vmm::ring_backend;
use object::read::elf::ElfFile64;
use object::{Endianness, Object, ObjectSection, ObjectSymbol};
use offscript_unikernel_abi::{
    CALL_OFFSCRIPT_RUN, CALL_UNIT_TO_I32, CALL_VM_SELFTEST, FLAG_DISABLE_STAGE1_2M,
    FLAG_LEGACY_GC_LAYOUT, FLAG_LEGACY_LINEAR_MEMORY, FLAG_NO_INLINING, FLAG_STOCK_GC_POLICY,
    STATUS_OK,
};
use offscript_unikernel_vmm::snapshot::{MaterializedSnapshot, WarmVm};
use offscript_unikernel_vmm::{
    HugepageMode, RunReport, RunRequest, Slot3Backing, UnikernelImage, precompile_for_unikernel_ab,
    precompile_for_unikernel_full, precompile_for_unikernel_with_gc_layout, run_cwasm_once,
    run_cwasm_once_with_slot3_backing,
};
use std::path::{Path, PathBuf};

const FIXED_GC_HEAP_BASE: u64 = 0x0000_0100_0000_0000;
const FIXED_LINEAR_MEMORY_BASE: u64 = 0x0000_0200_0000_0000;

/// Old-generation graph of 4096 nodes; 200 rounds store a fresh young node
/// into every old node (`struct.set` of a ref: one card mark each) and back,
/// then bulk-copy the 4096 old refs (`array.copy`: card range mark). Returns
/// `sum(round + i)` = 1_758_822_400, or a negative code on corruption.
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
    (local.set $i (i32.const 0))
    (loop $verify
      (local.set $n (ref.as_non_null (array.get $Nodes (local.get $old) (local.get $i))))
      (if (i32.ne (struct.get $Node $id (ref.as_non_null (struct.get $Node $next (local.get $n))))
                  (i32.add (i32.const 199) (local.get $i)))
        (then (return (i32.const -1))))
      (if (i32.eqz (ref.eq (array.get $Nodes (local.get $copy) (local.get $i)) (local.get $n)))
        (then (return (i32.const -2))))
      (if (i32.eqz (ref.eq (struct.get $Node $peer
                             (ref.as_non_null (struct.get $Node $next (local.get $n))))
                           (local.get $n)))
        (then (return (i32.const -3))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $verify (i32.lt_u (local.get $i) (i32.const 4096))))
    (local.get $sum)))
"#;

const CARD_STRESS_SUM: i32 = 1_758_822_400;

/// ES2025 JS: an 8192-node old-generation graph whose properties are pointed
/// at young objects every round across many minor and major collections
/// (binary-trees garbage), `copyWithin` / `splice` reference range copies,
/// `WeakMap` and `FinalizationRegistry`, then an integrity walk.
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

/// `40 * 4 * 8191 + 40 * (1024 + 0 + 2047)`, `2 * sum(0..8192)`, 8192 and
/// `sum(i) + 8192 * (39 + 4 + 36)`.
const JS_GRAPH_EXPECTED: &str = "fixed-gc: 1433400 67100672 8192 34197504";

fn workspace_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().unwrap().parent().unwrap().to_path_buf()
}

fn load_kernel() -> UnikernelImage {
    let root = workspace_root();
    for profile in ["test262", "release"] {
        let elf = root
            .join("target/x86_64-unknown-none")
            .join(profile)
            .join("offscript-unikernel");
        if let Ok(bytes) = std::fs::read(&elf) {
            return UnikernelImage::load_elf(&bytes).expect("load unikernel ELF");
        }
    }
    panic!("offscript-unikernel ELF not built; run build for x86_64-unknown-none first");
}

fn offscript_cli() -> PathBuf {
    let cli = workspace_root().join("target/test262/offscript");
    assert!(
        cli.exists(),
        "missing offscript CLI at {} (build with `./scripts/agent-cargo.sh build --bin offscript`)",
        cli.display()
    );
    cli
}

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("offscript_fixed_gc_{}_{name}", std::process::id()))
}

fn compile_js(name: &str, source: &str) -> Vec<u8> {
    compile_source(name, "js", source)
}

fn compile_source(name: &str, ext: &str, source: &str) -> Vec<u8> {
    let src = temp_path(&format!("{name}.{ext}"));
    let out = temp_path(&format!("{name}.wasm"));
    std::fs::write(&src, source).unwrap();
    let output = std::process::Command::new(offscript_cli())
        .arg("compile")
        .arg(&src)
        .arg("-o")
        .arg(&out)
        .output()
        .expect("invoking offscript compile");
    let _ = std::fs::remove_file(&src);
    assert!(
        output.status.success(),
        "offscript compile failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let wasm = std::fs::read(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    wasm
}

/// The `.text` bytes and the total size of the compiled Wasm functions
/// (`wasm[M]::function[N]` symbols; the section itself is page-rounded).
fn text_section(cwasm: &[u8]) -> (&[u8], usize) {
    let elf = ElfFile64::<Endianness>::parse(cwasm).expect("parsing .cwasm ELF");
    let text = elf.section_by_name(".text").expect(".cwasm has .text");
    let function_bytes = elf
        .symbols()
        .filter(|sym| {
            sym.name()
                .is_ok_and(|n| n.starts_with("wasm[") && n.contains("::function["))
        })
        .map(|sym| sym.size() as usize)
        .sum();
    (text.data().expect(".text data"), function_bytes)
}

/// `movabs r64, 0x10000000000` (`REX.W [+B] B8+r imm64`).
fn count_fixed_base_immediates(text: &[u8]) -> usize {
    let imm = FIXED_GC_HEAP_BASE.to_le_bytes();
    text.windows(10)
        .filter(|w| {
            (w[0] == 0x48 || w[0] == 0x49) && (0xb8..=0xbf).contains(&w[1]) && w[2..] == imm
        })
        .count()
}

/// The zero-bias card mark: `shr r64, 9` immediately followed by
/// `mov byte ptr [r64], 1` on the same register.
fn count_two_instruction_card_marks(text: &[u8]) -> usize {
    let mut count = 0;
    let mut i = 0;
    while i + 4 <= text.len() {
        let w = &text[i..];
        // REX.W (+B) C1 /5 ib
        if (w[0] == 0x48 || w[0] == 0x49) && w[1] == 0xc1 && (w[2] & 0xf8) == 0xe8 && w[3] == 9 {
            let ext = w[0] == 0x49;
            let reg = w[2] & 7;
            let rest = &text[i + 4..];
            let (rex_ok, rest) = match rest.first() {
                Some(0x41) if ext => (true, &rest[1..]),
                Some(_) if !ext => (true, rest),
                _ => (false, rest),
            };
            if rex_ok && rest.len() >= 4 && rest[0] == 0xc6 {
                let modrm = rest[1];
                let ok = match (modrm >> 6, modrm & 7) {
                    // [r]
                    (0, rm) if rm == reg && rm != 4 && rm != 5 => rest[2] == 1,
                    // [rsp/r12] via SIB 0x24
                    (0, 4) if reg == 4 => rest[2] == 0x24 && rest[3] == 1,
                    // [rbp/r13 + 0]
                    (1, 5) if reg == 5 => rest[2] == 0 && rest[3] == 1,
                    _ => false,
                };
                if ok && (modrm >> 3) & 7 == 0 {
                    count += 1;
                }
            }
        }
        i += 1;
    }
    count
}

struct CodegenStats {
    /// Bytes of compiled Wasm function bodies.
    text_bytes: usize,
    base_immediates: usize,
    card_marks: usize,
}

fn codegen_stats(
    name: &str,
    wasm: &[u8],
    gc_heap_bytes: u64,
    fixed: bool,
    inlining: bool,
) -> CodegenStats {
    let cwasm = precompile_for_unikernel_ab(wasm, gc_heap_bytes, fixed, inlining)
        .expect("precompiling for the unikernel");
    // `OFFSCRIPT_FIXED_GC_DUMP=DIR`: keep both `.cwasm`s for `objdump -d`.
    if let Some(dir) = std::env::var_os("OFFSCRIPT_FIXED_GC_DUMP") {
        let layout = if fixed { "fixed" } else { "legacy" };
        std::fs::write(
            Path::new(&dir).join(format!("{name}-{layout}.cwasm")),
            &cwasm,
        )
        .unwrap();
    }
    let (text, function_bytes) = text_section(&cwasm);
    assert!(function_bytes > 0, "no wasm function symbols in the .cwasm");
    CodegenStats {
        text_bytes: function_bytes,
        base_immediates: count_fixed_base_immediates(text),
        card_marks: count_two_instruction_card_marks(text),
    }
}

fn report_codegen(what: &str, fixed: &CodegenStats, legacy: &CodegenStats) {
    let delta = fixed.text_bytes as i64 - legacy.text_bytes as i64;
    eprintln!(
        "{what}: function code fixed={} B legacy={} B ({delta:+} B, {:+.2}%); \
         movabs 0x10000000000: fixed={} legacy={}; `shr 9; mov byte [r], 1`: fixed={} legacy={}",
        fixed.text_bytes,
        legacy.text_bytes,
        delta as f64 * 100.0 / legacy.text_bytes as f64,
        fixed.base_immediates,
        legacy.base_immediates,
        fixed.card_marks,
        legacy.card_marks,
    );
}

/// A materialized fixed base is a 10-byte `movabs` where the legacy layout
/// loads it with two 4-byte loads, while each card mark loses a load: about
/// size-neutral overall (`docs/unikernel-fixed-gc-heap.md`). Guards against
/// a regression such as constant folding one `movabs` per field offset
/// (+3.8% on the JS app). Tiny modules vary more with register allocation.
fn assert_code_size_within(fixed: &CodegenStats, legacy: &CodegenStats, percent: usize) {
    assert!(
        fixed.text_bytes * 100 <= legacy.text_bytes * (100 + percent),
        "fixed GC heap code grew more than {percent}%: {} vs {} B",
        fixed.text_bytes,
        legacy.text_bytes
    );
}

#[test]
fn fixed_gc_heap_codegen_bakes_constant_base_and_zero_bias_card_marks() {
    let wat = CARD_STRESS_WAT.as_bytes();
    let fixed = codegen_stats("card_stress", wat, 2 << 20, true, true);
    let legacy = codegen_stats("card_stress", wat, 2 << 20, false, true);
    report_codegen("Wasm GC card stress", &fixed, &legacy);
    assert!(
        fixed.base_immediates > 0,
        "fixed GC heap base must be an immediate"
    );
    assert_eq!(legacy.base_immediates, 0);
    // Two `struct.set`s of a reference in the hot loop.
    assert!(fixed.card_marks >= 2, "zero-bias card marks missing");
    assert_eq!(legacy.card_marks, 0);
    assert_code_size_within(&fixed, &legacy, 8);

    let wasm = compile_js("codegen", JS_GRAPH_STRESS);
    // Without inlining, the fixed layout is about size-neutral (+0.14%).
    // With `Inlining::Yes` (the default), every inlined copy of a runtime
    // helper materializes the base with its own 10-byte `movabs` where the
    // legacy layout loads it from `vmctx`: +2.2% on this app
    // (docs/unikernel-js-throughput-parity.md).
    for (inlining, percent) in [(false, 1), (true, 3)] {
        let fixed = codegen_stats("js_graph", &wasm, 2 << 20, true, inlining);
        let legacy = codegen_stats("js_graph", &wasm, 2 << 20, false, inlining);
        report_codegen(
            &format!("ES2025 JS whole-module app (inlining={inlining})"),
            &fixed,
            &legacy,
        );
        assert!(fixed.base_immediates > 0);
        assert_eq!(legacy.base_immediates, 0);
        assert!(fixed.card_marks > 0);
        assert_eq!(legacy.card_marks, 0);
        assert_code_size_within(&fixed, &legacy, percent);
    }
}

fn run_layout(
    kvm: &Kvm,
    kernel: &UnikernelImage,
    cwasm: &[u8],
    req: &RunRequest<'_>,
    fixed: bool,
) -> RunReport {
    let req = RunRequest {
        extra_flags: if fixed { 0 } else { FLAG_LEGACY_GC_LAYOUT },
        ..*req
    };
    let report = run_cwasm_once(kvm, kernel, cwasm, &req).expect("running microVM");
    assert_eq!(
        report.status, STATUS_OK,
        "fixed={fixed} console: {}",
        report.console
    );
    assert_eq!(report.exits, 1, "fixed={fixed}: GC must stay in Ring 0");
    report
}

fn median(mut v: Vec<u64>) -> u64 {
    v.sort_unstable();
    v[v.len() / 2]
}

/// Per-layout medians over the A/B runs.
#[derive(Clone, Copy)]
struct LayoutMedians {
    call_cycles: u64,
    dirty_kib: u64,
    demand_commits: u64,
}

/// Alternate fixed/legacy runs (`rounds` each) and return the medians for
/// `[fixed, legacy]`, checking every run with `check`.
fn ab_medians(
    kvm: &Kvm,
    kernel: &UnikernelImage,
    wasm: &[u8],
    req: &RunRequest<'_>,
    rounds: usize,
    mut check: impl FnMut(bool, &RunReport),
) -> [LayoutMedians; 2] {
    let fixed_cwasm =
        precompile_for_unikernel_with_gc_layout(wasm, req.gc_heap_initial_bytes, true).unwrap();
    let legacy_cwasm =
        precompile_for_unikernel_with_gc_layout(wasm, req.gc_heap_initial_bytes, false).unwrap();
    let mut samples: [[Vec<u64>; 3]; 2] = Default::default();
    for round in 0..rounds {
        let order = if round % 2 == 0 {
            [true, false]
        } else {
            [false, true]
        };
        for fixed in order {
            let cwasm = if fixed { &fixed_cwasm } else { &legacy_cwasm };
            let report = run_layout(kvm, kernel, cwasm, req, fixed);
            check(fixed, &report);
            let s = &mut samples[usize::from(!fixed)];
            s[0].push(report.call_cycles);
            s[1].push(report.dirty_slot3_pages as u64 * 4);
            s[2].push(u64::from(report.demand_commits));
        }
    }
    samples.map(|[cycles, dirty, commits]| LayoutMedians {
        call_cycles: median(cycles),
        dirty_kib: median(dirty),
        demand_commits: median(commits),
    })
}

fn report_ab(what: &str, [fixed, legacy]: [LayoutMedians; 2]) {
    eprintln!(
        "{what}: call_cycles median fixed={} legacy={} ({:+.2}%); dirty Slot 3 fixed={} KiB \
         legacy={} KiB; demand #PFs fixed={} legacy={}",
        fixed.call_cycles,
        legacy.call_cycles,
        (fixed.call_cycles as f64 - legacy.call_cycles as f64) * 100.0 / legacy.call_cycles as f64,
        fixed.dirty_kib,
        legacy.dirty_kib,
        fixed.demand_commits,
        legacy.demand_commits,
    );
}

#[test]
fn kvm_fixed_gc_heap_wasm_gc_card_stress_parity_and_ab_cycles() {
    let kvm = ring_backend::open_kvm().expect("opening /dev/kvm");
    let kernel = load_kernel();
    let req = RunRequest {
        export_name: "card_stress",
        call_kind: CALL_UNIT_TO_I32,
        gc_heap_initial_bytes: 2 << 20,
        slot3_size_bytes: 32 << 20,
        ..Default::default()
    };
    let medians = ab_medians(
        &kvm,
        &kernel,
        CARD_STRESS_WAT.as_bytes(),
        &req,
        7,
        |fixed, r| {
            assert_eq!(r.result_i32(), CARD_STRESS_SUM, "fixed={fixed}: {r:#?}");
        },
    );
    report_ab(
        "Wasm GC card stress (200 x 4096 old->young stores + array.copy)",
        medians,
    );
}

/// The result line and the script's own `elapsed_ms` (fractional in the
/// guest, whose `Date.now()` is TSC-based), in microseconds.
fn js_report_line(console: &str) -> (&str, Option<u64>) {
    let mut lines = console.lines();
    let first = lines.next().unwrap_or("");
    let us = lines
        .find_map(|l| l.strip_prefix("elapsed_ms="))
        .and_then(|v| v.trim().parse::<f64>().ok())
        .map(|ms| (ms * 1000.0) as u64);
    (first, us)
}

#[test]
fn kvm_fixed_gc_heap_js_object_graph_gc_stress_parity_and_ab() {
    let kvm = ring_backend::open_kvm().expect("opening /dev/kvm");
    let kernel = load_kernel();
    let wasm = compile_js("graph", JS_GRAPH_STRESS);
    let req = RunRequest {
        export_name: "wasi:cli/run@0.2.1#run",
        call_kind: CALL_OFFSCRIPT_RUN,
        gc_heap_initial_bytes: 2 << 20,
        slot3_size_bytes: 64 << 20,
        ..Default::default()
    };
    let mut guest_ms = [Vec::new(), Vec::new()];
    let medians = ab_medians(&kvm, &kernel, &wasm, &req, 5, |fixed, r| {
        assert_eq!(r.result_i32(), 0, "fixed={fixed}: {}", r.console);
        let (line, ms) = js_report_line(&r.console);
        assert_eq!(line, JS_GRAPH_EXPECTED, "fixed={fixed}");
        assert!(
            ms.is_some(),
            "fixed={fixed}: no elapsed_ms in {:?}",
            r.console
        );
        guest_ms[usize::from(!fixed)].extend(ms);
    });
    report_ab("ES2025 JS object graph + GC stress", medians);
    eprintln!(
        "ES2025 JS object graph + GC stress: in-script elapsed median fixed={} us legacy={} us",
        median(guest_ms[0].clone()),
        median(guest_ms[1].clone())
    );

    // Host userspace `offscript run` of the same script, for reference.
    let src = temp_path("graph_host.js");
    std::fs::write(&src, JS_GRAPH_STRESS).unwrap();
    let mut host_ms = Vec::new();
    for _ in 0..5 {
        let out = std::process::Command::new(offscript_cli())
            .arg("run")
            .arg(&src)
            .output()
            .expect("offscript run");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let (line, ms) = js_report_line(&stdout);
        assert_eq!(line, JS_GRAPH_EXPECTED, "host userspace output parity");
        host_ms.extend(ms);
    }
    let _ = std::fs::remove_file(Path::new(&src));
    eprintln!(
        "ES2025 JS object graph + GC stress: host userspace `offscript run` in-script elapsed median={} us",
        median(host_ms)
    );
}

/// The small-footprint case of `kvm_executes_real_offscript_native_typescript`
/// (`examples/loop.ts`): what the fixed layout costs in page-table frames.
#[test]
fn kvm_fixed_gc_heap_native_typescript_footprint_ab() {
    let kvm = ring_backend::open_kvm().expect("opening /dev/kvm");
    let kernel = load_kernel();
    let source = std::fs::read_to_string(workspace_root().join("examples/loop.ts")).unwrap();
    let wasm = compile_source("loop", "ts", &source);
    let req = RunRequest {
        export_name: "wasi:cli/run@0.2.1#run",
        call_kind: CALL_OFFSCRIPT_RUN,
        gc_heap_initial_bytes: 512 << 10,
        slot3_size_bytes: 4 << 20,
        ..Default::default()
    };
    let medians = ab_medians(&kvm, &kernel, &wasm, &req, 3, |fixed, r| {
        assert_eq!(r.console, "loop: 100\n", "fixed={fixed}");
    });
    report_ab("Native TS examples/loop.ts", medians);
}

/// The same runtime path on host Linux (`Mmap::new_at` with an `mmap` hint):
/// a fixed-heap `Store` runs the card stress at `0x0100_0000_0000`, a second
/// live fixed heap is rejected, and dropping the first frees the address.
#[test]
fn host_fixed_gc_heap_store_runs_rejects_overlap_and_remaps_after_drop() {
    use wasmtime::{Collector, Config, Engine, Instance, Module, Store};

    let mut config = Config::new();
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .collector(Collector::Generational)
        .gc_heap_initial_size(2 << 20)
        .gc_heap_reservation(4 << 30)
        .gc_heap_guard_size(2 << 30)
        .gc_heap_reservation_for_growth(2 << 20)
        .unikernel_fixed_gc_heap(true);
    let engine = Engine::new(&config).expect("fixed-heap host engine");
    let module = Module::new(&engine, CARD_STRESS_WAT).expect("compiling card stress");

    let run = |store: &mut Store<()>| -> wasmtime::Result<i32> {
        let instance = Instance::new(&mut *store, &module, &[])?;
        let f = instance.get_typed_func::<(), i32>(&mut *store, "card_stress")?;
        f.call(&mut *store, ())
    };

    let mut first = Store::new(&engine, ());
    assert_eq!(run(&mut first).expect("first fixed heap"), CARD_STRESS_SUM);

    let mut second = Store::new(&engine, ());
    let err = run(&mut second).expect_err("a second live fixed GC heap must fail");
    eprintln!("second live fixed GC heap: {err:#}");
    drop(second);

    drop(first);
    let mut third = Store::new(&engine, ());
    assert_eq!(
        run(&mut third).expect("fixed heap after drop"),
        CARD_STRESS_SUM
    );
}

// ---------------------------------------------------------------------------
// Stage-1 2 MiB guest PDEs x stage-2 host THP (`docs/unikernel-stage1-hugepages.md`)
// ---------------------------------------------------------------------------

/// The guest's lazy-memory self-test (`CALL_VM_SELFTEST`): 2 MiB stage-1
/// commits, PDE splits on partial `mprotect` / `mmap_remap`, in-place
/// whole-window `mprotect`, 2 MiB frame recycling on `munmap`, page-table
/// reclaim, and a recreated mapping reusing the zeroed recycled frame. Runs
/// with 2 MiB promotion on (default) and off (`FLAG_DISABLE_STAGE1_2M`), on
/// both host Slot 3 backings.
#[test]
fn kvm_stage1_2m_lazy_memory_selftest_split_unmap_remap_recycle() {
    let kvm = ring_backend::open_kvm().expect("opening /dev/kvm");
    let kernel = load_kernel();
    for (backing, backing_name) in [
        (HugepageMode::SharedSlot0Only.oneshot_slot3_backing(), "4k+log"),
        (Slot3Backing::PRIVATE_2M_LAZY, "2m-lazy"),
    ] {
        for disable in [false, true] {
            let req = RunRequest {
                call_kind: CALL_VM_SELFTEST,
                slot3_size_bytes: 32 << 20,
                extra_flags: if disable { FLAG_DISABLE_STAGE1_2M } else { 0 },
                ..Default::default()
            };
            let report = run_cwasm_once_with_slot3_backing(&kvm, &kernel, &[0u8; 64], &req, backing)
                .expect("running self-test microVM");
            eprintln!(
                "vm self-test (stage-1 2M={}, stage-2 {backing_name}): {}",
                !disable,
                report.console.trim()
            );
            assert_eq!(report.status, STATUS_OK, "{}", report.console);
            assert_eq!(report.result_i32(), 0, "{}", report.console);
            assert!(report.console.contains("vm self-test ok"), "{}", report.console);
            assert_eq!(report.exits, 1);
        }
    }
}

/// One arm of the stage-1 x stage-2 ablation.
struct PagingArm {
    name: &'static str,
    stage1_2m: bool,
    backing: Slot3Backing,
}

#[derive(Default)]
struct ArmSamples {
    elapsed_us: Vec<u64>,
    setup_us: Vec<u64>,
    kvm_run_us: Vec<u64>,
    call_cycles: Vec<u64>,
    demand_commits: Vec<u64>,
    pages_4k: Vec<u64>,
    pages_2m: Vec<u64>,
    dirty_kib: Vec<u64>,
    hwm_kib: Vec<u64>,
}

/// `JS_GRAPH_STRESS` under every combination of guest stage-1 page size
/// (`FLAG_DISABLE_STAGE1_2M`) and host Slot 3 backing (4 KiB + dirty log, the
/// one-shot default, vs private 2 MiB THP without dirty log, lazy and
/// prefaulted), plus host userspace `offscript run`. Arms rotate each round.
#[test]
fn kvm_stage1_x_stage2_hugepage_ablation_js_graph_stress() {
    let kvm = ring_backend::open_kvm().expect("opening /dev/kvm");
    // The CPL3 ring has no stage 2: its rows report 0 S2 leaves, and the
    // dirty-log stage-2 assertion below is KVM-only.
    let ring = ring_backend::selected_backend().expect("backend").is_ring();
    let kernel = load_kernel();
    let wasm = compile_js("graph_paging", JS_GRAPH_STRESS);
    let req = RunRequest {
        export_name: "wasi:cli/run@0.2.1#run",
        call_kind: CALL_OFFSCRIPT_RUN,
        gc_heap_initial_bytes: 2 << 20,
        slot3_size_bytes: 64 << 20,
        collect_stage2_stats: true,
        ..Default::default()
    };
    let cwasm = precompile_for_unikernel_with_gc_layout(&wasm, req.gc_heap_initial_bytes, true)
        .expect("precompiling JS graph stress");
    let log_4k = HugepageMode::SharedSlot0Only.oneshot_slot3_backing();
    let arms = [
        PagingArm { name: "S1 4K x S2 4K+log", stage1_2m: false, backing: log_4k },
        PagingArm { name: "S1 2M x S2 4K+log", stage1_2m: true, backing: log_4k },
        PagingArm { name: "S1 4K x S2 2M lazy", stage1_2m: false, backing: Slot3Backing::PRIVATE_2M_LAZY },
        PagingArm { name: "S1 2M x S2 2M lazy", stage1_2m: true, backing: Slot3Backing::PRIVATE_2M_LAZY },
        PagingArm { name: "S1 2M x S2 2M prefault", stage1_2m: true, backing: Slot3Backing::PRIVATE_2M },
    ];
    let rounds: usize = std::env::var("OFFSCRIPT_PAGING_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let mut samples: Vec<ArmSamples> = arms.iter().map(|_| ArmSamples::default()).collect();
    for round in 0..rounds {
        for k in 0..arms.len() {
            let i = (k + round) % arms.len();
            let arm = &arms[i];
            let req = RunRequest {
                extra_flags: if arm.stage1_2m { 0 } else { FLAG_DISABLE_STAGE1_2M },
                ..req
            };
            let r = run_cwasm_once_with_slot3_backing(&kvm, &kernel, &cwasm, &req, arm.backing)
                .expect("running microVM");
            assert_eq!(r.status, STATUS_OK, "{}: {}", arm.name, r.console);
            assert_eq!(r.result_i32(), 0, "{}: {}", arm.name, r.console);
            assert_eq!(r.exits, 1, "{}: GC must stay in Ring 0", arm.name);
            let (line, us) = js_report_line(&r.console);
            assert_eq!(line, JS_GRAPH_EXPECTED, "{}", arm.name);
            let st2 = if ring {
                Default::default()
            } else {
                r.stage2_pages.expect("KVM stats fd pages_{4k,2m}")
            };
            let s = &mut samples[i];
            s.elapsed_us.push(us.expect("elapsed_ms"));
            s.setup_us.push(r.vm_setup_micros);
            s.kvm_run_us.push(r.kvm_run_micros);
            s.call_cycles.push(r.call_cycles);
            s.demand_commits.push(u64::from(r.demand_commits));
            s.pages_4k.push(st2.pages_4k);
            s.pages_2m.push(st2.pages_2m);
            s.dirty_kib.push(r.dirty_slot3_pages as u64 * 4);
            s.hwm_kib.push(r.guest_heap_hwm_bytes >> 10);
        }
    }

    let src = temp_path("graph_paging_host.js");
    std::fs::write(&src, JS_GRAPH_STRESS).unwrap();
    let mut host_us = Vec::new();
    for _ in 0..rounds {
        let out = std::process::Command::new(offscript_cli())
            .arg("run")
            .arg(&src)
            .output()
            .expect("offscript run");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let (line, us) = js_report_line(&stdout);
        assert_eq!(line, JS_GRAPH_EXPECTED, "host userspace output parity");
        host_us.extend(us);
    }
    let _ = std::fs::remove_file(Path::new(&src));

    eprintln!(
        "JS_GRAPH_STRESS stage-1 x stage-2 ablation ({rounds} rounds, medians):\n\
         {:<24} {:>10} {:>9} {:>10} {:>13} {:>7} {:>8} {:>8} {:>9} {:>8}",
        "arm", "script us", "setup us", "kvm_run us", "call_cycles", "#PFs", "S2 4K", "S2 2M", "dirty KiB", "hwm KiB"
    );
    let med = |v: &Vec<u64>| median(v.clone());
    for (arm, s) in arms.iter().zip(&samples) {
        eprintln!(
            "{:<24} {:>10} {:>9} {:>10} {:>13} {:>7} {:>8} {:>8} {:>9} {:>8}",
            arm.name,
            med(&s.elapsed_us),
            med(&s.setup_us),
            med(&s.kvm_run_us),
            med(&s.call_cycles),
            med(&s.demand_commits),
            med(&s.pages_4k),
            med(&s.pages_2m),
            med(&s.dirty_kib),
            med(&s.hwm_kib),
        );
    }
    eprintln!("{:<24} {:>10}", "host `offscript run`", median(host_us));

    // Promotion turns the GC heap's 4 KiB faults into 2 MiB ones, whatever
    // the host backing. Under Wasmtime's stock policy (heap doubling from
    // 2 MiB: 4,166 -> 78 faults) every heap size is a 2 MiB multiple; under
    // Offscript's policy (grow to 3x the live set) each growth leaves its
    // last, partially covered window at 4 KiB: 3,509 -> 1,976
    // (docs/unikernel-js-throughput-parity.md).
    for (four_k, two_m) in [(0, 1), (2, 3)] {
        let (pf_4k, pf_2m) = (med(&samples[four_k].demand_commits), med(&samples[two_m].demand_commits));
        assert!(
            pf_2m * 3 < pf_4k * 2,
            "{} #PFs={pf_2m} vs {} #PFs={pf_4k}",
            arms[two_m].name,
            arms[four_k].name
        );
    }
    // Dirty logging keeps every Slot 3 stage-2 leaf at 4 KiB.
    if !ring {
        assert_eq!(med(&samples[1].pages_2m), med(&samples[0].pages_2m));
    }
}

/// The small-VM case (`examples/loop.ts`, 512 KiB GC heap, 4 MiB Slot 3):
/// no VMA covers a whole 2 MiB window, so stage-1 promotion must leave the
/// fault count, the dirty footprint and the Slot 3 high-watermark unchanged.
#[test]
fn kvm_stage1_2m_small_vm_footprint_unchanged() {
    let kvm = ring_backend::open_kvm().expect("opening /dev/kvm");
    let kernel = load_kernel();
    let source = std::fs::read_to_string(workspace_root().join("examples/loop.ts")).unwrap();
    let wasm = compile_source("loop_paging", "ts", &source);
    let req = RunRequest {
        export_name: "wasi:cli/run@0.2.1#run",
        call_kind: CALL_OFFSCRIPT_RUN,
        gc_heap_initial_bytes: 512 << 10,
        slot3_size_bytes: 4 << 20,
        ..Default::default()
    };
    let cwasm = precompile_for_unikernel_with_gc_layout(&wasm, req.gc_heap_initial_bytes, true)
        .unwrap();
    let mut rows = Vec::new();
    for disable in [true, false] {
        let req = RunRequest {
            extra_flags: if disable { FLAG_DISABLE_STAGE1_2M } else { 0 },
            ..req
        };
        let r = run_cwasm_once(&kvm, &kernel, &cwasm, &req).expect("running loop.ts");
        assert_eq!(r.console, "loop: 100\n");
        eprintln!(
            "Native TS loop.ts stage-1 2M={}: dirty Slot 3={} KiB, #PFs={}, hwm={} KiB",
            !disable,
            r.dirty_slot3_pages * 4,
            r.demand_commits,
            r.guest_heap_hwm_bytes >> 10
        );
        rows.push((r.dirty_slot3_pages, r.demand_commits, r.guest_heap_hwm_bytes));
    }
    assert_eq!(rows[0], rows[1], "stage-1 2M changed the small-VM footprint");
}

/// An `L0` snapshot of the shared `--link runtime` runtime, as
/// `offscript vm prewarm` builds it, for one initial GC heap size.
struct L0Fixture {
    kernel: UnikernelImage,
    template: MaterializedSnapshot,
    l0_zstd_bytes: usize,
    runtime_cwasm_bytes: usize,
}

/// The cached `runtime-*-script-*.wasm` and `JS_GRAPH_STRESS` as a split
/// `--link runtime` unit (what `offscript run` executes on the host).
fn compile_runtime_and_split_unit() -> (Vec<u8>, Vec<u8>) {
    let cache = temp_path("xdg_cache");
    std::fs::create_dir_all(&cache).unwrap();
    let src = cache.join("graph_split.js");
    let out = cache.join("graph_split.wasm");
    std::fs::write(&src, JS_GRAPH_STRESS).unwrap();
    let output = std::process::Command::new(offscript_cli())
        .env("XDG_CACHE_HOME", &cache)
        .args(["compile", "--link", "runtime"])
        .arg(&src)
        .arg("-o")
        .arg(&out)
        .output()
        .expect("offscript compile --link runtime");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let unit = std::fs::read(&out).unwrap();
    let runtime = std::fs::read_dir(cache.join("offscript/runtimes"))
        .expect("cached runtimes")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            name.starts_with("runtime-")
                && name.contains("-script-")
                && name.ends_with(".wasm")
                && !name.ends_with("-tier0-entry.wasm")
        })
        .map(|p| std::fs::read(p).unwrap())
        .expect("cached runtime-*-script-*.wasm");
    let _ = std::fs::remove_dir_all(&cache);
    (runtime, unit)
}

fn l0_fixture(kvm: &Kvm, runtime_wasm: &[u8], gc_heap: u64, slot3: usize) -> L0Fixture {
    let elf = std::fs::read(
        workspace_root().join("target/x86_64-unknown-none/test262/offscript-unikernel"),
    )
    .expect("unikernel ELF");
    let regex = std::fs::read(workspace_root().join("src/regex_engine.wasm")).unwrap();
    let runtime_cwasm = precompile_for_unikernel_ab(runtime_wasm, gc_heap, true, true).unwrap();
    let regex_cwasm =
        offscript_unikernel_vmm::precompile_aux_for_unikernel(&regex, gc_heap).unwrap();
    let kernel = UnikernelImage::load_elf_with_slot0_blobs(
        &elf,
        Some(&runtime_cwasm),
        [Some(&regex_cwasm), None, None],
    )
    .unwrap();
    let layer = WarmVm::capture_l0_base(kvm, &kernel, slot3, gc_heap).expect("capturing L0");
    let zstd = layer.to_bytes(true).unwrap();
    let template = MaterializedSnapshot::from_layers(&layer, &[]).unwrap();
    L0Fixture {
        kernel,
        template,
        l0_zstd_bytes: zstd.len(),
        runtime_cwasm_bytes: runtime_cwasm.len(),
    }
}

/// How one ablation arm runs `JS_GRAPH_STRESS`.
enum ParityRun {
    /// Whole-program `offscript compile` module, one-shot microVM on a
    /// private lazily faulted 2 MiB Slot 3 (`offscript vm run x.wasm`).
    OneShot { cwasm: usize, gc_heap: u64, flags: u32 },
    /// Split `--link runtime` unit on an `L0` restore (`offscript vm run x.js`).
    L0 { l0: usize, unit: usize, gc_heap: u64, mode: HugepageMode },
    /// Host userspace `offscript run --gc-heap-mib N`.
    Host { gc_heap_mib: u64 },
}

/// `JS_GRAPH_STRESS`: the guest/host gap one configuration lever at a time
/// (docs/unikernel-js-throughput-parity.md). Each arm adds one lever to the
/// previous: Offscript's GC heap policy, `Inlining::Yes`, the 16 MiB initial
/// GC heap of `offscript run`, then the split `--link runtime` unit on an
/// `L0` restore. Arms rotate every round; `OFFSCRIPT_PARITY_ROUNDS` (default
/// 5) sets the rounds.
#[test]
fn kvm_js_throughput_parity_ablation() {
    let kvm = ring_backend::open_kvm().expect("opening /dev/kvm");
    let kernel = load_kernel();
    let whole = compile_js("graph_parity", JS_GRAPH_STRESS);
    let (runtime_wasm, unit_wasm) = compile_runtime_and_split_unit();
    const MIB2: u64 = 2 << 20;
    const MIB16: u64 = 16 << 20;
    let slot3 = 64 << 20;

    let t = std::time::Instant::now();
    let whole_no_inline = precompile_for_unikernel_ab(&whole, MIB2, true, false).unwrap();
    let whole_no_inline_ms = t.elapsed().as_millis();
    let t = std::time::Instant::now();
    let whole_inline = precompile_for_unikernel_ab(&whole, MIB2, true, true).unwrap();
    let whole_inline_ms = t.elapsed().as_millis();
    let whole_inline_16 = precompile_for_unikernel_ab(&whole, MIB16, true, true).unwrap();
    let cwasms = [whole_no_inline, whole_inline, whole_inline_16];
    // `OFFSCRIPT_FIXED_GC_DUMP=DIR`: keep the 16 MiB whole-module `.cwasm` to
    // symbolize guest `perf kvm --guest` samples (Slot 1 = `SLOT1_GPA` + offset).
    if let Some(dir) = std::env::var_os("OFFSCRIPT_FIXED_GC_DUMP") {
        std::fs::write(Path::new(&dir).join("graph-parity-16m.cwasm"), &cwasms[2]).unwrap();
    }
    let units = [
        precompile_for_unikernel_ab(&unit_wasm, MIB2, true, true).unwrap(),
        precompile_for_unikernel_ab(&unit_wasm, MIB16, true, true).unwrap(),
    ];
    let t = std::time::Instant::now();
    let runtime_no_inline = precompile_for_unikernel_ab(&runtime_wasm, MIB2, true, false).unwrap();
    let runtime_no_inline_ms = t.elapsed().as_millis();
    let t = std::time::Instant::now();
    let runtime_inline = precompile_for_unikernel_ab(&runtime_wasm, MIB2, true, true).unwrap();
    let runtime_inline_ms = t.elapsed().as_millis();
    eprintln!(
        "precompile (x86_64-unknown-none): whole graph.wasm {} B -> .cwasm Inlining::No {} B \
         ({whole_no_inline_ms} ms) / Yes {} B ({whole_inline_ms} ms); runtime.wasm {} B -> \
         .cwasm No {} B ({runtime_no_inline_ms} ms) / Yes {} B ({runtime_inline_ms} ms); split \
         unit {} B -> .cwasm {} B",
        whole.len(),
        cwasms[0].len(),
        cwasms[1].len(),
        runtime_wasm.len(),
        runtime_no_inline.len(),
        runtime_inline.len(),
        unit_wasm.len(),
        units[0].len(),
    );
    drop((runtime_no_inline, runtime_inline));
    let arms: [(&str, ParityRun); 13] = [
        ("0 baseline (2M, no inl, stock GC)", ParityRun::OneShot {
            cwasm: 0, gc_heap: MIB2, flags: FLAG_NO_INLINING | FLAG_STOCK_GC_POLICY }),
        ("1 + GC policy 33%/40%", ParityRun::OneShot {
            cwasm: 0, gc_heap: MIB2, flags: FLAG_NO_INLINING }),
        ("1' + inlining only", ParityRun::OneShot {
            cwasm: 1, gc_heap: MIB2, flags: FLAG_STOCK_GC_POLICY }),
        ("2 + Inlining::Yes", ParityRun::OneShot { cwasm: 1, gc_heap: MIB2, flags: 0 }),
        ("3 + 16 MiB initial heap", ParityRun::OneShot { cwasm: 2, gc_heap: MIB16, flags: 0 }),
        ("3' 16 MiB, inlining, stock GC", ParityRun::OneShot {
            cwasm: 2, gc_heap: MIB16, flags: FLAG_STOCK_GC_POLICY }),
        ("4 L0+unit 16M CoW", ParityRun::L0 {
            l0: 1, unit: 1, gc_heap: MIB16, mode: HugepageMode::SharedSlot0Only }),
        ("4 L0+unit 16M Full2M", ParityRun::L0 {
            l0: 1, unit: 1, gc_heap: MIB16, mode: HugepageMode::FullCompute2M }),
        ("4 L0+unit 2M CoW", ParityRun::L0 {
            l0: 0, unit: 0, gc_heap: MIB2, mode: HugepageMode::SharedSlot0Only }),
        ("4 L0+unit 2M Full2M", ParityRun::L0 {
            l0: 0, unit: 0, gc_heap: MIB2, mode: HugepageMode::FullCompute2M }),
        ("host run --gc-heap-mib 16", ParityRun::Host { gc_heap_mib: 16 }),
        ("host run --gc-heap-mib 2", ParityRun::Host { gc_heap_mib: 2 }),
        ("host run (default)", ParityRun::Host { gc_heap_mib: 0 }),
    ];
    // `OFFSCRIPT_PARITY_ARMS=3,5`: only these arms (e.g. under `perf stat`,
    // or arms 0-1 on an ELF that predates `FLAG_NO_INLINING`).
    let selected: Option<Vec<usize>> = std::env::var("OFFSCRIPT_PARITY_ARMS")
        .ok()
        .map(|v| v.split(',').filter_map(|i| i.trim().parse().ok()).collect());
    let wants_l0 = arms.iter().enumerate().any(|(i, (_, arm))| {
        matches!(arm, ParityRun::L0 { .. }) && selected.as_ref().is_none_or(|s| s.contains(&i))
    });
    let l0s: Vec<L0Fixture> = if wants_l0 {
        vec![
            l0_fixture(&kvm, &runtime_wasm, MIB2, slot3),
            l0_fixture(&kvm, &runtime_wasm, MIB16, slot3),
        ]
    } else {
        Vec::new()
    };
    for (l0, heap) in l0s.iter().zip(["2 MiB", "16 MiB"]) {
        eprintln!(
            "L0 ({heap} initial GC heap): es2025-base.snap {} B zstd, runtime.cwasm {} B",
            l0.l0_zstd_bytes, l0.runtime_cwasm_bytes
        );
    }

    let host_src = temp_path("graph_parity_host.js");
    std::fs::write(&host_src, JS_GRAPH_STRESS).unwrap();
    let rounds: usize = std::env::var("OFFSCRIPT_PARITY_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let req = RunRequest {
        export_name: "wasi:cli/run@0.2.1#run",
        call_kind: CALL_OFFSCRIPT_RUN,
        slot3_size_bytes: slot3,
        ..Default::default()
    };
    // [script us, kvm_run us, Slot 3 frame high-water KiB, dirty Slot 3 KiB]
    let mut samples: Vec<[Vec<u64>; 4]> = arms.iter().map(|_| Default::default()).collect();
    for round in 0..rounds {
        for k in 0..arms.len() {
            let i = (k + round) % arms.len();
            if selected.as_ref().is_some_and(|s| !s.contains(&i)) {
                continue;
            }
            let (name, arm) = &arms[i];
            let (console, kvm_run_us, hwm_kib, dirty_kib) = match *arm {
                ParityRun::OneShot { cwasm, gc_heap, flags } => {
                    let req = RunRequest { gc_heap_initial_bytes: gc_heap, extra_flags: flags, ..req };
                    let r = run_cwasm_once_with_slot3_backing(
                        &kvm,
                        &kernel,
                        &cwasms[cwasm],
                        &req,
                        Slot3Backing::PRIVATE_2M_LAZY,
                    )
                    .expect("running microVM");
                    assert_eq!(r.status, STATUS_OK, "{name}: {}", r.console);
                    assert_eq!(r.exits, 1, "{name}: GC must stay in Ring 0");
                    (r.console, r.kvm_run_micros, r.guest_heap_hwm_bytes >> 10, 0)
                }
                ParityRun::L0 { l0, unit, gc_heap, mode } => {
                    let fx = &l0s[l0];
                    let mut vm = WarmVm::restore_from_layers_with_hugepages(
                        &kvm,
                        &fx.kernel,
                        &fx.template,
                        &[],
                        Some(&units[unit]),
                        [round as u64 + 1, 2, 3, 4],
                        1,
                        mode,
                    )
                    .expect("restoring L0");
                    let req = RunRequest { gc_heap_initial_bytes: gc_heap, ..req };
                    let r = vm.run_to_completion(&req).expect("running split unit on L0");
                    assert_eq!(r.status, STATUS_OK, "{name}: {}", r.console);
                    assert_eq!(r.exits, 1, "{name}: GC must stay in Ring 0");
                    let dirty = r.dirty_slot3_pages as u64 * 4;
                    (r.console, r.kvm_run_micros, r.guest_heap_hwm_bytes >> 10, dirty)
                }
                ParityRun::Host { gc_heap_mib } => {
                    let mut cmd = std::process::Command::new(offscript_cli());
                    cmd.arg("run").arg(&host_src);
                    if gc_heap_mib != 0 {
                        cmd.arg("--gc-heap-mib").arg(gc_heap_mib.to_string());
                    }
                    let out = cmd.output().expect("offscript run");
                    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
                    (String::from_utf8_lossy(&out.stdout).into_owned(), 0, 0, 0)
                }
            };
            let (line, us) = js_report_line(&console);
            assert_eq!(line, JS_GRAPH_EXPECTED, "{name}");
            let s = &mut samples[i];
            s[0].push(us.expect("elapsed_ms"));
            s[1].push(kvm_run_us);
            s[2].push(hwm_kib);
            s[3].push(dirty_kib);
        }
    }
    let _ = std::fs::remove_file(&host_src);

    let host16 = arms
        .iter()
        .zip(&samples)
        .find(|((_, arm), s)| matches!(arm, ParityRun::Host { gc_heap_mib: 16 }) && !s[0].is_empty())
        .map_or(f64::NAN, |(_, s)| median(s[0].clone()) as f64);
    eprintln!(
        "JS_GRAPH_STRESS throughput parity ablation ({rounds} rounds, medians; min-max script us):\n\
         {:<36} {:>10} {:>17} {:>11} {:>9} {:>9} {:>8}",
        "arm", "script us", "range", "kvm_run us", "hwm KiB", "dirty KiB", "vs host16"
    );
    for ((name, _), s) in arms.iter().zip(&samples) {
        if s[0].is_empty() {
            continue;
        }
        let script = median(s[0].clone());
        eprintln!(
            "{name:<36} {script:>10} {:>8}-{:<8} {:>11} {:>9} {:>9} {:>+7.1}%",
            s[0].iter().min().unwrap(),
            s[0].iter().max().unwrap(),
            median(s[1].clone()),
            median(s[2].clone()),
            median(s[3].clone()),
            (script as f64 - host16) * 100.0 / host16,
        );
    }
}

// ---------------------------------------------------------------------------
// Fixed Primary Linear Memory (`0x0200_0000_0000`, Config::unikernel_fixed_linear_memory)
// ---------------------------------------------------------------------------

/// `movabs r64, imm64` (`REX.W [+B] B8+r imm64`).
fn count_movabs_imm64(text: &[u8], value: u64) -> usize {
    let imm = value.to_le_bytes();
    text.windows(10)
        .filter(|w| {
            (w[0] == 0x48 || w[0] == 0x49) && (0xb8..=0xbf).contains(&w[1]) && w[2..] == imm
        })
        .count()
}

/// Linear-memory stress in `memory 0` (2 pages = 128 KiB): 400 rounds of
/// strided reads/writes and small function calls that each touch `memory 0`
/// (mimicking Offscript's UTF-16 string arena and property-table lookups).
const LINEAR_MEM_STRESS_WAT: &str = r#"
(module
  (memory (export "memory") 2)
  (func $mix (param $off i32) (param $salt i32) (result i32)
    (local $a i32)
    (local $b i32)
    (local.set $a (i32.load (local.get $off)))
    (local.set $b (i32.load offset=4 (local.get $off)))
    (local.set $a (i32.xor (i32.add (local.get $a) (local.get $salt)) (i32.rotl (local.get $b) (i32.const 7))))
    (i32.store (local.get $off) (local.get $a))
    (local.get $a))
  (func (export "linear_stress") (result i32)
    (local $i i32)
    (local $r i32)
    (local $acc i32)
    (loop $init
      (i32.store (i32.shl (local.get $i) (i32.const 2)) (i32.add (i32.mul (local.get $i) (i32.const 31)) (i32.const 7)))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $init (i32.lt_u (local.get $i) (i32.const 4096))))
    (loop $rounds
      (local.set $i (i32.const 0))
      (loop $step
        (local.set $acc (i32.add (local.get $acc)
          (call $mix (i32.shl (local.get $i) (i32.const 2)) (i32.add (local.get $r) (local.get $i)))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br_if $step (i32.lt_u (local.get $i) (i32.const 4095))))
      (local.set $r (i32.add (local.get $r) (i32.const 1)))
      (br_if $rounds (i32.lt_u (local.get $r) (i32.const 400))))
    (local.get $acc)))
"#;

fn linear_mem_stress_expected() -> i32 {
    let mut mem = vec![0u32; 4096];
    for i in 0..4096u32 {
        mem[i as usize] = i.wrapping_mul(31).wrapping_add(7);
    }
    let mut acc = 0u32;
    for r in 0..400u32 {
        for i in 0..4095usize {
            let a = mem[i];
            let b = mem[i + 1];
            let v = a.wrapping_add(r.wrapping_add(i as u32)) ^ b.rotate_left(7);
            mem[i] = v;
            acc = acc.wrapping_add(v);
        }
    }
    acc as i32
}

#[test]
fn fixed_linear_memory_codegen_bakes_constant_base() {
    let check = |label: &str, name: &str, wasm: &[u8], max_growth_pct: usize| {
        let fixed = precompile_for_unikernel_full(wasm, 2 << 20, true, true, true)
            .expect("precompile fixed linear memory");
        let legacy = precompile_for_unikernel_full(wasm, 2 << 20, true, false, true)
            .expect("precompile legacy linear memory");
        if let Some(dir) = std::env::var_os("OFFSCRIPT_FIXED_GC_DUMP") {
            std::fs::write(Path::new(&dir).join(format!("{name}-lin-fixed.cwasm")), &fixed).unwrap();
            std::fs::write(Path::new(&dir).join(format!("{name}-lin-legacy.cwasm")), &legacy).unwrap();
        }
        let (ftext, fbytes) = text_section(&fixed);
        let (ltext, lbytes) = text_section(&legacy);
        let f_imm = count_movabs_imm64(ftext, FIXED_LINEAR_MEMORY_BASE);
        let l_imm = count_movabs_imm64(ltext, FIXED_LINEAR_MEMORY_BASE);
        let delta = fbytes as i64 - lbytes as i64;
        eprintln!(
            "{label}: function code fixed={fbytes} B legacy={lbytes} B ({delta:+} B, {:+.2}%); \
             movabs 0x20000000000: fixed={f_imm} legacy={l_imm}",
            delta as f64 * 100.0 / lbytes as f64,
        );
        assert!(f_imm > 0, "{label}: expected movabs 0x20000000000 immediates");
        assert_eq!(l_imm, 0, "{label}: legacy build must not emit 0x20000000000");
        assert!(
            fbytes * 100 <= lbytes * (100 + max_growth_pct),
            "{label}: fixed linear memory code grew > {max_growth_pct}%: {fbytes} vs {lbytes}"
        );
    };

    check("WAT linear memory stress", "linear_stress", LINEAR_MEM_STRESS_WAT.as_bytes(), 8);
    let js_wasm = compile_js("lin_codegen", JS_GRAPH_STRESS);
    check("ES2025 JS whole-module (memory 0 defined)", "js_graph", &js_wasm, 2);
    let (_rt_wasm, unit_wasm) = compile_runtime_and_split_unit();
    // Split unit imports memory 0 from runtime — verify constant base fires for imported memory 0 too.
    let split_fixed = precompile_for_unikernel_full(&unit_wasm, 2 << 20, true, true, true).unwrap();
    let split_legacy = precompile_for_unikernel_full(&unit_wasm, 2 << 20, true, false, true).unwrap();
    let (sftext, sfbytes) = text_section(&split_fixed);
    let (sltext, slbytes) = text_section(&split_legacy);
    let sf_imm = count_movabs_imm64(sftext, FIXED_LINEAR_MEMORY_BASE);
    let sl_imm = count_movabs_imm64(sltext, FIXED_LINEAR_MEMORY_BASE);
    eprintln!(
        "Split --link runtime unit (imported memory 0): fixed={sfbytes} B legacy={slbytes} B ({:+} B); \
         movabs 0x20000000000: fixed={sf_imm} legacy={sl_imm}",
        sfbytes as i64 - slbytes as i64,
    );
    assert_eq!(sl_imm, 0);
}

#[test]
fn host_fixed_linear_memory_coexists_with_aux_rejects_overlap_and_bad_import() {
    use wasmtime::{Collector, Config, Engine, Instance, Module, Store};

    let make_config = |fixed_lin: bool| {
        let mut c = Config::new();
        c.wasm_gc(true)
            .wasm_function_references(true)
            .collector(Collector::Generational)
            .gc_heap_initial_size(2 << 20)
            .gc_heap_reservation(4 << 30)
            .gc_heap_guard_size(2 << 30)
            .gc_heap_reservation_for_growth(2 << 20)
            .memory_reservation(4 << 30)
            .memory_guard_size(2 << 30)
            .memory_reservation_for_growth(2 << 20)
            .unikernel_fixed_gc_heap(false)
            .unikernel_fixed_linear_memory(fixed_lin);
        c
    };

    let expected = linear_mem_stress_expected();
    let fixed_engine = Engine::new(&make_config(true)).expect("fixed-linear-memory host engine");
    let aux_engine = Engine::new(&make_config(false)).expect("aux host engine");

    let main_cwasm = fixed_engine
        .precompile_module(LINEAR_MEM_STRESS_WAT.as_bytes())
        .expect("precompile main");
    let aux_defined_cwasm = aux_engine
        .precompile_module(LINEAR_MEM_STRESS_WAT.as_bytes())
        .expect("precompile aux defined");
    let split_import_wat = r#"
    (module
      (import "rt" "memory" (memory 2))
      (func (export "read0") (result i32) (i32.load (i32.const 0)))
    )"#;
    let split_fixed_cwasm = fixed_engine
        .precompile_module(split_import_wat.as_bytes())
        .expect("precompile split fixed import");
    let aux_import_cwasm = aux_engine
        .precompile_module(split_import_wat.as_bytes())
        .expect("precompile aux import");

    // 1. All four modules deserialize into the single `fixed_engine` (one-way tunable check).
    let main_mod = unsafe { Module::deserialize(&fixed_engine, &main_cwasm) }.expect("deser main");
    let aux_def_mod =
        unsafe { Module::deserialize(&fixed_engine, &aux_defined_cwasm) }.expect("deser aux def");
    let split_mod =
        unsafe { Module::deserialize(&fixed_engine, &split_fixed_cwasm) }.expect("deser split");
    let aux_imp_mod =
        unsafe { Module::deserialize(&fixed_engine, &aux_import_cwasm) }.expect("deser aux imp");

    // Conversely, a fixed-linear-memory module MUST be rejected by an engine without it.
    assert!(
        unsafe { Module::deserialize(&aux_engine, &main_cwasm) }.is_err(),
        "engine without unikernel_fixed_linear_memory must reject fixed module"
    );

    // 2. Main module maps memory 0 at exact 0x0200_0000_0000.
    let mut store = Store::new(&fixed_engine, ());
    let main_inst = Instance::new(&mut store, &main_mod, &[]).expect("instantiate main");
    let main_mem = main_inst.get_memory(&mut store, "memory").expect("main memory");
    assert_eq!(
        main_mem.data_ptr(&store) as u64,
        FIXED_LINEAR_MEMORY_BASE,
        "main memory 0 must map at 0x0200_0000_0000"
    );
    let main_res = main_inst
        .get_typed_func::<(), i32>(&mut store, "linear_stress")
        .unwrap()
        .call(&mut store, ())
        .unwrap();
    assert_eq!(main_res, expected);

    // 3. Auxiliary defined-memory module coexists in the SAME Store at a dynamic address.
    let aux_inst = Instance::new(&mut store, &aux_def_mod, &[]).expect("instantiate aux in same store");
    let aux_mem = aux_inst.get_memory(&mut store, "memory").expect("aux memory");
    assert_ne!(
        aux_mem.data_ptr(&store) as u64,
        FIXED_LINEAR_MEMORY_BASE,
        "auxiliary memory 0 must NOT claim 0x0200_0000_0000"
    );
    let aux_res = aux_inst
        .get_typed_func::<(), i32>(&mut store, "linear_stress")
        .unwrap()
        .call(&mut store, ())
        .unwrap();
    assert_eq!(aux_res, expected);

    // 4. Auxiliary imported-memory module works with the dynamic auxiliary memory.
    let aux_imp_inst = Instance::new(&mut store, &aux_imp_mod, &[aux_mem.into()])
        .expect("aux import against dynamic memory");
    let _ = aux_imp_inst
        .get_typed_func::<(), i32>(&mut store, "read0")
        .unwrap()
        .call(&mut store, ())
        .unwrap();

    // 5. Split fixed-linear-memory module succeeds against main_mem, fails against aux_mem.
    let split_inst = Instance::new(&mut store, &split_mod, &[main_mem.into()])
        .expect("split fixed module against fixed memory");
    let v = split_inst
        .get_typed_func::<(), i32>(&mut store, "read0")
        .unwrap()
        .call(&mut store, ())
        .unwrap();
    assert_eq!(v, i32::from_le_bytes(main_mem.data(&store)[0..4].try_into().unwrap()));

    let bad_imp_err = Instance::new(&mut store, &split_mod, &[aux_mem.into()])
        .expect_err("split fixed module MUST reject non-fixed imported memory");
    eprintln!("mismatched fixed linear memory import rejected: {bad_imp_err:#}");

    // 6. Second live fixed linear memory is rejected; dropping the first frees 0x0200_0000_0000.
    let mut store2 = Store::new(&fixed_engine, ());
    let overlap_err = Instance::new(&mut store2, &main_mod, &[])
        .expect_err("second live fixed linear memory must fail");
    eprintln!("second live fixed linear memory rejected: {overlap_err:#}");
    drop(store2);

    drop(store);
    let mut store3 = Store::new(&fixed_engine, ());
    let main_inst3 = Instance::new(&mut store3, &main_mod, &[]).expect("remap after drop");
    assert_eq!(
        main_inst3.get_memory(&mut store3, "memory").unwrap().data_ptr(&store3) as u64,
        FIXED_LINEAR_MEMORY_BASE
    );
    assert_eq!(
        main_inst3
            .get_typed_func::<(), i32>(&mut store3, "linear_stress")
            .unwrap()
            .call(&mut store3, ())
            .unwrap(),
        expected
    );
}

#[test]
fn kvm_fixed_linear_memory_ab_parity_and_js_graph() {
    let kvm = ring_backend::open_kvm().expect("opening /dev/kvm");
    let kernel = load_kernel();
    let expected = linear_mem_stress_expected();

    // Part A: Linear-memory-heavy WAT stress (fixed 0x0200_0000_0000 vs FLAG_LEGACY_LINEAR_MEMORY).
    let wat_fixed =
        precompile_for_unikernel_full(LINEAR_MEM_STRESS_WAT.as_bytes(), 2 << 20, true, true, true)
            .unwrap();
    let wat_legacy =
        precompile_for_unikernel_full(LINEAR_MEM_STRESS_WAT.as_bytes(), 2 << 20, true, false, true)
            .unwrap();
    let wat_req = RunRequest {
        export_name: "linear_stress",
        call_kind: CALL_UNIT_TO_I32,
        gc_heap_initial_bytes: 2 << 20,
        slot3_size_bytes: 16 << 20,
        ..Default::default()
    };
    let mut wat_cycles = [Vec::new(), Vec::new()];
    for round in 0..7 {
        let order = if round % 2 == 0 { [true, false] } else { [false, true] };
        for fixed in order {
            let cwasm = if fixed { &wat_fixed } else { &wat_legacy };
            let req = RunRequest {
                extra_flags: if fixed { 0 } else { FLAG_LEGACY_LINEAR_MEMORY },
                ..wat_req
            };
            let r = run_cwasm_once(&kvm, &kernel, cwasm, &req).expect("running linear stress VM");
            assert_eq!(r.status, STATUS_OK, "fixed={fixed}: {}", r.console);
            assert_eq!(r.result_i32(), expected, "fixed={fixed} checksum mismatch");
            assert_eq!(r.exits, 1);
            wat_cycles[usize::from(!fixed)].push(r.call_cycles);
        }
    }
    let f_cyc = median(wat_cycles[0].clone());
    let l_cyc = median(wat_cycles[1].clone());
    eprintln!(
        "WAT linear memory stress (400 x 4095 mix calls): call_cycles median fixed={f_cyc} legacy={l_cyc} ({:+.2}%)",
        (f_cyc as f64 - l_cyc as f64) * 100.0 / l_cyc as f64
    );

    // Part B: JS_GRAPH_STRESS Lane 2 A/B matrix on active backend (Ring/KVM):
    // split L0 (2M/16M) vs whole-program legacy linear mem vs whole-program fixed linear mem vs host.
    let rounds: usize = std::env::var("OFFSCRIPT_PARITY_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let whole_wasm = compile_js("lane2_graph", JS_GRAPH_STRESS);
    let (runtime_wasm, unit_wasm) = compile_runtime_and_split_unit();
    const MIB2: u64 = 2 << 20;
    const MIB16: u64 = 16 << 20;
    let slot3 = 64 << 20;

    let whole_legacy_2m = precompile_for_unikernel_full(&whole_wasm, MIB2, true, false, true).unwrap();
    let whole_fixed_2m = precompile_for_unikernel_full(&whole_wasm, MIB2, true, true, true).unwrap();
    let whole_legacy_16m = precompile_for_unikernel_full(&whole_wasm, MIB16, true, false, true).unwrap();
    let whole_fixed_16m = precompile_for_unikernel_full(&whole_wasm, MIB16, true, true, true).unwrap();
    let unit_2m = precompile_for_unikernel_full(&unit_wasm, MIB2, true, true, true).unwrap();
    let unit_16m = precompile_for_unikernel_full(&unit_wasm, MIB16, true, true, true).unwrap();
    let l0_2m = l0_fixture(&kvm, &runtime_wasm, MIB2, slot3);
    let l0_16m = l0_fixture(&kvm, &runtime_wasm, MIB16, slot3);

    let host_src = temp_path("lane2_graph_host.js");
    std::fs::write(&host_src, JS_GRAPH_STRESS).unwrap();
    let base_req = RunRequest {
        export_name: "wasi:cli/run@0.2.1#run",
        call_kind: CALL_OFFSCRIPT_RUN,
        slot3_size_bytes: slot3,
        ..Default::default()
    };

    enum Arm<'a> {
        Whole { cwasm: &'a [u8], gc_heap: u64, flags: u32 },
        Split { l0: &'a L0Fixture, unit: &'a [u8], gc_heap: u64 },
        Host { gc_heap_mib: u64 },
    }
    let arms: [(&str, Arm<'_>); 8] = [
        ("split L0+unit 2M", Arm::Split { l0: &l0_2m, unit: &unit_2m, gc_heap: MIB2 }),
        ("whole-prog legacy-lin 2M", Arm::Whole { cwasm: &whole_legacy_2m, gc_heap: MIB2, flags: FLAG_LEGACY_LINEAR_MEMORY }),
        ("whole-prog fixed-lin 2M", Arm::Whole { cwasm: &whole_fixed_2m, gc_heap: MIB2, flags: 0 }),
        ("split L0+unit 16M", Arm::Split { l0: &l0_16m, unit: &unit_16m, gc_heap: MIB16 }),
        ("whole-prog legacy-lin 16M", Arm::Whole { cwasm: &whole_legacy_16m, gc_heap: MIB16, flags: FLAG_LEGACY_LINEAR_MEMORY }),
        ("whole-prog fixed-lin 16M", Arm::Whole { cwasm: &whole_fixed_16m, gc_heap: MIB16, flags: 0 }),
        ("host offscript run (2M)", Arm::Host { gc_heap_mib: 2 }),
        ("host offscript run (16M)", Arm::Host { gc_heap_mib: 16 }),
    ];
    let mut script_us: Vec<Vec<u64>> = vec![Vec::new(); arms.len()];
    let mut call_cyc: Vec<Vec<u64>> = vec![Vec::new(); arms.len()];
    for round in 0..rounds {
        for k in 0..arms.len() {
            let i = (k + round) % arms.len();
            let (name, arm) = &arms[i];
            let (console, cyc) = match arm {
                Arm::Whole { cwasm, gc_heap, flags } => {
                    let req = RunRequest { gc_heap_initial_bytes: *gc_heap, extra_flags: *flags, ..base_req };
                    let r = run_cwasm_once(&kvm, &kernel, cwasm, &req).expect("whole-prog run");
                    assert_eq!(r.status, STATUS_OK, "{name}: {}", r.console);
                    assert_eq!(r.exits, 1, "{name}");
                    (r.console, r.call_cycles)
                }
                Arm::Split { l0, unit, gc_heap } => {
                    let mut vm = WarmVm::restore_from_layers(
                        &kvm,
                        &l0.kernel,
                        &l0.template,
                        &[],
                        Some(unit),
                        [round as u64 + 1, 2, 3, 4],
                        1,
                    )
                    .expect("restoring L0");
                    let req = RunRequest { gc_heap_initial_bytes: *gc_heap, ..base_req };
                    let r = vm.run_to_completion(&req).expect("split L0 run");
                    assert_eq!(r.status, STATUS_OK, "{name}: {}", r.console);
                    assert_eq!(r.exits, 1, "{name}");
                    (r.console, r.call_cycles)
                }
                Arm::Host { gc_heap_mib } => {
                    let out = std::process::Command::new(offscript_cli())
                        .args(["run", "--gc-heap-mib", &gc_heap_mib.to_string()])
                        .arg(&host_src)
                        .output()
                        .expect("host offscript run");
                    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
                    (String::from_utf8_lossy(&out.stdout).into_owned(), 0)
                }
            };
            let (line, us) = js_report_line(&console);
            assert_eq!(line, JS_GRAPH_EXPECTED, "{name}");
            script_us[i].push(us.expect("elapsed_ms"));
            call_cyc[i].push(cyc);
        }
    }
    let _ = std::fs::remove_file(&host_src);

    let host16 = median(script_us[7].clone()) as f64;
    eprintln!(
        "Lane 2 JS_GRAPH_STRESS A/B ({rounds} rounds, medians):\n\
         {:<28} {:>10} {:>17} {:>14} {:>9}",
        "arm", "script us", "range", "call_cycles", "vs host16"
    );
    for (i, (name, _)) in arms.iter().enumerate() {
        let med_us = median(script_us[i].clone());
        let med_cyc = median(call_cyc[i].clone());
        eprintln!(
            "{name:<28} {med_us:>10} {:>8}-{:<8} {med_cyc:>14} {:>+8.2}%",
            script_us[i].iter().min().unwrap(),
            script_us[i].iter().max().unwrap(),
            (med_us as f64 - host16) * 100.0 / host16,
        );
    }
}
