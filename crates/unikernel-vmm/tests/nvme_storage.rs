//! Track BM-2 end-to-end: Ring-0 PCIe NVMe driver (`FLAG_RING0_NVME`) against
//! the guest-mode [`NvmeEmulator`], with `/nvme` (FAT32) and `/dev/nvme0n1`
//! routed through WASI and `node:fs` with **0 `HC_HOST_CALL`s**.
//!
//! 1. `--node-compat` ES module app (the CLI's whole-program path,
//!    `host_cap_flags = 0`, file-backed disk): JSON records, appended logs,
//!    `readdirSync`, `fsyncSync`, raw 4 KiB blocks on `/dev/nvme0n1`; then a
//!    second VM on the same image verifies persistence. Every VM exit but the
//!    final `HC_DONE` is a PCI config or BAR0 MMIO exit.
//! 2. WASI Preview 1 unit on a pooled `WarmVm` (`host_cap_flags = 0`):
//!    `path_open`/`fd_write`/`fd_seek`/`fd_read`/`fd_sync`/`fd_readdir` on
//!    `/nvme` plus raw `/dev/nvme0n1`; then a hot-swapped reader unit and a
//!    same-tenant reset re-read it on the same controller, checking that pages
//!    written by device DMA were restored from the template.
//! 3. Interop: a host `mkfs.fat` + `mtools` image opened with
//!    `NvmeDisk::open_raw_device`, read and extended by the guest, then
//!    accepted by `fsck.fat` with our files visible to `mtype`.

use kvm_ioctls::Kvm;
use offscript_unikernel_abi::*;
use offscript_unikernel_vmm::nvme_emu::{NvmeDisk, NvmeEmuStats, NvmeEmulator};
use offscript_unikernel_vmm::snapshot::{MaterializedSlot1, MaterializedSnapshot, Slot1Target, WarmVm};
use offscript_unikernel_vmm::{RunReport, RunRequest, UnikernelImage, precompile_for_unikernel, run_cwasm_once};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

fn repo_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().unwrap().parent().unwrap().to_path_buf()
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("offscript_nvme_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn find_tool(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain([PathBuf::from("/run/current-system/sw/bin"), PathBuf::from("/usr/sbin")])
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

fn kernel_elf() -> Vec<u8> {
    std::fs::read(repo_root().join("target/x86_64-unknown-none/test262/offscript-unikernel"))
        .expect("reading built offscript-unikernel ELF (build crates/unikernel first)")
}

/// Every exit of a run besides the final `HC_DONE` was NVMe PCI/MMIO: no
/// `HC_HOST_CALL`, console flush or other exit happened.
fn assert_only_nvme_exits(rep: &RunReport, before: &NvmeEmuStats, after: &NvmeEmuStats) {
    let nvme = (after.pio_exits - before.pio_exits) + (after.mmio_exits - before.mmio_exits);
    assert_eq!(u64::from(rep.exits), nvme + 1, "exits besides NVMe PCI/MMIO + HC_DONE");
}

// ---------------------------------------------------------------------------
// `--node-compat` apps: whole-program ES module graph on an engines-only kernel

struct NodeFixture {
    kernel: UnikernelImage,
    compiler: PathBuf,
    dir: PathBuf,
}

/// Builds a helper linked against the freshly built `liboffscript` rlib that
/// compiles a `--node-compat` ES module graph (with its `node:` built-ins) as
/// one whole program, as `offscript run --unikernel --node-compat` does.
fn build_node_compiler(dir: &Path) -> PathBuf {
    let deps = repo_root().join("target/test262/deps");
    let rlib = std::fs::read_dir(&deps)
        .expect("target/test262/deps (run scripts/agent-cargo.sh build --bin offscript)")
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            n.starts_with("liboffscript-") && n.ends_with(".rlib")
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .expect("liboffscript-*.rlib")
        .path();
    let src = dir.join("nvme_compile.rs");
    let bin = dir.join("nvme_compile");
    std::fs::write(
        &src,
        r#"fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (entry, out) = (a[1].clone(), a[2].clone());
    std::thread::Builder::new()
        .stack_size(512 << 20)
        .spawn(move || {
            let opts = offscript::JavascriptOptions { node_compat: true, ..Default::default() };
            let (graph, _) = offscript::modules::bundle_native_with_options(
                std::path::Path::new(&entry),
                offscript::modules::Language::JavaScript,
                true,
            )
            .expect("bundling node-compat ES module graph")
            .expect("an ES module graph");
            let art = offscript::module_bundle::compile_graph(graph, opts).expect("compiling ES module graph");
            std::fs::write(&out, &art.wasm).unwrap();
        })
        .unwrap()
        .join()
        .unwrap();
}
"#,
    )
    .unwrap();
    let out = Command::new("rustc")
        .args(["--edition", "2024", "-O"])
        .arg(&src)
        .arg("-o")
        .arg(&bin)
        .arg("-L")
        .arg(format!("dependency={}", deps.display()))
        .arg("--extern")
        .arg(format!("offscript={}", rlib.display()))
        .output()
        .expect("rustc");
    assert!(out.status.success(), "building nvme_compile: {}", String::from_utf8_lossy(&out.stderr));
    bin
}

fn node_fixture() -> &'static NodeFixture {
    static FIX: OnceLock<NodeFixture> = OnceLock::new();
    FIX.get_or_init(|| {
        let dir = temp_dir("node_fixture");
        let compiler = build_node_compiler(&dir);
        let regex = std::fs::read(repo_root().join("src/regex_engine.wasm")).unwrap();
        let kernel = UnikernelImage::load_elf_with_capabilities(
            &kernel_elf(),
            None,
            [Some(&offscript_unikernel_vmm::precompile_aux_for_unikernel(&regex, 2 << 20).unwrap()), None, None, None],
            None,
            None,
            0, // host_cap_flags = 0: no host filesystem, no host calls.
        )
        .expect("packing Slot 0");
        NodeFixture { kernel, compiler, dir }
    })
}

struct NodeRun {
    console: String,
    exits: u32,
    dirty_kib: usize,
    kvm_run_us: u64,
    emu: NvmeEmulator,
}

fn run_node_app(name: &str, src: &str, disk: NvmeDisk) -> NodeRun {
    let fix = node_fixture();
    let entry = fix.dir.join(format!("{name}.mjs"));
    let unit = fix.dir.join(format!("{name}.wasm"));
    std::fs::write(&entry, src).unwrap();
    let out = Command::new(&fix.compiler)
        .env("OFFSCRIPT_CACHE_DIR", &fix.dir)
        .arg(&entry)
        .arg(&unit)
        .output()
        .expect("running nvme_compile");
    assert!(out.status.success(), "compiling {name}: {}", String::from_utf8_lossy(&out.stderr));
    let cwasm = precompile_for_unikernel(&std::fs::read(&unit).unwrap(), 2 << 20).expect("precompiling app");
    let emu = Mutex::new(NvmeEmulator::new(disk));
    let req = RunRequest {
        export_name: "wasi:cli/run@0.2.1#run",
        call_kind: CALL_OFFSCRIPT_RUN,
        gc_heap_initial_bytes: 2 << 20,
        slot3_size_bytes: 32 << 20,
        nvme: Some(&emu),
        ..Default::default()
    };
    let rep = run_cwasm_once(&Kvm::new().unwrap(), &fix.kernel, &cwasm, &req).expect("running node app");
    assert_eq!(rep.status, STATUS_OK, "{name} code {} console: {}", rep.result_i32(), rep.console);
    let emu = emu.into_inner().unwrap();
    emu.quiesce_check().expect("NVMe quiesced");
    assert_only_nvme_exits(&rep, &NvmeEmuStats::default(), &emu.stats());
    NodeRun {
        console: rep.console,
        exits: rep.exits,
        dirty_kib: rep.dirty_slot3_pages * 4,
        kvm_run_us: rep.kvm_run_micros,
        emu,
    }
}

const NODE_WRITER: &str = r#"
import fs from "node:fs";

fs.mkdirSync("/nvme/db", { recursive: true });
const records = [];
for (let i = 0; i < 200; i++) records.push({ id: i, name: "record-" + i, tags: ["nvme", "fat32"], score: i * 1.5 });
fs.writeFileSync("/nvme/db/records.json", JSON.stringify(records));

fs.mkdirSync("/nvme/logs", { recursive: true });
for (let i = 0; i < 25; i++) fs.appendFileSync("/nvme/logs/app.log", `line ${i}\n`);
const lf = fs.openSync("/nvme/logs/app.log", "a");
fs.writeSync(lf, "via-fd\n");
fs.fsyncSync(lf);
fs.closeSync(lf);

// A long (LFN) name and an overwrite through a positional fd write.
fs.writeFileSync("/nvme/logs/A Fairly Long Log File Name.txt", "0123456789");
const pf = fs.openSync("/nvme/logs/A Fairly Long Log File Name.txt", "r+");
fs.writeSync(pf, "ab", 0, "utf8");
fs.writeSync(pf, Buffer.from("XY"), 0, 2, 8);
const pb = Buffer.alloc(3);
fs.readSync(pf, pb, 0, 3, 7);
fs.closeSync(pf);

// Raw namespace: the last 4 KiB block lies in the raw tail outside /nvme.
const size = fs.statSync("/dev/nvme0n1").size;
const blk = Buffer.alloc(4096);
for (let i = 0; i < 4096; i++) blk[i] = (i * 7 + 3) & 255;
const dev = fs.openSync("/dev/nvme0n1", "r+");
fs.writeSync(dev, blk, 0, 4096, size - 4096);
fs.fsyncSync(dev);
const back = Buffer.alloc(4096);
fs.readSync(dev, back, 0, 4096, size - 4096);

// Throughput: 3 MiB through the raw fd (raw tail = last 4 MiB of 64 MiB,
// below the pattern block), then a 4 MiB file write + read.
const chunk = Buffer.alloc(1 << 20, 0x5a);
let t0 = Date.now();
for (let i = 0; i < 3; i++) fs.writeSync(dev, chunk, 0, chunk.length, size - (4 << 20) + i * chunk.length);
fs.fsyncSync(dev);
const rawW = Date.now() - t0;
t0 = Date.now();
for (let i = 0; i < 3; i++) fs.readSync(dev, chunk, 0, chunk.length, size - (4 << 20) + i * chunk.length);
const rawR = Date.now() - t0;
fs.closeSync(dev);
const bf = fs.openSync("/nvme/bulk.bin", "w");
t0 = Date.now();
for (let i = 0; i < 4; i++) fs.writeSync(bf, chunk);
fs.fsyncSync(bf);
const fileW = Date.now() - t0;
fs.closeSync(bf);
const rf = fs.openSync("/nvme/bulk.bin", "r");
t0 = Date.now();
let got = 0;
for (let i = 0; i < 4; i++) got += fs.readSync(rf, chunk, 0, chunk.length, null);
const fileR = Date.now() - t0;
fs.closeSync(rf);

const st = fs.statSync("/nvme/db/records.json");
console.log("names:", fs.readdirSync("/nvme").sort().join(","));
console.log("logs:", fs.readdirSync("/nvme/logs").sort().join(","));
console.log("records:", st.size, st.isFile(), fs.statSync("/nvme/db").isDirectory());
console.log("pos:", pb.toString(), fs.readFileSync("/nvme/logs/A Fairly Long Log File Name.txt", "utf8"));
console.log("raw:", fs.statSync("/dev/nvme0n1").isBlockDevice(), size, back.equals(blk), got);
console.log(`perf-ms: rawW=${rawW} rawR=${rawR} fileW=${fileW} fileR=${fileR}`);
"#;

const NODE_READER: &str = r#"
import fs from "node:fs";

const recs = JSON.parse(fs.readFileSync("/nvme/db/records.json", "utf8"));
const log = fs.readFileSync("/nvme/logs/app.log", "utf8").split("\n").filter(Boolean);
const size = fs.statSync("/dev/nvme0n1").size;
const dev = fs.openSync("/dev/nvme0n1", "r");
const back = Buffer.alloc(4096);
fs.readSync(dev, back, 0, 4096, size - 4096);
fs.closeSync(dev);
let rawOk = true;
for (let i = 0; i < 4096; i++) if (back[i] !== ((i * 7 + 3) & 255)) rawOk = false;
fs.renameSync("/nvme/logs/app.log", "/nvme/logs/app.1.log");
fs.unlinkSync("/nvme/bulk.bin");
fs.rmSync("/nvme/db", { recursive: true });
fs.writeFileSync("/nvme/reboot.txt", "second boot");
console.log("persist:", recs.length, recs[199].name, log.length, log[24], log[25], rawOk);
console.log("after:", fs.readdirSync("/nvme").sort().join(","), fs.readdirSync("/nvme/logs").sort().join(","), fs.existsSync("/nvme/db"));
"#;

#[test]
fn kvm_node_compat_nvme_fs_raw_blocks_zero_host_calls_and_persistence() {
    let dir = temp_dir("node_app");
    let img = dir.join("disk.img");
    let size = 64u64 << 20;

    let t = Instant::now();
    let r1 = run_node_app("writer", NODE_WRITER, NvmeDisk::open_file(&img, Some(size)).unwrap());
    let wall1 = t.elapsed();
    let s1 = r1.emu.stats();
    eprintln!(
        "NVMe node writer: wall={wall1:?} kvm_run={} us exits={} (pio={} mmio={} doorbells={}) admin={} io={} reads={} ({} KiB) writes={} ({} KiB) flushes={} dirty={} KiB\n{}",
        r1.kvm_run_us, r1.exits, s1.pio_exits, s1.mmio_exits, s1.doorbells, s1.admin_commands, s1.io_commands,
        s1.reads, s1.bytes_read >> 10, s1.writes, s1.bytes_written >> 10, s1.flushes, r1.dirty_kib, r1.console
    );
    assert_eq!(s1.errors, 0);
    let mut lines = r1.console.lines();
    assert_eq!(lines.next(), Some("names: bulk.bin,db,logs"));
    assert_eq!(lines.next(), Some("logs: A Fairly Long Log File Name.txt,app.log"));
    let rec_len = {
        let recs: Vec<String> = (0..200)
            .map(|i| format!(r#"{{"id":{i},"name":"record-{i}","tags":["nvme","fat32"],"score":{}}}"#, fmt_js_num(i as f64 * 1.5)))
            .collect();
        format!("[{}]", recs.join(",")).len()
    };
    assert_eq!(lines.next(), Some(format!("records: {rec_len} true true").as_str()));
    assert_eq!(lines.next(), Some("pos: 7XY ab234567XY"));
    assert_eq!(lines.next(), Some(format!("raw: true {size} true {}", 4 << 20).as_str()));
    assert!(lines.next().is_some_and(|l| l.starts_with("perf-ms: ")));
    assert!(s1.flushes >= 3, "fsyncSync must reach the device as NVMe Flush");
    drop(r1.emu);

    let r2 = run_node_app("reader", NODE_READER, NvmeDisk::open_file(&img, None).unwrap());
    eprintln!("NVMe node reader (VM #2): kvm_run={} us exits={}\n{}", r2.kvm_run_us, r2.exits, r2.console);
    assert_eq!(
        r2.console,
        "persist: 200 record-199 26 line 24 via-fd true\n\
         after: logs,reboot.txt A Fairly Long Log File Name.txt,app.1.log false\n"
    );
    drop(r2.emu);

    // The image is a valid FAT32 superfloppy to host tools.
    if let Some(fsck) = find_tool("fsck.fat") {
        let out = Command::new(fsck).arg("-n").arg(&img).output().unwrap();
        assert!(out.status.success(), "fsck.fat: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    }
    if let Some(mtype) = find_tool("mtype") {
        let out = Command::new(mtype).env("MTOOLS_SKIP_CHECK", "1").arg("-i").arg(&img).arg("::/reboot.txt").output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "second boot");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// JS `Number#toString` for the few values the writer emits.
fn fmt_js_num(v: f64) -> String {
    if v.fract() == 0.0 { format!("{}", v as i64) } else { format!("{v}") }
}

// ---------------------------------------------------------------------------
// WASI Preview 1

const WASI_NVME_WAT: &str = r#"
(module
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_seek" (func $fd_seek (param i32 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_sync" (func $fd_sync (param i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_close" (func $fd_close (param i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_filestat_get" (func $fd_filestat_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_readdir" (func $fd_readdir (param i32 i32 i32 i64 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_get" (func $fd_prestat_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_dir_name" (func $fd_prestat_dir_name (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_create_directory" (func $path_mkdir (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $proc_exit (param i32)))

  (memory (export "memory") 4)

  (data (i32.const 1024) "wasi")
  (data (i32.const 1040) "wasi/data.bin")
  (data (i32.const 1056) "wasi/second.txt")
  (data (i32.const 1072) "nvme0n1")
  (data (i32.const 1088) "second")
  (data (i32.const 1104) "OK ")
  (data (i32.const 1108) ",")
  (data (i32.const 1112) " raw-ok\n")
  (data (i32.const 1124) "data-ok ")

  (func $out (param $p i32) (param $n i32)
    (i32.store (i32.const 0) (local.get $p))
    (i32.store (i32.const 4) (local.get $n))
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8))))

  (func $check (param $err i32) (param $code i32)
    (if (i32.ne (local.get $err) (i32.const 0)) (then (call $proc_exit (local.get $code)))))

  (func $memeq (param $a i32) (param $b i32) (param $n i32) (result i32)
    (local $i i32)
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (if (i32.ne (i32.load8_u (i32.add (local.get $a) (local.get $i)))
                    (i32.load8_u (i32.add (local.get $b) (local.get $i))))
          (then (return (i32.const 0))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    (i32.const 1))

  ;; Preopen whose name is `len` bytes starting with byte `c1` at index 1.
  (func $find_preopen (param $len i32) (param $c1 i32) (result i32)
    (local $fd i32)
    (local.set $fd (i32.const 3))
    (loop $l
      (if (i32.eqz (call $fd_prestat_get (local.get $fd) (i32.const 16)))
        (then
          (if (i32.eq (i32.load (i32.const 20)) (local.get $len))
            (then
              (drop (call $fd_prestat_dir_name (local.get $fd) (i32.const 32) (local.get $len)))
              (if (i32.eq (i32.load8_u (i32.const 33)) (local.get $c1))
                (then (return (local.get $fd))))))))
      (local.set $fd (i32.add (local.get $fd) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $fd) (i32.const 32))))
    (call $proc_exit (i32.const 90))
    (i32.const -1))

  (func (export "_start")
    (local $nvme i32) (local $dev i32) (local $fd i32) (local $i i32) (local $used i32) (local $off i32)
    (local $size i64)
    (local.set $nvme (call $find_preopen (i32.const 5) (i32.const 110)))  ;; "/nvme"
    (local.set $dev (call $find_preopen (i32.const 4) (i32.const 100)))   ;; "/dev"

    ;; 64 KiB pattern at 65536 (page aligned: DMA'd straight from linear memory).
    (loop $fill
      (i32.store8 (i32.add (i32.const 65536) (local.get $i)) (i32.and (i32.add (i32.mul (local.get $i) (i32.const 13)) (i32.const 5)) (i32.const 255)))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $fill (i32.lt_u (local.get $i) (i32.const 65536))))

    (call $check (call $path_mkdir (local.get $nvme) (i32.const 1024) (i32.const 4)) (i32.const 10))
    ;; path_open(CREAT|TRUNC), fd_write 64 KiB + 100 B (two iovecs), fd_sync.
    (call $check (call $path_open (local.get $nvme) (i32.const 0) (i32.const 1040) (i32.const 13) (i32.const 9)
                       (i64.const -1) (i64.const -1) (i32.const 0) (i32.const 48)) (i32.const 11))
    (local.set $fd (i32.load (i32.const 48)))
    (i32.store (i32.const 64) (i32.const 65536))
    (i32.store (i32.const 68) (i32.const 65536))
    (i32.store (i32.const 72) (i32.const 65536))
    (i32.store (i32.const 76) (i32.const 100))
    (call $check (call $fd_write (local.get $fd) (i32.const 64) (i32.const 2) (i32.const 80)) (i32.const 12))
    (if (i32.ne (i32.load (i32.const 80)) (i32.const 65636)) (then (call $proc_exit (i32.const 13))))
    (call $check (call $fd_sync (local.get $fd)) (i32.const 14))
    ;; fd_seek(4096) + fd_read 8 KiB (aligned: zero-copy) and fd_seek(65600) + 36 B tail.
    (call $check (call $fd_seek (local.get $fd) (i64.const 4096) (i32.const 0) (i32.const 88)) (i32.const 15))
    (i32.store (i32.const 64) (i32.const 196608))
    (i32.store (i32.const 68) (i32.const 8192))
    (call $check (call $fd_read (local.get $fd) (i32.const 64) (i32.const 1) (i32.const 80)) (i32.const 16))
    (if (i32.eqz (call $memeq (i32.const 196608) (i32.const 69632) (i32.const 8192))) (then (call $proc_exit (i32.const 17))))
    (call $check (call $fd_seek (local.get $fd) (i64.const 65600) (i32.const 0) (i32.const 88)) (i32.const 18))
    (i32.store (i32.const 68) (i32.const 100))
    (call $check (call $fd_read (local.get $fd) (i32.const 64) (i32.const 1) (i32.const 80)) (i32.const 19))
    (if (i32.ne (i32.load (i32.const 80)) (i32.const 36)) (then (call $proc_exit (i32.const 20))))
    (if (i32.eqz (call $memeq (i32.const 196608) (i32.const 65600) (i32.const 36))) (then (call $proc_exit (i32.const 21))))
    (call $check (call $fd_close (local.get $fd)) (i32.const 22))
    (call $out (i32.const 1124) (i32.const 8))

    ;; A second file, then fd_readdir on /nvme/wasi.
    (call $check (call $path_open (local.get $nvme) (i32.const 0) (i32.const 1056) (i32.const 15) (i32.const 1)
                       (i64.const -1) (i64.const -1) (i32.const 0) (i32.const 48)) (i32.const 23))
    (local.set $fd (i32.load (i32.const 48)))
    (i32.store (i32.const 64) (i32.const 1088))
    (i32.store (i32.const 68) (i32.const 6))
    (call $check (call $fd_write (local.get $fd) (i32.const 64) (i32.const 1) (i32.const 80)) (i32.const 24))
    (drop (call $fd_close (local.get $fd)))
    (call $check (call $path_open (local.get $nvme) (i32.const 0) (i32.const 1024) (i32.const 4) (i32.const 2)
                       (i64.const -1) (i64.const -1) (i32.const 0) (i32.const 48)) (i32.const 25))
    (local.set $fd (i32.load (i32.const 48)))
    (call $check (call $fd_readdir (local.get $fd) (i32.const 8192) (i32.const 4096) (i64.const 0) (i32.const 80)) (i32.const 26))
    (local.set $used (i32.load (i32.const 80)))
    (call $out (i32.const 1104) (i32.const 3))
    (block $done
      (loop $ents
        (br_if $done (i32.gt_u (i32.add (local.get $off) (i32.const 24)) (local.get $used)))
        (call $out (i32.add (i32.const 8216) (local.get $off)) (i32.load (i32.add (i32.const 8208) (local.get $off))))
        (call $out (i32.const 1108) (i32.const 1))
        (local.set $off (i32.add (local.get $off) (i32.add (i32.const 24) (i32.load (i32.add (i32.const 8208) (local.get $off))))))
        (br $ents)))
    (drop (call $fd_close (local.get $fd)))

    ;; Raw namespace: last 16 KiB via /dev/nvme0n1 (outside the FAT32 volume).
    (call $check (call $path_open (local.get $dev) (i32.const 0) (i32.const 1072) (i32.const 7) (i32.const 0)
                       (i64.const -1) (i64.const -1) (i32.const 0) (i32.const 48)) (i32.const 27))
    (local.set $fd (i32.load (i32.const 48)))
    (call $check (call $fd_filestat_get (local.get $fd) (i32.const 256)) (i32.const 28))
    (local.set $size (i64.load (i32.const 288)))
    (call $check (call $fd_seek (local.get $fd) (i64.sub (local.get $size) (i64.const 16384)) (i32.const 0) (i32.const 88)) (i32.const 29))
    (i32.store (i32.const 64) (i32.const 65536))
    (i32.store (i32.const 68) (i32.const 16384))
    (call $check (call $fd_write (local.get $fd) (i32.const 64) (i32.const 1) (i32.const 80)) (i32.const 30))
    (call $check (call $fd_sync (local.get $fd)) (i32.const 31))
    (call $check (call $fd_seek (local.get $fd) (i64.sub (local.get $size) (i64.const 16384)) (i32.const 0) (i32.const 88)) (i32.const 32))
    (i32.store (i32.const 64) (i32.const 131072))
    (call $check (call $fd_read (local.get $fd) (i32.const 64) (i32.const 1) (i32.const 80)) (i32.const 33))
    (if (i32.eqz (call $memeq (i32.const 131072) (i32.const 65536) (i32.const 16384))) (then (call $proc_exit (i32.const 34))))
    (drop (call $fd_close (local.get $fd)))
    (call $out (i32.const 1112) (i32.const 8))
  )
)
"#;

/// WASI reader: checks that the pages the writer's `fd_read`s DMA'd into are
/// back to the template's zeros, then re-reads `/nvme` and the raw tail.
const WASI_NVME_READER_WAT: &str = r#"
(module
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_seek" (func $fd_seek (param i32 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_close" (func $fd_close (param i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_filestat_get" (func $fd_filestat_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_get" (func $fd_prestat_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_dir_name" (func $fd_prestat_dir_name (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $proc_exit (param i32)))

  (memory (export "memory") 4)

  (data (i32.const 1024) "wasi/second.txt")
  (data (i32.const 1040) "wasi/data.bin")
  (data (i32.const 1056) "nvme0n1")
  (data (i32.const 1072) " data-ok")
  (data (i32.const 1088) " raw-ok\n")

  (func $out (param $p i32) (param $n i32)
    (i32.store (i32.const 0) (local.get $p))
    (i32.store (i32.const 4) (local.get $n))
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8))))

  (func $check (param $err i32) (param $code i32)
    (if (i32.ne (local.get $err) (i32.const 0)) (then (call $proc_exit (local.get $code)))))

  (func $memeq (param $a i32) (param $b i32) (param $n i32) (result i32)
    (local $i i32)
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (if (i32.ne (i32.load8_u (i32.add (local.get $a) (local.get $i)))
                    (i32.load8_u (i32.add (local.get $b) (local.get $i))))
          (then (return (i32.const 0))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    (i32.const 1))

  (func $zero (param $a i32) (param $n i32) (result i32)
    (local $i i32)
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (if (i32.load (i32.add (local.get $a) (local.get $i))) (then (return (i32.const 0))))
        (local.set $i (i32.add (local.get $i) (i32.const 4)))
        (br $l)))
    (i32.const 1))

  (func $find_preopen (param $len i32) (param $c1 i32) (result i32)
    (local $fd i32)
    (local.set $fd (i32.const 3))
    (loop $l
      (if (i32.eqz (call $fd_prestat_get (local.get $fd) (i32.const 16)))
        (then
          (if (i32.eq (i32.load (i32.const 20)) (local.get $len))
            (then
              (drop (call $fd_prestat_dir_name (local.get $fd) (i32.const 32) (local.get $len)))
              (if (i32.eq (i32.load8_u (i32.const 33)) (local.get $c1))
                (then (return (local.get $fd))))))))
      (local.set $fd (i32.add (local.get $fd) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $fd) (i32.const 32))))
    (call $proc_exit (i32.const 90))
    (i32.const -1))

  (func (export "_start")
    (local $nvme i32) (local $dev i32) (local $fd i32) (local $i i32) (local $size i64)
    ;; Device DMA from the previous request must not survive the reset.
    (if (i32.eqz (call $zero (i32.const 131072) (i32.const 73728))) (then (call $proc_exit (i32.const 50))))
    (local.set $nvme (call $find_preopen (i32.const 5) (i32.const 110)))
    (local.set $dev (call $find_preopen (i32.const 4) (i32.const 100)))
    (loop $fill
      (i32.store8 (i32.add (i32.const 65536) (local.get $i)) (i32.and (i32.add (i32.mul (local.get $i) (i32.const 13)) (i32.const 5)) (i32.const 255)))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $fill (i32.lt_u (local.get $i) (i32.const 65536))))

    (call $check (call $path_open (local.get $nvme) (i32.const 0) (i32.const 1024) (i32.const 15) (i32.const 0)
                       (i64.const -1) (i64.const -1) (i32.const 0) (i32.const 48)) (i32.const 51))
    (local.set $fd (i32.load (i32.const 48)))
    (i32.store (i32.const 64) (i32.const 4096))
    (i32.store (i32.const 68) (i32.const 64))
    (call $check (call $fd_read (local.get $fd) (i32.const 64) (i32.const 1) (i32.const 80)) (i32.const 52))
    (call $out (i32.const 4096) (i32.load (i32.const 80)))
    (drop (call $fd_close (local.get $fd)))

    (call $check (call $path_open (local.get $nvme) (i32.const 0) (i32.const 1040) (i32.const 13) (i32.const 0)
                       (i64.const -1) (i64.const -1) (i32.const 0) (i32.const 48)) (i32.const 53))
    (local.set $fd (i32.load (i32.const 48)))
    (i32.store (i32.const 64) (i32.const 131072))
    (i32.store (i32.const 68) (i32.const 65536))
    (call $check (call $fd_read (local.get $fd) (i32.const 64) (i32.const 1) (i32.const 80)) (i32.const 54))
    (if (i32.ne (i32.load (i32.const 80)) (i32.const 65536)) (then (call $proc_exit (i32.const 55))))
    (if (i32.eqz (call $memeq (i32.const 131072) (i32.const 65536) (i32.const 65536))) (then (call $proc_exit (i32.const 56))))
    (drop (call $fd_close (local.get $fd)))
    (call $out (i32.const 1072) (i32.const 8))

    (call $check (call $path_open (local.get $dev) (i32.const 0) (i32.const 1056) (i32.const 7) (i32.const 0)
                       (i64.const -1) (i64.const -1) (i32.const 0) (i32.const 48)) (i32.const 57))
    (local.set $fd (i32.load (i32.const 48)))
    (call $check (call $fd_filestat_get (local.get $fd) (i32.const 256)) (i32.const 58))
    (local.set $size (i64.load (i32.const 288)))
    (call $check (call $fd_seek (local.get $fd) (i64.sub (local.get $size) (i64.const 16384)) (i32.const 0) (i32.const 88)) (i32.const 59))
    (i32.store (i32.const 64) (i32.const 196608))
    (i32.store (i32.const 68) (i32.const 16384))
    (call $check (call $fd_read (local.get $fd) (i32.const 64) (i32.const 1) (i32.const 80)) (i32.const 60))
    (if (i32.eqz (call $memeq (i32.const 196608) (i32.const 65536) (i32.const 16384))) (then (call $proc_exit (i32.const 61))))
    (drop (call $fd_close (local.get $fd)))
    (call $out (i32.const 1088) (i32.const 8))
  )
)
"#;

/// L0 "runtime" for WASI units on a `WarmVm`: owns the linear memory and
/// re-exports the Ring-0 WASI host functions the units import from `"rt"`.
const WASI_RT_WAT: &str = r#"
(module
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_seek" (func $fd_seek (param i32 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_sync" (func $fd_sync (param i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_close" (func $fd_close (param i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_filestat_get" (func $fd_filestat_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_readdir" (func $fd_readdir (param i32 i32 i32 i64 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_get" (func $fd_prestat_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_dir_name" (func $fd_prestat_dir_name (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_create_directory" (func $path_create_directory (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $proc_exit (param i32)))
  (memory (export "memory") 4)
  (func (export "func/fs_runtime_start"))
  (export "fd_write" (func $fd_write))
  (export "fd_read" (func $fd_read))
  (export "fd_seek" (func $fd_seek))
  (export "fd_sync" (func $fd_sync))
  (export "fd_close" (func $fd_close))
  (export "fd_filestat_get" (func $fd_filestat_get))
  (export "fd_readdir" (func $fd_readdir))
  (export "fd_prestat_get" (func $fd_prestat_get))
  (export "fd_prestat_dir_name" (func $fd_prestat_dir_name))
  (export "path_open" (func $path_open))
  (export "path_create_directory" (func $path_create_directory))
  (export "proc_exit" (func $proc_exit))
)
"#;

/// The same module as a unit importing WASI and its memory from `"rt"`.
fn rt_unit(wat: &str) -> Vec<u8> {
    let wat = wat
        .replace(r#"(import "wasi_snapshot_preview1" "#, r#"(import "rt" "#)
        .replace(r#"(memory (export "memory") 4)"#, r#"(import "rt" "memory" (memory 4)) (export "memory" (memory 0))"#);
    precompile_for_unikernel(wat.as_bytes(), 256 << 10).expect("precompiling WASI unit")
}

#[test]
fn kvm_wasi_nvme_warm_vm_rw_seek_sync_readdir_raw_and_dma_reset() {
    let kvm = Kvm::new().unwrap();
    let rt = precompile_for_unikernel(WASI_RT_WAT.as_bytes(), 256 << 10).unwrap();
    let kernel = UnikernelImage::load_elf_with_capabilities(&kernel_elf(), Some(&rt), [None, None, None, None], None, None, 0)
        .expect("packing Slot 0");
    let l0 = WarmVm::capture_l0_base(&kvm, &kernel, 8 << 20, 256 << 10).expect("L0 capture");
    let l0 = MaterializedSnapshot::from_layers(&l0, &[]).expect("L0 materialize");
    let writer = MaterializedSlot1::from_bytes(&rt_unit(WASI_NVME_WAT)).unwrap();
    let reader = MaterializedSlot1::from_bytes(&rt_unit(WASI_NVME_READER_WAT)).unwrap();
    let cpuid = kvm.get_supported_cpuid(kvm_bindings::KVM_MAX_CPUID_ENTRIES).unwrap();
    let mut vm = WarmVm::restore_pooled(&kvm, &cpuid, &kernel, &l0, &[], Some(Slot1Target::HotSwapWindow(&writer)), [1, 2, 3, 4], 1)
        .expect("restoring pooled WarmVm");
    assert!(vm.attach_nvme(NvmeEmulator::with_lba_size(NvmeDisk::memory(48 << 20), 4096)).is_none());
    let req = RunRequest {
        export_name: "_start",
        call_kind: CALL_UNIT_TO_UNIT,
        gc_heap_initial_bytes: 256 << 10,
        slot3_size_bytes: 8 << 20,
        ..Default::default()
    };

    let s0 = vm.nvme().unwrap().stats();
    let rep = vm.run_to_completion(&req).expect("running WASI writer");
    let s1 = vm.nvme().unwrap().stats();
    eprintln!(
        "WASI NVMe writer: kvm_run={} us exits={} pio={} mmio={} doorbells={} admin={} io={} read={} KiB written={} KiB flushes={} dirty={} KiB console={:?}",
        rep.kvm_run_micros, rep.exits, s1.pio_exits, s1.mmio_exits, s1.doorbells, s1.admin_commands, s1.io_commands,
        s1.bytes_read >> 10, s1.bytes_written >> 10, s1.flushes, rep.dirty_slot3_pages * 4, rep.console
    );
    assert_eq!(rep.status, STATUS_OK, "exit code {} console {:?}", rep.result_i32(), rep.console);
    assert_eq!(rep.console, "data-ok OK data.bin,second.txt, raw-ok\n");
    assert_only_nvme_exits(&rep, &s0, &s1);
    assert_eq!(vm.host_call_count(), 0);
    assert_eq!(s1.errors, 0);
    assert!(s1.flushes >= 2);

    // A different tenant (hot swap), then the same tenant again (reset): both
    // restore the pages the device DMA'd into, re-probe the controller and
    // see the data the first request wrote.
    for (i, same_tenant) in [false, true].into_iter().enumerate() {
        let swapped = vm.hot_swap_fixed(&Slot1Target::HotSwapWindow(&reader), &l0, [5, 6, 7, i as u64]).expect("hot swap");
        assert_eq!(swapped, same_tenant);
        let before = vm.nvme().unwrap().stats();
        let rep = vm.run_to_completion(&req).expect("running WASI reader");
        let after = vm.nvme().unwrap().stats();
        eprintln!(
            "WASI NVMe reader #{i}: kvm_run={} us exits={} admin={} io={} read={} KiB dirty={} KiB",
            rep.kvm_run_micros, rep.exits, after.admin_commands - before.admin_commands, after.io_commands - before.io_commands,
            (after.bytes_read - before.bytes_read) >> 10, rep.dirty_slot3_pages * 4
        );
        assert_eq!(rep.status, STATUS_OK, "reader #{i} exit code {} console {:?}", rep.result_i32(), rep.console);
        assert_eq!(rep.console, "second data-ok raw-ok\n");
        assert_only_nvme_exits(&rep, &before, &after);
    }
    assert_eq!(vm.host_call_count(), 0);
    let emu = vm.detach_nvme().expect("NVMe quiesced").expect("emulator attached");
    assert_eq!(emu.stats().errors, 0);

    // The in-memory namespace holds a FAT32 volume with the guest's files.
    let disk = emu.disk().memory_bytes().unwrap();
    assert_eq!(&disk[510..512], &[0x55, 0xaa]);
    assert_eq!(&disk[82..90], b"FAT32   ");
    let size = disk.len();
    let pattern: Vec<u8> = (0..16384u32).map(|i| ((i * 13 + 5) & 255) as u8).collect();
    assert_eq!(&disk[size - 16384..], &pattern[..]);
    if let (Some(fsck), Some(mtype)) = (find_tool("fsck.fat"), find_tool("mtype")) {
        let dir = temp_dir("wasi_img");
        let img = dir.join("disk.img");
        std::fs::write(&img, disk).unwrap();
        let out = Command::new(fsck).arg("-n").arg(&img).output().unwrap();
        assert!(out.status.success(), "fsck.fat: {}", String::from_utf8_lossy(&out.stdout));
        let out = Command::new(mtype).env("MTOOLS_SKIP_CHECK", "1").arg("-i").arg(&img).arg("::/wasi/second.txt").output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "second");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The writer as a standalone one-shot module (`RunRequest::nvme`).
#[test]
fn kvm_wasi_nvme_one_shot_zero_host_calls() {
    let kvm = Kvm::new().unwrap();
    let kernel = UnikernelImage::load_elf_with_capabilities(&kernel_elf(), None, [None, None, None, None], None, None, 0).unwrap();
    let cwasm = precompile_for_unikernel(WASI_NVME_WAT.as_bytes(), 256 << 10).unwrap();
    let emu = Mutex::new(NvmeEmulator::new(NvmeDisk::memory(48 << 20)));
    let req = RunRequest {
        export_name: "_start",
        call_kind: CALL_UNIT_TO_UNIT,
        gc_heap_initial_bytes: 256 << 10,
        slot3_size_bytes: 8 << 20,
        nvme: Some(&emu),
        ..Default::default()
    };
    let rep = run_cwasm_once(&kvm, &kernel, &cwasm, &req).expect("running WASI NVMe guest");
    let emu = emu.into_inner().unwrap();
    let s = emu.stats();
    eprintln!(
        "WASI NVMe one-shot (512 B LBAs): kvm_run={} us exits={} io={} dirty={} KiB",
        rep.kvm_run_micros, rep.exits, s.io_commands, rep.dirty_slot3_pages * 4
    );
    assert_eq!(rep.status, STATUS_OK, "exit code {} console {:?}", rep.result_i32(), rep.console);
    assert_eq!(rep.console, "data-ok OK data.bin,second.txt, raw-ok\n");
    assert_only_nvme_exits(&rep, &NvmeEmuStats::default(), &s);
    assert_eq!(s.errors, 0);
    emu.quiesce_check().unwrap();
}

// ---------------------------------------------------------------------------
// Interop: host-formatted FAT32 on a raw block backing

#[test]
fn kvm_raw_block_backing_host_mkfs_fat_interop() {
    let (Some(mkfs), Some(mcopy), Some(mtype), Some(fsck)) =
        (find_tool("mkfs.fat"), find_tool("mcopy"), find_tool("mtype"), find_tool("fsck.fat"))
    else {
        eprintln!("skipping: dosfstools/mtools not installed");
        return;
    };
    let dir = temp_dir("interop");
    let img = dir.join("host.img");
    std::fs::File::create(&img).unwrap().set_len(96 << 20).unwrap();
    let out = Command::new(&mkfs).args(["-F", "32", "-n", "HOSTVOL"]).arg(&img).output().unwrap();
    assert!(out.status.success(), "mkfs.fat: {}", String::from_utf8_lossy(&out.stderr));
    let seed = dir.join("from-host.txt");
    std::fs::write(&seed, "written by mtools").unwrap();
    let out = Command::new(&mcopy).env("MTOOLS_SKIP_CHECK", "1").arg("-i").arg(&img).arg(&seed).arg("::/from-host.txt").output().unwrap();
    assert!(out.status.success(), "mcopy: {}", String::from_utf8_lossy(&out.stderr));

    let app = r#"
import fs from "node:fs";
const host = fs.readFileSync("/nvme/from-host.txt", "utf8");
fs.mkdirSync("/nvme/guest dir/nested", { recursive: true });
fs.writeFileSync("/nvme/guest dir/nested/from-guest.txt", "written by the Ring-0 driver: " + host.length);
const big = Buffer.alloc(300000);
for (let i = 0; i < big.length; i++) big[i] = i % 251;
fs.writeFileSync("/nvme/guest dir/big.bin", big);
console.log("interop:", host, fs.readdirSync("/nvme").sort().join(","), fs.statSync("/nvme/guest dir/big.bin").size);
"#;
    let run = run_node_app("interop", app, NvmeDisk::open_raw_device(&img, false).unwrap());
    eprintln!("raw-device interop: exits={} {}", run.exits, run.console);
    assert_eq!(run.console, "interop: written by mtools from-host.txt,guest dir 300000\n");
    drop(run.emu);

    let out = Command::new(&fsck).arg("-n").arg(&img).output().unwrap();
    assert!(out.status.success(), "fsck.fat rejected guest writes: {}", String::from_utf8_lossy(&out.stdout));
    let out = Command::new(&mtype).env("MTOOLS_SKIP_CHECK", "1").arg("-i").arg(&img).arg("::/guest dir/nested/from-guest.txt").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "written by the Ring-0 driver: 17");
    let out = Command::new(&mtype).env("MTOOLS_SKIP_CHECK", "1").arg("-i").arg(&img).arg("::/guest dir/big.bin").output().unwrap();
    let want: Vec<u8> = (0..300000u32).map(|i| (i % 251) as u8).collect();
    assert!(out.stdout == want, "big.bin mismatch ({} bytes)", out.stdout.len());
    let _ = std::fs::remove_dir_all(&dir);
}
