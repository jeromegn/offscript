//! Lazy classic scripts with host-owned worker snapshots and link records.
use super::*;
use std::sync::Arc;

fn metadata_size(value: &impl serde::Serialize) -> Result<usize> {
    Ok(postcard::serialize_with_flavor(value, postcard::ser_flavors::Size::default())?)
}

struct MetadataBuffer<'a, W>(&'a mut W);
impl<W: std::io::Write> postcard::ser_flavors::Flavor for MetadataBuffer<'_, W> {
    type Output = ();
    fn try_push(&mut self, byte: u8) -> postcard::Result<()> {
        self.try_extend(&[byte])
    }
    fn try_extend(&mut self, bytes: &[u8]) -> postcard::Result<()> {
        self.0.write_all(bytes).map_err(|_| postcard::Error::SerializeBufferFull)
    }
    fn finalize(self) -> postcard::Result<()> { Ok(()) }
}
fn append_metadata(out: &mut impl std::io::Write, value: &impl serde::Serialize) -> Result<()> {
    Ok(postcard::serialize_with_flavor(value, MetadataBuffer(out))?)
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct LazyScriptSnapshot {
    snapshot: ScriptSnapshot,
    lazy: crate::lazy::LazyOptions,
    pub(super) script_index: usize,
}

/// Retain until linking, or persist `link_metadata` with the native module.
/// Descriptors contain no source; restore requires the exact source text.
pub struct LazyScriptUnit {
    pub unit: ScriptUnit,
    pub program: Arc<crate::lazy::Program>,
    sites: Vec<u32>,
    pub(super) tier0: Option<crate::tier0::linked::Data>,
    pub(super) script_index: usize,
    runtime_id: String,
    variant: Variant,
    options: crate::JavascriptOptions,
}

pub(crate) struct Linked {
    pub base: u32,
    pub program: Arc<crate::lazy::Program>,
    pub script_index: usize,
    pub promotion: Option<Vec<u64>>,
    pub dynamic_key: Option<[u8; 32]>,
}

impl LazyScriptSnapshot {
    pub fn independent(variant: Variant, options: crate::JavascriptOptions, source: String,
        script_index: usize, lazy: crate::lazy::LazyOptions) -> Self {
        Self { snapshot: ScriptSnapshot::independent(variant, options, source), lazy, script_index }
    }
    pub(crate) fn source(&self) -> &str { &self.snapshot.request.body }
    pub(crate) fn with_source<R>(&self, f: impl FnOnce() -> R) -> R {
        crate::script_sources::with_snapshot_source(&self.snapshot.request, f)
    }
    pub fn encode(&self) -> Result<Vec<u8>> { Ok(postcard::to_allocvec(self)?) }
    pub fn decode(bytes: &[u8]) -> Result<Self> { Ok(postcard::from_bytes(bytes)?) }
    /// All executable inputs, without process-local memoization IDs. The host
    /// adds compiler/runtime build, native engine identity, and origin.
    pub fn cache_key_material(&self) -> Result<Vec<u8>> {
        let snapshot = &self.snapshot;
        let identity = crate::units::lazy_identity(snapshot.variant, &[&snapshot.request.body], snapshot.options, &self.lazy);
        let version = if self.lazy.tier_threshold.is_some_and(|n| n != 0) { b"tier0-script-v5".as_slice() } else { b"lazy-script-v1".as_slice() };
        Ok(postcard::to_allocvec(&(version, identity.bytes(), self.script_index,
            snapshot.position_independent, if snapshot.position_independent { [0;32] } else { snapshot.names_digest },
            if snapshot.position_independent { None } else { Some((snapshot.request.data_start, snapshot.request.table_length)) }))?)
    }
}

pub fn snapshot_lazy_script_unit<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data=T>, source: &str,
    script_index: usize, lazy: &crate::lazy::LazyOptions,
) -> Result<LazyScriptSnapshot> {
    Ok(LazyScriptSnapshot { snapshot: snapshot_script_unit(store, source)?, lazy: lazy.clone(), script_index })
}

pub fn snapshot_independent_lazy_script_unit<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data=T>, source: &str,
    script_index: usize, lazy: &crate::lazy::LazyOptions,
) -> Result<LazyScriptSnapshot> {
    Ok(LazyScriptSnapshot { snapshot: snapshot_independent_script_unit(store, source)?, lazy: lazy.clone(), script_index })
}

pub fn compile_lazy_script_unit<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data=T>, source: &str,
    script_index: usize, lazy: &crate::lazy::LazyOptions,
) -> Result<LazyScriptUnit> {
    compile_lazy_script_snapshot(&snapshot_lazy_script_unit(store, source, script_index, lazy)?)
}

pub fn compile_lazy_script_snapshot(snapshot: &LazyScriptSnapshot) -> Result<LazyScriptUnit> {
    // This entry point owns no thread-local capture/layout session. A host
    // already on a compiler stack can reuse its warmed runtime view. Other
    // entry points keep their worker isolation for those sessions.
    // Keep allocator pages warm between scripts. The preparation idle reaper
    // and explicit memory-pressure boundary reclaim unused system pages.
    if crate::target::is_compiler_thread() && !crate::layout::active() {
        compile(snapshot)
    } else {
        crate::units::on_compiler_thread(|| compile(snapshot))
    }
}

/// Record/follow stable virtual placements. A record steers new compilation;
/// it never supplies executable code or a previous realm's physical addresses.
pub fn compile_lazy_script_snapshot_layout(snapshot: &LazyScriptSnapshot, previous: Option<crate::layout::LayoutRecord>)
    -> Result<(LazyScriptUnit, crate::layout::LayoutRecord)> {
    crate::units::on_compiler_thread(|| crate::layout::session(previous, || compile(snapshot)))
}

fn compile(snapshot: &LazyScriptSnapshot) -> Result<LazyScriptUnit> {
    let runtime = crate::units::runtime_metadata(snapshot.snapshot.variant, snapshot.snapshot.options)?;
    let request = &snapshot.snapshot.request;
    let (data_start, table_length) = if snapshot.snapshot.position_independent {
        runtime.independent_layout()
    } else { (request.data_start, request.table_length) };
    let mut options = snapshot.lazy.clone();
    let index = snapshot.script_index;
    options.eager_prefix = usize::from(index < options.eager_prefix
        || options.eager_scripts.as_ref().is_some_and(|scripts| scripts.contains(&index)));
    options.eager_scripts = None;
    options.eager_profile = options.eager_profile.as_ref().map(|profile| Arc::new(profile.at_script(index, 0)));
    options.batch_profile = options.batch_profile.as_ref().map(|profile| Arc::new(profile.at_script(index, 0)));
    let compiled = crate::script_sources::with_snapshot_source(request, ||
        runtime.compile_lazy_script(request, snapshot.snapshot.position_independent, &options))
        .map_err(|error| match error {
            DynamicError::Syntax(message) => anyhow::anyhow!("SyntaxError: {message}"),
            DynamicError::Unsupported(message) => anyhow::anyhow!("unsupported: {message}"),
        })?;
    let mut unit = compiled.unit;
    let sources = crate::script_sources::ProgramSources(std::mem::take(&mut unit.sources));
    let mut program = compiled.lazy_program.context("lazy script descriptors missing")?;
    // compile_lazy_script returns a fresh, unregistered program. Bound views
    // and Store/background owners subsequently share this same source lifetime.
    Arc::get_mut(&mut program).context("shared lazy script preparation")?.source_lifetime = sources;
    let tier0 = crate::tier0::linked::Data::read(&unit.wasm)?;
    Ok(LazyScriptUnit {
        unit: ScriptUnit { position_independent: snapshot.snapshot.position_independent,
            wasm: unit.wasm, data: unit.data, names: unit.names, data_start,
            table_length: table_length as u32, names_digest: snapshot.snapshot.names_digest,
            dependencies: compiled.dependencies },
        program,
        sites: compiled.lazy_sites, tier0,
        script_index: index,
        runtime_id: runtime.manifest.id.clone(), variant: snapshot.snapshot.variant, options: snapshot.snapshot.options,
    })
}

impl LazyScriptUnit {
    /// Whether this unit executes through fixed shared entry code; its source
    /// preparation/link data remains in this record, outside the native key.
    pub fn uses_shared_entry(&self) -> Result<bool> {
        Ok(crate::units::script_record::read(&self.unit.wasm)?.is_some())
    }

    pub fn link_metadata(&self) -> Result<Vec<u8>> {
        self.encode_link_metadata(|len| Ok(Vec::with_capacity(len)))
    }

    /// Stream the unchanged link record without a second bulk data buffer.
    /// Count before writing so oversized records never reach the cache file.
    pub(crate) fn write_link_metadata(&self, writer: &mut std::fs::File, limit: u64) -> Result<()> {
        use std::io::Write;
        let mut out = self.encode_link_metadata(|len| {
            ensure!(len as u64 <= limit, "lazy script metadata too large");
            Ok(std::io::BufWriter::new(writer))
        })?;
        out.flush()?;
        Ok(())
    }

    fn encode_link_metadata<W: std::io::Write>(&self, output: impl FnOnce(usize) -> Result<W>) -> Result<W> {
        // The nested byte string is a length followed by the unit's postcard
        // fields. Count without touching the bulk data, then serialize those
        // fields directly into the destination. Keep the existing wire format
        // without another multi-megabyte unit buffer or output reallocations.
        let unit = self.unit.metadata_fields();
        let unit_len = metadata_size(&unit)?;
        let descriptors = crate::lazy::encode_pooled(&self.program);
        self.program.seed_native_digest(&descriptors);
        let head = (b"lazy-link-v1".as_slice(), unit_len);
        let tail = (MetadataBytes(&descriptors), self.program.native_digest(), &self.sites,
            self.script_index, &self.runtime_id, self.variant, self.options);
        let tail_len = metadata_size(&tail)?;
        let len = metadata_size(&head)?.checked_add(unit_len)
            .and_then(|len| len.checked_add(tail_len))
            .context("lazy script metadata too large")?;
        let mut out = output(len)?;
        append_metadata(&mut out, &head)?;
        append_metadata(&mut out, &unit)?;
        append_metadata(&mut out, &tail)?;
        ferroscript_preparation_buffer::recycle(descriptors);
        Ok(out)
    }
    pub fn restore(wasm: Vec<u8>, metadata: &[u8], source: &str) -> Result<Self> {
        let (magic, unit, descriptors, digest, sites, script_index, runtime_id, variant, options):
            (&[u8], &[u8], &[u8], [u8; 32], Vec<u32>, usize, String, Variant, crate::JavascriptOptions) = postcard::from_bytes(metadata)?;
        ensure!(magic == b"lazy-link-v1", "unsupported lazy script link record");
        let (program, sources) = crate::script_sources::transient(|| {
            crate::script_sources::register(source);
            crate::lazy::decode(descriptors)
        });
        let sources = crate::script_sources::ProgramSources(sources);
        let mut program = program.context("invalid lazy script descriptors")?;
        program.source_lifetime = sources;
        let _ = program.native_digest.set(digest);
        ensure!(program.matches_sources(&[source]), "lazy script source mismatch");
        let unit = ScriptUnit::restore(wasm, unit)?;
        validate_sites(&unit, &program, &sites)?;
        crate::units::script_record::validate(&unit.wasm, &unit.data, unit.data_start)?;
        let tier0 = crate::tier0::linked::Data::read(&unit.wasm)?;
        if let Some(data) = &tier0 { data.validate(&unit.wasm, &unit.data, program.functions())?; }
        ensure!(!program.tiered || program.functions() == 0 || tier0.is_some(), "tiered script cache lacks bytecode placement; recompile the source");
        Ok(Self { unit, program: Arc::new(program), sites, tier0, script_index, runtime_id, variant, options })
    }
}

fn validate_sites(unit: &ScriptUnit, program: &crate::lazy::Program, sites: &[u32]) -> Result<()> {
    for &at in sites {
        let word = unit.data.get(at as usize..at as usize + 4).context("lazy site outside unit data")?;
        ensure!((u32::from_le_bytes(word.try_into()?) as usize) < program.functions(), "lazy site ID outside descriptors");
    }
    Ok(())
}

pub fn link_lazy_script_unit<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data=T>, unit: &LazyScriptUnit, module: &wasmtime::Module,
) -> Result<wasmtime::Func> {
    validate_sites(&unit.unit, &unit.program, &unit.sites)?;
    crate::units::script_record::validate(&unit.unit.wasm, &unit.unit.data, unit.unit.data_start)?;
    if let Some(data) = &unit.tier0 { data.validate(&unit.unit.wasm, &unit.unit.data, unit.program.functions())?; }
    let state = store.as_context().data().ferroscript().dynamic.as_ref().context("dynamic state")?;
    ensure!(state.variant == unit.variant && crate::units::option_bits(state.options) == crate::units::option_bits(unit.options), "lazy script compiler configuration mismatch");
    ensure!(crate::units::runtime_id(module).as_deref() == Some(unit.runtime_id.as_str()), "lazy script runtime mismatch");
    let base = state.next_lazy_base();
    ensure!(u64::from(base) + unit.program.functions() as u64 <= i32::MAX as u64, "lazy namespace exhausted");
    link_script_unit_with_lazy(store, &unit.unit, module, Some((unit, base)))
}

pub(super) fn patch_sites<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data=T>, memory: wasmtime::Memory,
    data_start: u32, unit: &LazyScriptUnit, base: u32,
) -> Result<()> {
    let data = memory.data_mut(store);
    // Independent placement binds namespace operands in its relocation walk.
    // Do not scan its entire relocation table a second time here.
    if !unit.unit.position_independent && let Some(tier0) = &unit.tier0 {
        tier0.bind_namespace(&unit.unit.wasm, &mut data[data_start as usize..data_start as usize + unit.unit.data.len()], base)?;
    }
    for &at in &unit.sites {
        let original = u32::from_le_bytes(unit.unit.data[at as usize..at as usize + 4].try_into()?);
        let address = data_start as usize + at as usize;
        data[address..address + 4].copy_from_slice(&(original + base).to_le_bytes());
    }
    Ok(())
}

pub(super) fn pin<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data=T>, program: Arc<crate::lazy::Program>, base: u32, script_index: usize,
) {
    store.as_context_mut().data_mut().ferroscript_mut().dynamic.as_mut().unwrap().tiered |= program.tiered;
    if program.functions() == 0 { return; }
    let mut context = store.as_context_mut();
    let host = context.data_mut().ferroscript_mut();
    let promotion = host.lazy_promotion_enabled().then(Vec::new);
    let state = host.dynamic.as_mut().unwrap();
    state.lazy_next = base + program.functions() as u32;
    state.lazy_scripts.push(Linked { program, base, script_index, promotion, dynamic_key: None });
}

/// Grow geometrically, preserving initial and linked IDs. Old linear-memory
/// regions cannot be freed; their total is bounded by the current capacity.
pub(super) fn register_tier0<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data=T>, runtime: wasmtime::Instance,
    memory: wasmtime::Memory, data_start: u32, unit: &LazyScriptUnit, base: u32,
) -> Result<()> {
    let Some(tier0) = &unit.tier0 else { return Ok(()) };
    register_tier0_data(store, runtime, memory, data_start, tier0, base)
}

pub(super) fn register_tier0_data<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data=T>, runtime: wasmtime::Instance,
    memory: wasmtime::Memory, data_start: u32, tier0: &crate::tier0::linked::Data, base: u32,
) -> Result<()> {
    let count = base.checked_add(tier0.count).context("tier0 directory overflow")?;
    let old_count = global_i32(store, runtime, RuntimeGlobal::Tier0Count)? as u32;
    let mut directory = global_i32(store, runtime, RuntimeGlobal::Tier0Directory)? as u32;
    let capacity = store.as_context().data().ferroscript().dynamic.as_ref().unwrap().tier0_capacity;
    if count > capacity {
        let capacity = count.checked_next_power_of_two().context("tier0 directory capacity overflow")?.max(16384);
        let pages = (u64::from(capacity) * 4).div_ceil(65536);
        let start = u32::try_from(memory.data_size(&*store))?;
        let end = start.checked_add(u32::try_from(pages * 65536)?).context("tier0 directory memory overflow")?;
        memory.grow(&mut *store, pages).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        if old_count != 0 {
            memory.data_mut(&mut *store).copy_within(directory as usize..directory as usize + old_count as usize * 4, start as usize);
        }
        // The old arena's rest and a superseded host-grown directory can be
        // reused (`regions`); the initial unit's directory is part of its data.
        let (arena_start, arena_end) = super::arena_bounds(store, runtime)?;
        let old = store.as_context().data().ferroscript().dynamic.as_ref().unwrap().tier0_capacity;
        let superseded = (old != 0).then(|| (directory, directory + old * 4));
        super::arena_moved(store, memory, (arena_start, arena_end), superseded);
        directory = start;
        set_arena(store, runtime, start + capacity * 4, end)?;
        runtime.get_global(&mut *store, "global/fs_tier0_directory").context("tier0 directory")?
            .set(&mut *store, wasmtime::Val::I32(directory as i32)).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        store.as_context_mut().data_mut().ferroscript_mut().dynamic.as_mut().unwrap().tier0_capacity = capacity;
    }
    ensure!(base >= old_count, "overlapping tier0 namespace");
    let data = memory.data_mut(&mut *store);
    data[directory as usize + old_count as usize * 4..directory as usize + base as usize * 4].fill(0);
    let source = data_start as usize + tier0.directory as usize;
    let destination = directory as usize + base as usize * 4;
    data.copy_within(source..source + tier0.count as usize * 4, destination);
    runtime.get_global(&mut *store, "global/fs_tier0_count").context("tier0 count")?
        .set(&mut *store, wasmtime::Val::I32(count as i32)).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    Ok(())
}

#[cfg(test)]
mod source_ownership_tests {
    use super::*;

    #[test]
    fn discarded_classic_program_releases_reflected_source() {
        for (label, tier) in [("direct", Some(u32::MAX)), ("native", None)] {
            let source = format!("/*{}*/function ownedClassic_{label}() {{ return '💡'; }}", "x".repeat(70_000));
            let identity = jawsm::script_identity(&source);
            let snapshot = LazyScriptSnapshot::independent(Variant::Script, Default::default(), source.clone(), 0,
                crate::lazy::LazyOptions { tier_threshold: tier, ..Default::default() });
            let unit = compile_lazy_script_snapshot(&snapshot).unwrap();
            let second = compile_lazy_script_snapshot(&snapshot).unwrap();
            let metadata = unit.link_metadata().unwrap();
            let rejected = format!("{source} /* rejected restore */");
            let rejected_identity = jawsm::script_identity(&rejected);
            assert!(LazyScriptUnit::restore(unit.unit.wasm.clone(), &metadata, &rejected).is_err());
            assert!(crate::script_sources::retain(rejected_identity).is_none());
            let restored = LazyScriptUnit::restore(unit.unit.wasm.clone(), &metadata, &source).unwrap();
            let program = restored.program.clone();
            drop(snapshot);
            drop(restored);
            drop(unit);
            assert_eq!(&*crate::script_sources::retain(identity).unwrap(), source);
            drop(second);
            assert_eq!(&*crate::script_sources::retain(identity).unwrap(), source);
            drop(program);
            assert!(crate::script_sources::retain(identity).is_none(), "{label} source outlived its last program");
        }
    }

    #[test]
    fn lazy_link_metadata_matches_nested_wire_format() {
        let source = "function metadataWire() { return 'wire'; }";
        let snapshot = LazyScriptSnapshot::independent(Variant::Script, Default::default(),
            source.into(), 0, crate::lazy::LazyOptions {
                tier_threshold: Some(u32::MAX), ..Default::default()
            });
        let mut unit = compile_lazy_script_snapshot(&snapshot).unwrap();
        let metadata = unit.link_metadata().unwrap();
        let restored = LazyScriptUnit::restore(unit.unit.wasm.clone(), &metadata, source).unwrap();
        assert_eq!(restored.unit.data, unit.unit.data);
        assert_eq!(restored.link_metadata().unwrap(), metadata);
        // Cross both byte-string length varint boundaries, including a large
        // bulk data payload. Names, dependencies and policy remain nonempty.
        unit.unit.names.push((127, vec![0x80, 0xff, 0]));
        unit.unit.dependencies.push((128, vec![0, 0xff]));
        unit.script_index = 128;
        let root = std::env::current_dir().unwrap().join("target")
            .join(format!("stream-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let files = crate::runtime_cache::FileStore::for_test(&root).unwrap();
        let name = "unit-stream-link.lazy-link";
        for len in [0, 127, 128, 16_383, 16_384, 1 << 20] {
            unit.unit.data.resize(len, 0x83);
            let legacy_unit = postcard::to_allocvec(&(&unit.unit.data, &unit.unit.names,
                unit.unit.data_start, unit.unit.table_length, unit.unit.names_digest,
                &unit.unit.dependencies, unit.unit.position_independent)).unwrap();
            assert_eq!(unit.unit.link_metadata().unwrap(), legacy_unit);
            let descriptors = crate::lazy::encode(&unit.program);
            let legacy = postcard::to_allocvec(&(b"lazy-link-v1".as_slice(),
                MetadataBytes(&legacy_unit), MetadataBytes(&descriptors),
                unit.program.native_digest(), &unit.sites, unit.script_index,
                &unit.runtime_id, unit.variant, unit.options)).unwrap();
            let encoded = unit.link_metadata().unwrap();
            assert_eq!(encoded, legacy, "data length {len}");
            assert_eq!(encoded.capacity(), encoded.len());
            files.write_with(name, |file| unit.write_link_metadata(file, encoded.len() as u64)).unwrap();
            assert_eq!(files.read(name, u64::MAX).unwrap(), encoded);
            assert!(files.write_with(name, |file|
                unit.write_link_metadata(file, encoded.len() as u64 - 1)).is_err());
            assert_eq!(files.read(name, u64::MAX).unwrap(), encoded);
            // A failed producer must discard partial bytes and keep the old entry.
            assert!(files.write_with(name, |file| {
                use std::io::Write;
                file.write_all(b"partial")?;
                anyhow::bail!("injected producer failure")
            }).is_err());
            assert_eq!(files.read(name, u64::MAX).unwrap(), encoded);
            files.write_with(name, |file| unit.write_link_metadata(file, u64::MAX)).unwrap();
        }
        drop(files);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn large_snapshot_source_is_shared_through_program_lifetime() {
        let mut source = format!("/*{}*/function snapshotSourceOwner() {{ return '💡'; }}", "共享".repeat(12_000));
        source.shrink_to_fit();
        let mut snapshot = LazyScriptSnapshot::independent(Variant::Script, Default::default(), source,
            0, crate::lazy::LazyOptions { tier_threshold: Some(u32::MAX), ..Default::default() });
        let encoded = snapshot.encode().unwrap();
        assert_eq!(encoded, LazyScriptSnapshot::decode(&encoded).unwrap().encode().unwrap());
        let address = snapshot.snapshot.request.body.as_ptr();
        let unit = compile_lazy_script_snapshot(&snapshot).unwrap();
        assert_eq!(unit.program.scripts[0].text.as_ptr(), address);
        // Mutation of an internal snapshot must copy before changing text that
        // an already prepared unit still owns. Decoded worker snapshots keep
        // the same wire representation and remain independent as before.
        Arc::make_mut(&mut snapshot.snapshot.request).body.push(' ');
        assert_ne!(snapshot.snapshot.request.body.as_ptr(), address);
        drop(snapshot);
        assert_eq!(unit.program.scripts[0].text.as_ptr(), address);
        assert!(unit.program.scripts[0].text.ends_with("return '💡'; }"));
    }

    #[test]
    fn oversized_snapshot_capacity_is_not_retained_by_the_program() {
        let mut source = String::with_capacity(2 << 20);
        source.push_str(&format!("/*{}*/function snapshotCapacityFallback() {{ return 1; }}", "x".repeat(70_000)));
        let snapshot = LazyScriptSnapshot::independent(Variant::Script, Default::default(), source, 0,
            crate::lazy::LazyOptions { tier_threshold: Some(u32::MAX), ..Default::default() });
        let weak = Arc::downgrade(&snapshot.snapshot.request);
        let address = snapshot.snapshot.request.body.as_ptr();
        let unit = compile_lazy_script_snapshot(&snapshot).unwrap();
        assert_ne!(unit.program.scripts[0].text.as_ptr(), address);
        drop(snapshot);
        assert!(weak.upgrade().is_none());
        assert!(unit.program.scripts[0].text.ends_with("return 1; }"));
    }

    #[test]
    fn rejected_snapshot_releases_its_source_pin() {
        let mut source = format!("/*{}*/function broken( {{", "padding".repeat(10_000));
        source.shrink_to_fit();
        let snapshot = LazyScriptSnapshot::independent(Variant::Script, Default::default(), source, 0,
            crate::lazy::LazyOptions { tier_threshold: Some(u32::MAX), ..Default::default() });
        let weak = Arc::downgrade(&snapshot.snapshot.request);
        assert!(compile_lazy_script_snapshot(&snapshot).is_err());
        drop(snapshot);
        assert!(weak.upgrade().is_none());
    }
}
