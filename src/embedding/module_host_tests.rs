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
        store.data_mut().module_loader = Some(Box::new(move |referrer: &str, specifier: &str, kind: ModuleKind| {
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
        let unit = super::compile_script_unit(&mut self.store, &source).unwrap();
        let module = Module::new(testing::engine(), &unit.wasm).unwrap();
        let entry = super::link_script_unit(&mut self.store, &unit, &module).unwrap();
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

/// A host that answers false from `module_cache` compiles its modules for
/// each load and leaves nothing behind; one that answers true reuses them.
#[test]
fn module_cache_opt_out_keeps_no_unit() {
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let options = crate::JavascriptOptions::default();
    for cache in [false, true] {
        let source = format!("order.push('cache {cache} {nonce}');");
        let sources: HashMap<String, String> = [(format!("{BASE}m.js"), source.clone())].into_iter().collect();
        let digest = crate::units::module_cache::digest(testing::engine(), crate::units::Variant::Script, options, &source).unwrap();
        for _ in 0..2 {
            let mut page = Page::new("var order = [];", sources.clone(), cache);
            assert_eq!(page.import(&format!("{BASE}m.js")), ModuleEntry::Evaluated);
            page.script("console.log(order.join());");
            assert_eq!(page.output(), format!("cache {cache} {nonce}\n"));
        }
        let reused = crate::units::module_cache::reused(testing::engine(), &digest).is_some();
        let stored = crate::units::module_cache::load(testing::engine(), &digest).is_some();
        assert_eq!((reused, stored), (cache && crate::units::module_cache::enabled(), cache && crate::units::module_cache::enabled()), "cache {cache}");
    }
}

/// The page adapter a browser shipped before `load_module` (Bowser
/// 33d392d, page_ferroscript.rs), as closely as a script can play it: it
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
