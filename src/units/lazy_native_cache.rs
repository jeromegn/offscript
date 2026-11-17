//! Native lazy batches at exact data/table bases, guarded by their actual
//! canonical-name dependencies. This is not relocation. Hits need no
//! compiler runtime, AST or Wasm.
use super::{DynamicUnit, FileStore, NATIVE_LIMIT, Variant};
use sha2::{Digest, Sha256};

const RECORD_LIMIT: u64 = 64 << 20;
const MAGIC: &[u8; 8] = b"fslazyN3";

pub(crate) struct Cache {
    files: FileStore,
    stem: String,
    data_start: u32,
}

pub(crate) struct Cached {
    pub module: wasmtime::Module,
    pub record: Record,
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
        digest.update([u8::from(crate::call_feedback::enabled()), u8::from(crate::call_feedback::stats()), u8::from(crate::call_feedback::full_recording()), u8::from(crate::call_feedback::collecting()), u8::from(crate::call_feedback::constructs()), u8::from(crate::call_feedback::construct_outline())]);
        digest.update(batch.to_le_bytes());
        digest.update(data_start.to_le_bytes());
        digest.update((table_length as u64).to_le_bytes());
        let full_tier = program.batch_full_tier(batch);
        digest.update([u8::from(full_tier)]);
        digest.update(super::engine_hash(engine).to_le_bytes());
        // The engine's compatibility hash intentionally omits quick compiler
        // optimization/regalloc, since they do not affect module compatibility.
        // Bind actual settings, including custom hosts and the no-quick fallback.
        if !full_tier {
            digest.update(format!("{:?}", engine.ferroscript_quick_compiler_settings()));
        }
        let stem = format!("unit-v{}{current}-B{:x}", super::VERSION, digest.finalize());
        Some(Self { files, stem, data_start })
    }

    pub(crate) fn load(
        &self,
        engine: &wasmtime::Engine,
        available: usize,
        validate: impl FnOnce(&Record) -> bool,
    ) -> Option<Cached> {
        let record = crate::timings::time("lazy native record read", || self.files.read(&format!("{}.link", self.stem), RECORD_LIMIT))?;
        let record = crate::timings::time("lazy native record decode", || decode(record, self.data_start))?;
        // The estimate may have caused a miss/recompile on the first visit.
        // Never move the arena speculatively to fit a cached artifact: its
        // data addresses are absolute. An insufficient current region misses.
        if record.data().len() > available || !validate(&record) { return None; }
        let name = format!("{}-{}.cwasm", self.stem, hex(&record.native));
        let module = crate::timings::time("lazy native map", || super::map_native(engine, &self.files, &name))?;
        Some(Cached { module, record })
    }

    pub(crate) fn store(&self, module: &wasmtime::Module, unit: &DynamicUnit, dependencies: &[(u32, Vec<u8>)]) {
        let Ok(native) = crate::timings::time("lazy native serialize", || module.serialize()) else { return; };
        if native.len() as u64 > NATIVE_LIMIT { return; }
        let hash: [u8; 32] = Sha256::digest(&native).into();
        let offsets: Vec<u32> = unit.names.iter().map(|(offset, _)| *offset).collect();
        // A native hit links without the Wasm's key relocations, so it cannot
        // tag an encoded literal's key left map-local: such a name refuses.
        let values = if offsets.is_empty() { Vec::new() } else { super::value_names_without_keys(&unit.wasm, &offsets) };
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
    let caches=crate::dynamic::unit_gc_caches(&unit.wasm).ok()?;
    let code_count=crate::dynamic::code_count(&unit.wasm)?;
    let mut capacity = 104_usize.checked_add(caches.len().checked_mul(9)?)?.checked_add(unit.data.len())?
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
    out.extend(code_count.to_le_bytes());
    out.extend(u32::try_from(caches.len()).ok()?.to_le_bytes());
    for (index,reset) in caches {
        out.extend(index.to_le_bytes());out.push(u8::from(reset.is_some()));out.extend(reset.unwrap_or(0).to_le_bytes());
    }
    let check: [u8; 32] = Sha256::digest(&out).into();
    out.extend(check);
    Some(out)
}

/// The single bounded file buffer owns every payload byte until linking ends.
/// Ranges are checked once by decode; views never escape this owner. No names,
/// dependencies, data segments or value offsets are copied on a native hit.
pub(crate) struct Record {
    bytes: Vec<u8>,
    data_start: u32,
    ranges: std::ops::Range<usize>,
    values: std::ops::Range<usize>,
    data: std::ops::Range<usize>,
    dependencies: std::ops::Range<usize>,
    dependency_count: usize,
    native: [u8; 32],
    pub wasm_bytes: usize,
    pub code_count: u32,
    gc_caches: std::ops::Range<usize>,
    /// Computed from these validated bytes, never trusted from disk. Reused
    /// during validation/filtering/index insertion, then freed with this record.
    name_hashes: std::sync::OnceLock<Box<[u32]>>,
}

impl Record {
    pub(crate) fn gc_caches(&self)->impl ExactSizeIterator<Item=(u32,Option<i32>)>+'_ {
        self.bytes[self.gc_caches.clone()].chunks_exact(9).map(|entry| {
            let index=u32::from_le_bytes(entry[..4].try_into().unwrap());
            let reset=(entry[4]==1).then(||i32::from_le_bytes(entry[5..].try_into().unwrap()));
            (index,reset)
        })
    }
    pub(crate) fn data(&self) -> &[u8] { &self.bytes[self.data.clone()] }

    pub(crate) fn names(&self) -> impl ExactSizeIterator<Item = (u32, &[u8])> + Clone {
        let data = self.data();
        self.bytes[self.ranges.clone()].chunks_exact(8).map(move |pair| {
            let offset = u32::from_le_bytes(pair[..4].try_into().unwrap());
            let length = u32::from_le_bytes(pair[4..].try_into().unwrap()) as usize;
            let start = (offset - self.data_start) as usize;
            (offset, &data[start..start + length])
        })
    }

    pub(crate) fn hashed_names(&self) -> impl ExactSizeIterator<Item = (u32, &[u8], u32)> + Clone {
        let hashes = self.name_hashes.get_or_init(|| self.names()
            .map(|(_, text)| crate::dynamic::name_hash(text)).collect());
        self.names().zip(hashes.iter()).map(|((offset, text), &hash)| (offset, text, hash))
    }

    pub(crate) fn is_value(&self, offset: u32) -> bool {
        // Decode validated strictly increasing four-byte entries. Binary search
        // the original bytes only when the map-local-name filter needs them.
        let values = &self.bytes[self.values.clone()];
        let mut low = 0;
        let mut high = values.len() / 4;
        while low < high {
            let middle = low + (high - low) / 2;
            let value = u32::from_le_bytes(values[middle * 4..middle * 4 + 4].try_into().unwrap());
            match value.cmp(&offset) {
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Equal => return true,
                std::cmp::Ordering::Greater => high = middle,
            }
        }
        false
    }

    pub(crate) fn dependencies(&self) -> impl ExactSizeIterator<Item = (u32, &[u8])> + Clone {
        Dependencies { bytes: &self.bytes[self.dependencies.clone()], count: self.dependency_count }
    }
}

#[derive(Clone)]
struct Dependencies<'a> {
    bytes: &'a [u8],
    count: usize,
}

impl<'a> Iterator for Dependencies<'a> {
    type Item = (u32, &'a [u8]);
    fn next(&mut self) -> Option<Self::Item> {
        if self.count == 0 { return None; }
        let offset = u32::from_le_bytes(self.bytes[..4].try_into().unwrap());
        let length = u32::from_le_bytes(self.bytes[4..8].try_into().unwrap()) as usize;
        let text = &self.bytes[8..8 + length];
        self.bytes = &self.bytes[8 + length..];
        self.count -= 1;
        Some((offset, text))
    }
    fn size_hint(&self) -> (usize, Option<usize>) { (self.count, Some(self.count)) }
}
impl ExactSizeIterator for Dependencies<'_> {}

fn decode(bytes: Vec<u8>, expected_start: u32) -> Option<Record> {
    if bytes.len() as u64 > RECORD_LIMIT { return None; }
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
    let dependencies_start = payload.len() - remaining.len();
    // Each dependency owns a disjoint part of the serialized stream. Validate
    // even UTF-16 lengths, strict offset order and every bound before exposing
    // the infallible borrowed iterator; do not trust the stored checksum alone.
    if dependency_count > remaining.len() / 8 { return None; }
    let mut previous = None;
    for _ in 0..dependency_count {
        let offset = word(&mut remaining)?;
        let length = word(&mut remaining)? as usize;
        if length % 2 != 0 || offset >= data_start
            || previous.is_some_and(|previous| previous >= offset) { return None; }
        take(&mut remaining, length)?;
        previous = Some(offset);
    }
    let dependencies_end=payload.len()-remaining.len();
    let code_count=word(&mut remaining)?;
    let cache_count=word(&mut remaining)? as usize;
    let cache_start=payload.len()-remaining.len();
    let cache_bytes=take(&mut remaining,cache_count.checked_mul(9)?)?;
    for entry in cache_bytes.chunks_exact(9) { if entry[4]>1 || entry[4]==0 && entry[5..]!=[0;4] {return None;} }
    let gc_caches=cache_start..cache_start+cache_bytes.len();
    if !remaining.is_empty() { return None; }
    // Keep non-overlapping name ranges even though views cannot amplify copied
    // storage: these are the same emitted-segment invariants as owned units.
    // Zero-length segments may share the following segment's offset.
    let mut previous_end = 0;
    for pair in ranges.chunks_exact(8) {
        let offset = u32::from_le_bytes(pair[..4].try_into().ok()?);
        let length = u32::from_le_bytes(pair[4..].try_into().ok()?) as usize;
        let start = offset.checked_sub(data_start)? as usize;
        let end = start.checked_add(length)?;
        if length % 2 != 0 || start < previous_end || end > data.len() { return None; }
        previous_end = end;
    }
    // Merge the ordered value offsets with the already validated name ranges.
    // No temporary vector or per-value binary search is needed.
    let mut names = ranges.chunks_exact(8).map(|pair| u32::from_le_bytes(pair[..4].try_into().unwrap())).peekable();
    let mut previous = None;
    for value in values.chunks_exact(4).map(|word| u32::from_le_bytes(word.try_into().unwrap())) {
        if previous.is_some_and(|previous| previous >= value) { return None; }
        while names.peek().is_some_and(|offset| *offset < value) { names.next(); }
        if names.peek() != Some(&value) { return None; }
        previous = Some(value);
    }
    let ranges = 64..64 + ranges.len();
    let values = ranges.end..ranges.end + values.len();
    let data = values.end..values.end + data.len();
    let dependencies = dependencies_start..dependencies_end;
    Some(Record { bytes, data_start, ranges, values, data, dependencies, dependency_count, native, wasm_bytes, code_count,gc_caches,
        name_hashes: Default::default() })
}

#[cfg(test)]
mod tests {
    #[test]
    fn record_roundtrip_and_corruption_are_bounded() {
        let unit = super::DynamicUnit { sources: Vec::new(), wasm: b"\0asm\x01\0\0\0".to_vec(), data: vec![65, 0, 66, 0, 0, 0, 0, 0], names: vec![(100, vec![65, 0]), (102, vec![66, 0])] };
        let record = super::encode(&unit, &[102], 100, [17; 32], &[(4, vec![67, 0])]).unwrap();
        let restored = super::decode(record.clone(), 100).unwrap();
        assert_eq!(restored.data(), unit.data);
        assert_eq!(restored.names().collect::<Vec<_>>(), unit.names.iter().map(|(o, t)| (*o, t.as_slice())).collect::<Vec<_>>());
        assert!(restored.is_value(102));
        assert!(!restored.is_value(100));
        assert!(!restored.is_value(104));
        assert_eq!(restored.native, [17; 32]);
        assert_eq!(restored.wasm_bytes, 8);
        assert_eq!(restored.dependencies().collect::<Vec<_>>(), [(4, &[67, 0][..])]);
        assert!(super::decode(record.clone(), 104).is_none());
        for end in 0..record.len() { assert!(super::decode(record[..end].to_vec(), 100).is_none()); }
        for at in 0..record.len() {
            let mut corrupt = record.clone();
            corrupt[at] ^= 1;
            assert!(super::decode(corrupt, 100).is_none());
        }
        // These carry valid checksums, so range validation is exercised.
        let overlap = super::DynamicUnit { sources: Vec::new(), wasm: b"\0asm\x01\0\0\0".to_vec(), data: vec![0; 16], names: vec![(100, vec![0; 12]), (102, vec![0; 12])] };
        assert!(super::decode(super::encode(&overlap, &[], 100, [0; 32], &[]).unwrap(), 100).is_none());
        let empty = super::DynamicUnit { sources: Vec::new(), wasm: b"\0asm\x01\0\0\0".to_vec(), data: vec![65, 0], names: vec![(100, vec![]), (100, vec![65, 0])] };
        assert_eq!(super::decode(super::encode(&empty, &[], 100, [0; 32], &[]).unwrap(), 100).unwrap().names().collect::<Vec<_>>(), empty.names.iter().map(|(o, t)| (*o, t.as_slice())).collect::<Vec<_>>());
        for dependencies in [vec![(100, vec![65, 0])], vec![(4, vec![65])],
            vec![(4, vec![65, 0]), (4, vec![66, 0])], vec![(8, vec![65, 0]), (4, vec![66, 0])]] {
            let malformed = super::encode(&unit, &[], 100, [0; 32], &dependencies).unwrap();
            assert!(super::decode(malformed, 100).is_none());
        }
    }
    #[test]
    fn native_only_record_keeps_gc_cache_ownership_without_wasm() {
        use sha2::{Digest,Sha256};
        let wasm=wat::parse_str(r#"(module
          (global $fs_global_record_42 (mut anyref) (ref.null any))
          (global $fs_global_record_42_epoch (mut i32) (i32.const 0))
          (global $fs_global_record_42_hit (mut i32) (i32.const 0)))"#).unwrap();
        let unit=super::DynamicUnit{sources:Vec::new(),wasm,data:Vec::new(),names:Vec::new()};
        let record=super::decode(super::encode(&unit,&[],100,[0;32],&[]).unwrap(),100).unwrap();
        assert_eq!(record.gc_caches().collect::<Vec<_>>(),[(0,None),(1,Some(0)),(2,Some(0))]);
        assert_eq!(record.code_count,0);
        for (at,value) in [(record.gc_caches.start-4,u32::MAX),(record.gc_caches.start+4,2)] {
            let mut invalid=record.bytes.clone();
            invalid[at..at+4].copy_from_slice(&value.to_le_bytes());
            let end=invalid.len()-32;let hash=Sha256::digest(&invalid[..end]);invalid[end..].copy_from_slice(&hash);
            assert!(super::decode(invalid,100).is_none());
        }
    }

    #[test]
    fn record_views_share_the_buffer_and_reject_invalid_value_ranges() {
        use sha2::{Digest, Sha256};
        let unit = super::DynamicUnit { sources: Vec::new(), wasm: b"\0asm\x01\0\0\0".to_vec(), data: (65..71).flat_map(|x: u16| x.to_le_bytes()).collect(),
            names: (0..6).map(|i| (100 + 2 * i, (65 + i as u16).to_le_bytes().to_vec())).collect() };
        let bytes = super::encode(&unit, &[100, 104, 110], 100, [0; 32], &[(4, vec![0, 0]), (8, vec![])]).unwrap();
        let pointer = bytes.as_ptr();
        let capacity = bytes.capacity();
        let record = super::decode(bytes, 100).unwrap();
        assert_eq!(record.bytes.as_ptr(), pointer);
        assert_eq!(record.bytes.capacity(), capacity);
        assert!(record.name_hashes.get().is_none());
        let hashed = record.hashed_names().collect::<Vec<_>>();
        let hashes = record.name_hashes.get().unwrap().as_ptr();
        assert_eq!(hashed.iter().map(|(offset, _, _)| *offset).collect::<Vec<_>>(), [100, 102, 104, 106, 108, 110]);
        for ((offset, text, hash), (expected, bytes)) in hashed.iter().zip(&unit.names) {
            assert_eq!((*offset, *text, *hash), (*expected, bytes.as_slice(), crate::dynamic::name_hash(bytes)));
        }
        assert_eq!(record.hashed_names().collect::<Vec<_>>(), hashed);
        assert_eq!(record.name_hashes.get().unwrap().as_ptr(), hashes, "reuse only the compact hashes, not copied text");
        let owned = record.bytes.as_ptr_range();
        for (_, text) in record.names().chain(record.dependencies()) {
            assert!(text.as_ptr() >= owned.start && text.as_ptr_range().end <= owned.end);
        }
        for value in 99..112 { assert_eq!(record.is_value(value), [100, 104, 110].contains(&value)); }
        let mut deps = record.dependencies();
        assert_eq!(deps.len(), 2);
        assert_eq!(deps.next(), Some((4, &[0, 0][..])));
        assert_eq!(deps.clone().next(), Some((8, &[][..])));
        assert_eq!(deps.len(), 1);
        assert_eq!(deps.next(), Some((8, &[][..])));
        assert_eq!(deps.len(), 0);
        assert!(deps.next().is_none());
        for values in [vec![104, 104], vec![110, 100], vec![99], vec![101], vec![112]] {
            let bytes = super::encode(&unit, &values, 100, [0; 32], &[]).unwrap();
            assert!(super::decode(bytes, 100).is_none(), "values={values:?}");
        }
        // Checksum-valid extreme/truncated headers must reject without allocating
        // according to counts. All three stream count fields are independently
        // bounded against the actual byte buffer before any view is returned.
        for at in [44, 48, 52, 60] {
            let mut bad = record.bytes.clone();
            bad[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            let end = bad.len() - 32;
            let hash = Sha256::digest(&bad[..end]);
            bad[end..].copy_from_slice(&hash);
            assert!(super::decode(bad, 100).is_none());
        }
        let mut extra = record.bytes[..record.bytes.len() - 32].to_vec();
        extra.extend([0, 0]);
        extra.extend(Sha256::digest(&extra));
        assert!(super::decode(extra, 100).is_none());
    }

}
