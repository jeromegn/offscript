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
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W, WatModule, cursor::InstructionsCursor};

pub(crate) const CELL_BYTES: usize = 4;

/// The locals `WALK` uses.
pub(crate) fn locals() -> [(&'static str, T); 9] {
    [("$cache", T::I32), ("$hops", T::I32), ("$slot", T::I32), ("$flags", T::I32),
        ("$uninitialized", T::I32), ("$current", T::ref_null("$Scope")), ("$entries", T::ref_null("$EntriesArray")),
        ("$meta", T::Anyref), ("$value", T::Anyref)]
}

/// From `$scope` and a cell word in `$cache` (`(hops + 1) << 16 | slot`):
/// the binding's Scope in `$current`, its slot in `$slot`, its metadata
/// flags in `$flags`, its value in `$value`, and whether it is
/// uninitialized in `$uninitialized`; a branch to `$slow` when the cell
/// does not describe a binding of `$name`.
pub(crate) const WALK: &str = "local.get $scope local.set $current
         local.get $cache i32.const 16 i32.shr_u i32.const 1 i32.sub local.set $hops
         block $found loop $up
           local.get $hops i32.eqz br_if $found
           local.get $current ref.as_non_null struct.get $Scope $parent local.tee $current ref.is_null br_if $slow
           local.get $hops i32.const 1 i32.sub local.set $hops br $up
         end end
         local.get $current global.get $global_scope ref.eq br_if $slow
         local.get $cache i32.const 65535 i32.and local.tee $slot
         local.get $current ref.as_non_null struct.get $Scope $size i32.ge_u br_if $slow
         local.get $current ref.as_non_null struct.get $Scope $entries local.tee $entries
         local.get $slot i32.const 1 i32.shl array.get $EntriesArray local.tee $meta
         ref.test (ref i31) i32.eqz br_if $slow
         local.get $meta ref.cast (ref i31) i31.get_u local.tee $flags i32.const 5 i32.shr_u local.get $name i32.ne br_if $slow
         local.get $entries ref.as_non_null local.get $slot i32.const 1 i32.shl i32.const 1 i32.add array.get $EntriesArray local.set $value
         local.get $value ref.test (ref i31)
         if local.get $value ref.cast (ref i31) i31.get_u i32.const 4 i32.eq local.set $uninitialized end";

/// The unit's own entries for the hits, which Wasmtime can inline into
/// the sites (a unit's call into the runtime is never inlined): each
/// tail-calls the runtime's entry on anything else.
fn local_entries(module: &mut WatModule, used: [bool; 2]) {
    let entry = |name: &str, params: &[(&str, T)], result: Option<T>, extra: &[(&str, T)], pre: &str, hit: &str, miss: &str| {
        let mut function = WatFunction::new(name);
        for (param, ty) in params { function.add_param(*param, ty); }
        if let Some(result) = result { function.add_result(result); }
        for (local, ty) in locals().iter().chain(extra) { function.add_local_exact(*local, ty.clone()); }
        function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "block $slow
               {pre}
               local.get $cell i32.load local.tee $cache i32.const 0 i32.le_s br_if $slow
               {WALK}
               local.get $uninitialized br_if $slow
               {hit}
             end
             {miss}"))));
        function
    };
    if used[0] {
        module.add_function(entry(&LOCAL_READ[1..], &[("$scope", T::r#ref("$Scope")), ("$name", T::I32), ("$cell", T::I32)], Some(T::Anyref), &[],
            "",
            "local.get $value ref.test (ref $ModuleImport) br_if $slow local.get $value return",
            "local.get $scope local.get $name local.get $cell return_call $fs_module_read_at"));
    }
    if used[1] {
        module.add_function(entry(&LOCAL_PUT[1..], &[("$reference", T::ref_null("$Scope")), ("$name", T::I32), ("$store", T::Anyref), ("$cell", T::I32)], None,
            &[("$scope", T::ref_null("$Scope"))],
            "local.get $reference ref.is_null br_if $slow local.get $reference local.set $scope",
            "local.get $flags i32.const 1 i32.and br_if $slow
             local.get $value ref.test (ref $ModuleImport) br_if $slow
             local.get $entries ref.as_non_null local.get $slot i32.const 1 i32.shl i32.const 1 i32.add local.get $store array.set $EntriesArray
             return",
            "local.get $reference local.get $name local.get $store local.get $cell return_call $fs_module_reference_put_at"));
    }
}

const LOCAL_READ: &str = "$fs_local_module_read_at";
const LOCAL_PUT: &str = "$fs_local_module_reference_put_at";

fn cached(name: &str) -> Option<&'static str> {
    Some(match name {
        "$get_variable" => LOCAL_READ,
        "$fs_resolve_binding" => "$fs_module_resolve_at",
        "$fs_get_binding_reference" => "$fs_module_reference_get_at",
        "$fs_put_binding_reference" => LOCAL_PUT,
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
    let mut used = [false; 2];
    let mut cursor = module.cursor();
    for name in functions {
        if cursor.set_current_function(name).is_err() {
            continue;
        }
        rewrite(&mut cursor, &mut next, relocatable, &mut used)?;
    }
    drop(cursor);
    local_entries(module, used);
    if relocatable {
        for address in (start..next).step_by(CELL_BYTES) {
            let _ = module.data_address(i32::try_from(address)?);
        }
    }
    ensure!(next <= i32::MAX as usize, "module variable sites exceed address space");
    Ok(next)
}

fn rewrite(cursor: &mut InstructionsCursor<'_>, next: &mut usize, relocatable: bool, used: &mut [bool; 2]) -> Result<()> {
    while let Some((target, block)) = cursor.next_with(|instruction| {
        let target = match instruction { W::Call(name) => cached(name), _ => None };
        (target, instruction.is_block_type())
    }) {
        if let Some(target) = target {
            used[0] |= target == LOCAL_READ;
            used[1] |= target == LOCAL_PUT;
            let address = if relocatable { W::global_get(format!("$fs_unit_data_{next}")) } else { W::I32Const(i32::try_from(*next)?) };
            cursor.replace_current(vec![address, W::call(target)]);
            *next += CELL_BYTES;
        }
        if block {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                rewrite(cursor, next, relocatable, used)?;
            }
            cursor.exit_block();
        }
    }
    Ok(())
}
