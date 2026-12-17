//! End-to-end KVM integration tests for Track B Ring-0 Host Capabilities:
//! 1. Bit-exact musl 1.2.3 `Math.*` parity (`exp`, `log`, `log2`, `cbrt`, `sinh`, `cosh`, `asinh`, `acosh`, `hypot`, `pow`).
//! 2. Shared Read-Only Slot 0 `Intl` (`FSI1` + `intl.cwasm`), `Normalizer` (`normalizer.cwasm`),
//!    and IANA `TZif` (`FSTZ1` + `temporal.cwasm`) with 0-VMEXIT Slot 0 execution + host `jiff` fallback.
//! 3. Web Crypto (`getRandomValues`, `randomUUID`, `digest`, HMAC `sign`/`verify`, AES-GCM `encrypt`/`decrypt`)
//!    and Web Compression (`gzip`, `deflate`, `deflate-raw`, `brotli`).
//! 4. Async Outbound `fetch()` over `HC_YIELD_ASYNC` with **Scale-to-Zero Durable `L2` Hibernation & Resume**
//!    (capture `L2`, destroy `WarmVm` completely, restore into brand-new `WarmVm`, deliver HTTP 200 JSON,
//!    and combine `Intl` + `Temporal` + pre-hibernation `CryptoKey` + `CompressionStream`!).

use kvm_ioctls::Kvm;
use offscript_unikernel_abi::*;
use offscript_unikernel_vmm::host_capabilities::{
    FetchResponseSpec, extract_async_fetch_from_snapshot, load_default_intl_data_blob,
    pack_default_tzif_blob, stage_async_fetch_response,
};
use offscript_unikernel_vmm::snapshot::{
    MaterializedSnapshot, SnapshotLayer, SuspendOutcome, WarmVm, sha256_bytes,
};
use offscript_unikernel_vmm::{RunRequest, UnikernelImage, precompile_for_unikernel};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

struct FullCapabilitiesFixture {
    kernel: UnikernelImage,
    cache_dir: PathBuf,
    hf_compiler: PathBuf,
    l0_sha256: [u8; 32],
    l0_template: MaterializedSnapshot,
    intl_blob_len: usize,
    tz_blob_len: usize,
    slot0_total_bytes: usize,
}

fn repo_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().unwrap().parent().unwrap().to_path_buf()
}

fn offscript_cli() -> PathBuf {
    repo_root().join("target/test262/offscript")
}

/// Build a tiny one-file helper linked against the already-built `liboffscript.rlib`
/// so tests can compile real split JS units with `JavascriptOptions { host_fetch: true }`
/// against the exact `script+host_fetch` shared runtime without touching CLI flags.
fn build_host_fetch_compiler(root: &PathBuf, cache_dir: &PathBuf) -> PathBuf {
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let mut deps_dir = None;
    let mut rlib_path = None;
    for profile in ["test262", "release", "debug"] {
        let candidate_deps = target_dir.join(profile).join("deps");
        let Ok(entries) = std::fs::read_dir(&candidate_deps) else {
            continue;
        };
        let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(s) = name.to_str() else { continue };
            if s.starts_with("liboffscript-") && s.ends_with(".rlib") {
                let mtime = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                if best.as_ref().is_none_or(|(t, _)| mtime > *t) {
                    best = Some((mtime, entry.path()));
                }
            }
        }
        if let Some((_, p)) = best {
            deps_dir = Some(candidate_deps);
            rlib_path = Some(p);
            break;
        }
    }
    let deps_dir = deps_dir.expect("locating target/<profile>/deps for liboffscript.rlib");
    let rlib_path = rlib_path.expect("locating built liboffscript-*.rlib");

    let helper_rs = cache_dir.join("hf_compile.rs");
    let helper_bin = cache_dir.join("hf_compile");
    std::fs::write(
        &helper_rs,
        r#"fn main() {
    let args: Vec<String> = std::env::args().collect();
    let src = std::fs::read_to_string(&args[1]).expect("reading js source");
    let opts = offscript::JavascriptOptions {
        host_fetch: true,
        ..Default::default()
    };
    let art = offscript::units::compile_script(&src, opts).expect("compiling host_fetch split unit");
    std::fs::write(&args[2], &art.wasm).expect("writing unit wasm");
}
"#,
    )
    .expect("writing hf_compile.rs");
    let out = std::process::Command::new("rustc")
        .args(["--edition", "2024"])
        .arg(&helper_rs)
        .arg("-o")
        .arg(&helper_bin)
        .arg("-L")
        .arg(format!("dependency={}", deps_dir.display()))
        .arg("--extern")
        .arg(format!("offscript={}", rlib_path.display()))
        .output()
        .expect("invoking rustc to build host_fetch split-unit compiler");
    assert!(
        out.status.success(),
        "building hf_compile failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    helper_bin
}

fn full_fixture() -> &'static FullCapabilitiesFixture {
    static FIXTURE: OnceLock<FullCapabilitiesFixture> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let kvm = Kvm::new().expect("opening /dev/kvm");
        let root = repo_root();
        let elf_bytes = std::fs::read(
            root.join("target/x86_64-unknown-none/test262/offscript-unikernel"),
        )
        .expect("reading built offscript-unikernel ELF");

        let pid = std::process::id();
        let cache_dir = std::env::temp_dir().join(format!("offscript_caps_fixture_{pid}"));
        let _ = std::fs::remove_dir_all(&cache_dir);
        std::fs::create_dir_all(&cache_dir).expect("creating temp cache dir");

        let hf_compiler = build_host_fetch_compiler(&root, &cache_dir);

        // Compile a seed unit with `host_fetch: true` so the exact matching
        // `script+host_fetch` runtime.wasm is built & cached in `cache_dir/runtimes/`.
        let seed_src = cache_dir.join("seed.js");
        let seed_out = cache_dir.join("seed.wasm");
        std::fs::write(&seed_src, "console.log('seed');\n").unwrap();
        let out = std::process::Command::new(&hf_compiler)
            .env("OFFSCRIPT_CACHE_DIR", &cache_dir)
            .arg(&seed_src)
            .arg(&seed_out)
            .output()
            .expect("running hf_compile for seed");
        assert!(
            out.status.success(),
            "seed host_fetch compile failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let runtimes_dir = cache_dir.join("runtimes");
        let runtime_wasm_path = std::fs::read_dir(&runtimes_dir)
            .expect("reading cached runtimes dir")
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .find(|p| {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                name.starts_with("runtime-v24-script-")
                    && name.ends_with(".wasm")
                    && !name.ends_with("-tier0-entry.wasm")
            })
            .expect("finding cached script+host_fetch runtime-v24-script-*.wasm");
        let runtime_wasm = std::fs::read(&runtime_wasm_path).expect("reading host_fetch runtime.wasm");
        let regex_wasm = std::fs::read(root.join("src/regex_engine.wasm")).unwrap();
        let norm_wasm = std::fs::read(root.join("src/normalizer.wasm")).unwrap();
        let temporal_wasm = std::fs::read(root.join("src/temporal.wasm")).unwrap();
        let intl_wasm = std::fs::read(root.join("src/intl.wasm")).unwrap();

        let runtime_cwasm = precompile_for_unikernel(&runtime_wasm, 2 << 20).unwrap();
        let regex_cwasm =
            offscript_unikernel_vmm::precompile_aux_for_unikernel(&regex_wasm, 2 << 20).unwrap();
        let norm_cwasm =
            offscript_unikernel_vmm::precompile_aux_for_unikernel(&norm_wasm, 2 << 20).unwrap();
        let temporal_cwasm =
            offscript_unikernel_vmm::precompile_aux_for_unikernel(&temporal_wasm, 2 << 20)
                .unwrap();
        let intl_cwasm =
            offscript_unikernel_vmm::precompile_aux_for_unikernel(&intl_wasm, 2 << 20).unwrap();

        let intl_data = load_default_intl_data_blob()
            .expect("locating built FSI1 intl-data.bin for Slot 0");
        let tz_data = pack_default_tzif_blob().expect("packing FSTZ1 IANA TZif blob for Slot 0");

        let kernel = UnikernelImage::load_elf_with_capabilities(
            &elf_bytes,
            Some(&runtime_cwasm),
            [
                Some(&regex_cwasm),
                Some(&norm_cwasm),
                Some(&temporal_cwasm),
                Some(&intl_cwasm),
            ],
            Some(&intl_data),
            Some(&tz_data),
            HOST_CAP_ALL,
        )
        .expect("packing full Slot 0 capability image");

        let slot0_total_bytes = kernel.slot0.len();
        let l0_layer = WarmVm::capture_l0_base(&kvm, &kernel, 24 << 20, 2 << 20)
            .expect("capturing L0 base snapshot with full capabilities");
        let l0_bytes_zstd = l0_layer.to_bytes(true).expect("serializing L0");
        let l0_sha256 = sha256_bytes(&l0_bytes_zstd);
        let decoded_l0 = SnapshotLayer::from_bytes(&l0_bytes_zstd).expect("deserializing L0");
        let l0_template =
            MaterializedSnapshot::from_layers(&decoded_l0, &[]).expect("materializing L0 memfd");

        eprintln!(
            "Full Capability Slot 0 Fixture:\n  Slot 0 RO total={} MiB (runtime={} KiB, regex={} KiB, norm={} KiB, temporal={} KiB, intl={} KiB, FSI1={} KiB, FSTZ1={} KiB)\n  L0 snapshot: pages={}, zstd={} KiB",
            slot0_total_bytes >> 20,
            runtime_cwasm.len() / 1024,
            regex_cwasm.len() / 1024,
            norm_cwasm.len() / 1024,
            temporal_cwasm.len() / 1024,
            intl_cwasm.len() / 1024,
            intl_data.len() / 1024,
            tz_data.len() / 1024,
            decoded_l0.pages.len(),
            l0_bytes_zstd.len() / 1024,
        );

        FullCapabilitiesFixture {
            kernel,
            cache_dir,
            hf_compiler,
            l0_sha256,
            l0_template,
            intl_blob_len: intl_data.len(),
            tz_blob_len: tz_data.len(),
            slot0_total_bytes,
        }
    })
}

fn compile_split_unit(fix: &FullCapabilitiesFixture, name: &str, js_source: &str) -> Vec<u8> {
    let src_path = fix.cache_dir.join(format!("{name}.js"));
    let out_path = fix.cache_dir.join(format!("{name}.wasm"));
    std::fs::write(&src_path, js_source).unwrap();
    let out = std::process::Command::new(&fix.hf_compiler)
        .env("OFFSCRIPT_CACHE_DIR", &fix.cache_dir)
        .arg(&src_path)
        .arg(&out_path)
        .output()
        .expect("running hf_compile");
    assert!(
        out.status.success(),
        "hf_compile ({name}) failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let wasm = std::fs::read(&out_path).expect("reading compiled unit.wasm");
    precompile_for_unikernel(&wasm, 2 << 20).expect("precompiling unit.cwasm")
}

fn run_with_host_offscript_cli(name: &str, js_source: &str) -> String {
    let cli = offscript_cli();
    let path = std::env::temp_dir().join(format!("offscript_ref_{}_{name}.js", std::process::id()));
    std::fs::write(&path, js_source).unwrap();
    let out = std::process::Command::new(&cli)
        .env("TZ", "UTC")
        .arg("run")
        .arg(&path)
        .output()
        .expect("running reference offscript CLI");
    let _ = std::fs::remove_file(&path);
    assert!(
        out.status.success(),
        "reference offscript run ({name}) failed:\nstderr={}\nstdout={}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn default_js_req() -> RunRequest<'static> {
    RunRequest {
        export_name: "wasi:cli/run@0.2.1#run",
        call_kind: CALL_OFFSCRIPT_RUN,
        gc_heap_initial_bytes: 2 << 20,
        slot3_size_bytes: 24 << 20,
        ..Default::default()
    }
}

#[test]
fn kvm_musl_math_bit_exact_parity() {
    let kvm = Kvm::new().expect("opening /dev/kvm");
    let fix = full_fixture();

    let js = r#"
const f64 = new Float64Array(1);
const u64 = new BigUint64Array(f64.buffer);
function hex(x) {
    f64[0] = x;
    return u64[0].toString(16).padStart(16, "0");
}
const results = [
    ["exp(1.0)", hex(Math.exp(1.0))],
    ["exp(-708.5)", hex(Math.exp(-708.5))],
    ["log(1.0)", hex(Math.log(1.0))],
    ["log(2.5)", hex(Math.log(2.5))],
    ["log2(3.0)", hex(Math.log2(3.0))],
    ["log2(1.02)", hex(Math.log2(1.02))],
    ["pow(2.0,1.5)", hex(Math.pow(2.0, 1.5))],
    ["pow(3.7,4.2)", hex(Math.pow(3.7, 4.2))],
    ["cbrt(2.5)", hex(Math.cbrt(2.5))],
    ["cbrt(-27.0)", hex(Math.cbrt(-27.0))],
    ["hypot(1.0,2.0)", hex(Math.hypot(1.0, 2.0))],
    ["hypot(1e200,2e200)", hex(Math.hypot(1e200, 2e200))],
    ["sinh(0.3)", hex(Math.sinh(0.3))],
    ["cosh(0.3)", hex(Math.cosh(0.3))],
    ["asinh(1.5)", hex(Math.asinh(1.5))],
    ["acosh(2.5)", hex(Math.acosh(2.5))],
    ["atan2(-0,-1)", hex(Math.atan2(-0, -1))],
];
for (const [k, v] of results) {
    console.log(k + "=" + v);
}
"#;

    let expected = run_with_host_offscript_cli("musl_math", js);
    let unit = compile_split_unit(fix, "musl_math", js);
    let mut vm = WarmVm::restore_from_layers(
        &kvm,
        &fix.kernel,
        &fix.l0_template,
        &[],
        Some(&unit),
        [1, 2, 3, 4],
        1,
    )
    .expect("restoring musl_math VM from L0");
    let rep = vm.run_to_completion(&default_js_req()).expect("running musl_math");

    eprintln!(
        "musl_math parity: kvm_run={} us, dirty={} KiB, exits={}, host_calls={}",
        rep.kvm_run_micros,
        rep.dirty_slot3_pages * 4,
        rep.exits,
        vm.host_call_count(),
    );

    assert_eq!(rep.status, STATUS_OK, "console: {}", rep.console);
    assert_eq!(rep.console, expected, "bit-exact musl 1.2.3 parity mismatch!");
    // Spot-check pinned musl 1.2.3 reference hex values directly:
    assert!(rep.console.contains("exp(1.0)=4005bf0a8b145769"));
    assert!(rep.console.contains("cbrt(2.5)=3ff5b7209557b0ed"));
    assert!(rep.console.contains("pow(2.0,1.5)=4006a09e667f3bcd"));
    assert!(rep.console.contains("hypot(1.0,2.0)=4001e3779b97f4a8"));
    assert!(rep.console.contains("sinh(0.3)=3fd37d42af54b926"));
    assert!(rep.console.contains("cosh(0.3)=3ff0b9b4e0b6ec4c"));
    assert_eq!(rep.exits, 1, "musl_math must execute with 0 host exits");
    assert_eq!(vm.host_call_count(), 0);
}

#[test]
fn kvm_slot0_intl_and_iana_tzif_temporal_and_date() {
    let kvm = Kvm::new().expect("opening /dev/kvm");
    let fix = full_fixture();
    assert!(fix.intl_blob_len > 1_000_000, "expected full FSI1 Intl blob in Slot 0");
    assert!(fix.tz_blob_len > 10_000, "expected packed FSTZ1 IANA TZif blob in Slot 0");
    assert!(fix.slot0_total_bytes > 0);

    // Part A: Pure Slot 0 bundled IANA TZif Temporal test — verify ZERO host calls!
    let tz_slot0_js = r#"
const winterNy = Temporal.Instant.from("2026-01-15T12:00:00Z").toZonedDateTimeISO("America/New_York");
const summerNy = Temporal.Instant.from("2026-07-15T12:00:00Z").toZonedDateTimeISO("America/New_York");
const tokyo = Temporal.Instant.from("2026-07-15T12:00:00Z").toZonedDateTimeISO("Asia/Tokyo");
const londonSummer = Temporal.Instant.from("2026-07-15T12:00:00Z").toZonedDateTimeISO("Europe/London");
const sydneyWinter = Temporal.Instant.from("2026-07-15T12:00:00Z").toZonedDateTimeISO("Australia/Sydney");
const sydneySummer = Temporal.Instant.from("2026-01-15T12:00:00Z").toZonedDateTimeISO("Australia/Sydney");
// Spring-forward gap in America/New_York (2026-03-08 02:30 -> jumps to 03:30 EDT)
const gap = Temporal.ZonedDateTime.from("2026-03-08T02:30:00[America/New_York]", { disambiguation: "compatible" });
// Fall-back fold in America/New_York (2026-11-01 01:30 -> occurs twice: -04:00 then -05:00)
const foldEarlier = Temporal.ZonedDateTime.from("2026-11-01T01:30:00[America/New_York]", { disambiguation: "earlier" });
const foldLater = Temporal.ZonedDateTime.from("2026-11-01T01:30:00[America/New_York]", { disambiguation: "later" });
// Future 2040 date (exercises POSIX TZ string evaluator!)
const futureNy = Temporal.Instant.from("2040-07-04T18:00:00Z").toZonedDateTimeISO("America/New_York");
// Normalizer lazy engine from Slot 0
const norm = "\u0065\u0301".normalize("NFC") === "\u00e9";
// Date local-time methods (Slot 0 TZif / UTC default, 0 host calls)
const d = new Date("2026-07-04T18:30:00Z");
const dOff = d.getTimezoneOffset();
const dStr = d.toString();
console.log("ny-winter=" + winterNy.toString());
console.log("ny-summer=" + summerNy.toString());
console.log("tokyo=" + tokyo.toString());
console.log("london=" + londonSummer.toString());
console.log("sydney-jul=" + sydneyWinter.toString());
console.log("sydney-jan=" + sydneySummer.toString());
console.log("gap=" + gap.toString());
console.log("fold-earlier=" + foldEarlier.toString());
console.log("fold-later=" + foldLater.toString());
console.log("future-2040=" + futureNy.toString());
console.log("norm=" + norm);
console.log("date-off=" + dOff);
console.log("date-str=" + dStr);
"#;

    let expected_tz = run_with_host_offscript_cli("tz_slot0", tz_slot0_js);
    let unit_tz = compile_split_unit(fix, "tz_slot0", tz_slot0_js);
    let mut vm_tz = WarmVm::restore_from_layers(
        &kvm,
        &fix.kernel,
        &fix.l0_template,
        &[],
        Some(&unit_tz),
        [10, 20, 30, 40],
        10,
    )
    .unwrap();
    let rep_tz = vm_tz.run_to_completion(&default_js_req()).unwrap();
    eprintln!(
        "Slot 0 TZif + Temporal + Normalizer (ZERO VMEXITs!): kvm_run={} us, dirty={} KiB, exits={}, host_calls={}",
        rep_tz.kvm_run_micros,
        rep_tz.dirty_slot3_pages * 4,
        rep_tz.exits,
        vm_tz.host_call_count(),
    );
    assert_eq!(rep_tz.status, STATUS_OK, "console: {}", rep_tz.console);
    assert_eq!(rep_tz.console, expected_tz, "Slot 0 TZif Temporal output diverged from host jiff!");
    assert_eq!(
        vm_tz.host_call_count(),
        0,
        "bundled Slot 0 IANA TZif zones must take 0 host calls!"
    );
    assert_eq!(rep_tz.exits, 1);

    // Part B: Full Intl (NumberFormat, DateTimeFormat with IANA TZ, Collator, ListFormat, PluralRules)
    // + unbundled rare zone fallback (`Pacific/Kiritimati`, UTC+14).
    let intl_js = r#"
const usd = new Intl.NumberFormat("en-US", { style: "currency", currency: "USD" }).format(1234567.89);
const eur = new Intl.NumberFormat("de-DE", { style: "currency", currency: "EUR" }).format(1234.5);
const dtf = new Intl.DateTimeFormat("en-US", {
    timeZone: "America/New_York",
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
}).format(new Date("2026-07-04T18:30:00Z"));
const list = new Intl.ListFormat("en-US", { style: "long", type: "conjunction" }).format(["a", "b", "c"]);
const plural = new Intl.PluralRules("en-US").select(1) + "/" + new Intl.PluralRules("en-US").select(2);
const cmp = new Intl.Collator("en-US").compare("apple", "banana");
// Unbundled rare IANA zone falls back transparently to host jiff via HC_HOST_CALL:
const rare = Temporal.Instant.from("2026-07-04T12:00:00Z").toZonedDateTimeISO("Pacific/Kiritimati").toString();
console.log("usd=" + usd);
console.log("eur=" + eur);
console.log("dtf=" + dtf);
console.log("list=" + list);
console.log("plural=" + plural);
console.log("cmp=" + (cmp < 0));
console.log("rare=" + rare);
"#;

    let expected_intl = run_with_host_offscript_cli("intl_full", intl_js);
    let unit_intl = compile_split_unit(fix, "intl_full", intl_js);
    let mut vm_intl = WarmVm::restore_from_layers(
        &kvm,
        &fix.kernel,
        &fix.l0_template,
        &[],
        Some(&unit_intl),
        [11, 21, 31, 41],
        11,
    )
    .unwrap();
    let rep_intl = vm_intl.run_to_completion(&default_js_req()).unwrap();
    eprintln!(
        "Slot 0 Intl (FSI1 + intl.cwasm) + Rare TZ Fallback: kvm_run={} us, dirty={} KiB, exits={}, host_calls={}",
        rep_intl.kvm_run_micros,
        rep_intl.dirty_slot3_pages * 4,
        rep_intl.exits,
        vm_intl.host_call_count(),
    );
    assert_eq!(rep_intl.status, STATUS_OK, "console: {}", rep_intl.console);
    assert_eq!(rep_intl.console, expected_intl, "Intl output diverged from host offscript!");
    assert!(rep_intl.console.contains("usd=$1,234,567.89"));
    assert!(rep_intl.console.contains("dtf=7/4/2026, 2:30"));
    assert!(rep_intl.console.contains("rare=2026-07-05T02:00:00+14:00[Pacific/Kiritimati]"));
    // Slot 0 `FSIC` resolves every locale fallback chain and canonicalization
    // in Ring 0; only the deliberately unbundled zone reaches host `jiff`
    // (1 `HOST_OP_TZ_GET` + 4 `HOST_OP_TZ_OFFSET`).
    assert!(
        vm_intl.host_call_count() <= 5,
        "Intl must not use HC_HOST_CALL (got {} calls)",
        vm_intl.host_call_count()
    );
}

#[test]
fn kvm_web_crypto_and_web_compression_full_roundtrip() {
    let kvm = Kvm::new().expect("opening /dev/kvm");
    let fix = full_fixture();

    let js = r#"
(async () => {
    const toHex = (buf) => Array.from(new Uint8Array(buf), b => b.toString(16).padStart(2, "0")).join("");

    // 1. crypto.getRandomValues + crypto.randomUUID
    const r1 = crypto.getRandomValues(new Uint8Array(32));
    const r2 = crypto.getRandomValues(new Uint8Array(32));
    const randOk = toHex(r1) !== toHex(r2) && r1.some(b => b !== 0);
    const uuid = crypto.randomUUID();
    const uuidOk = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(uuid);

    // 2. crypto.subtle.digest (SHA-256 & SHA-512)
    const enc = new TextEncoder();
    const dec = new TextDecoder();
    const sha256 = toHex(await crypto.subtle.digest("SHA-256", enc.encode("hello unikernel")));
    const sha512Len = (await crypto.subtle.digest("SHA-512", enc.encode("hello unikernel"))).byteLength;

    // 3. HMAC sign / verify / exportKey
    const hmacKey = await crypto.subtle.generateKey(
        { name: "HMAC", hash: "SHA-256" },
        true,
        ["sign", "verify"]
    );
    const msg = enc.encode("authenticated ring-0 payload");
    const sig = await crypto.subtle.sign("HMAC", hmacKey, msg);
    const hmacValid = await crypto.subtle.verify("HMAC", hmacKey, sig, msg);
    const hmacTampered = await crypto.subtle.verify("HMAC", hmacKey, sig, enc.encode("tampered"));
    const rawHmacLen = (await crypto.subtle.exportKey("raw", hmacKey)).byteLength;

    // 4. AES-GCM encrypt / decrypt with AAD + tamper rejection
    const aesKey = await crypto.subtle.generateKey(
        { name: "AES-GCM", length: 256 },
        true,
        ["encrypt", "decrypt"]
    );
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const aad = enc.encode("tenant-42");
    const secret = "top-secret-microvm-state-2026";
    const ct = await crypto.subtle.encrypt({ name: "AES-GCM", iv, additionalData: aad }, aesKey, enc.encode(secret));
    const pt = dec.decode(await crypto.subtle.decrypt({ name: "AES-GCM", iv, additionalData: aad }, aesKey, ct));
    let gcmRejectOk = false;
    try {
        await crypto.subtle.decrypt({ name: "AES-GCM", iv, additionalData: enc.encode("wrong-aad") }, aesKey, ct);
    } catch (e) {
        gcmRejectOk = true;
    }

    // 5. CompressionStream / DecompressionStream for ALL 4 formats: gzip, deflate, deflate-raw, brotli
    const payloadStr = "Offscript Ring-0 Unikernel Compression Test! ".repeat(200);
    const payloadBytes = enc.encode(payloadStr);
    async function roundTrip(format) {
        const cs = new CompressionStream(format);
        const cw = cs.writable.getWriter();
        const cr = cs.readable.getReader();
        const writeDone = cw.write(payloadBytes).then(() => cw.close());
        const compressedChunks = [];
        let compressedLen = 0;
        while (true) {
            const { value, done } = await cr.read();
            if (done) break;
            compressedChunks.push(value);
            compressedLen += value.byteLength;
        }
        await writeDone;

        const ds = new DecompressionStream(format);
        const dw = ds.writable.getWriter();
        const dr = ds.readable.getReader();
        const feedDone = (async () => {
            for (const c of compressedChunks) await dw.write(c);
            await dw.close();
        })();
        const outChunks = [];
        let total = 0;
        while (true) {
            const { value, done } = await dr.read();
            if (done) break;
            outChunks.push(value);
            total += value.byteLength;
        }
        await feedDone;
        const joined = new Uint8Array(total);
        let off = 0;
        for (const c of outChunks) {
            joined.set(c, off);
            off += c.byteLength;
        }
        return format + ":" + (dec.decode(joined) === payloadStr) + ":" + (compressedLen < payloadBytes.byteLength);
    }

    const compResults = [
        await roundTrip("gzip"),
        await roundTrip("deflate"),
        await roundTrip("deflate-raw"),
        await roundTrip("brotli"),
    ];

    console.log("crypto:", randOk, uuidOk, sha256, sha512Len, hmacValid, hmacTampered, rawHmacLen, pt === secret, gcmRejectOk);
    console.log("compression:", compResults.join(" "));
})();
"#;

    let expected = run_with_host_offscript_cli("crypto_comp", js);
    let unit = compile_split_unit(fix, "crypto_comp", js);
    let mut vm = WarmVm::restore_from_layers(
        &kvm,
        &fix.kernel,
        &fix.l0_template,
        &[],
        Some(&unit),
        [0x101, 0x202, 0x303, 0x404],
        20,
    )
    .unwrap();
    let rep = vm.run_to_completion(&default_js_req()).unwrap();
    eprintln!(
        "Web Crypto + Web Compression (gzip/deflate/deflate-raw/brotli): kvm_run={} us, dirty={} KiB, host_calls={}",
        rep.kvm_run_micros,
        rep.dirty_slot3_pages * 4,
        vm.host_call_count(),
    );

    assert_eq!(rep.status, STATUS_OK, "console: {}", rep.console);
    assert_eq!(rep.console, expected);
    assert!(rep.console.contains("compression: gzip:true:true deflate:true:true deflate-raw:true:true brotli:true:true"));
}

/// Ring-0 Web Crypto + `deflate`/`gzip` parity workload: every primitive,
/// mode, key, IV/tag size and padding/tamper/corruption edge case.
const RING0_CRYPTO_GZIP_JS: &str = r##"(async () => {
    const enc = new TextEncoder();
    const hex = (b) => Array.from(new Uint8Array(b), (x) => x.toString(16).padStart(2, "0")).join("");
    const short = async (b) => hex(await crypto.subtle.digest("SHA-256", b)).slice(0, 16);
    const out = [];
    const perf = [];
    const big = new Uint8Array(1 << 20);
    for (let i = 0; i < big.length; i++) big[i] = (Math.imul(i, 2654435761) >>> 24) ^ ((i >> 9) & 0x3f);
    const bytes = (n, seed) => {
        const a = new Uint8Array(n);
        for (let i = 0; i < n; i++) a[i] = (Math.imul(i + seed, 0x9e3779b1) >>> 23) & 0xff;
        return a;
    };
    const hashes = ["SHA-1", "SHA-256", "SHA-384", "SHA-512"];
    const time = async (name, mib, f) => {
        const t0 = performance.now();
        await f();
        const ms = Math.max(performance.now() - t0, 0.001);
        perf.push("perf:" + name + ":" + (mib / (ms / 1000)).toFixed(1) + " MiB/s (" + ms.toFixed(2) + " ms)");
    };

    // 1. Random (RDRAND) + randomUUID
    const r1 = crypto.getRandomValues(new Uint8Array(65536));
    const r2 = crypto.getRandomValues(new Uint8Array(65536));
    let diff = 0;
    for (let i = 0; i < r1.length; i++) diff += r1[i] !== r2[i];
    const uuid = crypto.randomUUID();
    out.push("random:" + (diff > 60000) + ":" + /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(uuid));

    // 2. Digests across block/padding boundaries
    const sizes = [0, 1, 55, 56, 63, 64, 111, 112, 127, 128, 1000, 65537];
    for (const h of hashes) {
        const parts = [];
        for (const n of sizes) parts.push(hex(await crypto.subtle.digest(h, big.subarray(0, n))).slice(0, 12));
        out.push(h + ":" + parts.join(","));
    }

    // 3. HMAC (short and longer-than-block keys)
    for (const h of hashes) {
        for (const klen of [20, 200]) {
            const key = await crypto.subtle.importKey("raw", bytes(klen, klen), { name: "HMAC", hash: h }, false, ["sign", "verify"]);
            const msg = big.subarray(0, 1000);
            const sig = await crypto.subtle.sign("HMAC", key, msg);
            const ok = await crypto.subtle.verify("HMAC", key, sig, msg);
            const bad = await crypto.subtle.verify("HMAC", key, sig, big.subarray(1, 1001));
            const shortSig = await crypto.subtle.verify("HMAC", key, sig.slice(0, 8), msg);
            out.push("hmac-" + h + "-" + klen + ":" + hex(sig).slice(0, 16) + ":" + ok + bad + shortSig);
        }
    }

    // 4. AES-GCM: key sizes, IV sizes, tag sizes, AAD, tamper
    for (const kbits of [128, 192, 256]) {
        const key = await crypto.subtle.importKey("raw", bytes(kbits / 8, kbits), "AES-GCM", false, ["encrypt", "decrypt"]);
        for (const [ivlen, tag] of [[12, 128], [16, 96], [8, 32], [1, 128], [32, 64]]) {
            const iv = bytes(ivlen, ivlen + kbits);
            const parts = [];
            for (const n of [0, 15, 16, 1000]) {
                const alg = { name: "AES-GCM", iv, additionalData: bytes(n % 37, 7), tagLength: tag };
                const ct = await crypto.subtle.encrypt(alg, key, big.subarray(0, n));
                const pt = new Uint8Array(await crypto.subtle.decrypt(alg, key, ct));
                let same = pt.length === n;
                for (let i = 0; same && i < n; i++) same = pt[i] === big[i];
                const tampered = new Uint8Array(ct);
                tampered[0] ^= 1;
                let rejected = false;
                try { await crypto.subtle.decrypt(alg, key, tampered); } catch (e) { rejected = e.name; }
                parts.push((await short(ct)).slice(0, 8) + "/" + ct.byteLength + "/" + same + "/" + rejected);
            }
            out.push("gcm-" + kbits + "-" + ivlen + "-" + tag + ":" + parts.join(","));
        }
    }

    // 5. AES-CBC (PKCS#7) + bad padding
    for (const kbits of [128, 192, 256]) {
        const key = await crypto.subtle.importKey("raw", bytes(kbits / 8, 3 * kbits), "AES-CBC", false, ["encrypt", "decrypt"]);
        const iv = bytes(16, 99);
        const parts = [];
        for (const n of [0, 15, 16, 33, 1000]) {
            const ct = await crypto.subtle.encrypt({ name: "AES-CBC", iv }, key, big.subarray(0, n));
            const pt = new Uint8Array(await crypto.subtle.decrypt({ name: "AES-CBC", iv }, key, ct));
            parts.push((await short(ct)).slice(0, 8) + "/" + ct.byteLength + "/" + (pt.length === n && pt.every((b, i) => b === big[i])));
        }
        let padErr = false;
        try { await crypto.subtle.decrypt({ name: "AES-CBC", iv }, key, bytes(32, 5)); } catch (e) { padErr = e.name; }
        out.push("cbc-" + kbits + ":" + parts.join(",") + ":" + padErr);
    }

    // 6. AES-CTR incl. low-bit counter wrap
    for (const kbits of [128, 256]) {
        const key = await crypto.subtle.importKey("raw", bytes(kbits / 8, 5 * kbits), "AES-CTR", false, ["encrypt", "decrypt"]);
        const parts = [];
        for (const length of [8, 64, 128]) {
            const counter = bytes(16, length);
            counter[15] = 0xfe;
            const ct = await crypto.subtle.encrypt({ name: "AES-CTR", counter, length }, key, big.subarray(0, 100));
            const pt = new Uint8Array(await crypto.subtle.decrypt({ name: "AES-CTR", counter, length }, key, ct));
            parts.push((await short(ct)).slice(0, 8) + "/" + pt.every((b, i) => b === big[i]));
        }
        out.push("ctr-" + kbits + ":" + parts.join(","));
    }

    // 7. AES-KW wrap / unwrap
    for (const kbits of [128, 192, 256]) {
        const kek = await crypto.subtle.importKey("raw", bytes(kbits / 8, 7 * kbits), "AES-KW", false, ["wrapKey", "unwrapKey"]);
        const inner = await crypto.subtle.importKey("raw", bytes(32, 11), "AES-GCM", true, ["encrypt"]);
        const wrapped = await crypto.subtle.wrapKey("raw", inner, kek, "AES-KW");
        const back = await crypto.subtle.unwrapKey("raw", wrapped, kek, "AES-KW", "AES-GCM", true, ["encrypt"]);
        out.push("kw-" + kbits + ":" + hex(wrapped).slice(0, 16) + ":" + (hex(await crypto.subtle.exportKey("raw", back)) === hex(bytes(32, 11))));
    }

    // 8. HKDF + PBKDF2
    for (const h of hashes) {
        const ikm = await crypto.subtle.importKey("raw", bytes(22, 1), "HKDF", false, ["deriveBits"]);
        const a = await crypto.subtle.deriveBits({ name: "HKDF", hash: h, salt: bytes(13, 2), info: bytes(10, 3) }, ikm, 512);
        const b = await crypto.subtle.deriveBits({ name: "HKDF", hash: h, salt: new Uint8Array(0), info: new Uint8Array(0) }, ikm, 256);
        const pw = await crypto.subtle.importKey("raw", enc.encode("password"), "PBKDF2", false, ["deriveBits"]);
        const c = await crypto.subtle.deriveBits({ name: "PBKDF2", hash: h, salt: enc.encode("salt"), iterations: 1000 }, pw, 520);
        out.push("kdf-" + h + ":" + hex(a).slice(0, 16) + ":" + hex(b).slice(0, 16) + ":" + hex(c).slice(0, 16) + "/" + c.byteLength);
    }

    // 9. generateKey (RDRAND) roundtrip
    const gk = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, true, ["encrypt", "decrypt"]);
    const gct = await crypto.subtle.encrypt({ name: "AES-GCM", iv: bytes(12, 1) }, gk, enc.encode("ring0"));
    out.push("genkey:" + new TextDecoder().decode(await crypto.subtle.decrypt({ name: "AES-GCM", iv: bytes(12, 1) }, gk, gct)) + ":" + (await crypto.subtle.exportKey("raw", gk)).byteLength);

    // 10. Compression: gzip / deflate / deflate-raw, chunked 1 MiB + corrupt input
    async function pump(stream, chunks) {
        const w = stream.writable.getWriter();
        const r = stream.readable.getReader();
        const done = (async () => { for (const c of chunks) await w.write(c); await w.close(); })().catch(() => {});
        const parts = [];
        let total = 0;
        while (true) {
            const { value, done: end } = await r.read();
            if (end) break;
            parts.push(value);
            total += value.byteLength;
        }
        await done;
        const joined = new Uint8Array(total);
        let off = 0;
        for (const p of parts) { joined.set(p, off); off += p.byteLength; }
        return joined;
    }
    const text = enc.encode("Offscript Ring-0 deflate parity! ".repeat(3000));
    for (const format of ["gzip", "deflate", "deflate-raw"]) {
        const parts = [];
        // 256 KiB of mixed data keeps the runtime's chunk arrays within a 24 MiB Slot 3.
        for (const input of [big.subarray(0, 1 << 18), text, new Uint8Array(0)]) {
            const chunks = [input.subarray(0, 1000), input.subarray(1000, 300000), input.subarray(300000)];
            const packed = await pump(new CompressionStream(format), chunks);
            const halves = [packed.subarray(0, packed.length >> 1), packed.subarray(packed.length >> 1)];
            const unpacked = await pump(new DecompressionStream(format), halves);
            parts.push((await short(packed)).slice(0, 8) + "/" + packed.length + "/" + (await short(unpacked) === await short(input)));
        }
        let corrupt = false;
        try { await pump(new DecompressionStream(format), [new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12])]); } catch (e) { corrupt = e.name; }
        let truncated = false;
        const whole = await pump(new CompressionStream(format), [text]);
        try { await pump(new DecompressionStream(format), [whole.subarray(0, whole.length - 3)]); } catch (e) { truncated = e.name; }
        out.push(format + ":" + parts.join(",") + ":" + corrupt + ":" + truncated);
    }

    // Keep the console under one 4 KiB flush: long lines are compared by digest.
    const lines = [];
    for (const line of out) {
        const at = line.indexOf(":");
        lines.push(line.length <= 48 ? line : line.slice(0, at) + ":#" + (await short(enc.encode(line))).slice(0, 12));
    }
    console.log(lines.join("\n"));
})().catch((e) => console.log("FAILED: " + e));
"##;

/// Ring-0 Web Crypto + `gzip` throughput (`perf:` lines are excluded from parity).
const RING0_CRYPTO_GZIP_PERF_JS: &str = r##"(async () => {
    const enc = new TextEncoder();
    const hex = (b) => Array.from(new Uint8Array(b), (x) => x.toString(16).padStart(2, "0")).join("");
    const short = async (b) => hex(await crypto.subtle.digest("SHA-256", b)).slice(0, 16);
    const out = [];
    const perf = [];
    const big = new Uint8Array(1 << 20);
    for (let i = 0; i < big.length; i++) big[i] = (Math.imul(i, 2654435761) >>> 24) ^ ((i >> 9) & 0x3f);
    const bytes = (n, seed) => {
        const a = new Uint8Array(n);
        for (let i = 0; i < n; i++) a[i] = (Math.imul(i + seed, 0x9e3779b1) >>> 23) & 0xff;
        return a;
    };
    const hashes = ["SHA-1", "SHA-256", "SHA-384", "SHA-512"];
    const time = async (name, mib, f) => {
        const t0 = performance.now();
        await f();
        const ms = Math.max(performance.now() - t0, 0.001);
        perf.push("perf:" + name + ":" + (mib / (ms / 1000)).toFixed(1) + " MiB/s (" + ms.toFixed(2) + " ms)");
    };

    async function pump(stream, chunks) {
        const w = stream.writable.getWriter();
        const r = stream.readable.getReader();
        const done = (async () => { for (const c of chunks) await w.write(c); await w.close(); })().catch(() => {});
        const parts = [];
        let total = 0;
        while (true) {
            const { value, done: end } = await r.read();
            if (end) break;
            parts.push(value);
            total += value.byteLength;
        }
        await done;
        const joined = new Uint8Array(total);
        let off = 0;
        for (const p of parts) { joined.set(p, off); off += p.byteLength; }
        return joined;
    }
    // Each case processes 1 MiB in 256 KiB operations (bounded garbage in 24 MiB Slot 3).
    const blk = big.subarray(0, 1 << 18);
    const reps = 4;
    for (const h of hashes) {
        await time(h.toLowerCase() + "-digest", 1, async () => { for (let i = 0; i < reps; i++) await crypto.subtle.digest(h, blk); });
    }
    const hk = await crypto.subtle.importKey("raw", bytes(32, 1), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
    let mac;
    await time("hmac-sha256", 1, async () => { for (let i = 0; i < reps; i++) mac = await crypto.subtle.sign("HMAC", hk, blk); });
    const gkey = await crypto.subtle.importKey("raw", bytes(32, 2), "AES-GCM", false, ["encrypt", "decrypt"]);
    let gcmCt;
    await time("aes256-gcm-encrypt", 1, async () => { for (let i = 0; i < reps; i++) gcmCt = await crypto.subtle.encrypt({ name: "AES-GCM", iv: bytes(12, i) }, gkey, blk); });
    await time("aes256-gcm-decrypt", 1, async () => { for (let i = 0; i < reps; i++) await crypto.subtle.decrypt({ name: "AES-GCM", iv: bytes(12, reps - 1) }, gkey, gcmCt); });
    const ckey = await crypto.subtle.importKey("raw", bytes(16, 3), "AES-CTR", false, ["encrypt"]);
    let ctrCt;
    await time("aes128-ctr", 1, async () => { for (let i = 0; i < reps; i++) ctrCt = await crypto.subtle.encrypt({ name: "AES-CTR", counter: bytes(16, i), length: 64 }, ckey, blk); });
    const bkey = await crypto.subtle.importKey("raw", bytes(16, 4), "AES-CBC", false, ["encrypt", "decrypt"]);
    let cbcCt;
    await time("aes128-cbc-encrypt", 1, async () => { for (let i = 0; i < reps; i++) cbcCt = await crypto.subtle.encrypt({ name: "AES-CBC", iv: bytes(16, i) }, bkey, blk); });
    await time("aes128-cbc-decrypt", 1, async () => { for (let i = 0; i < reps; i++) await crypto.subtle.decrypt({ name: "AES-CBC", iv: bytes(16, reps - 1) }, bkey, cbcCt); });
    const pk = await crypto.subtle.importKey("raw", enc.encode("pw"), "PBKDF2", false, ["deriveBits"]);
    let dk;
    const t0 = performance.now();
    dk = await crypto.subtle.deriveBits({ name: "PBKDF2", hash: "SHA-256", salt: enc.encode("s"), iterations: 100000 }, pk, 256);
    perf.push("perf:pbkdf2-sha256-100k-iterations:" + (performance.now() - t0).toFixed(2) + " ms");
    let gz;
    await time("gzip-compress", 1, async () => { for (let i = 0; i < reps; i++) gz = await pump(new CompressionStream("gzip"), [blk]); });
    let gunz;
    await time("gzip-decompress", 1, async () => { for (let i = 0; i < reps; i++) gunz = await pump(new DecompressionStream("gzip"), [gz]); });
    const rand = new Uint8Array(65536);
    await time("getRandomValues", 4, async () => { for (let i = 0; i < 64; i++) crypto.getRandomValues(rand); });
    // Small operations: per-call latency, where a VMEXIT round trip dominates.
    const ops = async (name, n, f) => {
        const t0 = performance.now();
        for (let i = 0; i < n; i++) await f(i);
        perf.push("perf:" + name + ":" + ((performance.now() - t0) * 1000 / n).toFixed(2) + " us/op");
    };
    const small = bytes(64, 5);
    const kb = bytes(1024, 6);
    await ops("sha-256-digest-64B", 2000, () => crypto.subtle.digest("SHA-256", small));
    await ops("sha-512-digest-512KiB", 4, () => crypto.subtle.digest("SHA-512", big.subarray(0, 1 << 19)));
    await ops("sha-256-digest-512KiB", 4, () => crypto.subtle.digest("SHA-256", big.subarray(0, 1 << 19)));
    await ops("hmac-sha256-sign-64B", 2000, () => crypto.subtle.sign("HMAC", hk, small));
    await ops("aes256-gcm-encrypt-1KiB", 1000, (i) => crypto.subtle.encrypt({ name: "AES-GCM", iv: small.subarray(0, 12) }, gkey, kb));
    const r16 = new Uint8Array(16);
    await ops("getRandomValues-16B", 5000, () => crypto.getRandomValues(r16));
    await ops("randomUUID", 5000, () => crypto.randomUUID());
    await ops("gzip-1KiB-stream", 200, () => pump(new CompressionStream("gzip"), [kb]));
    console.log("results:" + hex(mac).slice(0, 12) + ":" + (await short(gcmCt)).slice(0, 12) + ":" + (await short(ctrCt)).slice(0, 12) + ":" + (await short(cbcCt)).slice(0, 12) + ":" + hex(dk).slice(0, 12) + ":" + gz.length + ":" + (await short(gunz) === await short(blk)));
    console.log(perf.join("\n"));
})().catch((e) => console.log("FAILED: " + e));
"##;

fn split_perf(console: &str) -> (String, Vec<&str>) {
    let mut parity = String::new();
    let mut perf = Vec::new();
    for line in console.lines() {
        if line.starts_with("perf:") {
            perf.push(line);
        } else {
            parity.push_str(line);
            parity.push('\n');
        }
    }
    (parity, perf)
}

#[test]
fn kvm_ring0_web_crypto_and_gzip_zero_vmexit_parity_and_throughput() {
    let kvm = Kvm::new().expect("opening /dev/kvm");
    let fix = full_fixture();

    // Part A: throughput in a fresh VM, side by side with the reference CLI.
    let expected_perf = run_with_host_offscript_cli("ring0_crypto_gzip_perf", RING0_CRYPTO_GZIP_PERF_JS);
    let unit_perf = compile_split_unit(fix, "ring0_crypto_gzip_perf", RING0_CRYPTO_GZIP_PERF_JS);
    let mut vm_perf = WarmVm::restore_from_layers(
        &kvm,
        &fix.kernel,
        &fix.l0_template,
        &[],
        Some(&unit_perf),
        [0xd9d, 0xeae, 0xfbf, 0x1d1],
        23,
    )
    .unwrap();
    let rep_perf = vm_perf.run_to_completion(&default_js_req()).unwrap();
    let (guest_parity, guest_perf) = split_perf(&rep_perf.console);
    let (host_parity, host_perf) = split_perf(&expected_perf);
    eprintln!(
        "Ring-0 Web Crypto + gzip throughput: kvm_run={} us, dirty={} KiB, exits={}, host_calls={}",
        rep_perf.kvm_run_micros,
        rep_perf.dirty_slot3_pages * 4,
        rep_perf.exits,
        vm_perf.host_call_count(),
    );
    for (guest, host) in guest_perf.iter().zip(host_perf.iter()) {
        eprintln!("  guest {guest:<58} | host CLI {host}");
    }
    assert_eq!(rep_perf.status, STATUS_OK, "console: {}", rep_perf.console);
    assert_eq!(guest_parity, host_parity);
    assert!(guest_parity.ends_with(":true\n"), "{guest_parity}");
    assert_eq!(vm_perf.host_call_count(), 0);
    assert_eq!(rep_perf.exits, 1);

    // Part B: full parity, everything in Ring 0 — 0 host calls, 1 exit (HC_DONE).
    let expected = run_with_host_offscript_cli("ring0_crypto_gzip", RING0_CRYPTO_GZIP_JS);
    let unit = compile_split_unit(fix, "ring0_crypto_gzip", RING0_CRYPTO_GZIP_JS);
    let mut vm = WarmVm::restore_from_layers(
        &kvm,
        &fix.kernel,
        &fix.l0_template,
        &[],
        Some(&unit),
        [0x515, 0x626, 0x737, 0x848],
        21,
    )
    .unwrap();
    let rep = vm.run_to_completion(&default_js_req()).unwrap();
    eprintln!(
        "Ring-0 Web Crypto + gzip/deflate parity: kvm_run={} us, dirty={} KiB, exits={}, host_calls={}",
        rep.kvm_run_micros,
        rep.dirty_slot3_pages * 4,
        rep.exits,
        vm.host_call_count(),
    );
    assert_eq!(rep.status, STATUS_OK, "console: {}", rep.console);
    assert_eq!(rep.console, expected, "Ring-0 crypto/compression diverged from the reference CLI");
    assert!(rep.console.contains("random:true:true"));
    assert!(rep.console.contains("genkey:ring0:32"));
    assert_eq!(vm.host_call_count(), 0, "Ring-0 Web Crypto + deflate/gzip must take 0 host calls");
    assert_eq!(rep.exits, 1, "Ring-0 Web Crypto + deflate/gzip must take 0 VMEXITs before HC_DONE");

    // Part C: more concurrent streams than the Ring-0 codec budget — the
    // overflow streams step through the host over HC_HOST_CALL with
    // byte-identical output.
    let overflow_js = r#"
(async () => {
    const enc = new TextEncoder();
    const hex = (b) => Array.from(new Uint8Array(b), (x) => x.toString(16).padStart(2, "0")).join("");
    async function pump(stream, chunks) {
        const w = stream.writable.getWriter();
        const r = stream.readable.getReader();
        const done = (async () => { for (const c of chunks) await w.write(c); await w.close(); })();
        const parts = [];
        let total = 0;
        while (true) {
            const { value, done: end } = await r.read();
            if (end) break;
            parts.push(value);
            total += value.byteLength;
        }
        await done;
        const joined = new Uint8Array(total);
        let off = 0;
        for (const p of parts) { joined.set(p, off); off += p.byteLength; }
        return joined;
    }
    const inputs = [];
    for (let i = 0; i < 7; i++) inputs.push(enc.encode(("stream " + i + " payload; ").repeat(2000 + i * 300)));
    const packed = await Promise.all(inputs.map((input, i) =>
        pump(new CompressionStream(i % 2 ? "deflate" : "gzip"), [input.subarray(0, 5000), input.subarray(5000)])));
    const unpacked = await Promise.all(packed.map((p, i) => pump(new DecompressionStream(i % 2 ? "deflate" : "gzip"), [p])));
    const lines = [];
    for (let i = 0; i < 7; i++) {
        const digest = hex(await crypto.subtle.digest("SHA-256", packed[i])).slice(0, 16);
        lines.push(i + ":" + packed[i].length + ":" + digest + ":" + (hex(unpacked[i]) === hex(inputs[i])));
    }
    console.log(lines.join("\n"));
})();
"#;
    let expected_overflow = run_with_host_offscript_cli("ring0_codec_overflow", overflow_js);
    let unit_overflow = compile_split_unit(fix, "ring0_codec_overflow", overflow_js);
    let mut vm_overflow = WarmVm::restore_from_layers(
        &kvm,
        &fix.kernel,
        &fix.l0_template,
        &[],
        Some(&unit_overflow),
        [0x959, 0xa6a, 0xb7b, 0xc8c],
        22,
    )
    .unwrap();
    let rep_overflow = vm_overflow.run_to_completion(&default_js_req()).unwrap();
    eprintln!(
        "Ring-0 codec budget overflow (7 concurrent streams): kvm_run={} us, exits={}, host_calls={}",
        rep_overflow.kvm_run_micros,
        rep_overflow.exits,
        vm_overflow.host_call_count(),
    );
    assert_eq!(rep_overflow.status, STATUS_OK, "console: {}", rep_overflow.console);
    assert_eq!(rep_overflow.console, expected_overflow);
    assert!(!rep_overflow.console.contains("false"));
    assert!(
        vm_overflow.host_call_count() > 0,
        "streams past the Ring-0 codec budget must fall back to the host"
    );
}

#[test]
fn kvm_scale_to_zero_durable_fetch_l2_hibernation_and_resume() {
    let kvm = Kvm::new().expect("opening /dev/kvm");
    let fix = full_fixture();

    // End-to-end scale-to-zero hibernation test:
    // 1. Pre-creates an HMAC-SHA256 CryptoKey BEFORE awaiting fetch()!
    // 2. Calls `await fetch("https://api.example/items", { method: "POST", ... })` -> yields at HC_YIELD_ASYNC.
    // 3. Host captures L2 snapshot, DESTROYS the running WarmVm completely (0 RAM while waiting!).
    // 4. Host restores a BRAND-NEW WarmVm from [L0, L2], supplies mocked HTTP 200 OK JSON, resumes!
    // 5. Guest resumes mid-async function, parses JSON, formats with Intl.NumberFormat, converts timestamp
    //    with Temporal in America/New_York, hashes with SHA-256, signs/verifies with the PRE-HIBERNATION
    //    HMAC CryptoKey, round-trips through gzip CompressionStream, AND does a 2nd chained fetch!
    let js = r#"
(async () => {
    const enc = new TextEncoder();
    const dec = new TextDecoder();
    const toHex = (buf) => Array.from(new Uint8Array(buf), b => b.toString(16).padStart(2, "0")).join("");

    // Create a CryptoKey BEFORE L2 hibernation to prove keys survive drop(vm) + L2 restore!
    const preHibernateKey = await crypto.subtle.generateKey(
        { name: "HMAC", hash: "SHA-256" },
        false,
        ["sign", "verify"]
    );

    // Hop 1: Outbound POST fetch -> yields at HC_YIELD_ASYNC -> VM hibernated to L2 & destroyed!
    const res1 = await fetch("https://api.example/items", {
        method: "POST",
        headers: {
            "x-tenant": "unikernel-b",
            "content-type": "application/json",
        },
        body: JSON.stringify({ query: "widgets", limit: 3 }),
    });
    const data = await res1.json();

    // Format with Slot 0 Intl.NumberFormat
    const formattedTotal = new Intl.NumberFormat("en-US", {
        style: "currency",
        currency: data.currency,
    }).format(data.total);

    // Convert timestamp with Slot 0 IANA TZif Temporal
    const zoned = Temporal.Instant.from(data.timestamp).toZonedDateTimeISO(data.tz).toString();

    // Digest + sign & verify with the PRE-HIBERNATION CryptoKey!
    const summary = formattedTotal + "|" + zoned + "|" + data.items.join(",");
    const digestHex = toHex(await crypto.subtle.digest("SHA-256", enc.encode(summary)));
    const mac = await crypto.subtle.sign("HMAC", preHibernateKey, enc.encode(summary));
    const macOk = await crypto.subtle.verify("HMAC", preHibernateKey, mac, enc.encode(summary));

    // Round-trip through CompressionStream('gzip') -> DecompressionStream('gzip')
    const cs = new CompressionStream("gzip");
    const cw = cs.writable.getWriter();
    const cr = cs.readable.getReader();
    const wDone = cw.write(enc.encode(summary)).then(() => cw.close());
    const gz = [];
    while (true) {
        const { value, done } = await cr.read();
        if (done) break;
        gz.push(value);
    }
    await wDone;
    const ds = new DecompressionStream("gzip");
    const dw = ds.writable.getWriter();
    const dr = ds.readable.getReader();
    const feed = (async () => { for (const c of gz) await dw.write(c); await dw.close(); })();
    const out = [];
    let outLen = 0;
    while (true) {
        const { value, done } = await dr.read();
        if (done) break;
        out.push(value);
        outLen += value.byteLength;
    }
    await feed;
    const joined = new Uint8Array(outLen);
    let p = 0;
    for (const c of out) { joined.set(c, p); p += c.byteLength; }
    const gzOk = dec.decode(joined) === summary;

    // Hop 2: Second chained fetch expecting a NetworkError -> must reject cleanly with TypeError!
    let netErrName = "none";
    try {
        await fetch("https://unreachable.example/fail");
    } catch (e) {
        netErrName = e.name;
    }

    console.log(
        "hibernated-fetch:",
        res1.status,
        res1.headers.get("x-edge"),
        formattedTotal,
        zoned,
        digestHex.slice(0, 16),
        macOk,
        gzOk,
        netErrName
    );
})();
"#;

    let unit = compile_split_unit(fix, "durable_fetch_l2", js);
    let mut vm1 = WarmVm::restore_from_layers(
        &kvm,
        &fix.kernel,
        &fix.l0_template,
        &[],
        Some(&unit),
        [0xdead, 0xbeef, 0xcafe, 0xbabe],
        100,
    )
    .expect("restoring initial VM from L0");

    // Step 1: Run until cooperative `HC_YIELD_ASYNC` at Hop 1 `await fetch(...)`!
    let t_hop1 = Instant::now();
    let outcome1 = vm1
        .run_until_suspend_or_done(Some(&default_js_req()), fix.l0_sha256, |_preempt| {})
        .expect("running until fetch #1 HC_YIELD_ASYNC");
    let hop1_us = t_hop1.elapsed().as_micros();

    let (l2_layer_1, l2_dirty_1) = match outcome1 {
        SuspendOutcome::Suspended {
            layer,
            cooperative,
            dirty_pages,
            ..
        } => {
            assert!(cooperative, "expected cooperative HC_YIELD_ASYNC suspend");
            (layer, dirty_pages)
        }
        SuspendOutcome::Completed(rep) => {
            panic!("expected HC_YIELD_ASYNC suspend on fetch #1, got completed: {rep:#?}");
        }
    };

    // Step 2: Serialize L2 snapshot to zstd bytes & COMPLETELY DESTROY vm1 (`0` RAM while waiting!)
    let l2_raw_1 = l2_layer_1.to_bytes(false).expect("serializing raw L2");
    let l2_zstd_1 = l2_layer_1.to_bytes(true).expect("serializing zstd L2");
    drop(vm1);
    drop(l2_layer_1);

    // Step 3: Deserialize L2 from bytes and extract the outbound fetch request purely from [L0, L2]!
    let decoded_l2_1 = SnapshotLayer::from_bytes(&l2_zstd_1).expect("deserializing L2 #1");
    let outbound1 = extract_async_fetch_from_snapshot(&fix.l0_template, &[&decoded_l2_1])
        .expect("extracting outbound fetch #1 from L2 snapshot")
        .expect("expected outbound fetch request descriptor at HC_YIELD_ASYNC");

    assert_eq!(outbound1.url, "https://api.example/items");
    assert_eq!(outbound1.method, "POST");
    assert!(
        outbound1
            .headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("x-tenant") && v == "unikernel-b"),
        "missing x-tenant header: {:?}",
        outbound1.headers
    );
    assert_eq!(
        std::str::from_utf8(outbound1.body.as_deref().unwrap_or(&[])).unwrap(),
        r#"{"query":"widgets","limit":3}"#
    );

    // Step 4: Restore a BRAND-NEW WarmVm from [L0, L2], deliver mocked HTTP 200 OK JSON, and resume!
    let t_restore = Instant::now();
    let mut vm2 = WarmVm::restore_from_layers(
        &kvm,
        &fix.kernel,
        &fix.l0_template,
        &[&decoded_l2_1],
        Some(&unit),
        [0x1234, 0x5678, 0x9abc, 0xdef0],
        101,
    )
    .expect("restoring brand-new WarmVm from [L0, L2]");
    let restore_us = t_restore.elapsed().as_micros();

    let mock_resp = FetchResponseSpec {
        status: 200,
        status_text: String::from("OK"),
        url: None,
        redirected: false,
        headers: vec![
            (String::from("content-type"), String::from("application/json")),
            (String::from("x-edge"), String::from("kvm-ring0")),
        ],
        body: Some(
            br#"{"currency":"USD","total":4250.75,"timestamp":"2026-07-04T18:30:00Z","tz":"America/New_York","items":["alpha","beta","gamma"]}"#
                .to_vec(),
        ),
    };
    stage_async_fetch_response(&mut vm2, outbound1.fetch_id, Some(&mock_resp))
        .expect("staging HTTP 200 JSON response into Slot 2");

    // Step 5: Resume vm2 until Hop 2 `fetch("https://unreachable.example/fail")` yields at HC_YIELD_ASYNC!
    let outcome2 = vm2
        .run_until_suspend_or_done(None, sha256_bytes(&l2_zstd_1), |_preempt| {})
        .expect("resuming vm2 until fetch #2 HC_YIELD_ASYNC");

    let (l2_layer_2, l2_dirty_2) = match outcome2 {
        SuspendOutcome::Suspended {
            layer,
            cooperative,
            dirty_pages,
            ..
        } => {
            assert!(cooperative, "expected cooperative HC_YIELD_ASYNC on fetch #2");
            (layer, dirty_pages)
        }
        SuspendOutcome::Completed(rep) => {
            panic!("expected HC_YIELD_ASYNC suspend on fetch #2, got completed: {rep:#?}");
        }
    };

    // Destroy vm2 as well and restore a THIRD brand-new WarmVm from [L0, L2_1, L2_2]!
    drop(vm2);
    let outbound2 =
        extract_async_fetch_from_snapshot(&fix.l0_template, &[&decoded_l2_1, &l2_layer_2])
            .expect("extracting outbound fetch #2")
            .expect("expected outbound fetch #2");
    assert_eq!(outbound2.url, "https://unreachable.example/fail");
    assert_eq!(outbound2.method, "GET");

    let mut vm3 = WarmVm::restore_from_layers(
        &kvm,
        &fix.kernel,
        &fix.l0_template,
        &[&decoded_l2_1, &l2_layer_2],
        Some(&unit),
        [0x5555, 0x6666, 0x7777, 0x8888],
        102,
    )
    .expect("restoring vm3 from [L0, L2_1, L2_2]");

    // Deliver NetworkError (`None`) for fetch #2 and resume to completion!
    stage_async_fetch_response(&mut vm3, outbound2.fetch_id, None)
        .expect("staging NetworkError for fetch #2");
    let final_rep = vm3
        .resume_to_completion()
        .expect("resuming vm3 to completion");

    eprintln!(
        "Scale-to-Zero Durable Fetch L2 Hibernation:\n  Hop 1 -> L2: run={} us, dirty={} pg (raw={} KiB, zstd={} KiB)\n  Fresh VmFd restore from [L0, L2]: {} us\n  Hop 2 -> L2: dirty={} pg\n  Final resume: {} us, host_calls={}, console={}",
        hop1_us,
        l2_dirty_1,
        l2_raw_1.len() / 1024,
        l2_zstd_1.len() / 1024,
        restore_us,
        l2_dirty_2,
        final_rep.kvm_run_micros,
        vm3.host_call_count(),
        final_rep.console.trim(),
    );

    assert_eq!(
        final_rep.status, STATUS_OK,
        "final console: {}",
        final_rep.console
    );

    // Verify exact expected SHA-256 prefix of "$4,250.75|2026-07-04T14:30:00-04:00[America/New_York]|alpha,beta,gamma"
    use sha2::Digest;
    let summary = "$4,250.75|2026-07-04T14:30:00-04:00[America/New_York]|alpha,beta,gamma";
    let expected_digest_hex: String = sha2::Sha256::digest(summary.as_bytes())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect();
    let expected_line = format!(
        "hibernated-fetch: 200 kvm-ring0 $4,250.75 2026-07-04T14:30:00-04:00[America/New_York] {expected_digest_hex} true true TypeError\n"
    );
    assert_eq!(final_rep.console, expected_line);
}
