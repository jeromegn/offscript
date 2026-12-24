use super::Host;
use wasmtime::{Instance, Result, Store};

/// Deliver a `cli_io` run's outbound fetches as they complete, each followed
/// by the guest's microtask checkpoint, until none is in flight.
pub(super) fn drive_host_fetches(store: &mut Store<Host>, runtime: &Instance) -> Result<()> {
    use crate::node_compat::http_server;
    if http_server::active(store) {
        return http_server::drive(store, runtime);
    }
    let Some(http) = store.data().http.clone() else {
        return Ok(());
    };
    // Follow-up requests from promise callbacks reuse this store's transport.
    let drain = runtime
        .get_cached_func(&mut *store, export_key!("offscript.promise_drain"))
        .or_else(|| runtime.get_cached_func(&mut *store, export_key!("func/fs_promise_drain")));
    while http
        .wait_and_drain(&mut *store, None)
        .map_err(|e| wasmtime::format_err!("{e:#}"))?
        != 0
    {
        if let Some(drain) = drain {
            drain.call(&mut *store, &[], &mut [])?;
            if http_server::active(store) {
                return http_server::drive(store, runtime);
            }
        }
    }
    Ok(())
}
