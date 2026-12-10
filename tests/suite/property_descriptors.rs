use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn descriptor_lookup_preserves_growth_replacement_and_copies() {
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            include_str!("../fixtures/property-descriptors.js"),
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
            include_str!("../fixtures/descriptor-mutation.js"),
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
fn define_properties_validates_all_descriptors_before_mutating_target() {
    let artifact = compile_javascript_with_options(
        r#"
        var target = { kept: 1 };
        var descriptors = { first: { value: 2, configurable: true } };
        Object.defineProperty(descriptors, 'later', {
          enumerable: true,
          get: function () { return { get: 1, set: function () {} }; }
        });
        var threw = false;
        try { Object.defineProperties(target, descriptors); }
        catch (e) { threw = e instanceof TypeError; }
        if (!threw || Object.prototype.hasOwnProperty.call(target, 'first') || target.kept !== 1)
          throw new Error('target was changed before descriptor validation finished');

        var firstKey = ['initial', 'key'].join('-');
        var laterKey = ['later', 'key'].join('-');
        var changingSource = {};
        changingSource[firstKey] = { value: 11 };
        Object.defineProperty(changingSource, laterKey, {
          enumerable: true,
          get: function () {
            delete changingSource[firstKey];
            for (var i = 0; i < 40; i++) changingSource['growth-' + i] = { value: i };
            return { value: 22 };
          }
        });
        var changedTarget = {};
        Object.defineProperties(changedTarget, changingSource);
        if (changedTarget[firstKey] !== 11 || changedTarget[laterKey] !== 22 ||
            Object.prototype.hasOwnProperty.call(changedTarget, 'growth-0'))
          throw new Error('source mutation changed staged property keys');

        var emptyDescriptors = {};
        Object.defineProperties(emptyDescriptors, { missing: {}, explicit: { value: undefined }, nullable: { value: null } });
        if (!Object.prototype.hasOwnProperty.call(emptyDescriptors, 'missing') ||
            !Object.prototype.hasOwnProperty.call(emptyDescriptors, 'explicit') ||
            !Object.prototype.hasOwnProperty.call(emptyDescriptors, 'nullable') ||
            emptyDescriptors.explicit !== undefined || emptyDescriptors.nullable !== null ||
            Object.getOwnPropertyDescriptor(emptyDescriptors, 'missing').writable !== false)
          throw new Error('staged descriptor presence lost undefined/null distinctions');

        // An earlier normalized descriptor must not inherit prototype fields
        // added while a later descriptor getter is being evaluated.
        var savedWritable = Object.getOwnPropertyDescriptor(Object.prototype, 'writable');
        try {
          delete Object.prototype.writable;
          var source = { first: { value: 1 } };
          Object.defineProperty(source, 'later', {
            enumerable: true,
            get: function () {
              Object.defineProperty(Object.prototype, 'writable', { value: true, configurable: true });
              return { value: 2 };
            }
          });
          var staged = {};
          Object.defineProperties(staged, source);
          if (Object.getOwnPropertyDescriptor(staged, 'first').writable !== false ||
              Object.getOwnPropertyDescriptor(staged, 'later').writable !== true)
            throw new Error('staged descriptors observed later prototype changes');
        } finally {
          if (savedWritable) Object.defineProperty(Object.prototype, 'writable', savedWritable);
          else delete Object.prototype.writable;
        }
        print('defineProperties validation ok');
        "#,
        JavascriptOptions::default(),
    )
    .unwrap();
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "defineProperties validation ok\n");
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
