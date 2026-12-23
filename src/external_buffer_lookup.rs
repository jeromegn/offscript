use wasmtime::{AsContextMut, Instance, Memory};

/// The runtime's table of accessor blocks (jawsm `EXTERNAL_TABLE`).
pub(crate) const TABLE: &str = "table/fs_external_table";

/// Resolve an external buffer's existing private accessor without keeping another
/// directory of memories or converting its bytes to a guest staging array.
pub(crate) fn backing_memory<T: 'static>(
    store: &mut impl AsContextMut<Data = T>,
    runtime: Instance,
    slot: u32,
) -> Option<Memory> {
    let table = runtime.get_cached_table(&mut *store, export_key!(TABLE))?;
    let accessor = table.get(&mut *store, u64::from(slot))?;
    let instance = accessor
        .as_func()??
        .offscript_defining_instance(&mut *store)?;
    instance.get_cached_memory(store, export_key!("backing"))
}
