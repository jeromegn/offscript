//! Tier-up batches across runs: a batch's
//! native code and relocatable link record, stored after its first compile
//! and replayed when one of its functions becomes hot again.
//!
//! Identity. A batch is named by everything its generated code is a function
//! of except the store's link state: the executable build and runtime
//! (`unit_tokens`), the engine's compatibility hash, the variant, options and
//! environment switches, the program's native digest (every script's text and
//! every descriptor, including capture-slot layouts), the namespace base, the
//! batch's sorted function ids and its tier. Linked module workers also
//! name later-linked captures without their address, which their code never
//! embeds (`Program::digest_against_names`),
//! require identical call feedback and published scalar-entry proofs, and
//! use only exact probes (never a script replay index). Tier-up units are position
//! independent: their data and code-table indices are relocated at linking,
//! so the store's data/table sizes are not part of the name. The canonical
//! names the code embeds by offset are recorded with it (dependencies) and
//! checked against the store before linking; a mismatch recompiles.
//! One exception to exact probes: when only part of a planned group is hot,
//! the worker may load the group's whole unit. Its record then carries what
//! the name otherwise proves (`Profile`), and the Store checks it.
//!
//! Format. Each .tier file contains the native image followed by its
//! checked link record and the record length as a little-endian u32.
//! One rename replaces both, retiring the counting code after training.
//!
//! Bounds. Records and native images share the private cache's 512 MiB
//! budget and its eviction (`runtime_cache::FileStore`). One index per
//! program lists at most `INDEX_ENTRIES` batches; a record is at most
//! `RECORD_LIMIT` bytes. Manual checkpoints optionally retain native modules
//! and records in a bounded TierUpHistory shared by the host's Stores.
mod chunks;
mod history;
mod groups;
mod linked;
pub(crate) use groups::{DemandGroup, DemandGroups};
pub use history::TierUpHistory;
use std::collections::VecDeque;
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicU64, Ordering},
};
use super::{FileStore, Variant};
pub(crate) use chunks::{Calls, Namespace};
pub(crate) use groups::{BatchPlans, GroupSource, Observations};
use sha2::{Digest, Sha256};

const MAGIC: &[u8; 8] = b"fstierU6";
const INDEX_MAGIC: &[u8; 8] = b"fstierI6";
const RECORD_LIMIT: u64 = 64 << 20;
const FILE_LIMIT: u64 = super::NATIVE_LIMIT + RECORD_LIMIT + 4;
const INDEX_LIMIT: u64 = 4 << 20;
pub(crate) const INDEX_ENTRIES: usize = 4096;

/// Process-wide in-memory cache of verified, immutable (uncounted) `.tier`
/// `wasmtime::Module` handles so multi-worker servers share one `mmap` VMA and
/// one Cranelift metadata allocation per promoted unit instead of mapping and
/// deserializing each `.tier` file once per worker.
///
/// Counted (block-counter instrumented) modules are never inserted here: they
/// carry per-module mutable counters and are transient until layout training
/// replaces them with an immutable learned-layout module.
const MAX_SHARED_TIER_MODULES: usize = 384;
const MAX_SHARED_CODE_BYTES: usize = 48 << 20;
const MAX_SHARED_ENGINES: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileIdentity {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

fn file_identity(file: &std::fs::File) -> Option<FileIdentity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata().ok()?;
        Some(FileIdentity { dev: meta.dev(), ino: meta.ino() })
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        None
    }
}

fn module_image_bytes(module: &wasmtime::Module) -> usize {
    let range = module.image_range();
    range.end.addr().saturating_sub(range.start.addr())
}

fn tier_stats_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OFFSCRIPT_TIER_STATS").is_some())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SharedTierStats {
    pub hits: u64,
    pub misses: u64,
    pub entries: usize,
    pub bytes: usize,
}

struct SharedTierEntry {
    /// Immutable file inode identity on Unix. While `module` stays in this
    /// table, its file-backed `mmap` keeps the kernel inode alive, preventing
    /// inode number reuse by any newly written file.
    file_id: Option<FileIdentity>,
    /// SHA-256 of the native prefix (`0..len`) from the checked `.tier` trailer.
    hash: [u8; 32],
    /// Native prefix byte length.
    len: usize,
    /// True if `sha256(prefix[0..len]) == hash` was cryptographically proven
    /// (either written directly from `NativeImage::bytes` or verified during
    /// `CachedImage::load`).
    verified: bool,
    /// Accounted native image bytes.
    bytes: usize,
    /// Shared, immutable (`offscript_block_counters().is_none()`) native module.
    module: wasmtime::Module,
}

struct SharedTierState {
    entries: VecDeque<SharedTierEntry>,
    bytes: usize,
}

struct SharedTierModules {
    max_entries: usize,
    max_bytes: usize,
    max_engines: usize,
    state: Mutex<SharedTierState>,
}

impl SharedTierModules {
    const fn new(max_entries: usize, max_bytes: usize, max_engines: usize) -> Self {
        Self {
            max_entries,
            max_bytes,
            max_engines,
            state: Mutex::new(SharedTierState {
                entries: VecDeque::new(),
                bytes: 0,
            }),
        }
    }

    fn lookup_by_file(
        &self,
        engine: &wasmtime::Engine,
        file_id: FileIdentity,
        hash: [u8; 32],
        len: usize,
        require_verified: bool,
    ) -> Option<wasmtime::Module> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let at = state.entries.iter().rposition(|entry| {
            entry.file_id == Some(file_id)
                && entry.len == len
                && entry.hash == hash
                && (!require_verified || entry.verified)
                && wasmtime::Engine::same(entry.module.engine(), engine)
        })?;
        let entry = state.entries.remove(at).unwrap();
        let hit = entry.module.clone();
        state.entries.push_back(entry);
        Some(hit)
    }

    fn lookup_by_hash(
        &self,
        engine: &wasmtime::Engine,
        hash: [u8; 32],
        len: usize,
        require_verified: bool,
    ) -> Option<wasmtime::Module> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let at = state.entries.iter().rposition(|entry| {
            entry.len == len
                && entry.hash == hash
                && (!require_verified || entry.verified)
                && wasmtime::Engine::same(entry.module.engine(), engine)
        })?;
        let entry = state.entries.remove(at).unwrap();
        let hit = entry.module.clone();
        state.entries.push_back(entry);
        Some(hit)
    }

    fn insert(
        &self,
        file_id: Option<FileIdentity>,
        hash: [u8; 32],
        len: usize,
        verified: bool,
        module: wasmtime::Module,
    ) {
        if module.offscript_block_counters().is_some() {
            return;
        }
        let bytes = module_image_bytes(&module).max(len);
        if bytes > self.max_bytes || self.max_entries == 0 || self.max_engines == 0 {
            return;
        }
        let engine = module.engine().clone();
        let evicted = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let mut evicted = Vec::new();
            // Deduplicate any existing entry for this Engine + inode or (hash, len).
            let mut index = 0;
            while index < state.entries.len() {
                let same_engine = wasmtime::Engine::same(state.entries[index].module.engine(), &engine);
                let duplicate = same_engine
                    && ((file_id.is_some() && state.entries[index].file_id == file_id)
                        || (state.entries[index].hash == hash && state.entries[index].len == len));
                if duplicate {
                    let old = state.entries.remove(index).unwrap();
                    state.bytes -= old.bytes;
                    evicted.push(old);
                } else {
                    index += 1;
                }
            }
            state.bytes += bytes;
            state.entries.push_back(SharedTierEntry {
                file_id,
                hash,
                len,
                verified,
                bytes,
                module,
            });
            // Cap distinct retained Engines (most recently used survive) so old
            // server/test Engines and their Modules are promptly reclaimed.
            let mut recent_engines: Vec<wasmtime::Engine> = Vec::new();
            for entry in state.entries.iter().rev() {
                let candidate = entry.module.engine();
                if !recent_engines.iter().any(|e| wasmtime::Engine::same(e, candidate)) {
                    recent_engines.push(candidate.clone());
                }
            }
            if recent_engines.len() > self.max_engines {
                recent_engines.truncate(self.max_engines);
                let mut i = 0;
                while i < state.entries.len() {
                    let keep = recent_engines
                        .iter()
                        .any(|e| wasmtime::Engine::same(e, state.entries[i].module.engine()));
                    if keep {
                        i += 1;
                    } else {
                        let old = state.entries.remove(i).unwrap();
                        state.bytes -= old.bytes;
                        evicted.push(old);
                    }
                }
            }
            // Enforce entry and byte caps, preferring to evict foreign-Engine
            // entries before displacing entries belonging to the active Engine.
            while state.entries.len() > self.max_entries || state.bytes > self.max_bytes {
                let victim = state
                    .entries
                    .iter()
                    .position(|entry| !wasmtime::Engine::same(entry.module.engine(), &engine))
                    .unwrap_or(0);
                let old = state.entries.remove(victim).unwrap();
                state.bytes -= old.bytes;
                evicted.push(old);
            }
            evicted
        };
        // Drop evicted Modules outside the lock so munmap / unwind deregistration
        // never blocks concurrent workers.
        drop(evicted);
    }

    fn trim(&self, engine: &wasmtime::Engine) -> usize {
        let Ok(mut state) = self.state.try_lock() else {
            return 0;
        };
        let mut removed = Vec::new();
        let mut freed = 0;
        let mut i = 0;
        while i < state.entries.len() {
            if wasmtime::Engine::same(state.entries[i].module.engine(), engine) {
                let old = state.entries.remove(i).unwrap();
                state.bytes -= old.bytes;
                freed += old.bytes;
                removed.push(old);
            } else {
                i += 1;
            }
        }
        drop(state);
        drop(removed);
        freed
    }

    fn usage(&self) -> (usize, usize) {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        (state.bytes, state.entries.len())
    }
}

static SHARED_TIER_MODULES: SharedTierModules = SharedTierModules::new(
    MAX_SHARED_TIER_MODULES,
    MAX_SHARED_CODE_BYTES,
    MAX_SHARED_ENGINES,
);
static SHARED_TIER_HITS: AtomicU64 = AtomicU64::new(0);
static SHARED_TIER_MISSES: AtomicU64 = AtomicU64::new(0);

fn shared_tier_modules() -> &'static SharedTierModules {
    &SHARED_TIER_MODULES
}

pub(crate) fn shared_tier_stats() -> SharedTierStats {
    let (bytes, entries) = SHARED_TIER_MODULES.usage();
    SharedTierStats {
        hits: SHARED_TIER_HITS.load(Ordering::Relaxed),
        misses: SHARED_TIER_MISSES.load(Ordering::Relaxed),
        entries,
        bytes,
    }
}

pub(crate) fn trim(engine: &wasmtime::Engine) -> usize {
    SHARED_TIER_MODULES.trim(engine)
}

fn record_shared_tier_hit(len: usize) {
    let hits = SHARED_TIER_HITS.fetch_add(1, Ordering::Relaxed) + 1;
    if tier_stats_enabled() {
        let (bytes, entries) = SHARED_TIER_MODULES.usage();
        let misses = SHARED_TIER_MISSES.load(Ordering::Relaxed);
        eprintln!(
            "offscript-tier-shared-module: {}",
            serde_json::json!({
                "hit": true,
                "len": len,
                "hits": hits,
                "misses": misses,
                "entries": entries,
                "bytes": bytes,
            })
        );
    }
}

fn record_shared_tier_miss() {
    SHARED_TIER_MISSES.fetch_add(1, Ordering::Relaxed);
}

/// `OFFSCRIPT_TIER_CACHE=0` disables it, as does `OFFSCRIPT_LAZY_NATIVE_CACHE=0`.
pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| super::lazy_native_cache::enabled()
        && std::env::var_os("OFFSCRIPT_TIER_CACHE").is_none_or(|value| value != "0"))
}

#[cfg(test)]
thread_local! {
    /// This thread's tier-up cache directory and build tag, for tests.
    pub(crate) static TEST_STORE: std::cell::RefCell<Option<(std::path::PathBuf, String)>> = const { std::cell::RefCell::new(None) };
}

/// One program namespace's cache identity.
pub(crate) struct Identity {
    /// Optional target for in-memory linking. Cached files remain relocatable.
    pub(crate) link_runtime: Option<wasmtime::Module>,
    stem: String,
    source: (u64, u32),
    files: Option<FileStore>,
    history: Option<TierUpHistory>,
    module_feedback: Option<[u8; 32]>,
    profile: Option<Arc<Profile>>,
    /// Names only this record, whose facts are `profile`'s. The request that
    /// loaded it (`load_group`) had only part of its functions hot, so their
    /// feedback names another one.
    record: Option<[u8; 32]>,
}

/// What a linked module's unit was compiled for, beyond its namespace. A
/// launch in which only some of the unit's functions are hot cannot name the
/// record, because the others have not collected their feedback yet.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Profile {
    full: bool,
    policy: [u8; 32],
    /// Sorted by function: call sites as (offset, target, construct).
    sites: Vec<(u32, Vec<(u32, u32, bool)>)>,
    /// Sorted by function: nonzero parameter hint tags.
    tags: Vec<(u32, u64)>,
    /// Sorted functions outside the unit whose published scalar entry it
    /// calls. The Store proves each again before linking.
    pub(crate) calls: Vec<u32>,
    pub(crate) constructs: Vec<u32>,
}

impl Profile {
    /// None if the code depends on more than this describes: a side exit
    /// resumes live bytecode, and a Wasm target is a Store-local slot.
    fn new(request: &crate::lazy::LazyRequest, plans: &crate::speculative::Plans) -> Option<Self> {
        if !plans.is_empty() || request.call_feedback.values().flatten()
            .any(|site| crate::call_feedback::wasm_source(site.target)) { return None; }
        Some(Self {
            full: request.program.batch_full_tier(request.batch),
            policy: *crate::dynamic::script_compiler_policy(),
            sites: request.call_feedback.iter().filter(|(_, sites)| !sites.is_empty())
                .map(|(&id, sites)| (id, sites.iter().map(|s| (s.offset, s.target, s.construct)).collect())).collect(),
            tags: request.param_feedback.iter().map(|(&id, params)| (id, crate::param_feedback::hint_tags(params)))
                .filter(|&(_, tags)| tags != 0).collect(),
            calls: request.compiled_call_targets.iter().copied().collect(),
            constructs: request.compiled_construct_targets.iter().copied().collect(),
        })
    }

    fn decode(bytes: &[u8], ids: &[u32]) -> Option<Self> {
        let (profile, rest) = postcard::take_from_bytes::<Self>(bytes).ok()?;
        if !rest.is_empty()
            || !profile.sites.is_sorted_by(|a, b| a.0 < b.0)
            || !profile.tags.is_sorted_by(|a, b| a.0 < b.0)
            || !profile.calls.is_sorted_by(|a, b| a < b)
            || !profile.constructs.is_sorted_by(|a, b| a < b)
            || profile.sites.iter().map(|s| &s.0).chain(profile.tags.iter().map(|t| &t.0))
                .any(|id| ids.binary_search(id).is_err())
        { return None; }
        Some(profile)
    }

    /// Ordinary calls with an external scalar cell in this cache record.
    pub(crate) fn late_targets(&self) -> impl Iterator<Item = u32> + '_ {
        self.sites.iter().flat_map(|(_, sites)| sites).filter_map(|&(_, target, construct)|
            (!construct && self.calls.binary_search(&target).is_ok()).then_some(target))
    }

    fn sites(&self, id: u32) -> &[(u32, u32, bool)] {
        self.sites.binary_search_by_key(&id, |s| s.0).map_or(&[][..], |at| &self.sites[at].1[..])
    }

    fn tags(&self, id: u32) -> u64 {
        self.tags.binary_search_by_key(&id, |t| t.0).map_or(0, |at| self.tags[at].1)
    }

    /// Whether a hot function has the very facts this code was compiled for.
    fn exact(&self, id: u32, calls: &crate::call_feedback::Snapshot, params: &crate::param_feedback::Snapshot) -> bool {
        let live = calls.get(&id).map_or(&[][..], |sites| &sites[..]);
        live.iter().map(|s| (s.offset, s.target, s.construct)).eq(self.sites(id).iter().copied())
            && params.get(&id).map_or(0, |p| crate::param_feedback::hint_tags(p)) == self.tags(id)
    }

    /// Whether this code serves the functions `hot` of a request as well as
    /// their own record would. A late target included in the larger unit
    /// has a local body there, so it needs no external cell.
    pub(crate) fn serves(&self, request: &crate::lazy::LazyRequest, hot: &[u32], inside: &[u32]) -> bool {
        self.full == request.program.batch_full_tier(request.batch)
            && self.policy == *crate::dynamic::script_compiler_policy()
            && hot.iter().all(|&id| self.exact(id, &request.call_feedback, &request.param_feedback)
                && self.sites(id).iter().all(|&(_, target, construct)| {
                    let external = request.compiled_call_targets.contains(&target) && inside.binary_search(&target).is_err();
                    self.calls.binary_search(&target).is_ok() == external
                        && (!construct || self.constructs.binary_search(&target).is_ok()
                            == request.compiled_construct_targets.contains(&target))
                }))
    }

    /// Whether this code suits a function that was not hot at dispatch. If it
    /// is by now, its feedback is complete. Otherwise the few calls so far
    /// must not contradict the code: one target of a site that had two does not.
    pub(crate) fn accepts(&self, id: u32, hot: bool, seen: &Observed) -> bool {
        if hot { return self.exact(id, &seen.calls, &seen.params); }
        let plain = |offset: u32| offset & !crate::call_feedback::PAIR_KEYS;
        let stored = self.sites(id);
        seen.calls.get(&id).is_none_or(|live| live.iter().all(|s| stored.iter().any(|&(offset, target, construct)|
                (plain(offset), target, construct) == (plain(s.offset), s.target, s.construct))))
            && !seen.saturated.iter().any(|&(function, at)| function == id && stored.iter().any(|s| plain(s.0) == at))
            && seen.params.get(&id).is_none_or(|live| crate::param_feedback::accepts_observations(self.tags(id), live))
    }
}

/// The live feedback of functions that a request did not include.
#[derive(Default)]
pub(crate) struct Observed {
    calls: crate::call_feedback::Snapshot,
    /// Executed call sites without a usable target or pair.
    saturated: Vec<(u32, u32)>,
    params: crate::param_feedback::Snapshot,
}

impl Observed {
    /// On the Store thread. A function that never ran shares a placeholder
    /// without a site table: once opened by a duplicate, the word there is the
    /// address of a body instead. `builtins` drops the calls that the worker
    /// dropped before it named and compiled the unit; without it they remain,
    /// and can only refuse the unit.
    pub(crate) fn read(
        data: &[u8], directory: usize, base: u32, program: &crate::lazy::Program, ids: &[u32],
        builtins: Option<&crate::function_tables::ObjectCodes>,
    ) -> Self {
        let word = |at: usize| data.get(at..at + 4).map(|word| u32::from_le_bytes(word.try_into().unwrap()));
        let ran: Vec<u32> = ids.iter().copied().filter(|&id| {
            word(directory + (base + id) as usize * 4).filter(|&record| record != 0)
                .and_then(|record| word(record as usize + 20))
                .is_some_and(|flags| flags & crate::tier0::deferred::FLAG == 0)
        }).collect();
        let mut saturated = Vec::new();
        let mut calls = crate::call_feedback::snapshot_with_saturated(data, directory, base, program, &ran, &mut saturated);
        if let Some(builtins) = builtins { builtins.retain_module_sites(&mut calls); }
        Self {
            calls,
            saturated,
            params: crate::param_feedback::snapshot(data, directory, base, &ran),
        }
    }
}

/// A pending layout needs the exact record namespace but can wait many
/// requests. Keep neither an open directory nor a process history alive.
#[cfg(feature = "adaptive-codegen")]
pub(crate) struct LayoutKey {
    link_runtime: Option<wasmtime::Module>,
    stem: String,
    source: (u64, u32),
    module_feedback: Option<[u8; 32]>,
    profile: Option<Arc<Profile>>,
    record: Option<[u8; 32]>,
}

#[cfg(feature = "adaptive-codegen")]
impl LayoutKey {
    /// Recheck the private directory on the compiler worker. An evicted
    /// record or a cache that can no longer be opened simply ends training.
    pub(crate) fn open(&self) -> Option<Identity> {
        #[cfg(test)]
        let files = TEST_STORE.with(|test| FileStore::for_test(&test.borrow().as_ref()?.0).ok())?;
        #[cfg(not(test))]
        let files = FileStore::open()?;
        Some(Identity {
            link_runtime: self.link_runtime.clone(),
            stem: self.stem.clone(), source: self.source,
            module_feedback: self.module_feedback, files: Some(files), history: None,
            profile: self.profile.clone(), record: self.record,
        })
    }
}

/// The same open file supplied the checked trailer and the native prefix.
/// A concurrent rename cannot pair one writer's code with another's Wasm.
pub(crate) struct CachedImage {
    file: std::fs::File,
    len: usize,
    hash: [u8; 32],
}

/// Only a checked immutable cache entry or the compiler's just-published
/// artifact can be mapped here. Address-dependent edits happen on private
/// pages before publication. The file can be reused after a restart.
///
/// `hash` is the SHA-256 of the native prefix, which the caller verified if the
/// engine supports block counters.
unsafe fn map_prefix(
    engine: &wasmtime::Engine,
    file: std::fs::File,
    len: usize,
    hash: &[u8; 32],
    target: Option<&wasmtime::Module>,
) -> wasmtime::Result<wasmtime::Module> {
    // SAFETY: the caller checked the native image and its length.
    unsafe {
        if let Some(runtime) = target
            && engine.offscript_links_imports()
            && let Some(module) = linked::SHARED.get_or_load(engine, runtime, hash, len, || {
                let load = || -> wasmtime::Result<_> {
                    let duplicate = file.try_clone()?;
                    wasmtime::Module::offscript_deserialize_open_file_prefix(engine, duplicate, len, runtime)
                };
                match load() {
                    Ok(module) => {
                        if tier_stats_enabled() && module.offscript_block_counters().is_none() {
                            eprintln!("unit links {:?}", engine.offscript_import_link_stats());
                        }
                        Some(module)
                    }
                    Err(error) => {
                        static WARN: std::sync::Once = std::sync::Once::new();
                        if std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
                            WARN.call_once(|| {
                                eprintln!("unit links unavailable, retrying with indirect calls: {error:#}");
                            });
                        }
                        None
                    }
                }
            })
        {
            return Ok(module);
        }
        wasmtime::Module::deserialize_open_file_prefix(engine, file, len)
    }
}

impl CachedImage {
    /// Read only the trailer. Neither a rejected group nor a layout job
    /// seeing its own counting image needs to fault in the code.
    fn read<'a>(files: &FileStore, name: &str, record: &'a mut Vec<u8>) -> Option<(Self, Record<'a>)> {
        use std::io::{Read, Seek, SeekFrom};
        let (mut file, size) = files.open_file(name, FILE_LIMIT)?;
        let mut footer = [0; 4];
        file.seek(SeekFrom::End(-4)).ok()?;
        file.read_exact(&mut footer).ok()?;
        let n = u64::from(u32::from_le_bytes(footer));
        let prefix = size.checked_sub(n + 4)?;
        if !(96..=RECORD_LIMIT).contains(&n) || !(1..=super::NATIVE_LIMIT).contains(&prefix) {
            return None;
        }
        file.seek(SeekFrom::Start(prefix)).ok()?;
        record.clear();
        record.reserve_exact(n as usize);
        if (&mut file).take(n).read_to_end(record).ok()? as u64 != n {
            return None;
        }
        let (hash, fields) = decode_record(record, prefix)?;
        Some((Self { file, len: prefix.try_into().ok()?, hash }, fields))
    }

    fn load(mut self, engine: &wasmtime::Engine, target: Option<&wasmtime::Module>) -> Option<wasmtime::Module> {
        use std::io::{Read, Seek};
        let adaptive = engine.offscript_supports_block_counters();
        let linking = target.is_some() && engine.offscript_links_imports();
        let file_id = file_identity(&self.file);
        // Fast path for unlinked loads: reuse an already mapped, verified,
        // immutable Module for this exact immutable inode and Engine.
        // Linked loads share via `linked::SHARED` keyed on `(hash, len, runtime)`
        // (weak references so private-page budget charges drop promptly).
        if !linking
            && let Some(id) = file_id
            && let Some(module) = shared_tier_modules().lookup_by_file(engine, id, self.hash, self.len, adaptive)
        {
            record_shared_tier_hit(self.len);
            return Some(module);
        }
        // Adaptive engines can replace running code. Bind replacements to
        // the exact Wasm. Ordinary trusted loads keep demand paging.
        if adaptive {
            self.file.rewind().ok()?;
            let mut digest = Sha256::new();
            let mut buffer = [0; 16 << 10];
            let mut left = self.len;
            while left > 0 {
                let chunk = &mut buffer[..left.min(16 << 10)];
                self.file.read_exact(chunk).ok()?;
                digest.update(&*chunk);
                left -= chunk.len();
            }
            if digest.finalize().as_slice() != self.hash { return None; }
            if !linking
                && let Some(module) = shared_tier_modules().lookup_by_hash(engine, self.hash, self.len, true)
            {
                record_shared_tier_hit(self.len);
                return Some(module);
            }
        } else if !linking
            && file_id.is_none()
            && let Some(module) = shared_tier_modules().lookup_by_hash(engine, self.hash, self.len, false)
        {
            record_shared_tier_hit(self.len);
            return Some(module);
        }
        // SAFETY: as for map_native, FileStore verified the private immutable
        // file. The checked trailer binds the size of its native prefix.
        let module = unsafe { map_prefix(engine, self.file, self.len, &self.hash, target) }.ok()?;
        if !linking {
            record_shared_tier_miss();
            if module.offscript_block_counters().is_none() {
                shared_tier_modules().insert(file_id, self.hash, self.len, adaptive, module.clone());
            }
        }
        Some(module)
    }

    #[cfg(feature = "adaptive-codegen")]
    pub(crate) fn uncounted(
        self,
        engine: &wasmtime::Engine,
        counted: Option<[u8; 32]>,
        target: Option<&wasmtime::Module>,
    ) -> Option<wasmtime::Module> {
        // Never skip validation to accept a replacement. Bypass only our
        // own counting image, which cannot be used as a replacement.
        if counted == Some(self.hash) || !engine.offscript_supports_block_counters() { return None; }
        let module = self.load(engine, target)?;
        module.offscript_block_counters().is_none().then_some(module)
    }
}

/// Native bytes created by this process. Only Wasmtime's compiler and
/// serializer can supply the bytes that we publish and map as code.
pub(crate) struct NativeImage<'a> {
    engine: &'a wasmtime::Engine,
    bytes: Vec<u8>,
    hash: [u8; 32],
}

impl<'a> NativeImage<'a> {
    fn new(engine: &'a wasmtime::Engine, bytes: Vec<u8>) -> Self {
        Self { engine, hash: Sha256::digest(&bytes).into(), bytes }
    }

    /// Publish the counting compiler's original, zero-count image. Loading
    /// it into an anonymous mapping just to serialize it again would also
    /// register all its types and unwind metadata twice.
    #[cfg(feature = "adaptive-codegen")]
    pub(crate) fn counted(
        engine: &'a wasmtime::Engine,
        trainer: &wasmtime::OffscriptTrainer,
        wasm: &[u8],
        limit: usize,
    ) -> wasmtime::Result<(Self, Option<wasmtime::OffscriptRecording>)> {
        let (bytes, recording) = trainer.precompile(wasm, limit)?;
        Ok((Self::new(engine, bytes), recording))
    }

    /// Rebuild a measured layout directly as its final serialized image.
    /// The only bytes admitted here are generated by this engine.
    #[cfg(feature = "adaptive-codegen")]
    pub(crate) fn learned(
        wasm: &[u8],
        before: &'a wasmtime::Module,
        recording: Option<&wasmtime::OffscriptRecording>,
        feedback: Option<Vec<(u32, u64, Vec<u32>)>>,
    ) -> wasmtime::Result<Self> {
        let engine = before.engine();
        let bytes = if let Some(recording) = recording {
            recording.compile_layout_serialized(wasm, before, feedback)?
        } else {
            let mut builder = wasmtime::CodeBuilder::new(engine);
            builder.wasm_binary(wasm, None)?;
            match feedback {
                Some(counts) => builder.offscript_seed_layout(counts)?,
                None => builder.offscript_block_layout(before)?,
            };
            builder.compile_module_serialized()?
        };
        Ok(Self::new(engine, bytes))
    }

    #[cfg(feature = "adaptive-codegen")]
    pub(crate) fn hash(&self) -> [u8; 32] {
        self.hash
    }
}

/// The first offset after every name in a snapshot (names are ordered by offset).
pub(crate) fn names_end(names: &[(u32, Vec<u8>)]) -> u32 {
    names.last().map_or(0, |(at, _)| at.saturating_add(1))
}

/// A batch the index lists: its function ids (sorted), program batches, and
/// specialization-affecting parameter-feedback digest.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Entry {
    pub heat: u64,
    pub ids: Vec<u32>,
    pub batches: Vec<u32>,
    pub param_digest: [u8; 32],
    /// Aligned with ids for specialized fixed-script batches. Never persist
    /// store-local shape ids or raw parameter observations.
    pub param_tags: Box<[u64]>,
}

impl Entry {
    /// A short prefix of calls can yield narrower hints than the stored
    /// batch, even when every specialized function has already run. Only
    /// offer code whose guards cover all observations. A polymorphic
    /// parameter is observed even when it supplies no specialization.
    pub(crate) fn compatible_digest(&self, live: &crate::param_feedback::Snapshot) -> Option<[u8; 32]> {
        if self.param_tags.len() != self.ids.len() || !crate::param_feedback::enabled() {
            return None;
        }
        for (&id, &tags) in self.ids.iter().zip(&self.param_tags) {
            if let Some(params) = live.get(&id) {
                if !crate::param_feedback::accepts_observations(tags, params) { return None; }
            }
        }
        Some(self.param_digest)
    }

    pub(crate) fn valid(&self, program: &crate::lazy::Program) -> bool {
        !self.batches.is_empty() && !self.ids.is_empty() && self.ids.is_sorted()
            && self.ids.last().is_some_and(|&id| (id as usize) < program.functions())
            && self.batches.iter().all(|&b| program.batch(b as usize).is_some_and(|ids|
                ids.iter().all(|id| self.ids.binary_search(&id).is_ok())))
    }
}

impl Identity {
    #[cfg(feature = "adaptive-codegen")]
    pub(crate) fn layout_key(&self) -> LayoutKey {
        LayoutKey { link_runtime: self.link_runtime.clone(), stem: self.stem.clone(), source: self.source, module_feedback: self.module_feedback,
            profile: self.profile.clone(), record: self.record }
    }

    /// `names_end`: for a linked module, where the snapshot of canonical
    /// names its units compile against ends.
    pub(crate) fn new(
        engine: &wasmtime::Engine,
        variant: Variant,
        options: crate::JavascriptOptions,
        program: &crate::lazy::Program,
        id_base: u32,
        names_end: Option<u32>,
    ) -> Option<Self> {
        if !enabled() { return None; }
        // Library tests use a cache only when they ask for one: a thread's
        // own directory and build tag, or OFFSCRIPT_TIER_CACHE_TEST_DIR.
        #[cfg(test)]
        {
            let (directory, build) = TEST_STORE.with(|test| test.borrow().clone())
                .or_else(|| std::env::var_os("OFFSCRIPT_TIER_CACHE_TEST_DIR").map(|directory| (directory.into(), "test".into())))?;
            Self::with_files(FileStore::for_test(&directory).ok()?, &build, engine, variant, options, program, id_base, names_end)
        }
        #[cfg(not(test))]
        {
            let (_, current) = super::unit_tokens()?;
            Self::with_files(FileStore::open()?, &current, engine, variant, options, program, id_base, names_end)
        }
    }

    pub(crate) fn with_files(
        files: FileStore,
        build: &str,
        engine: &wasmtime::Engine,
        variant: Variant,
        options: crate::JavascriptOptions,
        program: &crate::lazy::Program,
        id_base: u32,
        names_end: Option<u32>,
    ) -> Option<Self> {
        Self::identity(Some(files), None, build, engine, variant, options, program, Some((id_base, names_end)), None)
    }

    pub(crate) fn for_visit(history: TierUpHistory, disk: bool, engine: &wasmtime::Engine, variant: Variant,
        options: crate::JavascriptOptions, program: &crate::lazy::Program, dynamic: Option<[u8; 32]>) -> Option<Self> {
        if !enabled() { return None; }
        let (_, build) = super::unit_tokens()?;
        #[cfg(test)]
        let files = disk.then(|| TEST_STORE.with(|test| test.borrow().as_ref().and_then(|(dir, _)| FileStore::for_test(dir).ok()))).flatten();
        #[cfg(not(test))]
        let files = disk.then(FileStore::open).flatten();
        Self::identity(files, Some(history), &build, engine, variant, options, program, None, dynamic)
    }

    fn identity(files: Option<FileStore>, history: Option<TierUpHistory>, build: &str, engine: &wasmtime::Engine,
        variant: Variant, options: crate::JavascriptOptions, program: &crate::lazy::Program, fixed: Option<(u32, Option<u32>)>, dynamic: Option<[u8; 32]>) -> Option<Self> {
        let mut digest = Sha256::new();
        digest.update(b"offscript tier-up batch v1\0");
        digest.update(build.as_bytes());
        if let Some((base, names_end)) = fixed {
            digest.update(b"fixed");
            digest.update(names_end.map_or_else(|| program.native_digest(), |end| program.digest_against_names(end)));
            digest.update(base.to_le_bytes());
        } else {
            digest.update(b"visit");
            digest.update(env!("OFFSCRIPT_RUNTIME_BUILD_ID").as_bytes());
            if let Some(key) = dynamic {
                // Exact parameters, body, dynamic kind and caller flags.
                digest.update(b"generated");
                digest.update(key);
            } else {
                digest.update(b"script");
            }
            if let crate::lazy::Tables::Bound { original, free, .. } = &program.tables {
                digest.update(original.native_digest());
                for (key, _) in free { digest.update(key.to_le_bytes()); }
            } else {
                digest.update(program.native_digest());
            }
        }
        digest.update(variant.name().as_bytes());
        digest.update(crate::browser::typed::cache_key(variant));
        digest.update(super::option_bits(options).to_le_bytes());
        digest.update([u8::from(std::env::var_os("OFFSCRIPT_ENVIRONMENTS").is_none_or(|value| value != "0"))]);
        digest.update([u8::from(crate::call_feedback::script::enabled())]);
        digest.update([u8::from(crate::call_feedback::enabled()), u8::from(crate::call_feedback::stats()), u8::from(crate::call_feedback::full_recording()), u8::from(crate::call_feedback::collecting()), u8::from(crate::call_feedback::constructs()), u8::from(crate::call_feedback::construct_outline()), u8::from(crate::param_feedback::enabled()), u8::from(crate::param_feedback::collecting()), u8::from(crate::call_protocol::leaf_budget_elision()), u8::from(crate::spec_inline::enabled())]);
        // An unobserved sibling cannot distinguish which facts were enabled
        // when the stored batch was compiled.
        digest.update([crate::param_feedback::value_facts() as u8, crate::param_feedback::string_facts() as u8]);
        digest.update(crate::units::optimization_tag().as_bytes());
        digest.update(super::engine_content_hash(engine).as_bytes());
        // Not part of the engine's hash: artifacts with import stubs differ.
        if engine.offscript_links_imports() { digest.update(b"import links v2"); }
        let digest = digest.finalize();
        // The build token also lets `FileStore::retire` drop older builds' entries.
        let stem = format!("unit-v{}{build}-T{}", super::VERSION, hex(&digest));
        Some(Self { link_runtime: None, stem, source: program.scripts.first()?.identity, files, history, module_feedback: None, profile: None, record: None })
    }

    /// Move to the namespace of units that count their blocks until they are
    /// laid out again. Their records can hold counted code, which nothing but
    /// a learning process may run. Rehash rather than append: these names can
    /// approach NAME_MAX.
    pub(crate) fn bind_learning(&mut self) {
        let at = self.stem.rfind("-T").expect("a namespace digest");
        let mut digest = Sha256::new();
        digest.update(b"offscript counted tier-up v1\0");
        digest.update(self.stem.as_bytes());
        self.stem.truncate(at);
        self.stem.push_str("-T");
        self.stem.push_str(&hex(&digest.finalize()));
    }

    /// The module namespace already binds the exact source, descriptors,
    /// resolved capture keys and fixed lazy-ID base. Also distinguish the
    /// call-site feedback used to generate direct calls and the two sets
    /// of scalar entry points proven available in the requesting Store.
    pub(crate) fn bind_module_batch(
        &mut self, request: &crate::lazy::LazyRequest, plans: &crate::speculative::Plans,
        reads: &crate::tier0::read_feedback::Snapshot, grouped: bool,
    ) {
        let mut digest = Sha256::new();
        digest.update(b"offscript module tier-up v1\0");
        digest.update(crate::dynamic::script_compiler_policy());
        digest.update((request.call_feedback.len() as u64).to_le_bytes());
        for (id, sites) in &request.call_feedback {
            digest.update(id.to_le_bytes());
            digest.update((sites.len() as u64).to_le_bytes());
            for site in sites {
                digest.update(site.offset.to_le_bytes());
                digest.update(site.target.to_le_bytes());
                digest.update([u8::from(site.construct)]);
            }
        }
        for targets in [&request.compiled_call_targets, &request.compiled_construct_targets] {
            digest.update((targets.len() as u64).to_le_bytes());
            for target in targets { digest.update(target.to_le_bytes()); }
        }
        // A side exit resumes the current Store's live bytecode. Partition
        // both disk lookup and in-flight sharing by the exact resume PCs,
        // constants, register assignments and inlined plans. Hash once on
        // the compiler worker. Mutable IC cells stay in the originating Store.
        if !plans.is_empty() {
            digest.update(b"offscript-resume-v1");
            digest.update(postcard::to_allocvec(plans).expect("bounded plan"));
        }
        if !reads.is_empty() {
            digest.update(b"offscript-read-feedback-v1");
            for (id, sites) in reads {
                digest.update(id.to_le_bytes());
                digest.update((sites.len() as u32).to_le_bytes());
                for (name, path) in sites {
                    digest.update(name.to_le_bytes());
                    digest.update([*path as u8]);
                }
            }
        }
        self.module_feedback = Some(digest.finalize().into());
        // Only grouped units can serve a later request for a subset.
        self.profile = if grouped && reads.is_empty() { Profile::new(request, plans).map(Arc::new) } else { None };
    }

    pub(crate) fn record_name(&self, ids: &[u32], full: bool, param_digest: [u8; 32]) -> String {
        self.record_named(&self.record_digest(ids, full, param_digest))
    }

    fn record_named(&self, digest: &[u8; 32]) -> String { format!("{}-{}.tier", self.stem, hex(digest)) }

    fn record_digest(&self, ids: &[u32], full: bool, param_digest: [u8; 32]) -> [u8; 32] {
        if let Some(record) = self.record { return record; }
        let mut digest = Sha256::new();
        if let Some(feedback) = self.module_feedback {
            digest.update(b"module");
            digest.update(feedback);
        }
        digest.update([u8::from(full)]);
        for id in ids { digest.update(id.to_le_bytes()); }
        if param_digest != [0u8; 32] {
            digest.update(b"pf2");
            digest.update(param_digest);
        }
        digest.finalize().into()
    }

    fn index_name(&self) -> String { format!("{}.tierindex", self.stem) }

    /// The batches stored for this program, newest last.
    pub(crate) fn index(&self, engine: &wasmtime::Engine) -> Vec<Entry> {
        let mut entries = self.disk_index();
        if let Some(history) = &self.history {
            for entry in history.index(&self.stem, engine) {
                entries.retain(|e| e.ids != entry.ids || e.param_digest != entry.param_digest);
                entries.push(entry);
            }
        }
        entries
    }

    fn disk_index(&self) -> Vec<Entry> {
        let Some(bytes) = self.files.as_ref().and_then(|f| f.read(&self.index_name(), INDEX_LIMIT)) else { return Vec::new() };
        decode_index(&bytes).unwrap_or_default()
    }

    /// The batch's link record and native code, if stored and loadable.
    pub(crate) fn load(&self, engine: &wasmtime::Engine, entry: &Entry, full: bool, param_digest: [u8; 32]) -> Option<(Arc<crate::dynamic::ScriptUnit>, wasmtime::Module)> {
        self.load_batch(engine, &entry.ids, full, param_digest, || entry.clone())
    }

    /// Ordinary script workers only need the ids for lookup. Copy batch
    /// metadata only when promoting a disk hit into a host's shared history.
    pub(crate) fn load_batch(
        &self, engine: &wasmtime::Engine, ids: &[u32], full: bool, param_digest: [u8; 32],
        history_entry: impl FnOnce() -> Entry,
    ) -> Option<(Arc<crate::dynamic::ScriptUnit>, wasmtime::Module)> {
        if let Some(hit) = self.history.as_ref().and_then(|h| h.load(&self.stem, ids, full, param_digest, engine)) { return Some(hit); }
        let files = self.files.as_ref()?;
        let mut bytes = Vec::new();
        let (image, (stored_ids, metadata, wasm, _)) =
            CachedImage::read(files, &self.record_name(ids, full, param_digest), &mut bytes)?;
        if stored_ids != ids { return None; }
        let (unit, module) = self.restore(engine, image, metadata, wasm)?;
        if let Some(history) = &self.history {
            let mut stored = history_entry();
            if stored.param_digest != param_digest { stored.param_tags = Box::default(); }
            stored.param_digest = param_digest;
            history.insert(&self.stem, self.source, &stored, full, param_digest, &unit, &module);
        }
        Some((unit, module))
    }

    /// A checked record's unit, with the native code it names.
    fn restore(&self, engine: &wasmtime::Engine, image: CachedImage, metadata: &[u8], wasm: &[u8])
        -> Option<(Arc<crate::dynamic::ScriptUnit>, wasmtime::Module)>
    {
        let unit = crate::dynamic::ScriptUnit::restore(wasm.to_vec(), metadata).ok()?;
        if !unit.position_independent { return None; }
        let module = image.load(engine, self.link_runtime.as_ref())?;
        if unit.wasm.is_empty() && module.offscript_block_counters().is_some() { return None; }
        Some((Arc::new(unit), module))
    }

    /// The facts of the last bound batch, or of a record from `load_group`.
    pub(crate) fn profile(&self) -> Option<&Arc<Profile>> { self.profile.as_ref() }

    /// The whole unit of a planned group, when the caller has only part of
    /// it hot. `exact` names that part's own record, which wins if stored.
    /// Never compiles, and rejects a record before mapping its code. The
    /// returned identity stands for that record alone.
    pub(crate) fn load_group(
        &self, engine: &wasmtime::Engine, exact: &str, batches: &[u32], ids: &[u32], serves: impl FnOnce(&Profile) -> bool,
    ) -> Option<(Arc<crate::dynamic::ScriptUnit>, wasmtime::Module, Self)> {
        let files = self.files.as_ref()?;
        // Checked first: a new group has none, and this reads no contents.
        if files.open_file(exact, FILE_LIMIT).is_some() { return None; }
        let record = self.group_unit(files, batches)?;
        let mut bytes = Vec::new();
        let (image, (stored_ids, metadata, wasm, profile)) =
            CachedImage::read(files, &self.record_named(&record), &mut bytes)?;
        if stored_ids != ids { return None; }
        let profile = Profile::decode(profile, ids)?;
        if !serves(&profile) { return None; }
        let (unit, module) = self.restore(engine, image, metadata, wasm)?;
        // Later writes of this unit must keep the name and facts just read, not
        // take those of the hot part.
        let bound = Self {
            link_runtime: self.link_runtime.clone(), stem: self.stem.clone(), source: self.source, files: None, history: None,
            module_feedback: self.module_feedback, profile: Some(Arc::new(profile)), record: Some(record),
        };
        Some((unit, module, bound))
    }

    /// The Wasm and link record that a batch's record holds now, which may be
    /// those of another worker. A unit in training reads them back here, so
    /// that it need not keep them in memory between requests.
    #[cfg(feature = "adaptive-codegen")]
    pub(crate) fn stored(&self, ids: &[u32], full: bool, param_digest: [u8; 32])
        -> Option<(Arc<crate::dynamic::ScriptUnit>, CachedImage)>
    {
        let mut bytes = Vec::new();
        let (image, (stored_ids, metadata, wasm, _)) =
            CachedImage::read(self.files.as_ref()?, &self.record_name(ids, full, param_digest), &mut bytes)?;
        if stored_ids != ids || wasm.is_empty() { return None; }
        let unit = Arc::new(crate::dynamic::ScriptUnit::restore(wasm.to_vec(), metadata).ok()?);
        Some((unit, image))
    }

    /// Store a freshly compiled batch, then list it in the program's index.
    ///
    /// Returns the same code mapped from the file just published, if it was.
    /// A caller that keeps the code should keep that module instead: the
    /// compiled one is an anonymous image, resident in full for its lifetime,
    /// while about half of a small batch's image is metadata that ordinary
    /// execution never reads.
    pub(crate) fn store(&self, entry: &Entry, full: bool, param_digest: [u8; 32], unit: &Arc<crate::dynamic::ScriptUnit>, module: &wasmtime::Module, remember_group: bool) -> Option<wasmtime::Module> {
        let image = self.files.as_ref().and_then(|_| module.serialize().ok())
            .filter(|bytes| bytes.len() as u64 <= super::NATIVE_LIMIT)
            .map(|bytes| NativeImage::new(module.engine(), bytes));
        let mapped = image.and_then(|image| self.publish(entry, full, param_digest, unit, image, remember_group).ok());
        if let Some(history) = &self.history {
            history.insert(&self.stem, self.source, entry, full, param_digest, unit, mapped.as_ref().unwrap_or(module));
        }
        mapped
    }

    #[cfg(feature = "adaptive-codegen")]
    pub(crate) fn store_counted(&self, entry: &Entry, full: bool, param_digest: [u8; 32], unit: &Arc<crate::dynamic::ScriptUnit>, image: NativeImage<'_>, remember_group: bool) -> Option<wasmtime::Module> {
        let mapped = self.publish(entry, full, param_digest, unit, image, remember_group).ok()?;
        if let Some(history) = &self.history {
            history.insert(&self.stem, self.source, entry, full, param_digest, unit, &mapped);
        }
        Some(mapped)
    }

    /// Layout jobs have no in-memory history. Always allow installation
    /// from the original bytes if publishing or mapping the new image fails.
    #[cfg(feature = "adaptive-codegen")]
    pub(crate) fn store_layout(
        &self, entry: &Entry, full: bool, param_digest: [u8; 32],
        unit: &crate::dynamic::ScriptUnit, image: NativeImage<'_>,
    ) -> wasmtime::Result<(wasmtime::Module, bool)> {
        let image = match self.publish(entry, full, param_digest, unit, image, false) {
            Ok(module) => return Ok((module, true)),
            Err(image) => image,
        };
        // SAFETY: NativeImage can only be constructed from trusted
        // Wasmtime output and carries its originating execution engine.
        let module = unsafe { wasmtime::Module::deserialize(image.engine, image.bytes)? };
        Ok((module, false))
    }

    fn publish<'a>(
        &self, entry: &Entry, full: bool, param_digest: [u8; 32],
        unit: &crate::dynamic::ScriptUnit, image: NativeImage<'a>, remember_group: bool,
    ) -> Result<wasmtime::Module, NativeImage<'a>> {
        let Some(files) = self.files.as_ref() else { return Err(image); };
        let len = image.bytes.len();
        if len as u64 > super::NATIVE_LIMIT { return Err(image); }
        let Ok(metadata) = unit.link_metadata() else { return Err(image); };
        let digest = self.record_digest(&entry.ids, full, param_digest);
        // Only a unit of several batches can be asked for in part. Every write
        // of its record keeps the profile: a later one must not make the name
        // that the plan already has useless.
        let profile = self.profile.as_ref().filter(|_| entry.batches.len() > 1)
            .and_then(|profile| postcard::to_allocvec(&**profile).ok()).unwrap_or_default();
        let mut record = encode_record(&image.hash, len as u64, &entry.ids, &metadata, &unit.wasm, &profile);
        if record.len() as u64 > RECORD_LIMIT { return Err(image); }
        record.extend_from_slice(&(record.len() as u32).to_le_bytes());
        let has_profile = !profile.is_empty();
        drop(profile);
        drop(metadata);
        let mut writes = files.batch();
        let Ok(file) = writes.write_tier(&self.record_named(&digest), &image.bytes, &record) else {
            return Err(image);
        };
        drop(record);
        let file_id = file_identity(&file);
        let hash = image.hash;
        let linking = self.link_runtime.is_some() && image.engine.offscript_links_imports();
        // SAFETY: the file is our own immutable inode, opened before the
        // rename. Only the complete image from Wasmtime is mapped as code.
        let Ok(mapped) = (unsafe { map_prefix(image.engine, file, len, &hash, self.link_runtime.as_ref()) }) else {
            return Err(image);
        };
        // The mapping now owns the code. Avoid retaining a second copy
        // through index lock contention or cache eviction.
        drop(image);
        // Share freshly published immutable (uncounted) unlinked modules in
        // memory so sibling workers reuse this exact mapping without re-hashing
        // or mmap. Linked modules are already shared weakly via `linked::SHARED`.
        if !linking && mapped.offscript_block_counters().is_none() {
            shared_tier_modules().insert(file_id, hash, len, true, mapped.clone());
        }
        // A Node module can remember which hot batches shared this compile.
        // Never add a module to the ordinary script replay index.
        if self.module_feedback.is_some() {
            if remember_group {
                self.remember_group(files, &entry.batches, has_profile.then_some(digest),
                    |name, bytes| { let _ = writes.write(name, bytes); });
            }
            return Ok(mapped);
        }
        // Independent workers in this process must publish both index entries.
        // Writers in different processes can still race, costing a later miss.
        static INDEX_WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _writer = INDEX_WRITE.lock().unwrap();
        let mut index = self.disk_index();
        index.retain(|stored| stored.ids != entry.ids || stored.param_digest != entry.param_digest);
        index.push(entry.clone());
        if index.len() > INDEX_ENTRIES { index.drain(..index.len() - INDEX_ENTRIES); }
        let _ = writes.write(&self.index_name(), &encode_index(&index));
        Ok(mapped)
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes { let _ = write!(text, "{byte:02x}"); }
    text
}

fn checked(mut payload: Vec<u8>) -> Vec<u8> {
    let check: [u8; 32] = Sha256::digest(&payload).into();
    payload.extend(check);
    payload
}

fn verified(bytes: &[u8]) -> Option<&[u8]> {
    let (payload, check) = bytes.split_at_checked(bytes.len().checked_sub(32)?)?;
    (Sha256::digest(payload).as_slice() == check).then_some(payload)
}

fn encode_record(native: &[u8; 32], native_len: u64, ids: &[u32], metadata: &[u8], wasm: &[u8], profile: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(100 + ids.len() * 4 + metadata.len() + wasm.len() + profile.len());
    out.extend(MAGIC);
    out.extend(native_len.to_le_bytes());
    out.extend(native);
    for value in [ids.len(), metadata.len(), wasm.len(), profile.len()] { out.extend((value as u32).to_le_bytes()); }
    for id in ids { out.extend(id.to_le_bytes()); }
    out.extend(metadata);
    out.extend(wasm);
    out.extend(profile);
    checked(out)
}

/// Function ids, link metadata, Wasm and encoded profile.
type Record<'a> = (Vec<u32>, &'a [u8], &'a [u8], &'a [u8]);

fn decode_record(bytes: &[u8], prefix: u64) -> Option<([u8; 32], Record<'_>)> {
    let mut rest = verified(bytes)?;
    let mut take = |count: usize| -> Option<&[u8]> {
        let (head, tail) = rest.split_at_checked(count)?;
        rest = tail;
        Some(head)
    };
    if take(8)? != MAGIC || take(8)? != prefix.to_le_bytes() { return None; }
    let native = take(32)?.try_into().ok()?;
    let mut word = || -> Option<usize> { Some(u32::from_le_bytes(take(4)?.try_into().ok()?) as usize) };
    let (count, metadata, wasm, profile) = (word()?, word()?, word()?, word()?);
    let mut take = |count: usize| -> Option<&[u8]> {
        let (head, tail) = rest.split_at_checked(count)?;
        rest = tail;
        Some(head)
    };
    let ids = take(count.checked_mul(4)?)?.chunks_exact(4).map(|word| u32::from_le_bytes(word.try_into().unwrap())).collect();
    let metadata = take(metadata)?;
    let wasm = take(wasm)?;
    let profile = take(profile)?;
    rest.is_empty().then_some((native, (ids, metadata, wasm, profile)))
}

fn encode_index(entries: &[Entry]) -> Vec<u8> {
    let mut out = INDEX_MAGIC.to_vec();
    out.extend(postcard::to_allocvec(entries).unwrap_or_default());
    checked(out)
}

fn decode_index(bytes: &[u8]) -> Option<Vec<Entry>> {
    let payload = verified(bytes)?;
    let entries: Vec<Entry> = postcard::from_bytes(payload.strip_prefix(INDEX_MAGIC)?).ok()?;
    (entries.len() <= INDEX_ENTRIES && entries.iter().all(|entry| {
        entry.ids.is_sorted() && !entry.ids.is_empty()
            && (entry.param_tags.is_empty() || entry.param_tags.len() == entry.ids.len())
    })).then_some(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_history_evicts_old_scripts_and_shares_only_with_the_same_engine() {
        let engine = crate::units::testing::engine();
        let module = wasmtime::Module::new(engine, b"\0asm\x01\0\0\0").unwrap();
        let unit = Arc::new(crate::dynamic::ScriptUnit { cache_ownership: None, position_independent: true,
            wasm: vec![], data: vec![], names: vec![], data_start: 0, table_length: 0,
            names_digest: [0; 32], dependencies: vec![] });
        let entry = Entry { param_tags: Box::default(), heat: 32, ids: vec![0], batches: vec![0], param_digest: [0; 32] };
        let history = TierUpHistory::default();
        // Hold the source, build token, engine and executable digest constant.
        // Only the dispatch ABI in the shared history key changes.
        let options = Default::default();
        let snapshot = crate::dynamic::LazyScriptSnapshot::independent(Variant::Script, options,
            "function revisionProbe() { return 1; }".to_owned(), 0, crate::lazy::LazyOptions {
                tier_threshold: Some(u32::MAX), ..Default::default()
            });
        let compiled = crate::dynamic::compile_lazy_script_snapshot(&snapshot).unwrap();
        let current = Identity::identity(None, Some(history.clone()), "-test", engine, Variant::Script,
            options, &compiled.program, None, None).unwrap();
        let suffix = current.stem.strip_prefix(&format!("unit-v{}-", super::super::VERSION)).unwrap();
        for old in [19, 20, 21, 22, 23] {
            history.insert(&format!("unit-v{old}-{suffix}"), current.source, &entry, true, [0; 32], &unit, &module);
        }
        assert!(history.may_contain(current.source));
        assert!(current.index(engine).is_empty());
        assert!(current.load(engine, &entry, true, [0; 32]).is_none());
        for id in 0..2048u64 { history.insert(&id.to_string(), (id, 1), &entry, true, [0; 32], &unit, &module); }
        assert_eq!(history.usage().1, 1024);
        assert!(!history.may_contain((0, 1)));
        assert!(history.load("0", &[0], true, [0; 32], engine).is_none());
        let (shared, code) = history.load("2047", &[0], true, [0; 32], engine).unwrap();
        assert!(Arc::ptr_eq(&shared, &unit) && wasmtime::Module::same(&code, &module));
        assert!(history.load("2047", &[0], true, [1; 32], engine).is_none(), "distinct param digest must miss");
        assert!(history.load("2047", &[0], true, [0; 32], &wasmtime::Engine::default()).is_none());

        // Disk load overridden with a different param_digest must store the
        // loaded param_digest on Entry in TierUpHistory (no stale digest).
        let dir = std::env::temp_dir().join(format!("offscript-tier-cache-digest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files = FileStore::for_test(&dir).unwrap();
        let writer = Identity::identity(Some(files), None, "-test", engine, Variant::Script,
            options, &compiled.program, None, None).unwrap();
        let d_disk = [42u8; 32];
        let d_stale = [99u8; 32];
        let stored_entry = Entry { param_tags: Box::default(), heat: 10, ids: vec![0], batches: vec![0], param_digest: d_disk };
        let mapped = writer.store(&stored_entry, true, d_disk, &unit, &module, false).expect("published code is mapped");
        assert!(!wasmtime::Module::same(&mapped, &module));
        assert_eq!(mapped.text(), module.text(), "the mapped file contains the original code");
        assert!(current.store(&stored_entry, true, d_disk, &unit, &module, false).is_none(), "no disk cache");
        let fresh_history = TierUpHistory::default();
        let reader = Identity::identity(Some(FileStore::for_test(&dir).unwrap()), Some(fresh_history.clone()), "-test", engine, Variant::Script,
            options, &compiled.program, None, None).unwrap();
        let stale_query = Entry { param_tags: Box::default(), heat: 10, ids: vec![0], batches: vec![0], param_digest: d_stale };
        assert!(reader.load(engine, &stale_query, true, d_disk).is_some());
        let indexed = fresh_history.index(&reader.stem, engine);
        assert_eq!(indexed.len(), 1);
        assert_eq!(indexed[0].param_digest, d_disk, "history Entry must record the loaded param_digest");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn counted_records_restart_at_zero_and_prove_their_code() {
        let mut config = crate::runtime_config();
        config.offscript_accept_block_counters(true);
        let engine = wasmtime::Engine::new(&config).unwrap();
        unsafe { config.cranelift_flag_enable("enable_block_counters"); }
        let training = wasmtime::Engine::new(&config).unwrap();
        let counted = |result: u32| {
            let wasm = wat::parse_str(format!("(module (func (export \"run\") (param i32) (result i32)
                local.get 0 if (result i32) i32.const {result} else i32.const 2 end))")).unwrap();
            let native = training.precompile_module(&wasm).unwrap();
            (wasm, unsafe { wasmtime::Module::deserialize(&engine, native) }.unwrap())
        };
        let total = |module: &wasmtime::Module| module.offscript_block_counters().unwrap()
            .functions().flat_map(|f| f.counts()).map(u64::from).sum::<u64>();
        let (wasm, module) = counted(1);
        let unit = Arc::new(crate::dynamic::ScriptUnit { cache_ownership: None, position_independent: true,
            wasm, data: vec![], names: vec![], data_start: 0, table_length: 0,
            names_digest: [0; 32], dependencies: vec![] });
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
        let run = instance.get_typed_func::<i32, i32>(&mut store, "run").unwrap();
        assert_eq!(run.call(&mut store, 1).unwrap(), 1);
        assert_ne!(total(&module), 0);

        let options = Default::default();
        let snapshot = crate::dynamic::LazyScriptSnapshot::independent(Variant::Script, options,
            "function countedProbe() { return 1; }".to_owned(), 0, crate::lazy::LazyOptions {
                tier_threshold: Some(u32::MAX), ..Default::default()
            });
        let program = crate::dynamic::compile_lazy_script_snapshot(&snapshot).unwrap().program;
        let dir = std::env::temp_dir().join(format!("offscript-tier-cache-counted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let identity = || Identity::with_files(FileStore::for_test(&dir).unwrap(), "-test", &engine,
            Variant::Script, options, &program, 0, None).unwrap();
        let (plain, mut learning) = (identity(), identity());
        learning.bind_learning();
        assert_ne!(plain.stem, learning.stem);
        assert_eq!(plain.stem.len(), learning.stem.len(), "names still fit");

        let entry = Entry { param_tags: Box::default(), heat: 1, ids: vec![0], batches: vec![0], param_digest: [0; 32] };
        assert_eq!(total(&learning.store(&entry, true, [0; 32], &unit, &module, false).unwrap()), 0);
        assert!(plain.load(&engine, &entry, true, [0; 32]).is_none(), "separate namespaces");
        let (loaded, mapped) = learning.load(&engine, &entry, true, [0; 32]).unwrap();
        assert_eq!(loaded.wasm, unit.wasm);
        assert_eq!(total(&mapped), 0, "a new launch counts from zero");
        let ordinary = wasmtime::Engine::new(crate::runtime_config().offscript_accept_block_counters(false)).unwrap();
        assert!(learning.load(&ordinary, &entry, true, [0; 32]).is_none(), "other processes refuse counted code");

        // Other valid code cannot be paired with this record's Wasm.
        let files = learning.files.as_ref().unwrap();
        let name = learning.record_name(&entry.ids, true, [0; 32]);
        let original = files.read(&name, FILE_LIMIT).unwrap();
        let len = module.serialize().unwrap().len();
        let mut wrong = counted(3).1.serialize().unwrap();
        assert_eq!(wrong.len(), len);
        assert_ne!(wrong, original[..len]);
        // SAFETY: this is the unchanged serialized output of counted(3).
        unsafe { wasmtime::Module::deserialize(&engine, &wrong) }.unwrap();
        wrong.extend_from_slice(&original[len..]);
        files.write(&name, &wrong).unwrap();
        assert!(learning.load(&engine, &entry, true, [0; 32]).is_none(), "unproven code is a miss");
        for end in [0, 3, original.len() - 1] {
            files.write(&name, &original[..end]).unwrap();
            assert!(learning.load(&engine, &entry, true, [0; 32]).is_none());
        }
        for size in [0u32, 95, u32::MAX] {
            let mut damaged = original.clone();
            let footer = damaged.len() - 4;
            damaged[footer..].copy_from_slice(&size.to_le_bytes());
            files.write(&name, &damaged).unwrap();
            assert!(learning.load(&engine, &entry, true, [0; 32]).is_none());
        }
        files.write(&name, &original).unwrap();
        let (old, _) = CachedImage::read(files, &name, &mut Vec::new()).unwrap();

        // The laid-out module takes over the same record and stops counting.
        let laid_out = wasmtime::Module::new_with_block_layout(&engine, &unit.wasm, &module).unwrap();
        learning.store(&entry, true, [0; 32], &unit, &laid_out, false).unwrap();
        let (loaded, mapped) = learning.load(&engine, &entry, true, [0; 32]).unwrap();
        assert!(loaded.wasm == unit.wasm && mapped.offscript_block_counters().is_none());
        // A layout job that opened the previous inode still sees its original
        // counters even though the same name now holds different native code.
        assert!(old.load(&engine, None).unwrap().offscript_block_counters().is_some());
        assert_eq!(mapped.serialize().unwrap(), laid_out.serialize().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replay_accepts_only_observations_covered_by_stored_guards() {
        use crate::param_feedback::{self as feedback, ParamKind, KIND_SMALL_INT, KIND_STRING, KIND_NUMBER};
        let params = |kinds| vec![ParamKind { kinds, shape: 0 }];
        let mut live = feedback::Snapshot::from([(3, params(KIND_SMALL_INT)), (7, params(KIND_NUMBER))]);
        let entry = Entry {
            heat: 10,
            ids: vec![3, 7],
            batches: vec![1, 2],
            param_digest: feedback::hint_digest_snapshot(&live),
            param_tags: live.values().map(|p| feedback::hint_tags(p)).collect(),
        };
        let mut entries = decode_index(&encode_index(&[entry])).unwrap();
        let mut prior = entries.pop().unwrap();
        assert_eq!(prior.compatible_digest(&live), Some(prior.param_digest), "exact profile");
        let mut broader = prior.clone();
        live.insert(3, params(KIND_SMALL_INT | KIND_STRING));
        broader.param_digest = feedback::hint_digest_snapshot(&live);
        broader.param_tags[0] = 0;
        live.insert(3, params(KIND_SMALL_INT));
        assert_ne!(broader.param_digest, feedback::hint_digest_snapshot(&live));
        assert_eq!(broader.compatible_digest(&live), Some(broader.param_digest), "generic accepts numeric");
        live.insert(7, params(KIND_NUMBER | KIND_STRING));
        assert_eq!(broader.compatible_digest(&live), None, "another guard conflicts");
        live.remove(&7);
        live.insert(3, params(KIND_NUMBER));
        assert_eq!(prior.compatible_digest(&live), Some(prior.param_digest), "same numeric hint");
        live.insert(3, params(KIND_SMALL_INT | KIND_STRING));
        assert_eq!(prior.compatible_digest(&live), None, "observed polymorphism is not missing data");
        live.clear();
        prior.param_tags = Box::new([1]);
        assert_eq!(prior.compatible_digest(&live), None, "misaligned metadata");
        assert!(decode_index(&encode_index(&[prior])).is_none());
    }

    #[test]
    fn a_whole_unit_serves_its_hot_part_only_with_matching_facts() {
        use crate::call_feedback::{FIRST_TARGET, SECOND_TARGET, Site};
        use crate::param_feedback::{self as feedback, KIND_NULL, KIND_SMALL_INT, KIND_STRING, ParamKind};
        if !feedback::enabled() { return; }
        let site = |offset, target| Site { offset, target, construct: false };
        let kinds = |kinds| vec![ParamKind { kinds, shape: 0 }];
        let snapshot = crate::dynamic::LazyScriptSnapshot::independent(Variant::Script, Default::default(),
            "function profileProbe() { return 1; }".to_owned(), 0, crate::lazy::LazyOptions {
                tier_threshold: Some(u32::MAX), ..Default::default()
            });
        let mut request = crate::lazy::LazyRequest {
            // Function 2 calls two functions at offset 12.
            call_feedback: [(1, vec![site(4, 9), site(5, 3)]),
                (2, vec![site(6, 1), site(8, 7), site(12 | FIRST_TARGET, 5), site(12 | SECOND_TARGET, 6)])].into(),
            param_feedback: [(1, kinds(KIND_SMALL_INT)), (2, kinds(KIND_SMALL_INT))].into(),
            compiled_call_targets: [7, 9].into(), compiled_construct_targets: Default::default(),
            id_base: 0, program: crate::dynamic::compile_lazy_script_snapshot(&snapshot).unwrap().program.clone(),
            batch: 0, names: Default::default(), names_key: (0, 0), late_names: Default::default(), data_start: 0, table_length: 0,
        };
        let whole = Profile::new(&request, &Default::default()).unwrap();
        let mut bytes = postcard::to_allocvec(&whole).unwrap();
        assert_eq!(Profile::decode(&bytes, &[1, 2]).unwrap(), whole);
        assert!(Profile::decode(&bytes, &[1]).is_none());
        bytes.push(0);
        assert!(Profile::decode(&bytes, &[1, 2]).is_none());
        let mut wrong = whole.clone();
        wrong.full = !whole.full;
        assert!(!wrong.serves(&request, &[1], &[]));
        wrong.sites.swap(0, 1);
        assert!(Profile::decode(&postcard::to_allocvec(&wrong).unwrap(), &[1, 2]).is_none());

        // Function 2 has not run enough in this launch to be compiled.
        let mut seen = Observed { calls: [(2, request.call_feedback.remove(&2).unwrap())].into(),
            saturated: vec![], params: [(2, request.param_feedback.remove(&2).unwrap())].into() };
        request.compiled_call_targets = [9].into();
        assert!(whole.serves(&request, &[1], &[]));
        assert!(whole.accepts(2, false, &Observed::default()));
        assert!(whole.accepts(2, true, &seen) && whole.accepts(2, false, &seen));

        // Either target of a pair alone, but only once it stopped collecting.
        for target in [5, 6] {
            seen.calls = [(2, vec![site(12, target)])].into();
            assert!(whole.accepts(2, false, &seen) && !whole.accepts(2, true, &seen));
        }
        for other in [site(12, 7), site(8, 3), site(20, 7), Site { construct: true, ..site(8, 7) }] {
            seen.calls = [(2, vec![other])].into();
            assert!(!whole.accepts(2, false, &seen), "another target");
        }
        seen.calls.clear();
        assert!(whole.accepts(2, false, &seen) && !whole.accepts(2, true, &seen), "hot, and yet a site is unused");
        for (at, fits) in [(8, false), (12, false), (20, true)] {
            seen.saturated = vec![(2, at)];
            assert_eq!(whole.accepts(2, false, &seen), fits, "a third target at {at}");
        }
        seen.saturated.clear();
        for other in [KIND_STRING, KIND_SMALL_INT | KIND_NULL] {
            seen.params = [(2, kinds(other))].into();
            assert!(!whole.accepts(2, false, &seen), "another kind");
        }

        // Hot functions need exactly the facts that their own record names.
        request.compiled_call_targets = [3, 9].into();
        assert!(whole.serves(&request, &[1], &[1, 2, 3]), "target 3 has a local body in this group");
        assert!(!whole.serves(&request, &[1], &[]), "a direct call would be lost");
        request.compiled_call_targets.clear();
        assert!(!whole.serves(&request, &[1], &[]), "the Store would refuse it");
        request.compiled_call_targets.insert(9);
        request.param_feedback.insert(1, kinds(KIND_STRING));
        assert!(!whole.serves(&request, &[1], &[]));
        request.param_feedback.insert(1, kinds(KIND_SMALL_INT));
        assert!(whole.serves(&request, &[1], &[]));
        request.call_feedback.insert(1, vec![site(4, 9)]);
        assert!(!whole.serves(&request, &[1], &[]));
        // A Wasm export's slot belongs to one Store.
        request.call_feedback.insert(1, vec![site(4, crate::call_feedback::WASM_SOURCE_MIN)]);
        assert!(Profile::new(&request, &Default::default()).is_none());
    }

    #[test]
    fn records_and_index_round_trip_and_reject_corruption() {
        let record = encode_record(&[7; 32], 443, &[3, 5, 9], b"meta", b"\0asm", b"seen");
        let (native, (ids, metadata, wasm, profile)) = decode_record(&record, 443).unwrap();
        assert!(decode_record(&record, 444).is_none());
        assert_eq!((native, ids, metadata, wasm, profile), ([7; 32], vec![3, 5, 9], &b"meta"[..], &b"\0asm"[..], &b"seen"[..]));
        for at in [0, 9, record.len() / 2, record.len() - 1] {
            let mut corrupt = record.clone();
            corrupt[at] ^= 1;
            assert!(decode_record(&corrupt, 443).is_none(), "corruption at {at}");
        }
        assert!(decode_record(&record[..record.len() - 1], 443).is_none());
        let entries = vec![Entry { param_tags: Box::default(), heat: 1, ids: vec![1, 2], batches: vec![1, 2], param_digest: [0; 32] }, Entry { param_tags: Box::default(), heat: 1, ids: vec![4], batches: vec![4], param_digest: [2; 32] }];
        assert_eq!(decode_index(&encode_index(&entries)).unwrap(), entries);
        // A previous writer produced a valid checksum for its own version.
        // Even placed under today's filename, neither old record can be used.
        let legacy = |encoded: &[u8], tag: &[u8; 8]| {
            let mut payload = verified(encoded).unwrap().to_vec();
            payload[..8].copy_from_slice(tag);
            checked(payload)
        };
        for (unit, index) in [(b"fstierU1", b"fstierI1"), (b"fstierU3", b"fstierI3"), (b"fstierU3", b"fstierI4"), (b"fstierU4", b"fstierI4")] {
            assert!(decode_record(&legacy(&record, unit), 443).is_none());
            assert!(decode_index(&legacy(&encode_index(&entries), index)).is_none());
        }
        assert!(decode_record(&legacy(&record, b"fstierU5"), 443).is_none());
        assert!(decode_index(&legacy(&encode_index(&entries), b"fstierI5")).is_none());
        let unsorted = vec![Entry { param_tags: Box::default(), heat: 1, ids: vec![2, 1], batches: vec![2, 1], param_digest: [0; 32] }];
        assert!(decode_index(&encode_index(&unsorted)).is_none());
    }

    #[test]
    fn shared_tier_modules_dedup_bounds_and_evicts_old_engines() {
        let engine_a = wasmtime::Engine::default();
        let engine_b = wasmtime::Engine::default();
        let weak_a = engine_a.weak();
        let make = |engine: &wasmtime::Engine, n: u32| {
            let wasm = wat::parse_str(format!("(module (func (export \"f\") (result i32) i32.const {n}))")).unwrap();
            wasmtime::Module::new(engine, &wasm).unwrap()
        };
        let hash = |n: u8| [n; 32];
        #[cfg(unix)]
        let fid = |ino: u64| Some(FileIdentity { dev: 1, ino });
        #[cfg(not(unix))]
        let fid = |_: u64| None;

        // Entry cap + LRU recency refresh + engine cap reclamation.
        let cache = SharedTierModules::new(2, 64 << 20, 1);
        let m1 = make(&engine_a, 1);
        let m2 = make(&engine_a, 2);
        let m3 = make(&engine_a, 3);
        cache.insert(fid(1), hash(1), 64, true, m1.clone());
        cache.insert(fid(2), hash(2), 64, true, m2.clone());
        assert_eq!(cache.usage().1, 2);
        // Refresh m1 via lookup so m2 becomes the LRU victim.
        let hit = cache.lookup_by_hash(&engine_a, hash(1), 64, true).unwrap();
        assert!(wasmtime::Module::same(&hit, &m1));
        assert!(cache.lookup_by_hash(&engine_b, hash(1), 64, true).is_none(), "distinct Engine must miss");
        cache.insert(fid(3), hash(3), 64, true, m3.clone());
        assert_eq!(cache.usage().1, 2);
        assert!(cache.lookup_by_hash(&engine_a, hash(1), 64, true).is_some(), "refreshed entry survived");
        assert!(cache.lookup_by_hash(&engine_a, hash(2), 64, true).is_none(), "LRU victim evicted");
        assert!(cache.lookup_by_hash(&engine_a, hash(3), 64, true).is_some());

        // Byte cap strictly enforced (also rejects single entry exceeding max_bytes).
        let tiny_cap = module_image_bytes(&m1).max(64);
        let byte_cache = SharedTierModules::new(16, tiny_cap, 2);
        byte_cache.insert(fid(10), hash(10), tiny_cap + 1, true, m1.clone());
        assert_eq!(byte_cache.usage().1, 0, "oversized entry rejected");
        byte_cache.insert(fid(11), hash(11), 64, true, m1.clone());
        assert_eq!(byte_cache.usage().1, 1);
        byte_cache.insert(fid(12), hash(12), 64, true, m2.clone());
        assert_eq!(byte_cache.usage().1, 1, "byte cap evicted oldest entry");
        assert!(byte_cache.lookup_by_hash(&engine_a, hash(11), 64, true).is_none());
        assert!(byte_cache.lookup_by_hash(&engine_a, hash(12), 64, true).is_some());
        drop(byte_cache);

        // Dropping external refs to engine_a and inserting for engine_b (max_engines = 1)
        // must immediately evict engine_a's Modules and reclaim engine_a.
        drop((hit, m1, m2, m3, engine_a));
        assert!(weak_a.upgrade().is_some(), "cache still holds engine_a via its Modules");
        let mb = make(&engine_b, 9);
        cache.insert(fid(9), hash(9), 64, true, mb.clone());
        assert!(weak_a.upgrade().is_none(), "evicted old Engine must be reclaimed immediately");
        assert_eq!(cache.usage().1, 1);
        assert!(cache.lookup_by_hash(&engine_b, hash(9), 64, true).is_some());
        assert!(cache.trim(&engine_b) > 0);
        assert_eq!(cache.usage(), (0, 0));
    }

    #[cfg(unix)]
    #[test]
    fn shared_tier_modules_end_to_end_reuses_published_and_rejects_corruption() {
        let mut config = crate::runtime_config();
        config.offscript_accept_block_counters(true);
        let engine = wasmtime::Engine::new(&config).unwrap();
        let other_engine = wasmtime::Engine::new(&config).unwrap();
        let wasm = wat::parse_str(
            "(module (func (export \"run\") (param i32) (result i32) local.get 0 i32.const 7 i32.add))",
        )
        .unwrap();
        let module = wasmtime::Module::new(&engine, &wasm).unwrap();
        assert!(module.offscript_block_counters().is_none());
        let unit = Arc::new(crate::dynamic::ScriptUnit {
            cache_ownership: None,
            position_independent: true,
            wasm: wasm.clone(),
            data: vec![],
            names: vec![],
            data_start: 0,
            table_length: 0,
            names_digest: [0; 32],
            dependencies: vec![],
        });
        let options = Default::default();
        let snapshot = crate::dynamic::LazyScriptSnapshot::independent(
            Variant::Script,
            options,
            "function sharedTierEndToEnd() { return 7; }".to_owned(),
            0,
            crate::lazy::LazyOptions {
                tier_threshold: Some(u32::MAX),
                ..Default::default()
            },
        );
        let program = crate::dynamic::compile_lazy_script_snapshot(&snapshot).unwrap().program;
        let dir = std::env::temp_dir().join(format!("offscript-shared-tier-e2e-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let writer = Identity::with_files(
            FileStore::for_test(&dir).unwrap(),
            "-test",
            &engine,
            Variant::Script,
            options,
            &program,
            0,
            None,
        )
        .unwrap();
        let entry = Entry {
            param_tags: Box::default(),
            heat: 1,
            ids: vec![0],
            batches: vec![0],
            param_digest: [0; 32],
        };
        let hits_before = shared_tier_stats().hits;
        let mapped = writer
            .store(&entry, true, [0; 32], &unit, &module, false)
            .expect("published uncounted tier module");

        // Multiple sibling Stores/threads loading the same .tier record reuse
        // the exact same underlying wasmtime::Module without re-mapping.
        let handles: Vec<_> = (0..4)
            .map(|i| {
                let dir = dir.clone();
                let engine = engine.clone();
                let program = program.clone();
                let entry = entry.clone();
                let mapped = mapped.clone();
                std::thread::spawn(move || {
                    let reader = Identity::with_files(
                        FileStore::for_test(&dir).unwrap(),
                        "-test",
                        &engine,
                        Variant::Script,
                        options,
                        &program,
                        0,
                        None,
                    )
                    .unwrap();
                    let (_, loaded) = reader.load(&engine, &entry, true, [0; 32]).unwrap();
                    assert!(
                        wasmtime::Module::same(&loaded, &mapped),
                        "worker {i} must reuse the exact published Module"
                    );
                    let mut store = wasmtime::Store::new(&engine, ());
                    let inst = wasmtime::Instance::new(&mut store, &loaded, &[]).unwrap();
                    let run = inst.get_typed_func::<i32, i32>(&mut store, "run").unwrap();
                    assert_eq!(run.call(&mut store, i).unwrap(), i + 7);
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        assert!(shared_tier_stats().hits >= hits_before + 4);

        // CachedImage::uncounted also hits the shared module for learned-layout replacements.
        let files = writer.files.as_ref().unwrap();
        let name = writer.record_name(&entry.ids, true, [0; 32]);
        let (cached_img, _) = CachedImage::read(files, &name, &mut Vec::new()).unwrap();
        let uncounted = cached_img.uncounted(&engine, Some([0xff; 32]), None).unwrap();
        assert!(wasmtime::Module::same(&uncounted, &mapped));

        // A different Engine never hits the cached Module.
        let other_reader = Identity::with_files(
            FileStore::for_test(&dir).unwrap(),
            "-test",
            &other_engine,
            Variant::Script,
            options,
            &program,
            0,
            None,
        )
        .unwrap();
        let (_, other_loaded) = other_reader.load(&other_engine, &entry, true, [0; 32]).unwrap();
        assert!(!wasmtime::Module::same(&other_loaded, &mapped));

        // Corrupting the prefix while keeping the original trailer creates a new
        // inode, misses SharedTierModules, fails SHA-256 verification, and returns None.
        let original = files.read(&name, FILE_LIMIT).unwrap();
        let native_len = module.serialize().unwrap().len();
        let other_wasm = wat::parse_str(
            "(module (func (export \"run\") (param i32) (result i32) local.get 0 i32.const 9 i32.add))",
        )
        .unwrap();
        let mut wrong = wasmtime::Module::new(&engine, &other_wasm).unwrap().serialize().unwrap();
        assert_eq!(wrong.len(), native_len);
        wrong.extend_from_slice(&original[native_len..]);
        files.write(&name, &wrong).unwrap();
        assert!(
            writer.load(&engine, &entry, true, [0; 32]).is_none(),
            "tampered prefix with intact trailer must miss shared cache and fail verification"
        );

        let _ = trim(&engine);
        let _ = trim(&other_engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(all(target_arch = "x86_64", target_os = "linux"))]
    #[test]
    fn units_that_link_imports_have_their_own_records() {
        let options = Default::default();
        let snapshot = crate::dynamic::LazyScriptSnapshot::independent(Variant::Script, options,
            "function linkProbe() { return 1; }".to_owned(), 0, crate::lazy::LazyOptions {
                tier_threshold: Some(u32::MAX), ..Default::default()
            });
        let program = crate::dynamic::compile_lazy_script_snapshot(&snapshot).unwrap().program;
        let dir = std::env::temp_dir().join(format!("offscript-tier-cache-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let stem = |limit| {
            let mut config = crate::runtime_config();
            config.offscript_link_imports(crate::units::IMPORT_NAMESPACE, limit);
            let engine = wasmtime::Engine::new(&config).unwrap();
            Identity::with_files(FileStore::for_test(&dir).unwrap(), "-test", &engine,
                Variant::Script, options, &program, 0, None).unwrap().stem
        };
        assert_ne!(stem(0), stem(1 << 20));
        // The budget changes no code.
        assert_eq!(stem(1 << 20), stem(8 << 20));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(all(target_arch = "x86_64", target_os = "linux"))]
    #[test]
    fn workers_share_only_verified_code_linked_to_their_runtime() {
        use wasmtime::{Engine, Module};
        let mut config = crate::runtime_config();
        config.offscript_accept_block_counters(true);
        config.offscript_link_imports(crate::units::IMPORT_NAMESPACE, 1 << 20);
        let engine = Engine::new(&config).unwrap();
        let other_engine = Engine::new(&config).unwrap();
        unsafe { config.cranelift_flag_enable("enable_block_counters"); }
        let training = Engine::new(&config).unwrap();
        let empty = |engine: &Engine| Module::new(engine, b"\0asm\x01\0\0\0").unwrap();
        let (runtime, other_runtime, foreign) = (empty(&engine), empty(&engine), empty(&other_engine));

        let wasm = wat::parse_str("(module (func (export \"run\") (param i32) (result i32)
            local.get 0 if (result i32) i32.const 1 else i32.const 2 end))").unwrap();
        let learned = Module::new(&engine, &wasm).unwrap();
        // SAFETY: Wasmtime just produced these bytes.
        let counted = unsafe { Module::deserialize(&engine, training.precompile_module(&wasm).unwrap()) }.unwrap();
        let unit = Arc::new(crate::dynamic::ScriptUnit { cache_ownership: None, position_independent: true,
            wasm, data: vec![], names: vec![], data_start: 0, table_length: 0,
            names_digest: [0; 32], dependencies: vec![] });
        let options = Default::default();
        let snapshot = crate::dynamic::LazyScriptSnapshot::independent(Variant::Script, options,
            "function sharedProbe() { return 1; }".to_owned(), 0, crate::lazy::LazyOptions {
                tier_threshold: Some(u32::MAX), ..Default::default()
            });
        let program = crate::dynamic::compile_lazy_script_snapshot(&snapshot).unwrap().program;
        let dir = std::env::temp_dir().join(format!("offscript-tier-cache-shared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let worker = |engine: &Engine, runtime: Option<&Module>| {
            let mut identity = Identity::with_files(FileStore::for_test(&dir).unwrap(), "-test", engine,
                Variant::Script, options, &program, 0, None).unwrap();
            identity.link_runtime = runtime.cloned();
            identity
        };
        let entry = Entry { param_tags: Box::default(), heat: 1, ids: vec![0], batches: vec![0], param_digest: [0; 32] };
        let load = |engine: &Engine, runtime: Option<&Module>| {
            worker(engine, runtime).load(engine, &entry, true, [0; 32]).map(|(_, module)| module)
        };

        // The publisher, a later reader and a second publisher.
        let first = worker(&engine, Some(&runtime)).store(&entry, true, [0; 32], &unit, &learned, false).unwrap();
        assert!(Module::same(&first, &load(&engine, Some(&runtime)).unwrap()));
        let again = worker(&engine, Some(&runtime)).store(&entry, true, [0; 32], &unit, &learned, false).unwrap();
        assert!(Module::same(&first, &again));

        assert!(!Module::same(&first, &load(&engine, Some(&other_runtime)).unwrap()));
        assert!(!Module::same(&first, &load(&engine, None).unwrap()), "an ordinary load");
        // A runtime of another engine cannot be linked to, but the code loads.
        for target in [&foreign, &runtime] {
            let module = load(&other_engine, Some(target)).unwrap();
            assert!(!Module::same(&first, &module) && Engine::same(module.engine(), &other_engine));
        }

        // The file is still proven when the module could be shared.
        let identity = worker(&engine, Some(&runtime));
        let files = identity.files.as_ref().unwrap();
        let name = identity.record_name(&entry.ids, true, [0; 32]);
        let original = files.read(&name, FILE_LIMIT).unwrap();
        let mut damaged = original.clone();
        damaged[learned.serialize().unwrap().len() / 2] ^= 1;
        files.write(&name, &damaged).unwrap();
        assert!(load(&engine, Some(&runtime)).is_none());
        files.write(&name, &original).unwrap();

        // Nothing but the users keeps the module.
        let weak = first.offscript_weak();
        drop((first, again));
        assert!(weak.is_expired());
        assert!(load(&engine, Some(&runtime)).is_some(), "mapped again");

        // Counting code belongs to one worker.
        let counting = identity.store(&entry, true, [0; 32], &unit, &counted, false).unwrap();
        let reader = load(&engine, Some(&runtime)).unwrap();
        assert!(counting.offscript_block_counters().is_some() && reader.offscript_block_counters().is_some());
        assert!(!Module::same(&counting, &reader));
        let _ = trim(&engine);
        let _ = trim(&other_engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(all(target_arch = "x86_64", target_os = "linux"))]
    #[test]
    fn workers_share_only_verified_links_with_one_charge() {
        use wasmtime::{Engine, Instance, Module, OffscriptTrainer, Store};
        let mut config = crate::runtime_config();
        config.offscript_accept_block_counters(true);
        config.offscript_link_imports(crate::units::IMPORT_NAMESPACE, 1 << 20);
        let runtime_wasm = wat::parse_str("(module (func (export \"add\") (param i32) (result i32)
            local.get 0 i32.const 3 i32.add))").unwrap();
        let wasm = wat::parse_str(format!("(module
            (import \"{}test\" \"add\" (func $add (param i32) (result i32)))
            (func (export \"run\") (param i32) (result i32) local.get 0 call $add))",
            crate::units::IMPORT_NAMESPACE)).unwrap();
        // One worker's Store, which ends with the call.
        let run = |runtime: &Module, module: &Module| {
            let mut store = Store::new(module.engine(), ());
            let runtime = Instance::new(&mut store, runtime, &[]).unwrap();
            let add = runtime.get_func(&mut store, "add").unwrap();
            let unit = Instance::new(&mut store, module, &[add.into()]).unwrap();
            let run = unit.get_typed_func::<i32, i32>(&mut store, "run").unwrap();
            for _ in 0..100 { assert_eq!(run.call(&mut store, 4).unwrap(), 7); }
        };

        let engine = Engine::new(&config).unwrap();
        // Verify both learned and unprofiled (initial/warm) modules link calls.
        let (counted, _) = OffscriptTrainer::new(&engine).unwrap().precompile(&wasm, 0).unwrap();
        // SAFETY: the engine's trainer just produced these bytes.
        let counted = unsafe { Module::deserialize(&engine, counted) }.unwrap();
        run(&Module::new(&engine, &runtime_wasm).unwrap(), &counted);
        let learned = Module::new_with_block_layout(&engine, &wasm, &counted).unwrap();
        let initial = Module::new(&engine, &wasm).unwrap();
        let unit = Arc::new(crate::dynamic::ScriptUnit { cache_ownership: None, position_independent: true,
            wasm, data: vec![], names: vec![], data_start: 0, table_length: 0,
            names_digest: [0; 32], dependencies: vec![] });
        let options = Default::default();
        let snapshot = crate::dynamic::LazyScriptSnapshot::independent(Variant::Script, options,
            "function chargeProbe() { return 1; }".to_owned(), 0, crate::lazy::LazyOptions {
                tier_threshold: Some(u32::MAX), ..Default::default()
            });
        let program = crate::dynamic::compile_lazy_script_snapshot(&snapshot).unwrap().program;
        let dir = std::env::temp_dir().join(format!("offscript-tier-cache-charge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let worker = |engine: &Engine, runtime: Option<&Module>| {
            let mut identity = Identity::with_files(FileStore::for_test(&dir).unwrap(), "-test", engine,
                Variant::Script, options, &program, 0, None).unwrap();
            identity.link_runtime = runtime.cloned();
            identity
        };
        let entry = Entry { param_tags: Box::default(), heat: 1, ids: vec![0], batches: vec![0], param_digest: [0; 32] };

        for candidate in [&learned, &initial] {
            worker(&engine, None).store(&entry, true, [0; 32], &unit, candidate, false).unwrap();
            let _ = trim(&engine);

            // Another test can take the address space beside the runtime. Then the
            // call keeps its stub and nothing is charged, so try a new engine.
            let linked = (0..50).any(|_| {
                let engine = Engine::new(&config).unwrap();
                let runtime = Module::new(&engine, &runtime_wasm).unwrap();
                engine.offscript_reserve_near(&runtime);
                let load = |target: Option<&Module>| {
                    worker(&engine, target).load(&engine, &entry, true, [0; 32]).unwrap().1
                };
                let stats = || engine.offscript_import_link_stats();
                let single = load(Some(&runtime));
                if stats().far > 0 { return false; }
                let charge = stats().private_bytes;
                assert!(charge > 0 && stats().bound == 1, "{:?}", stats());
                run(&runtime, &single);
                // The ordinary load has no charge and accepts any runtime.
                let plain = load(None);
                run(&Module::new(&engine, &runtime_wasm).unwrap(), &plain);
                assert_eq!(stats().private_bytes, charge);
                drop(single);
                assert_eq!(stats().private_bytes, 0);

                // Two workers at once, whether or not both have to map the file.
                let start = std::sync::Barrier::new(2);
                let get = || { start.wait(); load(Some(&runtime)) };
                let (first, second) = std::thread::scope(|scope| {
                    let other = scope.spawn(get);
                    (get(), other.join().unwrap())
                });
                if stats().far > 0 { return false; }
                assert!(Module::same(&first, &second));
                assert_eq!(stats().private_bytes, charge, "one charge for both");
                run(&runtime, &first);
                drop(first);
                assert_eq!(stats().private_bytes, charge, "still in use");
                run(&runtime, &second);
                drop(second);
                assert_eq!(stats().private_bytes, 0);
                let _ = trim(&engine);
                true
            });
            assert!(linked, "the unit was never placed near its runtime");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
