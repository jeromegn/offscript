use wasmtime::error::Context;
use wasmtime::{Caller, Config, Engine, Instance, Linker, Module, Result, Store, bail, ensure};

pub(crate) const FUEL_LIMIT: u64 = 100_000_000;

#[derive(Debug)]
pub struct Execution {
    pub stdout: String,
    pub fuel: u64,
}

#[derive(Default)]
pub(crate) struct Host {
    pub stdout: Vec<u8>,
    pub stream_output: bool,
    pub import_calls: u64,
    pub setup_time: std::time::Duration,
    pub embedded: crate::embedding::State,
    /// SharedArrayBuffer support (docs/atomics.md); empty until used.
    pub shared: crate::shared_memory::State,
    /// Test262's `$262.agent` (src/test262_agents.rs).
    pub agent: Option<crate::test262_agents::Role>,
    /// A test's module loader in place of the file loader (an embedder's
    /// `Host::load_module`), and its `Host::module_cache` answer.
    pub module_loader: Option<Box<dyn FnMut(crate::embedding::RealmId, &str, &str, crate::embedding::ModuleKind) -> crate::embedding::ModuleAnswer + Send>>,
    pub module_cache: Option<bool>,
    pub(crate) module_lazy: Option<std::sync::Arc<crate::lazy::LazyOptions>>,
    /// A test's `allow_dynamic(ModuleLoad)` answer (a browser refuses it).
    pub allow_module_load: Option<bool>,
    /// `process.env` entries for the opt-in Node.js layer; `None` is empty.
    pub node_env: Option<Vec<(String, String)>>,
    /// `process.cwd()` for the opt-in Node.js layer; `None` lets the guest use `/`.
    pub node_cwd: Option<String>,
    /// `process.argv` for the opt-in Node.js layer; `None` keeps `['node']`.
    pub node_argv: Option<Vec<String>>,
    /// The CLI's real OS access for the opt-in Node.js layer: `node:fs` on
    /// the host filesystem, `node:dns` through the system resolver and (with
    /// the `http` feature) outbound `fetch()`. Off for every other host use,
    /// which keeps `embedding::Host`'s deny-by-default answers.
    pub cli_io: bool,
    /// Outbound fetches of a `cli_io` run, created by its first fetch.
    #[cfg(feature = "http")]
    pub http: Option<std::sync::Arc<crate::embedding::HttpFetch>>,
    #[cfg(test)]
    pub fetch_probe: Option<crate::host_fetch::Probe>,
    #[cfg(test)]
    pub compilation_policy: Option<Box<dyn Fn(crate::embedding::RealmId, Option<crate::units::DynamicKind>) -> bool + Send>>,
    #[cfg(test)]
    pub deny_tier_up_history: bool,
    #[cfg(test)]
    pub module_precompiles: Option<Vec<crate::embedding::ModulePrecompile<'static>>>,
}

impl crate::embedding::Host for Host {
    fn offscript(&self) -> &crate::embedding::State { &self.embedded }
    fn offscript_mut(&mut self) -> &mut crate::embedding::State { &mut self.embedded }
    #[cfg(test)]
    fn share_tier_up_history(&self) -> bool { !self.deny_tier_up_history }
    fn shared_memory_state(&mut self) -> &mut crate::embedding::SharedMemoryState { &mut self.shared }
    fn runtime_charge(&mut self, _: usize) -> wasmtime::Result<()> { self.import_calls += 1; Ok(()) }
    fn env_vars(&self) -> Vec<(String, String)> { self.node_env.clone().unwrap_or_default() }
    fn cwd(&self) -> Option<String> { self.node_cwd.clone() }
    fn argv(&self) -> Vec<String> { self.node_argv.clone().unwrap_or_default() }
    /// As WASI fd_write: streamed to the process's stdout/stderr, or kept
    /// with the captured output.
    fn write_stdio(&mut self, _: crate::embedding::RealmId, fd: u32, bytes: &[u8]) -> bool {
        use std::io::Write;
        match (fd, self.stream_output) {
            (1, true) => {
                let mut output = std::io::stdout().lock();
                output.write_all(bytes).and_then(|()| output.flush()).is_ok()
            }
            (2, true) => {
                let mut output = std::io::stderr().lock();
                output.write_all(bytes).and_then(|()| output.flush()).is_ok()
            }
            (1 | 2, false) => {
                self.stdout.extend_from_slice(bytes);
                true
            }
            _ => false,
        }
    }
    fn start_fetch(&mut self, realm:u64, id:crate::embedding::FetchId, request:crate::embedding::FetchRequest)->bool {
        #[cfg(test)]
        if let Some(probe)=&mut self.fetch_probe { probe.starts.push((realm,id,request)); return true; }
        #[cfg(feature = "http")]
        if self.cli_io {
            return self.http.get_or_insert_with(Default::default).start(realm, id, request);
        }
        let _ = (realm, id, request);
        false
    }
    fn fetch_event(&mut self, realm:u64, id:crate::embedding::FetchId, event:crate::embedding::FetchEvent) {
        #[cfg(test)]
        if let Some(probe)=&mut self.fetch_probe { probe.events.push((realm,id,event)); return; }
        #[cfg(feature = "http")]
        if let Some(http) = &self.http && !matches!(event, crate::embedding::FetchEvent::Pull(_)) {
            http.cancel(id);
        }
        let _ = (realm, id, event);
    }
    #[cfg(test)]
    fn stream_fetch_upload(&self,_:u64,request:&crate::embedding::FetchRequest)->bool {
        assert!(request.body_source_is_stream && !request.streaming_body);
        self.fetch_probe.as_ref().is_some_and(|p|p.stream_uploads)||request.url.ends_with("/stream-upload")
    }
    #[cfg(test)]
    fn fetch_upload_event(&mut self,realm:u64,id:crate::embedding::FetchId,event:crate::embedding::FetchUpload) {
        if let Some(p)=&mut self.fetch_probe { p.uploads.push((realm,id,event)); }
    }
    #[cfg(test)]
    fn allow_fetch_scheme(&self, realm:u64, scheme:&str)->bool {
        self.fetch_probe.as_ref().is_some_and(|p| {
            p.scheme_checks.borrow_mut().push((realm, scheme.into()));
            p.extra_scheme_realm == Some(realm)
        })
    }
    #[cfg(test)]
    fn fetch_base_url(&self, realm:u64) -> Option<String> {
        let probe=self.fetch_probe.as_ref()?;
        probe.base_calls.set(probe.base_calls.get()+1);
        probe.bases.get(&realm).cloned()
    }
    fn fetch_upload_limit(&self,_:u64)->usize {
        #[cfg(test)]
        if let Some(probe) = &self.fetch_probe { return probe.limit; }
        if self.cli_io { crate::embedding::os::DEFAULT_MAX_IO_BYTES } else { 0 }
    }
    #[cfg(test)]
    fn fetch_snapshot_limit(&self,_:u64)->Option<usize> { self.fetch_probe.as_ref()?.snapshot_limit }
    #[cfg(test)]
    fn allow_cross_realm_blob_fetch(&self, realm:u64, url:&str, owner:u64)->bool {
        let Some(p)=&self.fetch_probe else {return false};
        p.blob_checks.borrow_mut().push((realm,url.into(),owner));
        p.share_blobs
    }
    #[cfg(test)]
    fn allow_local_fetch(&self,realm:u64,_:&str)->bool {self.fetch_probe.as_ref().is_none_or(|p|p.deny_local!=Some(realm))}
    fn dns_lookup(&mut self, _: crate::embedding::RealmId, hostname: &str, family: u8) -> Result<Vec<crate::embedding::DnsRecord>, (String, String)> {
        if !self.cli_io {
            return Err(("ENOTFOUND".into(), format!("getaddrinfo ENOTFOUND {hostname}")));
        }
        crate::embedding::StdDns::lookup(hostname, family)
    }
    fn fs_read_file(&mut self, _: crate::embedding::RealmId, path: &str) -> Result<Vec<u8>, crate::embedding::FsError> {
        self.os_fs(path)?.read_file(path)
    }
    fn fs_write_file(&mut self, _: crate::embedding::RealmId, path: &str, data: &[u8], append: bool) -> Result<(), crate::embedding::FsError> {
        self.os_fs(path)?.write_file(path, data, append)
    }
    fn fs_mkdir(&mut self, _: crate::embedding::RealmId, path: &str, recursive: bool) -> Result<(), crate::embedding::FsError> {
        self.os_fs(path)?.mkdir(path, recursive)
    }
    fn fs_readdir(&mut self, _: crate::embedding::RealmId, path: &str) -> Result<Vec<crate::embedding::FsDirEntry>, crate::embedding::FsError> {
        self.os_fs(path)?.readdir(path)
    }
    fn fs_stat(&mut self, _: crate::embedding::RealmId, path: &str, follow: bool) -> Result<crate::embedding::FsMetadata, crate::embedding::FsError> {
        self.os_fs(path)?.stat(path, follow)
    }
    fn fs_unlink(&mut self, _: crate::embedding::RealmId, path: &str) -> Result<(), crate::embedding::FsError> {
        self.os_fs(path)?.unlink(path)
    }
    fn fs_rm(&mut self, _: crate::embedding::RealmId, path: &str, recursive: bool, force: bool) -> Result<(), crate::embedding::FsError> {
        self.os_fs(path)?.rm(path, recursive, force)
    }
    fn fs_rename(&mut self, _: crate::embedding::RealmId, from: &str, to: &str) -> Result<(), crate::embedding::FsError> {
        self.os_fs(from)?.rename(from, to)
    }
    fn fs_realpath(&mut self, _: crate::embedding::RealmId, path: &str) -> Result<String, crate::embedding::FsError> {
        self.os_fs(path)?.realpath(path)
    }
    // The CLI's answer is its switch, OFFSCRIPT_MODULE_CACHE.
    fn module_cache(&self) -> bool { self.module_cache.unwrap_or_else(crate::units::module_cache::enabled) }
    fn module_policy(&self, _: crate::embedding::RealmId, _: &str, _: &str) -> crate::embedding::ModulePolicy {
        use crate::embedding::ModulePolicy;
        #[cfg(test)]
        if self.module_precompiles.is_some() {
            return self.module_lazy.as_deref().cloned().map_or(ModulePolicy::Eager, ModulePolicy::FirstVisit);
        }
        static MODULES: std::sync::OnceLock<Option<crate::lazy::LazyOptions>> = std::sync::OnceLock::new();
        self.module_lazy.as_deref().or_else(|| MODULES.get_or_init(|| {
            // Allow the shared CLI host to test modules through the Test262
            // adapter, which has no run flags. Require a positive threshold.
            if std::env::var("OFFSCRIPT_TIERED_MODULES").as_deref() != Ok("1") { return None; }
            crate::lazy::LazyOptions::from_env().ok().filter(|policy| {
                policy.tier_threshold.is_some_and(|threshold| threshold != 0)
            })
        }).as_ref()).cloned().map_or(ModulePolicy::Eager, ModulePolicy::Lazy)
    }
    #[cfg(test)]
    fn precompile_module(&mut self, job: crate::embedding::ModulePrecompile<'_>) -> bool {
        let Some(jobs) = &mut self.module_precompiles else { return false };
        jobs.push(job.into_owned());
        true
    }
    fn allow_dynamic(&self, realm: crate::embedding::RealmId, kind: crate::units::DynamicKind) -> bool {
        #[cfg(test)]
        if let Some(policy) = &self.compilation_policy { if !policy(realm, Some(kind)) { return false; } }
        let _ = realm;
        kind != crate::units::DynamicKind::ModuleLoad || self.allow_module_load != Some(false)
    }
    #[cfg(test)]
    fn allow_web_assembly(&self, realm: crate::embedding::RealmId) -> bool {
        self.compilation_policy.as_ref().is_none_or(|policy| policy(realm, None))
    }
    fn wasm_global_objects(&self, key: &str) -> bool {
        // Ordinary .wasm libraries have the same interface in checked,
        // bundled and runtime-loaded graphs. Explicit MIME responses and
        // custom loaders continue to use the Wasm ESM live-binding rules.
        self.module_loader.is_none() && key.ends_with(".wasm")
            && !matches!(declared_module_types(), Ok(Some(types)) if types.contains_key(key))
    }
    /// Files: a relative or absolute path, or a `file:` URL, resolved
    /// against the referrer's directory, then as Node.js resolves (extensions,
    /// directories, `#imports`, packages in `node_modules`). JSON and text
    /// modules are keyed apart from a JavaScript module at the same path.
    /// `import.meta.url` stays the prelude's `file:` URL of the key.
    fn load_module(&mut self, realm: crate::embedding::RealmId, referrer: &str, specifier: &str, kind: crate::embedding::ModuleKind) -> crate::embedding::ModuleAnswer {
        use crate::embedding::{ModuleAnswer, ModuleKind};
        if let Some(loader) = &mut self.module_loader {
            return loader(realm, referrer, specifier, kind);
        }
        let Some(path) = crate::dynamic::resolve_module(referrer, specifier) else {
            return ModuleAnswer::Failed(format!("Cannot find module {specifier}"));
        };
        let key = match kind {
            ModuleKind::Json => format!("json:{path}"),
            ModuleKind::Text => format!("text:{path}"),
            ModuleKind::JavaScript => path.clone(),
        };
        // The CLI gives ordinary .wasm imports a filesystem default. An
        // explicit response type always wins, including for other extensions.
        let mime = match declared_module_types() {
            Err(message) => return ModuleAnswer::Failed(message.clone()),
            Ok(types) => types.as_ref().and_then(|types| types.get(&path)),
        };
        if mime.map_or_else(
            || kind == ModuleKind::JavaScript && path.ends_with(".wasm"),
            |mime| mime.eq_ignore_ascii_case("application/wasm"),
        ) {
            return match bounded_file_read(&path, crate::web_assembly::MAX_MODULE_BYTES as u64 + 1) {
                Ok(bytes) => ModuleAnswer::Wasm { key, url: String::new(), bytes: bytes.into() },
                Err(error) => ModuleAnswer::Failed(format!("Cannot load module {specifier}: {error}")),
            };
        }
        if let Some(mime) = mime {
            let valid = match kind {
                ModuleKind::JavaScript => ["text/javascript", "application/javascript", "application/ecmascript", "text/ecmascript"].iter().any(|m| mime.eq_ignore_ascii_case(m)),
                ModuleKind::Json => mime.eq_ignore_ascii_case("application/json") || mime.to_ascii_lowercase().ends_with("+json"),
                ModuleKind::Text => mime.eq_ignore_ascii_case("text/plain"),
            };
            if !valid { return ModuleAnswer::Failed(format!("Incompatible declared module content type: {mime}")); }
        }
        match std::fs::read_to_string(&path) {
            // A CommonJS file (`.cjs`, or a package's `.js` without ES
            // module syntax) runs through its ES module wrapper.
            Ok(source) if kind == ModuleKind::JavaScript
                && crate::modules::node_cjs::is_commonjs(&crate::modules::node_resolve::Resolver::new(), std::path::Path::new(&path), &source) =>
            {
                let builtins = self.cli_io || self.node_env.is_some();
                match crate::modules::node_cjs::wrap(&source, std::path::Path::new(&path), &crate::modules::node_resolve::Resolver::new(), builtins) {
                    Ok(source) => ModuleAnswer::Ready { key, url: String::new(), source },
                    Err(error) => ModuleAnswer::Failed(format!("Cannot load module {specifier}: {error:#}")),
                }
            }
            Ok(source) => ModuleAnswer::Ready { key, url: String::new(), source },
            Err(error) => ModuleAnswer::Failed(format!("Cannot load module {specifier}: {error}")),
        }
    }
}

impl Host {
    /// The host filesystem for a `cli_io` run; `EACCES` otherwise.
    fn os_fs(&self, path: &str) -> Result<crate::embedding::StdFs, crate::embedding::FsError> {
        if self.cli_io { Ok(crate::embedding::StdFs::unrestricted()) } else { Err(crate::embedding::FsError::eacces(path)) }
    }
}

/// Deliver a `cli_io` run's outbound fetches as they complete, each followed
/// by the guest's microtask checkpoint, until none is in flight.
#[cfg(feature = "http")]
fn drive_host_fetches(store: &mut Store<Host>, runtime: &Instance) -> Result<()> {
    while let Some(http) = store.data().http.clone() {
        if http.wait_and_drain(&mut *store, None).map_err(|e| wasmtime::format_err!("{e:#}"))? == 0 {
            break;
        }
        if let Some(drain) = runtime
            .get_cached_func(&mut *store, export_key!("offscript.promise_drain"))
            .or_else(|| runtime.get_cached_func(&mut *store, export_key!("func/fs_promise_drain")))
        {
            drain.call(&mut *store, &[], &mut [])?;
        }
    }
    Ok(())
}

pub(crate) fn bounded_file_read(path: impl AsRef<std::path::Path>, limit: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?.take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

// Consulted only by the CLI file loader, at its first module request. An
// unused Wasm-ESM feature creates no manifest, registry or native interface.
fn declared_module_types() -> &'static std::result::Result<Option<std::collections::HashMap<String, String>>, String> {
    static TYPES: std::sync::OnceLock<std::result::Result<Option<std::collections::HashMap<String, String>>, String>> = std::sync::OnceLock::new();
    TYPES.get_or_init(|| {
        let Some(path) = std::env::var_os("OFFSCRIPT_MODULE_CONTENT_TYPES") else { return Ok(None) };
        let data = bounded_file_read(path, 1024 * 1024 + 1).map_err(|e| format!("Cannot read module content types: {e}"))?;
        if data.len() > 1024 * 1024 { return Err("Module content-type manifest exceeds 1 MiB".into()); }
        let types: std::collections::HashMap<String, String> = serde_json::from_slice(&data)
            .map_err(|e| format!("Invalid module content types: {e}"))?;
        if types.len() > 16384 { return Err("Module content-type manifest exceeds 16384 entries".into()); }
        Ok(Some(types))
    })
}

/// Which sentinels the collector has swept, for weak collections and
/// FinalizationRegistry cells (docs/weak-references.md).
///
/// The guest hangs a sentinel `externref` on something only the object it
/// watches can reach. Wasmtime drops an `externref`'s host data inside the
/// collection that finds it unreachable, so a [`Sentinel`]'s `Drop` runs there;
/// it cannot touch the store, and only records its id. The guest drains the
/// ids at points of its choosing. Each list is bounded by the number of live
/// sentinels, and the guest drains one each time it creates one.
#[derive(Default)]
pub(crate) struct WeakDeaths {
    retained: std::sync::atomic::AtomicUsize,
    slots: std::sync::Mutex<Vec<u32>>,
    /// Cells by kind: 1 plus the realm that registered them, so one realm's
    /// poll never takes another's.
    cells: std::sync::Mutex<
        std::collections::HashMap<i32, std::collections::BinaryHeap<std::cmp::Reverse<(u64, u64)>>>,
    >,
    queued_slots: std::sync::atomic::AtomicUsize,
    queued_cells: std::sync::atomic::AtomicUsize,
}

impl WeakDeaths {
    /// Inspect a weak collection death without polling or consuming its notice.
    pub(crate) fn diagnostic_dead_slot(&self, slot: u32) -> bool {
        self.slots.lock().unwrap_or_else(|e| e.into_inner()).contains(&slot)
    }

    pub(crate) fn reserve(&self, limit: usize) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        self.retained.fetch_update(Relaxed, Relaxed, |n| (n < limit).then(|| n + 1)).is_ok()
    }

    /// A queued weak collection slot, if any. The count makes the usual
    /// empty answer a single atomic load.
    pub(crate) fn pop_slot(&self) -> Option<u32> {
        use std::sync::atomic::Ordering::Relaxed;
        if self.queued_slots.load(Relaxed) == 0 {
            return None;
        }
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        let slot = slots.pop();
        if slot.is_some() { self.retained.fetch_sub(1, Relaxed); }
        self.queued_slots.store(slots.len(), Relaxed);
        slot
    }

    /// Discard dead large-buffer runs without consuming the death notices:
    /// the guest still needs them to add runs to its allocator's free list.
    pub(crate) fn discard_linear_runs(&self, mut discard: impl FnMut(u64) -> usize) -> usize {
        let mut cells = self.cells.lock().unwrap_or_else(|e| e.into_inner());
        let Some(runs) = cells.get_mut(&-1) else { return 0 };
        let mut entries = std::mem::take(runs).into_vec();
        let mut bytes = 0;
        for std::cmp::Reverse((_, id)) in &mut entries {
            if *id & (1u64 << 40) != 0 { continue; }
            let released = discard(*id);
            if released != 0 { *id |= 1u64 << 40; bytes += released; }
        }
        *runs = std::collections::BinaryHeap::from(entries);
        bytes
    }

    /// A queued FinalizationRegistry cell id of this kind, if any.
    pub(crate) fn pop_cell(&self, kind: i32) -> Option<u64> {
        use std::sync::atomic::Ordering::{Relaxed, SeqCst};
        if self.queued_cells.load(Relaxed) == 0 {
            return None;
        }
        let mut cells = self.cells.lock().unwrap_or_else(|e| e.into_inner());
        // Earliest registration first, so callbacks run in registration order
        // whatever ids the guest reuses.
        let heap = cells.get_mut(&kind)?;
        let cell = heap.pop().map(|std::cmp::Reverse((_, id))| id);
        // Keep a small reusable queue, not the capacity of a completed burst.
        if heap.is_empty() && heap.capacity() > 64 { heap.shrink_to(16); }
        if cell.is_some() {
            self.queued_cells.fetch_sub(1, SeqCst);
            self.retained.fetch_sub(1, Relaxed);
        }
        cell
    }
}

/// The host data of a sentinel `externref`.
pub(crate) struct Sentinel {
    pub kind: i32,
    pub id: u64,
    /// Registration order of a cell.
    pub order: u64,
    pub deaths: std::sync::Arc<WeakDeaths>,
}

impl Drop for Sentinel {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering::Relaxed;
        if self.kind == 0 {
            let mut slots = self.deaths.slots.lock().unwrap_or_else(|e| e.into_inner());
            slots.push(self.id as u32);
            self.deaths.queued_slots.store(slots.len(), Relaxed);
        } else {
            let mut cells = self.deaths.cells.lock().unwrap_or_else(|e| e.into_inner());
            cells
                .entry(self.kind)
                .or_default()
                .push(std::cmp::Reverse((self.order, self.id)));
            self.deaths.queued_cells.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

/// Options for running an application, independent of the comparison harness.
#[derive(Default)]
pub struct RunOptions {
    pub initial_heap_bytes: Option<u64>,
    pub fuel: Option<u64>,
    pub stream_output: bool,
    /// The most jobs one microtask checkpoint may run; see
    /// [`set_microtask_budget`]. `None` keeps the module's default of 100,000.
    pub microtask_budget: Option<u32>,
    /// The deepest nesting of JavaScript calls before a call throws a
    /// RangeError; see [`set_max_call_depth`]. `None` keeps the module's
    /// default.
    pub max_call_depth: Option<u32>,
    /// `process.argv` (`[execPath, scriptPath, ...args]`) for a program whose
    /// runtime includes the opt-in Node.js layer; `None` keeps `['node']`.
    pub argv: Option<Vec<String>>,
}

/// The microtask budget export of the Offscript runtime.
pub const MICROTASK_BUDGET_EXPORT: &str = "offscript.microtask_budget";

/// Set how many jobs one microtask checkpoint (`__fsDrain`) may run before it
/// throws "Microtask budget exceeded"; 0 removes the limit. The default of
/// 100,000 guards test harnesses against runaway job loops. A script program
/// drains once, after its last statement, so the budget bounds all of its
/// async work. Call on the runtime instance before the program runs or
/// between checkpoints. Returns false if the module has no such export.
pub fn set_microtask_budget<T>(
    store: &mut Store<T>,
    runtime: &Instance,
    budget: u32,
) -> wasmtime::Result<bool> {
    let Some(set) = runtime.get_cached_func(&mut *store, export_key!(MICROTASK_BUDGET_EXPORT)) else {
        return Ok(false);
    };
    let budget = i32::try_from(budget).unwrap_or(i32::MAX);
    set.typed::<i32, ()>(&*store)?.call(&mut *store, budget)?;
    Ok(true)
}

/// The call depth export of the Offscript runtime.
pub const MAX_CALL_DEPTH_EXPORT: &str = "offscript.max_call_depth";

/// Set how deep JavaScript calls may nest (functions, getters, callbacks and
/// built-ins invoked from compiled or runtime code each count one) before the
/// next call throws a `RangeError` ("Maximum call stack size exceeded"), which
/// the program can catch, instead of exhausting Wasmtime's stack and trapping
/// the instance. 0 removes the limit, leaving only Wasmtime's own. Choose a
/// limit well below the stack the engine gives the guest: a call can use up to
/// about 2 KiB of it (docs/stack-overflow.md). Call on the runtime instance
/// before the program runs, or while no call is active. Returns false if the
/// module has no such export.
pub fn set_max_call_depth<T>(
    store: &mut Store<T>,
    runtime: &Instance,
    depth: u32,
) -> wasmtime::Result<bool> {
    let Some(set) = runtime.get_cached_func(&mut *store, export_key!(MAX_CALL_DEPTH_EXPORT)) else {
        return Ok(false);
    };
    let depth = i32::try_from(depth).unwrap_or(i32::MAX);
    set.typed::<i32, ()>(&*store)?.call(&mut *store, depth)?;
    Ok(true)
}

fn run_engine(options: &RunOptions) -> Result<Engine> {
    let mut config = runtime_config();
    config.consume_fuel(options.fuel.is_some());
    if let Some(bytes) = options.initial_heap_bytes {
        config.gc_heap_initial_size(bytes);
    }
    let engine = Engine::new(&config)?;
    crate::load_timings::mark("engine");
    Ok(engine)
}

/// Validate, compile and execute an Offscript core Wasm artifact.
pub fn run_program(wasm: &[u8], options: RunOptions) -> anyhow::Result<String> {
    run_program_for(wasm, None, options)
}

/// Run strict native TypeScript, reusing this build's compiled module for
/// identical source and engine settings when the private cache is available.
/// `linked` selects the separately cached runtime; false preserves whole linking.
pub fn run_native_program(source: &str, linked: bool, options: RunOptions) -> anyhow::Result<String> {
    run_native_program_with_link(source, Some(linked), options)
}

/// Run native TypeScript using an existing whole module or a ready shared
/// runtime. An empty runtime cache selects whole linking, avoiding the larger
/// first-install cost of building a shared runtime for a single native source.
/// Explicit linking remains available through `run_native_program`.
pub fn run_native_program_auto(source: &str, options: RunOptions) -> anyhow::Result<String> {
    run_native_program_with_link(source, None, options)
}

fn run_native_program_with_link(source: &str, linked: Option<bool>, options: RunOptions) -> anyhow::Result<String> {
    (|| -> Result<String> {
        let engine = run_engine(&options)?;
        let (module, runtime) = crate::units::native_program_module(&engine, source, linked)
            .map_err(|error| wasmtime::format_err!("{error:#}"))?;
        crate::load_timings::mark("program native");
        run_module_preloaded(&engine, &module, options, None, runtime, false, None, None, None)
    })().map_err(|error| anyhow::anyhow!("{error:#}"))
}

/// `run_program` for the unit compiled from `sources` (a script, or a
/// page's scripts), whose native code the private cache then also keeps by
/// the sources' hashes.
pub fn run_program_for(
    wasm: &[u8],
    sources: Option<(&[&str], crate::JavascriptOptions)>,
    options: RunOptions,
) -> anyhow::Result<String> {
    (|| -> Result<String> {
        let engine = run_engine(&options)?;
        let module = crate::units::cached_module_for(&engine, wasm, sources)
            .map_err(|error| wasmtime::format_err!("{error:#}"))
            .context("Wasmtime validation/compilation")?;
        crate::load_timings::mark("program native");
        run_module(&engine, &module, options)
    })()
    .map_err(|e| anyhow::anyhow!("{e:#}"))
}

/// Runs the unit compiled from `sources` (a script, or a page's scripts in
/// order) when the private cache has its native code (a cached visit:
/// nothing is parsed or compiled); `None` otherwise.
pub fn run_cached_program(
    sources: &[&str],
    js: crate::JavascriptOptions,
    options: RunOptions,
) -> anyhow::Result<Option<String>> {
    (|| -> Result<Option<String>> {
        let engine = run_engine(&options)?;
        let Some(module) = crate::units::cached_program_module(&engine, sources, js) else {
            return Ok(None);
        };
        crate::load_timings::mark("program native");
        run_module(&engine, &module, options).map(Some)
    })()
    .map_err(|e| anyhow::anyhow!("{e:#}"))
}

/// Runs `source` compiled lazily (docs/lazy-compilation.md): its unit's
/// native code and descriptors are mapped from the private cache when this
/// build stored them for the same source and configuration, and otherwise
/// compiled and stored; its deferred functions' batches are compiled while it
/// runs, in either case.
pub fn run_lazy_program(
    source: &str,
    lazy: &crate::lazy::LazyOptions,
    options: RunOptions,
) -> anyhow::Result<String> {
    run_lazy_program_with_reclaimer(source, lazy, options, None)
}

/// `run_lazy_program`, with an embedding allocator's compiler-thread release
/// callback for large uncached preparations. Existing RunOptions stay unchanged.
pub fn run_lazy_program_with_reclaimer(
    source: &str,
    lazy: &crate::lazy::LazyOptions,
    options: RunOptions,
    release_compiler_memory: Option<fn() -> bool>,
) -> anyhow::Result<String> {
    run_lazy_program_with_reclaimers(source, lazy, options, release_compiler_memory, release_compiler_memory)
}

/// Allow startup to reuse a bounded allocator reserve while releasing the
/// remaining preparation capacity; the second callback runs after the first
/// native compiler view. Existing embedders can use the single-callback API.
/// With managed tier-up the second callback can run on a background compiler
/// thread; it should release process-wide unused capacity if the preparation
/// reserve belongs to another thread.
pub fn run_lazy_program_with_reclaimers(
    source: &str,
    lazy: &crate::lazy::LazyOptions,
    options: RunOptions,
    release_compiler_memory: Option<fn() -> bool>,
    release_native_view_memory: Option<fn() -> bool>,
) -> anyhow::Result<String> {
    run_lazy_source_with_reclaimers(std::borrow::Cow::Borrowed(source), lazy, options,
        release_compiler_memory, release_native_view_memory)
}

/// Run an owned script, transferring its source buffer into tier-0 preparation.
/// Cached scripts share their snapshot with the source registry; the native
/// fallback transfers the source directly to that registry.
pub fn run_lazy_program_owned_with_reclaimers(
    source: String,
    lazy: &crate::lazy::LazyOptions,
    options: RunOptions,
    release_compiler_memory: Option<fn() -> bool>,
    release_native_view_memory: Option<fn() -> bool>,
) -> anyhow::Result<String> {
    // Small snapshot sources use compact owned registry text rather than
    // sharing a request. Keep their existing startup allocation order, and
    // transfer native-only inputs directly to the registry as before.
    if source.len() < 64 << 10 || !lazy.tier_threshold.is_some_and(|threshold| threshold != 0) {
        let source = crate::script_sources::register_owned(source);
        return run_lazy_program_with_reclaimers(&source, lazy, options,
            release_compiler_memory, release_native_view_memory);
    }
    run_lazy_source_with_reclaimers(std::borrow::Cow::Owned(source), lazy, options,
        release_compiler_memory, release_native_view_memory)
}

/// Run one tiered source with an embedder's already available digest. A warm
/// identity hint is checked against every source byte before avoiding SHA-256.
/// Native-only fallback keeps ordinary hashing and ignores this optimization.
pub fn run_lazy_program_with_source_identity(
    source: &str, identity: crate::SourceIdentity, lazy: &crate::lazy::LazyOptions, options: RunOptions,
) -> anyhow::Result<String> {
    run_lazy_source_with_identity(std::borrow::Cow::Borrowed(source), lazy, options, None, None, Some(identity))
}

fn run_lazy_source_with_reclaimers(
    source: std::borrow::Cow<'_, str>, lazy: &crate::lazy::LazyOptions, options: RunOptions,
    release_compiler_memory: Option<fn() -> bool>, release_native_view_memory: Option<fn() -> bool>,
) -> anyhow::Result<String> {
    run_lazy_source_with_identity(source, lazy, options, release_compiler_memory, release_native_view_memory, None)
}

fn run_lazy_source_with_identity(
    source: std::borrow::Cow<'_, str>,
    lazy: &crate::lazy::LazyOptions,
    options: RunOptions,
    release_compiler_memory: Option<fn() -> bool>,
    release_native_view_memory: Option<fn() -> bool>,
    identity: Option<crate::SourceIdentity>,
) -> anyhow::Result<String> {
    (|| -> Result<String> {
        let js = crate::JavascriptOptions::default();
        let engine = run_engine(&options)?;
        if lazy.tier_threshold.is_some_and(|threshold| threshold != 0)
            && std::env::var_os("OFFSCRIPT_PROBE_FUNCTIONS").is_none() {
            let shell = crate::units::tier0_program_shell(&engine, js)
                .map_err(|error| wasmtime::format_err!("{error:#}"))?;
            let source_len = source.len();
            let (unit, module, prepared) = match identity {
                Some(identity) => crate::units::tier0_program_script_identified(&engine, source, js, lazy, identity),
                None => crate::units::tier0_program_script(&engine, source, js, lazy),
            }.map_err(|error| wasmtime::format_err!("{error:#}"))?;
            if prepared && source_len >= 1 << 20
                && (release_compiler_memory.is_some() || release_native_view_memory.is_some()) {
                crate::units::on_compiler_thread(|| {
                    // The unit owns its link inputs. The host may retain a
                    // bounded reserve for startup, then release the remainder
                    // after the native view's own temporary buffers die.
                    crate::preparation_memory::release();
                    if let Some(release) = release_compiler_memory { release(); }
                    if let Some(release) = release_native_view_memory {
                        crate::units::runtime_metadata(crate::units::Variant::Script, js)?.release_preparation_memory(release);
                    }
                    Ok(())
                }).map_err(|error| wasmtime::format_err!("{error:#}"))?;
            }
            crate::load_timings::mark("program native");
            // Pre-placement relocation rejection can recompile in this Store.
            // Late mapping damage instead aborts the Store below.
            let recompile = |unit: &crate::embedding::LazyScriptUnit| -> Result<(crate::embedding::LazyScriptUnit, Module)> {
                let text = unit.program.scripts.first().context("cached script text")?.text.clone();
                crate::units::tier0_program_script_fresh(&engine, &text, js, lazy).map_err(|error| wasmtime::format_err!("{error:#}"))
            };
            let output = run_module_preloaded(&engine, &shell, options, Some((unit, module)), None, true,
                release_native_view_memory.filter(|_| prepared && source_len >= 1 << 20), Some(&recompile), None);
            if output.is_ok() { crate::units::store_tier0_bodies(); }
            return output;
        }
        let registered;
        let source = match source {
            std::borrow::Cow::Borrowed(source) => source,
            std::borrow::Cow::Owned(source) => {
                registered = crate::script_sources::register_owned(source);
                &registered
            }
        };
        let (module, _program, prepared) = match crate::units::cached_lazy_module(&engine, source, js, lazy) {
            Some((module, program)) => (module, program, false),
            None => {
                let artifact = crate::timings::time("compile", || crate::units::compile_program_lazy(source, js, lazy))
                    .map_err(|error| wasmtime::format_err!("{error:#}"))?;
                crate::load_timings::mark("offscript");
                let module = crate::units::cached_lazy_module_for(&engine, &artifact.wasm, source, js, lazy)
                    .map_err(|error| wasmtime::format_err!("{error:#}"))
                    .context("Wasmtime validation/compilation")?;
                (module, artifact.lazy_program.context("lazy artifact descriptors")?, true)
            }
        };
        if let Some(release) = release_native_view_memory.filter(|_| prepared && source.len() >= 1 << 20) {
            crate::units::on_compiler_thread(|| {
                crate::units::runtime_metadata(crate::units::Variant::Script, js)?.release_preparation_memory(release);
                Ok(())
            }).map_err(|error| wasmtime::format_err!("{error:#}"))?;
        }
        crate::load_timings::mark("program native");
        run_module_with_script(&engine, &module, options, None, lazy.tier_threshold.is_some_and(|threshold| threshold != 0),
            release_native_view_memory.filter(|_| prepared && source.len() >= 1 << 20))
    })()
    .map_err(|e| anyhow::anyhow!("{e:#}"))
}

/// One script of a page, in document order (`run_page`).
pub enum PageScript<'a> {
    /// The page unit's script with this index: an external script, compiled
    /// ahead of time and cached with the page.
    External(usize),
    /// An inline script, compiled when its turn comes.
    Inline(&'a str),
}

/// Runs a page (docs/lazy-compilation.md, "Linked script units"). A
/// bootstrap page unit starts the runtime; then every external script is
/// linked as its own script unit, before any runs, largest first, each
/// mapped from the private cache when it holds the unit for the same link
/// chain (the scripts linked before it, in that order) and otherwise
/// compiled against the store; then the scripts run in document order, with
/// inline ones compiled when their turn comes. Each script's uncaught
/// exception, or an external script's SyntaxError, is reported and the next
/// still runs.
pub fn run_page(external: &[&str], order: &[PageScript<'_>], options: RunOptions) -> anyhow::Result<String> {
    (|| -> Result<String> {
        let js = crate::JavascriptOptions::default();
        let engine = run_engine(&options)?;
        let bootstrap = match crate::units::cached_program_module(&engine, &[], js) {
            Some(module) => module,
            None => {
                let wasm = crate::units::compile_program_cached(&[], js)
                    .map_err(|error| wasmtime::format_err!("{error:#}"))?
                    .wasm;
                crate::units::cached_module_for(&engine, &wasm, Some((&[], js)))
                    .map_err(|error| wasmtime::format_err!("{error:#}"))?
            }
        };
        crate::load_timings::mark("bootstrap native");
        let id = crate::units::runtime_id(&bootstrap).context("a page unit links against the runtime")?;
        let runtime_module = crate::units::script_runtime_module(&engine, &id)
            .map_err(|error| wasmtime::format_err!("{error:#}"))?;
        crate::load_timings::mark("runtime native");
        let mut store = Store::new(&engine, Host { stream_output: options.stream_output, ..Host::default() });
        if let Some(fuel) = options.fuel {
            store.set_fuel(fuel)?;
        }
        configure_gc_heap(&mut store);
        let linker = linker(&engine)?;
        let (runtime, page) = crate::units::instantiate(&mut store, &linker, &runtime_module, &bootstrap)?;
        crate::shared_memory::enable(&mut store, &runtime).map_err(|error| wasmtime::format_err!("{error:#}"))?;
        crate::dynamic::enable(&mut store, runtime, crate::units::Variant::Script, js)
            .map_err(|error| wasmtime::format_err!("{error:#}"))?;
        if let Some(budget) = options.microtask_budget {
            set_microtask_budget(&mut store, &runtime, budget)?;
        }
        if let Some(depth) = options.max_call_depth {
            set_max_call_depth(&mut store, &runtime, depth)?;
        }
        page.get_typed_func::<(), ()>(&mut store, crate::units::PAGE_START)?.call(&mut store, ())?;
        crate::load_timings::mark("instantiate");
        // The link order fixes where each script's unit lands, so linking the
        // largest (the most likely to be shared between pages) first keeps
        // its unit independent of the page's other scripts.
        let mut link_order: Vec<usize> = (0..external.len()).collect();
        link_order.sort_by_key(|&index| (std::cmp::Reverse(external[index].len()), index));
        let mut chain = crate::units::link_chain_seed(&id, js).unwrap_or_default();
        let mut entries: Vec<Option<std::result::Result<wasmtime::Func, String>>> = vec![None; external.len()];
        let mut failures = 0;
        for index in link_order {
            let next = crate::units::link_chain_next(&chain, external[index]);
            entries[index] = Some(match crate::units::linked_script(&mut store, &next, external[index]) {
                Ok(entry) => {
                    chain = next;
                    Ok(entry)
                }
                // Reported when the script's turn comes.
                Err(error) => Err(format!("{error:#}")),
            });
        }
        crate::preparation_memory::release();
        crate::load_timings::mark("link scripts");
        let linked = page.get_typed_func::<Option<wasmtime::Func>, i32>(&mut store, crate::units::PAGE_LINKED)?;
        for item in order {
            match item {
                PageScript::External(index) => match entries.get(*index).cloned().flatten() {
                    Some(Ok(entry)) => {
                        linked.call(&mut store, Some(entry))?;
                        // A script whose mapped data lost its file pages ran
                        // on zeros: the store is poisoned (placed_data).
                        crate::placed_data::runtime_intact(&mut store, &runtime).map_err(|error| wasmtime::format_err!("{error:#}"))?;
                    }
                    Some(Err(error)) => {
                        failures += 1;
                        guest_print(&mut store, &format!("error encountered {error}\n"))?;
                    }
                    None => bail!("no external script {index}"),
                },
                PageScript::Inline(source) => {
                    crate::units::run_inline_script(&mut store, &runtime, &page, source)?;
                }
            }
        }
        crate::load_timings::mark("scripts");
        page.get_typed_func::<(), i32>(&mut store, crate::units::PAGE_FINISH)?.call(&mut store, ())?;
        settle_tier_up(&mut store, &runtime);
        crate::placed_data::runtime_intact(&mut store, &runtime).map_err(|error| wasmtime::format_err!("{error:#}"))?;
        crate::load_timings::mark("event loop");
        crate::timings::gc_report(&store);
        crate::timings::runtime_names_report(&mut store, &runtime);
        crate::dynamic::retention_report(&mut store);
        let Some(wasmtime::Extern::Global(counted)) = page.get_export(&mut store, crate::units::PAGE_FAILURES) else {
            bail!("expected a page unit");
        };
        failures += counted.get(&mut store).i32().unwrap_or(0);
        ensure!(failures == 0, "{failures} of the page's scripts threw an uncaught exception");
        Ok(String::from_utf8(store.into_data().stdout)?)
    })()
    .map_err(|e| anyhow::anyhow!("{e:#}"))
}

/// How long a finished page waits for tier-up compiles already running when
/// OFFSCRIPT_TIER_SETTLE_MS is not set: 0, no wait, unless the process sets
/// one (`crate::set_tier_settle_default`; the CLI does).
static TIER_SETTLE_DEFAULT_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn set_tier_settle_default(ms: u64) {
    TIER_SETTLE_DEFAULT_MS.store(ms, std::sync::atomic::Ordering::Relaxed);
}

/// OFFSCRIPT_TIER_SETTLE_MS=N overrides the process default (0 turns the
/// wait off): see `settle_tier_up_compiles`.
fn settle_tier_up(store: &mut Store<Host>, runtime: &wasmtime::Instance) {
    static BOUND: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    let bound = *BOUND.get_or_init(|| {
        std::env::var("OFFSCRIPT_TIER_SETTLE_MS").ok().and_then(|value| value.parse().ok())
            .or_else(|| Some(TIER_SETTLE_DEFAULT_MS.load(std::sync::atomic::Ordering::Relaxed)))
            .filter(|&ms| ms != 0)
    });
    if let Some(ms) = bound {
        let settled = crate::embedding::settle_tier_up_compiles(store, std::time::Duration::from_millis(ms));
        if crate::timings::enabled() { eprintln!("[timings] tier-up compiles settled at exit: {settled}"); }
    }
    if crate::call_feedback::stats() {
        eprintln!("offscript-direct-call-counts: {}", crate::dynamic::direct_call_counts(store, runtime));
    }

}

/// Output as the guest's would be: streamed, or kept with the store's.
fn guest_print(store: &mut Store<Host>, text: &str) -> Result<()> {
    if store.data().stream_output {
        use std::io::Write;
        let mut output = std::io::stdout().lock();
        output.write_all(text.as_bytes())?;
        output.flush()?;
    } else {
        store.data_mut().stdout.extend(text.as_bytes());
    }
    Ok(())
}

fn run_module(engine: &Engine, module: &Module, options: RunOptions) -> Result<String> {
    run_module_with_script(engine, module, options, None, false, None)
}

/// Run a script program whose native code is already loaded (for instance a
/// `.cwasm` deserialized by a standalone executable): nothing is compiled
/// unless the module links against a separately compiled runtime. `engine`
/// must be configured as `options` would configure it (`runtime_config`
/// with `initial_heap_bytes` and fuel) or the module would not have loaded.
pub fn run_precompiled_module(engine: &Engine, module: &Module, options: RunOptions) -> anyhow::Result<String> {
    run_module(engine, module, options).map_err(|e| anyhow::anyhow!("{e:#}"))
}

fn run_module_with_script(
    engine: &Engine, module: &Module, options: RunOptions,
    script: Option<(crate::embedding::LazyScriptUnit, Module)>,
    tiered: bool,
    reclaim: Option<fn() -> bool>,
) -> Result<String> {
    run_module_preloaded(engine, module, options, script, None, tiered, reclaim, None, None)
}

/// Run a linked ES-module loader entry under the requested function policy.
pub fn run_module_graph(wasm: &[u8], options: RunOptions, lazy: crate::lazy::LazyOptions) -> anyhow::Result<String> {
    (|| -> Result<String> {
        let engine = run_engine(&options)?;
        let module = crate::units::cached_module_for(&engine, wasm, None)
            .map_err(|error| wasmtime::format_err!("{error:#}"))
            .context("Wasmtime validation/compilation")?;
        crate::load_timings::mark("program native");
        let module_lazy = crate::dynamic::tiered_modules().then(|| std::sync::Arc::new(lazy));
        let tiered = module_lazy.as_ref().is_some_and(|policy| policy.tier_threshold.is_some_and(|threshold| threshold != 0));
        run_module_preloaded(&engine, &module, options, None, None, tiered, None, None, module_lazy)
    })().map_err(|e| anyhow::anyhow!("{e:#}"))
}

// Standalone scripts and HTTP workers use the same page shell. Only retry
// when a cached record can be rejected before changing this Store.
fn link_tiered_script(
    store: &mut Store<Host>,
    runtime: Instance,
    unit: &crate::embedding::LazyScriptUnit,
    module: &Module,
    intl_parts: crate::intl_partition::Parts,
    recompile: Option<&dyn Fn(&crate::embedding::LazyScriptUnit) -> Result<(crate::embedding::LazyScriptUnit, Module)>>,
) -> Result<wasmtime::Func> {
    // As in engines::note_intl_names, never overwrite an
    // initialized buffer or discard a previously noted hint.
    if intl_parts != 0
        && let Some(base) = runtime.get_global(&mut *store, "global/fs_intl_base")
        && let Some(hint) = base.get(&mut *store).i32().filter(|v| *v < 0)
    {
        base.set(&mut *store, wasmtime::Val::I32(hint & !i32::from(intl_parts)))?;
    }
    match crate::embedding::link_lazy_script_unit(&mut *store, unit, module) {
        Ok(entry) => Ok(entry),
        // Ordinary relocation rejection precedes Store changes.
        // A retained name view damaged during linking can fail
        // later: abort that Store rather than retry it in place.
        Err(error) if unit.placed.is_some() && recompile.is_some() && unit.names_intact().is_ok() => {
            crate::load_timings::note(&format!("cached script unit failed to link, compiling it: {error:#}"));
            let (fresh, module) = recompile.unwrap()(unit)?;
            crate::embedding::link_lazy_script_unit(&mut *store, &fresh, &module)
                .map_err(|error| wasmtime::format_err!("{error:#}"))
        }
        Err(error) => Err(wasmtime::format_err!("{error:#}")),
    }
}

#[cfg(feature = "http")]
pub(crate) fn initialize_tiered_http(
    application: &crate::http::prepared::TieredApplication,
    epoch_deadline: u64,
) -> Result<(Store<Host>, Instance)> {
    use crate::http::prepared::TieredEntry;
    let options = crate::http::guest::runtime_options();
    let engine = application.runtime.engine();
    let modules = matches!(&application.entry, TieredEntry::Modules(_));
    let mut store = Store::new(engine, Host {
        // Only a prepared module graph can resolve imports. A classic HTTP
        // script must not fall through to the CLI's filesystem loader.
        allow_module_load: (!modules).then_some(false),
        module_lazy: modules.then(|| application.lazy.clone()),
        ..Host::default()
    });
    configure_gc_heap(&mut store);
    store.set_epoch_deadline(epoch_deadline);
    let (runtime, shell) = crate::units::instantiate(
        &mut store, &linker(engine)?, &application.runtime, &application.shell,
    )?;
    crate::shared_memory::enable(&mut store, &runtime)
        .map_err(|error| wasmtime::format_err!("{error:#}"))?;
    crate::dynamic::enable(&mut store, runtime, crate::units::Variant::Script, options)
        .map_err(|error| wasmtime::format_err!("{error:#}"))?;
    crate::dynamic::enable_from_env(&mut store, None)
        .map_err(|error| wasmtime::format_err!("{error:#}"))?;
    shell.get_typed_func::<(), ()>(&mut store, crate::units::PAGE_START)?.call(&mut store, ())?;
    match &application.entry {
        TieredEntry::Script(unit, module) => {
            let recompile = |unit: &crate::embedding::LazyScriptUnit| {
                let text = &unit.program.scripts.first().context("cached script text")?.text;
                crate::units::tier0_program_script_fresh(engine, text, options, &application.lazy)
                    .map_err(|error| wasmtime::format_err!("{error:#}"))
            };
            let entry = link_tiered_script(
                &mut store, runtime, unit, module, application.intl_parts, Some(&recompile),
            )?;
            let failed = shell.get_typed_func::<Option<wasmtime::Func>, i32>(
                &mut store, crate::units::PAGE_LINKED,
            )?.call(&mut store, Some(entry))?;
            ensure!(failed == 0, "HTTP startup failed: {}", String::from_utf8_lossy(&store.data().stdout));
        }
        TieredEntry::Modules(modules) => modules.evaluate(&mut store, runtime)?,
    }
    // PAGE_LINKED runs the initial microtask checkpoint. Do not run the
    // standalone event loop (PAGE_FINISH): HTTP dispatch owns subsequent turns.
    crate::placed_data::runtime_intact(&mut store, &runtime)
        .map_err(|error| wasmtime::format_err!("{error:#}"))?;
    crate::dynamic::prepare_http_program(&mut store)
        .map_err(|error| wasmtime::format_err!("{error:#}"))?;
    Ok((store, runtime))
}

// A private WASI descriptor for the CLI's top-level catch, passed only
// to runtimes that support it. Program stdout and stderr stay streamed.
// There is no additional buffer in the normal path. The unused output
// vector of a streaming Store holds at most one bounded diagnostic.
const UNCAUGHT_FD: i32 = 3;
const UNCAUGHT_LIMIT: usize = 16 * 1024;

fn run_module_preloaded(
    engine: &Engine, module: &Module, options: RunOptions,
    mut script: Option<(crate::embedding::LazyScriptUnit, Module)>,
    runtime: Option<Module>,
    tiered: bool,
    reclaim: Option<fn() -> bool>,
    recompile: Option<&dyn Fn(&crate::embedding::LazyScriptUnit) -> Result<(crate::embedding::LazyScriptUnit, Module)>>,
    module_lazy: Option<std::sync::Arc<crate::lazy::LazyOptions>>,
) -> Result<String> {
    // This standalone preparation batch is complete. Keep worker scratch
    // between consecutive compiles, but release it before execution allocates.
    crate::preparation_memory::release();
    let engine = engine.clone();
    let module = module.clone();
    {
        ensure!(
            module
                .exports()
                .all(|e| e.name() != "offscript.http.dispatch"),
            "HTTP programs must be run with `offscript serve`"
        );
        let mut instantiating = crate::timings::phase("load runtime and instantiate");
        // A unit's runtime carries its configuration (e.g. node_compat);
        // dynamic compilation must target that same runtime.
        let mut runtime_options = crate::JavascriptOptions::default();
        let runtime_module = match runtime {
            Some(runtime) => Some(runtime),
            None => match crate::units::runtime_id(&module) {
                Some(id) => {
                    let (runtime, options) = crate::units::script_runtime_module_with_options(&engine, &id)
                        .map_err(|error| wasmtime::format_err!("{error:#}"))?;
                    runtime_options = options;
                    Some(runtime)
                }
                None => None,
            },
        };
        if runtime_module.is_some() {
            crate::load_timings::mark("runtime native");
        }
        // A Tier 0 shell is shared by all sources, so unlike a native
        // unit its link function cannot embed the initial Intl batch.
        // Scan the borrowed entry once, even if creating several stores.
        let single_script = script.is_some();
        let intl_parts = script.as_ref()
            .and_then(|(unit, _)| unit.program.scripts.first())
            .map_or(0, |entry| crate::engines::intl_names(&[&entry.text]));
        // OFFSCRIPT_LOAD_PAGES=N runs the program in N stores that all stay
        // alive, as N pages of one process would (docs/lazy-compilation.md).
        let pages: usize = std::env::var("OFFSCRIPT_LOAD_PAGES")
            .ok()
            .and_then(|n| n.parse().ok())
            .filter(|&n| n >= 1)
            .unwrap_or(1);
        let linker = linker(&engine)?;
        // The CLI host gives an opt-in Node.js runtime (one that imports
        // offscript:node) the process's environment and working directory.
        let node = runtime_module.as_ref().unwrap_or(&module).imports().any(|import| import.module() == "offscript:node");
        let node_env: Option<Vec<(String, String)>> = node.then(|| {
            std::env::vars_os().filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?))).collect()
        });
        let node_cwd = node.then(|| std::env::current_dir().ok()?.into_os_string().into_string().ok()).flatten();
        let node_argv = if node { options.argv } else { None };
        let mut stores = Vec::with_capacity(pages);
        for page in 0..pages {
            let mut store = crate::cli_process_exit::RunStore::new(
                &engine,
                Host {
                    stream_output: options.stream_output && page == 0,
                    module_lazy: module_lazy.clone(),
                    node_env: node_env.clone(),
                    node_cwd: node_cwd.clone(),
                    node_argv: node_argv.clone(),
                    cli_io: node,
                    ..Host::default()
                },
            );
            if let Some(fuel) = options.fuel {
                store.set_fuel(fuel)?;
            }
            configure_gc_heap(&mut store);
            if page == 0 && crate::timings::enabled() {
                store.enable_gc_diagnostics();
                // OFFSCRIPT_TIMINGS=1 OFFSCRIPT_GC_TRACE=1 also prints
                // every collection and growth (`OFFSCRIPT_GC {...}` lines).
                if std::env::var_os("OFFSCRIPT_GC_TRACE").is_some() {
                    store.set_gc_trace_context(Some((0, 0)));
                }
            }
            let (runtime, instance) = match &runtime_module {
                Some(runtime) => {
                    let (runtime, unit) =
                        crate::units::instantiate(&mut store, &linker, runtime, &module)?;
                    crate::shared_memory::enable(&mut store, &runtime)
                        .map_err(|error| wasmtime::format_err!("{error:#}"))?;
                    crate::dynamic::enable(
                        &mut store,
                        runtime,
                        crate::units::Variant::Script,
                        runtime_options,
                    )
                    .map_err(|error| wasmtime::format_err!("{error:#}"))?;
                    (runtime, unit)
                }
                None => {
                    let instance = linker.instantiate(&mut store, &module)?;
                    crate::web_crypto::enable(&mut store, instance).map_err(|e|wasmtime::format_err!("{e:#}"))?;
                    crate::shared_memory::enable(&mut store, &instance)
                        .map_err(|error| wasmtime::format_err!("{error:#}"))?;
                    (instance, instance)
                }
            };
            if page == 0 {
                crate::load_timings::mark("instantiate");
                instantiating.take();
            }
            let instantiated = (page == 0).then(|| crate::timings::phase("run"));
            if (tiered || store.data().embedded.dynamic.as_ref().is_some_and(|state| state.is_tiered()))
                && store.data().embedded.dynamic.is_some()
                && std::env::var("OFFSCRIPT_TIER_ASYNC").as_deref() != Ok("0") {
                crate::dynamic::enable_from_env(&mut store, reclaim).map_err(|e| wasmtime::format_err!("{e:#}"))?;
            }
            if let Some(budget) = options.microtask_budget {
                set_microtask_budget(&mut store, &runtime, budget)?;
            }
            if let Some(depth) = options.max_call_depth {
                set_max_call_depth(&mut store, &runtime, depth)?;
            }
            let diagnostics = store.data().stream_output && crate::cli_process_exit::diagnostics();
            if diagnostics && let Some(set) = runtime.get_cached_func(&mut store, export_key!("offscript.uncaught_fd")) {
                set.typed::<i32, ()>(&*store)?.call(&mut store, UNCAUGHT_FD)?;
            }
            let result = (|| -> Result<i32> {
                if let Some((unit, module)) = &script {
                    if page == 0 && crate::load_timings::enabled() {
                        crate::load_timings::note(&format!(
                            "script transport bytes: wasm={} data={} names={} descriptors_and_source={}",
                            unit.unit.wasm.len(), unit.unit.data.len(),
                            unit.name_entries().map(|(_, bytes)| bytes.len()).sum::<usize>(),
                            unit.program.retained_bytes(),
                        ));
                    }
                    instance.get_typed_func::<(), ()>(&mut store, crate::units::PAGE_START)?.call(&mut store, ())?;
                    let entry = link_tiered_script(&mut store, runtime, unit, module, intl_parts, recompile)?;
                    // All stores now own their descriptors and linked guest data.
                    // Release the transport Wasm/data before guest allocations.
                    if page + 1 == pages { script = None; }
                    instance.get_typed_func::<Option<wasmtime::Func>, i32>(&mut store, crate::units::PAGE_LINKED)?
                        .call(&mut store, Some(entry))?;
                    let code = instance.get_typed_func::<(), i32>(&mut store, crate::units::PAGE_FINISH)?.call(&mut store, ())?;
                    #[cfg(feature = "http")]
                    if store.data().http.is_some() {
                        drive_host_fetches(&mut store, &runtime)?;
                    }
                    Ok(code)
                } else {
                    let code = instance.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
                        .context("expected an Offscript core Wasm artifact")?.call(&mut store, ())?;
                    #[cfg(feature = "http")]
                    if store.data().http.is_some() {
                        drive_host_fetches(&mut store, &runtime)?;
                    }
                    Ok(code)
                }
            })().with_context(|| {
                if diagnostics {
                    "guest execution".to_owned()
                } else {
                    format!("guest execution; output: {}", String::from_utf8_lossy(&store.data().stdout))
                }
            });
            drop(instantiated);
            if page == 0 {
                crate::timings::gc_report(&store);
                crate::timings::runtime_names_report(&mut store, &runtime);
                crate::dynamic::retention_report(&mut store);
                if std::env::var_os("OFFSCRIPT_FAULT_RANGES").is_some() {
                    if let Some(memory) = runtime.get_cached_memory(&mut store, export_key!("memory")) {
                        eprintln!("offscript-fault runtime linear range: {:#x} + {:#x}", memory.data_ptr(&store) as usize, memory.data_size(&store));
                    }
                    eprintln!("offscript-fault GC base: {:#x}, space ranges: {:?}", store.gc_heap_base_address(), store.gc_heap_space_ranges());
                }
                crate::load_timings::mark("top level");
                if crate::load_timings::memory_enabled() {
                    report_instance_memory(&mut store, &runtime, &instance);
                    crate::load_timings::mark("memory report");
                }
            } else {
                crate::load_timings::mark(&format!("page {}", page + 1));
            }
            // Settle completed guest turns even on an uncaught error, before
            // the CLI may retain the Store for process exit.
            settle_tier_up(&mut store, &runtime);
            crate::dynamic::flush_module_bodies(&mut store);
            if diagnostics && !store.data().stdout.is_empty() {
                // The page shell catches and counts failures; native units
                // rethrow. Both have already rendered the actual JS value.
                let text = String::from_utf8_lossy(&store.data().stdout);
                let message = text.trim_end_matches('\n');
                if std::env::var_os("OFFSCRIPT_WASM_BACKTRACE").as_deref() == Some(std::ffi::OsStr::new("1"))
                    && let Err(error) = &result
                {
                    bail!("{message}\n{error:#}");
                }
                bail!("{message}");
            }
            let code = result?;
            crate::placed_data::runtime_intact(&mut store, &runtime).map_err(|error| wasmtime::format_err!("{error:#}"))?;
            // No guest code runs on this store after its page has finished,
            // so tier-up work still pending (an open coalescing window or a
            // compile in flight) is dropped with the store, not compiled;
            // OFFSCRIPT_TIER_SETTLE_MS=N first lets compiles in flight
            // finish, for up to N ms, so they are stored for the next run.
            ensure!(code == 0, "guest returned exit code {code}");
            // A page's scripts each report their own uncaught exception.
            if let Some(wasmtime::Extern::Global(failures)) =
                instance.get_export(&mut store, crate::units::PAGE_FAILURES)
            {
                let failures = failures.get(&mut store).i32().unwrap_or(0);
                if single_script {
                    ensure!(failures == 0, "uncaught exception in script");
                } else {
                    ensure!(failures == 0, "{failures} of the page's scripts threw an uncaught exception");
                }
            }
            stores.push(store);
        }
        let output = String::from_utf8(std::mem::take(&mut stores[0].data_mut().stdout))?;
        drop(stores);
        crate::load_timings::mark(if crate::cli_process_exit::retaining() { "stores retained (process exit)" } else { "stores released" });
        Ok(output)
    }
}

/// Linear memories and tables of a program's instances, for load timings.
fn report_instance_memory<T>(store: &mut Store<T>, runtime: &Instance, unit: &Instance) {
    let mut instances = vec![("runtime", *runtime)];
    if unit != runtime {
        instances.push(("program", *unit));
    }
    for (label, instance) in instances {
        let exports: Vec<_> = instance
            .exports(&mut *store)
            .map(|export| export.into_extern())
            .collect();
        let (mut memory, mut memory_resident, mut tables, mut elements) = (0usize, Some(0u64), 0usize, 0u64);
        let mut ranges = Vec::new();
        for item in exports {
            match item {
                wasmtime::Extern::Memory(m) => {
                    let range = (m.data_ptr(&*store) as usize, m.data_size(&*store));
                    if ranges.contains(&range) { continue; }
                    ranges.push(range);
                    crate::load_timings::note(&format!("{label} linear range: {:#x} + {:#x}", range.0, range.1));
                    memory += range.1;
                    memory_resident = memory_resident.zip(crate::load_timings::range_resident(range.0, range.1))
                        .map(|(total, bytes)| total + bytes);
                }
                wasmtime::Extern::Table(t) => {
                    tables += 1;
                    elements += t.size(&*store);
                }
                _ => {}
            }
        }
        crate::load_timings::note(&format!(
            "{label}: exported linear memory {:.2} MiB ({} resident), {tables} exported tables with {elements} elements",
            memory as f64 / (1 << 20) as f64,
            memory_resident.map_or_else(|| "unknown".into(), |bytes| format!("{:.2} MiB", bytes as f64 / (1 << 20) as f64))
        ));
    }
    let gc_resident = crate::load_timings::range_resident(store.gc_heap_base_address(), store.gc_heap_capacity());
    eprintln!("offscript-fault GC base: {:#x}, space ranges: {:?}", store.gc_heap_base_address(), store.gc_heap_space_ranges());
    crate::load_timings::note(&format!(
        "GC heap: capacity {:.2} MiB, {} resident, {:.2} MiB allocated",
        store.gc_heap_capacity() as f64 / (1 << 20) as f64,
        gc_resident.map_or_else(|| "unknown".into(), |bytes| format!("{:.2} MiB", bytes as f64 / (1 << 20) as f64)),
        store.gc_heap_allocated_bytes() as f64 / (1 << 20) as f64
    ));
}

pub fn execute(wasm: &[u8]) -> anyhow::Result<Execution> {
    execute_inner(wasm).map_err(|error| anyhow::anyhow!("{error:#}"))
}

/// Execute a complete script without fuel instrumentation, for guest-timed benchmarks.
pub fn execute_javascript(wasm: &[u8]) -> anyhow::Result<String> {
    let module = (|| -> Result<_> {
        let engine = engine(false)?;
        Module::new(&engine, wasm).context("Wasmtime validation/compilation")
    })()
    .map_err(|error| anyhow::anyhow!("{error:#}"))?;
    execute_javascript_module(&module)
}

/// Execute a previously compiled module in a fresh store. Its engine must have
/// fuel metering disabled. Reusing the module avoids recompilation while each
/// invocation retains independent guest state.
pub fn execute_javascript_module(module: &Module) -> anyhow::Result<String> {
    anyhow::ensure!(
        !module.engine().get_consume_fuel(),
        "prepared JavaScript execution requires fuel metering to be disabled"
    );
    let (store, _) =
        initialize(module.engine(), module, false).map_err(|error| anyhow::anyhow!("{error:#}"))?;
    Ok(String::from_utf8(store.into_data().stdout)?)
}

fn execute_inner(wasm: &[u8]) -> Result<Execution> {
    let engine = engine(true)?;
    let module = Module::new(&engine, wasm).context("Wasmtime validation/compilation")?;
    let (store, _) = initialize(&engine, &module, true)?;
    let fuel = FUEL_LIMIT - store.get_fuel()?;
    Ok(Execution {
        stdout: String::from_utf8(store.into_data().stdout)?,
        fuel,
    })
}

/// The Wasm stack [`runtime_config`] gives the guest. The runtime's default
/// call depth (1,000 nested calls, `offscript.max_call_depth`) is chosen for
/// it: the deepest recursion that goes through getters, `toString`, Proxy
/// traps and built-ins measured about 1.2 KiB of stack per counted call, plain
/// recursion about 0.45 KiB, so at most about 1.2 MiB of these 2 MiB are used
/// before the guard throws a RangeError (docs/stack-overflow.md). An embedder
/// that builds its own configuration should keep its depth limit at or below
/// `max_wasm_stack / RECOMMENDED_STACK_PER_CALL` (see [`set_max_call_depth`]).
pub const WASM_STACK_BYTES: usize = 2 * 1024 * 1024;

/// Stack to budget for one counted call when choosing a call depth limit.
pub const RECOMMENDED_STACK_PER_CALL: usize = 2 * 1024;

/// Native stack for every thread of this crate that runs guest code: at least
/// [`WASM_STACK_BYTES`] plus 2 MiB for the host frames beneath and around the
/// Wasm stack, and for the compiler that runs on the same threads. Wasmtime
/// does not look at the native stack: it limits Wasm to `max_wasm_stack` below
/// the stack pointer where the guest was entered. A thread with less stack
/// than that does not trap on deep recursion that gets past the call depth
/// guard; it overflows its native stack and kills the process (SIGSEGV).
pub const GUEST_THREAD_STACK_BYTES: usize = 16 * 1024 * 1024;

const _: () = assert!(GUEST_THREAD_STACK_BYTES >= WASM_STACK_BYTES + 2 * 1024 * 1024);

/// A thread builder with [`GUEST_THREAD_STACK_BYTES`] of stack, for any thread
/// that compiles or runs guest code. Rust's default for spawned threads is
/// 2 MiB.
pub fn guest_thread_builder() -> std::thread::Builder {
    std::thread::Builder::new().stack_size(GUEST_THREAD_STACK_BYTES)
}

/// Run `work` on a new thread with [`GUEST_THREAD_STACK_BYTES`] of stack and
/// return its result, resuming its panic if it had one. For an entry point
/// that runs guest code on a thread it did not spawn, such as `main`, whose
/// stack is the process's limit (usually 8 MiB, but whatever `ulimit -s` says),
/// or a test thread.
pub fn with_guest_stack<R: Send>(work: impl FnOnce() -> R + Send) -> R {
    std::thread::scope(|scope| {
        guest_thread_builder()
            .name("offscript-guest".into())
            .spawn_scoped(scope, work)
            .expect("spawning the guest thread")
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// The share of the GC heap that the last collection's live set, with the
/// collector's reserve, uses right after the heap grows
/// (`Store::set_gc_heap_growth_target`): 33% makes the heap three times the
/// live set with the generational and mark-compact collectors, and each
/// semi-space three times it with the copying collector (whose reserve is
/// twice the live bytes). Wasmtime's default doubles the heap instead
/// (docs/gc-heap.md).
pub const GC_HEAP_GROWTH_TARGET_PERCENT: u8 = 33;

/// With the mark-compact collector, the share of the heap the last live set
/// may fill before the heap grows rather than collects (Wasmtime's default is
/// 50%). Mark-compact has no reserve, so the same growth target makes its
/// heap half a copying heap's (three times the live set at growth, against
/// six), with the same allocation between collections at 50%. Each of its
/// collections costs more instructions per live byte than a copying one (a
/// trace, then a pass that updates and moves the live objects), and 40%
/// keeps more free space in small heaps: a 1.9 MB live set in a 4 MiB heap
/// grows to 5.4 MiB instead of collecting every 2 MiB (app-generators: 13%
/// more instructions than copying at 50%, 4% at 40%; docs/gc-generational.md).
pub const MARK_COMPACT_TARGET_UTILIZATION_PERCENT: u8 = 40;

/// A GC heap sized by its live set L (the bytes the last collection kept), for
/// embedders that want a tighter heap for large live sets or a hard cap
/// ([`configure_gc_heap_policy`]): the heap becomes `small_ratio_percent`
/// percent of the capacity L requires while L is at most `small_live_bytes`,
/// `large_ratio_percent` percent from `large_live_bytes`, and in between a
/// ratio falling linearly in log(L). The heap collects rather than grows while
/// it keeps half of that headroom after the allocation, grows by at least a
/// quarter of its size, and never grows past `max_capacity_bytes` (`None`: only
/// the store's resource limiter bounds it), collecting instead. With the
/// generational collector (the default) and the mark-compact one, the capacity
/// L requires is L, so a ratio of 300% makes the heap three times the live set
/// (the generational collector's L is that of its last full collection, and
/// its nursery is inside the heap). With the copying collector it is 2L (both
/// semi-spaces, both resident), so the same ratio makes the heap six times L,
/// and a cap holds half the live data.
///
/// The default is three times the live set's requirement at every size, the
/// proportion of [`configure_gc_heap`]. Offscript's own stores keep that:
/// tighter large ratios save memory on large live sets for more collection
/// work (docs/memory.md has the measurements, with the copying collector).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GcHeapPolicy {
    pub small_ratio_percent: u32,
    pub small_live_bytes: usize,
    pub large_ratio_percent: u32,
    pub large_live_bytes: usize,
    pub max_capacity_bytes: Option<usize>,
}

impl Default for GcHeapPolicy {
    fn default() -> Self {
        Self {
            small_ratio_percent: 300,
            small_live_bytes: 4 << 20,
            large_ratio_percent: 300,
            large_live_bytes: 64 << 20,
            max_capacity_bytes: None,
        }
    }
}

/// Offscript's GC heap policy for a store: grow in proportion to the live
/// set ([`GC_HEAP_GROWTH_TARGET_PERCENT`]) rather than doubling. The heap
/// still grows only when a collection leaves less than half of it free
/// (Wasmtime's grow-or-collect heuristic), or with the mark-compact
/// collector, when the live set fills more than
/// [`MARK_COMPACT_TARGET_UTILIZATION_PERCENT`] of it. The stores this crate creates for
/// scripts call it; an embedder creating its own store should too, or call
/// [`configure_gc_heap_policy`] instead.
pub fn configure_gc_heap<T>(store: &mut Store<T>) {
    store
        .set_gc_heap_growth_target(Some(GC_HEAP_GROWTH_TARGET_PERCENT))
        .expect("the growth target is in range");
    if matches!(
        store.engine().get_collector(),
        Some(wasmtime::Collector::MarkCompact | wasmtime::Collector::Generational)
    ) {
        store
            .set_gc_heap_target_utilization(MARK_COMPACT_TARGET_UTILIZATION_PERCENT)
            .expect("the target utilization is in range");
    }
}

/// Size `store`'s GC heap by `policy`. Fails if a ratio is not above 100%.
pub fn configure_gc_heap_policy<T>(store: &mut Store<T>, policy: GcHeapPolicy) -> wasmtime::Result<()> {
    store.set_gc_heap_live_policy(Some((
        policy.small_ratio_percent,
        policy.small_live_bytes,
        policy.large_ratio_percent,
        policy.large_live_bytes,
        policy.max_capacity_bytes.unwrap_or(0),
    )))
}

/// Offscript's default Wasmtime configuration, without fuel metering.
///
/// The 8 MiB initial GC heap capacity amortizes collection for allocation-heavy
/// scripts with small live sets. Pages are committed on access, and the heap
/// can still grow. Embedders can override this with `gc_heap_initial_size`
/// before constructing an engine and using `execute_javascript_module`.
///
/// Wasmtime compiles a module's functions on every CPU the process may use
/// (its `parallel-compilation` feature, on by default; Rayon's thread pool,
/// `RAYON_NUM_THREADS`); `parallel_compilation(false)` compiles on the
/// calling thread, as the Test262 executor does (docs/compiler-throughput.md).
pub fn runtime_config() -> Config {
    let mut config = Config::new();
    config
        .collector(collector_from_environment())
        .wasm_gc(true)
        .wasm_function_references(true)
        .wasm_exceptions(true)
        .compiler_inlining(INLINING)
        .gc_heap_initial_size(8 * 1024 * 1024)
        // Four times Wasmtime's default, so that the call depth the runtime
        // allows (RECOMMENDED_STACK_PER_CALL above) fits with room to spare.
        .max_wasm_stack(WASM_STACK_BYTES)
        // Lets a SharedArrayBuffer create the cluster's shared memory; no
        // generated code changes (docs/atomics.md).
        .shared_memory(true)
        // Hosts call guest functions only through exports, so other functions
        // need no host entry trampolines (docs/large-scripts.md).
        .offscript_host_entries_for_exports_only(true)
        // Units compiled while their script waits (inline scripts, `eval`,
        // `Function`: `units::quick_module`) compile quickly
        // (docs/compiler-throughput.md).
        .offscript_quick_compiler(Some(quick_compiler()));
    // OFFSCRIPT_PERF_MAP=1 writes /tmp/perf-<pid>.map, so `perf record` can
    // name the Wasm functions of the program and runtime it samples
    // (scripts/bench.py profile).
    // Experiment hooks: Wasmtime's inlining thresholds.
    for (variable, flag) in [("OFFSCRIPT_INLINE_SMALL", "wasmtime_inlining_small_callee_size"),
        ("OFFSCRIPT_INLINE_SUM", "wasmtime_inlining_sum_size_threshold")] {
        if let Ok(value) = std::env::var(variable) {
            unsafe { config.cranelift_flag_set(flag, &value); }
        }
    }
    // Experiment hook: run Cranelift's IR verifier between passes.
    if std::env::var_os("OFFSCRIPT_VERIFY_CLIF").is_some() {
        config.cranelift_debug_verifier(true);
    }
    // Experiment hook: write every compiled function's CLIF into this directory.
    if let Some(directory) = std::env::var_os("OFFSCRIPT_EMIT_CLIF") {
        config.emit_clif(std::path::Path::new(&directory));
    }
    if crate::tier0::profiling::enabled()
        || std::env::var_os("OFFSCRIPT_PERF_MAP").is_some_and(|value| value != "0")
    {
        config.profiler(wasmtime::ProfilingStrategy::PerfMap);
    }
    config
}

/// The collector `runtime_config` selects: the generational collector (a
/// nursery over the mark-compact old space, docs/gc-generational.md) unless
/// `OFFSCRIPT_GC=copying` selects Wasmtime's copying collector or
/// `OFFSCRIPT_GC=mark-compact` the mark-compact one alone. An artifact
/// compiled for one collector is refused by an engine using another, and the
/// engine's compatibility hash, which keys the native-code caches, differs.
/// Embedders select one with `Config::collector`.
pub fn collector_from_environment() -> wasmtime::Collector {
    match std::env::var("OFFSCRIPT_GC").as_deref() {
        Ok("copying") => wasmtime::Collector::Copying,
        Ok("mark-compact") => wasmtime::Collector::MarkCompact,
        _ => wasmtime::Collector::Generational,
    }
}

/// The quick compiler's Cranelift settings (`runtime_config`): no
/// optimization, the usual register allocator. Compiles 12-37% faster than
/// the engine's own settings for 4-11% more code and at most 1% more
/// instructions in the program's code (docs/compiler-throughput.md).
/// Measurement only: `OFFSCRIPT_QUICK_COMPILER=speed` gives quick units the
/// engine's optimization, `single_pass` adds Cranelift's single-pass
/// register allocator, which Wasmtime does not support for untrusted code.
fn quick_compiler() -> (wasmtime::OptLevel, wasmtime::RegallocAlgorithm) {
    use wasmtime::{OptLevel, RegallocAlgorithm};
    match std::env::var("OFFSCRIPT_QUICK_COMPILER").as_deref() {
        Ok("speed") => (OptLevel::Speed, RegallocAlgorithm::Backtracking),
        Ok("single_pass") => (OptLevel::None, RegallocAlgorithm::SinglePass),
        _ => (OptLevel::None, RegallocAlgorithm::Backtracking),
    }
}

/// Module-wide inlining retains compiler IR for every function: compiling
/// `print(1)`'s whole module peaks at 1,038 MiB with it and 105 MiB without.
/// The library's unit tests compile dozens of whole modules on four threads,
/// so they compile without it (as the Test262 executor does); their Wasm is
/// the same, and every other build, including the integration tests, inlines.
#[cfg(not(test))]
const INLINING: wasmtime::Inlining = wasmtime::Inlining::Yes;
#[cfg(test)]
const INLINING: wasmtime::Inlining = wasmtime::Inlining::No;

pub(crate) fn engine(metered: bool) -> Result<Engine> {
    let mut config = runtime_config();
    config.consume_fuel(metered);
    Engine::new(&config)
}

pub(crate) fn initialize(
    engine: &Engine,
    module: &Module,
    metered: bool,
) -> Result<(Store<Host>, Instance)> {
    initialize_with_deadline(engine, module, metered, 1)
}

pub(crate) fn initialize_with_deadline(
    engine: &Engine,
    module: &Module,
    metered: bool,
    epoch_deadline: u64,
) -> Result<(Store<Host>, Instance)> {
    let linker = linker(engine)?;
    let mut store = Store::new(engine, Host::default());
    configure_gc_heap(&mut store);
    // Profiling advances epochs only after startup. Other engines ignore this.
    store.set_epoch_deadline(epoch_deadline);
    if metered {
        store.set_fuel(FUEL_LIMIT)?;
    }
    let instance = linker.instantiate(&mut store, module)?;
    crate::web_crypto::enable(&mut store, instance).map_err(|e|wasmtime::format_err!("{e:#}"))?;
    crate::shared_memory::enable(&mut store, &instance)
        .map_err(|error| wasmtime::format_err!("{error:#}"))?;
    #[cfg(not(target_arch = "wasm32"))]
    crate::tier2::enable_host_whole(&mut store, instance)?;
    let run = instance.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")?;
    let code = run.call(&mut store, ()).with_context(|| {
        format!(
            "guest execution; output: {}",
            String::from_utf8_lossy(&store.data().stdout)
        )
    })?;
    ensure!(code == 0, "guest returned exit code {code}");
    if let Some(setup) = instance.get_func(&mut store, "offscript.setup") {
        let setup = setup.typed::<(), ()>(&store)?;
        let start = std::time::Instant::now();
        setup.call(&mut store, ())?;
        store.data_mut().setup_time = start.elapsed();
    }
    Ok((store, instance))
}

pub(crate) fn linker(engine: &Engine) -> Result<Linker<Host>> {
    let mut linker = Linker::new(engine);
    crate::embedding::link_page(&mut linker)?;
    crate::test262_agents::link(&mut linker)?;
    linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_write",
        |mut caller: Caller<'_, Host>,
         fd: i32,
         iovs: i32,
         count: i32,
         written: i32|
         -> Result<i32> {
            caller.data_mut().import_calls += 1;
            let diagnostic = fd == UNCAUGHT_FD && caller.data().stream_output && crate::cli_process_exit::diagnostics();
            ensure!(fd == 1 || fd == 2 || diagnostic, "unsupported file descriptor {fd}");
            ensure!(
                iovs >= 0 && count >= 0 && written >= 0,
                "invalid fd_write arguments"
            );
            let memory = caller
                .get_cached_export(export_key!("memory"))
                .and_then(|e| e.into_memory())
                .context("missing guest memory")?;
            let (data, host) = memory.data_and_store_mut(&mut caller);
            let read_u32 = |offset: usize| -> Result<usize> {
                let bytes = data
                    .get(offset..offset.checked_add(4).context("pointer overflow")?)
                    .context("out-of-bounds iovec")?;
                Ok(u32::from_le_bytes(bytes.try_into().unwrap()) as usize)
            };
            let mut bytes = Vec::new();
            let mut total = 0u32;
            for index in 0..count as usize {
                let iovec = (iovs as usize)
                    .checked_add(index.checked_mul(8).context("iovec overflow")?)
                    .context("iovec overflow")?;
                let start = read_u32(iovec)?;
                let len = read_u32(iovec + 4)?;
                let end = start.checked_add(len).context("buffer overflow")?;
                let slice = data.get(start..end).context("out-of-bounds write")?;
                total = total.checked_add(len as u32).context("fd_write size overflow")?;
                if diagnostic {
                    // Bound the copy itself, even for a single huge iovec.
                    // A long message can span several fd_write calls.
                    let remaining = UNCAUGHT_LIMIT.saturating_sub(host.stdout.len());
                    host.stdout.extend_from_slice(&slice[..len.min(remaining)]);
                    if len > remaining && host.stdout.len() == UNCAUGHT_LIMIT {
                        host.stdout.extend_from_slice(b"... [truncated]");
                    }
                } else {
                    bytes.extend_from_slice(slice);
                }
            }
            memory.write(&mut caller, written as usize, &total.to_le_bytes())?;
            if diagnostic {
                return Ok(0);
            }
            if caller.data().stream_output {
                use std::io::Write;
                if fd == 1 {
                    let mut output = std::io::stdout().lock();
                    output.write_all(&bytes)?;
                    output.flush()?;
                } else {
                    let mut output = std::io::stderr().lock();
                    output.write_all(&bytes)?;
                    output.flush()?;
                }
            } else {
                caller.data_mut().stdout.extend(bytes);
            }
            Ok(0)
        },
    )?;
    linker.func_wrap(
        "wasi_snapshot_preview1",
        "proc_exit",
        |mut caller: Caller<'_, Host>, code: i32| -> Result<()> {
            caller.data_mut().import_calls += 1;
            bail!("unexpected proc_exit({code}); the host calls the run export")
        },
    )?;
    linker.func_wrap(
        "wasi:io/poll@0.2.1",
        "poll",
        |mut caller: Caller<'_, Host>, _ptr: i32, len: i32, _out: i32| -> Result<()> {
            caller.data_mut().import_calls += 1;
            ensure!(
                len == 0,
                "asynchronous polling unsupported in the demo host"
            );
            Ok(())
        },
    )?;
    linker.func_wrap(
        "wasi:clocks/monotonic-clock@0.2.1",
        "subscribe-duration",
        |mut caller: Caller<'_, Host>, _duration: i64| -> Result<i32> {
            caller.data_mut().import_calls += 1;
            bail!("timers unsupported in the demo host")
        },
    )?;
    Ok(linker)
}

#[cfg(test)]
mod uint8_fallback_probe {
    use super::*;

    #[test]
    #[ignore = "manual allocation and host-call profile"]
    fn measure() {
        for (label, key) in [
            ("integer", "'0'"),
            ("leading_zero", "'01'"),
            ("fractional", "'1.5'"),
            ("infinity", "'Infinity'"),
        ] {
            let source = format!(
                "var a = new Uint8Array(2); var i=0; while(i<10) {{ var x=a[{key}]; i++; }}"
            );
            let artifact = crate::compile_javascript(&source).unwrap();
            let engine = engine(false).unwrap();
            let counted = crate::benchmark::instrument_allocations(&artifact.wat);
            let module = Module::new(&engine, counted).unwrap();
            let (mut store, instance) = initialize(&engine, &module, false).unwrap();
            let allocations = instance
                .get_global(&mut store, "offscript.allocations")
                .unwrap()
                .get(&mut store)
                .i64()
                .unwrap();
            let numbers = instance
                .get_global(&mut store, "offscript.number_allocations")
                .unwrap()
                .get(&mut store)
                .i64()
                .unwrap();
            println!(
                "uint8-probe {label}: calls={} gc_allocations={allocations} number_allocations={numbers}",
                store.data().import_calls
            );
        }
    }
}

#[cfg(test)]
mod membership_allocation_probe {
    use super::*;

    #[test]
    #[ignore = "manual property-membership allocation profile"]
    fn measure() {
        let source = "var a = [1]; var i = 0; while (i < 100) { var present = 0 in a; i++; }";
        let artifact = crate::compile_javascript(source).unwrap();
        let engine = engine(false).unwrap();
        let module = Module::new(&engine, crate::benchmark::instrument_allocations(&artifact.wat)).unwrap();
        let (mut store, instance) = initialize(&engine, &module, false).unwrap();
        let allocations = instance.get_global(&mut store, "offscript.allocations").unwrap().get(&mut store).i64().unwrap();
        let numbers = instance.get_global(&mut store, "offscript.number_allocations").unwrap().get(&mut store).i64().unwrap();
        println!("membership-probe calls={} gc_allocations={allocations} number_allocations={numbers}", store.data().import_calls);
    }
}

/// Modules compile host entries only for exports
/// (`Config::offscript_host_entries_for_exports_only`, docs/large-scripts.md):
/// every way the host enters guest code must go through an export. This
/// program drives each of them that a script reaches (the run export,
/// microtasks, timers, FinalizationRegistry cleanup, lazily loaded engines,
/// dynamic eval and Function units, shared memory and Atomics.waitAsync,
/// generators and async functions); a raw function reference called from
/// the host would abort the process instead of finishing.
#[cfg(test)]
mod host_entry_tests {
    #[test]
    fn native_compiler_is_lazy_across_metadata_and_deserialization() {
        use std::hash::{Hash, Hasher};
        let mut config = crate::runtime_config();
        config.compiler_inlining(wasmtime::Inlining::No)
            .offscript_quick_compiler(Some((wasmtime::OptLevel::None, wasmtime::RegallocAlgorithm::Backtracking)));
        let engine = wasmtime::Engine::new(&config).unwrap();
        let hash = |engine: &wasmtime::Engine| {
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            engine.precompile_compatibility_hash().hash(&mut hash);
            hash.finish()
        };
        let before = hash(&engine);
        assert!(engine.get_cranelift_opt_level().is_some());
        assert!(engine.get_native_unwind_info().is_some());
        assert!(engine.offscript_has_quick_compiler());
        assert!(!engine.offscript_compiler_initialized());
        let wasm = b"(module (func (export \"answer\") (result i32) i32.const 42))";
        let bytes = wasmtime::Module::new(&engine, wasm).unwrap().serialize().unwrap();
        assert!(engine.offscript_compiler_initialized());
        assert_eq!(hash(&engine), before);
        let fresh = wasmtime::Engine::new(&config).unwrap();
        assert_eq!(hash(&fresh), before);
        // SAFETY: produced above with this exact configuration.
        let module = unsafe { wasmtime::Module::deserialize(&fresh, &bytes) }.unwrap();
        let mut store = wasmtime::Store::new(&fresh, ());
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
        assert_eq!(instance.get_typed_func::<(), i32>(&mut store, "answer").unwrap().call(&mut store, ()).unwrap(), 42);
        assert!(!fresh.offscript_compiler_initialized());
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    let mut builder = wasmtime::CodeBuilder::new(&fresh);
                    builder.wasm_binary_or_text(wasm, None).unwrap().offscript_quick(true);
                    builder.compile_module().unwrap();
                });
            }
        });
        assert!(fresh.offscript_compiler_initialized());
        assert_eq!(hash(&fresh), before);
        // Invalid compiler settings continue to fail during Engine creation.
        unsafe { config.cranelift_flag_set("not_a_flag", "true"); }
        assert!(wasmtime::Engine::new(&config).is_err());
    }

    #[test]
    fn tiered_standalone_cached_runtime_never_initializes_native_compiler() {
        run(|| {
            // The cache is optional in production; this checks its packaged
            // tier-0 artifacts rather than the deliberately uncached fallback.
            if crate::runtime_cache::FileStore::open().is_none() { return; }
            let lazy = crate::lazy::LazyOptions {
                tier_threshold: Some(u32::MAX), batch_bytes: 1, ..Default::default()
            };
            assert_eq!(super::run_lazy_program("print('seed');", &lazy, Default::default()).unwrap(), "seed\n");
            let engine = super::run_engine(&Default::default()).unwrap();
            let options = Default::default();
            let shell = crate::units::tier0_program_shell(&engine, options).unwrap();
            assert!(!engine.offscript_compiler_initialized(), "fixed shell cache miss");
            let (unit, module, _) = crate::units::tier0_program_script(
                &engine, "function answer() { return 42; } print(answer());".into(), options, &lazy,
            ).unwrap();
            assert!(!engine.offscript_compiler_initialized(), "fixed entry cache miss");
            let output = super::run_module_with_script(&engine, &shell, Default::default(), Some((unit, module)), true, None).unwrap();
            assert_eq!(output, "42\n");
            assert!(!engine.offscript_compiler_initialized());
        });
    }

    #[test]
    fn owned_lazy_source_survives_preparation_cache_and_promotion() {
        run(|| {
            for threshold in [2, u32::MAX] {
                for value in ["owned-ascii", "owned-🙂"] {
                    let lazy = crate::lazy::LazyOptions {
                        tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default()
                    };
                    let function = format!("function ownedSource() {{ return '{value}'; }}");
                    let mut source = format!("{function}\nprint(ownedSource() + ' ' + ownedSource() + ' ' + ownedSource.toString());\n// {threshold} ");
                    source.extend(std::iter::repeat_n('x', 70_000));
                    source.shrink_to_fit();
                    let address = source.as_ptr();
                    let expected = format!("{value} {value} {function}\n");
                    // Keep the prepared program while checking ownership:
                    // unrelated tests may evict its registry entry meanwhile.
                    let engine = super::run_engine(&Default::default()).unwrap();
                    let shell = crate::units::tier0_program_shell(&engine, Default::default()).unwrap();
                    let (unit, module, _) = crate::units::tier0_program_script(
                        &engine, std::borrow::Cow::Owned(source), Default::default(), &lazy).unwrap();
                    let retained = unit.program.scripts[0].text.clone();
                    assert_eq!(retained.as_ptr(), address, "source buffer was copied");
                    assert_eq!(super::run_module_with_script(&engine, &shell, Default::default(),
                        Some((unit, module)), true, None).unwrap(), expected);
                    // Restore the same source in another realm through the
                    // public owned entry, preserving reflection and promotion.
                    assert_eq!(super::run_lazy_program_owned_with_reclaimers(
                        retained.to_string(), &lazy, Default::default(), None, None).unwrap(), expected);
                    assert_eq!(retained.as_ptr(), address);
                }
            }
            // The owned entry also preserves native-only lazy execution.
            assert_eq!(super::run_lazy_program_owned_with_reclaimers(
                "function ownedNative() { return 42; } print(ownedNative());".into(),
                &Default::default(), Default::default(), None, None).unwrap(), "42\n");
        });
    }

    #[test]
    fn tiered_standalone_uses_linked_shell_and_drains_jobs() {
        run(|| {
            for threshold in [2, u32::MAX] {
                let lazy = crate::lazy::LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
                for (source, expected) in [
                    (include_str!("../tests/js/tier0-standalone-shell.js"), include_str!("../tests/js/tier0-standalone-shell.stdout")),
                    (include_str!("../tests/js/tier0-factory-native-child.js"), include_str!("../tests/js/tier0-factory-native-child.stdout")),
                    (include_str!("../tests/js/tier0-suspension-async.js"), include_str!("../tests/js/tier0-suspension-async.stdout")),
                ] {
                    for _ in 0..2 {
                        assert_eq!(super::run_lazy_program(source, &lazy, Default::default()).unwrap(), expected);
                    }
                }
                assert!(super::run_lazy_program("throw new Error('standalone failure')", &lazy, Default::default())
                    .unwrap_err().to_string().contains("uncaught exception in script"));
            }
        });
    }

    const PROGRAM: &str = r#"
var log = [];
setTimeout(function () { log.push('timeout'); }, 0);
queueMicrotask(function () { log.push('microtask'); });
Promise.resolve(1).then(function (v) { log.push('then ' + v); });
(async function () { await null; log.push('async'); })();
function* g() { yield 1; yield 2; } for (var v of g()) log.push('gen ' + v);
// Cleanup runs when a collection finds the target dead, which this cannot
// time; its drain is guest code either way.
var cleaned = [];
var registry = new FinalizationRegistry(function (held) { cleaned.push(held); });
registry.register({}, 'x');
log.push('regexp ' + /a(b+)c/.exec('xabbc')[1]);
log.push('normalize ' + 'é'.normalize('NFD').length);
DYNAMIC
var sab = new SharedArrayBuffer(16), ia = new Int32Array(sab);
Atomics.add(ia, 0, 5);
log.push('atomics ' + Atomics.load(ia, 0) + ' ' + Atomics.waitAsync(ia, 1, 0, 1).async);
setTimeout(function () { print(log.join(', ')); }, 1);
"#;

    fn run(f: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(f)
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn linked_units_enter_guest_code_only_through_exports() {
        run(|| {
            let source = PROGRAM.replace(
                "DYNAMIC",
                "log.push('eval ' + eval('1 + 2')); log.push('Function ' + Function('a', 'return a * 2')(21));",
            );
            let artifact = crate::units::compile_script(&source, Default::default()).unwrap();
            let output = super::run_program(&artifact.wasm, super::RunOptions::default()).unwrap();
            assert_eq!(
                output,
                "gen 1, gen 2, regexp bb, normalize 2, eval 3, Function 42, atomics 5 true, \
                 microtask, then 1, async, timeout\n"
            );
        });
    }

    #[test]
    fn whole_modules_enter_guest_code_only_through_exports() {
        run(|| {
            let artifact = crate::compile_javascript(&PROGRAM.replace("DYNAMIC", "")).unwrap();
            let output = super::execute_javascript(&artifact.wasm).unwrap();
            assert_eq!(
                output,
                "gen 1, gen 2, regexp bb, normalize 2, atomics 5 true, \
                 microtask, then 1, async, timeout\n"
            );
        });
    }
}

#[cfg(test)]
mod call_depth_tests {
    use super::{GUEST_THREAD_STACK_BYTES, RECOMMENDED_STACK_PER_CALL, WASM_STACK_BYTES};

    const RECURSION: &str = r#"
        var depth = 0;
        try {
          (function recurse() { depth++; recurse(); })();
        } catch (e) {
          console.log(e.name + ' ' + e.message + ' at ' + depth);
        }
    "#;

    /// The smallest stack the host contract allows a thread that runs guest
    /// code: the Wasm stack plus 2 MiB (docs/stack-overflow.md). Library tests
    /// run on 2 MiB threads, so recursion goes on a thread of its own.
    const MINIMUM_THREAD_STACK_BYTES: usize = WASM_STACK_BYTES + 2 * 1024 * 1024;

    fn run(source: &str, depth: Option<u32>) -> anyhow::Result<String> {
        let artifact = crate::compile_javascript(source).unwrap();
        std::thread::Builder::new()
            .name("minimum-guest-stack".into())
            .stack_size(MINIMUM_THREAD_STACK_BYTES)
            .spawn(move || {
                crate::run_program(
                    &artifact.wasm,
                    crate::RunOptions {
                        max_call_depth: depth,
                        ..Default::default()
                    },
                )
            })
            .unwrap()
            .join()
            .unwrap()
    }

    #[test]
    fn unbounded_recursion_throws_a_catchable_range_error() {
        assert_eq!(
            run(RECURSION, None).unwrap(),
            "RangeError Maximum call stack size exceeded at 1000\n"
        );
    }

    #[test]
    fn hosts_set_the_call_depth() {
        let at = |limit| format!("RangeError Maximum call stack size exceeded at {limit}\n");
        assert_eq!(run(RECURSION, Some(50)).unwrap(), at(50));
        // Deeper than the default, within the 2 MiB Wasm stack.
        assert_eq!(run(RECURSION, Some(3000)).unwrap(), at(3000));
    }

    #[test]
    fn the_default_limit_and_the_thread_stack_fit_the_wasm_stack() {
        // The deepest recursions through the runtime used about 1.2 KiB of
        // stack per counted call; the limit keeps them within the Wasm stack,
        // which the threads this crate spawns exceed by at least 2 MiB.
        let default_limit = 1000;
        assert!(default_limit * RECOMMENDED_STACK_PER_CALL <= WASM_STACK_BYTES);
        assert!(GUEST_THREAD_STACK_BYTES >= MINIMUM_THREAD_STACK_BYTES);
    }

    #[test]
    fn no_limit_leaves_only_the_wasm_stack() {
        // 0 removes the guard: deep but bounded recursion is unaffected.
        let source = r#"
            function sum(n) { return n === 0 ? 0 : n + sum(n - 1); }
            console.log(sum(1500));
        "#;
        assert_eq!(run(source, Some(0)).unwrap(), "1125750\n");
    }

    /// The paths that use the most stack per counted call, at the default
    /// limit, on a thread with the minimum stack the contract names.
    #[test]
    fn recursion_through_the_runtime_throws_on_a_minimum_size_thread() {
        let source = r#"
            function overflows(run) {
              try { run(); } catch (e) { return e instanceof RangeError; }
              return false;
            }
            var results = [
              overflows(function () { (function f() { f(); })(); }),
              overflows(function () { var o = { get x() { return this.x; } }; o.x; }),
              overflows(function () { var o = { toString() { return '' + o; } }; '' + o; }),
              overflows(function () {
                var p = new Proxy({}, { set(t, k, v, r) { r[k] = v; return true; } });
                p.x = 1;
              }),
              overflows(function () {
                var p = new Proxy({}, { defineProperty(t, k, d) { Object.defineProperty(p, k, d); return true; } });
                Object.defineProperty(p, 'x', { value: 1 });
              }),
              overflows(function () { function f() { [2, 1].sort(function () { f(); return 0; }); } f(); }),
              overflows(function () {
                var value = 1;
                for (var i = 0; i < 5000; i++) value = [value];
                JSON.stringify(value);
              }),
            ];
            console.log(results.join());
        "#;
        assert_eq!(
            run(source, None).unwrap(),
            "true,true,true,true,true,true,true\n"
        );
    }

    /// Past the guard, Wasmtime's own limit is the last defense. On a thread
    /// with the minimum stack it is still a clean trap, not a native stack
    /// overflow that would take the whole process down.
    #[test]
    fn exhausting_the_wasm_stack_traps_on_a_minimum_size_thread() {
        let source = "(function recurse() { recurse(); })();";
        let error = run(source, Some(0)).unwrap_err();
        assert!(
            format!("{error:#}").contains("call stack exhausted"),
            "{error:#}"
        );
        // The heaviest path, with no guard, on the same thread.
        let source = r#"
            var p = new Proxy({}, { set(t, k, v, r) { r[k] = v; return true; } });
            p.x = 1;
        "#;
        let error = run(source, Some(0)).unwrap_err();
        assert!(
            format!("{error:#}").contains("call stack exhausted"),
            "{error:#}"
        );
    }

    #[test]
    fn with_guest_stack_runs_deep_recursion_from_a_small_thread() {
        // A default Rust thread has 2 MiB; the entry point moves the guest.
        let artifact = crate::compile_javascript(RECURSION).unwrap();
        let output = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || {
                crate::with_guest_stack(|| crate::run_program(&artifact.wasm, Default::default()))
            })
            .unwrap()
            .join()
            .unwrap()
            .unwrap();
        assert_eq!(output, "RangeError Maximum call stack size exceeded at 1000\n");
    }
}

#[cfg(test)]
mod gc_census_probe {
    use super::*;

    /// Live GC objects by WAT type after a full collection, for the script in
    /// `OFFSCRIPT_CENSUS_SOURCE` (default: an empty program), largest first.
    #[test]
    #[ignore = "manual live-heap census"]
    fn measure() {
        let source = std::env::var("OFFSCRIPT_CENSUS_SOURCE")
            .map(|path| std::fs::read_to_string(path).unwrap())
            .unwrap_or_default();
        if std::env::var_os("OFFSCRIPT_CENSUS_UNIT").is_some() {
            let engine = crate::units::testing::engine();
            let (mut store, instance, result) = if let Some(path) = std::env::var_os("OFFSCRIPT_CENSUS_RUNTIME") {
                let runtime = Module::from_file(engine, path).unwrap();
                let unit = Module::from_file(engine, std::env::var_os("OFFSCRIPT_CENSUS_UNIT_FILE").unwrap()).unwrap();
                let mut store = wasmtime::Store::new(engine, Host::default());
                let linker = linker(engine).unwrap();
                let (runtime, unit) = crate::units::instantiate(&mut store, &linker, &runtime, &unit).unwrap();
                let run = unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").unwrap();
                let result = run.call(&mut store, ());
                (store, runtime, result)
            } else {
                let unit = crate::units::testing::unit(&source);
                crate::units::testing::start(Default::default(), &unit, true)
            };
            assert!(matches!(result, Ok(0)), "{result:?}: {}", String::from_utf8_lossy(&store.data().stdout));
            for name in ["fs_property_shape_count", "fs_property_shape_words", "fs_watch_epoch"] {
                let global = instance.get_global(&mut store, &format!("global/{name}")).unwrap();
                println!("{name}: {}", global.get(&mut store).i32().unwrap());
            }
            if std::env::var_os("OFFSCRIPT_CENSUS_SHAPES").is_some() {
                let global = instance.get_global(&mut store, "global/fs_property_shape_hints").unwrap();
                let hints = global.get(&mut store).unwrap_anyref().unwrap().as_array(&store).unwrap().unwrap();
                let mut classes = std::collections::BTreeMap::new();
                let mut keys = std::collections::BTreeMap::new();
                for i in 0..hints.len(&store).unwrap() {
                    let mut scope = wasmtime::RootScope::new(&mut store);
                    let entry = hints.get(&mut scope, i).unwrap();
                    let Some(value) = entry.unwrap_anyref() else { continue; };
                    let shape = value.as_struct(&scope).unwrap().unwrap();
                    let count = shape.field(&mut scope, 3).unwrap().unwrap_i32();
                    let modern = matches!(shape.field(&mut scope, 6).unwrap(), wasmtime::Val::AnyRef(_));
                    let flags = if modern { count >> 7 } else { 7 };
                    let parent = shape.field(&mut scope, 0).unwrap().unwrap_anyref().unwrap().as_struct(&scope).unwrap().unwrap();
                    let parent_attributes = modern && matches!(parent.field(&mut scope, 6).unwrap(), wasmtime::Val::AnyRef(Some(_)));
                    *classes.entry((flags, parent_attributes)).or_insert(0usize) += 1;
                    if modern && (flags != 7 || parent_attributes) {
                        let key = shape.field(&mut scope, 1).unwrap().unwrap_i32();
                        *keys.entry((key, flags)).or_insert(0usize) += 1;
                    }
                }
                println!("shape transition classes (last flags, attributed parent): {classes:?}");
                let mut keys: Vec<_> = keys.into_iter().collect();
                keys.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
                println!("top attributed transition keys: {:?}", &keys[..keys.len().min(30)]);
            }
            store.gc(None).unwrap();
            let rows = store.gc_heap_object_statistics().unwrap();
            println!("live heap: {}", store.gc_heap_allocated_bytes());
            for name in ["fs_empty_property_shape", "fs_empty_i32_array", "fs_deleted_property", "global_object_prototype"] {
                let global = instance.get_global(&mut store, &format!("global/{name}")).unwrap();
                let ty = global.ty(&store);
                let id = store.gc_heap_type_id(ty.content().as_ref().unwrap().heap_type()).unwrap();
                if let Some((_, count, bytes)) = rows.iter().find(|row| row.0 == id) {
                    println!("{name}: {count} objects, {bytes} bytes, {} bytes each", bytes / count);
                }
            }
            return;
        }
        // A frozen whole-module artifact permits allocation comparisons with
        // an older compiler without rebuilding that compiler's test harness.
        let mut wat = if let Some(path) = std::env::var_os("OFFSCRIPT_CENSUS_WASM") {
            wasmprinter::print_bytes(std::fs::read(path).unwrap()).unwrap()
        } else {
            crate::compile_javascript(&source).unwrap().wat
        };
        if let Some(path) = std::env::var_os("OFFSCRIPT_CENSUS_WAT") {
            std::fs::write(path, &wat).unwrap();
        }
        // One exported global per named struct or array type; its type gives
        // the engine's id for the census.
        let mut names = Vec::new();
        for line in wat.lines() {
            let line = line.trim_start().trim_start_matches("(rec").trim_start();
            if let Some(rest) = line.strip_prefix("(type $") {
                let name: String = rest.chars().take_while(|c| !c.is_whitespace() && *c != ')').collect();
                if rest.contains("(struct") || rest.contains("(array") {
                    names.push(name);
                }
            }
        }
        let globals: String = names
            .iter()
            .map(|name| format!("(global (export \"census|{name}\") (ref null ${name}) (ref.null ${name}))\n"))
            .collect();
        wat.insert_str(wat.rfind(')').unwrap(), &globals);
        wat.insert_str(wat.rfind(')').unwrap(), r#"
            (export "census_shape_count" (global $fs_property_shape_count))
            (export "census_shape_words" (global $fs_property_shape_words))
        "#);
        // With OFFSCRIPT_CENSUS_SITES, count allocations per function and
        // allocated type as well (the whole run, not only what survives).
        let mut sites = Vec::new();
        let mut boxes = Vec::new();
        if std::env::var_os("OFFSCRIPT_CENSUS_SITES").is_some() {
            // Raw helper bodies can contain several operators per line. The
            // binary printer puts each on its own line so none are missed.
            wat = wasmprinter::print_bytes(wat::parse_str(&wat).unwrap()).unwrap();
            let mut out = String::with_capacity(wat.len() * 2);
            let mut function = String::new();
            for line in wat.lines() {
                let trimmed = line.trim_start();
                if let Some(rest) = trimmed.strip_prefix("(func $") {
                    function = rest.chars().take_while(|c| !c.is_whitespace() && *c != ')').collect();
                }
                let mut words = trimmed.split_whitespace();
                let op = words.next().unwrap_or("");
                // Number boxes are allocated by `fs_box_number`, which reuses
                // small integers: count each caller's allocating calls through
                // a wrapper, to find the box sites.
                let callee = words.clone().next().unwrap_or("");
                if !function.is_empty()
                    && op == "call"
                    && matches!(callee, "$fs_box_number" | "$fs_lazy_box")
                {
                    let index = sites.len();
                    sites.push(format!("{function} call {callee} (allocating)"));
                    boxes.push((index, callee == "$fs_lazy_box"));
                    out.push_str(&format!("call $census_box_{index}\n"));
                    continue;
                }
                if !function.is_empty()
                    && (op.starts_with("struct.new") || op.starts_with("array.new"))
                {
                    let ty = words.next().unwrap_or("?").to_string();
                    let index = sites.len();
                    sites.push(format!("{function} {op} {ty}"));
                    out.push_str(&format!(
                        "global.get $census_site_{index}\ni64.const 1\ni64.add\nglobal.set $census_site_{index}\n"
                    ));
                }
                out.push_str(line);
                out.push('\n');
            }
            let mut declarations: String = (0..sites.len())
                .map(|index| format!("(global $census_site_{index} (export \"census_site|{index}\") (mut i64) (i64.const 0))\n"))
                .collect();
            for (index, pair) in boxes {
                // A pair local's box is allocated only for a Number.
                let (other, result, pass, call) = if pair {
                    (
                        "(param $other anyref)",
                        "anyref anyref",
                        "local.get $other ref.is_null i32.eqz br_if $small",
                        "local.get $value local.get $other call $fs_lazy_box",
                    )
                } else {
                    ("", "(ref $Number)", "", "local.get $value call $fs_box_number")
                };
                declarations.push_str(&format!(
                    "(func $census_box_{index} (param $value f64) {other} (result {result}) (local $index i32)
                       block $small
                         {pass}
                         local.get $value i32.trunc_sat_f64_u local.tee $index i32.const 256 i32.lt_u
                         if
                           local.get $value local.get $index f64.convert_i32_u f64.eq
                           local.get $value i64.reinterpret_f64 i64.const 0 i64.ge_s i32.and
                           br_if $small
                         end
                         global.get $census_site_{index} i64.const 1 i64.add global.set $census_site_{index}
                       end
                       {call})\n"
                ));
            }
            out.insert_str(out.rfind(')').unwrap(), &declarations);
            wat = out;
        }
        let engine = engine(false).unwrap();
        // Engines (RegExp and the others) are linked into the binary, as
        // whole modules are; the instrumented text has only their stubs.
        let wasm = crate::regex_engine::link(wat::parse_str(&wat).unwrap()).unwrap();
        let module = Module::new(&engine, wasm).unwrap();
        let (mut store, instance) = initialize(&engine, &module, false).unwrap();
        for name in ["census_shape_count", "census_shape_words"] {
            let global = instance.get_global(&mut store, name).unwrap();
            println!("{name}: {}", global.get(&mut store).i32().unwrap());
        }
        let mut counts: Vec<(i64, &String)> = sites
            .iter()
            .enumerate()
            .map(|(index, site)| {
                let global = instance.get_global(&mut store, &format!("census_site|{index}")).unwrap();
                (global.get(&mut store).i64().unwrap(), site)
            })
            .filter(|(count, _)| *count > 0)
            .collect();
        counts.sort_by_key(|(count, _)| std::cmp::Reverse(*count));
        // Caller attribution is additional to the allocating struct.new site.
        let allocations: i64 = counts.iter().filter(|(_, site)| !site.contains(" call ")).map(|(count, _)| count).sum();
        if !sites.is_empty() {
            println!("allocation sites: {allocations} allocations");
            for (count, site) in counts.iter().take(60) {
                println!("{count:>12} {site}");
            }
        }
        store.gc(None).unwrap();
        let mut by_id = std::collections::HashMap::<u32, Vec<String>>::new();
        for name in &names {
            let global = instance.get_global(&mut store, &format!("census|{name}")).unwrap();
            let ty = global.ty(&store);
            if let Some(id) = ty.content().as_ref().and_then(|r| store.gc_heap_type_id(r.heap_type())) {
                by_id.entry(id).or_default().push(name.clone());
            }
        }
        let mut rows = store.gc_heap_object_statistics().unwrap();
        rows.sort_by_key(|row| std::cmp::Reverse(row.2));
        let total: u64 = rows.iter().map(|row| row.2).sum();
        let count: u64 = rows.iter().map(|row| row.1).sum();
        println!("census: {count} objects, {total} bytes live");
        for (id, objects, bytes) in rows {
            let names = by_id.get(&id).map_or("?".into(), |names| names.join("|"));
            println!("{bytes:>12} {objects:>9} {:>7.1} {names}", bytes as f64 / objects as f64);
        }
    }
}

#[cfg(test)]
mod mark_compact_collector {
    use std::sync::Arc;
    use wasmtime::{Collector, Config, Engine, ExternRef, Instance, Module, Rooted, Store, Val};

    /// The mark-compact collector (docs/gc-generational.md) keeps reachable
    /// objects, their contents and identity while it slides them over dead
    /// ones, frees unreachable `externref` host data and keeps reachable ones.
    #[test]
    fn slides_live_objects_and_frees_dead_externrefs() -> wasmtime::Result<()> {
        collect_with(Collector::MarkCompact)
    }

    /// The same with a nursery, plus references from old objects to young
    /// ones that only the card marks of compiled code's stores keep alive
    /// through minor collections (allocation, not `Store::gc`, which collects
    /// fully).
    #[test]
    fn generational_keeps_young_objects_stored_into_old_ones() -> wasmtime::Result<()> {
        collect_with(Collector::Generational)
    }

    #[test]
    fn retire_unused_same_module_copies_and_unregister_after_last() -> wasmtime::Result<()> {
        let engine=Engine::default();
        let module = Module::new(&engine, r#"(module
            (global $n (export "value") (mut i32) (i32.const 42))
            (func (export "n") (result i32) global.get $n))"#)?;
        let mut store=Store::new(&engine,());
        let a=Instance::new(&mut store,&module,&[])?;
        let b=Instance::new(&mut store,&module,&[])?;
        let c=Instance::new(&mut store,&module,&[])?;
        let read = |store: &mut Store<()>, instance: Instance| {
            instance.get_cached_typed_func::<(), i32>(&mut *store, export_key!("n"))?.call(store, ())
        };
        a.get_cached_global(&mut store, export_key!("value")).unwrap().set(&mut store, Val::I32(11))?;
        assert_eq!(read(&mut store, a)?, 11);
        assert_eq!(read(&mut store, b)?, 42);
        assert_eq!(read(&mut store, a)?, 11);
        assert!(c.get_cached_export(&mut store, export_key!("only_fresh")).is_none());
        // Only the instance-owned cache still contains exported handles.
        unsafe {
            assert!(wasmtime::offscript::release_instances(&mut store,&[a,a],&[]).is_err());
            assert_eq!(wasmtime::offscript::release_instances(&mut store,&[a,b],&[])?,[true,true]);
        }
        assert_eq!(read(&mut store, c)?, 42);
        unsafe {
            assert_eq!(wasmtime::offscript::release_instances(&mut store,&[c],&[])?,[true]);
        }
        assert_eq!(wasmtime::offscript::instance_retention_statistics(&store).instances,0);
        let other = Module::new(&engine, r#"(module
            (func (export "n") (result i32) i32.const 7)
            (func (export "only_fresh")))"#)?;
        let fresh = Instance::new(&mut store, &other, &[])?;
        assert_eq!(fresh, c, "exercise reuse of the same instance slot");
        assert_eq!(read(&mut store, fresh)?, 7);
        assert!(fresh.get_cached_func(&mut store, export_key!("only_fresh")).is_some());
        Ok(())
    }

    #[test]
    fn full_live_heap_fails_promptly() -> wasmtime::Result<()> {
        struct Limit(usize);
        impl wasmtime::ResourceLimiter for Limit {
            fn memory_growing(&mut self,_:usize,desired:usize,_:Option<usize>)->wasmtime::Result<bool>{Ok(desired<=self.0)}
            fn table_growing(&mut self,_:usize,_:usize,_:Option<usize>)->wasmtime::Result<bool>{Ok(true)}
        }
        for bytes in [2<<20,512<<20] {for collector in [Collector::Copying,Collector::MarkCompact,Collector::Generational] {
            let mut config=Config::new();config.wasm_gc(true).wasm_function_references(true).collector(collector).gc_heap_initial_size(bytes as u64);
            let engine=Engine::new(&config)?;
            let module=Module::new(&engine,r#"(module
              (type $Bytes (array (mut i8)))
              (rec (type $Node (struct (field (ref $Bytes)) (field (ref null $Node)))))
              (global $head (mut (ref null $Node)) (ref.null $Node))
              (func (export "fill") (loop $again
                i32.const 16384 array.new_default $Bytes global.get $head struct.new $Node global.set $head br $again)))"#)?;
            let mut store=Store::new(&engine,Limit(bytes));store.limiter(|limit|limit);store.enable_gc_diagnostics();
            let instance=Instance::new(&mut store,&module,&[])?;
            let fill=instance.get_typed_func::<(),()>(&mut store,"fill")?;
            let started=std::time::Instant::now();let error=fill.call(&mut store,()).unwrap_err();
            eprintln!("heap-limit {collector:?} bytes={bytes}: elapsed={:?} error={error:#} diagnostics={:?}",started.elapsed(),store.gc_heap_diagnostics());
            assert!(started.elapsed()<std::time::Duration::from_secs(5),"allocation retried too long");
            assert!(error.chain().any(|e|e.to_string().to_lowercase().contains("memory")),"missing host-visible OOM: {error:#}");
        }}
        Ok(())
    }

    fn collect_with(collector: Collector) -> wasmtime::Result<()> {
        let mut config = Config::new();
        config
            .wasm_gc(true)
            .wasm_function_references(true)
            .collector(collector)
            .gc_heap_initial_size(1 << 20);
        let engine = Engine::new(&config)?;
        let module = Module::new(
            &engine,
            r#"(module
                (rec
                  (type $Node (struct (field $v i32) (field $next (mut (ref null $Node)))
                                      (field $items (mut (ref null $Items)))))
                  (type $Items (array (mut (ref null $Node)))))
                (type $Bytes (array (mut i8)))
                (global $head (mut (ref null $Node)) (ref.null $Node))
                (global $big (mut (ref null $Items)) (ref.null $Items))
                (global $host (export "host") (mut externref) (ref.null extern))
                ;; Keep every `keep`-th of `n` nodes in a list, newest first, with
                ;; dead nodes and arrays of every size between them.
                (func (export "build") (param $n i32) (param $keep i32) (local $i i32) (local $x (ref null $Node))
                  (loop $l
                    (local.set $x (struct.new $Node (local.get $i) (ref.null $Node) (ref.null $Items)))
                    (if (i32.eqz (i32.rem_u (local.get $i) (local.get $keep)))
                      (then (struct.set $Node $next (local.get $x) (global.get $head))
                            (global.set $head (local.get $x))))
                    (drop (array.new_default $Bytes (i32.rem_u (local.get $i) (i32.const 700))))
                    (drop (array.new_default $Items (i32.rem_u (local.get $i) (i32.const 300))))
                    (local.set $i (i32.add (local.get $i) (i32.const 1)))
                    (br_if $l (i32.lt_u (local.get $i) (local.get $n)))))
                (func (export "sum") (result i32) (local $x (ref null $Node)) (local $s i32)
                  (local.set $x (global.get $head))
                  (block $done (loop $l
                    (br_if $done (ref.is_null (local.get $x)))
                    (local.set $s (i32.add (local.get $s) (struct.get $Node $v (local.get $x))))
                    (local.set $x (struct.get $Node $next (local.get $x)))
                    (br $l)))
                  (local.get $s))
                ;; An array over several bitmap words that refers to the first
                ;; `len` nodes of the list, and that the list's head refers to.
                (func (export "fill") (param $len i32) (local $i i32) (local $x (ref null $Node))
                  (global.set $big (array.new_default $Items (local.get $len)))
                  (local.set $x (global.get $head))
                  (loop $l
                    (array.set $Items (global.get $big) (local.get $i) (local.get $x))
                    (local.set $x (struct.get $Node $next (local.get $x)))
                    (local.set $i (i32.add (local.get $i) (i32.const 1)))
                    (br_if $l (i32.lt_u (local.get $i) (local.get $len))))
                  (struct.set $Node $items (global.get $head) (global.get $big)))
                ;; A young node stored into element $i of the (old) big array.
                (func (export "young_into_old") (param $i i32) (param $v i32)
                  (array.set $Items (global.get $big) (local.get $i)
                    (struct.new $Node (local.get $v) (ref.null $Node) (ref.null $Items))))
                (func (export "get_big") (param $i i32) (result i32)
                  (struct.get $Node $v (array.get $Items (global.get $big) (local.get $i))))
                ;; A young array holding a young node, stored into the second
                ;; (old) node of the list.
                (func (export "young_array_into_old") (param $v i32)
                  (struct.set $Node $items (struct.get $Node $next (global.get $head))
                    (array.new_fixed $Items 1
                      (struct.new $Node (local.get $v) (ref.null $Node) (ref.null $Items)))))
                (func (export "get_second_items") (result i32)
                  (struct.get $Node $v (array.get $Items
                    (struct.get $Node $items (struct.get $Node $next (global.get $head)))
                    (i32.const 0))))
                ;; Dead structs and arrays only.
                (func (export "garbage") (param $n i32) (local $i i32)
                  (loop $l
                    (drop (struct.new $Node (local.get $i) (ref.null $Node) (ref.null $Items)))
                    (drop (array.new_default $Bytes (i32.rem_u (local.get $i) (i32.const 700))))
                    (drop (array.new_default $Items (i32.rem_u (local.get $i) (i32.const 300))))
                    (local.set $i (i32.add (local.get $i) (i32.const 1)))
                    (br_if $l (i32.lt_u (local.get $i) (local.get $n)))))
                (func (export "check") (result i32) (local $i i32) (local $s i32)
                  (local.set $s (i32.const 0))
                  (loop $l
                    (local.set $s (i32.add (local.get $s)
                      (struct.get $Node $v (array.get $Items (global.get $big) (local.get $i)))))
                    (local.set $i (i32.add (local.get $i) (i32.const 1)))
                    (br_if $l (i32.lt_u (local.get $i) (array.len (global.get $big)))))
                  ;; The head's items are the same array.
                  (i32.add (local.get $s)
                    (ref.eq (struct.get $Node $items (global.get $head)) (global.get $big)))))"#,
        )?;
        let mut store = Store::new(&engine, ());
        let instance = Instance::new(&mut store, &module, &[])?;
        let build = instance.get_typed_func::<(i32, i32), ()>(&mut store, "build")?;
        let sum = instance.get_typed_func::<(), i32>(&mut store, "sum")?;
        let fill = instance.get_typed_func::<i32, ()>(&mut store, "fill")?;
        let check = instance.get_typed_func::<(), i32>(&mut store, "check")?;
        let garbage = instance.get_typed_func::<i32, ()>(&mut store, "garbage")?;

        // Nodes 0, 3, 6, ... 29997 survive.
        build.call(&mut store, (30_000, 3))?;
        let expected: i32 = (0..30_000).step_by(3).sum();
        store.gc(None)?;
        assert_eq!(sum.call(&mut store, ())?, expected);
        // 300 references (1,216 bytes) to the newest 300 nodes.
        fill.call(&mut store, 300)?;
        let big: i32 = (0..300).map(|i| 29_997 - 3 * i).sum::<i32>() + 1;
        assert_eq!(check.call(&mut store, ())?, big);
        // More garbage below and above, then collections that move them.
        garbage.call(&mut store, 20_000)?;
        store.gc(None)?;
        store.gc(None)?;
        assert_eq!(check.call(&mut store, ())?, big);
        assert_eq!(sum.call(&mut store, ())?, expected);

        if collector == Collector::Generational {
            // Everything above is old after a full collection; slot 250 of the
            // big array is in a card after its header's.
            store.gc(None)?;
            let young_into_old = instance.get_typed_func::<(i32, i32), ()>(&mut store, "young_into_old")?;
            let get_big = instance.get_typed_func::<i32, i32>(&mut store, "get_big")?;
            let young_array_into_old = instance.get_typed_func::<i32, ()>(&mut store, "young_array_into_old")?;
            let get_second_items = instance.get_typed_func::<(), i32>(&mut store, "get_second_items")?;
            let minors = |store: &Store<()>| {
                store
                    .gc_heap_diagnostics()
                    .into_iter()
                    .find(|(name, _)| *name == "minor_collections")
                    .map_or(0, |(_, count)| count)
            };
            let before = minors(&store);
            young_into_old.call(&mut store, (250, 777_777))?;
            young_array_into_old.call(&mut store, 888_888)?;
            garbage.call(&mut store, 20_000)?;
            assert!(minors(&store) > before, "garbage ran minor collections");
            assert_eq!(get_big.call(&mut store, 250)?, 777_777);
            assert_eq!(get_second_items.call(&mut store, ())?, 888_888);
            young_into_old.call(&mut store, (251, 999_999))?;
            garbage.call(&mut store, 20_000)?;
            assert_eq!(get_big.call(&mut store, 250)?, 777_777);
            assert_eq!(get_big.call(&mut store, 251)?, 999_999);
            assert_eq!(sum.call(&mut store, ())?, expected);
            young_into_old.call(&mut store, (250, 29_997 - 750))?;
            young_into_old.call(&mut store, (251, 29_997 - 753))?;
            assert_eq!(check.call(&mut store, ())?, big);
        }

        // A dropped externref's host data is freed; a global's is kept.
        let dead = Arc::new(1);
        let kept = Arc::new(2);
        {
            let mut scope = wasmtime::RootScope::new(&mut store);
            let _dead: Rooted<ExternRef> = ExternRef::new(&mut scope, dead.clone())?;
            let kept_ref = ExternRef::new(&mut scope, kept.clone())?;
            let global = instance.get_global(&mut scope, "host").unwrap();
            global.set(&mut scope, Val::ExternRef(Some(kept_ref)))?;
        }
        garbage.call(&mut store, 10_000)?;
        store.gc(None)?;
        assert_eq!(Arc::strong_count(&dead), 1, "the dead externref's host data is dropped");
        assert_eq!(Arc::strong_count(&kept), 2, "the reachable externref's host data is kept");
        let global = instance.get_global(&mut store, "host").unwrap();
        let Val::ExternRef(Some(host)) = global.get(&mut store) else {
            panic!("the global lost its externref");
        };
        let data = host.data(&store)?.expect("host data");
        assert_eq!(data.downcast_ref::<Arc<i32>>().map(|value| **value), Some(2));
        assert_eq!(sum.call(&mut store, ())?, expected);
        Ok(())
    }
}

#[cfg(test)]
mod source_identity_tests {
    #[test]
    fn supplied_source_identity_never_replays_other_source() {
        const CHILD: &str = "OFFSCRIPT_SOURCE_IDENTITY_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let identity = crate::SourceIdentity::new(crate::SourceDigestAlgorithm::Sha256, [7; 32]);
            let lazy = crate::lazy::LazyOptions { tier_threshold: Some(1000), batch_bytes: 1, ..Default::default() };
            for text in ["A", "B", "B", "A", "A"] {
                let source = format!("console.log('source {text}');");
                assert_eq!(super::run_lazy_program_with_source_identity(&source, identity, &lazy, Default::default()).unwrap(), format!("source {text}\n"));
            }
            let a = crate::embedding::LazyScriptSnapshot::independent(crate::units::Variant::Script,
                Default::default(), "console.log('source A');".into(), 0, lazy.clone());
            let b = crate::embedding::LazyScriptSnapshot::independent(crate::units::Variant::Script,
                Default::default(), "console.log('source B');".into(), 0, lazy);
            let ordinary = a.cache_key_material().unwrap();
            let identified = a.cache_key_material_with_source_identity(identity).unwrap();
            assert_ne!(identified, b.cache_key_material_with_source_identity(identity).unwrap());
            assert_eq!(identified, a.cache_key_material_with_source_identity(identity).unwrap());
            assert_eq!(ordinary, a.cache_key_material().unwrap());
            println!("source identity execution checked");
            return;
        }
        let cache = std::env::current_dir().unwrap().join("target")
            .join(format!("source-identity-execution-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache); std::fs::create_dir(&cache).unwrap();
        let output = std::process::Command::new(crate::units::testing::executable())
            .args(["--exact", "host::source_identity_tests::supplied_source_identity_never_replays_other_source", "--nocapture"])
            .env(CHILD, "1").env("OFFSCRIPT_CACHE_DIR", &cache).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert!(String::from_utf8_lossy(&output.stdout).contains("source identity execution checked")); std::fs::remove_dir_all(cache).unwrap();
    }

}
