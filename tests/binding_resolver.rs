use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

fn body<'a>(wat: &'a str, name: &str) -> &'a str {
    let start = wat
        .find(&format!("    (func $fs_scalar_body_{name}-"))
        .or_else(|| wat.find(&format!("    (func ${name}-")))
        .unwrap();
    wat[start..].split("\n    (func ").next().unwrap()
}

#[test]
fn binding_references_to_function_bindings_become_locals() {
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

        let loop_body = body(&artifact.wat, "argumentsLoop");
        assert!(loop_body.contains("call $fs_arguments_object"), "{loop_body}");
        assert!(!loop_body.contains("call $get_variable"), "{loop_body}");

        // The loop's sum and index updates resolve binding references. A
        // reference to a function-level binding is that binding, so the
        // updates read and write the same Wasm locals as ordinary accesses.
        for helper in [
            "$fs_resolve_binding",
            "$fs_get_binding_reference",
            "$fs_put_binding_reference",
        ] {
            assert!(
                !loop_body.contains(&format!("call {helper}")),
                "{loop_body}"
            );
        }

        // Reassigning `arguments` itself through a compound update writes the
        // local that holds the arguments object, not a separate copy.
        let compound = body(&artifact.wat, "argumentCompound");
        assert!(
            compound.contains("local.set $"),
            "{compound}"
        );
        assert!(
            !compound.contains("call $fs_put_binding_reference"),
            "{compound}"
        );
    }
}
