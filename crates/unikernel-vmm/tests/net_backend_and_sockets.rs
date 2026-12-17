//! Track DW-4 KVM integration tests: Ring-0 `node:net` / `node:tls`
//! sockets, `fetch()` keep-alive + TLS resumption, the VMM egress policy and
//! pluggable `NetBackend`, and the modern virtio-net 1.0 transport.
//!
//! 1. A `--node-compat` app speaks the PostgreSQL v3 protocol through
//!    `node:net` + `tls.connect({ socket })` (`SSLRequest` STARTTLS), runs
//!    queries, then uses a direct `tls.connect` echo service twice (the
//!    second handshake resumes) and sees `ECONNREFUSED` for a closed port:
//!    0 `HC_HOST_CALL` / 0 `HC_YIELD_ASYNC` exits.
//! 2. 20 sequential HTTPS `fetch()`es: full handshake per request (server
//!    without resumption, `connection: close`), resumed handshake per
//!    request, and keep-alive (one connection).
//! 3. `EgressPolicy::public_internet_only()` + `allow_dns_name("db.internal")`
//!    behind a custom backend chain (test-defined counting backend inside a
//!    `PacketCaptureBackend`): metadata / loopback / private targets are
//!    refused (NXDOMAIN or RST -> `TypeError`), `db.internal:5432` works, and
//!    `reset_connections` closes every host socket.
//! 4. The same fetches and the `node:net` app over the legacy (PIO),
//!    modern (MMIO, `VIRTIO_F_VERSION_1`) and transitional transports, and
//!    QEMU's own `virtio-net-pci` in modern-only and legacy-only modes.

use kvm_ioctls::Kvm;
use offscript_unikernel_abi::*;
use offscript_unikernel_vmm::bare_image::BareMetalPack;
use offscript_unikernel_vmm::net_backend::{
    BackendStats, CaptureLog, Direction, EgressPolicy, NetBackend, PacketCaptureBackend,
    UserSwitchBackend,
};
use offscript_unikernel_vmm::virtio_net_emu::{EmulatorStats, Transport, VirtioNetEmulator};
use offscript_unikernel_vmm::{
    RunReport, RunRequest, UnikernelImage, precompile_for_unikernel, run_cwasm_once,
};
use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

fn repo_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().unwrap().parent().unwrap().to_path_buf()
}

fn kernel_elf() -> Vec<u8> {
    std::fs::read(repo_root().join("target/x86_64-unknown-none/test262/offscript-unikernel"))
        .expect("reading built offscript-unikernel ELF (build crates/unikernel first)")
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("offscript_dw4_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn newest_offscript_rlib() -> (PathBuf, PathBuf) {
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
    (deps, rlib)
}

fn build_helper(dir: &Path, name: &str, src: &str) -> PathBuf {
    let (deps, rlib) = newest_offscript_rlib();
    let rs = dir.join(format!("{name}.rs"));
    let bin = dir.join(name);
    std::fs::write(&rs, src).unwrap();
    let out = Command::new("rustc")
        .args(["--edition", "2024", "-O"])
        .arg(&rs)
        .arg("-o")
        .arg(&bin)
        .arg("-L")
        .arg(format!("dependency={}", deps.display()))
        .arg("--extern")
        .arg(format!("offscript={}", rlib.display()))
        .output()
        .expect("rustc");
    assert!(out.status.success(), "building {name}: {}", String::from_utf8_lossy(&out.stderr));
    bin
}

// ---------------------------------------------------------------------------
// Split `fetch()` units (`host_fetch`, shared runtime in Slot 0)
// ---------------------------------------------------------------------------

struct FetchFixture {
    kernel: UnikernelImage,
    runtime_cwasm: Vec<u8>,
    dir: PathBuf,
    compiler: PathBuf,
}

fn fetch_fixture() -> &'static FetchFixture {
    static FIX: OnceLock<FetchFixture> = OnceLock::new();
    FIX.get_or_init(|| {
        let dir = temp_dir("fetch");
        let compiler = build_helper(
            &dir,
            "hf_compile",
            r#"fn main() {
    let args: Vec<String> = std::env::args().collect();
    let src = std::fs::read_to_string(&args[1]).expect("reading js source");
    let opts = offscript::JavascriptOptions { host_fetch: true, ..Default::default() };
    let art = offscript::units::compile_script(&src, opts).expect("compiling host_fetch split unit");
    std::fs::write(&args[2], &art.wasm).expect("writing unit wasm");
}
"#,
        );
        let seed = dir.join("seed.js");
        std::fs::write(&seed, "console.log('seed');\n").unwrap();
        let out = Command::new(&compiler)
            .env("OFFSCRIPT_CACHE_DIR", &dir)
            .arg(&seed)
            .arg(dir.join("seed.wasm"))
            .output()
            .unwrap();
        assert!(out.status.success(), "seed compile: {}", String::from_utf8_lossy(&out.stderr));
        let runtime_path = std::fs::read_dir(dir.join("runtimes"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| {
                let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                n.starts_with("runtime-v24-script-")
                    && n.ends_with(".wasm")
                    && !n.ends_with("-tier0-entry.wasm")
            })
            .expect("cached runtime-v24-script-*.wasm");
        let runtime_cwasm =
            precompile_for_unikernel(&std::fs::read(runtime_path).unwrap(), 2 << 20).unwrap();
        let kernel = UnikernelImage::load_elf_with_capabilities(
            &kernel_elf(),
            Some(&runtime_cwasm),
            [None, None, None, None],
            None,
            None,
            HOST_CAP_ALL,
        )
        .expect("packing Slot 0 kernel + runtime");
        FetchFixture {
            kernel,
            runtime_cwasm,
            dir,
            compiler,
        }
    })
}

fn compile_fetch_unit(name: &str, js: &str) -> Vec<u8> {
    let fix = fetch_fixture();
    let src = fix.dir.join(format!("{name}.js"));
    let out_path = fix.dir.join(format!("{name}.wasm"));
    std::fs::write(&src, js).unwrap();
    let out = Command::new(&fix.compiler)
        .env("OFFSCRIPT_CACHE_DIR", &fix.dir)
        .arg(&src)
        .arg(&out_path)
        .output()
        .unwrap();
    assert!(out.status.success(), "compiling {name}: {}", String::from_utf8_lossy(&out.stderr));
    precompile_for_unikernel(&std::fs::read(&out_path).unwrap(), 2 << 20).unwrap()
}

// ---------------------------------------------------------------------------
// `--node-compat` whole-program apps
// ---------------------------------------------------------------------------

struct NodeFixture {
    kernel: UnikernelImage,
    compiler: PathBuf,
    dir: PathBuf,
}

fn node_fixture() -> &'static NodeFixture {
    static FIX: OnceLock<NodeFixture> = OnceLock::new();
    FIX.get_or_init(|| {
        let dir = temp_dir("node");
        let compiler = build_helper(
            &dir,
            "node_compile",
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
        );
        let regex = std::fs::read(repo_root().join("src/regex_engine.wasm")).unwrap();
        let kernel = UnikernelImage::load_elf_with_capabilities(
            &kernel_elf(),
            None,
            [Some(&offscript_unikernel_vmm::precompile_aux_for_unikernel(&regex, 2 << 20).unwrap()), None, None, None],
            None,
            None,
            0, // no host capabilities: sockets never leave Ring 0
        )
        .expect("packing Slot 0");
        NodeFixture { kernel, compiler, dir }
    })
}

fn compile_node_app(name: &str, src: &str) -> Vec<u8> {
    let fix = node_fixture();
    let entry = fix.dir.join(format!("{name}.mjs"));
    let unit = fix.dir.join(format!("{name}.wasm"));
    std::fs::write(&entry, src).unwrap();
    let out = Command::new(&fix.compiler)
        .env("OFFSCRIPT_CACHE_DIR", &fix.dir)
        .arg(&entry)
        .arg(&unit)
        .output()
        .expect("running node_compile");
    assert!(out.status.success(), "compiling {name}: {}", String::from_utf8_lossy(&out.stderr));
    precompile_for_unikernel(&std::fs::read(&unit).unwrap(), 2 << 20).expect("precompiling app")
}

fn net_req(emu: &VirtioNetEmulator) -> RunRequest<'_> {
    RunRequest {
        export_name: "wasi:cli/run@0.2.1#run",
        call_kind: CALL_OFFSCRIPT_RUN,
        gc_heap_initial_bytes: 2 << 20,
        slot3_size_bytes: 32 << 20,
        extra_flags: FLAG_RING0_NET,
        virtio_net: Some(emu),
        ..Default::default()
    }
}

/// Run `f`; if it has not returned after `secs`, print `dump()` and exit
/// the test process (a stalled guest would otherwise hang the test).
fn with_watchdog<R>(secs: u64, dump: impl Fn() -> String + Sync, f: impl FnOnce() -> R) -> R {
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let t = Instant::now();
            while !done.load(Ordering::Acquire) {
                if t.elapsed() > Duration::from_secs(secs) {
                    eprintln!("guest run stalled for {secs} s:\n{}", dump());
                    std::process::exit(101);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let r = f();
        done.store(true, Ordering::Release);
        r
    })
}

fn run(kernel: &UnikernelImage, unit: &[u8], emu: &VirtioNetEmulator) -> RunReport {
    let rep = run_cwasm_once(&Kvm::new().expect("/dev/kvm"), kernel, unit, &net_req(emu))
        .expect("running guest");
    assert_eq!(rep.status, STATUS_OK, "console: {}", rep.console);
    rep
}

fn console_line<'a>(console: &'a str, prefix: &str) -> &'a str {
    console
        .lines()
        .find(|l| l.starts_with(prefix))
        .unwrap_or_else(|| panic!("no `{prefix}` line in console:\n{console}"))
}

fn assert_ring0_only(st: &EmulatorStats) {
    assert_eq!(st.host_calls, 0, "HC_HOST_CALL exits");
    assert_eq!(st.yields, 0, "HC_YIELD_ASYNC exits");
}

// ---------------------------------------------------------------------------
// Loopback peers
// ---------------------------------------------------------------------------

struct Pki {
    ca: CertificateDer<'static>,
    chain: Vec<CertificateDer<'static>>,
    key: Vec<u8>,
}

fn pki(ca_name: &str, names: &[&str]) -> Pki {
    let ca_key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params.distinguished_name.push(DnType::CommonName, ca_name);
    let ca = ca_params.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca_params, ca_key);
    let leaf_key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    let leaf = CertificateParams::new(names.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        .unwrap()
        .signed_by(&leaf_key, &issuer)
        .unwrap();
    Pki {
        ca: ca.der().clone(),
        chain: vec![leaf.der().clone()],
        key: leaf_key.serialize_der(),
    }
}

/// TLS 1.3 server config; `resumption = false` disables session storage
/// and tickets (every handshake is a full one).
fn server_config(p: &Pki, resumption: bool) -> Arc<rustls::ServerConfig> {
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let mut cfg = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            p.chain.clone(),
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(p.key.clone())),
        )
        .unwrap();
    if !resumption {
        cfg.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
        cfg.send_tls13_tickets = 0;
    }
    Arc::new(cfg)
}

#[derive(Default)]
struct PeerStats {
    connections: AtomicU64,
    requests: AtomicU64,
    resumed: AtomicU64,
    full: AtomicU64,
    closed: AtomicU64,
}

impl PeerStats {
    fn get(c: &AtomicU64) -> u64 {
        c.load(Ordering::Relaxed)
    }
    fn count_handshake(&self, conn: &rustls::ServerConnection) {
        if conn.handshake_kind() == Some(rustls::HandshakeKind::Resumed) {
            self.resumed.fetch_add(1, Ordering::Relaxed);
        } else {
            self.full.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn read_request(s: &mut (impl Read + ?Sized)) -> Option<(String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    // Byte-wise so a keep-alive connection's next request stays unread.
    while !buf.ends_with(b"\r\n\r\n") {
        if s.read(&mut byte).ok()? == 0 {
            return None;
        }
        buf.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&buf).into_owned();
    let len = head
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; len];
    s.read_exact(&mut body).ok()?;
    Some((head.lines().next().unwrap_or("").to_owned(), body))
}

const BIG_LEN: usize = 384 << 10;

/// Answer HTTP/1.1 requests on `s` (`pong <path> #<n>`) until the peer
/// closes or, with `keep_alive = false`, after the first response.
fn serve_http(s: &mut dyn ReadWrite, st: &PeerStats, keep_alive: bool) {
    while let Some((start, _body)) = read_request(s) {
        let n = st.requests.fetch_add(1, Ordering::Relaxed) + 1;
        let path = start.split(' ').nth(1).unwrap_or("/");
        // `/big`: 384 KiB (many RX descriptors / TLS records).
        let body = if path == "/big" {
            (0..BIG_LEN).map(|i| (i % 251) as u8).collect()
        } else {
            format!("pong {path} #{n}").into_bytes()
        };
        let close = if keep_alive { "" } else { "connection: close\r\n" };
        let _ = write!(
            s,
            "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: {}\r\n{close}\r\n",
            body.len()
        );
        let _ = s.write_all(&body);
        let _ = s.flush();
        if !keep_alive {
            break;
        }
    }
}

/// HTTP/1.1 (or HTTPS with `tls`) server on loopback; with
/// `keep_alive = false` every response says `connection: close`.
fn spawn_http(tls: Option<Arc<rustls::ServerConfig>>, keep_alive: bool) -> (SocketAddr, Arc<PeerStats>) {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = l.local_addr().unwrap();
    let stats = Arc::new(PeerStats::default());
    let st = stats.clone();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let (tls, st) = (tls.clone(), st.clone());
            st.connections.fetch_add(1, Ordering::Relaxed);
            std::thread::spawn(move || {
                let _ = s.set_nodelay(true);
                match tls {
                    Some(cfg) => {
                        let Ok(conn) = rustls::ServerConnection::new(cfg) else { return };
                        let mut t = rustls::StreamOwned::new(conn, s);
                        serve_http(&mut t, &st, keep_alive);
                        st.count_handshake(&t.conn);
                        t.conn.send_close_notify();
                        let _ = t.flush();
                    }
                    None => serve_http(&mut s, &st, keep_alive),
                }
                st.closed.fetch_add(1, Ordering::Relaxed);
            });
        }
    });
    (addr, stats)
}

trait ReadWrite: Read + Write {}
impl<T: Read + Write> ReadWrite for T {}

// ---------------------------------------------------------------------------
// 1. PostgreSQL v3 + STARTTLS over `node:net` / `node:tls`
// ---------------------------------------------------------------------------

fn pg_message(out: &mut Vec<u8>, ty: u8, body: &[u8]) {
    out.push(ty);
    out.extend_from_slice(&(4 + body.len() as u32).to_be_bytes());
    out.extend_from_slice(body);
}

fn read_exactly(s: &mut impl Read, n: usize) -> Option<Vec<u8>> {
    let mut b = vec![0u8; n];
    s.read_exact(&mut b).ok()?;
    Some(b)
}

/// Minimal PostgreSQL v3 server: `SSLRequest` -> `S` -> TLS, startup,
/// `AuthenticationOk`, then simple queries answered with one text column
/// (`upper(<query>)`), until `Terminate`.
fn spawn_pg(cfg: Arc<rustls::ServerConfig>) -> (SocketAddr, Arc<PeerStats>, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = l.local_addr().unwrap();
    let stats = Arc::new(PeerStats::default());
    let log = Arc::new(Mutex::new(Vec::new()));
    let (st, lg) = (stats.clone(), log.clone());
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let (cfg, st, lg) = (cfg.clone(), st.clone(), lg.clone());
            st.connections.fetch_add(1, Ordering::Relaxed);
            std::thread::spawn(move || {
                let Some(req) = read_exactly(&mut s, 8) else { return };
                if req != [0, 0, 0, 8, 0x04, 0xd2, 0x16, 0x2f] {
                    lg.lock().unwrap().push(format!("bad sslrequest {req:?}"));
                    return;
                }
                lg.lock().unwrap().push("sslrequest".into());
                s.write_all(b"S").unwrap();
                let conn = rustls::ServerConnection::new(cfg).unwrap();
                let mut t = rustls::StreamOwned::new(conn, s);
                let Some(len) = read_exactly(&mut t, 4) else { return };
                st.count_handshake(&t.conn);
                let len = u32::from_be_bytes(len.try_into().unwrap()) as usize;
                let Some(startup) = read_exactly(&mut t, len - 4) else { return };
                let version = u32::from_be_bytes(startup[..4].try_into().unwrap());
                let params: Vec<String> = startup[4..]
                    .split(|&b| b == 0)
                    .filter(|p| !p.is_empty())
                    .map(|p| String::from_utf8_lossy(p).into_owned())
                    .collect();
                lg.lock().unwrap().push(format!("startup {version} {}", params.join(",")));
                let mut out = Vec::new();
                pg_message(&mut out, b'R', &0u32.to_be_bytes());
                pg_message(&mut out, b'S', b"server_version\x0016.4\x00");
                pg_message(&mut out, b'K', &[0, 0, 0, 7, 0, 0, 0, 9]);
                pg_message(&mut out, b'Z', b"I");
                t.write_all(&out).unwrap();
                loop {
                    let Some(head) = read_exactly(&mut t, 5) else { break };
                    let len = u32::from_be_bytes(head[1..5].try_into().unwrap()) as usize;
                    let Some(body) = read_exactly(&mut t, len - 4) else { break };
                    match head[0] {
                        b'Q' => {
                            let sql = String::from_utf8_lossy(&body[..body.len() - 1]).into_owned();
                            st.requests.fetch_add(1, Ordering::Relaxed);
                            lg.lock().unwrap().push(format!("query {sql}"));
                            let value = sql.to_uppercase();
                            let mut out = Vec::new();
                            let mut desc = vec![0, 1];
                            desc.extend_from_slice(b"answer\0");
                            desc.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 25, 0xff, 0xff]);
                            desc.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0, 0]);
                            pg_message(&mut out, b'T', &desc);
                            let mut row = vec![0, 1];
                            row.extend_from_slice(&(value.len() as u32).to_be_bytes());
                            row.extend_from_slice(value.as_bytes());
                            pg_message(&mut out, b'D', &row);
                            pg_message(&mut out, b'C', b"SELECT 1\0");
                            pg_message(&mut out, b'Z', b"I");
                            t.write_all(&out).unwrap();
                        }
                        b'X' => {
                            lg.lock().unwrap().push("terminate".into());
                            break;
                        }
                        other => lg.lock().unwrap().push(format!("unexpected {other}")),
                    }
                }
                t.conn.send_close_notify();
                let _ = t.flush();
                st.closed.fetch_add(1, Ordering::Relaxed);
            });
        }
    });
    (addr, stats, log)
}

/// Direct-TLS line echo (`TLS:<LINE>`), closing after `BYE`.
fn spawn_tls_echo(cfg: Arc<rustls::ServerConfig>) -> (SocketAddr, Arc<PeerStats>) {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = l.local_addr().unwrap();
    let stats = Arc::new(PeerStats::default());
    let st = stats.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let (cfg, st) = (cfg.clone(), st.clone());
            st.connections.fetch_add(1, Ordering::Relaxed);
            std::thread::spawn(move || {
                let conn = rustls::ServerConnection::new(cfg).unwrap();
                let mut t = rustls::StreamOwned::new(conn, s);
                let mut line = Vec::new();
                let mut b = [0u8; 1];
                let mut counted = false;
                while t.read(&mut b).unwrap_or(0) == 1 {
                    if !counted {
                        st.count_handshake(&t.conn);
                        counted = true;
                    }
                    if b[0] != b'\n' {
                        line.push(b[0]);
                        continue;
                    }
                    let text = String::from_utf8_lossy(&line).into_owned();
                    line.clear();
                    if text == "BYE" {
                        break;
                    }
                    let _ = write!(t, "TLS:{}\n", text.to_uppercase());
                    let _ = t.flush();
                }
                t.conn.send_close_notify();
                let _ = t.flush();
                st.closed.fetch_add(1, Ordering::Relaxed);
            });
        }
    });
    (addr, stats)
}

const PG_APP: &str = r#"
import net from "node:net";
import tls from "node:tls";
import { Buffer } from "node:buffer";

// Progress markers, printed on failure.
const steps = [];
const step = (s) => steps.push(s);

function message(type, body) {
  const head = Buffer.alloc(5);
  head[0] = type.charCodeAt(0);
  head.writeInt32BE(4 + body.length, 1);
  return Buffer.concat([head, body]);
}

function startup() {
  const params = Buffer.from("user\0app\0database\0orders\0\0", "latin1");
  const head = Buffer.alloc(8);
  head.writeInt32BE(8 + params.length, 0);
  head.writeInt32BE(196608, 4);
  return Buffer.concat([head, params]);
}

function pg(host, port, queries) {
  return new Promise((resolve, reject) => {
    const raw = net.connect({ host, port });
    raw.on("error", reject);
    raw.once("connect", () => {
      step("connect");
      console.log("connected", raw.remoteAddress, raw.remotePort, typeof raw.localPort);
      const ssl = Buffer.alloc(8);
      ssl.writeInt32BE(8, 0);
      ssl.writeInt32BE(80877103, 4);
      raw.write(ssl);
    });
    raw.once("data", (d) => {
      step("ssl-reply " + d.length);
      if (d[0] !== 0x53) return reject(new Error("server refused SSL"));
      const sock = tls.connect({ socket: raw, servername: host }, () => {
        step("secure");
        console.log("starttls", sock.encrypted === true, sock.authorized === true);
        sock.write(startup());
      });
      sock.on("error", reject);
      let buf = Buffer.alloc(0);
      const rows = [];
      let next = 0;
      sock.on("data", (chunk) => {
        step("pg-data " + chunk.length);
        buf = Buffer.concat([buf, chunk]);
        while (buf.length >= 5) {
          const len = buf.readInt32BE(1);
          if (buf.length < 1 + len) break;
          const type = String.fromCharCode(buf[0]);
          const body = buf.subarray(5, 1 + len);
          buf = buf.subarray(1 + len);
          if (type === "D") rows.push(body.subarray(6, 6 + body.readInt32BE(2)).toString());
          if (type === "E") reject(new Error("pg error"));
          if (type === "Z") {
            if (next < queries.length) sock.write(message("Q", Buffer.from(queries[next++] + "\0")));
            else sock.end(message("X", Buffer.alloc(0)));
          }
        }
      });
      sock.on("close", () => { step("pg-close"); resolve(rows); });
    });
  });
}

function echo(host, port, line) {
  return new Promise((resolve, reject) => {
    const s = tls.connect({ host, port, servername: host }, () => s.write(line + "\nBYE\n"));
    let got = "";
    s.on("data", (d) => { got += d.toString(); });
    s.on("error", reject);
    s.on("close", () => { step("echo-close"); resolve(got.trim()); });
  });
}

function refused(port) {
  return new Promise((resolve) => {
    const s = net.connect({ host: "10.0.2.2", port });
    s.on("connect", () => resolve("unexpected connect"));
    s.on("error", (e) => resolve(e.code));
  });
}


async function main() {
  const t0 = performance.now();
  const rows = await pg("db.internal", 5432, ["select 1", "select 'ring0'"]);
  const t1 = performance.now();
  console.log("rows", JSON.stringify(rows));
  console.log("echo1", await echo("db.internal", 6380, "ping"));
  const t2 = performance.now();
  console.log("echo2", await echo("db.internal", 6380, "again"));
  const t3 = performance.now();
  console.log("refused", await refused(__REFUSED_PORT__));
  console.log("perf", (t1 - t0).toFixed(2), (t2 - t1).toFixed(2), (t3 - t2).toFixed(2));
}
main().catch((e) => {
  console.log("fail", e && e.code, e && e.message, JSON.stringify(steps));
});
"#;

struct PgPeers {
    pg: SocketAddr,
    pg_stats: Arc<PeerStats>,
    pg_log: Arc<Mutex<Vec<String>>>,
    echo: SocketAddr,
    echo_stats: Arc<PeerStats>,
    ca: CertificateDer<'static>,
    refused_port: u16,
}

fn pg_peers() -> PgPeers {
    let p = pki("Offscript DW-4 Test Root", &["db.internal"]);
    let (pg, pg_stats, pg_log) = spawn_pg(server_config(&p, true));
    let (echo, echo_stats) = spawn_tls_echo(server_config(&p, true));
    let refused_port = {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        l.local_addr().unwrap().port()
    };
    PgPeers {
        pg,
        pg_stats,
        pg_log,
        echo,
        echo_stats,
        ca: p.ca,
        refused_port,
    }
}

fn run_pg_app(transport: Transport) -> (RunReport, EmulatorStats, PgPeers) {
    let peers = pg_peers();
    let app = compile_node_app(
        "pg",
        &PG_APP.replace("__REFUSED_PORT__", &peers.refused_port.to_string()),
    );
    let emu = VirtioNetEmulator::with_policy(transport, EgressPolicy::allow_all_for_tests());
    let db = Ipv4Addr::new(10, 0, 2, 50);
    emu.add_host("db.internal", db);
    emu.forward(db, 5432, peers.pg);
    emu.forward(db, 6380, peers.echo);
    emu.add_trust_anchor(&peers.ca);
    let t = Instant::now();
    let rep = with_watchdog(
        60,
        || {
            format!(
                "pg log {:?}\necho connections {}\n{:?}",
                peers.pg_log.lock().unwrap(),
                PeerStats::get(&peers.echo_stats.connections),
                emu.stats()
            )
        },
        || run(&node_fixture().kernel, &app, &emu),
    );
    let st = emu.stats();
    eprintln!(
        "DW-4 node:net {transport:?}: wall={:.1} ms kvm_run={} us exits={} heap_hwm={} KiB dirty={} KiB\n  {st:?}\n{}",
        t.elapsed().as_secs_f64() * 1e3,
        rep.kvm_run_micros,
        rep.exits,
        rep.guest_heap_hwm_bytes / 1024,
        rep.dirty_slot3_pages * 4,
        rep.console
    );
    (rep, st, peers)
}

fn assert_pg_app(rep: &RunReport, st: &EmulatorStats, peers: &PgPeers) {
    let c = &rep.console;
    assert!(!c.contains("fail"), "{c}");
    assert_eq!(console_line(c, "connected "), "connected 10.0.2.50 5432 number");
    assert_eq!(console_line(c, "starttls "), "starttls true true");
    assert_eq!(console_line(c, "rows "), r#"rows ["SELECT 1","SELECT 'RING0'"]"#);
    assert_eq!(console_line(c, "echo1 "), "echo1 TLS:PING");
    assert_eq!(console_line(c, "echo2 "), "echo2 TLS:AGAIN");
    assert_eq!(console_line(c, "refused "), "refused ECONNREFUSED");
    let log = peers.pg_log.lock().unwrap().clone();
    assert_eq!(
        log,
        [
            "sslrequest",
            "startup 196608 user,app,database,orders",
            "query select 1",
            "query select 'ring0'",
            "terminate"
        ]
    );
    assert_eq!(PeerStats::get(&peers.pg_stats.full), 1);
    // The second direct TLS connection resumed the first one's session.
    assert_eq!(PeerStats::get(&peers.echo_stats.connections), 2);
    assert_eq!(PeerStats::get(&peers.echo_stats.resumed), 1, "echo resumption");
    assert_ring0_only(st);
}

#[test]
fn kvm_node_net_postgres_starttls_and_direct_tls_in_ring0() {
    let (rep, st, peers) = run_pg_app(Transport::Legacy);
    assert_pg_app(&rep, &st, &peers);
    assert!(!st.version_1 && st.mmio_exits == 0);
}

// ---------------------------------------------------------------------------
// 2. Sequential HTTPS fetch(): full handshake vs resumed vs keep-alive
// ---------------------------------------------------------------------------

const BENCH_JS: &str = r#"
(async () => {
  const N = 20;
  async function bench(url) {
    const t = performance.now();
    let last = "";
    for (let i = 0; i < N; i++) last = await (await fetch(url)).text();
    return [(performance.now() - t) / N, last];
  }
  // Warm DNS / ARP / TLS session caches once per origin.
  for (const o of ["https://cold.test.local", "https://resume.test.local", "https://keep.test.local", "http://plain.test.local", "http://close.test.local"])
    await (await fetch(o + "/warm")).text();
  const cold = await bench("https://cold.test.local/x");
  const resumed = await bench("https://resume.test.local/x");
  const keep = await bench("https://keep.test.local/x");
  const plainClose = await bench("http://close.test.local/x");
  const plainKeep = await bench("http://plain.test.local/x");
  console.log("last", cold[1], "|", resumed[1], "|", keep[1]);
  console.log("bench", cold[0].toFixed(3), resumed[0].toFixed(3), keep[0].toFixed(3), plainClose[0].toFixed(3), plainKeep[0].toFixed(3));
})();
"#;

#[test]
fn kvm_fetch_keep_alive_and_tls_resumption_over_20_sequential_requests() {
    let fix = fetch_fixture();
    let p = pki("Offscript DW-4 Fetch Root", &["cold.test.local", "resume.test.local", "keep.test.local"]);
    let (cold, cold_st) = spawn_http(Some(server_config(&p, false)), false);
    let (resume, resume_st) = spawn_http(Some(server_config(&p, true)), false);
    let (keep, keep_st) = spawn_http(Some(server_config(&p, true)), true);
    let (plain, plain_st) = spawn_http(None, true);
    let (close, close_st) = spawn_http(None, false);
    let emu = VirtioNetEmulator::new();
    for (i, (name, port, target)) in [
        ("cold.test.local", 443, cold),
        ("resume.test.local", 443, resume),
        ("keep.test.local", 443, keep),
        ("plain.test.local", 80, plain),
        ("close.test.local", 80, close),
    ]
    .into_iter()
    .enumerate()
    {
        let ip = Ipv4Addr::new(10, 0, 2, 100 + i as u8);
        emu.add_host(name, ip);
        emu.forward(ip, port, target);
    }
    emu.add_trust_anchor(&p.ca);
    let unit = compile_fetch_unit("bench", BENCH_JS);
    let rep = run(&fix.kernel, &unit, &emu);
    let st = emu.stats();
    eprintln!(
        "DW-4 fetch bench (ms/request: full-handshake, resumed, keep-alive, http close, http keep-alive):\n  {}\n  kvm_run={} us exits={} heap_hwm={} KiB\n  {st:?}",
        console_line(&rep.console, "bench "),
        rep.kvm_run_micros,
        rep.exits,
        rep.guest_heap_hwm_bytes / 1024
    );
    assert_eq!(
        console_line(&rep.console, "last "),
        "last pong /x #21 | pong /x #21 | pong /x #21"
    );
    let g = PeerStats::get;
    // Full handshakes: one per request.
    assert_eq!((g(&cold_st.connections), g(&cold_st.full), g(&cold_st.resumed)), (21, 21, 0));
    // Resumed: every connection after the first.
    assert_eq!((g(&resume_st.connections), g(&resume_st.full), g(&resume_st.resumed)), (21, 1, 20));
    // Keep-alive: one connection (still pooled), 21 requests.
    assert_eq!(g(&keep_st.connections), 1);
    assert_eq!(g(&keep_st.requests), 21);
    assert_eq!(g(&plain_st.connections), 1);
    assert_eq!(g(&close_st.connections), 21);
    let ms: Vec<f64> = console_line(&rep.console, "bench ")
        .split(' ')
        .skip(1)
        .map(|v| v.parse().unwrap())
        .collect();
    assert!(ms[2] < ms[0], "keep-alive faster than full handshakes: {ms:?}");
    assert!(ms[1] < ms[0], "resumption faster than full handshakes: {ms:?}");
    assert_ring0_only(&st);
}

// ---------------------------------------------------------------------------
// 3. Egress policy, custom backend, reset_connections
// ---------------------------------------------------------------------------

/// A backend defined outside the crate: counts frames, delegates the rest.
struct CountingBackend {
    inner: UserSwitchBackend,
    frames: Arc<AtomicU64>,
}

impl NetBackend for CountingBackend {
    fn poll_tx_frame(&mut self, frame: &[u8]) {
        self.frames.fetch_add(1, Ordering::Relaxed);
        self.inner.poll_tx_frame(frame);
    }
    fn poll_rx_frame(&mut self) -> Option<Vec<u8>> {
        let f = self.inner.poll_rx_frame()?;
        self.frames.fetch_add(1, Ordering::Relaxed);
        Some(f)
    }
    fn poll_idle(&mut self, timeout: Duration) -> bool {
        self.inner.poll_idle(timeout)
    }
    fn reset_connections(&mut self) -> usize {
        self.inner.reset_connections()
    }
    fn stats(&self) -> BackendStats {
        self.inner.stats()
    }
    fn user_switch(&mut self) -> Option<&mut UserSwitchBackend> {
        Some(&mut self.inner)
    }
}

const EGRESS_JS: &str = r#"
(async () => {
  const blocked = [
    "http://169.254.169.254/latest/meta-data/",
    "http://metadata.google.internal/computeMetadata/v1/",
    "http://localhost:__PORT__/",
    "http://10.0.2.2:__PORT__/",
    "http://10.20.30.40/",
    "http://192.168.1.1/",
  ];
  for (const u of blocked) {
    try {
      const r = await fetch(u);
      console.log("allowed", u, r.status);
    } catch (e) {
      console.log("denied", e instanceof TypeError, u);
    }
  }
  for (let i = 0; i < 3; i++) {
    const r = await fetch("http://db.internal:5432/rows");
    console.log("db", r.status, await r.text());
  }
})();
"#;

fn ethertype(f: &[u8]) -> u16 {
    u16::from_be_bytes([f[12], f[13]])
}

/// `(src, dst, sport, dport, flags)` of a TCP/IPv4 frame.
fn tcp_of(f: &[u8]) -> Option<(Ipv4Addr, Ipv4Addr, u16, u16, u8)> {
    if f.len() < 54 || ethertype(f) != 0x0800 || f[23] != 6 {
        return None;
    }
    let ihl = usize::from(f[14] & 0xf) * 4;
    let t = &f[14 + ihl..];
    Some((
        Ipv4Addr::new(f[26], f[27], f[28], f[29]),
        Ipv4Addr::new(f[30], f[31], f[32], f[33]),
        u16::from_be_bytes([t[0], t[1]]),
        u16::from_be_bytes([t[2], t[3]]),
        t[13],
    ))
}

#[test]
fn kvm_egress_policy_blocks_ssrf_allows_named_service_and_resets_host_sockets() {
    let fix = fetch_fixture();
    let (db, db_st) = spawn_http(None, true);
    let (gw_target, gw_st) = spawn_http(None, true);
    let frames = Arc::new(AtomicU64::new(0));
    let policy = EgressPolicy::public_internet_only().allow_dns_name("db.internal");
    let (backend, capture): (_, CaptureLog) = PacketCaptureBackend::new(
        CountingBackend {
            inner: UserSwitchBackend::new(policy),
            frames: frames.clone(),
        },
        4096,
    );
    let emu = VirtioNetEmulator::with_backend(Transport::Legacy, Box::new(backend));
    let db_ip = Ipv4Addr::new(10, 0, 2, 50);
    emu.add_host("db.internal", db_ip);
    emu.add_host("metadata.google.internal", Ipv4Addr::new(169, 254, 169, 254));
    emu.forward(db_ip, 5432, db);
    let js = EGRESS_JS.replace("__PORT__", &gw_target.port().to_string());
    let unit = compile_fetch_unit("egress", &js);
    let rep = run(&fix.kernel, &unit, &emu);
    let st = emu.stats();
    eprintln!("DW-4 egress: exits={} {st:?}\n{}", rep.exits, rep.console);

    let denied: Vec<&str> = rep.console.lines().filter(|l| l.starts_with("denied ")).collect();
    assert_eq!(denied.len(), 6, "{}", rep.console);
    assert!(denied.iter().all(|l| l.starts_with("denied true ")), "{denied:?}");
    assert!(!rep.console.contains("allowed"), "{}", rep.console);
    let db_lines: Vec<&str> = rep.console.lines().filter(|l| l.starts_with("db ")).collect();
    assert_eq!(db_lines, ["db 200 pong /rows #1", "db 200 pong /rows #2", "db 200 pong /rows #3"]);
    assert_eq!(st.dns_denied, 1, "metadata.google.internal -> NXDOMAIN");
    // 169.254.169.254, 10.0.2.2 (host loopback), 10.20.30.40, 192.168.1.1
    // (+ `localhost` unless the guest resolves it to its own loopback).
    assert!(st.tcp_denied >= 4, "{st:?}");
    assert_eq!(PeerStats::get(&gw_st.connections), 0, "loopback never reached");
    assert_eq!(PeerStats::get(&db_st.connections), 1, "keep-alive");
    assert_ring0_only(&st);

    // The capture saw the refused SYN and the RST answering it.
    let log = capture.lock().unwrap();
    let md = Ipv4Addr::new(169, 254, 169, 254);
    assert!(log.iter().any(|(d, f)| *d == Direction::Tx && ethertype(f) == 0x0806));
    assert!(log.iter().any(|(d, f)| *d == Direction::Tx
        && tcp_of(f).is_some_and(|(_, dst, _, port, fl)| dst == md && port == 80 && fl & 0x02 != 0)));
    assert!(log.iter().any(|(d, f)| *d == Direction::Rx
        && tcp_of(f).is_some_and(|(src, _, _, _, fl)| src == md && fl & 0x04 != 0)));
    assert_eq!(frames.load(Ordering::Relaxed), log.len() as u64);
    drop(log);

    // The pooled keep-alive connection still holds a host socket after the
    // guest exited; reset_connections closes every one of them.
    assert_eq!(st.host_sockets, 1);
    assert_eq!(emu.reset_connections(), 1);
    let st = emu.stats();
    assert_eq!((st.host_sockets, st.sockets_reset), (0, 1));
    let t = Instant::now();
    while PeerStats::get(&db_st.closed) == 0 && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(PeerStats::get(&db_st.closed), 1, "server saw the close");
    assert_eq!(emu.quiesce_for_snapshot(), 0);
}

// ---------------------------------------------------------------------------
// 4. Transports: legacy PIO, modern MMIO, transitional; QEMU's device
// ---------------------------------------------------------------------------

const TRANSPORT_JS: &str = r#"
(async () => {
  const a = await (await fetch("http://plain.test.local/a")).text();
  const b = await (await fetch("http://plain.test.local/b")).text();
  const c = await (await fetch("https://keep.test.local/c")).text();
  const big = new Uint8Array(await (await fetch("https://keep.test.local/big")).arrayBuffer());
  let ok = true;
  for (let i = 0; i < big.length; i++) if (big[i] !== i % 251) { ok = false; break; }
  console.log("transport", a, "|", b, "|", c, "|", big.length, ok);
})();
"#;

#[test]
fn kvm_modern_legacy_and_transitional_virtio_net_transports() {
    let fix = fetch_fixture();
    let unit = compile_fetch_unit("transport", TRANSPORT_JS);
    for transport in [Transport::Legacy, Transport::Modern, Transport::Transitional] {
        let p = pki("Offscript DW-4 Transport Root", &["keep.test.local"]);
        let (plain, _) = spawn_http(None, true);
        let (keep, _) = spawn_http(Some(server_config(&p, true)), true);
        let emu = VirtioNetEmulator::with_policy(transport, EgressPolicy::allow_all_for_tests());
        let (pi, ki) = (Ipv4Addr::new(10, 0, 2, 100), Ipv4Addr::new(10, 0, 2, 101));
        emu.add_host("plain.test.local", pi);
        emu.add_host("keep.test.local", ki);
        emu.forward(pi, 80, plain);
        emu.forward(ki, 443, keep);
        emu.add_trust_anchor(&p.ca);
        let rep = run(&fix.kernel, &unit, &emu);
        let st = emu.stats();
        eprintln!("DW-4 transport {transport:?}: exits={} kvm_run={} us\n  {st:?}", rep.exits, rep.kvm_run_micros);
        assert_eq!(
            console_line(&rep.console, "transport "),
            format!("transport pong /a #1 | pong /b #2 | pong /c #1 | {BIG_LEN} true")
        );
        let modern = transport != Transport::Legacy;
        assert_eq!(st.version_1, modern, "{transport:?}");
        assert_eq!(st.mmio_exits > 0, modern, "{transport:?}");
        assert_ring0_only(&st);
    }
    // node:net + STARTTLS over the modern transport.
    let (rep, st, peers) = run_pg_app(Transport::Modern);
    assert_pg_app(&rep, &st, &peers);
    assert!(st.version_1 && st.mmio_exits > 0);
}

fn qemu() -> Option<PathBuf> {
    let found = std::env::var_os("OFFSCRIPT_QEMU")
        .map(PathBuf::from)
        .or_else(|| {
            let path = std::env::var_os("PATH").unwrap_or_default();
            std::env::split_paths(&path)
                .chain([PathBuf::from("/run/current-system/sw/bin")])
                .map(|d| d.join("qemu-system-x86_64"))
                .find(|p| p.is_file())
        });
    if found.is_none() {
        eprintln!("SKIP: qemu-system-x86_64 not found (set OFFSCRIPT_QEMU)");
    }
    found
}

fn kvm_usable() -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/kvm")
        .is_ok()
}

/// QEMU's own `virtio-net-pci` (user networking: `10.0.2.2` = host
/// loopback) in modern-only and legacy-only modes, booted bare metal (PVH).
#[test]
fn qemu_virtio_net_pci_modern_only_and_legacy_only_fetch() {
    let Some(qemu) = qemu() else { return };
    let fix = fetch_fixture();
    let (plain, plain_st) = spawn_http(None, true);
    let js = r#"
(async () => {
  const a = await (await fetch("http://10.0.2.2:__PORT__/one")).text();
  const b = await (await fetch("http://10.0.2.2:__PORT__/two")).text();
  console.log("qemu", a, "|", b);
})();
"#
    .replace("__PORT__", &plain.port().to_string());
    let unit = compile_fetch_unit("qemu", &js);
    let pack = BareMetalPack::new(unit.as_slice())
        .with_runtime_cwasm(fix.runtime_cwasm.as_slice())
        .with_flags(FLAG_RING0_NET)
        .to_bytes()
        .expect("OFFSBM01 pack");
    let dir = temp_dir("qemu");
    let kernel_path = dir.join("offscript-unikernel");
    let pack_path = dir.join("net.bm");
    std::fs::write(&kernel_path, kernel_elf()).unwrap();
    std::fs::write(&pack_path, &pack).unwrap();
    let accel: &[&str] = if kvm_usable() {
        &["-accel", "kvm", "-cpu", "host"]
    } else {
        &["-accel", "tcg", "-cpu", "max"]
    };
    for (mode, device) in [
        ("modern-only", "virtio-net-pci,netdev=n0,disable-legacy=on,disable-modern=off"),
        ("legacy-only", "virtio-net-pci,netdev=n0,disable-legacy=off,disable-modern=on"),
    ] {
        let t0 = Instant::now();
        let mut child = Command::new(&qemu)
            .args(["-machine", "q35", "-m", "1536M", "-smp", "1", "-nodefaults"])
            .args(["-display", "none", "-no-reboot", "-serial", "stdio", "-monitor", "none"])
            .args(["-device", "isa-debug-exit,iobase=0xf4,iosize=0x04"])
            .args(accel)
            .args(["-netdev", "user,id=n0", "-device", device])
            .arg("-kernel")
            .arg(&kernel_path)
            .arg("-initrd")
            .arg(&pack_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawning qemu");
        let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let reader = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = out.read_to_string(&mut s);
            s
        });
        let err_reader = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = err.read_to_string(&mut s);
            s
        });
        let timeout = Duration::from_secs(if kvm_usable() { 60 } else { 600 });
        let status = loop {
            if let Some(s) = child.try_wait().unwrap() {
                break s.code();
            }
            if t0.elapsed() > timeout {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let err = err_reader.join().unwrap();
        let serial = reader.join().unwrap().replace('\r', "");
        eprintln!("DW-4 QEMU {mode}: {} ms, status {status:?}\n{serial}", t0.elapsed().as_millis());
        let line = serial
            .lines()
            .find(|l| l.starts_with("qemu "))
            .unwrap_or_else(|| panic!("{mode}: no output\nserial: {serial}\nstderr: {err}"));
        let base = PeerStats::get(&plain_st.requests);
        assert_eq!(
            line,
            format!("qemu pong /one #{} | pong /two #{}", base - 1, base),
            "{mode}"
        );
        assert_eq!(status, Some(1), "{mode}: isa-debug-exit(0); stderr: {err}");
    }
    // Keep-alive: one connection per boot.
    assert_eq!(PeerStats::get(&plain_st.connections), 2);
}
