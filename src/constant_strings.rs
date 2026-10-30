//! Bounded sharing of immutable string primitives, including ASCII indexing.
//! Mutable String/Object wrappers are never pooled. StaticString fields are
//! immutable and point into the same constant data used by ordinary literals.
use anyhow::{Result, ensure};
use std::collections::BTreeMap;
use tarnik_ast::{
    Global, WasmType as T, WatInstruction as W, WatModule, cursor::InstructionsCursor,
};
const MAX_CONSTANTS: usize = 512;
fn visit(
    cursor: &mut InstructionsCursor<'_>,
    counts: &mut BTreeMap<(i32, i32), usize>,
    pool: Option<&BTreeMap<(i32, i32), String>>,
) {
    while let Some(instruction) = cursor.next() {
        let at = cursor.current_position();
        if instruction == W::call("$new_static_string") && at >= 2 {
            let pair = {
                let list = cursor.current_instructions_list();
                let list = list.borrow();
                match (&list[at - 2], &list[at - 1]) {
                    (W::I32Const(a), W::I32Const(b)) => Some((*a, *b)),
                    _ => None,
                }
            };
            if let Some(pair) = pair {
                if let Some(pool) = pool {
                    if let Some(name) = pool.get(&pair) {
                        cursor.replace_range(at - 2, at, vec![W::global_get(name)]);
                        cursor.set_position(at - 2);
                    }
                } else {
                    *counts.entry(pair).or_default() += 1;
                }
            }
        }
        if instruction.is_block_type() {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                visit(cursor, counts, pool);
            }
            cursor.exit_block();
        }
    }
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
    {
        let mut cursor = module.cursor();
        for key in &keys {
            cursor.set_current_function_by_key(*key)?;
            visit(&mut cursor, &mut counts, None);
        }
    }
    let mut selected: Vec<_> = counts.iter().map(|(pair, count)| (*pair, *count)).collect();
    selected.sort_by_key(|(pair, count)| (std::cmp::Reverse(*count), *pair));
    let mut pool = BTreeMap::new();
    for ((offset, length), _) in selected.into_iter().take(MAX_CONSTANTS) {
        // Named by value: a separately compiled unit shares equal pools.
        let name = format!("$fs_constant_string_{offset}_{length}");
        ensure!(!module.globals.contains_key(&name), "duplicate string pool");
        module.globals.insert(
            name.clone(),
            Global {
                name: name.clone(),
                ty: T::r#ref("$StaticString"),
                mutable: false,
                init: vec![
                    W::I32Const(offset),
                    W::I32Const(length),
                    W::StructNew("$StaticString".into()),
                ],
            },
        );
        pool.insert((offset, length), name);
    }
    {
        let mut cursor = module.cursor();
        for key in keys {
            cursor.set_current_function_by_key(key)?;
            visit(&mut cursor, &mut counts, Some(&pool));
        }
    }
    // Use the dynamic primitive representation for indexed ASCII characters:
    // charCodeAt/to_string can then read them without allocating a converted
    // String plus backing array on every access. These private arrays are only
    // written during construction, and JS boxed String objects stay distinct.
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
            W::I32Const(i32::from(i)),
            W::ArrayNewFixed("$I32Array".into(), 1),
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
                W::ArrayNewFixed("$I32Array".into(), 0),
                W::I32Const(0),
                W::StructNew("$String".into()),
            ],
        },
    );
    // A separately compiled unit links the runtime's rewritten functions.
    if module.is_frozen("convert_static_string_to_string") {
        return Ok(());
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
    let f = module.get_function_mut("get_string_character").unwrap();
    f.add_local_exact("$fs_char", T::I32);
    f.body.borrow_mut().clear();
    f.add_instruction(W::Identifier(crate::allocator::flat_body(
        r#"
        local.get $i i32.const 0 i32.lt_s
        if ref.null any return end
        local.get $str struct.get $String $data local.set $data
        local.get $i local.get $data array.len i32.lt_s
        if
            local.get $data local.get $i array.get $I32Array local.tee $fs_char
            i32.const 128 i32.lt_u
            if
                global.get $fs_ascii_strings local.get $fs_char array.get $fs_ascii_strings return
            end
            local.get $fs_char array.new_fixed $I32Array 1 call $create_string_from_array return
        end
        ref.null any return
    "#,
    )));
    Ok(())
}

#[cfg(test)]
mod tests {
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
                    struct.get $String $data i32.const 0 array.get $I32Array
                    global.get $test_empty call $convert_static_string_to_string
                    struct.get $String $length i32.add
                )
            "#);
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
            for i in (0..128).chain([233, 55357, 56832]) {
                let before = counter.get(&mut store).i64().unwrap();
                assert_eq!(run.call(&mut store, i).unwrap(), i);
                let expected = if !optimize_strings {
                    4
                } else if i < 128 {
                    0
                } else {
                    2
                };
                assert_eq!(counter.get(&mut store).i64().unwrap() - before, expected);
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
