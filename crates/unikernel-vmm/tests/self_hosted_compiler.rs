//! Self-hosted Slot 0 `compiler.cwasm` (docs/unikernel-self-hosted-compiler.md):
//! `eval`, `new Function`, and Tier-0 -> Cranelift tier-up compiled inside
//! the Ring-0 guest, with `host_cap_flags == 0` and no host
//! `DynamicCompilerBackend` attached, so the host cannot compile anything.
//!
//! Needs `/dev/kvm`, the guest ELF
//! (`target/x86_64-unknown-none/test262/offscript-unikernel`), an `offscript`
//! rlib built with `--features unikernel-vm`, and `compiler.wasm` (built on
//! demand by `dynamic_host::build_compiler_wasm`).

use kvm_ioctls::Kvm;
use offscript_unikernel_abi::{CALL_OFFSCRIPT_RUN, HOST_CAP_DYNAMIC, STATUS_OK};
use offscript_unikernel_vmm::dynamic_host::{
    append_lazy_descriptors, build_compiler_wasm, compiler_wasm_path, pack_runtime_seed,
    precompile_compiler_cwasm,
};
use offscript_unikernel_vmm::snapshot::{MaterializedSnapshot, WarmVm};
use offscript_unikernel_vmm::{RunReport, RunRequest, UnikernelImage, precompile_for_unikernel};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;
use wasmtime::{Caller, Config, Engine, Linker, Module, Store};

const GC_HEAP_BYTES: u64 = 2 << 20;
/// Lazily committed: the compiler's linear memory only commits what it touches.
const SLOT3_BYTES: usize = 256 << 20;

fn repo_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().unwrap().parent().unwrap().to_path_buf()
}

fn compiler_wasm() -> Vec<u8> {
    let root = repo_root();
    let path = compiler_wasm_path(&root);
    let path = if path.is_file() { path } else { build_compiler_wasm(&root).expect("building compiler.wasm") };
    std::fs::read(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()))
}

/// A one-file helper linked against the `offscript` rlib (as in
/// tests/host_capabilities.rs) that compiles units the way `offscript vm` does.
fn build_helper(root: &Path, dir: &Path) -> PathBuf {
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let deps = target_dir.join("test262/deps");
    let mut rlibs: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&deps)
        .expect("reading target/test262/deps")
        .flatten()
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with("liboffscript-") && name.ends_with(".rlib")
        })
        .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path()))
        .collect();
    rlibs.sort_by(|a, b| b.0.cmp(&a.0));
    let source = dir.join("bm4_compile.rs");
    let binary = dir.join("bm4_compile");
    std::fs::write(
        &source,
        r#"fn main() {
    let args: Vec<String> = std::env::args().collect();
    let src = std::fs::read_to_string(&args[2]).expect("reading js source");
    offscript::set_wat_text(false);
    match args[1].as_str() {
        "script" => {
            let art = offscript::units::compile_script(&src, Default::default()).expect("compiling script unit");
            std::fs::write(&args[3], &art.wasm).unwrap();
        }
        "lazy" => {
            let opts = offscript::lazy::LazyOptions {
                tier_threshold: Some(args[5].parse().unwrap()),
                batch_bytes: 1,
                ..Default::default()
            };
            let art = offscript::units::compile_program_lazy(&src, Default::default(), &opts)
                .expect("compiling lazy program");
            std::fs::write(&args[3], &art.wasm).unwrap();
            let program = art.lazy_program.as_ref().expect("lazy program");
            std::fs::write(&args[4], offscript::unikernel_dynamic::encode_lazy_descriptors(program)).unwrap();
        }
        other => panic!("unknown mode {other}"),
    }
}
"#,
    )
    .unwrap();
    let mut errors = String::new();
    for (_, rlib) in &rlibs {
        let out = std::process::Command::new("rustc")
            .args(["--edition", "2024", "-O"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .arg("-L")
            .arg(format!("dependency={}", deps.display()))
            .arg("--extern")
            .arg(format!("offscript={}", rlib.display()))
            .output()
            .expect("invoking rustc");
        if out.status.success() {
            return binary;
        }
        errors.push_str(&String::from_utf8_lossy(&out.stderr));
    }
    panic!(
        "no offscript rlib with `unikernel_dynamic` (build one with \
         `scripts/agent-cargo.sh build --lib --features unikernel-vm`):\n{errors}"
    );
}

struct Fixture {
    cache_dir: PathBuf,
    helper: PathBuf,
    /// No dynamic compilation at all (`eval` throws).
    plain: UnikernelImage,
    plain_l0: MaterializedSnapshot,
    /// `HOST_CAP_DYNAMIC`: dynamic compilation through host calls, as
    /// `offscript vm` runs today (no backend is attached in these tests).
    host_dynamic: UnikernelImage,
    host_dynamic_l0: MaterializedSnapshot,
    compiler: UnikernelImage,
    compiler_l0: MaterializedSnapshot,
    compiler_wasm: Vec<u8>,
    compiler_cwasm: Vec<u8>,
    runtime_cwasm: Vec<u8>,
    runtime_seed: Vec<u8>,
    runtime_manifest_len: usize,
    runtime_wasm_len: usize,
}

fn helper(f: &Fixture, args: &[&std::ffi::OsStr]) {
    let out = std::process::Command::new(&f.helper)
        .env("OFFSCRIPT_CACHE_DIR", &f.cache_dir)
        .args(args)
        .output()
        .expect("running bm4_compile");
    assert!(out.status.success(), "bm4_compile failed:\n{}", String::from_utf8_lossy(&out.stderr));
}

fn fixture() -> &'static Fixture {
    static FIXTURE: OnceLock<Fixture> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let root = repo_root();
        let cache_dir = std::env::temp_dir().join(format!("offscript_bm4_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache_dir);
        std::fs::create_dir_all(&cache_dir).unwrap();
        let helper_bin = build_helper(&root, &cache_dir);

        // Build and store the default script runtime, then take its stored
        // manifest and Wasm: Slot 0 `runtime.cwasm` and the compiler's seed.
        let seed_js = cache_dir.join("seed.js");
        std::fs::write(&seed_js, "console.log('seed');\n").unwrap();
        let out = std::process::Command::new(&helper_bin)
            .env("OFFSCRIPT_CACHE_DIR", &cache_dir)
            .arg("script")
            .arg(&seed_js)
            .arg(cache_dir.join("seed.wasm"))
            .output()
            .unwrap();
        assert!(out.status.success(), "seed compile failed:\n{}", String::from_utf8_lossy(&out.stderr));
        let manifest_path = std::fs::read_dir(cache_dir.join("runtimes"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| {
                let name = p.file_name().unwrap().to_string_lossy();
                name.starts_with("runtime-v") && name.contains("-script-") && name.ends_with(".manifest")
            })
            .expect("stored script runtime manifest");
        let manifest = std::fs::read(&manifest_path).unwrap();
        let runtime_wasm = std::fs::read(manifest_path.with_extension("wasm")).unwrap();
        let runtime_cwasm = precompile_for_unikernel(&runtime_wasm, GC_HEAP_BYTES).unwrap();

        let compiler_wasm = compiler_wasm();
        let t = Instant::now();
        let compiler_cwasm = precompile_compiler_cwasm(
            &compiler_wasm,
            GC_HEAP_BYTES,
            Some(&root.join("target/wasm32-wasip1/compiler-cwasm-cache")),
        )
        .expect("precompiling compiler.cwasm");
        let runtime_seed = pack_runtime_seed(&manifest, &runtime_wasm).unwrap();
        eprintln!(
            "[bm4] compiler.wasm {} KiB -> compiler.cwasm {} KiB ({:.1} s, cached by hash); runtime seed {} KiB",
            compiler_wasm.len() >> 10,
            compiler_cwasm.len() >> 10,
            t.elapsed().as_secs_f64(),
            runtime_seed.len() >> 10
        );

        let elf = std::fs::read(root.join("target/x86_64-unknown-none/test262/offscript-unikernel"))
            .expect("reading the guest ELF");
        let load = |host_cap_flags| {
            UnikernelImage::load_elf_with_capabilities(&elf, Some(&runtime_cwasm), [None; 4], None, None, host_cap_flags)
                .expect("packing Slot 0")
        };
        let plain = load(0);
        let host_dynamic = load(HOST_CAP_DYNAMIC);
        let compiler = load(0)
            .with_self_hosted_compiler(&compiler_cwasm, Some(&runtime_seed))
            .expect("packing compiler.cwasm into Slot 0");
        assert_eq!(compiler.host_cap_flags, 0);
        let kvm = Kvm::new().expect("opening /dev/kvm");
        let l0 = |kernel: &UnikernelImage| {
            let layer = WarmVm::capture_l0_base(&kvm, kernel, SLOT3_BYTES, GC_HEAP_BYTES).expect("capturing L0");
            MaterializedSnapshot::from_layers(&layer, &[]).expect("materializing L0")
        };
        let plain_l0 = l0(&plain);
        let host_dynamic_l0 = l0(&host_dynamic);
        let compiler_l0 = l0(&compiler);
        eprintln!(
            "[bm4] Slot 0: plain {} MiB, with compiler.cwasm + seed {} MiB",
            plain.slot0.len() >> 20,
            compiler.slot0.len() >> 20
        );
        Fixture {
            cache_dir,
            helper: helper_bin,
            plain,
            plain_l0,
            host_dynamic,
            host_dynamic_l0,
            compiler,
            compiler_l0,
            compiler_wasm,
            compiler_cwasm,
            runtime_cwasm,
            runtime_manifest_len: manifest.len(),
            runtime_wasm_len: runtime_wasm.len(),
            runtime_seed,
        }
    })
}

fn compile_script(f: &Fixture, name: &str, js: &str) -> Vec<u8> {
    let src = f.cache_dir.join(format!("{name}.js"));
    let out = f.cache_dir.join(format!("{name}.wasm"));
    std::fs::write(&src, js).unwrap();
    helper(f, &["script".as_ref(), src.as_os_str(), out.as_os_str()]);
    precompile_for_unikernel(&std::fs::read(&out).unwrap(), GC_HEAP_BYTES).unwrap()
}

fn run_request() -> RunRequest<'static> {
    RunRequest {
        export_name: "wasi:cli/run@0.2.1#run",
        call_kind: CALL_OFFSCRIPT_RUN,
        gc_heap_initial_bytes: GC_HEAP_BYTES,
        slot3_size_bytes: SLOT3_BYTES,
        ..Default::default()
    }
}

#[derive(Clone, Copy)]
enum Kernel {
    Plain,
    HostDynamic,
    Compiler,
}

/// Run `unit` once on a VM restored from an L0 template, with no host
/// dynamic backend attached.
fn run_once(f: &Fixture, kernel: Kernel, unit: &[u8]) -> (RunReport, u64) {
    let kvm = Kvm::new().unwrap();
    let (kernel, template) = match kernel {
        Kernel::Plain => (&f.plain, &f.plain_l0),
        Kernel::HostDynamic => (&f.host_dynamic, &f.host_dynamic_l0),
        Kernel::Compiler => (&f.compiler, &f.compiler_l0),
    };
    let mut vm = WarmVm::restore_from_layers(&kvm, kernel, template, &[], Some(unit), [1, 2, 3, 4], 1)
        .expect("restoring L0");
    let report = vm.run_to_completion(&run_request()).expect("running guest");
    let host_calls = vm.host_call_count();
    let _ = vm.shutdown();
    (report, host_calls)
}

/// Test 1: `eval`, direct closure `eval`, `new Function`, `AsyncFunction`,
/// `GeneratorFunction`, `SyntaxError`s and `Function.prototype.toString()`,
/// all compiled inside the guest: 0 host calls, 1 VM exit (`HC_DONE`).
#[test]
fn kvm_zero_host_call_eval_and_function_constructors() {
    let f = fixture();
    let js = r#"
const add = new Function("a", "b", "return a + b;");
const r1 = add(19, 23);
const srcOk = add.toString().includes("return a + b;");

const AsyncFunction = Object.getPrototypeOf(async function(){}).constructor;
const asyncAdd = new AsyncFunction("x", "y", "return await Promise.resolve(x * y);");

const GeneratorFunction = Object.getPrototypeOf(function*(){}).constructor;
const genFn = new GeneratorFunction("n", "for (let i = 1; i <= n; i++) yield i * i;");
const squares = [...genFn(4)].join(",");

globalThis.gVal = 100;
const ind = (0, eval)("gVal + 23");

function makeClosure(start) {
    let localVar = start;
    const getter = eval("localVar += 10; () => localVar");
    localVar += 5;
    return getter();
}
const dir = makeClosure(27);

let sum = 0;
for (let i = 0; i < 50; i++) {
    sum += (0, eval)("({x: " + i + "}).x * 2");
}

let syntaxCaught = "";
try { new Function("a", "return {{{"); } catch (e) { syntaxCaught = e.name; }
let evalSyntaxCaught = "";
try { (0, eval)("if ("); } catch (e) { evalSyntaxCaught = e.name; }

asyncAdd(6, 7).then(r2 => {
    console.log("func:", r1, "src:", srcOk, "async:", r2, "gen:", squares, "ind:", ind, "dir:", dir,
        "sum:", sum, "syn:", syntaxCaught, evalSyntaxCaught);
});
"#;
    let unit = compile_script(f, "eval_functions", js);
    let (report, host_calls) = run_once(f, Kernel::Compiler, &unit);
    eprintln!(
        "[bm4 eval] status={} exits={} host_calls={} kvm_run={} us dirty={} KiB hwm={} KiB out={:?}",
        report.status,
        report.exits,
        host_calls,
        report.kvm_run_micros,
        report.dirty_slot3_pages * 4,
        report.guest_heap_hwm_bytes >> 10,
        report.console
    );
    assert_eq!(report.status, STATUS_OK, "guest failed: {}", report.console);
    assert_eq!(
        report.console,
        "func: 42 src: true async: 42 gen: 1,4,9,16 ind: 123 dir: 42 sum: 2450 \
         syn: SyntaxError SyntaxError\n"
    );
    assert_eq!(host_calls, 0, "the host compiled nothing");
    assert_eq!(report.exits, 1, "one VM exit: HC_DONE");
}

/// Test 2: a `--tiered` program whose hot function starts as Tier-0
/// bytecode and tiers up to native x86_64 Cranelift code, both compiled inside
/// the guest from the lazy descriptors appended to its Slot 1 unit.
#[test]
fn kvm_zero_host_call_tier0_to_cranelift_tier_up() {
    let f = fixture();
    let js = r#"
function hotAccum(n) {
    let s = 0;
    for (let i = 0; i < n; i++) {
        s += (i * 3) ^ (i >> 1);
    }
    return s;
}
function neverCalled(x) {
    return x * 12345;
}
let total = 0;
for (let k = 0; k < 10000; k++) {
    total += hotAccum(60);
}
console.log("tiered-total:", total);
"#;
    let mut per_call: i64 = 0;
    for i in 0..60i64 {
        per_call += (i * 3) ^ (i >> 1);
    }
    let expected = format!("tiered-total: {}\n", per_call * 10_000);
    let mut runs = Vec::new();
    // Threshold 2 tiers up; `u32::MAX` keeps every call in Tier-0 bytecode.
    for threshold in [2u32, u32::MAX] {
        let src = f.cache_dir.join(format!("tiered_{threshold}.js"));
        let wasm = f.cache_dir.join(format!("tiered_{threshold}.wasm"));
        let desc = f.cache_dir.join(format!("tiered_{threshold}.desc"));
        std::fs::write(&src, js).unwrap();
        let threshold_arg = threshold.to_string();
        helper(
            f,
            &["lazy".as_ref(), src.as_os_str(), wasm.as_os_str(), desc.as_os_str(), threshold_arg.as_ref()],
        );
        let unit = precompile_for_unikernel(&std::fs::read(&wasm).unwrap(), GC_HEAP_BYTES).unwrap();
        let unit = append_lazy_descriptors(&unit, &std::fs::read(&desc).unwrap());
        let (report, host_calls) = run_once(f, Kernel::Compiler, &unit);
        eprintln!(
            "[bm4 tiered threshold={threshold}] status={} exits={} host_calls={} kvm_run={} us dirty={} KiB hwm={} KiB out={:?}",
            report.status,
            report.exits,
            host_calls,
            report.kvm_run_micros,
            report.dirty_slot3_pages * 4,
            report.guest_heap_hwm_bytes >> 10,
            report.console
        );
        assert_eq!(report.status, STATUS_OK, "guest failed: {}", report.console);
        assert_eq!(report.console, expected);
        assert_eq!(host_calls, 0, "the host compiled nothing");
        assert_eq!(report.exits, 1, "one VM exit: HC_DONE");
        runs.push(report.call_cycles);
    }
    eprintln!("[bm4 tiered] call cycles: tier-up {} vs Tier-0 only {}", runs[0], runs[1]);
}

/// Test 3: a VM that never compiles dynamically is unaffected by
/// `compiler.cwasm` in Slot 0, and `reset_to_template` brings back a guest
/// whose compiler state matches its own, turn after turn.
#[test]
fn kvm_compiler_costs_nothing_until_used_and_survives_reset() {
    let f = fixture();
    let plain_js = r#"
let s = 0;
for (let i = 0; i < 1000; i++) s += i;
console.log("sum:", s);
"#;
    let unit = compile_script(f, "plain", plain_js);
    let (disabled, _) = run_once(f, Kernel::Plain, &unit);
    let (host, _) = run_once(f, Kernel::HostDynamic, &unit);
    let (with, host_calls) = run_once(f, Kernel::Compiler, &unit);
    eprintln!(
        "[bm4 no-eval] dirty: dynamic disabled {} KiB, host-backed dynamic {} KiB, compiler.cwasm in Slot 0 {} KiB; \
         hwm {} / {} / {} KiB",
        disabled.dirty_slot3_pages * 4,
        host.dirty_slot3_pages * 4,
        with.dirty_slot3_pages * 4,
        disabled.guest_heap_hwm_bytes >> 10,
        host.guest_heap_hwm_bytes >> 10,
        with.guest_heap_hwm_bytes >> 10
    );
    for report in [&disabled, &host, &with] {
        assert_eq!(report.console, "sum: 499500\n");
        assert_eq!(report.exits, 1);
    }
    assert_eq!(host_calls, 0);
    // Against a kernel with the same `eval` surface, the mapped compiler
    // costs nothing until a program compiles something.
    assert_eq!(with.dirty_slot3_pages, host.dirty_slot3_pages, "no extra dirty pages");
    assert_eq!(with.guest_heap_hwm_bytes, host.guest_heap_hwm_bytes);

    // Each step's latency: the first call instantiates the compiler
    // (literal fast path), then a Tier-0 eval, a `Function`, and two full
    // Cranelift compiles (the first builds the compiler's runtime view).
    let eval_js = r#"
const t = [performance.now()];
const z = (0, eval)("7");
t.push(performance.now());
const a = (0, eval)("[1, 2, 3].map(x => x * 7).join('-')");
t.push(performance.now());
const b = new Function("x", "return x.length * 3;")("abcd");
t.push(performance.now());
const c = (0, eval)("let q = 40; q + 2");
t.push(performance.now());
const d = (0, eval)("let r = 20; r + z");
t.push(performance.now());
console.log("turn:", a, b, c, d);
console.error("latency-us:", t.slice(1).map((x, i) => Math.round((x - t[i]) * 1000)).join(" "));
"#;
    let unit = compile_script(f, "turns", eval_js);
    let kvm = Kvm::new().unwrap();
    let mut vm = WarmVm::restore_from_layers(&kvm, &f.compiler, &f.compiler_l0, &[], Some(&unit), [5, 6, 7, 8], 1)
        .expect("restoring L0");
    for turn in 0..3 {
        if turn > 0 {
            let t = Instant::now();
            let pages = vm.reset_to_template(&f.compiler_l0, [turn, 9, 10, 11]).expect("reset_to_template");
            eprintln!("[bm4 reset] turn {turn}: {pages} pages in {} us", t.elapsed().as_micros());
        }
        let report = vm.run_to_completion(&run_request()).expect("running turn");
        eprintln!(
            "[bm4 turn {turn}] exits={} kvm_run={} us dirty={} KiB hwm={} KiB out={:?}",
            report.exits,
            report.kvm_run_micros,
            report.dirty_slot3_pages * 4,
            report.guest_heap_hwm_bytes >> 10,
            report.console
        );
        assert_eq!(report.status, STATUS_OK, "turn {turn} failed: {}", report.console);
        assert!(report.console.starts_with("turn: 7-14-21 12 42 27\n"), "turn {turn}: {}", report.console);
        assert_eq!(vm.host_call_count(), 0);
        assert_eq!(report.exits, 1);
    }
    let _ = vm.shutdown();
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// A `REQ_SUB_COMPILE_DYNAMIC` request with a full canonical-name resync.
fn dynamic_request(kind: i32, parameters: &str, body: &str) -> Vec<u8> {
    let mut req = Vec::new();
    req.extend_from_slice(&0x0500u32.to_le_bytes());
    req.extend_from_slice(&0u32.to_le_bytes());
    req.extend_from_slice(&(kind as u32 as u64).to_le_bytes());
    req.extend_from_slice(&(0x10_0000u64 | (1u64 << 52)).to_le_bytes());
    req.extend_from_slice(&65536u64.to_le_bytes()); // table length: past the runtime's entries
    req.extend_from_slice(&0u32.to_le_bytes());
    req.push(2);
    req.extend_from_slice(&0u32.to_le_bytes());
    req.extend_from_slice(&0u32.to_le_bytes());
    req.extend_from_slice(&0u32.to_le_bytes());
    let (p, b) = (utf16(parameters), utf16(body));
    req.extend_from_slice(&(p.len() as u32).to_le_bytes());
    req.extend_from_slice(&p);
    req.extend_from_slice(&(b.len() as u32).to_le_bytes());
    req.extend_from_slice(&b);
    req
}

fn link_wasi(linker: &mut Linker<()>) {
    const EBADF: i32 = 8;
    const ENOSYS: i32 = 52;
    let m = "wasi_snapshot_preview1";
    linker
        .func_wrap(m, "fd_write", |mut caller: Caller<'_, ()>, fd: i32, iovs: i32, n: i32, written: i32| -> i32 {
            let memory = caller.get_export("memory").unwrap().into_memory().unwrap();
            let data = memory.data_mut(&mut caller);
            let mut total = 0usize;
            for i in 0..n as usize {
                let at = iovs as usize + i * 8;
                let ptr = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
                let len = u32::from_le_bytes(data[at + 4..at + 8].try_into().unwrap()) as usize;
                if fd == 1 || fd == 2 {
                    eprint!("{}", String::from_utf8_lossy(&data[ptr..ptr + len]));
                }
                total += len;
            }
            data[written as usize..written as usize + 4].copy_from_slice(&(total as u32).to_le_bytes());
            0
        })
        .unwrap();
    linker
        .func_wrap(m, "random_get", |mut caller: Caller<'_, ()>, buf: i32, len: i32| -> i32 {
            let memory = caller.get_export("memory").unwrap().into_memory().unwrap();
            let data = memory.data_mut(&mut caller);
            for (i, b) in data[buf as usize..buf as usize + len as usize].iter_mut().enumerate() {
                *b = (i as u8).wrapping_mul(151).wrapping_add(7);
            }
            0
        })
        .unwrap();
    linker
        .func_wrap(m, "clock_time_get", |mut caller: Caller<'_, ()>, _id: i32, _prec: i64, out: i32| -> i32 {
            static START: OnceLock<Instant> = OnceLock::new();
            let ns = START.get_or_init(Instant::now).elapsed().as_nanos() as u64 + 1;
            let memory = caller.get_export("memory").unwrap().into_memory().unwrap();
            memory.data_mut(&mut caller)[out as usize..out as usize + 8].copy_from_slice(&ns.to_le_bytes());
            0
        })
        .unwrap();
    linker
        .func_wrap(m, "environ_sizes_get", |mut caller: Caller<'_, ()>, count: i32, size: i32| -> i32 {
            let memory = caller.get_export("memory").unwrap().into_memory().unwrap();
            let data = memory.data_mut(&mut caller);
            data[count as usize..count as usize + 4].fill(0);
            data[size as usize..size as usize + 4].fill(0);
            0
        })
        .unwrap();
    linker.func_wrap(m, "environ_get", |_: i32, _: i32| -> i32 { 0 }).unwrap();
    linker
        .func_wrap(m, "proc_exit", |code: i32| -> wasmtime::Result<()> {
            Err(wasmtime::format_err!("compiler.wasm proc_exit({code})"))
        })
        .unwrap();
    linker.func_wrap(m, "sched_yield", || -> i32 { 0 }).unwrap();
    linker.func_wrap(m, "fd_close", |_: i32| -> i32 { EBADF }).unwrap();
    linker.func_wrap(m, "fd_fdstat_get", |_: i32, _: i32| -> i32 { EBADF }).unwrap();
    linker.func_wrap(m, "fd_filestat_get", |_: i32, _: i32| -> i32 { EBADF }).unwrap();
    linker.func_wrap(m, "fd_prestat_get", |_: i32, _: i32| -> i32 { EBADF }).unwrap();
    linker.func_wrap(m, "fd_prestat_dir_name", |_: i32, _: i32, _: i32| -> i32 { EBADF }).unwrap();
    linker.func_wrap(m, "fd_read", |_: i32, _: i32, _: i32, _: i32| -> i32 { EBADF }).unwrap();
    linker.func_wrap(m, "fd_readdir", |_: i32, _: i32, _: i32, _: i64, _: i32| -> i32 { EBADF }).unwrap();
    linker.func_wrap(m, "fd_seek", |_: i32, _: i64, _: i32, _: i32| -> i32 { EBADF }).unwrap();
    linker.func_wrap(m, "path_filestat_get", |_: i32, _: i32, _: i32, _: i32, _: i32| -> i32 { EBADF }).unwrap();
    linker
        .func_wrap(m, "path_open", |_: i32, _: i32, _: i32, _: i32, _: i32, _: i64, _: i64, _: i32, _: i32| -> i32 {
            EBADF
        })
        .unwrap();
    linker.func_wrap(m, "path_readlink", |_: i32, _: i32, _: i32, _: i32, _: i32, _: i32| -> i32 { EBADF }).unwrap();
    linker.func_wrap(m, "poll_oneoff", |_: i32, _: i32, _: i32, _: i32| -> i32 { ENOSYS }).unwrap();
}

/// `compiler.wasm` on the host's own Wasmtime (no KVM): seeded with the
/// host's runtime, it answers the guest's wire protocol, within the guest
/// engine's 512 KiB Wasm stack.
#[test]
fn host_wasmtime_runs_seeded_compiler_wasm() {
    let f = fixture();
    let mut config = Config::new();
    config.max_wasm_stack(512 << 10);
    let engine = Engine::new(&config).unwrap();
    let t = Instant::now();
    let module = Module::new(&engine, &f.compiler_wasm).unwrap();
    eprintln!("[compiler.wasm] host compile {:.1} s", t.elapsed().as_secs_f64());
    let mut linker = Linker::new(&engine);
    link_wasi(&mut linker);
    let mut store = Store::new(&engine, ());
    let instance = linker.instantiate(&mut store, &module).unwrap();
    let memory = instance.get_memory(&mut store, "memory").unwrap();
    let initial_memory = memory.data_size(&store);
    let init = instance.get_typed_func::<(i64, i32, i32), i32>(&mut store, "compiler_init").unwrap();
    let alloc = instance.get_typed_func::<i32, i32>(&mut store, "compiler_alloc").unwrap();
    let seed = instance.get_typed_func::<(i32, i32, i32, i32), i32>(&mut store, "compiler_seed_runtime").unwrap();
    let compile = instance.get_typed_func::<(i32, i32), i64>(&mut store, "compiler_compile").unwrap();
    assert_eq!(init.call(&mut store, (GC_HEAP_BYTES as i64, 0, 0)).unwrap(), 0);
    let manifest = &f.runtime_seed[16..16 + f.runtime_manifest_len];
    let wasm = &f.runtime_seed[16 + f.runtime_manifest_len..16 + f.runtime_manifest_len + f.runtime_wasm_len];
    let mut copy = |bytes: &[u8]| {
        let ptr = alloc.call(&mut store, bytes.len() as i32).unwrap();
        memory.write(&mut store, ptr as usize, bytes).unwrap();
        ptr
    };
    let (m, w) = (copy(manifest), copy(wasm));
    assert_eq!(seed.call(&mut store, (m, manifest.len() as i32, w, wasm.len() as i32)).unwrap(), 0);
    // Function (Tier-0 eval data), then an async function (native `.cwasm`).
    for (round, (kind, params, body)) in
        [(0, "a", "return a * 2;"), (0, "a", "return a + 40;"), (2, "x", "return await x;"), (1, "n", "yield n;"), (4, "", "({x: 1}).x * 2"), (8, "", "var q = 1; q + 1")].iter().enumerate()
    {
        let req = dynamic_request(*kind, params, body);
        let ptr = alloc.call(&mut store, req.len() as i32).unwrap();
        memory.write(&mut store, ptr as usize, &req).unwrap();
        let t = Instant::now();
        let located = compile.call(&mut store, (ptr, req.len() as i32)).unwrap() as u64;
        let elapsed = t.elapsed();
        let (at, len) = ((located & 0xffff_ffff) as usize, (located >> 32) as usize);
        let resp = memory.data(&store)[at..at + len].to_vec();
        eprintln!(
            "[compiler.wasm] round {round}: {:.2} ms, response {} B action {} memory {} -> {} MiB",
            elapsed.as_secs_f64() * 1e3,
            resp.len(),
            resp[0],
            initial_memory >> 20,
            memory.data_size(&store) >> 20
        );
        assert!(resp[0] == 5 || resp[0] == 4, "expected a unit: {resp:?}");
    }
}

/// Grand Unified Bare-Metal Microservice Test (`BM-1 + BM-2 + BM-3 + BM-4`
/// under standalone `qemu-system-x86_64` with **zero `unikernel-vmm` process**):
/// - **BM-1**: PVH `-kernel` bare-metal boot, 16550 UART `COM1`, CMOS RTC, TSC
///   calibration, and `RDSEED`/`RDRAND`;
/// - **BM-2**: Ring-0 PCIe NVMe 1.4 driver against QEMU `-device nvme` mounting
///   a FAT32 `/nvme` volume pre-populated with ES modules & JSON;
/// - **BM-3**: Ring-0 PCI `virtio-net` + `#![no_std]` `smoltcp` TCP/IP HTTP/1.1
///   keep-alive server (`FLAG_RING0_NET | FLAG_REQUEST_LOOP`) serving live TCP
///   traffic forwarded into the guest NIC;
/// - **BM-4**: Ring-0 self-hosted Slot 0 `compiler.cwasm` compiling `eval`,
///   `new Function`, `Function.prototype.toString()`, dynamic ES module
///   `await import("/nvme/plugin.mjs")` (with transitive relative
///   `import "./helper.mjs"` + `import.meta.url`), and JSON module
///   `await import("/nvme/config.jsn", { with: { type: "json" } })` on-the-fly
///   inside Ring 0 while answering live HTTP requests!
#[test]
fn qemu_bare_metal_full_stack_nvme_smoltcp_and_dynamic_import_without_vmm() {
    use offscript_unikernel_abi::{FLAG_REQUEST_LOOP, FLAG_RING0_NET, FLAG_RING0_NVME};
    use offscript_unikernel_vmm::bare_image::{BareMetalPack, build_fat32_volume};
    use offscript_unikernel_vmm::dynamic_host::pack_compiler_with_seed;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::process::Stdio;
    use std::time::Duration;

    let qemu_bin = std::env::var_os("PATH").unwrap_or_default();
    let Some(qemu) = std::env::split_paths(&qemu_bin)
        .chain([PathBuf::from("/run/current-system/sw/bin")])
        .map(|d| d.join("qemu-system-x86_64"))
        .find(|p| p.is_file())
    else {
        eprintln!("qemu-system-x86_64 not installed; skipping bare-metal full-stack test");
        return;
    };

    let f = fixture();
    let root = repo_root();
    let elf_path = root.join("target/x86_64-unknown-none/test262/offscript-unikernel");

    // Pick a free loopback TCP port for QEMU user-net `hostfwd` -> guest `:8080`.
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };

    // 1. Build a FAT32 NVMe disk image containing ES modules + JSON config.
    let dir = f.cache_dir.join("bm_full_stack");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let nvme_img = dir.join("nvme.img");
    let plugin_mjs = br#"import { scale } from "./helper.mjs";
export const metaUrl = import.meta.url;
export function compute(n) {
    return scale(n) + 7;
}
"#;
    let helper_mjs = br#"export function scale(x) { return x * 10; }
"#;
    let config_json = br#"{"service":"offscript-bare-metal","factor":4}"#;
    let mut fat_vol = build_fat32_volume(
        &[
            ("PLUGIN.MJS", plugin_mjs),
            ("HELPER.MJS", helper_mjs),
            ("CONFIG.JSN", config_json),
        ],
        "OFFSNVME",
    )
    .expect("building FAT32 NVMe volume");
    if fat_vol.len() < (16 << 20) {
        fat_vol.resize(16 << 20, 0);
    }
    std::fs::write(&nvme_img, &fat_vol).unwrap();

    // 2. Compile a split `--link runtime` bare-metal HTTP microservice (`serve(...)`).
    let vm_src = std::fs::read_to_string(root.join("src/unikernel_vm.rs")).unwrap();
    let grab = |name: &str| {
        let start = vm_src.find(&format!("const {name}: &str = r#\"")).unwrap();
        let rest = &vm_src[start..];
        let open = rest.find("r#\"").unwrap() + 3;
        let close = rest[open..].find("\"#;").unwrap();
        rest[open..open + close].to_owned()
    };
    let handler_js = r#"
__es.module_set_referrer("/nvme/__entry__.mjs");
let turn = 0;
serve(async (req) => {
    turn += 1;
    const u = new URL(req.url);
    const seed = Number(u.searchParams.get("seed") || "0");
    const plugin = await import("/nvme/plugin.mjs");
    const pluginAgain = await import("/nvme/plugin.mjs");
    const cfg = (await import("/nvme/config.jsn", { with: { type: "json" } })).default;
    const dynFn = new Function("x", "return x + 1000;");
    const evalBonus = (0, eval)("21 * 2");
    const out = plugin.compute(seed * cfg.factor);
    return Response.json({
        turn,
        method: req.method,
        path: u.pathname,
        service: cfg.service,
        sameModule: plugin === pluginAgain,
        metaUrl: plugin.metaUrl,
        out,
        dyn: dynFn(out),
        srcOk: dynFn.toString().includes("x + 1000"),
        evalBonus,
        yearOk: Date.now() >= 1735689600000,
        uuidLen: crypto.randomUUID().length
    });
});
"#;
    let wrapped_js = format!(
        "{}\n{}\n{}",
        grab("VM_HTTP_PRELUDE"),
        handler_js,
        grab("VM_HTTP_EPILOGUE").replacen("__OFFSCRIPT_VM_LAZY_REQUEST__", "false", 1)
    );
    let unit_cwasm = compile_script(f, "bm_unified_server", &wrapped_js);
    let compiler_blob = pack_compiler_with_seed(&f.compiler_cwasm, &f.runtime_seed);
    let mut pack_builder = BareMetalPack::new(unit_cwasm.as_slice())
        .with_runtime_cwasm(f.runtime_cwasm.as_slice())
        .with_compiler_cwasm(compiler_blob)
        .with_gc_heap_initial_bytes(GC_HEAP_BYTES)
        .with_flags(FLAG_RING0_NVME | FLAG_RING0_NET | FLAG_REQUEST_LOOP);
    pack_builder.control_mut().net_listen_port = 8080;
    let pack = pack_builder.to_bytes().expect("building unified OFFSBM01 pack");
    let pack_path = dir.join("unified.bm");
    std::fs::write(&pack_path, &pack).unwrap();

    // 3. Boot standalone QEMU with NVMe + virtio-net and ZERO unikernel-vmm!
    let t0 = Instant::now();
    let mut child = std::process::Command::new(&qemu)
        .args([
            "-machine",
            "q35",
            "-m",
            "2048M",
            "-accel",
            "kvm",
            "-cpu",
            "host",
            "-nodefaults",
            "-no-reboot",
            "-display",
            "none",
            "-serial",
            "stdio",
            "-drive",
            &format!("file={},if=none,id=nv0,format=raw", nvme_img.display()),
            "-device",
            "nvme,drive=nv0,serial=OFFSBMFULL",
            "-netdev",
            &format!("user,id=n0,hostfwd=tcp:127.0.0.1:{port}-:8080"),
            "-device",
            "virtio-net-pci-transitional,netdev=n0",
            "-kernel",
            elf_path.to_str().unwrap(),
            "-initrd",
            pack_path.to_str().unwrap(),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawning qemu-system-x86_64");

    // 4. Send two real HTTP/1.1 requests over TCP into the bare-metal unikernel!
    let mut send_http_get = |path_and_query: &str| -> Result<String, String> {
        let deadline = Instant::now() + Duration::from_secs(25);
        while Instant::now() < deadline {
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!("QEMU exited prematurely with {status}"));
            }
            let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) else {
                std::thread::sleep(Duration::from_millis(25));
                continue;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
            let req = format!(
                "GET {path_and_query} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
            );
            if stream.write_all(req.as_bytes()).is_err() {
                std::thread::sleep(Duration::from_millis(25));
                continue;
            }
            let mut resp = Vec::new();
            let _ = stream.read_to_end(&mut resp);
            if !resp.is_empty() {
                return Ok(String::from_utf8_lossy(&resp).into_owned());
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        Err(String::from("timed out waiting for bare-metal HTTP response"))
    };

    let r1 = send_http_get("/compute?seed=3");
    let t_first = t0.elapsed();
    let t2_start = Instant::now();
    let r2 = r1.as_ref().ok().map(|_| send_http_get("/compute?seed=5"));
    let t_second = t2_start.elapsed();

    let _ = child.kill();
    let output = child.wait_with_output().expect("reaping QEMU");
    let serial = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    let resp1 = r1.unwrap_or_else(|e| panic!("{e}\nserial:\n{serial}\nstderr:\n{stderr}"));
    let resp2 = r2
        .unwrap()
        .unwrap_or_else(|e| panic!("{e}\nserial:\n{serial}\nstderr:\n{stderr}"));

    eprintln!(
        "[bm-unified] pack={} MiB req1(cold boot + NVMe + compiler.cwasm)={:.1} ms, req2(warm)={:.2} ms\nresp1: {}\nresp2: {}",
        pack.len() >> 20,
        t_first.as_secs_f64() * 1e3,
        t_second.as_secs_f64() * 1e3,
        resp1.lines().last().unwrap_or(""),
        resp2.lines().last().unwrap_or("")
    );

    assert!(resp1.starts_with("HTTP/1.1 200"), "unexpected HTTP status:\n{resp1}");
    let body1 = resp1.split("\r\n\r\n").nth(1).unwrap_or("").trim();
    assert_eq!(
        body1,
        r#"{"turn":1,"method":"GET","path":"/compute","service":"offscript-bare-metal","sameModule":true,"metaUrl":"file:///nvme/plugin.mjs","out":127,"dyn":1127,"srcOk":true,"evalBonus":42,"yearOk":true,"uuidLen":36}"#
    );
    assert!(resp2.starts_with("HTTP/1.1 200"), "unexpected HTTP status 2:\n{resp2}");
    let body2 = resp2.split("\r\n\r\n").nth(1).unwrap_or("").trim();
    assert_eq!(
        body2,
        r#"{"turn":2,"method":"GET","path":"/compute","service":"offscript-bare-metal","sameModule":true,"metaUrl":"file:///nvme/plugin.mjs","out":207,"dyn":1207,"srcOk":true,"evalBonus":42,"yearOk":true,"uuidLen":36}"#
    );
}
