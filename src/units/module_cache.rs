//! Module units across runs: a
//! module compiled as a position-independent unit, keyed by its source text
//! and the compiler configuration, not by its URL, host key or place in a
//! graph. The unit does not embed its key: the runtime gives a record its key
//! when it registers (src/modules.js `__fsModuleRegister`, native 4), so one
//! unit serves the same text under every URL, each record with its own
//! `import.meta`.
//!
//! Identity: a SHA-256 of a version tag, the executable build
//! (`unit_tokens`), the variant and option bits, the engine's compatibility
//! hash and the source text. The text is the module's whole input; its
//! imports are resolved at run time, so the units of the modules it imports
//! are not part of its key. Records are replaced by rename in the private
//! cache directory (`runtime_cache::FileStore`); a damaged or mismatched
//! record is a miss.
use super::{FileStore, Variant};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};

const MAGIC: &[u8; 8] = b"fsmodU1\0";
const RECORD_LIMIT: u64 = 64 << 20;

/// `OFFSCRIPT_MODULE_CACHE=0` disables it (the in-process reuse too).
pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OFFSCRIPT_MODULE_CACHE").is_none_or(|value| value != "0"))
}

pub(crate) fn trace() -> bool {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRACE.get_or_init(|| std::env::var_os("OFFSCRIPT_MODULE_CACHE_TRACE").is_some_and(|value| value == "1"))
}

/// The content key of a module unit.
#[cfg(any(test, feature = "http"))]
pub(crate) fn digest(engine: &wasmtime::Engine, variant: Variant, options: crate::JavascriptOptions, source: &str, lazy: Option<&crate::lazy::LazyOptions>) -> Option<[u8; 32]> {
    digest_with_source_hash(engine, variant, options, source, crate::param_feedback::source_hash(source), lazy)
}

pub(crate) fn digest_with_source_hash(engine: &wasmtime::Engine, variant: Variant, options: crate::JavascriptOptions,
    source: &str, source_hash: [u8; 32], lazy: Option<&crate::lazy::LazyOptions>) -> Option<[u8; 32]> {
    let (_, build) = super::unit_tokens()?;
    let mut digest = Sha256::new();
    digest.update(b"offscript module unit v2\0");
    digest.update(build.as_bytes());
    digest.update(variant.name().as_bytes());
    digest.update(crate::browser::typed::cache_key(variant));
    digest.update(super::option_bits(options).to_le_bytes());
    digest.update(super::engine_hash(engine).to_le_bytes());
    digest.update(source_hash);
    if let Some(policy) = lazy {
        digest.update(b"lazy module");
        digest.update(super::lazy_identity(variant, &[source], options, policy).bytes());
    }
    // Runtime compatibility alone cannot identify generator policy or passes
    // selected by process switches.
    digest.update(crate::dynamic::script_compiler_policy());
    Some(digest.finalize().into())
}

/// Large eager recompiles compete with the page for CPU. Cap automatic
/// specialization below 512 KiB, and above 256 KiB require feedback across
/// multiple functions scaled by source size.
pub(crate) fn admits_specialization(source_bytes: usize, calls: &crate::call_feedback::script::ScriptTable,
    params: &crate::param_feedback::ScriptTable) -> bool {
    const LARGE_MODULE: usize = 256 * 1024;
    const MAX_SPECIALIZED_MODULE: usize = 512 * 1024;
    const BYTES_PER_OBSERVATION: usize = 64 * 1024;
    if source_bytes >= MAX_SPECIALIZED_MODULE { return false; }
    if source_bytes < LARGE_MODULE { return true; }

    let mut first = None;
    let mut multiple_functions = false;
    let mut note = |span| {
        multiple_functions |= *first.get_or_insert(span) != span;
    };
    let mut observations = calls.len();
    for call in calls {
        note((call.site.0, call.site.1));
    }
    if crate::param_feedback::enabled() {
        for (&span, params) in params {
            let numeric = params.iter().take(crate::param_feedback::MAX_PARAMS).filter(|kind| kind.is_number()).count();
            if numeric > 0 {
                note(span);
                observations += numeric;
            }
        }
    }
    multiple_functions && observations >= source_bytes.div_ceil(BYTES_PER_OBSERVATION)
}

/// Feedback-specialized units are siblings of the source-only entry. The
/// input tables have stable history order and contain only source positions.
pub(crate) fn specialized_digest(base: [u8; 32], calls: &crate::call_feedback::script::ScriptTable,
    params: &crate::param_feedback::ScriptTable) -> Option<[u8; 32]> {
    let params = crate::param_feedback::hint_digest_table(params);
    if calls.is_empty() && params == [0; 32] { return None; }
    let mut sites = Vec::new();
    crate::call_feedback::script::append_extension(&mut sites, calls).ok()?;
    let mut digest = Sha256::new();
    digest.update(b"offscript module feedback v1\0");
    digest.update(base);
    digest.update(params);
    digest.update(sites);
    Some(digest.finalize().into())
}

/// Units this process compiled or loaded, for other records and stores:
/// evict the oldest first at the entry limit or `REUSE_BYTES` of data,
/// Wasm and deferred bodies. Multiworker startup can raise the entry limit.
const REUSE_ENTRIES: usize = 256;
const REUSE_BYTES: usize = 64 << 20;
pub(crate) enum Unit {
    Eager(crate::dynamic::ScriptUnit),
    Lazy(Box<crate::embedding::LazyScriptUnit>),
}
impl Unit {
    pub(crate) fn script(&self) -> &crate::dynamic::ScriptUnit {
        match self { Self::Eager(unit) => unit, Self::Lazy(unit) => &unit.unit }
    }
    pub(crate) fn lazy(&self) -> Option<&crate::embedding::LazyScriptUnit> {
        match self { Self::Eager(_) => None, Self::Lazy(unit) => Some(unit) }
    }
    fn bytes(&self) -> usize {
        let script = self.script();
        script.data.len() + script.wasm.len()
            + self.lazy().map_or(0, |lazy| lazy.program.retained_bytes())
    }
}
type Shared = std::sync::Arc<(Unit, wasmtime::Module)>;
// A large graph loaded in the same order by each worker can evict every
// entry just before its next use. While workers are starting, permit more
// small units under the same byte limit. Store-owned state is never shared.
const STARTUP_ENTRIES: usize = 1024;
// Multi-worker servers flush the large startup cache once every worker is
// ready. Dynamic route chunks loaded on the first requests afterward still
// cross all workers, so keep a strictly bounded post-startup LRU per active
// multi-worker Engine (zero GC/Store roots).
const POST_STARTUP_ENTRIES: usize = 64;
const POST_STARTUP_BYTES: usize = 4 << 20;
const MAX_POST_STARTUP_ENGINES: usize = 4;

static POST_STARTUP_HITS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static POST_STARTUP_MISSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PostStartupStats {
    pub hits: u64,
    pub misses: u64,
    pub entries: usize,
    pub bytes: usize,
}

type Entry = ([u8; 32], Shared, usize);
struct Reuse {
    entries: std::collections::VecDeque<Entry>,
    bytes: usize,
    starting: Vec<wasmtime::Engine>,
    /// Weak handles for Engines that completed multi-worker startup
    /// (`StartupReuse` with `workers > 1`). Weak so an unused or failed
    /// Engine is never retained.
    post_startup_engines: Vec<wasmtime::EngineWeak>,
    /// Strictly bounded post-startup LRU (`<= POST_STARTUP_ENTRIES` and
    /// `<= POST_STARTUP_BYTES`) for lazy route chunks loaded after startup.
    post_startup: std::collections::VecDeque<Entry>,
    post_startup_bytes: usize,
}

static REUSE: std::sync::Mutex<Reuse> = std::sync::Mutex::new(Reuse {
    entries: std::collections::VecDeque::new(),
    bytes: 0,
    starting: Vec::new(),
    post_startup_engines: Vec::new(),
    post_startup: std::collections::VecDeque::new(),
    post_startup_bytes: 0,
});

impl Reuse {
    fn is_starting(&self, engine: &wasmtime::Engine) -> bool {
        self.starting.iter().any(|e| wasmtime::Engine::same(e, engine))
    }

    fn is_post_startup(&self, engine: &wasmtime::Engine) -> bool {
        !self.is_starting(engine)
            && self.post_startup_engines.iter().any(|weak| {
                weak.upgrade().is_some_and(|e| wasmtime::Engine::same(&e, engine))
            })
    }

    fn register_post_startup(&mut self, engine: &wasmtime::Engine) {
        self.post_startup_engines.retain(|weak| weak.upgrade().is_some());
        if !self.post_startup_engines.iter().any(|weak| {
            weak.upgrade().is_some_and(|e| wasmtime::Engine::same(&e, engine))
        }) {
            if self.post_startup_engines.len() >= MAX_POST_STARTUP_ENGINES {
                self.post_startup_engines.remove(0);
            }
            self.post_startup_engines.push(engine.weak());
        }
    }

    fn remove(&mut self, digest: &[u8; 32]) -> Option<Entry> {
        let at = self.entries.iter().position(|(key, _, _)| key == digest)?;
        let entry = self.entries.remove(at)?;
        self.bytes -= entry.2;
        Some(entry)
    }

    fn remove_post_startup(&mut self, digest: &[u8; 32]) -> Option<Entry> {
        let at = self.post_startup.iter().position(|(key, _, _)| key == digest)?;
        let entry = self.post_startup.remove(at)?;
        self.post_startup_bytes -= entry.2;
        Some(entry)
    }

    fn remove_all(&mut self, digest: &[u8; 32]) -> Vec<Entry> {
        let mut removed = Vec::new();
        while let Some(entry) = self.remove(digest) {
            removed.push(entry);
        }
        while let Some(entry) = self.remove_post_startup(digest) {
            removed.push(entry);
        }
        removed
    }

    fn lookup(&mut self, engine: &wasmtime::Engine, digest: &[u8; 32]) -> Option<Shared> {
        if let Some((_, unit, _)) = self.entries.iter().find(|(key, unit, _)| {
            key == digest && wasmtime::Engine::same(unit.1.engine(), engine)
        }) {
            return Some(unit.clone());
        }
        if let Some(at) = self.post_startup.iter().position(|(key, unit, _)| {
            key == digest && wasmtime::Engine::same(unit.1.engine(), engine)
        }) {
            let entry = self.post_startup.remove(at).unwrap();
            let hit = entry.1.clone();
            self.post_startup.push_back(entry);
            POST_STARTUP_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return Some(hit);
        }
        if self.is_post_startup(engine) {
            POST_STARTUP_MISSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        None
    }

    /// Returns what it displaced, to be destroyed outside the lock.
    fn insert(&mut self, digest: [u8; 32], unit: Shared, bytes: usize) -> Vec<Entry> {
        let engine = unit.1.engine().clone();
        if self.is_post_startup(&engine) {
            let mut removed = Vec::new();
            // Evict any post-startup entries from a different Engine so a replaced
            // multi-worker server/test Engine is never pinned by this table.
            let mut i = 0;
            while i < self.post_startup.len() {
                if !wasmtime::Engine::same(self.post_startup[i].1.1.engine(), &engine) {
                    let old = self.post_startup.remove(i).unwrap();
                    self.post_startup_bytes -= old.2;
                    removed.push(old);
                } else {
                    i += 1;
                }
            }
            if let Some(at) = self.post_startup.iter().position(|(key, existing, _)| {
                *key == digest && wasmtime::Engine::same(existing.1.engine(), &engine)
            }) {
                let old = self.post_startup.remove(at).unwrap();
                self.post_startup_bytes -= old.2;
                removed.push(old);
            }
            if bytes > POST_STARTUP_BYTES {
                return removed;
            }
            self.post_startup.push_back((digest, unit, bytes));
            self.post_startup_bytes += bytes;
            while self.post_startup.len() > POST_STARTUP_ENTRIES
                || self.post_startup_bytes > POST_STARTUP_BYTES
            {
                let entry = self.post_startup.pop_front().unwrap();
                self.post_startup_bytes -= entry.2;
                removed.push(entry);
            }
            return removed;
        }
        let mut removed: Vec<Entry> = self.remove(&digest).into_iter().collect();
        let starting = self.is_starting(&engine);
        let entries = if starting { STARTUP_ENTRIES } else { REUSE_ENTRIES };
        self.entries.push_back((digest, unit, bytes));
        self.bytes += bytes;
        while self.entries.len() > entries || self.bytes > REUSE_BYTES {
            let entry = self.entries.pop_front().unwrap();
            self.bytes -= entry.2;
            removed.push(entry);
        }
        removed
    }

    fn release(&mut self, engine: &wasmtime::Engine) -> Vec<Entry> {
        let mut released = Vec::new();
        for _ in 0..self.entries.len() {
            let entry = self.entries.pop_front().unwrap();
            if wasmtime::Engine::same(entry.1.1.engine(), engine) {
                self.bytes -= entry.2;
                released.push(entry);
            } else {
                self.entries.push_back(entry);
            }
        }
        for _ in 0..self.post_startup.len() {
            let entry = self.post_startup.pop_front().unwrap();
            if wasmtime::Engine::same(entry.1.1.engine(), engine) {
                self.post_startup_bytes -= entry.2;
                released.push(entry);
            } else {
                self.post_startup.push_back(entry);
            }
        }
        released
    }
}

/// Held until the last worker is ready, including on early startup failure.
#[cfg(any(test, all(feature = "http", not(offscript_compact))))]
pub(crate) struct StartupReuse {
    engine: wasmtime::Engine,
    multi_worker: bool,
}

#[cfg(any(test, all(feature = "http", not(offscript_compact))))]
impl StartupReuse {
    pub(crate) fn new(engine: &wasmtime::Engine, workers: usize) -> Self {
        let multi_worker = workers > 1;
        if multi_worker {
            REUSE.lock().unwrap_or_else(|e| e.into_inner()).starting.push(engine.clone());
        }
        Self { engine: engine.clone(), multi_worker }
    }
}

#[cfg(any(test, all(feature = "http", not(offscript_compact))))]
impl Drop for StartupReuse {
    fn drop(&mut self) {
        let released = {
            let mut reuse = REUSE.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(at) = reuse.starting.iter().position(|e| wasmtime::Engine::same(e, &self.engine)) {
                reuse.starting.swap_remove(at);
            }
            let released = reuse.release(&self.engine);
            if self.multi_worker {
                reuse.register_post_startup(&self.engine);
            }
            released
        };
        drop(released);
    }
}

/// Drop an individual worker's startup references after a timeout restart.
#[cfg(all(feature = "http", not(offscript_compact)))]
pub(crate) fn release(engine: &wasmtime::Engine) {
    let released = REUSE.lock().unwrap_or_else(|e| e.into_inner()).release(engine);
    drop(released);
}

pub(crate) fn post_startup_stats() -> PostStartupStats {
    let reuse = REUSE.lock().unwrap_or_else(|e| e.into_inner());
    PostStartupStats {
        hits: POST_STARTUP_HITS.load(std::sync::atomic::Ordering::Relaxed),
        misses: POST_STARTUP_MISSES.load(std::sync::atomic::Ordering::Relaxed),
        entries: reuse.post_startup.len(),
        bytes: reuse.post_startup_bytes,
    }
}

/// A unit this process holds for `digest`, compiled for `engine` (a module
/// belongs to its engine; another engine with the same configuration has
/// the same digest).
pub(crate) fn reused(engine: &wasmtime::Engine, digest: &[u8; 32]) -> Option<Shared> {
    REUSE.lock().unwrap_or_else(|e| e.into_inner()).lookup(engine, digest)
}

pub(crate) fn keep(digest: [u8; 32], unit: Shared) {
    let bytes = unit.0.bytes();
    if bytes > REUSE_BYTES { return; }
    let removed = REUSE.lock().unwrap_or_else(|e| e.into_inner()).insert(digest, unit, bytes);
    // Dropping a module may unmap its executable code.
    drop(removed);
}

/// Evict this Engine's reuse references. Store-owned instances/modules stay alive.
pub(crate) fn trim(engine: &wasmtime::Engine) -> usize {
    let module_bytes = match REUSE.try_lock() {
        Ok(mut reuse) => {
            let before = reuse.bytes + reuse.post_startup_bytes;
            let released = reuse.release(engine);
            let bytes = before - (reuse.bytes + reuse.post_startup_bytes);
            drop(reuse);
            drop(released);
            bytes
        }
        Err(_) => 0,
    };
    module_bytes + super::tier_up_cache::trim(engine)
}

pub(crate) fn deferred_bodies_name(digest: &[u8; 32]) -> Option<String> {
    let (record, _) = names(digest)?;
    Some(format!("{}.tier0-bodies", record.strip_suffix(".module")?))
}

fn names(digest: &[u8; 32]) -> Option<(String, String)> {
    let (_, build) = super::unit_tokens()?;
    let hex: String = digest[..16].iter().map(|byte| format!("{byte:02x}")).collect();
    let stem = format!("unit-v{}{build}-M{hex}", super::VERSION);
    Some((format!("{stem}.module"), format!("{stem}.cwasm")))
}

/// The unit and native code stored for `digest`, if both load.
pub(crate) fn load(engine: &wasmtime::Engine, digest: &[u8; 32], source: &str) -> Option<(Unit, wasmtime::Module)> {
    let files = FileStore::open()?;
    let (record, native) = names(digest)?;
    let bytes = files.read(&record, RECORD_LIMIT)?;
    let (stored, metadata, wasm) = decode(&bytes)?;
    if &stored != digest { return None; }
    let unit = if metadata.starts_with(crate::dynamic::lazy_script::LINK_MAGIC) {
        let unit = crate::embedding::LazyScriptUnit::restore(wasm.to_vec(), metadata, source).ok()?;
        if !unit.program.scripts.first()?.module { return None; }
        Unit::Lazy(Box::new(unit))
    } else {
        Unit::Eager(crate::dynamic::ScriptUnit::restore(wasm.to_vec(), metadata).ok()?)
    };
    if !unit.script().position_independent { return None; }
    let module = if unit.lazy().is_some() && let Some(entry) = super::script_record::read(wasm).ok()? {
        // A fixed entry has no application code. All modules use the same
        // template, with the root and policy supplied by each instance.
        super::script_record::lookup(engine, &wasm[..entry.code_end], true, false).ok()??
    } else {
        super::map_native(engine, &files, &native)?
    };
    Some((unit, module))
}

pub(crate) fn find(engine: &wasmtime::Engine, digest: &[u8; 32], source: &str) -> Option<(Shared, &'static str)> {
    reused(engine, digest).map(|unit| (unit, "reused"))
        .or_else(|| load(engine, digest, source).map(|unit| (std::sync::Arc::new(unit), "cached")))
}

/// The compiler produced a valid unit, but the cache could not publish it.
#[derive(Debug)]
pub struct ModuleCacheWriteError(anyhow::Error);

impl std::fmt::Display for ModuleCacheWriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Could not publish module cache entry: {}", self.0)
    }
}

impl std::error::Error for ModuleCacheWriteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.0.as_ref())
    }
}

/// Store a freshly compiled unit: its native code first, then the record
/// naming it (a reader that finds the record finds its code).
pub(crate) fn store(digest: &[u8; 32], unit: &Unit, module: &wasmtime::Module, fill: bool) -> Result<()> {
    let files = FileStore::open().context("module cache directory unavailable").map_err(ModuleCacheWriteError)?;
    let (record, native) = names(digest).context("module cache key unavailable")?;
    // The runtime already caches the template by its code bytes. Repeating
    // it under each source digest would also map one copy per import on restart.
    let shared = unit.lazy().map(|lazy| lazy.uses_shared_entry()).transpose()?.unwrap_or(false);
    let code = if shared { None } else {
        let code = module.serialize().map_err(|error| anyhow::anyhow!("{error:#}"))?;
        ensure!(code.len() as u64 <= super::NATIVE_LIMIT, "module native cache entry exceeds limit");
        Some(code)
    };
    let metadata = match unit {
        Unit::Eager(unit) => unit.link_metadata(),
        Unit::Lazy(unit) => unit.link_metadata(),
    }?;
    let encoded = encode(digest, &metadata, &unit.script().wasm);
    ensure!(encoded.len() as u64 <= RECORD_LIMIT, "module link record exceeds cache limit");
    if fill {
        ensure!(code.as_ref().map_or(0, Vec::len) as u64 + encoded.len() as u64 <= crate::runtime_cache::UNIT_BYTES,
            "module pair exceeds the unit cache budget");
    }
    let mut writes = files.batch();
    if let Some(code) = code { writes.write(&native, &code).map_err(ModuleCacheWriteError)?; }
    writes.write(&record, &encoded).map_err(ModuleCacheWriteError)?;
    Ok(())
}

fn eager_only_name(digest: &[u8; 32]) -> Option<String> {
    let (record, _) = names(digest)?;
    Some(format!("{record}.eager-only"))
}

pub(crate) fn eager_only(digest: &[u8; 32]) -> bool {
    FileStore::open().zip(eager_only_name(digest)).is_some_and(|(files, name)| {
        files.read(&name, 32).as_deref() == Some(digest)
    })
}

pub(crate) fn require_eager(digest: &[u8; 32]) -> Result<()> {
    let files = FileStore::open().context("module cache directory unavailable")?;
    let name = eager_only_name(digest).context("module cache key unavailable")?;
    files.write(&name, digest)
}

#[cfg(test)]
pub(crate) fn record_exists(files: &FileStore, digest: &[u8; 32]) -> bool {
    names(digest).is_some_and(|(record, _)| files.open_file(&record, RECORD_LIMIT).is_some())
}

/// Probe an eager record and its native code without decoding either.
/// Lazy records may instead share a runtime entry template.
pub(crate) fn present(files: &FileStore, digest: &[u8; 32]) -> bool {
    names(digest).is_some_and(|(record, native)| {
        files.open_file(&record, RECORD_LIMIT).is_some()
            && files.open_file(&native, super::NATIVE_LIMIT).is_some()
    })
}

/// The admission path and the worker both call this after writing. If they
/// race, the writer that finishes last also removes the obsolete lazy pair.
pub(crate) fn retire_if_eager(eager: &[u8; 32], lazy: &[u8; 32]) {
    let Some(files) = FileStore::open() else { return };
    if !present(&files, eager) { return; }
    evict_reuse(lazy);
    if let Some((record, native)) = names(lazy) {
        files.remove(&record);
        files.remove(&native);
    }
    if let Some(bodies) = deferred_bodies_name(lazy) {
        files.remove(&bodies);
    }
}

fn evict_reuse(digest: &[u8; 32]) {
    let removed = {
        let mut reuse = REUSE.lock().unwrap_or_else(|e| e.into_inner());
        reuse.remove_all(digest)
    };
    drop(removed);
}

#[cfg(test)]
pub(crate) fn remove_for_test(digest: &[u8; 32]) {
    evict_reuse(digest);
    let files = FileStore::open().unwrap();
    let (record, native) = names(digest).unwrap();
    files.remove(&record);
    files.remove(&native);
}

fn encode(digest: &[u8; 32], metadata: &[u8], wasm: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(48 + metadata.len() + wasm.len());
    out.extend(MAGIC);
    out.extend(digest);
    out.extend((metadata.len() as u32).to_le_bytes());
    out.extend(metadata);
    out.extend(wasm);
    out
}

fn decode(bytes: &[u8]) -> Option<([u8; 32], &[u8], &[u8])> {
    if bytes.get(..8)? != MAGIC { return None; }
    let digest: [u8; 32] = bytes.get(8..40)?.try_into().ok()?;
    let length = u32::from_le_bytes(bytes.get(40..44)?.try_into().ok()?) as usize;
    let metadata = bytes.get(44..44usize.checked_add(length)?)?;
    let wasm = bytes.get(44 + length..)?;
    if wasm.is_empty() { return None; }
    Some((digest, metadata, wasm))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_unit(engine: &wasmtime::Engine) -> Shared {
        let wasm = b"\0asm\x01\0\0\0".to_vec();
        let module = wasmtime::Module::new(engine, &wasm).unwrap();
        std::sync::Arc::new((Unit::Eager(crate::dynamic::ScriptUnit {
            cache_ownership: None, position_independent: true, wasm, data: Vec::new(), names: Vec::new(),
            data_start: 0, table_length: 0, names_digest: [0; 32], dependencies: Vec::new(),
        }), module))
    }

    /// A private list: other tests use the process one at the same time.
    #[test]
    fn startup_reuse_holds_a_large_graph_and_accounts_for_every_removal() {
        let (starting, other) = (wasmtime::Engine::default(), wasmtime::Engine::default());
        let (unit, foreign) = (empty_unit(&starting), empty_unit(&other));
        let key = |n: usize| {
            let mut key = [0; 32];
            key[..8].copy_from_slice(&(n as u64).to_le_bytes());
            key
        };
        let mut reuse = Reuse {
            entries: Default::default(), bytes: 0, starting: vec![starting.clone()],
            post_startup_engines: Default::default(), post_startup: Default::default(), post_startup_bytes: 0,
        };
        let graph = REUSE_ENTRIES + 44;
        // The second worker asks in the same order and finds everything.
        for worker in 0..2 {
            for n in 0..graph {
                assert_eq!(reuse.remove(&key(n)).is_some(), worker == 1);
                assert!(reuse.insert(key(n), unit.clone(), 10).is_empty());
            }
        }
        assert_eq!((reuse.entries.len(), reuse.bytes), (graph, graph * 10));

        // Replacing a unit counts its bytes once.
        assert_eq!(reuse.insert(key(0), unit.clone(), 25).len(), 1);
        assert_eq!((reuse.entries.len(), reuse.bytes), (graph, graph * 10 + 15));

        // The byte limit applies during startup too.
        assert_eq!(reuse.insert(key(graph), unit.clone(), REUSE_BYTES).len(), graph);
        assert_eq!((reuse.entries.len(), reuse.bytes), (1, REUSE_BYTES));
        assert_eq!(reuse.insert(key(0), foreign.clone(), 7).len(), 1);
        for n in 1..4 { assert!(reuse.insert(key(n), unit.clone(), 10).is_empty()); }

        // Another Engine keeps its units.
        assert_eq!(reuse.release(&starting).len(), 3);
        assert_eq!((reuse.entries.len(), reuse.bytes), (1, 7));
        assert!(wasmtime::Engine::same(reuse.entries[0].1.1.engine(), &other));

        // Without a guard, the ordinary limit applies again.
        reuse.starting.clear();
        for n in 1..=graph { reuse.insert(key(n), unit.clone(), 10); }
        assert_eq!((reuse.entries.len(), reuse.bytes), (REUSE_ENTRIES, REUSE_ENTRIES * 10));
    }

    #[test]
    fn startup_guard_releases_only_its_engine_after_success_or_failure() {
        let (engine, other) = (wasmtime::Engine::default(), wasmtime::Engine::default());
        let registered = |engine: &wasmtime::Engine| REUSE.lock().unwrap_or_else(|e| e.into_inner())
            .starting.iter().filter(|e| wasmtime::Engine::same(e, engine)).count();
        let _other = StartupReuse::new(&other, 2);
        let start = |workers: usize, fail: bool| -> Result<()> {
            let _guard = StartupReuse::new(&engine, workers);
            assert_eq!(registered(&engine), usize::from(workers > 1));
            keep([0xa7; 32], empty_unit(&engine));
            ensure!(!fail, "worker startup");
            Ok(())
        };
        for workers in [1, 4] {
            for fail in [false, true] {
                assert_eq!(start(workers, fail).is_err(), fail);
                assert_eq!(registered(&engine), 0);
                assert!(reused(&engine, &[0xa7; 32]).is_none());
                assert_eq!(registered(&other), 1);
            }
        }
    }

    #[test]
    fn large_module_with_sparse_feedback_keeps_its_warm_unit() {
        use crate::embedding::{self, ModuleAnswer, ModuleEntry};
        use crate::units::testing;

        if !crate::dynamic::tiered_modules() || !enabled() || !crate::param_feedback::collecting() {
            return;
        }
        let data = "x".repeat(320 * 1024);
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let source = format!(r#"
            // {nonce}
            export const data = "{data}";
            function update(value) {{ return value + 1; }}
            let result;
            for (let i = 0; i < 128; i++) result = update(i);
            console.log(result, data.length);
        "#);
        let options = crate::JavascriptOptions::default();
        let history = embedding::TierUpHistory::default();
        let visit = || {
            let page = testing::units(Variant::Script, options, &[""]).remove(0);
            let (mut store, runtime, result) = testing::start(options, &page, true);
            assert_eq!(result.unwrap(), 0);
            let host = store.data_mut();
            host.module_cache = Some(true);
            host.module_precompiles = Some(Vec::new());
            host.module_lazy = Some(std::sync::Arc::new(crate::lazy::LazyOptions {
                tier_threshold: Some(64), ..Default::default()
            }));
            let source = source.clone();
            host.module_loader = Some(Box::new(move |_, _, specifier, _| ModuleAnswer::Ready {
                key: specifier.into(), url: specifier.into(), source: source.clone(),
            }));
            embedding::enable_background_tier_up(&mut store, 32).unwrap();
            embedding::enable_tier_up_checkpoints(&mut store, history.clone(), |_| Ok(())).unwrap();
            assert_eq!(embedding::import_module(&mut store, runtime, "data.mjs").unwrap(), ModuleEntry::Evaluated);
            assert_eq!(store.data().stdout, b"128 327680\n");
            let _ = embedding::take_tier_up_requests(&mut store).unwrap();
            store.data_mut().module_precompiles.take().unwrap()
        };

        let jobs = visit();
        assert_eq!(jobs.len(), 1);
        let generic = &jobs[0];
        let summary = history.script_feedback_summary(crate::param_feedback::source_hash(&source));
        assert!(summary.numeric_parameters > 0, "{summary:?}");
        generic.compile(|engine, wasm| {
            wasmtime::Module::new(engine, wasm).map_err(|error| anyhow::anyhow!("{error:#}"))
        }).unwrap();
        let pending = visit();
        remove_for_test(&generic.cache_key());
        assert!(pending.is_empty(), "sparse feedback queued {} recompiles", pending.len());
    }

    #[test]
    fn admits_specialization_caps_huge_modules() {
        use crate::call_feedback::script::Site;
        let params = crate::param_feedback::ScriptTable::new();
        let dense: Vec<Site> = (0..16u32)
            .map(|i| Site { site: (i * 100, i * 100 + 50, 10), target: (0, 20) })
            .collect();
        let sparse = vec![Site { site: (0, 50, 10), target: (0, 20) }];

        assert!(admits_specialization(128 * 1024, &sparse, &params));
        assert!(!admits_specialization(320 * 1024, &sparse, &params));
        assert!(admits_specialization(320 * 1024, &dense, &params));
        assert!(!admits_specialization(512 * 1024, &dense, &params));
        assert!(!admits_specialization(1024 * 1024, &dense, &params));
    }

    #[test]
    fn records_round_trip_and_refuse_damage() {
        let digest = [7; 32];
        let record = encode(&digest, b"meta", b"\0asm");
        assert_eq!(decode(&record), Some((digest, &b"meta"[..], &b"\0asm"[..])));
        assert!(decode(&record[..record.len() - 4]).is_none(), "no Wasm");
        assert!(decode(&record[..43]).is_none());
        let mut other = record.clone();
        other[..8].copy_from_slice(b"fsmodU0\0");
        assert!(decode(&other).is_none());
        let mut long = record.clone();
        long[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode(&long).is_none());
    }

    #[test]
    fn post_startup_lru_reuses_route_chunks_within_strict_bounds_and_evicts_old_engines() {
        let key = |n: usize| {
            let mut key = [0; 32];
            key[..8].copy_from_slice(&(n as u64).to_le_bytes());
            key
        };
        let engine_a = wasmtime::Engine::default();
        let engine_b = wasmtime::Engine::default();
        let weak_a = engine_a.weak();
        let unit_a = empty_unit(&engine_a);
        let unit_b = empty_unit(&engine_b);

        // Private Reuse instance for deterministic bounds/LRU/eviction assertions.
        let mut reuse = Reuse {
            entries: Default::default(),
            bytes: 0,
            starting: Vec::new(),
            post_startup_engines: Vec::new(),
            post_startup: Default::default(),
            post_startup_bytes: 0,
        };
        reuse.register_post_startup(&engine_a);
        reuse.register_post_startup(&engine_b);

        // Oversized single chunk (> POST_STARTUP_BYTES) is never admitted.
        assert!(reuse.insert(key(999), unit_a.clone(), POST_STARTUP_BYTES + 1).is_empty());
        assert_eq!((reuse.post_startup.len(), reuse.post_startup_bytes), (0, 0));

        // Entry cap (64) with LRU recency refresh on lookup.
        for n in 0..POST_STARTUP_ENTRIES {
            assert!(reuse.insert(key(n), unit_a.clone(), 1024).is_empty());
        }
        assert_eq!(
            (reuse.post_startup.len(), reuse.post_startup_bytes),
            (POST_STARTUP_ENTRIES, POST_STARTUP_ENTRIES * 1024)
        );
        // Refresh key(0) via lookup so key(1) becomes the LRU victim.
        let hit = reuse.lookup(&engine_a, &key(0)).expect("LRU hit on key(0)");
        assert!(std::sync::Arc::ptr_eq(&hit, &unit_a));
        assert!(reuse.lookup(&engine_b, &key(0)).is_none(), "different engine must miss");
        assert_eq!(reuse.insert(key(POST_STARTUP_ENTRIES), unit_a.clone(), 1024).len(), 1);
        assert!(reuse.lookup(&engine_a, &key(0)).is_some(), "refreshed entry survived");
        assert!(reuse.lookup(&engine_a, &key(1)).is_none(), "oldest unrefreshed entry evicted");
        assert_eq!(reuse.post_startup.len(), POST_STARTUP_ENTRIES);

        // Byte cap (4 MiB) strictly enforced.
        let chunk = POST_STARTUP_BYTES / 2;
        reuse.insert(key(1000), unit_a.clone(), chunk);
        reuse.insert(key(1001), unit_a.clone(), chunk);
        assert_eq!(reuse.post_startup.len(), 2);
        assert_eq!(reuse.post_startup_bytes, POST_STARTUP_BYTES);
        reuse.insert(key(1002), unit_a.clone(), chunk);
        assert_eq!(reuse.post_startup.len(), 2);
        assert_eq!(reuse.post_startup_bytes, POST_STARTUP_BYTES);
        assert!(reuse.lookup(&engine_a, &key(1000)).is_none());
        assert!(reuse.lookup(&engine_a, &key(1001)).is_some());
        assert!(reuse.lookup(&engine_a, &key(1002)).is_some());

        // Inserting for a new multi-worker Engine immediately evicts and drops the old Engine's entries.
        drop(hit);
        drop(unit_a);
        drop(engine_a);
        // Only `reuse.post_startup` still pinned `engine_a`.
        assert!(weak_a.upgrade().is_some());
        let evicted = reuse.insert(key(2000), unit_b.clone(), 1024);
        assert_eq!(evicted.len(), 2);
        drop(evicted);
        assert!(weak_a.upgrade().is_none(), "old multi-worker Engine must be reclaimed");
        assert_eq!((reuse.post_startup.len(), reuse.post_startup_bytes), (1, 1024));
        assert!(reuse.lookup(&engine_b, &key(2000)).is_some());

        // End-to-end StartupReuse -> post-startup sharing -> trim release.
        let srv_engine = wasmtime::Engine::default();
        let startup_key = [0xb1; 32];
        let route_key = [0xb2; 32];
        let startup_unit = empty_unit(&srv_engine);
        let route_unit = empty_unit(&srv_engine);
        {
            let _guard = StartupReuse::new(&srv_engine, 4);
            keep(startup_key, startup_unit);
            assert!(reused(&srv_engine, &startup_key).is_some());
        }
        // Startup entries are flushed on drop.
        assert!(reused(&srv_engine, &startup_key).is_none());
        // Post-startup route chunk loaded by worker 0 is reused in memory by sibling workers.
        keep(route_key, route_unit.clone());
        let reused_route = reused(&srv_engine, &route_key).expect("post-startup hit");
        assert!(std::sync::Arc::ptr_eq(&reused_route, &route_unit));
        assert!(wasmtime::Module::same(&reused_route.1, &route_unit.1));
        assert!(reused(&engine_b, &route_key).is_none());
        // trim() drops all post-startup references for this engine.
        let freed = trim(&srv_engine);
        assert!(freed >= route_unit.0.bytes());
        assert!(reused(&srv_engine, &route_key).is_none());
    }
}
