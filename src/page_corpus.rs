//! Model of a page host with a manual compiler worker. Run this ignored test
//! in its own test process because Browser binding registration is process-wide.
#[path = "../bench/probes/tier0/page.rs"]
mod page;
#[path = "../bench/probes/tier0/support.rs"]
mod support;
#[path = "../bench/probes/tier0/visits.rs"]
mod visits;

use crate::{
    browser::typed::{self, Binding, Scalar::*},
    embedding as e,
    units::{self, Variant},
};
use anyhow::{Context, Result, ensure};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::{path::Path, sync::Arc, time::Instant};
use support::{Host, error};
use wasmtime::{AsContextMut, Engine, Instance, Linker, Module, RootScope, StoreContextMut, Val};

// A page host can select these standard facilities in place of supplying its
// own implementations. All snapshots must be compiled against the same image.
fn options() -> crate::JavascriptOptions {
    crate::JavascriptOptions {
        web_events: Some(true),
        web_abort: Some(true),
        web_global_events: Some(true),
        web_timers: Some(true),
        web_performance: Some(true),
        web_navigator: Some(true),
        web_messaging: Some(true),
        web_headers: Some(true),
        web_blob: Some(true),
        web_form_data: Some(true),
        web_fetch: Some(true),
        web_fetch_browser_rules: true,
        web_compression: Some(true),
        ..Default::default()
    }
}

const PRELUDE: &str = r#"
(function() {
    const holder = Object.create(null);
    holder.own = Object.prototype.hasOwnProperty;
    holder.log = console.log;
    holder.apply = Reflect.apply;
    const keys = ['corpusApple','corpusBerry'].map(s => [s.slice(0,3),s.slice(3)].join(''));
    const record = Object.create(null);
    record.corpusApple = 17;
    function member(k) { return k in record }
    holder.construct = function(source) { return new Function(source); };
    holder.absent = function() { return !member(keys[1]) };
    holder.roundTrip = function(away) {
        if (!member(keys[0]) || !away() || !member(keys[0]) || !holder.apply(holder.own,record,[keys[0]]))
            throw Error('key membership after returning from another realm');
    };
    globalThis.__corpusSetup = holder;
})();
"#;
const INSTALLER: &str = r#"
(function(h) {
    delete globalThis.__corpusSetup;
    function log(...args) {
        if (__pageHost_count(args.length) !== args.length) throw Error('typed output arity');
        return h.apply(h.log, this, args);
    }
    globalThis.print = function print(value) { return log(value); };
    console.log = log;
    globalThis.__corpusTools = h;
    h.checkTyped = function() {
    __pageHost_pair(7);
    if (__pageHost_pair$0() !== 7 || __pageHost_pair$1() !== 8) throw Error('typed pair');
    const text = __pageHost_text(1);
    if (text !== 'ok' || __pageHost_text$0() !== 200 || __pageHost_text$1() !== text)
        throw Error('typed text status: returned '+text+', fields '+__pageHost_text$0()+'/'+__pageHost_text$1());
    };
})(globalThis.__corpusSetup);
"#;
const OPS: &[Binding] = &[
    Binding {
        name: "count",
        params: &[I32],
        results: &[I32],
    },
    Binding {
        name: "pair",
        params: &[I32],
        results: &[I32, I32],
    },
    Binding {
        name: "text",
        params: &[Handle],
        results: &[I32, String],
    },
];

fn configure() -> Result<()> {
    crate::browser::page::configure_bindings(&[PRELUDE])?;
    typed::configure_text(OPS, INSTALLER, &[], &["text"], &[])
}

#[derive(Default)]
struct Counts {
    classic: AtomicUsize,
    eval: AtomicUsize,
    constructor: AtomicUsize,
    late: AtomicUsize,
    delayed: AtomicUsize,
    eval_eligible: AtomicUsize,
    function_eligible: AtomicUsize,
    replayed: AtomicUsize,
    installed: AtomicUsize,
}

struct Runtime {
    counts: Counts,
    engine: Engine,
    rt: Module,
    linker: Linker<Host>,
    bootstrap: (e::ScriptUnit, Module),
    history: e::TierUpHistory,
    probes: std::sync::Mutex<
        std::collections::BTreeMap<std::string::String, (usize, std::string::String)>,
    >,
}
fn eager(engine: &Engine, source: &str) -> Result<(e::ScriptUnit, Module)> {
    let unit = e::compile_script_snapshot(&e::ScriptSnapshot::independent(
        Variant::Browser,
        options(),
        source.into(),
    ))?;
    let code = units::quick_module(engine, &unit.wasm)?;
    Ok((unit, code))
}
fn exception_message(s: &mut StoreContextMut<Host>, rt: Instance) -> Option<std::string::String> {
    let exception = s.take_pending_exception()?;
    let value = exception.field(&mut *s, 0).ok()?;
    let mut string = [Val::null_any_ref()];
    rt.get_func(&mut *s, "func/ToString")?
        .call(&mut *s, &[value], &mut string)
        .ok()?;
    let value = string[0];
    let alloc = rt.get_typed_func::<i32, i32>(&mut *s, "page_alloc").ok()?;
    let ptr = alloc.call(&mut *s, 65536).ok()?;
    let mut out = [Val::I32(0)];
    rt.get_func(&mut *s, "func/br_encode")?
        .call(&mut *s, &[value, Val::I32(ptr)], &mut out)
        .ok()?;
    let n = usize::try_from(out[0].i32()?).ok()?.min(65536);
    let mem = rt.get_memory(&mut *s, "memory")?;
    let bytes = mem.data(&*s).get(ptr as usize..ptr as usize + n)?;
    Some(std::string::String::from_utf8_lossy(bytes).into_owned())
}

fn invoke(s: &mut StoreContextMut<Host>, f: wasmtime::Func, rt: Instance) -> Result<()> {
    if let Err(err) = f.call(&mut *s, &[], &mut [Val::null_any_ref()]) {
        let ex = exception_message(s, rt).unwrap_or_default();
        anyhow::bail!(
            "{err:#}; exception {ex}; console {:?}",
            std::string::String::from_utf8_lossy(&s.data().output)
        );
    }
    Ok(())
}
fn execute(
    s: &mut StoreContextMut<Host>,
    rt: Instance,
    unit: &(e::ScriptUnit, Module),
) -> Result<()> {
    let entry = e::link_script_unit(&mut *s, &unit.0, &unit.1)?;
    invoke(s, entry, rt)
}
fn text(s: &mut StoreContextMut<Host>, rt: Instance, key: &str) -> Result<Val> {
    ensure!(key.len() <= 8388608, "source exceeds page_alloc limit");
    let p = rt
        .get_typed_func::<i32, i32>(&mut *s, "page_alloc")
        .map_err(error)?
        .call(&mut *s, key.len() as i32)
        .map_err(error)?;
    rt.get_memory(&mut *s, "memory")
        .unwrap()
        .write(&mut *s, p as usize, key.as_bytes())?;
    let mut result = [Val::null_any_ref()];
    rt.get_func(&mut *s, "func/br_decode")
        .unwrap()
        .call(
            &mut *s,
            &[Val::I32(p), Val::I32(key.len() as i32)],
            &mut result,
        )
        .map_err(error)?;
    Ok(result[0])
}
fn property(s: &mut StoreContextMut<Host>, rt: Instance, object: Val, key: &str) -> Result<Val> {
    let mut result = [text(s, rt, key)?];
    let args = [object, result[0]];
    rt.get_func(&mut *s, "func/get_property_value_str")
        .unwrap()
        .call(&mut *s, &args, &mut result)
        .map_err(error)?;
    Ok(result[0])
}
fn probe(
    s: &mut StoreContextMut<Host>,
    rt: Instance,
    name: &str,
) -> Result<wasmtime::Rooted<wasmtime::AnyRef>> {
    let global = rt
        .get_global(&mut *s, "global/global_this")
        .unwrap()
        .get(&mut *s);
    let tools = property(s, rt, global, "__corpusTools")?;
    property(s, rt, tools, name)?
        .unwrap_anyref()
        .copied()
        .context("missing runtime prelude probe")
}

#[derive(Debug)]
struct VisitFailure {
    phase: std::string::String,
    detail: std::string::String,
}
impl std::fmt::Display for VisitFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.phase, self.detail)
    }
}

struct Program(e::LazyScriptUnit, Module);
impl Program {
    fn new(engine: &Engine, source: std::string::String, threshold: u32) -> Result<Self> {
        let policy = crate::lazy::LazyOptions {
            tier_threshold: Some(threshold),
            batch_bytes: 1,
            ..Default::default()
        };
        let unit = e::compile_lazy_script_snapshot(&e::LazyScriptSnapshot::independent(
            Variant::Browser,
            options(),
            source,
            0,
            policy,
        ))?;
        let code = units::quick_module(engine, &unit.unit.wasm)?;
        Ok(Self(unit, code))
    }
}

#[derive(Clone, Copy)]
enum Source<'a> {
    Prelude,
    Classic(&'a Program),
    Eval(&'a str),
    Function(&'a str),
}

impl Runtime {
    fn new() -> Result<Self> {
        let mut config = crate::runtime_config();
        config
            .epoch_interruption(true)
            .compiler_inlining(wasmtime::Inlining::No);
        let engine = Engine::new(&config).map_err(error)?;
        let (rt, mut linker) = page::runtime_with_options(&engine, Variant::Browser, options())?;
        typed::link(&mut linker, "count", |n: i32| n).map_err(error)?;
        typed::link(&mut linker, "pair", |n: i32| (n, n + 1)).map_err(error)?;
        typed::link_text(
            &mut linker,
            "text",
            |_, _, call: &mut typed::TextCall<0>| {
                call.set(typed::ShortText::Latin1(b"ok"))?;
                Some(200i32)
            },
            |c, _, _, []| {
                let instance = c.offscript_instance();
                let value = typed::Strings::new(&mut *c, instance)?.latin1(&mut *c, b"ok")?;
                Ok((200i32, value))
            },
        )
        .map_err(error)?;
        let bootstrap = eager(
            &engine,
            "const __fetchBrowserExpected=true; __offscriptTTInstall(x=>x,x=>x); delete globalThis.__offscriptTTInstall; delete globalThis.__corpusTools; if ('__corpusTools' in globalThis || '__corpusSetup' in globalThis || '__pageHost_count' in globalThis || '__pageHost_pair' in globalThis || '__pageHost_text' in globalThis) throw Error('private name visible');",
        )?;
        Ok(Self {
            counts: Counts::default(),
            engine,
            rt,
            linker,
            bootstrap,
            history: Default::default(),
            probes: Default::default(),
        })
    }

    fn observe(
        &self,
        s: &mut StoreContextMut<Host>,
        rt: Instance,
        path: &Path,
        label: &str,
        probe: &str,
        result: wasmtime::Result<()>,
    ) {
        if let Err(error) = result {
            let message = exception_message(s, rt).unwrap_or_else(|| format!("{error:#}"));
            let mut probes = self.probes.lock().unwrap();
            let row = probes
                .entry(format!("{probe}: {message}"))
                .or_insert_with(|| (0, format!("{} {label}", path.display())));
            row.0 += 1;
        }
    }

    fn drain_turn(&self, s: &mut StoreContextMut<Host>, entries: &e::PageEntry) -> Result<()> {
        // Window agents return to their event loop before a future timer expires.
        // Pump each due deadline on the owner thread, as a document host does.
        let end = Instant::now() + std::time::Duration::from_secs(4);
        loop {
            entries.drain_jobs(&mut *s).map_err(error)?;
            let state = e::Host::shared_memory_state(s.data_mut());
            if state.has_ready_waiters() {
                ensure!(Instant::now() < end, "page task queue did not quiesce");
                continue;
            }
            let Some(next) = state.next_wait_deadline() else {
                break;
            };
            ensure!(
                next <= end && Instant::now() < end,
                "page still has a timer past the corpus turn budget"
            );
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
        Ok(())
    }

    fn visits(&self, path: &Path, programs: &[(&str, Source)], manual: bool) -> Result<usize> {
        let (mut store, rt) =
            visits::store_with_options(&self.engine, &self.rt, &self.linker, options())?;
        e::enable_shared_memory(&mut store, rt)?;
        let delayed = programs
            .first()
            .is_some_and(|(name, _)| *name == "late compiler");
        let (mut resume, gate) = if delayed {
            let (tx, rx) = std::sync::mpsc::channel();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        let scheduler = if manual {
            let (scheduler, worker) =
                visits::Scheduler::new(self.engine.clone(), Instant::now(), vec![], false, gate)?;
            e::enable_background_tier_up(&mut store, 128)?;
            let hook = Arc::clone(&scheduler);
            let wake = e::enable_tier_up_checkpoints(&mut store, self.history.clone(), move |s| {
                hook.poll(s, false)
            })?;
            scheduler.wake.set(wake).ok().context("duplicate wake")?;
            Some((scheduler, worker))
        } else {
            None
        };
        let run = (|| -> Result<()> {
            // Keep the root's function even if the author replaces globals.
            let root_probe = probe(&mut store.as_context_mut(), rt, "roundTrip")?;
            let entries = e::PageEntry::new(&mut store, rt).map_err(error)?;
            for (visit, (label, program)) in programs.iter().enumerate() {
                let result = (|| -> Result<()> {
                    let mut roots = RootScope::new(&mut store);
                    let mut s = roots.as_context_mut();
                    let parent = if visit == 0 {
                        None
                    } else {
                        // Reuse the host document id only after releasing the previous child.
                        let previous = page::enter_scoped_child(&mut s, rt, 7)?;
                        rt.get_typed_func::<(), ()>(&mut s, "func/bp_install")
                            .map_err(error)?
                            .call(&mut s, ())
                            .map_err(error)?;
                        Some(previous)
                    };
                    // Take host roots, then delete the private globals before any author code.
                    let verify = probe(&mut s, rt, "checkTyped")?;
                    let away = parent.map(|_| probe(&mut s, rt, "absent")).transpose()?;
                    let constructor = if matches!(program, Source::Function(_)) {
                        Some(probe(&mut s, rt, "construct")?)
                    } else {
                        None
                    };
                    execute(&mut s, rt, &self.bootstrap)?;
                    let result = entries.notify(&mut s, verify);
                    self.observe(&mut s, rt, path, label, "typed", result);
                    if let Some(away) = away {
                        let result = entries
                            .call(&mut s, root_probe, None, Some(Some(away)))
                            .map(drop);
                        self.observe(&mut s, rt, path, label, "key cache", result);
                    }
                    match program {
                        Source::Prelude => (),
                        Source::Classic(program) => {
                            let entry = e::link_lazy_script_unit(&mut s, &program.0, &program.1)?;
                            if let Some((scheduler, _)) = &scheduler {
                                scheduler.poll(s.as_context_mut(), true)?;
                            }
                            invoke(&mut s, entry, rt)?;
                        }
                        Source::Eval(source) | Source::Function(source) => {
                            let global = rt
                                .get_global(&mut s, "global/global_this")
                                .unwrap()
                                .get(&mut s);
                            let f = if let Some(make) = constructor {
                                make
                            } else {
                                property(&mut s, rt, global, "eval")?
                                    .unwrap_anyref()
                                    .copied()
                                    .context("missing global eval")?
                            };
                            let body = text(&mut s, rt, source)?.unwrap_anyref().copied();
                            let value = entries.call(&mut s, f, None, Some(body)).map_err(error)?;
                            if constructor.is_some() {
                                entries
                                    .notify(&mut s, value.context("Function returned no function")?)
                                    .map_err(error)?;
                            }
                        }
                    }
                    if !matches!(program, Source::Prelude) {
                        self.drain_turn(&mut s, &entries)?;
                        let count = match program {
                            Source::Prelude => unreachable!(),
                            Source::Classic(_) => &self.counts.classic,
                            Source::Eval(_) => &self.counts.eval,
                            Source::Function(_) => &self.counts.constructor,
                        };
                        count.fetch_add(1, Relaxed);
                        crate::corpus_cases::expected(path, &s.data().output)?;
                    }
                    s.data_mut().output.clear();
                    if let Some((scheduler, _)) = &scheduler {
                        scheduler.poll(s.as_context_mut(), true)?;
                    }
                    if let Some(previous) = parent {
                        rt.get_func(&mut s, "func/fs_realm_restore")
                            .unwrap()
                            .call(&mut s, &[previous], &mut [])
                            .map_err(error)?;
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    let message = exception_message(&mut store.as_context_mut(), rt);
                    let detail =
                        message.map_or_else(|| format!("{error:#}"), |js| format!("JS {js}"));
                    return Err(error.context(VisitFailure {
                        phase: (*label).into(),
                        detail,
                    }));
                }
                let cancelled = if let Some((scheduler, _)) = &scheduler {
                    scheduler.cancel(&mut store)?
                } else {
                    Vec::new()
                };
                store.gc(None).map_err(error)?;
                // The root scope dropped all child entry handles. Only the root probe remains live.
                unsafe { e::release_unused_script_units(&mut store) }?;
                if resume.is_some() {
                    if visit + 1 == programs.len() {
                        self.counts.delayed.fetch_add(cancelled.len(), Relaxed);
                        drop(resume.take());
                    } else {
                        ensure!(cancelled.is_empty(), "empty realm requested a compilation");
                    }
                }
                if let Some((scheduler, _)) = &scheduler {
                    self.counts.late.fetch_add(cancelled.len(), Relaxed);
                    scheduler.discard(&mut store, cancelled)?;
                }
            }
            Ok(())
        })();
        self.counts.installed.fetch_add(
            e::take_tier_up_totals(&mut store).installations as usize,
            Relaxed,
        );
        drop(resume);
        drop(store);
        let mut replayed = 0;
        if let Some((scheduler, worker)) = scheduler {
            replayed = scheduler.replayed.load(Relaxed);
            self.counts.replayed.fetch_add(replayed, Relaxed);
            drop(scheduler);
            worker
                .join()
                .map_err(|_| anyhow::anyhow!("compiler worker panicked"))?;
        }
        run.map(|()| replayed)
    }
}

// The classic script still runs in every classic visit. These scripts expose
// top-level bindings, property descriptors or frame depth in their output.
// Running the same text as a function body or indirect eval changes its oracle.
fn dynamic_exclusion(file: &str, mode: &str) -> Option<&'static str> {
    match (mode, file) {
        ("eval", "call-protocol-direct-calls") => {
            Some("the extra invocation changes the measured recursion depth")
        }
        (
            "eval",
            "eval-indirect-paths"
            | "global-and-property-fast-paths"
            | "global-function-redefines-configurable-property"
            | "native-lazy-eval"
            | "oxc-native-script-abi"
            | "tier0-eval-expressions"
            | "tier0-eval-functions"
            | "tier0-standalone-shell"
            | "with-statement"
            | "var-literal-hoisting",
        ) => Some(
            "expects persistent global lexical bindings or non-configurable script declarations",
        ),
        ("Function", "call-protocol-direct-calls") => {
            Some("top-level function reassignment is observed on globalThis")
        }
        (
            "Function",
            "direct-call-feedback"
                | "error-stack"
                | "leaf-stack-frames"
                | "revinline-stack-bailout-line"
                | "revinline2-leaf-stack-frame-dropped"
                | "revcallfb-kinds"
                | "revcallfb-stack"
                | "startup-encoded-descriptors",
        ) => {
            Some("asserts absolute source lines and stack frames changed by the Function wrapper")
        }
        ("Function", "revcallfb2-duplicate-frame") => {
            Some("the Function constructor adds an anonymous frame to the expected stack")
        }
        ("Function", "with-statement-scopes") => {
            Some("an arrow at script level has no enclosing arguments object")
        }
        (
            "Function",
            "call-and-global-read-fast-paths"
            | "declaration-names-all-forms"
            | "eval-distinct-units"
            | "eval-indirect-paths"
            | "eval-scoped-global-names"
            | "global-and-property-fast-paths"
            | "global-binding-index"
            | "global-function-redefines-configurable-property"
            | "global-read-records"
            | "global-reader-data-records"
            | "global-record-attributes"
            | "global-record-readers"
            | "global-record-writers"
            | "global-var-writes"
            | "lazy-inherited-direct-calls"
            | "native-lazy-eval"
            | "oxc-global-block-functions"
            | "oxc-native-direct-eval"
            | "oxc-native-script-abi"
            | "oxc-tiered-leaf-eval"
            | "tier0-cached-names"
            | "tier0-eval-active-root"
            | "tier0-eval-cache-bound"
            | "tier0-eval-data-only"
            | "tier0-eval-dynamic-captures"
            | "tier0-eval-expressions"
            | "tier0-eval-function-environments"
            | "tier0-eval-functions"
            | "tier0-eval-roots"
            | "tier0-function-constructors"
            | "tier0-merged-recipes"
            | "tier0-midturn"
            | "tier0-standalone-shell"
            | "tier0-tierup-globals"
            | "undefined-shadowing"
            | "var-literal-hoisting",
        ) => Some(
            "expects outer declarations to be visible as global bindings or global object properties",
        ),
        _ => None,
    }
}

#[test]
#[ignore = "linked Browser page host and visit replay corpus"]
fn page_host_js_corpus() -> Result<()> {
    // Registration freezes on the first Browser compilation in a process.
    // Other ignored library tests can select a different installer.
    if std::env::var_os("OFFSCRIPT_PAGE_CORPUS_CHILD").is_none() {
        // Exercise the compiler invariant in the landing check while leaving
        // production hosts and other tests in this process untouched.
        let paired = std::env::var_os("OFFSCRIPT_CHECK_PORTABLE").unwrap_or_else(|| {
            if std::env::var("OFFSCRIPT_TIER_THRESHOLD").as_deref() == Ok("2") { "1" } else { "0" }.into()
        });
        let status = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "page_corpus::page_host_js_corpus",
                "--ignored",
                "--nocapture",
            ])
            .env("OFFSCRIPT_PAGE_CORPUS_CHILD", "1")
            .env("OFFSCRIPT_CHECK_PORTABLE", paired)
            .status()?;
        ensure!(status.success(), "page host corpus exited {status}");
        return Ok(());
    }
    configure()?;
    let rt = Runtime::new()?;
    let threshold = crate::tier0::threshold()?.context("set OFFSCRIPT_TIER_THRESHOLD")?;
    let findings = crate::corpus_cases::Findings::default();
    let cases = crate::corpus_cases::run(
        "page_host_js_corpus",
        4,
        |name| match name {
            "atomics" | "web-assembly-shared-memory" => {
                Some("the document agent cannot block in Atomics.wait")
            }
            "web-fetch-server-headers" | "web-fetch" => {
                Some("requires server header exposure and server transport semantics")
            }
            _ => None,
        },
        |path, source| {
            let main = match Program::new(&rt.engine, source.to_owned(), threshold) {
                Ok(main) => main,
                Err(error) => {
                    findings.record(path, "classic/compile", &format!("{error:#}"));
                    return Ok(());
                }
            };
            let classic = Source::Classic(&main);
            let file = path.file_stem().unwrap().to_str().unwrap();
            let train = file == "replay-defaults-template" && threshold <= 300;
            let mut failures = Vec::new();
            let mut run = |name: &str, visits: &[(&str, Source)], manual: bool| match rt
                .visits(path, visits, manual)
            {
                Err(error) => {
                    if let Some(visit) = error.downcast_ref::<VisitFailure>() {
                        findings.record(path, &format!("{name}/{}", visit.phase), &visit.detail);
                    } else {
                        failures.push(format!("{name}: {error:#}"));
                    }
                }
                Ok(0)
                    if train && matches!(visits, [("fresh Store replay", Source::Classic(_))]) =>
                {
                    failures.push("fresh Store did not install any trained batch".into());
                }
                _ => {}
            };
            if train {
                run(
                    "late publication",
                    &[
                        ("late compiler", Source::Prelude),
                        ("retire training realm", classic),
                    ],
                    true,
                );
            }
            // Both tests explicitly exhaust an irrevocable per-Store quota.
            let quota = matches!(
                file,
                "web-assembly-limits" | "web-assembly-allocation-failure"
            );
            for (name, version) in [
                ("classic", classic),
                ("eval", Source::Eval(source)),
                ("Function", Source::Function(source)),
            ] {
                if let Some(reason) = dynamic_exclusion(file, name) {
                    eprintln!("skip {name} {}: {reason}", path.display());
                    continue;
                }
                match version {
                    Source::Eval(_) => {
                        rt.counts.eval_eligible.fetch_add(1, Relaxed);
                    }
                    Source::Function(_) => {
                        rt.counts.function_eligible.fetch_add(1, Relaxed);
                    }
                    _ => {}
                }
                if quota {
                    run(name, &[("root", version)], true);
                    run(
                        name,
                        &[("warm root", Source::Prelude), ("first child", version)],
                        true,
                    );
                    run(
                        name,
                        &[
                            ("warm root", Source::Prelude),
                            ("retire child", Source::Prelude),
                            ("replacement child", version),
                        ],
                        true,
                    );
                } else {
                    run(
                        name,
                        &[
                            ("root", version),
                            ("first child", version),
                            ("retired child replacement", version),
                        ],
                        true,
                    );
                }
                run(name, &[("fresh Store replay", version)], true);
                run(name, &[("synchronous", version)], false);
            }
            if train && rt.counts.delayed.load(Relaxed) == 0 && failures.is_empty() {
                failures.push(
                    "expected a finished compile after collection of the training child".into(),
                );
            }
            ensure!(failures.is_empty(), "{}", failures.join("\n    "));
            Ok(())
        },
    );
    let c = &rt.counts;
    eprintln!(
        "page visits with output: classic={} eval={} Function={}; worker/history installations={} replays={} cancelled completions={}",
        c.classic.load(Relaxed),
        c.eval.load(Relaxed),
        c.constructor.load(Relaxed),
        c.installed.load(Relaxed),
        c.replayed.load(Relaxed),
        c.late.load(Relaxed)
    );
    eprintln!(
        "dynamic scripts eligible: eval={}, Function={}; compiles released after retirement={}",
        c.eval_eligible.load(Relaxed),
        c.function_eligible.load(Relaxed),
        c.delayed.load(Relaxed)
    );
    let probes = rt.probes.into_inner().unwrap();
    for (name, (count, first)) in &probes {
        eprintln!("FAIL runtime prelude {name} ({count} visits, first {first})");
    }
    cases?;
    ensure!(probes.is_empty(), "{} prelude failures", probes.len());
    if crate::units::portable_check::enabled() {
        let (batches, bodies, differences, sizes) = crate::units::portable_check::totals();
        eprintln!("portable check: batches={batches} function bodies={bodies} size-policy differences={sizes} unexplained differences={differences}");
        if std::env::var("OFFSCRIPT_CHECK_PORTABLE").as_deref() != Ok("report") {
            ensure!(differences == 0, "portable compilation changed {differences} functions");
        }
    }
    findings.check("page")
}
