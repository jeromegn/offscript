//! Regression checks for the bounded shared property layouts in JAWSM.

#[test]
fn common_maps_are_48_bytes_and_cold_state_stays_lazy() {
    let artifact = crate::compile_javascript("").unwrap();
    let mut wat = artifact.wat;
    wat.insert_str(wat.rfind(')').unwrap(), r#"
        (global $layout_maps (mut (ref null $AnyrefArray)) (ref.null $AnyrefArray))
        (global $layout_cold (mut (ref null $Interner)) (ref.null $Interner))
        (func (export "reserve")
            ref.null any i32.const 1000 array.new $AnyrefArray global.set $layout_maps)
        (func (export "populate") (local $i i32) (local $map (ref $PropertyMap))
            loop $next
                call $create_propertymap local.set $map
                local.get $map struct.get $PropertyMap $interner ref.is_null i32.eqz if unreachable end
                global.get $layout_maps local.get $i local.get $map array.set $AnyrefArray
                local.get $i i32.const 1 i32.add local.tee $i i32.const 1000 i32.lt_u br_if $next
            end)
        (func (export "cold")
            call $create_interner global.set $layout_cold)
    "#);
    let engine = crate::host::engine(false).unwrap();
    let module = wasmtime::Module::new(&engine, wat::parse_str(wat).unwrap()).unwrap();
    let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
    instance
        .get_typed_func::<(), ()>(&mut store, "reserve")
        .unwrap()
        .call(&mut store, ())
        .unwrap();
    store.gc(None).unwrap();
    let before = store.gc_heap_allocated_bytes();
    instance
        .get_typed_func::<(), ()>(&mut store, "populate")
        .unwrap()
        .call(&mut store, ())
        .unwrap();
    store.gc(None).unwrap();
    let maps = store.gc_heap_allocated_bytes();
    assert_eq!(maps - before, 1000 * 48);
    instance
        .get_typed_func::<(), ()>(&mut store, "cold")
        .unwrap()
        .call(&mut store, ())
        .unwrap();
    store.gc(None).unwrap();
    assert_eq!(store.gc_heap_allocated_bytes() - maps, 56);
}

/// Deletion, descriptor reads, wide layouts and a program with thousands of
/// shapes leave objects compact: an Object (its own property map, 48 bytes)
/// and a values array, not a dictionary of Property
/// records.
#[test]
fn compact_forms_survive_deletion_reflection_and_many_shapes() {
    let live = |source: &str| {
        let unit = crate::units::testing::unit(source);
        let (mut store, _, result) = crate::units::testing::start(Default::default(), &unit, false);
        assert!(result.is_ok_and(|code| code == 0), "{}", String::from_utf8_lossy(&store.data().stdout));
        store.gc(None).unwrap();
        store.gc_heap_allocated_bytes() as f64
    };
    let n = 2000;
    // Over 600 other layouts first: on trunk the 512-shape table was full.
    let mut layouts = String::new();
    for i in 0..300 {
        layouts.push_str(&format!("warm.push({{a{i}: V, b{i}: V}});\n"));
    }
    let per_object = |make: &str| {
        let program = |body: &str| format!(
            "var V = {{}}, warm = [];\n{layouts}var held = []; for (var i = 0; i < {n}; i++) held.push({body});"
        );
        (live(&program(make)) - live(&program("null"))) / n as f64
    };
    let cases = [
        ("{x, y}", "{x: V, y: V}"),
        ("{x, y, z} then delete z", "(function () { var o = {x: V, y: V, z: V}; delete o.z; return o; })()"),
        ("{x, y, z} then delete x", "(function () { var o = {x: V, y: V, z: V}; delete o.x; return o; })()"),
        ("{x, y} after a descriptor read", "(function () { var o = {x: V, y: V}; Object.getOwnPropertyDescriptor(o, 'x'); return o; })()"),
    ];
    for (label, make) in cases {
        let bytes = per_object(make);
        eprintln!("{label}: {bytes:.1} bytes");
        // Compact: 72 or 80 (Object 48, values of 2 or 3 slots 24 or 32); a
        // dictionary would be 144 or more.
        assert!(bytes <= 84.0, "{label}: {bytes} bytes per object");
    }
    let stores: Vec<String> = (0..40).map(|i| format!("o.n{i} = V;")).collect();
    let wide = per_object(&format!("(function () {{ var o = {{}}; {} return o; }})()", stores.join(" ")));
    eprintln!("40 keys: {wide:.1} bytes");
    // Compact: 48 + a values array of 48 (16 + 4 * 48 = 208) = 256; a
    // dictionary would hold 40 Property records of 24 bytes.
    assert!(wide <= 272.0, "40 keys: {wide} bytes per object");
}

/// Live GC heap bytes of a program, measured after a full collection: with
/// `OFFSCRIPT_LAYOUT_SOURCE=program.js`, that program's and the same
/// program's without its last line (`bench/objects/shapes.py --print`
/// writes such a program). Run with
/// `scripts/agent-cargo.sh test --lib -- live_heap_of_a_program --ignored --nocapture`.
#[test]
#[ignore]
fn live_heap_of_a_program() {
    let Ok(path) = std::env::var("OFFSCRIPT_LAYOUT_SOURCE") else { return };
    let source = std::fs::read_to_string(path).unwrap();
    // OFFSCRIPT_LAYOUT_WHOLE=1 compiles a whole module instead of a unit.
    let whole = std::env::var("OFFSCRIPT_LAYOUT_WHOLE").is_ok();
    let live = |source: &str| {
        if whole {
            let artifact = crate::compile_javascript(source).unwrap();
            let engine = crate::host::engine(false).unwrap();
            let module = wasmtime::Module::new(&engine, &artifact.wasm).unwrap();
            let (mut store, _instance) = crate::host::initialize(&engine, &module, false).unwrap();
            store.gc(None).unwrap();
            return store.gc_heap_allocated_bytes();
        }
        let unit = crate::units::testing::unit(source);
        let (mut store, _, result) = crate::units::testing::start(Default::default(), &unit, false);
        assert!(result.is_ok_and(|code| code == 0), "{}", String::from_utf8_lossy(&store.data().stdout));
        store.gc(None).unwrap();
        store.gc_heap_allocated_bytes()
    };
    let bytes = live(&source);
    let base = std::env::var("OFFSCRIPT_LAYOUT_BASE").map(|path| live(&std::fs::read_to_string(path).unwrap()));
    println!("live heap: {bytes} bytes; without the measured part: {:?}", base);
}

fn compile_with_wat_fragment(fragment: &str) -> String {
    let sources = [
        include_str!("javascript.js"),
        crate::ecmascript::SOURCE,
        include_str!("iterables.js"),
        include_str!("collections.js"),
        "",
        "__fsDrain();",
    ];
    let options = crate::JavascriptOptions::default();
    let mut translator = crate::backend::start_scripts_with_hints(
        &sources,
        options.optimize_forwarding && options.optimize_bindings,
        options.optimize_call_arguments && options.optimize_function_tables,
        true,
        4,
        &crate::type_hints::TypeHints::default(),
        options,
    )
    .unwrap();
    crate::javascript::install(&mut translator).unwrap();
    crate::ecmascript::install(&mut translator, false).unwrap();
    crate::backend::finish_with_wat(
        translator,
        options,
        |_| Ok(()),
        |wat| {
            wat.insert_str(wat.rfind(')').unwrap(), fragment);
            Ok(())
        },
    )
    .unwrap()
    .wat
}

#[test]
fn cloned_name_tables_share_immutable_entries_but_keep_private_storage() {
    let wat = compile_with_wat_fragment(r#"
        (global $names_a (mut (ref null $Interner)) (ref.null $Interner))
        (global $names_b (mut (ref null $Interner)) (ref.null $Interner))
        (func (export "setup")
            call $create_interner global.set $names_a
            global.get $names_a ref.as_non_null
            i32.const 97 i32.const 98 array.new_fixed $StringBytes 2 call $create_string_from_array
            call $get_or_create_interned_string i32.const -2 i32.ne if unreachable end
            global.get $names_a ref.as_non_null
            i32.const 99 i32.const 100 array.new_fixed $StringBytes 2 call $create_string_from_array
            call $get_or_create_interned_string i32.const -3 i32.ne if unreachable end)
        (func (export "copy")
            global.get $names_a call $clone_interner global.set $names_b)
        (func (export "verify")
            global.get $names_a global.get $names_b ref.eq if unreachable end
            global.get $names_a struct.get $Interner $entries
            global.get $names_b struct.get $Interner $entries ref.eq if unreachable end
            global.get $names_a struct.get $Interner $entries i32.const 0 array.get $InternedStringArray
            global.get $names_b struct.get $Interner $entries i32.const 0 array.get $InternedStringArray
            ref.eq i32.eqz if unreachable end
            global.get $names_b struct.get $Interner $entries i32.const 0
            ref.null $InternedString array.set $InternedStringArray
            global.get $names_a i32.const -2 call $get_interned_string_by_key ref.is_null if unreachable end
            global.get $names_b i32.const -2 call $get_interned_string_by_key ref.is_null i32.eqz if unreachable end
            global.get $names_b i32.const -3 call $get_interned_string_by_key ref.is_null if unreachable end)
    "#);
    let engine = crate::host::engine(false).unwrap();
    let module =
        wasmtime::Module::new(&engine, crate::benchmark::instrument_allocations(&wat)).unwrap();
    let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
    instance
        .get_typed_func::<(), ()>(&mut store, "setup")
        .unwrap()
        .call(&mut store, ())
        .unwrap();
    store.gc(None).unwrap();
    let counter = instance
        .get_global(&mut store, "offscript.allocations")
        .unwrap();
    let before = counter.get(&mut store).i64().unwrap();
    instance
        .get_typed_func::<(), ()>(&mut store, "copy")
        .unwrap()
        .call(&mut store, ())
        .unwrap();
    assert_eq!(counter.get(&mut store).i64().unwrap() - before, 2);
    store.gc(None).unwrap();
    instance
        .get_typed_func::<(), ()>(&mut store, "verify")
        .unwrap()
        .call(&mut store, ())
        .unwrap();
}

#[test]
fn replacing_symbols_allocates_no_entry_and_clones_keep_private_descriptors() {
    let wat = compile_with_wat_fragment(r#"
        (global $symbols_a (mut (ref null $PropertyMap)) (ref.null $PropertyMap))
        (global $symbols_b (mut (ref null $PropertyMap)) (ref.null $PropertyMap))
        (global $symbol_key (mut (ref null $Symbol)) (ref.null $Symbol))
        (global $replacement (mut (ref null $Property)) (ref.null $Property))
        (func (export "setup")
            call $create_propertymap global.set $symbols_a
            i32.const 0 ref.null $String ref.null $WeakTable struct.new $Symbol global.set $symbol_key
            global.get $symbols_a ref.as_non_null global.get $symbol_key ref.as_non_null
            i32.const 11 ref.i31 i32.const 7 i32.const 0 struct.new $Property call $propertymap_set_sym
            global.get $symbols_a ref.as_non_null call $clone_propertymap global.set $symbols_b
            global.get $symbols_a ref.as_non_null global.get $symbol_key ref.as_non_null call $propertymap_get_sym
            global.get $symbols_b ref.as_non_null global.get $symbol_key ref.as_non_null call $propertymap_get_sym
            ref.eq if unreachable end
            i32.const 99 ref.i31 i32.const 7 i32.const 0 struct.new $Property global.set $replacement)
        (func (export "replace") (local $i i32)
            loop $next
                global.get $symbols_b ref.as_non_null global.get $symbol_key ref.as_non_null
                global.get $replacement ref.as_non_null call $propertymap_set_sym
                local.get $i i32.const 1 i32.add local.tee $i i32.const 1000 i32.lt_u br_if $next
            end)
        (func (export "verify")
            global.get $symbols_a ref.as_non_null global.get $symbol_key ref.as_non_null call $propertymap_get_sym
            struct.get $Property $value ref.cast (ref i31) i31.get_u i32.const 11 i32.ne if unreachable end
            global.get $symbols_b ref.as_non_null global.get $symbol_key ref.as_non_null call $propertymap_get_sym
            struct.get $Property $value ref.cast (ref i31) i31.get_u i32.const 99 i32.ne if unreachable end)
    "#);
    let engine = crate::host::engine(false).unwrap();
    let module =
        wasmtime::Module::new(&engine, crate::benchmark::instrument_allocations(&wat)).unwrap();
    let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
    instance
        .get_typed_func::<(), ()>(&mut store, "setup")
        .unwrap()
        .call(&mut store, ())
        .unwrap();
    store.gc(None).unwrap();
    let counter = instance
        .get_global(&mut store, "offscript.allocations")
        .unwrap();
    let before = counter.get(&mut store).i64().unwrap();
    instance
        .get_typed_func::<(), ()>(&mut store, "replace")
        .unwrap()
        .call(&mut store, ())
        .unwrap();
    assert_eq!(counter.get(&mut store).i64().unwrap(), before);
    store.gc(None).unwrap();
    instance
        .get_typed_func::<(), ()>(&mut store, "verify")
        .unwrap()
        .call(&mut store, ())
        .unwrap();
}

#[test]
fn cold_symbol_and_name_state_survives_cloning_deletion_and_key_reuse() {
    let source = r#"
        function eq(a,b) { if(a!==b) throw new Error(a+' != '+b); }
        var first=Symbol('first'), second=Symbol('second'), third=Symbol('third');
        var a={known:1};
        for(var i=0;i<12;i++) a['dynamic-'+i]=i;
        a[first]=11; a[second]=22; a[third]=33;
        var {...b}=a;
        b[first]=99; eq(a[first],11); eq(b[first],99);
        Object.defineProperty(b,second,{value:44,writable:false,configurable:true});
        eq(a[second],22); eq(b[second],44);
        eq(Object.getOwnPropertyDescriptor(a,second).writable,true);
        eq(Object.getOwnPropertyDescriptor(b,second).writable,false);
        for(var i=0;i<12;i++) { delete b['dynamic-'+i]; eq(a['dynamic-'+i],i); }
        eq(b[third],33); eq(Object.keys(b).join(','),'known');
        for(var i=0;i<12;i++) b['different-'+i]=100+i;
        eq(a['different-11'],undefined); eq(b['different-11'],111);
        eq(delete b[first],true); eq(b[first],undefined); eq(a[first],11);
        eq(delete b[second],true); eq(b[third],33);
        eq(delete b[third],true); eq(b['different-0'],100);
        b[first]=123; eq(b[first],123); eq(a[first],11);
        var identity=new Map(); identity.set(a,'a'); identity.set(b,'b');
        eq(identity.get(a),'a'); eq(identity.get(b),'b');
        var symOnly={}; symOnly[first]=7; var {...symCopy}=symOnly;
        symCopy['new-'+1]=8; eq(symCopy[first],7); eq(symOnly['new-'+1],undefined);
        delete symCopy[first]; eq(symOnly[first],7); eq(symCopy['new-'+1],8);
        print('cold properties ok');
    "#;
    for optimize_properties in [false, true] {
        let artifact = crate::compile_javascript_with_options(
            source,
            crate::JavascriptOptions {
                optimize_properties,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            crate::execute_javascript(&artifact.wasm).unwrap(),
            "cold properties ok\n"
        );
    }
}

#[test]
fn shared_layouts_reduce_the_live_object_graph() {
    let mut live_bytes = Vec::new();
    for optimize_properties in [false, true] {
        let artifact = crate::compile_javascript_with_options(
            "",
            crate::JavascriptOptions {
                optimize_properties,
                ..Default::default()
            },
        )
        .unwrap();
        let mut wat = artifact.wat;
        wat.insert_str(wat.rfind(')').unwrap(), r#"
            (global $kept_objects (mut (ref null $AnyrefArray)) (ref.null $AnyrefArray))
            (func (export "populate") (local $i i32) (local $o (ref null $Object))
                ref.null any i32.const 1000 array.new $AnyrefArray global.set $kept_objects
                loop $next
                    i32.const 3 call $create_object_literal local.set $o
                    local.get $o i32.const 1000001 local.get $i ref.i31 call $set_property_value
                    local.get $o i32.const 1000002 ref.null any call $set_property_value
                    local.get $o i32.const 1000003 i32.const 42 ref.i31 call $set_property_value
                    global.get $kept_objects local.get $i local.get $o array.set $AnyrefArray
                    local.get $i i32.const 1 i32.add local.tee $i i32.const 1000 i32.lt_u br_if $next
                end
            )
            (func (export "verify") (local $i i32) (local $o anyref)
                loop $next
                    global.get $kept_objects local.get $i array.get $AnyrefArray local.set $o
                    local.get $o i32.const 1000002 call $fs_has_named_property i32.eqz if unreachable end
                    local.get $o i32.const 999999 call $fs_has_named_property if unreachable end
                    local.get $o i32.const 1000001 call $get_property_value
                    ref.cast (ref i31) i31.get_u local.get $i i32.ne if unreachable end
                    local.get $o i32.const 1000002 call $get_property_value ref.is_null i32.eqz if unreachable end
                    local.get $o i32.const 1000003 call $get_property_value
                    ref.cast (ref i31) i31.get_u i32.const 42 i32.ne if unreachable end
                    local.get $i i32.const 1 i32.add local.tee $i i32.const 1000 i32.lt_u br_if $next
                end
            )
        "#);
        let engine = crate::host::engine(false).unwrap();
        let module = wasmtime::Module::new(&engine, wat::parse_str(wat).unwrap()).unwrap();
        let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
        store.gc(None).unwrap();
        let before = store.gc_heap_allocated_bytes();
        instance
            .get_typed_func::<(), ()>(&mut store, "populate")
            .unwrap()
            .call(&mut store, ())
            .unwrap();
        store.gc(None).unwrap();
        live_bytes.push(store.gc_heap_allocated_bytes() - before);
        instance
            .get_typed_func::<(), ()>(&mut store, "verify")
            .unwrap()
            .call(&mut store, ())
            .unwrap();
        store.gc(None).unwrap();
        assert_eq!(
            store.gc_heap_allocated_bytes() - before,
            *live_bytes.last().unwrap()
        );
    }
    eprintln!(
        "1000 three-field objects, incremental live bytes: descriptors={}, compact={}",
        live_bytes[0], live_bytes[1]
    );
    assert!(live_bytes[1] * 10 < live_bytes[0] * 7, "{live_bytes:?}");
}

#[test]
fn compact_properties_preserve_aliases_prototypes_and_materialization() {
    let source = r#"
        function eq(a,b) { if(a!==b) throw new Error(a+' != '+b); }
        function Item(a,b) { this.first=a; this.second=b; this.empty=undefined; }
        var a=new Item(1,2), alias=a, b=new Item(3,4);
        a.first=7; eq(alias.first,7); eq(b.first,3);
        eq(a.hasOwnProperty('empty'),true); eq(a.hasOwnProperty('missing'),false);
        eq(Object.keys(a).join(','),'first,second,empty');
        var duplicate={first:1,first:2,second:3};
        eq(duplicate.first,2); eq(Object.keys(duplicate).join(','),'first,second');
        var {...compactCopy}=duplicate; compactCopy.first=17; eq(duplicate.first,2);
        var reads=0, descriptorBase={writable:true,enumerable:true,configurable:true};
        var inheritedDescriptor=Object.create(descriptorBase);
        Object.defineProperty(inheritedDescriptor,'value',{get:function(){reads++;return 13;}});
        Object.defineProperty(duplicate,'third',inheritedDescriptor);eq(duplicate.third,13);eq(reads,1);
        var invalid=false;
        try { Object.defineProperty(duplicate,'invalid',{get:undefined,value:undefined}); }
        catch(error) { invalid=error.name==='TypeError'; }
        eq(invalid,true);
        var setterCalls=0, setterBase={};
        Object.defineProperty(setterBase,'plain',{set:function(){setterCalls++;},configurable:true});
        var ownData=Object.create(setterBase);
        Object.defineProperty(ownData,'plain',{value:9,writable:true,enumerable:true,configurable:true});
        eq(ownData.plain,9);eq(setterCalls,0);
        var proto={first:10, backing:20}, child=Object.create(proto);
        child.empty=undefined; eq(child.first,10); child.first=11; eq(proto.first,10);
        Object.defineProperty(proto,'computed',{
            get:function(){return this.backing;},
            set:function(value){this.backing=value;}, configurable:true
        });
        eq(child.computed,20); child.computed=30; eq(child.backing,30); eq(proto.backing,20);
        eq(child.hasOwnProperty('computed'),false);
        Object.defineProperty(a,'first',{value:8,enumerable:false,configurable:true});
        eq(alias.first,8); eq(b.first,3); eq(Object.keys(a).join(','),'second,empty');
        var descriptor=Object.getOwnPropertyDescriptor(b,'first');
        eq(descriptor.value,3); eq(descriptor.writable,true);
        eq(descriptor.enumerable,true); eq(descriptor.configurable,true);
        delete b.first; b.first=12;
        eq(Object.keys(b).join(','),'second,empty,first');
        var symbol=Symbol('tag'); b[symbol]=13; eq(b[symbol],13); eq(b.first,12);
        var {...copy}=b; copy.first=14; eq(b.first,12); eq(copy[symbol],13);
        var large={a:1,b:2,c:3,d:4,e:5,f:6,g:7,h:8,i:9,j:10,k:11,l:12,m:13,n:14,o:15,p:16,q:17};
        eq(large.a,1);eq(large.q,17);eq(Object.keys(large).length,17);
        for(var i=0;i<40;i++) b['dynamic-'+i]=i;
        eq(b['dynamic-39'],39);eq(b.first,12);
        var key={toString:function(){Object.defineProperty(child,'first',{value:42});return 'first';}};
        eq(child.hasOwnProperty(key),true);eq(child.first,42);
        print('compact properties ok');
    "#;
    for optimize_properties in [false, true] {
        for optimize_lookups in [false, true] {
            let artifact = crate::compile_javascript_with_options(
                source,
                crate::JavascriptOptions {
                    optimize_properties,
                    optimize_lookups,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                crate::execute_javascript(&artifact.wasm).unwrap_or_else(|e| panic!(
                    "properties={optimize_properties}, lookups={optimize_lookups}: {e:#}"
                )),
                "compact properties ok\n"
            );
        }
    }
}

#[test]
fn compact_layouts_share_keys_keep_values_private_and_bound_retention() {
    let wat = compile_with_wat_fragment(r#"
        (global $test_a (mut (ref null $PropertyMap)) (ref.null $PropertyMap))
        (global $test_b (mut (ref null $PropertyMap)) (ref.null $PropertyMap))
        (func (export "setup")
            call $create_propertymap global.set $test_a
            call $create_propertymap global.set $test_b
            global.get $test_a ref.as_non_null i32.const 100001 i32.const 11 ref.i31 call $fs_compact_store
            i32.eqz if unreachable end
            global.get $test_a ref.as_non_null i32.const 100002 ref.null any call $fs_compact_store
            i32.eqz if unreachable end
            global.get $test_b ref.as_non_null i32.const 100001 i32.const 22 ref.i31 call $fs_compact_store
            i32.eqz if unreachable end
            global.get $test_b ref.as_non_null i32.const 100002 ref.null any call $fs_compact_store
            i32.eqz if unreachable end
        )
        (func (export "check") (local $i i32) (local $values (ref null $PropertyValuesArray))
            (local $copy (ref null $PropertyMap))
            global.get $test_a ref.as_non_null i32.const 999999 call $propertymap_delete
            global.get $test_a struct.get $PropertyMap $shape ref.is_null if unreachable end
            global.get $test_a ref.as_non_null call $clone_propertymap local.set $copy
            local.get $copy struct.get $PropertyMap $shape
            global.get $test_a struct.get $PropertyMap $shape ref.eq i32.eqz if unreachable end
            local.get $copy ref.as_non_null i32.const 100001 i32.const 55 ref.i31 call $fs_compact_store
            i32.eqz if unreachable end
            global.get $test_a struct.get $PropertyMap $shape
            global.get $test_b struct.get $PropertyMap $shape ref.eq i32.eqz if unreachable end
            global.get $test_a struct.get $PropertyMap $values
            global.get $test_b struct.get $PropertyMap $values ref.eq if unreachable end
            global.get $test_a struct.get $PropertyMap $values local.set $values
            local.get $values i32.const 0 array.get $PropertyValuesArray
            ref.cast (ref i31) i31.get_u i32.const 11 i32.ne if unreachable end
            global.get $test_b struct.get $PropertyMap $values local.set $values
            local.get $values i32.const 0 array.get $PropertyValuesArray
            ref.cast (ref i31) i31.get_u i32.const 22 i32.ne if unreachable end
            global.get $test_a ref.as_non_null i32.const 100002 call $fs_compact_slot
            i32.const 1 i32.ne if unreachable end
            global.get $test_a ref.as_non_null call $fs_materialize_propertymap
            global.get $test_a struct.get $PropertyMap $shape ref.is_null i32.eqz if unreachable end
            global.get $test_a ref.as_non_null i32.const 100001 call $propertymap_get
            struct.get $Property $value ref.cast (ref i31) i31.get_u i32.const 11 i32.ne if unreachable end
            global.get $test_b struct.get $PropertyMap $shape ref.is_null if unreachable end
            loop $fill
                global.get $fs_empty_property_shape local.get $i i32.const 200000 i32.add
                call $fs_property_transition drop
                local.get $i i32.const 1 i32.add local.tee $i i32.const 33000 i32.lt_u br_if $fill
            end
            global.get $fs_property_shape_count i32.const 32768 i32.ne if unreachable end
            global.get $fs_empty_property_shape i32.const 300000 call $fs_property_transition
            ref.is_null i32.eqz if unreachable end
            global.get $test_b ref.as_non_null i32.const 100001 i32.const 23 ref.i31 call $fs_compact_store
            i32.eqz if unreachable end
        )
        (func (export "after_gc") (result i32)
            global.get $test_b struct.get $PropertyMap $values
            i32.const 0 array.get $PropertyValuesArray ref.cast (ref i31) i31.get_u
        )
    "#);
    let engine = crate::host::engine(false).unwrap();
    let module = wasmtime::Module::new(&engine, wat::parse_str(wat).unwrap()).unwrap();
    let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
    instance
        .get_typed_func::<(), ()>(&mut store, "setup")
        .unwrap()
        .call(&mut store, ())
        .unwrap();
    store.gc(None).unwrap();
    instance
        .get_typed_func::<(), ()>(&mut store, "check")
        .unwrap()
        .call(&mut store, ())
        .unwrap();
    store.gc(None).unwrap();
    assert_eq!(
        instance
            .get_typed_func::<(), i32>(&mut store, "after_gc")
            .unwrap()
            .call(&mut store, ())
            .unwrap(),
        23
    );
}

/// Bytes of ordinary objects. Run with
/// `scripts/agent-cargo.sh test --lib -- object_layout_report --ignored --nocapture`.
#[cfg(test)]
mod object_layout {
    /// GC heap bytes after `source` ran as a unit: live bytes after a full
    /// collection, or everything allocated since the last one.
    fn heap(source: &str, collect: bool) -> usize {
        let unit = crate::units::testing::unit(source);
        let (mut store, _, result) = crate::units::testing::start(Default::default(), &unit, false);
        assert!(result.is_ok_and(|code| code == 0), "{}", String::from_utf8_lossy(&store.data().stdout));
        if collect {
            store.gc(None).unwrap();
        }
        store.gc_heap_allocated_bytes()
    }

    const SETUP: &str = "var V = {}; function P(x, y) { this.x = x; this.y = y; }\n\
        class C { x = V; y = V; }\n\
        class D { constructor(x, y) { this.x = x; this.y = y; } }\n";

    #[test]
    #[ignore]
    fn object_layout_report() {
        let n = 10_000;
        let program = |make: &str| {
            format!("{SETUP}var held = []; for (var i = 0; i < {n}; i++) held.push({make});")
        };
        let base = heap(&program("null"), true);
        let props = |count: usize| {
            let fields: Vec<String> = (0..count).map(|i| format!("p{i}: V")).collect();
            format!("{{{}}}", fields.join(", "))
        };
        let cases: Vec<(String, String)> = vec![
            ("{}".into(), "{}".into()),
            ("{x, y}".into(), "{x: V, y: V}".into()),
            ("5 properties".into(), props(5)),
            ("8 properties".into(), props(8)),
            ("16 properties".into(), props(16)),
            ("17 properties".into(), props(17)),
            ("new P(V, V), this.x = x".into(), "new P(V, V)".into()),
            ("new C(), class fields".into(), "new C()".into()),
            ("new D(V, V), class this.x = x".into(), "new D(V, V)".into()),
            ("{x, y, z} then delete z".into(), "(function () { var o = {x: V, y: V, z: V}; delete o.z; return o; })()".into()),
            ("{x, y} plus a symbol key".into(), "(function () { var o = {x: V, y: V}; o[Symbol.iterator] = V; return o; })()".into()),
            ("{x, y} after getOwnPropertyDescriptor".into(), "(function () { var o = {x: V, y: V}; Object.getOwnPropertyDescriptor(o, 'x'); return o; })()".into()),
            ("{x, y} built by o.x = V".into(), "(function () { var o = {}; o.x = V; o.y = V; return o; })()".into()),
            ("[V, V]".into(), "[V, V]".into()),
            ("closure over i".into(), "(function (j) { return function () { return j; }; })(i)".into()),
        ];
        println!("{:<40} {:>10}", "object", "live bytes");
        for (label, make) in &cases {
            let bytes = heap(&program(make), true);
            println!("{label:<40} {:>10.1}", (bytes as f64 - base as f64) / n as f64);
        }
        // A dictionary (entries form from its first, non-enumerable key),
        // given n keys `d['k' + i] = V` and read once so that an index
        // exists: live bytes per key.
        for n in [8usize, 16, 100, 1_000, 10_000] {
            let program = |count: usize| {
                format!("var V = {{}}, d = {{}}; Object.defineProperty(d, 'z', {{ value: V }});\n\
                    for (var i = 0; i < {count}; i++) d['k' + i] = V; var t = d['k' + ({count} >> 1)];")
            };
            let bytes = heap(&program(n), true) as f64 - heap(&program(0), true) as f64;
            println!("{:<40} {:>10.1}", format!("dictionary, {n} keys, per key"), bytes / n as f64);
        }
        // Allocation per construction, garbage included: few enough objects
        // that no collection runs.
        let loop_of = |count: usize, body: &str| {
            format!("{SETUP}var sink; for (var i = 0; i < {count}; i++) {{ sink = {body}; }}")
        };
        for (label, body) in [
            ("the loop alone", "V"),
            ("{x, y} literal", "{x: V, y: V}"),
            ("new P(V, V)", "new P(V, V)"),
            ("new C()", "new C()"),
            ("new D(V, V)", "new D(V, V)"),
        ] {
            let small = heap(&loop_of(1000, body), false);
            let large = heap(&loop_of(3000, body), false);
            println!("{label:<40} {:>10.1} bytes allocated each", (large as f64 - small as f64) / 2000.0);
        }
    }

    /// Shapes are capped at 512 per agent; later layouts are dictionaries.
    #[test]
    #[ignore]
    fn object_shape_cap_report() {
        let n = 10_000;
        // Each of these 600 literals has its own two-key layout (two shapes).
        let mut warm = String::from("var V = {}, warm = [];\n");
        for i in 0..300 {
            warm.push_str(&format!("warm.push({{a{i}: V, b{i}: V}});\n"));
        }
        let program = |prefix: &str, make: &str| {
            format!("{prefix}var V2 = {{}}, held = []; for (var i = 0; i < {n}; i++) held.push({make});")
        };
        for (label, prefix) in [("fresh program", "var V = {};\n"), ("after 600 shapes", warm.as_str())] {
            let base = heap(&program(prefix, "null"), true);
            let bytes = heap(&program(prefix, "{x: V2, y: V2}"), true);
            println!("{{x, y}} {label:<20} {:>8.1} live bytes", (bytes as f64 - base as f64) / n as f64);
        }
    }
}
