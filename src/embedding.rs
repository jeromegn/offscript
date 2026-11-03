//! Capability-free runtime services for hosts with their own Wasmtime store.
//! No files, networking, shell, or credentials are exposed by this adapter.
pub struct State {
    pub(crate) dynamic: Option<Box<crate::dynamic::State>>,
    weak: std::sync::OnceLock<std::sync::Arc<crate::host::WeakDeaths>>,
    pub(crate) temporal: Option<Box<crate::temporal::Zones>>,
    pub(crate) weak_limit: usize,
    pub(crate) intl_payload: Option<ferroscript_intl_host::Payload>,
    pub(crate) lazy_profiles: Option<Vec<LazyCompilation>>,
}

/// Opt-in first-use compiler telemetry. No source or guest values are retained.
#[derive(Clone, Debug)]
pub struct LazyCompilation {
    pub function: u32,
    pub batch: u32,
    pub functions: usize,
    pub source_bytes: usize,
    pub translation_ms: f64,
    pub native_ms: f64,
    pub link_ms: f64,
    pub total_ms: f64,
    pub phases: Vec<crate::timings::Measurement>,
}
impl Default for State {
    fn default() -> Self { Self::with_weak_limit(usize::MAX) }
}
impl State {
    pub fn with_weak_limit(limit: usize) -> Self {
        Self { dynamic: None, weak: Default::default(), temporal: None, intl_payload: None, weak_limit: limit, lazy_profiles: None }
    }

    /// Disabled by default. At most 128 compilations and 256 phases per
    /// compilation are retained; disabling releases the recorded history.
    pub fn enable_lazy_profiling(&mut self, enabled: bool) {
        self.lazy_profiles = enabled.then(Vec::new);
    }

    pub fn take_lazy_profiles(&mut self) -> Vec<LazyCompilation> {
        self.lazy_profiles.as_mut().map(std::mem::take).unwrap_or_default()
    }

    pub(crate) fn weak(&self) -> &std::sync::Arc<crate::host::WeakDeaths> {
        self.weak.get_or_init(Default::default)
    }
}
pub trait Host: 'static {
    fn ferroscript(&self) -> &State;
    fn ferroscript_mut(&mut self) -> &mut State;
    /// The embedding host accounts resources and checks interruption here.
    fn runtime_charge(&mut self, bytes: usize) -> wasmtime::Result<()>;
    /// Reject source compilation before any source or module path is read.
    fn allow_dynamic(&self, _kind: crate::units::DynamicKind) -> bool { true }
    /// Embedders can keep origin-specific native code off the CLI disk cache.
    fn dynamic_disk_cache(&self) -> bool { true }
    /// A host may isolate native code generation in a killable, bounded
    /// process. The returned module must belong to the supplied engine.
    fn compile_native(&mut self, engine: &wasmtime::Engine, wasm: &[u8], full: bool) -> anyhow::Result<wasmtime::Module> {
        if full { wasmtime::Module::new(engine, wasm).map_err(|e|anyhow::anyhow!("{e:#}")) }
        else { crate::units::quick_module(engine, wasm) }
    }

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

#[cfg(test)]
mod tests {
    #[test]
    fn weak_record_quota_includes_live_and_undrained_records() {
        let state = super::State::with_weak_limit(1);
        assert!(state.weak().reserve(state.weak_limit));
        assert!(!state.weak().reserve(state.weak_limit));
        drop(crate::host::Sentinel { kind: 0, id: 42, order: 0, deaths: state.weak().clone() });
        assert!(!state.weak().reserve(state.weak_limit));
        assert_eq!(state.weak().pop_slot(), Some(42));
        assert!(state.weak().reserve(state.weak_limit));
    }
}

/// Linked page runtime services. Only use for compiler-produced runtime modules;
/// standalone untrusted Wasm apps must use `link` (no source-registry access).
pub fn link_page<T: Host>(linker: &mut wasmtime::Linker<T>) -> wasmtime::Result<()> {
    crate::javascript::link_host(linker)?;
    crate::script_sources::link(linker)?;
    crate::engines::link_host(linker)?;
    crate::temporal::link_host(linker)?;
    crate::intl::link_host(linker)
}
pub use crate::dynamic::{enable as enable_dynamic, compile_script_unit, snapshot_script_unit, snapshot_independent_script_unit, compile_script_snapshot, link_script_unit, ScriptUnit, ScriptSnapshot, ScriptCacheIdentity};
