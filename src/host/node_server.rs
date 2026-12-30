//! Trusted Node applications served by Offscript's HTTP worker pool.
use super::{CliRunPolicy, Host};
use crate::node_compat::http_server::{self, BetweenTurnGc};
use anyhow::{Context, Result, ensure};
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wasmtime::{Engine, Instance, Linker, Module, Store};

const MIB: u32 = 1 << 20;
const SERVER_TARGET: u8 = 65;
const SERVER_TARGET_MIN_CAPACITY: u32 = 8 * MIB;
const DEFAULT_TRAIN_ROUNDS: usize = 32;
const SERVER_RECORDING_BYTES: usize = 64 << 20;
#[cfg(unix)]
const SERVER_PGO_CACHE_LIMIT: u64 = 64 << 20;
const HOT_BLOCK_THRESHOLD: u32 = 32;
const TRAIN_ADDRESS: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 3000);
const TRAIN_PEER: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 50000);
const TRAIN_LIMIT: Duration = Duration::from_secs(300);

/// Pressure relief for lean servers (such as bundled Node apps) whose startup
/// live set stays below `RetainedHeapTuning::MIN_OLD` in a 16 MiB initial heap.
///
/// With a 4 MiB nursery and ~2.5-7 MiB live old space in a 16 MiB heap, old
/// space has less than four nurseries of room, so Wasmtime's host-sentinel
/// policy compacts the heap every 16 minor collections forever without growing.
/// Watching for repeated short full-GC intervals keeps startup/idle heaps
/// compact while letting busy servers grow once to >= 4 nurseries of old-space
/// headroom (shifting compaction cadence from 16 to 64 minor collections).
#[derive(Debug, PartialEq, Eq)]
struct LeanHeapPressure {
    growth_percent: u8,
    utilization_percent: u8,
}

impl LeanHeapPressure {
    const MIN_LIVE: u32 = 2 * MIB;

    fn new(live: u32, nursery: u32, capacity: u32) -> Option<Self> {
        if live < Self::MIN_LIVE
            || nursery == 0
            || capacity < SERVER_TARGET_MIN_CAPACITY
            || RetainedHeapTuning::applies(live, capacity)
        {
            return None;
        }
        let room = capacity.saturating_sub(live).saturating_sub(nursery);
        if room >= nursery.saturating_mul(4) {
            return None;
        }
        let desired = u64::from(live)
            .saturating_add(u64::from(nursery).saturating_mul(5))
            .saturating_add(u64::from(nursery / 2));
        let growth = ((u64::from(live) * 100) / desired)
            .clamp(5, u64::from(SERVER_TARGET) - 2) as u8;
        let cur_pct = (u64::from(live) * 100) / u64::from(capacity);
        let max_trigger = if u64::from(live) * 100 > u64::from(capacity) * cur_pct {
            cur_pct
        } else {
            cur_pct.saturating_sub(1)
        };
        let utilization = max_trigger.min(u64::from(SERVER_TARGET) - 1) as u8;
        if utilization <= growth {
            return None;
        }
        Some(Self {
            growth_percent: growth,
            utilization_percent: utilization,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TrainStep {
    method: String,
    path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ServerTrainConfig {
    steps: Vec<TrainStep>,
    headers: BTreeMap<String, String>,
    rounds: usize,
}

fn parse_train_paths(raw: &str) -> Result<Vec<TrainStep>> {
    let mut steps = Vec::new();
    for item in raw.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let (method, path) = match item.split_once(char::is_whitespace) {
            Some((method, rest)) => (method.trim().to_ascii_uppercase(), rest.trim()),
            None => ("GET".to_owned(), item),
        };
        ensure!(
            !method.is_empty() && method.is_ascii() && method.bytes().all(|b| b.is_ascii_alphabetic()),
            "invalid HTTP method in OFFSCRIPT_SERVER_TRAIN_PATHS: '{item}'"
        );
        ensure!(
            path.starts_with('/') && !path.bytes().any(|b| b == b'\r' || b == b'\n' || b == b' '),
            "training request path must start with '/' and contain no whitespace: '{path}'"
        );
        steps.push(TrainStep {
            method,
            path: path.to_owned(),
        });
    }
    ensure!(!steps.is_empty(), "OFFSCRIPT_SERVER_TRAIN_PATHS is empty");
    Ok(steps)
}

fn parse_train_headers(raw: &str) -> Result<BTreeMap<String, String>> {
    let mut headers = BTreeMap::new();
    for item in raw.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let (name, value) = item.split_once(':').with_context(|| {
            format!("expected 'name:value' in OFFSCRIPT_SERVER_TRAIN_HEADERS: '{item}'")
        })?;
        let name = name.trim();
        let value = value.trim();
        ensure!(
            !name.is_empty()
                && !name.bytes().any(|b| b == b'\r' || b == b'\n')
                && !value.bytes().any(|b| b == b'\r' || b == b'\n'),
            "invalid header in OFFSCRIPT_SERVER_TRAIN_HEADERS: '{item}'"
        );
        headers.insert(name.to_owned(), value.to_owned());
    }
    Ok(headers)
}

impl ServerTrainConfig {
    fn from_env() -> Result<Option<Self>> {
        let Ok(raw_paths) = std::env::var("OFFSCRIPT_SERVER_TRAIN_PATHS") else {
            return Ok(None);
        };
        if raw_paths.trim().is_empty() {
            return Ok(None);
        }
        let steps = parse_train_paths(&raw_paths)?;
        let headers = match std::env::var("OFFSCRIPT_SERVER_TRAIN_HEADERS") {
            Ok(raw) if !raw.trim().is_empty() => parse_train_headers(&raw)?,
            _ => BTreeMap::new(),
        };
        let rounds = match std::env::var("OFFSCRIPT_SERVER_TRAIN_ROUNDS") {
            Ok(raw) if !raw.trim().is_empty() => {
                let parsed: usize = raw
                    .trim()
                    .parse()
                    .with_context(|| format!("invalid OFFSCRIPT_SERVER_TRAIN_ROUNDS='{raw}'"))?;
                ensure!(parsed >= 1, "OFFSCRIPT_SERVER_TRAIN_ROUNDS must be >= 1");
                parsed
            }
            _ => DEFAULT_TRAIN_ROUNDS,
        };
        Ok(Some(Self {
            steps,
            headers,
            rounds,
        }))
    }

    fn cache_name(&self, engine: &Engine, wasm: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        let wasm_hash = crate::units::sha256(wasm);
        let engine_hash = crate::units::engine_hash(engine);
        let mut h = Sha256::new();
        h.update(b"offscript-server-pgo-v1\0");
        h.update(wasm_hash.as_bytes());
        h.update(b"\0");
        h.update(engine_hash.to_le_bytes());
        h.update(b"\0");
        h.update((self.rounds as u64).to_le_bytes());
        for step in &self.steps {
            h.update(b"\0");
            h.update(step.method.as_bytes());
            h.update(b" ");
            h.update(step.path.as_bytes());
        }
        for (k, v) in &self.headers {
            h.update(b"\0H:");
            h.update(k.as_bytes());
            h.update(b":");
            h.update(v.as_bytes());
        }
        format!("unit-server-pgo-{:x}.cwasm", h.finalize())
    }
}

#[cfg(unix)]
fn read_trained_cache(engine: &Engine, name: &str) -> Option<Module> {
    let store = crate::runtime_cache::FileStore::open()?;
    let bytes = store.read(name, SERVER_PGO_CACHE_LIMIT)?;
    // SAFETY: `FileStore` opens a user-owned 0700 directory and `name` binds
    // the exact Wasm SHA-256, engine compatibility hash, and training profile.
    unsafe { Module::deserialize(engine, &bytes) }.ok()
}

#[cfg(not(unix))]
fn read_trained_cache(_engine: &Engine, _name: &str) -> Option<Module> {
    None
}

#[cfg(unix)]
fn write_trained_cache(name: &str, bytes: &[u8]) {
    if (bytes.len() as u64) > SERVER_PGO_CACHE_LIMIT {
        return;
    }
    if let Some(store) = crate::runtime_cache::FileStore::open() {
        let _ = store.write(name, bytes);
    }
}

#[cfg(not(unix))]
fn write_trained_cache(_name: &str, _bytes: &[u8]) {}

/// Collector settings for a worker whose module graph retains a large heap.
///
/// A full collection stops the worker for time proportional to everything it
/// retains, so a server wants few of them. Between two of them the nursery's
/// survivors fill old space. The collector also compacts what was promoted
/// after 64 minor collections if any host sentinel was, or after only 16 once
/// old space has less room than four nurseries, and every few of these
/// collections is a full one. More bytes per minor collection and room for all
/// 64 therefore both spread full collections out.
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
    trained: bool,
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

    /// Compile the application's static ESM + literal `import()` graph into one
    /// linked Wasm super-unit against the shared PGO Node runtime while keeping
    /// the live filesystem loader active for `createRequire` and dynamic imports.
    pub fn bundled_javascript(
        path: &std::path::Path,
        options: crate::JavascriptOptions,
    ) -> Result<Vec<u8>> {
        Ok(crate::module_bundle::compile_node_server_bundle(path, options)?.0.wasm)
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
        let train_config = ServerTrainConfig::from_env()?;
        let (module, trained) = if let Some(ref cfg) = train_config
            && let Some(cached) = read_trained_cache(&engine, &cfg.cache_name(&engine, wasm))
        {
            eprintln!("offscript: loaded cached PGO server layout");
            (cached, true)
        } else {
            (crate::units::cached_module(&engine, wasm)?, false)
        };
        let (runtime, options) = match crate::units::runtime_id(&module) {
            Some(id) => {
                let (runtime, options) =
                    crate::units::script_runtime_module_with_hint(&engine, &id, true)?;
                anyhow::ensure!(options.node_compat, "expected a Node script runtime");
                // Before workers and heaps fill the space beside the runtime.
                // Placement never changes an artifact, so no cache key has it.
                if lazy.is_some() && crate::http::prepared::near_units_enabled() {
                    engine.offscript_reserve_near(&runtime);
                }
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
            trained,
            plans: None,
        })
    }

    /// Run opt-in in-memory HTTP block-layout PGO when `OFFSCRIPT_SERVER_TRAIN_PATHS`
    /// is set and no cached trained `.cwasm` was loaded by [`Self::new`].
    pub fn train_layout_from_env(&mut self, wasm: &[u8]) -> Result<()> {
        if self.trained {
            return Ok(());
        }
        let Some(config) = ServerTrainConfig::from_env()? else {
            return Ok(());
        };
        self.train_layout(wasm, &config)
    }

    fn train_layout(&mut self, wasm: &[u8], config: &ServerTrainConfig) -> Result<()> {
        let engine = self.engine().clone();
        let cache_name = config.cache_name(&engine, wasm);
        if let Some(cached) = read_trained_cache(&engine, &cache_name) {
            self.module = cached;
            self.trained = true;
            eprintln!("offscript: loaded cached PGO server layout");
            return Ok(());
        }
        // Prefer an in-engine trainer when linking against an already-loaded
        // runtime so we reuse `self.runtime` directly; fall back to
        // `for_precompilation` for `--link whole` or `OFFSCRIPT_ADAPTIVE=0`.
        let (measured, recording, same_engine, train_runtime) =
            if self.runtime.is_some()
                && let Ok(trainer) = wasmtime::OffscriptTrainer::new(&engine)
                && trainer.engine().offscript_supports_block_counters()
            {
                let (native, recording) = trainer
                    .precompile(wasm, SERVER_RECORDING_BYTES)
                    .map_err(|e| anyhow::anyhow!("{e:#}"))?;
                // SAFETY: freshly precompiled for `engine` by its trainer.
                let measured = unsafe { Module::deserialize(&engine, &native) }
                    .map_err(|e| anyhow::anyhow!("{e:#}"))?;
                (measured, recording, true, self.runtime.clone())
            } else {
                let trainer = wasmtime::OffscriptTrainer::for_precompilation(&engine)
                    .map_err(|e| anyhow::anyhow!("{e:#}"))?;
                if !trainer.engine().offscript_supports_block_counters() {
                    eprintln!("offscript: server layout training unavailable on this target");
                    return Ok(());
                }
                let (measured, recording) = trainer
                    .compile(wasm, SERVER_RECORDING_BYTES)
                    .map_err(|e| anyhow::anyhow!("{e:#}"))?;
                let train_runtime = match crate::units::runtime_id(&measured) {
                    Some(id) => {
                        let (rt, _) = crate::units::script_runtime_module_with_hint(
                            trainer.engine(),
                            &id,
                            true,
                        )?;
                        Some(rt)
                    }
                    None => None,
                };
                (measured, recording, false, train_runtime)
            };

        let train_engine = measured.engine().clone();
        let train_program = Self {
            module: measured.clone(),
            runtime: train_runtime,
            options: self.options,
            linker: super::linker(&train_engine).map_err(|e| anyhow::anyhow!("{e:#}"))?,
            policy: CliRunPolicy::new(Some(true), None),
            argv: self.argv.clone(),
            files: self.files.clone(),
            trained: true,
            plans: None,
        };
        std::thread::scope(|scope| -> Result<()> {
            let worker = crate::host::guest_thread_builder()
                .name("offscript-server-train".into())
                .spawn_scoped(scope, || {
                    tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()?
                        .block_on(replay_in_memory(&train_program, config))
                })?;
            let start = Instant::now();
            while !worker.is_finished() {
                std::thread::sleep(Duration::from_millis(10));
                if start.elapsed() > TRAIN_LIMIT {
                    train_engine.increment_epoch();
                }
            }
            worker
                .join()
                .map_err(|_| anyhow::anyhow!("server layout training panicked"))?
        })?;
        drop(train_program);

        let namespace = measured.offscript_wasm_namespace();
        let hot_functions = measured
            .offscript_block_counters()
            .context("training module has no block counters")?
            .functions()
            .filter(|f| {
                f.key.0 == namespace && f.counts().any(|count| count >= HOT_BLOCK_THRESHOLD)
            })
            .count();

        let serialized = match recording {
            Some(recording) if same_engine => recording
                .compile_layout_serialized(wasm, &measured, None)
                .map_err(|e| anyhow::anyhow!("{e:#}"))?,
            Some(recording) => recording
                .precompile_layout(measured)
                .map_err(|e| anyhow::anyhow!("{e:#}"))?,
            None => {
                let mut builder = wasmtime::CodeBuilder::new(&engine);
                builder
                    .wasm_binary(wasm, None)
                    .and_then(|b| b.offscript_block_layout(&measured))
                    .map_err(|e| anyhow::anyhow!("{e:#}"))?;
                drop(measured);
                builder
                    .compile_module_serialized()
                    .map_err(|e| anyhow::anyhow!("{e:#}"))?
            }
        };
        write_trained_cache(&cache_name, &serialized);
        // SAFETY: freshly compiled for `engine` above.
        self.module = unsafe { Module::deserialize(&engine, &serialized) }
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        self.trained = true;
        crate::preparation_memory::release();
        eprintln!(
            "offscript: trained server block layout on {hot_functions} hot functions ({} paths x {} rounds)",
            config.steps.len(),
            config.rounds
        );
        Ok(())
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
            trained: false,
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
            let (_, nursery, old, capacity, _, _) = store.gc_heap_quick_stats();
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
            } else if capacity >= SERVER_TARGET_MIN_CAPACITY
                && old >= LeanHeapPressure::MIN_LIVE
                && nursery > 0
                && capacity.saturating_sub(old).saturating_sub(nursery)
                    < nursery.saturating_mul(4)
            {
                store.gc(None)?;
                let (_, nursery, live, capacity, _, _) = store.gc_heap_quick_stats();
                if let Some(pressure) = LeanHeapPressure::new(live, nursery, capacity)
                    && let Some(policy) = &mut between_turn_gc
                {
                    policy.watch_full_collections(
                        pressure.growth_percent,
                        pressure.utilization_percent,
                    );
                }
            }
        }
        crate::placed_data::runtime_intact(&mut store, &runtime)
            .map_err(|e| wasmtime::format_err!("{e:#}"))?;
        Ok((store, runtime, between_turn_gc))
    }
}

/// Replay `config` against `program` over an in-memory duplex HTTP/1.1 pipe
/// without binding a real socket or requiring `hyper/client`.
async fn replay_in_memory(program: &NodeServerProgram, config: &ServerTrainConfig) -> Result<()> {
    use hyper::service::service_fn;
    use hyper_util::rt::TokioIo;
    use std::convert::Infallible;

    let (mut store, runtime, gc_target) = program.instantiate(TRAIN_ADDRESS, None, false)?;
    let (client, mut driver) = http_server::captured(&mut store, runtime, 1, 256, gc_target)
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    let guard = client.connect().context("no connection ID")?;
    let link = guard.link().clone();
    let (near, far) = tokio::io::duplex(256 << 10);
    let connection = hyper::server::conn::http1::Builder::new().serve_connection(
        TokioIo::new(near),
        service_fn(move |request| {
            let reply = client.request(TRAIN_PEER, request, TRAIN_LIMIT, None, &link);
            async move { Ok::<_, Infallible>(reply.await) }
        }),
    );
    tokio::select! {
        biased;
        result = send_http1_requests(far, config) => return result,
        result = driver.run(&mut store) => result.map_err(|e| anyhow::anyhow!("{e:#}"))?,
        result = connection => result?,
        () = tokio::time::sleep(TRAIN_LIMIT) => anyhow::bail!("server layout training timed out"),
    }
    anyhow::bail!("training server stopped before replay finished")
}

async fn send_http1_requests(
    mut stream: tokio::io::DuplexStream,
    config: &ServerTrainConfig,
) -> Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let mut reader = BufReader::new(&mut stream);
    let mut request_buf = String::with_capacity(256);
    for _round in 0..config.rounds {
        for step in &config.steps {
            for _ in 0..4 {
                tokio::task::yield_now().await;
            }
            request_buf.clear();
            use std::fmt::Write as _;
            let _ = write!(
                request_buf,
                "{} {} HTTP/1.1\r\nHost: {}\r\nAccept: */*\r\nConnection: keep-alive\r\n",
                step.method, step.path, TRAIN_ADDRESS
            );
            for (name, value) in &config.headers {
                let _ = write!(request_buf, "{name}: {value}\r\n");
            }
            request_buf.push_str("\r\n");
            reader.get_mut().write_all(request_buf.as_bytes()).await?;
            reader.get_mut().flush().await?;

            // Parse status line.
            let mut line = String::new();
            let n = reader.read_line(&mut line).await?;
            ensure!(n > 0, "{} {}: training server closed connection", step.method, step.path);
            let status: u16 = line
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse().ok())
                .with_context(|| format!("malformed HTTP status line: {line:?}"))?;

            // Parse headers.
            let mut content_length: Option<usize> = None;
            let mut chunked = false;
            loop {
                line.clear();
                let n = reader.read_line(&mut line).await?;
                ensure!(n > 0, "unexpected EOF while reading response headers");
                if line == "\r\n" || line == "\n" {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    let k = k.trim();
                    let v = v.trim();
                    if k.eq_ignore_ascii_case("content-length") {
                        content_length = Some(v.parse().context("invalid Content-Length")?);
                    } else if k.eq_ignore_ascii_case("transfer-encoding")
                        && v.to_ascii_lowercase().contains("chunked")
                    {
                        chunked = true;
                    }
                }
            }

            // Drain response body.
            let mut preview = Vec::new();
            if chunked {
                loop {
                    line.clear();
                    let n = reader.read_line(&mut line).await?;
                    ensure!(n > 0, "unexpected EOF in chunked body");
                    let size_str = line.trim().split(';').next().unwrap_or("").trim();
                    let size = usize::from_str_radix(size_str, 16)
                        .with_context(|| format!("invalid chunk size {size_str:?}"))?;
                    if size == 0 {
                        // Consume trailing CRLF / trailers.
                        loop {
                            line.clear();
                            let n = reader.read_line(&mut line).await?;
                            if n == 0 || line == "\r\n" || line == "\n" {
                                break;
                            }
                        }
                        break;
                    }
                    let mut chunk = vec![0u8; size];
                    reader.read_exact(&mut chunk).await?;
                    if preview.len() < 200 {
                        let take = (200 - preview.len()).min(chunk.len());
                        preview.extend_from_slice(&chunk[..take]);
                    }
                    let mut crlf = [0u8; 2];
                    reader.read_exact(&mut crlf).await?;
                }
            } else if let Some(len) = content_length {
                let mut body = vec![0u8; len];
                reader.read_exact(&mut body).await?;
                let take = 200.min(body.len());
                preview.extend_from_slice(&body[..take]);
            }
            ensure!(
                status < 500,
                "{} {}: training server returned status {status}: {}",
                step.method,
                step.path,
                String::from_utf8_lossy(&preview)
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        LeanHeapPressure, MIB, NodeServerProgram, RetainedHeapTuning, ServerTrainConfig,
        parse_train_headers, parse_train_paths,
    };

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

    #[test]
    fn lean_heap_pressure_relieves_16_mib_compaction_thrash_without_growing_tiny_heaps() {
        // Tiny/idle live sets (< 2 MiB) stay untouched.
        assert_eq!(LeanHeapPressure::new(512 << 10, 4 * MIB, 16 * MIB), None);
        assert_eq!(LeanHeapPressure::new(MIB, 4 * MIB, 16 * MIB), None);
        // Heaps that already have >= 4 nurseries of old-space room need no relief.
        assert_eq!(LeanHeapPressure::new(3 * MIB, 4 * MIB, 24 * MIB), None);
        // Large heaps are handled by RetainedHeapTuning, not LeanHeapPressure.
        assert_eq!(LeanHeapPressure::new(10 * MIB, 4 * MIB, 32 * MIB), None);

        // Lean bundled Nuxt (~2.8 MiB live in a 16 MiB heap with 4 MiB nursery).
        let nuxt = LeanHeapPressure::new(2_900_000, 4 * MIB, 16 * MIB).unwrap();
        assert!(nuxt.growth_percent < nuxt.utilization_percent);
        assert!(2_900_000u64 * 100 > u64::from(16 * MIB) * u64::from(nuxt.utilization_percent));
        let grown = 2_900_000u64 * 100 / u64::from(nuxt.growth_percent);
        assert!(
            grown.saturating_sub(2_900_000).saturating_sub(u64::from(4 * MIB)) >= 4 * u64::from(4 * MIB),
            "grown capacity {grown} must leave >= 4 nurseries of old-space room"
        );

        // Sweep across lean live sets (2..=7 MiB) in a 16 MiB heap.
        for live in (2..=7).map(|n| n * MIB) {
            let p = LeanHeapPressure::new(live, 4 * MIB, 16 * MIB).unwrap();
            assert!(p.growth_percent < p.utilization_percent, "live={live} {p:?}");
            assert!(
                u64::from(live) * 100 > u64::from(16 * MIB) * u64::from(p.utilization_percent),
                "must trigger growth at current capacity for live={live}"
            );
            let target_cap = u64::from(live) * 100 / u64::from(p.growth_percent);
            assert!(
                target_cap - u64::from(live) - u64::from(4 * MIB) >= 4 * u64::from(4 * MIB),
                "live={live} target_cap={target_cap}"
            );
        }
    }

    #[test]
    fn server_train_config_parsers_validate_paths_and_headers() {
        let steps = parse_train_paths("/?name=Robin, POST /api/echo , /api/greet?name=Robin").unwrap();
        assert_eq!(steps.len(), 3);
        assert_eq!((steps[0].method.as_str(), steps[0].path.as_str()), ("GET", "/?name=Robin"));
        assert_eq!((steps[1].method.as_str(), steps[1].path.as_str()), ("POST", "/api/echo"));
        assert_eq!((steps[2].method.as_str(), steps[2].path.as_str()), ("GET", "/api/greet?name=Robin"));
        assert!(parse_train_paths("").is_err());
        assert!(parse_train_paths("missing-slash").is_err());
        assert!(parse_train_paths("GET /bad\r\nHeader: x").is_err());

        let headers = parse_train_headers("x-test: 1, accept-language: en").unwrap();
        assert_eq!(headers.get("x-test").map(String::as_str), Some("1"));
        assert_eq!(headers.get("accept-language").map(String::as_str), Some("en"));
        assert!(parse_train_headers("broken-header").is_err());
    }

    #[test]
    fn node_server_program_trains_block_layout_in_memory() {
        let root = std::env::temp_dir().join(format!(
            "offscript-node-pgo-train-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("greet.mjs"),
            "export function greet(name) { return 'hello ' + (name || 'world'); }\n",
        )
        .unwrap();
        std::fs::write(
            root.join("server.mjs"),
            r#"
            import http from 'node:http';
            import { greet } from './greet.mjs';
            const server = http.createServer((req, res) => {
              const url = new URL(req.url, 'http://localhost');
              const body = greet(url.searchParams.get('name'));
              res.writeHead(200, { 'content-type': 'text/plain' });
              res.end(body);
            });
            server.listen(0, '127.0.0.1');
            "#,
        )
        .unwrap();
        let entry = root.join("server.mjs");
        let opts = crate::JavascriptOptions {
            node_compat: true,
            host_fetch: true,
            ..Default::default()
        };
        let wasm = NodeServerProgram::bundled_javascript(&entry, opts).unwrap();
        let mut program = NodeServerProgram::new(
            &wasm,
            vec!["offscript".into(), entry.to_string_lossy().into_owned()],
            None,
            16 << 20,
        )
        .unwrap();
        let cfg = ServerTrainConfig {
            steps: parse_train_paths("/?name=Robin").unwrap(),
            headers: Default::default(),
            rounds: 40,
        };
        program.train_layout(&wasm, &cfg).unwrap();
        assert!(program.trained);
        assert!(program.module.offscript_block_counters().is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
