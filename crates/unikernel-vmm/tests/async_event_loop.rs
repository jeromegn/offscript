//! Track DW-1 end-to-end: the unified Ring-0 async event loop.
//!
//! 1. `Promise.all` of 4 outbound `fetch()`es against a local HTTP server
//!    (40 ms per endpoint) leaves the guest in ONE batched `HC_YIELD_ASYNC`
//!    and finishes in ~1 RTT (vs. 4 RTT serial).
//! 2. JS timers: `setTimeout` / `clearTimeout` / `setInterval` /
//!    `clearInterval` / `AbortSignal.timeout` + `Promise.race` ordering, on
//!    the batching driver (timer yields) and on the legacy blocking run loop
//!    (inline host sleeps via `HOST_OP_TIMER_WAIT`).
//! 3. `L2` hibernation mid-batch-fetch and mid-timer: drop the `WarmVm`,
//!    advance the wall clock, restore from `[L0, L2...]`, deliver responses,
//!    and the remaining timer delay accounts for the hibernated time.
//! 4. `AsyncVmScheduler`: 16 tenants awaiting `Promise.all([fetch, fetch,
//!    setTimeout(30)])` on 2 worker threads finish in ~1 RTT while 4 hot
//!    request-loop tenants keep a low p50.
//! 5. WASI 0.2 `subscribe-duration` + `poll` / `pollable.block`: > 60 ms
//!    sleeps (no 50 ms cap) and only the ready subset of `[15 ms, 80 ms]`.
//!
//! Needs `target/x86_64-unknown-none/test262/offscript-unikernel` and a
//! built `liboffscript` rlib (`agent-cargo.sh build --bin offscript`).

use kvm_ioctls::Kvm;
use offscript_unikernel_abi::*;
use offscript_unikernel_vmm::async_storage::{
    AsyncPoolConfig, AsyncVmScheduler, FnFetchHandler, PoolRunRequest, TurnOutput,
    run_to_completion_blocking,
};
use offscript_unikernel_vmm::host_capabilities::{
    AsyncYieldRequest, BlockingAsyncHost, FetchResponseSpec, OutboundFetchRequest,
    decode_async_yield_from_snapshot, set_async_timer_yield, stage_async_batch_response,
};
use offscript_unikernel_vmm::snapshot::{
    MaterializedSnapshot, SnapshotLayer, SuspendOutcome, WarmVm, sha256_bytes,
};
use offscript_unikernel_vmm::{RunRequest, UnikernelImage, precompile_for_unikernel};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// Timing assertions must not overlap with each other.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn kernel_elf() -> Vec<u8> {
    std::fs::read(repo_root().join("target/x86_64-unknown-none/test262/offscript-unikernel"))
        .expect("reading built offscript-unikernel ELF (build crates/unikernel first)")
}

// ---------------------------------------------------------------------------
// JS fixture: `script+host_fetch` runtime in Slot 0, units compiled per test
// ---------------------------------------------------------------------------

struct JsFixture {
    kvm: Kvm,
    kernel: UnikernelImage,
    l0: MaterializedSnapshot,
    l0_sha256: [u8; 32],
    cache_dir: PathBuf,
    compiler: PathBuf,
}

/// One-file helper linked against the built `liboffscript` rlib that compiles
/// a JS source to a split unit with `JavascriptOptions { host_fetch: true }`.
fn build_host_fetch_compiler(cache_dir: &PathBuf) -> PathBuf {
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root().join("target"));
    let mut found = None;
    for profile in ["test262", "release", "debug"] {
        let deps = target_dir.join(profile).join("deps");
        let Ok(entries) = std::fs::read_dir(&deps) else { continue };
        let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(s) = name.to_str() else { continue };
            if s.starts_with("liboffscript-") && s.ends_with(".rlib") {
                let mtime = entry.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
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
    let (deps, rlib) = found.expect("locating liboffscript-*.rlib (run agent-cargo.sh build --bin offscript)");
    let src = cache_dir.join("hf_compile.rs");
    let bin = cache_dir.join("hf_compile");
    std::fs::write(
        &src,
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
        .arg(&src)
        .arg("-o")
        .arg(&bin)
        .arg("-L")
        .arg(format!("dependency={}", deps.display()))
        .arg("--extern")
        .arg(format!("offscript={}", rlib.display()))
        .output()
        .expect("invoking rustc for hf_compile");
    assert!(out.status.success(), "building hf_compile failed:\n{}", String::from_utf8_lossy(&out.stderr));
    bin
}

fn js_fixture() -> &'static JsFixture {
    static FIXTURE: OnceLock<JsFixture> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let kvm = Kvm::new().expect("opening /dev/kvm");
        let cache_dir = std::env::temp_dir().join(format!("offscript_dw1_fixture_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache_dir);
        std::fs::create_dir_all(&cache_dir).unwrap();
        let compiler = build_host_fetch_compiler(&cache_dir);
        // Seed compile caches the matching `script+host_fetch` runtime.wasm.
        let seed = cache_dir.join("seed.js");
        std::fs::write(&seed, "console.log('seed');\n").unwrap();
        let out = std::process::Command::new(&compiler)
            .env("OFFSCRIPT_CACHE_DIR", &cache_dir)
            .arg(&seed)
            .arg(cache_dir.join("seed.wasm"))
            .output()
            .unwrap();
        assert!(out.status.success(), "seed compile failed:\n{}", String::from_utf8_lossy(&out.stderr));
        let runtime_path = std::fs::read_dir(cache_dir.join("runtimes"))
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| {
                let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                n.starts_with("runtime-v24-script-") && n.ends_with(".wasm") && !n.ends_with("-tier0-entry.wasm")
            })
            .expect("cached script+host_fetch runtime");
        let runtime = precompile_for_unikernel(&std::fs::read(runtime_path).unwrap(), 2 << 20).unwrap();
        let kernel = UnikernelImage::load_elf_with_capabilities(
            &kernel_elf(),
            Some(&runtime),
            [None, None, None, None],
            None,
            None,
            HOST_CAP_ALL,
        )
        .expect("packing Slot 0");
        let l0 = WarmVm::capture_l0_base(&kvm, &kernel, 24 << 20, 2 << 20).expect("L0 capture");
        let l0_bytes = l0.to_bytes(false).unwrap();
        let l0_sha256 = sha256_bytes(&l0_bytes);
        let l0 = MaterializedSnapshot::from_layers(&l0, &[]).expect("L0 materialize");
        JsFixture {
            kvm,
            kernel,
            l0,
            l0_sha256,
            cache_dir,
            compiler,
        }
    })
}

fn compile_js(fix: &JsFixture, name: &str, js: &str) -> Vec<u8> {
    let src = fix.cache_dir.join(format!("{name}.js"));
    let out = fix.cache_dir.join(format!("{name}.wasm"));
    std::fs::write(&src, js).unwrap();
    let res = std::process::Command::new(&fix.compiler)
        .env("OFFSCRIPT_CACHE_DIR", &fix.cache_dir)
        .arg(&src)
        .arg(&out)
        .output()
        .unwrap();
    assert!(res.status.success(), "compile {name} failed:\n{}", String::from_utf8_lossy(&res.stderr));
    precompile_for_unikernel(&std::fs::read(&out).unwrap(), 2 << 20).expect("precompiling unit")
}

fn js_vm(fix: &JsFixture, unit: &[u8], generation: u64) -> WarmVm {
    WarmVm::restore_from_layers(&fix.kvm, &fix.kernel, &fix.l0, &[], Some(unit), [generation, 7, 8, 9], generation)
        .expect("restoring JS VM from L0")
}

fn js_req() -> RunRequest<'static> {
    RunRequest {
        export_name: "wasi:cli/run@0.2.1#run",
        call_kind: CALL_OFFSCRIPT_RUN,
        gc_heap_initial_bytes: 2 << 20,
        slot3_size_bytes: 24 << 20,
        ..Default::default()
    }
}

fn console(out: &TurnOutput) -> &str {
    match out {
        TurnOutput::Run(r) => {
            assert_eq!(r.status, STATUS_OK, "guest failed: {}", r.console);
            &r.console
        }
        TurnOutput::Request(r) => &r.response,
    }
}

// ---------------------------------------------------------------------------
// Local mock HTTP upstream (std only)
// ---------------------------------------------------------------------------

/// `GET /<name>[?ms=N]` sleeps `N` ms (default `delay`) and answers
/// `{"path":"/<name>","n":<request #>}`. Thread per connection.
struct MockServer {
    port: u16,
    hits: Arc<AtomicU64>,
}

fn mock_server(delay: Duration) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicU64::new(0));
    let h = hits.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let hits = h.clone();
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut chunk) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&buf).to_string();
                let target = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                let (path, query) = target.split_once('?').unwrap_or((&target, ""));
                let ms = query
                    .split('&')
                    .find_map(|kv| kv.strip_prefix("ms="))
                    .and_then(|v| v.parse().ok())
                    .map_or(delay, Duration::from_millis);
                std::thread::sleep(ms);
                let n = hits.fetch_add(1, Ordering::SeqCst) + 1;
                let body = format!(r#"{{"path":"{path}","n":{n}}}"#);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            });
        }
    });
    MockServer { port, hits }
}

/// Minimal blocking HTTP/1.1 GET client for `http://127.0.0.1:<port>/...`.
fn http_get(req: &OutboundFetchRequest) -> Option<FetchResponseSpec> {
    let rest = req.url.strip_prefix("http://")?;
    let (authority, path) = rest.split_once('/').map_or((rest, "/".to_string()), |(a, p)| (a, format!("/{p}")));
    let mut s = TcpStream::connect(authority).ok()?;
    write!(s, "{} {path} HTTP/1.1\r\nhost: {authority}\r\nconnection: close\r\n\r\n", req.method).ok()?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).ok()?;
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let mut lines = head.split("\r\n");
    let status: u16 = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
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

fn blocking_host() -> BlockingAsyncHost {
    BlockingAsyncHost::new(Arc::new(http_get))
}

// ---------------------------------------------------------------------------
// Test 1: `Promise.all` of 4 fetches in one `HC_YIELD_ASYNC`
// ---------------------------------------------------------------------------

#[test]
fn promise_all_four_fetches_share_one_yield_and_one_rtt() {
    let _serial = serial();
    let fix = js_fixture();
    let server = mock_server(Duration::from_millis(40));
    let base = format!("http://127.0.0.1:{}", server.port);
    let parallel = compile_js(
        fix,
        "dw1_promise_all",
        &format!(
            r#"(async () => {{
  const rs = await Promise.all(["/a", "/b", "/c", "/d"].map(p => fetch("{base}" + p)));
  const js = await Promise.all(rs.map(r => r.json()));
  console.log("all:" + rs.map(r => r.status).join(",") + ":" + js.map(j => j.path).join(","));
}})();
"#
        ),
    );
    let serial_unit = compile_js(
        fix,
        "dw1_serial",
        &format!(
            r#"(async () => {{
  const out = [];
  for (const p of ["/a", "/b", "/c", "/d"]) out.push((await (await fetch("{base}" + p)).json()).path);
  console.log("serial:" + out.join(","));
}})();
"#
        ),
    );

    // Warm-up run (first-touch faults of the unit / runtime paths).
    let mut vm = js_vm(fix, &parallel, 1);
    let mut host = blocking_host();
    run_to_completion_blocking(&mut vm, &js_req(), &mut host).unwrap();
    drop(vm);

    let mut best = u64::MAX;
    let mut rep = None;
    for g in 0..3 {
        let mut vm = js_vm(fix, &parallel, 10 + g);
        let mut host = blocking_host();
        let t0 = Instant::now();
        let r = run_to_completion_blocking(&mut vm, &js_req(), &mut host).unwrap();
        let wall = t0.elapsed().as_micros() as u64;
        assert_eq!(console(&r.output), "all:200,200,200,200:/a,/b,/c,/d\n");
        assert_eq!(r.stats.async_fetch_yields, 1, "Promise.all must leave the guest once");
        assert_eq!(r.stats.async_batch_yields, 1);
        assert_eq!(r.stats.batched_fetches, 4);
        assert_eq!(host.stats.max_batch, 4);
        assert_eq!(host.stats.fetch_threads, 4, "4 requests ran on parallel host threads");
        if wall < best {
            best = wall;
            rep = Some((r.exits, r.vcpu_run_micros, host.stats.wait_micros));
        }
    }
    let (exits, vcpu, wait) = rep.unwrap();

    let mut vm = js_vm(fix, &serial_unit, 20);
    let mut host = blocking_host();
    let t0 = Instant::now();
    let r = run_to_completion_blocking(&mut vm, &js_req(), &mut host).unwrap();
    let serial_us = t0.elapsed().as_micros() as u64;
    assert_eq!(console(&r.output), "serial:/a,/b,/c,/d\n");
    assert_eq!(r.stats.async_fetch_yields, 4);
    assert!(server.hits.load(Ordering::SeqCst) >= 16);

    eprintln!(
        "DW-1 Promise.all x4 (40 ms each): best wall {} us (host wait {} us, vCPU {} us, {} exits, 1 HC_YIELD_ASYNC); serial await x4: {} us",
        best, wait, vcpu, exits, serial_us
    );
    assert!(best < 95_000, "Promise.all of 4 x 40 ms took {best} us (>= 95 ms)");
    assert!(serial_us >= 160_000, "serial baseline {serial_us} us < 160 ms");
}

// ---------------------------------------------------------------------------
// Test 2: timer ordering (+ AbortSignal.timeout, Promise.race)
// ---------------------------------------------------------------------------

const TIMERS_JS: &str = r#"
const t0 = Date.now();
const log = [];
const mark = (s) => log.push(s + "@" + Math.floor(Date.now() - t0));
setTimeout(() => mark("t10"), 10);
const cancelled = setTimeout(() => mark("t20-cancelled"), 20);
setTimeout(() => mark("t30"), 30);
clearTimeout(cancelled);
let ticks = 0;
const iv = setInterval(() => { ticks++; mark("i" + ticks); if (ticks === 3) clearInterval(iv); }, 20);
__ASYNC__
setTimeout(() => console.log(log.join(",")), 250);
"#;

const ABORT_JS: &str = r#"
(async () => {
  try { await fetch("__BASE__/slow?ms=200", { signal: AbortSignal.timeout(25) }); mark("fetch-ok"); }
  catch (e) { mark("abort:" + e.name); }
  const r = await Promise.race([
    fetch("__BASE__/slow2?ms=200").then(() => "fetch"),
    new Promise(res => setTimeout(() => res("timer"), 25)),
  ]);
  mark("race:" + r);
})();
"#;

/// `name@ms` entries in firing order; checks names and that each fired no
/// earlier than its nominal time.
fn check_timer_log(line: &str, expected: &[(&str, u64)]) -> Vec<u64> {
    let got: Vec<(&str, u64)> = line
        .trim()
        .split(',')
        .map(|e| {
            let (n, t) = e.rsplit_once('@').unwrap_or_else(|| panic!("bad timer log {line:?}"));
            (n, t.parse().unwrap_or_else(|_| panic!("bad timer log {line:?}")))
        })
        .collect();
    let names: Vec<&str> = got.iter().map(|g| g.0).collect();
    let want: Vec<&str> = expected.iter().map(|e| e.0).collect();
    assert_eq!(names, want, "timer order: {line}");
    for ((n, t), (_, min)) in got.iter().zip(expected) {
        assert!(t >= min, "{n} fired at {t} ms < {min} ms ({line})");
    }
    got.iter().map(|g| g.1).collect()
}

#[test]
fn timers_fire_in_order_with_abort_signal_timeout_and_race() {
    let _serial = serial();
    let fix = js_fixture();
    let server = mock_server(Duration::from_millis(200));
    let base = format!("http://127.0.0.1:{}", server.port);
    let unit = compile_js(
        fix,
        "dw1_timers",
        &TIMERS_JS.replace("__ASYNC__", &ABORT_JS.replace("__BASE__", &base)),
    );
    let mut vm = js_vm(fix, &unit, 30);
    let mut host = blocking_host();
    let t0 = Instant::now();
    let r = run_to_completion_blocking(&mut vm, &js_req(), &mut host).unwrap();
    let wall_ms = t0.elapsed().as_millis();
    let line = console(&r.output).to_string();
    let times = check_timer_log(
        &line,
        &[
            ("t10", 10),
            ("i1", 20),
            ("abort:TimeoutError", 25),
            ("t30", 30),
            ("i2", 40),
            ("race:timer", 50),
            ("i3", 60),
        ],
    );
    eprintln!(
        "DW-1 timers (batch driver): {line:?} wall {wall_ms} ms, HC_YIELD_ASYNC {} (timer-only {}, batches {}), exits {}",
        r.stats.async_fetch_yields, r.stats.async_timer_yields, r.stats.async_batch_yields, r.exits
    );
    // Late by at most a scheduling hiccup, never by a whole extra period.
    for (t, nominal) in times.iter().zip([10u64, 20, 25, 30, 40, 50, 60]) {
        assert!(*t < nominal + 15, "timer at {t} ms, nominal {nominal} ms ({line})");
    }
    // Every wait parks at HC_YIELD_ASYNC; while a fetch is still in flight
    // the timer deadline rides on the batch's `sleep_ns` (so most are
    // batches, not timer-only yields).
    assert!(r.stats.async_fetch_yields >= 5, "timer waits parked at HC_YIELD_ASYNC");
    assert!(r.stats.async_timer_yields >= 1);
    // Each wakeup is one exit per deadline, not a spin: well under 1k exits.
    assert!(r.exits < 1000, "{} exits", r.exits);

    // Same timers (no fetch) on the legacy blocking loop: the host sleeps
    // inline in `HOST_OP_TIMER_WAIT`, no `HC_YIELD_ASYNC` at all.
    let unit = compile_js(fix, "dw1_timers_inline", &TIMERS_JS.replace("__ASYNC__", ""));
    let mut vm = js_vm(fix, &unit, 31);
    let t0 = Instant::now();
    let rep = vm.run_to_completion(&js_req()).expect("legacy run_to_completion");
    let wall_ms = t0.elapsed().as_millis();
    assert_eq!(rep.status, STATUS_OK, "{}", rep.console);
    check_timer_log(&rep.console, &[("t10", 10), ("i1", 20), ("t30", 30), ("i2", 40), ("i3", 60)]);
    eprintln!(
        "DW-1 timers (legacy run_to_completion, inline host sleeps): {:?} wall {wall_ms} ms, host calls {}, exits {}",
        rep.console.trim(),
        vm.host_call_count(),
        rep.exits
    );
    assert!(vm.host_call_count() >= 5 && rep.exits < 1000);
    assert!(wall_ms >= 250);
}

// ---------------------------------------------------------------------------
// Test 3: L2 hibernation mid-batch-fetch and mid-timer
// ---------------------------------------------------------------------------

fn suspend(outcome: SuspendOutcome) -> SnapshotLayer {
    match outcome {
        SuspendOutcome::Suspended { layer, cooperative, .. } => {
            assert!(cooperative, "expected HC_YIELD_ASYNC");
            layer
        }
        SuspendOutcome::Completed(r) => panic!("expected suspend, completed: {}", r.console),
    }
}

#[test]
fn l2_hibernation_mid_batch_fetch_and_mid_timer() {
    let _serial = serial();
    let fix = js_fixture();
    let unit = compile_js(
        fix,
        "dw1_l2",
        r#"(async () => {
  const t0 = Date.now();
  const [a, b] = await Promise.all([fetch("http://upstream.example/x"), fetch("http://upstream.example/y")]);
  const ja = await a.json(), jb = await b.json();
  const t1 = Date.now();
  await new Promise(r => setTimeout(r, 80));
  const slept = Date.now() - t1;
  console.log("l2:" + ja.v + "+" + jb.v + " slept>=80:" + (slept >= 80));
})();
"#,
    );

    // Hop 1: run to the batched fetch yield, hibernate, drop the VM.
    let mut vm1 = js_vm(fix, &unit, 40);
    set_async_timer_yield(&mut vm1, true);
    let l2a = suspend(vm1.run_until_suspend_or_done(Some(&js_req()), fix.l0_sha256, |_| {}).unwrap());
    drop(vm1);
    let l2a = SnapshotLayer::from_bytes(&l2a.to_bytes(true).unwrap()).unwrap();
    let batch = match decode_async_yield_from_snapshot(&fix.l0, &[&l2a]).unwrap() {
        AsyncYieldRequest::Batch(b) => b,
        other => panic!("expected a batch, got {other:?}"),
    };
    assert_eq!(batch.fetches.len(), 2);
    assert_eq!(batch.sleep_ns, 0, "no timer pending yet");
    let mut replies: VecDeque<_> = batch
        .fetches
        .iter()
        .map(|f| {
            let v = if f.url.ends_with("/x") { 40 } else { 2 };
            (f.fetch_id, Some(FetchResponseSpec::ok_json(format!(r#"{{"v":{v}}}"#))))
        })
        .collect();

    // Hop 2: restore into a fresh VM, deliver both, run to the timer yield.
    let mut vm2 = WarmVm::restore_from_layers(&fix.kvm, &fix.kernel, &fix.l0, &[&l2a], Some(&unit), [1, 2, 3, 4], 41).unwrap();
    set_async_timer_yield(&mut vm2, true);
    stage_async_batch_response(&mut vm2, batch.token, 1_000_000, &mut replies, 0).unwrap();
    assert!(replies.is_empty());
    let l2b = suspend(vm2.run_until_suspend_or_done(None, [0; 32], |_| {}).unwrap());
    let t_hibernate = Instant::now();
    drop(vm2);
    let timer = match decode_async_yield_from_snapshot(&fix.l0, &[&l2a, &l2b]).unwrap() {
        AsyncYieldRequest::Batch(b) if b.timer_only() => b,
        other => panic!("expected a timer-only batch, got {other:?}"),
    };
    assert!(
        (70_000_000..=80_000_000).contains(&timer.sleep_ns),
        "timer wait {} ns",
        timer.sleep_ns
    );

    // 0 live RAM while "sleeping": advance the wall clock by 50 ms.
    std::thread::sleep(Duration::from_millis(50));

    // Hop 3: restore, acknowledge the timer yield, finish on the blocking loop.
    let mut vm3 =
        WarmVm::restore_from_layers(&fix.kvm, &fix.kernel, &fix.l0, &[&l2a, &l2b], Some(&unit), [5, 6, 7, 8], 42).unwrap();
    let hibernated = t_hibernate.elapsed();
    stage_async_batch_response(&mut vm3, timer.token, hibernated.as_nanos() as u64, &mut VecDeque::new(), 0).unwrap();
    let t_resume = Instant::now();
    let fin = vm3.resume_to_completion().unwrap();
    let resume_ms = t_resume.elapsed().as_millis();
    assert_eq!(fin.status, STATUS_OK, "{}", fin.console);
    assert_eq!(fin.console, "l2:40+2 slept>=80:true\n");
    eprintln!(
        "DW-1 L2: batch L2 {} pages, timer L2 {} pages; hibernated {} ms of an 80 ms timer; resumed run {} ms",
        l2a.pages.len(),
        l2b.pages.len(),
        hibernated.as_millis(),
        resume_ms
    );
    // The hibernated time counted: only the remainder (~30 ms) was waited.
    assert!(resume_ms < 60, "resume waited {resume_ms} ms; hibernated time not accounted");
}

// ---------------------------------------------------------------------------
// Test 4: multi-tenant scheduler multiplexing fetch + timers
// ---------------------------------------------------------------------------

/// Minimal request-loop guest for the hot tenants (answers `ok`).
const HOT_RT_WAT: &str = r#"
(module
  (memory (export "memory") 2)
  (func (export "func/fs_runtime_start")))
"#;

const HOT_APP_WAT: &str = r#"
(module
  (import "rt" "memory" (memory 2))
  (export "memory" (memory 0))
  (global (export "fs_http_in") i32 (i32.const 1024))
  (global (export "fs_http_out") i32 (i32.const 2048))
  (global $out_len (export "fs_http_out_len") (mut i32) (i32.const 0))
  (func (export "_start"))
  (func (export "offscript.http.dispatch") (param $n i32) (result i32)
    (i32.store16 (i32.const 2048) (i32.const 0x6b6f))
    (global.set $out_len (i32.const 2))
    (i32.const 0)))
"#;

fn hot_vm(kvm: &Kvm, kernel: &UnikernelImage, l0: &MaterializedSnapshot, app: &[u8], seed: u64) -> WarmVm {
    let mut vm = WarmVm::restore_from_layers(kvm, kernel, l0, &[], Some(app), [seed, 1, 2, 3], seed).unwrap();
    let req = RunRequest {
        export_name: "_start",
        call_kind: CALL_UNIT_TO_UNIT,
        gc_heap_initial_bytes: 256 << 10,
        slot3_size_bytes: 8 << 20,
        ..Default::default()
    };
    vm.run_to_l1_checkpoint(&req, [0; 32], true).expect("booting hot request loop");
    vm
}

fn percentile(sorted: &[u64], p: f64) -> u64 {
    sorted[((sorted.len() as f64 * p) as usize).min(sorted.len() - 1)]
}

#[test]
fn scheduler_multiplexes_fetch_and_timers_without_blocking_workers() {
    let _serial = serial();
    let fix = js_fixture();
    const TENANTS: usize = 16;
    const HOT: usize = 4;
    const HOT_REQS: usize = 40;
    let unit = compile_js(
        fix,
        "dw1_tenant",
        r#"(async () => {
  const t0 = Date.now();
  const [a, b] = await Promise.all([
    fetch("http://upstream.example/a").then(r => r.json()),
    fetch("http://upstream.example/b").then(r => r.json()),
    new Promise(r => setTimeout(r, 30)),
  ]);
  console.log("tenant:" + (a.v + b.v) + " waited>=30:" + (Date.now() - t0 >= 30));
})();
"#,
    );
    let hot_rt = precompile_for_unikernel(HOT_RT_WAT.as_bytes(), 256 << 10).unwrap();
    let hot_kernel =
        UnikernelImage::load_elf_with_capabilities(&kernel_elf(), Some(&hot_rt), [None, None, None, None], None, None, 0).unwrap();
    let hot_l0 = WarmVm::capture_l0_base(&fix.kvm, &hot_kernel, 8 << 20, 256 << 10).unwrap();
    let hot_l0 = MaterializedSnapshot::from_layers(&hot_l0, &[]).unwrap();
    let hot_app = precompile_for_unikernel(HOT_APP_WAT.as_bytes(), 256 << 10).unwrap();

    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_time().build().unwrap();
    let upstream_calls = Arc::new(AtomicU64::new(0));
    let calls = upstream_calls.clone();
    let handler = Arc::new(FnFetchHandler(move |req: OutboundFetchRequest| {
        calls.fetch_add(1, Ordering::Relaxed);
        async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            let v = if req.url.ends_with("/a") { 1 } else { 2 };
            Some(FetchResponseSpec::ok_json(format!(r#"{{"v":{v}}}"#)))
        }
    }));
    let pool = Arc::new(
        AsyncVmScheduler::new(
            AsyncPoolConfig {
                workers: 2,
                max_in_flight: 64,
                fetch_handler: Some(handler),
                ..Default::default()
            },
            rt.handle().clone(),
        )
        .unwrap(),
    );
    let run = PoolRunRequest {
        export_name: "wasi:cli/run@0.2.1#run".into(),
        call_kind: CALL_OFFSCRIPT_RUN,
        gc_heap_initial_bytes: 2 << 20,
        ..Default::default()
    };
    // Warm one tenant's guest paths on its own (first-touch faults).
    let warm = pool.add_tenant(js_vm(fix, &unit, 100));
    let r = rt.block_on(pool.run_to_completion(warm, run.clone())).unwrap();
    assert_eq!(r.output.text(), "tenant:3 waited>=30:true\n");
    let solo_ms = r.total_micros as f64 / 1000.0;

    let tenants: Vec<_> = (0..TENANTS).map(|t| pool.add_tenant(js_vm(fix, &unit, 200 + t as u64))).collect();
    let hot: Vec<_> = (0..HOT)
        .map(|h| pool.add_tenant(hot_vm(&fix.kvm, &hot_kernel, &hot_l0, &hot_app, 300 + h as u64)))
        .collect();

    let (cohort_ms, reports, lat) = rt.block_on(async {
        for &id in &hot {
            for _ in 0..5 {
                assert_eq!(pool.serve_request(id, b"x".to_vec()).await.unwrap().output.text(), "ok");
            }
        }
        pool.reset_stats();
        let t0 = Instant::now();
        let cohort: Vec<_> = tenants
            .iter()
            .map(|&id| {
                let pool = pool.clone();
                let run = run.clone();
                tokio::spawn(async move { pool.run_to_completion(id, run).await.unwrap() })
            })
            .collect();
        let hot_tasks: Vec<_> = hot
            .iter()
            .map(|&id| {
                let pool = pool.clone();
                tokio::spawn(async move {
                    let mut lat = Vec::with_capacity(HOT_REQS);
                    for _ in 0..HOT_REQS {
                        let t = Instant::now();
                        let rep = pool.serve_request(id, b"x".to_vec()).await.unwrap();
                        lat.push(t.elapsed().as_micros() as u64);
                        assert_eq!(rep.output.text(), "ok");
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    }
                    lat
                })
            })
            .collect();
        let mut reports = Vec::new();
        for c in cohort {
            reports.push(c.await.unwrap());
        }
        let cohort_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let mut lat = Vec::new();
        for h in hot_tasks {
            lat.extend(h.await.unwrap());
        }
        (cohort_ms, reports, lat)
    });
    let stats = pool.stats();
    let mut sorted = lat.clone();
    sorted.sort_unstable();
    let (p50, p90, p99) = (percentile(&sorted, 0.5), percentile(&sorted, 0.9), percentile(&sorted, 0.99));
    let vcpu_sum: u64 = reports.iter().map(|r| r.vcpu_run_micros).sum();
    eprintln!(
        "DW-1 scheduler: {TENANTS} tenants x (2 fetch + 30 ms timer) on 2 workers: cohort {cohort_ms:.1} ms (solo {solo_ms:.1} ms, \
         blocking-worker bound {} ms); tenant vCPU total {} ms; batch yields {} (timer-only {}), batched fetches {}; \
         hot p50 {p50} us p90 {p90} us p99 {p99} us; worker utilization {:.1}%",
        TENANTS / 2 * 30,
        vcpu_sum / 1000,
        stats.async_batch_yields,
        stats.async_timer_yields,
        stats.batched_fetches,
        stats.worker_utilization * 100.0
    );
    for r in &reports {
        assert_eq!(r.output.text(), "tenant:3 waited>=30:true\n");
        assert!(r.stats.async_batch_yields >= 1);
    }
    assert_eq!(stats.batched_fetches, 2 * TENANTS as u64, "every tenant batched both fetches");
    assert_eq!(upstream_calls.load(Ordering::Relaxed), 2 * (TENANTS as u64 + 1));
    // Parked tenants hold no worker. Each fresh JS tenant needs ~5 ms of
    // guest CPU (runtime start + run), so the cohort is CPU-bound at
    // `vcpu_sum / workers`; waiting on fetch + timers must add only ~1 RTT
    // on top, far below the 8 x 30 ms a worker-blocking pool would need.
    let wait_overhead_ms = cohort_ms - (vcpu_sum as f64 / 1000.0) / 2.0;
    eprintln!("DW-1 scheduler: wait overhead over guest CPU bound {wait_overhead_ms:.1} ms (1 RTT = 30 ms)");
    assert!(wait_overhead_ms < 60.0 && cohort_ms < 200.0, "cohort took {cohort_ms:.1} ms");
    assert!(p50 < 100, "hot p50 {p50} us");
}

// ---------------------------------------------------------------------------
// Test 5: WASI 0.2 subscribe-duration + multi-pollable poll
// ---------------------------------------------------------------------------

const WASI_RT_WAT: &str = r#"
(module
  (import "wasi:io/poll@0.2.1" "poll" (func $poll (param i32 i32 i32)))
  (import "wasi:io/poll@0.2.1" "[method]pollable.ready" (func $ready (param i32) (result i32)))
  (import "wasi:io/poll@0.2.1" "[method]pollable.block" (func $block (param i32)))
  (import "wasi:io/poll@0.2.1" "[resource-drop]pollable" (func $drop (param i32)))
  (import "wasi:clocks/monotonic-clock@0.2.1" "now" (func $now (result i64)))
  (import "wasi:clocks/monotonic-clock@0.2.1" "subscribe-duration" (func $sub (param i64) (result i32)))
  (import "wasi:clocks/monotonic-clock@0.2.1" "subscribe-instant" (func $sub_at (param i64) (result i32)))
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 4)
  (func (export "func/fs_runtime_start"))
  (export "poll" (func $poll))
  (export "ready" (func $ready))
  (export "block" (func $block))
  (export "drop" (func $drop))
  (export "now" (func $now))
  (export "sub" (func $sub))
  (export "sub_at" (func $sub_at))
  (export "fd_write" (func $fd_write)))
"#;

/// Prints `a <n> <idx> <ms> <ready15><ready80>`, `b <n> <idx> <ms>`,
/// `c <handle> <ms>` (block on a 20 ms instant pollable after dropping both).
const WASI_APP_WAT: &str = r#"
(module
  (import "rt" "poll" (func $poll (param i32 i32 i32)))
  (import "rt" "ready" (func $ready (param i32) (result i32)))
  (import "rt" "block" (func $block (param i32)))
  (import "rt" "drop" (func $drop (param i32)))
  (import "rt" "now" (func $now (result i64)))
  (import "rt" "sub" (func $sub (param i64) (result i32)))
  (import "rt" "sub_at" (func $sub_at (param i64) (result i32)))
  (import "rt" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "rt" "memory" (memory 4))
  (export "memory" (memory 0))
  (global $out (mut i32) (i32.const 0))
  (global $heap (mut i32) (i32.const 32768))
  (func (export "_start"))
  ;; Canonical-ABI allocator for `poll`'s `list<u32>` result.
  (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (i32.and (i32.add (local.get 3) (i32.const 7)) (i32.const -8))))
    (local.get $p))
  (func $putc (param $c i32)
    (i32.store8 (i32.add (i32.const 1024) (global.get $out)) (local.get $c))
    (global.set $out (i32.add (global.get $out) (i32.const 1))))
  (func $dec (param $v i64)
    (if (i64.ge_u (local.get $v) (i64.const 10)) (then (call $dec (i64.div_u (local.get $v) (i64.const 10)))))
    (call $putc (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $v) (i64.const 10))))))
  (func $num (param $v i32) (call $putc (i32.const 32)) (call $dec (i64.extend_i32_u (local.get $v))))
  (func $ms (param $t i64) (call $putc (i32.const 32)) (call $dec (i64.div_u (i64.sub (call $now) (local.get $t)) (i64.const 1000000))))
  (func (export "run")
    (local $t0 i64) (local $h15 i32) (local $h80 i32) (local $hb i32)
    (local.set $t0 (call $now))
    (local.set $h15 (call $sub (i64.const 15000000)))
    (local.set $h80 (call $sub (i64.const 80000000)))
    (i32.store (i32.const 4096) (local.get $h15))
    (i32.store (i32.const 4100) (local.get $h80))
    (call $poll (i32.const 4096) (i32.const 2) (i32.const 8192))
    (call $putc (i32.const 97))
    (call $num (i32.load (i32.const 8196)))
    (call $num (i32.load (i32.load (i32.const 8192))))
    (call $ms (local.get $t0))
    (call $putc (i32.const 32))
    (call $dec (i64.extend_i32_u (call $ready (local.get $h15))))
    (call $dec (i64.extend_i32_u (call $ready (local.get $h80))))
    (call $putc (i32.const 10))
    (i32.store (i32.const 4200) (local.get $h80))
    (call $poll (i32.const 4200) (i32.const 1) (i32.const 8200))
    (call $putc (i32.const 98))
    (call $num (i32.load (i32.const 8204)))
    (call $num (i32.load (i32.load (i32.const 8200))))
    (call $ms (local.get $t0))
    (call $putc (i32.const 10))
    (call $drop (local.get $h15))
    (call $drop (local.get $h80))
    (local.set $t0 (call $now))
    (local.set $hb (call $sub_at (i64.add (local.get $t0) (i64.const 20000000))))
    (call $block (local.get $hb))
    (call $putc (i32.const 99))
    (call $num (local.get $hb))
    (call $ms (local.get $t0))
    (call $putc (i32.const 10))
    (i32.store (i32.const 512) (i32.const 1024))
    (i32.store (i32.const 516) (global.get $out))
    (drop (call $fd_write (i32.const 1) (i32.const 512) (i32.const 1) (i32.const 520)))))
"#;

fn parse_wasi_report(out: &str) -> Vec<Vec<u64>> {
    out.lines()
        .map(|l| l.split_whitespace().skip(1).map(|v| v.parse().unwrap()).collect())
        .collect()
}

#[test]
fn wasi_poll_sleeps_past_50ms_and_returns_only_ready_pollables() {
    let _serial = serial();
    let kvm = Kvm::new().unwrap();
    let rt = precompile_for_unikernel(WASI_RT_WAT.as_bytes(), 256 << 10).unwrap();
    let kernel = UnikernelImage::load_elf_with_capabilities(&kernel_elf(), Some(&rt), [None, None, None, None], None, None, HOST_CAP_TIMERS)
        .unwrap();
    let l0 = WarmVm::capture_l0_base(&kvm, &kernel, 8 << 20, 256 << 10).unwrap();
    let l0 = MaterializedSnapshot::from_layers(&l0, &[]).unwrap();
    let app = precompile_for_unikernel(WASI_APP_WAT.as_bytes(), 256 << 10).unwrap();
    let req = RunRequest {
        export_name: "run",
        call_kind: CALL_UNIT_TO_UNIT,
        gc_heap_initial_bytes: 256 << 10,
        slot3_size_bytes: 8 << 20,
        ..Default::default()
    };
    let check = |label: &str, console: &str, exits: u32| {
        let rows = parse_wasi_report(console);
        eprintln!("DW-1 WASI poll ({label}): {:?}, exits {exits}", console.trim());
        assert_eq!(rows.len(), 3, "{console}");
        // First poll: only index 0 (15 ms) ready; 80 ms one still pending.
        assert_eq!(&rows[0][..2], &[1, 0], "{console}");
        assert!((15..45).contains(&rows[0][2]), "first poll after {} ms", rows[0][2]);
        assert_eq!(rows[0][3], 10, "ready(h15)=1 ready(h80)=0");
        // Second poll: the 80 ms pollable, well past the old 50 ms cap.
        assert_eq!(&rows[1][..2], &[1, 0], "{console}");
        assert!((80..120).contains(&rows[1][2]), "second poll at {} ms", rows[1][2]);
        // Both dropped: the table was released and handle 1 reused.
        assert_eq!(rows[2][0], 1, "pollable slot reuse");
        assert!((20..50).contains(&rows[2][1]), "block took {} ms", rows[2][1]);
        assert!(exits < 200, "{exits} exits: timer waits must not spin through the host");
    };

    // Legacy blocking loop: inline host sleeps (`HOST_OP_TIMER_WAIT`).
    let mut vm = WarmVm::restore_from_layers(&kvm, &kernel, &l0, &[], Some(&app), [1, 2, 3, 4], 1).unwrap();
    let rep = vm.run_to_completion(&req).unwrap();
    assert_eq!(rep.status, STATUS_OK, "{}", rep.console);
    check("run_to_completion, inline host sleep", &rep.console, rep.exits);

    // Batching driver: each wait parks at `HC_YIELD_ASYNC` (timer-only batch).
    let mut vm = WarmVm::restore_from_layers(&kvm, &kernel, &l0, &[], Some(&app), [5, 6, 7, 8], 2).unwrap();
    let mut host = BlockingAsyncHost::new(Arc::new(|_: &OutboundFetchRequest| None));
    let r = run_to_completion_blocking(&mut vm, &req, &mut host).unwrap();
    let text = console(&r.output).to_string();
    check("HC_YIELD_ASYNC timer yields", &text, r.exits);
    assert!(r.stats.async_timer_yields >= 3, "{:?}", r.stats);
    assert_eq!(r.stats.async_timer_yields, r.stats.async_fetch_yields);
}
