//! Fold a complete numeric prefix update of a cached module binding.
//!
//! Resolve the binding once while it holds a Number. No user-code edge can
//! intervene between this read and write. Keep the three original variable
//! sites, conversion and assignment for every other case.
use super::GUARD_TMP;
use tarnik_ast::{Signature, WasmType as T, WatFunction, WatInstruction as W, WatModule};

const TRY: &str = "$fs_update_module_number";
const MISS: &str = "$fs_update_module_slow";
const DONE: &str = "$fs_update_module_done";

pub(super) fn rewrite(out: &mut Vec<W>, boxer: &W) -> bool {
    let Some(start) = out.len().checked_sub(21) else {
        return false;
    };
    let [
        scope @ W::LocalGet(_),
        key @ (W::I32Const(_) | W::GlobalGet(_)),
        cell @ (W::I32Const(_) | W::GlobalGet(_)),
        W::Call(resolve),
        W::LocalSet(reference),
        W::LocalGet(get),
        read_key,
        W::I32Const(_) | W::GlobalGet(_),
        W::Call(read),
        W::Call(update),
        W::LocalSet(other),
        W::LocalSet(number),
        W::LocalGet(put),
        write_key,
        W::LocalGet(n1),
        W::LocalGet(r1),
        first_box,
        W::I32Const(_) | W::GlobalGet(_),
        W::Call(write),
        W::LocalGet(n2),
        W::LocalGet(r2),
    ] = &out[start..]
    else {
        return false;
    };
    if !matches!(
        resolve.as_str(),
        "$fs_module_resolve_at" | "$fs_local_module_resolve_at"
    ) || !matches!(
        read.as_str(),
        "$fs_module_reference_get_at" | "$fs_local_module_reference_get_at"
    ) || !matches!(
        write.as_str(),
        "$fs_module_reference_put_at" | "$fs_local_module_reference_put_at"
    ) || reference != get
        || reference != put
        || key != read_key
        || key != write_key
        || n1 != number
        || n2 != number
        || r1 != other
        || r2 != other
        || first_box != boxer
    {
        return false;
    }
    let delta = match update.as_str() {
        "$fs_local_fs_pair_increment_number_r_split" => 1.,
        "$fs_local_fs_pair_decrement_number_r_split" => -1.,
        _ => return false,
    };
    // The null result branches with no arguments, discarding the scope and
    // number before changing any caller local. Publish all three locals on a
    // hit so a later read of the resolved scope or split value still works.
    let fast = vec![
        scope.clone(),
        key.clone(),
        cell.clone(),
        W::F64Const(delta),
        W::call(TRY),
        W::Identifier(format!("br_on_null {MISS}")),
        W::local_set(GUARD_TMP),
        W::LocalSet(number.clone()),
        W::LocalSet(reference.clone()),
        W::ref_null_any(),
        W::LocalSet(other.clone()),
        W::br(DONE),
    ];
    let mut region = vec![W::block(MISS, Signature::default(), fast)];
    region.extend(out.drain(start..));
    region.extend([boxer.clone(), W::local_set(GUARD_TMP)]);
    out.extend([
        W::block(DONE, Signature::default(), region),
        W::local_get(GUARD_TMP),
        W::ref_null_any(),
        W::local_set(GUARD_TMP),
    ]);
    true
}

pub(super) fn install(module: &mut WatModule) {
    let mut f = WatFunction::new(&TRY[1..]);
    f.add_param("$scope", &T::r#ref("$Scope"));
    f.add_param("$name", &T::I32);
    f.add_param("$cell", &T::I32);
    f.add_param("$delta", &T::F64);
    f.add_result(T::ref_null("$Scope"));
    f.add_result(T::F64);
    f.add_result(T::Anyref);
    for (name, ty) in crate::module_sites::locals() {
        f.add_local_exact(name, ty);
    }
    f.add_local_exact("$next", T::F64);
    f.add_local_exact("$boxed", T::Anyref);
    let walk = crate::module_sites::WALK;
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "block $slow
           local.get $cell i32.load local.tee $cache i32.const 0 i32.le_s br_if $slow
           {walk}
           local.get $flags i32.const 1 i32.and br_if $slow
           local.get $value ref.test (ref $Number) i32.eqz br_if $slow
           local.get $entries ref.as_non_null local.get $slot i32.const 1 i32.shl i32.const 1 i32.add
           local.get $value ref.cast (ref $Number) struct.get $Number $value
           local.get $delta f64.add local.tee $next struct.new $Number local.tee $boxed
           array.set $EntriesArray
           local.get $current local.get $next local.get $boxed return
         end
         ref.null $Scope f64.const 0 ref.null any"
    ))));
    module.add_function(f);
}
