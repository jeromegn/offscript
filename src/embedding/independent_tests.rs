use crate::embedding::Host as _;
use crate::units::{testing, Variant};

fn run_parts(parts: &[String], independent: bool, options: crate::JavascriptOptions, prelink: bool) -> String {
    run_parts_lazy(parts, independent, options, prelink, None)
}

fn run_parts_lazy(parts: &[String], independent: bool, options: crate::JavascriptOptions, prelink: bool, lazy: Option<&crate::lazy::LazyOptions>) -> String {
    run_parts_initial(parts, independent, options, prelink, lazy, None)
}

fn run_parts_initial(parts: &[String], independent: bool, options: crate::JavascriptOptions, prelink: bool, lazy: Option<&crate::lazy::LazyOptions>, initial: Option<&str>) -> String {
    let initial = if let Some(source) = initial {
        crate::units::on_compiler_thread(|| crate::units::runtime(Variant::Script, options)?.compile_lazy_program(&[source, "__fsDrain();"], lazy.unwrap())).unwrap().wasm
    } else { testing::units(Variant::Script, options, &[""]).remove(0) };
    let (mut store, runtime, result) = testing::start(options, &initial, true);
    assert_eq!(result.unwrap(), 0);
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
        let compilations = store.data_mut().ferroscript_mut().take_lazy_profiles().len();
        let interpreted = runtime.get_global(&mut store, "global/fs_tier0_entries").unwrap().get(&mut store).i32().unwrap();
        assert!(interpreted > 0, "linked scripts must execute bytecode");
        if threshold != 2 { assert_eq!(compilations, 0, "first calls must not compile below the threshold"); }
        else { assert!(compilations > 0, "linked functions must tier up"); }
        assert_eq!(runtime.get_global(&mut store, "global/fs_tier0_top").unwrap().get(&mut store).i32(), Some(0));
    }
    String::from_utf8(store.data().stdout.clone()).unwrap()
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
