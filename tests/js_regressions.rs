//! Data-driven JavaScript regressions. Every `tests/js/*.js` script must run
//! without an uncaught exception. When `<name>.stdout` exists, the script must
//! print exactly its contents. Adding a regression needs no Rust code, test
//! target or list entry, so parallel branches cannot conflict over one.
//!
//!   scripts/agent-cargo.sh test --test js_regressions -- iterator
//!
//! Scripts are compiled with every optional optimization disabled, which is
//! about a third faster. `FERROSCRIPT_JS_VARIANTS=default,unoptimized` also
//! runs the default (shipping) options. Positional arguments select scripts
//! whose name contains any of them; `--test-threads N` or
//! `FERROSCRIPT_JS_THREADS` bounds concurrent cases.
//!
//! Cases share one Wasmtime engine that compiles without Cranelift's
//! module-wide inlining, as the Test262 executor and the library's unit tests
//! do: inlining retains IR for every function of the whole module (about
//! 1 GiB for `print(1)`), and four cases compiling at once exhausted the test
//! scope's memory. The Wasm is the same either way; the CLI, modules and
//! pipeline tests run it with the inlining configuration.

use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript_module};
use std::io::ErrorKind;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;
use std::{env, fs, process, thread};

fn main() {
    let mut filters = Vec::new();
    let mut threads = env::var("FERROSCRIPT_JS_THREADS")
        .ok()
        .and_then(|n| n.parse().ok());
    let mut list = false;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--list" => list = true,
            "--test-threads" => threads = args.next().and_then(|n| n.parse().ok()),
            _ if arg.starts_with("--test-threads=") => {
                threads = arg["--test-threads=".len()..].parse().ok()
            }
            // Other libtest flags, such as --nocapture, do not apply here.
            _ if arg.starts_with('-') => {}
            _ => filters.push(arg),
        }
    }

    // Test binaries run from the package root. A compile-time path would name
    // the worktree that built the binary, which a reflinked clone reuses.
    let directory = env::current_dir()
        .expect("current directory")
        .join("tests/js");
    let mut scripts: Vec<PathBuf> = match fs::read_dir(&directory) {
        Ok(entries) => entries
            .map(|entry| entry.expect("reading tests/js").path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "js"))
            .filter(|path| {
                let name = stem(path);
                filters.is_empty() || filters.iter().any(|filter| name.contains(filter.as_str()))
            })
            .collect(),
        Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("reading {}: {error}", directory.display()),
    };
    scripts.sort();
    if scripts.is_empty() && filters.is_empty() {
        eprintln!(
            "no scripts in {}; run from the repository root",
            directory.display()
        );
        process::exit(1);
    }
    let variants: Vec<(String, JavascriptOptions)> = env::var("FERROSCRIPT_JS_VARIANTS")
        .unwrap_or_else(|_| "unoptimized".into())
        .split(',')
        .map(|variant| match variant.trim() {
            "default" => ("default".into(), JavascriptOptions::default()),
            "unoptimized" => ("unoptimized".into(), JavascriptOptions::UNOPTIMIZED),
            other => panic!("unknown FERROSCRIPT_JS_VARIANTS entry {other:?}"),
        })
        .collect();
    let cases: Vec<_> = scripts
        .iter()
        .flat_map(|path| {
            variants.iter().map(move |(variant, options)| {
                (format!("js::{}[{variant}]", stem(path)), path, *options)
            })
        })
        .collect();
    if list {
        for (name, ..) in &cases {
            println!("{name}: test");
        }
        return;
    }

    let threads = threads
        .unwrap_or_else(|| thread::available_parallelism().map_or(1, |n| n.get().min(4)))
        .clamp(1, cases.len().max(1));
    println!(
        "running {} cases from {} scripts on {threads} threads",
        cases.len(),
        scripts.len()
    );
    let mut config = ferroscript::runtime_config();
    config.compiler_inlining(wasmtime::Inlining::No);
    let engine = wasmtime::Engine::new(&config).expect("Wasmtime engine");
    let next = AtomicUsize::new(0);
    let failures = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for _ in 0..threads {
            // Scripts run on these threads, and some recurse until they overflow
            // the call depth guard: they need the stack Wasmtime's limit assumes,
            // not the 2 MiB of a default Rust thread (docs/stack-overflow.md).
            ferroscript::guest_thread_builder().spawn_scoped(scope, || {
                while let Some((name, path, options)) =
                    cases.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    let start = Instant::now();
                    let outcome = catch_unwind(AssertUnwindSafe(|| run(&engine, path, *options)))
                        .unwrap_or_else(|_| Err("panicked; see the message above".into()));
                    let seconds = start.elapsed().as_secs_f64();
                    match outcome {
                        Ok(()) => println!("test {name} ... ok ({seconds:.1}s)"),
                        Err(error) => {
                            println!("test {name} ... FAILED ({seconds:.1}s)");
                            failures.lock().unwrap().push((name, error));
                        }
                    }
                }
            }).expect("spawning a script thread");
        }
    });

    let mut failures = failures.into_inner().unwrap();
    failures.sort();
    for (name, error) in &failures {
        println!("\n---- {name} ----\n{error}");
    }
    println!(
        "\njs regressions: {} passed; {} failed",
        cases.len() - failures.len(),
        failures.len()
    );
    if !failures.is_empty() {
        process::exit(1);
    }
}

fn stem(path: &Path) -> &str {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .expect("UTF-8 script name")
}

fn run(engine: &wasmtime::Engine, path: &Path, options: JavascriptOptions) -> Result<(), String> {
    let source = fs::read_to_string(path).map_err(|error| format!("reading script: {error}"))?;
    let artifact = compile_javascript_with_options(&source, options)
        .map_err(|error| format!("compile: {error:#}"))?;
    let module = wasmtime::Module::new(engine, &artifact.wasm)
        .map_err(|error| format!("execute: Wasmtime validation/compilation: {error:#}"))?;
    let stdout = execute_javascript_module(&module).map_err(|error| format!("execute: {error:#}"))?;
    let expected_path = path.with_extension("stdout");
    match fs::read_to_string(&expected_path) {
        Ok(expected) if expected != stdout => Err(format!(
            "stdout differs from {}\n--- expected\n{expected}--- actual\n{stdout}",
            expected_path.display()
        )),
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(format!("reading {}: {error}", expected_path.display()))
        }
        _ => Ok(()),
    }
}
