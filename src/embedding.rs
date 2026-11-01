//! Capability-free runtime services for hosts with their own Wasmtime store.
//! No files, networking, shell, or credentials are exposed by this adapter.
#[derive(Default)]
pub struct State {
    weak: std::sync::OnceLock<std::sync::Arc<crate::host::WeakDeaths>>,
    pub(crate) temporal: Option<Box<crate::temporal::Zones>>,
    pub(crate) intl_payload: Option<ferroscript_intl_host::Payload>,
}
impl State {
    pub(crate) fn weak(&self) -> &std::sync::Arc<crate::host::WeakDeaths> {
        self.weak.get_or_init(Default::default)
    }
}
pub trait Host: 'static {
    fn ferroscript(&self) -> &State;
    fn ferroscript_mut(&mut self) -> &mut State;
    /// The embedding host accounts resources and checks interruption here.
    fn runtime_charge(&mut self, bytes: usize) -> wasmtime::Result<()>;
}
pub fn link<T: Host>(linker: &mut wasmtime::Linker<T>) -> wasmtime::Result<()> {
    crate::javascript::link_host(linker)?;
    // App artifacts provide an isolated guest implementation. Unknown sources
    // must fall back to native-function text, never a process-global lookup.
    linker.func_wrap(
        "ferroscript:js",
        "script_source",
        |_: i32, _: i32, _: i32, _: i32, _: i32, _: i32| -> i32 { -1 },
    )?;
    crate::temporal::link_host(linker)?;
    crate::intl::link_host(linker)
}
