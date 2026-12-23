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
    /// A unit restored from its cache file keeps its data there, and
    /// `unit.data` is empty: `link_independent_script` places it from the
    /// file (crate::placed_data).
    pub(crate) placed: Option<Placed>,
    mapped_names: Option<MappedNames>,
    runtime_id: String,
    variant: Variant,
    options: crate::JavascriptOptions,
}

// Only the private file restore path borrows names. Public ScriptUnit and
// in-memory restoration retain their owned, mutable names as before.
pub(crate) struct MappedNames {
    view: crate::cache_mapping::CacheView,
    entries: Vec<(u32, u32, u32)>,
}
#[derive(Clone)]
pub(crate) enum NameEntries<'a> {
    Owned(std::slice::Iter<'a, (u32, Vec<u8>)>),
    Mapped(&'a MappedNames, usize),
}
impl<'a> Iterator for NameEntries<'a> {
    type Item = (u32, &'a [u8]);
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Owned(entries) => entries.next().map(|(offset, bytes)| (*offset, bytes.as_slice())),
            Self::Mapped(names, next) => {
                let &(offset, start, len) = names.entries.get(*next)?;
                *next += 1;
                Some((offset, &names.view.bytes()[start as usize..start as usize + len as usize]))
            }
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = match self { Self::Owned(entries) => entries.len(), Self::Mapped(names, next) => names.entries.len() - *next };
        (len, Some(len))
    }
}
impl ExactSizeIterator for NameEntries<'_> {}
impl MappedNames {
    fn index(view: &crate::cache_mapping::CacheView, names: &[(u32, &[u8])], independent: bool)
        -> Option<(Vec<(u32, u32, u32)>, std::ops::Range<usize>)> {
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !independent || !view.is_mapped() || names.len() < 128
            || !*ENABLED.get_or_init(|| std::env::var("OFFSCRIPT_MAP_LINK_NAMES").as_deref() != Ok("0")) { return None; }
        let base = view.bytes().as_ptr().addr();
        let mut range = view.bytes().len()..0;
        let mut old = names.len().checked_mul(std::mem::size_of::<(u32, Vec<u8>)>())?;
        for (_, bytes) in names {
            let start = bytes.as_ptr().addr().checked_sub(base)?;
            let end = start.checked_add(bytes.len())?;
            if end > view.bytes().len() { return None; }
            range.start = range.start.min(start); range.end = range.end.max(end);
            old = old.checked_add(bytes.len())?;
        }
        #[cfg(unix)]
        let page = rustix::param::page_size();
        #[cfg(not(unix))]
        let page = 65536;
        let span = range.end.next_multiple_of(page) - range.start / page * page;
        // Bound the retained VMA and its index relative to the old owned cost.
        if span.checked_add(names.len().checked_mul(12)?)? > old
            || view.bytes().len() > old.saturating_mul(4).max(65536) { return None; }
        let mut entries = Vec::with_capacity(names.len());
        for (offset, bytes) in names {
            entries.push((*offset, u32::try_from(bytes.as_ptr().addr() - base).ok()?,
                u32::try_from(bytes.len()).ok()?));
        }
        Some((entries, range))
    }
}

/// The data of a unit restored from its stored record: its range there.
pub(crate) struct Placed {
    /// The record's name in the private cache, removed when the unit fails
    /// to link (`link_independent_script`).
    pub(crate) name: Option<String>,
    pub(crate) file: std::fs::File,
    pub(crate) data_at: u64,
    pub(crate) len: usize,
}

pub(crate) struct Linked {
    pub base: u32,
    pub program: Arc<crate::lazy::Program>,
    pub script_index: usize,
    pub promotion: Option<Vec<u64>>,
    pub dynamic_key: Option<[u8; 32]>,
    pub call_feedback_key: Option<[u8; 32]>,
    pub(super) module_bodies: Option<Box<crate::tier0::deferred::ModuleRecord>>,
    pub share_history: bool,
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
    pub fn encode(&self) -> Result<Vec<u8>> { Ok(self.snapshot.with_binding_key(postcard::to_allocvec(self)?)) }
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let (snapshot, key) = postcard::take_from_bytes::<Self>(bytes)?;
        snapshot.snapshot.verify_binding_key(key)?;
        Ok(snapshot)
    }
    /// All executable inputs, without process-local memoization IDs. The host
    /// adds compiler/runtime build, native engine identity, and origin.
    pub fn cache_key_material(&self) -> Result<Vec<u8>> { self.key_material(None) }

    /// An embedder's source-scoped SHA-256 may avoid repeated source hashing.
    /// A private mapped hint is fully byte-compared with this snapshot first;
    /// missing/invalid hints fall back to the original full SHA-256 calculation.
    /// The returned key binds the supplied algorithm/value AND the validated
    /// original executable identity. The ordinary API's key is unchanged.
    pub fn cache_key_material_with_source_identity(&self, identity: crate::SourceIdentity) -> Result<Vec<u8>> {
        self.key_material(Some(identity))
    }
    fn key_material(&self, supplied: Option<crate::SourceIdentity>) -> Result<Vec<u8>> {
        let snapshot = &self.snapshot;
        let identity = match supplied {
            Some(supplied) => {
                let files = crate::runtime_cache::FileStore::open();
                crate::units::lazy_identity_with_source_identity(snapshot.variant,
                    &snapshot.request.body, snapshot.options, &self.lazy, supplied, files.as_ref())
            },
            None => crate::units::lazy_identity(snapshot.variant, &[&snapshot.request.body], snapshot.options, &self.lazy),
        };
        let version = if self.lazy.tier_threshold.is_some_and(|n| n != 0) { b"tier0-script-v5".as_slice() } else { b"lazy-script-v1".as_slice() };
        let ordinary = postcard::to_allocvec(&(version, identity.bytes(), self.script_index,
            snapshot.position_independent, if snapshot.position_independent { [0;32] } else { snapshot.names_digest },
            if snapshot.position_independent { None } else { Some((snapshot.request.data_start, snapshot.request.table_length)) }))?;
        match supplied {
            None => Ok(ordinary),
            Some(supplied) => Ok(postcard::to_allocvec(&(b"source-id-key-v1", supplied.key_parts(), super::MetadataBytes(&ordinary)))?),
        }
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
    LazyScriptUnit::from_compiled(compiled, &runtime, data_start, table_length,
        snapshot.snapshot.position_independent, snapshot.snapshot.names_digest, index)
}

impl LazyScriptUnit {
    pub(super) fn from_compiled(
        compiled: crate::units::CompiledLazyUnit,
        runtime: &crate::units::Runtime,
        data_start: u32,
        table_length: usize,
        position_independent: bool,
        names_digest: [u8; 32],
        script_index: usize,
    ) -> Result<Self> {
        let mut unit = compiled.unit;
        let sources = crate::script_sources::ProgramSources(std::mem::take(&mut unit.sources));
        let mut program = compiled.lazy_program.context("lazy script descriptors missing")?;
        // Bound views and Store/background owners share the source lifetime.
        Arc::get_mut(&mut program).context("shared lazy script preparation")?.source_lifetime = sources;
        let tier0 = crate::tier0::linked::Data::read(&unit.wasm)?;
        Ok(Self {
            unit: ScriptUnit { cache_ownership:Some(super::script_unit_ownership(&unit.wasm)?), position_independent,
                wasm: unit.wasm, data: unit.data, names: unit.names, data_start,
                table_length: table_length as u32, names_digest,
                dependencies: compiled.dependencies },
            program,
            sites: compiled.lazy_sites, tier0,
            script_index, placed: None, mapped_names: None,
            runtime_id: runtime.manifest.id.clone(), variant: runtime.variant, options: runtime.options,
        })
    }

    pub(crate) fn name_entries(&self) -> NameEntries<'_> {
        match &self.mapped_names { Some(names) => NameEntries::Mapped(names, 0), None => NameEntries::Owned(self.unit.names.iter()) }
    }
    pub(crate) fn names_intact(&self) -> Result<()> {
        if let Some(names) = &self.mapped_names { names.view.intact()?; }
        Ok(())
    }

    /// The length of the unit's data, in `unit.data` or in its file.
    pub(crate) fn data_len(&self) -> usize {
        self.placed.as_ref().map_or(self.unit.data.len(), |placed| placed.len)
    }

    /// Whether this unit executes through fixed shared entry code; its source
    /// preparation/link data remains in this record, outside the native key.
    pub fn uses_shared_entry(&self) -> Result<bool> {
        Ok(crate::units::script_record::read(&self.unit.wasm)?.is_some())
    }

    pub fn link_metadata(&self) -> Result<Vec<u8>> {
        self.link_metadata_for([0; 32])
    }

    /// The record for a cache entry whose name binds the source by
    /// `source_key` (see `restore_file`).
    pub(crate) fn link_metadata_for(&self, source_key: [u8; 32]) -> Result<Vec<u8>> {
        self.encode_link_metadata(source_key, |len| Ok(Vec::with_capacity(len)))
    }

    /// Stream the unchanged link record without a second bulk data buffer.
    /// Count before writing so oversized records never reach the cache file.
    pub(crate) fn write_link_metadata(&self, writer: &mut std::fs::File, limit: u64, source_key: [u8; 32]) -> Result<()> {
        use std::io::Write;
        let mut out = self.encode_link_metadata(source_key, |len| {
            ensure!(len as u64 <= limit, "lazy script metadata too large");
            Ok(std::io::BufWriter::new(writer))
        })?;
        out.flush()?;
        Ok(())
    }

    /// The record: `LINK_MAGIC`, the header's length (u64), the header
    /// (postcard: the unit's fields but its data, the descriptors, digest,
    /// sites, script index, runtime, variant, options and the data's length),
    /// zero padding to `DATA_ALIGN`, then the unit's data, zero padded to
    /// `DATA_ALIGN` too: whole pages, which a loader could map where they go. A cached load
    /// reads the header and then the data straight into its own buffer, with
    /// no buffer of the whole file and no copy out of it.
    fn encode_link_metadata<W: std::io::Write>(&self, source_key: [u8; 32], output: impl FnOnce(usize) -> Result<W>) -> Result<W> {
        let descriptors = crate::lazy::encode_pooled(&self.program);
        self.program.seed_native_digest(&descriptors);
        let header = (self.unit.fields_without_data(), super::MetadataBytes(&descriptors), self.program.native_digest(),
            &self.sites, self.script_index, &self.runtime_id, self.variant, self.options, source_key, self.unit.data.len() as u64);
        let header_len = metadata_size(&header)?;
        let data_at = data_offset(header_len)?;
        let len = data_at.checked_add(self.unit.data.len().next_multiple_of(DATA_ALIGN)).context("lazy script metadata too large")?;
        let mut out = output(len)?;
        out.write_all(LINK_MAGIC)?;
        out.write_all(&(header_len as u64).to_le_bytes())?;
        append_metadata(&mut out, &header)?;
        out.write_all(&[0; DATA_ALIGN][..data_at - LINK_PREFIX - header_len])?;
        out.write_all(&self.unit.data)?;
        out.write_all(&[0; DATA_ALIGN][..self.unit.data.len().next_multiple_of(DATA_ALIGN) - self.unit.data.len()])?;
        offscript_preparation_buffer::recycle(descriptors);
        Ok(out)
    }

    pub fn restore(wasm: Vec<u8>, metadata: &[u8], source: &str) -> Result<Self> {
        let header_len = link_header_len(metadata.get(..LINK_PREFIX).context("lazy script link record truncated")?)?;
        let header = metadata.get(LINK_PREFIX..LINK_PREFIX + header_len).context("lazy script link record truncated")?;
        let fields: LinkHeader<'_> = postcard::from_bytes(header)?;
        let data_at = data_offset(header_len)?;
        let data_len = usize::try_from(fields.9)?;
        ensure!(data_at.checked_add(data_len.next_multiple_of(DATA_ALIGN)) == Some(metadata.len()), "lazy script link record size mismatch");
        ensure!(metadata[data_at + data_len..].iter().all(|&byte| byte == 0), "lazy script link record padding");
        Self::restore_parts(wasm, fields, metadata[data_at..data_at + data_len].to_vec(), None, source, false, false)
    }

    /// `restore` from the stored record `file` of `size` bytes, reading its
    /// header and then its data into the unit's own buffer. `source_key` is
    /// a collision-resistant digest whose input includes `source`'s bytes
    /// (units::tier0_program_script: `lazy_identity`), which the record must
    /// have been written with (`link_metadata_for`). The record then belongs
    /// to exactly this text, so the script identity it stores (the FNV-1a
    /// pair the reflection registry keys text by) is taken as `source`'s,
    /// without hashing the source again.
    pub(crate) fn restore_file(wasm: Vec<u8>, file: std::fs::File, size: u64, source: &str, source_key: [u8; 32], name: Option<String>) -> Result<Self> {
        use std::io::Read;
        let mut file = file;
        let mut prefix = [0; LINK_PREFIX];
        file.read_exact(&mut prefix)?;
        let header_len = link_header_len(&prefix)?;
        ensure!((LINK_PREFIX + header_len) as u64 <= size, "lazy script link record truncated");
        static MAP_HEADER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let mapped = header_len >= 64 << 10 && *MAP_HEADER.get_or_init(||
            std::env::var("OFFSCRIPT_MAP_LINK_HEADER").as_deref() != Ok("0"));
        let header = if mapped {
            crate::cache_mapping::CacheView::map_or_read(&file, 0, LINK_PREFIX + header_len)?
        } else { crate::cache_mapping::CacheView::read(&file, LINK_PREFIX as u64, header_len)? };
        static POPULATE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *POPULATE.get_or_init(|| std::env::var("OFFSCRIPT_POPULATE_LINK_HEADER").as_deref() == Ok("1")) { header.populate(); }
        let bytes = if mapped { &header.bytes()[LINK_PREFIX..] } else { header.bytes() };
        // Deserialize strings from a stable owned byte copy: a repaired
        // mapping must never invalidate a borrowed UTF-8 reference.
        let raw: RawLinkHeader<'_> = postcard::from_bytes(bytes)?;
        let runtime_id = String::from_utf8(raw.5.to_vec())?;
        let mut fields: LinkHeader<'_> = (raw.0, raw.1, raw.2, raw.3, raw.4, runtime_id, raw.6, raw.7, raw.8, raw.9);
        header.intact()?;
        ensure!(source_key != [0; 32] && fields.8 == source_key, "lazy script link record for other source");
        let data_at = data_offset(header_len)? as u64;
        ensure!(data_at.checked_add(fields.9.next_multiple_of(DATA_ALIGN as u64)) == Some(size), "lazy script link record size mismatch");
        let data_len = usize::try_from(fields.9)?;
        // The data stays in the file: validated here through a read-only
        // private mapping (no copy), placed into linear memory at link.
        let view = ReadOnlyView::map_or_read(&file, data_at, data_len)?;
        let placed = Placed { name, file, data_at, len: data_len };
        let names = MappedNames::index(&header, &fields.0.0, fields.0.5);
        if names.is_some() { fields.0.0 = Vec::new(); }
        let restored = Self::restore_parts(wasm, fields, Vec::new(), Some((placed, view.bytes())), source, true, header.is_mapped());
        header.intact()?;
        view.intact()?;
        let mut restored = restored?;
        if let Some((entries, range)) = names {
            header.retain_pages(range);
            restored.mapped_names = Some(MappedNames { view: header, entries });
        }
        Ok(restored)
    }

    fn restore_parts(wasm: Vec<u8>, fields: LinkHeader<'_>, data: Vec<u8>, placed: Option<(Placed, &[u8])>, source: &str, bound: bool, mapped: bool) -> Result<Self> {
        let (unit, descriptors, digest, sites, script_index, runtime_id, variant, options, _, _) = fields;
        let stored = bound.then(|| crate::lazy::script_identities(descriptors)).flatten()
            .filter(|identities| identities.len() == 1 && identities[0].1 as usize >= source.len().div_ceil(3)
                && identities[0].1 as usize <= source.len());
        let (program, sources) = crate::script_sources::transient(|| {
            match &stored {
                Some(identities) => crate::script_sources::register_identified(identities[0], source),
                None => { crate::script_sources::register(source); }
            }
            if mapped { crate::lazy::restore_mapped_descriptors(descriptors) }
            else { crate::lazy::restore_descriptors(descriptors) }
        });
        let sources = crate::script_sources::ProgramSources(sources);
        let mut program = program.context("invalid lazy script descriptors")?;
        program.source_lifetime = sources;
        let _ = program.native_digest.set(digest);
        ensure!(program.matches_sources(&[source]), "lazy script source mismatch");
        let unit = ScriptUnit::with_fields(wasm, data, unit);
        let (placed, bytes) = match placed { Some((placed, view)) => (Some(placed), view), None => (None, &unit.data[..]) };
        validate_sites(bytes, &program, &sites)?;
        crate::units::script_record::validate(&unit.wasm, bytes, unit.data_start)?;
        let tier0 = crate::tier0::linked::Data::read(&unit.wasm)?;
        // A unit placed from its file checks its relocation addresses at link,
        // before anything is placed (tier0::linked::Data::plan); see
        // docs/placed-data-mapping.md for why that is as safe.
        if let Some(data) = &tier0 {
            if placed.is_some() { data.validate_structure(bytes.len(), program.functions())?; }
            else { data.validate(&unit.wasm, bytes, program.functions())?; }
        }
        ensure!(!program.tiered || program.functions() == 0 || tier0.is_some(), "tiered script cache lacks bytecode placement; recompile the source");
        Ok(Self { unit, program: Arc::new(program), sites, tier0, script_index, runtime_id, variant, options, placed, mapped_names: None })
    }
}

/// A lazy script's stored link record (`encode_link_metadata`): this magic,
/// then the header's length as a little-endian u64.
pub(crate) const LINK_MAGIC: &[u8; 8] = b"fslazy5\0";
const LINK_PREFIX: usize = 16;
/// The data starts at a multiple of this in the record (a page), so that it
/// could be mapped where it goes.
const DATA_ALIGN: usize = 4096;
type LinkHeader<'a> = (super::UnitFields<'a>, &'a [u8], [u8; 32], Vec<u32>, usize, String, Variant, crate::JavascriptOptions, [u8; 32], u64);
type RawLinkHeader<'a> = (super::UnitFields<'a>, &'a [u8], [u8; 32], Vec<u32>, usize, &'a [u8], Variant, crate::JavascriptOptions, [u8; 32], u64);

fn link_header_len(prefix: &[u8]) -> Result<usize> {
    ensure!(prefix.len() == LINK_PREFIX && &prefix[..8] == LINK_MAGIC, "unsupported lazy script link record");
    let len = u64::from_le_bytes(prefix[8..16].try_into()?);
    ensure!(len <= crate::units::LAZY_DESCRIPTOR_LIMIT, "lazy script link header too large");
    Ok(len as usize)
}

fn data_offset(header_len: usize) -> Result<usize> {
    LINK_PREFIX.checked_add(header_len).map(|end| end.next_multiple_of(DATA_ALIGN)).context("lazy script metadata too large")
}

// Data validation uses the same guarded bytes as a mapped header. If the
// platform/registry cannot protect a mapping, read exactly the range instead.
type ReadOnlyView = crate::cache_mapping::CacheView;

fn validate_sites(data: &[u8], program: &crate::lazy::Program, sites: &[u32]) -> Result<()> {
    for &at in sites {
        let word = data.get(at as usize..at as usize + 4).context("lazy site outside unit data")?;
        ensure!((u32::from_le_bytes(word.try_into()?) as usize) < program.functions(), "lazy site ID outside descriptors");
    }
    Ok(())
}

pub fn link_lazy_script_unit<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data=T>, unit: &LazyScriptUnit, module: &wasmtime::Module,
) -> Result<wasmtime::Func> {
    unit.names_intact()?;
    // A unit placed from its file was validated over that file's bytes when
    // it was restored; the file is not written in place.
    if unit.placed.is_none() {
        validate_sites(&unit.unit.data, &unit.program, &unit.sites)?;
        crate::units::script_record::validate(&unit.unit.wasm, &unit.unit.data, unit.unit.data_start)?;
        if let Some(data) = &unit.tier0 { data.validate(&unit.unit.wasm, &unit.unit.data, unit.program.functions())?; }
    }
    let state = store.as_context().data().offscript().dynamic.as_ref().context("dynamic state")?;
    ensure!(state.variant == unit.variant && crate::units::option_bits(state.options) == crate::units::option_bits(unit.options), "lazy script compiler configuration mismatch");
    ensure!(crate::units::runtime_id(module).as_deref() == Some(unit.runtime_id.as_str()), "lazy script runtime mismatch");
    let base = state.next_lazy_base();
    ensure!(u64::from(base) + unit.program.functions() as u64 <= i32::MAX as u64, "lazy namespace exhausted");
    let entry = link_script_unit_with_lazy(store, &unit.unit, module, Some((unit, base)))?;
    // Names are consumed only by linking, before any guest code or deferred
    // body compilation. Reject repaired bytes before either can run.
    unit.names_intact()?;
    super::background::visit::linked(store, base, None)?;
    Ok(entry)
}

pub(super) fn patch_sites<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data=T>, memory: wasmtime::Memory,
    data_start: u32, unit: &LazyScriptUnit, base: u32,
) -> Result<()> {
    let data = memory.data_mut(store);
    // Independent placement binds namespace operands in its relocation walk.
    // Do not scan its entire relocation table a second time here.
    if !unit.unit.position_independent && let Some(tier0) = &unit.tier0 {
        tier0.bind_namespace(&unit.unit.wasm, &mut data[data_start as usize..data_start as usize + unit.data_len()], base)?;
    }
    // The words are read from linear memory (a unit placed from its file has
    // no host copy) and written only when they change: a write to a page
    // mapped from the file copies it.
    if base != 0 {
        for &at in &unit.sites {
            let address = data_start as usize + at as usize;
            let original = u32::from_le_bytes(data[address..address + 4].try_into()?);
            data[address..address + 4].copy_from_slice(&(original + base).to_le_bytes());
        }
    }
    Ok(())
}

pub(super) fn pin<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data=T>, program: Arc<crate::lazy::Program>, base: u32, script_index: usize,
) {
    store.as_context_mut().data_mut().offscript_mut().dynamic.as_mut().unwrap().tiered |= program.tiered;
    if program.functions() == 0 { return; }
    let mut context = store.as_context_mut();
    let share_history = context.data().share_tier_up_history();
    let host = context.data_mut().offscript_mut();
    let promotion = host.lazy_promotion_enabled().then(Vec::new);
    let state = host.dynamic.as_mut().unwrap();
    state.lazy_next = base + program.functions() as u32;
    state.lazy_scripts.push(Linked { program, base, script_index, promotion, dynamic_key: None, call_feedback_key: None, module_bodies: None, share_history });
    if let Some(history)=state.lazy_diagnostic.as_mut(){history.record(base,state.lazy_next-base,super::lazy_diagnostic::Action::Registered);}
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
    let source = data_start.checked_add(tier0.directory).context("tier0 directory offset overflow")?;
    register_tier0_directory(store, runtime, memory, source, tier0.count, base)
}

/// Append an already namespace-bound directory to the interpreter. Only the
/// linked unit path has a Wasm module and its relocation metadata.
pub(super) fn register_tier0_directory<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data=T>, runtime: wasmtime::Instance,
    memory: wasmtime::Memory, source: u32, entries: u32, base: u32,
) -> Result<()> {
    let count = base.checked_add(entries).context("tier0 directory overflow")?;
    let old_count = global_i32(store, runtime, RuntimeGlobal::Tier0Count)? as u32;
    let mut directory = global_i32(store, runtime, RuntimeGlobal::Tier0Directory)? as u32;
    let capacity = store.as_context().data().offscript().dynamic.as_ref().unwrap().tier0_capacity;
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
        let old = store.as_context().data().offscript().dynamic.as_ref().unwrap().tier0_capacity;
        let superseded = (old != 0).then(|| (directory, directory + old * 4));
        super::arena_moved(store, memory, (arena_start, arena_end), superseded);
        directory = start;
        set_arena(store, runtime, start + capacity * 4, end)?;
        runtime.get_cached_global(&mut *store, export_key!("global/fs_tier0_directory")).context("tier0 directory")?
            .set(&mut *store, wasmtime::Val::I32(directory as i32)).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        store.as_context_mut().data_mut().offscript_mut().dynamic.as_mut().unwrap().tier0_capacity = capacity;
    }
    ensure!(base >= old_count, "overlapping tier0 namespace");
    let data = memory.data_mut(&mut *store);
    data[directory as usize + old_count as usize * 4..directory as usize + base as usize * 4].fill(0);
    let source = source as usize;
    let destination = directory as usize + base as usize * 4;
    data.copy_within(source..source + entries as usize * 4, destination);
    runtime.get_cached_global(&mut *store, export_key!("global/fs_tier0_count")).context("tier0 count")?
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
    fn large_restored_descriptors_reuse_modules_across_stores() {
        let options = crate::JavascriptOptions::default();
        let mut source = include_str!("../../tests/js/startup-encoded-descriptors.js").to_owned();
        for i in 0..1500 { source.push_str(&format!("\nfunction mappedNamePadding_{i}() {{ return {i}; }}")); }
        let source = source.as_str();
        let snapshot = LazyScriptSnapshot::independent(Variant::Script, options,
            source.into(), 0, crate::lazy::LazyOptions {
                tier_threshold: Some(2), batch_bytes: 1, ..Default::default()
            });
        let fresh = compile_lazy_script_snapshot(&snapshot).unwrap();
        let metadata = fresh.link_metadata().unwrap();
        let wasm = fresh.unit.wasm.clone();
        drop(fresh);
        let owned = LazyScriptUnit::restore(wasm.clone(), &metadata, source).unwrap();
        assert_eq!(owned.link_metadata().unwrap(), metadata, "representation preserves wire/cache identity");
        let mut old = metadata.clone();
        for tag in [b"fslazy2\0", b"fslazy4\0"] {
            old[..8].copy_from_slice(tag);
            assert!(LazyScriptUnit::restore(wasm.clone(), &old, source).is_err());
        }
        let root = std::env::current_dir().unwrap().join("target").join(format!("mapped-two-stores-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let files = crate::runtime_cache::FileStore::for_test(&root).unwrap();
        files.write("unit-large.lazy-link", &owned.link_metadata_for([43; 32]).unwrap()).unwrap();
        let (file, size) = files.open_file("unit-large.lazy-link", u64::MAX).unwrap();
        let restored = LazyScriptUnit::restore_file(wasm.clone(), file, size, source, [43; 32], None).unwrap();
        assert_eq!(restored.name_entries().collect::<Vec<_>>(), owned.name_entries().collect::<Vec<_>>());
        if cfg!(target_os = "linux") && std::env::var("OFFSCRIPT_MAP_LINK_HEADER").as_deref() != Ok("0")
            && std::env::var("OFFSCRIPT_MAP_LINK_NAMES").as_deref() != Ok("0") {
            let names = restored.mapped_names.as_ref().expect("large file path should use bounded mapped names");
            assert_eq!(names.entries.capacity(), names.entries.len(), "compact index must honor the byte bound");
        }
        drop(owned);
        let truncate = std::fs::OpenOptions::new().write(true).open(root.join("runtimes/unit-large.lazy-link")).unwrap();
        drop(files);
        std::fs::remove_dir_all(root).unwrap();
        let encoded = std::env::var("OFFSCRIPT_ENCODED_DESCRIPTORS").as_deref() != Ok("0");
        assert_eq!(matches!(restored.program.tables, crate::lazy::Tables::Encoded(_)), encoded);
        let engine = crate::units::testing::engine();
        let runtime = crate::units::testing::linked(Variant::Script, options);
        let shell = wasmtime::Module::new(engine, crate::units::compile_page(&[], options).unwrap().wasm).unwrap();
        let module = crate::units::script_module(engine, &wasm, true).unwrap();
        let linker = crate::host::linker(engine).unwrap();
        for _ in 0..2 {
            let mut store = wasmtime::Store::new(engine, crate::host::Host::default());
            let (instance, page) = crate::units::instantiate(&mut store, &linker, &runtime.module, &shell).unwrap();
            crate::dynamic::enable(&mut store, instance, Variant::Script, options).unwrap();
            store.data_mut().embedded.enable_lazy_profiling(true);
            crate::dynamic::enable_from_env(&mut store, None).unwrap();
            page.get_typed_func::<(), ()>(&mut store, crate::units::PAGE_START).unwrap().call(&mut store, ()).unwrap();
            let entry = link_lazy_script_unit(&mut store, &restored, &module).unwrap();
            assert_eq!(page.get_typed_func::<Option<wasmtime::Func>, i32>(&mut store, crate::units::PAGE_LINKED).unwrap()
                .call(&mut store, Some(entry)).unwrap(), 0);
            assert_eq!(page.get_typed_func::<(), i32>(&mut store, crate::units::PAGE_FINISH).unwrap().call(&mut store, ()).unwrap(), 0);
            crate::embedding::finish_tier_up(&mut store).unwrap();
            let totals = crate::embedding::take_tier_up_totals(&mut store);
            assert!(totals.installations > 0, "hot encoded descriptor must really tier up: {totals:?}");
            assert_eq!(store.data().stdout, include_bytes!("../../tests/js/startup-encoded-descriptors.stdout"));
        }
        assert_eq!(matches!(restored.program.tables, crate::lazy::Tables::Encoded(_)), encoded, "tier-up preserves the cold table representation");
        if restored.mapped_names.is_some() {
            truncate.set_len(0).unwrap();
            let mut store = wasmtime::Store::new(engine, crate::host::Host::default());
            let error = link_lazy_script_unit(&mut store, &restored, &module).unwrap_err();
            assert!(format!("{error:#}").contains("truncated"));
        }
    }

    #[test]
    fn lazy_link_metadata_round_trips_from_files() {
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
        // The ScriptUnit record includes optional source-free cache ownership.
        let legacy_unit = postcard::to_allocvec(&(&unit.unit.data, &unit.unit.names,
            unit.unit.data_start, unit.unit.table_length, unit.unit.names_digest,
            &unit.unit.dependencies, unit.unit.position_independent, &unit.unit.cache_ownership)).unwrap();
        assert_eq!(unit.unit.link_metadata().unwrap(), legacy_unit);
        // Cross the header's varint boundaries and a large bulk data payload.
        // Names, dependencies and policy remain nonempty.
        unit.unit.names.push((127, vec![0x80, 0xff, 0]));
        unit.unit.dependencies.push((128, vec![0, 0xff]));
        unit.script_index = 128;
        let root = std::env::current_dir().unwrap().join("target")
            .join(format!("stream-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let files = crate::runtime_cache::FileStore::for_test(&root).unwrap();
        let name = "unit-stream-link.lazy-link";
        let key = |source: &str| crate::units::lazy_identity(Variant::Script, &[source], Default::default(),
            &crate::lazy::LazyOptions { tier_threshold: Some(u32::MAX), ..Default::default() }).bytes();
        let restore_file = |files: &crate::runtime_cache::FileStore, source: &str| {
            let (file, size) = files.open_file(name, u64::MAX).unwrap();
            LazyScriptUnit::restore_file(unit.unit.wasm.clone(), file, size, source, key(source), None)
        };
        // Other lengths check the layout; the compiled length restores too
        // (the unit's sites and placement must stay inside its data).
        let compiled = unit.unit.data.clone();
        for len in [0, 127, 128, 4095, 4096, 16_383, 16_384, 1 << 20, compiled.len()] {
            if len == compiled.len() { unit.unit.data = compiled.clone(); } else { unit.unit.data.resize(len, 0x83); }
            let encoded = unit.link_metadata_for(key(source)).unwrap();
            assert_eq!(encoded.capacity(), encoded.len());
            assert_eq!(&encoded[..8], LINK_MAGIC);
            let header_len = link_header_len(&encoded[..LINK_PREFIX]).unwrap();
            assert_eq!(data_offset(header_len).unwrap() % DATA_ALIGN, 0);
            assert_eq!(encoded.len(), data_offset(header_len).unwrap() + len.next_multiple_of(DATA_ALIGN));
            assert_eq!(encoded.len() % DATA_ALIGN, 0);
            files.write_with(name, |file| unit.write_link_metadata(file, encoded.len() as u64, key(source))).unwrap();
            assert_eq!(files.read(name, u64::MAX).unwrap(), encoded);
            if len != compiled.len() { continue; }
            let restored = restore_file(&files, source).unwrap();
            // The data stays in the file, at its page-aligned offset.
            let placed = restored.placed.as_ref().unwrap();
            assert!(restored.unit.data.is_empty());
            assert_eq!(placed.len, unit.unit.data.len());
            assert_eq!(placed.data_at, data_offset(header_len).unwrap() as u64);
            assert_eq!(&encoded[placed.data_at as usize..][..placed.len], &unit.unit.data[..]);
            assert_eq!(restored.unit.names, unit.unit.names);
            assert_eq!(restored.unit.dependencies, unit.unit.dependencies);
            assert_eq!(restored.script_index, 128);
            // Other source text misses, from bytes and from the file alike,
            // the same length included; a record without a key never loads
            // from a file.
            assert!(restore_file(&files, "function metadataWire() { return 'wirf'; }").is_err());
            files.write(name, &unit.link_metadata().unwrap()).unwrap();
            assert!(restore_file(&files, source).is_err());
            files.write(name, &encoded).unwrap();
            assert!(LazyScriptUnit::restore(unit.unit.wasm.clone(), &encoded, "function other() {}").is_err());
            assert!(files.write_with(name, |file|
                unit.write_link_metadata(file, encoded.len() as u64 - 1, key(source))).is_err());
            assert_eq!(files.read(name, u64::MAX).unwrap(), encoded);
            // A failed producer must discard partial bytes and keep the old entry.
            assert!(files.write_with(name, |file| {
                use std::io::Write;
                file.write_all(b"partial")?;
                anyhow::bail!("injected producer failure")
            }).is_err());
            assert_eq!(files.read(name, u64::MAX).unwrap(), encoded);
            // Truncated, extended or older records are refused, never used.
            for damaged in [encoded[..encoded.len() - 1].to_vec(), [encoded.as_slice(), &[0]].concat(),
                [encoded.as_slice(), &[0; DATA_ALIGN]].concat(),
                encoded[..LINK_PREFIX + header_len].to_vec()] {
                files.write(name, &damaged).unwrap();
                assert!(restore_file(&files, source).is_err());
                assert!(LazyScriptUnit::restore(unit.unit.wasm.clone(), &damaged, source).is_err());
            }
            let mut older = encoded.clone();
            older[..8].copy_from_slice(b"lazy-lin");
            files.write(name, &older).unwrap();
            assert!(restore_file(&files, source).is_err());
            files.write_with(name, |file| unit.write_link_metadata(file, u64::MAX, key(source))).unwrap();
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
