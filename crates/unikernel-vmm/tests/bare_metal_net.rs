//! Track BM-3 KVM integration tests: the Ring-0 `virtio-net` + `smoltcp` +
//! `rustls` stack (`FLAG_RING0_NET`) exchanging real Ethernet frames with the
//! unprivileged user-mode switch in `virtio_net_emu`.
//!
//! 1. Outbound `fetch()`: HTTP/1.1 to a loopback server and HTTPS (TLS 1.3,
//!    ECDSA P-256 leaf from a test root CA provisioned through the device)
//!    with a POST body; an untrusted issuer and a wrong-SAN certificate both
//!    reject with `TypeError`. 0 `HC_HOST_CALL` and 0 `HC_YIELD_ASYNC` exits.
//! 2. Inbound `serve()`: `FLAG_RING0_NET | FLAG_REQUEST_LOOP` accepts
//!    keep-alive HTTP/1.1 GET/POST requests arriving as TCP frames and
//!    dispatches them through the JS request bridge.

use kvm_ioctls::Kvm;
use offscript_unikernel_abi::*;
use offscript_unikernel_vmm::virtio_net_emu::VirtioNetEmulator;
use offscript_unikernel_vmm::{
    RunRequest, UnikernelImage, precompile_for_unikernel, run_cwasm_once,
};
use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

struct Fixture {
    kernel: UnikernelImage,
    cache_dir: PathBuf,
    hf_compiler: PathBuf,
}

fn repo_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().unwrap().parent().unwrap().to_path_buf()
}

/// Same helper as `tests/host_capabilities.rs`: a one-file compiler linked
/// against the built `liboffscript.rlib` that emits split JS units with
/// `JavascriptOptions { host_fetch: true }`.
fn build_host_fetch_compiler(root: &PathBuf, cache_dir: &PathBuf) -> PathBuf {
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let mut found = None;
    for profile in ["test262", "release", "debug"] {
        let deps = target_dir.join(profile).join("deps");
        let Ok(entries) = std::fs::read_dir(&deps) else {
            continue;
        };
        let newest = entries
            .flatten()
            .filter(|e| {
                let n = e.file_name();
                let n = n.to_string_lossy();
                n.starts_with("liboffscript-") && n.ends_with(".rlib")
            })
            .max_by_key(|e| {
                e.metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH)
            });
        if let Some(e) = newest {
            found = Some((deps, e.path()));
            break;
        }
    }
    let (deps_dir, rlib) = found.expect("locating built liboffscript-*.rlib");
    let helper_rs = cache_dir.join("hf_compile.rs");
    let helper_bin = cache_dir.join("hf_compile");
    std::fs::write(
        &helper_rs,
        r#"fn main() {
    let args: Vec<String> = std::env::args().collect();
    let src = std::fs::read_to_string(&args[1]).expect("reading js source");
    let opts = offscript::JavascriptOptions { host_fetch: true, ..Default::default() };
    let art = offscript::units::compile_script(&src, opts).expect("compiling host_fetch split unit");
    std::fs::write(&args[2], &art.wasm).expect("writing unit wasm");
}
"#,
    )
    .unwrap();
    let out = std::process::Command::new("rustc")
        .args(["--edition", "2024"])
        .arg(&helper_rs)
        .arg("-o")
        .arg(&helper_bin)
        .arg("-L")
        .arg(format!("dependency={}", deps_dir.display()))
        .arg("--extern")
        .arg(format!("offscript={}", rlib.display()))
        .output()
        .expect("invoking rustc");
    assert!(
        out.status.success(),
        "building hf_compile failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    helper_bin
}

fn fixture() -> &'static Fixture {
    static FIXTURE: OnceLock<Fixture> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let root = repo_root();
        let elf =
            std::fs::read(root.join("target/x86_64-unknown-none/test262/offscript-unikernel"))
                .expect("reading built offscript-unikernel ELF");
        let cache_dir =
            std::env::temp_dir().join(format!("offscript_bm3_net_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache_dir);
        std::fs::create_dir_all(&cache_dir).unwrap();
        let hf_compiler = build_host_fetch_compiler(&root, &cache_dir);

        // A seed compile caches the matching `script+host_fetch` runtime.
        let seed_src = cache_dir.join("seed.js");
        std::fs::write(&seed_src, "console.log('seed');\n").unwrap();
        let out = std::process::Command::new(&hf_compiler)
            .env("OFFSCRIPT_CACHE_DIR", &cache_dir)
            .arg(&seed_src)
            .arg(cache_dir.join("seed.wasm"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "seed compile failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let runtime_path = std::fs::read_dir(cache_dir.join("runtimes"))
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
            &elf,
            Some(&runtime_cwasm),
            [None, None, None, None],
            None,
            None,
            HOST_CAP_ALL,
        )
        .expect("packing Slot 0 kernel + runtime");
        Fixture {
            kernel,
            cache_dir,
            hf_compiler,
        }
    })
}

fn compile_unit(fix: &Fixture, name: &str, js: &str) -> Vec<u8> {
    let src = fix.cache_dir.join(format!("{name}.js"));
    let out_path = fix.cache_dir.join(format!("{name}.wasm"));
    std::fs::write(&src, js).unwrap();
    let out = std::process::Command::new(&fix.hf_compiler)
        .env("OFFSCRIPT_CACHE_DIR", &fix.cache_dir)
        .arg(&src)
        .arg(&out_path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "hf_compile ({name}) failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    precompile_for_unikernel(&std::fs::read(&out_path).unwrap(), 2 << 20).unwrap()
}

fn net_req(extra_flags: u32, emu: &VirtioNetEmulator) -> RunRequest<'_> {
    RunRequest {
        export_name: "wasi:cli/run@0.2.1#run",
        call_kind: CALL_OFFSCRIPT_RUN,
        gc_heap_initial_bytes: 2 << 20,
        slot3_size_bytes: 32 << 20,
        extra_flags: FLAG_RING0_NET | extra_flags,
        virtio_net: Some(emu),
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------
// Loopback peers
// ---------------------------------------------------------------------------

struct Pki {
    ca: CertificateDer<'static>,
    chain: Vec<CertificateDer<'static>>,
    key: Vec<u8>,
}

/// Fresh root CA (ECDSA P-256) and a P-256 leaf for `names`.
fn pki(ca_name: &str, names: &[&str]) -> Pki {
    let ca_key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params
        .distinguished_name
        .push(DnType::CommonName, ca_name);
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

/// Read one HTTP/1.1 request (head + `content-length` body).
fn read_request(s: &mut impl Read) -> Option<(String, Vec<(String, String)>, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
        let n = s.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let start = lines.next()?.to_owned();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let len = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = buf[head_end..].to_vec();
    while body.len() < len {
        let n = s.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    Some((start, headers, body))
}

/// Echo handler shared by the HTTP and HTTPS loopback servers.
fn respond(
    s: &mut impl Write,
    scheme: &str,
    start: &str,
    headers: &[(String, String)],
    body: &[u8],
) {
    let path = start.split(' ').nth(1).unwrap_or("/");
    let (ctype, payload): (&str, Vec<u8>) = if let Some(n) = path.strip_prefix("/blob/") {
        let n: usize = n.parse().unwrap_or(0);
        (
            "application/octet-stream",
            (0..n).map(|i| (i % 251) as u8).collect(),
        )
    } else {
        let get = |k: &str| {
            headers
                .iter()
                .find(|(h, _)| h == k)
                .map_or("", |(_, v)| v.as_str())
        };
        let json = format!(
            r#"{{"scheme":"{scheme}","request":"{start}","host":"{}","ua":"{}","x":"{}","body":{}}}"#,
            get("host"),
            get("user-agent"),
            get("x-test"),
            if body.is_empty() {
                "null".to_owned()
            } else {
                format!("{:?}", String::from_utf8_lossy(body))
            },
        );
        ("application/json", json.into_bytes())
    };
    let _ = write!(
        s,
        "HTTP/1.1 200 OK\r\ncontent-type: {ctype}\r\ncontent-length: {}\r\nx-served-by: loopback\r\nconnection: close\r\n\r\n",
        payload.len()
    );
    let _ = s.write_all(&payload);
    let _ = s.flush();
}

fn spawn_http_server() -> SocketAddr {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            std::thread::spawn(move || {
                let mut s = s;
                if let Some((start, h, b)) = read_request(&mut s) {
                    respond(&mut s, "http", &start, &h, &b);
                }
            });
        }
    });
    addr
}

fn spawn_tls_server(p: &Pki) -> SocketAddr {
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let cfg = Arc::new(
        rustls::ServerConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                p.chain.clone(),
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(p.key.clone())),
            )
            .unwrap(),
    );
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let cfg = cfg.clone();
            std::thread::spawn(move || {
                let Ok(conn) = rustls::ServerConnection::new(cfg) else {
                    return;
                };
                let mut tls = rustls::StreamOwned::new(conn, s);
                if let Some((start, h, b)) = read_request(&mut tls) {
                    respond(&mut tls, "https", &start, &h, &b);
                    tls.conn.send_close_notify();
                    let _ = tls.flush();
                }
            });
        }
    });
    addr
}

fn console_line<'a>(console: &'a str, prefix: &str) -> &'a str {
    console
        .lines()
        .find(|l| l.starts_with(prefix))
        .unwrap_or_else(|| panic!("no `{prefix}` line in console:\n{console}"))
}

// ---------------------------------------------------------------------------
// 1. Outbound fetch()
// ---------------------------------------------------------------------------

const FETCH_JS: &str = r#"
(async () => {
  const t0 = performance.now();
  const r1 = await fetch("http://api.test.local/items");
  const j1 = await r1.json();
  console.log("http", r1.status, r1.headers.get("content-type"), j1.request, j1.host, j1.ua);
  const t1 = performance.now();
  const r2 = await fetch("https://secure.test.local/secret", {
    method: "POST",
    headers: { "content-type": "application/json", "x-test": "bm3" },
    body: JSON.stringify({ q: "widgets", n: 3 }),
  });
  const j2 = await r2.json();
  console.log("https", r2.status, r2.url, j2.scheme, j2.request, j2.x, j2.body);
  const t2 = performance.now();
  for (const u of ["https://wrong.test.local/x", "https://untrusted.test.local/x", "http://nxdomain.test.local/"]) {
    try {
      const r = await fetch(u);
      console.log("unexpected", u, r.status);
    } catch (e) {
      console.log("rejected", u, e instanceof TypeError);
    }
  }
  // Latency: sequential requests (fresh TCP connection each, as the client
  // sends `connection: close`).
  const N = 20;
  let s = performance.now();
  for (let i = 0; i < N; i++) await (await fetch("http://api.test.local/ping")).text();
  const httpMs = (performance.now() - s) / N;
  s = performance.now();
  for (let i = 0; i < N; i++) await (await fetch("https://secure.test.local/ping")).text();
  const httpsMs = (performance.now() - s) / N;
  // Throughput: 4 MiB over HTTP and HTTPS.
  const MB = 4 << 20;
  s = performance.now();
  const b1 = await (await fetch("http://api.test.local/blob/" + MB)).arrayBuffer();
  const httpMBs = MB / 1048576 / ((performance.now() - s) / 1000);
  s = performance.now();
  const b2 = new Uint8Array(await (await fetch("https://secure.test.local/blob/" + MB)).arrayBuffer());
  const httpsMBs = MB / 1048576 / ((performance.now() - s) / 1000);
  let ok = b1.byteLength === MB && b2.byteLength === MB;
  for (let i = 0; i < MB; i += 4099) ok = ok && b2[i] === i % 251;
  console.log("blob", ok);
  console.log("perf", (t1 - t0).toFixed(2), (t2 - t1).toFixed(2), httpMs.toFixed(3), httpsMs.toFixed(3), httpMBs.toFixed(1), httpsMBs.toFixed(1));
})();
"#;

#[test]
fn kvm_ring0_net_fetch_http_and_https_over_virtio_frames() {
    let kvm = Kvm::new().expect("opening /dev/kvm");
    let fix = fixture();

    let trusted = pki("Offscript BM-3 Test Root", &["secure.test.local"]);
    let rogue = pki("Offscript BM-3 Rogue Root", &["untrusted.test.local"]);
    let http = spawn_http_server();
    let https = spawn_tls_server(&trusted);
    let https_rogue = spawn_tls_server(&rogue);

    let emu = VirtioNetEmulator::new();
    let api = Ipv4Addr::new(10, 0, 2, 100);
    let secure = Ipv4Addr::new(10, 0, 2, 101);
    let wrong = Ipv4Addr::new(10, 0, 2, 102);
    let untrusted = Ipv4Addr::new(10, 0, 2, 103);
    emu.add_host("api.test.local", api);
    emu.add_host("secure.test.local", secure);
    emu.add_host("wrong.test.local", wrong);
    emu.add_host("untrusted.test.local", untrusted);
    emu.forward(api, 80, http);
    emu.forward(secure, 443, https);
    // Valid chain, but the leaf's SAN is `secure.test.local`.
    emu.forward(wrong, 443, https);
    emu.forward(untrusted, 443, https_rogue);
    emu.add_trust_anchor(&trusted.ca);

    let unit = compile_unit(fix, "bm3_fetch", FETCH_JS);
    let t = Instant::now();
    let rep =
        run_cwasm_once(&kvm, &fix.kernel, &unit, &net_req(0, &emu)).expect("running fetch guest");
    let wall_ms = t.elapsed().as_secs_f64() * 1e3;
    let st = emu.stats();
    eprintln!(
        "BM-3 fetch: wall={wall_ms:.1} ms kvm_run={} us exits={} heap_hwm={} KiB\n  {st:?}\n{}",
        rep.kvm_run_micros,
        rep.exits,
        rep.guest_heap_hwm_bytes / 1024,
        rep.console
    );

    assert_eq!(rep.status, STATUS_OK, "console: {}", rep.console);
    assert_eq!(
        console_line(&rep.console, "http "),
        "http 200 application/json GET /items HTTP/1.1 api.test.local offscript-unikernel"
    );
    assert_eq!(
        console_line(&rep.console, "https "),
        r#"https 200 https://secure.test.local/secret https POST /secret HTTP/1.1 bm3 {"q":"widgets","n":3}"#
    );
    assert!(
        rep.console
            .contains("rejected https://wrong.test.local/x true"),
        "{}",
        rep.console
    );
    assert!(
        rep.console
            .contains("rejected https://untrusted.test.local/x true"),
        "{}",
        rep.console
    );
    assert!(
        rep.console
            .contains("rejected http://nxdomain.test.local/ true"),
        "{}",
        rep.console
    );
    assert!(rep.console.contains("blob true"), "{}", rep.console);
    assert!(!rep.console.contains("unexpected"), "{}", rep.console);
    // Networking never left Ring 0 through a hypercall.
    assert_eq!(st.host_calls, 0, "HC_HOST_CALL exits");
    assert_eq!(st.yields, 0, "HC_YIELD_ASYNC exits");
    assert!(st.tx_frames > 0 && st.rx_frames > 0 && st.dns_queries >= 5);
}

// ---------------------------------------------------------------------------
// 2. Inbound serve()
// ---------------------------------------------------------------------------

/// The real `vm serve` bridge (`VM_HTTP_PRELUDE` + handler + `VM_HTTP_EPILOGUE`).
fn wrap_http_handler(body: &str) -> String {
    let src = std::fs::read_to_string(repo_root().join("src/unikernel_vm.rs")).unwrap();
    let grab = |name: &str| {
        let start = src
            .find(&format!("const {name}: &str = r#\""))
            .unwrap_or_else(|| panic!("{name} not found"));
        let rest = &src[start..];
        let open = rest.find("r#\"").unwrap() + 3;
        let close = rest[open..].find("\"#;").unwrap();
        rest[open..open + close].to_owned()
    };
    format!(
        "{}\n{}\n{}",
        grab("VM_HTTP_PRELUDE"),
        body,
        grab("VM_HTTP_EPILOGUE").replacen("__OFFSCRIPT_VM_LAZY_REQUEST__", "false", 1)
    )
}

const SERVE_JS: &str = r#"
let hits = 0;
serve(async (req) => {
  hits++;
  const url = new URL(req.url);
  const body = req.method === "POST" ? await req.text() : null;
  return Response.json(
    { n: hits, method: req.method, path: url.pathname, q: url.searchParams.get("q"), body, agent: req.headers.get("x-agent") },
    { headers: { "x-ring0": "1" } },
  );
});
"#;

struct HttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

fn read_response(s: &mut TcpStream) -> HttpResponse {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
        let n = s.read(&mut chunk).expect("reading response head");
        assert!(n > 0, "connection closed before response head");
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8(buf[..head_end].to_vec()).unwrap();
    let mut lines = head.split("\r\n");
    let status: u16 = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let len: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .unwrap()
        .1
        .parse()
        .unwrap();
    let mut body = buf[head_end..].to_vec();
    while body.len() < len {
        let n = s.read(&mut chunk).expect("reading response body");
        assert!(n > 0, "connection closed mid-body");
        body.extend_from_slice(&chunk[..n]);
    }
    assert_eq!(body.len(), len, "no bytes beyond content-length");
    HttpResponse {
        status,
        headers,
        body: String::from_utf8(body).unwrap(),
    }
}

fn header<'a>(r: &'a HttpResponse, name: &str) -> Option<&'a str> {
    r.headers
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

#[test]
fn kvm_ring0_net_serve_keepalive_http_over_virtio_frames() {
    let kvm = Kvm::new().expect("opening /dev/kvm");
    let fix = fixture();
    let unit = compile_unit(fix, "bm3_serve", &wrap_http_handler(SERVE_JS));

    let emu = VirtioNetEmulator::new();
    let addr = emu.listen_inbound(8080).unwrap();
    let req = net_req(FLAG_REQUEST_LOOP, &emu);

    std::thread::scope(|scope| {
        let vm = scope.spawn(|| run_cwasm_once(&kvm, &fix.kernel, &unit, &req));

        let connect = || {
            let s = TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
            s.set_nodelay(true).unwrap();
            s
        };
        // Connection 1: keep-alive GET, POST, GET.
        let mut c1 = connect();
        let t_first = Instant::now();
        c1.write_all(b"GET /hello?q=ring0 HTTP/1.1\r\nhost: bm3.test\r\nx-agent: kvm-test\r\n\r\n")
            .unwrap();
        let r = read_response(&mut c1);
        let first_ms = t_first.elapsed().as_secs_f64() * 1e3;
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(header(&r, "content-type"), Some("application/json"));
        assert_eq!(header(&r, "x-ring0"), Some("1"));
        assert_eq!(header(&r, "connection"), Some("keep-alive"));
        assert_eq!(
            r.body,
            r#"{"n":1,"method":"GET","path":"/hello","q":"ring0","body":null,"agent":"kvm-test"}"#
        );

        let payload = r#"{"order":42,"items":["a","b"]}"#;
        write!(c1, "POST /orders HTTP/1.1\r\nhost: bm3.test\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{payload}", payload.len()).unwrap();
        let r = read_response(&mut c1);
        assert_eq!(r.status, 200);
        assert_eq!(
            r.body,
            format!(
                r#"{{"n":2,"method":"POST","path":"/orders","q":null,"body":{payload:?},"agent":null}}"#
            )
        );

        // Pipelined pair on the same connection.
        c1.write_all(
            b"GET /p1 HTTP/1.1\r\nhost: bm3.test\r\n\r\nGET /p2 HTTP/1.1\r\nhost: bm3.test\r\n\r\n",
        )
        .unwrap();
        let r1 = read_response(&mut c1);
        let r2 = read_response(&mut c1);
        assert!(r1.body.contains(r#""path":"/p1""#) && r2.body.contains(r#""path":"/p2""#));

        // Connection 2 (concurrently open): explicit `connection: close`.
        let mut c2 = connect();
        c2.write_all(b"GET /bye HTTP/1.1\r\nhost: bm3.test\r\nconnection: close\r\n\r\n")
            .unwrap();
        let r = read_response(&mut c2);
        assert_eq!(header(&r, "connection"), Some("close"));
        assert!(r.body.contains(r#""path":"/bye""#));
        let mut rest = Vec::new();
        assert_eq!(
            c2.read_to_end(&mut rest).unwrap(),
            0,
            "server closes after `connection: close`"
        );

        // Keep-alive request latency over connection 1.
        let n = 200;
        let mut lat = Vec::with_capacity(n);
        for i in 0..n {
            let t = Instant::now();
            write!(c1, "GET /lat/{i} HTTP/1.1\r\nhost: bm3.test\r\n\r\n").unwrap();
            let r = read_response(&mut c1);
            assert_eq!(r.status, 200);
            lat.push(t.elapsed().as_secs_f64() * 1e6);
        }
        lat.sort_by(f64::total_cmp);
        // Fresh-connection request latency (SYN through FIN).
        let t = Instant::now();
        let m = 50;
        for i in 0..m {
            let mut c = connect();
            write!(
                c,
                "GET /c/{i} HTTP/1.1\r\nhost: bm3.test\r\nconnection: close\r\n\r\n"
            )
            .unwrap();
            assert_eq!(read_response(&mut c).status, 200);
        }
        let conn_us = t.elapsed().as_secs_f64() * 1e6 / m as f64;

        // Malformed request: answered with 400 and closed.
        let mut bad = connect();
        bad.write_all(b"NOT-HTTP\r\n\r\n").unwrap();
        let mut raw = Vec::new();
        let _ = bad.read_to_end(&mut raw);
        assert!(
            String::from_utf8_lossy(&raw).starts_with("HTTP/1.1 400 "),
            "{}",
            String::from_utf8_lossy(&raw)
        );

        // Request followed by a half-close (FIN): still answered, then closed.
        let mut half = connect();
        half.write_all(b"GET /half HTTP/1.1\r\nhost: bm3.test\r\n\r\n").unwrap();
        half.shutdown(std::net::Shutdown::Write).unwrap();
        let r = read_response(&mut half);
        assert!(r.body.contains(r#""path":"/half""#), "{}", r.body);
        let mut rest = Vec::new();
        assert_eq!(half.read_to_end(&mut rest).unwrap(), 0);

        drop(c1);
        emu.request_shutdown();
        let rep = vm.join().unwrap().expect("serve guest");
        let st = emu.stats();
        eprintln!(
            "BM-3 serve: first request {first_ms:.2} ms; keep-alive p50={:.1} us p99={:.1} us; new connection {conn_us:.1} us/request\n  exits={} kvm_run={} us heap_hwm={} KiB\n  {st:?}\n{}",
            lat[n / 2],
            lat[n * 99 / 100],
            rep.exits,
            rep.kvm_run_micros,
            rep.guest_heap_hwm_bytes / 1024,
            rep.console
        );
        assert_eq!(rep.status, STATUS_OK, "console: {}", rep.console);
        assert_eq!(st.host_calls, 0, "HC_HOST_CALL exits");
        assert_eq!(st.yields, 0, "HC_YIELD_ASYNC exits");
        assert_eq!(st.tcp_inbound, 4 + m as u64);
    });
}
