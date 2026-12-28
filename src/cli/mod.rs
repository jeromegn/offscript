#[path = "compare.rs"]
mod comparison;
mod compact;
mod diagnostics;
mod help;
#[cfg(feature = "http")]
mod node_entry;
mod precompile;
mod repl;
mod upgrade;
mod version;

use anyhow::{Context, Result, bail, ensure};
use std::{
    borrow::Cow,
    fs,
    path::{Path, PathBuf},
};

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
    /// An in-memory entry, never a path to open on disk.
    eval: Option<offscript::script_sources::Registered>,
    help: bool,
    /// `run`'s scripts in document order when there are several, or inline
    /// ones (`--inline`): a page. The flag marks inline scripts.
    page: Vec<(PathBuf, bool)>,
    output: Option<PathBuf>,
    language: Option<Language>,
    mode: Option<Mode>,
    runtime: Runtime,
    /// Emit a unit linked against the separately compiled runtime.
    link_runtime: bool,
    /// `serve --link bundle`: bundle the static ESM graph into one linked Node
    /// super-unit against the shared PGO runtime while keeping live fallback.
    link_bundle: bool,
    /// The input is an ES module (`.mjs` or `--module`): a module graph with
    /// the native module records (docs/modules.md).
    module: bool,
    /// --link was given; otherwise `run` links JavaScript-mode scripts and
    /// modules against the cached runtime, and `compile` emits whole modules.
    link_explicit: bool,
    /// Use the script loader and its link defaults for `run` or a Node server.
    run: bool,
    /// Set by `compile` when it compiled the input file's own text as a
    /// script unit, which the private cache may then keep by that text.
    plain_script: std::cell::Cell<bool>,
    regexp_engine: Option<offscript::RegExpEngine>,
    normalizer: Option<offscript::Normalizer>,
    web_linking: Option<offscript::WebLinking>,
    /// Use the Node.js compatibility layer (`JavascriptOptions::node_compat`).
    node_compat: bool,
    /// Detection may select the Node loader, never full CLI privileges.
    #[cfg(feature = "http")]
    node_detected: bool,
    /// Never auto-select Node access for this HTTP application.
    fetch_only: bool,
    /// Carry the scripts' text in the output for Function.prototype.toString.
    embed_source: bool,
    /// Use TypeScript types as guarded hints in --mode js (on by default).
    type_hints: bool,
    /// `compile` writes an executable (src/standalone.rs) unless `--wasm`
    /// is given or `-o` names a `.wasm` file.
    standalone: bool,
    /// `compile --standalone`, accepted for compatibility (the default).
    standalone_explicit: bool,
    /// `compile --wasm`: write an Offscript Wasm module.
    emit_wasm: bool,
    /// `compile --target`.
    target: Option<String>,
    /// `compile --runner`.
    runner: Option<PathBuf>,
    /// `compile -y`/`--yes`: download a cross-target runner without asking.
    approve_download: bool,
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
    tls_cert: Option<PathBuf>,
    tls_key: Option<PathBuf>,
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
            eval: None,
            help: false,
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
            link_bundle: false,
            module: false,
            link_explicit: false,
            run: command == "run",
            plain_script: std::cell::Cell::new(false),
            regexp_engine: None,
            normalizer: None,
            web_linking: None,
            node_compat: false,
            #[cfg(feature = "http")]
            node_detected: false,
            fetch_only: false,
            embed_source: false,
            type_hints: true,
            standalone: false,
            standalone_explicit: false,
            emit_wasm: false,
            target: None,
            runner: None,
            approve_download: false,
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
            // app-objects (docs/startup-faults.md). `serve` also starts at
            // 16 MiB (4 MiB nursery) to avoid old-gen MarkCompact thrashing
            // under HTTP request load; `repl` keeps 4 MiB (docs/memory.md).
            heap: match command {
                "run" | "serve" => offscript::precompiled::CLI_INITIAL_HEAP,
                "compile" => 0, // use the standalone runtime default unless explicitly set
                _ => 4 << 20,
            },
            fuel: None,
            microtask_budget: 0,
            max_call_depth: None,
            listen: ([127, 0, 0, 1], 8000).into(),
            tls_cert: None,
            tls_key: None,
            workers: 1,
            timeout_ms: 30_000,
            max_requests: 256,
            gc_target_percent: None,
            gc_idle_ms: 1000,
            native_heap_idle_ms: 0,
            memory_details: false,
        };
        let mut eval = None;
        let mut args = args;
        while let Some(arg) = args.next() {
            let mut value = || {
                args.next()
                    .with_context(|| format!("{arg} requires a value"))
            };
            match arg.as_str() {
                "-h" | "--help" => {
                    result.help = true;
                    return Ok(result);
                }
                "-e" | "--eval" if result.run => {
                    ensure!(eval.is_none(), "provide only one -e or --eval script");
                    eval = Some(value()?);
                }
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
                "--link" if matches!(command, "compile" | "run" | "serve") => {
                    result.link_explicit = true;
                    match value()?.as_str() {
                        "whole" => {
                            result.link_runtime = false;
                            result.link_bundle = false;
                        }
                        "runtime" => {
                            result.link_runtime = true;
                            result.link_bundle = false;
                        }
                        "bundle" if command == "serve" => {
                            result.link_runtime = true;
                            result.link_bundle = true;
                        }
                        _ if command == "serve" => bail!("--link must be whole, runtime or bundle"),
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
                "--standalone" if command == "compile" => result.standalone_explicit = true,
                "--wasm" if command == "compile" => result.emit_wasm = true,
                "--target" if command == "compile" => result.target = Some(value()?),
                "--runner" if command == "compile" => result.runner = Some(value()?.into()),
                "-y" | "--yes" if command == "compile" => result.approve_download = true,
                // --node-compat is the earlier spelling.
                "--node" | "--node-compat" if matches!(command, "compile" | "run" | "serve") => result.node_compat = true,
                "--fetch" if command == "serve" => result.fetch_only = true,
                "--no-type-hints" if command == "compile" || command == "run" => {
                    result.type_hints = false
                }
                "--gc-heap-mib" => {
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
                "--tls-cert" if command == "serve" => result.tls_cert = Some(value()?.into()),
                "--tls-key" if command == "serve" => result.tls_key = Some(value()?.into()),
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
                "--" if result.run && (result.input.is_some() || eval.is_some()) => {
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
                _ => bail!("unexpected argument {arg}; see offscript {command} --help"),
            }
        }
        if let Some(source) = eval {
            ensure!(
                result.input.is_none() && result.page.is_empty(),
                "-e accepts one script and no files. Use -- to pass program arguments"
            );
            let language = *result.language.get_or_insert(Language::Js);
            if language == Language::Js && !result.module {
                result.module = offscript::modules::has_module_syntax(&source);
            }
            result.eval = Some(offscript::script_sources::register_owned_named(source, "[eval]"));
        } else {
            ensure!(command == "repl" || result.input.is_some(), "{command} requires an input file");
        }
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
        ensure!(!(result.node_compat && result.lazy), "--node does not support --lazy or --tiered yet");
        if command == "compile" {
            ensure!(!(result.standalone_explicit && result.emit_wasm), "cannot combine --standalone and --wasm");
            // `-o NAME.wasm` asks for Wasm as --wasm does.
            let wasm_output = result.output.as_ref().and_then(|p| p.extension()).is_some_and(|e| e == "wasm");
            if !result.standalone_explicit && wasm_output {
                result.emit_wasm = true;
            }
            result.standalone = !result.emit_wasm;
            ensure!(result.heap == 0 || (result.standalone && result.runtime == Runtime::Http),
                "compile --gc-heap-mib requires an HTTP executable (--runtime http)");
        }
        ensure!(result.standalone || (result.target.is_none() && result.runner.is_none() && !result.approve_download),
            "--target, --runner and --yes apply to standalone executables, not Wasm output");
        if result.standalone {
            ensure!(!result.link_runtime, "--link runtime requires --wasm; standalone executables link whole programs");
            ensure!(result.web_linking.is_none(), "--web-linking requires --wasm");
            ensure!(!result.lazy, "--lazy requires --wasm --link runtime");
        }
        if result.lazy {
            ensure!(result.page.is_empty() && !result.is_wasm() && (!result.is_module() || command == "run")
                && result.language()? == Language::Js && result.runtime == Runtime::Script
                && result.mode.is_none_or(|mode| mode == Mode::Js),
                "--lazy requires one JavaScript source file");
            ensure!(result.link_runtime || command == "run" && !result.link_explicit,
                "--lazy requires linking against the runtime; use compile --wasm --link runtime");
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
        if command == "serve" && result.node_compat {
            ensure!(!result.fetch_only, "choose either --node or --fetch");
            ensure!(!result.is_wasm(), "--node requires a source entry point");
            ensure!(result.mode != Some(Mode::Native), "--node does not support --mode native");
        }
        Ok(result)
    }

    // Decide before compilation. Never retry a failed initializer with more
    // capabilities, or run top-level code twice to determine its protocol.
    #[cfg(feature = "http")]
    fn select_server(mut self) -> Result<Self> {
        if !self.fetch_only && !self.node_compat && !self.is_wasm() && self.mode != Some(Mode::Native) {
            let path = self.input.as_deref().context("missing HTTP input")?;
            self.node_compat = node_entry::detect(path, self.language()? == Language::Ts);
            if self.node_compat {
                self.node_detected = true;
                eprintln!("offscript: detected Node HTTP server (read-only app files, limited environment)");
            }
        }
        if self.node_compat {
            self.runtime = Runtime::Script;
            self.run = true;
            self.module = self.language()? == Language::Js;
        }
        Ok(self)
    }

    fn source(&self) -> Result<Cow<'_, str>> {
        if let Some(source) = &self.eval {
            return Ok(Cow::Borrowed(source));
        }
        let path = self.input.as_ref().context("missing input")?;
        fs::read_to_string(path).map(Cow::Owned).with_context(|| format!("reading {}", path.display()))
    }

    /// The input's text, when `run` would compile it as a linked JavaScript
    /// script unit and its native code may be in the private cache.
    fn cacheable_script(&self) -> Result<Option<Cow<'_, str>>> {
        if !self.run || self.is_wasm() || self.is_module() || self.language()? != Language::Js {
            return Ok(None);
        }
        let linked = self.link_runtime || (!self.link_explicit && self.regexp_engine.is_none() && self.normalizer.is_none());
        if !linked || self.mode.is_some_and(|mode| mode != Mode::Js) || self.runtime != Runtime::Script {
            return Ok(None);
        }
        self.source().map(Some)
    }
    // An explicit link mode keeps the old eager path, e.g. to populate
    // the native-by-source cache. Respect developer overrides as well.
    // `--link bundle` keeps dynamic background tiering active for modules
    // loaded outside the static bundle (such as `createRequire` CJS subgraphs).
    fn auto_tier(&self) -> bool {
        !self.lazy && (!self.link_explicit || self.link_bundle)
            && self.regexp_engine.is_none() && self.normalizer.is_none()
            && self.mode.is_none_or(|mode| mode == Mode::Js)
            && self.runtime == Runtime::Script && !self.is_wasm()
            && std::env::var_os("OFFSCRIPT_LAZY").is_none()
    }

    fn lazy_options(&self) -> Result<offscript::lazy::LazyOptions> {
        let mut lazy = offscript::lazy::LazyOptions::from_env()?;
        // Only explicit --lazy requests lazy native compilation without
        // the interpreter. A threshold of zero still forces native code.
        if self.tiered || !self.lazy {
            lazy.tier_threshold.get_or_insert(1000);
            lazy.batch_bytes = 1;
        }
        Ok(lazy)
    }

    fn node_argv(&self) -> Vec<String> {
        let exe = std::env::current_exe().map_or_else(|_| "offscript".into(), |path| path.to_string_lossy().into_owned());
        let script = self.input.as_ref().map(|input| {
            std::path::absolute(input).unwrap_or_else(|_| input.clone()).to_string_lossy().into_owned()
        });
        std::iter::once(exe).chain(script).chain(self.script_args.iter().cloned()).collect::<Vec<_>>()
    }

    /// Default options with this command's opt-in layers.
    fn js_options(&self) -> offscript::JavascriptOptions {
        offscript::JavascriptOptions {
            node_compat: self.node_compat,
            host_fetch: self.node_compat && cfg!(feature = "http"),
            ..Default::default()
        }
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
            Some("ts" | "mts" | "cts") => Ok(Language::Ts),
            Some("js" | "mjs" | "cjs") => Ok(Language::Js),
            _ => bail!("cannot infer source language; use --lang ts or --lang js"),
        }
    }
    fn compile(&self, output: Option<&Path>, mut imports: Option<&mut offscript::module_bundle::WasmImports>) -> Result<offscript::Artifact> {
        let path = || self.input.as_deref().context("missing input");
        let language = self.language()?;
        // TypeScript is checked with TypeScript 7 unless --mode native
        // selects the experimental native subset.
        let mode = self.mode.unwrap_or(Mode::Js);
        ensure!(
            language == Language::Ts || mode == Mode::Js,
            "native mode requires TypeScript input"
        );
        ensure!(
            self.runtime != Runtime::Http || mode == Mode::Js,
            "--mode native does not support the HTTP API; omit --mode to check TypeScript with TypeScript 7"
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
            "--node applies to JavaScript-mode script programs");
        // run links JavaScript-mode scripts and modules against the cached
        // runtime unless --link says otherwise (or a whole-module option is
        // given). Native runs use their source-cache path below;
        // compile --wasm links whole unless --link runtime is given.
        let link = self.link_runtime
            || (self.run
                && !self.link_explicit
                && mode == Mode::Js
                && self.runtime == Runtime::Script
                && self.regexp_engine.is_none()
                && self.normalizer.is_none());
        // An HTTP module graph (packages included) compiles whole with the
        // HTTP runtime.
        if self.is_module() && self.runtime == Runtime::Http {
            ensure!(
                language == Language::Js && mode == Mode::Js,
                "modules are JavaScript scripts for the HTTP runtime"
            );
            #[cfg(feature = "http")]
            {
                let (artifact, sources) = offscript::module_bundle::compile_http_with_imports(path()?, imports)?;
                ensure_not_source(output, &sources)?;
                return Ok(artifact);
            }
            #[cfg(not(feature = "http"))]
            bail!("HTTP requires building offscript with --features http");
        }
        // Whole-program inline modules use the checked graph builder below.
        if self.is_module() && self.runtime == Runtime::Script && (self.eval.is_none() || link) {
            ensure!(
                language == Language::Js && mode == Mode::Js,
                "modules are JavaScript scripts for the script runtime"
            );
            // run links units that load the graph from the file system;
            // compile embeds it in a linked unit or bundles it whole.
            if link && self.run {
                if let Some(source) = &self.eval {
                    let entry = std::env::current_dir()?.join("[eval].mjs");
                    return offscript::units::compile_module_source_with_options(&entry, source, self.js_options());
                }
                return offscript::units::compile_module_entry_with_options(path()?, self.js_options());
            }
            let path = path()?;
            let (artifact, sources) = if link {
                offscript::module_bundle::compile_linked_with_sources(path, self.js_options())?
            } else {
                offscript::module_bundle::compile_with_sources(path, offscript::JavascriptOptions {
                    regexp_engine: self.regexp_engine.unwrap_or_default(),
                    normalizer: self.normalizer.unwrap_or_default(),
                    web_linking: self.web_linking.unwrap_or_default(),
                    ..self.js_options()
                }, imports)?
            };
            ensure_not_source(output, &sources)?;
            return Ok(artifact);
        }
        if mode == Mode::Native {
            let source = self.source()?;
            return if link { offscript::compile_native_linked(&source) } else { offscript::compile_native(&source) }
                .context("native TypeScript compilation (omit --mode native to check full TypeScript with TypeScript 7)");
        }
        let language_of_bundle = if language == Language::Ts {
            offscript::modules::Language::TypeScript
        } else {
            offscript::modules::Language::JavaScript
        };
        // A checked module graph for the script runtime: TypeScript 7 emits
        // ES modules, which run on the native module records.
        if self.runtime == Runtime::Script {
            let graph = match &self.eval {
                Some(source) if self.is_module() || (language == Language::Ts
                    && (source.contains("import") || source.contains("export"))) =>
                    offscript::modules::bundle_eval(source, language_of_bundle, self.node_compat)?,
                Some(_) => None,
                None => offscript::modules::bundle_with_imports(path()?, language_of_bundle, false, self.node_compat, imports.as_deref_mut())?,
            };
            if let Some((graph, sources)) = graph {
                ensure!(!self.lazy, "--lazy does not support module graphs");
                ensure_not_source(output, &sources)?;
                if link {
                    return offscript::module_bundle::compile_graph_linked_with_options(graph, self.js_options());
                }
                return offscript::module_bundle::compile_graph_with_imports(
                    graph,
                    offscript::JavascriptOptions {
                        regexp_engine: self.regexp_engine.unwrap_or_default(),
                        normalizer: self.normalizer.unwrap_or_default(),
                        web_linking: self.web_linking.unwrap_or_default(),
                        ..self.js_options()
                    },
                    imports,
                );
            }
        }
        if let Some(source) = &self.eval {
            if language == Language::Ts {
                let (javascript, hints) =
                    offscript::checked_javascript_with_node_compat_and_hints(source, false, self.node_compat)?;
                return self.compile_script(&javascript, language, link, hints, imports);
            }
            return self.compile_script(source, language, link, offscript::TypeHints::default(), imports);
        }
        let path = path()?;
        // A checked HTTP module graph: ES modules on the module records,
        // which also take node_modules packages. A classic script (no
        // import or export) keeps the script path below.
        #[cfg(feature = "http")]
        if self.runtime == Runtime::Http
            && let Some((graph, sources)) =
                offscript::modules::bundle_with_imports(path, language_of_bundle, true, false, imports.as_deref_mut())?
        {
            ensure_not_source(output, &sources)?;
            return offscript::module_bundle::compile_graph_http_with_imports(graph, imports);
        }
        let bundle = offscript::timings::time("read and bundle", || {
            offscript::modules::bundle_file_with_options(
                path,
                language_of_bundle,
                self.runtime == Runtime::Http,
                self.node_compat,
            )
        })?;
        ensure_not_source(output, &bundle.sources)?;
        self.compile_script(&bundle.javascript, language, link, bundle.hints, imports)
    }

    fn compile_script(
        &self,
        javascript: &str,
        language: Language,
        link: bool,
        hints: offscript::TypeHints,
        imports: Option<&mut offscript::module_bundle::WasmImports>,
    ) -> Result<offscript::Artifact> {
        let hints = if self.type_hints {
            hints
        } else {
            offscript::TypeHints::default()
        };
        if self.runtime == Runtime::Http {
            #[cfg(feature = "http")]
            {
                return offscript::module_bundle::compile_http_script_with_imports(javascript, imports);
            }
            #[cfg(not(feature = "http"))]
            {
                bail!("HTTP requires building offscript with --features http");
            }
        }
        if link && self.lazy {
            ensure!(language == Language::Js, "--lazy applies to JavaScript scripts");
            let lazy = offscript::lazy::LazyOptions::from_env()?;
            return offscript::units::compile_program_lazy(javascript, self.js_options(), &lazy);
        }
        if link {
            // run keeps the unit by source hash; compile always compiles.
            if self.run {
                self.plain_script.set(language == Language::Js);
                return offscript::units::compile_script_cached_with_hints(javascript, self.js_options(), &hints);
            }
            // OFFSCRIPT_LAYOUT_OUT=FILE writes the unit's layout record,
            // and OFFSCRIPT_LAYOUT_FROM=FILE numbers the unit like the one
            // that record describes (docs/compile-reuse.md).
            if let Some(out) = std::env::var_os("OFFSCRIPT_LAYOUT_OUT") {
                let previous = match std::env::var_os("OFFSCRIPT_LAYOUT_FROM") {
                    Some(path) => Some(offscript::layout::LayoutRecord::decode(&fs::read(&path).with_context(|| format!("reading {}", Path::new(&path).display()))?)?),
                    None => None,
                };
                let (artifact, record) = offscript::units::compile_script_layout_with_hints(javascript, self.js_options(), previous, &hints)?;
                fs::write(&out, record.encode()?).with_context(|| format!("writing {}", Path::new(&out).display()))?;
                return Ok(artifact);
            }
            return offscript::units::compile_script_with_hints(javascript, self.js_options(), &hints);
        }
        let mut options = offscript::JavascriptOptions {
            regexp_engine: self.regexp_engine.unwrap_or_default(),
            normalizer: self.normalizer.unwrap_or_default(),
            web_linking: self.web_linking.unwrap_or_default(),
            ..self.js_options()
        };
        if let Some(imports) = imports {
            imports.check_compact_script(javascript);
            imports.configure_compact_script(&mut options);
        }
        offscript::compile_javascript_with_hints(javascript, options, &hints)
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
            Ok(self.compile(None, None)?.wasm)
        }
    }
}

pub fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let Some(command) = args.next() else {
        return help::show(None);
    };
    if command == "help" {
        return help::show(args.next().as_deref());
    }
    if command == "--help" || command == "-h" {
        return help::show(None);
    }
    if command == "--version" || command == "-V" {
        version::print();
        return Ok(());
    }
    if command == "upgrade" { return upgrade::run(args); }
    if command == "precompile" { return precompile::run(args); }
    if command == "vm" {
        offscript::set_wat_text(false);
        return vm_run(args);
    }
    if command == "compare" {
        return comparison::run(args);
    }
    if command == "test262" {
        offscript::set_wat_text(false);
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
    let mut args = args.peekable();
    let shorthand = !matches!(command.as_str(), "run" | "compile" | "serve" | "repl");
    if shorthand {
        if command.ends_with(".ts") && args.peek().is_some_and(|a| !a.starts_with('-')) {
            // Legacy comparison form: offscript FILE.ts OUTPUT_DIR [--bench ...].
            return comparison::run(std::iter::once(command).chain(args));
        }
        if !command.starts_with('-') && !matches!(Path::new(&command).extension().and_then(|s| s.to_str()),
            Some("js" | "mjs" | "cjs" | "ts" | "mts" | "cts" | "wasm"))
        {
            bail!("unknown command {command}; see offscript --help");
        }
    }
    let (command, first) = if shorthand { ("run", Some(command)) } else { (command.as_str(), None) };
    // The CLI's run boundary never returns. Retained Stores cannot escape to
    // other commands, library users or the caller of the guest stack.
    let execute_cli = || dispatch(command, first.into_iter().chain(args));
    if command == "run" && std::env::var("OFFSCRIPT_RUN_FAST_EXIT").as_deref() != Ok("0") {
        offscript::cli_process_exit::run(execute_cli);
    }
    execute_cli()
}

fn dispatch(command: &str, args: impl Iterator<Item = String>) -> Result<()> {
    let options = Options::parse(command, args)?;
    if options.help {
        return help::show(Some(command));
    }
    #[cfg(feature = "http")]
    let options = if command == "serve" { options.select_server()? } else { options };
    if matches!(command, "compile" | "run") || options.node_compat {
        offscript::set_wat_text(false);
    }
    execute(command, &options)
        .map_err(|error| diagnostics::report(error, &options))
}

fn execute(command: &str, options: &Options) -> Result<()> {
    if let Some(enabled) = options.eval_tier0 { offscript::set_eval_tier0_enabled(enabled); }
    offscript::script_sources::set_embedding(options.embed_source);
    if matches!(command, "run" | "repl" | "serve") {
        offscript::intl_use_system_locale();
    }
    match command {
        "run" => {
            offscript::load_timings::start();
            // Stack traces name the script by its path (docs/error-stack.md).
            if let Some(path) = options.input.as_ref().filter(|_| !options.is_wasm()) {
                offscript::script_sources::name_file(path);
            }
            // process.argv starts with the executable. Like Node, -e omits
            // the script path so the first argument after -- is argv[1].
            let argv = (options.node_compat || options.is_wasm()).then(|| {
                options.node_argv()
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
                && options.mode == Some(Mode::Native)
                && options.runtime == Runtime::Script
                && options.regexp_engine.is_none() && options.normalizer.is_none()
                && !options.node_compat
            {
                let source = options.source()?;
                if options.link_explicit {
                    offscript::run_native_program(&source, options.link_runtime, run_options())
                } else {
                    offscript::run_native_program_auto(&source, run_options())
                }.context("native TypeScript compilation/execution (omit --mode native to check full TypeScript with TypeScript 7)")?;
                return Ok(());
            }
            // Node entries keep their linked runtime, source cache and TS
            // checker. Apply tiering to the modules loaded by that entry.
            let auto_tier = options.auto_tier();
            let tier_entry = auto_tier && !options.node_compat && options.language()? == Language::Js;
            if (tier_entry || options.lazy) && options.is_module() {
                let lazy = options.lazy_options()?;
                let wasm = offscript::timings::time("compile", || options.wasm())?;
                offscript::load_timings::mark("offscript");
                offscript::run_module_graph(&wasm, run_options(), lazy)?;
                return Ok(());
            }
            // Read the source once. A .js entry can still be a checked
            // ES module graph. Keep its resolver, diagnostics and live bindings.
            let source = if !options.lazy && !tier_entry && offscript::lazy::forced() {
                None
            } else {
                options.cacheable_script()?
            };
            let source = match source {
                Some(text) if options.lazy || (tier_entry &&
                    (options.eval.is_some() || !offscript::modules::has_module_syntax(&text))) => {
                    let lazy = options.lazy_options()?;
                    let release = offscript::native_allocator::release_unused_memory_for_startup;
                    let finish = offscript::native_allocator::release_all_unused_memory;
                    match text {
                        Cow::Owned(text) => offscript::run_lazy_program_owned_with_reclaimers(
                            text, &lazy, run_options(), Some(release), Some(finish),
                        ),
                        Cow::Borrowed(text) => offscript::run_lazy_program_with_reclaimers(
                            text, &lazy, run_options(), Some(release), Some(finish),
                        ),
                    }?;
                    return Ok(());
                }
                Some(Cow::Owned(text)) => Some(offscript::script_sources::register_owned(text)),
                Some(Cow::Borrowed(_)) => options.eval.clone(),
                None => None,
            };
            let policy = offscript::CliRunPolicy::new(
                (!options.is_wasm() || options.node_compat).then_some(options.node_compat),
                (auto_tier && options.node_compat).then(|| options.lazy_options()).transpose()?,
            );
            if let Some(source) = &source {
                if policy.run_cached(&[source], options.js_options(), run_options())?.is_some() {
                    return Ok(());
                }
            }
            let wasm = offscript::timings::time("compile", || options.wasm())?;
            offscript::load_timings::mark("offscript");
            let keyed = source.as_deref().filter(|_| options.plain_script.get());
            let keyed_sources = keyed.map(|source| [source]);
            policy.run(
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
            let mut imports = offscript::module_bundle::WasmImports::default();
            if compact::candidate(options) {
                imports.request_compact();
            }
            let artifact = offscript::timings::time("compile", || {
                options.compile(Some(&output), options.standalone.then_some(&mut imports))
            })?;
            if options.standalone {
                return standalone(options, input, &output, &artifact.wasm, &imports);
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

/// `compile` (without --wasm): precompile the program for the target and append
/// it to that target's runner.
/// `compile` must not write over one of the program's own source files.
fn ensure_not_source(output: Option<&Path>, sources: &[PathBuf]) -> Result<()> {
    if let Some(output) = output.filter(|p| p.exists()) {
        let output = fs::canonicalize(output)?;
        ensure!(
            !sources.contains(&output),
            "output must not overwrite a module source file: {}",
            output.display()
        );
    }
    Ok(())
}

fn standalone(options: &Options, input: &Path, output: &Path, wasm: &[u8], imports: &offscript::module_bundle::WasmImports) -> Result<()> {
    use offscript::standalone::{self, Runtime as Bundled, StandaloneTarget};
    let target = StandaloneTarget::parse(options.target.as_deref().unwrap_or("baseline"))?;
    let runtime = match options.runtime {
        Runtime::Script => Bundled::Script,
        Runtime::Http => Bundled::Http,
    };
    // Wasmtime validates the module as it compiles it.
    let (cwasm, images) = offscript::timings::time("precompile", || {
        standalone::precompile_program_with_heap(wasm, runtime, &target, imports, (options.heap != 0).then_some(options.heap))
    }).context("compiling native code")?;
    let cli = standalone::runner_path_with_approval(&target, options.runner.as_deref(), options.approve_download)?;
    // The native TypeScript subset cannot access dynamic JavaScript globals.
    // Still check its final Wasm imports and exports like any other program.
    let native = if imports.compact_eligible() || options.mode == Some(Mode::Native) {
        compact::load(options.runtime, options.node_compat, wasm, &cli, &target, target.is_host() && options.runner.is_none())
    } else {
        None
    };
    let program_name = input.file_name().map_or_else(|| input.to_string_lossy(), |name| name.to_string_lossy());
    let program = standalone::Program {
        runtime,
        target_triple: target.triple(),
        program_name: &program_name,
        node_compat: native.as_ref().map_or(options.node_compat, |host| host.node_compat),
        embed_source: options.embed_source,
        wasm,
        cwasm: &cwasm,
    };
    let written = offscript::timings::time("write executable", || {
        if let Some(runner) = native {
            standalone::validate_runner(&target, &cli, &runner.bytes)?;
            standalone::write_native_executable(output, runner.bytes, &program, &images)
        } else {
            let runner = standalone::runner_bytes(&target, Some(&cli))?;
            standalone::write_executable_with_imports(output, runner, &program, &images)
        }
    })?;
    eprintln!("Wrote {} ({} bytes for {})", output.display(), written.total_bytes, target.triple());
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
fn serve(_: &Options) -> Result<()> {
    bail!("HTTP requires building offscript with --features http")
}

#[cfg(feature = "http")]
fn serve(options: &Options) -> Result<()> {
    let tls = offscript::http::ServerTls::from_options(
        options.tls_cert.as_deref(), options.tls_key.as_deref(),
    )?;
    let scheme = if tls.is_some() { "https" } else { "http" };
    // A fallback is safe only during preparation. Once worker startup
    // begins, rerunning a top-level initializer could repeat side effects.
    let node = if options.node_compat {
        let input = options.input.as_deref().context("missing Node HTTP entry")?;
        offscript::script_sources::name_file(input);
        let lazy = options.auto_tier().then(|| options.lazy_options()).transpose()?;
        let wasm = if options.link_bundle {
            offscript::NodeServerProgram::bundled_javascript(input, options.js_options())?
        } else if options.is_module() && (!options.link_explicit || options.link_runtime) {
            offscript::NodeServerProgram::linked_javascript(input, options.js_options())?
        } else {
            options.wasm()?
        };
        let mut program = offscript::NodeServerProgram::new(&wasm, options.node_argv(), lazy, options.heap)?;
        if options.node_detected {
            program.restrict_to_app(input, options.tls_key.as_deref())?;
        }
        program.train_layout_from_env(&wasm)?;
        Some(program)
    } else {
        ensure!(!options.link_bundle, "--link bundle applies to Node HTTP servers");
        None
    };
    let tiered = if node.is_some() {
        None
    } else if options.is_wasm() || options.mode == Some(Mode::Native)
        || (options.link_explicit && !options.link_runtime)
    {
        ensure!(!options.link_runtime, "--link runtime requires a source HTTP application");
        None
    } else {
        let language = match options.language()? {
            Language::Js => offscript::modules::Language::JavaScript,
            Language::Ts => offscript::modules::Language::TypeScript,
        };
        let input = options.input.as_deref().context("missing HTTP input")?;
        let prepared = offscript::http::prepared::TieredApplication::from_path(
            input, language, options.is_module(), options.heap,
        );
        if options.link_runtime {
            Some(prepared?.context("this application needs --link whole")?)
        } else {
            match prepared {
                Ok(application) => application,
                Err(error) => {
                    if std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
                        eprintln!("offscript: falling back to whole HTTP compilation: {error:#}");
                    }
                    None
                }
            }
        }
    };
    let prepared_module = if node.is_some() || tiered.is_some() {
        None
    } else {
        let wasm = {
            let _tier2 = offscript::tier2::CompileScope::enter();
            options.wasm()?
        };
        let engine = offscript::http::prepared::engine_with_gc_heap(Some(options.heap))?;
        let module = wasmtime::Module::new(&engine, &wasm).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        ensure!(
            module.exports().any(|e| e.name() == "offscript.http.dispatch"),
            "expected an HTTP artifact; compile with --runtime http, or use run for a script"
        );
        Some(module)
    };
    let latency_gc = std::env::var("OFFSCRIPT_SERVE_GC").as_deref() == Ok("1");
    ensure!(
        !latency_gc || cfg!(offscript_latency_gc),
        "OFFSCRIPT_SERVE_GC requires a build with the experimental Wasmtime collector"
    );
    let config = offscript::http::ServerConfig {
        listen: options.listen,
        tls,
        workers: options.workers,
        max_requests: options.max_requests,
        timeout: std::time::Duration::from_millis(options.timeout_ms),
        prepared_module,
        metrics_endpoint: std::env::var("OFFSCRIPT_METRICS").as_deref() == Ok("1"),
        gc_target_percent: options.gc_target_percent,
        memory_details: options.memory_details,
        #[cfg(offscript_latency_gc)]
        latency_gc,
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
            let mut server = if let Some(program) = node {
                offscript::http::start_node(config, program).await?
            } else if let Some(application) = tiered {
                offscript::http::start_tiered(config, application).await?
            } else {
                offscript::http::start(config).await?
            };
            eprintln!(
                "Listening on {scheme}://{} ({} worker(s))",
                server.address, options.workers
            );
            let stop = async {
                #[cfg(unix)]
                {
                    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
                    tokio::select! { result = tokio::signal::ctrl_c() => result?, _ = term.recv() => {} }
                }
                #[cfg(not(unix))]
                tokio::signal::ctrl_c().await?;
                Ok(())
            };
            let result = tokio::select! {
                result = stop => result,
                result = server.node_worker_exit() => result,
            };
            server.shutdown().await?;
            result
        })
}

#[cfg(test)]
mod tests {
    use super::{help, Options};

    #[test]
    fn serve_defaults_to_16_mib_gc_heap_and_accepts_override() {
        assert!(help::HEAP.contains("(default 16)"));
        assert!(help::REPL_HEAP.contains("(default 4)"));
        let serve_default =
            Options::parse("serve", ["app.js".to_owned()].into_iter()).expect("parse serve");
        assert_eq!(serve_default.heap, 16 << 20);

        let run_default =
            Options::parse("run", ["app.js".to_owned()].into_iter()).expect("parse run");
        assert_eq!(run_default.heap, 16 << 20);

        let repl_default = Options::parse("repl", std::iter::empty()).expect("parse repl");
        assert_eq!(repl_default.heap, 4 << 20);

        let serve_override = Options::parse(
            "serve",
            [
                "app.js".to_owned(),
                "--gc-heap-mib".to_owned(),
                "32".to_owned(),
            ]
            .into_iter(),
        )
        .expect("parse serve --gc-heap-mib 32");
        assert_eq!(serve_override.heap, 32 << 20);
    }

    #[test]
    fn serve_accepts_link_bundle_and_keeps_auto_tier_enabled() {
        let parsed = Options::parse(
            "serve",
            ["server.mjs".to_owned(), "--link".to_owned(), "bundle".to_owned()].into_iter(),
        )
        .expect("parse serve --link bundle");
        assert!(parsed.link_explicit);
        assert!(parsed.link_runtime);
        assert!(parsed.link_bundle);
        assert!(help::show(Some("serve")).is_ok());

        // `run` and `compile` do not accept `--link bundle`.
        assert!(
            Options::parse(
                "run",
                ["app.mjs".to_owned(), "--link".to_owned(), "bundle".to_owned()].into_iter(),
            )
            .is_err()
        );
        assert!(
            Options::parse(
                "compile",
                ["app.mjs".to_owned(), "--link".to_owned(), "bundle".to_owned()].into_iter(),
            )
            .is_err()
        );
    }
}
