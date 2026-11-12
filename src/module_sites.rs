//! Variable sites of module units (docs/module-variable-sites.md).
//!
//! A module's top level is a generator whose environment the runtime linker
//! and namespace objects read by name (`fs_module_environment`), so the
//! binding passes leave it, and every reference to a module-scope binding,
//! name-keyed: `get_variable`, `fs_resolve_binding`,
//! `fs_get_binding_reference` and `fs_put_binding_reference` walk the
//! scope chain and hash the name at every Scope (about 290 instructions a
//! read). Module code is strict and has no `with`: nothing adds a binding
//! between a reference and the binding it resolves to, so the binding is
//! the same number of Scopes up, at the same slot, on every execution.
//! Each such call in the module's own functions takes a 4-byte cell after
//! the unit's data and the module runtime's cached entry
//! (`dynamic::module_variable_sites`), which validates the cell against
//! the slot's metadata before using it.
use anyhow::{Result, ensure};
use tarnik_ast::{WatInstruction as W, WatModule, cursor::InstructionsCursor};

pub(crate) const CELL_BYTES: usize = 4;

fn cached(name: &str) -> Option<&'static str> {
    Some(match name {
        "$get_variable" => "$fs_module_read_at",
        "$fs_resolve_binding" => "$fs_module_resolve_at",
        "$fs_get_binding_reference" => "$fs_module_reference_get_at",
        "$fs_put_binding_reference" => "$fs_module_reference_put_at",
        _ => return None,
    })
}

/// Give the name-keyed variable operations of `functions` their cells,
/// from `start` (4-aligned) on. Returns the end of the cells.
pub(crate) fn place(module: &mut WatModule, functions: &[String], start: usize) -> Result<usize> {
    ensure!(start % 4 == 0, "module variable sites must be aligned");
    if module.get_function("fs_module_read_at").is_none() {
        return Ok(start);
    }
    let relocatable = module.unit_data_base.is_some();
    let mut next = start;
    let mut cursor = module.cursor();
    for name in functions {
        if cursor.set_current_function(name).is_err() {
            continue;
        }
        rewrite(&mut cursor, &mut next, relocatable)?;
    }
    drop(cursor);
    if relocatable {
        for address in (start..next).step_by(CELL_BYTES) {
            let _ = module.data_address(i32::try_from(address)?);
        }
    }
    ensure!(next <= i32::MAX as usize, "module variable sites exceed address space");
    Ok(next)
}

fn rewrite(cursor: &mut InstructionsCursor<'_>, next: &mut usize, relocatable: bool) -> Result<()> {
    while let Some((target, block)) = cursor.next_with(|instruction| {
        let target = match instruction { W::Call(name) => cached(name), _ => None };
        (target, instruction.is_block_type())
    }) {
        if let Some(target) = target {
            let address = if relocatable { W::global_get(format!("$fs_unit_data_{next}")) } else { W::I32Const(i32::try_from(*next)?) };
            cursor.replace_current(vec![address, W::call(target)]);
            *next += CELL_BYTES;
        }
        if block {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                rewrite(cursor, next, relocatable)?;
            }
            cursor.exit_block();
        }
    }
    Ok(())
}
