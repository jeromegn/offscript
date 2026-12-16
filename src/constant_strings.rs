//! Bounded sharing of immutable string primitives, including ASCII indexing.
//! Boxed String objects remain independent. Shared flat primitives never own
//! spare capacity or ropes, so internal flattening/append mutation cannot change
//! them. StaticString fields point into the ordinary immutable constant data.
use anyhow::{Result, ensure};
use std::collections::{BTreeMap, BTreeSet};
use tarnik_ast::{
    Global, InstructionsListWrapped, WasmType as T, WatFunction, WatInstruction as W, WatModule,
    rewrite::{nested_lists, rewrite_list},
};
/// Pooled literals. Each pooled value is an immutable global, and the
/// collector traces every reference global at each collection: a larger
/// pool costs more than its rarely used literals save
/// (docs/flat-constant-strings.md).
const MAX_CONSTANTS: usize = 512;
/// The ASCII flag of a flat String's `info` (vendor/jawsm/src/wasm.rs).
const STRING_ASCII: i32 = 1 << 29;

/// A literal's pooled globals: a flat primitive (the empty or a character
/// `$String`) where its value can be a `$String`, and a `$StaticString`.
struct Pooled {
    flat: Option<String>,
    fixed: String,
}

/// Count `i32.const offset; i32.const length; call $new_static_string`
/// sites in `list` and the lists nested in it.
fn count(list: &InstructionsListWrapped, counts: &mut BTreeMap<(i32, i32), usize>) {
    let list = list.borrow();
    for at in 2..list.len() {
        if let (Some(a), W::I32Const(b), W::Call(name)) = (list[at - 2].i32_identity(), &list[at - 1], &list[at]) {
            if name == "$new_static_string" { *counts.entry((a, *b)).or_default() += 1; }
        }
    }
    for nested in list.iter().flat_map(nested_lists) { count(&nested, counts); }
}

/// Whether a `$String` can stand for the `$StaticString` a site leaves on
/// the stack, judged from the instructions after it in the same list
/// (`rest`): the value reaches a parameter, local or result of type
/// `anyref` or `(ref null? $String)`, or is dropped or converted
/// (`Some(true)`: the conversion that follows directly is dropped). Only
/// plain pushes and calls are followed; anything else keeps the static.
fn flat_use(module: &WatModule, function: &WatFunction, rest: &[W]) -> Option<bool> {
    let accepts = |ty: &T| matches!(ty, T::Anyref) || matches!(ty, T::Ref(name, _) if name == "$String");
    let local = |name: &str| function.locals.get(tarnik_ast::NameText::new(name))
        .or_else(|| function.params.iter().find(|(param, _)| param.as_ref().is_some_and(|param| param == name)).map(|(_, ty)| ty));
    let mut depth = 0usize;
    for instruction in rest {
        match instruction {
            W::Call(name) if depth == 0 && name == "$convert_static_string_to_string" => return Some(true),
            W::Call(name) | W::ReturnCall(name) => {
                let callee = module.get_function(name.strip_prefix('$').unwrap_or(name))?;
                let count = callee.params.len();
                if count > depth { return accepts(&callee.params[count - 1 - depth].1).then_some(false); }
                depth = depth - count + callee.results.len();
            }
            W::LocalGet(_) | W::GlobalGet(_) | W::I32Const(_) | W::I64Const(_) | W::F64Const(_) | W::RefNull(_) => depth += 1,
            W::LocalSet(name) | W::LocalTee(name) if depth == 0 => {
                if !accepts(local(name)?) { return None; }
                if matches!(instruction, W::LocalSet(_)) { return Some(false); }
            }
            W::LocalSet(_) => depth -= 1,
            W::LocalTee(_) => {}
            W::Drop if depth == 0 => return Some(false),
            W::Drop => depth -= 1,
            W::Return if depth == 0 => return function.results.first().filter(|ty| accepts(ty)).map(|_| false),
            _ => return None,
        }
    }
    None
}

/// Replace the pooled sites of `list` (in `function`) by their globals.
/// `fixed` collects the literals whose static form a site needs.
fn apply(module: &WatModule, function: &WatFunction, list: &InstructionsListWrapped,
    pool: &BTreeMap<(i32, i32), Pooled>, fixed: &mut BTreeSet<(i32, i32)>) {
    let site = |instruction: &W| matches!(instruction, W::Call(name) if name == "$new_static_string");
    if !list.borrow().iter().any(site) {
        let nested: Vec<_> = list.borrow().iter().flat_map(nested_lists).collect();
        for nested in &nested { apply(module, function, nested, pool, fixed); }
        return;
    }
    let mut input = std::mem::take(&mut *list.borrow_mut());
    let mut output = Vec::with_capacity(input.len());
    let mut at = 0;
    while at < input.len() {
        // Only the instructions after `at` are read again (`flat_use`).
        let instruction = std::mem::replace(&mut input[at], W::Nop);
        at += 1;
        if site(&instruction) {
            let pair = match output.as_slice() {
                [.., a, W::I32Const(b)] => a.i32_identity().map(|a| (a, *b)),
                _ => None,
            };
            if let Some((pair, pooled)) = pair.and_then(|pair| pool.get(&pair).map(|pooled| (pair, pooled))) {
                let flat = pooled.flat.as_ref().and_then(|name| flat_use(module, function, &input[at..]).map(|convert| (name, convert)));
                output.truncate(output.len() - 2);
                if let Some((name, convert)) = flat {
                    output.push(W::global_get(name));
                    at += usize::from(convert);
                } else {
                    fixed.insert(pair);
                    output.push(W::global_get(&pooled.fixed));
                }
                continue;
            }
        }
        for nested in nested_lists(&instruction) { apply(module, function, &nested, pool, fixed); }
        output.push(instruction);
    }
    *list.borrow_mut() = output;
}

/// The UTF-16 units of the literal at `offset`, when this module holds them.
fn literal_units(segments: &[(usize, &[u8])], offset: i32, length: i32) -> Option<Vec<u16>> {
    if offset < 0 || length <= 0 { return None; }
    let (offset, bytes) = (offset as usize, length as usize * 2);
    let at = segments.partition_point(|(start, _)| *start <= offset).checked_sub(1)?;
    let (start, data) = segments[at];
    let data = data.get(offset - start..offset - start + bytes)?;
    Some(data.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect())
}

/// Replace the `new_static_string` sites of the `MAX_CONSTANTS` literals
/// with the most sites, and of empty and ASCII character literals, by
/// immutable globals. Where a site's value may be
/// any string primitive (`flat_use`), the empty string and an ASCII
/// character are flat primitives (the character pool's), which
/// concatenation copies without scanning linear memory; elsewhere, and in
/// separately compiled units (whose tier-0 recipes read pooled values as
/// `$StaticString`s) or relocatable code, a literal is a `$StaticString`.
fn pool_literals(module: &mut WatModule) -> Result<()> {
    let keys = module.function_keys();
    let mut counts = BTreeMap::new();
    for key in &keys {
        count(&module.get_function_by_key_unchecked(*key).body, &mut counts);
    }
    let mut selected: Vec<_> = counts.iter().map(|(pair, count)| (*pair, *count)).collect();
    selected.sort_by_key(|(pair, count)| (std::cmp::Reverse(*count), *pair));
    let flat_pooling = module.unit_data_base.is_none() && !module.is_frozen("convert_static_string_to_string");
    let units: Vec<_> = {
        let mut segments: Vec<(usize, &[u8])> = module.all_data().map(|(offset, data)| (*offset, data.as_slice())).collect();
        if let Some((base, data)) = module.packed_data() { segments.push((base, data)); }
        segments.sort_by_key(|(offset, _)| *offset);
        selected.iter().map(|((offset, length), _)| (flat_pooling && *length == 1).then(|| literal_units(&segments, *offset, *length)).flatten()).collect()
    };
    let mut pool = BTreeMap::new();
    let mut globals = Vec::new();
    let mut slots = 0;
    for (((offset, length), _), units) in selected.into_iter().zip(units) {
        // Pooled names share the `$fs_constant_string_` prefix: a runtime
        // does not export them, and call inlining reads them as constants.
        let flat = match (length, units.as_deref()) {
            (0, _) if flat_pooling => {
                let name = "$fs_constant_string_empty".to_owned();
                globals.push(Global {
                    name: name.clone(), ty: T::r#ref("$String"), mutable: false,
                    init: vec![W::ArrayNewFixed("$StringBytes".into(), 0), W::I32Const(STRING_ASCII), W::I32Const(0), W::StructNew("$String".into())],
                });
                Some(name)
            }
            (1, Some(&[unit])) if unit < 128 => {
                // A view of the character pool's backing, as fs_char_string
                // returns; no array of its own.
                let code = i32::from(unit);
                let name = format!("$fs_constant_string_ascii_{code}");
                globals.push(Global {
                    name: name.clone(), ty: T::r#ref("$String"), mutable: false,
                    init: vec![W::global_get("$fs_ascii_backing"), W::I32Const(STRING_ASCII | code), W::I32Const(1), W::StructNew("$String".into())],
                });
                Some(name)
            }
            // The empty and character primitives (at most 129) take no
            // slot; their static forms are made only where a site needs one.
            _ if slots == MAX_CONSTANTS => continue,
            _ => { slots += 1; None }
        };
        // Named by value: a separately compiled unit shares equal pools.
        pool.insert((offset, length), Pooled { flat, fixed: format!("$fs_constant_string_{offset}_{length}") });
    }
    // Only the static forms some site needs are made.
    let mut fixed = BTreeSet::new();
    for key in keys {
        let function = module.get_function_by_key_unchecked(key);
        apply(module, function, &function.body, &pool, &mut fixed);
    }
    for (offset, length) in fixed {
        let name = format!("$fs_constant_string_{offset}_{length}");
        let address = module.data_address(offset);
        globals.push(Global {
            name, ty: T::r#ref("$StaticString"), mutable: false,
            init: vec![address, W::I32Const(length), W::StructNew("$StaticString".into())],
        });
    }
    for global in globals {
        // Literals at different offsets can share a character primitive.
        if global.ty == T::r#ref("$String") && module.globals.contains_key(&global.name) { continue; }
        ensure!(!module.globals.contains_key(&global.name), "duplicate string pool");
        module.globals.insert(global.name.clone(), global);
    }
    Ok(())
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
    pool_literals(module)?;
    memory_kind(module);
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
            let counter = instance.get_global(&mut store, "offscript.allocations").unwrap();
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
                .get_global(&mut store, "offscript.allocations")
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
