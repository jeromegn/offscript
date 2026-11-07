use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

fn body<'a>(wat: &'a str, name: &str) -> &'a str {
    // Scalar calls move the implementation behind the legacy ABI adapter.
    let start = wat
        .find(&format!("    (func $fs_scalar_body_{name}-"))
        .or_else(|| wat.find(&format!("    (func ${name}-")))
        .unwrap();
    wat[start..].split("\n    (func ").next().unwrap()
}

#[test]
fn arguments_and_cached_fallback_cells_preserve_scope_semantics() {
    for optimize_bindings in [false, true] {
        let artifact = compile_javascript_with_options(
            include_str!("fixtures/binding-extensions.js"),
            JavascriptOptions {
                optimize_bindings,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm)
                .unwrap_or_else(|e| panic!("bindings={optimize_bindings}: {e:#}")),
            "binding extensions ok\n",
            "bindings={optimize_bindings}"
        );
        let args = body(&artifact.wat, "argumentsLoop");
        let fallback = body(&artifact.wat, "fallbackLoop");
        if optimize_bindings {
            assert!(args.contains("call $fs_arguments_object"));
            assert!(!args.contains("call $get_variable"), "{args}");
            assert!(fallback.contains("local.set $fs_binding_"), "{fallback}");
            // Scope creation may be inline or specialized; observable cell
            // sharing and the cached child accesses below are the invariant.
            let child = body(&artifact.wat, "child");
            let direct_entries = child.contains("local.set $fs_outer_entries_");
            assert!(
                child.contains("call $fs_cached_binding_read")
                    || (direct_entries && child.contains("array.get $EntriesArray")),
                "{child}"
            );
            assert!(
                child.contains("call $fs_cached_binding_write")
                    || (direct_entries && child.contains("array.set $EntriesArray")),
                "{child}"
            );
            assert!(!child.contains("call $get_variable"), "{child}");
        } else {
            assert!(args.contains("call $get_variable"));
            assert!(!fallback.contains("$fs_cached_binding_"));
        }
    }
}

#[test]
fn cached_outer_cells_survive_allocation_churn_and_exception_scopes() {
    let source = r#"
        function make() {
            var value = 0;
            return function (n) {
                var keep = [];
                try {
                    for (var i = 0; i < n; i++) {
                        value++;
                        keep[i % 8] = [value, {value:value}, 'item' + value];
                        if (i % 20 === 0) {try {throw value;} catch (e) {keep[0] = e;}}
                    }
                } finally {if (value < 0) throw new Error('value');}
                return value;
            };
        }
        var f = make(), g = make();
        print(f(2000)); print(g(5)); print(f(2000));
    "#;
    let artifact = compile_javascript_with_options(source, JavascriptOptions::default()).unwrap();
    assert_eq!(
        ferroscript::run_program(
            &artifact.wasm,
            ferroscript::RunOptions {
                initial_heap_bytes: Some(256 * 1024),
                ..Default::default()
            }
        )
        .unwrap(),
        "2000\n5\n4000\n"
    );
}
