use crate::units::{testing, Variant};

fn run_parts(parts: &[String], independent: bool, options: crate::JavascriptOptions, prelink: bool) -> String {
    let initial = testing::units(Variant::Script, options, &[""]).remove(0);
    let (mut store, runtime, result) = testing::start(options, &initial, true);
    assert_eq!(result.unwrap(), 0);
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
        let unit = if independent {
            super::compile_script_snapshot(&super::snapshot_independent_script_unit(&mut store, source).unwrap())
        } else {
            super::compile_script_unit(&mut store, source)
        }.unwrap();
        let module = wasmtime::Module::new(testing::engine(), &unit.wasm).unwrap();
        let entry = super::link_script_unit(&mut store, &unit, &module).unwrap();
        if prelink { entries.push((index, entry)); } else { call(&mut store, index, entry); }
    }
    for (index, entry) in entries { call(&mut store, index, entry); }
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
    let output = run_parts(&parts, independent, crate::JavascriptOptions::default(), prelink);
    print!("{output}");
}
