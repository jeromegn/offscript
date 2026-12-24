//! Process-final ownership policy used only by the standalone `run` command.
//! Library run/Store APIs never enable it from the environment.
use std::cell::Cell;
use wasmtime::{AsContext, AsContextMut, Store, StoreContext, StoreContextMut};

thread_local! {
    static EXITING: Cell<bool> = const { Cell::new(false) };
    static DIAGNOSTICS: Cell<bool> = const { Cell::new(false) };
    #[cfg(feature = "http")]
    static NODE_LISTENERS: Cell<bool> = const { Cell::new(false) };
}

/// Only the CLI guest thread may grant the listener transport to a --node
/// store. An embedder supplying process.argv never opts in implicitly.
#[doc(hidden)]
#[cfg(feature = "http")]
pub fn enable_node_listeners() { NODE_LISTENERS.set(true); }

#[cfg(feature = "http")]
pub(crate) fn node_listeners() -> bool { NODE_LISTENERS.get() }

/// Opt in only on the CLI guest thread. Both normal and fast process exit
/// use the same diagnostics. Embedders keep their existing stream behavior.
#[doc(hidden)]
pub fn enable_diagnostics() { DIAGNOSTICS.with(|enabled| enabled.set(true)); }

pub(crate) fn diagnostics() -> bool { DIAGNOSTICS.with(Cell::get) }

/// Execute the CLI command, report/flush its result, then exit the process.
/// This never returns: retained Stores cannot escape into a live embedder.
#[doc(hidden)]
pub fn run(command: impl FnOnce() -> anyhow::Result<()>) -> ! {
    EXITING.with(|active| active.set(true));
    let result = command();
    crate::load_timings::mark("command complete (process exit)");
    let mut status = 0;
    if let Err(error) = result {
        eprintln!("error: {error:#}");
        status = 1;
    }
    use std::io::Write;
    if std::io::stdout().flush().is_err() { status = 1; }
    if std::io::stderr().flush().is_err() { status = 1; }
    // Unlike _exit, this runs C atexit hooks, including jemalloc stats_print.
    // Cache writes are explicit (not Store destructors); the command has
    // returned only after its body-record publication and normal tier settle.
    std::process::exit(status)
}

pub(crate) fn retaining() -> bool { EXITING.with(Cell::get) }

/// Same Store behavior in library use; retain its Engine/Modules only at the
/// CLI's non-returning process boundary. No extra allocation or global roots.
pub(crate) struct RunStore(Option<Store<crate::host::Host>>);
impl RunStore {
    pub(crate) fn new(engine: &wasmtime::Engine, data: crate::host::Host) -> Self {
        Self(Some(Store::new(engine, data)))
    }
}
impl std::ops::Deref for RunStore {
    type Target = Store<crate::host::Host>;
    fn deref(&self) -> &Self::Target { self.0.as_ref().unwrap() }
}
impl std::ops::DerefMut for RunStore {
    fn deref_mut(&mut self) -> &mut Self::Target { self.0.as_mut().unwrap() }
}
impl AsContext for RunStore {
    type Data = crate::host::Host;
    fn as_context(&self) -> StoreContext<'_, Self::Data> { self.0.as_ref().unwrap().as_context() }
}
impl AsContextMut for RunStore {
    fn as_context_mut(&mut self) -> StoreContextMut<'_, Self::Data> { self.0.as_mut().unwrap().as_context_mut() }
}
impl Drop for RunStore {
    fn drop(&mut self) {
        if !std::thread::panicking() && EXITING.with(Cell::get) {
            let mut store = self.0.take().unwrap();
            // Preserve normal cancellation/release of bounded worker queues.
            // In-flight compiles had the same settle deadline as full teardown.
            if let Some(state) = store.data_mut().embedded.dynamic.as_mut() {
                state.stop_background_for_process_exit();
            }
            std::mem::forget(store);
        }
    }
}
