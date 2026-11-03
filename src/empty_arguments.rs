//! Share the internal fixed-length argument buffer for zero-argument calls.
//!
//! There are no elements to mutate. Observable JS `arguments` objects are
//! materialized separately, and nonempty buffers retain their fresh storage.
use anyhow::{Result, ensure};
use tarnik_ast::{
    Global, TypeDefinition, WasmType as T, WatInstruction as W, WatModule,
    cursor::InstructionsCursor,
};

const EMPTY: &str = "$fs_empty_arguments";

fn rewrite(cursor: &mut InstructionsCursor<'_>) -> usize {
    let mut sites = 0;
    while let Some(instruction) = cursor.next() {
        let position = cursor.current_position();
        let start = match &instruction {
            W::ArrayNew(name) if name == "$JSArgs" && position >= 2 => {
                let list = cursor.current_instructions_list();
                let list = list.borrow();
                (list[position - 2] == W::ref_null_any() && list[position - 1] == W::I32Const(0))
                    .then_some(position - 2)
            }
            W::ArrayNewFixed(name, 0) if name == "$JSArgs" => Some(position),
            _ => None,
        };
        if let Some(start) = start {
            cursor.replace_range(start, position, vec![W::global_get(EMPTY)]);
            cursor.set_position(start);
            sites += 1;
        }
        if instruction.is_block_type() {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                sites += rewrite(cursor);
            }
            cursor.exit_block();
        }
    }
    sites
}

pub(crate) fn validate(module: &WatModule) -> Result<()> {
    let args = module.types.iter().find_map(|definition| match definition {
        TypeDefinition::Type(name, ty) if name == "$JSArgs" => Some(ty),
        TypeDefinition::Rec(types) => types
            .iter()
            .find(|(name, _)| name == "$JSArgs")
            .map(|(_, ty)| ty),
        _ => None,
    });
    ensure!(
        matches!(args, Some(T::Array { ty, .. }) if **ty == T::Anyref),
        "empty arguments require the internal JSArgs reference-array representation"
    );
    ensure!(
        !module.globals.contains_key(EMPTY),
        "duplicate empty-arguments global"
    );
    Ok(())
}

pub(crate) fn share(module: &mut WatModule) -> Result<usize> {
    validate(module)?;
    let keys = module.function_keys();
    let mut sites = 0;
    {
        let mut cursor = module.cursor();
        for key in keys {
            cursor.set_current_function_by_key(key)?;
            sites += rewrite(&mut cursor);
        }
    }
    if sites != 0 {
        module.globals.insert(
            EMPTY.into(),
            Global {
                name: EMPTY.into(),
                ty: T::r#ref("$JSArgs"),
                mutable: false,
                init: vec![W::ArrayNewFixed("$JSArgs".into(), 0)],
            },
        );
    }
    Ok(sites)
}
