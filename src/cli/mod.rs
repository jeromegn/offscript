#[path = "compare.rs"]
mod comparison;
mod repl;
mod precompile;

use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
};

const HELP: &str = "Offscript — TypeScript / JavaScript on Wasmtime

Usage:
  offscript run INPUT [--mode native|js] [--gc-heap-mib N] [--fuel N] [--microtask-budget N] [--max-call-depth N]
                    [--link whole|runtime] [--module]
                    [--regexp-engine auto|always|never] [--normalizer auto|always|never]
                    [--no-type-hints] [--node-compat] [-- ARGS...]
  offscript run SCRIPT.js [SCRIPT.js | --inline SCRIPT.js] ... [--gc-heap-mib N] [--fuel N]
  offscript run SCRIPT.js --lazy
  offscript compile INPUT [-o OUTPUT.wasm] [--mode native|js] [--runtime script|http] [--link whole|runtime]
                      [--regexp-engine auto|always|never] [--normalizer auto|always|never] [--web-linking names|conservative|all] [--embed-source]
                      [--no-type-hints] [--node-compat]
  offscript compile --standalone INPUT [-o EXECUTABLE] [--target TARGET] [--runner PATH] [compile options]
  offscript serve INPUT [--mode js] [--listen IP:PORT] [--workers N]
  offscript vm <prewarm|snapshot|run|serve> [options...]
  offscript repl [--lang js|ts] [--mode js] [--gc-heap-mib N]
  offscript precompile --out DIR [--config default|cli|bowser] [--target baseline|x86-64-v2|x86-64-v3|native]
                       [--runtime SPEC[,SPEC...] | --host-fetch --node-compat]
  offscript compare [input.ts] [output-directory] [--bench ...]

INPUT is a .ts, .js, .mjs or .wasm file. Use --lang ts|js for other source extensions.
TypeScript defaults to the strict native subset. --mode js checks with TypeScript 7
and emits JavaScript for the generic Wasm backend; it never falls back silently.
JavaScript uses the generic backend. JavaScript and --mode js TypeScript scripts
can import local .ts/.js files by relative path, running on native ES module
records: cycles, namespace imports and re-exports, top-level await, import()
and import.meta work. HTTP programs bundle static, acyclic named imports only.
Native mode remains single-file.
Compile emits portable Wasm without executing the program. --link runtime instead
emits a small module linked against this executable's separately compiled runtime
(JavaScript or native TypeScript scripts); run links it, but other Offscript builds cannot.
Run accepts source directly or a previously compiled Offscript core Wasm file.
Arguments after INPUT -- reach a --node-compat program as process.argv
([offscript, INPUT, ARGS...]).
Compile --standalone writes one executable (default: INPUT's name without its
extension, in the current directory) that runs the program with no other files:
this executable with the program's native code and Wasm appended. Its arguments
become process.argv; an HTTP program (--runtime http) takes serve's server
options. --target selects the machine: baseline (default: x86-64-v2 or base
AArch64), x86-64-v2, x86-64-v3 or native for this one, or x86_64-unknown-linux-gnu
(linux-x64), aarch64-unknown-linux-gnu (linux-arm64) or aarch64-apple-darwin
(macos-arm64). Another target needs that target's offscript executable of this
version: --runner PATH, $OFFSCRIPT_RUNNER_DIR/offscript-TRIPLE, or the cache,
which is filled from the GitHub release unless OFFSCRIPT_OFFLINE=1. On macOS the
executable is signed ad hoc; one built elsewhere for macOS needs
codesign --force --sign - there. A machine the native code does not fit
compiles the Wasm instead.
Run links JavaScript-mode programs (.js, .mjs, .ts --mode js) against this
executable's cached runtime by default; --link whole compiles them as one module
(native TypeScript, HTTP and --regexp-engine/--normalizer programs run whole).
The runtime cache is $OFFSCRIPT_CACHE_DIR, $XDG_CACHE_HOME/offscript or
~/.cache/offscript; an unusable cache only costs time. Run also keeps each
.js script's unit and native code there by its text, and each .wasm program's
native code, so an unchanged program is not compiled again.
Run with several .js scripts runs them as one page, in order: each declares its
functions and vars when it runs, an uncaught exception is reported and the next
script still runs, and microtasks run after each script. Each external script
is its own cached unit, linked (largest first) before any script runs, so a
page reuses the units of scripts it shares with pages seen before; --inline
scripts are compiled when their turn comes, not cached.
A .mjs input, or any JavaScript input with --module, is an ES module loaded
without the TypeScript front end: run loads its graph (relative paths and file:
URLs, JSON modules) from the file system as linked units; compile bundles it.
In --mode js, TypeScript types also guide code generation as run-time-checked
hints; --no-type-hints compiles the emitted JavaScript without them.
A script's microtasks run in one checkpoint after its last statement, so run
sets no limit on them by default; --microtask-budget N throws once one
checkpoint has run N jobs (library and test harness default: 100000).
Calls that nest deeper than the call depth (default 1000; --max-call-depth N, 0
for none) throw a RangeError the program can catch, instead of exhausting
the guest's stack.
--regexp-engine auto (the default) links the RegExp engine unless the program
provably cannot create or run a regular expression; never omits it, and
creating a RegExp then throws an error (JavaScript-mode scripts only).
--node-compat (run and compile, JavaScript; experimental) adds the opt-in Node.js
layer: Buffer, process, setImmediate, global and node: built-in modules
(node:buffer, node:events, node:path, ...). Run gives it the process's
environment and working directory; a compiled unit runs with its runtime.
--web-linking names (compile, whole JavaScript; default) selects named web globals.
conservative preserves capability analysis; all carries every enabled web group.
--normalizer works the same for the Unicode normalizer behind
String.prototype.normalize and localeCompare.
--tiered (run, JavaScript; experimental) interprets supported functions and
compiles them when hot. ES modules keep their top levels native. OFFSCRIPT_TIER_THRESHOLD=0,inf,2 selects
eager, interpreter-only, or a low threshold.

Eval and Function constructor code starts in tier 0 by default, promoting hot
functions in the background. Ordinary scripts stay eager. --no-eval-tier0 (run)
or OFFSCRIPT_EVAL_TIER0=0 selects eager native dynamic code. --eval-tier0
overrides that opt-out. OFFSCRIPT_EVAL_TIER_THRESHOLD
sets its promotion threshold without selecting tiering for ordinary scripts.

--lazy (run and compile --link runtime, one .js script; experimental) compiles the
script's top level and the functions that may run at load, and every other
function on its first call, in batches compiled while the program runs.
Running a module graph also supports --lazy.
OFFSCRIPT_TIERED_MODULES=0 selects eager modules for both run flags.
Top-level units can be cached; batches compile per store.
Compiled modules hold only the position of each function in its script: the host
supplies the text for Function.prototype.toString, and run does when it compiles
the source itself. --embed-source adds the scripts' text to the Wasm file as a
custom section, for a later run (or another host) that has no other copy.

HTTP: serve and --runtime http require a build with --features http.
TypeScript HTTP applications require --mode js. Default listen: 127.0.0.1:8000.
Serve also accepts --timeout-ms N, --max-requests N and --gc-heap-mib N.
Use --gc-target-percent N to override automatic heap growth (50% below 8 MiB
per worker, 65% above), and --gc-idle-ms N
(default 1000, 0 disables) to reclaim unused GC pages after idle on Linux.
Linux builds use jemalloc with one background purging thread per process
(OFFSCRIPT_ALLOCATOR_BACKGROUND_THREAD=0 turns it off). Build with --no-default-features to use the system allocator. In Linux/glibc system builds,
--native-heap-idle-ms N opts into trimming after idle and GC (default 0, disabled).
Use compile --runtime http followed by serve to separate source compilation.
Use --memory-details to enable GET /__offscript/diagnostics/memory and
POST /__offscript/diagnostics/trim?level=light|full (opt-in
addresses, capacities and GC counters; does not collect garbage).

REPL: persistent synchronous JavaScript by default; checked TypeScript is available
with repl --lang ts --mode js. Enter .help for commands. No native-subset REPL yet.
Initial GC heap defaults to 16 MiB for run, 4 MiB for repl, 2 MiB for serve; it can grow.
The old positional comparison invocation remains supported.
";

#[derive(Clone, Copy, PartialEq)]
enum Language {
    Ts,
    Js,
}
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Native,
    Js,
}
#[derive(Clone, Copy, PartialEq)]
enum Runtime {
    Script,
    Http,
}

struct Options {
    input: Option<PathBuf>,
    /// `run`'s scripts in document order when there are several, or inline
    /// ones (`--inline`): a page. The flag marks inline scripts.
    page: Vec<(PathBuf, bool)>,
    output: Option<PathBuf>,
    language: Option<Language>,
    mode: Option<Mode>,
    runtime: Runtime,
    /// Emit a unit linked against the separately compiled runtime.
    link_runtime: bool,
    /// The input is an ES module (`.mjs` or `--module`): a module graph with
    /// the native module records (docs/modules.md).
    module: bool,
    /// --link was given; otherwise `run` links JavaScript-mode scripts and
    /// modules against the cached runtime, and `compile` emits whole modules.
    link_explicit: bool,
    /// The command is `run`.
    run: bool,
    /// Set by `compile` when it compiled the input file's own text as a
    /// script unit, which the private cache may then keep by that text.
    plain_script: std::cell::Cell<bool>,
    regexp_engine: Option<offscript::RegExpEngine>,
    normalizer: Option<offscript::Normalizer>,
    web_linking: Option<offscript::WebLinking>,
    /// The opt-in Node.js compatibility layer (`JavascriptOptions::node_compat`).
    node_compat: bool,
    /// Carry the scripts' text in the output for Function.prototype.toString.
    embed_source: bool,
    /// Use TypeScript types as guarded hints in --mode js (on by default).
    type_hints: bool,
    /// `compile --standalone`: write an executable (src/standalone.rs).
    standalone: bool,
    /// `compile --standalone --target`.
    target: Option<String>,
    /// `compile --standalone --runner`.
    runner: Option<PathBuf>,
    /// `run INPUT -- ARGS...`: the program's `process.argv` after INPUT.
    script_args: Vec<String>,
    /// Compile functions that need not run at load on their first call
    /// (docs/lazy-compilation.md); a linked JavaScript script only.
    lazy: bool,
    tiered: bool,
    eval_tier0: Option<bool>,
    heap: u64,
    fuel: Option<u64>,
    microtask_budget: u32,
    max_call_depth: Option<u32>,
    listen: std::net::SocketAddr,
    workers: usize,
    timeout_ms: u64,
    max_requests: usize,
    gc_target_percent: Option<u8>,
    gc_idle_ms: u64,
    native_heap_idle_ms: u64,
    memory_details: bool,
}

impl Options {
    fn parse(command: &str, args: impl Iterator<Item = String>) -> Result<Self> {
        let mut result = Self {
            input: None,
            page: Vec::new(),
            output: None,
            language: None,
            mode: None,
            runtime: if command == "serve" {
                Runtime::Http
            } else {
                Runtime::Script
            },
            link_runtime: false,
            module: false,
            link_explicit: false,
            run: command == "run",
            plain_script: std::cell::Cell::new(false),
            regexp_engine: None,
            normalizer: None,
            web_linking: None,
            node_compat: false,
            embed_source: false,
            type_hints: true,
            standalone: false,
            target: None,
            runner: None,
            script_args: Vec::new(),
            lazy: false,
            tiered: false,
            eval_tier0: None,
            // Pages are committed as they are touched (and the GC heap asks
            // for huge pages). `run` starts at 16 MiB: the nursery is a
            // quarter of the heap up to 4 MiB, so a 4 MiB heap collected a
            // warm page four times (once fully) where 16 MiB collects once,
            // for 9-14% fewer instructions on short runs and 2-3% on long
            // ones, about 4 MiB more resident on a page and 7 MiB at peak on
            // app-objects (docs/startup-faults.md). `repl` keeps 4 MiB (docs/
            // memory.md); each HTTP session has its own heap, so `serve`
            // keeps 2 MiB.
            heap: match command {
                "serve" => 2 << 20,
                "run" => offscript::precompiled::CLI_INITIAL_HEAP,
                _ => 4 << 20,
            },
            fuel: None,
            microtask_budget: 0,
            max_call_depth: None,
            listen: ([127, 0, 0, 1], 8000).into(),
            workers: 1,
            timeout_ms: 30_000,
            max_requests: 256,
            gc_target_percent: None,
            gc_idle_ms: 1000,
            native_heap_idle_ms: 0,
            memory_details: false,
        };
        let mut args = args.peekable();
        while let Some(arg) = args.next() {
            let mut value = || {
                args.next()
                    .with_context(|| format!("{arg} requires a value"))
            };
            match arg.as_str() {
                "--mode" => {
                    result.mode = Some(match value()?.as_str() {
                        "native" => Mode::Native,
                        "js" => Mode::Js,
                        _ => bail!("--mode must be native or js"),
                    })
                }
                "--lang" => {
                    result.language = Some(match value()?.as_str() {
                        "ts" => Language::Ts,
                        "js" => Language::Js,
                        _ => bail!("--lang must be ts or js"),
                    })
                }
                "-o" | "--output" if command == "compile" => result.output = Some(value()?.into()),
                "--runtime" if command == "compile" => {
                    result.runtime = match value()?.as_str() {
                        "script" => Runtime::Script,
                        "http" => Runtime::Http,
                        _ => bail!("--runtime must be script or http"),
                    }
                }
                "--module" if command == "compile" || command == "run" => result.module = true,
                "--link" if command == "compile" || command == "run" => {
                    result.link_explicit = true;
                    result.link_runtime = match value()?.as_str() {
                        "whole" => false,
                        "runtime" => true,
                        _ => bail!("--link must be whole or runtime"),
                    }
                }
                "--regexp-engine" if command == "compile" || command == "run" => {
                    result.regexp_engine = Some(
                        value()?
                            .parse()
                            .context("--regexp-engine must be auto, always or never")?,
                    );
                }
                "--normalizer" if command == "compile" || command == "run" => {
                    result.normalizer = Some(
                        value()?
                            .parse()
                            .context("--normalizer must be auto, always or never")?,
                    );
                }
                "--web-linking" if command=="compile" => {
                    result.web_linking=Some(value()?.parse().context("--web-linking must be names, conservative or all")?);
                }
                "--embed-source" if command == "compile" => result.embed_source = true,
                "--standalone" if command == "compile" => result.standalone = true,
                "--target" if command == "compile" => result.target = Some(value()?),
                "--runner" if command == "compile" => result.runner = Some(value()?.into()),
                "--node-compat" if command == "compile" || command == "run" => result.node_compat = true,
                "--no-type-hints" if command == "compile" || command == "run" => {
                    result.type_hints = false
                }
                "--gc-heap-mib" if command != "compile" => {
                    result.heap = value()?
                        .parse::<u64>()?
                        .checked_mul(1024 * 1024)
                        .context("heap size overflow")?;
                    ensure!(result.heap > 0, "--gc-heap-mib must be positive");
                }
                "--fuel" if command == "run" => {
                    result.fuel = Some(value()?.parse()?);
                    ensure!(result.fuel != Some(0), "--fuel must be positive");
                }
                "--microtask-budget" if command == "run" => {
                    result.microtask_budget = value()?
                        .parse()
                        .context("--microtask-budget must be a job count (0: no limit)")?;
                }
                "--max-call-depth" if command == "run" => {
                    result.max_call_depth = Some(
                        value()?
                            .parse()
                            .context("--max-call-depth must be a call count (0: no limit)")?,
                    );
                }
                "--listen" if command == "serve" => result.listen = value()?.parse()?,
                "--workers" if command == "serve" => {
                    result.workers = value()?.parse()?;
                    ensure!(result.workers > 0, "--workers must be positive");
                }
                "--timeout-ms" if command == "serve" => {
                    result.timeout_ms = value()?.parse()?;
                    ensure!(result.timeout_ms > 0, "--timeout-ms must be positive");
                }
                "--max-requests" if command == "serve" => {
                    result.max_requests = value()?.parse()?;
                    ensure!(result.max_requests > 0, "--max-requests must be positive");
                }
                "--gc-target-percent" if command == "serve" => {
                    let percent = value()?.parse()?;
                    ensure!(
                        (1..=99).contains(&percent),
                        "--gc-target-percent must be 1..99"
                    );
                    result.gc_target_percent = Some(percent);
                }
                "--gc-idle-ms" if command == "serve" => result.gc_idle_ms = value()?.parse()?,
                "--native-heap-idle-ms" if command == "serve" => {
                    result.native_heap_idle_ms = value()?.parse()?
                }
                "--memory-details" if command == "serve" => result.memory_details = true,
                // `run INPUT -- ARGS...`: the rest is the program's.
                "--" if command == "run" && result.input.is_some() => {
                    result.script_args.extend(args.by_ref());
                }
                "--" => {
                    ensure!(
                        command != "repl" && result.input.is_none(),
                        "unexpected positional argument"
                    );
                    result.input = Some(value()?.into());
                    ensure!(args.next().is_none(), "expected one input file");
                }
                "--inline" if command == "run" => result.page.push((value()?.into(), true)),
                "--eval-tier0" if command == "run" => result.eval_tier0 = Some(true),
                "--no-eval-tier0" if command == "run" => result.eval_tier0 = Some(false),
                "--tiered" if command == "run" => { result.tiered = true; result.lazy = true; },
                "--lazy" if command == "run" || command == "compile" => result.lazy = true,
                _ if !arg.starts_with('-') && result.input.is_none() && command != "repl" => {
                    result.input = Some(arg.clone().into());
                    result.page.push((arg.into(), false));
                }
                _ if !arg.starts_with('-') && command == "run" => result.page.push((arg.into(), false)),
                _ => bail!("unexpected argument {arg}; see offscript --help"),
            }
        }
        ensure!(
            command == "repl" || result.input.is_some(),
            "{command} requires an input file"
        );
        if result.page.len() == 1 && !result.page[0].1 {
            result.page.clear();
        }
        ensure!(
            result.page.is_empty()
                || result.page.iter().all(|(path, _)| path.extension().is_some_and(|e| e == "js"))
                    && result.mode.is_none()
                    && result.language.is_none()
                    && !result.module
                    && !result.link_explicit
                    && result.regexp_engine.is_none()
                    && result.normalizer.is_none()
                    && result.runtime == Runtime::Script
                    && !result.node_compat,
            "several inputs are a page: classic .js scripts linked against the runtime"
        );
        ensure!(!(result.node_compat && result.lazy), "--node-compat does not support --lazy or --tiered yet");
        ensure!(result.standalone || (result.target.is_none() && result.runner.is_none()),
            "--target and --runner apply to compile --standalone");
        if result.standalone {
            ensure!(!result.link_runtime, "--standalone compiles a self-contained whole program; omit --link runtime");
            ensure!(!result.lazy, "--standalone does not support --lazy");
        }
        if result.lazy {
            ensure!(result.page.is_empty() && !result.is_wasm() && (!result.is_module() || command == "run")
                && result.language()? == Language::Js && result.runtime == Runtime::Script
                && result.mode.is_none_or(|mode| mode == Mode::Js),
                "--lazy requires one JavaScript source file");
            ensure!(result.link_runtime || command == "run" && !result.link_explicit,
                "--lazy requires linking against the runtime; use compile --link runtime");
            ensure!(result.regexp_engine.is_none() && result.normalizer.is_none(),
                "--lazy currently uses the default regexp engine and normalizer configuration");
        }
        if result.is_wasm() {
            ensure!(
                command != "compile",
                "input is already Wasm; use run or serve"
            );
            ensure!(
                result.mode.is_none()
                    && result.language.is_none()
                    && result.regexp_engine.is_none()
                    && result.normalizer.is_none(),
                "--mode, --lang, --regexp-engine and --normalizer apply only to source files"
            );
        }
        Ok(result)
    }
    /// The input's text, when `run` would compile it as a linked JavaScript
    /// script unit and its native code may be in the private cache.
    fn cacheable_script(&self) -> Result<Option<String>> {
        if !self.run || self.is_wasm() || self.is_module() || self.language()? != Language::Js {
            return Ok(None);
        }
        let linked = self.link_runtime || (!self.link_explicit && self.regexp_engine.is_none() && self.normalizer.is_none());
        if !linked || self.mode.is_some_and(|mode| mode != Mode::Js) || self.runtime != Runtime::Script {
            return Ok(None);
        }
        let path = self.input.as_ref().context("missing input")?;
        Ok(Some(fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?))
    }
    /// Whether `run --lazy` takes the lazily compiled script path: a plain
    /// JavaScript file linked against the runtime, as `cacheable_script`.
    fn cacheable_script_lazy(&self) -> Result<bool> {
        Ok(self.run
            && !self.is_wasm()
            && !self.is_module()
            && self.language()? == Language::Js
            && (!self.link_explicit || self.link_runtime)
            && self.regexp_engine.is_none()
            && self.normalizer.is_none()
            && self.mode.is_none_or(|mode| mode == Mode::Js)
            && self.runtime == Runtime::Script)
    }

    /// Default options with this command's opt-in layers.
    fn js_options(&self) -> offscript::JavascriptOptions {
        offscript::JavascriptOptions { node_compat: self.node_compat, ..Default::default() }
    }

    fn is_wasm(&self) -> bool {
        self.input
            .as_ref()
            .and_then(|p| p.extension())
            .is_some_and(|s| s == "wasm")
    }
    fn language(&self) -> Result<Language> {
        if let Some(language) = self.language {
            return Ok(language);
        }
        match self
            .input
            .as_ref()
            .and_then(|p| p.extension())
            .and_then(|s| s.to_str())
        {
            Some("ts") => Ok(Language::Ts),
            Some("js" | "mjs") => Ok(Language::Js),
            _ => bail!("cannot infer source language; use --lang ts or --lang js"),
        }
    }
    fn compile(&self, output: Option<&Path>) -> Result<offscript::Artifact> {
        let path = self.input.as_ref().context("missing input")?;
        let language = self.language()?;
        let mode = self.mode.unwrap_or(if language == Language::Ts {
            Mode::Native
        } else {
            Mode::Js
        });
        ensure!(
            language == Language::Ts || mode == Mode::Js,
            "native mode requires TypeScript input"
        );
        ensure!(
            self.runtime != Runtime::Http || mode == Mode::Js,
            "HTTP TypeScript requires --mode js; the native subset does not yet support the HTTP API"
        );
        ensure!(
            !self.link_runtime || self.runtime == Runtime::Script,
            "--link runtime supports the script runtime; HTTP programs link whole"
        );
        ensure!(
            (self.regexp_engine.is_none() && self.normalizer.is_none())
                || (mode == Mode::Js && self.runtime == Runtime::Script && !self.link_runtime),
            "--regexp-engine and --normalizer apply to JavaScript-mode scripts linked whole"
        );
        ensure!(self.web_linking.is_none() || (mode==Mode::Js && self.runtime==Runtime::Script && !self.link_runtime),
            "--web-linking applies to whole-program JavaScript compilation");
        ensure!(!self.node_compat || (mode == Mode::Js && self.runtime == Runtime::Script),
            "--node-compat applies to JavaScript-mode script programs");
        // run links JavaScript-mode scripts and modules against the cached
        // runtime unless --link says otherwise (or a whole-module option is
        // given). Native runs use their source-cache path below; portable
        // native compile still links whole unless explicitly requested.
        let link = self.link_runtime
            || (self.run
                && !self.link_explicit
                && mode == Mode::Js
                && self.runtime == Runtime::Script
                && self.regexp_engine.is_none()
                && self.normalizer.is_none());
        if self.is_module() {
            ensure!(
                language == Language::Js && mode == Mode::Js && self.runtime == Runtime::Script,
                "modules are JavaScript scripts for the script runtime"
            );
            // run links units that load the graph from the file system;
            // compile embeds it in a linked unit or bundles it whole.
            if link && self.run {
                return offscript::units::compile_module_entry_with_options(path, self.js_options());
            }
            if link {
                return offscript::module_bundle::compile_linked_with_options(path, self.js_options());
            }
            return offscript::module_bundle::compile(
                path,
                offscript::JavascriptOptions {
                    regexp_engine: self.regexp_engine.unwrap_or_default(),
                    normalizer: self.normalizer.unwrap_or_default(),
                    web_linking: self.web_linking.unwrap_or_default(),
                    ..self.js_options()
                },
            );
        }
        if mode == Mode::Native {
            let source =
                fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
            return if link { offscript::compile_native_linked(&source) } else { offscript::compile_native(&source) }
                .context("native TypeScript compilation (use --mode js explicitly for the broader checked mode)");
        }
        let language_of_bundle = if language == Language::Ts {
            offscript::modules::Language::TypeScript
        } else {
            offscript::modules::Language::JavaScript
        };
        // A checked module graph for the script runtime: TypeScript 7 emits
        // ES modules, which run on the native module records.
        if self.runtime == Runtime::Script {
            if let Some((graph, sources)) =
                offscript::modules::bundle_native_with_options(path, language_of_bundle, self.node_compat)?
            {
                ensure!(!self.lazy, "--lazy does not support module graphs");
                if let Some(output) = output.filter(|p| p.exists()) {
                    let output = fs::canonicalize(output)?;
                    ensure!(
                        !sources.contains(&output),
                        "output must not overwrite a module source file: {}",
                        output.display()
                    );
                }
                if link {
                    return offscript::module_bundle::compile_graph_linked_with_options(graph, self.js_options());
                }
                return offscript::module_bundle::compile_graph(
                    graph,
                    offscript::JavascriptOptions {
                        regexp_engine: self.regexp_engine.unwrap_or_default(),
                        normalizer: self.normalizer.unwrap_or_default(),
                    web_linking: self.web_linking.unwrap_or_default(),
                        ..self.js_options()
                    },
                );
            }
        }
        let bundle = offscript::timings::time("read and bundle", || {
            offscript::modules::bundle_file_with_options(
                path,
                if language == Language::Ts {
                    offscript::modules::Language::TypeScript
                } else {
                    offscript::modules::Language::JavaScript
                },
                self.runtime == Runtime::Http,
                self.node_compat,
            )
        })?;
        if let Some(output) = output.filter(|p| p.exists()) {
            let output = fs::canonicalize(output)?;
            ensure!(
                !bundle.sources.contains(&output),
                "output must not overwrite a module source file: {}",
                output.display()
            );
        }
        let javascript = bundle.javascript;
        let hints = if self.type_hints {
            bundle.hints
        } else {
            offscript::TypeHints::default()
        };
        if self.runtime == Runtime::Http {
            #[cfg(feature = "http")]
            {
                return offscript::http::compile_http(&javascript);
            }
            #[cfg(not(feature = "http"))]
            {
                bail!("HTTP requires building offscript with --features http");
            }
        }
        if link && self.lazy {
            ensure!(language == Language::Js, "--lazy applies to JavaScript scripts");
            let lazy = offscript::lazy::LazyOptions::from_env()?;
            return offscript::units::compile_program_lazy(&javascript, self.js_options(), &lazy);
        }
        if link {
            // run keeps the unit by source hash; compile always compiles.
            if self.run {
                self.plain_script.set(language == Language::Js);
                return offscript::units::compile_script_cached_with_hints(&javascript, self.js_options(), &hints);
            }
            // OFFSCRIPT_LAYOUT_OUT=FILE writes the unit's layout record,
            // and OFFSCRIPT_LAYOUT_FROM=FILE numbers the unit like the one
            // that record describes (docs/compile-reuse.md).
            if let Some(out) = std::env::var_os("OFFSCRIPT_LAYOUT_OUT") {
                let previous = match std::env::var_os("OFFSCRIPT_LAYOUT_FROM") {
                    Some(path) => Some(offscript::layout::LayoutRecord::decode(&fs::read(&path).with_context(|| format!("reading {}", Path::new(&path).display()))?)?),
                    None => None,
                };
                let (artifact, record) = offscript::units::compile_script_layout_with_hints(&javascript, self.js_options(), previous, &hints)?;
                fs::write(&out, record.encode()?).with_context(|| format!("writing {}", Path::new(&out).display()))?;
                return Ok(artifact);
            }
            return offscript::units::compile_script_with_hints(&javascript, self.js_options(), &hints);
        }
        offscript::compile_javascript_with_hints(
            &javascript,
            offscript::JavascriptOptions {
                regexp_engine: self.regexp_engine.unwrap_or_default(),
                normalizer: self.normalizer.unwrap_or_default(),
                    web_linking: self.web_linking.unwrap_or_default(),
                ..self.js_options()
            },
            &hints,
        )
    }
    fn is_module(&self) -> bool {
        self.module
            || self
                .input
                .as_ref()
                .and_then(|p| p.extension())
                .is_some_and(|s| s == "mjs")
    }
    fn wasm(&self) -> Result<Vec<u8>> {
        if self.is_wasm() {
            let wasm = fs::read(self.input.as_ref().unwrap())?;
            offscript::script_sources::load_embedded(&wasm)?;
            Ok(wasm)
        } else {
            Ok(self.compile(None)?.wasm)
        }
    }
}

pub fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let Some(command) = args.next() else {
        print!("{HELP}");
        return Ok(());
    };
    if command == "--help" || command == "-h" || command == "help" {
        print!("{HELP}");
        return Ok(());
    }
    if command == "--version" || command == "-V" {
        println!(
            "offscript {} (TypeScript {}; Wasmtime 50.0.0; HTTP {})",
            env!("CARGO_PKG_VERSION"),
            offscript::typescript_version(),
            if cfg!(feature = "http") {
                "enabled"
            } else {
                "disabled"
            }
        );
        return Ok(());
    }
    if command == "precompile" { return precompile::run(args); }
    if command == "vm" {
        offscript::set_wat_text(false);
        return vm_run(args);
    }
    if command == "compare" {
        return comparison::run(args);
    }
    // These commands need only Wasm: modules are encoded without printing
    // their code (the REPL and servers read the text).
    if matches!(command.as_str(), "compile" | "run" | "test262") {
        offscript::set_wat_text(false);
    }
    if command == "test262" {
        let operation = args.next().context("expected test262 compile|run|preflight|batch")?;
        let input = args.next().context("expected test262 input file")?;
        let outcome = match operation.as_str() {
            "compile" => {
                let output = args.next().context("expected output Wasm path")?;
                ensure!(args.next().is_none(), "unexpected test262 argument");
                let request =
                    serde_json::from_slice::<offscript::conformance::Request>(&fs::read(input)?)?;
                // The module is run by another process, which has no other
                // copy of the test's text for Function.prototype.toString,
                // nor a lazily compiled unit's descriptors.
                offscript::script_sources::set_embedding(true);
                offscript::lazy::set_out_of_process();
                match offscript::conformance::compile(&request) {
                    Ok(Ok(artifact)) => {
                        fs::write(output, artifact.wasm)?;
                        serde_json::json!({"protocol":1,"phase":"compile","status":"pass","error_type":null,"stdout":""})
                    }
                    Ok(Err(outcome)) => serde_json::to_value(outcome)?,
                    Err(error) => {
                        serde_json::json!({"protocol":1,"phase":"compile","status":"error","error_type":null,"diagnostic":format!("{error:#}"),"stdout":""})
                    }
                }
            }
            "run" => {
                ensure!(args.next().is_none(), "unexpected test262 argument");
                let wasm = fs::read(input)?;
                offscript::script_sources::load_embedded(&wasm)?;
                serde_json::to_value(offscript::conformance::execute(&wasm)?)?
            }
            "preflight" => {
                ensure!(args.next().is_none(), "unexpected test262 argument");
                let requests = serde_json::from_slice::<Vec<offscript::conformance::Request>>(
                    &fs::read(input)?,
                )?;
                serde_json::to_value(offscript::conformance::preflight_batch(&requests)?)?
            }
            "batch" => {
                ensure!(args.next().is_none(), "unexpected test262 argument");
                let requests = serde_json::from_slice::<Vec<offscript::conformance::Request>>(&fs::read(input)?)?;
                if let Some(outcomes) = offscript::conformance::execute_units(&requests)? {
                    println!("{}", serde_json::to_string(&outcomes)?);
                    return Ok(());
                }
                let wasm = offscript::conformance::compile_batch(&requests).map_err(|error| {
                    eprintln!("OFFSCRIPT_TEST262_BATCH_COMPILE_ERROR");
                    error
                })?.wasm;
                let count = requests.len();
                drop(requests);
                let outcomes = offscript::conformance::execute_batch(&wasm, count).map_err(|error| {
                    if offscript::conformance::is_batch_module_compilation_error(&error) {
                        eprintln!("OFFSCRIPT_TEST262_BATCH_COMPILE_ERROR");
                    }
                    error
                })?;
                serde_json::to_value(outcomes)?
            }
            _ => bail!("expected test262 compile|run|preflight|batch"),
        };
        println!("{}", serde_json::to_string(&outcome)?);
        return Ok(());
    }
    if !matches!(command.as_str(), "run" | "compile" | "serve" | "repl") {
        if command.ends_with(".ts") {
            // `offscript app.ts <output-dir>` is the legacy comparison form;
            // a lone script path is almost always a missing `run`.
            let rest: Vec<String> = args.collect();
            if rest.is_empty() {
                bail!(
                    "unknown command {command}; did you mean 'offscript run {command}'? \
                     (or 'offscript compare {command} <output-dir>')"
                );
            }
            return comparison::run(std::iter::once(command).chain(rest));
        }
        bail!("unknown command {command}; see offscript --help");
    }
    let args: Vec<_> = args.collect();
    if args.iter().any(|s| s == "--help" || s == "-h") {
        print!("{HELP}");
        return Ok(());
    }
    let options = Options::parse(&command, args.into_iter())?;
    if let Some(enabled) = options.eval_tier0 { offscript::set_eval_tier0_enabled(enabled); }
    offscript::script_sources::set_embedding(options.embed_source);
    if matches!(command.as_str(), "run" | "repl" | "serve") {
        offscript::intl_use_system_locale();
    }
    match command.as_str() {
        "run" => {
            offscript::load_timings::start();
            // Stack traces name the script by its path (docs/error-stack.md).
            if let Some(path) = options.input.as_ref().filter(|_| !options.is_wasm()) {
                offscript::script_sources::name_file(path);
            }
            // process.argv for a Node.js-compatible program, as Node's:
            // [executable, script, ...arguments after --].
            let argv: Option<Vec<String>> = options.input.as_ref().map(|input| {
                let exe = std::env::current_exe().map_or_else(|_| "offscript".into(), |path| path.to_string_lossy().into_owned());
                let script = std::path::absolute(input).unwrap_or_else(|_| input.clone()).to_string_lossy().into_owned();
                [exe, script].into_iter().chain(options.script_args.iter().cloned()).collect()
            });
            let run_options = || offscript::RunOptions {
                initial_heap_bytes: Some(options.heap),
                fuel: options.fuel,
                stream_output: true,
                microtask_budget: Some(options.microtask_budget),
                max_call_depth: options.max_call_depth,
                argv: argv.clone(),
            };
            // A page: its external scripts as one page unit, in order, with
            // inline scripts compiled when their turn comes.
            if !options.page.is_empty() {
                // Registered for Function.prototype.toString as read, not copied.
                let texts = options
                    .page
                    .iter()
                    .map(|(path, _)| {
                        // Each named by its path, as a single script is.
                        let shown = fs::canonicalize(path).unwrap_or_else(|_| path.clone());
                        fs::read_to_string(path)
                            .map(|text| offscript::script_sources::register_owned_named(text, &shown.display().to_string()))
                            .with_context(|| format!("reading {}", path.display()))
                    })
                    .collect::<Result<Vec<_>>>()?;
                let external: Vec<&str> = texts
                    .iter()
                    .zip(&options.page)
                    .filter(|(_, (_, inline))| !inline)
                    .map(|(text, _)| &**text)
                    .collect();
                ensure!(!external.is_empty(), "a page needs at least one external (not --inline) script");
                let mut next = 0;
                let order: Vec<_> = texts
                    .iter()
                    .zip(&options.page)
                    .map(|(text, (_, inline))| {
                        if *inline {
                            offscript::PageScript::Inline(text)
                        } else {
                            next += 1;
                            offscript::PageScript::External(next - 1)
                        }
                    })
                    .collect();
                offscript::run_page(&external, &order, run_options())?;
                return Ok(());
            }
            // Native source gets its own cache domain. Invalid combinations
            // continue through compile's existing option validation below.
            if !options.is_wasm() && !options.is_module()
                && options.language()? == Language::Ts
                && options.mode.is_none_or(|mode| mode == Mode::Native)
                && options.runtime == Runtime::Script
                && options.regexp_engine.is_none() && options.normalizer.is_none()
                && !options.node_compat
            {
                let path = options.input.as_ref().context("missing input")?;
                let source = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
                if options.link_explicit {
                    offscript::run_native_program(&source, options.link_runtime, run_options())
                } else {
                    offscript::run_native_program_auto(&source, run_options())
                }.context("native TypeScript compilation/execution (use --mode js explicitly for the broader checked mode)")?;
                return Ok(());
            }
            if options.lazy && options.is_module() {
                let mut lazy = offscript::lazy::LazyOptions::from_env()?;
                if options.tiered {
                    lazy.tier_threshold = Some(lazy.tier_threshold.unwrap_or(1000));
                    lazy.batch_bytes = 1;
                }
                let wasm = offscript::timings::time("compile", || options.wasm())?;
                offscript::load_timings::mark("offscript");
                offscript::run_module_graph(&wasm, run_options(), lazy)?;
                return Ok(());
            }
            // A cached visit: the script's native code is mapped by its text.
            // The registry for Function.prototype.toString keeps the text read
            // here rather than a second copy.
            // A lazily compiled script: its unit and descriptors are kept by
            // its text and the lazy configuration.
            if options.lazy && options.cacheable_script_lazy()? {
                let text = fs::read_to_string(options.input.as_ref().unwrap())?;
                let mut lazy = offscript::lazy::LazyOptions::from_env()?;
                if options.tiered {
                    lazy.tier_threshold = Some(lazy.tier_threshold.unwrap_or(1000));
                    lazy.batch_bytes = 1;
                }
                offscript::run_lazy_program_owned_with_reclaimers(text, &lazy, run_options(),
                    Some(offscript::native_allocator::release_unused_memory_for_startup),
                    Some(offscript::native_allocator::release_all_unused_memory))?;
                return Ok(());
            }
            // A program compiled lazily otherwise runs only in this process:
            // its unit is not kept by source.
            let source = if options.lazy || offscript::lazy::forced() {
                None
            } else {
                options.cacheable_script()?.map(offscript::script_sources::register_owned)
            };
            if let Some(source) = &source {
                if offscript::run_cached_program(&[source], options.js_options(), run_options())?.is_some() {
                    return Ok(());
                }
            }
            let wasm = offscript::timings::time("compile", || options.wasm())?;
            offscript::load_timings::mark("offscript");
            let keyed = source.as_deref().filter(|_| options.plain_script.get());
            let keyed_sources = keyed.map(|source| [source]);
            offscript::run_program_for(
                &wasm,
                keyed_sources.as_ref().map(|sources| (&sources[..], options.js_options())),
                run_options(),
            )?;
            Ok(())
        }
        "compile" => {
            if !options.lazy {
                offscript::lazy::set_out_of_process();
            }
            let input = options.input.as_ref().unwrap();
            let output = match &options.output {
                Some(output) => output.clone(),
                None if options.standalone => {
                    PathBuf::from(input.file_stem().context("cannot derive output executable name; pass -o")?)
                }
                None => input.with_extension("wasm"),
            };
            ensure!(
                input != &output
                    && !(output.exists() && fs::canonicalize(input)? == fs::canonicalize(&output)?),
                "output must not overwrite the source file"
            );
            let artifact = offscript::timings::time("compile", || options.compile(Some(&output)))?;
            if options.standalone {
                return standalone(&options, input, &output, &artifact.wasm);
            }
            let engine = wasmtime::Engine::new(&offscript::runtime_config())
                .map_err(|e| anyhow::anyhow!("{e:#}"))?;
            offscript::timings::time("validate", || wasmtime::Module::validate(&engine, &artifact.wasm))
                .map_err(|e| anyhow::anyhow!("Wasm validation: {e:#}"))?;
            fs::write(&output, &artifact.wasm)
                .with_context(|| format!("writing {}", output.display()))?;
            eprintln!("Wrote {} ({} bytes)", output.display(), artifact.wasm.len());
            Ok(())
        }
        "serve" => serve(options),
        "repl" => repl::run(options),
        _ => unreachable!(),
    }
}

/// `compile --standalone`: precompile the program for the target and append
/// it to that target's runner.
fn standalone(options: &Options, input: &Path, output: &Path, wasm: &[u8]) -> Result<()> {
    use offscript::standalone::{self, Runtime as Bundled, StandaloneTarget};
    let target = StandaloneTarget::parse(options.target.as_deref().unwrap_or("baseline"))?;
    let runtime = match options.runtime {
        Runtime::Script => Bundled::Script,
        Runtime::Http => Bundled::Http,
    };
    // Wasmtime validates the module as it compiles it.
    let cwasm = offscript::timings::time("precompile", || standalone::precompile(wasm, runtime, &target))
        .context("compiling native code")?;
    let runner = standalone::runner_bytes(&target, options.runner.as_deref())?;
    let program_name = input.file_name().map_or_else(|| input.to_string_lossy(), |name| name.to_string_lossy());
    let written = offscript::timings::time("write executable", || {
        standalone::write_executable(output, runner, &standalone::Program {
            runtime,
            target_triple: target.triple(),
            program_name: &program_name,
            node_compat: options.node_compat,
            embed_source: options.embed_source,
            wasm,
            cwasm: &cwasm,
        })
    })?;
    eprintln!(
        "Wrote {} ({} bytes for {}: {} runner, {} native code, {} Wasm)",
        output.display(),
        written.total_bytes,
        target.triple(),
        written.runner_bytes,
        written.cwasm_bytes,
        written.wasm_bytes,
    );
    if target.triple().ends_with("apple-darwin") && !cfg!(target_os = "macos") {
        eprintln!("note: sign it on macOS before running it: codesign --force --sign - {}", output.display());
    }
    Ok(())
}

#[cfg(not(all(feature = "unikernel-vm", target_os = "linux", target_arch = "x86_64")))]
fn vm_run(_: impl Iterator<Item = String>) -> Result<()> {
    bail!(
        "offscript vm requires building offscript with --features unikernel-vm \
         (and --features unikernel-vm,http for `vm serve`) on Linux x86_64"
    )
}

#[cfg(all(feature = "unikernel-vm", target_os = "linux", target_arch = "x86_64"))]
fn vm_run(args: impl Iterator<Item = String>) -> Result<()> {
    let mut args = args.peekable();
    match args.peek().map(String::as_str) {
        Some(sub @ ("package" | "inspect" | "deploy" | "volume")) => {
            let sub = sub.to_owned();
            args.next();
            offscript::unikernel_package::run_cli(&sub, args)
        }
        None | Some("--help" | "-h" | "help") => {
            offscript::unikernel_vm::run_cli(args)?;
            print!("\n{}{}", offscript::unikernel_package::PACKAGE_HELP, offscript::unikernel_volume::VOLUME_HELP);
            Ok(())
        }
        Some(_) => offscript::unikernel_vm::run_cli(args),
    }
}

#[cfg(not(feature = "http"))]
fn serve(_: Options) -> Result<()> {
    bail!("HTTP requires building offscript with --features http")
}

#[cfg(feature = "http")]
fn serve(options: Options) -> Result<()> {
    let wasm = options.wasm()?;
    let engine = offscript::http::prepared::engine_with_gc_heap(Some(options.heap))?;
    let module = wasmtime::Module::new(&engine, &wasm).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    ensure!(
        module
            .exports()
            .any(|e| e.name() == "offscript.http.dispatch"),
        "expected an HTTP artifact; compile with --runtime http, or use run for a script"
    );
    let config = offscript::http::ServerConfig {
        listen: options.listen,
        workers: options.workers,
        max_requests: options.max_requests,
        timeout: std::time::Duration::from_millis(options.timeout_ms),
        prepared_module: Some(module),
        gc_target_percent: options.gc_target_percent,
        memory_details: options.memory_details,
        gc_idle_after: (options.gc_idle_ms != 0)
            .then(|| std::time::Duration::from_millis(options.gc_idle_ms)),
        native_heap_idle_after: (options.native_heap_idle_ms != 0)
            .then(|| std::time::Duration::from_millis(options.native_heap_idle_ms)),
        ..Default::default()
    };
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        // Workers and the blocking pool compile modules and start guest
        // threads; Tokio's default is 2 MiB (docs/stack-overflow.md).
        .thread_stack_size(offscript::GUEST_THREAD_STACK_BYTES)
        .enable_all()
        .build()?
        .block_on(async {
            let server = offscript::http::start(config).await?;
            eprintln!(
                "Listening on http://{} ({} worker(s))",
                server.address, options.workers
            );
            #[cfg(unix)]
            {
                let mut term =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
                tokio::select! {result=tokio::signal::ctrl_c()=>{result?;},_=term.recv()=>{}}
            }
            #[cfg(not(unix))]
            tokio::signal::ctrl_c().await?;
            server.shutdown().await?;
            Ok(())
        })
}
