use crate::embedding::Host as _;
use crate::units::{testing, Variant};

fn run_parts(parts: &[String], independent: bool, options: crate::JavascriptOptions, prelink: bool) -> String {
    run_parts_lazy(parts, independent, options, prelink, None)
}

fn run_parts_lazy(parts: &[String], independent: bool, options: crate::JavascriptOptions, prelink: bool, lazy: Option<&crate::lazy::LazyOptions>) -> String {
    run_parts_initial(parts, independent, options, prelink, lazy, None)
}

fn run_parts_initial(parts: &[String], independent: bool, options: crate::JavascriptOptions, prelink: bool, lazy: Option<&crate::lazy::LazyOptions>, initial: Option<&str>) -> String {
    // The compiling Artifact owns lazy descriptors until instantiation takes
    // its own reference. Other parallel tests can evict the bounded registry.
    let initial_artifact = initial.map(|source| {
        crate::units::on_compiler_thread(|| crate::units::runtime(Variant::Script, options)?.compile_lazy_program(&[source, "__fsDrain();"], lazy.unwrap())).unwrap()
    });
    let empty = initial_artifact.is_none().then(|| testing::units(Variant::Script, options, &[""]).remove(0));
    let initial = initial_artifact.as_ref().map(|artifact| artifact.wasm.as_slice())
        .or_else(|| empty.as_deref()).unwrap();
    let (mut store, runtime, result) = testing::start(options, initial, true);
    drop(initial_artifact);
    drop(empty);
    assert_eq!(result.unwrap(), 0);
    crate::shared_memory::enable(&mut store, &runtime).unwrap();
    store.data_mut().ferroscript_mut().enable_lazy_profiling(true);
    let mut entries = Vec::new();
    let call = |store: &mut wasmtime::Store<crate::host::Host>, index, entry: wasmtime::Func| {
        if let Err(error) = entry.call(&mut *store, &[], &mut [wasmtime::Val::AnyRef(None)]) {
            if let Some(exception) = store.take_pending_exception()
                && let Ok(wasmtime::Val::AnyRef(value)) = exception.field(&mut *store, 0)
            {
                let args = runtime.get_typed_func::<Option<wasmtime::Rooted<wasmtime::AnyRef>>, wasmtime::Rooted<wasmtime::ArrayRef>>(
                    &mut *store, "func/create_arguments_1").unwrap().call(&mut *store, value).unwrap();
                runtime.get_typed_func::<(i32, wasmtime::Rooted<wasmtime::ArrayRef>), ()>(
                    &mut *store, "func/fs_write_values").unwrap().call(&mut *store, (1, args)).unwrap();
            }
            panic!("part {index}: {error:#}\n{}", String::from_utf8_lossy(&store.data().stdout));
        }
    };
    for (index, source) in parts.iter().enumerate() {
        eprintln!("part {index}: {} bytes", source.len());
        let lazy_unit = lazy.map(|options| {
            let snapshot = if independent { super::snapshot_independent_lazy_script_unit(&mut store, source, index, options) }
                else { super::snapshot_lazy_script_unit(&mut store, source, index, options) }?;
            super::compile_lazy_script_snapshot(&snapshot)
        }).transpose().unwrap();
        let lazy_unit = lazy_unit.map(|unit| super::LazyScriptUnit::restore(unit.unit.wasm.clone(), &unit.link_metadata().unwrap(), source).unwrap());
        if source.contains("function linkedTierProbe") && lazy.is_some_and(|options| options.tier_threshold.is_some_and(|t| t != 0)) {
            let unit = lazy_unit.as_ref().unwrap();
            assert!((0..unit.program.functions()).any(|id| {
                let candidate = &unit.program.function(id).unwrap().candidate;
                source[candidate.start as usize..candidate.end as usize].contains("return 40 + v;")
            }), "the first-call probe must be selected for bytecode");
        }
        let eager = if lazy_unit.is_none() { Some(if independent {
            super::compile_script_snapshot(&super::snapshot_independent_script_unit(&mut store, source).unwrap())
        } else { super::compile_script_unit(&mut store, source) }.unwrap()) } else { None };
        let unit = eager.as_ref().or_else(|| lazy_unit.as_ref().map(|unit| &unit.unit)).unwrap();
        let module = wasmtime::Module::new(testing::engine(), &unit.wasm).unwrap();
        let entry = if let Some(unit) = &lazy_unit { super::link_lazy_script_unit(&mut store, unit, &module) }
            else { super::link_script_unit(&mut store, unit, &module) }.unwrap();
        if prelink { entries.push((index, entry)); } else { call(&mut store, index, entry); }
    }
    for (index, entry) in entries { call(&mut store, index, entry); }
    if let Some(threshold) = lazy.and_then(|lazy| lazy.tier_threshold) {
        // Cached native installations count as tier-up too; detailed profiles
        // only describe newly compiled batches, so their length misses cache hits.
        let totals = store.data_mut().ferroscript_mut().take_lazy_totals();
        let compilations = totals.compilations;
        eprintln!("independent tier0: {} heat promotions, {} first-use native contexts, {} first-call native bodies", totals.heat_promotions, totals.first_use_compilations - totals.first_use_body_compilations, totals.first_use_body_compilations);
        let interpreted = runtime.get_global(&mut store, "global/fs_tier0_entries").unwrap().get(&mut store).i32().unwrap();
        if parts.iter().any(|part| part.contains("linked units passed")) { assert!(interpreted > 0, "linked scripts must execute bytecode"); }
        if parts.iter().any(|part| part.contains("tier0 using cleanup ok") || part.contains("using in for head ok")) {
            assert_eq!(totals.first_use_compilations - totals.first_use_body_compilations, 0,
                "resource owners must not defer a native script preparation context");
        }
        if threshold != 2 {
            assert_eq!(compilations, 0, "no native compilation below the tier threshold");
            assert_eq!(store.data().ferroscript().dynamic.as_ref().unwrap().lazy_translation_attempts, 0,
                "no below-threshold native translation attempts");
            assert_eq!(totals.first_use_compilations, 0, "no first-use native preparation or bodies");
            assert_eq!(totals.first_use_body_compilations, 0, "all cold bodies interpret");
            assert_eq!(totals.heat_promotions, 0, "no heat promotions below the threshold");
            let profiles = store.data_mut().ferroscript_mut().take_lazy_profiles();
            let directory = runtime.get_global(&mut store, "global/fs_tier0_directory").unwrap().get(&mut store).i32().unwrap() as usize;
            let memory = runtime.get_memory(&mut store, "memory").unwrap();
            let bytes = memory.data(&store);
            for profile in profiles {
                let at = directory + (profile.namespace + profile.function) as usize * 4;
                assert_eq!(u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()), 0,
                    "bytecode-backed first call must not compile below the threshold");
            }
        } else if parts.iter().any(|part| part.contains("linked units passed")) { assert!(compilations > 0, "linked functions must tier up"); }
        assert_eq!(runtime.get_global(&mut store, "global/fs_tier0_top").unwrap().get(&mut store).i32(), Some(0));
    }
    String::from_utf8(store.data().stdout.clone()).unwrap()
}

#[test]
fn tier0_packed_script_data() {
    let source = include_str!("../../tests/js/tier0-packed-script-data.js");
    let mut parts: Vec<String> = source.split("// LINKED SCRIPT\n").map(String::from).collect();
    // Force fresh-page fallback between packed small links. Keep the semantic
    // assertions in the ordinary JS regression as well as this linked path.
    parts.insert(4, format!("var packedLargeLiteral = '{}';", "x".repeat(80_000)));
    parts.push("if (packedLargeLiteral.length !== 80000) throw new Error('large link fallback');".into());
    for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
        for threshold in [u32::MAX, 2] {
            let lazy = crate::lazy::LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
            for prelink in [false, true] {
                assert_eq!(run_parts_lazy(&parts, true, options, prelink, Some(&lazy)), include_str!("../../tests/js/tier0-packed-script-data.stdout"));
            }
        }
    }
}

#[test]
fn independent_parameter_body_var_names() {
    let parts = vec!["var priorName = 7;".into(),
        include_str!("../../tests/js/independent-parameter-body-vars.js").into()];
    for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
        for independent in [false, true] {
            for prelink in [false, true] {
                assert_eq!(run_parts(&parts, independent, options, prelink), "independent body vars passed\n");
            }
        }
    }
}

#[test]
fn independent_address_operands_after_prior_script() {
    let parts = vec!["var priorAddressName = { priorProperty: 7 };".into(),
        include_str!("../../tests/js/independent-address-operands.js").into()];
    for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
        for independent in [false, true] {
            for prelink in [false, true] {
                assert_eq!(run_parts(&parts, independent, options, prelink), "independent addresses passed\n");
            }
        }
    }
}

#[test]
fn independent_skipped_environment_names() {
    let parts = vec!["var priorEnvironmentName = 7;".into(),
        include_str!("../../tests/js/independent-skipped-environment-names.js").into()];
    for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
        for independent in [false, true] {
            for prelink in [false, true] {
                assert_eq!(run_parts(&parts, independent, options, prelink), "independent skipped environments passed\n");
            }
        }
    }
}

/// Local corpus files are deliberately not bundled in the test binary. The
/// manifest lists complete classic scripts, including a benchmark driver.
#[test]
#[ignore = "manual independent-script corpus probe; FERROSCRIPT_INDEPENDENT_PARTS is a JSON path list"]
fn independent_script_corpus() {
    let paths: Vec<String> = serde_json::from_str(&std::fs::read_to_string(
        std::env::var("FERROSCRIPT_INDEPENDENT_PARTS").unwrap()).unwrap()).unwrap();
    let parts: Vec<_> = paths.iter().map(|path| std::fs::read_to_string(path).unwrap()).collect();
    let independent = std::env::var("FERROSCRIPT_INDEPENDENT_MODE").as_deref() != Ok("stateful");
    let prelink = std::env::var("FERROSCRIPT_INDEPENDENT_PRELINK").as_deref() == Ok("1");
    let lazy = (std::env::var("FERROSCRIPT_INDEPENDENT_MODE").as_deref() == Ok("lazy")).then(crate::lazy::LazyOptions::default);
    let output = run_parts_lazy(&parts, independent, crate::JavascriptOptions::default(), prelink, lazy.as_ref());
    print!("{output}");
}

#[test]
fn lazy_linked_namespaces_and_restored_descriptors() {
    use super::*;
    for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
        for independent in [false, true] {
            let lazy = crate::lazy::LazyOptions { batch_bytes: 1, ..Default::default() };
            let initial = crate::units::on_compiler_thread(|| crate::units::runtime(Variant::Script, options)?
                .compile_lazy_program(&["var lazyInitialCalls = 0; function lazyInitial(n) { return n + ++lazyInitialCalls; }", "__fsDrain();"], &lazy)).unwrap();
            let (mut store, runtime, result) = testing::start(options, &initial.wasm, true);
            assert_eq!(result.unwrap(), 0);
            store.data_mut().ferroscript_mut().enable_lazy_promotion(true);
            for index in 2..5 {
                let source = include_str!("../../tests/js/lazy-linked-scripts.js");
                let snapshot = if independent { snapshot_independent_lazy_script_unit(&mut store, source, index, &lazy) }
                    else { snapshot_lazy_script_unit(&mut store, source, index, &lazy) }.unwrap();
                let snapshot = LazyScriptSnapshot::decode(&snapshot.encode().unwrap()).unwrap();
                let unit = compile_lazy_script_snapshot(&snapshot).unwrap();
                assert!(unit.program.functions() >= 3);
                let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
                let restored = LazyScriptUnit::restore(unit.unit.wasm.clone(), &unit.link_metadata().unwrap(), source).unwrap();
                assert!(LazyScriptUnit::restore(Vec::new(), &unit.link_metadata().unwrap(), "changed").is_err());
                drop(unit);
                let entry = link_lazy_script_unit(&mut store, &restored, &module).unwrap();
                drop(restored);
                store.gc(None).unwrap();
                entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
            }
            // Append enough IDs to cross directory pages; all prior closures,
            // including the initial program, must continue to use their bodies.
            let source = format!("{}\nif (lazyInitial(3) !== 4 || linkedLazyKeep[0](1) !== 43) throw new Error('namespace'); print(manyLazy70());",
                (0..80).map(|i| format!("function manyLazy{i}() {{ return {i}; }}")).collect::<Vec<_>>().join("\n"));
            let unit = compile_lazy_script_unit(&mut store, &source, 5, &lazy).unwrap();
            let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
            link_lazy_script_unit(&mut store, &unit, &module).unwrap().call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
            let learned = store.data_mut().ferroscript_mut().take_lazy_eager_profile();
            assert!(!learned.is_empty());
            assert!(store.data_mut().ferroscript_mut().take_lazy_eager_profile().is_empty());
            let profiled = crate::lazy::LazyOptions { batch_profile: Some(std::sync::Arc::new(learned.clone())),
                batch_policy: crate::lazy::BatchPolicy::Profiled { hot_bytes: 32768 }, ..lazy.clone() };
            let grouped = compile_lazy_script_snapshot(&snapshot_independent_lazy_script_unit(&mut store,
                include_str!("../../tests/js/lazy-linked-scripts.js"), 3, &profiled).unwrap()).unwrap();
            assert_eq!(grouped.program.batches(), 1);
            assert!(grouped.program.functions() >= 3);
            let grouped_native = crate::units::quick_module(testing::engine(), &grouped.unit.wasm).unwrap();
            link_lazy_script_unit(&mut store, &grouped, &grouped_native).unwrap().call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
            let promoted = crate::lazy::LazyOptions { eager_profile: Some(std::sync::Arc::new(learned)), ..lazy.clone() };
            let next = compile_lazy_script_snapshot(&snapshot_independent_lazy_script_unit(&mut store,
                include_str!("../../tests/js/lazy-linked-scripts.js"), 3, &promoted).unwrap()).unwrap();
            assert_eq!(next.program.functions(), 0);
            assert_eq!(String::from_utf8(store.data().stdout.clone()).unwrap(), "linked lazy passed\n".repeat(3) + "70\nlinked lazy passed\n");
            let _ = runtime;
        }
    }
}

#[test]
fn lazy_linked_layout_and_independent_relocation() {
    for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
        for independent in [false, true] {
            for prelink in [false, true] {
                let parts = vec!["var priorRelocatedName = { newRelocatedKey: 7 };".into(),
                    include_str!("../../tests/js/independent-parameter-body-vars.js").into(),
                    include_str!("../../tests/js/independent-address-operands.js").into(),
                    include_str!("../../tests/js/independent-skipped-environment-names.js").into()];
                let lazy = crate::lazy::LazyOptions { batch_bytes: 1, ..Default::default() };
                let expected = run_parts(&parts, independent, options, prelink);
                assert_eq!(run_parts_lazy(&parts, independent, options, prelink, Some(&lazy)), expected);
            }
        }
    }
    let source = include_str!("../../tests/js/lazy-linked-scripts.js");
    let snapshot = super::LazyScriptSnapshot::independent(Variant::Script, Default::default(), source.into(), 8, Default::default());
    let (first, record) = super::compile_lazy_script_snapshot_layout(&snapshot, None).unwrap();
    assert!(!record.encode().unwrap().is_empty());
    let (next, _) = super::compile_lazy_script_snapshot_layout(&snapshot, Some(record.clone())).unwrap();
    let changed_source = format!("var aaaNewLayoutName = 'inserted before old names';\n{source}");
    let changed_snapshot = super::LazyScriptSnapshot::independent(Variant::Script, Default::default(), changed_source, 8, Default::default());
    let (changed, _) = super::compile_lazy_script_snapshot_layout(&changed_snapshot, Some(record)).unwrap();
    assert!(changed.unit.names.windows(2).all(|pair| pair[0].0 < pair[1].0),
        "layout predecessors must preserve the canonical-name table's address order");
    assert_eq!(first.program.functions(), next.program.functions());
    for unit in [first, next, changed] {
        let initial = testing::units(Variant::Script, Default::default(), &["var priorLayoutValue = 7;"]).remove(0);
        let (mut store, _, result) = testing::start(Default::default(), &initial, true);
        assert_eq!(result.unwrap(), 0);
        let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
        super::link_lazy_script_unit(&mut store, &unit, &module).unwrap().call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
        assert_eq!(String::from_utf8_lossy(&store.data().stdout), "linked lazy passed\n");
    }
}

#[test]
fn lazy_linked_native_reuse_and_stale_state() {
    use super::*;
    let source = include_str!("../../tests/js/lazy-linked-scripts.js");
    let snapshot = LazyScriptSnapshot::independent(Variant::Script, Default::default(), source.into(), 7, Default::default());
    let unit = compile_lazy_script_snapshot(&snapshot).unwrap();
    let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
    for prefix in ["var capturedLinkedName = 1;", "var unrelatedLinkedName = 'larger prefix'; var capturedLinkedName = 2; var largeLinkedBuffer = new ArrayBuffer(1048576);"] {
        let initial = testing::units(Variant::Script, Default::default(), &[prefix]).remove(0);
        let (mut store, _, result) = testing::start(Default::default(), &initial, true);
        assert_eq!(result.unwrap(), 0);
        let live_snapshot = snapshot_independent_lazy_script_unit(&mut store, source, 7, &Default::default()).unwrap();
        assert_eq!(live_snapshot.cache_key_material().unwrap(), snapshot.cache_key_material().unwrap(),
            "independent lazy cache identity excludes live names and placement");
        let stale = compile_lazy_script_unit(&mut store, "function staleLinked() { return 1; }", 8, &Default::default()).unwrap();
        let stale_native = crate::units::quick_module(testing::engine(), &stale.unit.wasm).unwrap();
        link_lazy_script_unit(&mut store, &unit, &module).unwrap().call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
        assert!(link_lazy_script_unit(&mut store, &stale, &stale_native).unwrap_err().to_string().contains("link state"));
        assert_eq!(String::from_utf8_lossy(&store.data().stdout), "linked lazy passed\n");
    }
}

#[test]
fn tier0_linked_units() {
    let source = include_str!("../../tests/js/tier0-linked-units.js");
    let parts: Vec<String> = source.split("// LINKED SCRIPT\n").map(String::from).collect();
    for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
        for threshold in [u32::MAX, 2, 1000] {
            let lazy = crate::lazy::LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
            for independent in [false, true] {
                for prelink in [false, true] {
                    for initial in [false, true] {
                        assert_eq!(run_parts_initial(if initial { &parts[1..] } else { &parts }, independent, options, prelink, Some(&lazy), initial.then_some(parts[0].as_str())), include_str!("../../tests/js/tier0-linked-units.stdout"));
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "full independently linked corpus; set FERROSCRIPT_TIER_THRESHOLD"]
fn tier0_independent_js_corpus() {
    let threshold = crate::tier0::threshold().unwrap().unwrap();
    let mut paths: Vec<_> = std::fs::read_dir("tests/js").unwrap().map(|entry| entry.unwrap().path()).filter(|path| path.extension().is_some_and(|extension| extension == "js")).collect();
    paths.sort();
    if let Ok(filter) = std::env::var("FERROSCRIPT_TIER0_CORPUS_FILTER") { paths.retain(|path| filter.split(',').any(|part| path.to_string_lossy().contains(part))); }
    let mut failures = Vec::new();
    let mut inherited = 0;
    let mut cases = 0;
    for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
        for path in &paths {
            eprintln!("independent corpus threshold={threshold} optimized={} {}", options.optimize_bindings, path.display());
            let source = std::fs::read_to_string(path).unwrap() + "\n__fsDrain();";
            let lazy = crate::lazy::LazyOptions { tier_threshold: (!std::env::var_os("FERROSCRIPT_TIER0_CORPUS_BASELINE").is_some()).then_some(threshold), batch_bytes: 1, ..Default::default() };
            let result = std::panic::catch_unwind(|| run_parts_lazy(std::slice::from_ref(&source), true, options, false, Some(&lazy)));
            match result {
                Ok(output) => if let Ok(expected) = std::fs::read_to_string(path.with_extension("stdout")) { if output != expected { failures.push(format!("{} stdout {output:?}", path.display())); } },
                Err(error) => {
                    // These two classic-linker with failures predate tiering.
                    // Recheck the exact error under ordinary lazy compilation;
                    // a newly passing off case must never be hidden by this probe.
                    let expected = match path.file_name().and_then(|name| name.to_str()) {
                        Some("with-statement-proxy.js") => Some("Error: typeof an absent name:  !== has:absent"),
                        Some("with-statement.js") => Some("Error: the initializer's reference names the object: undefined !== true"),
                        _ => None,
                    };
                    let matches = |error: &Box<dyn std::any::Any + Send>, text: &str| error.downcast_ref::<String>().is_some_and(|message| message.lines().any(|line| line == text));
                    let baseline = if lazy.tier_threshold.is_some() && expected.is_some_and(|text| matches(&error, text)) {
                        Some(std::panic::catch_unwind(|| run_parts_lazy(std::slice::from_ref(&source), true, options, false, Some(&crate::lazy::LazyOptions::default()))))
                    } else { None };
                    if baseline.as_ref().is_some_and(|result| result.as_ref().err().is_some_and(|error| matches(error, expected.unwrap()))) {
                        inherited += 1;
                        eprintln!("unchanged independent off/tiered with failure: {}", path.display());
                    } else { failures.push(format!("{} execution", path.display())); }
                },
            }
            cases += 1;
        }
    }
    eprintln!("independent corpus: {cases} cases; {inherited} unchanged off failures; {} regressions", failures.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn tier0_native_reuse_across_realms() {
    use super::*;
    eprintln!("tier0 unit layouts: WatModule={} LazyScriptUnit={} DynamicState={} Program={}",
        std::mem::size_of::<tarnik_ast::WatModule>(), std::mem::size_of::<LazyScriptUnit>(),
        std::mem::size_of::<crate::dynamic::State>(), std::mem::size_of::<crate::lazy::Program>());
    for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
        for threshold in [u32::MAX, 2] {
            let lazy = crate::lazy::LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
            let parts: Vec<_> = include_str!("../../tests/js/tier0-linked-units.js").split("// LINKED SCRIPT\n").collect();
            let units: Vec<_> = parts.iter().enumerate().map(|(index, source)| {
                let snapshot = LazyScriptSnapshot::independent(Variant::Script, options, (*source).into(), index, lazy.clone());
                let unit = compile_lazy_script_snapshot(&snapshot).unwrap();
                let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
                let unit = LazyScriptUnit::restore(unit.unit.wasm.clone(), &unit.link_metadata().unwrap(), source).unwrap();
                (unit, module)
            }).collect();
            let data_before: Vec<_> = units.iter().map(|(unit, _)| unit.unit.data.clone()).collect();
            for prefix in ["var linkedGlobal = -1;", "var unrelatedPrefixName = 'shift canonical names'; var linkedGlobal = -2; var prefixBuffer = new ArrayBuffer(1048576);"] {
                let initial = testing::units(Variant::Script, options, &[prefix]).remove(0);
                let (mut store, runtime, result) = testing::start(options, &initial, true);
                assert_eq!(result.unwrap(), 0);
                for (unit, module) in &units {
                    let entry = link_lazy_script_unit(&mut store, unit, module).unwrap();
                    store.gc(None).unwrap();
                    entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
                }
                assert_eq!(String::from_utf8_lossy(&store.data().stdout), include_str!("../../tests/js/tier0-linked-units.stdout"));
                assert_eq!(runtime.get_global(&mut store, "global/fs_tier0_top").unwrap().get(&mut store).i32(), Some(0));
            }
            for ((unit, _), before) in units.iter().zip(data_before) { assert_eq!(unit.unit.data, before, "linking may not mutate cached data"); }
        }
    }
}

#[test]
fn tier0_browser_linked_page() {
    use super::*;
    for threshold in [u32::MAX, 2, 1000] {
        let policy = crate::lazy::LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
        let (runtime, artifact) = crate::units::on_compiler_thread(|| {
            let runtime = crate::units::runtime(Variant::Browser, Default::default())?;
            Ok::<_, anyhow::Error>((runtime.wasm.clone(), runtime.compile_page_lazy(&[], &policy)?))
        }).unwrap();
        let runtime = wasmtime::Module::new(testing::engine(), &runtime).unwrap();
        let module = crate::units::quick_module(testing::engine(), &artifact.wasm).unwrap();
        let mut linker = crate::host::linker(testing::engine()).unwrap();
        // The JSON browser bridges are unused by these JS-only fixtures.
        linker.define_unknown_imports_as_traps(&runtime).unwrap();
        let mut store = wasmtime::Store::new(testing::engine(), crate::host::Host::default());
        let (runtime, page) = crate::units::instantiate(&mut store, &linker, &runtime, &module).unwrap();
        enable_dynamic(&mut store, runtime, Variant::Browser, Default::default()).unwrap();
        store.data_mut().ferroscript_mut().enable_lazy_profiling(true);
        page.get_typed_func::<(), ()>(&mut store, crate::units::PAGE_START).unwrap().call(&mut store, ()).unwrap();
        let background = threshold == 2;
        if background { enable_background_tier_up(&mut store, 64).unwrap(); }
        let mut requests = 0;
        let run = page.get_typed_func::<Option<wasmtime::Func>, i32>(&mut store, crate::units::PAGE_LINKED).unwrap();
        for (index, source) in include_str!("../../tests/js/tier0-linked-units.js").replace("print(", "void (").split("// LINKED SCRIPT\n").enumerate() {
            let snapshot = LazyScriptSnapshot::independent(Variant::Browser, Default::default(), source.into(), index, policy.clone());
            let unit = compile_lazy_script_snapshot(&snapshot).unwrap();
            let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
            let restored = LazyScriptUnit::restore(unit.unit.wasm.clone(), &unit.link_metadata().unwrap(), source).unwrap();
            let entry = link_lazy_script_unit(&mut store, &restored, &module).unwrap();
            assert_eq!(run.call(&mut store, Some(entry)).unwrap(), 0, "{}", String::from_utf8_lossy(&store.data().stdout));
            if background {
                let queued = take_tier_up_requests(&mut store).unwrap();
                requests += queued.len();
                for request in queued.into_iter().rev() {
                    let compiled = request.compile(testing::engine(), |engine, wasm, full| {
                        assert!(full);
                        wasmtime::Module::new(engine, wasm).map_err(|error| anyhow::anyhow!("{error:#}"))
                    }).unwrap();
                    assert!(install_tier_up(&mut store, compiled).unwrap());
                }
            }
        }
        if background {
            assert!(requests > 0, "linked namespaces must queue tier-ups");
            let source = "function linkedPost(v) { return linkedCaller(v); } if (linkedPost(3) !== 40 || linkedLongValue() !== linkedLongKey || linkedTemplate() !== linkedTemplateFirst || linkedClassFactory(5).method() !== 10) throw Error('installed linked bodies');";
            let unit = compile_lazy_script_unit(&mut store, source, 3, &policy).unwrap();
            let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
            let entry = link_lazy_script_unit(&mut store, &unit, &module).unwrap();
            assert_eq!(run.call(&mut store, Some(entry)).unwrap(), 0, "{}", String::from_utf8_lossy(&store.data().stdout));
            assert!(take_tier_up_requests(&mut store).unwrap().is_empty(), "installation survives later script linking");
        }
        let compiles = store.data_mut().ferroscript_mut().take_lazy_profiles().len();
        assert_eq!(compiles, 0, "Browser linked tier-ups use the worker path");
        assert!(runtime.get_global(&mut store, "global/fs_tier0_entries").unwrap().get(&mut store).i32().unwrap() > 0);
    }
}


#[test]
fn script_metadata_bulk_decode_capacity_and_legacy_wire() {
    let unit = super::ScriptUnit { cache_ownership:None, wasm: Vec::new(), data: vec![0x83; 9_555_284], names: Vec::new(),
        data_start: 65536, table_length: 123, names_digest: [0;32], dependencies: Vec::new(), position_independent: true };
    let metadata = unit.link_metadata().unwrap();
    let (legacy, _, _, _, _, _, _): (Vec<u8>, Vec<(u32, Vec<u8>)>, u32, u32, [u8;32], Vec<(u32, Vec<u8>)>, bool) = postcard::from_bytes(&metadata).unwrap();
    let restored = super::ScriptUnit::restore(Vec::new(), &metadata).unwrap();
    assert_eq!(legacy, unit.data, "legacy readers accept bulk metadata");
    assert_eq!(restored.data, unit.data);
    assert_eq!(restored.data.capacity(), restored.data.len());
    eprintln!("script metadata capacity: bytes={} legacy={} bulk={}", unit.data.len(), legacy.capacity(), restored.data.capacity());
}

#[test]
fn tier0_small_preparation_reuses_compiler_context() {
    use super::*;
    crate::target::on_compiler_thread("small-preparation", |_| {
        let options = crate::JavascriptOptions::default();
        let _runtime = crate::units::runtime(Variant::Script, options)?;
        let source = include_str!("../../tests/js/tier0-small-script-preparation.js");
        let snapshot = LazyScriptSnapshot::independent(Variant::Script, options, source.into(), 0,
            crate::lazy::LazyOptions { tier_threshold: Some(u32::MAX), batch_bytes: 1, ..Default::default() });
        let (unit, phases) = crate::timings::capture(|| compile_lazy_script_snapshot(&snapshot));
        let unit = unit?;
        assert!(phases.iter().any(|phase| matches!(phase.name, "fork runtime view" | "direct data view")), "preparation stayed on the caller's compiler stack");
        assert!(!phases.iter().any(|phase| matches!(phase.name, "generate" | "install")), "the warmed runtime was reused");
        let isolated = crate::units::on_compiler_thread(|| compile_lazy_script_snapshot(&snapshot))?;
        assert_eq!(unit.unit.wasm, isolated.unit.wasm);
        assert_eq!(unit.unit.data, isolated.unit.data);
        assert_eq!(unit.unit.names, isolated.unit.names);
        let (in_layout, _) = crate::layout::session(None, || compile_lazy_script_snapshot(&snapshot))?;
        assert_eq!(unit.unit.wasm, in_layout.unit.wasm, "the snapshot does not inherit the caller's layout session");
        assert_eq!(unit.unit.data, in_layout.unit.data);
        Ok(())
    }).unwrap();
}

#[test]
fn tier0_data_entry_reuses_code_and_keeps_completion_private() {
    use super::*;
    eprintln!("data entry layouts: Runtime={} Record={} LinkData={} LazyScriptUnit={} DynamicState={} EmbeddingState={} OnceCellVec={} NativeCacheEntry={}",
        std::mem::size_of::<crate::units::Runtime>(), std::mem::size_of::<crate::units::script_record::Record>(),
        std::mem::size_of::<crate::tier0::linked::Data>(), std::mem::size_of::<LazyScriptUnit>(),
        std::mem::size_of::<crate::dynamic::State>(), std::mem::size_of::<State>(),
        std::mem::size_of::<std::cell::OnceCell<Vec<u8>>>(),
        std::mem::size_of::<(wasmtime::Engine, bool, Vec<u8>, wasmtime::Module)>());
    for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
        for independent in [false, true] {
            let initial = testing::units(Variant::Script, options, &["var recordRuns = 0;"]).remove(0);
            let (mut store, runtime, result) = testing::start(options, &initial, true);
            assert_eq!(result.unwrap(), 0);
            let lazy = crate::lazy::LazyOptions { tier_threshold: Some(u32::MAX), batch_bytes: 1, ..Default::default() };
            let mut shared_image = None;
            for source in ["recordRuns += 1; recordRuns;", "'use strict'; recordRuns += 2; recordRuns;"] {
                let snapshot = if independent { snapshot_independent_lazy_script_unit(&mut store, source, 0, &lazy) }
                    else { snapshot_lazy_script_unit(&mut store, source, 0, &lazy) }.unwrap();
                let unit = compile_lazy_script_snapshot(&snapshot).unwrap();
                assert!(crate::units::script_record::read(&unit.unit.wasm).unwrap().is_some(), "script uses the common entry");
                let first = crate::units::script_module(testing::engine(), &unit.unit.wasm, false).unwrap();
                let second = crate::units::script_module(testing::engine(), &unit.unit.wasm, false).unwrap();
                assert_eq!(first.image_range(), second.image_range(), "immutable native Module reused");
                if let Some(image) = &shared_image { assert_eq!(&first.image_range(), image, "unrelated source shares entry code"); }
                shared_image = Some(first.image_range());
                let unit = LazyScriptUnit::restore(unit.unit.wasm.clone(), &unit.link_metadata().unwrap(), source).unwrap();
                let entry = link_lazy_script_unit(&mut store, &unit, &first).unwrap();
                let strict = runtime.get_global(&mut store, "global/global_strict_mode").unwrap();
                let before = strict.get(&mut store).i32();
                for _ in 0..2 {
                    let mut result = [wasmtime::Val::AnyRef(None)];
                    entry.call(&mut store, &[], &mut result).unwrap();
                    assert!(matches!(result[0], wasmtime::Val::AnyRef(Some(_))), "script completion returned");
                    assert_eq!(strict.get(&mut store).i32(), before, "caller strictness restored");
                    assert_eq!(runtime.get_global(&mut store, "global/fs_tier0_top").unwrap().get(&mut store).i32(), Some(0));
                }
            }
            let source = "function dataRecordThrow() { throw 17; } dataRecordThrow();";
            let snapshot = if independent { snapshot_independent_lazy_script_unit(&mut store, source, 1, &lazy) }
                else { snapshot_lazy_script_unit(&mut store, source, 1, &lazy) }.unwrap();
            let unit = compile_lazy_script_snapshot(&snapshot).unwrap();
            assert!(crate::units::script_record::read(&unit.unit.wasm).unwrap().is_some(),
                "both Function ABIs use the shared data entry");
            let module = crate::units::script_module(testing::engine(), &unit.unit.wasm, false).unwrap();
            let entry = link_lazy_script_unit(&mut store, &unit, &module).unwrap();
            for _ in 0..2 {
                assert!(entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).is_err());
                assert!(store.take_pending_exception().is_some(), "JS exception survives shared entry");
                assert_eq!(runtime.get_global(&mut store, "global/fs_tier0_top").unwrap().get(&mut store).i32(), Some(0), "throw releases the recipe window");
            }
        }
    }
}

#[test]
fn tier0_data_entry_reenters_the_same_instance() {
    use wasmtime::error::Context as _;
    use super::*;
    use std::sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, Ordering}};
    for source in [
        "dataRecordDepth; var dataRecordIgnored = (dataRecordDepth += 1, print('record reenter'));",
        "with ({}) {} dataRecordDepth; var dataRecordIgnored = (dataRecordDepth += 1, print('record reenter'));",
    ] {
    let options = crate::JavascriptOptions::default();
    let linked = testing::linked(Variant::Script, options);
    let initial = testing::units(Variant::Script, options, &["var dataRecordDepth = 0;"]).remove(0);
    let initial = crate::units::quick_module(testing::engine(), &initial).unwrap();
    let types = crate::units::on_compiler_thread(|| {
        let runtime = crate::units::runtime(Variant::Script, options)?;
        Ok(runtime.manifest.types.iter().map(|(_, text)| text.as_str()).collect::<String>())
    }).unwrap();
    let reader = wasmtime::Module::new(testing::engine(), format!("(module {types} (func (export \"number\") (param anyref) (result f64) local.get 0 ref.cast (ref $Number) struct.get $Number $value))")).unwrap();
    let mut store = wasmtime::Store::new(testing::engine(), crate::host::Host::default());
    store.set_epoch_deadline(1);
    crate::configure_gc_heap(&mut store);
    let reader = wasmtime::Instance::new(&mut store, &reader, &[]).unwrap().get_typed_func::<wasmtime::Rooted<wasmtime::AnyRef>, f64>(&mut store, "number").unwrap();
    let slot = Arc::new(Mutex::new(None::<wasmtime::Func>));
    let entered = Arc::new(AtomicBool::new(false));
    let inner = Arc::new(AtomicU64::new(f64::NAN.to_bits()));
    let (callback_slot, callback_entered, callback_inner) = (slot.clone(), entered.clone(), inner.clone());
    let callback_reader = reader.clone();
    let mut linker = crate::host::linker(testing::engine()).unwrap();
    linker.allow_shadowing(true);
    linker.func_wrap("wasi_snapshot_preview1", "fd_write", move |mut caller: wasmtime::Caller<'_, crate::host::Host>, _: i32, iovs: i32, count: i32, written: i32| -> wasmtime::Result<i32> {
        let memory = caller.get_export("memory").and_then(|export| export.into_memory()).context("guest memory")?;
        let size: u32 = (0..count as usize).map(|index| {
            let at = iovs as usize + index * 8 + 4;
            u32::from_le_bytes(memory.data(&caller)[at..at+4].try_into().unwrap())
        }).sum();
        let entry = *callback_slot.lock().unwrap();
        if let Some(entry) = entry && !callback_entered.swap(true, Ordering::SeqCst) {
            let result = entry.typed::<(), Option<wasmtime::Rooted<wasmtime::AnyRef>>>(&caller)?.call(&mut caller, ())?.context("inner completion")?;
            callback_inner.store(callback_reader.call(&mut caller, result)?.to_bits(), Ordering::SeqCst);
        }
        memory.write(&mut caller, written as usize, &size.to_le_bytes())?;
        Ok(0)
    }).unwrap();
    let (runtime, initial) = crate::units::instantiate(&mut store, &linker, &linked.module, &initial).unwrap();
    enable_dynamic(&mut store, runtime, Variant::Script, options).unwrap();
    assert_eq!(initial.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").unwrap().call(&mut store, ()).unwrap(), 0);
    let lazy = crate::lazy::LazyOptions { tier_threshold: Some(u32::MAX), ..Default::default() };
    let snapshot = snapshot_independent_lazy_script_unit(&mut store, source, 0, &lazy).unwrap();
    let unit = compile_lazy_script_snapshot(&snapshot).unwrap();
    assert!(unit.uses_shared_entry().unwrap());
    let module = crate::units::script_module(testing::engine(), &unit.unit.wasm, false).unwrap();
    let entry = link_lazy_script_unit(&mut store, &unit, &module).unwrap();
    *slot.lock().unwrap() = Some(entry);
    let call = entry.typed::<(), Option<wasmtime::Rooted<wasmtime::AnyRef>>>(&store).unwrap();
    let result = call.call(&mut store, ()).unwrap().unwrap();
    assert_eq!(reader.call(&mut store, result).unwrap(), 0.0, "outer completion survives same-instance reentry");
    assert_eq!(f64::from_bits(inner.load(Ordering::SeqCst)), 1.0, "inner completion has its own register window");
    let result = call.call(&mut store, ()).unwrap().unwrap();
    assert_eq!(reader.call(&mut store, result).unwrap(), 2.0, "repeated entry remains usable");
    assert_eq!(runtime.get_global(&mut store, "global/fs_tier0_top").unwrap().get(&mut store).i32(), Some(0));
    }
}

#[test]
fn lazy_script_reflection_follows_both_store_lifetimes() {
    use super::*;
    for tier in [Some(2), None] {
        let source = format!("function reflectedStoreLifetime_{}() {{ return 42; }} print(reflectedStoreLifetime_{}.toString());",
            if tier.is_some() { "tiered" } else { "native" }, if tier.is_some() { "tiered" } else { "native" });
        let identity = jawsm::script_identity(&source);
        let snapshot = LazyScriptSnapshot::independent(Variant::Script, Default::default(), source.clone(), 0,
            crate::lazy::LazyOptions { tier_threshold: tier, ..Default::default() });
        let unit = compile_lazy_script_snapshot(&snapshot).unwrap();
        let module = crate::units::script_module(testing::engine(), &unit.unit.wasm, false).unwrap();
        let empty = testing::units(Variant::Script, Default::default(), &[""]).remove(0);
        let mut realms = Vec::new();
        for _ in 0..2 {
            let (mut store, _, result) = testing::start(Default::default(), &empty, true);
            assert_eq!(result.unwrap(), 0);
            let entry = link_lazy_script_unit(&mut store, &unit, &module).unwrap();
            realms.push((store, entry));
        }
        drop(snapshot);
        drop(unit);
        while let Some((mut store, entry)) = realms.pop() {
            assert!(crate::script_sources::retain(identity).is_some());
            for _ in 0..3 {
                entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
            }
            let expected = source.split(" print(").next().unwrap();
            assert_eq!(String::from_utf8_lossy(&store.data().stdout), format!("{expected}\n").repeat(3));
            drop(store);
        }
        assert!(crate::script_sources::retain(identity).is_none());
    }
}
