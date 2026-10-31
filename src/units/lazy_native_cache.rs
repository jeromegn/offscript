//! Native lazy batches at exact data/table bases, guarded by their actual
//! canonical-name dependencies. This is not relocation. Hits need no
//! compiler runtime, AST or Wasm.
use super::{DynamicUnit, FileStore, NATIVE_LIMIT, Variant};
use sha2::{Digest, Sha256};

const RECORD_LIMIT: u64 = 64 << 20;
const MAGIC: &[u8; 8] = b"fslazyN2";

pub(crate) struct Cache {
    files: FileStore,
    stem: String,
    data_start: u32,
}

pub(crate) struct Cached {
    pub module: wasmtime::Module,
    pub unit: DynamicUnit,
    pub values: Vec<u32>,
    pub wasm_bytes: usize,
}

pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var_os("FERROSCRIPT_LAZY_NATIVE_CACHE").is_none_or(|value| value != "0")
            // Probes alter batch code and must run the instrumenting pass.
            && std::env::var_os("FERROSCRIPT_BINDING_PROBE").is_none()
    })
}

impl Cache {
    pub(crate) fn state_key(&self) -> &str {
        self.stem.rsplit('-').next().unwrap()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        engine: &wasmtime::Engine,
        variant: Variant,
        options: crate::JavascriptOptions,
        program: &crate::lazy::Program,
        batch: u32,
        data_start: u32,
        table_length: usize,
    ) -> Option<Self> {
        if !enabled() { return None; }
        let files = FileStore::open()?;
        let (_, current) = super::unit_tokens()?;
        let mut digest = Sha256::new();
        digest.update(program.native_digest());
        digest.update(variant.name().as_bytes());
        digest.update(super::option_bits(options).to_le_bytes());
        digest.update([u8::from(std::env::var_os("FERROSCRIPT_ENVIRONMENTS").is_none_or(|value| value != "0"))]);
        digest.update(batch.to_le_bytes());
        digest.update(data_start.to_le_bytes());
        digest.update((table_length as u64).to_le_bytes());
        digest.update([u8::from(crate::lazy::full_tier())]);
        digest.update(super::engine_hash(engine).to_le_bytes());
        // The engine's compatibility hash intentionally omits quick compiler
        // optimization/regalloc, since they do not affect module compatibility.
        // Bind actual settings, including custom hosts and the no-quick fallback.
        if !crate::lazy::full_tier() {
            digest.update(format!("{:?}", engine.ferroscript_quick_compiler_settings()));
        }
        let stem = format!("unit-v{}{current}-B{:x}", super::VERSION, digest.finalize());
        Some(Self { files, stem, data_start })
    }

    pub(crate) fn load(
        &self,
        engine: &wasmtime::Engine,
        available: usize,
        validate: impl FnOnce(&DynamicUnit, &[(u32, Vec<u8>)]) -> bool,
    ) -> Option<Cached> {
        let record = crate::timings::time("lazy native record read", || self.files.read(&format!("{}.link", self.stem), RECORD_LIMIT))?;
        let (unit, values, native, wasm_bytes, dependencies) = crate::timings::time("lazy native record decode", || decode(&record, self.data_start))?;
        // The estimate may have caused a miss/recompile on the first visit.
        // Never move the arena speculatively to fit a cached artifact: its
        // data addresses are absolute. An insufficient current region misses.
        if unit.data.len() > available || !validate(&unit, &dependencies) { return None; }
        let name = format!("{}-{}.cwasm", self.stem, hex(&native));
        let module = crate::timings::time("lazy native map", || super::map_native(engine, &self.files, &name))?;
        Some(Cached { module, unit, values, wasm_bytes })
    }

    pub(crate) fn store(&self, module: &wasmtime::Module, unit: &DynamicUnit, dependencies: &[(u32, Vec<u8>)]) {
        let Ok(native) = crate::timings::time("lazy native serialize", || module.serialize()) else { return; };
        if native.len() as u64 > NATIVE_LIMIT { return; }
        let hash: [u8; 32] = Sha256::digest(&native).into();
        let offsets: Vec<u32> = unit.names.iter().map(|(offset, _)| *offset).collect();
        let values = if offsets.is_empty() { Vec::new() } else { super::value_names(&unit.wasm, &offsets) };
        let Some(record) = encode(unit, &values, self.data_start, hash, dependencies) else { return; };
        if record.len() as u64 > RECORD_LIMIT { return; }
        // The atomic link record names immutable content, so concurrent
        // compiles cannot combine one writer's code and another's metadata.
        let name = format!("{}-{}.cwasm", self.stem, hex(&hash));
        crate::timings::time("lazy native publish", || {
            if self.files.write(&name, &native).is_ok() {
                let _ = self.files.write(&format!("{}.link", self.stem), &record);
            }
        });
    }
}

fn hex(bytes: &[u8; 32]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(64);
    for byte in bytes { let _ = write!(text, "{byte:02x}"); }
    text
}

fn encode(unit: &DynamicUnit, values: &[u32], data_start: u32, native: [u8; 32], dependencies: &[(u32, Vec<u8>)]) -> Option<Vec<u8>> {
    let mut capacity = 96_usize.checked_add(unit.data.len())?
        .checked_add(unit.names.len().checked_mul(8)?)?.checked_add(values.len().checked_mul(4)?)?;
    for (_, text) in dependencies { capacity = capacity.checked_add(8)?.checked_add(text.len())?; }
    if capacity as u64 > RECORD_LIMIT { return None; }
    let mut out = Vec::with_capacity(capacity);
    out.extend(MAGIC);
    out.extend(native);
    for value in [data_start, u32::try_from(unit.data.len()).ok()?, u32::try_from(unit.names.len()).ok()?,
        u32::try_from(values.len()).ok()?, u32::try_from(unit.wasm.len()).ok()?, u32::try_from(dependencies.len()).ok()?] {
        out.extend(value.to_le_bytes());
    }
    // Names are slices of data; do not persist a second copy of their text.
    for (offset, text) in &unit.names {
        out.extend(offset.to_le_bytes());
        out.extend(u32::try_from(text.len()).ok()?.to_le_bytes());
    }
    for value in values { out.extend(value.to_le_bytes()); }
    out.extend(&unit.data);
    for (offset, text) in dependencies {
        out.extend(offset.to_le_bytes());
        out.extend(u32::try_from(text.len()).ok()?.to_le_bytes());
        out.extend(text);
    }
    let check: [u8; 32] = Sha256::digest(&out).into();
    out.extend(check);
    Some(out)
}

fn decode(bytes: &[u8], expected_start: u32) -> Option<(DynamicUnit, Vec<u32>, [u8; 32], usize, Vec<(u32, Vec<u8>)>)> {
    let (payload, checksum) = bytes.split_at_checked(bytes.len().checked_sub(32)?)?;
    if Sha256::digest(payload).as_slice() != checksum { return None; }
    let mut remaining = payload;
    fn take<'a>(remaining: &mut &'a [u8], count: usize) -> Option<&'a [u8]> {
        let (head, tail) = remaining.split_at_checked(count)?;
        *remaining = tail;
        Some(head)
    }
    fn word(remaining: &mut &[u8]) -> Option<u32> {
        Some(u32::from_le_bytes(take(remaining, 4)?.try_into().ok()?))
    }
    if take(&mut remaining, 8)? != MAGIC { return None; }
    let native = take(&mut remaining, 32)?.try_into().ok()?;
    let data_start = word(&mut remaining)?;
    if data_start != expected_start { return None; }
    let length = word(&mut remaining)? as usize;
    let count = word(&mut remaining)? as usize;
    let value_count = word(&mut remaining)? as usize;
    let wasm_bytes = word(&mut remaining)? as usize;
    let dependency_count = word(&mut remaining)? as usize;
    let ranges = take(&mut remaining, count.checked_mul(8)?)?;
    let values = take(&mut remaining, value_count.checked_mul(4)?)?;
    let data = take(&mut remaining, length)?;
    // Each dependency owns a disjoint part of this serialized stream: no
    // overlapping ranges or attacker-controlled capacity amplification.
    if dependency_count > remaining.len() / 8 { return None; }
    let mut dependencies = Vec::with_capacity(dependency_count);
    for _ in 0..dependency_count {
        let offset = word(&mut remaining)?;
        let length = word(&mut remaining)? as usize;
        if length % 2 != 0 || offset >= data_start
            || dependencies.last().is_some_and(|(previous, _)| *previous >= offset) { return None; }
        dependencies.push((offset, take(&mut remaining, length)?.to_vec()));
    }
    if !remaining.is_empty() { return None; }
    // Validate all ranges before allocating/copying any names. Otherwise
    // overlapping ranges in a checksum-valid damaged record could amplify
    // one bounded payload into unbounded decoded string storage. Zero-length
    // segments may share the following segment's offset, as in emitted data.
    let mut previous_end = 0;
    for pair in ranges.chunks_exact(8) {
        let offset = u32::from_le_bytes(pair[..4].try_into().ok()?);
        let length = u32::from_le_bytes(pair[4..].try_into().ok()?) as usize;
        let start = offset.checked_sub(data_start)? as usize;
        let end = start.checked_add(length)?;
        if length % 2 != 0 || start < previous_end || end > data.len() { return None; }
        previous_end = end;
    }
    let mut names = Vec::with_capacity(count);
    for pair in ranges.chunks_exact(8) {
        let offset = u32::from_le_bytes(pair[..4].try_into().ok()?);
        let length = u32::from_le_bytes(pair[4..].try_into().ok()?) as usize;
        let start = offset.checked_sub(data_start)? as usize;
        names.push((offset, data.get(start..start.checked_add(length)?)?.to_vec()));
    }
    let values: Vec<u32> = values.chunks_exact(4).map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap())).collect();
    if !values.windows(2).all(|pair| pair[0] < pair[1])
        || values.iter().any(|value| names.binary_search_by_key(value, |(offset, _)| *offset).is_err()) {
        return None;
    }
    Some((DynamicUnit { wasm: Vec::new(), data: data.to_vec(), names }, values, native, wasm_bytes, dependencies))
}

#[cfg(test)]
mod tests {
    #[test]
    fn record_roundtrip_and_corruption_are_bounded() {
        let unit = super::DynamicUnit { wasm: vec![0; 29], data: vec![65, 0, 66, 0, 0, 0, 0, 0], names: vec![(100, vec![65, 0]), (102, vec![66, 0])] };
        let record = super::encode(&unit, &[102], 100, [17; 32], &[(4, vec![67, 0])]).unwrap();
        let (restored, values, native, size, dependencies) = super::decode(&record, 100).unwrap();
        assert_eq!(restored.data, unit.data);
        assert_eq!(restored.names, unit.names);
        assert_eq!(values, [102]);
        assert_eq!(native, [17; 32]);
        assert_eq!(size, 29);
        assert_eq!(dependencies, [(4, vec![67, 0])]);
        assert!(restored.wasm.is_empty());
        assert!(super::decode(&record, 104).is_none());
        for end in 0..record.len() { assert!(super::decode(&record[..end], 100).is_none()); }
        for at in 0..record.len() {
            let mut corrupt = record.clone();
            corrupt[at] ^= 1;
            assert!(super::decode(&corrupt, 100).is_none());
        }
        // These carry valid checksums, so range validation is exercised.
        let overlap = super::DynamicUnit { wasm: vec![], data: vec![0; 16], names: vec![(100, vec![0; 12]), (102, vec![0; 12])] };
        assert!(super::decode(&super::encode(&overlap, &[], 100, [0; 32], &[]).unwrap(), 100).is_none());
        let empty = super::DynamicUnit { wasm: vec![], data: vec![65, 0], names: vec![(100, vec![]), (100, vec![65, 0])] };
        assert_eq!(super::decode(&super::encode(&empty, &[], 100, [0; 32], &[]).unwrap(), 100).unwrap().0.names, empty.names);
        for dependencies in [vec![(100, vec![65, 0])], vec![(4, vec![65])],
            vec![(4, vec![65, 0]), (4, vec![66, 0])], vec![(8, vec![65, 0]), (4, vec![66, 0])]] {
            let malformed = super::encode(&unit, &[], 100, [0; 32], &dependencies).unwrap();
            assert!(super::decode(&malformed, 100).is_none());
        }
    }
}
