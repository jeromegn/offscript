use anyhow::{Result, bail};

const VM: bool = cfg!(all(feature = "unikernel-vm", target_os = "linux", target_arch = "x86_64"));

pub(super) fn show(command: Option<&str>) -> Result<()> {
    match command {
        None => {
            println!("Offscript {}   JavaScript and TypeScript\n", env!("CARGO_PKG_VERSION"));
            println!("  offscript app.ts                Check and run TypeScript");
            println!("  offscript run app.js            Run a script or ES module");
            println!("  offscript -e 'console.log(42)'  Run inline JavaScript");
            println!("  offscript repl                  Start an interactive session");
            if cfg!(feature = "http") {
                println!("  offscript serve server.js       Start an HTTP server");
            }
            println!("  offscript compile app.ts        Build an executable or Wasm module");
            println!("  offscript upgrade               Update the CLI");
            if VM {
                println!("  offscript vm                    Manage KVM microVMs");
            }
            println!("\nUse offscript help COMMAND for options and examples, or --version for build details.");
        }
        Some("run") => print!("{RUN}{SOURCE}{HEAP}"),
        Some("upgrade") => return super::upgrade::help(),
        Some("compile") => {
            print!("{COMPILE}{SOURCE}");
            if cfg!(feature = "http") {
                println!("  --runtime script|http   Build a script (default) or an HTTP program.");
            }
        }
        Some("serve") if cfg!(feature = "http") => print!("{SERVE}{HEAP}"),
        Some("serve") => bail!("HTTP requires building offscript with --features http"),
        Some("repl") => print!("{REPL}{REPL_HEAP}"),
        Some("vm") if VM => return super::vm_run(std::iter::empty()),
        Some(other) => bail!("unknown command {other}; see offscript --help"),
    }
    Ok(())
}

const RUN: &str = "\
offscript run INPUT [options] [-- ARGS...]
offscript INPUT [options] [-- ARGS...]
offscript -e CODE [options] [-- ARGS...]

Run a source file or an Offscript .wasm module. Eligible JavaScript starts
in the interpreter. Hot functions compile in the background. TypeScript is
checked before execution. No separate build command is needed.

  offscript app.mjs
  offscript -e 'console.log(6 * 7)'
  offscript run --node cli.ts -- --help

  -e, --eval CODE         Run inline JavaScript. Use --lang ts for TypeScript.
  -- ARGS...              Pass remaining arguments to process.argv with --node.

  --link runtime          Compile eagerly against the shared runtime.
  --link whole            Compile the whole program together before running.
  --fuel N                Stop after N units of work.
  --microtask-budget N    Limit jobs per microtask checkpoint (0 for unlimited).
  --max-call-depth N      Limit nested calls (default 1000, 0 for unlimited).
";

const SOURCE: &str = "  --lang ts|js            Set the language for files without a known extension.
  --module                Treat JavaScript as an ES module (.mjs always is).
  --node                  Enable experimental Node.js APIs and node: imports.
  --mode js|native        Use checked TypeScript (js, default) or the experimental
                          native TypeScript subset.
  --no-type-hints         Ignore TypeScript types during code generation.
";

const COMPILE: &str = "\
offscript compile INPUT [-o OUTPUT] [options]

Write an executable named after the input without its extension.
Offscript automatically selects the smallest available runtime that supports
your program and target CPU.
Use --wasm or an output name ending in .wasm to emit an Offscript module.

  offscript compile app.ts -o app
  offscript compile --wasm app.js

  -o, --output PATH       Choose the output file.
  --wasm                  Emit a Wasm GC module for Offscript.
  --link whole|runtime    With --wasm, use a whole module (default) or link
                          against the runtime of this exact Offscript build.
  --embed-source          Include source for Function.prototype.toString.
  --target TARGET         baseline (default), native, x86-64-v2, x86-64-v3,
                          linux-x64, linux-arm64, macos-arm64 or a target triple.
                          CPU presets use local runners. Linux platform
                          names select static musl runners. Exact GNU triples
                          require a matching local binary.
  --gc-heap-mib N         Initial heap per HTTP worker in MiB (default 2).
  --runner PATH           Use a matching Offscript binary for another platform.
  -y, --yes               Allow downloading a missing runner from GitHub Releases.
";

const SERVE: &str = "\
offscript serve INPUT [options]

Serve source or an HTTP .wasm module in user space. Eligible source starts
in the interpreter and compiles in the background as requests arrive.

  offscript serve server.js --listen 127.0.0.1:8080
  offscript serve .next/standalone/server.js --workers 2

Detected Node servers get read-only app files and a limited environment.
All handlers can make outbound requests. Serve only trusted applications.

  --node                  Capture a Node listener with full file and env access.
  --fetch                 Require a Fetch handler and disable Node detection.

  --link runtime          Require interpreter-first startup for Fetch.
                          Compile loaded Node modules eagerly in Node mode.
  --link bundle           Bundle a Node server's static ESM graph into one
                          linked super-unit against the shared runtime while
                          keeping dynamic require/import fallback active.
  --link whole            Compile the program together before listening.
  --listen IP:PORT        Address to listen on (default 127.0.0.1:8000).
  --tls-cert FILE         Enable HTTPS with a PEM certificate chain, leaf first.
  --tls-key FILE          Matching unencrypted PEM private key. Supply both files.
  --workers N             Worker threads (default 1).
  --timeout-ms N          Per-request time limit (default 30000).
  --max-requests N        Requests in flight (default 256).
  --gc-target-percent N   Override automatic heap growth.
  --gc-idle-ms N          Reclaim unused GC pages after idle (default 1000, 0 for never).
  --lang ts|js            Set the language for files without a known extension.
";

const REPL: &str = "\
offscript repl [--lang js|ts]

Start an interactive JavaScript session or use --lang ts for checked TypeScript.

";

pub(super) const HEAP: &str = "  --gc-heap-mib N         Initial GC heap in MiB (default 16).\n";
pub(super) const REPL_HEAP: &str = "  --gc-heap-mib N         Initial GC heap in MiB (default 4).\n";
