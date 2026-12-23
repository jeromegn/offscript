use anyhow::Result;
#[cfg(feature = "web-crypto")]
use offscript_crypto_host as host;

/// Install the engine's OS-backed capability before running a runtime's start
/// function. Capability-free hosts may leave the nullable callback unset.
pub fn enable<T: 'static>(
    store: &mut wasmtime::Store<T>,
    instance: wasmtime::Instance,
) -> Result<()> {
    #[cfg(feature = "web-crypto")]
    if let Some(global) = instance.get_global(&mut *store, "offscript.crypto.host") {
        if matches!(global.get(&mut *store), wasmtime::Val::FuncRef(Some(_))) {
            return Ok(());
        }
        let memory = instance
            .get_memory(&mut *store, "memory")
            .ok_or_else(|| anyhow::anyhow!("crypto requires runtime memory"))?;
        let budget = std::sync::OnceLock::new();
        let function = wasmtime::Func::wrap(
            &mut *store,
            move |caller: wasmtime::Caller<'_, T>,
                  op: i32,
                  handle: Option<wasmtime::Rooted<wasmtime::AnyRef>>,
                  a: i64,
                  b: i64,
                  c: f64| host::callback(caller, memory, op, handle, a, b, c, &budget),
        );
        global
            .set(&mut *store, wasmtime::Val::FuncRef(Some(function)))
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    }
    let _ = (store, instance);
    Ok(())
}
