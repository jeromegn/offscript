//! Module units across runs (docs/tiered-modules-sizing.md, stage 0): a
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

/// `FERROSCRIPT_MODULE_CACHE=0` disables it (the in-process reuse too).
pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FERROSCRIPT_MODULE_CACHE").is_none_or(|value| value != "0"))
}

pub(crate) fn trace() -> bool {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRACE.get_or_init(|| std::env::var_os("FERROSCRIPT_MODULE_CACHE_TRACE").is_some_and(|value| value == "1"))
}

/// The content key of a module unit.
#[cfg(test)]
pub(crate) fn digest(engine: &wasmtime::Engine, variant: Variant, options: crate::JavascriptOptions, source: &str, lazy: Option<&crate::lazy::LazyOptions>) -> Option<[u8; 32]> {
    digest_with_source_hash(engine, variant, options, source, crate::param_feedback::source_hash(source), lazy)
}

pub(crate) fn digest_with_source_hash(engine: &wasmtime::Engine, variant: Variant, options: crate::JavascriptOptions,
    source: &str, source_hash: [u8; 32], lazy: Option<&crate::lazy::LazyOptions>) -> Option<[u8; 32]> {
    let (_, build) = super::unit_tokens()?;
    let mut digest = Sha256::new();
    digest.update(b"ferroscript module unit v2\0");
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

/// Feedback-specialized units are siblings of the source-only entry. The
/// input tables have stable history order and contain only source positions.
pub(crate) fn specialized_digest(base: [u8; 32], calls: &crate::call_feedback::script::ScriptTable,
    params: &crate::param_feedback::ScriptTable) -> Option<[u8; 32]> {
    let params = crate::param_feedback::hint_digest_table(params);
    if calls.is_empty() && params == [0; 32] { return None; }
    let mut sites = Vec::new();
    crate::call_feedback::script::append_extension(&mut sites, calls).ok()?;
    let mut digest = Sha256::new();
    digest.update(b"ferroscript module feedback v1\0");
    digest.update(base);
    digest.update(params);
    digest.update(sites);
    Some(digest.finalize().into())
}

/// Units this process compiled or loaded, for other records and stores:
/// at most `REUSE_ENTRIES` units and `REUSE_BYTES` of their data and Wasm,
/// the oldest dropped first.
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
static REUSE: std::sync::Mutex<Vec<([u8; 32], Shared, usize)>> = std::sync::Mutex::new(Vec::new());

/// A unit this process holds for `digest`, compiled for `engine` (a module
/// belongs to its engine; another engine with the same configuration has
/// the same digest).
pub(crate) fn reused(engine: &wasmtime::Engine, digest: &[u8; 32]) -> Option<Shared> {
    REUSE.lock().unwrap_or_else(|e| e.into_inner()).iter()
        .find(|(key, unit, _)| key == digest && wasmtime::Engine::same(unit.1.engine(), engine)).map(|(_, unit, _)| unit.clone())
}

pub(crate) fn keep(digest: [u8; 32], unit: Shared) {
    let mut reuse = REUSE.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = unit.0.bytes();
    if let Some(at) = reuse.iter().position(|(key, _, _)| *key == digest) { reuse.remove(at); }
    reuse.push((digest, unit, bytes));
    while reuse.len() > REUSE_ENTRIES || reuse.iter().map(|(_, _, bytes)| bytes).sum::<usize>() > REUSE_BYTES {
        reuse.remove(0);
    }
}

/// Evict this Engine's reuse references. Store-owned instances/modules stay alive.
pub(crate) fn trim(engine: &wasmtime::Engine) -> usize {
    let Ok(mut reuse) = REUSE.try_lock() else { return 0 };
    let mut bytes = 0;
    reuse.retain(|(_, unit, size)| {
        if wasmtime::Engine::same(unit.1.engine(), engine) {
            bytes += size;
            false
        } else { true }
    });
    bytes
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
    let module = super::map_native(engine, &files, &native)?;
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
    let code = module.serialize().map_err(|error| anyhow::anyhow!("{error:#}"))?;
    ensure!(code.len() as u64 <= super::NATIVE_LIMIT, "module native cache entry exceeds limit");
    let metadata = match unit {
        Unit::Eager(unit) => unit.link_metadata(),
        Unit::Lazy(unit) => unit.link_metadata(),
    }?;
    let encoded = encode(digest, &metadata, &unit.script().wasm);
    ensure!(encoded.len() as u64 <= RECORD_LIMIT, "module link record exceeds cache limit");
    if fill {
        ensure!(code.len() as u64 + encoded.len() as u64 <= crate::runtime_cache::UNIT_BYTES,
            "module pair exceeds the unit cache budget");
    }
    files.write(&native, &code).map_err(ModuleCacheWriteError)?;
    Ok(files.write(&record, &encoded).map_err(ModuleCacheWriteError)?)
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

/// Probe the committed record and its code without decoding either.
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
        reuse.iter().position(|(key, _, _)| key == digest).map(|at| reuse.remove(at))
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
}
