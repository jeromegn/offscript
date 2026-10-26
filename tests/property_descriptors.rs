use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn descriptor_lookup_preserves_growth_replacement_and_copies() {
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            include_str!("fixtures/property-descriptors.js"),
            JavascriptOptions {
                optimize_lookups,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "property descriptors ok\n"
        );
    }
}

#[test]
fn descriptor_iteration_skips_deleted_or_newly_non_enumerable_properties() {
    // The pinned QuickJS snapshots enumerability and reads deleted keys;
    // this case follows ObjectDefineProperties and is also checked on Deno.
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            include_str!("fixtures/descriptor-mutation.js"),
            JavascriptOptions {
                optimize_lookups,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "descriptor mutation ok\n"
        );
    }
}

#[test]
fn reused_internal_descriptors_keep_map_keys_and_flags_independent() {
    // Exercise the private insertion API directly: JS descriptor objects are
    // converted to fresh internal descriptors, so they cannot cover reuse of
    // one internal descriptor under different map-local interned IDs.
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            "",
            JavascriptOptions {
                optimize_lookups,
                ..Default::default()
            },
        )
        .unwrap();
        let entry_export = "(export \"wasi:cli/run@0.2.1#run\" (func $outer_init))";
        assert_eq!(artifact.wat.matches(entry_export).count(), 1);
        let mut source = artifact.wat.replace(
            entry_export,
            "(export \"wasi:cli/run@0.2.1#run\" (func $check_descriptor_reuse))",
        );
        let end = source.rfind(')').unwrap();
        source.insert_str(
            end,
            r#"
            (func $check_descriptor_reuse (result i32)
                (local $a (ref null $PropertyMap))
                (local $b (ref null $PropertyMap))
                (local $descriptor (ref null $Property))
                (local.set $a (call $create_propertymap))
                (local.set $b (call $create_propertymap))
                (local.set $descriptor (call $create_property (ref.null any)))
                (drop (call $propertymap_set (ref.as_non_null (local.get $a))
                    (i32.const -1) (ref.as_non_null (local.get $descriptor))))
                (drop (call $propertymap_set (ref.as_non_null (local.get $b))
                    (i32.const -2) (ref.as_non_null (local.get $descriptor))))
                (if (ref.is_null (call $propertymap_get
                    (ref.as_non_null (local.get $a)) (i32.const -1)))
                    (then unreachable))
                (if (i32.eqz (ref.is_null (call $propertymap_get
                    (ref.as_non_null (local.get $a)) (i32.const -2))))
                    (then unreachable))
                (struct.set $Property $flags
                    (ref.as_non_null (call $propertymap_get
                        (ref.as_non_null (local.get $b)) (i32.const -2)))
                    (i32.const 0))
                (if (i32.ne (struct.get $Property $flags
                    (ref.as_non_null (call $propertymap_get
                        (ref.as_non_null (local.get $a)) (i32.const -1))))
                    (i32.const 7)) (then unreachable))
                ;; Re-inserting the same descriptor in its own slot keeps its
                ;; identity, so an accessor update's existing reference works.
                (drop (call $propertymap_set (ref.as_non_null (local.get $a))
                    (i32.const -1) (ref.as_non_null (local.get $descriptor))))
                (if (i32.eqz (ref.eq (local.get $descriptor)
                    (call $propertymap_get (ref.as_non_null (local.get $a))
                        (i32.const -1)))) (then unreachable))
                (call $propertymap_delete (ref.as_non_null (local.get $a))
                    (i32.const -1))
                (if (ref.is_null (call $propertymap_get
                    (ref.as_non_null (local.get $b)) (i32.const -2)))
                    (then unreachable))
                (i32.const 0))
            "#,
        );
        let wasm = wat::parse_str(source).unwrap();
        assert_eq!(execute_javascript(&wasm).unwrap(), "");
    }
}
