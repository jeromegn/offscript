//! Ownership, retention and allocation checks for JS Array backing storage.
use wasmtime::{Instance, Store};

fn instance(extra: &str, instrument: bool) -> (Store<crate::host::Host>, Instance) {
    let mut wat = crate::compile_javascript("").unwrap().wat;
    wat.insert_str(wat.rfind(')').unwrap(), extra);
    if instrument {
        wat = crate::benchmark::instrument_allocations(&wat);
    }
    let engine = crate::host::engine(false).unwrap();
    let module = wasmtime::Module::new(&engine, wat::parse_str(wat).unwrap()).unwrap();
    crate::host::initialize(&engine, &module, false).unwrap()
}

fn call(store: &mut Store<crate::host::Host>, instance: &Instance, name: &str) {
    instance
        .get_typed_func::<(), ()>(&mut *store, name)
        .unwrap()
        .call(store, ())
        .unwrap();
}

#[test]
fn capacity_preserves_aliases_holes_clones_rest_apply_and_reentrant_join() {
    let source = r#"
        function eq(a,b){if(a!==b)throw new Error('array storage: '+a+' != '+b);}
        var a=[],b=[],alias=a;
        for(var i=0;i<200;i++)a.push(i);
        eq(a,alias);eq(b.length,0);eq(a.length,200);eq(a[199],199);eq(a[200],undefined);
        var copy=Array.from(a);eq(copy===a,false);eq(copy.length,200);
        copy[0]=-1;eq(a[0],0);copy.push(999);eq(a.length,200);
        var [head,...tail]=a;eq(head,0);eq(tail.length,199);eq(tail[198],199);
        function sum(){var s=0;for(var j=0;j<arguments.length;j++)s+=arguments[j];return s;}
        eq(sum.apply(null,a),19900);
        a.length=99;eq(a[99],undefined);eq(99 in a,false);
        a.length=200;eq(a[99],undefined);eq(a[199],undefined);eq(199 in a,false);
        a[150]=42;eq(150 in a,true);delete a[150];eq(150 in a,false);
        a.length=0;a.push(7,8);eq(a.join(','),'7,8');eq(alias,a);eq(b.length,0);
        eq(a.pop(),8);eq(a.shift(),7);eq(a.length,0);
        a.unshift(1,2,3);eq(a.splice(1,1,4,5).join(','),'2');eq(a.join(','),'1,4,5,3');
        var shrink=[{toString:function(){shrink.length=1;return 'a';}},'b','c'];
        eq(shrink.join(','),'a,,');eq(shrink.length,1);
        var grow=[{toString:function(){grow.length=40;grow[1]='new';return 'g';}},'old'];
        eq(grow.join(','),'g,new');eq(grow.length,40);
        var keep=[];for(var n=0;n<3000;n++)keep[n%8]=[n,{n:n}];
        eq(a.join(','),'1,4,5,3');eq(copy[0],-1);eq(tail.length,199);
        print('array storage ok');
    "#;
    for optimize in [false, true] {
        let artifact = crate::compile_javascript_with_options(
            source,
            crate::JavascriptOptions {
                optimize_bindings: optimize,
                optimize_lookups: optimize,
                optimize_function_tables: optimize,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            crate::run_program(
                &artifact.wasm,
                crate::RunOptions {
                    initial_heap_bytes: Some(256 * 1024),
                    ..Default::default()
                }
            )
            .unwrap_or_else(|error| panic!("optimized={optimize}: {error:#}")),
            "array storage ok\n"
        );
    }
}

#[test]
fn array_key_enumeration_scales_with_output_without_number_boxes() {
    let (mut store, instance) = instance(
        r#"
        (global $enum_allocation_array (mut (ref null $Array)) (ref.null $Array))
        (func (export "enum_allocation_setup") (param $size i32)
            local.get $size call $create_array global.set $enum_allocation_array
            global.get $enum_allocation_array ref.as_non_null struct.get $Array $array
            i32.const 0 i32.const 1 ref.i31 local.get $size array.fill $AnyrefArray)
        (func (export "enum_allocation_keys")
            global.get $global_scope ref.as_non_null ref.null any
            global.get $enum_allocation_array ref.as_non_null call $create_arguments_1
            ref.null any call $Object_keys drop)
        "#,
        true,
    );
    let setup = instance
        .get_typed_func::<i32, ()>(&mut store, "enum_allocation_setup")
        .unwrap();
    let enumerate = instance
        .get_typed_func::<(), ()>(&mut store, "enum_allocation_keys")
        .unwrap();
    let allocation_count = instance
        .get_global(&mut store, "offscript.allocations")
        .unwrap();
    let number_count = instance
        .get_global(&mut store, "offscript.number_allocations")
        .unwrap();

    for size in [0, 8, 1024] {
        setup.call(&mut store, size).unwrap();
        let allocations_before = allocation_count.get(&mut store).i64().unwrap();
        let numbers_before = number_count.get(&mut store).i64().unwrap();
        enumerate.call(&mut store, ()).unwrap();
        let allocations = allocation_count.get(&mut store).i64().unwrap() - allocations_before;
        let numbers = number_count.get(&mut store).i64().unwrap() - numbers_before;
        eprintln!(
            "Object.keys(Array({size})): {allocations} GC allocations, {numbers} Number boxes"
        );
        assert_eq!(
            numbers, 0,
            "enumerating integer keys must not box Number values"
        );
    }
}

#[test]
fn for_in_allocation_counts_cover_dense_arrays_and_enumerable_prototypes() {
    for (size, with_prototype) in [(8, false), (1024, false), (8, true), (1024, true)] {
        let source = format!(
            r#"
              var values=[];
              for(var i=0;i<{size};i++)values[i]=i;
              if({with_prototype}){{
                var proto=Object.create(Array.prototype);proto.extra=1;
                Object.setPrototypeOf(values,proto);Object.freeze(values);
              }}
              var count=0;
              for(var repeat=0;repeat<4;repeat++)for(var key in values)count++;
              print(count);
            "#
        );
        let artifact = crate::compile_javascript(&source).unwrap();
        let wat = crate::benchmark::instrument_allocations(&artifact.wat);
        let engine = crate::host::engine(false).unwrap();
        let module = wasmtime::Module::new(&engine, wat::parse_str(wat).unwrap()).unwrap();
        let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
        let allocations = instance
            .get_global(&mut store, "offscript.allocations")
            .unwrap()
            .get(&mut store)
            .i64()
            .unwrap();
        let numbers = instance
            .get_global(&mut store, "offscript.number_allocations")
            .unwrap()
            .get(&mut store)
            .i64()
            .unwrap();
        assert_eq!(
            String::from_utf8(store.into_data().stdout).unwrap(),
            format!("{}\n", 4 * (size + i32::from(with_prototype)))
        );
        eprintln!(
            "for-in size={size}, enumerable_prototype={with_prototype}: {allocations} GC allocations, {numbers} Number boxes"
        );
    }
}

#[test]
fn empty_arrays_share_only_unwritable_backing_storage() {
    let (mut store, instance) = instance(
        r#"
        (global $held_arrays (mut (ref null $AnyrefArray)) (ref.null $AnyrefArray))
        (func (export "reserve")
            ref.null any i32.const 1000 array.new $AnyrefArray global.set $held_arrays)
        (func (export "populate") (local $i i32)
            loop $next
                global.get $held_arrays local.get $i i32.const 0 call $create_array array.set $AnyrefArray
                local.get $i i32.const 1 i32.add local.tee $i i32.const 1000 i32.lt_u br_if $next
            end)
        (func (export "verify") (local $a (ref $Array)) (local $b (ref $Array)) (local $copy (ref $Array))
            global.get $held_arrays i32.const 0 array.get $AnyrefArray ref.cast (ref $Array) local.set $a
            global.get $held_arrays i32.const 1 array.get $AnyrefArray ref.cast (ref $Array) local.set $b
            local.get $a local.get $b ref.eq if unreachable end
            local.get $a struct.get $Array $array local.get $b struct.get $Array $array ref.eq i32.eqz if unreachable end
            local.get $a i32.const 1 call $array_set_length drop
            local.get $a struct.get $Array $array i32.const 0 i32.const 9 ref.i31 array.set $AnyrefArray
            local.get $b struct.get $Array $length if unreachable end
            local.get $b struct.get $Array $array array.len if unreachable end
            local.get $a call $clone_array local.set $copy
            local.get $a local.get $copy ref.eq if unreachable end
            local.get $a struct.get $Array $array local.get $copy struct.get $Array $array ref.eq if unreachable end
            local.get $copy struct.get $Array $array i32.const 0 ref.null any array.set $AnyrefArray
            local.get $a struct.get $Array $array i32.const 0 array.get $AnyrefArray
            ref.cast (ref i31) i31.get_s i32.const 9 i32.ne if unreachable end)
        "#,
        false,
    );
    call(&mut store, &instance, "reserve");
    store.gc(None).unwrap();
    let before = store.gc_heap_allocated_bytes();
    call(&mut store, &instance, "populate");
    store.gc(None).unwrap();
    // The copying collector's objects have a 12-byte header and 8-byte
    // alignment (the Wasmtime fork's crates/environ, docs/gc-heap.md): an Array wrapper
    // occupies 40 bytes. No per-array empty backing survives, and wrappers
    // are distinct.
    assert_eq!(store.gc_heap_allocated_bytes() - before, 1000 * 40);
    call(&mut store, &instance, "verify");
}

#[test]
fn shrinking_releases_truncated_roots_even_when_storage_is_reused() {
    let (mut store, instance) = instance(
        r#"
        (global $held_array (mut (ref null $Array)) (ref.null $Array))
        (func (export "setup") i32.const 0 call $create_array global.set $held_array)
        (func (export "populate") (local $i i32)
            global.get $held_array ref.as_non_null i32.const 256 call $array_set_length drop
            loop $next
                global.get $held_array struct.get $Array $array local.get $i
                i32.const 0 i32.const 1024 array.new $StringBytes call $create_string_from_array
                array.set $AnyrefArray
                local.get $i i32.const 1 i32.add local.tee $i i32.const 256 i32.lt_u br_if $next
            end)
        (func (export "trim") (local $data (ref $AnyrefArray))
            global.get $held_array struct.get $Array $array local.set $data
            global.get $held_array ref.as_non_null i32.const 160 call $array_set_length drop
            global.get $held_array struct.get $Array $array local.get $data ref.eq i32.eqz if unreachable end)
        (func (export "regrow") (local $i i32)
            global.get $held_array ref.as_non_null i32.const 256 call $array_set_length drop
            i32.const 160 local.set $i
            loop $next
                global.get $held_array struct.get $Array $array local.get $i array.get $AnyrefArray
                call $is_empty i32.eqz if unreachable end
                local.get $i i32.const 1 i32.add local.tee $i i32.const 256 i32.lt_u br_if $next
            end)
        (func (export "small")
            global.get $held_array ref.as_non_null i32.const 1 call $array_set_length drop
            global.get $held_array struct.get $Array $array array.len i32.const 5 i32.gt_u if unreachable end)
        (func (export "empty")
            global.get $held_array ref.as_non_null i32.const 0 call $array_set_length drop)
        "#,
        false,
    );
    call(&mut store, &instance, "setup");
    store.gc(None).unwrap();
    let before = store.gc_heap_allocated_bytes();
    call(&mut store, &instance, "populate");
    store.gc(None).unwrap();
    let full = store.gc_heap_allocated_bytes();
    call(&mut store, &instance, "trim");
    store.gc(None).unwrap();
    // Each payload: 1,040-byte one-byte array plus 32-byte String (12-byte
    // header, 8-byte alignment).
    assert_eq!(full - store.gc_heap_allocated_bytes(), 96 * 1072);
    call(&mut store, &instance, "regrow");
    call(&mut store, &instance, "small");
    store.gc(None).unwrap();
    assert_eq!(store.gc_heap_allocated_bytes() - before, 1072 + 32);
    call(&mut store, &instance, "empty");
    store.gc(None).unwrap();
    assert_eq!(store.gc_heap_allocated_bytes(), before);
}

#[test]
fn incremental_growth_is_amortized_and_reusing_capacity_does_not_allocate() {
    let (mut store, instance) = instance(
        r#"
        (global $growing_array (mut (ref null $Array)) (ref.null $Array))
        (func (export "setup") i32.const 0 call $create_array global.set $growing_array)
        (func (export "grow") (local $n i32) (local $capacity i32)
            loop $next
                local.get $n i32.const 1 i32.add local.set $n
                global.get $growing_array ref.as_non_null local.get $n call $array_set_length drop
                global.get $growing_array struct.get $Array $array array.len local.set $capacity
                local.get $capacity local.get $n i32.lt_u if unreachable end
                local.get $capacity local.get $n i32.const 2 i32.mul i32.const 3 i32.add i32.gt_u if unreachable end
                local.get $n i32.const 4096 i32.lt_u br_if $next
            end)
        (func (export "reuse")
            global.get $growing_array ref.as_non_null i32.const 4096 call $array_set_length drop
            global.get $growing_array ref.as_non_null i32.const 4000 call $array_set_length drop
            global.get $growing_array ref.as_non_null i32.const 4096 call $array_set_length drop)
        "#,
        true,
    );
    call(&mut store, &instance, "setup");
    store.gc(None).unwrap();
    let counter = instance
        .get_global(&mut store, "offscript.allocations")
        .unwrap();
    let before = counter.get(&mut store).i64().unwrap();
    call(&mut store, &instance, "grow");
    let grown = counter.get(&mut store).i64().unwrap();
    assert!(
        (1..=64).contains(&(grown - before)),
        "allocations: {}",
        grown - before
    );
    call(&mut store, &instance, "reuse");
    assert_eq!(counter.get(&mut store).i64().unwrap(), grown);
}
