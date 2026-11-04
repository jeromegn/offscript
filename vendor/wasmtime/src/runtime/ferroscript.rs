//! Ferroscript additions to the embedding API: a census of the GC heap and
//! releasing instances before their store is dropped (`store/release.rs`).

use crate::{AsContext, AsContextMut, Instance, Result, StructType, Table};
use alloc::vec::Vec;

/// Call `visit` with the value of the `i32` field `field` of every object in
/// the GC heap's active space whose type is `ty` or one of its subtypes, and
/// return `true`; return `false` without visiting anything when the
/// configured collector cannot walk its heap (the copying, mark-compact and
/// generational collectors can). Immediately after `gc` the objects visited are exactly the live
/// ones; at any other time they include garbage allocated since.
pub fn gc_heap_struct_i32_values(
    store: impl AsContext,
    ty: &StructType,
    field: usize,
    mut visit: impl FnMut(i32),
) -> Result<bool> {
    store.as_context().0.ferroscript_struct_i32_values(ty, field, &mut visit)
}

/// Release each of `instances` that nothing Wasmtime can inspect refers to,
/// first setting the elements of the `clear` tables that refer to it to null,
/// and return which were released. A released instance's code, vmctx and
/// registration are freed; its slot is reused by a later instance. Its
/// module's types stay registered in the store, since GC objects of those
/// types can outlive it.
///
/// An instance is kept when a frame of its module's code is on this store's
/// Wasm stack, when a global, a table not in `clear`, the GC heap's
/// function-reference table or a host function's trampoline refers into it,
/// when another instance of its module exists, or when it defines a memory,
/// table or tag.
///
/// # Safety
///
/// No code may still reach a released instance through anything Wasmtime
/// does not inspect: an index into a `clear` table kept in linear memory, a
/// GC object or a Wasm local, for example. The `Instance` and every `Func`,
/// `Global` or other item taken from a released instance must not be used
/// again; a later instance can reuse the `Instance`'s slot.
pub unsafe fn release_instances(
    mut store: impl AsContextMut,
    instances: &[Instance],
    clear: &[Table],
) -> Result<Vec<bool>> {
    unsafe { store.as_context_mut().0.ferroscript_release_instances(instances, clear) }
}

/// For each of `instances`, whether a frame of its module's code is on this
/// store's Wasm stack.
pub fn instances_on_stack(store: impl AsContext, instances: &[Instance]) -> Vec<bool> {
    store.as_context().0.ferroscript_instances_on_stack(instances)
}

/// Set every mutable, nullable global that `instance` defines whose type is a
/// reference to `ty` to null, and return how many there were. For globals
/// that only cache a value the code can compute again.
pub fn clear_struct_globals(
    mut store: impl AsContextMut,
    instance: Instance,
    ty: &StructType,
) -> Result<usize> {
    store.as_context_mut().0.ferroscript_clear_struct_globals(instance, ty)
}
