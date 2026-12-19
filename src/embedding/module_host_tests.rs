//! A host that plays a browser embedder: module scripts answered from
//! preloaded sources by `Host::load_module`, run with `import_module`
//! (docs/module-embedding.md).
use super::{ModuleAnswer, ModuleEntry, ModuleKind};
use crate::units::testing;
use std::collections::HashMap;
use wasmtime::{Instance, Module, Store, Val};

const BASE: &str = "https://example.test/app/";

/// Resolves a relative specifier against the referrer's URL, or takes an
/// absolute one, as an embedder's import map would.
fn resolve(referrer: &str, specifier: &str) -> String {
    if specifier.starts_with("https://") { return specifier.to_owned(); }
    let base = if referrer.is_empty() { BASE } else { &referrer[..referrer.rfind('/').unwrap() + 1] };
    format!("{base}{}", specifier.trim_start_matches("./"))
}

struct Page {
    store: Store<crate::host::Host>,
    runtime: Instance,
}

impl Page {
    /// A store whose first script is `classic`, with `sources` as the
    /// host's preloaded module graph (by URL); a URL missing from it fails.
    fn new(classic: &str, sources: HashMap<String, String>, cache: bool) -> Self {
        let options = crate::JavascriptOptions::default();
        let unit = testing::units(crate::units::Variant::Script, options, &[classic]).remove(0);
        let (mut store, runtime, result) = testing::start(options, &unit, true);
        assert_eq!(result.unwrap(), 0);
        store.data_mut().module_cache = Some(cache);
        store.data_mut().module_loader = Some(Box::new(move |_, referrer: &str, specifier: &str, kind: ModuleKind| {
            let url = resolve(referrer, specifier);
            match sources.get(&url) {
                // A JSON module is keyed apart from a script at its URL.
                Some(source) => ModuleAnswer::Ready {
                    key: if kind == ModuleKind::Json { format!("json:{url}") } else { url.clone() },
                    url,
                    source: source.clone(),
                },
                None => ModuleAnswer::Failed(format!("Failed to fetch {url}")),
            }
        }));
        Self { store, runtime }
    }

    fn import(&mut self, specifier: &str) -> ModuleEntry {
        super::import_module(&mut self.store, self.runtime, specifier).unwrap()
    }

    /// A later classic script, with its microtask checkpoint.
    fn script(&mut self, source: &str) {
        let source = format!("{source}\n__fsDrain();");
        let entry = if let Ok(threshold) = std::env::var("OFFSCRIPT_TIER_THRESHOLD") {
            let threshold = if threshold == "inf" { u32::MAX } else { threshold.parse().unwrap() };
            let policy = crate::lazy::LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
            let unit = crate::dynamic::compile_lazy_script_unit(&mut self.store, &source, 0, &policy).unwrap();
            let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
            crate::dynamic::link_lazy_script_unit(&mut self.store, &unit, &module).unwrap()
        } else {
            let unit = super::compile_script_unit(&mut self.store, &source).unwrap();
            let module = Module::new(testing::engine(), &unit.wasm).unwrap();
            super::link_script_unit(&mut self.store, &unit, &module).unwrap()
        };
        entry.call(&mut self.store, &[], &mut [Val::AnyRef(None)]).unwrap();
    }

    fn output(&self) -> String {
        String::from_utf8_lossy(&self.store.data().stdout).into_owned()
    }
}

fn page_sources() -> HashMap<String, String> {
    [
        // A static import, a JSON module, a cycle and import.meta.url.
        ("entry1.js", "import { a, shared } from './a.js'; import { cycleA } from './cycle-a.js';\
            import data from './data.json' with { type: 'json' };\
            order.push('entry1 ' + a + ' ' + shared() + ' ' + cycleA() + ' ' + data.answer);\
            console.log('meta ' + import.meta.url);"),
        ("a.js", "import { shared } from './shared.js'; export const a = 'A'; export { shared };"),
        ("shared.js", "globalThis.sharedRuns = (globalThis.sharedRuns || 0) + 1; export function shared() { return 'S' + globalThis.sharedRuns; }"),
        ("cycle-a.js", "import { cycleB } from './cycle-b.js'; export function cycleA() { return 'a' + cycleB(); } export const nameA = 'na';"),
        ("cycle-b.js", "import { nameA } from './cycle-a.js'; export function cycleB() { return 'b' + nameA; }"),
        ("data.json", "{\"answer\": 42}"),
        // Top-level await on a promise a later classic script settles, a
        // dynamic import of a preloaded module, and the shared dependency.
        ("entry2.js", "import { shared } from './shared.js'; const lazy = await import('./lazy.js'); await gate;\
            order.push('entry2 ' + shared() + ' ' + lazy.value);"),
        ("lazy.js", "export const value = 'lazy';"),
        // A failed load and a module that throws.
        ("failing.js", "import './missing.js'; order.push('failing ran');"),
        ("throws.js", "order.push('throws started'); throw new RangeError('module threw');"),
        // An awaited rejection.
        ("rejects.js", "await Promise.resolve(); throw new TypeError('rejected later');"),
    ].into_iter().map(|(name, source)| (format!("{BASE}{name}"), source.to_owned())).collect()
}

/// A page with a classic script and module scripts sharing one module map:
/// a static import, a cycle, JSON, a dynamic import, top-level await, a
/// failed load (TypeError), a module that throws, and two entries sharing a
/// dependency that evaluates once.
#[test]
fn module_scripts_run_through_the_hosts_loader() {
    let classic = "var order = ['classic']; var openGate; var gate = new Promise(function (resolve) { openGate = resolve; });";
    let mut page = Page::new(classic, page_sources(), true);
    assert_eq!(page.import(&format!("{BASE}entry1.js")), ModuleEntry::Evaluated);
    assert!(page.output().contains(&format!("meta {BASE}entry1.js\n")), "{}", page.output());
    assert_eq!(page.import(&format!("{BASE}entry2.js")), ModuleEntry::Pending);
    let ModuleEntry::Threw(failed) = page.import("./failing.js") else { panic!("failing.js did not throw") };
    assert!(failed.starts_with("TypeError") && failed.contains("Failed to fetch https://example.test/app/missing.js"), "{failed}");
    assert_eq!(page.import("./throws.js"), ModuleEntry::Threw("RangeError: module threw".into()));
    // An entry that is already evaluated is not evaluated again.
    assert_eq!(page.import("./throws.js"), ModuleEntry::Threw("RangeError: module threw".into()));
    assert_eq!(page.import("./rejects.js"), ModuleEntry::Threw("TypeError: rejected later".into()));
    assert_eq!(super::settled_module_entries(&mut page.store, page.runtime).unwrap(), vec![]);
    page.script("openGate(); console.log('order ' + order.join(', ') + '; shared ran ' + sharedRuns);");
    let settled = super::settled_module_entries(&mut page.store, page.runtime).unwrap();
    assert_eq!(settled, vec![(format!("{BASE}entry2.js"), Ok(()))]);
    // Each module body ran once: throws.js's error is kept, not re-thrown
    // by running it again; shared.js ran once for both entries.
    assert!(page.output().contains("order classic, entry1 A S1 abna 42, throws started; shared ran 1\n"), "{}", page.output());
    page.script("console.log('after ' + order[order.length - 1]);");
    assert!(page.output().contains("after entry2 S1 lazy"), "{}", page.output());
}

#[test]
fn module_lazy_bindings_and_stacks_match_eager() {
    let sources: HashMap<_, _> = [
        ("a.js", r#"
            import { read, write, fail } from "./b.js";
            export let value = 1;
            for (let i = 0; i < 5; i++) {
                value++;
                console.log(read());
                try { write(42); } catch (error) { console.log(error.name); }
                try { fail(); } catch (error) { console.log(error.stack); }
            }
        "#),
        ("b.js", r#"
            import { value } from "./a.js";
            export function read() { return value; }
            export function write(next) { value = next; }
            export function fail() { throw Error("stack"); }
            try { read(); } catch (error) { console.log(error.name); }
        "#),
    ].into_iter().map(|(name, source)| (format!("{BASE}{name}"), source.to_owned())).collect();

    let run = |threshold: Option<u32>| {
        let mut page = Page::new("", sources.clone(), false);
        page.store.data_mut().module_lazy = threshold.map(|threshold| {
            std::sync::Arc::new(crate::lazy::LazyOptions {
                tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default()
            })
        });
        assert_eq!(page.import("./a.js"), ModuleEntry::Evaluated);
        page.output()
    };
    let eager = run(None);
    assert!(eager.starts_with("ReferenceError\n2\nTypeError\n"), "{eager}");
    assert!(eager.contains("6\nTypeError\nError: stack"));
    assert_eq!(run(Some(u32::MAX)), eager);
    assert_eq!(run(Some(2)), eager);
}

#[test]
fn shared_module_code_keeps_separate_urls_and_live_environments() {
    // One source digest, two module records. Running and promoting a closure
    // in the first record must not redirect it to the second record's Scope.
    let source = "let n = 0; export function step() { return ++n; } export const url = import.meta.url;";
    let entry = r#"
        import * as a from "./one.js";
        import * as b from "./two.js";
        import * as again from "./one.js";
        console.log(a.url, b.url, a === again, a === b, a.step === b.step);
        const f = a.step;
        for (let i = 0; i < 10; i++) f();
        console.log(f(), b.step(), again.step(), b.step());
    "#;
    let sources = [
        (format!("{BASE}main.js"), entry.to_owned()),
        (format!("{BASE}one.js"), source.to_owned()),
        (format!("{BASE}two.js"), source.to_owned()),
    ].into_iter().collect::<HashMap<_, _>>();
    for threshold in [u32::MAX, 2, 2] {
        let mut page = Page::new("", sources.clone(), true);
        page.store.data_mut().module_lazy = Some(std::sync::Arc::new(crate::lazy::LazyOptions {
            tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default()
        }));
        assert_eq!(page.import("./main.js"), ModuleEntry::Evaluated);
        assert_eq!(page.output(), format!("{BASE}one.js {BASE}two.js true false false\n11 1 12 2\n"));
    }
}

#[test]
fn module_batches_do_not_record_in_site_history() {
    if !crate::dynamic::tiered_modules() { return; }

    let source = r#"
        function step(n) { return n + 1; }
        function hot(functions, n) {
            let total = 0;
            for (let i = 0; i < n; i++) total += functions[0](i);
            return total;
        }
        const functions = [step];
        export function check() {
            let total = 0;
            for (let i = 0; i < 80; i++) total += hot(functions, 12);
            return total;
        }
        globalThis.checkModule = check;
        console.log(check());
    "#;
    let make_page = || Page::new("", [(format!("{BASE}feedback.js"), source.into())].into(), false);
    let history = super::TierUpHistory::default();
    let mut page = make_page();
    page.store.data_mut().module_lazy = Some(std::sync::Arc::new(crate::lazy::LazyOptions {
        tier_threshold: Some(64), batch_bytes: 8192, ..Default::default()
    }));
    super::enable_background_tier_up(&mut page.store, 32).unwrap();
    super::enable_tier_up_checkpoints(&mut page.store, history.clone(), |_| Ok(())).unwrap();
    assert_eq!(page.import("./feedback.js"), ModuleEntry::Evaluated);
    let requests = super::take_tier_up_requests(&mut page.store).unwrap();
    assert!(!requests.is_empty());
    for request in requests {
        let compiled = request.compile(testing::engine(), |engine, wasm, _| {
            Module::new(engine, wasm).map_err(|error| anyhow::anyhow!("{error:#}"))
        }).unwrap();
        assert!(super::install_tier_up(&mut page.store, compiled).unwrap());
    }
    page.script("console.log(checkModule());");
    assert_eq!(page.output(), "6240\n6240\n");
    assert_eq!(history.script_feedback_summary(crate::param_feedback::source_hash(source)), Default::default());
    assert!(!history.may_contain(jawsm::script_identity(source)));
}

#[test]
fn first_visit_uses_eager_module_cache_after_publication() {
    use crate::units::{Variant, module_cache};
    if !crate::dynamic::tiered_modules() || !module_cache::enabled() { return; }

    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let source = format!("export function value() {{ return '{nonce}'; }} console.log(value());");
    let make_page = |first_visit: bool| {
        let mut page = Page::new("", [(format!("{BASE}cached.js"), source.clone())].into(), true);
        let host = page.store.data_mut();
        // A present collector takes the automatic policy; a present lazy
        // policy lets the test select the same settings on every visit.
        host.module_precompiles = Some(Vec::new());
        host.module_lazy = first_visit.then(|| std::sync::Arc::new(crate::lazy::LazyOptions {
            tier_threshold: Some(u32::MAX), ..Default::default()
        }));
        assert_eq!(page.import("./cached.js"), ModuleEntry::Evaluated);
        assert_eq!(page.output(), format!("{nonce}\n"));
        page
    };
    let engine = testing::engine();
    let digest = module_cache::digest(engine, Variant::Script, Default::default(), &source, None).unwrap();

    let mut cold = make_page(true);
    let jobs = cold.store.data_mut().module_precompiles.as_mut().unwrap();
    assert_eq!(jobs.len(), 1);
    let policy = crate::lazy::LazyOptions { tier_threshold: Some(u32::MAX), ..Default::default() };
    let lazy_digest = module_cache::digest(engine, Variant::Script, Default::default(), &source, Some(&policy)).unwrap();
    let files = crate::runtime_cache::FileStore::open().unwrap();
    // Reload the published record without the in-process unit cache. A
    // data-only module uses the runtime's template, so there is no private
    // native file under its source digest.
    let (stored, _) = module_cache::load(engine, &lazy_digest, &source).unwrap();
    assert!(stored.lazy().unwrap().uses_shared_entry().unwrap());
    assert!(!module_cache::present(&files, &lazy_digest));
    let bodies = module_cache::deferred_bodies_name(&lazy_digest).unwrap();
    files.write(&bodies, b"old body sidecar").unwrap();
    let job = jobs.pop().unwrap();
    assert_eq!(job.cache_key(), digest);
    assert!(module_cache::find(engine, &digest, &source).is_none());

    job.compile(|engine, wasm| Module::new(engine, wasm).map_err(|error| anyhow::anyhow!("{error:#}"))).unwrap();
    let (background, native) = module_cache::load(engine, &digest, &source).unwrap();
    assert!(background.lazy().is_none());
    drop(cold);
    assert!(module_cache::find(engine, &lazy_digest, &source).is_none());
    assert!(!module_cache::record_exists(&files, &lazy_digest));
    assert!(files.open_file(&bodies, u64::MAX).is_none());
    let warm = make_page(true);
    assert!(warm.store.data().module_precompiles.as_ref().unwrap().is_empty());

    module_cache::remove_for_test(&digest);
    job.require_eager().unwrap();
    let eager = make_page(true);
    assert!(eager.store.data().module_precompiles.as_ref().unwrap().is_empty());
    let (foreground, eager_native) = module_cache::load(engine, &digest, &source).unwrap();
    assert_eq!(background.script().wasm, foreground.script().wasm);
    assert_eq!(background.script().link_metadata().unwrap(), foreground.script().link_metadata().unwrap());
    assert_eq!(native.serialize().unwrap(), eager_native.serialize().unwrap());
}

/// A host that answers false from `module_cache` compiles its modules for
/// each load and leaves nothing behind; one that answers true reuses them.
#[test]
fn module_cache_opt_out_keeps_no_unit() {
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let options = crate::JavascriptOptions::default();
    for cache in [false, true] {
        let source = format!("order.push('cache {cache} {nonce}');");
        let sources: HashMap<String, String> = [(format!("{BASE}m.js"), source.clone())].into_iter().collect();
        let digest = crate::units::module_cache::digest(testing::engine(), crate::units::Variant::Script, options, &source, None).unwrap();
        for _ in 0..2 {
            let mut page = Page::new("var order = [];", sources.clone(), cache);
            assert_eq!(page.import(&format!("{BASE}m.js")), ModuleEntry::Evaluated);
            page.script("console.log(order.join());");
            assert_eq!(page.output(), format!("cache {cache} {nonce}\n"));
        }
        let reused = crate::units::module_cache::reused(testing::engine(), &digest).is_some();
        let stored = crate::units::module_cache::load(testing::engine(), &digest, &source).is_some();
        assert_eq!((reused, stored), (cache && crate::units::module_cache::enabled(), cache && crate::units::module_cache::enabled()), "cache {cache}");
    }
}

/// The page adapter a browser shipped before `load_module` (Bowser
/// 33d392d, page_offscript.rs), as closely as a script can play it: it
/// captures the private `__es` entries before author code, replaces the
/// loader (`module_set_compile`) with one over a preloaded source map that
/// compiles with kind 6, pokes `import.meta.url` into the environment slot
/// (`module_native(3, env, fields.m)`) from a wrapped `module_register`,
/// runs an entry through `module_import` with the `root` workaround, and
/// reads the result with the `promise_*` intrinsics; its host refuses
/// `ModuleLoad`. Pinned until that browser migrates.
const LEGACY_ADAPTER: &str = r#"
var legacy = (function () {
  var es = __es, parse = JSON.parse;
  var registry = es.module_map, native = es.module_native;
  var register = es.module_register, importModule = es.module_import;
  var settled = es.promise_state, reason = es.promise_result;
  var urls = Object.create(null), root = null;
  var base = 'https://example.test/app/';
  var sources = {
    'https://example.test/app/entry.js': "import { dep } from './dep.js'; const lazy = await import('./lazy.js');\n" +
      "console.log('legacy ' + dep + ' ' + lazy.value + ' ' + import.meta.url);",
    'https://example.test/app/dep.js': "export const dep = 'dep:' + import.meta.url;",
    'https://example.test/app/lazy.js': "export const value = 'lazy';"
  };
  function resolveKey(referrer, specifier) {
    if (specifier.indexOf('https://') === 0) return specifier;
    var from = referrer === '' ? base : referrer.slice(0, referrer.lastIndexOf('/') + 1);
    return from + specifier.replace('./', '');
  }
  var compile = es.module_set_compile(function (kind, referrer, specifier) {
    var type = kind >> 8, key = root;
    root = null;
    if ((kind & 255) !== 7 || type > 1) throw new TypeError('Unsupported module request');
    if (key === null) key = resolveKey(referrer, specifier);
    if (key in registry) return key;
    var text = sources[key];
    if (text === undefined) throw new TypeError('Module was not preloaded');
    urls[key] = key + '?response';
    return compile(6, key, text);
  });
  es.module_register = function (info, wrapper) {
    var record = register(info, wrapper), fields = parse(info);
    if (fields.m && urls[record.key] !== undefined) native(3, record.env, fields.m).url = urls[record.key];
    return record;
  };
  es.module_set_referrer('');
  es.module_import = function (referrer, specifier, options) { return importModule(referrer, specifier, options); };
  return {
    run: function (key) {
      root = key;
      var evaluation;
      try { evaluation = importModule(undefined, key); } finally { root = null; }
      return evaluation;
    },
    state: function (promise) { return settled(promise) === 2 ? 'rejected ' + reason(promise) : String(settled(promise)); }
  };
})();
"#;

#[test]
fn legacy_adapter_modules_keep_working() {
    for cache in [true, false] {
        let options = crate::JavascriptOptions::default();
        let unit = testing::units(crate::units::Variant::Script, options, &[LEGACY_ADAPTER]).remove(0);
        let (store, runtime, result) = testing::start(options, &unit, true);
        assert_eq!(result.unwrap(), 0);
        let mut page = Page { store, runtime };
        page.store.data_mut().module_cache = Some(cache);
        page.store.data_mut().allow_module_load = Some(false);
        page.script("var evaluation = legacy.run('https://example.test/app/entry.js');");
        page.script("console.log('state ' + legacy.state(evaluation));");
        let output = page.output();
        assert!(output.contains("legacy dep:https://example.test/app/dep.js?response lazy https://example.test/app/entry.js?response\n"), "cache {cache}: {output}");
        assert!(output.contains("state 1\n"), "cache {cache}: {output}");
    }
}


#[test]
fn wasm_esm_source_phase_uses_binary_answers_and_the_real_module_map() {
    let mut page = Page::new("__es.module_set_referrer('');", HashMap::new(), true);
    let bytes: std::sync::Arc<[u8]> = wat::parse_str(r#"(module
        (import "./not-loaded.js" "f" (func))
        (func (export "answer") (result i32) i32.const 42))"#).unwrap().into();
    let loads = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = loads.clone();
    page.store.data_mut().module_loader = Some(Box::new(move |_, referrer, specifier, _| {
        let url = resolve(referrer, specifier);
        seen.lock().unwrap().push(url.clone());
        if url.ends_with("/binary.js") {
            ModuleAnswer::Wasm { key: url.clone(), url, bytes: bytes.clone() }
        } else if url.ends_with("/entry.js") {
            ModuleAnswer::Ready { key: url.clone(), url, source:
                "import source first from './binary.js'; import source second from './binary.js'; export {first}; globalThis.savedSource=first; console.log('static',first===second,first instanceof WebAssembly.Module);".into() }
        } else if url.ends_with("/text.wasm") {
            ModuleAnswer::Ready { key: url.clone(), url, source:"export const value=43;".into() }
        } else { ModuleAnswer::Failed("unexpected dependency".into()) }
    }));
    assert_eq!(page.import(&format!("{BASE}entry.js")), ModuleEntry::Evaluated);
    assert!(!loads.lock().unwrap().iter().any(|url| url.ends_with("/not-loaded.js")));
    page.script(&format!(r#"
        import.source('{BASE}binary.js').then(function(m){{
          console.log('dynamic',m===savedSource,WebAssembly.Module.exports(m)[0].name);
          console.log('instance',new WebAssembly.Instance(m,{{'./not-loaded.js':{{f:function(){{}}}}}}).exports.answer());
        }});
        import('{BASE}entry.js').then(function(n){{console.log('reexport',n.first===savedSource)}});
        import('{BASE}text.wasm').then(function(n){{console.log('text',n.value)}});
        import.source('{BASE}text.wasm').catch(function(e){{console.log('js-source',e instanceof SyntaxError)}});
        import('{BASE}binary.js').catch(function(e){{console.log('evaluation',e instanceof TypeError)}});
    "#));
    let out = page.output();
    for expected in ["static true true", "dynamic true answer", "instance 42", "reexport true", "text 43", "js-source true", "evaluation true"] {
        assert!(out.contains(expected), "missing {expected}: {out}");
    }
    assert_eq!(loads.lock().unwrap().iter().filter(|url| url.ends_with("/not-loaded.js")).count(), 1);
}


fn wasm_esm_page(js: &[(&str, &str)], wasm: &[(&str, &str)]) -> Page {
    let mut answers = HashMap::new();
    for &(name, source) in js {
        let url = format!("{BASE}{name}");
        answers.insert(url.clone(), ModuleAnswer::Ready { key: url.clone(), url, source: source.into() });
    }
    for &(name, source) in wasm {
        let url = format!("{BASE}{name}");
        answers.insert(url.clone(), ModuleAnswer::Wasm { key: url.clone(), url, bytes: wat::parse_str(source).unwrap().into() });
    }
    let mut page = Page::new("__es.module_set_referrer('');", HashMap::new(), true);
    assert!(page.store.data().embedded.web_assembly().is_none(), "no Wasm state before first use");
    page.store.data_mut().module_loader = Some(Box::new(move |_, referrer, specifier, _| {
        let url = resolve(referrer, specifier);
        answers.get(&url).cloned().unwrap_or_else(|| ModuleAnswer::Failed(format!("Missing {url}")))
    }));
    page
}

#[test]
fn wasm_esm_graph_cycles_live_bindings_and_namespace_identity() {
    let mut page = wasm_esm_page(&[
        ("host.js", "import {value} from './main.wasm'; export function host(){return 3} globalThis.observedCycle=function(){return value};"),
        ("entry.js", "import * as ns from './main.wasm'; import {value,set,sum} from './main.wasm'; import source source from './main.wasm'; export {value,set,sum,ns,source};"),
    ], &[
        ("dep.wasm", "(module (global (export \"g\") (mut i32) (i32.const 100)))"),
        ("main.wasm", r#"(module
          (import "./host.js" "host" (func $host (result i32)))
          (import "./dep.wasm" "g" (global $g (mut i32)))
          (global $local (mut i32) (i32.const 7))
          (global $v v128 (v128.const i32x4 1 2 3 4))
          (export "value" (global $local)) (export "opaque" (global $v))
          (func (export "set") (param i32) local.get 0 global.set $local)
          (func (export "sum") (result i32) call $host global.get $g i32.add global.get $local i32.add))"#),
    ]);
    assert_eq!(page.import(&format!("{BASE}entry.js")), ModuleEntry::Evaluated);
    page.script(&format!(r#"
      import('{BASE}entry.js').then(async function(n){{
        console.log('initial',n.value,n.ns.value,observedCycle(),n.sum());
        n.set(19); console.log('live',n.value,n.ns.value,observedCycle(),n.sum());
        const again=await import('{BASE}main.wasm');
        const instance=WebAssembly.namespaceInstance(again);
        console.log('identity',again===n.ns,instance===WebAssembly.namespaceInstance(n.ns),instance instanceof WebAssembly.Instance);
        instance.exports.set(25); console.log('instance',n.value,n.ns.value);
        const source=await import.source('{BASE}main.wasm'); console.log('source',source===n.source);
        try{{console.log(again.opaque)}}catch(e){{console.log('tdz',e instanceof ReferenceError)}}
        console.log('native',Function.prototype.toString.call(WebAssembly.namespaceInstance));
      }}).catch(function(e){{console.log('unexpected',e.name,e.message)}});
    "#));
    let out = page.output();
    for expected in ["initial 7 7 7 110", "live 19 19 19 122", "identity true true true", "instance 25 25", "source true", "tdz true", "[native code]"] {
        assert!(out.contains(expected), "missing {expected}: {out}");
    }
}

#[test]
fn wasm_esm_wasm_cycles_and_js_tdz_fail_at_evaluation() {
    let mut page = wasm_esm_page(&[
        ("tdz.js", "import './tdz.wasm'; export const uninitialized=9;"),
    ], &[
        ("a.wasm", r#"(module (import "./b.wasm" "f" (func)) (func (export "f")))"#),
        ("b.wasm", r#"(module (import "./a.wasm" "f" (func)) (func (export "f")))"#),
        ("tdz.wasm", r#"(module (import "./tdz.js" "uninitialized" (global i32)))"#),
    ]);
    page.script(&format!(r#"
      import('{BASE}a.wasm').catch(async function(e){{
        console.log('wasm-cycle',e instanceof WebAssembly.LinkError);
        console.log('source-after-error',(await import.source('{BASE}a.wasm')) instanceof WebAssembly.Module);
      }});
      import('{BASE}tdz.js').catch(function(e){{console.log('js-tdz',e instanceof ReferenceError)}});
    "#));
    let out=page.output();
    for expected in ["wasm-cycle true", "source-after-error true", "js-tdz true"] { assert!(out.contains(expected), "{out}"); }
}

#[test]
fn wasm_esm_policy_cache_hits_attributes_and_intrinsic_constructors() {
    let mut page=wasm_esm_page(&[], &[("module", "(module)")]);
    let checks=std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen=checks.clone();
    page.store.data_mut().compilation_policy=Some(Box::new(move |realm,kind| {
        seen.lock().unwrap().push((realm,kind)); kind.is_some()
    }));
    page.script(&format!(r#"
      const NativeModule=WebAssembly.Module;
      globalThis.WebAssembly={{Module:function(){{throw new Error('poisoned constructor')}}}};
      import.source('{BASE}module').then(async function(first){{
        console.log('intrinsic',first instanceof NativeModule);
        console.log('cached',first===await import.source('{BASE}module'));
        try{{await import.source('{BASE}module',{{with:{{type:'json'}}}})}}catch(e){{console.log('attribute',e instanceof TypeError)}}
        console.log('not-poisoned',first===await import.source('{BASE}module'));
      }}).catch(function(e){{console.log('unexpected',e.name,e.message)}});
    "#));
    let out=page.output();
    for expected in ["intrinsic true", "cached true", "attribute true", "not-poisoned true"] { assert!(out.contains(expected), "{out}"); }
    assert!(checks.lock().unwrap().iter().all(|(_,kind)|kind.is_some()), "ESM must not call the byte-compilation hook");
    page.store.data_mut().allow_module_load=Some(false);
    page.script(&format!("import.source('{BASE}module').catch(function(e){{console.log('denied-cache',e.name)}});"));
    assert!(page.output().contains("denied-cache"), "{}",page.output());
}

#[test]
fn wasm_esm_record_quota_and_compiled_code_cache_are_bounded() {
    let mut page=Page::new("__es.module_set_referrer('');",HashMap::new(),true);
    let bytes:std::sync::Arc<[u8]>=wat::parse_str("(module)").unwrap().into();
    page.store.data_mut().module_loader=Some(Box::new(move |_,_,specifier,_| ModuleAnswer::Wasm{
        key:specifier.into(),url:specifier.into(),bytes:bytes.clone(),
    }));
    page.script(r#"
      const requests=[];
      for(let i=0;i<260;i++)requests.push(import.source('source-'+i));
      Promise.allSettled(requests).then(function(results){
        let accepted=0,rejected=0;for(const result of results){if(result.status==='fulfilled')accepted++;else if(result.reason instanceof WebAssembly.CompileError)rejected++}
        console.log('quota',accepted,rejected,Object.keys(__es.module_map).length);
      });
    "#);
    assert!(page.output().contains("quota 256 4 256"),"{}",page.output());
    let (records,keys,live,bytes)=crate::web_assembly::esm_statistics(&page.store.data().embedded).unwrap();
    assert_eq!((records,keys,live),(256,1,1));
    assert!(bytes<64*1024*1024);
}


#[test]
fn wasm_esm_parse_errors_are_cached_without_evaluating_dependencies() {
    let mut page=wasm_esm_page(&[("root", "import './good'; import './bad';"), ("host", "export function run(){globalThis.started=true}")], &[
        ("good",r#"(module (import "./host" "run" (func $run)) (start $run))"#),
        ("reserved",r#"(module (import "wasm-js:forbidden" "f" (func)))"#),
    ]);
    let original=page.store.data_mut().module_loader.take().unwrap();
    let mut original=original;
    page.store.data_mut().module_loader=Some(Box::new(move |realm,referrer,specifier,kind|{
        if specifier.ends_with("bad") {ModuleAnswer::Wasm{key:format!("{BASE}bad"),url:String::new(),bytes:vec![0,97,115,109,1].into()}}
        else{original(realm,referrer,specifier,kind)}
    }));
    page.script(&format!(r#"
      import.source('{BASE}bad').catch(async function(first){{
        console.log('decode',first instanceof WebAssembly.CompileError);
        try{{await import.source('{BASE}bad')}}catch(second){{console.log('cached-error',first===second)}}
      }});
      import.source('{BASE}reserved').catch(function(e){{console.log('reserved',e instanceof WebAssembly.LinkError)}});
    "#));
    for expected in ["decode true","cached-error true","reserved true"] {assert!(page.output().contains(expected),"{}",page.output());}
    // A loading failure must happen before any start function can execute.
    assert!(matches!(page.import(&format!("{BASE}root")),ModuleEntry::Threw(_)));
    page.script(&format!("import('{BASE}root').catch(function(e){{console.log('root-error',e instanceof WebAssembly.CompileError,globalThis.started===undefined)}});"));
    assert!(page.output().contains("root-error true true"),"{}",page.output());
    // A successfully loaded sibling must not be poisoned by the root's
    // unrelated parse failure, and its start runs only when imported itself.
    assert_eq!(page.import(&format!("{BASE}good")),ModuleEntry::Evaluated);
    page.script("console.log('sibling-started',globalThis.started===true);");
    assert!(page.output().contains("sibling-started true"),"{}",page.output());
}

#[test]
fn wasm_esm_load_failures_cannot_resolve_success_keys_or_skip_dependencies() {
    let mut page=wasm_esm_page(&[
        ("bad-root", "import source m from './js'; export const leaked=1;"),
        ("second-root", "import './bad-root'; export const leaked=2;"),
        ("js", "export const value=3;"),
        ("syntax", "export const = ;"),
    ], &[("denied", "(module)"), ("denied (load failed)", "(module)")]);
    page.script(&format!(r#"
      Promise.all([import.source('{BASE}denied'),import.source('{BASE}denied (load failed)')]).then(function(){{console.log('loaded')}});
      import('{BASE}bad-root').catch(async function(first){{
        console.log('first-source-error',first instanceof SyntaxError);
        try{{await import('{BASE}second-root')}}catch(second){{console.log('second-source-error',second===first)}}
      }});
      import('{BASE}syntax').catch(async function(e){{
        console.log('js-syntax',e instanceof SyntaxError);
        try{{await import('{BASE}syntax')}}catch(e){{console.log('js-syntax-again',e instanceof SyntaxError)}}
      }});
    "#));
    page.store.data_mut().module_loader=Some(Box::new(|_,_,_,_|ModuleAnswer::Failed(format!("{BASE}denied"))));
    page.script("import.source('denied-by-policy').catch(function(e){console.log('collision-denied',e instanceof TypeError)});");
    for expected in ["loaded","first-source-error true","second-source-error true","js-syntax true","js-syntax-again true","collision-denied true"] {
        assert!(page.output().contains(expected),"missing {expected}: {}",page.output());
    }
}

#[test]
fn wasm_esm_waits_for_async_js_dependencies_and_jstag_stays_an_intrinsic() {
    let mut page=wasm_esm_page(&[("async-js", "await Promise.resolve(); export function f(){return 39}"),
        ("before-js", "import * as ns from './before'; globalThis.beforeEmpty=WebAssembly.namespaceInstance(ns)===undefined; export function mark(){}"),
        ("entry", "import {f} from './main'; export const answer=f();")], &[
        ("before", r#"(module (import "./before-js" "mark" (func)) (func (export "f") (result i32) i32.const 9))"#),
        ("main", r#"(module (import "./async-js" "f" (func $f (result i32))) (func (export "f") (result i32) call $f i32.const 3 i32.add))"#),
    ]);
    page.script(&format!(r#"
      import('{BASE}before').then(function(n){{console.log('early-instance',beforeEmpty,WebAssembly.namespaceInstance(n) instanceof WebAssembly.Instance)}}).catch(function(e){{console.log('unexpected-before',e.name,e.message)}});
      import('{BASE}entry').then(function(n){{console.log('async-dependency',n.answer)}}).catch(function(e){{console.log('unexpected',e.name,e.message)}});
      const tag=WebAssembly.JSTag;
      console.log('jstag',tag===WebAssembly.JSTag,tag instanceof WebAssembly.Tag,
        Object.getOwnPropertyDescriptor(WebAssembly,'JSTag').value===tag,
        Object.getOwnPropertyDescriptor(WebAssembly,'namespaceInstance').enumerable);
    "#));
    for expected in ["async-dependency 42","jstag true true true true","early-instance true true"] {assert!(page.output().contains(expected),"{}",page.output());}
}

#[test]
fn wasm_esm_ordinary_modules_allocate_no_binary_loader_state() {
    let mut page=Page::new("Object.defineProperty(Object.prototype,'p',{get(){throw new Error('inherited metadata')}});",[(format!("{BASE}ordinary"),"export const value=42;".into())].into(),true);
    assert!(crate::web_assembly::esm_statistics(&page.store.data().embedded).is_none());
    assert_eq!(page.import(&format!("{BASE}ordinary")),ModuleEntry::Evaluated);
    assert!(crate::web_assembly::esm_statistics(&page.store.data().embedded).is_none());
    // A failed module request must consume and clear its private literal tag;
    // subsequent normal/regexp literal evals keep their existing protocol.
    page.script("import('missing').catch(function(e){console.log('literal-after-failure',e instanceof TypeError,eval('42'),eval('/x/').test('x'))});");
    assert!(page.output().contains("literal-after-failure true 42 true"),"{}",page.output());
    assert!(crate::web_assembly::esm_statistics(&page.store.data().embedded).is_none());
}
