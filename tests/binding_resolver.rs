use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

fn body<'a>(wat: &'a str, name: &str) -> &'a str {
    let start = wat
        .find(&format!("    (func $fs_scalar_body_{name}-"))
        .or_else(|| wat.find(&format!("    (func ${name}-")))
        .unwrap();
    wat[start..].split("\n    (func ").next().unwrap()
}

fn binding_id(wat: &str, name: &str) -> i32 {
    let encoded = name
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .map(|byte| format!("\\{byte:02x}"))
        .collect::<String>();
    wat.lines()
        .find_map(|line| {
            let (offset, data) = line
                .strip_prefix("  (data (i32.const ")?
                .split_once(") \"")?;
            (data.strip_suffix("\")")? == encoded).then(|| offset.parse().unwrap())
        })
        .unwrap_or_else(|| panic!("missing data binding {name:?}"))
}

fn resolved_binding_ids(wat_body: &str) -> Vec<i32> {
    let lines = wat_body.lines().map(str::trim).collect::<Vec<_>>();
    lines
        .windows(2)
        .filter_map(|pair| {
            if pair[1] != "call $fs_resolve_binding" {
                return None;
            }
            pair[0].strip_prefix("i32.const ")?.parse().ok()
        })
        .collect()
}

#[test]
fn binding_references_stay_scope_backed_while_arguments_are_localized() {
    let source = r#"
        function argumentsLoop() {
          var sum = 0;
          for (var i = 0; i < arguments.length; i++) sum += arguments[i];
          return sum;
        }
        function argumentCompound() {
          arguments = 4;
          arguments += 1;
          return arguments;
        }
        print(argumentsLoop(1, 2, 3));
        print(argumentCompound());
    "#;

    for optimize_bindings in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_bindings,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "6\n5\n");

        if !optimize_bindings {
            continue;
        }

        let arguments = binding_id(&artifact.wat, "arguments");
        let loop_body = body(&artifact.wat, "argumentsLoop");
        assert!(loop_body.contains(&format!("$fs_binding_{arguments}")), "{loop_body}");
        assert!(loop_body.contains("call $fs_arguments_object"), "{loop_body}");
        assert!(
            !loop_body.lines().map(str::trim).collect::<Vec<_>>().windows(2).any(|pair| {
                pair[0] == format!("i32.const {arguments}")
                    && pair[1] == "call $get_variable"
            }),
            "arguments still uses the generic lookup: {loop_body}"
        );

        // The loop's sum/index updates use binding references. Keep those IDs
        // in Scope storage while optimizing the unrelated arguments binding.
        let resolved = resolved_binding_ids(loop_body);
        assert!(!resolved.is_empty(), "{loop_body}");
        for id in resolved {
            assert!(!loop_body.contains(&format!("$fs_binding_{id}")), "{loop_body}");
        }

        // Reassigning `arguments` itself through a compound update must also
        // remain on the resolver path rather than using a stale local copy.
        let compound = body(&artifact.wat, "argumentCompound");
        assert!(resolved_binding_ids(compound).contains(&arguments), "{compound}");
        assert!(compound.contains("call $fs_put_binding_reference"), "{compound}");
        assert!(!compound.contains(&format!("$fs_binding_{arguments}")), "{compound}");
    }
}
