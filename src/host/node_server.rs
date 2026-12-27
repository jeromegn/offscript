//! Trusted Node applications served by Offscript's HTTP worker pool.
use super::{CliRunPolicy, Host};
use crate::node_compat::http_server::BetweenTurnGc;
use anyhow::{Context, Result};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use wasmtime::{Engine, Instance, Linker, Module, Store};

const MIB: u32 = 1 << 20;
const SERVER_TARGET: u8 = 65;
const SERVER_TARGET_MIN_CAPACITY: u32 = 8 * MIB;

/// Collector settings for a worker whose module graph retains a large heap.
///
/// A full collection stops the worker for time proportional to everything it
/// retains, so a server wants few of them. Between two of them the nursery's
/// survivors fill old space. The collector also compacts after 64 minor
/// collections if any host sentinel was promoted, or after only 16 once old
/// space has less room than four nurseries. More bytes per minor collection
/// and room for all 64 therefore both spread full collections out.
#[derive(Debug, PartialEq, Eq)]
struct RetainedHeapTuning {
    utilization_percent: u8,
    growth_percent: u8,
    /// `None` keeps the collector's own size (4 MiB at these capacities).
    nursery_bytes: Option<u32>,
}

impl RetainedHeapTuning {
    const MIN_OLD: u32 = 8 * MIB;
    const MIN_CAPACITY: u32 = 32 * MIB;
    const NURSERY: u32 = 6 * MIB;
    /// Allow up to 3.7 times the live set if full collections are frequent.
    const GROWTH_PERCENT: u8 = 27;
    const UTILIZATION_PERCENT: u8 = 32;
    const INITIAL_GROWTH: u8 = 36;
    const INITIAL_UTILIZATION: u8 = 42;

    /// Smaller heaps keep the ordinary growth policy and nursery size.
    fn applies(old: u32, capacity: u32) -> bool {
        old >= Self::MIN_OLD && capacity >= Self::MIN_CAPACITY
    }

    /// `live` is what a full collection after startup kept, in a heap of
    /// `capacity` bytes.
    fn new(live: u32, capacity: u32) -> Option<Self> {
        if !Self::applies(live, capacity) {
            return None;
        }
        // The larger nursery must leave the collector's four nurseries of
        // room, and two more for survivors. Without them it would compact
        // after 16 minor collections, sooner than with the default nursery.
        let expected = (u64::from(live) * 100 / u64::from(Self::GROWTH_PERCENT)).max(capacity.into());
        let room = expected - u64::from(live) - u64::from(Self::NURSERY);
        if room < 6 * u64::from(Self::NURSERY) {
            return Some(Self {
                utilization_percent: super::MARK_COMPACT_TARGET_UTILIZATION_PERCENT,
                growth_percent: super::GC_HEAP_GROWTH_TARGET_PERCENT,
                nursery_bytes: None,
            });
        }
        // Start closer to 2.8 times live. With few promoted host sentinels
        // this saves an entire live set per worker. Do not count on growth
        // until live exceeds the utilization threshold. Require space for
        // the nursery itself and at least three more for survivors.
        let initial = if u64::from(live) * 100 > u64::from(capacity) * u64::from(Self::INITIAL_UTILIZATION) {
            u64::from(live) * 100 / u64::from(Self::INITIAL_GROWTH)
        } else {
            u64::from(capacity)
        };
        let compact = initial >= u64::from(live) + 4 * u64::from(Self::NURSERY);
        Some(Self {
            utilization_percent: if compact { Self::INITIAL_UTILIZATION } else { Self::UTILIZATION_PERCENT },
            growth_percent: if compact { Self::INITIAL_GROWTH } else { Self::GROWTH_PERCENT },
            nursery_bytes: Some(Self::NURSERY),
        })
    }
}

/// The entry, runtime and linker are shared across workers. Each worker
/// evaluates the entry once in its own Store with a private module graph.
#[doc(hidden)]
pub struct NodeServerProgram {
    module: Module,
    runtime: Option<Module>,
    options: crate::JavascriptOptions,
    linker: Linker<Host>,
    policy: CliRunPolicy,
    argv: Vec<String>,
    files: Option<Arc<super::ServerFiles>>,
    pub(crate) plans: Option<Arc<crate::units::tier_up_cache::BatchPlans>>,
}

impl NodeServerProgram {
    /// Use the same module wrapper as createRequire for CommonJS entries.
    /// A bare script would have no require, __filename or __dirname.
    pub fn linked_javascript(
        path: &std::path::Path,
        options: crate::JavascriptOptions,
    ) -> Result<Vec<u8>> {
        let path = path
            .canonicalize()
            .with_context(|| format!("reading {}", path.display()))?;
        let mut source = std::fs::read_to_string(&path)?;
        if crate::modules::node_cjs::is_required_commonjs(&path, &source) {
            source = crate::modules::node_cjs::wrap_for_require(&source, &path)?;
        }
        Ok(crate::units::compile_module_source_with_options(&path, &source, options)?.wasm)
    }

    /// Prepare the output of the CLI's Node script compiler. The server
    /// grants the application the same filesystem and network access as
    /// `run --node`, except that listen() registers a worker callback.
    pub fn new(
        wasm: &[u8],
        argv: Vec<String>,
        lazy: Option<crate::lazy::LazyOptions>,
        heap: u64,
    ) -> Result<Self> {
        let engine = if lazy.is_some() {
            crate::http::prepared::tiered_server_engine(heap)?
        } else {
            crate::http::prepared::engine_with_gc_heap(Some(heap))?
        };
        let module = crate::units::cached_module(&engine, wasm)?;
        let (runtime, options) = match crate::units::runtime_id(&module) {
            Some(id) => {
                let (runtime, options) =
                    crate::units::script_runtime_module_with_hint(&engine, &id, true)?;
                anyhow::ensure!(options.node_compat, "expected a Node script runtime");
                (Some(runtime), options)
            }
            None => (None, crate::JavascriptOptions::default()),
        };
        let linker = super::linker(&engine).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        crate::preparation_memory::release();
        Ok(Self {
            module,
            runtime,
            options,
            linker,
            policy: CliRunPolicy::new(Some(true), lazy),
            argv,
            files: None,
            plans: None,
        })
    }

    /// Auto-detection selects the loader, not unrestricted Node capabilities.
    /// Restrict runtime reads to the project, including framework assets in
    /// sibling directories, and keep the listener's private key out of it.
    pub fn restrict_to_app(&mut self, input: &Path, key: Option<&Path>) -> Result<()> {
        let entry = input.canonicalize()?;
        let cwd = std::env::current_dir()?.canonicalize()?;
        let root = if entry.starts_with(&cwd)
            && cwd.parent().is_some()
            && std::env::home_dir().as_ref() != Some(&cwd)
        {
            cwd
        } else {
            entry
                .parent()
                .context("missing application directory")?
                .to_owned()
        };
        anyhow::ensure!(
            root.parent().is_some() && std::env::home_dir().as_ref() != Some(&root),
            "serve a Node app from a project directory or use --node for trusted host access"
        );
        let private_key = key
            .map(Path::canonicalize)
            .transpose()
            .context("resolving TLS private key")?;
        self.files = Some(Arc::new(super::ServerFiles { root, private_key }));
        Ok(())
    }

    // Use the exact instrumented runtime being packaged. A normal load here
    // could resolve a previously cached copy without block counters.
    #[cfg(all(feature = "probe-package-layout", not(feature = "embed-precompiled-runtimes")))]
    pub(crate) fn for_training(
        runtime: &Module,
        options: crate::JavascriptOptions,
        wasm: &[u8],
        argv: Vec<String>,
    ) -> Result<Self> {
        let engine = runtime.engine();
        Ok(Self {
            module: Module::new(engine, wasm).map_err(|e| anyhow::anyhow!("{e:#}"))?,
            runtime: Some(runtime.clone()),
            options,
            linker: super::linker(engine).map_err(|e| anyhow::anyhow!("{e:#}"))?,
            policy: CliRunPolicy::new(Some(true), None),
            argv,
            files: None,
            plans: None,
        })
    }

    #[cfg(all(feature = "probe-package-layout", not(feature = "embed-precompiled-runtimes")))]
    pub(crate) fn linker_mut(&mut self) -> &mut Linker<Host> {
        &mut self.linker
    }

    pub(crate) fn engine(&self) -> &Engine {
        self.module.engine()
    }

    pub(crate) fn instantiate(
        &self,
        address: SocketAddr,
        gc_target_percent: Option<u8>,
        encrypted: bool,
    ) -> Result<(Store<Host>, Instance, Option<BetweenTurnGc>)> {
        self.start(address, gc_target_percent, encrypted)
            .map_err(|e| anyhow::anyhow!("{e:#}"))
            .context("starting Node HTTP worker")
    }

    fn start(
        &self,
        address: SocketAddr,
        gc_target_percent: Option<u8>,
        encrypted: bool,
    ) -> wasmtime::Result<(Store<Host>, Instance, Option<BetweenTurnGc>)> {
        // Frameworks also use these values to construct public URLs and
        // self-requests. Never change the native process's environment.
        let mut env = if self.files.is_some() {
            vec![("NODE_ENV".into(), "production".into())]
        } else {
            let mut env = super::node_environment();
            env.retain(|(key, _)| !matches!(key.as_str(), "HOST" | "HOSTNAME" | "PORT"));
            env
        };
        let host = address.ip().to_string();
        env.push(("HOST".into(), host.clone()));
        env.push(("HOSTNAME".into(), host));
        env.push(("PORT".into(), address.port().to_string()));
        let mut store = Store::new(
            self.engine(),
            Host {
                stream_output: true,
                cli_io: true,
                server_files: self.files.clone(),
                module_lazy: self.policy.module_lazy.clone(),
                node_env: Some(env),
                node_cwd: std::env::current_dir()
                    .ok()
                    .and_then(|p| p.into_os_string().into_string().ok()),
                node_argv: Some(self.argv.clone()),
                ..Host::default()
            },
        );
        super::configure_gc_heap(&mut store);
        match gc_target_percent {
            Some(percent) => store.set_gc_heap_target_utilization(percent)?,
            None => store.set_gc_heap_target_utilization_above(
                SERVER_TARGET,
                SERVER_TARGET_MIN_CAPACITY as usize,
            )?,
        }
        // Allow cold module graphs time to load. The driver resets the
        // deadline for each request using the server's 10 ms epoch clock.
        store.set_epoch_deadline(30_000);
        crate::node_compat::http_server::capture(&mut store, address, encrypted);
        let (runtime, entry) = super::instantiate_script(
            &mut store,
            &self.linker,
            &self.module,
            self.runtime.as_ref(),
            self.options,
        )?;
        super::enable_script_tiering(&mut store, self.policy.tiered(), true, None)?;
        if let Some(plans) = &self.plans {
            crate::dynamic::share_node_plans(&mut store, plans);
        }
        if let Some(set) = runtime.get_cached_func(&mut store, export_key!("offscript.uncaught_fd"))
        {
            set.typed::<i32, ()>(&store)?.call(&mut store, 2)?;
        }
        let code = entry
            .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")?
            .call(&mut store, ())?;
        wasmtime::ensure!(code == 0, "Node entry returned exit code {code}");
        // Check once after loading the module graph. An oversized initial
        // reservation alone says nothing about retention, and neither does old
        // space: a growing heap extends its nursery over most of the graph.
        // Collect now, before any request waits for it, to size the heap from
        // what the application really keeps.
        let mut between_turn_gc = None;
        if gc_target_percent.is_none()
            && store.engine().get_collector() == Some(wasmtime::Collector::Generational)
        {
            let (_, _, old, capacity, _, _) = store.gc_heap_quick_stats();
            // Even short pauses matter for small replies. Collect between
            // turns when the worker is otherwise idle, independently of
            // whether the retained graph warrants a larger nursery. Leave
            // smaller heaps on the collector's own startup growth policy.
            if capacity >= SERVER_TARGET_MIN_CAPACITY {
                between_turn_gc = Some(BetweenTurnGc::new(SERVER_TARGET));
            }
            if RetainedHeapTuning::applies(old, capacity) {
                // Retain the compact startup graph between full collections.
                // Wasmtime still traces it on explicit GC, under pressure,
                // and whenever the heap contains host resource sentinels.
                store.set_gc_tail_collections(true);
                store.gc(None)?;
                let (_, _, live, capacity, _, _) = store.gc_heap_quick_stats();
                if let Some(tuning) = RetainedHeapTuning::new(live, capacity) {
                    store.set_gc_heap_target_utilization(tuning.utilization_percent)?;
                    store.set_gc_heap_growth_target(Some(tuning.growth_percent))?;
                    store.set_gc_nursery_size(tuning.nursery_bytes);
                    let mut policy = BetweenTurnGc::new(tuning.utilization_percent);
                    if tuning.growth_percent == RetainedHeapTuning::INITIAL_GROWTH
                        && tuning.nursery_bytes.is_some()
                    {
                        policy.watch_full_collections(
                            RetainedHeapTuning::GROWTH_PERCENT,
                            RetainedHeapTuning::UTILIZATION_PERCENT,
                        );
                    }
                    between_turn_gc = Some(policy);
                } else {
                    store.set_gc_tail_collections(false);
                }
            }
        }
        crate::placed_data::runtime_intact(&mut store, &runtime)
            .map_err(|e| wasmtime::format_err!("{e:#}"))?;
        Ok((store, runtime, between_turn_gc))
    }
}

#[cfg(test)]
mod tests {
    use super::{MIB, RetainedHeapTuning};

    #[test]
    fn retained_heap_tuning_leaves_room_for_its_nursery() {
        // Small heaps, and a large reservation that retains little.
        assert_eq!(RetainedHeapTuning::new(3 * MIB, 16 * MIB), None);
        assert_eq!(RetainedHeapTuning::new(3 * MIB, 256 * MIB), None);
        assert_eq!(RetainedHeapTuning::new(12 * MIB, 16 * MIB), None);

        // Too little room for a larger nursery: the ordinary policy.
        let modest = RetainedHeapTuning::new(8 * MIB, 32 * MIB).unwrap();
        assert_eq!(modest.nursery_bytes, None);
        assert_eq!(modest.utilization_percent, crate::host::MARK_COMPACT_TARGET_UTILIZATION_PERCENT);
        assert_eq!(modest.growth_percent, crate::host::GC_HEAP_GROWTH_TARGET_PERCENT);

        // A Next.js server's live set and heap after startup.
        let large = RetainedHeapTuning::new(16_970_536, 37_158_912).unwrap();
        assert_eq!(large.nursery_bytes, Some(RetainedHeapTuning::NURSERY));
        assert_eq!(large.growth_percent, RetainedHeapTuning::INITIAL_GROWTH);
        // Already under target, yet too little headroom without growth.
        let tight = RetainedHeapTuning::new(16 * MIB, 39 * MIB).unwrap();
        assert_eq!(tight.growth_percent, RetainedHeapTuning::GROWTH_PERCENT);
        assert!(large.growth_percent < large.utilization_percent, "growth must not retrigger itself");

        // Wherever the larger nursery applies, the heap can grow enough to
        // keep it, and no size overflows.
        for live in (8..=4095).map(|n| n * MIB) {
            let tuning = RetainedHeapTuning::new(live, live.max(32 * MIB)).unwrap();
            if let Some(nursery) = tuning.nursery_bytes {
                let grown = u64::from(live) * 100 / u64::from(tuning.growth_percent);
                let relaxed = u64::from(live) * 100 / u64::from(RetainedHeapTuning::GROWTH_PERCENT);
                assert!(grown - u64::from(live) >= 4 * u64::from(nursery), "{live}");
                assert!(relaxed - u64::from(live) >= 7 * u64::from(nursery), "{live}");
            }
        }
    }
}
