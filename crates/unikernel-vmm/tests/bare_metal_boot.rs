//! Bare-metal boot of `offscript-unikernel` with **zero `unikernel-vmm`
//! runtime involvement** (docs/unikernel-bare-metal-boot.md): standalone
//! `qemu-system-x86_64` boots the kernel ELF through Xen PVH (`-kernel` +
//! `-initrd` `OFFSBM01` pack) and through OVMF -> `\EFI\BOOT\BOOTX64.EFI` on a
//! GPT/FAT32 ESP. The guest prints over its 16550 UART and exits through
//! `isa-debug-exit` (QEMU exit status `(code << 1) | 1`).
//!
//! `unikernel-vmm` only precompiles `.cwasm` and builds the pack / PE / ESP
//! images here. QEMU tests skip (with a message) when `qemu-system-x86_64`,
//! OVMF, the kernel ELF or the `offscript` CLI is missing.

use offscript_unikernel_abi::*;
use offscript_unikernel_vmm::bare_image::{
    BareMetalPack, ESP_PARTITION_OFFSET, PackBlob, build_fat32_volume, build_gpt_disk,
    build_uefi_application, build_uefi_esp_image, inspect_kernel, parse_pack,
};
use offscript_unikernel_vmm::precompile_for_unikernel;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn kernel_elf() -> Option<Vec<u8>> {
    let path = root().join("target/x86_64-unknown-none/test262/offscript-unikernel");
    match std::fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(e) => {
            eprintln!("SKIP: kernel ELF {} unavailable: {e}", path.display());
            None
        }
    }
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

fn qemu() -> Option<PathBuf> {
    let path = std::env::var_os("OFFSCRIPT_QEMU")
        .map(PathBuf::from)
        .or_else(|| find_in_path("qemu-system-x86_64"));
    if path.is_none() {
        eprintln!("SKIP: qemu-system-x86_64 not found (set OFFSCRIPT_QEMU)");
    }
    path
}

fn ovmf_code(qemu: &Path) -> Option<PathBuf> {
    let path = std::env::var_os("OFFSCRIPT_OVMF_CODE")
        .map(PathBuf::from)
        .or_else(|| {
            let real = std::fs::canonicalize(qemu).ok()?;
            let fd = real.parent()?.join("../share/qemu/edk2-x86_64-code.fd");
            fd.is_file().then_some(fd)
        });
    if path.is_none() {
        eprintln!("SKIP: OVMF edk2-x86_64-code.fd not found (set OFFSCRIPT_OVMF_CODE)");
    }
    path
}

fn kvm_usable() -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/kvm")
        .is_ok()
}

/// Copy a built artifact to `$OFFSCRIPT_BM_KEEP_DIR` (for manual QEMU / USB runs).
fn keep(name: &str, bytes: &[u8]) {
    if let Some(dir) = std::env::var_os("OFFSCRIPT_BM_KEEP_DIR") {
        let dir = PathBuf::from(dir);
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join(name), bytes).expect("writing kept artifact");
    }
}

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("offscript_bm_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creating temp dir");
    dir
}

struct QemuRun {
    /// Serial output with `\r` removed.
    serial: String,
    status: Option<i32>,
    elapsed: Duration,
    stderr: String,
}

/// Run QEMU with `-serial stdio`, `isa-debug-exit`, KVM when usable (TCG
/// `-cpu max` otherwise), killing it after `timeout`.
fn run_qemu(qemu: &Path, args: &[&str], timeout: Duration) -> QemuRun {
    let accel: &[&str] = if kvm_usable() {
        &["-accel", "kvm", "-cpu", "host"]
    } else {
        &["-accel", "tcg", "-cpu", "max"]
    };
    let t0 = Instant::now();
    let mut child = Command::new(qemu)
        .args(["-machine", "q35", "-m", "1536M", "-smp", "1", "-nodefaults"])
        .args([
            "-display",
            "none",
            "-no-reboot",
            "-serial",
            "stdio",
            "-monitor",
            "none",
        ])
        .args(["-device", "isa-debug-exit,iobase=0xf4,iosize=0x04"])
        .args(accel)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawning qemu-system-x86_64");
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let out_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out.read_to_end(&mut buf);
        buf
    });
    let err_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = err.read_to_end(&mut buf);
        buf
    });
    let status = loop {
        if let Some(status) = child.try_wait().expect("waiting for qemu") {
            break status.code();
        }
        if t0.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let elapsed = t0.elapsed();
    let serial = String::from_utf8_lossy(&out_thread.join().unwrap()).replace('\r', "");
    let stderr = String::from_utf8_lossy(&err_thread.join().unwrap()).into_owned();
    QemuRun {
        serial,
        status,
        elapsed,
        stderr,
    }
}

/// QEMU's exit status for guest `isa-debug-exit` code 0 (`HC_DONE(0)`).
const QEMU_EXIT_OK: i32 = 1;

fn offscript_cli() -> Option<PathBuf> {
    let cli = root().join("target/test262/offscript");
    if !cli.is_file() {
        eprintln!("SKIP: offscript CLI {} not built", cli.display());
        return None;
    }
    Some(cli)
}

fn compile(cli: &Path, dir: &Path, name: &str, source: &str, args: &[&str]) -> Vec<u8> {
    let src = dir.join(name);
    let out = dir.join(format!("{name}.wasm"));
    std::fs::write(&src, source).unwrap();
    let res = Command::new(cli)
        .env("XDG_CACHE_HOME", dir.join("cache"))
        .arg("compile")
        .args(args)
        .arg(&src)
        .arg("-o")
        .arg(&out)
        .output()
        .expect("running offscript compile");
    assert!(
        res.status.success(),
        "offscript compile {name} failed:\n{}",
        String::from_utf8_lossy(&res.stderr)
    );
    std::fs::read(&out).expect("reading compiled .wasm")
}

/// ES2025+ app exercising the wall clock, TSC clock, seeded PRNG and RDRAND.
const ES2025_APP: &str = r#"
const t0 = performance.now();
const m = new Map([["alpha", 1], ["beta", 2], ["gamma", 3]]);
let acc = 0;
for (let i = 0; i < 200000; i++) acc = (acc + i * 7) % 1000003;
class Counter { #n = 41; inc() { return ++this.#n; } }
const json = JSON.stringify({ keys: [...m.keys()], sum: [...m.values()].reduce((a, b) => a + b, 0), acc });
const now = Date.now();
const r = Math.random();
const uuid = crypto.randomUUID();
const t1 = performance.now();
Promise.resolve(json).then((j) => {
  console.log("bm-json " + j);
  console.log("bm-class " + new Counter().inc());
  console.log("bm-now " + now);
  console.log("bm-perf " + (t1 >= t0 && t1 - t0 < 60000));
  console.log("bm-random " + (r >= 0 && r < 1));
  console.log("bm-uuid " + uuid);
});
"#;

fn expected_acc() -> u64 {
    (0..200_000u64).fold(0, |acc, i| (acc + i * 7) % 1_000_003)
}

/// Split `--link runtime` ES2025 pack: shared `runtime.cwasm` + lazy regex
/// engine in Slot 0, tiny tenant `unit.cwasm` in Slot 1.
fn split_js_pack() -> Option<&'static [u8]> {
    static PACK: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    PACK.get_or_init(|| {
        let cli = offscript_cli()?;
        let dir = unique_dir("split");
        let unit = compile(&cli, &dir, "app.js", ES2025_APP, &["--link", "runtime"]);
        let runtimes = dir.join("cache/offscript/runtimes");
        let runtime_path = std::fs::read_dir(&runtimes)
            .expect("reading cached runtimes")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| {
                let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                n.starts_with("runtime-v24-script-") && n.ends_with(".wasm") && !n.ends_with("-tier0-entry.wasm")
            })
            .expect("finding runtime-v24-script-*.wasm");
        let runtime = std::fs::read(runtime_path).unwrap();
        let regex = std::fs::read(root().join("src/regex_engine.wasm")).expect("regex_engine.wasm");
        let _ = std::fs::remove_dir_all(&dir);
        let t = Instant::now();
        let runtime_cwasm = precompile_for_unikernel(&runtime, 2 << 20).expect("precompiling runtime");
        let regex_cwasm = offscript_unikernel_vmm::precompile_aux_for_unikernel(&regex, 2 << 20)
            .expect("precompiling regex");
        let unit_cwasm = precompile_for_unikernel(&unit, 2 << 20).expect("precompiling unit");
        let pack = BareMetalPack::new(unit_cwasm.as_slice())
            .with_runtime_cwasm(runtime_cwasm.as_slice())
            .with_engine_cwasm(0, regex_cwasm.as_slice())
            .unwrap()
            .to_bytes()
            .expect("building OFFSBM01 pack");
        eprintln!(
            "split pack: runtime.cwasm {} KiB, regex.cwasm {} KiB, unit.cwasm {} KiB, pack {} KiB (aot {} ms)",
            runtime_cwasm.len() >> 10,
            regex_cwasm.len() >> 10,
            unit_cwasm.len() >> 10,
            pack.len() >> 10,
            t.elapsed().as_millis()
        );
        Some(pack)
    })
    .as_deref()
}

/// Checks the ES2025 app's serial lines (`bm-*`), ignoring firmware noise.
fn assert_es2025_output(serial: &str) {
    let lines: Vec<&str> = serial.lines().filter(|l| l.starts_with("bm-")).collect();
    let field = |key: &str| -> &str {
        lines
            .iter()
            .find_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix(' ')))
            .unwrap_or_else(|| panic!("missing `{key}` line in serial output:\n{serial}"))
    };
    assert_eq!(lines.len(), 6, "serial output:\n{serial}");
    assert_eq!(
        field("bm-json"),
        format!(
            r#"{{"keys":["alpha","beta","gamma"],"sum":6,"acc":{}}}"#,
            expected_acc()
        )
    );
    assert_eq!(field("bm-class"), "42");
    assert_eq!(field("bm-perf"), "true");
    assert_eq!(field("bm-random"), "true");
    // CMOS RTC wall clock: >= 2025-01-01 and within a day of the host clock.
    let now: f64 = field("bm-now").parse().expect("Date.now() number");
    let host_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as f64;
    assert!(now >= 1_735_689_600_000.0, "Date.now() {now} before 2025");
    assert!(
        (now - host_ms).abs() < 86_400_000.0,
        "Date.now() {now} vs host {host_ms}"
    );
    // RFC 9562 UUIDv4 from RDRAND.
    let uuid = field("bm-uuid");
    let groups: Vec<&str> = uuid.split('-').collect();
    assert_eq!(
        groups.iter().map(|g| g.len()).collect::<Vec<_>>(),
        [8, 4, 4, 4, 12],
        "{uuid}"
    );
    assert!(
        uuid.chars()
            .all(|c| c == '-' || c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
    assert!(groups[2].starts_with('4'), "{uuid} is not version 4");
    assert!(
        matches!(groups[3].as_bytes()[0], b'8' | b'9' | b'a' | b'b'),
        "{uuid} variant"
    );
}

#[test]
fn kernel_elf_keeps_kvm_entry_and_adds_pvh_multiboot2_and_uefi_entries() {
    let Some(elf) = kernel_elf() else { return };
    let k = inspect_kernel(&elf).expect("bare-metal boot contract");
    // `unikernel-vmm` still enters `_unikernel_start64` directly (checked by
    // `inspect_kernel`: e_entry == _unikernel_start64, ET_EXEC).
    assert_eq!(k.entry64 >> 21, SLOT0_GPA >> 21);
    assert!(k.pvh_entry32 > SLOT0_GPA && k.pvh_entry32 < SLOT0_GPA + k.ro.len() as u64);
    assert!(k.mb2_header_offset < 32 * 1024 && k.mb2_header_offset % 8 == 0);
    assert!(k.efi_entry > SLOT0_GPA && k.efi_entry < SLOT0_GPA + k.ro.len() as u64);
    assert_eq!(k.rw_vaddr, KERNEL_RW_GPA);
    // No dynamic relocations: no `.rela*` sections at all.
    let text = String::from_utf8_lossy(&elf);
    assert!(
        !text.contains(".rela.dyn"),
        "kernel must stay free of relocations"
    );
    eprintln!(
        "kernel: e_entry {:#x}, PVH {:#x}, MB2 header @ file {:#x}, EFI {:#x}, RO {} KiB, .data {} KiB, .bss end {:#x}",
        k.entry64,
        k.pvh_entry32,
        k.mb2_header_offset,
        k.efi_entry,
        k.ro.len() >> 10,
        k.rw_data.len() >> 10,
        k.rw_end
    );
}

#[test]
fn offsbm01_pack_roundtrip_is_deterministic_and_validated() {
    let unit = vec![0xabu8; 10_000];
    let runtime = vec![0xcdu8; 70_000];
    let tz = b"FSTZ....".to_vec();
    let build = || {
        BareMetalPack::new(unit.as_slice())
            .with_tz_data(tz.as_slice())
            .with_runtime_cwasm(runtime.as_slice())
            .with_call(CALL_UNIT_TO_I32, "main")
            .unwrap()
            .with_gc_heap_initial_bytes(512 << 10)
            .to_bytes()
            .unwrap()
    };
    let pack = build();
    assert_eq!(pack, build(), "pack must be deterministic");
    assert_eq!(&pack[..8], b"OFFSBM01");
    let view = parse_pack(&pack).unwrap();
    assert_eq!(view.blob(PackBlob::UnitCwasm), Some(unit.as_slice()));
    assert_eq!(view.blob(PackBlob::RuntimeCwasm), Some(runtime.as_slice()));
    assert_eq!(view.blob(PackBlob::TzData), Some(tz.as_slice()));
    assert_eq!(view.blob(PackBlob::RegexCwasm), None);
    assert_eq!(view.control.call_kind, CALL_UNIT_TO_I32);
    assert_eq!(
        &view.control.export_name[..view.control.export_name_len as usize],
        b"main"
    );
    assert_eq!(view.control.gc_heap_initial_bytes, 512 << 10);
    assert_ne!(view.control.flags & FLAG_BARE_METAL, 0);
    // Clocks and entropy are never baked into an image.
    assert_eq!((view.control.tsc_khz, view.control.wall_clock_ns), (0, 0));
    assert_eq!(view.control.rng_seed, [0; 4]);
    // Every blob is page-aligned in the pack.
    for (_, blob) in &view.blobs {
        assert_eq!((blob.as_ptr() as usize - pack.as_ptr() as usize) % 4096, 0);
    }
    let mut bad = pack.clone();
    bad[0] = b'X';
    assert!(parse_pack(&bad).is_err());
    assert!(parse_pack(&pack[..pack.len() - 1]).is_err());
    assert!(
        BareMetalPack::new(Vec::new()).to_bytes().is_err(),
        "unit.cwasm is required"
    );
}

#[test]
fn uefi_esp_image_is_a_valid_gpt_fat32_with_bootx64_efi() {
    let Some(elf) = kernel_elf() else { return };
    let pack = BareMetalPack::new(vec![1u8; 5000]).to_bytes().unwrap();
    let efi = build_uefi_application(&elf, &pack).unwrap();
    // PE32+ EFI application, x86_64.
    assert_eq!(&efi[..2], b"MZ");
    let pe = u32::from_le_bytes(efi[0x3c..0x40].try_into().unwrap()) as usize;
    assert_eq!(&efi[pe..pe + 4], b"PE\0\0");
    assert_eq!(
        u16::from_le_bytes(efi[pe + 4..pe + 6].try_into().unwrap()),
        0x8664
    );
    let opt = pe + 24;
    assert_eq!(
        u16::from_le_bytes(efi[opt..opt + 2].try_into().unwrap()),
        0x20b
    );
    assert_eq!(
        u16::from_le_bytes(efi[opt + 68..opt + 70].try_into().unwrap()),
        10
    );
    let disk = build_uefi_esp_image(&elf, &pack).unwrap();
    assert_eq!(
        disk,
        build_uefi_esp_image(&elf, &pack).unwrap(),
        "deterministic image"
    );
    assert_eq!(&disk[512..520], b"EFI PART");
    assert_eq!(&disk[510..512], &[0x55, 0xaa]);
    let esp = &disk[ESP_PARTITION_OFFSET as usize..];
    assert_eq!(&esp[82..90], b"FAT32   ");

    // Cross-check with mtools / dosfstools when installed.
    let dir = unique_dir("esp");
    let img = dir.join("esp.img");
    std::fs::write(&img, &disk).unwrap();
    if find_in_path("mcopy").is_some() {
        let out = dir.join("BOOTX64.EFI");
        let status = Command::new("mcopy")
            .env("MTOOLS_SKIP_CHECK", "1")
            .arg("-i")
            .arg(format!("{}@@{}", img.display(), ESP_PARTITION_OFFSET))
            .arg("::/EFI/BOOT/BOOTX64.EFI")
            .arg(&out)
            .status()
            .unwrap();
        assert!(status.success(), "mcopy failed");
        assert_eq!(
            std::fs::read(&out).unwrap(),
            efi,
            "BOOTX64.EFI round-trips through mtools"
        );
    } else {
        eprintln!("mcopy not found: skipping mtools cross-check");
    }
    if let Some(fsck) = find_in_path("fsck.fat") {
        let vol = dir.join("vol.img");
        std::fs::write(
            &vol,
            build_fat32_volume(&[("EFI/BOOT/BOOTX64.EFI", &efi)], "OFFSCRIPT").unwrap(),
        )
        .unwrap();
        let out = Command::new(fsck)
            .arg("-n")
            .arg("-v")
            .arg(&vol)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "fsck.fat -n failed:\n{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    // A bare volume wraps into a GPT disk with the backup header at the end.
    let gpt = build_gpt_disk(&vec![0u8; 512 * 64]).unwrap();
    assert_eq!(&gpt[gpt.len() - 512..gpt.len() - 504], b"EFI PART");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn qemu_pvh_boots_native_typescript_and_split_es2025_javascript_without_vmm() {
    let (Some(elf), Some(qemu)) = (kernel_elf(), qemu()) else {
        return;
    };
    let Some(cli) = offscript_cli() else { return };
    let dir = unique_dir("pvh");
    let kernel_path = dir.join("offscript-unikernel");
    std::fs::write(&kernel_path, &elf).unwrap();
    let timeout = Duration::from_secs(if kvm_usable() { 60 } else { 600 });

    // 1. Native TypeScript (`examples/loop.ts`), single `unit.cwasm`.
    let ts = std::fs::read_to_string(root().join("examples/loop.ts")).unwrap();
    let wasm = compile(&cli, &dir, "loop.ts", &ts, &[]);
    let cwasm = precompile_for_unikernel(&wasm, 512 << 10).unwrap();
    let pack = BareMetalPack::new(cwasm.as_slice())
        .with_gc_heap_initial_bytes(512 << 10)
        .to_bytes()
        .unwrap();
    let pack_path = dir.join("native.bm");
    std::fs::write(&pack_path, &pack).unwrap();
    keep("offscript-unikernel", &elf);
    keep("native.bm", &pack);
    let run = run_qemu(
        &qemu,
        &[
            "-kernel",
            kernel_path.to_str().unwrap(),
            "-initrd",
            pack_path.to_str().unwrap(),
        ],
        timeout,
    );
    eprintln!(
        "PVH native TS: {} ms wall (QEMU spawn -> exit), pack {} KiB, status {:?}",
        run.elapsed.as_millis(),
        pack.len() >> 10,
        run.status
    );
    assert_eq!(run.serial, "loop: 100\n", "stderr: {}", run.stderr);
    assert_eq!(run.status, Some(QEMU_EXIT_OK), "stderr: {}", run.stderr);

    // 2. Split ES2025+ JavaScript (`--link runtime`, shared runtime in Slot 0).
    let Some(pack) = split_js_pack() else { return };
    let pack_path = dir.join("split.bm");
    std::fs::write(&pack_path, pack).unwrap();
    keep("split.bm", pack);
    let run = run_qemu(
        &qemu,
        &[
            "-kernel",
            kernel_path.to_str().unwrap(),
            "-initrd",
            pack_path.to_str().unwrap(),
        ],
        timeout,
    );
    eprintln!(
        "PVH split ES2025 JS: {} ms wall, pack {} KiB, status {:?}\n{}",
        run.elapsed.as_millis(),
        pack.len() >> 10,
        run.status,
        run.serial
    );
    assert_es2025_output(&run.serial);
    // Exact serial stream: the six app lines and nothing else.
    assert_eq!(run.serial.lines().count(), 6, "serial: {}", run.serial);
    assert_eq!(run.status, Some(QEMU_EXIT_OK), "stderr: {}", run.stderr);

    // 3. A guest failure reaches the serial console and a non-zero exit code.
    let failing = BareMetalPack::new(cwasm.as_slice())
        .with_call(CALL_UNIT_TO_UNIT, "no_such_export")
        .unwrap()
        .to_bytes()
        .unwrap();
    std::fs::write(&pack_path, &failing).unwrap();
    let run = run_qemu(
        &qemu,
        &[
            "-kernel",
            kernel_path.to_str().unwrap(),
            "-initrd",
            pack_path.to_str().unwrap(),
        ],
        timeout,
    );
    assert!(
        run.serial.starts_with("guest error:"),
        "serial: {}",
        run.serial
    );
    assert_eq!(
        run.status,
        Some(3),
        "HC_DONE(1) -> isa-debug-exit 1 -> QEMU 3"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn qemu_ovmf_uefi_bootx64_efi_boots_es2025_javascript_without_vmm() {
    let (Some(elf), Some(qemu)) = (kernel_elf(), qemu()) else {
        return;
    };
    let Some(ovmf) = ovmf_code(&qemu) else { return };
    let Some(pack) = split_js_pack() else { return };
    let dir = unique_dir("uefi");
    let t = Instant::now();
    let disk = build_uefi_esp_image(&elf, pack).unwrap();
    let build_ms = t.elapsed().as_millis();
    let img = dir.join("esp.img");
    std::fs::write(&img, &disk).unwrap();
    keep("esp.img", &disk);
    let pflash = format!(
        "if=pflash,format=raw,unit=0,readonly=on,file={}",
        ovmf.display()
    );
    let drive = format!("format=raw,file={}", img.display());
    let timeout = Duration::from_secs(if kvm_usable() { 120 } else { 900 });
    let run = run_qemu(&qemu, &["-drive", &pflash, "-drive", &drive], timeout);
    eprintln!(
        "UEFI OVMF -> BOOTX64.EFI: {} ms wall, ESP image {} MiB (built in {build_ms} ms), status {:?}\n{}",
        run.elapsed.as_millis(),
        disk.len() >> 20,
        run.status,
        run.serial
    );
    assert!(
        run.serial
            .contains("offscript: OFFSBM01 -> ExitBootServices -> Ring 0"),
        "BOOTX64.EFI never ran; serial:\n{}\nstderr: {}",
        run.serial,
        run.stderr
    );
    assert_es2025_output(&run.serial);
    assert_eq!(run.status, Some(QEMU_EXIT_OK), "stderr: {}", run.stderr);
    let _ = std::fs::remove_dir_all(&dir);
}
