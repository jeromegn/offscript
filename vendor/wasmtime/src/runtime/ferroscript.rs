//! Ferroscript additions to the embedding API: a census of the GC heap and
//! releasing instances before their store is dropped (`store/release.rs`).

use crate::{AsContext, AsContextMut, Instance, Result, StructType, Table};
use alloc::{vec::Vec,string::String};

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
/// module registration stays until its last instance retires. Its types stay
/// registered in the store, since GC objects of those
/// types can outlive it.
///
/// An instance is kept when a frame of its module's code is on this store's
/// Wasm stack, when a global, a table not in `clear`, the GC heap's
/// function-reference table or a host function's trampoline refers into it,
/// or when it defines a memory,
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

/// Make explicitly disposable instance globals non-owning at collection points.
/// Each entry is a Wasm global index: `None` clears a nullable GC reference;
/// `Some(value)` resets an i32 validity word. Neither operation runs guest code.
/// References loaded before collection are preserved by ordinary stack maps.
/// The group belongs to the instance and is removed when it is released.
/// Register only caches that recompute their values after these resets.
pub fn register_gc_cache_globals(mut store: impl AsContextMut, instance: Instance,
    globals: &[(u32, Option<i32>)]) -> Result<()> {
    store.as_context_mut().0.ferroscript_register_gc_cache_globals(instance, globals)
}

/// Current retained native-instance payloads, for memory diagnostics. Counts
/// image mappings once, and excludes allocator bookkeeping and engine types.
#[derive(Clone, Debug, Default)]
pub struct InstanceRetentionStatistics {
    /// Real module instances, excluding host dummies and released slots.
    pub instances: usize,
    /// Instance header plus vmctx allocations; excludes allocator overhead.
    pub instance_allocation_bytes: usize,
    /// Host-created globals, including scalar unit-import contexts.
    pub host_globals: usize,
    /// Host global context payload bytes, excluding vector capacity/allocator overhead.
    pub host_global_bytes: usize,
    /// Distinct native image mapping sizes, including code and data.
    pub native_image_bytes: usize,
    /// Distinct native text section bytes.
    pub native_text_bytes: usize,
    /// Instances with registered disposable cache globals.
    pub cache_groups: usize,
    /// Registered cache globals and validity words.
    pub cache_entries: usize,
    /// Backing capacity of cache entry vectors; excludes map buckets.
    pub cache_entry_capacity_bytes: usize,
}
/// Snapshot retained native-instance payloads without collecting or executing guest code.
pub fn instance_retention_statistics(store: impl AsContext) -> InstanceRetentionStatistics {
    store.as_context().0.ferroscript_instance_retention_statistics()
}

/// Clear a disposable cache array's nullable GC elements before collection.
/// Named globals must be owned array exports of `instance`. Existing cache
/// hits must treat an empty element as a miss, or supply an optional mutable
/// i32 epoch export which is incremented (skipping zero). No guest code runs.
pub fn register_gc_cache_arrays(mut store:impl AsContextMut,instance:Instance,names:&[(&str,Option<&str>)])->Result<()> {
    store.as_context_mut().0.ferroscript_register_gc_cache_arrays(instance,names)
}

/// Snapshot shortest strong paths from collector roots to a concrete GC type.
/// May be called from a host import to include that caller's Wasm stack roots.
/// Module/global names are optional diagnostic labels; no guest code runs.
pub fn gc_retaining_paths(mut store:impl AsContextMut,type_id:u32,names:&[(crate::Module,Vec<String>)])->Result<Vec<String>> {
    store.as_context_mut().0.ferroscript_retaining_paths(type_id,names)
}

/// Register every mutable nullable global of `ty` owned by `instance` as a
/// disposable GC cache. Only use types whose globals are entirely caches.
pub fn register_struct_gc_caches(mut store:impl AsContextMut,instance:Instance,ty:&StructType)->Result<usize>{
    store.as_context_mut().0.ferroscript_register_struct_gc_caches(instance,ty)
}
