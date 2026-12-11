//! Track DW-3 end to end (docs/unikernel-nvme-qd32-node-l0.md).
//!
//! 1. A shared `--node-compat` `L0` ([`NodeL0Template`]) and two linked
//!    multi-file ES module tenants compiled by liboffscript
//!    (`runtime_preparation(Variant::Script, ..)` +
//!    `compile_graph_linked_with_options`). Tenant A writes `/nvme` and
//!    `/dev/nvme0n1` with `node:fs`, `Buffer` and `node:crypto`; tenant B
//!    reads them back with `node:fs`, `node:path` and `node:zlib`. The
//!    modules are compiled once, at `L1` capture, by a sidecar
//!    [`ProcessDynamicBackend`]. Requests on pooled shells, cross-tenant
//!    hot-swaps and same-tenant resets then need 0 `HC_HOST_CALL`s.
//! 2. A file fragmented into 32 clusters, read with one `fd_read` from a
//!    backend whose blocks take 25 ms each. The guest submits the 32 Read
//!    commands behind one SQ doorbell, and the emulator folds them into one
//!    `PendingNvmeIo`, so the read takes one round trip, not 32.
//! 3. 4 MiB `readSync` / `readFileSync` throughput on `/nvme` and
//!    `/dev/nvme0n1`.
//!
//! Needs `/dev/kvm`, the guest ELF
//! (`target/x86_64-unknown-none/test262/offscript-unikernel`, or
//! `DW3_KERNEL_ELF`) and an `offscript` rlib built with
//! `--features unikernel-vm` (`scripts/agent-cargo.sh build --bin offscript
//! --features unikernel-vm`).

use kvm_ioctls::Kvm;
use offscript_unikernel_abi::*;
use offscript_unikernel_vmm::bare_image::{PackBlob, parse_pack};
use offscript_unikernel_vmm::host_capabilities::{default_intl_data_blob_ref, pack_default_tzif_blob};
use offscript_unikernel_vmm::node_l0::{NodeL0Assets, NodeL0Template, ProcessDynamicBackend, TenantSetup};
use offscript_unikernel_vmm::nvme_backend::{NvmeBlockBackend, ReadCompletion, StoragePoll};
use offscript_unikernel_vmm::nvme_emu::{NvmeDisk, NvmeEmuStats, NvmeEmulator};
use offscript_unikernel_vmm::pool::SharedKvmContext;
use offscript_unikernel_vmm::snapshot::{MaterializedSlot1, MaterializedSnapshot, Slot1Target, WarmVm};
use offscript_unikernel_vmm::{RunRequest, UnikernelImage, precompile_for_unikernel, run_cwasm_once};
use sha2::Digest;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

fn repo_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().unwrap().parent().unwrap().to_path_buf()
}

fn kernel_elf_path() -> PathBuf {
    std::env::var_os("DW3_KERNEL_ELF")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root().join("target/x86_64-unknown-none/test262/offscript-unikernel"))
}

fn kernel_elf() -> Vec<u8> {
    std::fs::read(kernel_elf_path()).expect("reading the guest ELF (build crates/unikernel first)")
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("offscript_dw3_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn median(v: &mut [u64]) -> u64 {
    v.sort_unstable();
    v[v.len() / 2]
}

// ---------------------------------------------------------------------------
// liboffscript helper: node runtime, linked/whole graphs, prewarm, compiler

const HELPER_SRC: &str = r#"use std::io::{Read, Write};
use std::path::Path;

fn node() -> offscript::JavascriptOptions {
    offscript::JavascriptOptions { node_compat: true, ..Default::default() }
}

fn from_bytes<T: Default + Copy>(b: &[u8]) -> T {
    let mut v = T::default();
    assert_eq!(std::mem::size_of::<T>(), b.len());
    unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), (&mut v as *mut T).cast::<u8>(), b.len()) };
    v
}

fn to_bytes<T: Copy>(v: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts((v as *const T).cast::<u8>(), std::mem::size_of::<T>()) }
}

/// `ProcessDynamicBackend` frames (crates/unikernel-vmm/src/node_l0.rs).
fn serve() {
    let new = || offscript::unikernel_dynamic::OffscriptDynamicBackend::new(Default::default());
    let mut backend = new();
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    loop {
        let mut tag = [0u8; 1];
        if input.read_exact(&mut tag).is_err() {
            return;
        }
        if tag[0] == 2 {
            backend = new();
            continue;
        }
        let mut head = [0u8; 52];
        input.read_exact(&mut head).unwrap();
        let mut body = vec![0u8; u32::from_le_bytes(head[48..].try_into().unwrap()) as usize];
        input.read_exact(&mut body).unwrap();
        let req = from_bytes(&head[..48]);
        let (resp, payload) = backend.handle_call(&req, &body);
        output.write_all(to_bytes(&resp)).unwrap();
        output.write_all(&(payload.len() as u32).to_le_bytes()).unwrap();
        output.write_all(&payload).unwrap();
        output.flush().unwrap();
    }
}

fn run(a: Vec<String>) {
    match a[1].as_str() {
        "runtime" => {
            let prep = offscript::units::runtime_preparation(offscript::units::Variant::Script, node()).unwrap();
            let rt = offscript::units::runtime(offscript::units::Variant::Script, node()).unwrap();
            assert_eq!(rt.manifest.id, prep.manifest().id);
            std::fs::write(&a[2], &rt.wasm).unwrap();
            println!("{}", prep.manifest().id);
        }
        mode @ ("linked" | "whole") => {
            let (graph, _) = offscript::modules::bundle_native_with_options(
                Path::new(&a[2]),
                offscript::modules::Language::JavaScript,
                true,
            )
            .expect("bundling the node-compat ES module graph")
            .expect("an ES module graph");
            let art = if mode == "linked" {
                offscript::module_bundle::compile_graph_linked_with_options(graph, node())
            } else {
                offscript::module_bundle::compile_graph(graph, node())
            }
            .expect("compiling the ES module graph");
            std::fs::write(&a[3], &art.wasm).unwrap();
        }
        "prewarm" => {
            let opts = offscript::unikernel_vm::PrewarmOptions {
                cache_dir: Some(a[2].clone().into()),
                unikernel_elf: Some(a[3].clone().into()),
            };
            offscript::unikernel_vm::prewarm_variant(&opts, false, true).expect("prewarming");
        }
        "serve" => serve(),
        other => panic!("unknown mode {other}"),
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    std::thread::Builder::new().stack_size(512 << 20).spawn(move || run(a)).unwrap().join().unwrap();
}
"#;

struct Helper {
    bin: PathBuf,
    dir: PathBuf,
}

fn helper() -> &'static Helper {
    static H: OnceLock<Helper> = OnceLock::new();
    H.get_or_init(|| {
        let dir = temp_dir("helper");
        let deps = repo_root().join("target/test262/deps");
        let mut rlibs: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&deps)
            .expect("target/test262/deps")
            .flatten()
            .filter(|e| {
                let n = e.file_name();
                let n = n.to_string_lossy();
                n.starts_with("liboffscript-") && n.ends_with(".rlib")
            })
            .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path()))
            .collect();
        rlibs.sort_by(|a, b| b.0.cmp(&a.0));
        let src = dir.join("dw3_helper.rs");
        let bin = dir.join("dw3_helper");
        std::fs::write(&src, HELPER_SRC).unwrap();
        let mut errors = String::new();
        for (_, rlib) in &rlibs {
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
            if out.status.success() {
                return Helper { bin, dir };
            }
            errors.push_str(&String::from_utf8_lossy(&out.stderr));
        }
        panic!(
            "no offscript rlib with `unikernel_vm` (scripts/agent-cargo.sh build --bin offscript --features unikernel-vm):\n{errors}"
        );
    })
}

fn run_helper(args: &[&std::ffi::OsStr]) -> String {
    let h = helper();
    let out = Command::new(&h.bin)
        .env("OFFSCRIPT_CACHE_DIR", h.dir.join("cache"))
        .args(args)
        .output()
        .expect("running dw3_helper");
    assert!(out.status.success(), "dw3_helper {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

/// Write an ES module graph (`(file, source)`, entry first) and compile it.
fn compile_graph(tag: &str, mode: &str, files: &[(&str, &str)]) -> Vec<u8> {
    let dir = helper().dir.join(tag);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, src) in files {
        std::fs::write(dir.join(name), src).unwrap();
    }
    let out = dir.join(format!("{tag}.{mode}.wasm"));
    run_helper(&[mode.as_ref(), dir.join(files[0].0).as_os_str(), out.as_os_str()]);
    std::fs::read(out).unwrap()
}

// ---------------------------------------------------------------------------
// Test 1: node-compat L0 -> tenant L1s, hot-swap and reset, 0 host calls

const TENANT_A: &str = r#"import fs from "node:fs";
import { digest, pattern } from "./a_lib.mjs";

function handle(raw) {
  const n = Number(raw) | 0;
  const body = pattern(8192, n);
  fs.mkdirSync("/nvme/shared", { recursive: true });
  fs.writeFileSync("/nvme/shared/blob.bin", body);
  fs.writeFileSync("/nvme/shared/meta.json", JSON.stringify({ n, sha: digest(body) }));
  const size = fs.statSync("/dev/nvme0n1").size;
  const dev = fs.openSync("/dev/nvme0n1", "r+");
  fs.writeSync(dev, Buffer.alloc(4096, n & 255), 0, 4096, size - 4096);
  fs.fsyncSync(dev);
  fs.closeSync(dev);
  return `A ${n} ${digest(body)}`;
}

const next = __es.module_host;
__es.module_host = (op, raw) => (op === 100 ? handle(String(raw)) : next(op, raw));
console.log("tenant-a ready", digest(Buffer.from("warm")).slice(0, 8));
"#;

const TENANT_A_LIB: &str = r#"import crypto from "node:crypto";
import { Buffer } from "node:buffer";

export function pattern(len, n) {
  const b = Buffer.alloc(len);
  for (let i = 0; i < len; i++) b[i] = (i * 31 + n) & 255;
  return b;
}

export function digest(buf) {
  return crypto.createHash("sha256").update(buf).digest("hex");
}
"#;

const TENANT_B: &str = r#"import fs from "node:fs";
import path from "node:path";
import { roundTrip } from "./b_lib.mjs";

const dir = path.join("/nvme", "shared");

function handle(raw) {
  const meta = JSON.parse(fs.readFileSync(path.join(dir, "meta.json"), "utf8"));
  const blob = fs.readFileSync(path.join(dir, "blob.bin"));
  const { ok, smaller } = roundTrip(blob);
  const size = fs.statSync("/dev/nvme0n1").size;
  const dev = fs.openSync("/dev/nvme0n1", "r");
  const blk = Buffer.alloc(4096);
  fs.readSync(dev, blk, 0, 4096, size - 4096);
  fs.closeSync(dev);
  return `B ${raw} ${meta.n} ${meta.sha} ${blob.length} ${ok} ${smaller} ${blk[0]} ${blk[4095]} ${path.basename(dir)}`;
}

const next = __es.module_host;
__es.module_host = (op, raw) => (op === 100 ? handle(String(raw)) : next(op, raw));
console.log("tenant-b ready", path.join("a", "..", "b"));
"#;

const TENANT_B_LIB: &str = r#"import zlib from "node:zlib";

export function roundTrip(buf) {
  const packed = zlib.deflateSync(buf);
  return { ok: zlib.inflateSync(packed).equals(buf), smaller: packed.length < buf.length };
}
"#;

fn expected_a(n: u32) -> String {
    let body: Vec<u8> = (0..8192u32).map(|i| ((i * 31 + n) & 255) as u8).collect();
    format!("A {n} {}", hex(&sha2::Sha256::digest(&body)))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

struct NodeAssets {
    runtime_wasm: Vec<u8>,
    runtime_id: String,
    runtime_cwasm: Vec<u8>,
    engines: [Vec<u8>; 4],
    tz: Vec<u8>,
}

fn node_assets() -> &'static NodeAssets {
    static A: OnceLock<NodeAssets> = OnceLock::new();
    A.get_or_init(|| {
        let h = helper();
        let rt = h.dir.join("node-runtime.wasm");
        let runtime_id = run_helper(&["runtime".as_ref(), rt.as_os_str()]).trim().to_owned();
        let cache = h.dir.join("prewarm");
        run_helper(&["prewarm".as_ref(), cache.as_os_str(), kernel_elf_path().as_os_str()]);
        let read = |p: &str| std::fs::read(cache.join(p)).unwrap_or_else(|e| panic!("{p}: {e}"));
        NodeAssets {
            runtime_wasm: std::fs::read(&rt).unwrap(),
            runtime_id,
            runtime_cwasm: read("node-compat/runtime.cwasm"),
            engines: [read("regex_engine.cwasm"), read("normalizer.cwasm"), read("temporal.cwasm"), read("intl.cwasm")],
            tz: pack_default_tzif_blob().unwrap_or_default(),
        }
    })
}

impl NodeAssets {
    fn l0<'a>(&'a self, runtime: &'a [u8]) -> NodeL0Assets<'a> {
        let mut a = NodeL0Assets::new(runtime);
        a.engines = [Some(&self.engines[0]), Some(&self.engines[1]), Some(&self.engines[2]), Some(&self.engines[3])];
        let intl = default_intl_data_blob_ref();
        a.intl_data = (!intl.is_empty()).then_some(intl);
        a.tz_data = (!self.tz.is_empty()).then_some(self.tz.as_slice());
        a
    }
}

#[test]
fn kvm_node_l0_linked_tenants_hot_swap_and_reset_with_zero_host_calls() {
    let kvm = Kvm::new().unwrap();
    let assets = node_assets();
    let t = Instant::now();
    let l0 = NodeL0Template::capture(&kvm, &kernel_elf(), &assets.l0(&assets.runtime_wasm)).expect("node L0");
    let l0_ms = t.elapsed().as_secs_f64() * 1e3;
    let mut by_module = std::collections::BTreeMap::<&str, usize>::new();
    for (m, _) in &l0.runtime_imports {
        *by_module.entry(m.as_str()).or_default() += 1;
    }
    eprintln!(
        "node L0: runtime {} ({} KiB wasm), {} imports linked at L0 boot {by_module:?}, {} exports, {} L0 pages, capture {:.0} ms (incl. runtime precompile)",
        assets.runtime_id,
        assets.runtime_wasm.len() >> 10,
        l0.runtime_imports.len(),
        l0.runtime_exports.len(),
        l0.l0_layer.pages.len(),
        l0_ms
    );
    assert!(l0.runtime_imports.iter().any(|(m, n)| m == "offscript:node" && n == "fs_call"), "node-compat runtime imports node:fs");

    let a = compile_graph("tenant_a", "linked", &[("a.mjs", TENANT_A), ("a_lib.mjs", TENANT_A_LIB)]);
    let b = compile_graph("tenant_b", "linked", &[("b.mjs", TENANT_B), ("b_lib.mjs", TENANT_B_LIB)]);
    for (name, unit) in [("A", &a), ("B", &b)] {
        let links = l0.check_unit_links(unit).unwrap();
        eprintln!("tenant {name}: {} KiB unit, {} runtime imports of {:?}", unit.len() >> 10, links.runtime_imports, links.runtime_module);
        assert!(links.runtime_imports > 0 && links.missing.is_empty(), "{name} unresolved: {:?}", links.missing);
        assert!(links.runtime_module.is_some());
    }

    let capture = |name: &str, unit: &[u8]| {
        let backend = ProcessDynamicBackend::spawn({
            let mut c = Command::new(&helper().bin);
            c.arg("serve").env("OFFSCRIPT_CACHE_DIR", helper().dir.join("cache"));
            c
        })
        .unwrap();
        let setup = TenantSetup { backend: Some(Box::new(backend)), request_loop: true, ..Default::default() };
        let tenant = l0.capture_tenant(&kvm, name, unit, setup).unwrap_or_else(|e| panic!("tenant {name} L1: {e:#}"));
        eprintln!(
            "tenant {name} L1: {} pages, $init {:.0} ms with {} compiler host calls, console {:?}",
            tenant.l1_pages(),
            tenant.capture_micros as f64 / 1e3,
            tenant.capture_host_calls,
            tenant.init_console
        );
        tenant
    };
    let ta = capture("A", &a);
    let tb = capture("B", &b);
    assert!(ta.init_console.starts_with("tenant-a ready "), "{:?}", ta.init_console);
    assert_eq!(tb.init_console, "tenant-b ready b\n");

    // Pooled shells on the shared L0 memfd: no compiler attached from here on.
    let ctx = SharedKvmContext::new().unwrap();
    let mut vm = l0.spawn_shell(&ctx, &ta, [1, 2, 3, 4]).unwrap();
    assert!(vm.attach_nvme(NvmeEmulator::with_lba_size(NvmeDisk::memory(64 << 20), 4096)).is_none());
    let (mut swaps, mut resets, mut serves) = (Vec::new(), Vec::new(), Vec::new());
    let mut dirty_kib = Vec::new();
    for round in 1..=6u32 {
        let (tenant, ingress) = if round % 2 == 1 { (&ta, round) } else { (&tb, round - 1) };
        if round > 1 {
            let s = l0.hot_swap(&mut vm, tenant, [round as u64, 5, 6, 7]).unwrap();
            assert!(!s.same_tenant);
            swaps.push(s.swap_micros);
        }
        let before = vm.nvme().unwrap().stats();
        let rep = vm.serve_request_measuring_dirty(ingress.to_string().as_bytes()).unwrap();
        let after = vm.nvme().unwrap().stats();
        serves.push(rep.kvm_run_micros);
        dirty_kib.push(rep.dirty_slot3_pages as u64 * 4);
        if tenant.app.name == "A" {
            assert_eq!(rep.response, expected_a(ingress));
        } else {
            let sha = expected_a(ingress).rsplit(' ').next().unwrap().to_owned();
            assert_eq!(rep.response, format!("B {ingress} {ingress} {sha} 8192 true true {ingress} {ingress} shared"));
        }
        assert_eq!(after.errors - before.errors, 0);
        assert!(after.writes > before.writes || tenant.app.name == "B");
        assert_eq!(vm.host_call_count(), 0, "round {round}: HC_HOST_CALL while serving");

        // Same tenant again: delta reset back to its L1, then serve once more.
        let t = Instant::now();
        vm.reset_to_template(&tenant.app.l1_template, [round as u64, 8, 9, 10]).unwrap();
        resets.push(t.elapsed().as_micros() as u64);
        let rep = vm.serve_request(ingress.to_string().as_bytes()).unwrap();
        assert!(rep.response.starts_with(if tenant.app.name == "A" { "A " } else { "B " }), "{}", rep.response);
        // Steady-state reset after an identical turn.
        vm.drain_dirty_slot3_pages().unwrap();
        let t = Instant::now();
        vm.reset_to_template(&tenant.app.l1_template, [round as u64, 11, 12, 13]).unwrap();
        resets.push(t.elapsed().as_micros() as u64);
    }
    assert_eq!(vm.host_call_count(), 0);
    let emu = vm.detach_nvme().unwrap().unwrap();
    let s = emu.stats();
    let (swap_min, reset_min) = (*swaps.iter().min().unwrap(), *resets.iter().min().unwrap());
    let (swap_med, reset_med, serve_med) = (median(&mut swaps), median(&mut resets), median(&mut serves));
    eprintln!(
        "node L1 shells: hot-swap median {swap_med} us (min {swap_min}), reset_to_template median {reset_med} us (min {reset_min}), \
         serve median {serve_med} us, dirty/turn {dirty_kib:?} KiB, HC_HOST_CALL 0; NVMe: io={} reads={} writes={} flushes={} doorbells={}",
        s.io_commands, s.reads, s.writes, s.flushes, s.io_sq_doorbells
    );
    assert!(swap_med < 100, "hot-swap median {swap_med} us >= 100 us");
    assert!(reset_med < 100, "reset median {reset_med} us");

    // The same Slot 0 inputs and tenant unit as a bare-metal OFFSBM01 pack.
    let unit_a = precompile_for_unikernel(&a, l0.gc_heap_bytes).unwrap();
    let pack_assets = assets.l0(&assets.runtime_cwasm);
    let pack = l0.bare_metal_pack(&pack_assets, &unit_a).unwrap().to_bytes().unwrap();
    let view = parse_pack(&pack).unwrap();
    for kind in [PackBlob::UnitCwasm, PackBlob::RuntimeCwasm, PackBlob::RegexCwasm, PackBlob::IntlCwasm, PackBlob::IntlData, PackBlob::TzData] {
        assert!(view.blob(kind).is_some(), "{kind:?} missing from the pack");
    }
    assert_eq!(view.blob(PackBlob::UnitCwasm).unwrap(), &unit_a[..]);
    eprintln!("bare-metal pack: {} KiB", pack.len() >> 10);
}

// ---------------------------------------------------------------------------
// Test 2: 32 fragmented cold reads behind one SQ doorbell

/// A disk whose 4 KiB blocks starting with `COLD` take `delay` to fetch
/// once `cold` is set (the rest, and writes, are instant).
struct ColdBackend {
    data: Arc<Mutex<Vec<u8>>>,
    cold: Arc<AtomicBool>,
    delay: Duration,
    cold_fetches: Arc<AtomicU64>,
}

struct Timer {
    delay: Duration,
    fired: Arc<AtomicBool>,
    started: bool,
}

impl std::future::Future for Timer {
    type Output = ();
    fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        if self.fired.load(Ordering::Acquire) {
            return std::task::Poll::Ready(());
        }
        if !self.started {
            self.started = true;
            let (fired, waker, delay) = (self.fired.clone(), cx.waker().clone(), self.delay);
            std::thread::spawn(move || {
                std::thread::sleep(delay);
                fired.store(true, Ordering::Release);
                waker.wake();
            });
        }
        std::task::Poll::Pending
    }
}

impl NvmeBlockBackend for ColdBackend {
    type SnapshotToken = [u8; 8];
    fn size(&self) -> u64 {
        self.data.lock().unwrap().len() as u64
    }
    fn read_at(&self, off: u64, buf: &mut [u8]) -> std::io::Result<()> {
        let d = self.data.lock().unwrap();
        buf.copy_from_slice(&d[off as usize..off as usize + buf.len()]);
        Ok(())
    }
    fn poll_read_at(&self, off: u64, buf: &mut [u8]) -> StoragePoll<ReadCompletion> {
        let d = self.data.lock().unwrap();
        let range = off as usize..off as usize + buf.len();
        if !self.cold.load(Ordering::Relaxed) || !d[range.clone()].starts_with(b"COLD") {
            buf.copy_from_slice(&d[range]);
            return StoragePoll::Ready(Ok(ReadCompletion::FilledInPlace));
        }
        self.cold_fetches.fetch_add(1, Ordering::Relaxed);
        let bytes = d[range].to_vec();
        let delay = self.delay;
        StoragePoll::Pending(Box::pin(async move {
            Timer { delay, fired: Default::default(), started: false }.await;
            Ok(ReadCompletion::Bytes(bytes))
        }))
    }
    fn commit_batch(&mut self, runs: &[(u64, &[u8])]) -> std::io::Result<()> {
        let mut d = self.data.lock().unwrap();
        for (off, bytes) in runs {
            d[*off as usize..*off as usize + bytes.len()].copy_from_slice(bytes);
        }
        Ok(())
    }
    fn durable_token(&self) -> [u8; 8] {
        [0; 8]
    }
    fn rewind_to_token(&mut self, _token: &[u8]) -> std::io::Result<()> {
        Ok(())
    }
}

/// `write`: 32 rounds of one 4 KiB cluster to `/nvme/frag.bin` (`COLD`,
/// round, pattern) then one to `/nvme/fill.bin`, so the cold file's clusters
/// interleave with the warm one's. `read`: one 128 KiB `fd_read` of
/// `frag.bin`, then a check of every cluster. (File names must not start
/// with `COLD`: the directory cluster would then look cold too.)
const FRAGMENT_WAT: &str = r#"
(module
  (import "rt" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "rt" "fd_read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "rt" "fd_sync" (func $fd_sync (param i32) (result i32)))
  (import "rt" "fd_close" (func $fd_close (param i32) (result i32)))
  (import "rt" "fd_prestat_get" (func $fd_prestat_get (param i32 i32) (result i32)))
  (import "rt" "fd_prestat_dir_name" (func $fd_prestat_dir_name (param i32 i32 i32) (result i32)))
  (import "rt" "path_open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "rt" "proc_exit" (func $proc_exit (param i32)))
  (import "rt" "memory" (memory 4))
  (export "memory" (memory 0))

  (data (i32.const 1024) "frag.bin")
  (data (i32.const 1040) "fill.bin")
  (data (i32.const 1056) "written\n")
  (data (i32.const 1072) "cold-ok\n")

  (func $out (param $p i32) (param $n i32)
    (i32.store (i32.const 0) (local.get $p))
    (i32.store (i32.const 4) (local.get $n))
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8))))

  (func $check (param $err i32) (param $code i32)
    (if (i32.ne (local.get $err) (i32.const 0)) (then (call $proc_exit (local.get $code)))))

  (func $nvme (result i32)
    (local $fd i32)
    (local.set $fd (i32.const 3))
    (loop $l
      (if (i32.eqz (call $fd_prestat_get (local.get $fd) (i32.const 16)))
        (then
          (if (i32.eq (i32.load (i32.const 20)) (i32.const 5))
            (then
              (drop (call $fd_prestat_dir_name (local.get $fd) (i32.const 32) (i32.const 5)))
              (if (i32.eq (i32.load8_u (i32.const 33)) (i32.const 110))
                (then (return (local.get $fd))))))))
      (local.set $fd (i32.add (local.get $fd) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $fd) (i32.const 32))))
    (call $proc_exit (i32.const 90))
    (i32.const -1))

  (func $open (param $dir i32) (param $name i32) (param $oflags i32) (param $code i32) (result i32)
    (call $check (call $path_open (local.get $dir) (i32.const 0) (local.get $name) (i32.const 8) (local.get $oflags)
                       (i64.const -1) (i64.const -1) (i32.const 0) (i32.const 48)) (local.get $code))
    (i32.load (i32.const 48)))

  ;; 4 KiB at 65536: "COLD" | "WARM", round byte, then (i * 7 + round) & 255.
  (func $chunk (param $tag i32) (param $round i32)
    (local $i i32)
    (loop $f
      (i32.store8 (i32.add (i32.const 65536) (local.get $i))
        (i32.and (i32.add (i32.mul (local.get $i) (i32.const 7)) (local.get $round)) (i32.const 255)))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $f (i32.lt_u (local.get $i) (i32.const 4096))))
    (i32.store (i32.const 65536) (local.get $tag))
    (i32.store8 (i32.const 65540) (local.get $round))
    (i32.store (i32.const 64) (i32.const 65536))
    (i32.store (i32.const 68) (i32.const 4096)))

  (func (export "write")
    (local $dir i32) (local $cold i32) (local $warm i32) (local $r i32)
    (local.set $dir (call $nvme))
    (local.set $cold (call $open (local.get $dir) (i32.const 1024) (i32.const 9) (i32.const 10)))
    (local.set $warm (call $open (local.get $dir) (i32.const 1040) (i32.const 9) (i32.const 11)))
    (loop $rounds
      (call $chunk (i32.const 0x444c4f43) (local.get $r))
      (call $check (call $fd_write (local.get $cold) (i32.const 64) (i32.const 1) (i32.const 80)) (i32.const 12))
      (call $check (call $fd_sync (local.get $cold)) (i32.const 13))
      (call $chunk (i32.const 0x4d524157) (local.get $r))
      (call $check (call $fd_write (local.get $warm) (i32.const 64) (i32.const 1) (i32.const 80)) (i32.const 14))
      (call $check (call $fd_sync (local.get $warm)) (i32.const 15))
      (local.set $r (i32.add (local.get $r) (i32.const 1)))
      (br_if $rounds (i32.lt_u (local.get $r) (i32.const 32))))
    (drop (call $fd_close (local.get $cold)))
    (drop (call $fd_close (local.get $warm)))
    (call $out (i32.const 1056) (i32.const 8)))

  (func (export "read")
    (local $fd i32) (local $r i32) (local $i i32) (local $base i32)
    (local.set $fd (call $open (call $nvme) (i32.const 1024) (i32.const 0) (i32.const 20)))
    (i32.store (i32.const 64) (i32.const 65536))
    (i32.store (i32.const 68) (i32.const 131072))
    (call $check (call $fd_read (local.get $fd) (i32.const 64) (i32.const 1) (i32.const 80)) (i32.const 21))
    (if (i32.ne (i32.load (i32.const 80)) (i32.const 131072)) (then (call $proc_exit (i32.const 22))))
    (loop $rounds
      (local.set $base (i32.add (i32.const 65536) (i32.mul (local.get $r) (i32.const 4096))))
      (if (i32.ne (i32.load (local.get $base)) (i32.const 0x444c4f43)) (then (call $proc_exit (i32.const 23))))
      (if (i32.ne (i32.load8_u (i32.add (local.get $base) (i32.const 4))) (local.get $r)) (then (call $proc_exit (i32.const 24))))
      (local.set $i (i32.const 5))
      (loop $bytes
        (if (i32.ne (i32.load8_u (i32.add (local.get $base) (local.get $i)))
                    (i32.and (i32.add (i32.mul (local.get $i) (i32.const 7)) (local.get $r)) (i32.const 255)))
          (then (call $proc_exit (i32.const 25))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br_if $bytes (i32.lt_u (local.get $i) (i32.const 4096))))
      (local.set $r (i32.add (local.get $r) (i32.const 1)))
      (br_if $rounds (i32.lt_u (local.get $r) (i32.const 32))))
    (drop (call $fd_close (local.get $fd)))
    (call $out (i32.const 1072) (i32.const 8)))
)
"#;

/// `L0` "runtime" owning the memory and re-exporting the Ring-0 WASI calls.
const WASI_RT_WAT: &str = r#"
(module
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_sync" (func $fd_sync (param i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_close" (func $fd_close (param i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_get" (func $fd_prestat_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_dir_name" (func $fd_prestat_dir_name (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $proc_exit (param i32)))
  (memory (export "memory") 4)
  (func (export "func/fs_runtime_start"))
  (export "fd_write" (func $fd_write))
  (export "fd_read" (func $fd_read))
  (export "fd_sync" (func $fd_sync))
  (export "fd_close" (func $fd_close))
  (export "fd_prestat_get" (func $fd_prestat_get))
  (export "fd_prestat_dir_name" (func $fd_prestat_dir_name))
  (export "path_open" (func $path_open))
  (export "proc_exit" (func $proc_exit))
)
"#;

#[test]
fn kvm_fragmented_cold_read_folds_32_commands_into_one_round_trip() {
    let kvm = Kvm::new().unwrap();
    let rt = precompile_for_unikernel(WASI_RT_WAT.as_bytes(), 256 << 10).unwrap();
    let kernel = UnikernelImage::load_elf_with_capabilities(&kernel_elf(), Some(&rt), [None; 4], None, None, 0).unwrap();
    let l0 = WarmVm::capture_l0_base(&kvm, &kernel, 8 << 20, 256 << 10).unwrap();
    let l0 = MaterializedSnapshot::from_layers(&l0, &[]).unwrap();
    let unit = MaterializedSlot1::from_bytes(&precompile_for_unikernel(FRAGMENT_WAT.as_bytes(), 256 << 10).unwrap()).unwrap();
    let cpuid = kvm.get_supported_cpuid(kvm_bindings::KVM_MAX_CPUID_ENTRIES).unwrap();
    let mut vm = WarmVm::restore_pooled(&kvm, &cpuid, &kernel, &l0, &[], Some(Slot1Target::HotSwapWindow(&unit)), [1, 2, 3, 4], 1).unwrap();

    let delay = Duration::from_millis(25);
    let (cold, cold_fetches) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)));
    let backend = ColdBackend { data: Arc::new(Mutex::new(vec![0; 48 << 20])), cold: cold.clone(), delay, cold_fetches: cold_fetches.clone() };
    let emu = NvmeEmulator::with_lba_size(NvmeDisk::from_backend(backend).unwrap(), 4096).with_max_read_batch(32);
    assert!(vm.attach_nvme(emu).is_none());
    let req = |export| RunRequest {
        export_name: export,
        call_kind: CALL_UNIT_TO_UNIT,
        gc_heap_initial_bytes: 256 << 10,
        slot3_size_bytes: 8 << 20,
        ..Default::default()
    };
    let rep = vm.run_to_completion(&req("write")).expect("writer");
    assert_eq!(rep.status, STATUS_OK, "writer exit {} {:?}", rep.result_i32(), rep.console);
    assert_eq!(rep.console, "written\n");

    // A fresh guest (no block cache) reads the fragmented file cold.
    vm.hot_swap_fixed(&Slot1Target::HotSwapWindow(&unit), &l0, [5, 6, 7, 8]).unwrap();
    cold.store(true, Ordering::Relaxed);
    let before = vm.nvme().unwrap().stats();
    let rep = vm.run_to_completion(&req("read")).expect("reader");
    let after = vm.nvme().unwrap().stats();
    let d = |f: fn(&NvmeEmuStats) -> u64| f(&after) - f(&before);
    let run_ms = rep.kvm_run_micros as f64 / 1e3;
    eprintln!(
        "fragmented cold read: {:.1} ms for {} cold 4 KiB blocks at {} ms each (serial would be {} ms); \
         I/O SQ doorbells {} (read batches {}, folded cmds {}, max batch {}), reads {}, exits {}",
        run_ms,
        cold_fetches.load(Ordering::Relaxed),
        delay.as_millis(),
        cold_fetches.load(Ordering::Relaxed) * delay.as_millis() as u64,
        d(|s| s.io_sq_doorbells),
        d(|s| s.read_batches),
        d(|s| s.batched_read_cmds),
        after.max_read_batch,
        d(|s| s.reads),
        rep.exits
    );
    assert_eq!(rep.status, STATUS_OK, "reader exit {} {:?}", rep.result_i32(), rep.console);
    assert_eq!(rep.console, "cold-ok\n");
    assert_eq!(cold_fetches.load(Ordering::Relaxed), 32);
    assert_eq!(after.max_read_batch, 32, "the 32 cold clusters must be one folded batch");
    assert_eq!(d(|s| s.read_batches), 1);
    assert!(run_ms < 70.0, "fragmented cold read took {run_ms:.1} ms");
    assert_eq!(vm.host_call_count(), 0);
    assert_eq!(after.errors, 0);
}

// ---------------------------------------------------------------------------
// Test 3: 4 MiB node:fs read throughput

const THROUGHPUT_JS: &str = r#"import fs from "node:fs";

const N = 4 << 20;
const now = globalThis.performance ? () => performance.now() : () => Date.now();
const src = Buffer.alloc(N);
for (let i = 0; i < N; i += 4) src.writeUInt32LE((i * 2654435761) >>> 0, i);
const size = fs.statSync("/dev/nvme0n1").size;
const dev = fs.openSync("/dev/nvme0n1", "r+");
const res = [];
function bench(name, f) {
  let best = Infinity;
  for (let r = 0; r < 5; r++) {
    const t = now();
    f();
    best = Math.min(best, now() - t);
  }
  res.push(`${name}=${best.toFixed(3)}`);
}
const buf = Buffer.alloc(N);
if (size >= 32 << 20) {
  fs.writeFileSync("/nvme/big.bin", src);
  fs.writeSync(dev, src, 0, N, size - N);
  fs.fsyncSync(dev);
  const f = fs.openSync("/nvme/big.bin", "r");
  bench("nvmeReadSync", () => { if (fs.readSync(f, buf, 0, N, 0) !== N) throw new Error("short"); });
  if (!buf.equals(src)) throw new Error("nvme readSync data");
  let whole;
  bench("nvmeReadFileSync", () => { whole = fs.readFileSync("/nvme/big.bin"); });
  if (!whole.equals(src)) throw new Error("readFileSync data");
  fs.closeSync(f);
  buf.fill(0);
  bench("rawReadSync", () => { if (fs.readSync(dev, buf, 0, N, size - N) !== N) throw new Error("short raw"); });
  if (!buf.equals(src)) throw new Error("raw readSync data");
  // The JS-side copy `readSync` does after the host returns its bytes.
  bench("u8Set", () => { buf.set(src); });
  bench("u8SetFromHost", () => { buf.set(whole); });
  // The host's in-place `readSync` path (FS_OP_FD_READ with the destination
  // as `data`), driven through the runtime hook mod_fs.js uses.
  const enc = new TextEncoder();
  const nfd = __es.node_fs_call(10, enc.encode(JSON.stringify(["/nvme/big.bin", "r"])), null);
  buf.fill(0);
  bench("nvmeReadInto", () => { if (__es.node_fs_call(11, enc.encode(`${nfd} 0 ${N}`), buf) !== N) throw new Error("short into"); });
  if (!buf.equals(src)) throw new Error("readInto data");
  __es.node_fs_call(14, enc.encode(`${nfd} 0 0`), null);
} else {
  fs.writeSync(dev, src, 0, size, 0);
  fs.fsyncSync(dev);
  let whole;
  bench("rawReadFileSync", () => { whole = fs.readFileSync("/dev/nvme0n1"); });
  if (!whole.equals(src.subarray(0, size))) throw new Error("raw readFileSync data");
}
fs.closeSync(dev);
console.log(res.join(" "));
"#;

fn throughput_kernel() -> UnikernelImage {
    let regex = std::fs::read(repo_root().join("src/regex_engine.wasm")).unwrap();
    UnikernelImage::load_elf_with_capabilities(
        &kernel_elf(),
        None,
        [Some(&precompile_for_unikernel(&regex, 2 << 20).unwrap()), None, None, None],
        None,
        None,
        0,
    )
    .unwrap()
}

#[test]
fn kvm_node_fs_4mib_read_throughput() {
    let kvm = Kvm::new().unwrap();
    let kernel = throughput_kernel();
    let wasm = compile_graph("throughput", "whole", &[("t.mjs", THROUGHPUT_JS)]);
    let cwasm = precompile_for_unikernel(&wasm, 2 << 20).unwrap();
    for (label, size) in [("64 MiB disk", 64u64 << 20), ("4 MiB disk", 4 << 20)] {
        let emu = Mutex::new(NvmeEmulator::with_lba_size(NvmeDisk::memory(size), 4096));
        let req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: 2 << 20,
            slot3_size_bytes: 256 << 20,
            nvme: Some(&emu),
            ..Default::default()
        };
        let rep = run_cwasm_once(&kvm, &kernel, &cwasm, &req).expect("throughput app");
        assert_eq!(rep.status, STATUS_OK, "{label}: {} {}", rep.result_i32(), rep.console);
        let s = emu.into_inner().unwrap().stats();
        let mut line = String::new();
        for kv in rep.console.trim().split(' ') {
            let (k, v) = kv.split_once('=').unwrap();
            let ms: f64 = v.parse().unwrap();
            line.push_str(&format!(" {k}={ms:.2}ms ({:.0} MiB/s)", 4.0 / (ms / 1e3)));
        }
        eprintln!(
            "node:fs 4 MiB reads ({label}, best of 5):{line}; I/O SQ doorbells {} for {} reads, dirty {} KiB",
            s.io_sq_doorbells,
            s.reads,
            rep.dirty_slot3_pages * 4
        );
        assert_eq!(rep.exits as u64, s.pio_exits + s.mmio_exits + 1, "only NVMe exits");
        assert_eq!(s.errors, 0);
    }
}

