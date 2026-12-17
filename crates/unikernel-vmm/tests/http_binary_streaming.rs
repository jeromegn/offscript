//! Track DW-2: binary and streaming HTTP bodies plus multi-tick async
//! `serve(async req => ...)` turns over the `offscript vm` request loop.
//!
//! 1. Lossless 128 KiB binary round trip (`B` ingress -> `req.bytes()` ->
//!    XOR -> `new Response(Uint8Array)` -> `HC_HTTP_STREAM_CHUNK`).
//! 2. Multi-tick async handler awaiting an outbound `fetch()` to a loopback
//!    mock upstream (no more "async response did not settle synchronously").
//! 3. Live `ReadableStream` / SSE: `Head` + chunk #1 reach the host before
//!    chunk #2 is produced; multi-MiB bodies stream in bounded stages.
//! 4. The `0-VMEXIT` SPSC fast path still serves `Response.json` with 0 exits,
//!    and a streaming turn on the ring hands off to the classic protocol.
//!
//! Handlers are wrapped with the exact `VM_HTTP_PRELUDE` / `VM_HTTP_EPILOGUE`
//! from `src/unikernel_vm.rs` and compiled against the `script+host_fetch`
//! runtime (helper linked against the built `liboffscript.rlib`, as in
//! `tests/host_capabilities.rs`). Needs `/dev/kvm`, the guest ELF and a built
//! `offscript` rlib (`agent-cargo.sh build --bin offscript`).

use offscript_unikernel_vmm::ring_backend;
use offscript_unikernel_abi::*;
use offscript_unikernel_vmm::host_capabilities::{FetchResponseSpec, OutboundFetchRequest};
use offscript_unikernel_vmm::snapshot::spsc::SpscConfig;
use offscript_unikernel_vmm::snapshot::{
    HttpStreamEvent, MaterializedSnapshot, SnapshotLayer, WarmVm, sha256_bytes,
};
use offscript_unikernel_vmm::{RunRequest, UnikernelImage, precompile_for_unikernel};
use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

const SLOT3_BYTES: usize = 64 << 20;
const GC_HEAP_BYTES: u64 = 2 << 20;

struct Fixture {
    kernel: UnikernelImage,
    cache_dir: PathBuf,
    compiler: PathBuf,
    l0_sha256: [u8; 32],
    l0_template: MaterializedSnapshot,
}

fn repo_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().unwrap().parent().unwrap().to_path_buf()
}

/// `VM_HTTP_PRELUDE` / `VM_HTTP_EPILOGUE` as shipped in `src/unikernel_vm.rs`.
fn http_bridge_source() -> (String, String) {
    let src = std::fs::read_to_string(repo_root().join("src/unikernel_vm.rs")).unwrap();
    let literal = |name: &str| {
        let decl = format!("const {name}: &str = r#\"");
        let start = src.find(&decl).unwrap_or_else(|| panic!("{name} not found")) + decl.len();
        let end = src[start..].find("\"#;").unwrap() + start;
        src[start..end].to_owned()
    };
    (literal("VM_HTTP_PRELUDE"), literal("VM_HTTP_EPILOGUE"))
}

/// Build a helper linked against the built `liboffscript.rlib` that compiles a
/// split unit with `JavascriptOptions { host_fetch: true }`.
/// `OFFSCRIPT_DW2_COMPILER` names a prebuilt helper instead, for hosts without
/// `rustc` (the `offscript_ring` QEMU harness).
fn build_compiler(root: &PathBuf, cache_dir: &PathBuf) -> PathBuf {
    if let Some(prebuilt) = std::env::var_os("OFFSCRIPT_DW2_COMPILER") {
        return PathBuf::from(prebuilt);
    }
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let mut found = None;
    for profile in ["test262", "release", "debug"] {
        let deps = target_dir.join(profile).join("deps");
        let Ok(entries) = std::fs::read_dir(&deps) else {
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
        if let Some((_, rlib)) = best {
            found = Some((deps, rlib));
            break;
        }
    }
    let (deps_dir, rlib) = found.expect("locating a built liboffscript-*.rlib");
    let helper_rs = cache_dir.join("dw2_compile.rs");
    let helper_bin = cache_dir.join("dw2_compile");
    std::fs::write(
        &helper_rs,
        r#"fn main() {
    let args: Vec<String> = std::env::args().collect();
    let src = std::fs::read_to_string(&args[1]).expect("reading js source");
    let opts = offscript::JavascriptOptions { host_fetch: true, ..Default::default() };
    let art = offscript::units::compile_script(&src, opts).expect("compiling split unit");
    std::fs::write(&args[2], &art.wasm).expect("writing unit wasm");
}
"#,
    )
    .unwrap();
    let out = std::process::Command::new("rustc")
        .args(["--edition", "2024", "-O"])
        .arg(&helper_rs)
        .arg("-o")
        .arg(&helper_bin)
        .arg("-L")
        .arg(format!("dependency={}", deps_dir.display()))
        .arg("--extern")
        .arg(format!("offscript={}", rlib.display()))
        .output()
        .expect("invoking rustc for the split-unit compiler");
    assert!(
        out.status.success(),
        "building dw2_compile failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    helper_bin
}

fn compile_wasm(fix_dir: &PathBuf, compiler: &PathBuf, name: &str, js: &str) -> Vec<u8> {
    let src = fix_dir.join(format!("{name}.js"));
    let out = fix_dir.join(format!("{name}.wasm"));
    std::fs::write(&src, js).unwrap();
    let res = std::process::Command::new(compiler)
        .env("OFFSCRIPT_CACHE_DIR", fix_dir)
        .arg(&src)
        .arg(&out)
        .output()
        .expect("running dw2_compile");
    assert!(
        res.status.success(),
        "compiling {name} failed:\n{}",
        String::from_utf8_lossy(&res.stderr)
    );
    std::fs::read(&out).unwrap()
}

fn fixture() -> &'static Fixture {
    static FIXTURE: OnceLock<Fixture> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let kvm = ring_backend::open_kvm().expect("opening /dev/kvm");
        let root = repo_root();
        let elf = std::fs::read(root.join("target/x86_64-unknown-none/test262/offscript-unikernel"))
            .expect("reading built offscript-unikernel ELF");
        let cache_dir = std::env::temp_dir().join(format!("offscript_dw2_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache_dir);
        std::fs::create_dir_all(&cache_dir).unwrap();
        let compiler = build_compiler(&root, &cache_dir);
        // A seed compile caches the matching `script+host_fetch` runtime.wasm.
        compile_wasm(&cache_dir, &compiler, "seed", "console.log('seed');\n");
        let runtime_wasm_path = std::fs::read_dir(cache_dir.join("runtimes"))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .find(|p| {
                let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                n.starts_with("runtime-v") && n.contains("-script-") && n.ends_with(".wasm")
                    && !n.ends_with("-tier0-entry.wasm")
            })
            .expect("finding the cached script+host_fetch runtime");
        let runtime_cwasm =
            precompile_for_unikernel(&std::fs::read(runtime_wasm_path).unwrap(), GC_HEAP_BYTES).unwrap();
        let regex_cwasm = offscript_unikernel_vmm::precompile_aux_for_unikernel(
            &std::fs::read(root.join("src/regex_engine.wasm")).unwrap(),
            GC_HEAP_BYTES,
        )
        .unwrap();
        let kernel = UnikernelImage::load_elf_with_capabilities(
            &elf,
            Some(&runtime_cwasm),
            [Some(&regex_cwasm), None, None, None],
            None,
            None,
            HOST_CAP_ALL,
        )
        .expect("packing Slot 0");
        let l0 = WarmVm::capture_l0_base(&kvm, &kernel, SLOT3_BYTES, GC_HEAP_BYTES).expect("capturing L0");
        let l0_bytes = l0.to_bytes(true).unwrap();
        let l0_sha256 = sha256_bytes(&l0_bytes);
        let l0 = SnapshotLayer::from_bytes(&l0_bytes).unwrap();
        let l0_template = MaterializedSnapshot::from_layers(&l0, &[]).unwrap();
        Fixture {
            kernel,
            cache_dir,
            compiler,
            l0_sha256,
            l0_template,
        }
    })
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

/// Compile `handler_js` (a `serve(...)` module) and boot it to its request loop.
fn http_vm(name: &str, handler_js: &str) -> WarmVm {
    let fix = fixture();
    let (prelude, epilogue) = http_bridge_source();
    let js = format!(
        "{prelude}\n{handler_js}\n{}",
        epilogue.replacen("__OFFSCRIPT_VM_LAZY_REQUEST__", "false", 1)
    );
    let wasm = compile_wasm(&fix.cache_dir, &fix.compiler, name, &js);
    let unit = precompile_for_unikernel(&wasm, GC_HEAP_BYTES).unwrap();
    let kvm = ring_backend::open_kvm().unwrap();
    let mut vm = WarmVm::restore_from_layers(&kvm, &fix.kernel, &fix.l0_template, &[], Some(&unit), [7, 8, 9, 10], 1)
        .expect("restoring handler VM from L0");
    let (_l1, console) = vm
        .run_to_l1_checkpoint(&run_request(), fix.l0_sha256, true)
        .expect("running $init to HC_READY_FOR_REQUEST");
    assert!(!console.contains("Error"), "$init console: {console}");
    vm
}

fn binary_ingress(method: &str, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut head = format!("{method}\t{url}\n");
    for (k, v) in headers {
        head.push_str(&format!("{k}\t{v}\n"));
    }
    head.push('\n');
    let mut out = vec![HTTP_INGRESS_PREFIX_BINARY];
    out.extend_from_slice(&(head.len() as u32).to_le_bytes());
    out.extend_from_slice(head.as_bytes());
    out.extend_from_slice(body);
    out
}

fn text_ingress(method: &str, url: &str) -> Vec<u8> {
    format!("E{method}\t{url}\n\n").into_bytes()
}

#[derive(Debug, Default)]
struct Collected {
    status: u16,
    headers: String,
    body: Vec<u8>,
    buffered: Option<String>,
    events: Vec<String>,
    eof: bool,
    error: bool,
}

fn collect(c: &RefCell<Collected>, ev: HttpStreamEvent<'_>) {
    let mut c = c.borrow_mut();
    match ev {
        HttpStreamEvent::Buffered(b) => {
            c.events.push(format!("buffered:{}", b.len()));
            c.buffered = Some(String::from_utf8_lossy(b).into_owned());
        }
        HttpStreamEvent::Head { status, headers } => {
            c.events.push(format!("head:{status}"));
            c.status = status;
            c.headers = String::from_utf8_lossy(headers).into_owned();
        }
        HttpStreamEvent::Body(b) => {
            c.events.push(format!("body:{}", b.len()));
            c.body.extend_from_slice(b);
        }
        HttpStreamEvent::Eof => {
            c.events.push("eof".into());
            c.eof = true;
        }
        HttpStreamEvent::Error => {
            c.events.push("error".into());
            c.error = true;
        }
    }
}

/// xorshift64* bytes covering 0x00..=0xFF (and invalid UTF-8 everywhere).
fn pseudo_random(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|i| {
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            if i < 256 { i as u8 } else { (x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 56) as u8 }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Loopback mock upstream (HTTP/1.1, `Connection: close`)
// ---------------------------------------------------------------------------

struct Upstream {
    port: u16,
}

fn upstream() -> &'static Upstream {
    static UP: OnceLock<Upstream> = OnceLock::new();
    UP.get_or_init(|| {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || serve_upstream(stream));
            }
        });
        Upstream { port }
    })
}

fn serve_upstream(mut stream: TcpStream) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut tmp) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
        }
    }
    let head = String::from_utf8_lossy(&buf).into_owned();
    let path = head.split_whitespace().nth(1).unwrap_or("/").to_owned();
    let body = if let Some(n) = path.strip_prefix("/item/") {
        format!("{{\"id\":{n},\"name\":\"item-{n}\",\"price\":{}}}", n.parse::<u32>().unwrap_or(0) * 10)
    } else {
        "{\"ok\":true}".to_owned()
    };
    let resp = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
}

/// Host `fetch()` implementation for the guest: a blocking HTTP/1.1 client
/// for `http://127.0.0.1:<port>/...` URLs.
fn loopback_fetch(req: &OutboundFetchRequest) -> Option<FetchResponseSpec> {
    let rest = req.url.strip_prefix("http://")?;
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let mut stream = TcpStream::connect(authority).ok()?;
    let request = format!(
        "{} {} HTTP/1.1\r\nhost: {authority}\r\nconnection: close\r\n\r\n",
        req.method,
        if path.is_empty() { "/" } else { path }
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).ok()?;
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.split("\r\n");
    let status: u16 = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    let headers = lines
        .filter_map(|l| l.split_once(": "))
        .map(|(k, v)| (k.to_ascii_lowercase(), v.to_owned()))
        .collect();
    Some(FetchResponseSpec {
        status,
        status_text: "OK".into(),
        url: Some(req.url.clone()),
        redirected: false,
        headers,
        body: Some(raw[split + 4..].to_vec()),
    })
}

// ---------------------------------------------------------------------------
// Test 1: all-256-byte binary round trip, 128 KiB, both directions
// ---------------------------------------------------------------------------

#[test]
fn binary_128k_round_trip_is_byte_exact() {
    let mut vm = http_vm(
        "binary_xor",
        r#"
serve(async (req) => {
  const b = await req.bytes();
  if (new URL(req.url).pathname === "/echo") return new Response(b, { headers: { "content-type": "application/octet-stream" } });
  const key = Number(new URL(req.url).searchParams.get("k"));
  const out = new Uint8Array(b.length);
  for (let i = 0; i < b.length; i++) out[i] = b[i] ^ ((key + i) & 255);
  return new Response(out, { headers: { "content-type": "application/octet-stream", "x-len": String(b.length) } });
});
"#,
    );
    let payload = pseudo_random(128 * 1024, 0x9e37_79b9_7f4a_7c15);
    assert!(std::str::from_utf8(&payload).is_err());
    let expected: Vec<u8> = payload
        .iter()
        .enumerate()
        .map(|(i, &b)| b ^ ((0x5a + i) & 255) as u8)
        .collect();
    let ingress = binary_ingress(
        "POST",
        "http://localhost/xor?k=90",
        &[("content-type", "application/octet-stream")],
        &payload,
    );
    // Echo isolates the bridge cost (ingress ArrayBuffer + egress chunks)
    // from the per-byte JS loop below; measured first, on a fresh VM.
    for len in [16usize, 4 << 10, 128 << 10, 1000 << 10] {
        let payload = pseudo_random(len, len as u64);
        let ingress = binary_ingress("POST", "http://localhost/echo", &[], &payload);
        let (mut best, mut exits) = (u64::MAX, 0);
        for _ in 0..20 {
            let c = RefCell::new(Collected::default());
            let rep = vm.serve_request_streaming(&ingress, None, &mut |ev| collect(&c, ev)).unwrap();
            assert!(c.into_inner().body == payload, "echo {len} B mismatch");
            best = best.min(rep.kvm_run_micros);
            exits = rep.exits;
        }
        eprintln!(
            "binary echo {len} B: best kvm_run={best} us exits={exits} ({:.0} MiB/s each way)",
            len as f64 / 1048576.0 / (best.max(1) as f64 / 1e6)
        );
    }

    for round in 0..3 {
        let c = RefCell::new(Collected::default());
        let t0 = Instant::now();
        let rep = vm
            .serve_request_streaming(&ingress, None, &mut |ev| collect(&c, ev))
            .expect("serving binary request");
        let wall = t0.elapsed();
        let c = c.into_inner();
        assert_eq!(c.status, 200, "events={:?} buffered={:?}", c.events, c.buffered);
        assert!(c.headers.contains("x-len\t131072\n"), "headers: {}", c.headers);
        assert!(c.eof && !c.error);
        assert_eq!(c.body.len(), expected.len());
        assert!(c.body == expected, "binary body mismatch");
        eprintln!(
            "binary 128 KiB round trip #{round}: wall={wall:?} kvm_run={} us exits={} stream_chunks={} events={:?}",
            rep.kvm_run_micros, rep.exits, rep.stream_chunks, c.events
        );
    }

    // Small binary responses fold into one `B`-framed console egress (1 exit).
    let small = binary_ingress("POST", "http://localhost/xor?k=1", &[], &[0xff, 0x00, 0x80, 0xc3]);
    let c = RefCell::new(Collected::default());
    let rep = vm.serve_request_streaming(&small, None, &mut |ev| collect(&c, ev)).unwrap();
    let c = c.into_inner();
    assert_eq!(c.body, vec![0xff ^ 1, 0x00 ^ 2, 0x80 ^ 3, 0xc3 ^ 4]);
    assert_eq!(rep.stream_chunks, 0, "small binary body should be inline: {:?}", c.events);
    assert_eq!(rep.exits, 1);
}

// ---------------------------------------------------------------------------
// Test 2: multi-tick async handler with an outbound fetch()
// ---------------------------------------------------------------------------

#[test]
fn async_handler_awaits_outbound_fetch() {
    let up = upstream();
    let mut vm = http_vm(
        "async_fetch",
        &format!(
            r#"
const UPSTREAM = "http://127.0.0.1:{port}";
serve(async (req) => {{
  const id = new URL(req.url).pathname.split("/").pop();
  const [a, b] = [await (await fetch(UPSTREAM + "/item/" + id)).json(),
                  await (await fetch(UPSTREAM + "/item/" + (Number(id) + 1))).json()];
  return Response.json({{ ids: [a.id, b.id], names: [a.name, b.name], total: a.price + b.price }});
}});
"#,
            port = up.port
        ),
    );
    let fetches = RefCell::new(Vec::new());
    for id in [3u32, 41] {
        let c = RefCell::new(Collected::default());
        let t0 = Instant::now();
        let rep = vm
            .serve_request_streaming(
                &text_ingress("GET", &format!("http://localhost/combo/{id}")),
                Some(&mut |req: OutboundFetchRequest| {
                    fetches.borrow_mut().push(req.url.clone());
                    loopback_fetch(&req)
                }),
                &mut |ev| collect(&c, ev),
            )
            .expect("serving async request");
        let c = c.into_inner();
        let text = c.buffered.expect("text reply");
        let expected = format!(
            "{{\"ids\":[{id},{}],\"names\":[\"item-{id}\",\"item-{}\"],\"total\":{}}}",
            id + 1,
            id + 1,
            id * 10 + (id + 1) * 10
        );
        assert!(text.starts_with("200\n"), "reply: {text}");
        assert!(text.ends_with(&expected), "reply: {text}");
        assert!(!text.contains("did not settle"), "reply: {text}");
        assert_eq!(rep.fetches, 2);
        eprintln!(
            "async fetch turn: wall={:?} kvm_run={} us exits={} fetches={}",
            t0.elapsed(),
            rep.kvm_run_micros,
            rep.exits,
            rep.fetches
        );
    }
    assert_eq!(fetches.borrow().len(), 4);

    // Guest timers: the bridge sleeps until the next deadline and polls again.
    let mut timed = http_vm(
        "timer",
        r#"
serve(async (req) => {
  const t0 = performance.now();
  await new Promise((r) => setTimeout(r, 25));
  await null;
  await new Promise((r) => setTimeout(r, 5));
  return Response.json({ slept: Math.round(performance.now() - t0) });
});
"#,
    );
    let t0 = Instant::now();
    let rep = timed.serve_request(&text_ingress("GET", "http://localhost/t")).unwrap();
    let wall = t0.elapsed();
    let slept: u64 = rep.response.rsplit("\"slept\":").next().unwrap().trim_end_matches('}').parse().unwrap();
    eprintln!("timer turn: {:?} wall={wall:?} exits={}", rep.response, rep.exits);
    assert!(rep.response.starts_with("200\n") && (29..200).contains(&slept), "reply: {}", rep.response);
    assert!(wall.as_millis() >= 29);

    // A promise nothing can settle reports a clear stall instead of hanging.
    let mut stalled = http_vm("stalled", "serve(() => new Promise(() => {}));");
    let text = stalled.serve_request(&text_ingress("GET", "http://localhost/")).unwrap().response;
    assert!(text.starts_with("500\n") && text.contains("stalled"), "reply: {text}");
    // The VM keeps serving afterwards.
    let text = stalled.serve_request(&text_ingress("GET", "http://localhost/")).unwrap().response;
    assert!(text.contains("stalled"), "reply: {text}");
}

// ---------------------------------------------------------------------------
// Test 3: live ReadableStream / SSE and multi-MiB bounded streaming
// ---------------------------------------------------------------------------

#[test]
fn readable_stream_sse_chunks_arrive_live() {
    let up = upstream();
    let mut vm = http_vm(
        "sse",
        &format!(
            r#"
const UPSTREAM = "http://127.0.0.1:{port}";
serve((req) => {{
  let n = 0;
  const enc = new TextEncoder();
  const body = new ReadableStream({{
    async pull(controller) {{
      if (n === 5) {{ controller.close(); return; }}
      n++;
      const item = await (await fetch(UPSTREAM + "/item/" + n)).json();
      controller.enqueue(enc.encode("id: " + n + "\ndata: " + item.name + "\n\n"));
    }}
  }}, {{ highWaterMark: 0 }});
  return new Response(body, {{ headers: {{ "content-type": "text/event-stream", "cache-control": "no-cache" }} }});
}});
"#,
            port = up.port
        ),
    );
    let log = RefCell::new(Vec::<String>::new());
    let c = RefCell::new(Collected::default());
    let rep = vm
        .serve_request_streaming(
            &text_ingress("GET", "http://localhost/events"),
            Some(&mut |req: OutboundFetchRequest| {
                log.borrow_mut().push(format!("fetch:{}", req.url.rsplit('/').next().unwrap()));
                loopback_fetch(&req)
            }),
            &mut |ev| {
                if let HttpStreamEvent::Body(b) = &ev {
                    log.borrow_mut().push(format!("chunk:{}", String::from_utf8_lossy(b).lines().next().unwrap_or("")));
                } else if let HttpStreamEvent::Head { status, .. } = &ev {
                    log.borrow_mut().push(format!("head:{status}"));
                }
                collect(&c, ev)
            },
        )
        .expect("serving SSE stream");
    let c = c.into_inner();
    let log = log.into_inner();
    eprintln!("SSE order: {log:?} (exits={}, chunks={})", rep.exits, rep.stream_chunks);
    assert_eq!(c.status, 200);
    assert!(c.headers.contains("content-type\ttext/event-stream\n"));
    assert!(c.eof && !c.error);
    let text = String::from_utf8(c.body).unwrap();
    for n in 1..=5 {
        assert!(text.contains(&format!("id: {n}\ndata: item-{n}\n\n")), "body: {text}");
    }
    // The head is committed before the first upstream wait, and each event is
    // flushed before the guest starts producing the next one.
    let pos = |s: &str| log.iter().position(|e| e == s).unwrap_or_else(|| panic!("{s} missing from {log:?}"));
    assert!(pos("head:200") < pos("fetch:1"));
    for n in 1..5 {
        assert!(pos(&format!("chunk:id: {n}")) < pos(&format!("fetch:{}", n + 1)), "order: {log:?}");
    }

    // Timer-paced SSE: every event reaches the host when it is produced
    // (host timestamps ~20 ms apart), not when the stream ends.
    let mut ticker = http_vm(
        "sse_timer",
        r#"
serve(() => {
  let n = 0;
  const enc = new TextEncoder();
  const body = new ReadableStream({
    async pull(controller) {
      if (n === 4) { controller.close(); return; }
      if (n > 0) await new Promise((r) => setTimeout(r, 20));
      n++;
      controller.enqueue(enc.encode("data: tick " + n + "\n\n"));
    }
  }, { highWaterMark: 0 });
  return new Response(body, { headers: { "content-type": "text/event-stream" } });
});
"#,
    );
    let t0 = Instant::now();
    let stamps = RefCell::new(Vec::new());
    let c = RefCell::new(Collected::default());
    ticker
        .serve_request_streaming(&text_ingress("GET", "http://localhost/ticks"), None, &mut |ev| {
            if !matches!(ev, HttpStreamEvent::Eof) {
                stamps.borrow_mut().push(t0.elapsed().as_secs_f64() * 1e3);
            }
            collect(&c, ev)
        })
        .unwrap();
    let c = c.into_inner();
    let stamps = stamps.into_inner();
    eprintln!("timer SSE events {:?} at {:?} ms", c.events, stamps.iter().map(|t| t.round()).collect::<Vec<_>>());
    assert_eq!(String::from_utf8(c.body).unwrap(), "data: tick 1\n\ndata: tick 2\n\ndata: tick 3\n\ndata: tick 4\n\n");
    assert_eq!(c.events.iter().filter(|e| e.starts_with("body:")).count(), 4, "{:?}", c.events);
    // head, tick 1 immediately; ticks 2..4 one timer period apart.
    assert!(stamps[1] < 15.0, "first event late: {stamps:?}");
    for w in stamps[1..].windows(2) {
        assert!(w[1] - w[0] >= 15.0, "events not paced live: {stamps:?}");
    }

    // Multi-MiB generated body: bounded guest staging, many chunk exits.
    let mut big = http_vm(
        "big_stream",
        r#"
serve((req) => {
  const q = new URL(req.url).searchParams;
  const total = Number(q.get("mib")) * 1048576;
  const size = Number(q.get("kb")) * 1024;
  let sent = 0;
  const body = new ReadableStream({
    pull(controller) {
      if (sent >= total) { controller.close(); return; }
      const chunk = new Uint8Array(Math.min(size, total - sent));
      for (let i = 0; i < chunk.length; i += 4096) chunk[i] = (sent + i) >> 12 & 255;
      sent += chunk.length;
      controller.enqueue(chunk);
    }
  });
  return new Response(body, { headers: { "content-type": "application/octet-stream" } });
});
"#,
    );
    let mut hwm = Vec::new();
    // 64 KiB enqueues live on the GC heap; 512 KiB ones are runtime
    // linear-memory `LinearBytes` (a separate read path in the bridge).
    for (mib, kb) in [(1u32, 64u32), (8, 64), (32, 64), (8, 512)] {
        let c = RefCell::new(Collected::default());
        let t0 = Instant::now();
        let rep = big
            .serve_request_streaming(&text_ingress("GET", &format!("http://localhost/big?mib={mib}&kb={kb}")), None, &mut |ev| {
                collect(&c, ev)
            })
            .expect("serving multi-MiB stream");
        let wall = t0.elapsed();
        let c = c.into_inner();
        let total = mib as usize * 1048576;
        assert!(c.eof && !c.error, "events: {:?}", c.events);
        assert_eq!(c.body.len(), total);
        for i in (0..total).step_by(4096) {
            assert_eq!(c.body[i], ((i >> 12) & 255) as u8, "byte {i}");
        }
        let max_chunk = c
            .events
            .iter()
            .filter_map(|e| e.strip_prefix("body:")?.parse::<usize>().ok())
            .max()
            .unwrap();
        assert!(max_chunk <= 128 * 1024, "unbounded stage: {max_chunk}");
        eprintln!(
            "stream {mib} MiB ({kb} KiB enqueues): wall={wall:?} ({:.0} MiB/s) kvm_run={} us exits={} chunks={} max_chunk={} KiB guest_hwm={} KiB",
            mib as f64 / wall.as_secs_f64(),
            rep.kvm_run_micros,
            rep.exits,
            rep.stream_chunks,
            max_chunk / 1024,
            rep.guest_heap_hwm_bytes / 1024
        );
        hwm.push(rep.guest_heap_hwm_bytes);
    }
    // Guest memory is bounded by the 128 KiB stage, not the body: a 32 MiB
    // stream leaves the guest's physical high watermark where 1 MiB left it.
    // (Not asserted for 512 KiB enqueues: touched >= 256 KiB `Uint8Array`s
    // grow runtime linear memory within a turn even when never streamed.)
    let growth = hwm[2].saturating_sub(hwm[0]);
    assert!(growth <= 1 << 20, "guest HWM grew {} KiB across 1 -> 32 MiB bodies", growth >> 10);
}

// ---------------------------------------------------------------------------
// Test 4: SPSC fast path regression + streaming handoff on the ring
// ---------------------------------------------------------------------------

#[test]
fn spsc_fast_path_zero_exits_and_streaming_handoff() {
    let mut vm = http_vm(
        "spsc_json",
        r#"
serve((req) => {
  const path = new URL(req.url).pathname;
  if (path === "/bin") return new Response(new Uint8Array([0, 255, 128, 7]));
  return Response.json({ ok: true });
});
"#,
    );
    let json_req = text_ingress("GET", "http://localhost/");
    let bin_req = text_ingress("GET", "http://localhost/bin");
    // Classic sanity first.
    let mut best = u64::MAX;
    for _ in 0..50 {
        let rep = vm.serve_request(&json_req).unwrap();
        assert!(rep.response.ends_with("{\"ok\":true}"), "{}", rep.response);
        assert_eq!(rep.exits, 1);
        best = best.min(rep.kvm_run_micros);
    }
    eprintln!("classic Response.json turn: best kvm_run={best} us (1 exit)");

    let mut best_p50 = u64::MAX;
    let mut burst_exits = u64::MAX;
    for _attempt in 0..3 {
        let ((lat, exits, handoff), _stats) = vm
            .serve_spsc(
                SpscConfig { spin_us: 500 },
                |ring| {
                    for _ in 0..200 {
                        ring.call(&json_req).unwrap();
                    }
                    let mut lat = Vec::with_capacity(2000);
                    let mut exits = 0u64;
                    for _ in 0..2000 {
                        let t = Instant::now();
                        let r = ring.call(&json_req).unwrap();
                        lat.push(t.elapsed().as_nanos() as u64);
                        exits += r.exits;
                        assert!(r.response.ends_with("{\"ok\":true}"), "{}", r.response);
                    }
                    // A byte body cannot ride the ring: the guest hands the turn off.
                    let r = ring.call(&bin_req).unwrap();
                    (lat, exits, r.response)
                },
                |_| panic!("guest fault in SPSC burst"),
            )
            .expect("serving SPSC burst");
        assert_eq!(handoff.as_bytes(), b"\0H", "expected SPSC handoff marker");
        // Finish the handed-off turn on the classic protocol.
        let c = RefCell::new(Collected::default());
        vm.continue_request_streaming(None, &mut |ev| collect(&c, ev)).unwrap();
        let c = c.into_inner();
        assert_eq!(c.body, vec![0, 255, 128, 7], "events: {:?}", c.events);

        let mut sorted = lat.clone();
        sorted.sort_unstable();
        let p50 = sorted[sorted.len() / 2];
        let p99 = sorted[sorted.len() * 99 / 100];
        eprintln!("SPSC Response.json burst: p50={} ns p99={} ns exits={exits}", p50, p99);
        best_p50 = best_p50.min(p50);
        burst_exits = burst_exits.min(exits);
        if exits == 0 && p50 < 15_000 {
            break;
        }
    }
    assert_eq!(burst_exits, 0, "SPSC burst took VMEXITs");
    assert!(best_p50 < 15_000, "SPSC p50 {best_p50} ns >= 15 us");

    // The ring re-arms after a handoff and the classic path still works.
    let (r, _) = vm
        .serve_spsc(SpscConfig { spin_us: 100 }, |ring| ring.call(&json_req).unwrap(), |_| Ok(()))
        .unwrap();
    assert!(r.response.ends_with("{\"ok\":true}"));

    // A producer that keeps posting after a handoff (instead of detaching)
    // drops the handed-off turn; the ring keeps serving without faults.
    let ((handoff, next), stats) = vm
        .serve_spsc(
            SpscConfig { spin_us: 100 },
            |ring| (ring.call(&bin_req).unwrap().response, ring.call(&json_req).unwrap().response),
            |_| panic!("guest fault after a dropped handoff"),
        )
        .unwrap();
    assert_eq!(handoff.as_bytes(), b"\0H");
    assert!(next.ends_with("{\"ok\":true}"), "{next:?}");
    assert_eq!(stats.faults, 0);
    let rep = vm.serve_request(&json_req).unwrap();
    assert!(rep.response.ends_with("{\"ok\":true}"));
}


