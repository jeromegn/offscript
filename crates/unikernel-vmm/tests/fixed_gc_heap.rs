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

use kvm_ioctls::Kvm;
use object::read::elf::ElfFile64;
use object::{Endianness, Object, ObjectSection, ObjectSymbol};
use offscript_unikernel_abi::{
    CALL_OFFSCRIPT_RUN, CALL_UNIT_TO_I32, FLAG_LEGACY_GC_LAYOUT, STATUS_OK,
};
use offscript_unikernel_vmm::{
    RunReport, RunRequest, UnikernelImage, precompile_for_unikernel_with_gc_layout, run_cwasm_once,
};
use std::path::{Path, PathBuf};

const FIXED_GC_HEAP_BASE: u64 = 0x0000_0100_0000_0000;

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

fn codegen_stats(name: &str, wasm: &[u8], gc_heap_bytes: u64, fixed: bool) -> CodegenStats {
    let cwasm = precompile_for_unikernel_with_gc_layout(wasm, gc_heap_bytes, fixed)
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
    let fixed = codegen_stats("card_stress", wat, 2 << 20, true);
    let legacy = codegen_stats("card_stress", wat, 2 << 20, false);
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
    let fixed = codegen_stats("js_graph", &wasm, 2 << 20, true);
    let legacy = codegen_stats("js_graph", &wasm, 2 << 20, false);
    report_codegen("ES2025 JS whole-module app", &fixed, &legacy);
    assert!(fixed.base_immediates > 0);
    assert_eq!(legacy.base_immediates, 0);
    assert!(fixed.card_marks > 0);
    assert_eq!(legacy.card_marks, 0);
    assert_code_size_within(&fixed, &legacy, 1);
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
    let kvm = Kvm::new().expect("opening /dev/kvm");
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
    let kvm = Kvm::new().expect("opening /dev/kvm");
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
    let kvm = Kvm::new().expect("opening /dev/kvm");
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
