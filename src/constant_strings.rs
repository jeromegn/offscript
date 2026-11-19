//! Bounded sharing of immutable string primitives, including ASCII indexing.
//! Boxed String objects remain independent. Shared flat primitives never own
//! spare capacity or ropes, so internal flattening/append mutation cannot change
//! them. StaticString fields point into the ordinary immutable constant data.
use anyhow::{Result, ensure};
use std::collections::BTreeMap;
use tarnik_ast::{
    Global, InstructionsListWrapped, WasmType as T, WatInstruction as W, WatModule,
    rewrite::{nested_lists, rewrite_list},
};
const MAX_CONSTANTS: usize = 512;
/// The ASCII flag of a flat String's `info` (vendor/jawsm/src/wasm.rs).
const STRING_ASCII: i32 = 1 << 29;
/// Count or pool `i32.const offset; i32.const length; call $new_static_string`
/// sites in `list` and the lists nested in it.
fn visit(
    module: &WatModule,
    list: &InstructionsListWrapped,
    counts: &mut BTreeMap<(i32, i32), usize>,
    pool: Option<&BTreeMap<(i32, i32), String>>,
) {
    let site = |instruction: &W| matches!(instruction, W::Call(name) if name == "$new_static_string");
    // Counting, or a list without sites, reads the list as it is.
    if pool.is_none() || !list.borrow().iter().any(site) {
        let nested: Vec<_> = {
            let list = list.borrow();
            if pool.is_none() {
                for at in 2..list.len() {
                    if let (Some(a), W::I32Const(b), true) = (list[at - 2].i32_identity(), &list[at - 1], site(&list[at])) {
                        *counts.entry((a, *b)).or_default() += 1;
                    }
                }
            }
            list.iter().flat_map(nested_lists).collect()
        };
        for nested in &nested {
            visit(module, nested, &mut *counts, pool);
        }
        return;
    }
    rewrite_list(module, list, &mut |rewriter, instruction| {
        if matches!(&instruction, W::Call(name) if name == "$new_static_string") {
            let pair = match rewriter.output() {
                [.., a, W::I32Const(b)] => a.i32_identity().map(|a|(a,*b)),
                _ => None,
            };
            if let Some(pair) = pair {
                if let Some(pool) = pool {
                    if let Some(name) = pool.get(&pair) {
                        rewriter.replace_tail(2, [W::global_get(name)]);
                        return None;
                    }
                } else {
                    *counts.entry(pair).or_default() += 1;
                }
            }
        }
        for nested in nested_lists(&instruction) {
            visit(module, &nested, &mut *counts, pool);
        }
        Some(instruction)
    });
}
pub(crate) fn install(module: &mut WatModule) -> Result<()> {
    ensure!(
        matches!(module.get_type_by_name("$StaticString"),Some(T::Struct(fields)) if fields.len()==2 && fields.iter().all(|f|f.ty==T::I32&&!f.mutable)),
        "string pooling requires immutable StaticString fields"
    );
    ensure!(
        *module
            .get_function("new_static_string")
            .unwrap()
            .body
            .borrow()
            == vec![
                W::local_get("$offset"),
                W::local_get("$length"),
                W::StructNew("$StaticString".into()),
                W::Return
            ],
        "static string constructor changed"
    );
    let keys = module.function_keys();
    let mut counts = BTreeMap::new();
    for key in &keys {
        let body = module.get_function_by_key_unchecked(*key).body.clone();
        visit(module, &body, &mut counts, None);
    }
    let mut selected: Vec<_> = counts.iter().map(|(pair, count)| (*pair, *count)).collect();
    selected.sort_by_key(|(pair, count)| (std::cmp::Reverse(*count), *pair));
    let mut pool = BTreeMap::new();
    for ((offset, length), _) in selected.into_iter().take(MAX_CONSTANTS) {
        // Named by value: a separately compiled unit shares equal pools.
        let name = format!("$fs_constant_string_{offset}_{length}");
        ensure!(!module.globals.contains_key(&name), "duplicate string pool");
        let address=module.data_address(offset);
        module.globals.insert(
            name.clone(),
            Global {
                name: name.clone(),
                ty: T::r#ref("$StaticString"),
                mutable: false,
                init: vec![
                    address,
                    W::I32Const(length),
                    W::StructNew("$StaticString".into()),
                ],
            },
        );
        pool.insert((offset, length), name);
    }
    for key in keys {
        let body = module.get_function_by_key_unchecked(key).body.clone();
        visit(module, &body, &mut counts, Some(&pool));
    }
    memory_kind(module);
    memory_write(module);
    // Character primitives are views into one dedicated, bounded backing.
    // Its units are initialized once and never written again; no view owns
    // append capacity or retains an application's input. This replaces 128
    // one-byte ASCII arrays and avoids another array per used Latin-1 unit.
    let mut units: Vec<_> = (0..256).map(W::I32Const).collect();
    units.push(W::ArrayNewFixed("$StringBytes".into(), 256));
    // Globals emit in name order; the backing must precede fs_ascii_strings.
    module.globals.insert(
        "$fs_ascii_backing".into(),
        Global {
            name: "$fs_ascii_backing".into(),
            ty: T::r#ref("$StringBytes"),
            mutable: false,
            init: units,
        },
    );
    module.add_type(
        "$fs_ascii_strings",
        T::Array {
            mutable: false,
            ty: Box::new(T::r#ref("$String")),
        },
    );
    let mut init = Vec::new();
    for i in 0u16..128 {
        init.extend([
            W::global_get("$fs_ascii_backing"),
            W::I32Const(STRING_ASCII | i32::from(i)),
            W::I32Const(1),
            W::StructNew("$String".into()),
        ]);
    }
    init.push(W::ArrayNewFixed("$fs_ascii_strings".into(), 128));
    module.globals.insert(
        "$fs_ascii_strings".into(),
        Global {
            name: "$fs_ascii_strings".into(),
            ty: T::r#ref("$fs_ascii_strings"),
            mutable: false,
            init,
        },
    );
    module.globals.insert(
        "$fs_empty_string".into(),
        Global {
            name: "$fs_empty_string".into(),
            ty: T::r#ref("$String"),
            mutable: false,
            init: vec![
                W::ArrayNewFixed("$StringBytes".into(), 0),
                W::I32Const(STRING_ASCII),
                W::I32Const(0),
                W::StructNew("$String".into()),
            ],
        },
    );
    // ASCII stays on its existing direct path. Other Latin-1 primitives are
    // allocated only on first use, then shared for this runtime's lifetime.
    // At most 128 entries retain one small wrapper each; none is an append
    // owner, a rope, or a view retaining a larger input string.
    module.globals.insert(
        "$fs_latin1_strings".into(),
        Global {
            name: "$fs_latin1_strings".into(),
            ty: T::r#ref("$StringArray"),
            mutable: false,
            init: vec![W::RefNull(T::r#ref("$String")), W::I32Const(128), W::ArrayNew("$StringArray".into())],
        },
    );
    // A separately compiled unit links the runtime's rewritten functions.
    if module.is_frozen("convert_static_string_to_string") {
        return Ok(());
    }
    // Compaction cannot release a permanent pool's already-rooted backing.
    // Keep these single-character names directly rather than allocating an
    // independent array and wrapper for every object's interner.
    let compact = module.get_function_mut("fs_string_compact").unwrap();
    compact.body.borrow_mut().insert(0, W::Identifier(crate::allocator::flat_body(r#"
        local.get $text struct.get $String $length i32.const 1 i32.eq
        if
            local.get $text struct.get $String $data ref.cast (ref eq)
            global.get $fs_ascii_backing ref.eq
            if local.get $text return end
        end
    "#)));
    // Empty application results share the existing flat primitive. Keep
    // bootstrap construction and temporary placeholders on their old paths.
    for name in ["fs_template_concat", "fs_string_substring", "fs_json_slice"] {
        let body = module.get_function(name).unwrap().body.clone();
        empty_template_results(module, &body);
    }
    // Converting a literal to the dynamic primitive representation must not
    // create a fresh pair of GC objects for common punctuation/empty strings.
    // The existing character pool covers these without a growing literal cache.
    let convert = module
        .get_function_mut("convert_static_string_to_string")
        .unwrap();
    convert.add_local_exact("$fs_char", T::I32);
    convert.body.borrow_mut().insert(0, W::Identifier(crate::allocator::flat_body(r#"
        local.get $value struct.get $StaticString $length i32.eqz
        if global.get $fs_empty_string return end
        local.get $value struct.get $StaticString $length i32.const 1 i32.eq
        if
            local.get $value struct.get $StaticString $offset i32.load16_u local.tee $fs_char
            i32.const 128 i32.lt_u
            if global.get $fs_ascii_strings local.get $fs_char array.get $fs_ascii_strings return end
        end
    "#)));
    // Single-unit strings (indexing, charAt, fromCharCode) share the pool.
    let f = module.get_function_mut("fs_char_string").unwrap();
    f.add_local_exact("$fs_character", T::ref_null("$String"));
    f.body.borrow_mut().insert(0, W::Identifier(crate::allocator::flat_body(r#"
        local.get $code i32.const 128 i32.lt_u
        if global.get $fs_ascii_strings local.get $code array.get $fs_ascii_strings return end
        local.get $code i32.const 256 i32.lt_u
        if
            global.get $fs_latin1_strings local.get $code i32.const 128 i32.sub
            array.get $StringArray local.tee $fs_character ref.is_null
            if
                global.get $fs_ascii_backing local.get $code
                i32.const 1 struct.new $String local.set $fs_character
                global.get $fs_latin1_strings local.get $code i32.const 128 i32.sub
                local.get $fs_character array.set $StringArray
            end
            local.get $fs_character ref.as_non_null return
        end
    "#)));
    Ok(())
}

fn empty_template_results(module: &WatModule, list: &InstructionsListWrapped) {
    rewrite_list(module, list, &mut |_, instruction| {
        if matches!(&instruction, W::Call(name) if name == "$create_empty_string") {
            return Some(W::global_get("$fs_empty_string"));
        }
        for nested in nested_lists(&instruction) {
            empty_template_results(module, &nested);
        }
        Some(instruction)
    });
}

/// Scan complete groups of four UTF-16 units with one linear-memory load.
/// The last word ends at the literal boundary. Its units may overlap the
/// previous word because the width is a bitwise union. Shorter literals use
/// individual loads, including at the end of memory.
fn memory_kind(module: &mut WatModule) {
    if module.is_frozen("fs_memory_kind") { return; }
    let Some(helper) = module.get_function_mut("fs_memory_kind") else { return; };
    helper.add_local_exact("$fs_chunk", T::I64);
    helper.add_local_exact("$fs_units", T::I64);
    helper.add_local_exact("$fs_last", T::I32);
    helper.set_body(vec![W::Identifier(crate::allocator::flat_body(r#"
        local.get $length i32.const 4 i32.ge_s
        if
            local.get $length i32.const 4 i32.sub local.set $fs_last
            block $fs_last_chunk
                loop $fs_chunks
                    local.get $i local.get $fs_last i32.ge_u br_if $fs_last_chunk
                    local.get $offset local.get $i i32.const 1 i32.shl i32.add
                    i64.load align=2 local.tee $fs_chunk
                    i64.const 0xff00ff00ff00ff00 i64.and i64.eqz
                    i32.eqz if i32.const 2 return end
                    local.get $fs_units local.get $fs_chunk i64.or local.set $fs_units
                    local.get $i i32.const 4 i32.add local.set $i br $fs_chunks
                end
            end
            local.get $offset local.get $fs_last i32.const 1 i32.shl i32.add
            i64.load align=2 local.get $fs_units i64.or local.tee $fs_units
            i64.const 0xff00ff00ff00ff00 i64.and i64.eqz
            i32.eqz if i32.const 2 return end
            local.get $fs_units i64.const 0x0080008000800080 i64.and i64.eqz i32.eqz return
        end
        block $fs_done
            loop $fs_tail
                local.get $i local.get $length i32.ge_s br_if $fs_done
                local.get $offset local.get $i i32.const 1 i32.shl i32.add
                i32.load16_u local.tee $code
                i32.const 256 i32.ge_u if i32.const 2 return end
                local.get $bits local.get $code i32.or local.set $bits
                local.get $i i32.const 1 i32.add local.set $i br $fs_tail
            end
        end
        local.get $bits i32.const 128 i32.ge_u
    "#))]);
}

/// Copy UTF-16 from linear memory with an advancing source address and a
/// bottom-tested loop instead of two indexed addresses and a separate test.
/// The positive count guard permits this loop form; both addresses still wrap
/// as i32 as in the scalar source, and array/memory bounds remain checked.
fn memory_write(module: &mut WatModule) {
    if module.is_frozen("fs_string_write_memory") { return; }
    let Some(helper) = module.get_function_mut("fs_string_write_memory") else { return; };
    helper.add_local_exact("$fs_copy_bytes", T::r#ref("$StringBytes"));
    helper.add_local_exact("$fs_copy_chars", T::r#ref("$StringChars"));
    helper.set_body(vec![W::Identifier(crate::allocator::flat_body(r#"
        local.get $count i32.const 0 i32.le_s if return end
        local.get $output ref.test (ref $StringBytes)
        if
            local.get $output ref.cast (ref $StringBytes) local.set $fs_copy_bytes
            loop $fs_copy_bytes_loop
                local.get $fs_copy_bytes local.get $at local.get $i i32.add
                local.get $offset i32.load16_u array.set $StringBytes
                local.get $offset i32.const 2 i32.add local.set $offset
                local.get $i i32.const 1 i32.add local.tee $i
                local.get $count i32.lt_s
                br_if $fs_copy_bytes_loop
            end
            return
        end
        local.get $output ref.cast (ref $StringChars) local.set $fs_copy_chars
        loop $fs_copy_chars_loop
            local.get $fs_copy_chars local.get $at local.get $i i32.add
            local.get $offset i32.load16_u array.set $StringChars
            local.get $offset i32.const 2 i32.add local.set $offset
            local.get $i i32.const 1 i32.add local.tee $i
            local.get $count i32.lt_s
            br_if $fs_copy_chars_loop
        end
    "#))]);
}

#[cfg(test)]
mod tests {
    #[test]
    fn empty_results_reuse_the_existing_primitive_pool() {
        for optimize_strings in [false, true] {
            let artifact = crate::compile_javascript_with_options("", crate::JavascriptOptions {
                optimize_strings, ..Default::default()
            }).unwrap();
            let mut wat = artifact.wat;
            wat.insert_str(wat.rfind(')').unwrap(), r#"
                (global $test_parts (ref $JSArgs) (array.new_fixed $JSArgs 0))
                (global $test_text (mut (ref null $String)) (ref.null $String))
                (func (export "setup")
                    i32.const 97 array.new_fixed $StringBytes 1
                    call $create_string_from_array global.set $test_text)
                (func (export "json_empty") (result i32)
                    i32.const 0 i32.const 0 i32.const 0 i32.const 0 call $fs_json_slice
                    i32.const 0 i32.const 0 i32.const 0 i32.const 0 call $fs_json_slice ref.eq)
                (func (export "substring_empty") (result i32)
                    global.get $test_text ref.as_non_null i32.const 0 i32.const 0 call $fs_string_substring
                    global.get $test_text ref.as_non_null i32.const 0 i32.const 0 call $fs_string_substring ref.eq)
                (func (export "empty") (result i32)
                    global.get $test_parts call $fs_template_concat
                    global.get $test_parts call $fs_template_concat ref.eq)
            "#);
            let engine = crate::host::engine(false).unwrap();
            let module = wasmtime::Module::new(&engine, crate::benchmark::instrument_allocations(&wat)).unwrap();
            let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
            instance.get_typed_func::<(), ()>(&mut store, "setup").unwrap()
                .call(&mut store, ()).unwrap();
            let counter = instance.get_global(&mut store, "ferroscript.allocations").unwrap();
            for name in ["empty", "json_empty", "substring_empty"] {
                let empty = instance.get_typed_func::<(), i32>(&mut store, name).unwrap();
                for _ in 0..3 {
                    let before = counter.get(&mut store).i64().unwrap();
                    assert_eq!(empty.call(&mut store, ()).unwrap(), i32::from(optimize_strings));
                    assert_eq!(counter.get(&mut store).i64().unwrap() - before, if optimize_strings { 0 } else { 2 });
                    store.gc(None).unwrap();
                }
            }
        }
    }

    #[test]
    fn memory_kind_scans_utf16_chunks_without_reading_past_the_tail() {
        for optimize_strings in [false, true] {
            let artifact = crate::compile_javascript_with_options("", crate::JavascriptOptions {
                optimize_strings, ..Default::default()
            }).unwrap();
            let mut wat = artifact.wat;
            wat.insert_str(wat.rfind(')').unwrap(), r#"
                (export "test_memory" (memory $memory))
                (export "test_kind" (func $fs_memory_kind))
            "#);
            let engine = crate::host::engine(false).unwrap();
            let module = wasmtime::Module::new(&engine, wat::parse_str(wat).unwrap()).unwrap();
            let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
            let memory = instance.get_memory(&mut store, "test_memory").unwrap();
            let kind = instance.get_typed_func::<(i32, i32), i32>(&mut store, "test_kind").unwrap();
            let end = memory.data_size(&store);
            // Place every tail at the memory boundary, where an extra load
            // would trap. Include every unit position within a chunk.
            for length in 0..17 {
                for position in 0..length.max(1) {
                    for code in [0u16, 65, 127, 128, 255, 256, 0xd800, 0xdfff, 0xffff] {
                        let at = end - length * 2;
                        let mut units = vec![65u16; length];
                        if length != 0 { units[position] = code; }
                        let bytes: Vec<_> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
                        memory.write(&mut store, at, &bytes).unwrap();
                        let expected = if length == 0 || code < 128 { 0 } else if code < 256 { 1 } else { 2 };
                        assert_eq!(kind.call(&mut store, (at as i32, length as i32)).unwrap(), expected,
                            "strings={optimize_strings}, length={length}, position={position}, code={code}");
                    }
                }
            }
        }
    }

    #[test]
    fn ascii_literal_conversion_reuses_primitives_without_allocating() {
        for optimize_strings in [false, true] {
            let artifact = crate::compile_javascript_with_options(
                "",
                crate::JavascriptOptions {
                    optimize_strings,
                    ..Default::default()
                },
            )
            .unwrap();
            let mut wat = artifact.wat;
            wat.insert_str(wat.rfind(')').unwrap(), r#"
                (global $test_static (ref $StaticString) (struct.new $StaticString (i32.const 0) (i32.const 1)))
                (global $test_empty (ref $StaticString) (struct.new $StaticString (i32.const 0) (i32.const 0)))
                (func (export "convert") (param $char i32) (result i32)
                    i32.const 0 local.get $char i32.store16
                    global.get $test_static call $convert_static_string_to_string
                    i32.const 0 call $fs_string_code
                    global.get $test_empty call $convert_static_string_to_string
                    struct.get $String $length i32.add
                )
                (func (export "compact") (param $char i32) (result i32)
                    local.get $char call $fs_char_string call $fs_string_compact
                    i32.const 0 call $fs_string_code)
            "#);
            // Raw helper bodies can place multiple operators on one line.
            // Normalize them before the line-based allocation instrumenter.
            let wat = wasmprinter::print_bytes(wat::parse_str(wat).unwrap()).unwrap();
            let engine = crate::host::engine(false).unwrap();
            let module =
                wasmtime::Module::new(&engine, crate::benchmark::instrument_allocations(&wat))
                    .unwrap();
            let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
            let run = instance
                .get_typed_func::<i32, i32>(&mut store, "convert")
                .unwrap();
            let counter = instance
                .get_global(&mut store, "ferroscript.allocations")
                .unwrap();
            let compact = instance.get_typed_func::<i32, i32>(&mut store, "compact").unwrap();
            for i in (0..256).chain([55357, 56832]) {
                let before = counter.get(&mut store).i64().unwrap();
                assert_eq!(run.call(&mut store, i).unwrap(), i);
                // Optimized Latin-1 allocates one cached view on first use;
                // uncached UTF-16 needs an array and struct. Without pooling,
                // the empty conversion also needs a struct.
                let expected = if !optimize_strings {
                    3
                } else if i < 128 {
                    0
                } else if i < 256 {
                    1
                } else {
                    2
                };
                assert_eq!(counter.get(&mut store).i64().unwrap() - before, expected);
                store.gc(None).unwrap();
                let before = counter.get(&mut store).i64().unwrap();
                assert_eq!(run.call(&mut store, i).unwrap(), i);
                let repeated = if optimize_strings && i < 256 { 0 } else { expected };
                assert_eq!(counter.get(&mut store).i64().unwrap() - before, repeated);
                store.gc(None).unwrap();
                let before = counter.get(&mut store).i64().unwrap();
                assert_eq!(compact.call(&mut store, i).unwrap(), i);
                let compacted = if optimize_strings && i < 256 { 0 } else { 2 };
                assert_eq!(counter.get(&mut store).i64().unwrap() - before, compacted);
                store.gc(None).unwrap();
            }
        }
    }

    #[test]
    fn pooled_strings_preserve_values_utf16_wrappers_and_mutation_isolation() {
        let source = r#"
            var text = 'A' + 'Z\u0000é😀';
            var a=text[0], b=text[0], boxed=new String(a), other=new String(b);
            boxed.tag=7;
            console.log(a===b, typeof a, a.length, boxed===other, other.tag);
            console.log(a === 'A', text[1] === 'Z', text[2] === '\u0000', ('1'+'2')[0] === '1');
            console.log(text[1], text[2].charCodeAt(0), text[3], text[4].charCodeAt(0), text[5].charCodeAt(0));
            console.log(text[-1], text[99], a+'!', b.charCodeAt(0), a);
            console.log(''+a, a==boxed, String.prototype.valueOf.call(boxed));
            var parts=[];for(var i=0;i<128;i++){var s=String.fromCharCode(i)+'x';parts.push(s[0].charCodeAt(0));}
            console.log(parts.join(','));
        "#;
        let mut outputs = Vec::new();
        for enabled in [false, true] {
            let artifact = crate::compile_javascript_with_options(
                source,
                crate::JavascriptOptions {
                    optimize_strings: enabled,
                    ..Default::default()
                },
            )
            .unwrap();
            outputs.push(
                crate::execute_javascript(&artifact.wasm)
                    .unwrap_or_else(|e| panic!("strings={enabled}: {e:#}")),
            );
        }
        assert_eq!(outputs[0], outputs[1]);
        assert!(outputs[1].contains("true string 1 false undefined"));
        assert!(outputs[1].contains("Z 0 é 55357 56832"));
        assert!(outputs[1].contains("true true true true"));
    }
}
