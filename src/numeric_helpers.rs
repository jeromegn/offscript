//! Inline tiny numeric helpers while preserving fresh boxed values.
//!
//! This removes call boundaries, not allocations or dynamic type checks. It
//! intentionally does not mutate existing Number boxes: primitive values may
//! share a box through aliases, arrays, captured bindings, or postfix results.
//! A later pass may pool immutable literal boxes after numeric lowering.
use anyhow::{Result, ensure};
use tarnik_ast::{WasmType as T, WatInstruction as W, WatModule, cursor::InstructionsCursor};

#[derive(Default, Debug)]
pub(crate) struct Stats {
    pub constructors: usize,
    pub updates: usize,
}

fn rewrite(cursor: &mut InstructionsCursor<'_>, temp: &mut Option<tarnik_ast::Name>, stats: &mut Stats) {
    while let Some(instruction) = cursor.next() {
        if let W::Call(name) = &instruction {
            if name == "$new_number" {
                cursor.replace_current(vec![W::StructNew("$Number".into())]);
                stats.constructors += 1;
            } else if name == "$increment_number" || name == "$decrement_number" {
                let temp = temp.get_or_insert_with(|| {
                    cursor
                        .current_function_mut()
                        .add_local("$fs_numeric_update", T::Anyref)
                });
                cursor.replace_current(vec![
                    W::local_tee(&*temp),
                    W::ref_test(T::r#ref("$Number")),
                    W::r#if(
                        vec![
                            W::local_get(&*temp),
                            W::ref_cast(T::r#ref("$Number")),
                            W::struct_get("$Number", "$value"),
                            W::F64Const(1.0),
                            if name == "$increment_number" {
                                W::F64Add
                            } else {
                                W::F64Sub
                            },
                            W::StructNew("$Number".into()),
                            W::local_set(&*temp),
                        ],
                        Some(vec![
                            W::local_get(&*temp),
                            W::call(name),
                            W::local_set(&*temp),
                        ]),
                    ),
                    W::local_get(&*temp),
                ]);
                stats.updates += 1;
            }
        }
        // Visit only the original blocks. The inserted slow-path update call
        // must remain a call, rather than recursively expanding itself.
        if instruction.is_block_type() {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                rewrite(cursor, temp, stats);
            }
            cursor.exit_block();
        }
    }
}

pub(crate) fn validate(module: &WatModule) -> Result<()> {
    let constructor = module.get_function("new_number").unwrap();
    // Fail visibly if the runtime constructor ever acquires other semantics.
    ensure!(
        *constructor.body.borrow()
            == vec![
                W::local_get("$number"),
                W::StructNew("$Number".into()),
                W::Return,
            ],
        "numeric inlining requires new_number to be a plain fresh allocation"
    );
    Ok(())
}

pub(crate) fn inline(module: &mut WatModule) -> Result<Stats> {
    validate(module)?;
    let keys = module.function_keys();
    let mut cursor = module.cursor();
    let mut stats = Stats::default();
    for key in keys {
        cursor.set_current_function_by_key(key)?;
        rewrite(&mut cursor, &mut None, &mut stats);
    }
    Ok(stats)
}
