use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn lookup_hints_preserve_mutation_prototypes_and_dynamic_names() {
    for optimize_bindings in [false, true] {
        for optimize_lookups in [false, true] {
            let artifact = compile_javascript_with_options(
                include_str!("../fixtures/lookups.js"),
                JavascriptOptions {
                    optimize_bindings,
                    optimize_lookups,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                execute_javascript(&artifact.wasm).unwrap(),
                "lookups ok\n",
                "bindings={optimize_bindings}, lookups={optimize_lookups}"
            );
        }
    }
}

#[test]
fn large_name_tables_survive_collisions_and_scratch_writes() {
    // Exceeds one page of strings/index data and the old fixed scratch pointer.
    // Also creates many hash-bucket and slot-hint collisions. Compare execution
    // with the complete linear fallback, rather than asserting table layout.
    let mut source = String::from("var object = {};\n");
    for i in 0..1200 {
        source.push_str(&format!("object.long_property_name_{i} = {i};\n"));
    }
    source.push_str("var prefix = 'long_property_name_';\n");
    source.push_str("var names = Object.keys(object); var again = Object.keys(object); names[0] = 'changed'; if (again[0] !== 'long_property_name_0') throw new Error('aliased key arrays');\n");
    for i in 0..1200 {
        source.push_str(&format!(
            "if (object[prefix + {i}] !== {i}) throw new Error('key {i}');\n"
        ));
    }
    source.push_str("if (object[prefix + 1200] !== undefined) throw new Error('missing');\nprint('large names ok');");
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            &source,
            JavascriptOptions {
                optimize_lookups,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "large names ok\n"
        );
    }
}

#[test]
fn mutable_lookup_storage_does_not_alias_zero_filled_string_literals() {
    // Static strings can contain the same bytes as an empty cache. They must
    // remain unchanged while lookups update hints and formatting uses scratch.
    let source = format!(
        r#"
var first = "{}", second = "{}";
var object = {{ a: 1, b: 2, c: 3 }}, reverse = {{ c: 4, b: 5, a: 6 }};
var prefix = 'dynamic-';
for (var i = 0; i < 100; i++) {{
    if (object.c !== 3 || reverse.c !== 4) throw new Error('lookup');
    object[prefix + i] = i;
}}
for (i = 0; i < 100; i++) {{
    if (object[prefix + i] !== i) throw new Error('dynamic lookup');
}}
for (i = 0; i < first.length; i++) {{
    if (first.charCodeAt(i) !== 0) throw new Error('first literal changed');
}}
for (i = 0; i < second.length; i++) {{
    if (second.charCodeAt(i) !== 0) throw new Error('second literal changed');
}}
print('immutable zero strings ok');
"#,
        "\\u0000".repeat(1024),
        "\\u0000".repeat(2048),
    );
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            &source,
            JavascriptOptions {
                optimize_lookups,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "immutable zero strings ok\n"
        );
    }
}
