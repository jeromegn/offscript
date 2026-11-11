//! Capability-free runtime services for hosts with their own Wasmtime store.
//! No files, networking, shell, or credentials are exposed by this adapter.
pub struct State {
    pub(crate) dynamic: Option<Box<crate::dynamic::State>>,
    weak: std::sync::OnceLock<std::sync::Arc<crate::host::WeakDeaths>>,
    pub(crate) temporal: Option<Box<crate::temporal::Zones>>,
    pub(crate) weak_limit: usize,
    pub(crate) intl_payload: Option<ferroscript_intl_host::Payload>,
    pub(crate) lazy_profiles: Option<Vec<LazyCompilation>>,
    pub(crate) lazy_totals: LazyTotals,
    lazy_promotion: Option<Vec<u64>>,
    /// The JavaScript frames stack traces have seen (src/stack_traces.rs).
    pub(crate) stacks: crate::stack_traces::Frames,
}

/// Aggregate first-use work since the last drain. Clocks and updates are opt-in
/// with lazy profiling; unlike detailed history these counters are not capped.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct LazyTotals {
    /// First-call interpreter bytecode requests, including cached bodies.
    pub bytecode_requests: u64,
    /// Time spent looking up or emitting interpreter bytecode.
    pub bytecode_translation_ms: f64,
    /// Remaining first-call bytecode placement and registration time.
    pub bytecode_link_ms: f64,
    pub compilations: u64,
    /// Batches requested by a bytecode function reaching its call threshold.
    pub heat_promotions: u64,
    /// Batches requested without an interpreted body (setup or source bodies).
    pub first_use_compilations: u64,
    /// First-use batches requested by source bodies, rather than setup contexts.
    pub first_use_body_compilations: u64,
    pub translations: u64,
    pub translation_cpu_ms: f64,
    pub native_cpu_ms: f64,
    pub link_cpu_ms: f64,
}

/// Opt-in first-use compiler telemetry. No source or guest values are retained.
#[derive(Clone, Debug)]
pub struct LazyCompilation {
    pub namespace: u32,
    pub script: usize,
    pub start: u32,
    pub end: u32,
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
        Self { dynamic: None, weak: Default::default(), temporal: None, intl_payload: None, weak_limit: limit, lazy_profiles: None, lazy_totals: LazyTotals::default(), lazy_promotion: None, stacks: Default::default() }
    }

    /// Disabled by default. At most 128 compilations and 256 phases per
    /// compilation are retained; disabling releases the recorded history.
    pub fn enable_lazy_profiling(&mut self, enabled: bool) {
        self.lazy_profiles = enabled.then(Vec::new);
        self.lazy_totals = LazyTotals::default();
    }

    pub fn take_lazy_totals(&mut self) -> LazyTotals { std::mem::take(&mut self.lazy_totals) }

    pub fn take_lazy_profiles(&mut self) -> Vec<LazyCompilation> {
        self.lazy_profiles.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Record successfully loaded lazy batches for promotion. Disabled by
    /// default; one bit per batch, independent of telemetry's 128-entry limit.
    /// Disabling drops the bitset. No guest values or extra Program are rooted.
    pub fn enable_lazy_promotion(&mut self, enabled: bool) {
        self.lazy_promotion = enabled.then(Vec::new);
        if let Some(state) = &mut self.dynamic {
            for script in &mut state.lazy_scripts { script.promotion = enabled.then(Vec::new); }
        }
    }

    /// Drain hints since the last call. Merge with the previous visit's hints
    /// before compiling the next visit, since eager functions no longer enter
    /// the lazy hook. The retained bitset is bounded by this realm's Program.
    pub fn take_lazy_eager_profile(&mut self) -> crate::lazy::EagerProfile {
        let Some(bits) = self.lazy_promotion.as_mut() else { return Default::default() };
        let mut profile = crate::lazy::EagerProfile::default();
        if let Some(program) = self.dynamic.as_ref().and_then(|state| state.lazy.as_ref()) {
        profile = program.eager_profile(bits.iter().enumerate().flat_map(|(word, &bits)| {
            let mut pending = bits;
            std::iter::from_fn(move || {
                if pending == 0 { return None; }
                let bit = pending.trailing_zeros();
                pending &= pending - 1;
                Some(word as u32 * 64 + bit)
            })
        }));
        bits.fill(0);
        }
        if let Some(state) = &mut self.dynamic {
            for script in &mut state.lazy_scripts {
                if let Some(bits) = &mut script.promotion {
                    let learned = script.program.eager_profile(bits.iter().enumerate().flat_map(|(word, &value)|
                        (0..64).filter(move |bit| value & (1 << bit) != 0).map(move |bit| word as u32 * 64 + bit)));
                    profile.merge(&learned.at_script(0, script.script_index));
                    bits.fill(0);
                }
            }
        }
        profile
    }

    pub(crate) fn lazy_promotion_enabled(&self) -> bool { self.lazy_promotion.is_some() }

    pub(crate) fn record_linked_lazy_batch(&mut self, base: u32, batch: u32, batches: usize) {
        if let Some(script) = self.dynamic.as_mut().and_then(|state| {
            let at = state.lazy_scripts.partition_point(|script| script.base <= base);
            at.checked_sub(1).and_then(|at| state.lazy_scripts.get_mut(at)).filter(|script| script.base == base)
        }) {
            if let Some(bits) = &mut script.promotion {
                bits.resize(batches.div_ceil(64), 0);
                bits[batch as usize / 64] |= 1 << (batch % 64);
            }
        } else { self.record_lazy_batch(batch, batches); }
    }

    pub(crate) fn record_lazy_batch(&mut self, batch: u32, batches: usize) {
        if let Some(bits) = &mut self.lazy_promotion {
            bits.resize(batches.div_ceil(64), 0);
            bits[batch as usize / 64] |= 1 << (batch % 64);
        }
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
    /// It governs eval and `Function` code only; module units have
    /// `module_cache`.
    fn dynamic_disk_cache(&self) -> bool { true }
    /// Whether module units are cached (units::module_cache): compiled
    /// native code and link records derived from fetched module source,
    /// written to Ferroscript's private cache directory
    /// (`$FERROSCRIPT_CACHE_DIR`, `$XDG_CACHE_HOME/ferroscript` or
    /// `~/.cache/ferroscript`, its `runtimes` directory) and kept in a
    /// process-wide reuse list, keyed by the module's text and the compiler
    /// configuration. Answer false for private browsing or wherever the host
    /// must control what reaches disk: module units are then compiled for
    /// each load as before, and nothing about them is written or kept.
    /// `FERROSCRIPT_MODULE_CACHE=0` turns the cache off for every host.
    fn module_cache(&self) -> bool { true }
    /// A host may isolate native code generation in a killable, bounded
    /// process. The returned module must belong to the supplied engine.
    fn compile_native(&mut self, engine: &wasmtime::Engine, wasm: &[u8], full: bool) -> anyhow::Result<wasmtime::Module> {
        if !full && !self.dynamic_disk_cache() {
            crate::units::quick_module(engine, wasm)
        } else {
            crate::units::script_module(engine, wasm, full)
        }
    }

}
/// Every runtime import of a standalone artifact (a custom target's, such as
/// Bowser's app target, docs/custom-targets.md): `ferroscript:js` Math, clock
/// and randomness through the CLI's own functions, `ferroscript:weak`,
/// Temporal, Intl, and a `script_source` that finds no text. The artifact's
/// own imports, its console among them, are the host's
/// (docs/host-contract.md, "Standalone artifacts").
pub fn link<T: Host>(linker: &mut wasmtime::Linker<T>) -> wasmtime::Result<()> {
    crate::javascript::link_host(linker)?;
    // Standalone artifacts embed their own sources or none. Unknown sources
    // must fall back to native-function text, never a process-global lookup.
    linker.func_wrap(
        "ferroscript:js",
        "script_source",
        |_: i32, _: i32, _: i32, _: i32, _: i32, _: i32| -> i32 { -1 },
    )?;
    crate::stack_traces::link_without_frames(linker)?;
    crate::temporal::link_host(linker)?;
    crate::intl::link_host(linker)
}

#[cfg(test)]
mod independent_tests;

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

    /// `link` supplies every runtime import of a standalone artifact built
    /// with the public `target` API alone, with the CLI's results: the program
    /// prints each value's bits, and the artifact's output equals the CLI
    /// host's. The target is the smallest one: the runtime preludes and the
    /// program, the host boundary with its own console, and an export that
    /// runs the scripts. Only that console is the host's.
    #[test]
    fn link_runs_target_artifacts_with_the_cli_math() {
        use crate::target::{self, Scripts};
        use wasmtime::{Caller, Linker, Module, Store};
        let source = r#"
const view = new DataView(new ArrayBuffer(8));
const bits = x => (view.setFloat64(0, x), view.getBigUint64(0).toString(16));
console.log([
    Math.exp(1.5), Math.exp(-745.1), Math.exp(709.7), Math.exp(1e-300),
    Math.pow(1.1, 7.3), Math.pow(-8, 1 / 3), Math.pow(1, Infinity), Math.pow(-0, -3),
    Math.pow(2, -1074), Math.pow(10, 308.25), Math.pow(0.5, 0.5),
    Math.hypot(3e-160, 4e-160), Math.hypot(1e300, 1e300), Math.hypot(0.1, 0.2),
    Math.hypot(-Infinity, NaN), Math.hypot(1, 1e-17),
    Math.sin(1e10), Math.cbrt(27.5), Math.log1p(1e-9), Math.atan2(-0, -1), Math.sinh(0.7),
].map(bits).join(' '), Date.now() > 0, (r => r >= 0 && r < 1)(Math.random()));
"#;
        let cli = crate::units::testing::run(source);
        const CONSOLE: &str = "embedding_test_console";
        let artifact = target::on_compiler_thread("embedding-test", |compiler| {
            let [javascript, ecmascript, iterables, collections] = target::RUNTIME_PRELUDES;
            let sources = [javascript, ecmascript, iterables, collections, source, target::DRAIN_JOBS];
            let mut translation = compiler.translate(Scripts::new(&sources))?;
            translation.install_runtime()?;
            translation.install_host_boundary(CONSOLE)?;
            let module = translation.module();
            target::add_wat_function(module, "test_run", &[], None, &[], "call $install_globals call $init");
            module.add_export("run", "func", "$test_run");
            translation.finish()
        })
        .unwrap();

        struct Embedder {
            state: super::State,
            console: Vec<u8>,
        }
        impl super::Host for Embedder {
            fn ferroscript(&self) -> &super::State {
                &self.state
            }
            fn ferroscript_mut(&mut self) -> &mut super::State {
                &mut self.state
            }
            fn runtime_charge(&mut self, _: usize) -> wasmtime::Result<()> {
                Ok(())
            }
        }
        let engine = crate::units::testing::engine();
        let module = Module::new(engine, &artifact.wasm).unwrap();
        let mut linker = Linker::new(engine);
        super::link(&mut linker).unwrap();
        linker
            .func_wrap(
                CONSOLE,
                "fd_write",
                |mut caller: Caller<'_, Embedder>, _fd: i32, iovs: i32, count: i32, _written: i32| -> wasmtime::Result<i32> {
                    let memory = caller.get_export("memory").and_then(|export| export.into_memory()).unwrap();
                    let (data, embedder) = memory.data_and_store_mut(&mut caller);
                    let word = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
                    for vector in 0..count as usize {
                        let at = iovs as usize + vector * 8;
                        embedder.console.extend_from_slice(&data[word(at)..][..word(at + 4)]);
                    }
                    Ok(0)
                },
            )
            .unwrap();
        // No WASI is left: every import but the console is a runtime import.
        let runtime: Vec<_> = module
            .imports()
            .filter(|import| import.module() != CONSOLE)
            .map(|import| format!("{} {}", import.module(), import.name()))
            .collect();
        assert!(runtime.iter().all(|import| import.starts_with("ferroscript:")), "{runtime:?}");
        for import in ["exp", "pow", "hypot", "now", "random"] {
            assert!(runtime.contains(&format!("ferroscript:js {import}")), "{runtime:?}");
        }
        for wasi in ["_start", "main_loop", "wasi:cli/run@0.2.1#run"] {
            assert!(module.get_export(wasi).is_none(), "{wasi}");
        }
        let mut store = Store::new(engine, Embedder { state: super::State::default(), console: Vec::new() });
        crate::configure_gc_heap(&mut store);
        let instance = linker.instantiate(&mut store, &module).unwrap();
        let run = instance.get_typed_func::<(), ()>(&mut store, "run").unwrap();
        run.call(&mut store, ()).unwrap();
        let output = String::from_utf8(store.data().console.clone()).unwrap();
        assert_eq!(output, cli);
        assert!(output.ends_with(" true true\n"), "{output}");
    }
}

/// Linked page runtime services. Only use for compiler-produced runtime modules;
/// standalone untrusted Wasm apps must use `link` (no source-registry access).
pub fn link_page<T: Host>(linker: &mut wasmtime::Linker<T>) -> wasmtime::Result<()> {
    crate::javascript::link_host(linker)?;
    crate::script_sources::link(linker)?;
    crate::stack_traces::link(linker)?;
    crate::engines::link_host(linker)?;
    crate::temporal::link_host(linker)?;
    crate::intl::link_host(linker)
}
pub use crate::dynamic::{compile_lazy_script_snapshot_layout, compile_lazy_script_unit, compile_lazy_script_snapshot, snapshot_lazy_script_unit,
    snapshot_independent_lazy_script_unit, link_lazy_script_unit, LazyScriptUnit, LazyScriptSnapshot};
/// ArrayBuffers over another module's memory, for a host's `WebAssembly.Memory`.
pub use crate::external_buffers::{ExternalMemory, detach_external_buffer};
pub use crate::dynamic::{enable as enable_dynamic, compile_script_unit, snapshot_script_unit, snapshot_independent_script_unit, compile_script_snapshot, link_script_unit, ScriptUnit, ScriptSnapshot, ScriptCacheIdentity};

#[cfg(test)]
mod lazy_promotion_tests {
    #[test]
    fn promotion_bits_are_opt_in_bounded_and_not_telemetry_capped() {
        let mut state = super::State::default();
        state.record_lazy_batch(129, 130);
        assert!(state.lazy_promotion.is_none());
        state.enable_lazy_promotion(true);
        for batch in 0..130 { state.record_lazy_batch(batch, 130); }
        let bits = state.lazy_promotion.as_ref().unwrap().clone();
        assert_eq!(bits.len(), 3);
        assert_eq!(bits.iter().map(|bits| bits.count_ones()).sum::<u32>(), 130);
        state.record_lazy_batch(0, 130);
        assert_eq!(state.lazy_promotion.as_ref().unwrap(), &bits);
        state.enable_lazy_promotion(false);
        assert!(state.lazy_promotion.is_none());
        assert!(state.take_lazy_eager_profile().is_empty());
    }
}

/// Host-owned background compilation of hot interpreted functions.
pub use crate::dynamic::{enable_background_tier_up, take_tier_up_requests, install_tier_up, cancel_tier_up,
    TierUpRequest, TierUpTicket, CompiledTierUp, TierUpTotals, take_tier_up_totals,
    enable_background_tier_up_workers, poll_tier_up, finish_tier_up};
