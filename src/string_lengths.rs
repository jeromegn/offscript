//! Cache the boxed length and the FNV-1a hash on immutable dynamic string
//! primitives. Both fields fit in the copying collector's existing 32-byte
//! String layout (a 12-byte header and five 4-byte fields). There is no global
//! cache: a length box or hash dies with its string.
use anyhow::Context as _;
use anyhow::{Result, ensure};
use tarnik_ast::{
    StructField, TypeDefinition, WasmType as T, WatInstruction as W, WatModule,
    cursor::InstructionsCursor,
};

// Raw HTTP helpers use flat instruction text. Match complete instruction/type
// tokens and preserve whitespace: later EH and allocation passes use lines.
fn raw_constructors(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut from = 0;
    for (at, _) in body.match_indices("struct.new") {
        let suffix = &body[at + "struct.new".len()..];
        if (at == 0 || body[..at].ends_with(char::is_whitespace))
            && suffix.starts_with(char::is_whitespace)
            && suffix.split_whitespace().next() == Some("$String")
        {
            out.push_str(&body[from..at]);
            out.push_str("ref.null $Number\ni32.const 0\n");
            from = at;
        }
    }
    out.push_str(&body[from..]);
    out
}

fn constructors(cursor: &mut InstructionsCursor<'_>) {
    while let Some((found, block)) = cursor.next_with(|instruction| {
        let found = match instruction {
            W::StructNew(name) if name == "$String" => Some(instruction.clone()),
            W::Identifier(body) => Some(W::Identifier(raw_constructors(body))),
            _ => None,
        };
        (found, instruction.is_block_type())
    }) {
        let at = cursor.current_position();
        match found {
            Some(instruction @ W::StructNew(_)) => {
                cursor.replace_range(
                    at,
                    at,
                    vec![W::ref_null(T::ref_null("$Number")), W::I32Const(0), instruction],
                );
                cursor.set_position(at + 2);
            }
            Some(raw) => {
                cursor.replace_range(at, at, vec![raw]);
            }
            None => {}
        }
        if block {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                constructors(cursor);
            }
            cursor.exit_block();
        }
    }
}

pub(crate) fn install(module: &mut WatModule) -> Result<()> {
    // String appears before Number in the legacy module. A typed cache adds a
    // dependency, so move this reference-free leaf type ahead of its new user.
    let number_index = module
        .types
        .iter()
        .position(|definition| {
            matches!(definition, TypeDefinition::Type(name, T::Struct(fields))
            if name == "$Number" && fields.len() == 1
                && fields[0].ty == T::F64 && !fields[0].mutable)
        })
        .ok_or_else(|| anyhow::anyhow!("missing immutable leaf Number type"))?;
    let number = module.types.remove(number_index);
    module.types.insert(0, number);
    let mut found = false;
    for definition in &mut module.types {
        let types: Vec<_> = match definition {
            TypeDefinition::Type(name, ty) => vec![(name, ty)],
            TypeDefinition::Rec(types) => types.iter_mut().map(|(n, t)| (n, t)).collect(),
        };
        for (name, ty) in types {
            if name != "$String" {
                continue;
            }
            ensure!(!found, "duplicate String type");
            found = true;
            let T::Struct(fields) = ty else {
                anyhow::bail!("String is not a struct")
            };
            ensure!(
                fields.len() == 3
                    && fields[0].name.as_deref() == Some("data")
                    && fields[0].ty == T::Anyref
                    && fields[1].name.as_deref() == Some("info")
                    && fields[1].ty == T::I32
                    && fields[2].name.as_deref() == Some("length")
                    && fields[2].ty == T::I32
                    && !fields[2].mutable,
                "String representation changed"
            );
            // `length` never changes (Wasm validation enforces it), so a
            // cached box stays valid; flattening and ownership only change
            // `data` and `info` (docs/strings.md).
            fields.push(StructField {
                name: Some("length_box".into()),
                ty: T::ref_null("$Number"),
                mutable: true,
            });
            // The units' FNV-1a hash (fs_string_hash_units), or 0 when it is
            // not known yet. Units never change, so a cached hash stays valid.
            // A true hash of 0 is simply recomputed.
            fields.push(StructField {
                name: Some("hash".into()),
                ty: T::I32,
                mutable: true,
            });
        }
    }
    ensure!(found, "missing String type");
    let keys = module.function_keys();
    {
        let mut cursor = module.cursor();
        for key in keys {
            cursor.set_current_function_by_key(key)?;
            constructors(&mut cursor);
        }
    }
    // Rewrite only the globals that construct a String. A unit's module
    // views every runtime global through an overlay; `values_mut` would copy
    // all of them into the unit and rebuild every initializer per unit.
    let string_new = W::StructNew("$String".into());
    let constructing: Vec<String> = module.globals.iter()
        .filter(|(_, global)| global.init.contains(&string_new))
        .map(|(name, _)| name.clone())
        .collect();
    for name in constructing {
        let global = module.globals.get_mut(&name).context("string global")?;
        let mut init = Vec::with_capacity(global.init.len() + 2);
        for instruction in &global.init {
            if *instruction == string_new {
                init.push(W::ref_null(T::ref_null("$Number")));
                init.push(W::I32Const(0));
            }
            init.push(instruction.clone());
        }
        global.init = init;
    }
    // A separately compiled unit links the runtime's rewritten function.
    if module.is_frozen("fs_primitive_string_length") {
        return Ok(());
    }
    let function = module.get_function_mut("fs_primitive_string_length").unwrap();
    function.add_local_exact("$fs_string", T::ref_null("$String"));
    function.add_local_exact("$fs_length_box", T::ref_null("$Number"));
    function.body.borrow_mut().clear();
    function.add_instruction(W::Identifier(crate::allocator::flat_body(
        r#"
        local.get $this ref.test (ref $String)
        if
            local.get $this ref.cast (ref $String) local.tee $fs_string
            struct.get $String $length_box local.tee $fs_length_box ref.is_null
            if
                local.get $fs_string struct.get $String $length f64.convert_i32_u
                call $new_number local.set $fs_length_box
                local.get $fs_string local.get $fs_length_box struct.set $String $length_box
            end
            local.get $fs_length_box ref.as_non_null return
        end
        local.get $this ref.test (ref $StaticString)
        if
            local.get $this ref.cast (ref $StaticString) struct.get $StaticString $length
            f64.convert_i32_u call $new_number return
        end
        f64.const 0 call $new_number
        "#,
    )));
    // Hashing a key's units dominates repeated computed-key lookups of the
    // same String (keys of an earlier enumeration, a cached template used as
    // a key): compute once per string.
    if !module.is_frozen("fs_string_hash") {
        let function = module.get_function_mut("fs_string_hash").unwrap();
        function.add_local_exact("$fs_hash", T::I32);
        function.body.borrow_mut().clear();
        function.add_instruction(W::Identifier(crate::allocator::flat_body(
            r#"
            local.get $text struct.get $String $hash local.tee $fs_hash
            if local.get $fs_hash return end
            local.get $text local.get $text call $fs_string_hash_units local.tee $fs_hash
            struct.set $String $hash
            local.get $fs_hash
            "#,
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn repeated_length_reads_allocate_one_number_and_survive_collection() {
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
            wat.insert_str(
                wat.rfind(')').unwrap(),
                r#"
    (global $test_string (mut (ref null $String)) (ref.null $String))
    (func (export "test_length") (result f64) (local $i i32) (local $value anyref)
        global.get $test_string ref.is_null
        if
            i32.const 65 i32.const 300 array.new $StringBytes
            call $create_string_from_array global.set $test_string
        end
        loop $again
            global.get $global_scope ref.as_non_null
            global.get $test_string array.new_fixed $JSArgs 0 ref.null any
            call $String_length local.set $value
            local.get $i i32.const 1 i32.add local.tee $i i32.const 1000 i32.lt_u
            br_if $again
        end
        local.get $value ref.cast (ref $Number) struct.get $Number $value
    )
            "#,
            );
            let engine = crate::host::engine(false).unwrap();
            let module =
                wasmtime::Module::new(&engine, crate::benchmark::instrument_allocations(&wat))
                    .unwrap();
            let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
            let counter = instance
                .get_global(&mut store, "ferroscript.number_allocations")
                .unwrap();
            let run = instance
                .get_typed_func::<(), f64>(&mut store, "test_length")
                .unwrap();
            let before = counter.get(&mut store).i64().unwrap();
            assert_eq!(run.call(&mut store, ()).unwrap(), 300.0);
            let first = counter.get(&mut store).i64().unwrap();
            assert_eq!(first - before, if optimize_strings { 1 } else { 1000 });
            store.gc(None).unwrap();
            assert_eq!(run.call(&mut store, ()).unwrap(), 300.0);
            assert_eq!(
                counter.get(&mut store).i64().unwrap() - first,
                if optimize_strings { 0 } else { 1000 }
            );
        }
    }

    #[test]
    fn raw_rewrite_matches_whole_tokens_and_keeps_control_flow_lines() {
        let before = "if\nstruct.new $String\nelse\nstruct.new $StringArray\nend\n";
        assert_eq!(
            super::raw_constructors(before),
            "if\nref.null $Number\ni32.const 0\nstruct.new $String\nelse\nstruct.new $StringArray\nend\n"
        );
    }

    #[test]
    fn length_cache_preserves_dynamic_utf16_strings_and_wrapper_identity() {
        let source = r#"
            function eq(a,b) { if(a!==b) throw new Error(a+' != '+b); }
            var s='';for(var i=0;i<300;i++) s+='é😀';
            var alias=s, boxed=new String(s), other=new String(s);
            eq(s.length,900);eq(alias.length,900);
            eq(String.prototype.valueOf.call(boxed).length,900);
            eq(boxed===other,false);boxed.tag=1;eq(other.tag,undefined);
            for(var j=0;j<1000;j++) eq(s.length,900);
            s+='!';eq(s.length,901);eq(alias.length,900);
            eq(String.prototype.valueOf.call(boxed).length,900);
            eq(('a'+alias+'b').length,902);eq(''.length,0);
            eq(s[0].length,1);eq(s[1].length,1);eq(s[2].length,1);
            print('string lengths ok');
        "#;
        for optimize_strings in [false, true] {
            let artifact = crate::compile_javascript_with_options(
                source,
                crate::JavascriptOptions {
                    optimize_strings,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                crate::execute_javascript(&artifact.wasm)
                    .unwrap_or_else(|e| panic!("strings={optimize_strings}: {e:#}")),
                "string lengths ok\n"
            );
        }
    }
}
