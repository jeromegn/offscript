use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn deleting_dynamic_properties_bounds_name_storage_and_preserves_live_keys() {
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            r#"
            function equal(a, b) { if (a !== b) throw new Error(a + ' != ' + b); }
            var table = {}, anchor = 'anchor-' + 7;
            table[anchor] = 17;
            for (var i = 0; i < 1000; i++) {
                var key = 'request-' + i;
                table[key] = i;
                equal(table[key], i);
                equal(delete table[key], true);
                equal(table[key], undefined);
                equal(table[anchor], 17);
            }
            equal(Object.keys(table).join(','), anchor);
            var { ...copy } = table;
            delete table[anchor];
            // Reuse the map after its last dynamic name was removed.
            table['new-' + 3] = 22;
            equal(table[anchor], undefined);
            equal(table['new-' + 3], 22);
            equal(copy[anchor], 17);
            table['first-' + 1] = 1; table['last-' + 2] = 2;
            delete table['first-' + 1]; table['first-' + 1] = 3;
            equal(Object.keys(table).join(','), 'new-3,last-2,first-1');
            Object.defineProperty(table, 'locked-' + 5, {value: 9, configurable: false});
            equal(delete table['locked-' + 5], false);
            equal(table['locked-' + 5], 9);
            print('property churn ok');
            "#,
            JavascriptOptions {
                optimize_lookups,
                ..Default::default()
            },
        )
        .unwrap();
        // Check the storage invariant, not elapsed time: every retained dynamic
        // name must still belong to a live property. This traps on the old
        // implementation even though all observable JS values were correct.
        let start = artifact.wat.find("(func $propertymap_delete").unwrap();
        let mut depth = 0;
        let end = artifact.wat[start..]
            .bytes()
            .position(|byte| {
                if byte == b'(' {
                    depth += 1;
                }
                if byte == b')' {
                    depth -= 1;
                }
                depth == 0
            })
            .unwrap()
            + start
            + 1;
        let body = &artifact.wat[start..end];
        assert!(body.contains("return"));
        let check = r#"
            local.get $map ref.cast (ref $PropertyMap) struct.get $PropertyMap $interner ref.is_null i32.eqz
            if
                local.get $map ref.cast (ref $PropertyMap) struct.get $PropertyMap $interner ref.cast (ref $Interner)
                struct.get $Interner $length
                local.get $map ref.cast (ref $PropertyMap) struct.get $PropertyMap $size i32.gt_u
                if unreachable end
            end
            return
        "#;
        let wat = format!(
            "{}{}{}",
            &artifact.wat[..start],
            body.replace("return", check),
            &artifact.wat[end..]
        );
        assert_eq!(
            execute_javascript(&wat::parse_str(wat).unwrap()).unwrap(),
            "property churn ok\n"
        );
    }
}
