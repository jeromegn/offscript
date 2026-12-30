#[path = "cli/diagnostics.rs"]
mod diagnostics;
#[path = "cli/upgrade.rs"]
mod upgrade;
#[cfg(feature = "http")]
#[path = "cli/inbound_tls.rs"]
mod inbound_tls;
#[cfg(feature = "http")]
#[path = "cli/node_stream.rs"]
mod node_stream;
#[cfg(feature = "http")]
#[path = "cli/upgrades.rs"]
mod upgrades;

use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

#[test]
fn vendored_patch_records_replay() {
    let output = Command::new("python3")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["scripts/vendor-records.py", "check"])
        .output()
        .expect("vendor record verification requires Python 3.12 or newer");
    assert!(
        output.status.success(),
        "vendor record verification failed\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "offscript-cli-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn call(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap()
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn native_source_cache_replays_invalidates_and_keeps_modes_separate() {
    // Worktree-local scratch also allows inspecting the subprocess cache.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target")
        .join(format!("native-source-cache-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let dir = Directory(root);
    let cache = dir.0.join("cache");
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0).env("OFFSCRIPT_CACHE_DIR", &cache)
            .env("OFFSCRIPT_LOAD_CPU", "1").env("OFFSCRIPT_TIMINGS", "1")
            .args(args).output().unwrap()
    };
    fs::write(dir.0.join("seed.js"), "print(0);").unwrap();
    assert_eq!(success(run(&["run", "seed.js"])), "0\n");
    let runtimes: Vec<_> = fs::read_dir(cache.join("runtimes")).unwrap().flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("runtime-"))
        .map(|entry| entry.path()).collect();
    assert!(!runtimes.is_empty());
    fs::write(dir.0.join("app.ts"), "function f(x: number): number { return x + 1; } console.log(f(4));").unwrap();
    for warm in [false, true] {
        let output = run(&["run", "app.ts", "--mode", "native"]);
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(success(output), "5\n");
        assert_eq!(stderr.contains("native TypeScript: mapped from the cache"), warm, "{stderr}");
        assert_eq!(stderr.contains("Wasmtime compile"), !warm, "{stderr}");
        assert!(runtimes.iter().all(|path| path.exists()), "native publication must retain this build's runtime files");
    }
    // Cache damage is a miss, never a deserialization failure escaping to users.
    let entry = fs::read_dir(cache.join("runtimes")).unwrap().flatten()
        .find(|entry| entry.file_name().to_string_lossy().starts_with("unit-native-ts-")).unwrap();
    fs::write(entry.path(), b"invalid artifact").unwrap();
    assert_eq!(success(run(&["run", "app.ts", "--mode", "native"])), "5\n");
    fs::write(dir.0.join("app.ts"), "console.log(9);").unwrap();
    assert_eq!(success(run(&["run", "app.ts", "--mode", "native", "--link", "whole"])), "9\n");
    assert_eq!(success(run(&["run", "app.ts", "--mode", "native", "--link", "runtime"])), "9\n");
    success(run(&["compile", "app.ts", "--mode", "native", "--link", "runtime", "-o", "app.wasm"]));
    assert_eq!(success(run(&["run", "app.wasm"])), "9\n");
    assert!(!run(&["run", "app.ts", "--mode", "native", "--fuel", "1"]).status.success());
    assert_eq!(success(run(&["run", "app.ts", "--mode", "native"])), "9\n");
    // Checked JS (the default) can accept this program; its cache must not
    // bypass native rejection.
    fs::write(dir.0.join("app.ts"), "const x: any = 3; console.log(x);").unwrap();
    assert_eq!(success(run(&["run", "app.ts", "--mode", "js"])), "3\n");
    assert_eq!(success(run(&["run", "app.ts"])), "3\n");
    let rejected = run(&["run", "app.ts", "--mode", "native"]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("native TypeScript"));
    // Unavailable storage costs reuse only, and does not change execution.
    let blocked = dir.0.join("blocked");
    fs::write(&blocked, "not a directory").unwrap();
    fs::write(dir.0.join("app.ts"), "console.log(11);").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_offscript"))
        .current_dir(&dir.0).env("OFFSCRIPT_CACHE_DIR", blocked)
        .args(["run", "app.ts", "--mode", "native"]).output().unwrap();
    assert_eq!(success(output), "11\n");
}

#[test]
fn native_automatic_linking_uses_only_ready_runtimes() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target")
        .join(format!("native-auto-link-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let dir = Directory(root);
    let cache = dir.0.join("cache");
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0).env("OFFSCRIPT_CACHE_DIR", &cache)
            .env("OFFSCRIPT_PRECOMPILED_DIR", dir.0.join("absent-distribution"))
            .env("OFFSCRIPT_TIMINGS", "1")
            .env("OFFSCRIPT_LOAD_CPU", "1").args(args).args(["--mode", "native"]).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(success(output), "5\n");
        stderr
    };
    let artifacts = || fs::read_dir(cache.join("runtimes")).unwrap().flatten()
        .map(|entry| entry.path()).collect::<Vec<_>>();
    fs::write(dir.0.join("app.ts"), concat!(
        "class Box { value: number; next: Box | null; ",
        "constructor(value: number, next: Box | null) { this.value = value; this.next = next; } ",
        "sum(): number { const next = this.next; if (next === null) return this.value; ",
        "return this.value + next.sum(); } } ",
        "console.log(new Box(2, new Box(3, null)).sum());"
    )).unwrap();
    assert!(run(&["run", "app.ts"]).contains("native TypeScript: whole linking"));
    assert!(artifacts().iter().all(|path|
        !path.file_name().unwrap().to_string_lossy().starts_with("runtime-")),
        "automatic first install must not build a shared runtime");
    assert!(run(&["run", "app.ts"]).contains("native TypeScript: mapped from the cache"));

    // An explicit request still builds the shared runtime, even for a source
    // that already has a cached whole module. Both cache entries can coexist.
    assert!(run(&["run", "app.ts", "--link", "runtime"])
        .contains("native TypeScript: runtime linking"));
    let whole = artifacts().into_iter().find(|path| {
        let name = path.file_name().unwrap().to_string_lossy();
        name.starts_with("unit-native-ts-") && name.contains("-whole-")
    }).unwrap();
    assert!(run(&["run", "app.ts"]).contains("native TypeScript: mapped from the cache"));
    fs::remove_file(whole).unwrap();
    assert!(run(&["run", "app.ts"]).contains("native TypeScript: mapped from the cache"));

    // A new source uses the ready runtime. A different engine configuration
    // cannot use its native code, so automatic selection returns to whole.
    fs::write(dir.0.join("app.ts"), "console.log(2 + 3);").unwrap();
    let stderr = run(&["run", "app.ts"]);
    assert!(stderr.contains("native TypeScript: runtime linking"));
    assert_eq!(stderr.matches("runtime manifest").count(), 1, "reuse readiness metadata: {stderr}");
    assert!(!stderr.contains("runtime view"), "closed native units need no general compiler view: {stderr}");
    assert!(!run(&["run", "app.ts"]).contains("runtime manifest"), "source hits need no compiler metadata");
    assert!(run(&["run", "app.ts", "--fuel", "1000000000"])
        .contains("native TypeScript: whole linking"));

    // Metadata and a linked source hit alone do not prove readiness. Corrupt
    // runtime code must select whole without rebuilding the shared runtime.
    let runtime = artifacts().into_iter().find(|path| {
        let name = path.file_name().unwrap().to_string_lossy();
        name.starts_with("runtime-v") && name.ends_with(".cwasm")
    }).unwrap();
    fs::write(&runtime, b"invalid native runtime").unwrap();
    let stderr = run(&["run", "app.ts"]);
    assert!(stderr.contains("native TypeScript: whole linking"), "{stderr}");
    assert!(!stderr.contains("native TypeScript: mapped from the cache"), "{stderr}");
    assert_eq!(fs::read(&runtime).unwrap(), b"invalid native runtime");
    assert!(run(&["run", "app.ts"]).contains("native TypeScript: mapped from the cache"));
}

#[test]
fn source_compiled_wasm_and_type_modes() {
    let dir = Directory::new();
    fs::write(
        dir.0.join("app.ts"),
        "function add(x:number):number{return x+1;} console.log(add(41));",
    )
    .unwrap();
    assert_eq!(success(dir.call(&["run", "app.ts", "--mode", "native"])), "42\n");
    assert_eq!(
        success(dir.call(&["compile", "app.ts", "--mode", "native", "-o", "out.wasm"])),
        ""
    );
    assert_eq!(success(dir.call(&["run", "out.wasm"])), "42\n");
    assert_eq!(
        success(dir.call(&["run", "app.ts", "--mode", "js"])),
        "42\n"
    );
    fs::write(
        dir.0.join("dynamic.ts"),
        "const m = new Map<string,number>(); m.set('answer',42); console.log(m.get('answer'));",
    )
    .unwrap();
    assert!(!dir.call(&["run", "dynamic.ts", "--mode", "native"]).status.success());
    assert_eq!(
        success(dir.call(&["run", "dynamic.ts", "--mode", "js"])),
        "42\n"
    );
    // TypeScript is checked with TypeScript 7 by default.
    assert_eq!(success(dir.call(&["run", "dynamic.ts"])), "42\n");
    fs::write(
        dir.0.join("bad.ts"),
        "const n:number='wrong'; console.log(n);",
    )
    .unwrap();
    let previous = fs::read(dir.0.join("out.wasm")).unwrap();
    for mode in ["native", "js"] {
        assert!(
            !dir.call(&["compile", "bad.ts", "--mode", mode, "-o", "out.wasm"])
                .status
                .success()
        );
    }
    assert_eq!(fs::read(dir.0.join("out.wasm")).unwrap(), previous);
    assert!(
        !dir.call(&["compile", "app.ts", "-o", "app.ts"])
            .status
            .success()
    );
}

#[test]
fn compile_does_not_execute_and_runtime_failure_preserves_output() {
    let dir = Directory::new();
    fs::write(
        dir.0.join("throw.js"),
        "console.log('before'); throw new Error('intentional');",
    )
    .unwrap();
    assert_eq!(success(dir.call(&["compile", "--wasm", "throw.js"])), "");
    let output = dir.call(&["run", "throw.wasm"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).starts_with("before\n"));
    fs::write(dir.0.join("loop.js"), "while(true){}").unwrap();
    assert!(
        !dir.call(&["run", "loop.js", "--fuel", "1000"])
            .status
            .success()
    );
    fs::write(dir.0.join("bad.wasm"), b"not wasm").unwrap();
    assert!(!dir.call(&["run", "bad.wasm"]).status.success());
}

#[test]
fn checked_typescript_repl_retains_state_and_recovers_after_a_type_error() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_offscript"))
        .args(["repl", "--lang", "ts"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"let n: number = 40;\nn += 2;\nlet bad: number = 'no';\n\
                     interface Array<T> { index: string }\nn;\n.reset\n\
                     const idx: number | undefined = 'a'.match(/a/)?.index;\nidx;\n.exit\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success()); // Batch input reports that a cell failed.
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "42\n42\n0\n",
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(errors.contains("not assignable"), "{errors}");
    assert!(errors.contains("RegExpMatchArray"), "{errors}");
}

#[test]
fn checked_http_declarations_accept_an_async_handler_and_reject_bad_calls() {
    offscript::checked_javascript("serve(async (request: Request): Promise<Response> => { const url = new URL(request.url); await new Promise<void>(resolve => setTimeout(resolve, 1)); return Response.json({path:url.pathname}); });",true).unwrap();
    assert!(offscript::checked_javascript("serve(() => 42);", true).is_err());
}

#[cfg(feature = "http")]
struct CliServer(std::process::Child);

#[cfg(feature = "http")]
impl Drop for CliServer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(feature = "http")]
#[test]
fn serve_checked_typescript_and_precompiled_http_wasm() {
    use std::{
        io::{BufRead, BufReader, Read},
        net::TcpStream,
        time::Duration,
    };
    let dir = Directory::new();
    fs::write(
        dir.0.join("http.ts"),
        include_str!("fixtures/http-modules/main.ts"),
    )
    .unwrap();
    for (path, source) in [
        (
            "handler.ts",
            include_str!("fixtures/http-modules/handler.ts"),
        ),
        (
            "response.ts",
            include_str!("fixtures/http-modules/response.ts"),
        ),
        (
            "timing.ts",
            include_str!("fixtures/http-modules/timing.ts"),
        ),
    ] {
        fs::write(dir.0.join(path), source).unwrap();
    }
    // No silent fallback from the native subset.
    assert!(!dir.call(&["serve", "http.ts", "--mode", "native"]).status.success());
    assert_eq!(
        success(dir.call(&["compile", "--wasm", "http.ts", "--runtime", "http"])),
        ""
    );
    assert!(!dir.call(&["run", "http.wasm"]).status.success());
    // A standalone executable (the default) takes serve's options.
    success(dir.call(&["compile", "http.ts", "--runtime", "http", "-o", "http-app"]));
    // An ES module program, with no --mode or --module.
    fs::write(dir.0.join("greeting.js"), "export function greeting(path) { return { hello: 'world', path }; }\n").unwrap();
    fs::write(dir.0.join("http.mjs"), "import { greeting } from './greeting.js';\n\
        serve(async (request) => Response.json(greeting(new URL(request.url).pathname)));\n").unwrap();
    assert!(success(Command::new(dir.0.join("http-app")).arg("--help").output().unwrap()).contains("--listen"));
    let offscript = PathBuf::from(env!("CARGO_BIN_EXE_offscript"));
    for (program, args) in [
        (&offscript, vec!["serve", "http.ts"]),
        (&offscript, vec!["serve", "http.ts", "--mode", "js"]),
        (&offscript, vec!["serve", "http.mjs"]),
        (&offscript, vec!["serve", "http.wasm"]),
        (&dir.0.join("http-app"), vec![]),
    ] {
        let mut server = CliServer(
            Command::new(program)
                .current_dir(&dir.0)
                .args(args)
                .args(["--listen", "127.0.0.1:0", "--workers", "2", "--memory-details"])
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let stderr = server.0.stderr.take().unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut errors = String::new();
            for line in BufReader::new(stderr).lines() {
                let line = line.unwrap();
                if let Some(rest) = line.strip_prefix("Listening on http://") {
                    send.send(Ok(rest.split_whitespace().next().unwrap().to_owned()))
                        .unwrap();
                    return;
                }
                errors.push_str(&line);
            }
            let _ = send.send(Err(errors));
        });
        let address = receive
            .recv_timeout(Duration::from_secs(60))
            .expect("server startup timeout")
            .unwrap();
        reader.join().unwrap();
        for level in ["light", "full"] {
            let mut socket = TcpStream::connect(&address).unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            write!(socket, "POST /__offscript/diagnostics/trim?level={level} HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            let mut response = String::new();
            socket.read_to_string(&mut response).unwrap();
            assert!(response.starts_with("HTTP/1.1 200"), "{response}");
            for field in ["gc_heap_bytes", "linear_memory_bytes", "cache_bytes", "resident_before_bytes", "allocator"] {
                assert!(response.contains(field), "{field} missing: {response}");
            }
        }
        for path in ["/first", "/second"] {
            let mut socket = TcpStream::connect(&address).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            write!(
                socket,
                "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            let mut response = String::new();
            socket.read_to_string(&mut response).unwrap();
            assert!(response.starts_with("HTTP/1.1 200"), "{response}");
            assert!(
                response.contains(&format!("{{\"hello\":\"world\",\"path\":\"{path}\"}}")),
                "{response}"
            );
        }
    }
}

#[test]
fn modules_compile_to_self_contained_wasm_and_cannot_overwrite_dependencies() {
    let dir = Directory::new();
    fs::write(
        dir.0.join("main.ts"),
        "import {answer} from './answer.ts'; console.log(answer);",
    )
    .unwrap();
    let dependency = "export const answer:number=42;";
    fs::write(dir.0.join("answer.ts"), dependency).unwrap();
    assert_eq!(success(dir.call(&["run", "main.ts"])), "42\n");
    let rejected = dir.call(&["run", "main.ts", "--mode", "native"]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("omit --mode native"));
    assert!(
        !dir.call(&["compile", "main.ts", "--mode", "js", "-o", "answer.ts"])
            .status
            .success()
    );
    assert_eq!(
        fs::read_to_string(dir.0.join("answer.ts")).unwrap(),
        dependency
    );
    assert_eq!(
        success(dir.call(&["compile", "main.ts", "--wasm"])),
        ""
    );
    fs::remove_file(dir.0.join("main.ts")).unwrap();
    fs::remove_file(dir.0.join("answer.ts")).unwrap();
    assert_eq!(success(dir.call(&["run", "main.wasm"])), "42\n");
}

#[test]
fn run_loads_es_module_graphs_as_linked_units() {
    let dir = Directory::new();
    let file = |name: &str, source: &str| fs::write(dir.0.join(name), source).unwrap();
    file("dep.mjs", "export let n = 1;\nexport function inc() { n++; }\nimport { fromMain } from './main.mjs';\nexport const readMain = () => fromMain;\n");
    file("data.json", "{\"x\": [1, 2]}");
    file(
        "main.mjs",
        "import { n, inc, readMain } from './dep.mjs';\nimport * as ns from './dep.mjs';\nexport const fromMain = 'main';\ninc();\nconst json = await import('./data.json', { with: { type: 'json' } });\nconsole.log(n, ns.n, readMain(), json.default.x.length, import.meta.url.startsWith('file:///'));\n",
    );
    assert_eq!(success(dir.call(&["run", "main.mjs"])), "2 2 main 2 true\n");
    // --module treats a .js file as a module; scripts may link too.
    file("leaf.mjs", "export const n = 1;\n");
    file("app.js", "import { n } from './leaf.mjs';\nconsole.log(n);\n");
    assert_eq!(success(dir.call(&["run", "app.js", "--module"])), "1\n");
    file("script.js", "console.log(typeof eval('1 + 1'));\n");
    assert_eq!(success(dir.call(&["run", "script.js", "--link", "runtime"])), "number\n");
    // A dependency's syntax error names the file; an unresolvable import and
    // an uncaught exception fail the run.
    file("bad.mjs", "let = ;\n");
    file("err.mjs", "import './bad.mjs';\n");
    let output = dir.call(&["run", "err.mjs"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("bad.mjs"));
    file("missing.mjs", "import { nothing } from './dep.mjs';\n");
    assert!(!dir.call(&["run", "missing.mjs"]).status.success());
}

#[test]
fn module_live_bindings_across_tiers() {
    // A native distribution must not have a world-writable ancestor such
    // as /tmp. Use the same private build directory as the package tests.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target")
        .join(format!("tiered-module-test-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let dir = Directory(root);
    fs::create_dir(dir.0.join("tiered-modules")).unwrap();
    for (path, source) in [
        ("tiered-modules.mjs", include_str!("js/tiered-modules.mjs")),
        ("tiered-modules/read.mjs", include_str!("js/tiered-modules/read.mjs")),
        ("tiered-modules/reexport.mjs", include_str!("js/tiered-modules/reexport.mjs")),
        ("tiered-modules/sibling.mjs", include_str!("js/tiered-modules/sibling.mjs")),
    ] {
        fs::write(dir.0.join(path), source).unwrap();
    }
    // A package built for the normal feedback layout can serve finite
    // thresholds. Interpreter-only mode needs its own runtime manifest.
    #[cfg(unix)]
    success(Command::new(env!("CARGO_BIN_EXE_offscript"))
        .current_dir(&dir.0)
        .env("OFFSCRIPT_CACHE_DIR", dir.0.join("cache"))
        .env_remove("OFFSCRIPT_TIER_THRESHOLD")
        .args(["precompile", "--out", "package", "--config", "cli", "--runtime", "script", "--target", "baseline"])
        .output().unwrap());
    for (policy, threshold, enabled) in [
        ("--lazy", None, "1"), ("--tiered", Some("inf"), "1"),
        ("--tiered", Some("2"), "1"), ("--tiered", Some("2"), "1"),
        ("--tiered", Some("2"), "0"),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_offscript"));
        command.current_dir(&dir.0)
            .env("OFFSCRIPT_PRECOMPILED_DIR", dir.0.join("package"))
            .env("OFFSCRIPT_CACHE_DIR", dir.0.join("cache"))
            .env("OFFSCRIPT_TIER_ASYNC", "0")
            .env("OFFSCRIPT_TIERED_MODULES", enabled)
            .env_remove("OFFSCRIPT_TIER_THRESHOLD")
            .args(["run", policy, "tiered-modules.mjs"]);
        if let Some(threshold) = threshold {
            command.env("OFFSCRIPT_TIER_THRESHOLD", threshold);
        }
        assert_eq!(success(command.output().unwrap()), include_str!("js/tiered-modules.stdout"));
    }
}

#[test]
fn module_import_write_has_the_same_stack_in_every_tier() {
    let dir = Directory::new();
    fs::create_dir(dir.0.join("revtiermod-stack-tiers")).unwrap();
    fs::write(dir.0.join("revtiermod-stack-tiers.mjs"), include_str!("js/revtiermod-stack-tiers.mjs")).unwrap();
    fs::write(dir.0.join("revtiermod-stack-tiers/dep.mjs"), include_str!("js/revtiermod-stack-tiers/dep.mjs")).unwrap();
    let expected = include_str!("js/revtiermod-stack-tiers.stdout");
    for (policy, threshold) in [("", None), ("--link", None), ("--lazy", None), ("--tiered", Some("inf")), ("--tiered", Some("2"))] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_offscript"));
        command.current_dir(&dir.0)
            .env("OFFSCRIPT_CACHE_DIR", dir.0.join("cache"))
            .env("OFFSCRIPT_TIERED_MODULES", "1")
            .env("OFFSCRIPT_TIER_ASYNC", "0")
            .env_remove("OFFSCRIPT_TIER_THRESHOLD")
            .arg("run");
        if policy == "--link" { command.args(["--link", "runtime"]); }
        else if !policy.is_empty() { command.arg(policy); }
        if let Some(threshold) = threshold { command.env("OFFSCRIPT_TIER_THRESHOLD", threshold); }
        let output = success(command.arg("revtiermod-stack-tiers.mjs").output().unwrap());
        if policy.is_empty() {
            // The default starts at the interpreted function entry.
            assert_eq!(output, expected.replace("dep.mjs:2:50", "dep.mjs:2:8"));
        } else if threshold.is_none() {
            assert_eq!(output, expected, "{policy}");
        } else {
            // Interpreter function-entry columns already differ from native
            // call-site columns in classic scripts. Assert every other byte.
            let actual: Vec<_> = output.lines().filter(|line| !line.contains(" readLate ")).collect();
            let expected: Vec<_> = expected.lines().filter(|line| !line.contains(" readLate ")).collect();
            assert_eq!(actual, expected, "{policy} {threshold:?}");
        }
    }
}

/// Reads tried in promoted bodies (`OFFSCRIPT_HOT_READS=1`) behave like the
/// runtime's own, whatever replaces the objects they were learned from.
#[test]
fn hot_read_guards_match_the_runtime_reads() {
    let dir = Directory::new();
    fs::write(dir.0.join("hot-read-guards.mjs"), include_str!("js/hot-read-guards.js")).unwrap();
    for flag in [None, Some("1")] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_offscript"));
        command.current_dir(&dir.0)
            // Both runs share it, so the flag must be part of the cache keys.
            .env("OFFSCRIPT_CACHE_DIR", dir.0.join("cache"))
            .env("OFFSCRIPT_TIERED_MODULES", "1")
            .env("OFFSCRIPT_TIER_ASYNC", "0")
            .env("OFFSCRIPT_TIER_THRESHOLD", "2")
            .env("OFFSCRIPT_TIER_STATS", "1")
            .env_remove("OFFSCRIPT_HOT_READS");
        if let Some(flag) = flag { command.env("OFFSCRIPT_HOT_READS", flag); }
        let output = command.args(["run", "--tiered", "hot-read-guards.mjs"]).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(success(output), include_str!("js/hot-read-guards.stdout"), "{flag:?}");
        assert_eq!(stderr.contains("offscript-hot-reads:"), flag.is_some(), "{stderr}");
    }
}

#[test]
fn guarded_rows_build_only_private_buffers_by_default() {
    let dir = Directory::new();
    fs::write(dir.0.join("rows.mjs"), include_str!("js/string-bulk-builders.js")).unwrap();
    // Use one cache so a wrong key also fails the rewrite assertions.
    for mode in [Some("0"), None, Some("1")] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_offscript"));
        cmd.current_dir(&dir.0)
            .env("OFFSCRIPT_CACHE_DIR", dir.0.join("cache"))
            .env("OFFSCRIPT_TIERED_MODULES", "1")
            .env("OFFSCRIPT_TIER_ASYNC", "0")
            .env("OFFSCRIPT_TIER_THRESHOLD", "2")
            .env("OFFSCRIPT_STRING_OPT_STATS", "1")
            .env_remove("OFFSCRIPT_STRING_OPT");
        if let Some(value) = mode { cmd.env("OFFSCRIPT_STRING_OPT", value); }
        let output = cmd.args(["run", "--tiered", "rows.mjs"]).output().unwrap();
        let log = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(success(output), include_str!("js/string-bulk-builders.stdout"));
        let rewrote = |name: &str| log.lines().any(|line| line.starts_with("offscript-string-opt:") && line.contains(name));
        assert_eq!(rewrote("exportRows"), mode != Some("0"), "{log}");
        assert_eq!(rewrote("quiet"), mode == Some("1"), "{log}");
    }
}

/// Reads under a shared layout guard (`OFFSCRIPT_SHAPE_OPT=1`) behave like
/// the runtime's own, alone and with the passes that expand what it leaves.
#[test]
fn shape_layout_guards_match_the_runtime_reads() {
    let dir = Directory::new();
    fs::write(dir.0.join("shape-layouts.mjs"), include_str!("js/shape-layouts.js")).unwrap();
    fs::write(dir.0.join("hot-read-guards.mjs"), include_str!("js/hot-read-guards.js")).unwrap();
    for (shape, hot) in [("0", "0"), ("1", "0"), ("1", "1")] {
        for (file, expected) in [
            ("shape-layouts.mjs", include_str!("js/shape-layouts.stdout")),
            ("hot-read-guards.mjs", include_str!("js/hot-read-guards.stdout")),
        ] {
            let output = Command::new(env!("CARGO_BIN_EXE_offscript")).current_dir(&dir.0)
                // Every run shares it, so the flags must be part of the cache keys.
                .env("OFFSCRIPT_CACHE_DIR", dir.0.join("cache"))
                .env("OFFSCRIPT_TIERED_MODULES", "1")
                .env("OFFSCRIPT_TIER_ASYNC", "0")
                .env("OFFSCRIPT_TIER_THRESHOLD", "2")
                .env("OFFSCRIPT_TIER_STATS", "1")
                .env("OFFSCRIPT_SHAPE_OPT", shape)
                .env("OFFSCRIPT_HOT_READS", hot)
                .args(["run", "--tiered", file]).output().unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
            assert_eq!(success(output), expected, "{file} shape {shape} hot {hot}");
            assert_eq!(stderr.contains("offscript-shape-layouts:"), shape == "1", "{file}: {stderr}");
        }
    }
}

#[test]
fn symbol_flags_match_generic_properties() {
    let dir = Directory::new();
    fs::write(dir.0.join("flags.mjs"), include_str!("js/symbol-flags.js")).unwrap();
    fs::write(dir.0.join("main.mjs"), "import { early } from './user.mjs';\n\
        export function test(state) { return state[kState] & (kOne | kTwo | kFour); }\n\
        export const kState = Symbol('state'), kOne = 1 << 0, kTwo = 1 << 1, kFour = 1 << 2;\n\
        const late = [];\n\
        for (let i = 0; i < 20; i++) late.push(test({ [kState]: 13 }));\n\
        console.log(early, [...new Set(late)].join());\n").unwrap();
    fs::write(dir.0.join("user.mjs"), "import { test } from './main.mjs';\n\
        const seen = new Set();\n\
        for (let i = 0; i < 20; i++) {\n\
          try { seen.add(test({})); } catch (error) { seen.add(error.name + ' ' + /k[A-Z]\\w+/.exec(error.message)[0]); }\n\
        }\n\
        export const early = [...seen].join();\n").unwrap();
    for flag in [None, Some("0")] {
        for (file, expected) in [
            ("flags.mjs", include_str!("js/symbol-flags.stdout")),
            ("main.mjs", "ReferenceError kState 5\n"),
        ] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_offscript"));
            command.current_dir(&dir.0)
                // Every run shares it, so the flag must be part of the cache keys.
                .env("OFFSCRIPT_CACHE_DIR", dir.0.join("cache"))
                .env("OFFSCRIPT_TIERED_MODULES", "1")
                .env("OFFSCRIPT_TIER_ASYNC", "0")
                .env("OFFSCRIPT_TIER_THRESHOLD", "2")
                .env("OFFSCRIPT_TIER_STATS", "1")
                .env_remove("OFFSCRIPT_SYMBOL_FLAGS");
            if let Some(flag) = flag { command.env("OFFSCRIPT_SYMBOL_FLAGS", flag); }
            let output = command.args(["run", "--tiered", file]).output().unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
            assert_eq!(success(output), expected, "{file} {flag:?}");
            assert_eq!(stderr.contains("offscript-symbol-flags:"), flag.is_none(), "{file} {flag:?}: {stderr}");
        }
    }
}

#[cfg(feature = "adaptive-codegen")]
#[test]
fn observed_native_calls_keep_the_scalar_fallback() {
    let dir = Directory::new();
    fs::write(dir.0.join("calls.mjs"), concat!(
        "function makeSloppy() { return new Function('return this === globalThis'); }\n",
        include_str!("js/native-feedback-calls.js")
    )).unwrap();
    for enabled in ["0", "1"] {
        let out = Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .env("OFFSCRIPT_CACHE_DIR", dir.0.join("cache"))
            .env("OFFSCRIPT_TIERED_MODULES", "1")
            .env("OFFSCRIPT_TIER_ASYNC", "0")
            .env("OFFSCRIPT_TIER_THRESHOLD", "2")
            .env("OFFSCRIPT_TIER_STATS", "1")
            .env("OFFSCRIPT_DIRECT_CALLS", "1")
            .env("OFFSCRIPT_NATIVE_FEEDBACK", enabled)
            .args(["run", "--tiered", "calls.mjs"])
            .output().unwrap();
        let log = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(success(out), include_str!("js/native-feedback-calls.stdout"));
        let native = log.lines().filter_map(|l| l.strip_prefix("offscript-direct-calls: "))
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()["native"].as_u64().unwrap())
            .sum::<u64>();
        assert_eq!(native > 0, enabled == "1", "{log}");
    }
}

#[test]
fn compile_bundles_es_module_graphs_into_one_whole_module() {
    let dir = Directory::new();
    let file = |name: &str, source: &str| fs::write(dir.0.join(name), source).unwrap();
    fs::create_dir(dir.0.join("lib")).unwrap();
    file("lib/dep.mjs", "export let n = 1;\nexport function inc() { n++; }\nimport { fromMain } from '../main.mjs';\nexport const readMain = () => fromMain;\n");
    file("lib/later.mjs", "export const later = 'later';\n");
    file("data.json", "{\"x\": [1, 2]}");
    file(
        "main.mjs",
        "import { n, inc, readMain } from './lib/dep.mjs';\nimport * as ns from './lib/dep.mjs';\nexport const fromMain = 'main';\ninc();\nconst json = await import('./data.json', { with: { type: 'json' } });\nconst computed = await import('./lib/' + 'later.mjs');\nlet unbundled = 'none';\ntry { await import('./' + 'missing.mjs'); } catch (e) { unbundled = e.constructor.name; }\nconsole.log(n, ns.n, readMain(), json.default.x.length, computed.later, unbundled, import.meta.url.endsWith('/main.mjs'));\n",
    );
    // lib/later.mjs is reached only by a computed import(): bundle it with
    // a literal one elsewhere.
    file("keep.mjs", "import('./lib/later.mjs');\n");
    file("entry.mjs", "import './keep.mjs';\nimport './main.mjs';\n");
    success(dir.call(&["compile", "entry.mjs", "-o", "bundle.wasm"]));
    // A linked bundle embeds the sources, which the runtime compiles.
    success(dir.call(&["compile", "entry.mjs", "--link", "runtime", "-o", "linked.wasm"]));
    let moved = dir.0.join("moved.wasm");
    fs::rename(dir.0.join("bundle.wasm"), &moved).unwrap();
    fs::remove_file(dir.0.join("lib/dep.mjs")).unwrap();
    // Neither reads the sources again.
    assert_eq!(success(dir.call(&["run", "moved.wasm"])), "2 2 main 2 later TypeError true\n");
    assert_eq!(success(dir.call(&["run", "linked.wasm"])), "2 2 main 2 later TypeError true\n");
    // run --link whole bundles too; an unresolvable static import is a
    // compile error naming the file.
    file("lib/dep.mjs", "export let n = 1;\nexport function inc() { n++; }\nimport { fromMain } from '../main.mjs';\nexport const readMain = () => fromMain;\n");
    assert_eq!(success(dir.call(&["run", "entry.mjs", "--link", "whole"])), "2 2 main 2 later TypeError true\n");
    file("broken.mjs", "import './nope.mjs';\n");
    let output = dir.call(&["compile", "broken.mjs"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("broken.mjs"));
}

#[test]
fn run_links_scripts_by_default_and_whole_on_request() {
    let dir = Directory::new();
    fs::write(
        dir.0.join("app.js"),
        "var t = 0; for (var i = 0; i < 10; i++) t += i; console.log(t, typeof eval, eval('t * 2'));\n",
    )
    .unwrap();
    fs::write(dir.0.join("plain.js"), "console.log([1, 2, 3].map(x => x * 2).join());\n").unwrap();
    let run = |args: &[&str], cache: &std::path::Path| {
        Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .env("OFFSCRIPT_CACHE_DIR", cache)
            .args(args)
            .output()
            .unwrap()
    };
    let cache = dir.0.join("cache");
    fs::create_dir(&cache).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&cache, fs::Permissions::from_mode(0o700)).unwrap();
    }
    // Linked by default: eval works, and the runtime lands in the cache.
    assert_eq!(success(run(&["run", "app.js"], &cache)), "45 function 90\n");
    assert!(fs::read_dir(cache.join("runtimes")).unwrap().count() > 0);
    assert_eq!(success(run(&["run", "app.js"], &cache)), "45 function 90\n");
    // Whole on request prints the same where whole modules can run it.
    assert_eq!(success(run(&["run", "plain.js", "--link", "whole"], &cache)), "2,4,6\n");
    assert_eq!(success(run(&["run", "plain.js"], &cache)), "2,4,6\n");
    // An unusable cache directory only costs the cache.
    assert_eq!(success(run(&["run", "plain.js"], &dir.0.join("missing/deeper"))), "2,4,6\n");
    // compile stays whole by default.
    success(run(&["compile", "plain.js", "-o", "plain.wasm"], &cache));
    assert_eq!(success(run(&["run", "plain.wasm"], &cache)), "2,4,6\n");
}

#[cfg(feature = "http")]
#[test]
fn http_modules_allow_async_iteration_inside_request_handlers() {
    let dir = Directory::new();
    fs::write(
        dir.0.join("values.ts"),
        "export async function* values(n: number) { yield n; yield await Promise.resolve(n + 1); }",
    ).unwrap();
    fs::write(dir.0.join("app.ts"), r#"
        import { values } from './values';
        export default { async fetch(request: Request) {
            let sum = 0;
            for await (const n of values(Number(await request.text()))) sum += n;
            return new Response(String(sum));
        } };
    "#).unwrap();
    let cli = std::path::Path::new(env!("CARGO_BIN_EXE_offscript"));
    let requests = [("POST", "/", "20"), ("POST", "/", "2")];
    for mode in ["runtime", "whole"] {
        assert_eq!(
            http_responses(&dir.0, cli, &["serve", "app.ts", "--link", mode], &requests),
            ["HTTP/1.1 200 OK 41", "HTTP/1.1 200 OK 5"]
        );
    }
}

#[test]
fn typescript_graphs_run_cycles_top_level_await_and_import_on_module_records() {
    let dir = Directory::new();
    fs::write(
        dir.0.join("main.ts"),
        "import {answer, read} from './other';\nimport * as ns from './other';\nexport const value: number = 1;\nconst later = await import('./later');\nconsole.log(read(), ns.answer(), later.word, import.meta.url.endsWith('/main.ts'));\n",
    )
    .unwrap();
    fs::write(
        dir.0.join("other.ts"),
        "import {value} from './main';\nexport function read(): number { return value; }\nexport function answer(): number { return value + 41; }\n",
    )
    .unwrap();
    fs::write(dir.0.join("later.ts"), "export const word: string = 'later';\n").unwrap();
    let offscript = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .env("OFFSCRIPT_CACHE_DIR", dir.0.join("cache"))
            .args(args)
            .output()
            .unwrap()
    };
    let expected = "1 42 later true\n";
    assert_eq!(success(offscript(&["run", "main.ts", "--mode", "js"])), expected);
    assert_eq!(success(offscript(&["run", "main.ts", "--mode", "js", "--link", "whole"])), expected);
    success(offscript(&["compile", "main.ts", "--mode", "js", "-o", "main.wasm"]));
    assert_eq!(success(offscript(&["run", "main.wasm"])), expected);
    // HTTP startup needs a synchronously evaluated module graph. Await in
    // handlers is supported, but top-level await is refused by name.
    #[cfg(feature = "http")]
    {
        let output = offscript(&["compile", "main.ts", "--mode", "js", "--runtime", "http", "-o", "server.wasm"]);
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("main.ts: HTTP modules do not yet support top-level await"), "{stderr}");
    }
}

#[test]
fn linked_typescript_hints_specialize_and_use_distinct_cached_units() {
    let dir = Directory::new();
    fs::write(dir.0.join("numeric.ts"), r#"
        function next(value: number): number { return value + 1; }
        function sum(n: number, end: number): number {
            let result = n;
            for (let i = 0; i < end; i++) result = next(result);
            return result;
        }
        console.log(sum(2, 4), sum("x" as any, 4));
    "#).unwrap();
    // Exercise both population orders: one variant must never read the other's
    // cached unit. Invalid static types still take the generic string path.
    for (order, cache_name) in [([false, true], "hints-first"), ([true, false], "plain-first")] {
        let cache = dir.0.join(cache_name);
        let run = |no_hints: bool| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_offscript"));
            command.current_dir(&dir.0)
                .env("OFFSCRIPT_CACHE_DIR", &cache)
                .env("OFFSCRIPT_LOAD_CPU", "1")
                .args(["run", "numeric.ts", "--mode", "js"]);
            if no_hints { command.arg("--no-type-hints"); }
            command.output().unwrap()
        };
        for no_hints in order {
            let output = run(no_hints);
            let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
            assert_eq!(success(output), "6 x1111\n");
            assert!(!stderr.contains("unit: loaded from the cache"), "{stderr}");
            if no_hints {
                assert!(!stderr.contains("type hints:"), "{stderr}");
            } else {
                let count = stderr.split("hinted_functions=").nth(1)
                    .and_then(|s| s.split_whitespace().next())
                    .and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
                assert!(count > 0, "linked run must apply guarded hints: {stderr}");
                assert!(stderr.contains("typed_functions=0 typed_calls=0"),
                    "linked units must not emit calls without typed dispatch: {stderr}");
            }
        }
        for no_hints in order {
            let output = run(no_hints);
            assert!(String::from_utf8_lossy(&output.stderr).contains("unit: loaded from the cache"),
                "{}", String::from_utf8_lossy(&output.stderr));
            assert_eq!(success(output), "6 x1111\n");
        }
        let units = fs::read_dir(cache.join("runtimes")).unwrap().filter(|entry| {
            let name = entry.as_ref().unwrap().file_name().to_string_lossy().into_owned();
            name.starts_with("unit-") && name.ends_with(".wasm")
        }).count();
        assert_eq!(units, 2);
        // Same emitted JS, different facts: key the actual table, not just
        // the presence of hints. Restore the source for the other order.
        let source = fs::read_to_string(dir.0.join("numeric.ts")).unwrap();
        fs::write(dir.0.join("numeric.ts"), source.replace(": number", ": any")).unwrap();
        let output = run(false);
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(success(output), "6 x1111\n");
        assert!(!stderr.contains("unit: loaded from the cache"), "{stderr}");
        assert!(stderr.contains("hinted_functions=0"), "{stderr}");
        assert!(String::from_utf8_lossy(&run(false).stderr).contains("unit: loaded from the cache"));
        fs::write(dir.0.join("numeric.ts"), source).unwrap();
    }
}

#[test]
fn linked_javascript_units_reload_without_compilation() {
    let dir = Directory::new();
    for extension in ["js", "mjs"] {
        let cache = dir.0.join(format!("cache-{extension}"));
        let name = format!("app.{extension}");
        fs::write(dir.0.join(&name), "function next(x) { return x + 1; } console.log(next(2));\n").unwrap();
        for warm in [false, true] {
            let output = Command::new(env!("CARGO_BIN_EXE_offscript"))
                .current_dir(&dir.0).env("OFFSCRIPT_CACHE_DIR", &cache)
                .env("OFFSCRIPT_LOAD_CPU", "1").env("OFFSCRIPT_TIMINGS", "1")
                .args(["run", "--link", "runtime", &name]).output().unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
            assert_eq!(success(output), "3\n");
            assert_eq!(stderr.contains("unit: loaded from the cache"), warm, "{name}: {stderr}");
            if warm {
                assert!(!stderr.contains("Wasmtime compile"), "{name}: {stderr}");
                assert!(!stderr.contains("[timings]   compile unit"), "{name}: {stderr}");
            } else {
                // A native-by-source hit bypasses the Wasm unit entirely.
                // Remove just that shortcut, preserving the native-by-Wasm
                // artifact, to prove the second visit restores the JS unit
                // without either frontend or Wasmtime compilation.
                for entry in fs::read_dir(cache.join("runtimes")).unwrap().flatten() {
                    let file = entry.file_name().to_string_lossy().into_owned();
                    if file.starts_with("unit-") && file.ends_with(".cwasm")
                        && file.split('-').any(|part| part.len() == 65 && part.starts_with('s')) {
                        fs::remove_file(entry.path()).unwrap();
                    }
                }
            }
        }
    }
}

#[test]
fn run_maps_cached_native_code_by_script_text() {
    let dir = Directory::new();
    let cache = dir.0.join("cache");
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .env("OFFSCRIPT_CACHE_DIR", &cache)
            .args(args)
            .output()
            .unwrap()
    };
    let script = "function twice(n) { return n * 2; }\nconsole.log(twice(21), String(twice).length, typeof eval('twice'));\n";
    fs::write(dir.0.join("app.js"), script).unwrap();
    let expected = format!("42 {} function\n", "function twice(n) { return n * 2; }".len());
    // The first run compiles and stores the unit and its native code; the
    // second maps the native code by the script's text, toString included.
    assert_eq!(success(run(&["run", "--link", "runtime", "app.js"])), expected);
    let stored = |suffix: &str| {
        fs::read_dir(cache.join("runtimes"))
            .unwrap()
            .filter(|entry| {
                let name = entry.as_ref().unwrap().file_name().into_string().unwrap();
                name.starts_with("unit-") && name.ends_with(suffix)
            })
            .count()
    };
    assert!(stored(".cwasm") >= 2 && stored(".wasm") == 1);
    assert_eq!(success(run(&["run", "--link", "runtime", "app.js"])), expected);
    // Another text is another entry.
    fs::write(dir.0.join("app.js"), script.replace("21", "4")).unwrap();
    assert_eq!(success(run(&["run", "--link", "runtime", "app.js"])), expected.replace("42", "8"));
    assert_eq!(stored(".wasm"), 2);
    // compile still compiles, and a compiled unit runs from its native code
    // (another process needs the embedded text for toString).
    success(run(&["compile", "app.js", "--link", "runtime", "--embed-source", "-o", "app.wasm"]));
    assert_eq!(success(run(&["run", "app.wasm"])), expected.replace("42", "8"));
    assert_eq!(success(run(&["run", "app.wasm"])), expected.replace("42", "8"));
}

#[test]
fn run_runs_several_scripts_as_a_page_of_cached_script_units() {
    let dir = Directory::new();
    let cache = dir.0.join("cache");
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .env("OFFSCRIPT_CACHE_DIR", &cache)
            .env("OFFSCRIPT_LOAD_TIMINGS", "1")
            .args(args)
            .output()
            .unwrap()
    };
    let write = |name: &str, text: &str| fs::write(dir.0.join(name), text).unwrap();
    let links = || {
        fs::read_dir(cache.join("runtimes"))
            .unwrap()
            .filter(|entry| entry.as_ref().unwrap().file_name().to_string_lossy().ends_with(".link"))
            .count()
    };
    let mapped = |output: &std::process::Output| {
        String::from_utf8_lossy(&output.stderr).matches("script unit: mapped from the cache").count()
    };
    // a.js is the largest script, so it is linked first on every page.
    write(
        "a.js",
        "// The page's library.\nvar shared = 'a';\nconsole.log('a', typeof fromB);\nfunction fromA() { return 'A'; }\nPromise.resolve().then(() => { console.log('a microtask'); });\n",
    );
    write("inline.js", "console.log('inline', fromA(), typeof fromB);\nvar fromInline = 'i';\n");
    write("b.js", "console.log('b', fromB(), shared);\nfunction fromB() { return 'B'; }\nthrow new Error('b fails');\n");
    write("c.js", "console.log('c', fromInline, typeof later, String(fromA));\nvar later = 1;\nlet lexical = 'c';\nsetTimeout(() => { console.log('timer', lexical); }, 0);\n");
    write("d.js", "let shared = 2;\nconsole.log('d is not run');\n");
    write("bad.js", "syntax error here(\n");
    // Each script declares its functions when it runs, an uncaught
    // exception (b's, d's conflicting declaration, bad's SyntaxError) is
    // reported and the next script still runs, and microtasks run after each
    // script (as does c's zero-delay timer: the runtime drains timers with
    // them).
    let expected = "a undefined\na microtask\ninline A undefined\nb B a\nerror encountered b fails\n\
                    error encountered SyntaxError: Expected a semicolon or an implicit semicolon after a statement, but found none at line 1, col 7\n\
                    c i undefined function fromA() { return 'A'; }\ntimer c\nerror encountered Duplicate global declaration\n";
    let page = ["run", "a.js", "--inline", "inline.js", "b.js", "bad.js", "c.js", "d.js"];
    for visit in 0..2 {
        let output = run(&page);
        assert!(!output.status.success());
        assert_eq!(String::from_utf8(output.stdout.clone()).unwrap(), expected);
        assert!(String::from_utf8_lossy(&output.stderr).contains("3 of the page's scripts threw"));
        // Every external script is its own unit: compiled on the first
        // visit, mapped from the cache on the next.
        assert_eq!(mapped(&output), if visit == 0 { 0 } else { 4 });
    }
    assert_eq!(links(), 4);
    // Another page with the same library reuses its unit and compiles only
    // its own script.
    write("e.js", "console.log('e', fromA(), shared);\n");
    let output = run(&["run", "a.js", "e.js"]);
    assert_eq!(success(output.clone()), "a undefined\na microtask\ne A a\n");
    assert_eq!((mapped(&output), links()), (1, 5));
    // A changed script is compiled again; the scripts linked before it are not.
    write("e.js", "console.log('e2', fromA());\n");
    let output = run(&["run", "a.js", "e.js"]);
    assert_eq!(success(output.clone()), "a undefined\na microtask\ne2 A\n");
    assert_eq!((mapped(&output), links()), (1, 6));
}

/// An inline script that names keys an earlier script created at run time
/// (a config from JSON.parse, computed keys) finds them as run-time names;
/// it was refused ("Dynamic compilation of this source is not supported").
#[test]
fn inline_scripts_read_keys_created_at_run_time() {
    let dir = Directory::new();
    let write = |name: &str, text: &str| fs::write(dir.0.join(name), text).unwrap();
    write(
        "data.js",
        "var config = JSON.parse('{\"apiKeyZz\": 7, \"nested\": {\"flagQq\": true}}');\n\
         var counts = {}; 'aZz bZz'.split(' ').forEach(function (w, i) { counts[w] = i + 1; });\n\
         globalThis['glob' + 'Zz'] = 5;\n",
    );
    write(
        "inline.js",
        "config.apiKeyZz += 1; counts.bZz = 10;\n\
         console.log(config.apiKeyZz, config.nested.flagQq, 'apiKeyZz' in config, Object.keys(config).join(), JSON.stringify(counts), globZz);\n",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_offscript"))
        .current_dir(&dir.0)
        .env("OFFSCRIPT_CACHE_DIR", dir.0.join("cache"))
        .args(["run", "data.js", "--inline", "inline.js"])
        .output()
        .unwrap();
    assert_eq!(success(output), "8 true true apiKeyZz,nested {\"aZz\":1,\"bZz\":10} 5\n");
}

#[test]
fn error_stacks_of_pages_and_bundled_module_graphs() {
    let dir = Directory::new();
    let file = |name: &str, source: &str| fs::write(dir.0.join(name), source).unwrap();
    let cache = dir.0.join("cache");
    fs::create_dir(&cache).unwrap();
    // A page of several cached script units: each frame names its own
    // script and the line and column of its call, on the first visit and on
    // the cached one. (A frame whose call Cranelift inlined from a function
    // placed before it in the module used to panic computing its offset.)
    file("a.js", "function fromA() {\n  return new Error('a').stack;\n}\n");
    file("b.js", "function inB() {\n  return fromA();\n}\nconsole.log(inB());\nfunction thrower() { throw new Error('b fails'); }\nthrower();\n");
    let canonical = fs::canonicalize(&dir.0).unwrap();
    for _ in 0..2 {
        let output = Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .env("OFFSCRIPT_CACHE_DIR", &cache)
            .args(["run", "a.js", "b.js"])
            .output()
            .unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stderr.contains("panicked"), "{stderr}");
        assert!(stdout.starts_with(&format!("Error: a\n    at fromA ({}:2:10)\n    at inB ({}:2:10)\n",
            canonical.join("a.js").display(), canonical.join("b.js").display())), "{stdout}");
        assert!(stdout.contains("error encountered b fails"), "{stdout}");
    }
    // A module graph bundled into one whole module, the runtime inside it.
    file("m2.mjs", "export function f() {\n  return new Error('m').stack;\n}\n");
    file("main.mjs", "import { f } from './m2.mjs';\nfunction g() { return f(); }\nconsole.log(g());\nnew Promise(() => { throw new TypeError('bundled'); });\n");
    success(dir.call(&["compile", "main.mjs", "-o", "bundle.wasm"]));
    let output = dir.call(&["run", "bundle.wasm"]);
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(!String::from_utf8_lossy(&output.stderr).contains("panicked"));
    assert!(stdout.starts_with("Error: m\n    at f (") && stdout.contains("\n    at g ("), "{stdout}");
}

#[test]
fn whole_module_stack_reports_a_numeric_return_once() {
    let dir = Directory::new();
    let script = "revcallfb2-duplicate-frame.js";
    fs::write(dir.0.join(script), include_str!("js/revcallfb2-duplicate-frame.js")).unwrap();
    let stdout = success(dir.call(&["run", script, "--link", "whole"]));
    assert_eq!(stdout, include_str!("js/revcallfb2-duplicate-frame.stdout"));
}

#[test]
fn error_stacks_through_module_graphs() {
    let dir = Directory::new();
    let file = |name: &str, source: &str| fs::write(dir.0.join(name), source).unwrap();
    let cache = dir.0.join("cache");
    fs::create_dir(&cache).unwrap();
    file("m2.mjs", "export function f() {\n  return new Error('m').stack;\n}\n");
    file("dyn.mjs", "export function h() {\n  return new Error('dyn').stack;\n}\n");
    file("bad.mjs", "function boom() {\n  throw new Error('eval');\n}\nboom();\n");
    file("main.mjs", "import { f } from './m2.mjs';\nfunction g() {\n  return f();\n}\nconsole.log(g());\nconst d = await import('./dyn.mjs');\nconsole.log(d.h());\ntry { await import('./bad.mjs'); } catch (e) { console.log(e.stack); }\n");
    let at = |name: &str| fs::canonicalize(dir.0.join(name)).unwrap().display().to_string();
    // Node prints these frames (and top-level ones, which Offscript
    // omits for scripts and modules alike) for the same graph.
    let positioned = format!("Error: m\n    at f ({}:2:10)\n    at g ({}:3:10)\nError: dyn\n    at h ({}:2:10)\nError: eval\n    at boom ({}:2:9)\n",
        at("m2.mjs"), at("main.mjs"), at("dyn.mjs"), at("bad.mjs"));
    // Each module as a linked unit, compiled and then mapped from the cache.
    for _ in 0..2 {
        let output = Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .env("OFFSCRIPT_CACHE_DIR", &cache)
            .args(["run", "main.mjs"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(output.stdout).unwrap(), positioned);
    }
    // One whole module: it carries the modules' names, and their text with
    // --embed-source; the loader's own frames are not shown.
    success(dir.call(&["compile", "main.mjs", "--embed-source", "-o", "embedded.wasm"]));
    assert_eq!(success(dir.call(&["run", "embedded.wasm"])), positioned);
    success(dir.call(&["compile", "main.mjs", "-o", "bundle.wasm"]));
    assert_eq!(success(dir.call(&["run", "bundle.wasm"])),
        format!("Error: m\n    at f ({})\n    at g ({})\nError: dyn\n    at h ({})\nError: eval\n    at boom ({})\n",
            at("m2.mjs"), at("main.mjs"), at("dyn.mjs"), at("bad.mjs")));
}

/// Module bindings as node sees them (node 24 prints the expected text):
/// live exports, a cycle's TDZ, namespaces, re-exports, default exports,
/// module-scope reads, writes and calls inside functions, direct eval,
/// global reads from module code, import.meta, import() and top-level
/// await; compiled, then from the module cache.
#[test]
fn module_bindings_match_node() {
    let dir = Directory::new();
    let cache = dir.0.join("cache");
    fs::create_dir(&cache).unwrap();
    let files: [(&str, &str); 6] = [
        ("lib.mjs", r#"export let counter = 0;
export function bump() { counter++; return counter; }
export const fixed = { value: 7, twice(v) { return v * 2; } };
export default function named() { return 'default fn'; }
let hidden = 10;
function helper(v) { return v + hidden; }
export function useHidden(v) { hidden += 1; return helper(v); }
export var later = 'before';
export function setLater(v) { later = v; }
export class Shape { area() { return 3; } }
"#),
        ("reexport.mjs", r#"export { counter as count, bump } from './lib.mjs';
export * from './lib.mjs';
export * as libns from './lib.mjs';
"#),
        ("cycle_a.mjs", r#"import { b, readA } from './cycle_b.mjs';
export let a = 'a-ready';
export function fromA() { return b; }
export function ownA() { return a; }
console.log('a sees', readA());
console.log('a owns', ownA(), ownA());
"#),
        ("cycle_b.mjs", r#"import { a, fromA, ownA } from './cycle_a.mjs';
export let b = 'b-ready';
export function readA() { return a; }
try { console.log('b reads a', a); } catch (e) { console.log('b TDZ', e.constructor.name); }
try { ownA(); } catch (e) { console.log('b own TDZ', e.constructor.name); }
try { console.log('b calls fromA', fromA()); } catch (e) { console.log('b fromA', e.constructor.name); }
"#),
        ("dyn.mjs", r#"export const loaded = 'dynamic ' + typeof import.meta.url;
"#),
        ("main.mjs", r#"import named, { counter, bump, fixed, useHidden, later, setLater, Shape } from './lib.mjs';
import * as ns from './lib.mjs';
import { count, libns } from './reexport.mjs';
import './cycle_a.mjs';
let local = 1;
const localConst = { p: 5, m(v) { return v + this.p; } };
function localFn(v) { return v + local; }
let reassigned = function (v) { return v; };
function loop() {
  let s = 0;
  for (let i = 0; i < 3; i++) { s += local; local += 1; s += localFn(i); s += localConst.p + localConst.m(i); s += reassigned(i); }
  return s;
}
console.log('loop', loop(), local);
reassigned = function (v) { return v * 100; };
console.log('reassigned', loop());
console.log('live', counter, bump(), counter, ns.counter, count, libns.counter);
console.log('fixed', fixed.value, fixed.twice(4), named(), ns.default === named);
console.log('hidden', useHidden(1), useHidden(1));
console.log('later', later); setLater('after'); console.log('later', later, ns.later);
console.log('class', new Shape().area(), ns.Shape === Shape);
console.log('ns keys', Object.keys(ns).join(','));
try { ns.counter = 5; } catch (e) { console.log('ns write', e.constructor.name); }
console.log('eval', eval('local + localConst.p'), eval('typeof localFn'), eval('counter'));
// Neither the read nor the declaration mentions a write: direct eval must
// exclude the entire module from the never-written binding optimization.
let evalOnly = 'before';
function readEvalOnly() { return evalOnly; }
console.log('eval write', readEvalOnly());
eval("evalOnly = 'top'");
console.log('eval write', readEvalOnly());
function nestedEvalWrite() { eval("evalOnly = 'nested'"); }
nestedEvalWrite();
console.log('eval write', readEvalOnly());
eval('var leaked = 1');
console.log('strict eval', typeof leaked);
globalThis.dynamicGlobal = 'g1';
function readGlobal() { return dynamicGlobal; }
console.log('global', readGlobal()); globalThis.dynamicGlobal = 'g2'; console.log('global', readGlobal());
try { (function () { return notDefinedAnywhere; })(); } catch (e) { console.log('undeclared', e.constructor.name); }
console.log('Math', Math.max(1, 2), typeof Object, typeof notDefinedAnywhere);
console.log('meta', typeof import.meta.url, import.meta.url.endsWith('main.mjs'));
const d = await import('./dyn.mjs');
console.log(d.loaded);
await null;
console.log('tla done', this === undefined);
"#),
    ];
    for (name, source) in files { fs::write(dir.0.join(name), source).unwrap(); }
    let expected = r#"b TDZ ReferenceError
b own TDZ ReferenceError
b calls fromA b-ready
a sees a-ready
a owns a-ready a-ready
loop 54 4
reassigned 369
live 0 1 1 1 1 1
fixed 7 8 default fn true
hidden 12 13
later before
later after after
class 3 true
ns keys Shape,bump,counter,default,fixed,later,setLater,useHidden
ns write TypeError
eval 12 function 1
eval write before
eval write top
eval write nested
strict eval undefined
global g1
global g2
undeclared ReferenceError
Math 2 function undefined
meta string true
dynamic string
tla done true
"#;
    for _ in 0..2 {
        let output = Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .env("OFFSCRIPT_CACHE_DIR", &cache)
            .args(["run", "main.mjs"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
    }
}

/// Module-scope bindings read and written from functions through their
/// cached sites (src/module_sites.rs), as node 24 prints: TDZ reads and
/// writes before and after initialization, const and import writes, live
/// import reads, shadowing at several depths, generators, async functions,
/// reassigned callees, and never-written bindings (kept per record: one
/// text under two URLs); compiled, then from the module cache.
#[test]
fn module_variable_sites_match_node() {
    let dir = Directory::new();
    let cache = dir.0.join("cache");
    fs::create_dir(&cache).unwrap();
    fs::create_dir(dir.0.join("sub")).unwrap();
    let files: [(&str, &str); 5] = [
        ("eval.mjs", r#"export let evalBinding = 'before';
export function readEvalBinding() { return evalBinding; }
export function changeEvalBinding() { eval("evalBinding = 'after'"); }
"#),
        ("dep.mjs", r#"export let live = 1;
export const fixedConst = 5;
export function setLive(v) { live = v; }
"#),
        ("same.mjs", r#"const tag = import.meta.url.endsWith('/sub/same.mjs') ? 'sub' : 'top';
let hits = 0;
export function who() { hits++; return tag + ':' + hits; }
"#),
        ("sub/same.mjs", r#"const tag = import.meta.url.endsWith('/sub/same.mjs') ? 'sub' : 'top';
let hits = 0;
export function who() { hits++; return tag + ':' + hits; }
"#),
        ("main.mjs", r#"import { live, fixedConst, setLive } from './dep.mjs';
import { evalBinding, readEvalBinding, changeEvalBinding } from './eval.mjs';
import * as evalNs from './eval.mjs';
console.log('nested eval', readEvalBinding(), evalBinding, evalNs.evalBinding);
changeEvalBinding();
console.log('nested eval', readEvalBinding(), evalBinding, evalNs.evalBinding);
import * as dep from './dep.mjs';
function readLater() { return later; }
function writeLater(v) { later = v; }
for (let i = 0; i < 3; i++) {
  try { console.log('tdz read', readLater()); } catch (e) { console.log('tdz read', e.constructor.name); }
  try { writeLater(i); console.log('tdz write ok'); } catch (e) { console.log('tdz write', e.constructor.name); }
}
let later = 'init';
for (let i = 0; i < 3; i++) console.log('after', readLater());
writeLater('w'); console.log('written', later);
const k = 1;
function writeConst() { k = 2; }
for (let i = 0; i < 2; i++) { try { writeConst(); } catch (e) { console.log('const write', e.constructor.name, k); } }
function writeImport() { live = 9; }
for (let i = 0; i < 2; i++) { try { writeImport(); } catch (e) { console.log('import write', e.constructor.name, live); } }
function readImport() { return live + fixedConst; }
for (let i = 0; i < 3; i++) { setLive(i * 10); console.log('import read', readImport(), dep.live); }
class Point { constructor(x) { this.x = x; } }
function makePoint(v) { return new Point(v).x; }
console.log('class', makePoint(3), makePoint(4));
function readOuterClass() { return Own; }
class Own {
  static self = Own;
  static early = (() => {
    try { readOuterClass(); return 'missed TDZ'; }
    catch (e) { return e.constructor.name; }
  })();
}
console.log('class scopes', Own.early, Own.self === Own, readOuterClass() === Own);
let shadow = 'module';
function depths() {
  const out = [];
  for (let i = 0; i < 2; i++) {
    out.push(shadow);
    { let shadow = 'block' + i; out.push((() => shadow)()); }
    try { throw 'x'; } catch (shadow) { out.push(shadow); }
    out.push((function () { return shadow; })());
  }
  return out.join(',');
}
console.log('depths', depths(), depths());
function* gen() { let n = 0; while (n < 3) { yield shadow + n; shadow = 'g' + n; n++; } }
console.log('gen', [...gen()].join(','), shadow);
async function later2() { await null; return shadow + '!'; }
let counter = 0;
const inc = () => ++counter;
for (let i = 0; i < 5; i++) inc();
console.log('counter', counter, await later2());
let f = function () { return 'first'; };
function callF() { return f(); }
console.log('reassign', callF()); f = () => 'second'; console.log('reassign', callF());
function deep() { return (() => (() => (() => counter + k)())())(); }
console.log('deep', deep(), deep());
console.log('typeof', typeof later, typeof notDeclared, typeof Point);
import { who as whoA } from './same.mjs';
import { who as whoB } from './sub/same.mjs';
console.log('records', whoA(), whoB(), whoA(), whoB());
function readC() { return c; }
try { readC(); } catch (e) { console.log('const tdz', e.constructor.name); }
const c = 'c-ready';
console.log('const', readC(), readC());
function readV() { return v; }
console.log('var before', readV());
var v = 'v-ready';
console.log('var after', readV(), readV());
function readLoopVar() { return loopVar; }
for (let i = 0; i < 3; i++) {
  var loopVar = i;
  console.log('var loop', readLoopVar());
}
function readOfVar() { return ofVar; }
for (var ofVar of [1, 2, 3]) console.log('var of', readOfVar());
let u;
function readU() { return u; }
console.log('undefined', readU(), readU());
console.log('hoisted', early(), early());
function early() { return 'early'; }
"#),
    ];
    for (name, source) in files { fs::write(dir.0.join(name), source).unwrap(); }
    let expected = r#"nested eval before before before
nested eval after after after
tdz read ReferenceError
tdz write ReferenceError
tdz read ReferenceError
tdz write ReferenceError
tdz read ReferenceError
tdz write ReferenceError
after init
after init
after init
written w
const write TypeError 1
const write TypeError 1
import write TypeError 1
import write TypeError 1
import read 5 0
import read 15 10
import read 25 20
class 3 4
class scopes ReferenceError true true
depths module,block0,x,module,module,block1,x,module module,block0,x,module,module,block1,x,module
gen module0,g01,g12 g2
counter 5 g2!
reassign first
reassign second
deep 6 6
typeof string undefined function
records top:1 sub:1 top:2 sub:2
const tdz ReferenceError
const c-ready c-ready
var before undefined
var after v-ready v-ready
var loop 0
var loop 1
var loop 2
var of 1
var of 2
var of 3
undefined undefined undefined
hoisted early early
"#;
    for _ in 0..2 {
        let output = Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .env("OFFSCRIPT_CACHE_DIR", &cache)
            .args(["run", "main.mjs"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
    }
}

#[test]
fn module_units_are_cached_by_their_text() {
    let dir = Directory::new();
    let file = |name: &str, source: &str| fs::write(dir.0.join(name), source).unwrap();
    let cache = dir.0.join("cache");
    fs::create_dir(&cache).unwrap();
    fs::create_dir(dir.0.join("sub")).unwrap();
    let same = "export const url = import.meta.url;\nexport let count = 0;\nexport function bump() { count++; }\n";
    file("same.mjs", same);
    file("sub/same.mjs", same);
    file("dep.mjs", "export const dep = 'one';\n");
    file("main.mjs", "import * as a from './same.mjs';\nimport * as b from './sub/same.mjs';\nimport { dep } from './dep.mjs';\na.bump(); a.bump(); b.bump();\nconsole.log(a.url.endsWith('/same.mjs'), b.url.endsWith('/sub/same.mjs'), a.url !== b.url, a.count, b.count, dep);\nconst c = await import('./sub/same.mjs');\nconsole.log(c === b, c.count);\n");
    let run = || {
        let output = Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .env("OFFSCRIPT_CACHE_DIR", &cache)
            .env("OFFSCRIPT_TIMINGS", "1")
            .args(["run", "main.mjs"])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let compiled: Vec<String> = stderr.lines().filter_map(|line| line.strip_prefix("[timings] module unit compiled: "))
            .map(|key| key.rsplit('/').next().unwrap().to_owned()).collect();
        (String::from_utf8(output.stdout).unwrap(), compiled)
    };
    // One unit serves both URLs of the same text, each record with its own
    // import.meta and bindings, the same as node prints.
    let expected = "true true true 2 1 one\ntrue 1\n";
    let (stdout, mut compiled) = run();
    compiled.sort();
    assert_eq!(stdout, expected);
    assert_eq!(compiled, ["dep.mjs", "main.mjs", "same.mjs"]);
    // The next run compiles nothing.
    let (stdout, compiled) = run();
    assert_eq!(stdout, expected);
    assert!(compiled.is_empty(), "{compiled:?}");
    // An edited dependency is compiled again, alone.
    file("dep.mjs", "export const dep = 'two';\n");
    let (stdout, compiled) = run();
    assert_eq!(stdout, expected.replace("one", "two"));
    assert_eq!(compiled, ["dep.mjs"]);
    // A host whose module_cache() answers false (the CLI's does with
    // OFFSCRIPT_MODULE_CACHE=0) compiles every module on each run.
    // The eager loader bypasses module units, while the interpreter still
    // needs one unit per URL for its lazy function descriptors.
    let fresh = dir.0.join("uncached");
    fs::create_dir(&fresh).unwrap();
    for args in [&["run", "main.mjs"][..], &["run", "--link", "runtime", "main.mjs"][..]] {
        for _ in 0..2 {
            let output = Command::new(env!("CARGO_BIN_EXE_offscript"))
                .current_dir(&dir.0)
                .env("OFFSCRIPT_CACHE_DIR", &fresh)
                .env("OFFSCRIPT_MODULE_CACHE", "0")
                .env("OFFSCRIPT_TIMINGS", "1")
                .args(args).output().unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
            assert_eq!(success(output), expected.replace("one", "two"));
            if args.len() == 2 {
                assert_eq!(stderr.matches("[timings] module unit compiled: ").count(), 4, "{stderr}");
            } else {
                assert!(!stderr.contains("[timings] module unit "));
            }
        }
    }
    let records = fs::read_dir(fresh.join("runtimes")).map_or(0, |entries| entries
        .filter(|entry| entry.as_ref().unwrap().file_name().to_string_lossy().ends_with(".module")).count());
    assert_eq!(records, 0);
}

#[test]
fn a_cached_record_that_fails_to_link_is_recompiled_in_the_same_run() {
    let dir = Directory::new();
    let cache = dir.0.join("cache");
    fs::create_dir(&cache).unwrap();
    // Deferred functions, so the unit carries tier 0 bytecode to relocate.
    let mut source = String::new();
    for i in 0..40 { source.push_str(&format!("function f{i}(x) {{ return x + {i}; }}\n")); }
    source.push_str("var t = 0; for (var i = 0; i < 40; i++) t += this['f' + i](i); console.log(t);\n");
    fs::write(dir.0.join("app.js"), &source).unwrap();
    let run = || Command::new(env!("CARGO_BIN_EXE_offscript"))
        .current_dir(&dir.0).env("OFFSCRIPT_CACHE_DIR", &cache)
        .args(["run", "--tiered", "app.js"]).output().unwrap();
    assert_eq!(String::from_utf8(run().stdout).unwrap(), "1560\n");
    let runtimes = cache.join("runtimes");
    let named = |suffix: &str| fs::read_dir(&runtimes).unwrap().map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().contains("-independent-") && path.to_string_lossy().ends_with(suffix)).collect::<Vec<_>>();
    let (wasm, link) = (named(".wasm"), named(".lazy-link"));
    assert_eq!((wasm.len(), link.len()), (1, 1));
    // A relocation outside the data: the first relocation's address is made
    // negative in the record's Wasm (the cached files are 0600 and replaced
    // by rename, so write a new file over it the same way).
    let mut bytes = fs::read(&wasm[0]).unwrap();
    let name = b"offscript.tier0.link.v4";
    let at = bytes.windows(name.len()).position(|window| window == name).expect("relocation section") + name.len() + 8;
    bytes[at] = 0x7f;
    let replacement = runtimes.join("replacement.tmp");
    fs::write(&replacement, &bytes).unwrap();
    fs::set_permissions(&replacement, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    fs::rename(&replacement, &wasm[0]).unwrap();
    // The run ends as if the record had been a miss: the bad record is
    // removed, the script compiled again in this run and run, and a new
    // record written ...
    let output = run();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success() && !stderr.contains("panicked"), "{stderr}");
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "1560\n");
    assert_eq!(named(".lazy-link").len(), 1);
    assert_ne!(fs::read(&wasm[0]).unwrap(), bytes, "the damaged Wasm was replaced");
    // ... which the next run uses.
    assert_eq!(String::from_utf8(run().stdout).unwrap(), "1560\n");
}

#[test]
fn process_final_exit_preserves_output_status_and_body_cache() {
    let dir = Directory::new();
    let cache = dir.0.join("cache");
    let cases = [
        ("normal", "console.log('before'); queueMicrotask(() => console.log('after'));", None),
        ("throw", "console.log('before'); throw new Error('exit failure');", None),
        ("rejection", "console.log('before'); Promise.reject(new Error('exit rejection'));", None),
        ("fuel", "while (true) {}", Some("1000")),
        ("process", "console.log(typeof process);", None), // No Node process.exit API.
    ];
    for (name, text, fuel) in cases {
        let path = dir.0.join(format!("{name}.js")); fs::write(&path, text).unwrap();
        for tiered in [false, true] {
            let run = |fast: &str| {
                let mut cmd = Command::new(env!("CARGO_BIN_EXE_offscript"));
                cmd.env("OFFSCRIPT_CACHE_DIR", &cache).env("OFFSCRIPT_RUN_FAST_EXIT", fast)
                    .arg("run");
                if tiered { cmd.arg("--tiered"); }
                cmd.arg(&path);
                if let Some(fuel) = fuel { cmd.args(["--fuel", fuel]); }
                cmd.output().unwrap()
            };
            let full = run("0"); let fast = run("1");
            assert_eq!(fast.status.code(), full.status.code(), "{name} tiered={tiered}");
            assert_eq!(fast.stdout, full.stdout, "{name} tiered={tiered}");
            assert_eq!(fast.stderr, full.stderr, "{name} tiered={tiered}");
        }
    }
    let path = dir.0.join("bodies.js");
    fs::write(&path, "function cachedAtExit(n) { return n + 1; } console.log(cachedAtExit(41));").unwrap();
    let run = || Command::new(env!("CARGO_BIN_EXE_offscript"))
        .env("OFFSCRIPT_CACHE_DIR", &cache).env("OFFSCRIPT_RUN_FAST_EXIT", "1")
        .args(["run", "--tiered"]).arg(&path).output().unwrap();
    assert_eq!(success(run()), "42\n");
    assert!(fs::read_dir(cache.join("runtimes")).unwrap().flatten().any(|e|
        e.file_name().to_string_lossy().ends_with(".tier0-bodies") && e.metadata().unwrap().len() > 8));
    assert_eq!(success(run()), "42\n");
}

#[test]
fn web_global_reporting_preserves_exit_defaults_and_allows_cancellation() {
    let dir=Directory::new();
    fs::write(dir.0.join("empty.js"),"").unwrap();
    fs::write(dir.0.join("idle-channel.js"),"var c=new MessageChannel();c.port1.onmessage=()=>{};").unwrap();
    fs::write(dir.0.join("uncaught.js"),"throw new Error('unchanged');").unwrap();
    fs::write(dir.0.join("rejection.js"),"Promise.reject(new Error('unchanged'));").unwrap();
    fs::write(dir.0.join("canceled.js"),"onerror=function(m,f,l,c,e){console.log(arguments.length,e.message);return true};queueMicrotask(()=>console.log('checkpoint'));throw new Error('handled');").unwrap();
    for threshold in [None,Some("eager"),Some("2"),Some("inf")] {
        let run=|file:&str| {
            let mut cmd=Command::new(env!("CARGO_BIN_EXE_offscript"));
            cmd.current_dir(&dir.0).arg("run");
            if threshold == Some("eager") { cmd.args(["--link", "runtime"]); }
            else if let Some(threshold)=threshold {cmd.arg("--tiered").env("OFFSCRIPT_TIER_THRESHOLD",threshold);}
            cmd.arg(file).output().unwrap()
        };
        for file in ["empty.js","idle-channel.js"] {
            let output=run(file);assert!(output.status.success());
            assert!(output.stdout.is_empty() && output.stderr.is_empty());
        }
        let error=run("uncaught.js");
        assert_eq!(error.status.code(),Some(1));
        assert!(error.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&error.stderr);
        assert!(stderr.contains("Uncaught Error: unchanged"), "{stderr}");
        assert!(!stderr.contains("thrown Wasm exception"), "{stderr}");
        let rejection=run("rejection.js");
        assert!(rejection.status.success());
        assert!(rejection.stdout.is_empty() && rejection.stderr.is_empty());
        assert_eq!(success(run("canceled.js")),"5 handled\ncheckpoint\n");
    }
}

#[test]
fn console_inspects_safely_and_trace_has_native_frames_in_all_modes() {
    let dir = Directory::new();
    let script = dir.0.join("console.js");
    fs::write(&script, "console.warn(Symbol('warn')); function traceHere(){ console.trace('trace'); } traceHere(); var e=new Error('safe stack'); Object.defineProperty(e,'stack',{get(){throw Error('must not run stack getter')}}); console.log(e); console.log({toString(){throw Error('must not run')}});\n").unwrap();
    for threshold in [None, Some("2"), Some("inf")] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_offscript"));
        command.env("OFFSCRIPT_CACHE_DIR", dir.0.join("cache")).arg("run");
        if let Some(threshold) = threshold {
            command.env("OFFSCRIPT_TIER_THRESHOLD", threshold).arg("--tiered");
        }
        let output = command.arg(&script).output().unwrap();
        let diagnostics = String::from_utf8(output.stderr.clone()).unwrap();
        let text = success(output);
        assert!(diagnostics.starts_with("Symbol(warn)\nTrace: trace\n    at "), "{threshold:?}: {diagnostics}");
        assert!(diagnostics.contains("at traceHere ("), "{threshold:?}: {diagnostics}");
        assert!(text.starts_with("Error: safe stack\n"), "{text}");
        assert!(text.ends_with("{ toString: [Function: toString] }\n"), "{text}");
        assert!(!text.contains("error encountered"), "{text}");
    }
}

#[test]
fn standalone_web_groups_follow_reachability_and_keep_minimal_output_small() {
    let dir = Directory::new();
    for name in ["unused", "static", "url", "fetch", "clone", "streams", "in", "typeof", "dynamic", "callbacks"] {
        let stem = format!("web-reachability-{name}");
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/js");
        let source = fs::read(root.join(format!("{stem}.js"))).unwrap();
        let expected = fs::read_to_string(root.join(format!("{stem}.stdout"))).unwrap();
        fs::write(dir.0.join("app.js"), source).unwrap();
        success(dir.call(&["compile", "app.js", "-o", "app.wasm"]));
        assert_eq!(success(dir.call(&["run", "app.wasm"])), expected, "{name}");
        if name == "unused" {
            // 0b99f196: 1,076,548 bytes for exactly print(1) + newline.
            let bytes = fs::metadata(dir.0.join("app.wasm")).unwrap().len();
            assert!(bytes <= 1_076_548 * 102 / 100, "minimal standalone: {bytes} bytes");
        }
    }
}

#[test]
fn standalone_web_linking_policies_and_module_graph_names() {
    let dir = Directory::new();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/js/web-linking-policy");
    let fixture = fs::read_to_string(root.with_extension("js")).unwrap();
    let oracle = fs::read_to_string(root.with_extension("stdout")).unwrap();
    let cases: Vec<_> = fixture.split("// CASE ").skip(1).map(|case| {
        let (name,body)=case.split_once('\n').unwrap();
        (name,body.split_once("// END").unwrap().0)
    }).collect();
    for policy in ["names","conservative","all"] {
        for ((name,source),node) in cases.iter().zip(oracle.lines()) {
            fs::write(dir.0.join("case.js"),source).unwrap();
            success(dir.call(&["compile","case.js","--web-linking",policy,"-o","case.wasm"]));
            let expected = match (*name,policy) {
                ("runtime-key","names")=>"undefined undefined undefined undefined undefined undefined",
                ("enumeration","names")=>"false",
                ("with","names")=>"undefined",
                _=>node,
            };
            assert_eq!(success(dir.call(&["run","case.wasm"])),format!("{expected}\n"),"{policy}: {name}");
        }
    }
    fs::write(dir.0.join("entry.mjs"),"import './dependency.mjs'; console.log(1);").unwrap();
    fs::write(dir.0.join("dependency.mjs"),"console.log(typeof TextEncoder);").unwrap();
    for policy in ["names","conservative","all"] {
        success(dir.call(&["compile","entry.mjs","--web-linking",policy,"-o","graph.wasm"]));
        assert_eq!(success(dir.call(&["run","graph.wasm"])),"function\n1\n");
    }
    assert!(!dir.call(&["compile","case.js","--web-linking","unknown"]).status.success());
    assert!(!dir.call(&["compile","case.js","--link","runtime","--web-linking","names"]).status.success());
}

#[test]
fn wasm_imports_are_typed_and_bundled() {
    let dir = Directory::new();
    let tool = Standalone { dir: &dir, cache: dir.0.join("cache") };
    let package = dir.0.join("node_modules/math");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("package.json"), r#"{"exports":"./math.wasm"}"#).unwrap();
    let binary = package.join("math.wasm");
    let bytes = wat::parse_str(r#"(module
        (func (export "add") (param i32 i32) (result i32) local.get 0 local.get 1 i32.add)
        (func (export "pair") (param i64) (result i64 f64) local.get 0 f64.const 4.5)
        (func (export "two words") (result i32) i32.const 7)
        (global (export "counter") (mut i32) (i32.const 8))
        (memory (export "memory") 1))"#).unwrap();
    fs::write(&binary, &bytes).unwrap();
    let code = r#"import { add, pair, memory } from "math";
import * as same from "./node_modules/math/math.wasm";
const [x, y] = pair(21n);
same.counter.value += 1;
console.log(same.counter.value, add(19, 23), same.add === add, same["two words"](), x + 1n, y, memory.buffer.byteLength);"#;
    let expected = "9 42 true 7 22n 4.5 65536\n";
    for file in ["app.mjs", "app.js", "app.ts"] {
        fs::write(dir.0.join(file), code).unwrap();
        assert_eq!(success(dir.call(&["run", file])), expected, "{file}");
    }
    fs::write(dir.0.join("bad.ts"), "import { pair } from 'math'; pair(123);").unwrap();
    assert!(failure(dir.call(&["run", "bad.ts"])).contains("bigint"));
    for flag in ["whole", "runtime"] {
        assert!(failure(tool.compile(&["app.mjs", "--wasm", "--link", flag, "-o", "node_modules/math/math.wasm"]))
            .contains("overwrite"));
        assert_eq!(fs::read(&binary).unwrap(), bytes);
        success(tool.compile(&["app.mjs", "--wasm", "--link", flag, "-o", &format!("{flag}.wasm")]));
    }
    success(tool.compile(&["app.ts", "-o", "app"]));
    fs::remove_dir_all(package).unwrap();
    for file in ["whole.wasm", "runtime.wasm"] {
        assert_eq!(success(dir.call(&["run", file])), expected);
    }
    let output = tool.run("app", &[], &[("OFFSCRIPT_LOAD_CPU", "1".as_ref())]);
    assert!(String::from_utf8_lossy(&output.stderr).contains("standalone native imports loaded"));
    assert_eq!(success(output), expected);
    assert_eq!(success(tool.run("app", &[], &[("OFFSCRIPT_STANDALONE_FORCE_WASM", "1".as_ref())])), expected);
}

#[test]
fn wasm_imports_take_typed_calls_and_resolve_dependencies() {
    let dir = Directory::new();
    fs::write(dir.0.join("math.wasm"), wat::parse_str(r#"(module
        (func (export "inc") (param i32) (result i32) local.get 0 i32.const 1 i32.add)
        (func (export "mul") (param f64 f64) (result f64) local.get 0 local.get 1 f64.mul))"#).unwrap()).unwrap();
    fs::write(dir.0.join("other.wasm"), wat::parse_str(r#"(module
        (import "./math.wasm" "inc" (func $inc (param i32) (result i32)))
        (import "./ops.mjs" "add" (func $add (param i32 i32) (result i32)))
        (func (export "answer") (result i32) i32.const 20 call $inc i32.const 21 call $add))"#).unwrap()).unwrap();
    fs::write(dir.0.join("ops.mjs"), "export function add(x, y) { return x + y; }").unwrap();
    fs::write(dir.0.join("main.ts"), r#"import { inc, mul } from "./math.wasm";
import { answer } from "./other.wasm";
function sum(n: number) {
    let total = 0;
    for (let i = 0; i < n; i++) total += mul(inc(i), 0.5);
    return total;
}
console.log(sum(1000), answer());"#).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_offscript"))
        .current_dir(&dir.0)
        .env("OFFSCRIPT_DIRECT_CALL_STATS", "1")
        .env("OFFSCRIPT_DIRECT_CALLS", "1")
        .args(["run", "--link", "whole", "main.ts"]).output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(success(output), "250250 42\n");
    let counters = stderr.lines().find_map(|line| line.strip_prefix("offscript-direct-call-counts: ")).unwrap();
    let counters: serde_json::Value = serde_json::from_str(counters).unwrap();
    assert!(counters["hits"].as_u64().unwrap_or_default() >= 2000, "{stderr}");
    let tool = Standalone { dir: &dir, cache: dir.0.join("cache") };
    success(tool.compile(&["main.ts", "-o", "app"]));
    for name in ["main.ts", "math.wasm", "other.wasm", "ops.mjs"] {
        fs::remove_file(dir.0.join(name)).unwrap();
    }
    let result = tool.run("app", &[], &[("OFFSCRIPT_WASM_TRACE", "1".as_ref())]);
    let trace = String::from_utf8_lossy(&result.stderr).into_owned();
    assert_eq!(success(result), "250250 42\n");
    assert_eq!(trace.matches("WebAssembly precompiled import:").count(), 2, "{trace}");
}

#[cfg(feature = "http")]
#[test]
fn wasm_imports_work_in_http_workers_without_a_compiler() {
    let dir = Directory::new();
    let tool = Standalone { dir: &dir, cache: dir.0.join("cache") };
    let module = dir.0.join("counter.wasm");
    fs::write(&module, wat::parse_str(r#"(module
        (memory (export "memory") 1)
        (global $count (mut i32) (i32.const 0))
        (func (export "next") (param i32) (result i32)
          global.get $count local.get 0 i32.add global.set $count global.get $count))"#).unwrap()).unwrap();
    let source = r#"import { next, memory } from "./counter.wasm";
const data = new Uint8Array(memory.buffer);
export default {fetch() { data[0] = next(21); return new Response(String(data[0])); }};"#;
    let requests = [("GET", "/", ""), ("GET", "/", "")];
    let expected = ["HTTP/1.1 200 OK 21", "HTTP/1.1 200 OK 42"];
    for file in ["server.mjs", "server.ts"] {
        fs::write(dir.0.join(file), source).unwrap();
        let cli = std::path::Path::new(env!("CARGO_BIN_EXE_offscript"));
        for args in [vec!["serve", file], vec!["serve", "--link", "whole", file]] {
            assert_eq!(http_responses(&dir.0, cli, &args, &requests), expected);
        }
        success(tool.compile(&["--runtime", "http", file, "-o", &format!("{file}-server")]));
    }
    fs::remove_file(module).unwrap();
    for app in ["server.mjs-server", "server.ts-server"] {
        assert_eq!(http_responses(&dir.0, &dir.0.join(app), &[], &requests), expected);
    }
}

#[test]
fn wasm_esm_cli_requires_declared_response_types() {
    let dir=Directory::new();
    // Deliberately reversed suffixes: only explicit content types choose Wasm.
    let binary=dir.0.join("binary.js");
    let javascript=dir.0.join("javascript.wasm");
    fs::write(&binary,wat::parse_str("(module (func (export \"f\") (result i32) i32.const 42))").unwrap()).unwrap();
    fs::write(&javascript,"export const value=7;").unwrap();
    fs::write(dir.0.join("entry.mjs"),"import source m from './binary.js'; import {f} from './binary.js'; import {value} from './javascript.wasm'; console.log(m instanceof WebAssembly.Module,f(),value);").unwrap();
    let manifest=dir.0.join("types.json");
    fs::write(&manifest,serde_json::to_vec(&serde_json::json!({(binary.to_str().unwrap()):"application/wasm",(javascript.to_str().unwrap()):"text/javascript"})).unwrap()).unwrap();
    let run=|declared:bool| {
        let mut command=Command::new(env!("CARGO_BIN_EXE_offscript"));
        command.current_dir(&dir.0).env("OFFSCRIPT_CACHE_DIR",dir.0.join("cache"));
        if declared {command.env("OFFSCRIPT_MODULE_CONTENT_TYPES",&manifest);} else {command.env_remove("OFFSCRIPT_MODULE_CONTENT_TYPES");}
        command.args(["run","entry.mjs"]).output().unwrap()
    };
    for _ in 0..2 {assert_eq!(success(run(true)),"true 42 7\n");}
    assert!(!run(false).status.success(),"binary input must not be sniffed");
    fs::write(&manifest,serde_json::to_vec(&serde_json::json!({(binary.to_str().unwrap()):"text/plain"})).unwrap()).unwrap();
    assert!(!run(true).status.success());
    fs::write(dir.0.join("entry.mjs"),"try { await import.source('./binary.js'); console.log('accepted'); } catch(e) { console.log(e instanceof TypeError); }").unwrap();
    assert_eq!(success(run(true)),"true\n");
}

#[test]
fn intl_compiles_one_initial_batch_and_links_later_operations() {
    let dir = Directory::new();
    let cache = dir.0.join("cache");
    let fixture = include_str!("js/intl-cold-first.js");
    let (probes, _) = fixture.split_once("];").unwrap();
    let outputs = include_str!("js/intl-cold-first.stdout");
    let masks = [0x002, 0x100, 0x200, 0x040, 0x080, 0x402, 0x004, 0x002, 0x008, 0x010, 0x022];
    let execute = |scripts: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .env("OFFSCRIPT_CACHE_DIR", &cache)
            .env("OFFSCRIPT_ENGINES_DEBUG", "1")
            .env_remove("OFFSCRIPT_PRECOMPILED_DIR")
            .arg("run")
            .args(scripts)
            .output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let loaded = stderr.lines()
            .filter_map(|line| line.strip_prefix("offscript: loaded the Intl"))
            .filter_map(|rest| rest.split_once(':').map(|(phase, _)| phase.to_owned()))
            .collect::<Vec<_>>();
        (success(output), loaded)
    };
    let run = |source: &str| {
        fs::write(dir.0.join("probe.js"), source).unwrap();
        execute(&["probe.js"])
    };

    let expressions = probes.lines().filter_map(|line| {
        line.trim().strip_prefix("() => ").and_then(|line| line.strip_suffix(','))
    }).collect::<Vec<_>>();
    assert_eq!(masks.len(), expressions.len());
    assert_eq!(masks.len() + 1, outputs.lines().count());
    for (index, ((expression, expected), mask)) in expressions.iter().zip(outputs.lines()).zip(masks).enumerate() {
        let (stdout, loaded) = run(&format!("print(JSON.stringify({expression}));"));
        assert_eq!(stdout.trim_end(), expected);
        assert_eq!(loaded, [format!(" batch {mask:03x}")]);
        if index == 0 {
            // The number-only process started with a fresh cache. The
            // single native artifact must contain only core and number code.
            let artifacts: Vec<_> = fs::read_dir(cache.join("runtimes")).unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter(|name| name.starts_with("runtime-engine-Intl") && name.ends_with(".cwasm"))
                .map(|name| name.split_once("-p").unwrap().0.to_owned())
                .collect();
            assert_eq!(artifacts, ["runtime-engine-IntlBatch002"]);
        }
    }

    let (stdout, loaded) = run(fixture);
    assert_eq!(stdout, outputs);
    assert_eq!(loaded, [" batch 7fe"]);

    let (_, deferred) = fixture.split_once("// Deferred dispatch").unwrap().1.split_once('\n').unwrap();
    let (stdout, loaded) = run(deferred);
    assert_eq!(stdout.trim_end(), outputs.lines().last().unwrap());
    assert_eq!(loaded, [" batch 002", "Collator engine"]);

    let script = |index| format!("print(JSON.stringify({}));", expressions[index]);
    fs::write(dir.0.join("number.js"), script(0)).unwrap();
    fs::write(dir.0.join("collator.js"), script(8)).unwrap();
    let (stdout, loaded) = execute(&["number.js", "collator.js"]);
    assert_eq!(stdout.lines().collect::<Vec<_>>(), [outputs.lines().next().unwrap(), outputs.lines().nth(8).unwrap()]);
    assert_eq!(loaded, [" batch 00a"]);
}

#[path="support/custom_target_corpus.rs"]
mod custom_target_corpus;

/// `compile` executables (the default output) and the file they run from.
struct Standalone<'a> {
    dir: &'a Directory,
    cache: PathBuf,
}
impl Standalone<'_> {
    fn compile(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&self.dir.0)
            .env("OFFSCRIPT_CACHE_DIR", &self.cache)
            .arg("compile")
            .args(args)
            .output()
            .unwrap()
    }
    fn run(&self, app: &str, args: &[&str], env: &[(&str, &std::ffi::OsStr)]) -> Output {
        let mut command = Command::new(self.dir.0.join(app));
        command.current_dir(&self.dir.0).env("OFFSCRIPT_CACHE_DIR", &self.cache).args(args);
        for (key, value) in env {
            command.env(key, value);
        }
        command.output().unwrap()
    }
}

fn failure(output: Output) -> String {
    assert!(!output.status.success(), "{}", String::from_utf8_lossy(&output.stdout));
    String::from_utf8(output.stderr).unwrap()
}

/// The bundle's metadata, decoded `.cwasm` and start, read as an independent
/// check of the format: [runner][.cwasm][.wasm][sections][JSON][48-byte
/// trailer], then on macOS the ad-hoc signature.
fn standalone_parts(bytes: &[u8]) -> (serde_json::Value, Vec<u8>, usize) {
    let end = if cfg!(target_os = "macos") {
        bytes.windows(16).rposition(|window| window == b"OFFSCRIPT_EXE_01").unwrap() + 16
    } else {
        bytes.len()
    };
    let trailer = &bytes[end - 48..end];
    assert_eq!(&trailer[32..], b"OFFSCRIPT_EXE_01");
    let word = |at: usize| u64::from_le_bytes(trailer[at..at + 8].try_into().unwrap()) as usize;
    let (meta_offset, meta_len) = (word(8), word(16));
    assert_eq!(meta_offset + meta_len, end - 48);
    let meta: serde_json::Value = serde_json::from_slice(&bytes[meta_offset..meta_offset + meta_len]).unwrap();
    let offset = meta["cwasm_offset"].as_u64().unwrap() as usize;
    let len = meta["cwasm_len"].as_u64().unwrap() as usize;
    assert_eq!(meta["wasm_offset"].as_u64().unwrap() as usize, offset + len);
    let cwasm = zstd::stream::decode_all(&bytes[offset..offset + len]).unwrap();
    (meta, cwasm, word(0))
}

#[test]
fn compile_standalone_executables_run_without_other_files() {
    let dir = Directory::new();
    let tool = Standalone { dir: &dir, cache: dir.0.join("cache") };
    fs::write(dir.0.join("hello.js"), "console.log('hello from js', 1 + 2);\n").unwrap();
    let stderr = String::from_utf8(tool.compile(&["hello.js"]).stderr).unwrap();
    assert!(stderr.starts_with("Wrote hello ("), "{stderr}");
    let bytes = fs::read(dir.0.join("hello")).unwrap();
    let (meta, cwasm, _) = standalone_parts(&bytes);
    assert_eq!(meta["program_name"], "hello.js");
    assert_eq!(meta["runtime"], "script");
    assert_eq!(&cwasm[..4], b"\x7fELF");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(dir.0.join("hello")).unwrap().permissions()) & 0o111, 0o111);

    // Decoded into the private cache once, then mapped from it.
    let timed: &[(&str, &std::ffi::OsStr)] = &[("OFFSCRIPT_LOAD_CPU", "1".as_ref())];
    let first = tool.run("hello", &[], timed);
    assert!(String::from_utf8_lossy(&first.stderr).contains("standalone native code: decoded into the cache"));
    assert_eq!(success(first), "hello from js 3\n");
    let second = tool.run("hello", &[], timed);
    assert!(String::from_utf8_lossy(&second.stderr).contains("standalone native code: mapped from the cache"));
    assert_eq!(success(second), "hello from js 3\n");
    let cached: Vec<_> = fs::read_dir(tool.cache.join("runtimes")).unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("unit-standalone-"))
        .collect();
    assert_eq!(cached, [format!("unit-standalone-{}.cwasm", meta["cwasm_sha256"].as_str().unwrap())]);

    // Without a usable cache (a regular file), from a sealed memfd on Linux.
    fs::write(dir.0.join("not-a-directory"), "").unwrap();
    let cacheless = tool.run("hello", &[], &[("OFFSCRIPT_CACHE_DIR", dir.0.join("not-a-directory").as_os_str()), timed[0]]);
    #[cfg(target_os = "linux")]
    assert!(String::from_utf8_lossy(&cacheless.stderr).contains("sealed memfd"), "{}", String::from_utf8_lossy(&cacheless.stderr));
    assert_eq!(success(cacheless), "hello from js 3\n");
    // The Wasm fallback, as on a machine the native code does not fit.
    let fallback = tool.run("hello", &[], &[("OFFSCRIPT_STANDALONE_FORCE_WASM", "1".as_ref())]);
    assert_eq!(success(fallback), "hello from js 3\n");

    // Moved away from its sources, it still runs; re-wrapping replaces the bundle.
    fs::create_dir(dir.0.join("elsewhere")).unwrap();
    fs::rename(dir.0.join("hello"), dir.0.join("elsewhere/hello")).unwrap();
    fs::write(dir.0.join("other.js"), "console.log('other');\n").unwrap();
    success(tool.compile(&["other.js", "--runner", "elsewhere/hello", "-o", "other"]));
    let other = fs::read(dir.0.join("other")).unwrap();
    let runner = standalone_parts(&bytes).2;
    assert_eq!(standalone_parts(&other).2, runner);
    // (macOS rewrites __LINKEDIT's size in the header.)
    #[cfg(not(target_os = "macos"))]
    assert_eq!(other[..runner], bytes[..runner]);
    assert_eq!(success(tool.run("other", &[], &[])), "other\n");
    assert_eq!(success(tool.run("elsewhere/hello", &[], &[])), "hello from js 3\n");

    // An uncaught exception is reported, with the status, as by `run`.
    fs::write(dir.0.join("throws.js"), "console.log('before'); throw new Error('boom');\n").unwrap();
    success(tool.compile(&["throws.js"]));
    let thrown = tool.run("throws", &[], &[]);
    let run = dir.call(&["run", "throws.js", "--link", "whole"]);
    assert_eq!(String::from_utf8_lossy(&thrown.stdout), "before\n");
    for output in [&thrown, &run] {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("Uncaught Error: boom"), "{stderr}");
        assert!(!stderr.contains("wasm backtrace"), "{stderr}");
    }
    assert_eq!((thrown.stdout, thrown.status.code()), (run.stdout, run.status.code()));
}

#[test]
fn compile_standalone_modules_typescript_node_compat_and_sources() {
    let dir = Directory::new();
    let tool = Standalone { dir: &dir, cache: dir.0.join("cache") };
    // An ES module graph.
    fs::write(dir.0.join("main.mjs"), "import { greet } from './lib.mjs';\nconsole.log(greet('modules'));\n").unwrap();
    fs::write(dir.0.join("lib.mjs"), "export const greet = (name) => `hello ${name}`;\n").unwrap();
    success(tool.compile(&["main.mjs", "-o", "modules"]));
    fs::remove_file(dir.0.join("lib.mjs")).unwrap();
    assert_eq!(success(tool.run("modules", &[], &[])), "hello modules\n");
    // Native and checked TypeScript.
    fs::write(dir.0.join("add.ts"), "function add(a: number, b: number): number { return a + b; }\nconsole.log(add(40, 2));\n").unwrap();
    success(tool.compile(&["add.ts", "--mode", "native"]));
    assert_eq!(success(tool.run("add", &[], &[])), "42\n");
    success(tool.compile(&["add.ts", "-o", "add-js"]));
    assert_eq!(success(tool.run("add-js", &[], &[])), "42\n");
    // A Node.js-compatible CLI reads its arguments and environment.
    fs::write(
        dir.0.join("cli.js"),
        "console.log(JSON.stringify(process.argv.slice(2)), process.argv[1], process.argv0 === process.execPath, \
         process.env.STANDALONE_GREETING);\n",
    )
    .unwrap();
    success(tool.compile(&["cli.js", "--node"]));
    let output = tool.run("cli", &["one", "--two", "three four"], &[("STANDALONE_GREETING", "hi".as_ref())]);
    assert_eq!(success(output), "[\"one\",\"--two\",\"three four\"] cli.js true hi\n");
    let output = tool.run("cli", &["fallback"], &[("STANDALONE_GREETING", "wasm".as_ref()), ("OFFSCRIPT_STANDALONE_FORCE_WASM", "1".as_ref())]);
    assert_eq!(success(output), "[\"fallback\"] cli.js true wasm\n");
    // `run` forwards the arguments after --, and keeps Node's defaults without.
    let run = Command::new(env!("CARGO_BIN_EXE_offscript"))
        .current_dir(&dir.0)
        .env("OFFSCRIPT_CACHE_DIR", &tool.cache)
        .env("STANDALONE_GREETING", "run")
        .args(["run", "cli.js", "--node", "--", "a", "--mode", "b"])
        .output()
        .unwrap();
    let expected = format!("[\"a\",\"--mode\",\"b\"] {} true run\n", dir.0.join("cli.js").display());
    assert_eq!(success(run), expected);
    let run = Command::new(env!("CARGO_BIN_EXE_offscript"))
        .current_dir(&dir.0)
        .env("OFFSCRIPT_CACHE_DIR", &tool.cache)
        .args(["run", "cli.js", "--node-compat"])
        .output()
        .unwrap();
    assert_eq!(success(run), format!("[] {} true undefined\n", dir.0.join("cli.js").display()));
    // Function.prototype.toString with --embed-source, on both paths.
    fs::write(dir.0.join("source.js"), "function shown(a) { return a + 1; }\nconsole.log(String(shown));\n").unwrap();
    success(tool.compile(&["source.js", "--embed-source"]));
    for force in ["0", "1"] {
        let output = tool.run("source", &[], &[("OFFSCRIPT_STANDALONE_FORCE_WASM", force.as_ref())]);
        assert_eq!(success(output), "function shown(a) { return a + 1; }\n", "force wasm {force}");
    }
}

// Always exercise an actual cross-target compile, including on ARM Linux
// and Apple Silicon hosts where the CLI itself is already a native runner.
fn other_linux_target() -> (&'static str, &'static str, u16) {
    if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        ("linux-x64", "x86_64-unknown-linux-musl", 62)
    } else {
        ("linux-arm64", "aarch64-unknown-linux-musl", 183)
    }
}

#[test]
fn compile_standalone_options_targets_and_errors() {
    let dir = Directory::new();
    let tool = Standalone { dir: &dir, cache: dir.0.join("cache") };
    fs::write(dir.0.join("app.js"), "console.log('app');\n").unwrap();
    for (args, message) in [
        (&["app.js", "--link", "runtime"][..], "--link runtime requires --wasm"),
        (&["app.js", "--lazy"], "--lazy requires --wasm"),
        (&["app.js", "--web-linking", "all"], "--web-linking requires --wasm"),
        (&["app.js", "--target", "riscv64"], "unknown --target riscv64"),
        (&["app.js", "--standalone", "--wasm"], "cannot combine --standalone and --wasm"),
        (&["app.js", "--wasm", "--target", "native"], "not Wasm output"),
        (&["app.js", "--wasm", "--runner", "elsewhere"], "not Wasm output"),
        (&["app.js", "--yes", "-o", "app.wasm"], "not Wasm output"),
    ] {
        assert!(failure(tool.compile(args)).contains(message), "{args:?}");
    }
    // The default output never replaces its input.
    fs::write(dir.0.join("script"), "console.log('x');\n").unwrap();
    assert!(failure(tool.compile(&["script", "--lang", "js"])).contains("must not overwrite the source"));
    // Host CPU presets.
    for target in ["native", "baseline"] {
        success(tool.compile(&["app.js", "--target", target, "-o", target]));
        assert_eq!(success(tool.run(target, &[], &[])), "app\n");
    }
    // Another target needs its runner; offline, the error says how to supply one.
    let (alias, triple, machine) = other_linux_target();
    let offline = Command::new(env!("CARGO_BIN_EXE_offscript"))
        .current_dir(&dir.0)
        .env("OFFSCRIPT_CACHE_DIR", &tool.cache)
        .env("OFFSCRIPT_OFFLINE", "1")
        .env_remove("OFFSCRIPT_RUNNER_DIR")
        .args(["compile", "--standalone", "app.js", "--target", alias])
        .output()
        .unwrap();
    assert!(failure(offline).contains(&format!("--runner /path/to/offscript-{triple}")));
    // On macOS compile signs the executable it writes.
    #[cfg(target_os = "macos")]
    assert!(Command::new("/usr/bin/codesign").args(["--verify", "--strict"]).arg(dir.0.join("native")).status().unwrap().success());
    // A signed Mach-O runner: the signature is removed and __LINKEDIT
    // extended over the bundle of ARM64 native code (macOS would sign it).
    #[cfg(not(target_os = "macos"))]
    {
        fs::write(dir.0.join("runner-macos"), macho_runner()).unwrap();
        let stderr = success_stderr(tool.compile(&["app.js", "--target", "aarch64-apple-darwin", "--runner", "runner-macos", "-o", "app-macos"]));
        assert!(stderr.contains("for aarch64-apple-darwin"), "{stderr}");
        let bytes = fs::read(dir.0.join("app-macos")).unwrap();
        assert_eq!(&bytes[..4], &0xfeed_facfu32.to_le_bytes());
        let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let u64_at = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
        assert_eq!(u32_at(16), 2, "LC_CODE_SIGNATURE removed");
        assert_eq!(u64_at(32 + 72 + 40) + u64_at(32 + 72 + 48), bytes.len() as u64, "__LINKEDIT ends the file");
        let (meta, cwasm, _) = standalone_parts(&bytes);
        assert_eq!(meta["target_triple"], "aarch64-apple-darwin");
        assert_eq!(u16::from_le_bytes([cwasm[18], cwasm[19]]), 183, "EM_AARCH64");
    }
    // A static ELF64 header with one PT_LOAD entry, supplied offline.
    let mut runner = [0u8; 64 + 56];
    runner[..6].copy_from_slice(b"\x7fELF\x02\x01");
    runner[16] = 2;
    runner[18..20].copy_from_slice(&machine.to_le_bytes());
    runner[32] = 64;
    runner[54] = 56;
    runner[56] = 1;
    runner[64] = 1;
    let runners = dir.0.join("runners");
    fs::create_dir(&runners).unwrap();
    fs::write(runners.join(format!("offscript-{triple}")), runner).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_offscript"))
        .current_dir(&dir.0)
        .env("OFFSCRIPT_CACHE_DIR", &tool.cache)
        .env("OFFSCRIPT_RUNNER_DIR", &runners)
        .env("OFFSCRIPT_OFFLINE", "1")
        .args(["compile", "--standalone", "app.js", "--target", alias, "-o", "app-linux"])
        .output()
        .unwrap();
    success(output);
    let bytes = fs::read(dir.0.join("app-linux")).unwrap();
    assert!(bytes.starts_with(&runner));
    let (meta, cwasm, _) = standalone_parts(&bytes);
    assert_eq!(meta["target_triple"], triple);
    assert_eq!(u16::from_le_bytes([cwasm[18], cwasm[19]]), machine);
}

fn success_stderr(output: Output) -> String {
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stderr).unwrap()
}

#[cfg(not(target_os = "macos"))]
/// A minimal signed Mach-O 64 image: __TEXT, __LINKEDIT and a code signature.
fn macho_runner() -> Vec<u8> {
    let segment = |name: &[u8], fileoff: u64, filesize: u64| {
        let mut command = Vec::new();
        command.extend_from_slice(&0x19u32.to_le_bytes());
        command.extend_from_slice(&72u32.to_le_bytes());
        let mut segname = [0u8; 16];
        segname[..name.len()].copy_from_slice(name);
        command.extend_from_slice(&segname);
        command.extend_from_slice(&(0x1_0000_0000 + fileoff).to_le_bytes());
        command.extend_from_slice(&filesize.next_multiple_of(0x4000).to_le_bytes());
        command.extend_from_slice(&fileoff.to_le_bytes());
        command.extend_from_slice(&filesize.to_le_bytes());
        command.extend_from_slice(&[0; 16]);
        command
    };
    let mut commands = segment(b"__TEXT", 0, 0x4000);
    commands.extend(segment(b"__LINKEDIT", 0x4000, 0x200));
    commands.extend_from_slice(&0x1du32.to_le_bytes());
    commands.extend_from_slice(&16u32.to_le_bytes());
    commands.extend_from_slice(&0x4100u32.to_le_bytes());
    commands.extend_from_slice(&0x100u32.to_le_bytes());
    let mut bytes = Vec::new();
    for word in [0xfeed_facfu32, 0x0100_000c, 0, 2, 3, commands.len() as u32, 0, 0] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes.extend_from_slice(&commands);
    bytes.resize(0x4200, 0);
    bytes
}

#[test]
fn help_lists_only_user_commands_and_flags() {
    let dir = Directory::new();
    let help = success(dir.call(&["--help"]));
    for shown in ["offscript run", "offscript compile", "offscript repl", "offscript help"] {
        assert!(help.contains(shown), "{shown} missing:\n{help}");
    }
    assert_eq!(help.contains("offscript serve"), cfg!(feature = "http"));
    assert_eq!(help.contains("offscript vm"), cfg!(all(
        feature = "unikernel-vm", target_os = "linux", target_arch = "x86_64"
    )));
    let run = success(dir.call(&["help", "run"]));
    assert_eq!(run, success(dir.call(&["run", "--help"])));
    assert!(run.contains("background") && run.contains("--node") && !run.contains("--target"));
    let compile = success(dir.call(&["compile", "-h"]));
    assert!(compile.contains("--wasm") && compile.contains("--yes") && !compile.contains("--fuel"));
    assert!(compile.contains("static musl") && compile.contains("linux-arm64"));
    let help = format!("{help}{run}{compile}");
    for hidden in [
        "bowser", "Bowser", "precompile", "compare", "test262", "--node-compat", "portable", "--inline", "--lazy",
        "--tiered", "--eval-tier0", "--regexp-engine", "--normalizer", "--web-linking", "--native-heap-idle-ms",
        "--memory-details",
    ] {
        assert!(!help.contains(hidden), "{hidden} shown:\n{help}");
    }
    for shown in ["offscript app.ts", "offscript -e", "offscript upgrade", "--eval CODE"] {
        assert!(help.contains(shown), "{shown} missing:\n{help}");
    }
    let stderr = failure(dir.call(&["app.ts"]));
    assert!(stderr.contains("app.ts") && !stderr.contains("unknown command"), "{stderr}");
    let stderr = failure(dir.call(&["rnu"]));
    assert!(stderr.contains("unknown command rnu"), "{stderr}");
}

#[test]
fn run_starts_eligible_javascript_in_tier_zero_and_keeps_checked_imports() {
    let dir = Directory::new();
    fs::write(dir.0.join("app.js"), "/* export */ function inc(x) { return x+1; } console.log(inc(41));").unwrap();
    fs::write(dir.0.join("dep.js"), "export function inc(x) { return x+1; }").unwrap();
    let graph = "import { inc } from './dep.js'; console.log(inc(41));";
    fs::write(dir.0.join("main.mjs"), graph).unwrap();
    fs::write(dir.0.join("checked.js"), graph).unwrap();
    for (args, interpreted) in [
        (&["app.js"][..], true),
        (&["main.mjs"][..], true),
        (&["--link", "runtime", "app.js"][..], false),
        (&["checked.js"][..], false),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .env("OFFSCRIPT_CACHE_DIR", dir.0.join("cache"))
            .env("OFFSCRIPT_TIER_STATS", "1")
            .env_remove("OFFSCRIPT_TIER_THRESHOLD")
            .env_remove("OFFSCRIPT_LAZY")
            .arg("run").args(args).output().unwrap();
        let trace = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(success(output), "42\n");
        assert_eq!(trace.contains("offscript-tier0: "), interpreted, "{args:?} {trace}");
    }
}

#[test]
fn node_source_tiers_loaded_modules_on_cold_and_cached_entries() {
    let dir = Directory::new();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .env("OFFSCRIPT_CACHE_DIR", dir.0.join("cache"))
            .env_remove("OFFSCRIPT_TEST262_CACHE_DIR")
            .env_remove("OFFSCRIPT_TIERED_MODULES")
            .env_remove("OFFSCRIPT_TIER_THRESHOLD")
            .env_remove("OFFSCRIPT_LAZY")
            .env("OFFSCRIPT_PRECOMPILED_DIR", dir.0.join("absent-distribution"))
            .env("OFFSCRIPT_MODULE_CACHE", "1")
            .env("OFFSCRIPT_MODULE_CACHE_TRACE", "1")
            .args(["run", "--node"]).args(args).args(["--", "dir/answer"])
            .output().unwrap()
    };
    // This classic entry can hit the native-by-source cache. The module
    // policy still comes from the current command, including explicit links.
    fs::write(dir.0.join("app.js"), r#"
        const path = process.getBuiltinModule('node:path');
        console.log(path.basename(process.argv[2]));
    "#).unwrap();
    let manifests = || fs::read_dir(dir.0.join("cache/runtimes")).unwrap()
        .flatten().filter(|f| f.path().extension().is_some_and(|ext| ext == "manifest"))
        .count();
    for (args, expected) in [
        (&["app.js"][..], "lazy compiled node:path"),
        (&["app.js"][..], "lazy cached node:path"),
        (&["--link", "runtime", "app.js"][..], "eager compiled node:path"),
        (&["app.js"][..], "lazy cached node:path"),
    ] {
        let output = run(args);
        let trace = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(success(output), "answer\n");
        assert!(trace.contains(expected), "{args:?}: {trace}");
        // A source hit must not build a second, non-Node runtime to
        // discover the runtime configuration of the cached entry.
        assert_eq!(manifests(), 1, "{args:?}: {trace}");
    }

    // Checked graphs keep diagnostics and use the same lazy module policy.
    fs::write(dir.0.join("app.ts"), r#"
        import { basename } from 'node:path';
        const name: string = basename(process.argv[2] ?? "");
        console.log(name);
    "#).unwrap();
    let output = run(&["app.ts"]);
    let trace = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(success(output), "answer\n");
    assert!(trace.contains("lazy cached node:path"), "{trace}");
    let whole = run(&["--link", "whole", "app.ts"]);
    assert!(!String::from_utf8_lossy(&whole.stderr).contains("offscript-module-cache:"));
    assert_eq!(success(whole), "answer\n");
    fs::write(dir.0.join("app.ts"), "const name: number = process.argv[2];").unwrap();
    assert!(failure(run(&["app.ts"])).contains("not assignable"));

    // An ES module in a .js file, like a standalone framework server,
    // can synchronously require a package and share its exports.
    fs::write(dir.0.join("server.js"), r#"
        import mod from 'node:module';
        const require = mod.createRequire(import.meta.url);
        const first = require('./dep.cjs');
        console.log(first.name, first === require('./dep.cjs'));
    "#).unwrap();
    fs::write(dir.0.join("dep.cjs"), "exports.name = require('node:path').basename(process.argv[2]);").unwrap();
    for how in ["compiled", "cached"] {
        let output = run(&["server.js"]);
        let trace = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(success(output), "answer true\n");
        assert!(trace.lines().any(|line| line.contains(&format!("lazy {how} ")) && line.ends_with("dep.cjs")), "{trace}");
    }
}

#[test]
fn script_shorthand_and_eval_use_the_script_runtime() {
    let dir = Directory::new();
    fs::write(dir.0.join("app.js"), "console.log(42);").unwrap();
    fs::write(dir.0.join("app.ts"), "const value: number = 42; console.log(value);").unwrap();
    for args in [
        &["app.js"][..],
        &["app.ts", "--lang", "ts"][..],
        &["-e", "console.log(42);"][..],
        &["run", "--eval", "console.log(42);", "--link", "runtime"][..],
        &["--lang", "ts", "-e", "const value: number = 42; console.log(value);"][..],
    ] {
        assert_eq!(success(dir.call(args)), "42\n", "{args:?}");
    }
    let error = failure(dir.call(&["-e", "let x: number = 'no';", "--lang", "ts"]));
    assert!(error.contains("not assignable"), "{error}");
    assert!(failure(dir.call(&["-e"])).contains("requires a value"));
    assert!(failure(dir.call(&["-e", "", "-e", ""])).contains("only one"));
    assert!(failure(dir.call(&["app.js", "--eval", ""])).contains("no files"));
    // The eval operand is always source, even if it looks like an option.
    assert!(!dir.call(&["-e", "--help"]).status.success());
}

#[test]
fn inline_module_resolves_from_the_working_directory() {
    let dir = Directory::new();
    fs::write(dir.0.join("dep.mjs"), "export const answer = 42;").unwrap();
    let source = "import { answer } from './dep.mjs'; console.log(answer);";
    assert_eq!(success(dir.call(&["--eval", source])), "42\n");
    assert_eq!(success(dir.call(&["--lang", "ts", "-e", source])), "42\n");
    assert!(!dir.0.join("[eval].mjs").exists());
    assert!(!dir.0.join("[eval].ts").exists());
    fs::write(dir.0.join("main.mjs"), source).unwrap();
    assert_eq!(success(dir.call(&["main.mjs"])), "42\n");
}

#[test]
fn help_after_separator_belongs_to_the_program() {
    let dir = Directory::new();
    fs::write(dir.0.join("app.js"), "console.log(process.argv.slice(2).join(','));").unwrap();
    for args in [
        &["run", "--node", "app.js", "--", "--help", "-h"][..],
        &["app.js", "--node", "--", "--help", "-h"][..],
        &["--node", "-e", "console.log(process.argv.slice(1).join(','));", "--", "--help", "-h"][..],
    ] {
        assert_eq!(success(dir.call(args)), "--help,-h\n");
    }
}

#[test]
fn typescript_defaults_to_checked_mode_for_ts_and_mts() {
    let dir = Directory::new();
    // Outside the native subset: any, interfaces, generics and Map.
    let program = "interface Box<T> { value: T }\nconst box: Box<any> = { value: 40 };\n\
                   const map = new Map<string, number>([['two', 2]]);\nconsole.log(box.value + map.get('two')!);\n";
    for name in ["app.ts", "app.mts", "app.cts"] {
        fs::write(dir.0.join(name), program).unwrap();
        assert_eq!(success(dir.call(&["run", name])), "42\n", "{name}");
        assert!(!dir.call(&["run", name, "--mode", "native"]).status.success(), "{name}");
    }
    // Type errors are still reported.
    fs::write(dir.0.join("bad.mts"), "const n: number = 'no';\nconsole.log(n);\n").unwrap();
    assert!(failure(dir.call(&["run", "bad.mts"])).contains("not assignable"));
    // compile checks it the same way, into an executable by default.
    success(dir.call(&["compile", "app.mts", "-o", "app"]));
    assert_eq!(success(Command::new(dir.0.join("app")).output().unwrap()), "42\n");
}

#[test]
fn compile_defaults_to_an_executable_and_writes_wasm_on_request() {
    let dir = Directory::new();
    let cache = dir.0.join("cache");
    let compile = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .env("OFFSCRIPT_CACHE_DIR", &cache)
            .arg("compile")
            .args(args)
            .output()
            .unwrap()
    };
    fs::write(dir.0.join("hello.js"), "console.log('hello', 1 + 1);\n").unwrap();
    let stderr = success_stderr(compile(&["hello.js"]));
    assert!(stderr.starts_with("Wrote hello ("), "{stderr}");
    assert!(!dir.0.join("hello.wasm").exists());
    let executable = Command::new(dir.0.join("hello")).env("OFFSCRIPT_CACHE_DIR", &cache).output().unwrap();
    assert_eq!(success(executable), "hello 2\n");
    // --standalone is accepted and is the default.
    success(compile(&["--standalone", "hello.js", "-o", "explicit"]));
    assert_eq!(standalone_parts(&fs::read(dir.0.join("explicit")).unwrap()).0["program_name"], "hello.js");
    // --wasm, or an -o path ending in .wasm, writes an Offscript Wasm module.
    assert_eq!(success_stderr(compile(&["--wasm", "hello.js"])), format!("Wrote hello.wasm ({} bytes)\n", fs::metadata(dir.0.join("hello.wasm")).unwrap().len()));
    assert_eq!(&fs::read(dir.0.join("hello.wasm")).unwrap()[..4], b"\0asm");
    success(compile(&["hello.js", "-o", "named.wasm"]));
    assert_eq!(&fs::read(dir.0.join("named.wasm")).unwrap()[..4], b"\0asm");
    success(compile(&["hello.js", "--link", "runtime", "-o", "linked.wasm"]));
    for wasm in ["hello.wasm", "named.wasm", "linked.wasm"] {
        assert_eq!(success(dir.call(&["run", wasm])), "hello 2\n", "{wasm}");
    }
    // --standalone keeps an executable even when -o ends in .wasm.
    success(compile(&["--standalone", "hello.js", "-o", "exe.wasm"]));
    assert_ne!(&fs::read(dir.0.join("exe.wasm")).unwrap()[..4], b"\0asm");
}

#[test]
fn cross_target_runner_is_not_downloaded_without_a_terminal_or_yes() {
    let dir = Directory::new();
    fs::write(dir.0.join("app.js"), "console.log('app');\n").unwrap();
    let (target, triple, _) = other_linux_target();
    // A cached GNU binary is a valid local runner for the exact GNU triple,
    // but must never be reused for a static Linux alias.
    let gnu = triple.replace("-musl", "-gnu");
    let cache = dir.0.join("cache");
    let cached = cache.join("runners").join(format!("v{}-{gnu}", env!("CARGO_PKG_VERSION")));
    fs::create_dir_all(&cached).unwrap();
    fs::write(cached.join("offscript"), b"\x7fELF gnu runner").unwrap();
    // PATH has no curl, so a download attempt could not succeed either.
    let output = Command::new(env!("CARGO_BIN_EXE_offscript"))
        .current_dir(&dir.0)
        .env("OFFSCRIPT_CACHE_DIR", dir.0.join("cache"))
        .env("PATH", dir.0.join("no-tools"))
        .env_remove("OFFSCRIPT_RUNNER_DIR")
        .env_remove("OFFSCRIPT_OFFLINE")
        .stdin(Stdio::null())
        .args(["compile", "app.js", "--target", target, "-o", "app-cross"])
        .output()
        .unwrap();
    let stderr = failure(output);
    assert!(stderr.contains(&format!("no cached runner for {triple} in non-interactive mode")), "{stderr}");
    assert!(stderr.contains("--yes") && stderr.contains(&format!("-{triple}.tar.gz")), "{stderr}");
    assert!(!stderr.contains("Downloading"), "{stderr}");
    assert!(!dir.0.join("app-cross").exists());

    let compile_gnu = || Command::new(env!("CARGO_BIN_EXE_offscript"))
        .current_dir(&dir.0)
        .env("OFFSCRIPT_CACHE_DIR", &cache)
        .env("PATH", dir.0.join("no-tools"))
        .env_remove("OFFSCRIPT_RUNNER_DIR")
        .env_remove("OFFSCRIPT_OFFLINE")
        .args(["compile", "app.js", "--target", &gnu, "--yes", "-o", "app-gnu"])
        .output().unwrap();
    success(compile_gnu());
    assert_eq!(standalone_parts(&fs::read(dir.0.join("app-gnu")).unwrap()).0["target_triple"], gnu);
    fs::remove_file(cached.join("offscript")).unwrap();
    let stderr = failure(compile_gnu());
    assert!(stderr.contains("no release runner") && stderr.contains("--runner"), "{stderr}");
    assert!(!stderr.contains("Downloading"), "{stderr}");
}

#[test]
fn mts_module_graph_and_node_modules_work_across_run_and_compile() {
    let dir = Directory::new();
    fs::write(dir.0.join("dep.mts"), "export const base: number = 40;\n").unwrap();
    fs::write(dir.0.join("remapped.mts"), "export const extra: number = 2;\n").unwrap();
    let pkg_dir = dir.0.join("node_modules/tiny-fmt");
    fs::create_dir_all(&pkg_dir).unwrap();
    fs::write(
        pkg_dir.join("package.json"),
        r#"{"name":"tiny-fmt","type":"module","exports":{"./tag":"./tag.mjs"}}"#,
    )
    .unwrap();
    fs::write(pkg_dir.join("tag.mjs"), "export function tag(v) { return `ans=${v}`; }\n").unwrap();
    fs::write(
        dir.0.join("main.mts"),
        "import { base } from './dep.mts';\n\
         import { extra } from './remapped.mjs';\n\
         import { tag } from 'tiny-fmt/tag';\n\
         console.log(tag(base + extra));\n",
    )
    .unwrap();
    assert_eq!(success(dir.call(&["run", "main.mts"])), "ans=42\n");
    success(dir.call(&["compile", "main.mts", "-o", "mts-app"]));
    assert_eq!(success(Command::new(dir.0.join("mts-app")).output().unwrap()), "ans=42\n");
}

#[cfg(feature = "http")]
#[test]
fn cli_node_flag_enables_real_fs_and_outbound_fetch() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for _ in 0..5 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
            }
            let body = b"pong-from-host";
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(reply.as_bytes()).unwrap();
            stream.write_all(body).unwrap();
            stream.flush().unwrap();
        }
    });

    let dir = Directory::new();
    let cache = dir.0.join("cache");
    fs::write(
        dir.0.join("client.ts"),
        format!(
            "import {{ writeFileSync, readFileSync }} from 'node:fs';\n\
             async function main(): Promise<void> {{\n\
               const res = await fetch('http://{addr}/ping');\n\
               const text = await res.text();\n\
               writeFileSync('out.txt', text + '!');\n\
               console.log(res.status, readFileSync('out.txt', 'utf8'));\n\
             }}\n\
             main().catch((err: unknown) => {{ console.error('FETCH_ERR:', err); process.exitCode = 1; }});\n"
        ),
    )
    .unwrap();

    let run_out = Command::new(env!("CARGO_BIN_EXE_offscript"))
        .current_dir(&dir.0)
        .env("OFFSCRIPT_CACHE_DIR", &cache)
        .args(["run", "--node", "client.ts"])
        .output()
        .unwrap();
    assert_eq!(success(run_out), "200 pong-from-host!\n");

    let compile_out = Command::new(env!("CARGO_BIN_EXE_offscript"))
        .current_dir(&dir.0)
        .env("OFFSCRIPT_CACHE_DIR", &cache)
        .args(["compile", "--node", "client.ts", "-o", "client-bin"])
        .output()
        .unwrap();
    assert!(compile_out.status.success(), "{}", String::from_utf8_lossy(&compile_out.stderr));
    let bin_out = Command::new(dir.0.join("client-bin"))
        .current_dir(&dir.0)
        .env("OFFSCRIPT_CACHE_DIR", &cache)
        .output()
        .unwrap();
    assert_eq!(success(bin_out), "200 pong-from-host!\n");

    // Whole linking can retain offscript:fetch and eliminate offscript:node.
    // No process or fs references should be needed to enable the transport.
    // An unknown integrity token is ignored even when its text is two-byte.
    fs::write(
        dir.0.join("fetch-only.mjs"),
        format!(
            "try {{ const r = await fetch('http://{addr}/ping', {{integrity:'unknown-☀'}}); console.log(r.status, await r.text()); }}\n\
             catch (e) {{ console.log(e.message); }}\n"
        ),
    ).unwrap();
    let tool = Standalone { dir: &dir, cache };
    let expected = "200 pong-from-host\n";
    assert_eq!(success(dir.call(&["run", "--node", "--link", "whole", "fetch-only.mjs"])), expected);
    success(tool.compile(&["--node", "fetch-only.mjs", "-o", "fetch-only"]));
    assert_eq!(success(tool.run("fetch-only", &[], &[])), expected);
    assert_eq!(success(tool.run("fetch-only", &[], &[("OFFSCRIPT_STANDALONE_FORCE_WASM", "1".as_ref())])), expected);
    server.join().unwrap();

    success(tool.compile(&["fetch-only.mjs", "-o", "plain"]));
    assert_eq!(success(tool.run("plain", &[], &[])), "no fetch handler is installed\n");
}

#[cfg(feature = "http")]
fn http_send(address: &str, method: &str, path: &str, body: &str) -> std::net::TcpStream {
    use std::time::Duration;
    let timeout = Duration::from_secs(10);
    let mut socket = std::net::TcpStream::connect_timeout(&address.parse().unwrap(), timeout).unwrap();
    socket.set_read_timeout(Some(timeout)).unwrap();
    socket.set_write_timeout(Some(timeout)).unwrap();
    write!(
        socket,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    socket
}

#[cfg(feature = "http")]
fn http_receive(mut socket: std::net::TcpStream) -> String {
    use std::io::Read;
    let mut response = String::new();
    socket.read_to_string(&mut response).unwrap();
    let status = response.lines().next().unwrap_or_default().to_owned();
    let body = response.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    format!("{status} {body}")
}

#[cfg(feature = "http")]
fn start_http(dir: &std::path::Path, program: &std::path::Path, args: &[&str], workers: usize) -> (CliServer, String) {
    use std::io::{BufRead, BufReader};
    let mut server = CliServer(
        Command::new(program)
            .current_dir(dir)
            .args(args)
            .args(["--listen", "127.0.0.1:0", "--workers"])
            .arg(workers.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut errors = String::new();
    let mut address = None;
    for line in BufReader::new(server.0.stderr.as_mut().unwrap()).lines() {
        let line = line.unwrap();
        if let Some(rest) = line.strip_prefix("Listening on http://") {
            address = rest.split_whitespace().next().map(str::to_owned);
            break;
        }
        errors.push_str(&line);
    }
    let address = address.unwrap_or_else(|| panic!("{program:?} {args:?} did not start: {errors}"));
    (server, address)
}

#[cfg(all(feature = "http", target_os = "linux"))]
#[test]
fn serve_affinity_pins_only_http_workers() {
    use std::os::unix::process::CommandExt;
    // SAFETY: a zeroed set is valid, and the kernel writes at most its size.
    let (cpus, pair) = unsafe {
        let size = std::mem::size_of::<libc::cpu_set_t>();
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        assert_eq!(libc::sched_getaffinity(0, size, &mut set), 0);
        let cpus: Vec<_> = (0..libc::CPU_SETSIZE as usize)
            .filter(|&cpu| libc::CPU_ISSET(cpu, &set)).take(2).collect();
        let mut pair: libc::cpu_set_t = std::mem::zeroed();
        for &cpu in &cpus { libc::CPU_SET(cpu, &mut pair); }
        (cpus, pair)
    };
    if cpus.len() < 2 { return; }
    let dir = Directory::new();
    fs::write(dir.0.join("fetch.mjs"), "export default { fetch() { return new Response('ok'); } };").unwrap();
    fs::write(dir.0.join("node.mjs"),
        "import http from 'node:http'; http.createServer((_, res) => res.end('ok')).listen(0);").unwrap();
    let serve = |entry: &str, workers: &str| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_offscript"));
        command.current_dir(&dir.0)
            .env("OFFSCRIPT_CACHE_DIR", dir.0.join("cache"))
            .env("OFFSCRIPT_HTTP_AFFINITY", "1")
            .env_remove("OFFSCRIPT_TIER_CPUS")
            .args(["serve", entry, "--listen", "127.0.0.1:0", "--workers", workers])
            .stdout(Stdio::null()).stderr(Stdio::piped());
        // SAFETY: the hook makes one system call and does not allocate.
        unsafe {
            command.pre_exec(move || {
                match libc::sched_setaffinity(0, std::mem::size_of_val(&pair), &pair) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                }
            });
        }
        command
    };
    for entry in ["fetch.mjs", "node.mjs"] {
        let refused = serve(entry, "1").output().unwrap();
        let error = String::from_utf8_lossy(&refused.stderr);
        assert!(!refused.status.success() && error.contains("2 CPU(s) are allowed for 1 worker(s)"), "{error}");

        let mut server = CliServer(serve(entry, "2").spawn().unwrap());
        let mut lines = std::io::BufRead::lines(std::io::BufReader::new(server.0.stderr.take().unwrap()));
        assert!(lines.by_ref().any(|line| line.unwrap().starts_with("Listening on ")), "{entry} did not start");
        let mut workers = Vec::new();
        for task in fs::read_dir(format!("/proc/{}/task", server.0.id())).unwrap() {
            // A startup helper can exit during the scan.
            let Ok(status) = fs::read_to_string(task.unwrap().path().join("status")) else { continue };
            let field = |name| status.lines().find_map(|line| line.strip_prefix(name)).unwrap().trim();
            let allowed = field("Cpus_allowed_list:");
            if field("Name:").starts_with("offscript-http") {
                workers.push(allowed.parse::<usize>().unwrap());
            } else {
                assert!(allowed.parse::<usize>().is_err(), "{entry}: {} is pinned to {allowed}", field("Name:"));
            }
        }
        workers.sort_unstable();
        assert_eq!(workers, cpus, "{entry}");
    }
}

/// Starts `program args` as an HTTP server on a free port and returns each
/// request's response (status line and body), then stops it.
#[cfg(feature = "http")]
fn http_responses(dir: &std::path::Path, program: &std::path::Path, args: &[&str], requests: &[(&str, &str, &str)]) -> Vec<String> {
    let (_server, address) = start_http(dir, program, args, 1);
    requests.iter().map(|(method, path, body)| {
        http_receive(http_send(&address, method, path, body))
    }).collect()
}

#[cfg(feature = "http")]
fn start_traced_http(dir: &Directory, entry: &str, workers: usize, eager: bool)
    -> (CliServer, String, fs::File, String)
{
    use std::io::Read;
    use std::time::{Duration, Instant};
    let log = dir.0.join("server.log");
    let mut command = Command::new(env!("CARGO_BIN_EXE_offscript"));
    command.current_dir(&dir.0)
        .env("OFFSCRIPT_CACHE_DIR", dir.0.join("cache"))
        .env("OFFSCRIPT_TIER_STATS", "1")
        .env("OFFSCRIPT_TIER_THREADS", "1")
        .env_remove("OFFSCRIPT_TEST262_CACHE_DIR")
        .env_remove("OFFSCRIPT_ADAPTIVE")
        .env_remove("OFFSCRIPT_TIER_THRESHOLD")
        .env_remove("OFFSCRIPT_TIER_CACHE")
        .env_remove("OFFSCRIPT_LAZY_NATIVE_CACHE")
        .env_remove("OFFSCRIPT_MODULE_CACHE")
        .args(["serve", entry, "--listen", "127.0.0.1:0", "--workers"])
        .arg(workers.to_string())
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log).unwrap());
    if eager { command.args(["--link", "whole"]); }
    let mut server = CliServer(command.spawn().unwrap());
    let mut stderr = fs::File::open(&log).unwrap();
    let mut trace = String::new();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        stderr.read_to_string(&mut trace).unwrap();
        if let Some((addr, _)) = trace.lines()
            .find_map(|line| line.strip_prefix("Listening on http://")?.split_once(' '))
        {
            assert!(!trace.contains("offscript-tier-http:") && !trace.contains("offscript-tier-up-install:"), "{trace}");
            return (server, addr.to_owned(), stderr, trace);
        }
        assert!(server.0.try_wait().unwrap().is_none() && Instant::now() < deadline,
            "{entry} failed to start (eager={eager}): {trace}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(all(feature = "adaptive-codegen", unix, any(target_arch = "x86_64", target_arch = "aarch64")))]
#[test]
fn serve_learns_across_live_requests_and_keeps_state() {
    use std::io::Read;
    use std::time::{Duration, Instant};

    let dir = Directory::new();
    fs::write(dir.0.join("counter.mjs"), r#"
        export function counter() {
            let n = 0;
            return function next(step) { n += step; return n; };
        }
    "#).unwrap();
    fs::write(dir.0.join("app.mjs"), r#"
        import { counter } from "./counter.mjs";
        const next = counter();
        export default { fetch(req) {
            return new Response(String(next(req.method === "PUT" ? 7 : 1)));
        } };
    "#).unwrap();

    // A dispatcher temporarily owns its workers while taking requests.
    // Exercise the entire path from measured code to an installed layout.
    let (_server, address, mut stderr, mut trace) = start_traced_http(&dir, "app.mjs", 1, false);
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut total = 0;
    for i in 1..=65536 {
        let (method, step) = if i % 13 == 0 { ("PUT", 7) } else { ("GET", 1) };
        total += step;
        let response = http_receive(http_send(&address, method, "/", ""));
        assert_eq!(response, format!("HTTP/1.1 200 OK {total}"));
        if i % 128 != 0 { continue; }
        stderr.read_to_string(&mut trace).unwrap();
        if trace.contains("offscript-tier-layout:") {
            let response = http_receive(http_send(&address, "PUT", "/", ""));
            assert_eq!(response, format!("HTTP/1.1 200 OK {}", total + 7));
            return;
        }
        if Instant::now() > deadline { break; }
    }
    panic!("no live replacement: {trace}");
}

#[cfg(feature = "http")]
#[test]
fn serve_promotes_live_handler_without_losing_closures_or_pending_requests() {
    use std::io::Read;
    use std::time::{Duration, Instant};

    let dir = Directory::new();
    // In the module case the handler must observe a live count imported
    // from another unit. Neither form can restart the app or lose the
    // pending resolver, captured total or identity of the shared object.
    let counter = r#"
        const state = {};
        let count = 0;
        function increment() { count++; }
    "#;
    let handler = r#"
        function makeHandler(alias) {
            var total = 40, release;
            return function handle(request) {
                if (request.method === "POST") {
                    return new Promise(function (resolve) { release = resolve; });
                }
                if (!release) return new Response("waiting");
                total += request.method === "PUT" ? 7 : 1;
                increment();
                var text = count + ":" + total + ":" + (state === alias);
                if (request.method === "PUT") release(new Response("released " + text));
                return new Response(text);
            };
        }
    "#;
    fs::write(dir.0.join("app.js"), format!("{counter}{handler}serve(makeHandler(state));")).unwrap();
    fs::write(dir.0.join("counter.mjs"), format!("{counter}export {{ state, count, increment }};")).unwrap();
    fs::write(dir.0.join("app.mjs"), format!(r#"
        import {{ state, count, increment }} from "./counter.mjs";
        {handler}
        export default {{ fetch: makeHandler(state) }};
    "#)).unwrap();

    for (entry, eager) in [("app.js", false), ("app.mjs", false), ("app.js", true)] {
        let (_server, address, mut stderr, mut trace) = start_traced_http(&dir, entry, 1, eager);
        let held = http_send(&address, "POST", "/hold", "");
        let request = |method| http_receive(http_send(&address, method, "/counter", ""));
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut calls = 0;
        let mut queued = None;
        loop {
            let result = request("GET");
            // The two connections may be accepted in either order.
            if calls != 0 || result != "HTTP/1.1 200 OK waiting" {
                calls += 1;
                assert_eq!(result, format!("HTTP/1.1 200 OK {calls}:{}:true", 40 + calls));
            }
            stderr.read_to_string(&mut trace).unwrap();
            if calls == 12 {
                let tier0 = trace.lines().filter_map(|line| line.strip_prefix("offscript-tier0: "))
                    .any(|line| !line.starts_with("0 "));
                assert_eq!(tier0, !eager, "{entry}: {trace}");
                if eager {
                    assert!(!trace.contains("offscript-tier-http:"), "{trace}");
                    break;
                }
                let json = trace.lines().find_map(|line| line.strip_prefix("offscript-tier-http: "))
                    .unwrap_or_else(|| panic!("{entry}: no automatic promotion: {trace}"));
                let batch: serde_json::Value = serde_json::from_str(json).unwrap();
                let units = batch["namespaces"].as_u64().unwrap();
                let minimum = if entry.ends_with(".mjs") { 2 } else { 1 };
                assert!(units >= minimum && batch["functions"].as_u64().unwrap() >= units, "{entry}: {trace}");
                queued = Some(units);
            }
            // A compile alone does not replace any body. Wait until each
            // automatically queued namespace has installed native code.
            if let Some(units) = queued
                && trace.matches("offscript-tier-up-install:").count() as u64 >= units
            {
                break;
            }
            assert!(Instant::now() < deadline, "{entry}: no live promotion after {calls} requests: {trace}");
            if calls >= 12 || calls == 0 { std::thread::sleep(Duration::from_millis(10)); }
        }
        // Use a new method on the hot path and check both HTTP responses.
        let expected = format!("{}:{}:true", calls + 1, 40 + calls + 7);
        assert_eq!(request("PUT"), format!("HTTP/1.1 200 OK {expected}"));
        assert_eq!(http_receive(held), format!("HTTP/1.1 200 OK released {expected}"));
    }
}

#[cfg(feature = "http")]
#[test]
fn serve_promotes_active_modules_and_reuses_code_without_sharing_state() {
    use std::io::Read;
    use std::time::{Duration, Instant};

    fn events(trace: &str, prefix: &str) -> impl Iterator<Item = serde_json::Value> {
        // The worker may still be writing the last line.
        trace.split_inclusive('\n')
            .filter_map(move |line| line.strip_suffix('\n')?.strip_prefix(prefix))
            .map(|json| serde_json::from_str(json).unwrap())
    }

    let dir = Directory::new();
    // Exceed the small-program limit, so only modules used by a request
    // qualify. The first call to read() happens *after* installation.
    let cold: String = (0..65).map(|i| format!("export function cold{i}(x) {{ return x + {i}; }}\n")).collect();
    fs::write(dir.0.join("cold.mjs"), cold).unwrap();
    fs::write(dir.0.join("app.mjs"), r#"
        import "./cold.mjs";
        import { n, state, tick, read } from "./state.mjs";
        const alias = state;
        export default {
            fetch(request) {
                tick();
                const value = request.method === "PUT" ? read() : n;
                return new Response(value + ":" + alias.calls + ":" + (alias === state));
            }
        };
    "#).unwrap();

    // Two workers share a compilation. Restart once with the same graph,
    // then edit only the dependency without changing its source length.
    for (workers, step, hits) in [(2, 1, 1), (1, 1, 1), (1, 2, 0)] {
        fs::write(dir.0.join("state.mjs"), format!(r#"
            if (globalThis.ready) throw new Error("initialization repeated");
            globalThis.ready = true;
            export let n = 0;
            export const state = {{ calls: 0 }};
            export function tick() {{ n += {step}; state.calls++; }}
            export function read() {{ return n; }}
        "#)).unwrap();
        let (_server, address, mut stderr, mut trace) = start_traced_http(&dir, "app.mjs", workers, false);
        let entries = trace.lines().filter_map(|line| line.strip_prefix("offscript-tier0: interpreted module entry "));
        assert_eq!(entries.filter(|key| key.ends_with("state.mjs")).count(), workers, "{trace}");

        // The HTTP acceptor assigns fresh connections round-robin.
        let request = |method, calls| {
            for _ in 0..workers {
                let response = http_receive(http_send(&address, method, "/", ""));
                assert_eq!(response, format!("HTTP/1.1 200 OK {}:{calls}:true", step * calls));
            }
        };
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut calls = 0;
        let installs = loop {
            calls += 1;
            request("GET", calls);
            stderr.read_to_string(&mut trace).unwrap();
            let batches = events(&trace, "offscript-tier-http: ").collect::<Vec<_>>();
            if batches.len() == workers {
                let queued: u64 = batches.iter().map(|b| b["namespaces"].as_u64().unwrap()).sum();
                let installs = events(&trace, "offscript-tier-up-install: ").collect::<Vec<_>>();
                if installs.len() as u64 >= queued {
                    assert!(batches.iter().all(|b|
                        b["sampled"].as_u64().unwrap() > 64 && b["siblings"] == 1
                    ), "{trace}");
                    break installs;
                }
            }
            assert!(Instant::now() < deadline, "no module installation after {calls} requests: {trace}");
            std::thread::sleep(Duration::from_millis(10));
        };
        // Only the active dependency has two functions. Its cold sibling
        // must have joined the batch on both workers.
        let state = events(&trace, "offscript-tier-dispatch: ")
            .find(|e| e["ids"].as_array().unwrap().len() == 2)
            .unwrap_or_else(|| panic!("read() was not promoted with tick(): {trace}"));
        let installed = installs.iter()
            .filter(|e| e["base"] == state["base"] && e["module"] == true)
            .collect::<Vec<_>>();
        assert_eq!(installed.len(), workers, "{trace}");
        assert_eq!(installed.iter().filter(|e| e["cached"] == true).count(), hits, "{trace}");
        request("PUT", calls + 1);
    }
}

#[cfg(feature = "http")]
#[test]
fn tiered_http_methods_keep_class_context_and_live_imports() {
    let dir = Directory::new();
    fs::write(dir.0.join("state.mjs"), "export let n = 0; export function tick() { n++; }").unwrap();
    fs::write(dir.0.join("app.mjs"), r#"
        import { n, tick } from "./state.mjs";
        class Base {
            constructor(value) { this.value = value; }
            read() { return this.value; }
        }
        class Counter extends Base {
            add(x) { return this.value + n + x; }
            original() { return Counter; }
            inherited() { return super.read(); }
            write() { n = 0; }
            dynamic() { return eval("this.value"); }
        }
        const Original = Counter;
        const obj = new Counter(5);
        Counter = null;
        export default {
            fetch() {
                tick();
                let rejected = false;
                try { obj.write(); } catch (error) { rejected = error instanceof TypeError; }
                const ok = rejected && obj.original() === Original && obj.inherited() === 5 &&
                    obj.dynamic() === 5 && obj.add.name === "add" && obj.add.length === 1 &&
                    obj.add.call({ value: 4 }, 3) === obj.add(2);
                return new Response(ok ? String(obj.add(2)) : "bad class context");
            }
        };
    "#).unwrap();
    let responses = http_responses(&dir.0, std::path::Path::new(env!("CARGO_BIN_EXE_offscript")),
        &["serve", "app.mjs", "--link", "runtime"], &[("GET", "/", ""); 128]);
    for (i, response) in responses.iter().enumerate() {
        assert_eq!(response, &format!("HTTP/1.1 200 OK {}", i + 8));
    }
}

#[cfg(feature = "http")]
#[test]
fn http_module_graphs_import_node_modules_packages() {
    let dir = Directory::new();
    // An ES module package: conditional exports, a star re-export and
    // RegExp routing, as routers such as Hono's do.
    let router = dir.0.join("node_modules/tiny-router");
    fs::create_dir_all(router.join("dist")).unwrap();
    fs::write(
        router.join("package.json"),
        r#"{"name":"tiny-router","type":"module","exports":{".":{"import":"./dist/index.js","default":"./dist/index.js"}}}"#,
    )
    .unwrap();
    fs::write(router.join("dist/index.js"), "export * from './router.js';\n").unwrap();
    fs::write(
        router.join("dist/router.js"),
        r#"export class Router {
  #routes = [];
  get(pattern, handler) {
    this.#routes.push([new RegExp('^' + pattern.replace(/:(\w+)/g, '(?<$1>[^/]+)') + '$'), handler]);
    return this;
  }
  fetch(request) {
    const path = new URL(request.url).pathname;
    for (const [pattern, handler] of this.#routes) {
      const match = pattern.exec(path);
      if (match) return handler(request, { ...match.groups });
    }
    return new Response('not found', { status: 404 });
  }
}
"#,
    )
    .unwrap();
    // A CommonJS package (module.exports and a relative require).
    let greet = dir.0.join("node_modules/cjs-greet");
    fs::create_dir_all(&greet).unwrap();
    fs::write(greet.join("package.json"), r#"{"name":"cjs-greet","main":"index.js"}"#).unwrap();
    fs::write(
        greet.join("index.js"),
        "const prefix = require('./prefix.js');\nmodule.exports = { greet(name) { return prefix + name; } };\n",
    )
    .unwrap();
    fs::write(greet.join("prefix.js"), "module.exports = 'hello, ';\n").unwrap();
    // A checked TypeScript entry whose default export is the app object.
    fs::write(
        dir.0.join("app.ts"),
        "import { Router } from 'tiny-router';\n\
         import greeter from 'cjs-greet';\n\
         const app = new Router()\n\
           .get('/hello/:name', (_request: Request, params: Record<string, string>) => new Response(greeter.greet(params['name'] ?? '?')))\n\
           .get('/health', (req) => Response.json({ ok: req.method === 'GET' }))\n\
           .get('/meta', () => Response.json({ module: import.meta.url.endsWith('/app.ts') }));\n\
         export default app;\n",
    )
    .unwrap();
    // A function with a fetch method, and an object literal whose fetch
    // reads `this`.
    fs::write(
        dir.0.join("function.ts"),
        "import greeter from 'cjs-greet';\n\
         function app(): string { return 'called'; }\n\
         app.fetch = (request: Request) => new Response(greeter.greet(new URL(request.url).pathname));\n\
         export default app;\n",
    )
    .unwrap();
    fs::write(
        dir.0.join("object.mjs"),
        "import { Router } from 'tiny-router';\n\
         import greeter from 'cjs-greet';\n\
         const router = new Router().get('/x/:id', (_, params) => new Response(greeter.greet(params.id)));\n\
         export default { prefix: 'object ', fetch(request) { return router.fetch(request).text().then(text => new Response(this.prefix + text)); } };\n",
    )
    .unwrap();
    // Classic scripts keep serve().
    fs::write(dir.0.join("classic.ts"), "serve((request: Request) => new Response('classic ' + new URL(request.url).pathname));\n").unwrap();
    fs::write(dir.0.join("classic.js"), "serve((request) => new Response('classic ' + new URL(request.url).pathname));\n").unwrap();
    // HTTP dispatch cannot suspend module evaluation.
    fs::write(dir.0.join("await.mjs"), "import 'cjs-greet';\nawait 0;\nexport default { fetch() { return new Response(''); } };\n").unwrap();

    success(dir.call(&["compile", "--runtime", "http", "--wasm", "app.ts", "-o", "app.wasm"]));
    let offscript = PathBuf::from(env!("CARGO_BIN_EXE_offscript"));
    let app = [("GET", "/hello/world", ""), ("GET", "/health", ""), ("GET", "/meta", ""), ("GET", "/missing", "")];
    let expected = ["HTTP/1.1 200 OK hello, world", "HTTP/1.1 200 OK {\"ok\":true}", "HTTP/1.1 200 OK {\"module\":true}", "HTTP/1.1 404 Not Found not found"];
    for args in [&["serve", "app.ts"][..], &["serve", "app.wasm"]] {
        assert_eq!(http_responses(&dir.0, &offscript, args, &app), expected, "{args:?}");
    }
    assert_eq!(
        http_responses(&dir.0, &offscript, &["serve", "function.ts"], &[("GET", "/fn", "")]),
        ["HTTP/1.1 200 OK hello, /fn"]
    );
    assert_eq!(
        http_responses(&dir.0, &offscript, &["serve", "object.mjs"], &[("GET", "/x/7", "")]),
        ["HTTP/1.1 200 OK object hello, 7"]
    );
    for script in ["classic.ts", "classic.js"] {
        assert_eq!(
            http_responses(&dir.0, &offscript, &["serve", script], &[("GET", "/c", "")]),
            ["HTTP/1.1 200 OK classic /c"]
        );
    }
    // A standalone executable embeds the packages.
    success(dir.call(&["compile", "--runtime", "http", "object.mjs", "-o", "object-app"]));
    fs::rename(dir.0.join("node_modules"), dir.0.join("moved")).unwrap();
    assert_eq!(
        http_responses(&dir.0, &dir.0.join("object-app"), &[], &[("GET", "/x/8", "")]),
        ["HTTP/1.1 200 OK object hello, 8"]
    );
    fs::rename(dir.0.join("moved"), dir.0.join("node_modules")).unwrap();
    // compile never writes over a package file, for either entry kind.
    for entry in ["app.ts", "object.mjs"] {
        let output = dir.call(&["compile", "--runtime", "http", "--wasm", entry, "-o", "node_modules/cjs-greet/prefix.js"]);
        assert!(String::from_utf8_lossy(&output.stderr).contains("output must not overwrite a module source file"), "{entry}");
    }
    assert_eq!(fs::read_to_string(greet.join("prefix.js")).unwrap(), "module.exports = 'hello, ';\n");
    let output = dir.call(&["compile", "--runtime", "http", "--wasm", "await.mjs", "-o", "await.wasm"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success() && stderr.contains("HTTP modules do not yet support top-level await"), "{stderr}");
}

#[cfg(feature = "http")]
#[test]
fn serve_node_captures_listen_and_isolates_workers() {
    use std::io::Read;
    let dir = Directory::new();
    // The application's requested port must never be bound, even transiently.
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    fs::write(dir.0.join("app.mjs"), r#"
        import http from 'node:http';
        let count = 0, address;
        const server = http.createServer((req, res) => {
          let body = '';
          req.setEncoding('utf8');
          req.on('data', chunk => { body += chunk });
          req.on('end', () => {
            res.writeHead(201, {'X-Method': req.method});
            res.end([address, ++count, req.headers.host, req.url, body].join(' '));
          });
        });
        server.listen(PORT, '127.0.0.1', () => {
          const bound = server.address();
          address = bound.address + ':' + bound.port;
        });
    "#.replace("PORT", &occupied.local_addr().unwrap().port().to_string())).unwrap();
    let cli = std::path::Path::new(env!("CARGO_BIN_EXE_offscript"));
    let (_server, address) = start_http(&dir.0, cli, &["serve", "app.mjs"], 2);
    // New connections alternate between two independently initialized stores.
    for count in [1, 1, 2, 2] {
        let mut reply = String::new();
        http_send(&address, "POST", "/echo?q=one", "payload").read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 201 "), "{reply}");
        assert!(reply.to_ascii_lowercase().contains("\r\nx-method: post\r\n"), "{reply}");
        assert!(reply.ends_with(&format!("\r\n\r\n{address} {count} localhost /echo?q=one payload")), "{reply}");
    }
}

#[cfg(feature = "http")]
#[test]
fn serve_node_preserves_raw_headers_and_stream_setup() {
    use std::io::Read;
    let dir = Directory::new();
    let cli = std::path::Path::new(env!("CARGO_BIN_EXE_offscript"));
    for (options, argc) in [("{}", 0), ("{IncomingMessage: Custom}", 1)] {
        fs::write(dir.0.join("server.mjs"), r#"
            import http from 'node:http';
            import { setDefaultHighWaterMark } from 'node:stream';
            setDefaultHighWaterMark(false, 9876);
            class Custom extends http.IncomingMessage {
              constructor(...args) { super(...args); this.argc = args.length; }
            }
            let last;
            http.createServer(OPTIONS, (req, res) => {
              const raw = req.rawHeaders, rs = req._readableState, ws = res._writableState;
              const fresh = !last || (last[0] !== raw && last[1] !== req.socket &&
                last[2] !== rs.buffer && last[3] !== ws.onwrite);
              last = [raw, req.socket, rs.buffer, ws.onwrite];
              const i = raw.indexOf('x-pair');
              res.end([req.url, req.headers.host, req.headers['x-pair'], req.headers.cookie,
                raw.slice(i, i + 4).join('/'), req.headersDistinct['x-pair'].join('/'),
                req.readableHighWaterMark, res.writableHighWaterMark, rs.autoDestroy,
                ws.autoDestroy, ws.decodeStrings, ws.emitClose, fresh, req.argc || 0].join('|'));
            }).listen(0);
        "#.replace("OPTIONS", options)).unwrap();
        let (_server, address) = start_http(&dir.0, cli, &["serve", "server.mjs"], 1);
        for _ in 0..2 {
            let mut socket = std::net::TcpStream::connect(&address).unwrap();
            socket.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
            socket.write_all(b"GET /some%20path?url=https://x/a HTTP/1.1\r\nHost: localhost\r\n\
                X-Pair: a\r\nx-pair: b\r\nCookie: a=1\r\nCookie: b=2\r\nConnection: close\r\n\r\n").unwrap();
            let mut reply = String::new();
            socket.read_to_string(&mut reply).unwrap();
            assert!(reply.ends_with(&format!("\r\n\r\n/some%20path?url=https://x/a|localhost|a, b|a=1; b=2|\
                x-pair/a/x-pair/b|a/b|9876|9876|true|false|true|true|true|{argc}")), "{reply}");
        }
    }
}

#[cfg(feature = "http")]
#[test]
fn serve_node_automatic_access_is_read_only_and_project_local() {
    let dir = Directory::new();
    let app = dir.0.join("app");
    fs::create_dir(&app).unwrap();
    fs::write(dir.0.join("outside"), "private").unwrap();
    fs::write(app.join("asset"), "public").unwrap();
    fs::write(app.join(".env.local"), "private").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("../outside", app.join("link")).unwrap();
    #[cfg(not(unix))]
    fs::write(app.join("link"), "private").unwrap();
    fs::write(app.join("app.mjs"), r#"
        import http from 'node:http';
        import fs from 'node:fs';
        const read = path => {
          try { return fs.readFileSync(path, 'utf8'); } catch (e) { return e.code; }
        };
        http.createServer((req, res) => {
          let write = 'ok';
          try { fs.writeFileSync('marker', 'x'); } catch (e) { write = e.code; }
          res.end([read('asset'), read('.env.local'), read('../outside'), read('link'),
                   write, Boolean(process.env.PATH)].join(' '));
        }).listen(3000);
    "#).unwrap();
    let cli = std::path::Path::new(env!("CARGO_BIN_EXE_offscript"));
    let (_auto, address) = start_http(&app, cli, &["serve", "app.mjs"], 1);
    let auto = http_receive(http_send(&address, "GET", "/", ""));
    assert!(auto.starts_with("HTTP/1.1 200 OK public EACCES EACCES "), "{auto}");
    #[cfg(unix)]
    assert!(auto.ends_with("EACCES EACCES false"), "{auto}");
    assert!(!app.join("marker").exists());
    let (_trusted, address) = start_http(&app, cli, &["serve", "--node", "app.mjs"], 1);
    let trusted = http_receive(http_send(&address, "GET", "/", ""));
    assert_eq!(trusted, "HTTP/1.1 200 OK public private private private ok true");
    assert!(app.join("marker").exists());
}

#[cfg(feature = "http")]
#[test]
fn serve_node_cancels_timed_out_handlers_and_requires_a_listener() {
    use std::time::{Duration, Instant};
    let dir = Directory::new();
    let cli = std::path::Path::new(env!("CARGO_BIN_EXE_offscript"));
    fs::write(dir.0.join("entry.mjs"), "import './listener.mjs';").unwrap();
    fs::write(dir.0.join("listener.mjs"), r#"
        import { createServer } from 'node:http';
        import { writeFileSync } from 'node:fs';
        let closed = 0;
        createServer((req, res) => {
          if (req.url === '/wait') {
            res.once('close', () => { closed++ });
            writeFileSync('waiting', 'yes');
            return;
          }
          if (req.url === '/spin') { while (true) {} }
          res.end(String(closed));
        }).listen(0);
    "#).unwrap();
    // --node opts in when the actual listener is hidden behind an import.
    let (_server, address) = start_http(&dir.0, cli,
        &["serve", "--node", "--timeout-ms", "500", "--max-requests", "1", "entry.mjs"], 1);
    let request = |path| http_receive(http_send(&address, "GET", path, ""));
    let waiting = http_send(&address, "GET", "/wait", "");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !dir.0.join("waiting").exists() {
        assert!(Instant::now() < deadline, "handler never started");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(request("/status").starts_with("HTTP/1.1 503 "));
    let reply = http_receive(waiting);
    assert!(reply.starts_with("HTTP/1.1 504 "), "{reply}");
    let await_closes = |count| {
        let deadline = Instant::now() + Duration::from_secs(5);
        let expected = format!("HTTP/1.1 200 OK {count}");
        loop {
            let reply = request("/status");
            if reply == expected { return; }
            assert!(Instant::now() < deadline, "request still pending after timeout: {reply}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    await_closes(1);
    // The canceled ticket must never close the socket of a later handler.
    // Send both requests at once so Hyper already has the next head on timeout.
    {
        use std::io::{Read, Write};
        let mut stream = std::net::TcpStream::connect(&address).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        stream.write_all(concat!(
            "GET /wait HTTP/1.1\r\nHost: localhost\r\n\r\n",
            "GET /status HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        ).as_bytes()).unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 504 "), "{reply}");
        assert!(reply.to_ascii_lowercase().contains("\r\nconnection: close\r\n"), "{reply}");
        assert_eq!(reply.matches("HTTP/1.1").count(), 1, "{reply}");
    }
    await_closes(2);
    // A synchronous interruption must retire just this worker's Store.
    let reply = request("/spin");
    assert!(reply.starts_with("HTTP/1.1 500 ") || reply.starts_with("HTTP/1.1 504 "), "{reply}");
    assert_eq!(request("/status"), "HTTP/1.1 200 OK 0");

    fs::write(dir.0.join("empty.mjs"), "import http from 'node:http'; http.createServer();").unwrap();
    let error = failure(dir.call(&["serve", "--node", "--listen", "127.0.0.1:0", "empty.mjs"]));
    assert!(error.contains("listen"), "{error}");
    fs::write(dir.0.join("two.mjs"), "import http from 'node:http'; http.createServer().listen(0); http.createServer().listen(0);").unwrap();
    let error = failure(dir.call(&["serve", "--listen", "127.0.0.1:0", "two.mjs"]));
    assert!(error.contains("only one Node HTTP listener"), "{error}");
}

#[cfg(feature = "http")]
#[test]
fn serve_node_commonjs_can_fetch_itself_and_close() {
    use std::time::{Duration, Instant};
    let dir = Directory::new();
    let cli = std::path::Path::new(env!("CARGO_BIN_EXE_offscript"));
    fs::write(dir.0.join("app.cjs"), r#"
        const http = require('node:http');
        const os = require('node:os');
        const server = http.createServer(async (req, res) => {
          if (req.url === '/port') return res.end(String(server.address().port));
          const host = Object.values(os.networkInterfaces()).flat().find(a => a.internal && a.family === 'IPv4');
          const response = await fetch('http://' + host.address + ':' + process.env.PORT + '/port');
          res.end(process.env.HOST + ':' + await response.text());
          server.close();
        });
        server.listen(0);
    "#).unwrap();
    let (mut server, address) = start_http(&dir.0, cli, &["serve", "app.cjs"], 1);
    let reply = http_receive(http_send(&address, "GET", "/", ""));
    assert_eq!(reply, format!("HTTP/1.1 200 OK {address}"));
    let deadline = Instant::now() + Duration::from_secs(5);
    while server.0.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "server.close() failed to stop the CLI");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(server.0.wait().unwrap().success());
}

#[cfg(feature = "http")]
#[test]
fn serve_node_local_js_require_survives_whole_linking() {
    let dir = Directory::new();
    let cli = std::path::Path::new(env!("CARGO_BIN_EXE_offscript"));
    fs::write(dir.0.join("server.js"), r#"
        const {createServer} = require('node:http');
        createServer((req, res) => res.end('hello')).listen(3000);
    "#).unwrap();
    assert_eq!(
        http_responses(&dir.0, cli, &["serve", "server.js", "--link", "whole"], &[("GET", "/", "")]),
        ["HTTP/1.1 200 OK hello"]
    );
}

#[test]
fn node_http_handle_fetch_closes_each_virtual_socket_once() {
    let dir = Directory::new();
    fs::write(dir.0.join("sockets.mjs"), r#"
        import http from 'node:http';
        const counts = new Map();
        const controller = new AbortController();
        const server = http.createServer((req, res) => {
          if (req.url === '/throw') {
            res.on('error', () => {});
            throw new Error('handler failed');
          }
          if (req.url === '/abort') return controller.abort();
          if (req.url === '/cancel') return res.write('partial');
          if (req.url === '/invalid') return res.writeHead(600).write('invalid');
          if (req.url === '/detach') res.detachSocket(req.socket);
          if (req.url === '/stream') res.write('stream ');
          res.end('ok');
        });
        server.on('connection', socket => {
          counts.set(socket, 0);
          socket.on('close', () => counts.set(socket, counts.get(socket) + 1));
        });
        for (const path of ['buffer', 'stream', 'detach', 'cancel', 'throw', 'abort', 'invalid']) {
          const init = path === 'abort' ? {signal: controller.signal} : {};
          try {
            const response = await server.handleFetch(new Request('http://local/' + path, init));
            if (path === 'cancel') await response.body.cancel();
            else console.log(await response.text());
          } catch (error) {
            if (path !== 'throw' && path !== 'abort' && path !== 'invalid') throw error;
            console.log(path);
          }
        }
        await new Promise(resolve => setImmediate(resolve));
        console.log([...counts.values()].join(','));
    "#).unwrap();
    assert_eq!(
        success(dir.call(&["run", "--node", "sockets.mjs"])),
        "ok\nstream ok\nok\nthrow\nabort\ninvalid\n1,1,1,1,1,1,1\n"
    );
}

#[cfg(feature = "http")]
#[test]
fn node_http_header_guards_preserve_string_hooks() {
    let dir = Directory::new();
    fs::write(dir.0.join("headers.js"), include_str!("js/node-http-header-guards.js")).unwrap();
    assert_eq!(
        success(dir.call(&["run", "--node", "headers.js"])),
        include_str!("js/node-http-header-guards.stdout")
    );
}

#[cfg(feature = "http")]
#[test]
fn node_http_response_framing_and_callbacks() {
    let dir = Directory::new();
    fs::write(dir.0.join("responses.js"), include_str!("js/node-http-fast-responses.js")).unwrap();
    assert_eq!(
        success(dir.call(&["run", "--node", "responses.js"])),
        include_str!("js/node-http-fast-responses.stdout")
    );
}

#[test]
fn node_immediates_run_their_ticks_and_jobs_before_the_next() {
    let dir = Directory::new();
    fs::write(dir.0.join("immediate.js"), include_str!("js/node-immediate-order.js")).unwrap();
    assert_eq!(
        success(dir.call(&["run", "--node", "immediate.js"])),
        include_str!("js/node-immediate-order.node.stdout")
    );
}

#[test]
fn node_ticks_and_event_tables_behave_as_in_node() {
    let dir = Directory::new();
    for (script, stdout) in [
        (include_str!("js/wave11-next-tick.js"), include_str!("js/wave11-next-tick.node.stdout")),
        (include_str!("js/wave11-event-tables.js"), include_str!("js/wave11-event-tables.node.stdout")),
        (include_str!("js/wave12-immediate-batches.js"), include_str!("js/wave12-immediate-batches.node.stdout")),
    ] {
        fs::write(dir.0.join("test.js"), script).unwrap();
        assert_eq!(success(dir.call(&["run", "--node", "test.js"])), stdout);
    }
}

#[cfg(feature = "http")]
#[test]
fn serve_node_immediates_run_their_jobs_before_the_next() {
    let dir = Directory::new();
    let cli = std::path::Path::new(env!("CARGO_BIN_EXE_offscript"));
    fs::write(dir.0.join("server.js"), r#"
        const {createServer} = require('node:http');
        createServer((req, res) => {
          const log = [];
          setImmediate(() => {
            log.push('i1');
            Promise.resolve().then(() => log.push('m1'));
            process.nextTick(() => log.push('t1'));
          });
          setImmediate(async () => { log.push('i2'); await null; log.push('m2'); });
          setImmediate(() => {
            addEventListener('error', event => {
              event.preventDefault();
              log.push(event.error.message);
            }, { once: true });
            process.nextTick(() => { throw new Error('caught'); });
            process.nextTick(() => log.push('after'));
          });
          setImmediate(() => res.end(log.join(' ')));
        }).listen(3000);
    "#).unwrap();
    let request = ("GET", "/", "");
    assert_eq!(
        http_responses(&dir.0, cli, &["serve", "server.js"], &[request, request]),
        ["HTTP/1.1 200 OK i1 t1 m1 i2 m2 caught after"; 2]
    );
}

#[test]
fn node_events_listener_tables_see_every_mutation() {
    let dir = Directory::new();
    fs::write(dir.0.join("events.js"), include_str!("js/node-events-listener-table.js")).unwrap();
    assert_eq!(success(dir.call(&["run", "--node", "events.js"])), "ok\n");
}

#[cfg(feature = "http")]
#[test]
fn node_http_one_step_end_matches_the_general_stream_path() {
    let dir = Directory::new();
    fs::write(dir.0.join("end.js"), include_str!("js/node-http-one-step-end.js")).unwrap();
    assert_eq!(
        success(dir.call(&["run", "--node", "end.js"])),
        include_str!("js/node-http-one-step-end.stdout")
    );
}

#[cfg(feature = "http")]
#[test]
fn node_http_one_step_open_matches_the_ordinary_path() {
    let dir = Directory::new();
    fs::write(dir.0.join("open.js"), include_str!("js/node-http-open-exchange.js")).unwrap();
    assert_eq!(
        success(dir.call(&["run", "--node", "open.js"])),
        include_str!("js/node-http-open-exchange.stdout")
    );
}

#[cfg(feature = "http")]
#[test]
fn node_http_disconnect_cancels_only_the_abandoned_request() {
    use std::io::{BufRead, BufReader, Read};
    use std::net::TcpStream;
    use std::time::Duration;

    let dir = Directory::new();
    fs::write(dir.0.join("cancel.mjs"), r#"
        import http from 'node:http';
        const live = new Set();
        const aborted = [];
        let closed = 0, hang, watch, release;
        const hanging = new Promise(resolve => { hang = resolve });
        const watching = new Promise(resolve => { watch = resolve });
        const disconnected = new Promise(resolve => { release = resolve });
        const server = http.createServer(async (req, res) => {
          req.on('aborted', () => aborted.push(req.url));
          if (req.url === '/hang') {
            req.socket.on('close', release);
            return hang();
          }
          if (req.url === '/watch') {
            watch();
            await disconnected;
            return res.end('survived');
          }
          if (req.url === '/ready') {
            await Promise.all([hanging, watching]);
            return res.end('ready');
          }
          res.end([live.size, closed, aborted.join(',')].join(':'));
        });
        server.on('connection', socket => {
          live.add(socket);
          socket.on('close', () => { live.delete(socket); closed++; });
        });
        server.listen(0, '127.0.0.1', () => console.log(server.address().port));
    "#).unwrap();
    let mut child = CliServer(Command::new(env!("CARGO_BIN_EXE_offscript"))
        .current_dir(&dir.0)
        .args(["run", "--node", "cancel.mjs"])
        .stdout(Stdio::piped())
        .spawn().unwrap());
    let mut port = String::new();
    BufReader::new(child.0.stdout.take().unwrap()).read_line(&mut port).unwrap();
    let address = format!("127.0.0.1:{}", port.trim());
    let start = |path: &str| {
        let mut socket = TcpStream::connect(&address).unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(socket, "GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        socket
    };
    let abandoned = start("/hang");
    let mut other = start("/watch");
    // Pipeline a second request on the same TCP connection.
    write!(other, "GET /stats HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").unwrap();
    // Wait for both handlers to be pending, then disconnect without sending
    // more traffic. Cancellation must wake the other handler on its own.
    assert_eq!(http_receive(http_send(&address, "GET", "/ready", "")), "HTTP/1.1 200 OK ready");
    drop(abandoned);
    let mut reply = String::new();
    other.read_to_string(&mut reply).unwrap();
    assert!(reply.starts_with("HTTP/1.1 200 OK"), "{reply}");
    assert!(reply.contains("\r\n\r\nsurvivedHTTP/1.1 200 OK"), "{reply}");
    // Only this connection's socket, shared by both of its requests, is live.
    assert!(reply.ends_with("\r\n\r\n1:2:/hang"), "{reply}");
}

#[cfg(feature = "http")]
#[test]
fn node_http_exchange_teardown_matches_the_general_path() {
    let dir = Directory::new();
    fs::write(dir.0.join("teardown.js"), include_str!("js/http_exchange_teardown.js")).unwrap();
    assert_eq!(
        success(dir.call(&["run", "--node", "teardown.js"])),
        include_str!("js/http_exchange_teardown.stdout")
    );
}

#[cfg(feature = "http")]
#[test]
fn node_http_reuses_connection_sockets_for_fetch() {
    let dir = Directory::new();
    fs::write(dir.0.join("sockets.js"), include_str!("js/node-http-connection-sockets.js")).unwrap();
    assert_eq!(
        success(dir.call(&["run", "--node", "sockets.js"])),
        include_str!("js/node-http-connection-sockets.stdout")
    );
}

#[cfg(feature = "http")]
#[test]
fn node_http_keeps_one_socket_for_each_connection() {
    use std::io::{BufRead, BufReader, Read};
    use std::net::TcpStream;
    use std::time::{Duration, Instant};

    fn send(stream: &mut BufReader<TcpStream>, method: &str, path: &str, body: &str) {
        write!(
            stream.get_mut(),
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    }
    fn receive(stream: &mut BufReader<TcpStream>) -> (String, String) {
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert!(stream.read_line(&mut head).unwrap() != 0, "{head}");
        }
        let head = head.to_ascii_lowercase();
        let length = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .map_or(0, |value| value.parse().unwrap());
        let mut body = vec![0; length];
        stream.read_exact(&mut body).unwrap();
        (head, String::from_utf8(body).unwrap())
    }

    let dir = Directory::new();
    fs::write(dir.0.join("app.mjs"), r#"
        import http from 'node:http';
        let opened = 0, closed = 0;
        const server = http.createServer((req, res) => {
          const { socket } = req;
          if (req.url === '/stats') return res.end([opened, closed].join());
          if (req.url === '/refuse') return socket.destroy();
          if (req.url === '/later') setTimeout(() => socket.destroy(), 20);
          res.setTimeout(5000, () => {});
          res.end([socket.id, ++socket.count, socket.listenerCount('timeout')].join());
        });
        server.on('connection', (socket) => {
          socket.id = ++opened;
          socket.count = 0;
          socket.on('close', () => { closed++; });
        });
        server.listen(0, '127.0.0.1', () => console.log(server.address().port));
    "#).unwrap();
    for args in [
        &["run", "--node", "app.mjs"][..],
        &["serve", "app.mjs", "--listen", "127.0.0.1:0", "--workers", "1"],
    ] {
        let mut child = CliServer(Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .args(args)
            .stdout(Stdio::piped())
            .spawn().unwrap());
        let mut port = String::new();
        BufReader::new(child.0.stdout.take().unwrap()).read_line(&mut port).unwrap();
        let connect = || {
            let stream = TcpStream::connect(format!("127.0.0.1:{}", port.trim())).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            BufReader::new(stream)
        };
        // Pipelined requests, the first of which makes the template.
        let mut first = connect();
        for path in ["/a", "/b", "/c"] {
            send(&mut first, "GET", path, "");
        }
        for expected in ["1,1,0", "1,2,0", "1,3,0"] {
            assert_eq!(receive(&mut first).1, expected, "{args:?}");
        }
        // The handler does not read this body.
        send(&mut first, "POST", "/post", "body");
        assert_eq!(receive(&mut first).1, "1,4,0", "{args:?}");

        // Destroying an idle socket closes its connection, and only that one.
        let mut later = connect();
        send(&mut later, "GET", "/later", "");
        assert_eq!(receive(&mut later).1, "2,1,0", "{args:?}");
        assert_eq!(later.read_to_end(&mut Vec::new()).unwrap(), 0, "{args:?}");
        send(&mut first, "GET", "/stats", "");
        assert_eq!(receive(&mut first).1, "2,1", "{args:?}");

        // So does destroying it before a reply, which the client gets as a 500.
        let mut refused = connect();
        send(&mut refused, "GET", "/refuse", "");
        let (head, _) = receive(&mut refused);
        assert!(head.starts_with("http/1.1 500 "), "{head}");
        assert!(head.contains("\r\nconnection: close\r\n"), "{head}");
        assert_eq!(refused.read_to_end(&mut Vec::new()).unwrap(), 0, "{args:?}");

        // A client that leaves between requests ends its socket too.
        let mut idle = connect();
        send(&mut idle, "GET", "/idle", "");
        assert_eq!(receive(&mut idle).1, "4,1,0", "{args:?}");
        drop(idle);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            send(&mut first, "GET", "/stats", "");
            let (_, stats) = receive(&mut first);
            if stats == "4,3" { break; }
            assert!(stats == "4,2" && Instant::now() < deadline, "{args:?} {stats}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(feature = "http")]
#[test]
fn node_http_listen_dispatches_over_loopback_and_releases_port() {
    use std::io::{BufRead, BufReader, Read};
    use std::time::{Duration, Instant};

    let dir = Directory::new();
    fs::write(dir.0.join("listen.mjs"), r#"
        import http from 'node:http';
        const server = http.createServer(async (req, res) => {
          if (req.url === '/close') {
            server.close();
            return res.end('bye');
          }
          if (req.url === '/proxy') {
            const data = await fetch('http://127.0.0.1:' + server.address().port + '/inner');
            return res.end('proxy ' + await data.text());
          }
          if (req.url === '/inner') return res.end('ok');
          if (req.url === '/iter') {
            const response = new Response((async function*() {
              yield new TextEncoder().encode('hello ');
              yield 'world';
            })());
            return res.end(await response.text());
          }
          let body = '';
          req.setEncoding('utf8');
          req.on('data', (data) => { body += data });
          req.on('end', () => {
            res.writeHead(201, {'Set-Cookie':['a=1', 'b=2']});
            res.write('echo ');
            setTimeout(() => res.end(body), 1);
          });
        });
        server.listen({port: 0, host: '127.0.0.1', path: false}, () => {
          const { address, port } = server.address();
          const other = http.createServer();
          other.on('error', err => console.log(address + ':' + port, err.code));
          other.listen(port, address);
        });
    "#).unwrap();
    let mut child = CliServer(Command::new(env!("CARGO_BIN_EXE_offscript"))
        .current_dir(&dir.0)
        .args(["run", "--node", "listen.mjs"])
        .stdout(Stdio::piped())
        .spawn().unwrap());
    let mut stdout = BufReader::new(child.0.stdout.take().unwrap());
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let address = line.trim().strip_suffix(" EADDRINUSE").expect(&line);
    assert!(address.starts_with("127.0.0.1:"));
    let mut socket = http_send(address, "POST", "/", "payload");
    let mut reply = String::new();
    socket.read_to_string(&mut reply).unwrap();
    assert!(reply.starts_with("HTTP/1.1 201 "), "{reply}");
    assert_eq!(reply.to_lowercase().matches("set-cookie: ").count(), 2);
    let (head, body) = reply.split_once("\r\n\r\n").unwrap();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        assert_eq!(node_stream::decode_chunked(body.as_bytes()), b"echo payload");
    } else {
        assert_eq!(body, "echo payload");
    }
    for (path, expected) in [("/proxy", "proxy ok"), ("/iter", "hello world"), ("/close", "bye")] {
        assert_eq!(http_receive(http_send(address, "GET", path, "")), format!("HTTP/1.1 200 OK {expected}"));
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.0.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "server still running after close()");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(child.0.wait().unwrap().success());
}
