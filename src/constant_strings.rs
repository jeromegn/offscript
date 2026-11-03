//! Bounded sharing of immutable string primitives, including ASCII indexing.
//! Mutable String/Object wrappers are never pooled. StaticString fields are
//! immutable and point into the same constant data used by ordinary literals.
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
            W::ArrayNewFixed("$StringBytes".into(), 1),
            W::I32Const(STRING_ASCII),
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
    // Single-unit strings (indexing, charAt, fromCharCode) share the pool.
    let f = module.get_function_mut("fs_char_string").unwrap();
    f.body.borrow_mut().insert(0, W::Identifier(crate::allocator::flat_body(r#"
        local.get $code i32.const 128 i32.lt_u
        if global.get $fs_ascii_strings local.get $code array.get $fs_ascii_strings return end
    "#)));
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
                    i32.const 0 call $fs_string_code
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
                // A one-unit string is its array and struct; the empty one is
                // a struct over a shared empty array.
                let expected = if !optimize_strings {
                    3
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
