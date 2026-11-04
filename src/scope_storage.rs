//! Pack common binding names/flags into i31 immediates; mutable values stay in
//! the owning environment. Large/unusual metadata keeps a lossless GC fallback.
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use tarnik_ast::{
    Global, InstructionsList, WasmType as T, WatInstruction as W, WatModule,
    cursor::InstructionsCursor,
};

const PREFIX: &str = "$fs_binding_metadata_";

pub(crate) fn reference(module: &mut WatModule, key: i32, flags: i32) -> InstructionsList {
    if module.unit_data_base.is_some_and(|base|key>=0 && key as usize>=base && (key as usize)<module.data_offset) {
        let name=format!("{PREFIX}{key}_{flags}");
        if !module.globals.contains_key(name.as_str()) {
            let _=module.data_address(key);
            module.globals.insert(name.clone().into(),Global{name:name.clone().into(),ty:T::Anyref,mutable:true,init:vec![W::ref_null_any()]});
            module.unit_initializers.extend([W::global_get(format!("$fs_unit_data_{key}")),W::i32_const(flags),W::call("$fs_binding_metadata"),W::global_set(&name)]);
        }
        return vec![W::global_get(name)];
    }
    if (0..=0x03ff_ffff).contains(&key) && (0..=31).contains(&flags) {
        return vec![W::I32Const((key << 5) | flags), W::RefI31];
    }
    let name = format!("{PREFIX}{key}_{flags}");
    module
        .globals
        .entry(name.clone().into())
        .or_insert_with(|| Global {
            name: name.clone().into(),
            ty: T::r#ref("$BindingMetadata"),
            mutable: false,
            init: vec![
                W::I32Const(flags),
                W::I32Const(key),
                W::StructNew("$BindingMetadata".into()),
            ],
        });
    vec![W::global_get(name)]
}

pub(crate) fn constants(module: &WatModule) -> BTreeMap<String, i32> {
    module
        .globals
        .iter()
        .filter_map(|(name, g)| match g.init.as_slice() {
            [W::I32Const(value)] if !g.mutable => Some((name.to_string(), *value)),
            _ => None,
        })
        .collect()
}

fn pair(args: &[InstructionsList], constants: &BTreeMap<String, i32>) -> Option<(i32, i32)> {
    let value = |arg: &InstructionsList| match arg.as_slice() {
        [W::I32Const(n)] => Some(*n),
        [W::GlobalGet(name)] => constants.get(name.as_str()).copied(),
        _ => None,
    };
    Some((value(args.get(1)?)?, value(args.get(3)?)?))
}

fn walk(
    cursor: &mut InstructionsCursor<'_>,
    constants: &BTreeMap<String, i32>,
    pairs: &mut BTreeSet<(i32, i32)>,
    references: Option<&BTreeMap<(i32, i32), InstructionsList>>,
) {
    while let Some(instruction) = cursor.next() {
        if instruction == W::call("$declare_variable") {
            let args = cursor.get_call_arguments().unwrap();
            if let Some((key, flags)) = pair(&args, constants) {
                pairs.insert((key, flags));
                if let Some(references) = references {
                    // The original four arguments remain on the stack, in their
                    // original evaluation order. Only immutable metadata is added.
                    let mut code = references[&(key, flags)].clone();
                    code.push(W::call("$fs_declare_binding"));
                    cursor.replace_current(code);
                }
            }
        }
        if instruction.is_block_type() {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                walk(cursor, constants, pairs, references);
            }
            cursor.exit_block();
        }
    }
}

pub(crate) fn pool_declarations(module: &mut WatModule) -> Result<()> {
    let constants = constants(module);
    let keys = module.function_keys();
    let mut pairs = BTreeSet::new();
    {
        let mut cursor = module.cursor();
        for key in &keys {
            cursor.set_current_function_by_key(*key)?;
            walk(&mut cursor, &constants, &mut pairs, None);
        }
    }
    let references = pairs
        .iter()
        .map(|&(key, flags)| ((key, flags), reference(module, key, flags)))
        .collect();
    let mut cursor = module.cursor();
    for key in keys {
        cursor.set_current_function_by_key(key)?;
        walk(&mut cursor, &constants, &mut pairs, Some(&references));
    }
    Ok(())
}

/// The emitter's generic i31-to-i32 conversion is signed. Explicit unsigned
/// decoding lets the compiler fold the payload shifts without a sign mask.
pub(crate) fn install_decoder(module: &mut WatModule) {
    let f = module.get_function_mut("fs_binding_key").unwrap();
    f.body.borrow_mut().clear();
    f.add_instruction(W::Identifier(crate::allocator::flat_body(
        r#"
        local.get $metadata ref.test (ref i31)
        if (result i32)
            local.get $metadata ref.cast (ref i31) i31.get_u i32.const 5 i32.shr_u
        else
            local.get $metadata ref.cast (ref $BindingMetadata) struct.get $BindingMetadata $key
        end
    "#,
    )));
}

#[cfg(test)]
mod tests {
    #[test]
    fn metadata_round_trips_boundaries_without_allocating_for_inline_values() {
        let artifact = crate::compile_javascript("").unwrap();
        let mut wat = artifact.wat;
        wat.insert_str(wat.rfind(')').unwrap(), r#"
            (func (export "metadata") (param $key i32) (param $flags i32) (result i32) (local $meta anyref)
                local.get $key local.get $flags call $fs_binding_metadata local.set $meta
                local.get $meta call $fs_binding_key local.get $key i32.ne if unreachable end
                local.get $meta call $fs_binding_flags local.get $flags i32.ne if unreachable end
                local.get $meta ref.test (ref i31)
            )
        "#);
        let engine = crate::host::engine(false).unwrap();
        let module =
            wasmtime::Module::new(&engine, crate::benchmark::instrument_allocations(&wat)).unwrap();
        let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
        let run = instance
            .get_typed_func::<(i32, i32), i32>(&mut store, "metadata")
            .unwrap();
        let counter = instance
            .get_global(&mut store, "ferroscript.allocations")
            .unwrap();
        for key in [
            0,
            1,
            1 << 25,
            0x03ff_ffff,
            0x0400_0000,
            i32::MAX,
            -1,
            i32::MIN,
        ] {
            for flags in [0, 1, 4, 31, 32, -1, i32::MAX, i32::MIN] {
                let inline = (0..=0x03ff_ffff).contains(&key) && (0..=31).contains(&flags);
                let before = counter.get(&mut store).i64().unwrap();
                assert_eq!(
                    run.call(&mut store, (key, flags)).unwrap(),
                    i32::from(inline)
                );
                assert_eq!(
                    counter.get(&mut store).i64().unwrap() - before,
                    i64::from(!inline)
                );
                store.gc(None).unwrap();
            }
        }
    }

    #[test]
    fn shared_metadata_removes_per_binding_objects_and_owners_survive_growth() {
        let artifact = crate::compile_javascript("").unwrap();
        let mut sizes = Vec::new();
        for shared in [false, true] {
            let mut wat = artifact.wat.clone();
            wat.insert_str(wat.rfind(')').unwrap(), &format!(r#"
                (global $held_scopes (mut (ref null $AnyrefArray)) (ref.null $AnyrefArray))
                (func (export "populate") (local $i i32) (local $key i32)
                    (local $scope (ref $Scope))
                    ref.null any i32.const 1000 array.new $AnyrefArray global.set $held_scopes
                    loop $next
                        ref.null $Scope call $new_scope local.set $scope
                        i32.const 1 local.set $key
                        loop $binding
                            local.get $scope local.get $key local.get $key ref.i31 i32.const 4
                            {metadata}
                            call $fs_declare_binding
                            local.get $key i32.const 1 i32.add local.tee $key i32.const 5 i32.lt_u br_if $binding
                        end
                        global.get $held_scopes local.get $i local.get $scope array.set $AnyrefArray
                        local.get $i i32.const 1 i32.add local.tee $i i32.const 1000 i32.lt_u br_if $next
                    end
                )
                (func (export "grow") (local $key i32) (local $scope (ref $Scope))
                    global.get $held_scopes i32.const 0 array.get $AnyrefArray ref.cast (ref $Scope) local.set $scope
                    i32.const 5 local.set $key
                    loop $more
                        local.get $scope local.get $key local.get $key ref.i31 i32.const 4 call $declare_variable
                        local.get $key i32.const 1 i32.add local.tee $key i32.const 100 i32.lt_u br_if $more
                    end
                    local.get $scope i32.const 2 i32.const 77 ref.i31 call $assign_variable
                    local.get $scope i32.const 1 call $delete_variable
                )
                (func (export "verify") (local $i i32) (local $scope (ref $Scope))
                    global.get $held_scopes i32.const 0 array.get $AnyrefArray ref.cast (ref $Scope) local.set $scope
                    local.get $scope i32.const 1 call $variablemap_get i32.const -1 i32.ne if unreachable end
                    local.get $scope i32.const 2 call $get_variable ref.cast (ref i31) i31.get_u i32.const 77 i32.ne if unreachable end
                    local.get $scope i32.const 99 call $get_variable ref.cast (ref i31) i31.get_u i32.const 99 i32.ne if unreachable end
                    i32.const 1 local.set $i
                    loop $others
                        global.get $held_scopes local.get $i array.get $AnyrefArray ref.cast (ref $Scope)
                        i32.const 2 call $get_variable ref.cast (ref i31) i31.get_u i32.const 2 i32.ne if unreachable end
                        local.get $i i32.const 1 i32.add local.tee $i i32.const 1000 i32.lt_u br_if $others
                    end
                )
            "#, metadata=if shared {"local.get $key i32.const 5 i32.shl i32.const 4 i32.or ref.i31"} else {"i32.const 4 local.get $key struct.new $BindingMetadata"}));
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
            sizes.push(store.gc_heap_allocated_bytes() - before);
            instance
                .get_typed_func::<(), ()>(&mut store, "grow")
                .unwrap()
                .call(&mut store, ())
                .unwrap();
            store.gc(None).unwrap();
            instance
                .get_typed_func::<(), ()>(&mut store, "verify")
                .unwrap()
                .call(&mut store, ())
                .unwrap();
        }
        eprintln!("1000 four-binding scopes, dynamic metadata vs shared: {sizes:?}");
        // A BindingMetadata struct (two i32 fields) is 24 bytes.
        assert_eq!(sizes[0] - sizes[1], 4000 * 24);
    }
}
