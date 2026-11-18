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
use sha2::{Digest, Sha256};

const MAGIC: &[u8; 8] = b"fsmodU1\0";
const RECORD_LIMIT: u64 = 64 << 20;

/// `FERROSCRIPT_MODULE_CACHE=0` disables it (the in-process reuse too).
pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FERROSCRIPT_MODULE_CACHE").is_none_or(|value| value != "0"))
}

/// The content key of a module unit.
pub(crate) fn digest(engine: &wasmtime::Engine, variant: Variant, options: crate::JavascriptOptions, source: &str) -> Option<[u8; 32]> {
    let (_, build) = super::unit_tokens()?;
    let mut digest = Sha256::new();
    digest.update(b"ferroscript module unit v1\0");
    digest.update(build.as_bytes());
    digest.update(variant.name().as_bytes());
    digest.update(crate::browser::typed::cache_key(variant));
    digest.update(super::option_bits(options).to_le_bytes());
    digest.update(super::engine_hash(engine).to_le_bytes());
    digest.update((source.len() as u64).to_le_bytes());
    digest.update(source.as_bytes());
    Some(digest.finalize().into())
}

/// Units this process compiled or loaded, for other records and stores:
/// at most `REUSE_ENTRIES` units and `REUSE_BYTES` of their data and Wasm,
/// the oldest dropped first.
const REUSE_ENTRIES: usize = 256;
const REUSE_BYTES: usize = 64 << 20;
type Shared = std::sync::Arc<(crate::dynamic::ScriptUnit, wasmtime::Module)>;
static REUSE: std::sync::Mutex<Vec<([u8; 32], Shared)>> = std::sync::Mutex::new(Vec::new());

/// A unit this process holds for `digest`, compiled for `engine` (a module
/// belongs to its engine; another engine with the same configuration has
/// the same digest).
pub(crate) fn reused(engine: &wasmtime::Engine, digest: &[u8; 32]) -> Option<Shared> {
    REUSE.lock().unwrap_or_else(|e| e.into_inner()).iter()
        .find(|(key, unit)| key == digest && wasmtime::Engine::same(unit.1.engine(), engine)).map(|(_, unit)| unit.clone())
}

pub(crate) fn keep(digest: [u8; 32], unit: Shared) {
    let mut reuse = REUSE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(at) = reuse.iter().position(|(key, _)| *key == digest) { reuse.remove(at); }
    reuse.push((digest, unit));
    let size = |unit: &Shared| unit.0.data.len() + unit.0.wasm.len();
    while reuse.len() > REUSE_ENTRIES || reuse.iter().map(|(_, unit)| size(unit)).sum::<usize>() > REUSE_BYTES {
        reuse.remove(0);
    }
}

/// Evict this Engine's reuse references. Store-owned instances/modules stay alive.
pub(crate) fn trim(engine: &wasmtime::Engine) -> usize {
    let Ok(mut reuse) = REUSE.try_lock() else { return 0 };
    let mut bytes = 0;
    reuse.retain(|(_, unit)| {
        if wasmtime::Engine::same(unit.1.engine(), engine) {
            bytes += unit.0.data.len() + unit.0.wasm.len();
            false
        } else { true }
    });
    bytes
}

fn names(digest: &[u8; 32]) -> Option<(String, String)> {
    let (_, build) = super::unit_tokens()?;
    let hex: String = digest[..16].iter().map(|byte| format!("{byte:02x}")).collect();
    let stem = format!("unit-v{}{build}-M{hex}", super::VERSION);
    Some((format!("{stem}.module"), format!("{stem}.cwasm")))
}

/// The unit and native code stored for `digest`, if both load.
pub(crate) fn load(engine: &wasmtime::Engine, digest: &[u8; 32]) -> Option<(crate::dynamic::ScriptUnit, wasmtime::Module)> {
    let files = FileStore::open()?;
    let (record, native) = names(digest)?;
    let bytes = files.read(&record, RECORD_LIMIT)?;
    let (stored, metadata, wasm) = decode(&bytes)?;
    if &stored != digest { return None; }
    let unit = crate::dynamic::ScriptUnit::restore(wasm.to_vec(), metadata).ok()?;
    if !unit.position_independent { return None; }
    let module = super::map_native(engine, &files, &native)?;
    Some((unit, module))
}

/// Store a freshly compiled unit: its native code first, then the record
/// naming it (a reader that finds the record finds its code).
pub(crate) fn store(digest: &[u8; 32], unit: &crate::dynamic::ScriptUnit, module: &wasmtime::Module) {
    let (Some(files), Some((record, native))) = (FileStore::open(), names(digest)) else { return };
    let Ok(code) = module.serialize() else { return };
    if code.len() as u64 > super::NATIVE_LIMIT { return; }
    let Ok(metadata) = unit.link_metadata() else { return };
    let encoded = encode(digest, &metadata, &unit.wasm);
    if encoded.len() as u64 > RECORD_LIMIT { return; }
    if files.write(&native, &code).is_err() { return; }
    let _ = files.write(&record, &encoded);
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
