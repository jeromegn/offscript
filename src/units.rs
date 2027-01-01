//! A separately compiled runtime and script units linked against it. A unit is an optimization of whole-module
//! compilation: any unexpected case is an error, and callers then compile the
//! program as one module.
use anyhow::{Context, Result, bail, ensure};
use offscript_interner::Interner;
use jawsm::{
    WasmTranslator, async_functions_transformer::AsyncFunctionsTransformer,
    await_keyword_transformer::AwaitKeywordTransformer,
    generator_functions_transformer::GeneratorFunctionsTransformer,
    hoisting_transformer::HoistingTransformer,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use tarnik_ast::{Global, TypeDefinition, WasmType as T, WatFunction, WatInstruction as W, WatModule};

pub(crate) mod script_record;
mod entry_recipe;
mod runtime_layout;
mod runtime_names;
pub mod standalone;
#[cfg(all(feature = "sandbox-tier0", not(target_arch = "wasm32")))]
pub(crate) mod published;
mod manifest_storage;
mod entity_index;
mod table_names;
mod preparation;
mod precompiled;
use precompiled::{distribution_stem, runtime_key, engine_key, shell_key, entry_key};
#[cfg(unix)]
pub(crate) use precompiled::precompile_distribution_with_options;
pub(crate) use precompiled::{precompile_private, private_is_precompiled};
pub use preparation::{RuntimePreparation, runtime_preparation};
#[cfg(test)]
mod metadata_tests;
pub use manifest_storage::Text as ManifestText;
pub use table_names::TableNames;

/// Bumped whenever the manifest or the linkage changes meaning.
// Version 26 adds the runtime exports that are functions of the host.
const VERSION: u32 = 26;
/// Precedes every name a runtime exports for units.
pub(crate) const IMPORT_NAMESPACE: &str = "offscript-runtime:";
const UNIT_DATA: &str = "$fs_unit_data";
/// The scratch area after static data, as `lookups::reserve_scratch` keeps it.
pub(crate) const SCRATCH_BYTES: usize = 65_536 - 30_000;

/// Which runtime a unit links against.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Variant {
    /// Ordinary scripts (`compile_javascript`).
    Script,
    /// Sandboxed browser page with engine-independent document/I/O bridge.
    Browser,
    /// The conformance executor's instrumented runtime.
    Test262,
}

impl Variant {
    fn name(self) -> &'static str {
        match self {
            Variant::Script => "script",
            Variant::Browser => "browser",
            Variant::Test262 => "test262",
        }
    }
}

pub(crate) fn option_bits(options: crate::JavascriptOptions) -> u64 {
    [
        options.optimize_bindings,
        options.optimize_numbers,
        options.optimize_additions,
        options.optimize_lookups,
        options.optimize_forwarding,
        options.optimize_constants,
        options.optimize_empty_arguments,
        options.optimize_strings,
        options.optimize_function_tables,
        options.optimize_call_arguments,
        options.optimize_properties,
        options.text_codecs,
        options.web_exceptions,
        options.web_base64,
        options.web_events.is_some(),
        options.web_events == Some(true),
        options.web_abort.is_some(),
        options.web_abort == Some(true),
        options.web_clone,
        options.web_url,
        options.web_url_pattern,
        options.web_streams,
        options.web_global_events.is_some(),
        options.web_global_events == Some(true),
        options.web_timers.is_some(),
        options.web_timers == Some(true),
        options.web_performance.is_some(),
        options.web_performance == Some(true),
        options.web_navigator.is_some(),
        options.web_navigator == Some(true),
        options.web_messaging.is_some(),
        options.web_messaging == Some(true),
        options.web_headers.is_some(),
        options.web_headers == Some(true),
        options.web_blob.is_some(),
        options.web_blob == Some(true),
        options.web_form_data.is_some(),
        options.web_form_data == Some(true),
        options.web_fetch.is_some(),
        options.web_fetch == Some(true),
        options.web_fetch_browser_rules,
        options.web_compression.is_some(),
        options.web_compression == Some(true),
        cfg!(feature = "web-compression"),
        crate::web_crypto::enabled(options, None),
        options.web_assembly.is_some(),
        options.web_assembly == Some(true),
        options.host_fetch,
        // Process-wide code generation setting, also part of all runtime and
        // unit artifact identities. The receiving process selects it locally.
        crate::tier0::profiling::enabled(),
        crate::tier0::census_enabled(),
        // Bit 50. Zero when disabled, so existing identities are unchanged.
        options.node_compat,
        // Bit 51. HTTP and plain scripts must never share a native entry,
        // manifest, or lazy unit even with identical web API selections.
        options.http_guest,
    ]
    .iter()
    .enumerate()
    .map(|(bit, enabled)| u64::from(*enabled) << bit)
    .sum()
}

/// Decode only the runtime policy fields encoded by `option_bits`.
pub(crate) fn options_from_bits(bits:u64)->crate::JavascriptOptions {
    let yes=|bit:u32|bits&(1u64<<bit)!=0;
    let tri=|bit:u32|if yes(bit){Some(yes(bit+1))}else{None};
    crate::JavascriptOptions {
        optimize_bindings:yes(0),optimize_numbers:yes(1),optimize_additions:yes(2),optimize_lookups:yes(3),
        optimize_forwarding:yes(4),optimize_constants:yes(5),optimize_empty_arguments:yes(6),optimize_strings:yes(7),
        optimize_function_tables:yes(8),optimize_call_arguments:yes(9),optimize_properties:yes(10),
        text_codecs:yes(11),web_exceptions:yes(12),web_base64:yes(13),web_events:tri(14),web_abort:tri(16),
        web_clone:yes(18),web_url:yes(19),web_url_pattern:yes(20),web_streams:yes(21),web_global_events:tri(22),
        web_timers:tri(24),web_performance:tri(26),web_navigator:tri(28),web_messaging:tri(30),web_headers:tri(32),
        web_blob:tri(34),web_form_data:tri(36),web_fetch:tri(38),web_fetch_browser_rules:yes(40),web_compression:tri(41),web_crypto:yes(44),web_assembly:tri(45),host_fetch:yes(47),node_compat:yes(50),http_guest:yes(51),..Default::default()
    }
}

/// What a script unit needs to know about the compiled runtime.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest<E = Entities, S = ManifestText, T = Table> {
    pub version: u32,
    /// Portable script exception boundary; native views remain lazy.
    pub entry: Option<entry_recipe::EntryRecipe>,
    pub variant: String,
    pub options: u64,
    /// The runtime state every unit compilation regenerates (`unit_baseline`).
    pub fingerprint: String,
    /// Function-name counters after the runtime's passes, so unit names
    /// continue rather than collide.
    pub counters: BTreeMap<String, u32>,
    pub template_source: u64,
    pub template_sites: usize,
    /// The runtime's `new` sites, whose globals units' sites follow.
    #[serde(default)]
    pub new_sites: usize,
    /// Hash of the runtime Wasm; part of every unit's import namespace.
    pub id: String,
    /// The Wasm's `wasm_check`, which a load compares instead of `id`:
    /// hashing 1.4 MB with FNV took a millisecond of every process's first
    /// unit.
    pub wasm_check: u64,
    /// Final type definitions in order: the names each defines, and its text.
    pub types: Vec<(Vec<String>, String)>,
    /// Code tables: element signature and entries, which units extend.
    pub tables: BTreeMap<String, T>,
    /// Name (with `$`) to import declaration and definition hash.
    pub functions: E,
    pub globals: E,
    /// Tag name to its type name.
    pub tags: BTreeMap<String, String>,
    /// The name table: each name's offset and UTF-16 length in bytes, and
    /// all names' bytes as hex, in order.
    pub names: Vec<(u32, u32)>,
    pub name_bytes: S,
    pub data_end: u32,
    pub memory_pages: u32,
    /// Runtime functions that can observe the call protocol's state, whose
    /// bodies units do not see (src/call_protocol.rs).
    pub call_observers: BTreeSet<String>,
    /// Protocol-safe strictness readers or dispatchers whose calls use it.
    pub call_context: S,
    /// Runtime exports proven bounded and non-collecting from their final Wasm.
    /// Units declare import requirements; Wasmtime verifies the actual links.
    pub non_collecting: BTreeSet<String>,
    /// Runtime exports that the runtime itself makes references to. A unit may
    /// only call the others; `reference_wrapper` makes it something of its own
    /// to reference (docs/epoch-checks.md).
    pub referenced: BTreeSet<String>,
    /// Runtime exports that the runtime itself imports from the host. All
    /// others are functions of the runtime's instance, which units require of
    /// the ones they import (`one_instance_section`).
    pub host_functions: BTreeSet<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Table<F = TableNames> {
    pub signature: String,
    pub functions: F,
}

/// A runtime function or global as a unit sees it.
#[derive(Clone, Debug)]
pub struct Entity {
    /// For example `(func $name (param i32) (result anyref))`.
    pub import: String,
    /// The definition's `fnv` hash.
    pub hash: u64,
    /// The value of an immutable `i32.const` global.
    pub constant: Option<i32>,
}

/// Entities by name, in one string and one index rather than a map of
/// strings, so that loading a manifest allocates little.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Entities {
    /// Each entity's name, then its import declaration, in name order.
    text: ManifestText,
    /// Each entity's end of name and end of import in `text`, hash and
    /// constant.
    index: entity_index::Index,
}

/// An entry of `Entities`.
#[derive(Clone, Copy, Debug)]
pub struct EntityRef<'a> {
    pub name: &'a str,
    pub import: &'a str,
    pub hash: u64,
    pub constant: Option<i32>,
}

impl Entities {
    fn new(entities: BTreeMap<String, Entity>) -> Result<Self> {
        let mut text = String::new();
        let mut index = entity_index::Index::with_capacity(entities.len());
        for (name, entity) in entities {
            text.push_str(&name);
            let name_end = u32::try_from(text.len())?;
            text.push_str(&entity.import);
            index.push((name_end, u32::try_from(text.len())?, entity.hash, entity.constant));
        }
        Ok(Self { text: text.into(), index })
    }

    fn entry(&self, at: usize) -> EntityRef<'_> {
        let (start, name_end, end) = self.index.bounds(at);
        let (hash, constant) = self.index.value(at);
        EntityRef {
            name: &self.text[start..name_end],
            import: &self.text[name_end..end],
            hash,
            constant,
        }
    }

    pub fn get(&self, name: &str) -> Option<EntityRef<'_>> {
        let (mut low, mut high) = (0, self.index.len());
        while low < high {
            let middle = (low + high) / 2;
            let (start, name_end, _) = self.index.bounds(middle);
            match self.text[start..name_end].cmp(name) {
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
                std::cmp::Ordering::Equal => return Some(self.entry(middle)),
            }
        }
        None
    }

    pub fn iter(&self) -> impl Iterator<Item = EntityRef<'_>> {
        let mut start = 0;
        self.index.iter().map(move |(name_end, end, hash, constant)| {
            let entry = EntityRef {
                name: &self.text[start..name_end as usize],
                import: &self.text[name_end as usize..end as usize], hash, constant,
            };
            start = end as usize;
            entry
        })
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }
}

impl<E, S, T> Manifest<E, S, T> {
    fn map_storage<E2, S2, T2>(self, mut entity: impl FnMut(E) -> E2, mut text: impl FnMut(S) -> S2, mut table: impl FnMut(T) -> T2) -> Manifest<E2, S2, T2> {
        Manifest {
            version: self.version,
            entry: self.entry,
            variant: self.variant,
            options: self.options,
            fingerprint: self.fingerprint,
            counters: self.counters,
            template_source: self.template_source,
            template_sites: self.template_sites,
            new_sites: self.new_sites,
            id: self.id,
            wasm_check: self.wasm_check,
            types: self.types,
            tables: self.tables.into_iter().map(|(name, value)| (name, table(value))).collect(),
            functions: entity(self.functions),
            globals: entity(self.globals),
            tags: self.tags,
            names: self.names,
            name_bytes: text(self.name_bytes),
            data_end: self.data_end,
            memory_pages: self.memory_pages,
            call_observers: self.call_observers,
            call_context: text(self.call_context),
            non_collecting: self.non_collecting,
            referenced: self.referenced,
            host_functions: self.host_functions,
        }
    }
}

impl Manifest {
    pub fn namespace(&self) -> String {
        format!("{IMPORT_NAMESPACE}{}", self.id)
    }
}

/// Whether a module is a unit, and the runtime it was compiled against.
pub fn runtime_id(module: &wasmtime::Module) -> Option<String> {
    module.imports().find_map(|import| {
        import
            .module()
            .strip_prefix(IMPORT_NAMESPACE)
            .map(str::to_owned)
    })
}

/// Give the types of the runtime that `wasm` links to their indices while
/// `wasm` is compiled, unless `engine` has a runtime. The unit then has the
/// runtime's indices as constants, and can load before it. Otherwise the
/// unit's types would get other indices first, and the engine would refuse
/// the packaged runtime (docs/type-indices.md).
pub(crate) fn hold_runtime_types(engine: &wasmtime::Engine, wasm: &[u8]) -> Option<wasmtime::OffscriptTypeIds> {
    if engine.offscript_has_type_ids() { return None; }
    let id = wasmparser::Parser::new(0).parse_all(wasm).find_map(|payload| match payload {
        Ok(wasmparser::Payload::ImportSection(imports)) => Some(imports),
        _ => None,
    })?.into_imports().find_map(|import| import.ok()?.module.strip_prefix(IMPORT_NAMESPACE))?;
    let built = || BUILT.lock().unwrap_or_else(|error| error.into_inner()).as_ref()?
        .values().find_map(|slot| slot.get()?.as_ref().ok().filter(|built| built.manifest.id == id).cloned());
    let runtime = match built() {
        Some(built) => built.wasm.read(true, built.manifest.wasm_check).ok()?,
        None => script_runtime_candidates(None, false).into_iter()
            .chain([http_guest_options()]).flatten()
            .find_map(|options| load(Variant::Script, options, true).filter(|(runtime, _)| runtime.manifest.id == id))?.0.wasm,
    };
    wasmtime::CodeBuilder::new(engine).wasm_binary(&runtime, None).ok()?.offscript_hold_type_ids().ok()?
}

fn http_guest_options() -> Option<crate::JavascriptOptions> {
    #[cfg(feature = "http")]
    return Some(crate::http::guest::runtime_options());
    #[cfg(not(feature = "http"))]
    None
}

/// `Module::new` for a unit, which its runtime need not precede.
pub(crate) fn compile_native(engine: &wasmtime::Engine, wasm: &[u8]) -> wasmtime::Result<wasmtime::Module> {
    let _types = hold_runtime_types(engine, wasm);
    wasmtime::Module::new(engine, wasm)
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// A fast check that stored Wasm is the Wasm a manifest describes
/// (`Manifest::wasm_check`).
fn wasm_check(wasm: &[u8]) -> u64 {
    use std::hash::BuildHasher;
    foldhash::fast::FixedState::with_seed(0x6665_7272_6f73_6372).hash_one(wasm)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn unhex(text: &str) -> Result<Vec<u8>> {
    fn digit(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }
    let text = text.as_bytes();
    ensure!(text.len() % 2 == 0, "odd hex length");
    let mut bytes = Vec::with_capacity(text.len() / 2);
    for pair in text.chunks_exact(2) {
        let (Some(high), Some(low)) = (digit(pair[0]), digit(pair[1])) else {
            anyhow::bail!("invalid hex");
        };
        bytes.push(high << 4 | low);
    }
    Ok(bytes)
}

pub(crate) fn type_text(definition: &TypeDefinition) -> String {
    definition.to_string()
}

pub(crate) fn type_names(definition: &TypeDefinition) -> Vec<String> {
    match definition {
        TypeDefinition::Type(name, _) => vec![name.to_string()],
        TypeDefinition::Rec(types) => types.iter().map(|(name, _)| name.to_string()).collect(),
    }
}

pub(crate) fn function_import(function: &WatFunction) -> String {
    let mut text = format!("(func ${}", function.name);
    for (_, ty) in &function.params {
        let _ = write!(text, " (param {ty})");
    }
    for ty in &function.results {
        let _ = write!(text, " (result {ty})");
    }
    text.push(')');
    text
}

pub(crate) fn global_type(global: &Global) -> String {
    if global.mutable {
        format!("(mut {})", global.ty)
    } else {
        global.ty.to_string()
    }
}

/// Runtime types and pooled globals of unit modules already checked against a
/// manifest (`print_unit`), so later units compare structure instead of
/// printing them again. One manifest at a time per compiler thread; only
/// globals with large initializers are kept, so the memo is bounded by the
/// runtime's own type and pool definitions.
mod verified_print {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use tarnik_ast::{Global, TypeDefinition, WasmType, WatInstruction};

    const LARGE_INIT: usize = 64;

    #[derive(Default)]
    struct Memo {
        manifest: String,
        types: HashMap<String, TypeDefinition>,
        globals: HashMap<String, (u64, WasmType, Vec<WatInstruction>)>,
    }

    thread_local! {
        static MEMO: RefCell<Memo> = RefCell::default();
    }

    fn with<R>(manifest: &str, f: impl FnOnce(&mut Memo) -> R) -> R {
        MEMO.with(|memo| {
            let mut memo = memo.borrow_mut();
            if memo.manifest != manifest {
                *memo = Memo { manifest: manifest.to_owned(), ..Default::default() };
            }
            f(&mut memo)
        })
    }

    fn first_name(definition: &TypeDefinition) -> Option<&str> {
        match definition {
            TypeDefinition::Type(name, _) => Some(name.as_str()),
            TypeDefinition::Rec(types) => types.first().map(|(name, _)| name.as_str()),
        }
    }

    fn same(a: &TypeDefinition, b: &TypeDefinition) -> bool {
        match (a, b) {
            (TypeDefinition::Type(an, at), TypeDefinition::Type(bn, bt)) => an.as_str() == bn.as_str() && at == bt,
            (TypeDefinition::Rec(a), TypeDefinition::Rec(b)) => a.len() == b.len()
                && a.iter().zip(b).all(|((an, at), (bn, bt))| an.as_str() == bn.as_str() && at == bt),
            _ => false,
        }
    }

    pub(super) fn type_known(manifest: &str, definition: &TypeDefinition) -> bool {
        let Some(name) = first_name(definition) else { return false };
        with(manifest, |memo| memo.types.get(name).is_some_and(|known| same(known, definition)))
    }

    pub(super) fn remember_type(manifest: &str, definition: &TypeDefinition) {
        let Some(name) = first_name(definition) else { return };
        with(manifest, |memo| { memo.types.insert(name.to_owned(), definition.clone()); });
    }

    pub(super) fn global_known(manifest: &str, global: &Global, hash: u64) -> bool {
        global.init.len() >= LARGE_INIT && with(manifest, |memo| memo.globals.get(&global.name)
            .is_some_and(|(known, ty, init)| *known == hash && *ty == global.ty && *init == global.init))
    }

    /// Only after `global`'s text hashed to the manifest's `hash`.
    pub(super) fn remember_global(manifest: &str, global: &Global, hash: u64) {
        if global.init.len() < LARGE_INIT || global.mutable { return; }
        with(manifest, |memo| {
            memo.globals.insert(global.name.clone(), (hash, global.ty.clone(), tarnik_ast::deep_clone_instructions(&global.init)));
        });
    }
}

fn global_text(global: &Global) -> String {
    let init: Vec<_> = global.init.iter().map(ToString::to_string).collect();
    format!(
        "(global {} {} {})",
        global.name,
        global_type(global),
        init.join(" ")
    )
}

/// Names, signatures and data of the regenerated pre-pass runtime: FNV-1a of
/// the functions' import text, the globals' text by name and the types' text,
/// then of each data segment after the hash so far and its offset. Written
/// straight into the hash, without building the text.
fn fingerprint(module: &WatModule) -> String {
    struct Fnv(u64);
    impl Fnv {
        fn bytes(&mut self, bytes: &[u8]) {
            for byte in bytes {
                self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    impl std::fmt::Write for Fnv {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            self.bytes(text.as_bytes());
            Ok(())
        }
    }
    const BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    let mut text = Fnv(BASIS);
    // Bytecode records are part of the linked runtime ABI too. Signatures
    // alone cannot distinguish runtimes with different dispatch tables.
    let _ = write!(text, "tier0-abi-{VERSION}\0");
    for function in module.all_functions() {
        // As `function_import`.
        let _ = write!(text, "(func ${}", function.name);
        for (_, ty) in &function.params {
            let _ = write!(text, " (param {ty})");
        }
        for ty in &function.results {
            let _ = write!(text, " (result {ty})");
        }
        text.bytes(b")");
    }
    let mut globals: Vec<_> = module.globals.values().collect();
    globals.sort_by(|a, b| a.name.cmp(&b.name));
    for global in globals {
        // As `global_text`.
        let _ = write!(text, "(global {} {} ", global.name, global_type(global));
        for (index, instruction) in global.init.iter().enumerate() {
            let _ = write!(text, "{}{instruction}", if index == 0 { "" } else { " " });
        }
        text.bytes(b")");
    }
    for definition in &module.types {
        let _ = write!(text, "{definition}");
    }
    let mut hash = text.0;
    for (offset, bytes) in &module.data {
        let mut segment = Fnv(BASIS);
        segment.bytes(&hash.to_le_bytes());
        // As u64, so wasm32 (the self-hosted compiler) agrees with 64-bit hosts.
        segment.bytes(&(*offset as u64).to_le_bytes());
        segment.bytes(bytes);
        hash = segment.0;
    }
    format!("{hash:016x}")
}

/// Argument forwarding and the scalar call ABI, as the whole-module path
/// lowers each variant.
fn call_options(variant: Variant, options: crate::JavascriptOptions) -> (bool, bool) {
    match variant {
        // The conformance compiler always lowers with both call options.
        Variant::Test262 => (true, true),
        Variant::Script | Variant::Browser => (
            options.optimize_forwarding && options.optimize_bindings,
            options.optimize_call_arguments && options.optimize_function_tables,
        ),
    }
}

/// The runtime prelude every program shares, lowered but not yet optimized.
fn baseline(variant: Variant, options: crate::JavascriptOptions) -> Result<WasmTranslator> {
    let modules = crate::dynamic::modules_source(&crate::dynamic::MODULE_SECTIONS);
    let preludes: &[&str] = if options.http_guest {
        ensure!(variant == Variant::Script && !options.node_compat,
            "the HTTP guest requires the script runtime without Node.js compatibility");
        #[cfg(not(feature = "http"))]
        anyhow::bail!("the HTTP guest requires --features http");
        #[cfg(feature = "http")]
        { &crate::http::guest::PRELUDES }
    } else {
        &[
            include_str!("javascript.js"),
            crate::ecmascript::SOURCE,
            include_str!("iterables.js"),
            include_str!("collections.js"),
        ]
    };
    let mut sources = Vec::with_capacity(preludes.len() + 8);
    sources.extend_from_slice(preludes);
    sources.extend([crate::dynamic::SOURCE, modules.as_str()]);
    if variant==Variant::Browser { sources.extend(crate::browser::page::bindings().iter().copied()); }
    let installer_index = (variant == Variant::Browser).then(crate::browser::typed::config)
        .filter(|c| !c.installer.is_empty()).map(|c| {
            let index = sources.len();
            sources.push(c.installer);
            index
        });
    // Keep established prelude names/data stable; optional cold code follows
    // the existing runtime sources and their late Temporal/Intl layers.
    if options.web_streams && variant != Variant::Test262 { sources.push(crate::web_streams::source(options.text_codecs)); }
    if crate::web_compression::enabled(options,Some(variant)) { sources.push(crate::web_compression::SOURCE); }
    if crate::web_fetch::fetch(options,Some(variant)) { sources.push(crate::web_fetch::source(options)); }
    if crate::web_crypto::enabled(options,Some(variant)) { sources.push(crate::web_crypto::SOURCE); }
    if crate::web_assembly::enabled(options,Some(variant)) { sources.push(crate::web_assembly::SOURCE); }
    if crate::node_compat::enabled(options,Some(variant)) { sources.push(crate::node_compat::PRELUDE_SOURCE); }
    let (forwarding, scalar) = call_options(variant, options);
    let mut translator =
        // Shared browser bindings are translated here, before install() can
        // select the target policy. Bare setTimeout calls inside those bindings
        // must resolve the browser global, not the CLI's WASI timer intrinsic.
        crate::backend::start_runtime_scripts(&sources, forwarding, scalar,
            variant != Variant::Browser && !options.http_guest, installer_index)?;
    install(&mut translator, variant, options)?;
    Ok(translator)
}

fn install(translator: &mut WasmTranslator, variant: Variant, options: crate::JavascriptOptions) -> Result<()> {
    translator.legacy_timers = crate::web_global::direct_timers(variant, options);
    // The runtime carries the async generator driver and its helpers, so
    // units may use async iteration.
    translator.has_async_iteration = true;
    crate::text_codec::configure(
        &mut translator.module,
        options.text_codecs && variant != Variant::Test262,
        crate::web_crypto::enabled(options, Some(variant)),
        variant == Variant::Browser || options.http_guest,
    )?;
    crate::web_builtins::configure(&mut translator.module, options, Some(variant), false)?;
    crate::web_streams::configure(&mut translator.module, options.web_streams && variant != Variant::Test262, options.text_codecs);
    crate::web_compression::configure(&mut translator.module, crate::web_compression::enabled(options, Some(variant)));
    crate::node_compat::configure(&mut translator.module, crate::node_compat::enabled(options, Some(variant)))?;
    crate::javascript::install(translator)?;
    crate::equality::install_linked(&mut translator.module);
    if options.optimize_strings && options.optimize_lookups {
        crate::object_cse::for_in::install_linked(&mut translator.module);
    }
    if options.optimize_strings { crate::string_lengths::install_literal_rest(&mut translator.module); }
    crate::ecmascript::install(translator, options.http_guest)?;
    #[cfg(feature = "http")]
    if options.http_guest {
        crate::http::guest::install_linked(translator)?;
    }
    crate::dynamic::install(&mut translator.module)?;
    crate::global_records::install_runtime(&mut translator.module);
    crate::tier0::install(&mut translator.module, call_options(variant, options).1, options.optimize_function_tables)?;
    crate::lazy::install(&mut translator.module, options.optimize_function_tables)?;
    crate::tier0::install_recipes(&mut translator.module, options.optimize_function_tables)?;
    if variant == Variant::Browser { crate::browser::page::install(translator)?; }
    if variant == Variant::Test262 {
        crate::conformance::instrument(&mut translator.module)?;
    }
    Ok(())
}

/// Runtime functions whose bodies the installers read or patch. The unit
/// baseline regenerates bodies only for these and `READ_BODIES`, so the
/// installers see what they see in a complete runtime and install the same
/// interface; every other body would be dropped unread
/// (`tests::baseline_regenerates_the_bodies_it_needs` checks both).
const INSTALL_BODIES: &[&str] = &[
    "install_globals",
    "log",
    "NumberToString",
    "exp",
    "get_or_create_interned_string",
    "fs_scope_read",
    "fs_declare_binding",
    "fs_delete_identifier",
    "Function_constructor",
    "Generator_constructor",
    // The conformance instrumentation.
    "type_of",
    "loose_equal",
    "cast_ref_to_i32_bool",
    "fs_dynamic_compile",
    // Browser Trusted Types patches these bodies before stripping the view.
    "fs_eval_builtin",
    "fs_direct_eval",
    "br_encode",
    // node_compat::configure patches the nextTick and setImmediate hooks and
    // routes the job owner hooks to the AsyncLocalStorage frame.
    "fs_tick_poll",
    "fs_immediate_poll",
    "fs_batch_poll",
    "fs_job_owner_get",
    "fs_job_owner_set",
];

fn baseline_body(name: &str) -> bool {
    READ_BODIES.contains(&name) || INSTALL_BODIES.contains(&name)
}

/// What a unit is compiled against, without lowering the JavaScript
/// preludes again: unit code never refers to their functions, only to the
/// `wasm!` runtime and the installed helpers, which are regenerated here,
/// with the few bodies anything reads. Names, data and counters come from
/// the manifest. Must run on a compiler thread.
fn unit_baseline(
    variant: Variant,
    options: crate::JavascriptOptions,
    manifest: &Manifest,
) -> Result<WasmTranslator> {
    tarnik_ast::with_body_filter(baseline_body, || {
        let module = crate::timings::time("generate", jawsm::wasm::generate_module);
        unit_baseline_from(module, variant, options, manifest)
    })
}

fn unit_baseline_from(
    mut module: WatModule,
    variant: Variant,
    options: crate::JavascriptOptions,
    manifest: &Manifest,
) -> Result<WasmTranslator> {
    let (forwarding, scalar) = call_options(variant, options);
    if scalar {
        crate::call_arguments::install_stub(&mut module);
        crate::intrinsics::install_stubs(&mut module);
    }
    let bytes = unhex(&manifest.name_bytes)?;
    let mut at = 0;
    let mut names: Vec<(usize, Vec<u8>)> = Vec::with_capacity(manifest.names.len());
    for (offset, length) in &manifest.names {
        let name = bytes.get(at..at + *length as usize).context("name table")?;
        names.push((*offset as usize, name.to_vec()));
        at += *length as usize;
    }
    ensure!(at == bytes.len(), "name table");
    // Literals that the runtime already has keep its canonical offsets,
    // including the installers' own; new data follows the runtime's.
    // Shared, so that forking the view for each unit does not copy them.
    module.data_offsets = Default::default();
    module.shared_data_offsets = vec![std::sync::Arc::new(names.iter().map(|(o, b)| (b.clone(), *o)).collect())];
    module.data_offset = manifest.data_end as usize;
    let mut translator = WasmTranslator::new(Interner::default(), module);
    translator.optimize_argument_forwarding = forwarding;
    // As in `backend::start_scripts_with_hook`.
    translator.localize_lexicals = forwarding;
    // ecmascript::install selects native async lowering for these programs.
    translator.native_async_locals = forwarding;
    translator.optimize_scalar_arguments = scalar;
    translator.legacy_timers = crate::web_global::direct_timers(variant, options);
    // Both full-body diagnostic views and signature-only views configure
    // installers as unit views. Immutable runtime data is already in manifest;
    // it must not be emitted again merely because the input retained a body.
    tarnik_ast::with_body_filter(baseline_body, || {
        crate::timings::time("install", || install(&mut translator, variant, options))
    })?;
    let data_end = manifest.data_end as usize;
    ensure!(
        translator.module.data.iter().all(|(offset, _)| *offset < data_end),
        "runtime installers added data the runtime lacks"
    );
    translator.module.data = names.into();
    translator.function_name_counters =
        manifest.counters.iter().map(|(name, count)| (name.clone(), *count)).collect();
    translator.tagged_template_namespace = unit_site_namespace(variant, options).into();
    translator.tagged_template_source = manifest.template_source;
    translator.tagged_template_site_count = manifest.template_sites;
    translator.new_sites = manifest.new_sites;
    // Fold the runtime's final configuration, not the pre-pass values.
    for global in manifest.globals.iter() {
        if let (Some(value), Some(local)) =
            (global.constant, translator.module.globals.get_mut(global.name))
        {
            if !local.mutable {
                local.init = vec![W::I32Const(value)];
            }
        }
    }
    strip_runtime_bodies(&mut translator.module);
    translator.module.freeze_functions();
    translator.module.globals.freeze();
    translator.functions.freeze();
    translator.function_name_counters.freeze();
    Ok(translator)
}


/// A compiled runtime unit and what is needed to compile units against it.
pub struct Runtime {
    pub variant: Variant,
    pub options: crate::JavascriptOptions,
    pub wasm: Vec<u8>,
    /// Shared with the process's other compiler threads' views.
    pub manifest: std::sync::Arc<Manifest>,
    baseline: std::cell::OnceCell<Box<WasmTranslator>>,
    release_after_native_view: std::cell::Cell<Option<fn() -> bool>>,
    shared_baseline: std::sync::Arc<std::sync::OnceLock<std::result::Result<RuntimeBaseline, String>>>,
    /// The baseline's globals, which a unit does not define again.
    baseline_globals: std::cell::OnceCell<HashSet<String>>,
    fingerprint: String,
    /// What each unit's passes look up in the runtime, computed when the
    /// first unit needs it.
    lookups: std::sync::Arc<Lookups>,
}

#[derive(Default)]
struct Lookups {
    script_entry: std::sync::OnceLock<Vec<u8>>,
    arities: std::sync::OnceLock<crate::numeric_locals::RuntimeArities>,
    code_entries: std::sync::OnceLock<crate::function_tables::RuntimeEntries>,
    names: std::sync::OnceLock<std::sync::Arc<tarnik_ast::DataOffsets>>,
    compact_names: std::sync::OnceLock<std::sync::Arc<runtime_names::Names>>,
    call_context: std::sync::OnceLock<BTreeSet<Box<str>>>,
}

impl Runtime {
    /// Data-only units need canonical names, not the native compiler's IR.
    /// A process shares the portable view on its first native request; each
    /// compiler thread restores its local instruction handles at most once.
    fn baseline(&self) -> Result<&WasmTranslator> {
        if let Some(baseline) = self.baseline.get() { return Ok(baseline.as_ref()); }
        let mut own = None;
        let shared = self.shared_baseline.get_or_init(|| {
            let mut baseline = crate::timings::time("runtime view", || unit_baseline(self.variant, self.options, &self.manifest))
                .map_err(|error| format!("{error:#}"))?;
            if let (Some(names), Some(offsets)) = (self.lookups.names.get(), baseline.module.shared_data_offsets.first_mut()) {
                *offsets = names.clone();
            }
            let fingerprint = crate::timings::time("runtime fingerprint", || fingerprint(&baseline.module));
            if fingerprint != self.manifest.fingerprint { return Err("runtime baseline does not match its manifest".into()); }
            let shared = RuntimeBaseline::new(&baseline);
            own = Some(baseline);
            Ok(shared)
        });
        let shared = shared.as_ref().map_err(|error| anyhow::anyhow!("{error}"))?;
        let baseline = own.unwrap_or_else(|| shared.restore(self.variant, self.options, &self.manifest));
        let _ = self.baseline.set(Box::new(baseline));
        crate::load_timings::mark("native compiler view");
        if let Some(release) = self.release_after_native_view.take() {
            crate::timings::time("release unused compiler pages", release);
            crate::load_timings::mark("compiler reclaimed");
        }
        Ok(self.baseline.get().unwrap().as_ref())
    }

    /// Request an allocator release callback on this compiler thread after
    /// preparation (e.g. `native_allocator::release_unused_memory`). Live buffers stay owned by
    /// their callers. A cold native view first reuses those pages, then releases
    /// the remainder; an already warm view releases immediately. For immediate
    /// idle/shutdown reclamation, call `native_allocator::release_unused_memory`.
    pub fn release_preparation_memory(&self, release: fn() -> bool) {
        if self.baseline.get().is_some() {
            crate::timings::time("release unused compiler pages", release);
        } else {
            self.release_after_native_view.set(Some(release));
        }
    }

    fn baseline_globals(&self) -> Result<&HashSet<String>> {
        let baseline = self.baseline()?;
        Ok(self.baseline_globals.get_or_init(|| baseline.module.globals.keys().cloned().collect()))
    }

    fn compact_names(&self) -> Result<std::sync::Arc<dyn tarnik_ast::SharedDataLookup>> {
        // A native view has already paid for the general owned dictionary.
        // Reuse it for later direct/eval preparation rather than building or
        // searching a second index on that path.
        if let Some(names) = self.baseline.get().and_then(|baseline| baseline.module.shared_data_offsets.first()) {
            return Ok(names.clone());
        }
        if let Some(names) = self.lookups.compact_names.get() { return Ok(names.clone()); }
        let names = std::sync::Arc::new(runtime_names::Names::new(self.manifest.clone())?);
        Ok(self.lookups.compact_names.get_or_init(|| names).clone())
    }

    #[cfg(test)]
    fn names(&self) -> Result<std::sync::Arc<tarnik_ast::DataOffsets>> {
        if let Some(names) = self.lookups.names.get() { return Ok(names.clone()); }
        if let Some(names) = self.baseline.get().and_then(|baseline| baseline.module.shared_data_offsets.first()) {
            let _ = self.lookups.names.set(names.clone());
            return Ok(self.lookups.names.get().unwrap().clone());
        }
        let bytes = unhex(&self.manifest.name_bytes)?;
        let mut at = 0usize;
        let mut names = tarnik_ast::DataOffsets::with_capacity_and_hasher(self.manifest.names.len(), Default::default());
        for &(offset, length) in &self.manifest.names {
            let end = at.checked_add(length as usize).context("runtime name table overflow")?;
            names.insert(bytes.get(at..end).context("runtime name table")?.to_vec(), offset as usize);
            at = end;
        }
        ensure!(at == bytes.len(), "runtime name table");
        let names = std::sync::Arc::new(names);
        let _ = self.lookups.names.set(names);
        Ok(self.lookups.names.get().unwrap().clone())
    }

    pub(crate) fn place_eval_expression(&self, body: crate::tier0::Body,
        start: u32, names_key: (u64, u64), names: &[(u32, Vec<u8>)],
    ) -> Result<crate::tier0::expressions::Unit> {
        // Expressions need only canonical names and data, not a cloned view
        // of the runtime's functions, types, globals or compiler state.
        let mut module = WatModule::new();
        module.shared_data_offsets.push(store_names(names_key, names));
        module.data_offset = start as usize;
        let names = self.compact_names()?;
        crate::tier0::expressions::place(body, &mut module, start,
            |bytes| tarnik_ast::SharedDataLookup::offset(&*names, bytes))
    }
    /// The manifest's call-context names, as the set `call_protocol::mark`
    /// takes: built once per runtime on its first unit compile, not per unit.
    fn call_context(&self) -> &BTreeSet<Box<str>> {
        self.lookups.call_context.get_or_init(|| self.manifest.call_context.lines().map(Box::from).collect())
    }
    fn arities(&self) -> Result<&crate::numeric_locals::RuntimeArities> {
        let baseline = self.baseline()?;
        Ok(self.lookups.arities.get_or_init(|| crate::numeric_locals::RuntimeArities::new(&baseline.module)))
    }

    pub(crate) fn code_entries(&self) -> Result<&crate::function_tables::RuntimeEntries> {
        if let Some(entries) = self.lookups.code_entries.get() {
            return Ok(entries);
        }
        let functions = &self.manifest.tables.get("$fs_js_code_table").context("runtime code table")?.functions;
        // The unit template predates scalar lowering. Only the final runtime
        // manifest knows which built-ins have an exported scalar entry.
        let entries = crate::function_tables::RuntimeEntries::new(functions.iter(), |name| {
            self.manifest.functions.get(&format!("$fs_scalar_body_{name}")).is_some()
        })?;
        Ok(self.lookups.code_entries.get_or_init(|| entries))
    }
}

impl Runtime {
    /// Build the runtime unit with every pass. Like `compile`, this needs a
    /// compiler thread's large stack.
    pub fn build(variant: Variant, options: crate::JavascriptOptions) -> Result<Self> {
        Self::from_baseline(baseline(variant, options)?, variant, options)
    }

    fn from_baseline(translator: WasmTranslator, variant: Variant, options: crate::JavascriptOptions) -> Result<Self> {
        Self::from_baseline_with_state(translator, variant, options, &mut Default::default())
    }

    fn from_baseline_with_state(
        translator: WasmTranslator,
        variant: Variant,
        options: crate::JavascriptOptions,
        state: &mut crate::backend::RuntimeState,
    ) -> Result<Self> {
        // Prelude closures are reached through Function references/code tables.
        // Script units never import their generated Wasm bodies by name.
        let private: HashSet<String> = translator.translated_functions.iter()
            .map(|name| name.trim_start_matches('$').to_string()).collect();
        let mut manifest = None;
        let artifact = crate::backend::finish_with_partition(
            translator,
            options,
            crate::backend::Partition::Runtime(state),
            |module| {
                manifest = Some(describe(module, variant, options, &private)?);
                runtime_layout::pack(module);
                Ok(())
            },
        )?;
        let mut artifact = artifact;
        if variant == Variant::Browser {
            let key = &crate::browser::typed::config().key;
            if !key.is_empty() {
                artifact.wasm = crate::script_sources::custom_section(artifact.wasm, "offscript.page-host", key.as_bytes());
            }
        }
        // Units only call these exports, except those that the runtime itself
        // references. The others can then omit their entry epoch check even if
        // they make indirect calls, as every function an indirect call enters
        // has one (docs/epoch-checks.md).
        artifact.wasm = crate::script_sources::custom_section(artifact.wasm, "offscript.direct-exports.v1", &[]);
        let mut manifest = manifest.context("runtime manifest")?;
        let effects = wasmtime::Module::offscript_non_collecting_functions(&artifact.wasm).map_err(|error| anyhow::anyhow!("{error:#}"))?;
        let referenced = wasmtime::Module::offscript_referenced_functions(&artifact.wasm, effects.len()).map_err(|error| anyhow::anyhow!("{error:#}"))?;
        let mut imported = 0;
        for payload in wasmparser::Parser::new(0).parse_all(&artifact.wasm) {
            match payload? {
                wasmparser::Payload::ImportSection(imports) => {
                    for import in imports.into_imports() {
                        imported += u32::from(matches!(import?.ty, wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)));
                    }
                }
                wasmparser::Payload::ExportSection(exports) => {
                    for export in exports {
                        let export = export?;
                        let Some(name) = export.name.strip_prefix("func/").filter(|_| export.kind == wasmparser::ExternalKind::Func) else { continue };
                        if effects.get(export.index as usize) == Some(&true) {
                            manifest.non_collecting.insert(format!("${name}"));
                        }
                        if export.index < imported {
                            manifest.host_functions.insert(format!("${name}"));
                        }
                        if referenced.get(export.index as usize) == Some(&true) {
                            manifest.referenced.insert(format!("${name}"));
                        }
                    }
                }
                _ => {}
            }
        }
        dump("runtime", &artifact.wat);
        manifest.id = format!("{:016x}", fnv(&artifact.wasm));
        manifest.wasm_check = wasm_check(&artifact.wasm);
        manifest.names = state
            .names
            .iter()
            .map(|(offset, bytes)| Ok((u32::try_from(*offset)?, u32::try_from(bytes.len())?)))
            .collect::<Result<_>>()?;
        manifest.name_bytes = state.names.iter().map(|(_, bytes)| hex(bytes)).collect::<String>().into();
        manifest.counters = std::mem::take(&mut state.counters).into_iter().collect();
        manifest.template_source = state.template_source;
        manifest.template_sites = state.template_sites;
        manifest.new_sites = state.new_sites;
        let baseline = unit_baseline(variant, options, &manifest)?;
        let fingerprint = fingerprint(&baseline.module);
        manifest.fingerprint = fingerprint.clone();
        manifest.entry = baseline.module.get_function("outer_init").and_then(entry_recipe::EntryRecipe::capture);
        Ok(Self {
            variant,
            options,
            wasm: artifact.wasm,
            manifest: std::sync::Arc::new(manifest),
            baseline_globals: Default::default(),
            shared_baseline: Default::default(),
            baseline: std::cell::OnceCell::from(Box::new(baseline)),
            release_after_native_view: Default::default(),
            fingerprint,
            lookups: Default::default(),
        })
    }

    /// Compile scripts as one unit against this runtime. `hook` runs before
    /// each script with its index, as in `backend::start_scripts_with_hook`.
    pub fn compile(
        &self,
        sources: &[&str],
        hook: impl FnMut(&mut WasmTranslator, usize),
    ) -> Result<crate::Artifact> {
        let lazy = if crate::lazy::forced() { Some(crate::lazy::LazyOptions::from_env()?) } else { None };
        compile_unit(self, sources, hook, false, lazy.as_ref(), false, None)
    }

    /// `compile`, with functions that need not run at load compiled on
    /// their first call (lazy.rs).
    pub fn compile_lazy_program(&self, sources: &[&str], lazy: &crate::lazy::LazyOptions) -> Result<crate::Artifact> {
        compile_unit(self, sources, |_, _| {}, false, Some(lazy), true, None)
    }

    /// A page unit: `scripts` in document order, each with its own top-level
    /// function and entry (`PAGE_SCRIPT`), so a host runs them one at a time
    /// and can run inline scripts between them.
    pub fn compile_page_lazy(&self, scripts: &[&str], lazy: &crate::lazy::LazyOptions) -> Result<crate::Artifact> {
        let mut sources = scripts.to_vec();
        sources.push("__fsDrain();");
        compile_unit(self, &sources, |_, _| {}, true, Some(lazy), true, None)
    }

    pub fn compile_page(&self, scripts: &[&str]) -> Result<crate::Artifact> {
        let mut sources = scripts.to_vec();
        // The microtask checkpoint after each script.
        sources.push("__fsDrain();");
        compile_unit(self, &sources, |_, _| {}, true, None, true, None)
    }
}

/// A page unit's exports. `PAGE_START` links the unit and starts the runtime;
/// `PAGE_SCRIPT(k) -> i32` runs script k and then a microtask checkpoint,
/// reporting an uncaught exception as `run` reports one and returning 1 (the
/// next script still runs, as in a browser); `PAGE_FINISH` runs the event
/// loop. `PAGE_SCRIPTS` is the number of scripts and `PAGE_FAILURES` counts
/// the scripts that threw. `wasi:cli/run` does all of it in order.
pub const PAGE_START: &str = "offscript.page.start";
pub const PAGE_SCRIPT: &str = "offscript.page.script";
pub const PAGE_FINISH: &str = "offscript.page.finish";
pub const PAGE_SCRIPTS: &str = "offscript.page.scripts";
pub const PAGE_FAILURES: &str = "offscript.page.failures";
/// `PAGE_INLINE(offset, length) -> i32` runs an inline script whose `length`
/// UTF-16 code units the host wrote at `offset` (memory it grew for them,
/// past every unit's data): it is compiled now, against the running store,
/// as a dynamic unit (not cached), then a microtask checkpoint runs; reported
/// and counted as `PAGE_SCRIPT`.
pub const PAGE_INLINE: &str = "offscript.page.inline";
/// `PAGE_LINKED(entry) -> i32` runs a linked script unit's entry
/// (`dynamic::link_script_unit`), then a checkpoint; reported and counted as
/// `PAGE_SCRIPT`.
pub const PAGE_LINKED: &str = "offscript.page.linked";

/// Runs `source` as an inline script of the page whose unit is `page`,
/// between its scripts (`PAGE_INLINE`). Returns whether it threw.
pub(crate) fn run_inline_script(
    store: &mut wasmtime::Store<crate::host::Host>,
    runtime: &wasmtime::Instance,
    page: &wasmtime::Instance,
    source: &str,
) -> wasmtime::Result<bool> {
    let memory = runtime
        .get_cached_memory(&mut *store, export_key!("memory"))
        .ok_or_else(|| wasmtime::format_err!("runtime memory"))?;
    let ascii = source.is_ascii();
    let units = if ascii { source.len() } else { source.encode_utf16().count() };
    let at = memory.data_size(&*store);
    memory.grow(&mut *store, (units as u64 * 2).div_ceil(65_536).max(1))?;
    // Encoded in place: no intermediate copy of the script.
    let text = &mut memory.data_mut(&mut *store)[at..at + units * 2];
    if ascii {
        for (&byte, bytes) in source.as_bytes().iter().zip(text.chunks_exact_mut(2)) {
            bytes[0] = byte;
            bytes[1] = 0;
        }
    } else {
        for (unit, bytes) in source.encode_utf16().zip(text.chunks_exact_mut(2)) {
            bytes.copy_from_slice(&unit.to_le_bytes());
        }
    }
    let inline = page.get_cached_typed_func::<(i32, i32), i32>(&mut *store, export_key!(PAGE_INLINE))?;
    let length = i32::try_from(units).map_err(|_| wasmtime::format_err!("inline script too long"))?;
    Ok(inline.call(&mut *store, (i32::try_from(at)?, length))? != 0)
}

/// Export every function, global, tag and table under a namespaced name and
/// record the interface units import.
fn describe(
    module: &mut WatModule,
    variant: Variant,
    options: crate::JavascriptOptions,
    private: &HashSet<String>,
) -> Result<Manifest> {
    // Runtime-internal property and parser probes have no ref.func users.
    // An export or declarative element would allocate a VMFuncRef in every
    // Store even if no run-time name were ever admitted.
    module.direct_only = &[
        "fs_admit_property_name", "fs_admission_eligible", "fs_admission_repeat", "fs_sample_compact_record",
        "fs_record_dictionary_miss", "fs_dictionary_add_key", "fs_dictionary_length_bits",
        "fs_note_local_name", "fs_dictionary_may_hold",
        "fs_own_string_entry", "fs_interner_bucket", "fs_remove_interner_row",
        "fs_interner_find", "fs_interner_entry_equals", "fs_interner_reindex", "fs_interner_index_insert",
        // Only fs_json_parse and its public facades invoke the parser.
        // Member scanning, staging and recursive construction are direct
        // calls within that runtime, including reviver source tracking.
        "fs_json_member_key", "fs_json_define_members", "fs_json_define_large",
        "fs_json_unit", "fs_json_release", "fs_json_hex", "fs_json_fail", "fs_json_skip",
        "fs_json_push", "fs_json_push_member", "fs_json_grow", "fs_json_grow_members",
        "fs_json_grow_nodes", "fs_json_run_end", "fs_json_escape", "fs_json_escaped",
        "fs_json_string", "fs_json_matches", "fs_json_matches_offset", "fs_json_cache_known", "fs_json_pow10", "fs_json_number",
        "fs_json_token", "fs_json_word", "fs_json_tracked", "fs_json_value", "fs_json_array",
        "fs_json_object", "fs_json_run",
    ];
    // Units append to the code tables.
    module.growable_tables = true;
    let mut tables: BTreeMap<_, _> = module
        .function_tables
        .iter()
        .map(|(name, table)| {
            (
                name.to_string(),
                Table {
                    signature: table.signature.to_string(),
                    functions: table.functions.iter().map(|name| name.as_str()).collect(),
                },
            )
        })
        .collect();
    for (name, (initial, _)) in &module.reference_tables {
        tables.insert(name.to_string(), Table { signature: "any".into(), functions: std::iter::repeat_n("", *initial as usize).collect() });
    }
    let mut start = WatFunction::new("fs_runtime_start");
    start.add_instructions(vec![
        W::global_get("$fs_intrinsic_registry_ready"),
        W::r#if(vec![W::Return], None),
        W::call("$install_globals"),
    ]);
    if options.http_guest {
        start.add_instruction(W::call("$fs_http_install"));
    }
    start.add_instructions(vec![
        W::i32_const(1),
        W::global_set("$fs_intrinsic_registry_ready"),
        W::call("$init"),
        // The preludes' constructors of the first realm (src/realms.rs).
        W::call("$fs_register_js_intrinsics"),
    ]);
    module.add_function(start);
    let mut functions = BTreeMap::new();
    for function in module.functions() {
        let name = format!("${}", function.name);
        functions.insert(
            name,
            Entity {
                import: function_import(function),
                hash: fnv(function.to_string().as_bytes()),
                constant: None,
            },
        );
    }
    for (_, _, ty) in &module.imports {
        if let T::Func {
            name: Some(name),
            signature,
        } = ty
        {
            let mut import = format!("(func {name}");
            for (_, ty) in &signature.params {
                let _ = write!(import, " (param {ty})");
            }
            if let Some(ty) = &signature.result {
                let _ = write!(import, " (result {ty})");
            }
            import.push(')');
            functions.insert(
                name.to_string(),
                Entity {
                    hash: fnv(import.as_bytes()),
                    import,
                    constant: None,
                },
            );
        }
    }
    let mut globals = BTreeMap::new();
    for global in module.globals.values() {
        let constant = match global.init.as_slice() {
            [W::I32Const(value)] if !global.mutable => Some(*value),
            _ => None,
        };
        globals.insert(
            global.name.to_string(),
            Entity {
                import: format!("(global {} {})", global.name, global_type(global)),
                hash: fnv(global_text(global).as_bytes()),
                constant,
            },
        );
    }
    let exports: Vec<_> = functions
        .keys()
        // Codec functions are internal to the runtime. JavaScript entrypoints
        // are captured by ref.func when installed; units never import these
        // kernels. Keeping them private avoids host-entry trampolines and
        // export bookkeeping for these guest-only functions.
        .filter(|name| {
            let plain = name.trim_start_matches('$');
            !private.contains(plain)
                // Dictionary implementation details. Units import the public
                // slot lookups, never these internal probes.
                && !matches!(plain, "fs_late_property_slot" | "fs_local_alias")
                && !module.direct_only.contains(&plain)
                && !plain.strip_prefix("fs_scalar_body_").is_some_and(|body| private.contains(body))
                && !name.starts_with("$fs_codec_") && !name.starts_with("$fs_scalar_body_fs_codec_")
                && !name.starts_with("$fs_web_") && !name.starts_with("$fs_scalar_body_fs_web_") && name.as_str()!="$fs_engine_load"
                // __es facade entries are captured by ref.func by installers,
                // including Streams' private native primitives. Units use the
                // ordinary callable/code-table path and never name these.
                && !name.starts_with("$bp_typed_")
                && !name.starts_with("$fs_es_") && !name.starts_with("$fs_scalar_body_fs_es_")
        })
        .map(|name| (format!("func/{}", &name[1..]), "func", name.clone()))
        .chain(
            globals
                .keys()
                // Web kernels own this state; units invoke them through the
                // captured facades, never through named global imports. Keep
                // diagnostics only in library-test builds. Prelude new-site
                // caches are private too: units begin at manifest.new_sites
                // and allocate their own distinct cache globals.
                .filter(|name| name.as_str() != "$fs_admission_sample" && !name.starts_with("$fs_constant_number_")
                    && !name.starts_with("$fs_constant_string_")
                    && !name.starts_with("$fs_new_site_module_")
                    && (cfg!(test) || name.as_str()=="$fs_web_asm_realm_state" || !name.starts_with("$fs_web_") && !name.starts_with("$fs_codec_")))
                .map(|name| (format!("global/{}", &name[1..]), "global", name.clone())),
        )
        .chain(
            module
                .tags
                .keys()
                .map(|name| (format!("tag/{}", &name[1..]), "tag", name.to_string())),
        )
        .chain(
            tables
                .keys()
                .map(|name| (format!("table/{}", &name[1..]), "table", name.clone())),
        )
        .collect();
    for (export, kind, name) in exports {
        module.add_export(export, kind, name);
    }
    // A manifest describes imports available to subsequent units. Private
    // prelude bodies and native facades are reached through the code tables,
    // never by a named import; retaining their descriptors only makes every
    // cached-runtime load decode and index unavailable functions.
    let exported: HashSet<&str> = module.exports.iter()
        .filter(|(_, kind, _)| kind == "func").map(|(_, _, target)| target.as_str()).collect();
    functions.retain(|name, _| exported.contains(name.as_str()));
    // Primitive caches are implementation storage, not imports. A unit's
    // literal pools can own equivalent immutable Number/String primitives;
    // sharing their host Global handles adds loading/linking work even for a
    // program that never reads a new runtime API.
    globals.retain(|name,_| !name.starts_with("$fs_constant_number_") && !name.starts_with("$fs_constant_string_"));
    let types = module
        .types
        .iter()
        .map(|definition| (type_names(definition), type_text(definition)))
        .collect();
    let data_end = module.data_offset.checked_add(3).context("data overflow")? & !3;
    let (call_observers, call_context) = crate::call_protocol::runtime_effects(module);
    Ok(Manifest {
        call_observers,
        call_context: call_context.into_iter().collect::<Vec<_>>().join("\n").into(),
        non_collecting: BTreeSet::new(),
        referenced: BTreeSet::new(),
        host_functions: BTreeSet::new(),
        version: VERSION,
        entry: None,
        variant: variant.name().into(),
        options: option_bits(options),
        fingerprint: String::new(),
        counters: BTreeMap::new(),
        template_source: 0,
        template_sites: 0,
        new_sites: 0,
        id: String::new(),
        wasm_check: 0,
        types,
        tables,
        functions: Entities::new(functions)?,
        globals: Entities::new(globals)?,
        tags: module
            .tags
            .iter()
            .map(|(name, ty)| (name.to_string(), ty.to_string()))
            .collect(),
        names: Vec::new(),
        name_bytes: String::new().into(),
        data_end: u32::try_from(data_end)?,
        memory_pages: u32::try_from(module.memories[tarnik_ast::NameText::new("$memory")].0)?,
    })
}

/// Runtime functions whose bodies unit passes read; every other runtime body
/// is dropped from the unit's view, so no pass can rewrite shared code.
const READ_BODIES: &[&str] = &[
    "outer_init",
    // Contracts the passes check before relying on them.
    "new_number",
    "new_static_string",
    "fs_call_explicit",
    "ToInt32",
    "fs_number_int32",
    "add",
    "sub",
    "mul",
    "div",
    "mod_op",
    "fs_bitwise",
    "fs_bit_and",
    "fs_bit_or",
    "fs_bit_xor",
    "fs_bit_shl",
    "fs_bit_shr",
    "fs_bit_ushr",
    "fs_bit_not",
];

/// A unit's view of the runtime holds only what the passes read: function
/// signatures, and bodies for `READ_BODIES`. The baseline drops the rest once,
/// so forking a unit copies no runtime code or locals.
fn strip_runtime_bodies(module: &mut WatModule) {
    for function in module.all_functions_mut() {
        if !READ_BODIES.contains(&function.name.as_str()) {
            function.set_body(Vec::new());
            function.locals.clear();
            function.locals_counters.clear();
        }
    }
}

/// Give the unit private copies of the bodies its passes read, so no pass
/// can rewrite the baseline's.
fn detach_runtime_bodies(module: &mut WatModule) {
    for name in READ_BODIES {
        if let Some(function) = module.get_function_mut(name) {
            let body = crate::call_arguments::detach(&function.body.borrow());
            function.set_body(body);
        }
    }
}

/// The stripped runtime bodies are shared with the baseline; a pass that
/// wrote into one would change later units' view of the runtime.
fn check_runtime_bodies(module: &WatModule) -> Result<()> {
    // Nearly every frozen body is empty: check that first.
    for function in module.all_functions() {
        ensure!(
            function.body.borrow().is_empty()
                || READ_BODIES.contains(&function.name.as_str())
                || !module.is_frozen(&function.name),
            "a unit pass rewrote runtime function {}",
            function.name
        );
    }
    Ok(())
}

fn compile_unit(
    runtime: &Runtime,
    sources: &[&str],
    mut hook: impl FnMut(&mut WasmTranslator, usize),
    page: bool,
    lazy: Option<&crate::lazy::LazyOptions>,
    minimal: bool,
    hints: Option<&crate::TypeHints>,
) -> Result<crate::Artifact> {
    // An internal empty page bootstrap must not overwrite the user's table.
    if let Some(path) = std::env::var_os("OFFSCRIPT_PROBE_FUNCTIONS")
        .filter(|_| !page || sources.len() > 1) {
        // Preserve the descriptor contract without copying an unused profile
        // or eager-function set: every function stays eager in probe mode.
        let eager = lazy.map(|_| crate::lazy::LazyOptions {
            eager_prefix: sources.len(), ..Default::default()
        });
        return compile_oxc_unit(runtime, sources, &mut hook, page, eager.as_ref(), Some(&path), hints);
    }
    if let Some(policy) = lazy {
        if let Some(artifact) = compile_direct_program(runtime, sources, policy, page, &mut hook, minimal)? { return Ok(artifact); }
    }
    ensure!(!lazy.is_some_and(|policy| policy.tier_threshold.is_some_and(|t| t != 0)), "tiered script preparation attempted native frontend");
    ensure!(runtime.manifest.version == VERSION && runtime.manifest.fingerprint == runtime.fingerprint,
        "stale runtime manifest");
    compile_oxc_unit(runtime, sources, &mut hook, page, lazy, None, hints)
}

/// Eager and ordinary lazy units need no compatibility AST. Retain checked oxc syntax only until
/// lowering completes; layout collection borrows that same syntax first.
fn compile_oxc_unit(runtime: &Runtime, sources: &[&str], hook: &mut impl FnMut(&mut WasmTranslator, usize),
    page: bool, policy: Option<&crate::lazy::LazyOptions>, probe: Option<&std::ffi::OsStr>,
    hints: Option<&crate::TypeHints>) -> Result<crate::Artifact> {
    let arena = oxc_allocator::Allocator::default();
    let mut scripts = Vec::with_capacity(sources.len());
    for source in sources {
        let script = crate::oxc_native::Script::prepare_tracked(&arena, source, policy.is_some())?
            .ok_or_else(|| anyhow::anyhow!("unsupported oxc unit script syntax"))?;
        scripts.push(script);
    }
    if let Some(path) = probe {
        crate::function_probe::instrument(&mut scripts, &arena, path)?;
    }
    let mut translator = crate::timings::time("fork runtime view", || -> Result<_> {
        Ok(runtime.baseline()?.fork_unit(Interner::default()))
    })?;
    translator.web_features=scripts.iter().fold(0,|mask,script|mask | crate::web_platform::call_hint_names(&script.program));
    translator.direct_eval = true;
    translator.oxc_eager_metadata = Some(crate::oxc_native::eager_metadata);
    detach_runtime_bodies(&mut translator.module);
    let mut selection = crate::lazy::Selection::default();
    let mut native = Vec::new();
    let mut facts = Vec::new();
    let mut identities = Vec::new();
    if let Some(policy) = policy {
        for (index, (source, script)) in sources.iter().zip(&mut scripts).enumerate() {
            let identity = script.source_identity();
            identities.push(Some(identity));
            native.push(crate::lazy::oxc::select(&script.program, &script.catalog, source, index,
                identity, policy, &mut translator.interner, &mut selection));
            let nested = *selection.nested.last().expect("script lazy facts");
            facts.push((nested && !script.catalog.bindings.iter().any(|binding| script.catalog.name(binding.name) == "undefined"), nested));
            if let Some(names) = script.static_names.take() {
                names.for_each(|units, _| {
                    let name = translator.interner.get_or_intern(units);
                    translator.add_identifier_symbol(name);
                });
            }
        }
    }
    let mut native = native.into_iter();
    // Ordinary lazy units already placed their canonical-name prefix above.
    // Preserve their existing no-follow boundary for memory layout hints.
    if policy.is_none() && crate::layout::active() {
        let manifest = &runtime.manifest;
        let table_base = manifest.tables.get("$fs_js_code_table").map_or(0, |table| table.functions.len());
        if let Some(hints) = crate::layout::begin_oxc_unit(&manifest.id, option_bits(runtime.options), table_base,
            manifest.data_end as usize, sources.iter().copied().zip(scripts.iter().map(|s| &s.program))) {
            translator.module.data_hints = Some(hints.strings);
            translator.module.raw_hints = Some(hints.raw);
            translator.module.data_offset = translator.module.data_offset.max(hints.start);
        }
    }
    crate::timings::time("lower", || -> Result<()> {
        for (index, mut script) in scripts.into_iter().enumerate() {
            hook(&mut translator, index);
            translator.lazy_script = index as u32;
            translator.oxc_lazy_candidates = native.next().unwrap_or_default();
            if let Some(hints) = hints.filter(|_| index == 0) {
                translator.function_hints = crate::type_hints::attach_oxc(&script.program, hints);
            }
            script.translate(&mut translator, &arena)?;
            translator.function_hints.clear();
            translator.oxc_lazy_candidates = HashMap::new();
            if page {
                ensure!(translator.function_stack.len() == 1, "unbalanced top level");
                translator.exit_function();
                translator.module.rename_function("init", &format!("{}{index}", crate::backend::SCRIPT_PREFIX))?;
                translator.function_stack.push(WatFunction::new("init"));
            }
        }
        Ok(())
    })?;
    drop(arena);
    let lazy = policy.map(|options| LazyUnit { selection, module: false, scripts: facts, shown: None, options, identities });
    finish_unit(translator, runtime, runtime.baseline_globals()?, page.then(|| sources.len() - 1), lazy, sources, None, false)
}

struct DirectProgram {
    minimal: bool,
    directory: usize,
    threshold: u32,
    program: std::sync::Arc<crate::lazy::Program>,
}

/// Initial/page units share the same catalog-to-data preparation as later
/// classic scripts. Only their small entry functions need native encoding.
fn compile_direct_program(runtime: &Runtime, sources: &[&str], policy: &crate::lazy::LazyOptions,
    page: bool,
    hook: &mut impl FnMut(&mut WasmTranslator, usize),
    minimal: bool,
) -> Result<Option<crate::Artifact>> {
    let Some(threshold) = policy.tier_threshold.filter(|&t| t != 0) else { return Ok(None) };

    let mut prepared = Vec::with_capacity(sources.len());
    for source in sources {
        let Some(script) = crate::tier0::direct::prepare(source, crate::web_global::legacy_timers(runtime.variant, runtime.options))? else { return Ok(None) };
        prepared.push(script);
    }
    let mut translator = if minimal {
        let mut module = WatModule::new();
        module.shared_data_lookups.push(runtime.compact_names()?);
        module.data_offset = runtime.manifest.data_end as usize;
        let entry = match &runtime.manifest.entry {
            Some(entry) => entry.restore(),
            None => runtime.baseline()?.module.get_function("outer_init").context("script entry")?.clone(),
        };
        module.add_function(entry);
        module.freeze_functions();
        WasmTranslator::new(Interner::default(), module)
    } else {
        let mut translator = runtime.baseline()?.fork_unit(Interner::default());
        detach_runtime_bodies(&mut translator.module);
        translator
    };
    translator.module.unit_lazy_sites = Some(Vec::new());
    let mut functions = Vec::new();
    let mut free = Vec::new();
    let mut scripts = Vec::with_capacity(sources.len());
    let mut directory = Vec::new();
    let mut roots = Vec::with_capacity(sources.len());
    let mut contexts = Vec::new();
    for (index, (source, prepared)) in sources.iter().zip(prepared).enumerate() {
        let identity = jawsm::script_identity(source);
        let Some(mut emitted) = crate::tier0::direct::emit(prepared, &mut translator, source, identity,
            threshold, u32::try_from(functions.len())?, index as u32)? else { return Ok(None) };
        let words = translator.module.data.iter().find(|(at, _)| *at == emitted.directory).context("direct directory")?;
        directory.extend_from_slice(&words.1[..emitted.count * 4]);
        for function in &mut emitted.functions {
            function.candidate.script = index as u32;
            function.free.0 += u32::try_from(free.len())?;
        }
        contexts.extend(emitted.contexts);
        functions.extend(emitted.functions); free.extend(emitted.free);
        crate::script_sources::register_identified(identity, source);
        scripts.push(crate::lazy::ProgramScript { module: false, text: crate::script_sources::retain(identity).context("direct source")?,
            identity, undefined_constant: emitted.undefined_constant, nested: emitted.global_names });
        roots.push(emitted.root);
    }
    for (index, root) in roots.into_iter().enumerate() {
        hook(&mut translator, index);
        translator.function_stack.last_mut().context("direct init")?.add_instructions(vec![
            W::i32_const(root as i32), W::call("$fs_tier0_script_record"), W::Drop,
        ]);
        if page {
            translator.exit_function();
            translator.module.rename_function("init", &format!("{}{index}", crate::backend::SCRIPT_PREFIX))?;
            translator.function_stack.push(WatFunction::new("init"));
        }
    }
    translator.module.data_offset = (translator.module.data_offset + 3) & !3;
    let at = translator.module.add_raw_data(directory);
    let batches = crate::lazy::preparation_batches(&mut functions, &contexts, policy, sources);
    let identity = lazy_identity(runtime.variant, sources, runtime.options, policy);
    let program = crate::lazy::Program { key: identity.key() as u64, scripts,
        tables: crate::lazy::Tables::Owned(crate::lazy::OwnedTables::new(functions, free, batches)),
        contexts: contexts.into_iter().collect(), coalesced: false, tiered: true,
        input_identity: Some(identity), native_digest: Default::default(), source_lifetime: Default::default(),
    };
    ensure!(program.matches_sources(sources), "direct source identity collision");
    let program = crate::lazy::register_verified(program).context("direct program identity collision")?;
    let no_globals = HashSet::new();
    finish_unit(translator, runtime, if minimal { &no_globals } else { runtime.baseline_globals()? }, page.then(|| sources.len() - 1), None,
        sources, Some(DirectProgram { minimal, directory: at, threshold, program }), false).map(Some)
}

/// What lazy compilation of a program unit carries from its translation to
/// its finish.
struct LazyUnit<'a> {
    selection: crate::lazy::Selection,
    module: bool,
    /// Per script: whether `undefined` reads are constant, whether it has a
    /// nested-name set.
    scripts: Vec<(bool, bool)>,
    shown: Option<((u64, u32), u32, u32)>,
    options: &'a crate::lazy::LazyOptions,
    identities: Vec<Option<(u64, u32)>>,
}

/// The passes of `backend::finish_with_partition`, over a unit's functions;
/// the runtime's installed helpers and tables are imported. Code tables are
/// lowered by `lower_tables`, after the caller adds its name tables. Also
/// returns the functions whose property reads and stores get site cells
/// (`lookups::place_read_sites`), which the caller places after its data.
fn unit_passes(
    chars: &mut crate::constant_strings::Delimiters,
    linked_names: &[(u32, Vec<u8>)],
    translator: &mut WasmTranslator,
    options: crate::JavascriptOptions,
    arities: &crate::numeric_locals::RuntimeArities,
    lazy: &crate::bindings::Lazy,
    setup: Option<(&[jawsm::lazy::LazyStub], &mut Vec<(u32, String)>, bool, bool)>,
    shared_runtime_bodies: bool,
) -> Result<(WatModule, Vec<String>, crate::lazy::Resolved, bool)> {
    translator.exit_function();
    let scope_type = T::r#ref("$Scope");
    for name in crate::backend::top_level(&translator.module) {
        let init = translator.module.get_function_mut(&name).context("unit init")?;
        init.add_local_exact("$scope", scope_type.clone());
        init.prepend_instructions(vec![
            W::global_get("$global_scope"),
            W::ref_cast(scope_type.clone()),
            W::local_set("$scope"),
        ]);
    }
    // The translator's module is not read again; the passes take it.
    let mut module = std::mem::take(&mut translator.module);
    crate::realms::specialize_templates(&mut module, true);
    use crate::timings::time;
    time("hoisting", || HoistingTransformer::new(&mut module).transform());
    if options.optimize_properties {
        time("construction", || {
            crate::construction::install(&mut module, &translator.translated_functions)
        });
    }
    let native_async = module.get_function("fs_http_async_start").is_some();
    let binding_phase = crate::timings::phase("lexical locals and bindings");
    let mut resolved = crate::lazy::Resolved::new();
    if options.optimize_bindings {
        let suspended = translator
            .async_functions
            .iter()
            .filter(|_| !native_async)
            .chain(&translator.generator_functions)
            .chain(&translator.async_generator_functions)
            .cloned()
            .collect();
        if crate::binding_report::enabled() {
            crate::binding_report::record_declarations(&mut module, &translator.translated_functions);
        }
        crate::lexical_locals::promote(
            &mut module,
            &translator.localized_lexicals,
            &translator.translated_functions,
            &suspended,
        );
        resolved = crate::bindings::optimize_lazy(&mut module, &translator.translated_functions, &suspended, lazy).1;
    }
    drop(binding_phase);
    let early_sources = setup.is_some();
    if let Some((stubs, patches, private, script_roots)) = setup {
        // Binding analysis still needs the complete native helper bodies.
        // Resolve their creation metadata now, then remove guarded setup
        // programs before the numeric, suspension and local pipelines walk it.
        let offsets = private.then(|| (std::mem::take(&mut module.data_offsets),
            std::mem::take(&mut module.shared_data_offsets), std::mem::take(&mut module.shared_data_lookups), module.data.len()));
        ensure!(time("early source descriptors", || jawsm::resolve_lazy_function_sources(&mut module, &translator.source_table)).map_err(anyhow::Error::msg)?, "tier0 early source descriptors exceed address space");
        if options.optimize_function_tables { time("early share lazy stubs", || crate::lazy::share_stubs(&mut module, stubs))?; }
        if let Some((offsets, shared, compact, first)) = offsets {
            module.data_offsets = offsets;
            module.shared_data_offsets = shared;
            module.shared_data_lookups = compact;
            for (offset, _) in module.data.iter().skip(first) { module.raw_data.insert(*offset); }
        }
        time("tier0 early setup", || crate::tier0::prepare_creators(&mut module, patches, &mut translator.tier0_creators, &mut translator.tier0_implicit_constructors, script_roots))?;
        // Missing-name lookup has a rename-compatible linear fallback. Never
        // feed removed helpers/stubs to each of the following native passes.
        let live: HashSet<_> = module.functions().into_iter().map(|f| f.name.as_str()).collect();
        translator.translated_functions.retain(|name| live.contains(name.as_str()));
        if script_record::recipe_only(&module) {
            time("check runtime bodies", || check_runtime_bodies(&module))?;
            return Ok((module, Vec::new(), resolved, early_sources));
        }
    }
    // The preceding binding/setup passes rewrite only unit definitions. Native
    // optimization can derive helpers sharing nested runtime instructions, so
    // it needs private bodies even before table lowering rewrites the runtime.
    if shared_runtime_bodies { detach_runtime_bodies(&mut module); }
    let suspending = crate::timings::phase("generators, async, await");
    GeneratorFunctionsTransformer::new(&mut module, translator).transform();
    let mut continuation_sites = Vec::new();
    if native_async {
        // Prove numeric locals before the coroutine split, so they become
        // f64 frame fields and continuations compute without boxing.
        if options.optimize_numbers {
            // Type hints apply to the typed entries of the main pass only.
            crate::numeric_locals::optimize(
                &mut module,
                &translator.async_functions,
                options.optimize_additions,
                &Default::default(),
                &Default::default(),
                Some(arities),
            )?;
        }
        continuation_sites = crate::ecmascript::async_lower::lower(&mut module, &translator.async_functions)?;
        translator.async_functions.clear();
    }
    AsyncFunctionsTransformer::new(&mut module, translator).transform();
    AwaitKeywordTransformer::new(&mut module).transform();
    drop(suspending);
    if options.optimize_bindings && crate::binding_report::enabled() {
        crate::binding_report::report(&mut module, &translator.translated_functions, true);
    }
    if options.optimize_numbers && options.optimize_call_arguments && options.optimize_function_tables
        && translator.web_features!=u64::MAX && translator.web_features & crate::web_platform::bit(crate::web_platform::Group::Wasm)!=0 {
        crate::wasm_import_entries::prepare(&mut module,&translator.translated_functions,options.optimize_additions,Some(arities))?;
    }
    let mut site_functions = translator.translated_functions.clone();
    if options.optimize_numbers {
        let (stats, typed) = time("numeric locals", || {
            crate::numeric_locals::optimize(
                &mut module,
                &translator.translated_functions,
                options.optimize_additions,
                &translator.translated_function_hints,
                &translator.strict_hinted_functions,
                Some(arities),
            )
        })?;
        if !translator.translated_function_hints.is_empty() && crate::load_timings::enabled() {
            crate::load_timings::note(&format!(
                "type hints: hinted_functions={} hinted_instructions={} typed_functions={} typed_calls={}",
                stats.hinted_functions, stats.hinted_instructions, stats.typed_functions, stats.typed_calls,
            ));
        }
        // Typed functions (docs/typescript-hints.md) are translated code too.
        site_functions.extend(typed.into_iter().map(|(_, entry, _)| entry.trim_start_matches('$').to_owned()));
        time("local numeric helpers", || crate::numeric_locals::localize(&mut module, options.optimize_strings));
    }
    site_functions.extend(continuation_sites);

    time("function local pipeline", || crate::function_pipeline::run(
        &mut module, options.optimize_empty_arguments, options.optimize_bindings))?;
    if options.optimize_constants {
        time("constant numbers", || crate::constant_numbers::pool(&mut module))?;
    }
    if options.optimize_strings {
        time("constant strings", || crate::constant_strings::install_recording(&mut module, chars, linked_names))?;
        time("string lengths", || crate::string_lengths::install(&mut module))?;
    }
    if options.optimize_lookups {
        // The runtime already has these names; this only checks that.
        time("small index names", || crate::lookups::small_index_names(&mut module))?;
    }
    time("check runtime bodies", || check_runtime_bodies(&module))?;
    if !options.optimize_lookups {
        site_functions.clear();
    }
    Ok((module, site_functions, resolved, early_sources))
}

/// Fold the runtime's configuration into the unit and give its JS functions
/// code-table indices from `base`, the tables' current length.
fn lower_tables(module: &mut WatModule, runtime: &Runtime, base: usize, native_wasm: bool) -> Result<()> {
    lower_tables_with_feedback(module, runtime, base, None, None, native_wasm, false, None).map(|_| ())
}

fn cleanup_unit(
    module: &mut WatModule,
    chars: &crate::constant_strings::Delimiters,
    runtime: &Runtime,
) -> Result<crate::late_cleanup::Stats> {
    // Browser and conformance runtimes may extend ordinary type checks.
    // Only use the stock script tags and its own installed code indices.
    let script = runtime.variant == Variant::Script && runtime.options.optimize_function_tables;
    let array = if script { runtime.code_entries()?.get("$Array_isArray") } else { None };
    let scalar_dispatch = runtime.manifest.globals.get(crate::call_arguments::FLIP).is_some();
    crate::late_cleanup::run_unit(module, chars, script, array, scalar_dispatch)
}

fn lower_tables_with_feedback(module: &mut WatModule, runtime: &Runtime, base: usize, feedback: Option<&crate::call_feedback::Bodies>, constructors: Option<&std::collections::BTreeSet<String>>, native_wasm: bool, whole_script: bool, specialization: Option<crate::speculative::Batch<'_>>) -> Result<crate::call_protocol::Stats> {
    let mut stats = crate::call_protocol::Stats::default();
    if script_record::recipe_only(module) { return Ok(stats); }
    use crate::timings::time;
    let options = runtime.options;
    time("configuration", || crate::lookups::specialize_configuration(module))?;
    if options.optimize_function_tables {
        time("function tables", || crate::function_tables::lower(module, Some((runtime.code_entries()?, base))))?;
        if options.optimize_call_arguments && module.get_function("fs_call_scalar").is_some() {
            time("scalar call arguments", || crate::call_arguments::lower(module, Some(base), None))?;
            if let Some(batch) = specialization {
                time("speculative tier", || batch.lower(module));
            }
        }
        if let Some(feedback) = feedback.filter(|_| !whole_script) {
            crate::call_feedback::external_entries(module, feedback);
        }
        crate::intrinsics::localize_strings(module, runtime.code_entries()?);
        crate::intrinsics::localize_object_calls(module, runtime.code_entries()?);
        // Reuse basic-block temporaries before direct-call fast paths add
        // conditional arms which make the same values appear cross-block.
        time("local slots before call protocol", || crate::local_slots::run(module));
        let helpers = runtime.manifest.functions.get("$fs_direct_target").is_some();
        // Built on the first unit compile and kept with the runtime's other
        // compile lookups. Warm cached units never compile, so they keep the
        // compact manifest text mapped without allocating this name set.
        let context = runtime.call_context();
        stats = time("call protocol", || crate::call_protocol::mark_with_feedback(module, Some(base), &runtime.manifest.call_observers, Some(context), helpers, None, feedback, constructors, native_wasm, whole_script))?;
        let code_entries = runtime.code_entries()?;
        let has_scalar_this = runtime.manifest.functions.get("$fs_call_scalar_this").is_some()
            && runtime.manifest.globals.get("$fs_scalar_code").is_some();
        time("function call lowering", || {
            crate::intrinsics::localize_function_calls(module, code_entries, has_scalar_this);
            crate::intrinsics::lower_array_callback_loops_unit(module, code_entries, base);
        });
        if !whole_script && feedback.is_none() {
            crate::spec_inline::inline_committed_direct_sites(
                module,
                None,
                &Default::default(),
                true,
            );
        }
    }
    crate::wasm_import_entries::scalar_bridges(module);
    Ok(stats)
}

/// Grow each code table the unit adds to and copy its functions in, after
/// checking that the tables are as long as the unit was compiled for.
fn table_link(module: &WatModule, bases: &BTreeMap<String, usize>) -> Result<String> {
    let mut link = String::new();
    for (name, table) in &module.function_tables {
        if table.functions.is_empty() {
            continue;
        }
        let base = bases.get(name.as_str()).context("unit table without runtime table")?;
        let base=if module.unit_table_base.is_some(){"global.get $fs_unit_table_base".to_owned()}else{format!("i32.const {base}")};
        let _ = write!(
            link,
            " table.size {name} {base} i32.ne if unreachable end
              ref.null {signature} i32.const {count} table.grow {name}
              i32.const -1 i32.eq if unreachable end
              {base} i32.const 0 i32.const {count} table.init {name} {elements}
              elem.drop {elements} ",
            signature = table.signature,
            count = table.functions.len(),
            elements = elements(name),
        );
    }
    Ok(link)
}

/// The Wasm names of the source-defined functions a unit created, with their
/// scripts and starts, for `wasm_names::locate_frames`, and `extra` ones (the
/// bodies a lazy batch installs). Lazy stubs are left out: a stub forwards
/// to its body, whose frame names the function.
fn frame_sites<'a>(
    translator: &'a jawsm::WasmTranslator,
    extra: impl Iterator<Item = (&'a str, ((u64, u32), u32))>,
) -> HashMap<&'a str, ((u64, u32), u32)> {
    let mut sites = translator.source_table.frame_sites();
    for stub in &translator.lazy_stubs {
        sites.remove(stub.function.as_str());
    }
    sites.extend(extra);
    sites
}

fn finish_unit(
    mut translator: WasmTranslator,
    runtime: &Runtime,
    baseline_globals: &HashSet<String>,
    page: Option<usize>,
    mut lazy: Option<LazyUnit<'_>>,
    sources: &[&str],
    direct: Option<DirectProgram>,
    native: bool,
) -> Result<crate::Artifact> {
    let manifest = &runtime.manifest;
    let options = runtime.options;
    let direct_mode = direct.is_some();
    let minimal = native || direct.as_ref().is_some_and(|direct| direct.minimal);
    let direct_policy = direct.as_ref().map(|d| d.threshold);
    let stubs = std::mem::take(&mut translator.lazy_stubs);
    let tier0_owners = crate::timings::time("tier0 owners", || lazy.as_ref().map_or_else(BTreeMap::new, |lazy| crate::tier0::owners(&mut translator, &stubs, &lazy.selection.tier0_bodies)));
    let mut tier0 = if let Some(direct) = &direct {
        Some((direct.directory, direct.program.functions(), Vec::new()))
    } else if let Some(lazy) = &mut lazy {
        if let Some(threshold) = lazy.options.tier_threshold {
            crate::timings::time("tier0 placement", || crate::tier0::place(&mut translator, &stubs, std::mem::take(&mut lazy.selection.tier0_bodies), threshold))?
        } else { None }
    } else { None };
    let lazy_bindings = crate::bindings::Lazy {
        stubs: stubs.iter().map(|stub| (stub.function.clone(), stub.free_ids.iter().copied().collect())).collect(),
        outer: BTreeMap::new(),
        tier0_owners,
    };
    let mut chars = crate::constant_strings::Delimiters::new();
    let (mut module, site_functions, resolved, early_sources) = if native {
        translator.exit_function();
        let mut module = std::mem::take(&mut translator.module);
        crate::realms::specialize_templates(&mut module, true);
        // Preserve the ordinary unit's entry and import/type ordering exactly.
        // Cranelift removes this unused local; changing the entry need not be
        // part of avoiding the general compiler view.
        let scope_type = T::r#ref("$Scope");
        let init = module.get_function_mut("init").context("native unit init")?;
        init.add_local_exact("$scope", scope_type.clone());
        init.prepend_instructions(vec![
            W::global_get("$global_scope"),
            // The runtime import is already (ref null $Scope); the general
            // unit's type-aware cleanup reduces its cast to this assertion.
            W::RefAsNonNull,
            W::local_set("$scope"),
        ]);
        crate::native_runtime::unit_passes(&mut module, options)?;
        (module, Vec::new(), crate::lazy::Resolved::new(), false)
    } else if direct_mode && translator.translated_functions.is_empty() {
        translator.exit_function();
        // Match the runtime's cached-length String layout. There are only
        // entry calls here; no source function IR exists to transform.
        if options.optimize_strings && !translator.module.types.is_empty() { crate::string_lengths::install(&mut translator.module)?; }
        (std::mem::take(&mut translator.module), Vec::new(), crate::lazy::Resolved::new(), true)
    } else {
        let _passes = crate::timings::phase("passes");
        let setup = tier0.as_mut().map(|(_, _, patches)| (stubs.as_slice(), patches, false, true));
        unit_passes(&mut chars, &[], &mut translator, options, runtime.arities()?, &lazy_bindings, setup, false)?
    };
    let layout = crate::layout::active() && lazy.is_none();
    if layout {
        let runtime_types: HashSet<&str> = manifest.types.iter().flat_map(|(names, _)| names.iter().map(String::as_str)).collect();
        let unit_types: HashSet<String> = module
            .types
            .iter()
            .flat_map(type_names)
            .filter(|name| !runtime_types.contains(name.as_str()))
            .collect();
        crate::timings::time("layout identities", || crate::layout::identify(&module, &unit_types));
    }
    let tables = crate::timings::phase("names, sources, tables");
    let data_start = manifest.data_end as usize;
    // Raw data (a large literal's encoding) is not a name.
    // Borrow the original segments until both tables are constructed. Keeping
    // every name's bytes in a second Vec through all later passes copied and
    // retained the whole unit's UTF-16 data just to keep a count.
    let (table, mut index_bytes, name_count, deferred_index) = {
        let names = module.data.iter()
            .filter(|(offset, _)| *offset >= data_start && module.is_name(*offset));
        let name_count = names.clone().count();
        if layout {
            let raw = module.data.iter()
                .filter(|(offset, _)| *offset >= data_start && !module.is_name(*offset))
                .map(|(offset, bytes)| (tarnik_ast::data_hint_key(bytes), *offset as u32)).collect();
            crate::layout::record_strings(names.clone(), raw);
        }
        let table = if options.optimize_lookups {
            crate::timings::time("ordered names", || crate::lookups::ordered_names(names.clone()))?
        } else { jawsm::generate_data_string(names.clone()) };
        let deferred_index = (lazy.is_some() || direct_mode) && options.optimize_lookups
            && name_count >= crate::lookups::LAZY_INDEX_MIN_NAMES;
        let index = if !options.optimize_lookups { None }
            else if deferred_index { Some(crate::timings::time("name index", || crate::lookups::lazy_string_index(names))?) }
            else { Some(crate::timings::time("name index", || crate::lookups::string_index(names))?) };
        (table, index, name_count, deferred_index)
    };
    let (names_offset, _) = module.add_data(table);
    let mut index = if deferred_index { None } else {
        index_bytes.take().map(|bytes| {
            let size = bytes.len() / 8;
            let (offset, _) = module.add_data(bytes);
            (offset, size)
        })
    };
    // After every name and table: no literal's address depends on the
    // functions' source descriptors (jawsm::function_source).
    // A unit numbered like an earlier version is never lazy: it has no
    // shared stubs, and its descriptors keep their addresses (src/layout.rs).
    let shared_stubs = if early_sources { options.optimize_function_tables } else if layout {
        let placed = jawsm::resolve_function_sources_placed(&mut module, &translator.source_table, &crate::layout::Descriptors).map_err(anyhow::Error::msg)?;
        crate::layout::record_descriptors(&placed);
        false
    } else if options.optimize_function_tables && manifest.functions.get(crate::lazy::SHARED_FACTORY).is_some() {
        let shared = crate::timings::time("source descriptors", || jawsm::resolve_lazy_function_sources(&mut module, &translator.source_table)).map_err(anyhow::Error::msg)?;
        ensure!(shared || !translator.source_table.has_tier0_initializers(), "tier0 initializer descriptors exceed the address range");
        shared
    } else if tier0.is_some() {
        // Field hooks also need stable constructor ids in the generic ABI.
        // Preserve extended descriptors without sharing unindexed stubs.
        ensure!(jawsm::resolve_lazy_function_sources(&mut module, &translator.source_table).map_err(anyhow::Error::msg)?, "tier0 source descriptors exceed the address range");
        false
    } else {
        jawsm::resolve_function_sources(&mut module, &translator.source_table).map_err(anyhow::Error::msg)?;
        false
    };
    if shared_stubs && !early_sources {
        crate::timings::time("share lazy stubs", || crate::lazy::share_stubs(&mut module, &stubs))?;
    }
    if deferred_index {
        // Keep spare capacity after source descriptors, so that it does not
        // move their addresses. The ordered table stays immutable
        // (capacity zero) and moves on first append. This index may be updated
        // in place, so never alias it with equal literal/descriptor data.
        let bytes = index_bytes.take().expect("deferred name index");
        let size = bytes.len() / 8;
        ensure!(module.data_offset.checked_add(bytes.len()).and_then(|end| end.checked_add(3))
            .is_some_and(|end| end <= i32::MAX as usize), "lazy name index exceeds address space");
        let (offset, _) = module._add_data_raw(module.data_offset, bytes);
        index = Some((offset, size));
    }
    if let Some((_, _, patches)) = &mut tier0 {
        crate::timings::time("tier0 shared creators", || crate::tier0::share_creators(&mut module, patches, &translator.tier0_creators, &translator.tier0_implicit_constructors, true))?;
    }
    // The property sites' cells follow the data, outside the data segment:
    // the entry zeroes them, so they cost no bytes in the unit's Wasm.
    let data_end = module.data_offset.checked_add(3).context("data overflow")? & !3;
    let (mut sites_end, site_blocks) = if layout {
        let (end, blocks) = crate::lookups::place_read_sites_placed(&mut module, &site_functions, data_end, crate::layout::site_block)?;
        crate::layout::record_sites(&blocks);
        (end, blocks)
    } else {
        (crate::timings::time("read site cells", || crate::lookups::place_read_sites(&mut module, &site_functions, data_end))?, Vec::new())
    };
    if let Some((_, _, patches)) = &tier0 { crate::tier0::patch_creators(&mut module, patches, options.optimize_function_tables); }
    let runtime_length = manifest
        .tables
        .get("$fs_js_code_table")
        .map_or(0, |table| table.functions.len());
    if !minimal { lower_tables(&mut module, runtime, runtime_length, translator.web_features != u64::MAX && translator.web_features & crate::web_platform::bit(crate::web_platform::Group::Wasm)!=0)?; }
    if options.optimize_function_tables {
        crate::timings::time("tier0 creator code cells", || crate::tier0::place_creator_codes(&mut module))?;
    }
    drop(tables);
    // After every pass that reads `i32.const name; call $fs_global_get`.
    if crate::global_records::offered(
        |name| manifest.functions.get(name).is_some(),
        |name| manifest.globals.get(name).is_some(),
    ) {
        crate::timings::time("global records", || {
            crate::global_records::run(&mut module, None, &translator.global_lexical_names, &translator.global_const_names)
        });
    }
    // Tiered programs compile their units while they run: no unit-local
    // read entry, whose inlining into every small function costs compile
    // time there (the page: +2.3% instructions).
    let tiered = direct_policy.or_else(|| lazy.as_ref().and_then(|lazy| lazy.options.tier_threshold)).is_some_and(|t| t != 0);
    crate::timings::time("inline loop reads", || crate::lookups::inline_loop_reads(&mut module, !tiered, !tiered));
    let tier_policy = direct_policy.or_else(|| lazy.as_ref().and_then(|lazy| lazy.options.tier_threshold));
    let lazy_program = if let Some(direct) = direct { Some(direct.program) } else { match lazy {
        Some(lazy) => Some(crate::timings::time("lazy program", || {
            lazy_program(&mut module, &translator, lazy, stubs, &resolved, runtime, runtime_length, sources, shared_stubs, true)
        })?),
        _ => None,
    }};
    let lazy_key = lazy_program.as_ref().map(|program| program.key as i64);
    if let Some(key) = lazy_key {
        module.globals.insert("$fs_unit_lazy_key".into(), Global {
            name: "$fs_unit_lazy_key".into(), ty: T::I64, mutable: false, init: vec![W::I64Const(key)],
        });
    }
    if options.optimize_properties {
        crate::timings::time("js scalar replacement", || crate::js_scalar::run(&mut module, None));
    } else {
        crate::js_scalar::strip_markers(&mut module);
    }
    let split = crate::timings::time("function splitting", || crate::function_splitting::split(&mut module))?;
    crate::timings::time("local slots", || crate::local_slots::run_final(&mut module));
    let cleanup = crate::timings::time("late cleanup", || cleanup_unit(&mut module, &chars, runtime))?;
    // Units of a runtime that marks calls (it then has the counting helpers).
    let counts = manifest.functions.get("$fs_call_enter").is_some();
    crate::timings::time("landing pads", || crate::call_protocol::landing_pads(&mut module, counts));
    crate::call_protocol::localize_budget(&mut module, counts);
    crate::call_adapters::run(&mut module, false, runtime_length);
    if !layout && !minimal && tier0.is_none() && lazy_program.is_none() {
        sites_end = crate::tier2::instrument_split_unit(
            &mut module,
            manifest,
            baseline_globals,
            runtime_length,
            sites_end,
            &frame_sites(&translator, std::iter::empty()),
        )?;
    }
    if crate::timings::enabled() {
        eprintln!("[timings] function splitting: {split:?}; late cleanup: {cleanup:?}");
    }
    let entry = entry(&module)?;
    if let Some(scripts) = page {
        page_functions(&mut module, &entry, scripts)?;
    }
    module.add_function(entry);
    if layout {
        // Placeholders for the slots of functions the previous version
        // referenced as values and this one does not have (`print_unit`).
        let present: HashSet<String> = module.all_functions().iter().map(|function| crate::layout::stable_name(&function.name)).collect();
        let unit: HashSet<String> = module.functions().iter().map(|function| crate::layout::stable_name(&function.name)).collect();
        for index in 0..crate::layout::declared_holes(&present, &unit) {
            module.add_function(WatFunction::new(format!("{}{index}", crate::layout::ESCAPE_HOLE)));
        }
    }
    ensure!(
        module.data_offset.checked_add(3).context("data overflow")? & !3 == data_end,
        "unit data added after its property sites"
    );
    if std::env::var_os("OFFSCRIPT_FAULT_LAYOUT").is_some() {
        eprintln!("offscript-fault-layout data={data_start}..{data_end} sites={data_end}..{sites_end}");
    }
    let scratch = sites_end.max(30_000);
    let pages = (scratch + SCRATCH_BYTES).div_ceil(65_536);
    let clip_zero = fresh_zero_enabled();
    let mut old_pages = "$fs_unit_old_memory_pages".to_owned();
    while ["fs_unit_run", "fs_page_start"].iter().filter_map(|name| module.get_function(name))
        .any(|f| f.locals.keys().any(|name| name.as_str() == old_pages)) {
        old_pages.push('_');
    }
    if clip_zero {
        module.get_function_mut("fs_unit_run").unwrap().add_local_exact(old_pages.clone(), T::I32);
        if page.is_some() { module.get_function_mut("fs_page_start").unwrap().add_local_exact(old_pages.clone(), T::I32); }
    }
    // A unit numbered like an earlier version has its data and sites in
    // several runs (src/layout.rs): one passive segment per run of data,
    // after the sites' cells are zeroed.
    let (bytes, more, memory) = if layout {
        let (segments, fills, used) = layout_memory(&module, data_start, data_end, sites_end, &site_blocks);
        crate::layout::record_memory(sites_end.max(data_end), used);
        let mut memory = String::new();
        for (start, length) in fills {
            let _ = write!(memory, " {}", unit_zero_fill(start, length, &old_pages, clip_zero));
        }
        for (index, (start, bytes)) in segments.iter().enumerate() {
            let name = unit_data_segment(index);
            let _ = write!(memory, " i32.const {start} i32.const 0 i32.const {} memory.init {name} data.drop {name}", bytes.len());
        }
        let mut segments = segments.into_iter().map(|(_, bytes)| bytes);
        (segments.next().unwrap_or_default(), segments.collect::<Vec<_>>(), memory)
    } else {
        let mut bytes = vec![0_u8; data_end - data_start];
        for (offset, value) in module.data.iter().filter(|(offset, _)| *offset >= data_start) {
            bytes[offset - data_start..offset - data_start + value.len()].copy_from_slice(value);
        }
        let memory = format!(
            "i32.const {data_start} i32.const 0 i32.const {length} memory.init {UNIT_DATA}
         data.drop {UNIT_DATA}
         {zero_sites}",
            length = bytes.len(),
            zero_sites = unit_zero_fill(data_end, sites_end - data_end, &old_pages, clip_zero),
        );
        (bytes, Vec::new(), memory)
    };
    let mut link = format!(
        "{capture_old_pages}
         memory.size i32.const {pages} i32.lt_u
         if
           i32.const {pages} memory.size i32.sub memory.grow i32.const -1 i32.eq
           if unreachable end
         end
         {memory}
         i32.const {scratch} global.set $free_memory_offset
         i32.const {scratch_end} global.set $fs_scratch_end
         i32.const {data_start} global.set $fs_unit_data_start
         i32.const {names_offset} global.set $fs_unit_names
        ",
        scratch_end = scratch + SCRATCH_BYTES,
        capture_old_pages = if clip_zero { format!("memory.size local.set {old_pages}") } else { String::new() },
    );
    if manifest.globals.get("$fs_intl_base").is_some() {
        let parts = crate::engines::intl_names(sources);
        if parts != 0 {
            link.push_str(&crate::engines::note_intl_names(parts));
        }
    }
    if let Some((offset, size)) = index {
        // Both table and index were populated from these names and copied
        // above. Publish their matching count so the first native batch can
        // use the index; zero would falsely mark it stale and scan the table.
        let count = name_count;
        let _ = write!(
            link,
            " i32.const {offset} global.set $fs_unit_index_offset
              i32.const {size} global.set $fs_unit_index_size
              i32.const {count} global.set $fs_unit_index_count "
        );
    }
    if let Some(threshold) = tier_policy {
        let _ = write!(link, " i32.const {} global.set $fs_tier0_policy_threshold ", threshold as i32);
    }
    if let Some((directory, count, _)) = &tier0 {
        let _ = write!(link, " i32.const {directory} global.set $fs_tier0_directory i32.const {count} global.set $fs_tier0_count ");
    }
    if let Some(key) = lazy_key {
        let _ = write!(link, " i64.const {key} global.set $fs_lazy_key ");
    }
    let bases = manifest
        .tables
        .iter()
        .map(|(name, table)| (name.clone(), table.functions.len()))
        .collect();
    link.push_str(&table_link(&module, &bases)?);
    if !options.optimize_function_tables && tier0.as_ref().is_some_and(|(_, _, patches)| !patches.is_empty()) { link.push_str(" call $fs_tier0_patch_creators "); }
    module
        .get_function_mut("fs_unit_run")
        .unwrap()
        .prepend_instructions(vec![W::Identifier(crate::allocator::flat_body(&link))]);
    if page.is_some() {
        module
            .get_function_mut("fs_page_start")
            .unwrap()
            .prepend_instructions(vec![W::Identifier(crate::allocator::flat_body(&link))]);
    }
    let (wat, wasm) = emit_unit(
        &module,
        manifest,
        baseline_globals,
        Entry::Program { data: &bytes, more: &more, variant: runtime.variant },
    )?;
    crate::timings::time("drop module", || drop(module));
    let wasm = crate::timings::time("prune names", || crate::wasm_names::prune(wasm))?;
    let wasm = crate::wasm_names::locate_frames(wasm, &frame_sites(&translator, std::iter::empty()))?;
    // Lazy descriptors also name scripts without source-defined functions
    // (including the drain script), which the reflection table omits.
    let wasm = match &lazy_program {
        Some(program) => crate::script_sources::embed(wasm, program.scripts.iter().map(|script| &script.identity)),
        None => crate::script_sources::embed(wasm, translator.source_table.scripts()),
    };
    crate::tier0::report_wasm(&wasm)?;
    if let Some(path) = std::env::var_os("OFFSCRIPT_TIER_CENSUS") {
        let path = std::path::PathBuf::from(path);
        std::fs::write(path.with_extension("wasm"), &wasm)?;
        std::fs::write(path.with_extension("json"), serde_json::to_vec(&serde_json::json!({
            "origins": translator.source_table.function_origins(),
            "scripts": translator.source_table.scripts(),
            "coverage": [],
            // Join source ownership/kind with the actual serialized module's
            // helper names. This is diagnostic-only; no mirror survives an
            // ordinary compilation, and source/native counts stay separate.
            "helpers": translator.tier0_creators.iter().map(|helper| serde_json::json!({
                "name": helper.helper,
                "owner": helper.owner,
                "island": helper.island,
                "declaration": null,
            })).collect::<Vec<_>>(),
        }))?)?;
    }
    crate::timings::size("unit Wasm", wasm.len());
    Ok(crate::Artifact {
        legacy_wat: String::new(),
        wat,
        wasm,
        lazy_program,
    })
}

/// Full source/configuration identity. The guest and descriptor registry
/// still use its short key; native batches must retain all 256 bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LazyIdentity([u8; 32]);

impl LazyIdentity {
    pub(crate) fn bytes(self) -> [u8; 32] { self.0 }
    pub(crate) fn key(self) -> i64 {
        i64::from_le_bytes(self.0[..8].try_into().unwrap())
    }

    pub(crate) fn native_digest(self, descriptors: &[u8]) -> [u8; 32] {
        use sha2::Digest;
        let mut digest = sha2::Sha256::new();
        digest.update(b"offscript lazy native input v2\0");
        digest.update(self.0);
        digest.update(sha2::Sha256::digest(descriptors));
        digest.finalize().into()
    }
}

/// What a lazy unit and its descriptors are a function of, including the
/// exact ordered source bytes. Do not discard this digest after extracting
/// the registry key: native lookup would have to hash the text again.
pub(crate) fn lazy_identity(variant: Variant, sources: &[&str], options: crate::JavascriptOptions, lazy: &crate::lazy::LazyOptions) -> LazyIdentity {
    lazy_identity_for_policy(variant, sources, options, lazy, lazy.coalescing())
}

/// Optional typed digest lookup, with full source equality and the ordinary
/// executable identity retained. Only the hint index binds the supplied value;
/// native/body artifacts continue sharing their validated SHA-256 key family.
pub(crate) fn lazy_identity_with_source_identity(
    variant: Variant, source: &str, options: crate::JavascriptOptions,
    lazy: &crate::lazy::LazyOptions, supplied: crate::SourceIdentity, files: Option<&FileStore>,
) -> LazyIdentity {
    let scope = unit_tokens().map(|(_, current)| current);
    LazyIdentity(crate::source_identity::resolve(files, scope.as_deref(), source, Some(supplied),
        lazy_identity(variant, &[], options, lazy).bytes(),
        || lazy_identity(variant, &[source], options, lazy).bytes()))
}

fn lazy_identity_for_policy(variant: Variant, sources: &[&str], options: crate::JavascriptOptions, lazy: &crate::lazy::LazyOptions, coalescing: bool) -> LazyIdentity {
    use sha2::Digest;
    let mut digest = sha2::Sha256::new();
    digest.update(format!("offscript lazy {VERSION} {} {:03x} {} {}", variant.name(), option_bits(options), lazy.batch_bytes, lazy.min_bytes));
    if variant == Variant::Browser { digest.update(crate::browser::typed::config().key.as_bytes()); }
    // Keep the frontend revision separate from shared policy revisions so
    // parallel lanes can invalidate their caches without replacing this tag.
    digest.update(b" tier0-landed-zoo-perf-d7e5f6fe-0-v2\0");
    digest.update(b" runtime-arrays-view-owner-v1\0");
    digest.update(b" generator-binding-locals-reverted-v1\0");
    digest.update(b" variable-slots-literal-declarations-v1\0");
    digest.update(b" variable-slots-snapshot-environments-v1\0");
    digest.update(b" mapped-arguments-prologue-v5\0");
    digest.update(b" constructor-guard-cold-exit-v1\0");
    digest.update(b" constructor-site-eligibility-v1\0");
    digest.update(b" scalar-bound-construction-v1\0");
    digest.update(optimization_tag().as_bytes());
    digest.update(b" direct-agnostic-method-call-guard-v2\0");
    digest.update(b" direct-fn-call-lowering-v1\0");
    digest.update([u8::from(crate::call_feedback::script::enabled())]);
    digest.update([
        u8::from(crate::call_feedback::enabled()),
        u8::from(crate::call_feedback::full_recording()),
        u8::from(crate::call_feedback::collecting()),
        u8::from(crate::call_protocol::leaf_budget_elision()),
        u8::from(crate::spec_inline::enabled()),
    ]);
    if let Some(threshold) = lazy.tier_threshold {
        digest.update(b" tier0-landed-hints-v2-df1edbc4-0-v130\0");
        digest.update(b" tier0-interpreted-capture-slots-v1\0");
        digest.update(b" tier0-scope-stats-layout-v1\0");
        digest.update(b" tier0-property-sites-v1\0");
        digest.update(b" tier0-block-frame-slots-v1\0");
        digest.update([u8::from(crate::tier0::block_slots::enabled())]);
        digest.update([u8::from(crate::tier0::scope_stats::enabled())]);
        digest.update(b" tier0-cached-names-v2-linked-binding-slots\0");
        digest.update(b" tier0-flat-plan-capture-slots-v1\0");
        digest.update(b" tierup-held-free-names-v1\0");
        digest.update(b" tierup-late-names-module-plan-slots-v1\0");
        digest.update(b" tier0-dynamic-enclosing-captures-v1\0");
        digest.update(b" deferred-target-timer-policy-v1\0");
        digest.update(threshold.to_le_bytes());
    } else {
        digest.update(b" ordinary-lazy-oxc-full-check-array-targets-v14-array-literal\0");
    }
    if let crate::lazy::BatchPolicy::Adaptive { target_batches, max_bytes } = lazy.batch_policy {
        digest.update(b" adaptive-source-batches-v1\0");
        digest.update((target_batches as u64).to_le_bytes());
        digest.update((max_bytes as u64).to_le_bytes());
    }
    if let crate::lazy::BatchPolicy::Profiled { hot_bytes } = lazy.batch_policy {
        digest.update(b" profiled-batches-v1\0");
        digest.update((hot_bytes as u64).to_le_bytes());
        if let Some(profile) = &lazy.batch_profile { profile.hash(&mut digest); }
    }
    if lazy.eager_prefix != 0 { digest.update(format!(" eager-prefix:{}",lazy.eager_prefix)); }
    if let Some(scripts) = &lazy.eager_scripts {
        if !scripts.is_empty() {
            digest.update(b" indexed-eager-scripts-v1\0");
            digest.update((scripts.len() as u64).to_le_bytes());
            for script in scripts.iter() { digest.update((*script as u64).to_le_bytes()); }
        }
    }
    if let Some(profile) = &lazy.eager_profile { profile.hash(&mut digest); }
    if coalescing {
        // A distinct policy family even when this input is ineligible: cache
        // lookup must not reparse source to decide eligibility. The actual
        // selected tier/group is also bound by the descriptor/native digest.
        digest.update(b" bounded-coalesce-full-v1");
    }
    if let Some(eager) = &lazy.eager {
        let mut eager: Vec<_> = eager.iter().copied().collect();
        eager.sort_unstable();
        for (line, column) in eager {
            digest.update(format!(" {line}:{column}"));
        }
    }
    for source in sources {
        digest.update((source.len() as u64).to_le_bytes());
        digest.update(source.as_bytes());
    }
    LazyIdentity(digest.finalize().into())
}

pub(crate) fn lazy_key(variant: Variant, sources: &[&str], options: crate::JavascriptOptions, lazy: &crate::lazy::LazyOptions) -> i64 {
    lazy_identity(variant, sources, options, lazy).key()
}

/// Give each stub its code index, describe the deferred functions for their
/// batches and register them (lazy.rs); returns the key the unit stores when
/// it links.
#[allow(clippy::too_many_arguments)]
fn lazy_program(
    module: &mut WatModule,
    translator: &WasmTranslator,
    lazy: LazyUnit<'_>,
    stubs: Vec<jawsm::lazy::LazyStub>,
    resolved: &crate::lazy::Resolved,
    runtime: &Runtime,
    base: usize,
    sources: &[&str],
    shared_stubs: bool,
    register: bool,
) -> Result<std::sync::Arc<crate::lazy::Program>> {
    // A stub heals the closure it was called for when the closure's code is
    // still the stub's: its own code index, known now.
    if runtime.options.optimize_function_tables && !shared_stubs {
        let table = module.function_tables.get(tarnik_ast::NameText::new("$fs_js_code_table")).context("lazy stubs without a code table")?;
        let positions: HashMap<&str, usize> = table
            .functions
            .iter()
            .enumerate()
            .map(|(position, name)| (name.trim_start_matches('$'), position))
            .collect();
        let codes: Vec<(String, i32)> = stubs
            .iter()
            .map(|stub| {
                let position = positions.get(stub.function.as_str()).context("lazy stub without a code index")?;
                Ok((stub.function.clone(), i32::try_from(base + position)?))
            })
            .collect::<Result<_>>()?;
        for (name, code) in codes {
            let module_code = module.code_address(code);
            let function = module.get_function_mut(&name).context("lazy stub")?;
            let mut body = function.body.borrow_mut();
            let at = body
                .windows(2)
                .position(|pair| {
                    pair[0] == W::I32Const(jawsm::lazy::LAZY_CODE_PLACEHOLDER) && pair[1] == W::call(jawsm::lazy::LAZY_ENTER)
                })
                .context("lazy stub changed")?;
            body[at] = module_code.clone();
        }
    }
    let LazyUnit { selection, module: module_scope, scripts: script_facts, shown, options, identities } = lazy;
    let mut scripts = Vec::with_capacity(sources.len());
    for (index, source) in sources.iter().enumerate() {
        let identity = identities[index].unwrap_or_else(|| jawsm::script_identity(source));
        let text = match crate::script_sources::retain(identity) {
            Some(text) => text,
            None => {
                crate::script_sources::register_identified(identity, source);
                crate::script_sources::retain(identity).context("lazy script text")?
            }
        };
        let (undefined_constant, nested) = script_facts[index];
        // A module's selection decides (oxc_module::global_free_names).
        let nested = if module_scope { selection.nested.first().copied().unwrap_or(false) } else { nested };
        scripts.push(crate::lazy::ProgramScript { text, identity, undefined_constant, nested, module: module_scope });
    }
    let contexts = stubs.iter().filter_map(|stub| {
        let class_prefix = selection.constructor_prefixes.get(&stub.candidate).copied().unwrap_or(0);
        let mut context = stub.context.clone();
        if class_prefix != 0 || shown.is_some() {
            std::sync::Arc::make_mut(context.get_or_insert_with(Default::default)).frame =
                Some(jawsm::lazy::FrameSource { class_prefix, shown });
        }
        context.map(|context| (stub.id, context))
    }).collect();
    let mut functions = Vec::with_capacity(stubs.len());
    let mut free = Vec::with_capacity(stubs.iter().map(|stub| stub.free_ids.len()).sum());
    for stub in &stubs {
        let candidate = selection.found[stub.candidate as usize].clone();
        let table = if module_scope { None } else { resolved.get(&stub.function) };
        let start = u32::try_from(free.len())?;
        free.extend(stub.free_ids.iter().map(|id| {
            (*id, crate::lazy::Placed::new(table.and_then(|table| table.get(id)).copied()))
        }));
        functions.push(crate::lazy::Function {
            candidate,
            enclosing_strict: stub.enclosing_strict,
            strict: stub.strict,
            expected_arguments: stub.expected_arguments,
            free: (start, u32::try_from(stub.free_ids.len())?),
            batch: 0,
            // Native lazy bodies have no tier-0 first-call emission.
            dynamic_scope: false,
        });
    }
    let mut batches = crate::lazy::form_batches(&mut functions, options, sources);
    let coalesced = crate::lazy::coalesce(&mut functions, &mut batches, options);
    // The key: what the descriptors are a function of.
    let identity = if module_scope {
        let mut digest = sha2::Sha256::new();
        use sha2::Digest;
        digest.update(b"offscript module lazy descriptors v1");
        digest.update(crate::dynamic::script_compiler_policy());
        digest.update(lazy_identity(runtime.variant, sources, runtime.options, options).bytes());
        LazyIdentity(digest.finalize().into())
    } else {
        lazy_identity(runtime.variant, sources, runtime.options, options)
    };
    if crate::lazy::stats() {
        let stats = &selection.stats;
        let deferred: usize = functions.iter().map(|function| (function.candidate.end - function.candidate.start) as usize).sum();
        let text: usize = sources.iter().map(|source| source.len()).sum();
        eprintln!(
            "offscript-lazy: {} functions considered; deferred {} ({deferred} of {text} bytes) in {} batches; eager: {} invoked where created, {} from the profile, {} small, {} unsupported, kept by the translator {:?}",
            stats.functions,
            functions.len(),
            batches.len(),
            stats.invoked,
            stats.profiled,
            stats.small,
            stats.unsupported,
            translator.lazy_blocked,
        );
        let placed = free.iter().filter(|(_, placed)| *placed != crate::lazy::Placed::NONE).count();
        eprintln!(
            "offscript-lazy: {} free names ({placed} placed by the binding optimizer); descriptors {} bytes",
            free.len(),
            functions.len() * std::mem::size_of::<crate::lazy::Function>()
                + free.len() * std::mem::size_of::<(i32, crate::lazy::Placed)>()
                + batches.iter().map(|batch| batch.len() * 4 + 24).sum::<usize>(),
        );
    }
    let program = crate::lazy::Program { key: identity.key() as u64, scripts, tables: crate::lazy::Tables::Owned(crate::lazy::OwnedTables::new(functions, free, batches)), contexts, coalesced, tiered: options.tier_threshold.is_some_and(|threshold| threshold != 0),
        input_identity: Some(identity), native_digest: Default::default(), source_lifetime: Default::default() };
    // The source registry uses a shorter reflection identity. Never bind
    // its text to the strong input digest without checking the actual text.
    ensure!(program.matches_sources(sources), "lazy script source identity collision");
    if register { crate::lazy::register_verified(program).context("lazy program identity collision") }
    else { Ok(std::sync::Arc::new(program)) }
}

/// A program unit's data of at least this many bytes is not printed.
const BINARY_DATA_BYTES: usize = 4096;

/// Put a program unit's data into its one passive data segment, which the
/// WAT left empty: the data section must be exactly that segment.
fn fill_unit_data(wasm: Vec<u8>, data: &[u8]) -> Result<Vec<u8>> {
    fn leb(mut value: usize, out: &mut Vec<u8>) {
        loop {
            let byte = (value & 0x7f) as u8;
            value >>= 7;
            out.push(if value == 0 { byte } else { byte | 0x80 });
            if value == 0 {
                return;
            }
        }
    }
    fn read_leb(bytes: &[u8], at: &mut usize) -> Result<usize> {
        let (mut value, mut shift) = (0usize, 0);
        loop {
            let byte = *bytes.get(*at).context("truncated module")?;
            *at += 1;
            value |= usize::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
            shift += 7;
            ensure!(shift < 35, "malformed LEB128");
        }
    }
    ensure!(wasm.len() >= 8, "truncated module");
    let mut at = 8;
    while at < wasm.len() {
        let start = at;
        let id = wasm[at];
        at += 1;
        let size = read_leb(&wasm, &mut at)?;
        let content = at;
        at += size;
        if id != 11 {
            continue;
        }
        // One segment, passive (flag 1), empty.
        ensure!(wasm.get(content..at) == Some(&[1, 1, 0][..]), "unexpected unit data section");
        // Write the payload straight into its final module. A temporary
        // section would allocate and copy the complete multi-megabyte data
        // segment while the source data and output are both still live.
        let length_bytes = (usize::BITS - data.len().leading_zeros()).max(1).div_ceil(7) as usize;
        let section_len = data.len().checked_add(2 + length_bytes).context("unit data section too large")?;
        let mut out = Vec::with_capacity(wasm.len() + data.len() + 8);
        out.extend_from_slice(&wasm[..start]);
        out.push(11);
        leb(section_len, &mut out);
        out.extend_from_slice(&[1, 1]);
        leb(data.len(), &mut out);
        out.extend_from_slice(data);
        out.extend_from_slice(&wasm[at..]);
        return Ok(out);
    }
    bail!("unit without a data section")
}

/// The granularity of a layout unit's type count (`pad_type_section`).
const TYPE_BUCKET: usize = 64;

/// `wasm` with types appended to its type section until the number of
/// types Wasmtime interns for it (`interned` below) is a multiple of
/// `bucket`. The new types are structs of 1, 2, ...
/// immutable `i8` fields; appended types change no index.
fn pad_type_section(wasm: Vec<u8>, bucket: usize) -> Result<Vec<u8>> {
    fn leb(mut value: usize, out: &mut Vec<u8>) {
        loop {
            let byte = (value & 0x7f) as u8;
            value >>= 7;
            out.push(if value == 0 { byte } else { byte | 0x80 });
            if value == 0 {
                return;
            }
        }
    }
    fn read_leb(bytes: &[u8], at: &mut usize) -> Result<usize> {
        let (mut value, mut shift) = (0usize, 0);
        loop {
            let byte = *bytes.get(*at).context("truncated module")?;
            *at += 1;
            value |= usize::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
            shift += 7;
            ensure!(shift < 35, "malformed LEB128");
        }
    }
    /// A type section of `count` types: `entries` and `extra` dummies.
    fn section(count: usize, entries: &[u8], extra: usize) -> Vec<u8> {
        let mut section = Vec::with_capacity(entries.len() + 8 * extra + 8);
        leb(count + extra, &mut section);
        section.extend_from_slice(entries);
        for fields in 1..=extra {
            section.push(0x5f);
            leb(fields, &mut section);
            for _ in 0..fields {
                section.extend_from_slice(&[0x78, 0x00]);
            }
        }
        section
    }
    /// How many types Wasmtime defines for a type section (as its module's
    /// interned types, which precede the tags' exception types): each
    /// distinct recursion group's types (groups are equal when their types
    /// are, with references within the group relative to it and references
    /// to earlier types by those types' canonical numbers, as wasmparser
    /// canonicalizes them), and, for each function type of those, the
    /// trampoline type that maps its references to their nullable top type
    /// when no type before it had that signature
    /// (`wasmtime_environ::ModuleTypesBuilder::intern_trampoline_type`).
    fn interned(section: &[u8]) -> Result<usize> {
        use wasmparser::{AbstractHeapType as A, CompositeInnerType, HeapType, ValType};
        let reader = wasmparser::TypeSectionReader::new(wasmparser::BinaryReader::new(section, 0))?;
        let mut canonical: Vec<usize> = Vec::new();
        // Each module type's kind, for the top of a reference to it.
        let mut kinds: Vec<&'static str> = Vec::new();
        let mut groups: HashMap<String, usize> = HashMap::new();
        let mut trampolines: HashSet<String> = HashSet::new();
        let mut count = 0;
        for group in reader {
            let group = group?;
            let start = canonical.len();
            let types: Vec<wasmparser::SubType> = group.types().cloned().collect();
            for ty in &types {
                kinds.push(match &ty.composite_type.inner {
                    CompositeInnerType::Func(_) => "func",
                    CompositeInnerType::Cont(_) => "cont",
                    _ => "any",
                });
            }
            let mut text = format!("{}:", group.is_explicit_rec_group());
            for ty in &types {
                // References print as `(module N)` in value types,
                // `Module(N)` elsewhere and supertypes as
                // `CoreTypeIndex { kind: "module", index: N }`.
                let mut debug = format!("{ty:?}").replace("(module ", "Module(");
                const SUPERTYPE: &str = "CoreTypeIndex { kind: \"module\", index: ";
                while let Some(at) = debug.find(SUPERTYPE) {
                    let tail = &debug[at + SUPERTYPE.len()..];
                    let digits = tail.chars().take_while(char::is_ascii_digit).count();
                    let close = tail[digits..].find('}').map_or(digits, |end| digits + end + 1);
                    debug = format!("{}Module({}){}", &debug[..at], &tail[..digits], &tail[close..]);
                }
                let mut rest = debug.as_str();
                while let Some(at) = rest.find("Module(") {
                    text.push_str(&rest[..at]);
                    let tail = &rest[at + 7..];
                    let digits = tail.chars().take_while(char::is_ascii_digit).count();
                    let index: usize = tail[..digits].parse().unwrap_or(usize::MAX);
                    if index >= start && index < start + types.len() {
                        let _ = write!(text, "Rec({})", index - start);
                    } else {
                        let _ = write!(text, "Canon({})", canonical.get(index).copied().unwrap_or(usize::MAX));
                    }
                    rest = &tail[digits..];
                }
                text.push_str(rest);
                text.push('|');
            }
            if let Some(&first) = groups.get(&text) {
                canonical.extend(first..first + types.len());
                continue;
            }
            groups.insert(text, count);
            canonical.extend(count..count + types.len());
            count += types.len();
            for ty in &types {
                let CompositeInnerType::Func(func) = &ty.composite_type.inner else { continue };
                let mut own = true;
                let mut signature = String::new();
                for (at, value) in func.params().iter().chain(func.results()).enumerate() {
                    if at == func.params().len() {
                        signature.push_str("->");
                    }
                    match value {
                        ValType::Ref(reference) => {
                            let (top, exact) = match reference.heap_type() {
                                HeapType::Abstract { ty, .. } => match ty {
                                    A::Func => ("func", true),
                                    A::NoFunc => ("func", false),
                                    A::Extern => ("extern", true),
                                    A::NoExtern => ("extern", false),
                                    A::Exn => ("exn", true),
                                    A::NoExn => ("exn", false),
                                    A::Cont => ("cont", true),
                                    A::NoCont => ("cont", false),
                                    A::Any => ("any", true),
                                    _ => ("any", false),
                                },
                                HeapType::Concrete(index) | HeapType::Exact(index) => {
                                    let kind = index.as_module_index().and_then(|index| kinds.get(index as usize).copied()).unwrap_or("any");
                                    (kind, false)
                                }
                            };
                            own &= exact && reference.is_nullable();
                            let _ = write!(signature, "ref null {top},");
                        }
                        other => {
                            let _ = write!(signature, "{other:?},");
                        }
                    }
                }
                // A function type of that form is its own trampoline type.
                if trampolines.insert(signature) && !own {
                    count += 1;
                }
            }
        }
        Ok(count)
    }
    ensure!(wasm.len() >= 8, "truncated module");
    let mut at = 8;
    while at < wasm.len() {
        let start = at;
        let id = wasm[at];
        at += 1;
        let size = read_leb(&wasm, &mut at)?;
        let content = at;
        let end = content + size;
        if id != 1 {
            at = end;
            continue;
        }
        let mut cursor = content;
        let count = read_leb(&wasm, &mut cursor)?;
        let entries = &wasm[cursor..end];
        let have = interned(&wasm[content..end])?;
        let target = have.next_multiple_of(bucket);
        // A dummy equal to an existing type adds nothing: add more.
        let mut extra = target - have;
        let mut padded = section(count, entries, extra);
        for _ in 0..4 {
            let now = interned(&padded)?;
            if now >= target {
                break;
            }
            extra += target - now;
            padded = section(count, entries, extra);
        }
        let mut out = Vec::with_capacity(wasm.len() + padded.len() - size + 8);
        out.extend_from_slice(&wasm[..start]);
        out.push(1);
        leb(padded.len(), &mut out);
        out.extend_from_slice(&padded);
        out.extend_from_slice(&wasm[end..]);
        return Ok(out);
    }
    Ok(wasm)
}

/// The unit's passive element segment for a runtime table.
fn elements(table: &str) -> String {
    format!("$fs_unit_elements_{}", &table[1..])
}

/// The unit's run export: the runtime's script entry, with runtime startup
/// in place of `install_globals` and the unit's own `init`.
fn entry(module: &WatModule) -> Result<WatFunction> {
    let mut function = module.get_function("outer_init").context("script entry")?.clone();
    function.name = "fs_unit_run".into();
    let body = crate::call_arguments::detach(&function.body.borrow());
    function.set_body(body);
    let mut replaced = 0;
    for instruction in function.body.borrow_mut().iter_mut() {
        if let W::Try { try_block, .. } = instruction {
            let mut block = try_block.borrow_mut();
            let at = block
                .iter()
                .position(|i| *i == W::call("$install_globals"))
                .context("runtime installation in script entry")?;
            ensure!(
                block.get(at + 1..at + 4)
                    == Some(&[
                        W::i32_const(1),
                        W::global_set("$fs_intrinsic_registry_ready"),
                        W::call("$init"),
                    ][..]),
                "script entry changed"
            );
            block.splice(at..at + 3, [W::call("$fs_runtime_start")]);
            replaced += 1;
        }
    }
    ensure!(replaced == 1, "script entry boundary changed");
    // The conformance runtime's entry is already instrumented.
    Ok(function)
}

/// A page unit's entries (`PAGE_START` and the others): `init` runs every
/// script in order; `fs_page_try(k)` runs script k (or, for k = `scripts`,
/// the microtask checkpoint) inside the script entry's exception boundary,
/// whose report it keeps and whose rethrow it drops; `fs_page_finish` is the
/// entry without runtime startup or `init`.
fn page_functions(module: &mut WatModule, entry: &WatFunction, scripts: usize) -> Result<()> {
    let prefix = crate::backend::SCRIPT_PREFIX;
    let mut all = String::new();
    for k in 0..scripts {
        let _ = write!(all, " i32.const {k} call $fs_page_script drop");
    }
    let init = module.get_function_mut("init").context("page init")?;
    init.set_body(vec![W::Identifier(crate::allocator::flat_body(&all))]);
    let mut function = module.get_function("outer_init").context("script entry")?.clone();
    function.name = "fs_page_try".into();
    function.add_param("$k", &T::I32);
    let body = crate::call_arguments::detach(&function.body.borrow());
    function.set_body(body);
    let mut dispatch = String::from(
        " local.get $k i32.const -1 i32.eq if call $fs_page_inline_run end
          local.get $k i32.const -2 i32.eq if
            global.get $fs_page_entry ref.cast (ref $fs_dynamic_entry_type) call_ref $fs_dynamic_entry_type drop
          end",
    );
    for k in 0..=scripts {
        let _ = write!(dispatch, " local.get $k i32.const {k} i32.eq if call ${prefix}{k} end");
    }
    let mut boundaries = 0;
    for instruction in function.body.borrow_mut().iter_mut() {
        if let W::Try { try_block, catches, .. } = instruction {
            *try_block.borrow_mut() = vec![
                W::Identifier(crate::allocator::flat_body(&dispatch)),
                W::i32_const(0),
                W::r#return(),
            ];
            for (tag, body) in catches.iter() {
                ensure!(tag == "$JSException", "script entry catches {tag}");
                let mut body = body.borrow_mut();
                let at = body
                    .iter()
                    .position(|i| *i == W::throw("$JSException"))
                    .context("script entry rethrow")?;
                ensure!(at > 0 && body[at - 1] == W::local_get("$error"), "script entry rethrow changed");
                body.drain(at - 1..=at);
            }
            boundaries += 1;
        }
    }
    ensure!(boundaries == 1, "script entry boundary changed");
    module.add_function(function);
    crate::ecmascript::raw(
        module,
        "fs_page_script",
        &[("$k", T::I32)],
        Some(T::I32),
        &[("$failed", T::I32)],
        &format!(
            "local.get $k call $fs_page_try
             i32.const {scripts} call $fs_page_try
             i32.or local.tee $failed
             if global.get $fs_page_failures i32.const 1 i32.add global.set $fs_page_failures end
             local.get $failed"
        ),
    );
    crate::ecmascript::raw(module, "fs_page_start", &[], None, &[], "call $fs_runtime_start");
    crate::ecmascript::raw(
        module,
        "fs_page_linked",
        &[("$entry", T::Ref("func".into(), tarnik_ast::Nullable::True))],
        Some(T::I32),
        &[("$failed", T::I32)],
        &format!(
            "local.get $entry global.set $fs_page_entry
             i32.const -2 call $fs_page_try
             ref.null func global.set $fs_page_entry
             i32.const {scripts} call $fs_page_try
             i32.or local.tee $failed
             if global.get $fs_page_failures i32.const 1 i32.add global.set $fs_page_failures end
             local.get $failed"
        ),
    );
    crate::ecmascript::raw(
        module,
        "fs_page_inline",
        &[("$offset", T::I32), ("$length", T::I32)],
        Some(T::I32),
        &[("$failed", T::I32)],
        &format!(
            "local.get $offset global.set $fs_page_inline_offset
             local.get $length global.set $fs_page_inline_length
             i32.const -1 call $fs_page_try
             i32.const {scripts} call $fs_page_try
             i32.or local.tee $failed
             if global.get $fs_page_failures i32.const 1 i32.add global.set $fs_page_failures end
             local.get $failed"
        ),
    );
    // The inline script's text, compiled and run as a script. The text stays
    // where the host wrote it, as a static string: the compiler's staging
    // copies a static string's units with one memory.copy, where a string
    // built from them unit by unit (and written back the same way) took a
    // quarter of the instructions of compiling the YouTube inline scripts.
    crate::ecmascript::raw(
        module,
        "fs_page_inline_run",
        &[],
        None,
        &[],
        &format!(
            "i32.const {kind}
             i32.const -1 i32.const 0 call $new_static_string
             global.get $fs_page_inline_offset global.get $fs_page_inline_length call $new_static_string
             call ${compile}
             drop",
            kind = DynamicKind::Script as i32,
            compile = crate::backend::DYNAMIC_COMPILE_FUNCTION,
        ),
    );
    let mut finish = entry.clone();
    finish.name = "fs_page_finish".into();
    let body = crate::call_arguments::detach(&finish.body.borrow());
    finish.set_body(body);
    let mut removed = 0;
    for instruction in finish.body.borrow_mut().iter_mut() {
        if let W::Try { try_block, .. } = instruction {
            let mut block = try_block.borrow_mut();
            let before = block.len();
            block.retain(|i| *i != W::call("$fs_runtime_start") && *i != W::call("$init"));
            removed += before - block.len();
        }
    }
    ensure!(removed == 2, "script entry startup changed");
    module.add_function(finish);
    for (name, mutable, value) in [
        ("$fs_page_failures", true, 0),
        ("$fs_page_scripts", false, scripts as i32),
        ("$fs_page_inline_length", true, 0),
        ("$fs_page_inline_offset", true, 0),
    ] {
        module.globals.insert(
            name.to_owned().into(),
            tarnik_ast::Global { name: name.to_owned().into(), ty: T::I32, mutable, init: vec![W::i32_const(value)] },
        );
    }
    module.globals.insert(
        "$fs_page_entry".into(),
        tarnik_ast::Global {
            name: "$fs_page_entry".into(),
            ty: T::Ref("func".into(), tarnik_ast::Nullable::True),
            mutable: true,
            init: vec![W::Identifier("ref.null func".into())],
        },
    );
    Ok(())
}

/// `$identifier` tokens, to find what a unit references.
pub(crate) fn identifiers(text: &str, out: &mut BTreeSet<String>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || b"!#$%&'*+-./:<=>?@\\^_`|~".contains(&bytes[i]))
            {
                i += 1;
            }
            out.insert(text[start..i].to_owned());
        } else {
            i += 1;
        }
    }
}

/// How a unit starts: a program with its own data, or code compiled while
/// the runtime runs, whose data the host has already placed.
enum Entry<'a> {
    /// A program's data: its first segment, and any further ones (a unit
    /// numbered like an earlier version, src/layout.rs).
    Program { data: &'a [u8], more: &'a [Vec<u8>], variant: Variant },
    Dynamic,
}

/// The name of a program unit's `index`th data segment.
fn unit_data_segment(index: usize) -> String {
    if index == 0 { UNIT_DATA.to_string() } else { format!("{UNIT_DATA}_{index}") }
}

/// Gaps of at least this many bytes split a layout unit's data into
/// segments and its sites' cells into separate fills.
const LAYOUT_GAP: usize = 4096;

/// The data segments (start and bytes) of a unit numbered like an earlier
/// version, the ranges (start and length) its entry zeroes for property
/// sites, and how many bytes its data and sites use.
fn layout_memory(
    module: &WatModule,
    data_start: usize,
    data_end: usize,
    sites_end: usize,
    blocks: &[(String, usize, usize)],
) -> (Vec<(usize, Vec<u8>)>, Vec<(usize, usize)>, usize) {
    let mut entries: Vec<&(usize, Vec<u8>)> = module.data.iter().filter(|(offset, _)| *offset >= data_start).collect();
    entries.sort_by_key(|(offset, _)| *offset);
    let mut segments: Vec<(usize, Vec<u8>)> = Vec::new();
    let mut used = 0;
    for (offset, bytes) in entries {
        used += bytes.len().max(1).next_multiple_of(4);
        match segments.last_mut() {
            Some((start, segment)) if *offset < *start + segment.len() + LAYOUT_GAP => {
                let at = *offset - *start;
                if segment.len() < at + bytes.len() {
                    segment.resize(at + bytes.len(), 0);
                }
                segment[at..at + bytes.len()].copy_from_slice(bytes);
            }
            _ => segments.push((*offset, bytes.clone())),
        }
    }
    // The cells of the sites placed after the data, and of each kept block.
    let mut cells: Vec<(usize, usize)> = blocks.iter().filter(|(_, address, _)| *address < data_end).map(|(_, address, count)| (*address, count * crate::lookups::SITE_BYTES)).collect();
    if sites_end > data_end {
        cells.push((data_end, sites_end - data_end));
    }
    cells.sort_unstable();
    let mut fills: Vec<(usize, usize)> = Vec::new();
    for (start, length) in cells {
        used += if start >= data_end { 0 } else { length };
        match fills.last_mut() {
            Some((at, run)) if start < *at + *run + LAYOUT_GAP => *run = (*run).max(start + length - *at),
            _ => fills.push((start, length)),
        }
    }
    used += sites_end.saturating_sub(data_end);
    (segments, fills, used)
}

/// A unit's module as text without its functions and data (for
/// `encode::encode`), the functions in order, and, when asked for, the
/// whole module's text.
struct UnitText<'m> {
    declarations: String,
    functions: Vec<&'m WatFunction>,
    wat: Option<String>,
}

/// Every `$` name a function's text would contain: what `identifiers`
/// would find in it, without printing it.
pub(crate) type FunctionNames = HashSet<String, foldhash::fast::RandomState>;

pub(crate) fn function_names(function: &WatFunction, out: &mut FunctionNames) {
    fn add(name: &str, out: &mut FunctionNames) {
        if name.starts_with('$') && !out.contains(name) {
            out.insert(name.to_owned());
        }
    }
    fn names_in_type(ty: &T, out: &mut FunctionNames) {
        let signature = |signature: &tarnik_ast::Signature, out: &mut FunctionNames| {
            for (name, param) in &signature.params {
                if let Some(name) = name {
                    add(name, out);
                }
                names_in_type(param, out);
            }
            if let Some(result) = &signature.result {
                names_in_type(result, out);
            }
        };
        match ty {
            T::Ref(name, _) => add(name, out),
            T::Array { ty: element, .. } => names_in_type(element, out),
            T::Struct(fields) => {
                for field in fields {
                    // Printed with a `$` added when it lacks one.
                    let name = field.name.as_deref().unwrap_or_default();
                    if name.starts_with('$') {
                        add(name, out);
                    } else {
                        add(&format!("${name}"), out);
                    }
                    names_in_type(&field.ty, out);
                }
            }
            T::Func { name, signature: inner } => {
                if let Some(name) = name {
                    add(name, out);
                }
                signature(inner, out);
            }
            T::Tag { name, signature: inner } => {
                add(name, out);
                signature(inner, out);
            }
            _ => {}
        }
    }
    fn names_in_list(list: &[W], out: &mut FunctionNames) {
        for instruction in list {
            match instruction {
                W::Local { name, ty: local } => {
                    add(name, out);
                    names_in_type(local, out);
                }
                W::GlobalGet(name)
                | W::GlobalSet(name)
                | W::LocalGet(name)
                | W::LocalSet(name)
                | W::LocalTee(name)
                | W::Call(name)
                | W::CallRef(name)
                | W::ReturnCall(name)
                | W::StructNew(name)
                | W::ArrayNew(name)
                | W::ArrayNewFixed(name, _)
                | W::ArrayGet(name)
                | W::ArrayGetU(name)
                | W::ArraySet(name)
                | W::ArrayFill(name)
                | W::RefFunc(name)
                | W::Type(name)
                | W::BrIf(name)
                | W::Br(name)
                | W::Throw(name) => add(name, out),
                W::Ref(name) => add(&format!("${name}"), out),
                W::CallIndirect { table, signature } => {
                    add(table, out);
                    add(signature, out);
                }
                W::StructGet(a, b) | W::StructSet(a, b) | W::ArrayCopy(a, b) => {
                    add(a, out);
                    add(b, out);
                }
                W::I32Store(label)
                | W::I64Store(label)
                | W::F32Store(label)
                | W::F64Store(label)
                | W::I32Store8(label)
                | W::I32Store16(label)
                | W::I64Store8(label)
                | W::I64Store16(label)
                | W::I64Store32(label)
                | W::I32Load(label)
                | W::I64Load(label)
                | W::F32Load(label)
                | W::F64Load(label)
                | W::I32Load8S(label)
                | W::I32Load8U(label)
                | W::I32Load16S(label)
                | W::I32Load16U(label)
                | W::I64Load8S(label)
                | W::I64Load8U(label)
                | W::I64Load16S(label)
                | W::I64Load16U(label)
                | W::I64Load32S(label)
                | W::I64Load32U(label) => {
                    if let Some(label) = label {
                        add(label, out);
                    }
                }
                W::RefNull(reference) | W::RefCast(reference) | W::RefTest(reference) => names_in_type(reference, out),
                W::Log => add("$log", out),
                W::Identifier(text) => { let mut raw = BTreeSet::new(); identifiers(text, &mut raw); out.extend(raw); },
                W::Block { label, instructions, .. } | W::Loop { label, instructions } => {
                    add(label, out);
                    names_in_list(&instructions.borrow(), out);
                }
                W::If { then, r#else } => {
                    names_in_list(&then.borrow(), out);
                    if let Some(other) = r#else {
                        names_in_list(&other.borrow(), out);
                    }
                }
                W::Try { try_block, catches, catch_all } => {
                    names_in_list(&try_block.borrow(), out);
                    for (tag, handler) in catches {
                        add(tag, out);
                        names_in_list(&handler.borrow(), out);
                    }
                    if let Some(handler) = catch_all {
                        names_in_list(&handler.borrow(), out);
                    }
                }
                _ => {}
            }
        }
    }
    add(&format!("${}", function.name), out);
    for (name, param) in &function.params {
        if let Some(name) = name {
            add(name, out);
        }
        names_in_type(param, out);
    }
    for result in &function.results {
        names_in_type(result, out);
    }
    for (name, local) in &function.locals {
        add(name, out);
        names_in_type(local, out);
    }
    names_in_list(&function.body.borrow(), out);
}

// Wasm function and local names occupy different namespaces. A local such
// as $callback-1 must not import an unrelated private prelude function with
// the same spelling. Keep the full name census for types, but import only
// actual calls, function references, table elements and function exports.
pub(crate) fn function_references(list: &[W], out: &mut FunctionNames) {
    visit_function_references(list, &mut |name, _| {
        if !name.is_empty() && !out.contains(name) {
            out.insert(name.to_owned());
        }
    });
}

/// How a unit that takes a reference of the runtime function `name`, which it
/// may only call, imports it: under another name. The function of that name is
/// then the unit's own and calls it.
fn reference_wrapper(name: &str, import: &str) -> Result<(String, String)> {
    let signature = import
        .strip_prefix(&format!("(func {name}"))
        .and_then(|rest| rest.strip_suffix(')'))
        .with_context(|| format!("import of {name}"))?;
    let direct = format!("{name}{DIRECT_ONLY}");
    let mut wrapper = format!("(func {name}{signature}");
    for parameter in 0..signature.matches("(param ").count() {
        let _ = write!(wrapper, " local.get {parameter}");
    }
    let _ = writeln!(wrapper, " return_call {direct})");
    Ok((format!("(func {direct}{signature})"), wrapper))
}

/// The end of the name under which `reference_wrapper` imports a function.
pub(crate) const DIRECT_ONLY: &str = "$fs-direct-only";

/// Calls `visit` with each function `list` names and whether `ref.func` names
/// it (rather than a call). Raw text whose `ref.func` operand cannot be told
/// is visited with whatever follows it, or an empty name.
fn visit_function_references(list: &[W], visit: &mut impl FnMut(&str, bool)) {
    for instruction in list {
        match instruction {
            W::Call(name) | W::ReturnCall(name) => visit(name, false),
            W::RefFunc(name) => visit(name, true),
            W::Log => visit("$log", false),
            W::Identifier(raw) => {
                let mut words = raw.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')')).filter(|word| !word.is_empty());
                while let Some(word) = words.next() {
                    match word {
                        "call" | "return_call" => {
                            if let Some(name) = words.next() { visit(name, false); }
                        }
                        "ref.func" => visit(words.next().unwrap_or_default(), true),
                        // Such as a comment right after the instruction.
                        _ if word.starts_with("ref.func") => visit("", true),
                        _ => {}
                    }
                }
            }
            _ => crate::late_cleanup::for_each_list(instruction, |nested| visit_function_references(nested, visit)),
        }
    }
}

/// How a unit uses a function.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum FunctionUse {
    Called,
    /// An initializer, an element segment or an export names it, which
    /// declares it as well.
    Referenced,
    /// A function body takes its address: it needs `elem declare`.
    Taken,
}

/// The functions a unit uses, from one walk of its code.
#[derive(Default)]
struct FunctionUses {
    /// Each function used.
    names: HashMap<String, FunctionUse, foldhash::fast::RandomState>,
    /// A body has a `ref.func` whose operand is not a plain name.
    opaque: bool,
}

impl FunctionUses {
    fn add(&mut self, name: &str, new: FunctionUse) {
        match self.names.get_mut(name) {
            Some(known) => *known = new.max(*known),
            None => { self.names.insert(name.to_owned(), new); }
        }
    }

    fn body(&mut self, list: &[W]) {
        visit_function_references(list, &mut |name, taken| {
            if taken && !self.opaque {
                let plain = name.len() > 1 && name.starts_with('$')
                    && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-./:<=>?@\\^_`|~".contains(&b));
                self.opaque = !plain;
            }
            if !name.is_empty() {
                self.add(name, if taken { FunctionUse::Taken } else { FunctionUse::Called });
            }
        });
    }

    fn initializer(&mut self, list: &[W]) {
        visit_function_references(list, &mut |name, taken| {
            self.add(name, if taken { FunctionUse::Referenced } else { FunctionUse::Called });
        });
    }
}

/// Which of the runtime's types (`Manifest::types`) to define in a unit
/// whose text names `named`: those named, and the types their definitions
/// name, transitively.
fn used_types(manifest: &Manifest, named: &mut BTreeSet<String>) -> Vec<bool> {
    let mut used = vec![false; manifest.types.len()];
    loop {
        let mut added = false;
        for (index, (names, text)) in manifest.types.iter().enumerate() {
            if !used[index] && names.iter().any(|name| named.contains(name)) {
                used[index] = true;
                added = true;
                identifiers(text, named);
            }
        }
        if !added {
            return used;
        }
    }
}

/// Large units import at least this many functions before their function
/// imports are padded (`pad_imports`).
const PADDED_FUNCTION_IMPORTS: usize = 128;
/// The granularity of padded function imports, and of padded global imports
/// in a unit that imports at least twice as many globals.
const FUNCTION_IMPORT_BUCKET: usize = 64;
const GLOBAL_IMPORT_BUCKET: usize = 32;

/// Rounds a large unit's numbers of imported functions and globals up to a
/// multiple of a bucket, by importing the first one again under another
/// name after the others. Wasmtime places imported tables, globals and tags
/// in the instance's context after every imported function (and defined
/// globals after all imports), and compiled code addresses them by those
/// offsets: without padding, a new version of a script that imports one
/// more or one fewer runtime function moves every table, global and tag
/// access in the unit, and no function's native code can be reused from
/// the previous version. The duplicates come after
/// the imports they repeat, so no import's index changes. Small units keep
/// exactly their imports.
fn pad_imports(imports: &mut String) {
    let mut functions = 0;
    let mut globals = 0;
    let mut first_function = None;
    let mut first_global = None;
    for line in imports.lines() {
        if line.contains("\" (func ") || line.contains(" (func $") {
            functions += 1;
            first_function.get_or_insert_with(|| line.to_string());
        } else if line.contains(" (global $") {
            globals += 1;
            // A runtime global; the linker resolves `offscript:unit` ones itself.
            if !line.starts_with("(import \"offscript:unit\"") {
                first_global.get_or_insert_with(|| line.to_string());
            }
        }
    }
    let mut pad = |count: usize, bucket: usize, line: Option<String>, kind: &str| {
        let Some(line) = line else { return };
        // `(import "NS" "NAME" (func $name ...))`: rename only the declaration.
        let Some(at) = line.find(&format!("({kind} $")) else { return };
        let name_start = at + kind.len() + 2;
        let name_end = line[name_start..].find([' ', ')']).map_or(line.len(), |end| name_start + end);
        for index in count..count.next_multiple_of(bucket) {
            imports.push_str(&line[..name_start]);
            let _ = write!(imports, "$fs_layout_pad_{kind}_{index}");
            imports.push_str(&line[name_end..]);
            imports.push('\n');
        }
    };
    if functions >= PADDED_FUNCTION_IMPORTS {
        pad(functions, FUNCTION_IMPORT_BUCKET, first_function, "func");
    }
    if globals >= 2 * GLOBAL_IMPORT_BUCKET {
        pad(globals, GLOBAL_IMPORT_BUCKET, first_global, "global");
    }
}

/// The unit's module text: its runtime imports, the runtime's types and its
/// own, data, declarations, globals, functions and element segments.
/// Without `text`, only the declarations (the module without functions and
/// data, for `encode::encode`).
fn print_unit<'m>(
    module: &'m WatModule,
    manifest: &Manifest,
    baseline_globals: &HashSet<String>,
    entry: &Entry<'_>,
    text: bool,
) -> Result<UnitText<'m>> {
    let variant = match entry {
        Entry::Program { variant, .. } => Some(*variant),
        Entry::Dynamic => None,
    };
    let namespace = manifest.namespace();
    let native_extension=module.get_function("fs_web_asm_bits").is_some_and(|f| !f.body.borrow().is_empty());
    let native_exports:Vec<_>=module.exports.iter().filter(|(name,_,_)| name.starts_with(crate::wasm_import_entries::PREFIX) || name.starts_with(crate::tier2::EXPORT_PREFIX) || name.starts_with(crate::guard_stats::PREFIX) || name.starts_with(crate::call_feedback::XM_EXPORT_PREFIX) || native_extension && (
        name.starts_with("func/fs_web_asm_") || name.starts_with("global/fs_web_asm_") || name.starts_with("tag/fs_web_asm_") || name=="tag/JSException"
        || matches!(name.as_str(),"func/fs_external_buffer"|"func/fs_external_detach"|"table/fs_external_table"))).collect();
    let runtime_types: HashMap<&str, &str> = manifest
        .types
        .iter()
        .flat_map(|(names, text)| names.iter().map(move |name| (name.as_str(), text.as_str())))
        .collect();
    let mut body = String::new();
    // Types the unit adds; the runtime's own come from the manifest verbatim,
    // and the unit's view of them must agree. A definition structurally equal
    // to one already checked against this manifest has the same text.
    for definition in &module.types {
        let names = type_names(definition);
        if names.iter().any(|name| runtime_types.contains_key(name.as_str())) {
            if verified_print::type_known(&manifest.id, definition) {
                continue;
            }
            let text = type_text(definition);
            ensure!(
                names.iter().all(|name| runtime_types.get(name.as_str()) == Some(&text.as_str())),
                "unit type {} differs from the runtime's",
                names[0]
            );
            verified_print::remember_type(&manifest.id, definition);
            continue;
        }
        body.push_str(&type_text(definition));
    }
    for (tag,ty) in module.tags.iter() {
        if !manifest.tags.contains_key(tag.as_str()) {let _=writeln!(body,"(tag {tag} (type {ty}))");}
    }
    let mut defined_globals = HashSet::new();
    let mut globals: Vec<_> = module
        .globals
        .values()
        .filter(|g| !baseline_globals.contains(g.name.as_str()))
        .collect();
    globals.sort_by(|a, b| a.name.cmp(&b.name));
    let mut code = String::new();
    let mut texts = Vec::new();
    for global in globals {
        if matches!(global.name.as_str(), "$fs_unit_lazy_base" | "$fs_unit_record" | "$fs_unit_policy_threshold") || module.unit_data_base.is_some() && (global.name.starts_with("$fs_unit_data_") || global.name.starts_with("$fs_unit_code_") || global.name.starts_with("$fs_unit_source_") || global.name == "$fs_unit_key_table") {continue;}
        if let Some(existing) = manifest.globals.get(&global.name) {
            // Immutable pooled values may be shared; state never is. Units
            // regenerate the large constant pools (`fs_ascii_strings`,
            // `fs_small_numbers`, ...): compare them with the definition
            // already checked against this manifest instead of printing them.
            if !global.mutable && verified_print::global_known(&manifest.id, global, existing.hash) {
                continue;
            }
            let text = global_text(global);
            ensure!(
                !global.mutable && existing.hash == fnv(text.as_bytes()),
                "unit global {} conflicts",
                global.name
            );
            verified_print::remember_global(&manifest.id, global, existing.hash);
            continue;
        }
        let text = global_text(global);
        defined_globals.insert(global.name.clone());
        texts.push((global.name.clone(), text));
    }
    // In the previous version's order when the unit records its layout
    // (src/layout.rs); a hole is a global no code reads.
    let ordered = crate::layout::order(crate::layout::Space::Globals, texts.iter().map(|(name, text)| (name.to_string(), text.as_str())).collect());
    for (index, item) in ordered.iter().enumerate() {
        match item {
            Some((_, text)) => code.push_str(text),
            None => {
                let _ = write!(code, "(global $fs_layout_hole_{index} i32 (i32.const 0))");
            }
        }
        code.push('\n');
    }
    let mut defined_functions = HashSet::new();
    let mut functions = Vec::new();
    let mut function_code = String::new();
    let mut referenced = BTreeSet::new();
    let encoding = crate::encode::enabled();
    let mut named = FunctionNames::default();
    for function in module.functions() {
        let name = format!("${}", function.name);
        // The unit's top-level code has the same name as the runtime's.
        if let Some(existing) = manifest.functions.get(&name).filter(|_| name != "$init") {
            ensure!(existing.hash == fnv(function.to_string().as_bytes()), "unit function {name} conflicts");
            continue;
        }
        defined_functions.insert(name);
        functions.push(function);
        if text {
            function_code.push_str(&function.to_string());
        }
        if encoding {
            function_names(function, &mut named);
        }
    }
    let mut elements = String::new();
    for (name, table) in &module.function_tables {
        if table.functions.is_empty() {
            continue;
        }
        // Holes (src/layout.rs) are null entries.
        let holes = table.functions.iter().any(|name| name.is_empty());
        let _ = write!(elements, "(elem {} (ref {}{})", self::elements(name), if holes { "null " } else { "" }, table.signature);
        for function in &table.functions {
            if function.is_empty() {
                let _ = write!(elements, " (ref.null {})", table.signature);
            } else {
                let _ = write!(elements, " (ref.func {function})");
            }
        }
        elements.push_str(")\n");
    }
    identifiers(&code, &mut referenced);
    identifiers(&elements, &mut referenced);
    if encoding {
        if crate::encode::check() && text {
            let mut scanned = BTreeSet::new();
            identifiers(&function_code, &mut scanned);
            ensure!(scanned.len() == named.len() && scanned.iter().all(|name| named.contains(name)), "unit function names differ from their text's");
        }
        referenced.extend(named);
    } else {
        identifiers(&function_code, &mut referenced);
    }
    if variant == Some(Variant::Test262) {
        // Re-exported for the executor.
        referenced.insert("$fs_test_phase".into());
        referenced.insert("$fs_test_exception".into());
    }
    let mut function_uses = FunctionUses::default();
    for function in &functions { function_uses.body(&function.body.borrow()); }
    for global in module.globals.values().filter(|g| defined_globals.contains(&g.name)) {
        function_uses.initializer(&global.init);
    }
    for table in module.function_tables.values() {
        for name in &table.functions { function_uses.add(name, FunctionUse::Referenced); }
    }
    for (_, kind, name) in &module.exports {
        if kind == "func" { function_uses.add(name, FunctionUse::Referenced); }
    }
    let mut imports = String::new();
    #[cfg(test)]
    if referenced.contains("$fs_admit_set_shape") {
        let _ = writeln!(imports, "(import \"{namespace}\" \"func/fs_admit_set_shape\" (func $fs_admit_set_shape (param (ref null $PropertyMap) (ref null $PropertyShape))))");
    }
    if native_extension {imports.push_str("(import \"offscript:wasm\" \"bootstrap\" (func $fs_web_asm_bootstrap (param i32) (result i32)))\n");}
    let _ = writeln!(
        imports,
        "(import \"{namespace}\" \"memory\" (memory $memory {}))",
        manifest.memory_pages
    );
    // Declaring a function gives it a slot in the instance's function
    // references, so declare only those whose address a body takes. A unit
    // numbered like an earlier version (src/layout.rs) declares every function
    // it names: its placeholders are counted from that list.
    let declare_all = function_uses.opaque || crate::layout::active();
    let mut declared = Vec::new();
    // Function and global imports, each in index order.
    let mut function_imports: Vec<(String, String)> = Vec::new();
    let mut global_imports: Vec<(String, String)> = Vec::new();
    for (_,_,target) in &native_exports { referenced.insert(target.to_string()); }
    for name in &referenced {
        if matches!(name.as_str(), "$fs_unit_lazy_base" | "$fs_unit_record" | "$fs_unit_policy_threshold") || module.unit_data_base.is_some() && (name.starts_with("$fs_unit_data_") || name.starts_with("$fs_unit_code_") || name.starts_with("$fs_unit_source_") || name.as_str()=="$fs_unit_table_base" || name.as_str()=="$fs_unit_key_table") {
            global_imports.push((name.clone(), format!("(import \"offscript:unit\" \"{}\" (global {name} i32))\n",&name[1..])));
        }
        let used = function_uses.names.get(name).copied();
        let taken = declare_all || used == Some(FunctionUse::Taken);
        if let Some(function) = manifest.functions.get(name).filter(|_| used.is_some()) {
            if !defined_functions.contains(name) {
                let mut import = Cow::Borrowed(function.import);
                if used >= Some(FunctionUse::Referenced) && !manifest.referenced.contains(name) && !manifest.host_functions.contains(name) {
                    let (direct, wrapper) = reference_wrapper(name, &import)?;
                    import = Cow::Owned(direct);
                    code.push_str(&wrapper);
                }
                function_imports.push((name.clone(), format!(
                    "(import \"{namespace}\" \"func/{}\" {import})\n",
                    &name[1..],
                )));
            }
            if taken {
                declared.push(name.clone());
            }
        } else if defined_functions.contains(name) && taken {
            declared.push(name.clone());
        }
        if let Some(global) = manifest.globals.get(name) {
            if !defined_globals.contains(name.as_str()) {
                global_imports.push((name.clone(), format!(
                    "(import \"{namespace}\" \"global/{}\" {})\n",
                    &name[1..],
                    global.import
                )));
            }
        }
        if let Some(table) = manifest.tables.get(name) {
            let _ = writeln!(
                imports,
                "(import \"{namespace}\" \"table/{}\" (table {name} {} (ref null {})))",
                &name[1..],
                table.functions.len(),
                table.signature
            );
        }
        if let Some(ty) = manifest.tags.get(name) {
            let _ = writeln!(
                imports,
                "(import \"{namespace}\" \"tag/{}\" (tag {name} (type {ty})))",
                &name[1..]
            );
        }
    }
    // Functions referenced as values, in the previous version's order when
    // the unit records its layout (src/layout.rs). Wasmtime gives each a slot
    // in the instance's function references in this order, and `ref.func`
    // addresses its slot; a hole declares a placeholder function that
    // nothing calls (`finish_unit` adds them).
    let declared: Vec<String> = if crate::layout::active() {
        let mut placeholders = (0..).map(|index| format!("${}{index}", crate::layout::ESCAPE_HOLE)).take_while(|name| defined_functions.contains(name));
        crate::layout::order(crate::layout::Space::Declared, declared.iter().map(|name| (crate::layout::stable_name(name), name.as_str())).collect())
            .into_iter()
            .filter_map(|item| match item {
                Some((_, name)) => Some(name.to_string()),
                // Without a placeholder left, later slots move.
                None => placeholders.next(),
            })
            .collect()
    } else {
        declared
    };
    for (space, list) in [(crate::layout::Space::FunctionImports, &function_imports), (crate::layout::Space::GlobalImports, &global_imports)] {
        let ordered = crate::layout::order(space, list.iter().map(|(name, line)| (name.clone(), line.as_str())).collect());
        // A hole repeats a runtime import of its kind (the first), so that
        // later ones keep their indices.
        let template = list.iter().find(|(_, line)| !line.starts_with("(import \"offscript:unit\"")).map(|(name, line)| (name, line));
        for (index, item) in ordered.iter().enumerate() {
            match (item, template) {
                (Some((_, line)), _) => imports.push_str(line),
                (None, Some((name, line))) => imports.push_str(&line.replacen(&format!("{name} "), &format!("$fs_layout_hole_import_{index} "), 1).replacen(&format!("{name})"), &format!("$fs_layout_hole_import_{index})"), 1)),
                (None, None) => {}
            }
        }
    }
    pad_imports(&mut imports);
    // The runtime's types this unit names, with the types they name, in the
    // runtime's order; each a whole recursion group, as the runtime defines
    // it, so each stays canonically the runtime's.
    let mut named = referenced.clone();
    for text in [&imports, &body, &code, &elements] {
        identifiers(text, &mut named);
    }
    let used_types = used_types(manifest, &mut named);
    // A unit numbered like an earlier version (src/layout.rs) defines every
    // runtime type, so that a type's index does not depend on which types
    // this version happens to use.
    let all_types = crate::layout::active();
    let mut head = String::from("(module\n");
    head.push_str(&imports);
    for (index, (_, text)) in manifest.types.iter().enumerate() {
        if used_types[index] || all_types {
            head.push_str(text);
        }
    }

    head.push_str(&body);
    let mut declare = String::new();
    if !declared.is_empty() {
        declare.push_str("(elem declare func");
        for name in &declared {
            declare.push(' ');
            declare.push_str(name);
        }
        declare.push_str(")\n");
    }
    let mut exports = String::new();
    if native_extension {
        exports.push_str("(export \"memory\" (memory $memory))\n");
    }
    for (name,kind,target) in &native_exports {
        let _=writeln!(exports,"(export \"{name}\" ({kind} {target}))");
    }
    match variant {
        Some(variant) => {
            exports.push_str("(export \"wasi:cli/run@0.2.1#run\" (func $fs_unit_run))\n");
            exports.push_str("(export \"memory\" (memory $memory))\n");
            if module.globals.contains_key("$fs_unit_lazy_key") {
                let _ = writeln!(exports, "(export \"{}\" (global $fs_unit_lazy_key))", crate::lazy::KEY_EXPORT);
            }
            if module.get_function("fs_page_start").is_some() {
                for (export, item) in [
                    (PAGE_START, "func $fs_page_start"),
                    (PAGE_SCRIPT, "func $fs_page_script"),
                    (PAGE_FINISH, "func $fs_page_finish"),
                    (PAGE_INLINE, "func $fs_page_inline"),
                    (PAGE_LINKED, "func $fs_page_linked"),
                    (PAGE_SCRIPTS, "global $fs_page_scripts"),
                    (PAGE_FAILURES, "global $fs_page_failures"),
                ] {
                    let _ = writeln!(exports, "(export \"{export}\" ({item}))");
                }
            }
            if variant == Variant::Test262 {
                for name in ["fs_test_phase", "fs_test_exception"] {
                    let _ =
                        writeln!(exports, "(export \"offscript.test.{name}\" (global ${name}))");
                }
            }
        }
        None => {
            exports.push_str("(export \"offscript.dynamic\" (func $fs_dynamic_run))\n");
            exports.push_str("(export \"offscript.dynamic.link\" (func $fs_dynamic_link))\n");
        }
    }
    exports.push_str(")\n");
    let wat = text.then(|| {
        let mut wat = head.clone();
        if let Entry::Program { data, more, .. } = entry {
            // Large data goes into the binary directly (`fill_unit_data`)
            // rather than through three characters of text per byte.
            let data = if data.len() >= BINARY_DATA_BYTES && more.is_empty() { &[][..] } else { *data };
            wat.push_str(&format!("(data {UNIT_DATA} \""));
            for byte in data {
                let _ = write!(wat, "\\{byte:02x}");
            }
            wat.push_str("\")\n");
            for (index, data) in more.iter().enumerate() {
                wat.push_str(&format!("(data {} \"", unit_data_segment(index + 1)));
                for byte in data {
                    let _ = write!(wat, "\\{byte:02x}");
                }
                wat.push_str("\")\n");
            }
        }
        wat.push_str(&declare);
        wat.push_str(&code);
        wat.push_str(&function_code);
        wat.push_str(&elements);
        wat.push_str(&exports);
        wat
    });
    // The declarations keep the text's relative order of every index space
    // (`encode::encode` appends the functions and data).
    let mut declarations = head;
    declarations.push_str(&declare);
    declarations.push_str(&code);
    declarations.push_str(&elements);
    declarations.push_str(&exports);
    Ok(UnitText { declarations, functions, wat })
}

/// A program unit's instructions from which encoding frees each function's
/// body once converted: where the two trees would be large together.
const RELEASE_INSTRUCTIONS: usize = 1_000_000;

/// Encode a unit: from its syntax trees, or through its text when that
/// fails (or for `OFFSCRIPT_CHECK_ENCODE`, both). Returns the WAT when
/// it was printed.
fn emit_unit(
    module: &WatModule,
    manifest: &Manifest,
    baseline_globals: &HashSet<String>,
    entry: Entry<'_>,
) -> Result<(String, Vec<u8>)> {
    #[cfg(test)]
    if std::env::var_os("FS_ADMISSION_STUDY").is_some() {
        crate::dynamic::admission_probe::observe_unit(module, |name| {
            manifest.functions.get(&format!("${name}")).is_none()
        });
    }
    crate::realms::specialize_native_templates(module);
    let shared = module.function_tables.get(tarnik_ast::NameText::new("$fs_js_code_table"))
        .is_some_and(|table| table.functions.iter().any(|entry| {
            entry.trim_start_matches('$').starts_with("fs_args_entry_")
                && module.get_function(entry).is_some_and(|function| matches!(function.body.borrow().as_slice(),
                    [W::GlobalGet(code), W::LocalSet(_), ..] if code == "$fs_scalar_code"))
        }));
    let encoding = crate::encode::enabled();
    let text = !encoding || crate::encode::check() || std::env::var_os("OFFSCRIPT_UNITS_DUMP").is_some();
    let printed = crate::timings::time("print", || print_unit(module, manifest, baseline_globals, &entry, text))?;
    let mut wasm = None;
    let more_names: Vec<String> = match entry {
        Entry::Program { more, .. } => (1..=more.len()).map(|index| unit_data_segment(index)[1..].to_string()).collect(),
        Entry::Dynamic => Vec::new(),
    };
    if encoding {
        let segments: Vec<_> = match entry {
            Entry::Program { data, more, .. } => {
                let mut segments = vec![crate::encode::Segment::Passive { name: &UNIT_DATA[1..], bytes: data }];
                for (index, bytes) in more.iter().enumerate() {
                    segments.push(crate::encode::Segment::Passive { name: more_names[index].as_str(), bytes });
                }
                segments
            }
            Entry::Dynamic => Vec::new(),
        };
        // A program's module is dropped after encoding: free each body once
        // converted when the unit is large (`encode::encode`).
        let release = matches!(entry, Entry::Program { .. })
            && printed
                .functions
                .iter()
                .map(|function| tarnik_ast::instruction_count(&function.body.borrow()))
                .sum::<usize>()
                >= RELEASE_INSTRUCTIONS;
        match crate::timings::time("encode", || {
            if text { crate::encode::encode(&printed.declarations, &printed.functions, &segments, release) }
            else { crate::encode::encode_consuming_stream(&printed.declarations, &printed.functions, &segments, release) }
        }) {
            Ok(bytes) => wasm = Some(bytes),
            // Bodies freed in encoding cannot be printed.
            Err(error) if release => return Err(error),
            Err(error) => crate::encode::report(&error),
        }
    }
    let wat = match printed.wat {
        Some(wat) => Some(wat),
        None if wasm.is_none() => print_unit(module, manifest, baseline_globals, &entry, true)?.wat,
        None => None,
    };
    let wat = match wat {
        Some(wat) => {
            crate::timings::size("unit WAT", wat.len());
            let wat = crate::timings::time("exception modernization", || crate::exceptions::modernize(&wat))?;
            dump("unit", &wat);
            wat
        }
        None => String::new(),
    };
    // The text leaves large data out (`print_unit`).
    let parse = |wat: &str| -> Result<Vec<u8>> {
        let wasm = wat::parse_str(wat)?;
        match entry {
            Entry::Program { data, more, .. } if data.len() >= BINARY_DATA_BYTES && more.is_empty() => fill_unit_data(wasm, data),
            _ => Ok(wasm),
        }
    };
    let wasm = match wasm {
        Some(wasm) => {
            if crate::encode::check() {
                crate::encode::compare(&wasm, &parse(&wat)?)?;
            }
            wasm
        }
        None => crate::timings::time("WAT to Wasm", || parse(&wat))?,
    };
    // A unit numbered like an earlier version (src/layout.rs) has its type
    // count padded too: Wasmtime defines each tag's exception type after
    // the module's types, and code that throws or catches addresses it by
    // that index.
    let wasm = if crate::layout::active() { pad_type_section(wasm, TYPE_BUCKET)? } else { wasm };
    let mut wasm = wasm;
    // Requirements, not trusted effect assertions: the linker refuses any
    // substitution whose actual native function lacks the independently proven
    // effect. No host import is ever inferred safe by name.
    let mut requirements = Vec::new();
    let mut runtime_functions = Vec::new();
    let mut index = 0u32;
    let namespace = manifest.namespace();
    for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
        if let wasmparser::Payload::ImportSection(imports) = payload? {
            for import in imports.into_imports() {
                let import = import?;
                if matches!(import.ty, wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)) {
                    if import.module == namespace
                        && import.name.strip_prefix("func/").is_some_and(|name| manifest.non_collecting.contains(&format!("${name}")))
                    { requirements.extend_from_slice(&index.to_le_bytes()); }
                    if import.module == namespace
                        && import.name.strip_prefix("func/").is_some_and(|name| !manifest.host_functions.contains(&format!("${name}")))
                    { runtime_functions.push(index); }
                    index += 1;
                }
            }
        }
    }
    if !requirements.is_empty() {
        use wasm_encoder::Encode as _;
        wasm.push(0);
        wasm_encoder::CustomSection {
            name: "offscript.non-collecting-imports.v1".into(),
            data: requirements.into(),
        }.encode(&mut wasm);
    }
    one_instance_section(&mut wasm, &runtime_functions);
    // Shared entries use an internal integer channel. Epoch/call hooks only
    // receive StoreHookState and cannot mutate Wasm state; guest-debug hooks
    // have a stronger interface and are incompatible with this entry ABI.
    if shared {
        use wasm_encoder::Encode as _;
        wasm.push(0);
        wasm_encoder::CustomSection { name: "offscript.non-reentrant-entries.v1".into(), data: (&[][..]).into() }.encode(&mut wasm);
    }
    // Binary-only diagnostics avoid printing a large WAT tree, and preserve
    // invalid output for inspection before the embedder's validation rejects it.
    if let Some(directory) = std::env::var_os("OFFSCRIPT_UNITS_WASM_DUMP") {
        let path = std::path::Path::new(&directory)
            .join(format!("unit-{:016x}.wasm", fnv(&wasm)));
        std::fs::write(&path, &wasm).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok((wat, wasm))
}

/// Require that the function imports with these indices all belong to one
/// instance, the runtime's. Wasmtime checks it, and then loads the context
/// that every call to the runtime passes from one place.
pub(crate) fn one_instance_section(wasm: &mut Vec<u8>, functions: &[u32]) {
    use wasm_encoder::Encode as _;
    let Some(last) = functions.iter().max() else { return };
    let mut bits = vec![0u8; *last as usize / 8 + 1];
    for index in functions {
        bits[*index as usize / 8] |= 1 << (index % 8);
    }
    wasm.push(0);
    wasm_encoder::CustomSection { name: "offscript.one-instance-imports.v1".into(), data: bits.into() }.encode(wasm);
}

/// Whether a released unit's data may be reclaimed (`dynamic::regions`):
/// eval code and plain `Function` bodies that define no generator or async
/// function, or (on the direct path) that do and mark their regions to wait
/// for a census of suspended interpreter frames (`dynamic::regions`). A
/// suspended activation keeps its function record's address, not its
/// Function object. The direct path asks its function catalog
/// (`tier0::direct::may_suspend`); the unit pipeline, which has none at
/// hand, excludes them by text (`reclaimable_request`).
fn reclaimable_kind(request: &DynamicRequest) -> bool {
    matches!(request.kind, DynamicKind::Function | DynamicKind::Eval | DynamicKind::DirectEval)
}

/// Conservative by text: `async`, `await`, `yield`, or a `*` that is not a
/// binary operator.
pub(crate) fn reclaimable_request(request: &DynamicRequest) -> bool {
    reclaimable_kind(request) && !may_suspend(&request.parameters) && !may_suspend(&request.body)
}

fn may_suspend(text: &str) -> bool {
    // One pass: eval sources can be large and this runs for each one.
    let bytes = text.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$') || b >= 0x80;
    let star = |at: usize| {
        let end = bytes[..at].iter().rposition(|byte| !byte.is_ascii_whitespace()).map_or(0, |at| at + 1);
        let start = bytes[..end].iter().rposition(|&b| !word(b)).map_or(0, |at| at + 1);
        // After an operand, or the first `*` of `**`, it is not a
        // generator star (one after a comment may be); after `function`
        // or `static` it is.
        match bytes[..end].last() {
            None => true,
            Some(_) if start < end => matches!(&bytes[start..end], b"function" | b"static"),
            Some(&b) => !matches!(b, b')' | b']' | b'"' | b'\'' | b'`' | b'*'),
        }
    };
    bytes.iter().enumerate().any(|(at, &byte)| match byte {
        b'a' => bytes[at..].starts_with(b"async") || bytes[at..].starts_with(b"await"),
        b'y' => bytes[at..].starts_with(b"yield"),
        b'*' => star(at),
        _ => false,
    })
}

/// Source compiled while a program runs: CreateDynamicFunction's kinds and
/// PerformEval.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DynamicKind {
    Function,
    Generator,
    AsyncFunction,
    AsyncGenerator,
    Eval,
    /// `eval(...)` resolving to %eval%, in its caller's environment.
    DirectEval,
    /// A module's source; `parameters` is its host key.
    Module,
    /// A module named by `body`, imported by the module keyed `parameters`:
    /// the host resolves and reads it, then compiles it as `Module`.
    ModuleLoad,
    /// A script evaluated in the running realm's global environment
    /// (ScriptEvaluation, for `$262.evalScript`); its result is its
    /// completion value.
    Script,
    /// A function with these parameters and body whose scope is a chain of
    /// host-supplied object environments in front of the global
    /// environment, as an inline event handler's.
    /// The caller context (`fs_scoped_function`) holds the chain.
    ScopedFunction,
}

impl DynamicKind {
    pub fn from_i32(kind: i32) -> Option<Self> {
        Some(match kind {
            0 => Self::Function,
            1 => Self::Generator,
            2 => Self::AsyncFunction,
            3 => Self::AsyncGenerator,
            4 => Self::Eval,
            5 => Self::DirectEval,
            6 => Self::Module,
            7 => Self::ModuleLoad,
            8 => Self::Script,
            9 => Self::ScopedFunction,
            _ => return None,
        })
    }

    fn prefix(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::Generator => "function*",
            Self::AsyncFunction => "async function",
            Self::AsyncGenerator => "async function*",
            Self::ScopedFunction => "function",
            Self::Eval | Self::DirectEval | Self::Module | Self::ModuleLoad | Self::Script => "",
        }
    }
}

/// What a running program's link state contributes to a dynamic unit.
#[derive(Clone, Serialize, Deserialize)]
pub struct DynamicRequest {
    pub kind: DynamicKind,
    /// For direct eval: whether the caller is strict code, and whether its
    /// variable environment is a function's rather than the global one.
    pub strict_caller: bool,
    pub in_function: bool,
    /// The call is in a non-arrow function's parameter list.
    pub in_parameters: bool,
    /// The caller's function context: a derived constructor (super calls),
    /// a class field initializer (no `arguments`), its own new.target, a
    /// home object (super properties), an enclosing class (private names).
    pub in_derived_constructor: bool,
    pub in_field_initializer: bool,
    pub has_new_target: bool,
    pub in_method: bool,
    pub in_class: bool,
    /// The call is inside `with`: names resolve through object environments.
    pub in_with: bool,
    /// The eval is in the parameter expressions of a function or arrow.
    pub in_parameter_expressions: bool,
    pub parameters: String,
    pub body: String,
    /// Names the program has already made canonical: its units', earlier
    /// dynamic units' and its run-time names. The runtime's own come from the
    /// manifest. Shared with
    /// the store's cache of them (`dynamic::link_names`).
    pub names: std::sync::Arc<Vec<(u32, Vec<u8>)>>,
    /// Which store's names these are, and the generation of its name list:
    /// within one generation a list only grows (`store_names`).
    pub names_key: (u64, u64),
    /// Where the unit's data will be placed.
    pub data_start: u32,
    /// Where new strings go instead of among the unit's other data, so the
    /// rest can be reclaimed (`dynamic::names_segment`); the direct path only.
    #[serde(default)]
    pub names_start: Option<u32>,
    /// The code tables' current length.
    pub table_length: usize,
    /// Optional per-function parameter-kind feedback (by source byte span)
    /// carried from `TierUpHistory` into whole-script precompile.
    /// Excluded from `DynamicRequest`'s positional postcard wire format so
    /// pre-change `ScriptSnapshot` blobs remain decodable; `ScriptSnapshot::encode`
    /// appends a tagged extension after the binding key when non-empty.
    #[serde(skip)]
    pub param_feedback: crate::param_feedback::ScriptTable,
    /// Optional same-script call targets. Serialized only by ScriptSnapshot.
    #[serde(skip)]
    pub script_call_feedback: crate::call_feedback::script::ScriptTable,
}

pub struct DynamicUnit {
    pub wasm: Vec<u8>,
    /// Bytes to place at the request's `data_start`.
    pub data: Vec<u8>,
    /// The unit's new names, which become canonical when it is linked.
    pub names: Vec<(u32, Vec<u8>)>,
    /// Holds on the text of the scripts its functions come from, which
    /// `Function.prototype.toString` reads while they live
    /// (`script_sources::transient`).
    pub sources: Vec<crate::script_sources::HeldScript>,
}

pub(crate) const DATA_LITERAL_KEYS: &str = "offscript.data-literal-keys.v1";

/// Relocations of encoded member keys: (byte position in unit data, name
/// offset). A linker can leave a map-local name unregistered and tag just
/// its encoded uses for the runtime's string-key fallback.
pub(crate) fn data_literal_keys(wasm: &[u8]) -> Result<Vec<(u32, u32)>> {
    let mut keys = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let wasmparser::Payload::CustomSection(section) = payload? {
            if section.name() == DATA_LITERAL_KEYS {
                ensure!(section.data().len() % 8 == 0, "invalid encoded key relocations");
                for entry in section.data().chunks_exact(8) {
                    keys.push((u32::from_le_bytes(entry[..4].try_into()?), u32::from_le_bytes(entry[4..].try_into()?)));
                }
            }
        }
    }
    Ok(keys)
}

/// The offsets among `names` that a unit's code, its encoded `wasm`, uses
/// only to make string values: every `i32.const OFFSET` is followed by
/// `i32.const LENGTH` and `struct.new $StaticString` or a call of the
/// imported `new_static_string`, in a function or a global's initializer.
/// A property key or binding name is a bare `i32.const OFFSET` argument,
/// while encoded literal member keys carry relocations in a custom section:
/// the linker can leave those map-local and use the string-key fallback.
/// A string value used as a key at run time is looked up by its
/// text (`get_data_offset_static_str`), so it need not be a canonical name.
/// Offsets mentioned by neither code nor key relocations are no evidence
/// and are left out.
pub(crate) fn value_names(wasm: &[u8], names: &[u32]) -> Vec<u32> {
    value_uses(wasm, names).unwrap_or_default()
}

fn value_uses(wasm: &[u8], names: &[u32]) -> Result<Vec<u32>> {
    use wasmparser::{KnownCustom, Name, Operator, OperatorsReader, Payload, TypeRef};
    #[derive(Clone, Copy, PartialEq)]
    enum Op {
        Const(u32),
        StructNew(u32),
        Call(u32),
        Other,
    }
    let wanted: HashSet<u32> = names.iter().copied().collect();
    let mut readers: Vec<OperatorsReader<'_>> = Vec::new();
    let mut encoded_keys = Vec::new();
    let mut tier0_uses = Vec::new();
    let (mut imported, mut new_static, mut static_type) = (0_u32, None, None);
    let mut globals=Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload? {
            Payload::ImportSection(section) => {
                for import in section.into_imports() {
                    let import = import?;
                    if matches!(import.ty,TypeRef::Global(_)) {globals.push(if import.module=="offscript:unit" {import.name.strip_prefix("fs_unit_data_").and_then(|offset|offset.parse::<u32>().ok())}else{None});}
                    if matches!(import.ty, TypeRef::Func(_) | TypeRef::FuncExact(_)) {
                        if import.name == "func/new_static_string" {
                            new_static = Some(imported);
                        }
                        imported += 1;
                    }
                }
            }
            Payload::GlobalSection(section) => {
                for global in section {
                    readers.push(global?.init_expr.get_operators_reader());
                }
            }
            Payload::CodeSectionEntry(body) => readers.push(body.get_operators_reader()?),
            Payload::CustomSection(section) => {
                if section.name() == crate::tier0::linked::NAMES_SECTION {
                    ensure!(section.data().len() % 5 == 0, "invalid tier0 name uses");
                    for entry in section.data().chunks_exact(5) {
                        ensure!(entry[4] <= 1, "invalid tier0 name use kind");
                        tier0_uses.push((u32::from_le_bytes(entry[..4].try_into()?), entry[4] != 0));
                    }
                }
                if section.name() == DATA_LITERAL_KEYS {
                    ensure!(section.data().len() % 8 == 0, "invalid encoded key relocations");
                    for entry in section.data().chunks_exact(8) {
                        encoded_keys.push(u32::from_le_bytes(entry[4..].try_into()?));
                    }
                }
                if let KnownCustom::Name(subsections) = section.as_known() {
                    for subsection in subsections {
                        if let Name::Type(map) = subsection? {
                            for naming in map {
                                let naming = naming?;
                                if naming.name == "StaticString" {
                                    static_type = Some(naming.index);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    // 1: seen, always as a value; 2: some other use.
    let mut uses: HashMap<u32, u8> = HashMap::with_capacity(names.len());
    let mut note = |offset: u32, value: bool| {
        let state = uses.entry(offset).or_insert(1);
        if !value {
            *state = 2;
        }
    };
    for (offset, value) in tier0_uses { if wanted.contains(&offset) { note(offset, value); } }
    for offset in encoded_keys {
        if wanted.contains(&offset) { note(offset, true); }
    }
    for mut reader in readers {
        // The two operators before the current one.
        let mut window = [Op::Other, Op::Other];
        while !reader.eof() {
            let op = match reader.read()? {
                Operator::I32Const { value } => Op::Const(value as u32),
                Operator::GlobalGet { global_index } => globals.get(global_index as usize).copied().flatten().map_or(Op::Other,Op::Const),
                Operator::StructNew { struct_type_index } => Op::StructNew(struct_type_index),
                Operator::Call { function_index } => Op::Call(function_index),
                _ => Op::Other,
            };
            if let Op::Const(offset) = window[0] {
                if wanted.contains(&offset) {
                    let makes_string = matches!(window[1], Op::Const(_))
                        && (matches!(op, Op::StructNew(index) if Some(index) == static_type)
                            || Some(op) == new_static.map(Op::Call));
                    note(offset, makes_string);
                }
            }
            window = [window[1], op];
        }
        for op in window {
            if let Op::Const(offset) = op {
                if wanted.contains(&offset) {
                    note(offset, false);
                }
            }
        }
    }
    Ok(names.iter().copied().filter(|offset| uses.get(offset) == Some(&1)).collect())
}

#[derive(Debug)]
pub enum DynamicError {
    /// The source is not valid; the program sees a SyntaxError.
    Syntax(String),
    /// Valid source this compiler cannot compile.
    Unsupported(String),
}

/// CreateDynamicFunction parses the parameters and the body on their own,
/// so neither can close the other's syntax early: each must form exactly one
/// function expression of the requested kind.
fn check_function_text(kind: DynamicKind, source: &str) -> std::result::Result<(), DynamicError> {
    crate::early_errors::function(source, kind).map_err(DynamicError::Syntax)
}

impl Runtime {
    /// Compile source that a running program supplied, as a unit linked
    /// against this runtime and the program's link state. Must run on a
    /// compiler thread.
    pub fn compile_dynamic(
        &self,
        request: &DynamicRequest,
    ) -> std::result::Result<DynamicUnit, DynamicError> {
        self.compile_dynamic_tracked(request,false,false,None).map(|compiled|compiled.unit)
    }
    /// Only fixed, trusted native facade code is cached. Author Wasm bytes
    /// never enter this path. Concrete placement and canonical names guard
    /// reuse; the ordinary private unit cache bounds total retention.
    pub(crate) fn compile_web_assembly(&self,request:&DynamicRequest,names_digest:&[u8;32],disk:bool)->Result<DynamicUnit> {
        use sha2::{Digest,Sha256};
        let mut hash=Sha256::new();hash.update(b"offscript-native-webassembly-v1\0");
        hash.update(self.manifest.id.as_bytes());hash.update(request.data_start.to_le_bytes());
        hash.update((request.table_length as u64).to_le_bytes());hash.update(names_digest);
        let name=unit_tokens().map(|(_,build)|format!("unit-v{VERSION}{build}-webassembly-{:x}.bin",hash.finalize()));
        let files=disk.then(FileStore::open).flatten();
        if let (Some(files),Some(name))=(&files,&name) {
            if let Some(record)=files.read(name,2<<20) {
                type Record<'a>=(&'a [u8],&'a [u8],Vec<(u32,&'a [u8])>);
                if let Ok((wasm,data,names))=postcard::from_bytes::<Record<'_>>(&record) {
                    if wasm.starts_with(b"\0asm") && names.len()<=256 {
                        return Ok(DynamicUnit {wasm:wasm.to_vec(),data:data.to_vec(),names:names.into_iter().map(|(at,text)|(at,text.to_vec())).collect(),sources:Vec::new()});
                    }
                }
            }
        }
        let unit=compile_dynamic_unit(self,request,Unit::NativeWebAssembly,Text {parsed:"",shown:None},Interner::default(),true,false,None)?.unit;
        if unit.sources.is_empty() && let (Some(files),Some(name))=(&files,&name) {
            let record=postcard::to_allocvec(&(crate::dynamic::MetadataBytes(&unit.wasm),crate::dynamic::MetadataBytes(&unit.data),&unit.names))?;
            if record.len()<=2<<20 {let _=files.write(name,&record);}
        }
        Ok(unit)
    }
    pub(crate) fn compile_script_for_cache(&self,request:&DynamicRequest)->std::result::Result<CompiledLazyUnit,DynamicError> {
        self.compile_dynamic_tracked(request,true,false,None)
    }
    pub(crate) fn compile_lazy_script(&self, request: &DynamicRequest, independent: bool, lazy: &crate::lazy::LazyOptions) -> std::result::Result<CompiledLazyUnit, DynamicError> {
        // Direct tiered preparation borrows source and derives its placement
        // separately. Only the native fallback needs an owned rebased request.
        let mut rebased;
        let request = if independent && (request.kind != DynamicKind::Script || !lazy.tier_threshold.is_some_and(|n| n != 0)) {
            rebased = request.clone();
            let placement = self.independent_layout();
            rebased.data_start = placement.0;
            rebased.table_length = placement.1;
            rebased.names = Default::default();
            rebased.names_key = (0, 0);
            &rebased
        } else { request };
        self.compile_dynamic_tracked(request, true, independent, Some(lazy))
    }
    pub(crate) fn compile_native_lazy_eval(&self, request: &DynamicRequest) -> std::result::Result<CompiledLazyUnit, DynamicError> {
        if request.in_with || !request.parameters.is_empty() {
            return self.compile_dynamic_tracked(request, false, false, None);
        }
        let lazy = crate::lazy::LazyOptions::from_env().map_err(|error| DynamicError::Unsupported(error.to_string()))?;
        self.compile_dynamic_tracked(request, false, false, Some(&crate::lazy::LazyOptions {
            tier_threshold: None, ..lazy
        }))
    }
    pub(crate) fn compile_tiered_eval(&self, request: &DynamicRequest, threshold: u32) -> std::result::Result<CompiledLazyUnit, DynamicError> {
        self.compile_dynamic_tracked(request, false, false, Some(&crate::lazy::LazyOptions {
            tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default()
        }))
    }
    pub(crate) fn independent_layout(&self)->(u32,usize) {
        // The encoded runtime may reserve another page after its name/data
        // payload. Originating an independent unit inside that reservation
        // forces every descriptor pointer to relocate on an ordinary visit.
        ((u64::from(self.manifest.data_end).div_ceil(65536)
            .max(u64::from(self.manifest.memory_pages)) * 65536) as u32,
          self.manifest.tables.get("$fs_js_code_table").map_or(0,|table|table.functions.len()))
    }
    pub(crate) fn compile_independent_script(&self,request:&DynamicRequest)->std::result::Result<CompiledLazyUnit,DynamicError> {self.compile_dynamic_tracked(request,true,true,None)}
    pub(crate) fn compile_dynamic_tracked(&self,request:&DynamicRequest,track:bool,relocatable:bool,lazy:Option<&crate::lazy::LazyOptions>)->std::result::Result<CompiledLazyUnit,DynamicError> {
        let unsupported = |error: anyhow::Error| DynamicError::Unsupported(format!("{error:#}"));
        if request.kind == DynamicKind::Script {
            if let Some(policy) = lazy.filter(|policy| policy.tier_threshold.is_some_and(|threshold| threshold != 0)) {
                if let Some(unit) = compile_direct_script(self, request, policy, track, relocatable).map_err(|error| {
                    if let Some(syntax) = error.downcast_ref::<crate::tier0::direct::Syntax>() {
                        DynamicError::Syntax(syntax.to_string())
                    } else { unsupported(error) }
                })? {
                    return Ok(unit);
                }
            }
        }
        if request.kind == DynamicKind::Script && lazy.is_some_and(|policy| policy.tier_threshold.is_some_and(|t| t != 0)) {
            return Err(DynamicError::Unsupported("tiered script preparation attempted native frontend".into()));
        }
        // Sloppy indirect eval code without top-level lexical declarations
        // is global code whose declarations are configurable: the direct
        // oxc-to-data path that scripts and Function constructors take
        // (`tier0::direct::emit_showing`), with no unit pipeline and no
        // native root. Anything it does not represent takes the path below.
        if request.kind == DynamicKind::Eval && !request.in_with && !may_start_with_directive(&request.body)
            && let Some(policy) = lazy.filter(|policy| policy.tier_threshold.is_some_and(|threshold| threshold != 0))
        {
            match compile_direct_source(self, request, policy, track, relocatable, &request.body, None) {
                Ok(Some(unit)) => {
                    if crate::lazy::stats() { eprintln!("offscript-eval-path: direct bytes={}", request.body.len()); }
                    return Ok(unit);
                }
                Ok(None) => {}
                Err(error) => if let Some(syntax) = error.downcast_ref::<crate::tier0::direct::Syntax>() {
                    return Err(DynamicError::Syntax(syntax.to_string()));
                },
            }
        }
        // Direct eval code that declares nothing and reads nothing from its
        // caller (no free identifier, no `this`: JSON-like literals, pure
        // expressions over their own closures) evaluates as indirect eval
        // code would, when the caller is sloppy (a strict caller makes the
        // code strict). Every error, including script-goal syntax errors that
        // a direct eval context permits (`new.target`), takes the path below.
        if request.kind == DynamicKind::DirectEval && !request.strict_caller && !request.in_with
            && !may_start_with_directive(&request.body) && !likely_declares(&request.body)
            && let Some(policy) = lazy.filter(|policy| policy.tier_threshold.is_some_and(|threshold| threshold != 0))
            && let Ok(Some(unit)) = compile_direct_source(self, request, policy, track, relocatable, &request.body, None)
        {
            if crate::lazy::stats() { eprintln!("offscript-eval-path: direct-independent bytes={}", request.body.len()); }
            return Ok(unit);
        }
        if crate::lazy::stats() && matches!(request.kind, DynamicKind::Eval | DynamicKind::DirectEval) {
            eprintln!("offscript-eval-path: unit kind={} bytes={}", if request.kind == DynamicKind::Eval { "indirect" } else { "direct" }, request.body.len());
        }
        // Every eval keeps one checked Oxc owner. Interpreter-ineligible
        // children use its native lowering with the same caller environment.
        if matches!(request.kind, DynamicKind::Eval | DynamicKind::DirectEval) {
            let private_names: Vec<_> = request.parameters.split('\n').filter(|name| !name.is_empty()).collect();
            let context = if request.kind == DynamicKind::DirectEval { crate::early_errors::Context {
                private_names: &private_names,
                forbid_arguments_var: request.in_parameters,
                strict: request.strict_caller,
                new_target: request.has_new_target,
                super_property: request.in_method,
                super_call: request.in_derived_constructor,
                no_arguments: request.in_field_initializer,
            } } else { Default::default() };
            let arena = crate::preparation_memory::Arena::new();
            let script = if !request.in_with && lazy.is_some_and(|policy| policy.tier_threshold.is_some_and(|t| t != 0)) {
                crate::oxc_native::Script::prepare_tiered_eval(&arena, &request.body, context)
            } else if lazy.is_some_and(|policy| policy.tier_threshold.is_none()) {
                crate::oxc_native::Script::prepare_native_lazy_eval(&arena, &request.body, context)
            } else {
                crate::oxc_native::Script::prepare_eval(&arena, &request.body, context)
            }.map_err(|error| if error.is::<crate::oxc_native::Syntax>() {
                DynamicError::Syntax(error.to_string())
            } else { unsupported(error) })?;
            if let Some(script) = script {
                // Value-only evals have nothing to defer. Keep the ordinary
                // unit path instead of allocating lazy bookkeeping for them.
                let lazy = lazy.filter(|policy| policy.tier_threshold.is_some() || script.catalog.functions.len() > 1);
                let text = Text { parsed: &request.body, shown: None };
                return compile_dynamic_unit(self, request, Unit::OxcScript(script, &arena), text,
                    Interner::default(), track, relocatable, lazy).map_err(unsupported);
            }
            crate::early_errors::validate(&request.body, false, context).map_err(DynamicError::Syntax)?;
            return Err(DynamicError::Unsupported("oxc eval rejected syntax or caller context".into()));
        }
        if request.kind == DynamicKind::Module {
            if request.parameters.is_empty() && relocatable
                && let Some(policy) = lazy.filter(|policy| policy.tier_threshold.is_some_and(|t| t != 0))
            {
                match compile_direct_source(self, request, policy, track, relocatable, &request.body, None) {
                    Ok(Some(unit)) => return Ok(unit),
                    Err(error) if error.is::<crate::oxc_module::Syntax>() =>
                        return Err(DynamicError::Syntax(error.to_string())),
                    // Unsupported bytecode or a failed speculative setup
                    // must leave diagnostics and lowering to the native path.
                    Err(error) if crate::lazy::stats() => eprintln!("offscript-module-entry: native fallback {error:#}"),
                    _ => {}
                }
            }
            let text = Text { parsed: &request.body, shown: None };
            let lazy = lazy.filter(|policy| policy.tier_threshold != Some(0));
            return crate::oxc_module::with_module(&request.body, &request.parameters, lazy, |emit, fingerprints| {
                compile_dynamic_unit(self, request, Unit::OxcModule(emit, fingerprints), text,
                    Interner::default(), track, relocatable, lazy)
            }).map_err(|error| if error.is::<crate::oxc_module::Syntax>() {
                DynamicError::Syntax(error.to_string())
            } else { unsupported(error) });
        }
        let prepare = matches!(request.kind, DynamicKind::Script | DynamicKind::Eval | DynamicKind::Function | DynamicKind::Generator | DynamicKind::AsyncFunction | DynamicKind::AsyncGenerator)
            && lazy.is_some_and(|options| options.tier_threshold.is_some_and(|threshold| threshold != 0));
        let source: std::borrow::Cow<'_, str> = match request.kind {
            DynamicKind::Eval | DynamicKind::Script => request.body.as_str().into(),
            kind => {
                let prefix = kind.prefix();
                // A scoped function is checked as a plain function.
                let kind = if kind == DynamicKind::ScopedFunction { DynamicKind::Function } else { kind };
                check_function_text(kind, &format!("({prefix} ({}\n) {{\n}})", request.parameters))?;
                check_function_text(kind, &format!("({prefix} () {{\n{}\n}})", request.body))?;
                let source = format!("({prefix} ({}\n) {{\n{}\n}})", request.parameters, request.body);
                // Both preparation and native catalog construction check the
                // combined parameter/body errors in their existing full parse.
                source.into()
            }
        };
        if prepare && matches!(request.kind, DynamicKind::Function | DynamicKind::Generator | DynamicKind::AsyncFunction | DynamicKind::AsyncGenerator) {
            let prefix = request.kind.prefix();
            let shown = format!("({prefix} anonymous({}\n) {{\n{}\n}})", request.parameters, request.body);
            return compile_direct_source(self, request, lazy.unwrap(), track, relocatable, &source,
                Some(jawsm::ShownSource { text: &shown, at: (2 + prefix.len()) as u32, inserted: 9 }))
                .map_err(|error| if let Some(syntax) = error.downcast_ref::<crate::tier0::direct::Syntax>() {
                    DynamicError::Syntax(syntax.to_string())
                } else { unsupported(error) })?
                .ok_or_else(|| DynamicError::Unsupported("oxc dynamic constructor preparation rejected syntax".into()));
        }
        if !prepare {
            let arena = oxc_allocator::Allocator::default();
            if let Some(script) = crate::oxc_native::Script::prepare_tracked(&arena, &source, track || lazy.is_some())
                .map_err(|error| if error.is::<crate::oxc_native::Syntax>() { DynamicError::Syntax(error.to_string()) } else { unsupported(error) })? {
                let shown = match request.kind {
                    DynamicKind::Eval | DynamicKind::Script | DynamicKind::ScopedFunction => None,
                    kind => Some(format!("({} anonymous({}\n) {{\n{}\n}})", kind.prefix(), request.parameters, request.body)),
                };
                let text = Text { parsed: &source, shown: shown.as_ref().map(|text| jawsm::ShownSource {
                    text, at: (2 + request.kind.prefix().len()) as u32, inserted: "anonymous".len() as u32,
                }) };
                let result = compile_dynamic_unit(self, request, Unit::OxcScript(script, &arena), text,
                    Interner::default(), track, relocatable, lazy);
                if result.as_ref().is_err_and(|error| error.is::<crate::call_feedback::script::CodeBudgetExceeded>()) {
                    let mut plain = request.clone();
                    plain.script_call_feedback.clear();
                    return self.compile_dynamic_tracked(&plain, track, relocatable, lazy);
                }
                return result.map_err(unsupported);
            }
            crate::early_errors::validate(&source, false, Default::default())
                .map_err(DynamicError::Syntax)?;
            return Err(DynamicError::Unsupported("oxc dynamic unit rejected syntax".into()));
        }
        Err(DynamicError::Unsupported("oxc tiered eval rejected syntax or caller context".into()))
    }
}

/// Whether eval code may begin with a directive prologue: its first token
/// (after white space and comments) is a string literal, or something this
/// scan does not skip. A directive is an expression statement whose value is
/// the eval's completion; script preparation does not keep it, so such code
/// takes the general eval path. Conservative: `"a" + b` also qualifies.
fn may_start_with_directive(source: &str) -> bool {
    let mut rest = source;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        if let Some(comment) = rest.strip_prefix("//") {
            match comment.find(['\n', '\r', '\u{2028}', '\u{2029}']) { Some(end) => rest = &comment[end..], None => return false }
        } else if let Some(comment) = rest.strip_prefix("/*") {
            match comment.find("*/") { Some(end) => rest = &comment[end + 2..], None => return true }
        } else {
            return rest.starts_with(['"', '\'', '<', '-']);
        }
    }
}

/// Large direct eval code that mentions a declaration keyword: it almost
/// always declares something in its caller's environment, so parsing it for
/// the direct path first (about 0.2 M instructions per KB) would be wasted.
/// Small code is always tried; a miss costs little there.
fn likely_declares(source: &str) -> bool {
    source.len() > 1024 && ["var ", "function", "let ", "const ", "class "].iter().any(|word| source.contains(word))
}

/// Independent and linked classic-script units can prepare directly from oxc.
/// Unrepresented roots become native only when their entry executes.
fn compile_direct_script(runtime: &Runtime, request: &DynamicRequest,
    policy: &crate::lazy::LazyOptions, track: bool, relocatable: bool,
) -> Result<Option<CompiledLazyUnit>> {
    compile_direct_source(runtime, request, policy, track, relocatable, &request.body, None)
}

/// Dynamic constructors use the same data-only frontend as classic scripts.
/// Borrow the synthesized expression rather than cloning a complete request.
fn compile_direct_source(runtime: &Runtime, request: &DynamicRequest,
    policy: &crate::lazy::LazyOptions, track: bool, relocatable: bool,
    source: &str, shown: Option<jawsm::ShownSource<'_>>,
) -> Result<Option<CompiledLazyUnit>> {
    use crate::timings::time;
    // Independent snapshots carry source only. Rebase borrowed input without
    // cloning the full source String or retaining the realm's canonical names.
    let (data_start, table_length) = if relocatable { runtime.independent_layout() }
        else { (request.data_start, request.table_length) };
    let request_names = if relocatable { &[][..] } else { request.names.as_slice() };
    let module_entry = request.kind == DynamicKind::Module;
    let prepared = time("tier0 direct preparation", || {
        let legacy_timers = crate::web_global::legacy_timers(runtime.variant, runtime.options);
        if module_entry { crate::oxc_module::prepare_tier0(source, legacy_timers) }
        else { crate::tier0::direct::prepare_code(source, legacy_timers, request.kind == DynamicKind::DirectEval) }
    })?;
    let Some(prepared) = prepared else { return Ok(None) };
    let eval_code = match request.kind {
        DynamicKind::Eval => crate::tier0::direct::EvalCode::Indirect,
        DynamicKind::DirectEval => crate::tier0::direct::EvalCode::Direct,
        _ => crate::tier0::direct::EvalCode::No,
    };
    // Decide before any source text is registered: a rejected eval keeps no
    // registry entry (a dropped hold would keep its text for the process).
    if !crate::tier0::direct::eval_eligible(&prepared, eval_code) { return Ok(None); }
    let reclaimable = reclaimable_kind(request) && !relocatable;
    let suspends = module_entry || crate::tier0::direct::may_suspend(&prepared);
    // Direct setup only places data and fixed-ABI recipes. It does not inspect
    // runtime IR, types, globals, or function-name counters. Keep canonical
    // runtime names shared, without cloning the native compiler's whole view.
    let names = runtime.compact_names()?;
    let mut translator = time("direct data view", || {
        let mut module = WatModule::new();
        module.shared_data_lookups.push(names);
        WasmTranslator::new(Interner::default(), module)
    });
    let start = data_start as usize;
    ensure!(start >= runtime.manifest.data_end as usize && start % 4 == 0, "invalid direct data start");
    if relocatable {
        translator.module.unit_data_base = Some(start);
        translator.module.unit_table_base = Some(table_length);
    }
    if !request_names.is_empty() {
        translator.module.shared_data_offsets.insert(0, store_names(request.names_key, request_names));
    }
    translator.module.data_offset = start;
    translator.module.name_segment = request.names_start.filter(|_| !relocatable).map(|at| at as usize);
    translator.module.stage_compact_packed_data();
    translator.module.unit_lazy_sites = Some(Vec::new());
    // Dependencies are drawn exclusively from the request's canonical names.
    // Independent units have none: tracking, hashing and sorting all of their
    // own/runtime name hits cannot produce a dependency.
    let lookups = (track && !request_names.is_empty())
        .then(|| translator.module.track_data_lookups());
    let source_identity = jawsm::script_identity(source);
    let (prepared, sources) = crate::script_sources::transient(|| -> Result<_> {
        let emitted = time("tier0 direct setup", || crate::tier0::direct::emit_showing(prepared, &mut translator,
            source, source_identity, policy.tier_threshold.unwrap(), 0, 0, shown, eval_code))?;
        crate::script_sources::register_identified(source_identity, source);
        Ok((emitted, crate::script_sources::retain(source_identity).context("direct source text")?))
    });
    // A rejected or failed speculative translation has no owner. Releasing
    // its holds here also covers packing/link-record errors below.
    let mut sources = crate::script_sources::ProgramSources(sources);
    let (emitted, script) = prepared?;
    let Some(mut emitted) = emitted else { return Ok(None); };
    let identity = lazy_identity(runtime.variant, &[source], runtime.options, policy);
    // A script, a native-root lazy module, and an interpreted module may
    // have identical source bytes but different declaration/descriptor IDs.
    let identity = if module_entry {
        use sha2::Digest;
        let mut digest = sha2::Sha256::new();
        digest.update(b"offscript tier0 module descriptors v1");
        digest.update(crate::dynamic::script_compiler_policy());
        digest.update(identity.bytes());
        LazyIdentity(digest.finalize().into())
    } else { identity };
    let batches = crate::lazy::preparation_batches(&mut emitted.functions, &emitted.contexts, policy, &[source]);
    if std::env::var_os("PROBE_ALLOCATIONS").is_some() {
        eprintln!("allocation-program: functions len={} cap={} element={}; free len={} cap={} element={}; batches len={} cap={} members-cap={}",
            emitted.functions.len(), emitted.functions.capacity(), std::mem::size_of::<crate::lazy::Function>(),
            emitted.free.len(), emitted.free.capacity(), std::mem::size_of::<(i32, crate::lazy::Placed)>(),
            batches.len(), batches.capacity(), batches.iter().map(|batch| batch.capacity() * 4).sum::<usize>());
    }
    // The descriptor's ranges refer to element indices, not this buffer's
    // address. Release geometric capture capacity before sharing the Program.
    emitted.free.shrink_to_fit();
    let program = std::sync::Arc::new(crate::lazy::Program {
        key: identity.key() as u64,
        scripts: vec![crate::lazy::ProgramScript { module: module_entry, text: script, identity: source_identity,
            undefined_constant: emitted.undefined_constant, nested: emitted.global_names }],
        tables: crate::lazy::Tables::Owned(crate::lazy::OwnedTables::new(emitted.functions, emitted.free, batches)),
        contexts: emitted.contexts.into_iter().collect(), coalesced: false, tiered: true,
        input_identity: Some(identity), native_digest: Default::default(), source_lifetime: Default::default(),
    });
    ensure!(program.matches_sources(&[source]), "direct source identity collision");
    let module = &mut translator.module;
    let lazy_sites = module.unit_lazy_sites.as_ref().unwrap().iter().map(|&site|
        u32::try_from(site)?.checked_sub(data_start).context("direct lazy site precedes data"))
        .collect::<Result<Vec<_>>>()?;
    drop(module.unit_lazy_sites.take());
    let (data, names) = time("tier0 pack final data", || module.take_packed_data());
    module.raw_data.clear();
    let names = names.into_iter().map(|(at, bytes)| Ok((u32::try_from(at)?, bytes)))
        .collect::<Result<Vec<_>>>()?;
    let mut wasm = script_record::template(runtime, emitted.root, policy.tier_threshold.unwrap())?;
    time("tier0 encode link records", || crate::tier0::linked::append(&mut wasm, module, data_start, &names, Some((emitted.directory, emitted.count))))?;
    let dependencies = lookups.map(|lookups| {
        let mut offsets: Vec<_> = lookups.borrow().iter().copied().collect(); offsets.sort_unstable();
        offsets.into_iter().filter_map(|offset| {
            let offset = u32::try_from(offset).ok()?;
            let at = request_names.binary_search_by_key(&offset, |(at, _)| *at).ok()?;
            Some(request_names[at].clone())
        }).collect()
    }).unwrap_or_default();
    let sources = std::mem::take(&mut sources.0);
    Ok(Some(CompiledLazyUnit { unit: DynamicUnit { wasm, data, names, sources },
        dependencies, lazy_program: Some(program), lazy_sites, eval_root: (!matches!(request.kind, DynamicKind::Script | DynamicKind::Module)).then_some(emitted.root),
        reclaimable, suspends }))
}

/// The text a dynamic unit's functions report from `toString`: the source it
/// was parsed from, or that with text inserted.
struct Text<'a> {
    parsed: &'a str,
    shown: Option<jawsm::ShownSource<'a>>,
}

const COMPLETION: &str = "$fs_completion";
/// A direct eval unit's copies of its caller's context.
const EVAL_ENVIRONMENT: [&str; 4] =
    ["$fs_eval_scope", "$fs_eval_var_scope", "$fs_eval_this", "$fs_eval_new_target"];

/// What a dynamic unit lowers: a script, or a module that becomes one.
enum Unit<'a> {
    NativeWebAssembly,
    OxcScript(crate::oxc_native::Script<'a>, &'a oxc_allocator::Allocator),
    OxcModule(&'a mut crate::oxc_module::Lower<'a>, Option<crate::layout::SourceFingerprints>),
}

/// The data offsets of a store's canonical names (a request's `names`), kept
/// on the compiler thread for its next requests: a store's list only grows
/// within a generation, so a later request adds only the names linked since.
/// A page whose external scripts made 22,900 names canonical copied and
/// hashed every one for each inline script before.
fn store_names(key: (u64, u64), names: &[(u32, Vec<u8>)]) -> std::sync::Arc<tarnik_ast::DataOffsets> {
    type Layer = ((u64, u64), usize, std::sync::Arc<tarnik_ast::DataOffsets>);
    thread_local! {
        static LAYERS: std::cell::RefCell<Vec<Layer>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    /// Stores whose names a compiler thread keeps.
    const STORES: usize = 4;
    LAYERS.with(|layers| {
        let mut layers = layers.borrow_mut();
        let found = layers.iter().position(|(cached, count, _)| *cached == key && *count <= names.len());
        let mut layer = match found {
            Some(index) => layers.remove(index),
            None => (key, 0, std::sync::Arc::new(tarnik_ast::DataOffsets::with_capacity_and_hasher(names.len(), Default::default()))),
        };
        if layer.1 < names.len() {
            let map = std::sync::Arc::make_mut(&mut layer.2);
            for (offset, bytes) in &names[layer.1..] {
                map.insert(bytes.clone(), *offset as usize);
            }
            layer.1 = names.len();
        }
        let shared = layer.2.clone();
        layers.insert(0, layer);
        layers.truncate(STORES);
        shared
    })
}

fn compile_dynamic_unit(
    runtime: &Runtime,
    request: &DynamicRequest,
    unit: Unit<'_>,
    text: Text<'_>,
    interner: Interner,
    track:bool,
    relocatable:bool,
    lazy:Option<&crate::lazy::LazyOptions>,
) -> Result<CompiledLazyUnit> {
    use crate::timings::time;
    let manifest = &runtime.manifest;
    let baseline = runtime.baseline()?;
    let mut translator = time("fork runtime view", || baseline.fork_unit(interner));
    let baseline_globals = runtime.baseline_globals()?;
    if relocatable {translator.module.unit_data_base=Some(request.data_start as usize);translator.module.unit_table_base=Some(request.table_length);}
    let lookups=track.then(||translator.module.track_data_lookups());
    {
        let module = &mut translator.module;
        let start = request.data_start as usize;
        ensure!(start >= manifest.data_end as usize && start % 4 == 0, "invalid dynamic data start");
        // In front of the runtime's names, which the store's follow.
        module.shared_data_offsets.insert(0, store_names(request.names_key, &request.names));
        module.data_offset = start;
        module.globals.insert(
            COMPLETION.into(),
            Global {
                name: COMPLETION.into(),
                ty: T::Anyref,
                mutable: true,
                init: vec![W::ref_null_any()],
            },
        );
    }
    // A module's names are data of this unit too, so lower it once the
    // unit's data region and the canonical names are known.
    let mut native_module = None;
    let mut native_script = None;
    let mut web_assembly_extension=false;
    let mut native_names = None;
    let mut fingerprints = None;
    let mut script_call_sites = Vec::new();
    let caller_private = request.kind == DynamicKind::DirectEval && !request.parameters.is_empty();
    let mut inherit_private = false;
    match unit {
        Unit::NativeWebAssembly => {
            web_assembly_extension=true;
            crate::web_assembly::inject(&mut translator.module,runtime.options)?;
        }
        Unit::OxcScript(mut script, arena) => {
            inherit_private = caller_private && (script.caller_private
                || script.catalog.functions.iter().any(|function| function.direct_eval));
            if request.kind == DynamicKind::Script && lazy.is_none() {
                script_call_sites = crate::call_feedback::script::source_sites(text.parsed, &request.script_call_feedback, Some(&script.program));
            }
            if crate::layout::active() {
                fingerprints = Some(crate::layout::source_fingerprints([(text.parsed, &script.program)]));
            }
            native_names = script.static_names.take();
            native_script = Some((script, arena));
        }
        Unit::OxcModule(emit, renames) => {
            fingerprints = renames;
            native_module = Some(emit);
        }
    };
    if inherit_private {
        translator.inherit_eval_private_names(&request.parameters);
    }
    let layout = crate::layout::active();
    if layout {
        // Keep eager standalone/initial records outside this numbering domain.
        // All 32 option bits are occupied. Keep lazy layout policy in its own namespace.
        let layout_id = format!("{}:lazy={}", manifest.id, lazy.is_some());
        let policy = option_bits(runtime.options);
        let hints = if let Some(fingerprints) = fingerprints {
            crate::layout::begin_unit_with(&layout_id, policy, request.table_length,
                request.data_start as usize, || fingerprints)
        } else {
            crate::layout::begin_unit(&layout_id, policy, request.table_length,
                request.data_start as usize, &[text.parsed])
        };
        if let Some(hints) = hints {
            translator.module.data_hints = Some(hints.strings);
            translator.module.raw_hints = Some(hints.raw);
            translator.module.data_offset = translator.module.data_offset.max(hints.start);
        }
    }
    if let Some(names) = native_names {
        time("static name prefix", || names.for_each(|units, _| {
            let name = translator.interner.get_or_intern(units);
            translator.add_identifier_symbol(name);
        }));
    }
    if lazy.is_some() { translator.module.unit_lazy_sites = Some(Vec::new()); }
    let mut lazy = lazy.map(|options| {
        if let Some((script, _)) = &mut native_script {
            let mut identity = None;
            let mut selection = crate::lazy::Selection::default();
            if let Some(bodies) = script.tiered_eval.take() {
                if bodies.is_empty() {
                    selection.nested.push(false);
                } else {
                    if crate::oxc_native::stats() { eprintln!("offscript-oxc-native: tiered-eval=oxc bodies={}", bodies.len()); }
                    let source_identity = script.source_identity();
                    identity = Some(source_identity);
                    translator.oxc_lazy_candidates = time("eval lazy selection", || crate::lazy::oxc::select_eval(
                        &script.catalog, bodies, text.parsed, source_identity, options, &mut translator.interner, &mut selection));
                }
            } else if matches!(request.kind, DynamicKind::Eval | DynamicKind::DirectEval)
                && !request.in_with && request.parameters.is_empty() && options.tier_threshold.is_none() {
                let source_identity = script.source_identity();
                identity = Some(source_identity);
                translator.oxc_lazy_candidates = time("eval native lazy selection", || crate::lazy::oxc::select_dynamic(
                    &script.program, &script.catalog, text.parsed, source_identity, options, &mut translator.interner, &mut selection));
            } else if matches!(request.kind, DynamicKind::Eval | DynamicKind::DirectEval | DynamicKind::ScopedFunction) {
                // Contextual eval and unsupported tiered trees retain
                // eager bodies. Native lazy selection above only uses
                // contexts the ordinary selector can preserve.
                selection.nested.push(false);
            } else {
                let source_identity = script.source_identity();
                identity = Some(source_identity);
                translator.oxc_lazy_candidates = time("lazy selection", || crate::lazy::oxc::select(
                    &script.program, &script.catalog, text.parsed, 0, source_identity, options, &mut translator.interner, &mut selection));
            }
            let facts = (selection.nested[0] && !script.catalog.bindings.iter().any(|binding| script.catalog.name(binding.name) == "undefined"), selection.nested[0]);
            return LazyUnit { selection, module: false, scripts: vec![facts], shown: text.shown.map(|s| (jawsm::script_identity(s.text), s.at, s.inserted)), options, identities: vec![identity] };
        }
        assert_eq!(request.kind, DynamicKind::Module);
        LazyUnit { selection: Default::default(), module: true, scripts: vec![(false, false)],
            shown: None, options, identities: vec![None] }
    });
    translator.tier0_template_context = lazy.as_ref().filter(|lazy| lazy.options.tier_threshold.is_some_and(|t| t != 0)).map(|_| (0, None));
    translator.completion = Some(COMPLETION.into());
    // A scoped function's source is one function expression, evaluated
    // like direct eval code whose lexical environment is the host's chain
    // of object environments and whose variable environment is global.
    let scoped = request.kind == DynamicKind::ScopedFunction;
    translator.eval_code = matches!(request.kind, DynamicKind::Eval | DynamicKind::DirectEval) || scoped;
    translator.direct_eval = true;
    translator.oxc_eager_metadata = Some(crate::oxc_native::eager_metadata);
    // Direct eval code called inside `with` resolves names through its
    // caller's object environments, like the code around the call.
    translator.with_depth =
        usize::from((request.in_with && request.kind == DynamicKind::DirectEval) || scoped);
    let direct = request.kind == DynamicKind::DirectEval || scoped;
    if direct {
        for name in EVAL_ENVIRONMENT {
            translator.module.globals.insert(
                name.into(),
                Global { name: name.into(), ty: T::Anyref, mutable: true, init: vec![W::ref_null_any()] },
            );
        }
        translator.eval_environment = Some(jawsm::EvalEnvironment {
            scope: EVAL_ENVIRONMENT[0].into(),
            var_scope: EVAL_ENVIRONMENT[1].into(),
            this: EVAL_ENVIRONMENT[2].into(),
            new_target: EVAL_ENVIRONMENT[3].into(),
            global: !request.in_function || scoped,
            parameter_expressions: request.in_parameter_expressions,
        });
    }
    // Its functions report the text they were parsed from. A module's
    // lowering keeps the functions and classes of the module it was given.
    let (lowered, mut sources) = crate::script_sources::transient(|| {
        time("lower", || {
            if web_assembly_extension {
                let init=translator.function_stack.last_mut().context("extension entry")?;
                init.add_instructions(vec![W::call("$fs_web_asm_ensure"),W::i32_const(0),W::call("$fs_web_asm_realm_get"),W::global_set(COMPLETION)]);
                Ok(())
            }
            else if let Some(emit) = native_module {
                emit(&mut translator, lazy.as_mut().map(|lazy| &mut lazy.selection))?;
                if lazy.is_none() {
                    let source = text.parsed;
                    script_call_sites = crate::call_feedback::script::source_sites(source, &request.script_call_feedback, None);
                    if !request.param_feedback.is_empty() {
                        // Tier 0 records byte spans; native module functions
                        // retain the original source ranges in UTF-16 units.
                        let index = (!source.is_ascii()).then(|| crate::lazy::SourceIndex::new(source));
                        let units = |at| index.as_ref().map_or(at, |index| index.position(at as usize).utf16);
                        let hints: HashMap<_, _> = request.param_feedback.iter()
                            .filter_map(|(&(start, end), params)| {
                                let hint = crate::param_feedback::function_hint(params, false)?;
                                Some(((units(start), units(end)), hint))
                            })
                            .collect();
                        if let Some(&identity) = translator.source_table.scripts().first() {
                            for (name, script, start, end) in translator.source_table.function_ranges() {
                                if script == identity && let Some(hint) = hints.get(&(start, end)) {
                                    translator.translated_function_hints.insert(name.to_owned(), hint.clone());
                                }
                            }
                        }
                    }
                }
                Ok(())
            }
            else if let Some((mut script, arena)) = native_script {
                if lazy.is_none() && !request.param_feedback.is_empty() {
                    translator.function_hints =
                        crate::param_feedback::attach_oxc_spans(&script.program, &request.param_feedback);
                }
                let result = script.translate_showing(&mut translator, arena, text.shown);
                translator.function_hints.clear();
                result
            }
            else {
                unreachable!("unit has an Oxc script or module")
            }
        })
    });
    translator.oxc_lazy_candidates = HashMap::new();
    lowered?;
    let options = runtime.options;
    let stubs = std::mem::take(&mut translator.lazy_stubs);
    let tier0_owners = lazy.as_ref().map_or_else(BTreeMap::new, |lazy| crate::tier0::owners(&mut translator, &stubs, &lazy.selection.tier0_bodies));
    let mut tier0 = if let Some(lazy) = &mut lazy {
        if let Some(threshold) = lazy.options.tier_threshold {
            crate::tier0::place(&mut translator, &stubs, std::mem::take(&mut lazy.selection.tier0_bodies), threshold)?
        } else { None }
    } else { None };
    let bindings = crate::bindings::Lazy {
        stubs: stubs.iter().map(|stub| (stub.function.clone(), stub.free_ids.iter().copied().collect())).collect(),
        outer: BTreeMap::new(),
        tier0_owners,
    };
    // Function-constructor units are not eval_code, but their roots still use
    // the releasable eval entry. Only classic scripts use early script roots.
    let setup = tier0.as_mut().filter(|_| !layout).map(|(_, _, patches)| (stubs.as_slice(), patches, true, request.kind == DynamicKind::Script));
    let mut chars = crate::constant_strings::Delimiters::new();
    let (mut module, site_functions, resolved, early_sources) = unit_passes(&mut chars, &request.names, &mut translator, options, runtime.arities()?, &bindings, setup, true)?;
    if layout {
        let runtime_types: HashSet<&str> = manifest.types.iter().flat_map(|(names, _)| names.iter().map(String::as_str)).collect();
        let unit_types = module.types.iter().flat_map(type_names).filter(|name| !runtime_types.contains(name.as_str())).collect();
        time("layout identities", || crate::layout::identify(&module, &unit_types));
        let names = module.data.iter().filter(|(offset, _)| *offset >= request.data_start as usize && module.is_name(*offset));
        let raw = module.data.iter().filter(|(offset, _)| *offset >= request.data_start as usize && !module.is_name(*offset))
            .map(|(offset, bytes)| (tarnik_ast::data_hint_key(bytes), *offset as u32)).collect();
        crate::layout::record_strings(names, raw);
    }
    let shared = lazy.is_some() && options.optimize_function_tables;
    // Linked lazy descriptors are mutable at placement (namespace IDs). Never
    // canonicalize/share their blob with another script or a string literal.
    let private_sources = lazy.is_some().then(|| (std::mem::take(&mut module.data_offsets),
        std::mem::take(&mut module.shared_data_offsets), std::mem::take(&mut module.shared_data_lookups), module.data.len()));
    if early_sources {
        // The guarded early path has already placed and rewritten these.
    } else if shared || tier0.is_some() {
        module.unit_lazy_sites = Some(Vec::new());
        ensure!(crate::timings::time("source descriptors", || jawsm::resolve_lazy_function_sources(&mut module, &translator.source_table)).map_err(anyhow::Error::msg)?, "lazy script descriptors exceed address space");
        if shared { crate::timings::time("share lazy stubs", || crate::lazy::share_stubs(&mut module, &stubs))?; }
    } else {
        jawsm::resolve_function_sources(&mut module, &translator.source_table).map_err(anyhow::Error::msg)?;
    }
    if let Some((offsets, shared_offsets, compact, first)) = private_sources {
        module.data_offsets = offsets;
        module.shared_data_offsets = shared_offsets;
        module.shared_data_lookups = compact;
        for (offset, _) in module.data.iter().skip(first) { module.raw_data.insert(*offset); }
    }
    if let Some((_, _, patches)) = &mut tier0 {
        crate::tier0::share_creators(&mut module, patches, &translator.tier0_creators, &translator.tier0_implicit_constructors, request.kind == DynamicKind::Script)?;
        crate::tier0::patch_creators(&mut module, patches, options.optimize_function_tables);
    }
    let lazy_sites = module.unit_lazy_sites.iter().flatten().map(|&at| u32::try_from(at)?.checked_sub(request.data_start).context("lazy site precedes data")).collect::<Result<Vec<_>>>()?;
    // The property sites' cells follow the data so far: zeros the host
    // writes with it. Before `lower_tables`, as finish_unit and lazy batches
    // do: scalar argument lowering moves each function's body into
    // fs_scalar_body_* and leaves an adapter under its name, so sites placed
    // afterwards found only the adapters, and every read and method call of
    // a module, eval or dynamic script unit took the site-less entries (and
    // the call protocol, which recognizes cached method reads, formed no
    // local or method calls).
    let sites_start = module.data_offset.checked_add(3).context("data overflow")? & !3;
    let (sites_end, site_bytes) = if layout && !relocatable {
        let (end, blocks) = crate::lookups::place_read_sites_placed(&mut module, &site_functions, sites_start, crate::layout::site_block)?;
        crate::layout::record_sites(&blocks);
        (end, blocks.iter().map(|(_, _, count)| *count * crate::lookups::SITE_BYTES).sum::<usize>())
    } else {
        let end = crate::lookups::place_read_sites(&mut module, &site_functions, sites_start)?;
        (end, end - sites_start)
    };
    // A module's name-keyed variable operations: cells after the sites'.
    let (sites_end, site_bytes) = if request.kind == DynamicKind::Module && options.optimize_lookups {
        let imports = held_keys(&translator, crate::oxc_module::import_names(text.parsed).iter());
        let end = crate::module_sites::place(&mut module, &site_functions, sites_end, &translator.module_constants, &imports, false)?;
        (end, site_bytes + (end - sites_end))
    } else { (sites_end, site_bytes) };
    module.data_offset = sites_end;
    if lazy.is_none() && (request.kind == DynamicKind::Script || !script_call_sites.is_empty()) {
        let feedback = crate::call_feedback::script::bodies(text.parsed, &script_call_sites, &translator.source_table);
        let stats = lower_tables_with_feedback(&mut module, runtime, request.table_length,
            (!feedback.is_empty()).then_some(&feedback), None, false, true, None)?;
        if stats.script_code_bytes > crate::call_feedback::script::UNIT_CODE_BUDGET {
            return Err(crate::call_feedback::script::CodeBudgetExceeded.into());
        }
        if crate::call_feedback::stats() {
            let kind = if request.kind == DynamicKind::Module { "module" } else { "script" };
            stats.log_calls(kind, [text.parsed]);
        }
    } else {
        lower_tables(&mut module, runtime, request.table_length, false)?;
    }
    if options.optimize_function_tables { crate::tier0::place_creator_codes(&mut module)?; }
    // Classic scripts linked through the embedding API run their own functions
    // repeatedly, just like eager CLI units. Share the global object's live
    // property record and validate its epoch at the use. Lexicals keep the
    // realm's declarative binding (including TDZ) in a reusable script.
    let records = (request.kind == DynamicKind::Module || (request.kind == DynamicKind::Script && options.optimize_lookups && manifest.functions.get("$fs_binding_miss").is_some()))
        && crate::global_records::offered(|name| manifest.functions.get(name).is_some(), |name| manifest.globals.get(name).is_some());
    if records {
        time("global records", || {
            if request.kind == DynamicKind::Script {
                crate::global_records::linked_script(&mut module)
            } else {
                crate::global_records::run(&mut module, None, &translator.global_lexical_names, &translator.global_const_names)
            }
        });
    }
    if request.kind == DynamicKind::Module {
        time("inline loop reads", || crate::lookups::inline_loop_reads(&mut module, true, true));
    } else if request.kind == DynamicKind::Script && lazy.is_none() && site_bytes != 0 && options.optimize_lookups {
        time("unit read entries", || crate::lookups::localize_linked_reads(&mut module));
    }
    let tier_policy = lazy.as_ref().and_then(|lazy| lazy.options.tier_threshold);
    let has_stubs = request.kind == DynamicKind::Script || !stubs.is_empty();
    let (lazy_program, program_sources) = crate::script_sources::transient(|| {
        lazy.take().filter(|_| has_stubs).map(|lazy| lazy_program(&mut module, &translator, lazy, stubs, &resolved,
            runtime, request.table_length, &[text.parsed], shared, false)).transpose()
    });
    sources.extend(program_sources);
    let lazy_program = lazy_program?;
    if lazy_program.is_some() { crate::lazy::relocate_stub_ids(&mut module)?; }
    if layout {
        let used = module.data.iter().filter(|(offset, _)| *offset >= request.data_start as usize).map(|(_, bytes)| bytes.len()).sum::<usize>()
            + site_bytes;
        crate::layout::record_memory(module.data_offset, used);
    }
    // Dynamic scripts need the same body finalization as initial page units
    // and lazy batches. Otherwise a later-loaded bundle bypasses outlining
    // and final slot compaction even though it uses the same compiler.
    let recipe_only = script_record::recipe_only(&module);
    if !recipe_only {
        if options.optimize_properties {
            time("js scalar replacement", || crate::js_scalar::run(&mut module, None));
        } else {
            crate::js_scalar::strip_markers(&mut module);
        }
        time("function splitting", || crate::function_splitting::split(&mut module))?;
        time("local slots", || crate::local_slots::run_final(&mut module));
        time("late cleanup", || cleanup_unit(&mut module, &chars, runtime))?;
    }
    let interpreted_root = if !matches!(request.kind, DynamicKind::Script | DynamicKind::Module) && shared && tier_policy.is_some() {
        time("tier0 eval root", || crate::tier0::eval_root(&mut module))?
    } else { None };
    let eval_root = interpreted_root.filter(|_| module.unit_initializers.is_empty()
        && module.functions().into_iter().all(|function| function.name == "init"
            || manifest.functions.get(&format!("${}", function.name.trim_start_matches('$'))).is_some() || function.body.borrow().is_empty()));
    if crate::lazy::stats() && interpreted_root.is_some() {
        eprintln!("offscript-tier0-eval-root: interpreted, data-only={}", eval_root.is_some());
    }
    let counts = manifest.functions.get("$fs_call_enter").is_some();
    if !recipe_only {
        time("landing pads", || crate::call_protocol::landing_pads(&mut module, counts));
        crate::call_protocol::localize_budget(&mut module, counts);
        crate::call_adapters::run(&mut module, false, request.table_length);
        if !layout
            && !relocatable
            && tier0.is_none()
            && lazy_program.is_none()
            && matches!(request.kind, DynamicKind::Module | DynamicKind::Script)
        {
            let cur_data_offset = module.data_offset;
            module.data_offset = crate::tier2::instrument_split_unit(
                &mut module,
                manifest,
                baseline_globals,
                request.table_length,
                cur_data_offset,
                &frame_sites(&translator, std::iter::empty()),
            )?;
        }
    }
    let data_start = request.data_start as usize;
    let data_end = module.data_offset.checked_add(3).context("data overflow")? & !3;
    let mut data = vec![0_u8; data_end - data_start];
    let mut names: Vec<(u32, Vec<u8>)> = Vec::new();
    for (offset, bytes) in module.data.iter().filter(|(offset, _)| *offset >= data_start) {
        let at = offset - data_start;
        data[at..at + bytes.len()].copy_from_slice(bytes);
        // Raw data (a large literal's encoding) is not a name.
        if module.is_name(*offset) {
            names.push((u32::try_from(*offset)?, bytes.clone()));
        }
    }
    // Layout hints can place a newly encountered name after old names while
    // emitting it first. The guest table and dependency binary searches use
    // address order, not emission order. Ordinary append-only units are sorted.
    if layout { names.sort_unstable_by_key(|(offset, _)| *offset); }
    let relocations = data_literal_relocations(&module, &data, data_start)?;
    if relocatable {
        index_data_literal_keys(&module, &mut data, data_start, &names)?;
    }
    let data_entry = if request.kind == DynamicKind::Script {
        tier_policy.map(|threshold| script_record::emit(&module, runtime, threshold)).transpose()?.flatten()
    } else { None };
    if data_entry.is_none() {
        let bases = module
            .function_tables
            .keys()
            .map(|name| (name.to_string(), request.table_length))
            .collect();
        let mut link = table_link(&module, &bases)?;
        if let Some(threshold) = tier_policy {
            write!(link, " i32.const {} global.set $fs_tier0_policy_threshold ", threshold as i32)?;
        }
        if !options.optimize_function_tables && tier0.as_ref().is_some_and(|(_, _, patches)| !patches.is_empty()) { link.push_str(" call $fs_tier0_patch_creators "); }
        for instruction in &module.unit_initializers {write!(link," {instruction}")?;}
        if manifest.globals.get("$fs_intl_base").is_some() {
            let parts = crate::engines::intl_names(&[&request.body]);
            if parts != 0 {
                link.push_str(&crate::engines::note_intl_names(parts));
            }
        }
        // The host may run one instance again for the same source, so link only
        // once, and keep a running evaluation's context if the same instance is
        // entered recursively.
        module.globals.insert(
            "$fs_unit_linked".into(),
            Global { name: "$fs_unit_linked".into(), ty: T::I32, mutable: true, init: vec![W::i32_const(0)] },
        );
        // A host that links a unit now and runs it later (a page's script units,
        // dynamic::link_script_unit) links its tables first, so the next unit it
        // compiles sees their length.
        let mut link_only = WatFunction::new("fs_dynamic_link");
        link_only.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "global.get $fs_unit_linked i32.eqz
             if {link} i32.const 1 global.set $fs_unit_linked end"
        ))));
        module.add_function(link_only);
        let mut entry = WatFunction::new("fs_dynamic_run");
        entry.add_result(T::Anyref);
        entry.add_local_exact("$strict", T::I32);
        entry.add_local_exact("$result", T::Anyref);
        let mut saved = vec![COMPLETION];
        if direct {
            saved.extend(EVAL_ENVIRONMENT);
        }
        let mut save = String::new();
        // Declaration instantiation that throws leaves no eval declaration window.
        let mut restore = String::from(" i32.const 0 global.set $fs_eval_configurable");
        for (index, name) in saved.iter().enumerate() {
            entry.add_local_exact(format!("$saved{index}"), T::Anyref);
            let _ = write!(save, " global.get {name} local.set $saved{index}");
            let _ = write!(restore, " local.get $saved{index} global.set {name}");
        }
        // A nested direct eval reuses the runtime's context globals: copy them.
        let context = if direct {
            "global.get $fs_direct_eval_scope global.set $fs_eval_scope
             global.get $fs_direct_eval_var_scope global.set $fs_eval_var_scope
             global.get $fs_direct_eval_this global.set $fs_eval_this
             global.get $fs_direct_eval_new_target global.set $fs_eval_new_target"
        } else {
            ""
        };
        entry.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "global.get $fs_unit_linked i32.eqz if call $fs_dynamic_link end
             {save}
             {context}
             ref.null any global.set {COMPLETION}
             global.get $global_strict_mode local.set $strict"
        ))));
        // Code a running program compiles keeps the caller's strictness state.
        entry.add_instruction(W::r#try(
            vec![W::call("$init")],
            vec![(
                "$JSException".into(),
                vec![
                    W::local_set("$result"),
                    W::Identifier(crate::allocator::flat_body(&restore)),
                    W::local_get("$result"),
                    W::throw("$JSException"),
                ],
            )],
            None,
        ));
        entry.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "local.get $strict global.set $global_strict_mode
             global.get {COMPLETION} local.set $result
             {restore}
             local.get $result"
        ))));
        module.add_function(entry);
        if !recipe_only {
            prune_dead_unit_helpers(&mut module);
        }
    }
    if relocatable && data_entry.is_none() && crate::unit_addresses::enabled() {
        time("unit addresses", || crate::unit_addresses::run(&module, data_start, data_end, &names, request.table_length));
    }
    let data_only = data_entry.is_some();
    let wasm = if let Some(wasm) = data_entry { wasm } else { emit_unit(&module, manifest, baseline_globals, Entry::Dynamic)?.1 };
    let mut wasm = if data_only { wasm } else {
        let wasm = time("prune binary names", || crate::wasm_names::prune(wasm))?;
        let sites = frame_sites(&translator, std::iter::empty());
        if request.kind == DynamicKind::Module && lazy_program.is_none() && tier0.is_none()
            && options.optimize_function_tables && wasm.len() >= 64 * 1024
        {
            crate::wasm_names::locate_optimized_frames(wasm, &sites, true)?
        } else {
            crate::wasm_names::locate_frames(wasm, &sites)?
        }
    };
    append_data_literal_keys(&mut wasm, &relocations);
    crate::tier0::linked::append(&mut wasm, &module, request.data_start, &names, tier0.as_ref().map(|(at, count, _)| (*at, *count)))?;
    crate::tier0::report_wasm(&wasm)?;
    time("drop unit trees", || { drop(module); drop(translator); });
    let dependencies=lookups.map(|lookups| {
        let mut offsets:Vec<_>=lookups.borrow().iter().copied().collect();offsets.sort_unstable();
        offsets.into_iter().filter_map(|offset| {
            let offset=u32::try_from(offset).ok()?;
            let at=request.names.binary_search_by_key(&offset,|(at,_)|*at).ok()?;
            Some(request.names[at].clone())
        }).collect()
    }).unwrap_or_default();
    // An eval root that runs as data, with no native function of its own,
    // links like a direct-path unit: its data may be reclaimed after release.
    let reclaimable = eval_root.is_some() && matches!(request.kind, DynamicKind::Eval | DynamicKind::DirectEval)
        && !relocatable && reclaimable_request(request);
    Ok(CompiledLazyUnit {unit:DynamicUnit {wasm,data,names,sources},dependencies,lazy_program,lazy_sites,eval_root,reclaimable,suspends:false})
}

impl Runtime {
    /// Compile a batch of a lazily compiled program's deferred functions
    /// (lazy.rs) as a dynamic unit against a running store's link state.
    /// Must run on a compiler thread.
    pub fn compile_lazy(&self, request: &crate::lazy::LazyRequest) -> std::result::Result<DynamicUnit, DynamicError> {
        self.compile_lazy_for_cache(request, false).map(|compiled| compiled.unit)
    }

    /// Compile a bound, live batch. For cached batches also record the
    /// canonical names whose offsets the code embeds.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn compile_background_tier_up(&self, request: &crate::lazy::LazyRequest, ids: &[u32],
        track: bool, plans: &crate::speculative::Plans, reads: &crate::tier0::read_feedback::Snapshot,
        xm_targets: &[crate::call_feedback::CrossModuleTarget],
        xm_inlines: &[crate::spec_inline::CrossModuleInlineSource],
        harvested_ics: Option<&crate::lookups::compact_ic::HarvestedSnapshots>,
    ) -> Result<(DynamicUnit, Vec<(u32, Vec<u8>)>, Vec<crate::lookups::compact_ic::FunctionIcLayout>)> {
        let (compiled, ic_layout) = compile_lazy_bodies_with_xm(self, request, track, Some(ids), LazyPlacement::Bound,
            Some((plans, reads)), xm_targets, xm_inlines, harvested_ics, None, None)?;
        Ok((compiled.unit, compiled.dependencies, ic_layout))
    }

    pub(crate) fn compile_visit_tier_up(&self, request: &crate::lazy::LazyRequest, ids: &[u32]) -> Result<(DynamicUnit, Vec<(u32, Vec<u8>)>)> {
        let compiled = compile_lazy_unit(self, request, true, Some(ids), true)?;
        Ok((compiled.unit, compiled.dependencies))
    }

    pub(crate) fn compile_lazy_for_cache(&self, request: &crate::lazy::LazyRequest, track: bool) -> std::result::Result<CompiledLazyUnit, DynamicError> {
        compile_lazy_unit(self, request, track, None, false).map_err(|error| DynamicError::Unsupported(format!("{error:#}")))
    }
}

pub(crate) struct CompiledLazyUnit {
    pub unit: DynamicUnit,
    /// Existing canonical names whose offsets are embedded by this batch.
    pub dependencies: Vec<(u32, Vec<u8>)>,
    pub lazy_program: Option<std::sync::Arc<crate::lazy::Program>>,
    pub lazy_sites: Vec<u32>,
    pub eval_root: Option<u32>,
    /// Prepared by the direct oxc-to-data path as eval or Function code: its
    /// data may be reclaimed after release (`dynamic::regions`).
    pub reclaimable: bool,
    /// It defines a generator or async function: its regions also wait for
    /// no suspended interpreter frame to name a record inside them.
    pub suspends: bool,
}

/// The text of the store's canonical name at `offset` (names are ordered by
/// offset).
fn store_name(names: &[(u32, Vec<u8>)], offset: i32) -> Option<String> {
    let offset = u32::try_from(offset).ok()?;
    let at = names.binary_search_by_key(&offset, |(at, _)| *at).ok()?;
    char::decode_utf16(names[at].1.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])))
        .collect::<std::result::Result<String, _>>().ok()
}

/// The keys of `names` that `translator` has given identifiers, without
/// adding any.
fn held_keys<'a>(translator: &WasmTranslator, names: impl Iterator<Item = &'a String>) -> BTreeSet<i32> {
    names.filter_map(|name| held_key(translator, name)).collect()
}

fn held_key(translator: &WasmTranslator, name: &str) -> Option<i32> {
    let symbol = translator.interner.get(name)?;
    translator.identifiers_map.get(&(symbol.get() as i32)).copied()
}

/// The spelling of a free name that the request's linked names lack, if
/// exactly one spelling in the shared layers has this key.
fn held_name(module: &tarnik_ast::WatModule, names: &[(u32, Vec<u8>)], offset: i32) -> Option<String> {
    let offset = usize::try_from(offset).ok()?;
    // The runtime's names precede the store's. Addresses after the
    // snapshot cannot occur in either layer.
    if names.last().is_some_and(|(last, _)| offset > *last as usize) { return None; }
    let mut found = module.shared_data_offsets.iter()
        .flat_map(|layer| layer.iter().filter(move |entry| *entry.1 == offset).map(|entry| entry.0));
    let units = found.next()?;
    if found.any(|other| other != units) { return None; }
    char::decode_utf16(units.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])))
        .collect::<std::result::Result<String, _>>().ok()
}

// A method's computed key belongs to its creation context, not its body.
// Parse that header in a permissive suspension context, then erase only the
// already-evaluated key. Keep UTF-16 offsets and line breaks for source mapping.
fn neutralize_computed_method_key(text: &str, wrapped: &mut String, prefix: u32) -> Result<()> {
    // Inspect only the header of ordinary methods, without allocating or
    // reparsing their bodies. Trivia can contain parentheses or brackets.
    let mut header = text;
    let computed = loop {
        if let Some(rest) = header.strip_prefix("/*") {
            header = &rest[rest.find("*/").context("method comment")? + 2..];
        } else if let Some(rest) = header.strip_prefix("//") {
            header = &rest[rest.find(['\r', '\n', '\u{2028}', '\u{2029}']).unwrap_or(rest.len())..];
        } else {
            match header.chars().next() {
                Some('[') => break true,
                Some('(' | '\'' | '"') | None => break false,
                Some(c) => header = &header[c.len_utf8()..],
            }
        }
    };
    if !computed { return Ok(()); }
    use oxc_ast_visit::Visit;
    struct Key(Option<oxc_span::Span>);
    impl<'a> Visit<'a> for Key {
        fn visit_object_property(&mut self, p: &oxc_ast::ast::ObjectProperty<'a>) {
            if p.computed && self.0.is_none() {
                self.0 = Some(oxc_span::GetSpan::span(&p.key));
            }
        }
    }
    let mut key_span = None;
    // `await` and `yield` may also be identifiers in the creation context.
    // Try ordinary syntax first, then the two suspension grammars.
    for shell in ["function __method_key__(){return ({", "function* __method_key__(){return ({", "async function* __method_key__(){return ({"] {
        let contextual = format!("{shell}{text}\n}});}}");
        let arena = oxc_allocator::Allocator::default();
        let parsed = oxc_parser::Parser::new(&arena, &contextual, oxc_span::SourceType::script())
            .with_options(oxc_parser::ParseOptions { enable_ident_hashes: false, ..Default::default() }).parse();
        if !parsed.diagnostics.is_empty() { continue; }
        let mut key = Key(None);
        key.visit_program(&parsed.program);
        key_span = key.0.map(|span| (span.start as usize - shell.len(), span.end as usize - shell.len()));
        break;
    }
    let (start, end) = key_span.context("cannot parse computed method header")?;
    let mut neutral = String::with_capacity(end - start);
    // The expression's first code unit becomes zero; the rest is padding.
    // Parenthesized computed keys include their parentheses in this span.
    for c in text[start..end].chars() {
        if matches!(c, '\r' | '\n' | '\u{2028}' | '\u{2029}') { neutral.push(c); }
        else { for _ in 0..c.len_utf16() { neutral.push(' '); } }
    }
    let at = neutral.find(' ').context("empty computed method key")?;
    neutral.replace_range(at..at + 1, "0");
    wrapped.replace_range(prefix as usize + start..prefix as usize + end, &neutral);
    Ok(())
}

const CONTROL_DATA_SHIFT: u32 = 65_536;
const CONTROL_TABLE_SHIFT: usize = 128;
const CONTROL_NAMESPACE: u32 = 16_384;

// Fixed control compiles the same ids with the same private name directory
// at a different namespace, against concrete addresses. The caller never installs it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LazyPlacement {
    Bound,
    Visit,
    #[cfg(any(test, debug_assertions))]
    FixedControl,
}
impl LazyPlacement {
    fn fixed_control(self) -> bool {
        #[cfg(any(test, debug_assertions))]
        { self == Self::FixedControl }
        #[cfg(not(any(test, debug_assertions)))]
        { false }
    }
}

#[cfg(any(test, debug_assertions))]
pub(crate) mod portable_check;

fn compile_lazy_unit(runtime: &Runtime, request: &crate::lazy::LazyRequest, track: bool, background_ids: Option<&[u32]>, portable: bool) -> Result<CompiledLazyUnit> {
    let placement = if portable { LazyPlacement::Visit } else { LazyPlacement::Bound };
    #[cfg(any(test, debug_assertions))]
    if portable && portable_check::enabled() {
        return portable_check::compile(runtime, request, track, background_ids);
    }
    compile_lazy_bodies(runtime, request, track, background_ids, placement, None, None, None)
}

fn compile_lazy_bodies(runtime: &Runtime, request: &crate::lazy::LazyRequest, track: bool,
    background_ids: Option<&[u32]>, placement: LazyPlacement,
    profiles: Option<(&crate::speculative::Plans, &crate::tier0::read_feedback::Snapshot)>,
    policy: Option<&mut crate::lookups::CallerSizePolicy<'_>>,
    inspect: Option<&mut dyn FnMut(&WatModule) -> Result<()>>,
) -> Result<CompiledLazyUnit> {
    compile_lazy_bodies_with_xm(runtime, request, track, background_ids, placement, profiles, &[], &[], None, policy, inspect)
        .map(|(compiled, _)| compiled)
}

#[allow(clippy::too_many_arguments)]
fn compile_lazy_bodies_with_xm(runtime: &Runtime, request: &crate::lazy::LazyRequest, track: bool,
    background_ids: Option<&[u32]>, placement: LazyPlacement,
    profiles: Option<(&crate::speculative::Plans, &crate::tier0::read_feedback::Snapshot)>,
    xm_targets: &[crate::call_feedback::CrossModuleTarget],
    xm_inlines: &[crate::spec_inline::CrossModuleInlineSource],
    harvested_ics: Option<&crate::lookups::compact_ic::HarvestedSnapshots>,
    policy: Option<&mut crate::lookups::CallerSizePolicy<'_>>,
    inspect: Option<&mut dyn FnMut(&WatModule) -> Result<()>>,
) -> Result<(CompiledLazyUnit, Vec<crate::lookups::compact_ic::FunctionIcLayout>)> {
    use crate::timings::time;
    let program = &request.program;
    let portable = placement == LazyPlacement::Visit;
    let private_names = placement != LazyPlacement::Bound;
    let fixed_control = placement.fixed_control();
    let namespace = if fixed_control { CONTROL_NAMESPACE } else if portable { 0 } else { request.id_base };
    let data_start = if fixed_control {
        request.data_start.checked_add(CONTROL_DATA_SHIFT).context("no room for differential data placement")?
    } else { request.data_start };
    let table_length = request.table_length.checked_add(usize::from(fixed_control) * CONTROL_TABLE_SHIFT)
        .context("no room for differential table placement")?;
    let batch_ids = program.batch(request.batch as usize).context("lazy batch")?;
    let ids = background_ids.map(crate::lazy::BatchIds::Owned).unwrap_or(batch_ids);
    // Small callees of other units, compiled here only to be inlined.
    let clones = match (background_ids, profiles) {
        (Some(ids), Some(_)) if placement == LazyPlacement::Bound && runtime.options.optimize_function_tables
            && runtime.options.optimize_call_arguments => crate::spec_inline::chain::select(request, ids),
        _ => Vec::new(),
    };
    // Each function's text, wrapped to parse on its own, with the
    // strictness of the code around it.
    let manifest = &runtime.manifest;
    let baseline = runtime.baseline()?;
    let mut translator = time("fork runtime view", || baseline.fork_unit(Interner::default()));
    if background_ids.is_some() && !fixed_control {
        translator.module.unit_data_base = Some(data_start as usize);
        translator.module.unit_table_base = Some(table_length);
    }
    let lookups = track.then(|| translator.module.track_data_lookups());
    {
        let module = &mut translator.module;
        detach_runtime_bodies(module);
        let start = data_start as usize;
        ensure!(start >= manifest.data_end as usize && start % 4 == 0, "invalid dynamic data start");
        if private_names {
            // Carry property names and strings in the relocatable unit. A
            // previous visit may have registered them anywhere in the Store.
            // Preserve the exact keys used by the compiler's outer-binding
            // tables; the installer validates those positive dependencies.
            let mut free = tarnik_ast::DataOffsets::default();
            for id in ids.iter() {
                for (key, _) in program.free(id).iter() {
                    if let Ok(key) = u32::try_from(key)
                        && let Ok(at) = request.names.binary_search_by_key(&key, |(at, _)| *at) {
                        free.entry(request.names[at].1.clone()).or_insert(key as usize);
                    }
                }
            }
            if !free.is_empty() { module.shared_data_offsets.insert(0, std::sync::Arc::new(free)); }
        } else {
            module.shared_data_offsets.insert(0, store_names(request.names_key, &request.names));
        }
        module.data_offset = start;
    }
    // A hint only: use the original program's source, not the isolated body.
    // There are no new entries for ordinary programs that never name Wasm.
    translator.web_features=if program.scripts.iter().any(|s|s.text.contains("WebAssembly")) {crate::web_platform::bit(crate::web_platform::Group::Wasm)} else {0};
    translator.direct_eval = true;
    translator.oxc_eager_metadata = Some(crate::oxc_native::eager_metadata);
    let mut installs = Vec::with_capacity(ids.len() + clones.len());
    let mut rewritten_feedback_headers = std::collections::BTreeSet::new();
    let mut outer = BTreeMap::new();
    let mut frame_roots = Vec::new();
    let mut class_prefixes = HashMap::new();
    // Global resolution of the batch's bodies, for OFFSCRIPT_OXC_NATIVE_STATS:
    // complete (every free name spelled), from linked names alone (as before
    // the runtime's names were consulted), partial, none (no free-name table).
    let mut resolution = [0usize; 4];
    let module_names = (runtime.options.optimize_lookups && program.scripts.iter().all(|script| script.module)).then(|| {
        program.scripts.iter().map(|script| crate::oxc_module::module_names(&script.text, script.identity)).collect::<Vec<_>>()
    });
    let parsing = crate::timings::phase("lazy parse and lower");
    for id in ids.iter().chain(clones.iter().copied()) {
        let function = program.function(id as usize).context("lazy function")?;
        let script = &program.scripts[function.candidate.script as usize];
        let text = script
            .text
            .get(function.candidate.start as usize..function.candidate.end as usize)
            .context("lazy function text")?;
        let context = program.contexts.get(&id).map(AsRef::as_ref);
        let frame = context.and_then(|c| c.frame).unwrap_or_default();
        let identity = frame.shown.map_or(script.identity, |(identity, _, _)| identity);
        let start_unit = function.candidate.start_unit;
        let class_start = function.candidate.start.checked_sub(frame.class_prefix).context("constructor frame bounds")?;
        let class_prefix = script.text.get(class_start as usize..function.candidate.start as usize).context("constructor source span")?;
        let frame_start = start_unit.checked_sub(class_prefix.encode_utf16().count() as u32).context("constructor frame offset")?;
        let environment = context.filter(|c| c.lexical_context());
        let preparation = environment.and_then(|c| c.preparation);
        let (mut wrapped, mut prefix) = match preparation {
            Some(0) => (text.to_owned(), 0),
            Some(tag) => {
                let prefix = if matches!(tag.checked_sub(16), Some(7 | 8 | 11 | 12)) { "(function(){" } else { "(function(){return " };
                (format!("{prefix}{text}\n;}});"), prefix.len() as u32)
            }
            None => crate::lazy::wrapped(function.candidate.kind, text),
        };
            // Private method names need no private definition in the object
            // wrapper: only their parameters/body are translated. Preserve all
            // source columns by replacing the sigil with one space.
            if function.candidate.kind == jawsm::lazy::LazyKind::Method {
                let original_bytes = wrapped.len();
                neutralize_computed_method_key(text, &mut wrapped, prefix)?;
                // Neutralisation preserves UTF-16 for stack positions, but a
                // non-ASCII computed key can change byte offsets. Keep those
                // callers generic until feedback has a UTF-16 site key.
                if wrapped.len() != original_bytes { rewritten_feedback_headers.insert(id); }
                let end = wrapped.find('(').unwrap_or(wrapped.len());
                // The wrapper's leading parenthesis is not the parameter list.
                let end = wrapped[2..].find('(').map_or(end, |at| at + 2);
                if let Some(at) = wrapped[..end].find('#') { wrapped.replace_range(at..at+1, " "); }
            }
        if let Some(context) = environment.filter(|c| c.preparation.is_none()) {
            // Emit all lexical shells into one allocation: deeply nested
            // private classes must not repeatedly copy the function text.
            let layers = context.private_names.len().max(1);
            let names = context.private_names.iter().flat_map(|names| names.iter());
            let capacity = wrapped.len() + layers * 48 + names.map(|name| name.len() + 2).sum::<usize>();
            let mut contextual = String::with_capacity(capacity);
            for names in context.private_names.iter().map(Some).chain(context.private_names.is_empty().then_some(None)) {
                let start = contextual.len();
                contextual.push_str("(class extends Object {");
                if let Some(names) = names { for name in names { contextual.push('#'); contextual.push_str(name); contextual.push(';'); } }
                contextual.push_str("constructor(){return ");
                prefix += contextual[start..].encode_utf16().count() as u32;
            }
            contextual.push_str(wrapped.trim_end_matches(';'));
            for _ in 0..layers { contextual.push_str(";}})"); }
            contextual.push(';');
            wrapped = contextual;
        }
        {
            translator.tier0_template_context = program.tiered.then_some((function.candidate.script, Some(namespace)));
            // Spell each free name from the request's linked names, those
            // linked since, then the names this thread already holds (the
            // runtime's own, which a program's names share: `s`, `DAY`). Only
            // a key none has stays unresolved, and only its references keep
            // the by-name path.
            let spelled = script.nested.then(|| {
                let mut spelled = crate::oxc_native::OuterNames { names: Vec::new(), unresolved: Vec::new() };
                for (key, _) in program.free(id).iter() {
                    match store_name(&request.names, key)
                        .or_else(|| request.late_names.get(&key).cloned())
                        .or_else(|| held_name(&translator.module, &request.names, key)) {
                        Some(name) => spelled.names.push(name),
                        None => spelled.unresolved.push(key),
                    }
                }
                // The module wrapper's own bindings for `import.meta` and
                // `import()`, which no reference in the source names.
                if script.module { spelled.names.extend(["*import.meta*", "*referrer*"].map(String::from)); }
                spelled
            });
            if crate::oxc_native::stats() {
                match &spelled {
                    None => resolution[3] += 1,
                    Some(spelled) if !spelled.unresolved.is_empty() => resolution[2] += 1,
                    Some(_) => {
                        resolution[0] += 1;
                        if program.free(id).iter().all(|(key, _)| store_name(&request.names, key).is_some()) { resolution[1] += 1; }
                    }
                }
            }
            translator.object_intrinsic_sites.clear();
            if runtime.options.optimize_function_tables && !rewritten_feedback_headers.contains(&id)
                && let Some(sites) = request.call_feedback.get(&id)
            {
                let entries = runtime.code_entries()?;
                for site in sites.iter().filter(|site| !site.construct) {
                    let Some(code) = crate::call_feedback::native_code(site.target) else { continue };
                    if let Some(method) = entries.object_method(code) {
                        translator.object_intrinsic_sites.push((prefix + site.offset, method));
                    }
                }
                translator.object_intrinsic_sites.sort_unstable();
            }
            let outer_names = || spelled;
            // Prefixes are expressed in UTF-16 for source locations. Only use
            // them as byte offsets when the original body actually starts
            // there, including after rewriting computed method headers.
            let reads = module_names.as_ref().map(|names| names[function.candidate.script as usize].as_ref())
                .filter(|_| wrapped.get(prefix as usize..).is_some_and(|body| body.starts_with(text)));
            let wat = crate::oxc_native::translate(
                &mut translator,
                jawsm::lazy::LazySource {
                    text: &wrapped, prefix_units: prefix,
                    base_unit: frame.displayed_unit(start_unit), identity,
                },
                &function, environment, frame.shown.and_then(|(_, at, length)|
                    (start_unit < at).then(|| (prefix + at - start_unit, length))),
                script.undefined_constant, script.module, reads, outer_names,
            )?.with_context(|| format!("oxc deferred function {id} (bytes {}..{}, preparation={preparation:?}) is unsupported",
                function.candidate.start, function.candidate.end))?;
            let table = program.free(id).iter().filter_map(|(key, placed)| {
                // The body names a late binding by its own copy of the text.
                let key = match request.late_names.get(&key) {
                    Some(name) => held_key(&translator, name)?,
                    None => key,
                };
                Some((key, placed.get(key)?))
            }).collect();
            if let Some(params) = request.param_feedback.get(&id)
                && let Some(hint) = crate::param_feedback::function_hint(
                    params,
                    matches!(
                        function.candidate.kind,
                        jawsm::lazy::LazyKind::BaseConstructor
                            | jawsm::lazy::LazyKind::DerivedConstructor
                    ),
                )
            {
                translator.translated_function_hints.insert(wat.clone(), hint);
            }
            frame_roots.push((identity, frame.displayed_unit(frame_start)));
            if frame.class_prefix != 0 { class_prefixes.insert(wat.clone(), frame.class_prefix); }
            outer.insert(wat.clone(), table);
            installs.push((id, wat, function.strict, function.expected_arguments));
        }
    }
    let mut xm_compiled: Vec<(crate::spec_inline::CrossModuleInlineSource, String)> = Vec::new();
    if placement == LazyPlacement::Bound
        && runtime.options.optimize_function_tables
        && runtime.options.optimize_call_arguments
        && crate::spec_inline::xm_inline_enabled()
        && !xm_inlines.is_empty()
    {
        for cand in xm_inlines {
            let (wrapped, prefix) = crate::lazy::wrapped(cand.kind, &cand.source);
            translator.tier0_template_context = None;
            translator.object_intrinsic_sites.clear();
            let outer_names = || {
                let mut spelled = crate::oxc_native::OuterNames {
                    names: Vec::new(),
                    unresolved: Vec::new(),
                };
                if cand.module {
                    spelled.names.extend(["*import.meta*", "*referrer*"].map(String::from));
                }
                Some(spelled)
            };
            if let Ok(Some(wat)) = crate::oxc_native::translate(
                &mut translator,
                jawsm::lazy::LazySource {
                    text: &wrapped,
                    prefix_units: prefix,
                    base_unit: 0,
                    identity: cand.script_identity,
                },
                &cand.function,
                None,
                None,
                cand.undefined_constant,
                cand.module,
                None,
                outer_names,
            ) {
                outer.insert(wat.clone(), BTreeMap::new());
                xm_compiled.push((cand.clone(), wat));
            }
        }
    }
    if portable { crate::lazy::relocate_template_namespaces(&mut translator.module)?; }
    drop(parsing);
    if crate::oxc_native::stats() {
        eprintln!("offscript-oxc-native: tierups={} oxc={} global-resolution complete={} linked-only={} partial={} none={}",
            installs.len(), installs.len(), resolution[0], resolution[1], resolution[2], resolution[3]);
    }
    // The unit's top level installs each body: a Function whose code it is,
    // created as a closure would be, so the call protocol pass marks it plain
    // when its body is (the stub's closures then take the mark too).
    let count = i32::try_from(program.functions() + namespace as usize)?;
    let init = translator.function_stack.last_mut().context("lazy unit top level")?;
    // The bodies to install. Clones and cross-module inline candidates follow them.
    let installed = installs.len() - clones.len();
    for (_, wat, strict, length) in &installs[installed..] {
        init.add_instructions(crate::spec_inline::chain::creation(wat, *strict, *length));
    }
    for (cand, wat) in &xm_compiled {
        init.add_instructions(crate::spec_inline::chain::creation(wat, cand.strict, cand.expected_arguments));
    }
    for (id, wat, strict, length) in &installs[..installed] {
        init.add_instructions(vec![
            W::i32_const(i32::try_from(*id + namespace)?),
            W::local_get("$scope"),
            W::ref_func(format!("${wat}")),
            W::ref_null_any(),
            W::call("$new_function"),
            W::i32_const(i32::from(*strict)),
            W::call("$fs_function_with_strict"),
            W::i32_const(*length),
            W::call("$fs_function_with_length"),
            W::i32_const(count),
            W::call("$fs_lazy_install"),
        ]);
    }
    let lazy = crate::bindings::Lazy { stubs: BTreeMap::new(), outer, tier0_owners: BTreeMap::new() };
    let mut chars = crate::constant_strings::Delimiters::new();
    let (mut module, site_functions, _, _) = time("lazy passes", || unit_passes(&mut chars, &request.names, &mut translator, runtime.options, runtime.arities()?, &lazy, None, false))?;
    time("lazy function sources", || jawsm::resolve_function_sources(&mut module, &translator.source_table)).map_err(anyhow::Error::msg)?;
    let sites_start = module.data_offset.checked_add(3).context("data overflow")? & !3;
    let sites_end = crate::lookups::place_read_sites(&mut module, &site_functions, sites_start)?;
    let (mut ic_layout, harvested_cells) = if background_ids.is_some()
        && !portable
        && !fixed_control
        && runtime.options.optimize_lookups
        && program.tiered
        && program.batch_full_tier(request.batch)
    {
        let mut layouts = Vec::new();
        let mut bound_cells = BTreeMap::new();
        let unit_data_map: HashMap<usize, &[u8]> =
            module.data.iter().map(|(off, b)| (*off, b.as_slice())).collect();
        let mut name_cache: HashMap<i32, Option<Vec<u8>>> = HashMap::new();
        let resolve_name = |off: i32,
                            module: &WatModule,
                            unit_data: &HashMap<usize, &[u8]>,
                            cache: &mut HashMap<i32, Option<Vec<u8>>>|
         -> Option<Vec<u8>> {
            if let Some(hit) = cache.get(&off) {
                return hit.clone();
            }
            let found = usize::try_from(off).ok().and_then(|u| {
                if let Some(&bytes) = unit_data.get(&u) {
                    return Some(bytes.to_vec());
                }
                if let Ok(u32_off) = u32::try_from(u)
                    && let Ok(at) = request.names.binary_search_by_key(&u32_off, |(at, _)| *at)
                {
                    return Some(request.names[at].1.clone());
                }
                module.shared_data_offsets.iter().find_map(|layer| {
                    layer.iter().find_map(|(bytes, &o)| (o == u).then(|| bytes.clone()))
                })
            });
            cache.insert(off, found.clone());
            found
        };
        for (id, wat, _, _) in &installs[..installed] {
            let Some(f) = module.get_function(wat.trim_start_matches('$')) else { continue };
            let sites = crate::lookups::compact_ic::collect_function_ic_sites(
                f,
                data_start as usize,
                |off| resolve_name(off, &module, &unit_data_map, &mut name_cache),
            );
            if !sites.is_empty() {
                if let Some(fn_harvested) = harvested_ics.and_then(|h| h.get(id)) {
                    crate::lookups::compact_ic::bind_harvested_function_cells(
                        data_start as usize,
                        &sites,
                        fn_harvested,
                        &mut bound_cells,
                    );
                }
                layouts.push(crate::lookups::compact_ic::FunctionIcLayout { local_id: *id, sites });
            }
        }
        (layouts, bound_cells)
    } else {
        (Vec::new(), BTreeMap::new())
    };
    module.data_offset = if let Some(module_names) = module_names {
        // These cells cache a Scope position. The helper still follows
        // ModuleImport through fs_scope_read and honors TDZ/write flags.
        // The module's never-written bindings and imports, by this unit's
        // keys: only names the batch already holds can be read by it.
        let (mut constants, mut imports) = (BTreeSet::new(), BTreeSet::new());
        for names in module_names {
            constants.extend(held_keys(&translator, names.constants.iter()));
            imports.extend(held_keys(&translator, names.imports.iter()));
        }
        crate::module_sites::place(&mut module, &site_functions, sites_end, &constants, &imports, true)?
    } else { sites_end };
    // Scalar argument lowering moves these bodies into fs_scalar_body_* and
    // leaves adapters under the original names. Install the sites first,
    // as finish_unit does, so the implementation keeps the same cache cells.
    let bodies: std::collections::BTreeMap<_, _> = installs.iter().map(|(id, wat, _, _)| (*id, wat.trim_start_matches('$').to_owned())).collect();
    let feedback: crate::call_feedback::Bodies = request.call_feedback.iter().filter_map(|(id, sites)| {
        if rewritten_feedback_headers.contains(id) { return None; }
        let body = bodies.get(id)?.clone();
        let sites = sites.iter().filter_map(|site| {
            let (at, target) = (&site.offset, &site.target);
            if crate::call_feedback::wasm_source(*target) {return Some((*at,crate::call_feedback::Target {body:format!("fs_wasm_source_{target}"),construct:false,protocol:false,arrow:false,clone_of:None}));}

            if let Some(code) = crate::call_feedback::native_code(*target) {
                let name = runtime.code_entries().ok()?.direct_native(code).filter(|_| !site.construct)?;
                return Some((*at, crate::call_feedback::Target { body: crate::call_feedback::native_body(code, name), construct: false, protocol: false, arrow: false, clone_of: None }));
            }

            if let Some(slot) = crate::call_feedback::xm_slot(*target) {
                let xm = xm_targets.get(slot)?;
                if xm.arrow && site.construct { return None; }
                if site.construct && !crate::call_feedback::constructs() { return None; }
                return Some((*at, crate::call_feedback::Target {
                    body: crate::call_feedback::xm_body(slot),
                    construct: site.construct,
                    protocol: site.construct && crate::call_feedback::constructs(),
                    arrow: xm.arrow,
                    clone_of: None,
                }));
            }

            // Non-construct calls to arrows pass the closure's lexical receiver
            // (`Function.$this`) directly after the code guard, so arrows
            // compiled in other batches are valid external direct-call targets
            // too. Arrows are never constructible (`!site.construct`).
            let arrow = program.function(*target as usize)?.candidate.kind == jawsm::lazy::LazyKind::Arrow;
            let clone = clones.binary_search(target).is_ok();
            let name = bodies.get(target).filter(|_| !clone || !site.construct).cloned().or_else(|| ((!arrow || !site.construct) && (request.compiled_call_targets.contains(target) || site.construct && request.compiled_construct_targets.contains(target)))
                .then(|| format!("fs_external_body_{}", namespace + target)))?;
            Some((*at, crate::call_feedback::Target { body: name, construct: site.construct, protocol: site.construct && crate::call_feedback::constructs() && !request.compiled_call_targets.contains(target), arrow,
                clone_of: (clone && !site.construct).then(|| (namespace + target) as i32) }))
        }).collect();
        Some((body, sites))
    }).collect();
    let constructors = (program.tiered && crate::call_feedback::enabled() && crate::call_feedback::constructs()).then(|| bodies.iter()
        .filter(|(id, _)| clones.binary_search(id).is_err() && program.function(**id as usize).is_some_and(|f| matches!(f.candidate.kind,
            jawsm::lazy::LazyKind::Declaration | jawsm::lazy::LazyKind::Expression | jawsm::lazy::LazyKind::BaseConstructor | jawsm::lazy::LazyKind::DerivedConstructor)))
        .map(|(_, name)| name.clone()).collect());
    let clone_scalars: HashSet<String> = clones
        .iter()
        .map(|id| format!("fs_scalar_body_{}", bodies[id]))
        .collect();
    let stats = time("lazy tables and call protocol", || {
        crate::spec_inline::with_excluded_committed_callees(&clone_scalars, || {
            lower_tables_with_feedback(&mut module, runtime, table_length,
                (!feedback.is_empty()).then_some(&feedback), constructors.as_ref(), false, false,
                profiles.map(|p| p.0).filter(|plans| !plans.is_empty()).map(|plans| crate::speculative::Batch { plans, bodies: &bodies, namespace }))
        })
    })?;
    if crate::call_feedback::stats() {
        stats.log_calls("batch", program.scripts.iter().map(|script| &*script.text));
    }
    if !xm_compiled.is_empty() {
        crate::spec_inline::inline_cross_module_sites(&mut module, clones.len(), &xm_compiled);
    }
    {
        let mut temp_scalars = clone_scalars;
        for (_, wat) in &xm_compiled {
            let bare = wat.trim_start_matches('$');
            temp_scalars.insert(format!("fs_scalar_body_{bare}"));
            temp_scalars.insert(format!("fs_numeric_body_{bare}"));
        }
        crate::spec_inline::inline_committed_direct_sites(&mut module, None, &temp_scalars, true);
        if !temp_scalars.is_empty() {
            crate::spec_inline::strip_dead_inl_bails(&mut module, true);
        }
    }
    if !clones.is_empty() || !xm_compiled.is_empty() {
        let mut temp_names: Vec<String> = clones.iter().map(|id| bodies[id].clone()).collect();
        temp_names.extend(xm_compiled.iter().map(|(_, wat)| wat.trim_start_matches('$').to_owned()));
        let kept = crate::spec_inline::chain::finish(&mut module, &temp_names);
        if !clones.is_empty() && std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
            eprintln!("offscript-chain-clones: {}", serde_json::json!({"base": namespace, "functions": installed, "clones": clones, "called": kept,
                "source": clones.iter().filter_map(|&id| program.function_span(id as usize)).map(|(start, end)| end - start).sum::<u32>()}));
        }
    }
    if runtime.options.optimize_function_tables {
        crate::lazy::compact_body_installs(&mut module, installed, program.tiered && crate::call_feedback::enabled(), table_length)?;
    }
    if portable { crate::lazy::relocate_body_installs(&mut module, installed)?; }
    // After every pass that recognizes generic global reads, as finish_unit.
    // Promoted code optimizes straight-line reads across calls too. Other
    // Full batches use the static loop heuristic; Quick batches stay generic.
    let mut record_census = None;
    if runtime.options.optimize_lookups && program.batch_full_tier(request.batch) && manifest.functions.get("$fs_binding_miss").is_some() && crate::global_records::offered(
        |name| manifest.functions.get(name).is_some(),
        |name| manifest.globals.get(name).is_some(),
    ) {
        let reads = crate::lazy::stats().then(|| crate::global_records::read_census(&module, &translator.global_lexical_names));
        let stats = time("global records", || {
            if program.tiered {
                crate::global_records::hot_reads(&mut module, &translator.global_lexical_names)
            } else {
                crate::global_records::loop_reads(&mut module, &translator.global_lexical_names)
            }
        });
        record_census = reads.map(|reads| (reads, stats));
    }
    if program.batch_full_tier(request.batch) {
        // Tier-up batches hold a tiered program's hot functions: the
        // unit-local entries' compile cost is small there, and without
        // them tiered code ran up to 13% more instructions than eager
        // (richards, the Zoo tiering gate).
        // Not the split entry: its inlining's compile cost outweighed its
        // hits there (the page +1%).
        time("inline loop reads", || crate::lookups::inline_loop_reads_with_policy(&mut module, true, false, policy));
    }
    // As a program unit's: its bodies are the program's functions, and
    // marked ones count their own calls (docs/stack-overflow.md).
    if runtime.options.optimize_properties {
        time("js scalar replacement", || crate::js_scalar::run(&mut module, None));
    } else {
        crate::js_scalar::strip_markers(&mut module);
    }
    time("function splitting", || crate::function_splitting::split(&mut module))?;
    time("local slots", || crate::local_slots::run_final(&mut module));
    // Run before ordinary cleanup groups straight-line reads. Only functions
    // selected for a layout need a private copy of their instruction tree.
    if runtime.options.optimize_lookups && program.tiered && program.batch_full_tier(request.batch)
        && crate::lookups::shape_layout::enabled()
    {
        time("shape layouts", || crate::lookups::shape_layout::run(&mut module));
    }
    time("late cleanup", || cleanup_unit(&mut module, &chars, runtime))?;
    let counts = manifest.functions.get("$fs_call_enter").is_some();
    time("landing pads", || crate::call_protocol::landing_pads(&mut module, counts));
    crate::call_protocol::localize_budget(&mut module, counts);
    let reads = profiles.map(|p| p.1).filter(|reads| !reads.is_empty());
    let mut site_constants = Vec::new();
    if runtime.options.optimize_lookups && program.tiered && program.batch_full_tier(request.batch)
        && crate::lookups::compact_ic::enabled()
    {
        time("compact ic", || {
            crate::lookups::compact_ic::run_sites(&mut module, Some(&harvested_cells), &mut site_constants)
        });
    }
    // Two shape words per site with a constant path, which each Store that
    // installs this unit fills in.
    let shape_words = module.data_offset.checked_add(3).context("data overflow")? & !3;
    module.data_offset = shape_words + 8 * site_constants.len();
    let load_shapes = crate::lookups::compact_ic::place_shape_globals(&mut module, &site_constants, shape_words)?;
    if !site_constants.is_empty() {
        let at: HashMap<i32, usize> = site_constants.iter().enumerate().map(|(at, &(cell, _))| (cell, at)).collect();
        for site in ic_layout.iter_mut().flat_map(|function| &mut function.sites) {
            let Some(&at) = i32::try_from(data_start + site.rel_offset).ok().and_then(|cell| at.get(&cell)) else { continue };
            site.constant = Some((u32::try_from(shape_words + 8 * at)? - data_start, site_constants[at].1));
        }
    }
    if runtime.options.optimize_lookups && program.tiered && program.batch_full_tier(request.batch)
        && crate::lookups::hot_reads::enabled()
    {
        let params = crate::lookups::hot_reads::object_params(&bodies, &request.param_feedback);
        time("hot reads", || crate::lookups::hot_reads::promote(&mut module, &params, &bodies, reads));
    }
    // Only join residual calls. A profiled direct call or specialized read
    // takes precedence over combining two general dispatches.
    if runtime.options.optimize_lookups && program.tiered && program.batch_full_tier(request.batch)
        && crate::lookups::method_pair::enabled()
    {
        time("method pairs", || crate::lookups::method_pair::run(&mut module));
    }
    if runtime.options.optimize_lookups && program.tiered && program.batch_full_tier(request.batch)
        && crate::lookups::compact_ic::enabled()
    {
        crate::lookups::compact_ic::localize_residual_methods(&mut module);
    }
    // Give the shared method helpers and loop callbacks first pick. Only
    // rewrite promoted units, outside the live Tier 2 call-site numbering.
    if counts && program.tiered && crate::call_protocol::cross_call_enabled() && !crate::tier2::enabled() {
        time("cross calls", || crate::call_protocol::expand_cross_calls(&mut module));
    }
    crate::call_adapters::run(&mut module, false, table_length);
    let data_start = data_start as usize;
    let data_end = module.data_offset.checked_add(3).context("data overflow")? & !3;
    let mut data = vec![0_u8; data_end - data_start];
    let mut names: Vec<(u32, Vec<u8>)> = Vec::new();
    for (offset, bytes) in module.data.iter().filter(|(offset, _)| *offset >= data_start) {
        let at = offset - data_start;
        data[at..at + bytes.len()].copy_from_slice(bytes);
        // Raw data (a large literal's encoding) is not a name.
        if module.is_name(*offset) {
            names.push((u32::try_from(*offset)?, bytes.clone()));
        }
    }
    for word in data[shape_words - data_start..][..8 * site_constants.len()].chunks_exact_mut(4) {
        word.copy_from_slice(&crate::lookups::compact_ic::NO_SHAPE.to_le_bytes());
    }
    let relocations = data_literal_relocations(&module, &data, data_start)?;
    if background_ids.is_some() && !fixed_control { index_data_literal_keys(&module, &mut data, data_start, &names)?; }
    let bases = module.function_tables.keys().map(|name| (name.to_string(), table_length)).collect();
    let mut link = table_link(&module, &bases)?;
    for instruction in &module.unit_initializers { write!(link, " {instruction}")?; }
    module.globals.insert(
        "$fs_unit_linked".into(),
        Global { name: "$fs_unit_linked".into(), ty: T::I32, mutable: true, init: vec![W::i32_const(0)] },
    );
    let linking = format!("global.get $fs_unit_linked i32.eqz if {link} i32.const 1 global.set $fs_unit_linked end");
    let mut link_only = WatFunction::new("fs_dynamic_link");
    // Linking again binds call targets installed since (`background::late`).
    let relinking = program.scripts.first().filter(|s| s.module && program.tiered)
        .and_then(|_| crate::dynamic::rebind_late_calls(&module.unit_initializers))
        .map(|rebind| format!("global.get $fs_unit_linked if {rebind} else {link} i32.const 1 global.set $fs_unit_linked end"));
    link_only.add_instruction(W::Identifier(crate::allocator::flat_body(relinking.as_deref().unwrap_or(&linking))));
    module.add_function(link_only);
    let mut entry = WatFunction::new("fs_dynamic_run");
    entry.add_result(T::Anyref);
    entry.add_instruction(W::Identifier(crate::allocator::flat_body(
        "global.get $fs_unit_linked i32.eqz if call $fs_dynamic_link end",
    )));
    entry.add_instructions(load_shapes);
    entry.add_instructions(vec![W::call("$init"), W::ref_null_any()]);
    module.add_function(entry);
    emit_xm_exports(&mut module, xm_targets);
    prune_dead_unit_helpers(&mut module);
    if let Some(inspect) = inspect { inspect(&module)?; }
    // After `inspect`, which compares each address with the fixed control's.
    if module.unit_data_base.is_some() && crate::unit_addresses::enabled() {
        time("unit addresses", || crate::unit_addresses::run(&module, data_start, data_end, &names, table_length));
    }
    let (_, wasm) = time("lazy emit", || emit_unit(&module, manifest, runtime.baseline_globals()?, Entry::Dynamic))?;
    let wasm = time("lazy prune names", || crate::wasm_names::prune(wasm))?;
    // The batch's own bodies were created by the stubs of an earlier unit.
    let roots = installs.iter().zip(frame_roots).map(|((_, wat, _, _), site)| (wat.as_str(), site));
    let sites = frame_sites(&translator, roots);
    let mut wasm = if runtime.options.optimize_function_tables
        && program.tiered
        && program.batch_full_tier(request.batch)
        && (!harvested_cells.is_empty() || program.batches() == 1)
    {
        crate::wasm_names::locate_optimized_batch_frames(wasm, &sites, &class_prefixes)?
    } else {
        crate::wasm_names::locate_batch_frames(wasm, &sites, &class_prefixes)?
    };
    append_data_literal_keys(&mut wasm, &relocations);
    if std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
        let spans: Vec<_> = ids.iter().map(|id| {
            let function = program.function(id as usize).expect("validated lazy function");
            let candidate = &function.candidate;
            (candidate.script, candidate.start, candidate.end)
        }).collect();
        crate::tier0::report_tierup(&wasm, &spans)?;
    }

    if let Some(((names, sites), stats)) = record_census {
        match crate::global_records::reader_wasm_stats(&wasm) {
            Ok((helpers, bytes)) => eprintln!("offscript-lazy-records: batch {} read_names {names} read_sites {sites} hot_names {} optimized_sites {} reader_helpers {helpers} record_globals {} reader_wasm_body_bytes {bytes}",
                request.batch, stats.names, stats.sites, stats.names * 2),
            Err(error) => eprintln!("offscript-lazy-records: batch {} census error {error}", request.batch),
        }
    }
    let dependencies = if let Some(lookups) = lookups {
        let mut offsets = lookups.borrow_mut();
        // These direct keys reach outer-binding lowering without an add_data
        // lookup. The first identifier-cache insertion otherwise resolves
        // through add_data; a unit fork starts with an empty identifier cache.
        for id in ids.iter().chain(clones.iter().copied()) {
            for (offset, _) in program.free(id).iter() {
                if let Ok(offset) = usize::try_from(offset) { offsets.insert(offset); }
            }
        }
        let mut offsets: Vec<_> = offsets.iter().copied().collect();
        offsets.sort_unstable();
        offsets.into_iter().filter_map(|offset| {
            let offset = u32::try_from(offset).ok()?;
            let at = request.names.binary_search_by_key(&offset, |(at, _)| *at).ok()?;
            Some(request.names[at].clone())
        }).collect()
    } else { Vec::new() };
    Ok((CompiledLazyUnit { unit: DynamicUnit { wasm, data, names, sources: Vec::new() }, dependencies, lazy_program: None, lazy_sites: Vec::new(), eval_root: None, reclaimable: false, suspends: false }, ic_layout))
}

/// Emit self-describing cross-module link exports (`offscript.xm.{count,meta,bind}`)
/// so even a `.tier` image loaded cold from disk carries its own portable link table.
fn emit_xm_exports(module: &mut WatModule, xm_targets: &[crate::call_feedback::CrossModuleTarget]) {
    if xm_targets.is_empty() { return; }
    for slot in 0..xm_targets.len() {
        let global = format!("$fs_external_code_xm_{slot}");
        module.globals.entry(global.clone().into()).or_insert_with(|| Global {
            name: global.into(),
            ty: T::I32,
            mutable: true,
            init: vec![W::i32_const(-1)],
        });
    }
    let mut count_fn = WatFunction::new("fs_xm_count");
    count_fn.add_result(T::I32);
    count_fn.add_instruction(W::i32_const(xm_targets.len() as i32));
    module.add_function(count_fn);

    let mut meta_fn = WatFunction::new("fs_xm_meta");
    meta_fn.add_param("$slot", &T::I32);
    meta_fn.add_result(T::I64);
    meta_fn.add_result(T::I32);
    meta_fn.add_result(T::I32);
    for (slot, xm) in xm_targets.iter().enumerate() {
        let packed = (xm.local_id as i32) | ((xm.construct as i32) << 30);
        meta_fn.add_instructions(vec![
            W::local_get("$slot"),
            W::i32_const(slot as i32),
            W::I32Eq,
            W::r#if(vec![
                W::I64Const(xm.script_identity.0 as i64),
                W::i32_const(xm.script_identity.1 as i32),
                W::i32_const(packed),
                W::Return,
            ], None),
        ]);
    }
    meta_fn.add_instructions(vec![W::I64Const(0), W::i32_const(0), W::i32_const(-1)]);
    module.add_function(meta_fn);

    let mut bind_fn = WatFunction::new("fs_xm_bind");
    bind_fn.add_param("$slot", &T::I32);
    bind_fn.add_param("$global_id", &T::I32);
    bind_fn.add_result(T::I32);
    bind_fn.add_local_exact("$resolved", T::I32);
    for (slot, xm) in xm_targets.iter().enumerate() {
        let global = format!("$fs_external_code_xm_{slot}");
        let lookup = if xm.construct { "$fs_lazy_construct_scalar_code" } else { "$fs_lazy_scalar_code" };
        bind_fn.add_instructions(vec![
            W::local_get("$slot"),
            W::i32_const(slot as i32),
            W::I32Eq,
            W::r#if(vec![
                W::local_get("$global_id"),
                W::call(lookup),
                W::local_tee("$resolved"),
                W::i32_const(0),
                W::I32GeS,
                W::r#if(vec![
                    W::local_get("$resolved"),
                    W::global_set(&global),
                ], None),
                W::global_get(&global),
                W::Return,
            ], None),
        ]);
    }
    bind_fn.add_instruction(W::i32_const(-1));
    module.add_function(bind_fn);

    module.exports.push(("offscript.xm.count".into(), "func".into(), "$fs_xm_count".into()));
    module.exports.push(("offscript.xm.meta".into(), "func".into(), "$fs_xm_meta".into()));
    module.exports.push(("offscript.xm.bind".into(), "func".into(), "$fs_xm_bind".into()));
}

/// Remove unit-private helper clones that became unreachable after late
/// cleanup, IC lowering, and adapter sharing. Roots are every non-helper
/// function, export, table entry, and global initializer.
fn prune_dead_unit_helpers(module: &mut WatModule) -> usize {
    fn is_prunable_helper(name: &str) -> bool {
        name.starts_with("fs_local_")
            || name.starts_with("fs_unit_")
            || name.starts_with("fs_branch_")
            || name.starts_with("fs_cold_")
            || name.starts_with("fs_module_constant_")
            || name.starts_with("fs_loop_read_")
            || name.starts_with("fs_loop_put_")
            || name.starts_with("fs_global_read_")
            || name.starts_with("fs_global_miss_")
            || name.starts_with("fs_global_resolve_")
            || name.starts_with("fs_global_reference_get_")
            || name.starts_with("fs_global_put_")
            || name.starts_with("fs_global_const_")
            || (name.starts_with("fs_module_var_") && name.ends_with("_read"))
            || matches!(name, "fs_hot_decode" | "fs_layout_guard" | "fs_layout_learn")
    }
    fn collect_refs(list: &[W], candidates: &std::collections::HashSet<String>, out: &mut Vec<String>) {
        for w in list {
            match w {
                W::Call(n) | W::ReturnCall(n) | W::RefFunc(n) => {
                    let bare = n.trim_start_matches('$');
                    if candidates.contains(bare) {
                        out.push(bare.to_owned());
                    }
                }
                W::Identifier(raw) if raw.contains("$fs_") => {
                    for word in raw.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '$' | '_' | '-' | '.'))) {
                        if let Some(bare) = word.strip_prefix('$')
                            && candidates.contains(bare)
                        {
                            out.push(bare.to_owned());
                        }
                    }
                }
                _ => {}
            }
            crate::late_cleanup::for_each_list(w, |child| collect_refs(child, candidates, out));
        }
    }
    let candidates: std::collections::HashSet<String> = module
        .own_function_values()
        .filter(|f| is_prunable_helper(&f.name))
        .map(|f| f.name.to_string())
        .collect();
    if candidates.is_empty() {
        return 0;
    }
    let mut reachable: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut queue: Vec<String> = Vec::new();
    for (_, _, name) in &module.exports {
        let bare = name.trim_start_matches('$');
        if candidates.contains(bare) && reachable.insert(bare.to_owned()) {
            queue.push(bare.to_owned());
        }
    }
    for table in module.function_tables.values() {
        for name in &table.functions {
            let bare = name.trim_start_matches('$');
            if candidates.contains(bare) && reachable.insert(bare.to_owned()) {
                queue.push(bare.to_owned());
            }
        }
    }
    let mut found = Vec::new();
    for global in module.globals.values() {
        collect_refs(&global.init, &candidates, &mut found);
    }
    for f in module.own_function_values() {
        if !candidates.contains(f.name.as_str()) {
            collect_refs(&f.body.borrow(), &candidates, &mut found);
        }
    }
    for name in found.drain(..) {
        if reachable.insert(name.clone()) {
            queue.push(name);
        }
    }
    while let Some(name) = queue.pop() {
        if let Some(f) = module.get_function(&name) {
            collect_refs(&f.body.borrow(), &candidates, &mut found);
            for next in found.drain(..) {
                if reachable.insert(next.clone()) {
                    queue.push(next);
                }
            }
        }
    }
    let dead = candidates.len() - reachable.len();
    if dead != 0 {
        module.retain_defined_functions(|f| !candidates.contains(f.name.as_str()) || reachable.contains(f.name.as_str()));
    }
    dead
}

/// The relocations of the encoded literal member keys in a unit's `data`
/// (placed at `data_start`): (byte position in data, name offset) pairs,
/// for the custom section `DATA_LITERAL_KEYS`. Read before
/// `index_data_literal_keys` rewrites the words.
fn data_literal_relocations(module: &WatModule, data: &[u8], data_start: usize) -> Result<Vec<u8>> {
    let mut relocations = Vec::new();
    for &position in &module.data_literal_keys {
        let Some(at) = position.checked_sub(data_start) else { continue };
        relocations.extend(u32::try_from(at)?.to_le_bytes());
        relocations.extend_from_slice(data.get(at..at + 4).context("encoded key outside unit data")?);
    }
    Ok(relocations)
}

fn append_data_literal_keys(wasm: &mut Vec<u8>, relocations: &[u8]) {
    if relocations.is_empty() {
        return;
    }
    use wasm_encoder::Encode;
    wasm.push(0); // custom section id
    wasm_encoder::CustomSection {
        name: std::borrow::Cow::Borrowed(DATA_LITERAL_KEYS),
        data: std::borrow::Cow::Borrowed(relocations),
    }.encode(wasm);
}

/// In a position-independent unit, replace each encoded key that is one of
/// the unit's `names` (ordered by offset) by its index there, tagged with
/// bit 1: the linker resolves the unit's names to the realm's addresses, and
/// writes them to the unit's key table in that order (dynamic.rs,
/// `link_independent_script`). Keys of the runtime's names keep their
/// addresses, which every realm shares.
fn index_data_literal_keys(module: &WatModule, data: &mut [u8], data_start: usize, names: &[(u32, Vec<u8>)]) -> Result<()> {
    if module.data_literal_keys.is_empty() {
        return Ok(());
    }
    ensure!(names.windows(2).all(|pair| pair[0].0 < pair[1].0), "unit names out of order");
    for &position in &module.data_literal_keys {
        let Some(at) = position.checked_sub(data_start) else { continue };
        let word = data.get_mut(at..at + 4).context("encoded key outside unit data")?;
        let key = u32::from_le_bytes((&*word).try_into()?);
        if (key as usize) < data_start {
            continue;
        }
        let index = names.binary_search_by_key(&key, |(offset, _)| *offset)
            .map_err(|_| anyhow::anyhow!("encoded key {key} is not a name of the unit"))?;
        let index = u32::try_from(index).ok().filter(|index| *index < 1 << 29).context("too many unit names")?;
        word.copy_from_slice(&(index << 2 | 2).to_le_bytes());
    }
    Ok(())
}

/// Write a runtime's or unit's WAT to `$OFFSCRIPT_UNITS_DUMP`, for debugging.
fn dump(kind: &str, wat: &str) {
    if let Some(directory) = std::env::var_os("OFFSCRIPT_UNITS_DUMP") {
        let path = std::path::Path::new(&directory)
            .join(format!("{kind}-{:016x}.wat", fnv(wat.as_bytes())));
        let _ = std::fs::write(path, wat);
    }
}

/// Report why a program was compiled whole when `OFFSCRIPT_UNITS_DEBUG` is set.
pub fn report(error: &anyhow::Error) {
    if std::env::var_os("OFFSCRIPT_UNITS_DEBUG").is_some() {
        eprintln!("offscript: compiling as one module: {error:#}");
    }
}

/// Instantiate a runtime and a unit in one store; returns both instances.
pub fn instantiate<T: 'static>(
    store: &mut wasmtime::Store<T>,
    linker: &wasmtime::Linker<T>,
    runtime: &wasmtime::Module,
    unit: &wasmtime::Module,
) -> wasmtime::Result<(wasmtime::Instance, wasmtime::Instance)> {
    let instance = linker.instantiate(&mut *store, runtime)?;
    crate::web_crypto::enable(store, instance).map_err(|e|wasmtime::format_err!("{e:#}"))?;
    let namespace = unit
        .imports()
        .next()
        .map(|import| import.module().to_owned())
        .unwrap_or_default();
    let mut imports = Vec::new();
    for import in unit.imports() {
        wasmtime::ensure!(import.module() == namespace, "unit imports one runtime");
        imports.push(
            instance
                .get_export(&mut *store, import.name())
                .ok_or_else(|| wasmtime::format_err!("runtime lacks {}", import.name()))?,
        );
    }
    let unit = wasmtime::Instance::new(&mut *store, unit, &imports)?;
    crate::lazy::pin(store, &instance, &unit)?;
    Ok((instance, unit))
}

thread_local! {
    static RUNTIMES: std::cell::RefCell<HashMap<(Variant, u64, bool), std::rc::Rc<Runtime>>> =
        Default::default();
}

/// A built runtime's Wasm and manifest, shared by every thread of the
/// process. Portable immutable metadata is built once; each compiler thread
/// restores its Rc instruction handles and frozen function index once.
struct Built {
    baseline: std::sync::Arc<std::sync::OnceLock<std::result::Result<RuntimeBaseline, String>>>,
    lookups: std::sync::Arc<Lookups>,
    wasm: RuntimeImage,
    manifest: std::sync::Arc<Manifest>,
}

/// A validated runtime image/manifest transferred from automatic native link
/// selection to its compiler thread. Contains no thread-local instruction IR.
pub(crate) struct NativeRuntimeSeed(std::sync::Arc<Built>);

/// A temporary borrow of immutable runtime bytes during native compilation.
/// The shared owner keeps cacheless builds alive without cloning their Wasm.
enum RuntimeBytes {
    #[cfg(unix)]
    Mapped(crate::runtime_cache::MappedFile),
    Owned(Vec<u8>),
    Shared(std::sync::Arc<Built>),
}

impl AsRef<[u8]> for RuntimeBytes {
    fn as_ref(&self) -> &[u8] {
        match self {
            #[cfg(unix)]
            Self::Mapped(mapping) => mapping.as_ref(),
            Self::Owned(bytes) => bytes,
            Self::Shared(built) => match &built.wasm {
                RuntimeImage::Owned(bytes) => bytes,
                #[cfg(unix)]
                RuntimeImage::File(_) => unreachable!("shared bytes require an owned image"),
            },
        }
    }
}

impl Built {
    fn bytes(self: std::sync::Arc<Self>, check: u64) -> Result<RuntimeBytes> {
        let bytes = match &self.wasm {
            #[cfg(unix)]
            RuntimeImage::File(file) => match file.map() {
                Some(mapping) => RuntimeBytes::Mapped(mapping),
                None => RuntimeBytes::Owned(file.read().context("reading stored runtime")?),
            },
            RuntimeImage::Owned(_) => RuntimeBytes::Shared(self),
        };
        ensure!(wasm_check(bytes.as_ref()) == check, "stored runtime changed");
        Ok(bytes)
    }
}

fn runtime_image(runtime: &Runtime) -> Result<std::sync::Arc<Built>> {
    let slot = BUILT.lock().unwrap_or_else(|error| error.into_inner())
        .as_ref().and_then(|built| built.get(&(runtime.variant, option_bits(runtime.options))))
        .cloned().context("runtime image missing")?;
    let built = slot.get().context("runtime image uninitialized")?
        .as_ref().map_err(|error| anyhow::anyhow!("{error}"))?;
    ensure!(built.manifest.id == runtime.manifest.id, "runtime image changed");
    Ok(built.clone())
}

/// Keep the immutable cache inode, rather than another resident Wasm copy.
/// A thread's public Runtime.wasm remains its own mutable Vec for compatibility.
enum RuntimeImage {
    #[cfg(unix)]
    File(crate::runtime_cache::StoredBytes),
    Owned(Vec<u8>),
}
impl RuntimeImage {
    fn read(&self, keep: bool, check: u64) -> Result<Vec<u8>> {
        match self {
            #[cfg(unix)]
            Self::File(file) => {
                if keep {
                    let bytes = file.read().context("reading stored runtime")?;
                    ensure!(wasm_check(&bytes) == check, "stored runtime changed");
                    return Ok(bytes);
                }
                if let Some(mapping) = file.map() {
                    let bytes = mapping.as_ref();
                    ensure!(wasm_check(bytes) == check, "stored runtime changed");
                    return Ok(Vec::new());
                }
                let bytes = file.read().context("reading stored runtime")?;
                ensure!(wasm_check(&bytes) == check, "stored runtime changed");
                Ok(Vec::new())
            }
            Self::Owned(bytes) => {
                ensure!(wasm_check(bytes) == check, "stored runtime changed");
                Ok(if keep { bytes.clone() } else { Vec::new() })
            }
        }
    }
}

/// Even the script prelude defines constructor field caches. Their counters
/// restart in each translator, so keep unit-local sites out of the runtime's
/// `module` namespace in both fresh and cached translators.
fn unit_site_namespace(variant: Variant, options: crate::JavascriptOptions) -> &'static str {
    if variant == Variant::Browser {
        "bowser_unit"
    } else if crate::node_compat::enabled(options, Some(variant)) {
        "node_unit"
    } else {
        "unit"
    }
}

/// Process-owned metadata has no Rc/RefCell instruction lists. Each compiler
/// thread restores its small mutable handles once; scripts share their frozen
/// indexes and Arc tables. Lifetime/bounds match BUILT's configuration slots.
struct RuntimeBaseline {
    module: tarnik_ast::RuntimeView,
    functions: tarnik_ast::OverlayMap<String>,
    counters: tarnik_ast::OverlayMap<u32>,
    text_keys: bool,
}
impl RuntimeBaseline {
    fn new(baseline: &WasmTranslator) -> Self {
        Self { module: tarnik_ast::RuntimeView::new(&baseline.module),
            functions: baseline.functions.clone(), counters: baseline.function_name_counters.clone(),
            text_keys: baseline.data_literal_text_keys }
    }
    fn restore(&self, variant: Variant, options: crate::JavascriptOptions, manifest: &Manifest) -> WasmTranslator {
        let mut translator = WasmTranslator::new(Interner::default(), self.module.restore());
        let (forwarding, scalar) = call_options(variant, options);
        translator.optimize_argument_forwarding = forwarding;
        translator.localize_lexicals = forwarding;
        translator.native_async_locals = forwarding;
        translator.optimize_scalar_arguments = scalar;
        translator.legacy_timers = crate::web_global::direct_timers(variant, options);
        translator.data_literal_text_keys = self.text_keys;
        translator.functions = self.functions.clone();
        translator.function_name_counters = self.counters.clone();
        translator.tagged_template_namespace = unit_site_namespace(variant, options).into();
        translator.tagged_template_source = manifest.template_source;
        translator.tagged_template_site_count = manifest.template_sites;
        translator.new_sites = manifest.new_sites;
        translator
    }
}

type BuiltSlot = std::sync::Arc<std::sync::OnceLock<std::result::Result<std::sync::Arc<Built>, String>>>;

/// One slot per configuration, filled once per process: threads asking for a
/// runtime that another is building wait for it instead of building their
/// own. At most one entry per variant and option set, for the process's life.
static BUILT: std::sync::Mutex<Option<HashMap<(Variant, u64), BuiltSlot>>> = std::sync::Mutex::new(None);

/// Runtime builds take gigabytes; one at a time per process.
static BUILDING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The runtime for this configuration: built at most once per process (each
/// further thread restores only its local handles), and shared between processes
/// through the private cache when one is configured. Must run on a compiler
/// thread.
pub fn runtime(variant: Variant, options: crate::JavascriptOptions) -> Result<std::rc::Rc<Runtime>> {
    runtime_view(variant, options, true)
}

/// Compiler-only view: compilation uses the manifest, never Runtime.wasm.
/// Do not expose these views through the public runtime() API, which promises
/// an independent mutable Vec. Reuse an existing public view when available;
/// otherwise a separate slot preserves that API for later public requests.
pub(crate) fn runtime_metadata(variant: Variant, options: crate::JavascriptOptions) -> Result<std::rc::Rc<Runtime>> {
    let bits = option_bits(options);
    if let Some(runtime) = RUNTIMES.with(|cache| {
        let cache = cache.borrow();
        cache.get(&(variant, bits, false)).or_else(|| cache.get(&(variant, bits, true))).cloned()
    }) {
        return Ok(runtime);
    }
    runtime_view(variant, options, false)
}

fn runtime_view(variant: Variant, options: crate::JavascriptOptions, keep_wasm: bool) -> Result<std::rc::Rc<Runtime>> {
    runtime_view_seeded(variant, options, keep_wasm, None)
}

fn runtime_view_seeded(
    variant: Variant, options: crate::JavascriptOptions, keep_wasm: bool,
    seed: Option<NativeRuntimeSeed>,
) -> Result<std::rc::Rc<Runtime>> {
    if variant == Variant::Browser { crate::browser::typed::config(); }
    let configuration = (variant, option_bits(options));
    let key = (variant, configuration.1, keep_wasm);
    if let Some(runtime) = RUNTIMES.with(|cache| cache.borrow().get(&key).cloned()) {
        return Ok(runtime);
    }
    let slot = {
        let mut built = BUILT.lock().unwrap_or_else(|error| error.into_inner());
        built.get_or_insert_with(HashMap::new).entry(configuration).or_default().clone()
    };
    let mut own = None;
    let shared = slot.get_or_init(|| {
        if let Some(seed) = seed { return Ok(seed.0); }
        let _building = BUILDING.lock().unwrap_or_else(|error| error.into_inner());
        let (mut runtime, image) = match load(variant, options, keep_wasm) {
            Some(runtime) => runtime,
            None => {
                let mut runtime = Runtime::build(variant, options).map_err(|error| format!("{error:#}"))?;
                // Metadata-only callers can transfer the image. The public
                // mutable Vec needs its independent copy when saving fails.
                let image = save(&runtime).unwrap_or_else(|| RuntimeImage::Owned(
                    if keep_wasm { runtime.wasm.clone() } else { std::mem::take(&mut runtime.wasm) }
                ));
                (runtime, image)
            }
        };
        if let Some(baseline) = runtime.baseline.get() {
            let _ = runtime.shared_baseline.set(Ok(RuntimeBaseline::new(baseline)));
        }
        let built = std::sync::Arc::new(Built { baseline: runtime.shared_baseline.clone(), lookups: runtime.lookups.clone(), wasm: image, manifest: runtime.manifest.clone() });
        if !keep_wasm { runtime.wasm = Vec::new(); }
        own = Some(runtime);
        Ok(built)
    });
    let runtime = match own {
        Some(runtime) => runtime,
        None => {
            let built = shared.as_ref().map_err(|error| anyhow::anyhow!("{error}"))?;
            let fingerprint = built.manifest.fingerprint.clone();
            let wasm = if keep_wasm { built.wasm.read(true, built.manifest.wasm_check)? } else { Vec::new() };
            Runtime {
                variant,
                options,
                wasm,
                manifest: built.manifest.clone(),
                baseline: Default::default(), release_after_native_view: Default::default(),
                shared_baseline: built.baseline.clone(),
                baseline_globals: Default::default(),
                fingerprint,
                lookups: built.lookups.clone(),
            }
        }
    };
    let runtime = std::rc::Rc::new(runtime);
    RUNTIMES.with(|cache| cache.borrow_mut().insert(key, runtime.clone()));
    Ok(runtime)
}

#[cfg(unix)]
use crate::runtime_cache::FileStore;

/// Off Unix there is no runtime cache.
#[cfg(not(unix))]
pub(crate) struct FileStore;
#[cfg(not(unix))]
impl FileStore {
    pub(crate) fn batch(&self) -> &Self { self }
    pub(crate) fn open() -> Option<Self> {
        None
    }
    pub(crate) fn read(&self, _: &str, _: u64) -> Option<Vec<u8>> {
        None
    }
    pub(crate) fn open_file(&self, _: &str, _: u64) -> Option<(std::fs::File, u64)> {
        None
    }
    pub(crate) fn write(&self, _: &str, _: &[u8]) -> Result<()> {
        Ok(())
    }
    pub(crate) fn write_tier(&self, _: &str, _: &[u8], _: &[u8]) -> Result<std::fs::File> {
        anyhow::bail!("tier cache unavailable")
    }
    pub(crate) fn write_with(&self, _: &str, _: impl FnOnce(&mut std::fs::File) -> Result<()>) -> Result<()> {
        Ok(())
    }
    pub(crate) fn remove(&self, _: &str) {}
    pub(crate) fn bytes(&self, _: &str, _: u64) -> Option<crate::runtime_cache::StoredBytes> {
        None
    }
    fn retire(&self, _: &str, _: &str) {}
}

const STORED_LIMIT: u64 = 256 << 20;

/// Stored runtimes belong to one executable build: its passes produced
/// them. Names carry `-p<path>-b<build>`: the executable's path, and that
/// plus its size, mtime, device and inode.
struct Stored {
    name: String,
    /// `-p<path>-`, every build of this executable.
    owner: String,
    /// `-p<path>-b<build>`, the running one.
    current: String,
}

fn stored_name(variant: Variant, options: crate::JavascriptOptions) -> Option<String> {
    stored(variant, options).map(|stored| stored.name)
}

/// Runtime installers change the interpreter's functions and globals with
/// the feedback policy. Match this suffix in both private and distributed
/// caches so a packaged manifest cannot describe a different runtime view.
fn runtime_policy_tag(variant: Variant) -> String {
    let names = if crate::wasm_names::keep_all() { "-names" } else { "" };
    let bindings = if variant == Variant::Browser { crate::browser::page::binding_key() } else { String::new() };
    let scopes = if crate::tier0::scope_stats::enabled() { "-scope-stats-v1" } else { "" };
    format!("{names}{bindings}{}{}{scopes}{}", crate::call_feedback::cache_tag(),
        crate::param_feedback::cache_tag(), crate::call_protocol::leaf_budget_cache_tag())
}

fn stored(variant: Variant, options: crate::JavascriptOptions) -> Option<Stored> {
    let (owner, current) = build_tokens()?;
    Some(Stored {
        name: format!(
            "runtime-v{VERSION}-{}-{:03x}{current}{}",
            variant.name(), option_bits(options), runtime_policy_tag(variant),
        ),
        owner,
        current,
    })
}

/// Freshly grown unshared Wasm memory is already zero. Only clear site
/// cells that overlap the memory which existed before this unit's growth.
/// The page count avoids overflowing a 32-bit byte end at 4 GiB.
fn fresh_zero_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("OFFSCRIPT_SKIP_FRESH_ZERO").as_deref() != Ok("0"))
}

fn unit_zero_fill(start: usize, length: usize, old_pages: &str, clip: bool) -> String {
    if length == 0 { return String::new(); }
    let full = format!("i32.const {start} i32.const 0 i32.const {length} memory.fill");
    if !clip { return full; }
    let end_pages = (start + length).div_ceil(65536);
    let start_page = start / 65536;
    format!("local.get {old_pages} i32.const {end_pages} i32.ge_u
        if {full}
        else local.get {old_pages} i32.const {start_page} i32.gt_u
          if i32.const {start} i32.const 0 local.get {old_pages}
             i32.const 16 i32.shl i32.const {start} i32.sub memory.fill
          end
        end")
}

/// Keep all native unit keys in sync. Filenames can be within 18 bytes of
/// NAME_MAX, so use the same short suffix for files and content hashes.
pub(crate) fn optimization_tag() -> &'static str {
    static TAG: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TAG.get_or_init(|| {
        let flags = u16::from(crate::guard_stats::enabled())
            | (u16::from(crate::call_feedback::natives()) << 1)
            | (u16::from(crate::tier0::read_feedback::enabled()) << 2)
            | (u16::from(crate::tier0::speculation::extend()) << 3)
            | (u16::from(crate::tier0::speculation::fast_captures()) << 4)
            | (u16::from(crate::tier0::speculation::scoped_regions()) << 5)
            | (u16::from(crate::lookups::method_pair::enabled()) << 6)
            | (u16::from(crate::call_protocol::cross_call_enabled()) << 7) | (u16::from(crate::call_protocol::cross_call_inline()) << 15)
            | (u16::from(crate::spec_inline::chain::enabled()) << 8)
            | (u16::from(crate::lookups::shape_layout::enabled()) << 9)
            | ((crate::string_builders::mode() as u16) << 10);
        let mut tag = if flags == 0 { String::new() } else { format!("-f{flags:x}") };
        if !crate::loop_invariants::enabled() { tag.push_str("-nli"); }
        if !crate::unit_addresses::enabled() { tag.push_str("-nua"); }
        if !crate::symbol_flags::enabled() { tag.push_str("-nsf"); }
        if !crate::lookups::compact_ic::enabled() { tag.push_str("-ncic"); }
        if !crate::late_cleanup::flat_tobool_enabled() { tag.push_str("-nftb"); }
        if !crate::dynamic::late_calls_enabled() { tag.push_str("-nlc"); }
        if !crate::intrinsics::fn_call_lowering_enabled() { tag.push_str("-nfcl"); }
        if !crate::tier0::read_feedback::enabled() { tag.push_str("-nrf"); }
        if !crate::lookups::method_pair::enabled() { tag.push_str("-nmp"); }
        if !crate::spec_inline::xm_inline_enabled() { tag.push_str("-nxmi"); }
        if !crate::spec_inline::committed_inline_enabled() { tag.push_str("-nci"); }
        if !crate::intrinsics::array_hof_inline_enabled() { tag.push_str("-nahi"); }
        if !crate::object_cse::sroa::sink_enabled() { tag.push_str("-nss"); }
        tag.push_str(crate::lookups::hot_reads::cache_tag());
        tag
    })
}

/// `-p<path>-` and `-p<path>-b<build>` for this executable, extended by the
/// settings that change what it compiles (Wasm names and eager frontend). `None` when units
/// must not be cached: function probes change compiled code.
fn unit_tokens() -> Option<(String, String)> {
    if std::env::var_os("OFFSCRIPT_PROBE_FUNCTIONS").is_some() {
        return None;
    }
    let (owner, current) = build_tokens()?;
    let names = if crate::wasm_names::keep_all() { "-names" } else { "" };
    let frontend = "-eager-oxc-v3";
    let direct = crate::call_feedback::cache_tag();
    let params = crate::param_feedback::cache_tag();
    let zero = if fresh_zero_enabled() { "-fresh-zero-v1" } else { "-full-zero-v1" };
    let leaf = crate::call_protocol::leaf_budget_cache_tag();
    let spec_inline = crate::spec_inline::cache_tag();
    let invariants = optimization_tag();
    // Lazy artifact and batch identities already include the call-feedback
    // placement switch in their digests. Eager linked filenames also carry
    // source and type-hint digests, and must fit the filesystem name limit.
    Some((owner, format!("{current}{names}{frontend}{direct}{params}{zero}{leaf}{spec_inline}{invariants}")))
}

/// `-p<path>-` and `-p<path>-b<build>` for this executable.
fn build_tokens() -> Option<(String, String)> {
    // Executable metadata is immutable for this process. Cache the two small
    // tokens, rather than stat/format/hash the build on every native lookup.
    static TOKENS: std::sync::OnceLock<Option<(String, String)>> = std::sync::OnceLock::new();
    TOKENS.get_or_init(uncached_build_tokens).clone()
}

fn uncached_build_tokens() -> Option<(String, String)> {
    let executable = std::env::current_exe().ok()?;
    #[cfg(target_os = "linux")]
    let (executable, metadata) = {
        use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
        // Cargo may unlink/replace the pathname while this build is running.
        // Read the running inode: a replacement's metadata is another build's
        // identity, and a deleted pathname has no metadata at all.
        let metadata = std::fs::metadata("/proc/self/exe").ok()?;
        let bytes = executable.as_os_str().as_bytes();
        let path = match bytes.strip_suffix(b" (deleted)") {
            // A real executable filename can itself end in this suffix.
            Some(path) if !std::fs::metadata(&executable).is_ok_and(|file|
                file.dev() == metadata.dev() && file.ino() == metadata.ino()) => path,
            _ => bytes,
        };
        (std::path::PathBuf::from(std::ffi::OsStr::from_bytes(path)), metadata)
    };
    #[cfg(not(target_os = "linux"))]
    let metadata = std::fs::metadata(&executable).ok()?;
    let modified = metadata
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let mut identity = format!("{}:{}:{modified}", executable.display(), metadata.len());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = write!(identity, ":{}:{}", metadata.dev(), metadata.ino());
    }
    #[cfg(test)]
    if std::env::var_os("FS_NAME_COUNTERS").is_some() {
        identity.push_str("-instrumented-name-lookups");
    }
    #[cfg(test)]
    if std::env::var_os("FS_ADMISSION_STUDY").is_some() { identity.push_str("-admission-study"); }
    let owner = format!("-p{:016x}-", fnv(executable.as_os_str().as_encoded_bytes()));
    let current = format!("{owner}b{:016x}{}", fnv(identity.as_bytes()), crate::native_ops::cache_tag());
    Some((owner, current))
}

/// Native code larger than this is neither stored nor loaded.
const NATIVE_LIMIT: u64 = 2 << 30;

pub(crate) mod lazy_native_cache;
pub(crate) mod tier_up_cache;
pub(crate) fn trim_engine_caches(engine: &wasmtime::Engine) -> usize {
    module_cache::trim(engine) + script_record::trim(engine)
}

pub(crate) mod module_cache;

/// Maps stored native code, or `None`.
/// Remove a unit record that failed to link, so the next run recompiles it.
/// Unlinking leaves a process that has it open or mapped unaffected.
pub(crate) fn remove_cached(name: &str) {
    if let Some(files) = FileStore::open() { files.remove(name); }
}

pub(crate) fn map_native(engine: &wasmtime::Engine, store: &FileStore, name: &str) -> Option<wasmtime::Module> {
    let (file, _) = store.open_file(name, NATIVE_LIMIT)?;
    // SAFETY: the private cache directory and file were verified to belong
    // to this user, files there are only ever replaced by rename (never
    // written in place, so the mapping stays valid), and the name binds the
    // executable build, the Wasm and the engine configuration. Wasmtime
    // rejects incompatible artifacts.
    unsafe { wasmtime::Module::deserialize_open_file(engine, file) }.ok()
}

pub(crate) fn engine_hash(engine: &wasmtime::Engine) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    engine.precompile_compatibility_hash().hash(&mut hasher);
    hasher.finish()
}

/// A content identity for exact-target Intl package selection. The framed
/// Hasher input comes from Wasmtime's compiler/ISA/ABI compatibility record.
fn engine_content_hash(engine: &wasmtime::Engine) -> String {
    use sha2::{Digest, Sha256};
    use std::hash::{Hash, Hasher};

    struct HashWriter(Sha256);
    impl Hasher for HashWriter {
        fn finish(&self) -> u64 {
            let digest = self.0.clone().finalize();
            u64::from_le_bytes(digest[..8].try_into().unwrap())
        }
        fn write(&mut self, bytes: &[u8]) {
            self.0.update((bytes.len() as u64).to_le_bytes());
            self.0.update(bytes);
        }
    }
    let mut hash = HashWriter(Sha256::new());
    hash.0.update(b"offscript Intl native ABI v1");
    engine.precompile_compatibility_hash().hash(&mut hash);
    format!("{:x}", hash.0.finalize())
}

/// SHA-256 of `bytes`, in hex: the cache's content keys.
pub(crate) fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

/// What a cached program is compiled from: one script (`s<hash>`), or a
/// page's scripts in order (`g<hash>` of their count and hashes).
fn program_key(sources: &[&str]) -> String {
    use sha2::{Digest, Sha256};
    if let [source] = sources {
        return format!("s{}", sha256(source.as_bytes()));
    }
    let mut page = Sha256::new();
    page.update(b"offscript page\0");
    page.update((sources.len() as u64).to_le_bytes());
    for source in sources {
        page.update(Sha256::digest(source.as_bytes()));
    }
    format!("g{:x}", page.finalize())
}

/// A runtime engine's module (`src/engines.rs`): native code kept next to the
/// runtime's, as `runtime-engine-<name>-p<path>-b<build>-<sha256 of its
/// Wasm>-<engine>.cwasm`, mapped from the cache like every other native
/// code, and retired with the build's runtime (its name carries the build's
/// tokens: a patched Wasmtime of the same version would otherwise reuse
/// native code another build compiled).
pub(crate) fn cached_engine_module(engine: &wasmtime::Engine, spec: &crate::regex_engine::Spec) -> Result<wasmtime::Module> {
    cached_engine_part(engine, spec.key(), spec.module_hash(), false, || Ok(std::borrow::Cow::Borrowed(spec.module())))
}

mod intl_partitions {
    include!(concat!(env!("OUT_DIR"), "/intl_partitions.rs"));
}

fn intl_part_wasm(part: usize) -> Result<Vec<u8>> {
    crate::intl_partition::module(
        crate::regex_engine::INTL.module(), part, intl_partitions::OWNERS,
        intl_partitions::SHARED,
    )
}

pub(crate) fn cached_intl_module(engine: &wasmtime::Engine, part: usize) -> Result<wasmtime::Module> {
    let key = crate::intl_partition::NAMES[part];
    cached_engine_part(engine, key, intl_partitions::HASHES[part], true, || {
        let bytes = crate::timings::time("engine intl partition", || intl_part_wasm(part))?;
        Ok(std::borrow::Cow::Owned(bytes))
    })
}

fn intl_batch_key(parts: crate::intl_partition::Parts) -> String {
    format!("IntlBatch{parts:03x}")
}

fn intl_batch_wasm(parts: crate::intl_partition::Parts) -> Result<std::borrow::Cow<'static, [u8]>> {
    let spec = &crate::regex_engine::INTL;
    if parts == crate::intl_partition::ALL {
        return Ok(std::borrow::Cow::Borrowed(spec.module()));
    }
    crate::timings::time("engine intl partition", || {
        crate::intl_partition::fused(spec.module(), parts, intl_partitions::OWNERS, intl_partitions::SHARED)
            .map(std::borrow::Cow::Owned)
    })
}

pub(crate) fn cached_intl_batch(
    engine: &wasmtime::Engine, parts: crate::intl_partition::Parts,
) -> Result<wasmtime::Module> {
    // The source digest, mask and executable build key uniquely determine
    // the transformed module. The native name also binds the engine.
    cached_engine_part(engine, &intl_batch_key(parts), crate::regex_engine::INTL.module_hash(),
        true, || intl_batch_wasm(parts))
}

pub(crate) fn packaged_intl(engine: &wasmtime::Engine) -> Option<wasmtime::Module> {
    if !crate::precompiled::available() { return None; }
    let key = intl_batch_key(crate::intl_partition::ALL);
    crate::precompiled::module(engine, &precompiled::intl_package_key(
        engine, &key, crate::regex_engine::INTL.module_hash(),
    ))
}

fn cached_engine_part<'a>(
    engine: &wasmtime::Engine,
    key: &str,
    digest: &str,
    exact_target: bool,
    wasm: impl FnOnce() -> Result<std::borrow::Cow<'a, [u8]>>,
) -> Result<wasmtime::Module> {
    if crate::precompiled::available() {
        let package_key = if exact_target {
            precompiled::intl_package_key(engine, key, digest)
        } else {
            format!("engine-{key}-{digest}")
        };
        if let Some(module) = crate::precompiled::module(engine, &package_key) {
            return Ok(module);
        }
    }
    let store = FileStore::open();
    let name = precompiled::private_engine_part_name(engine, key, digest);
    if let (Some(store), Some(name)) = (&store, &name) {
        if let Some(module) = map_native(engine, store, name) {
            return Ok(module);
        }
    }
    compile_engine_part(engine, key, exact_target, store.as_ref(), name.as_deref(), wasm)
}

// Keep the compiler and publication state off the stack used by a cache hit.
#[cold]
#[inline(never)]
fn compile_engine_part<'a>(
    engine: &wasmtime::Engine,
    key: &str,
    exact_target: bool,
    store: Option<&FileStore>,
    name: Option<&str>,
    wasm: impl FnOnce() -> Result<std::borrow::Cow<'a, [u8]>>,
) -> Result<wasmtime::Module> {
    // Share the page-load publication path with background precompile.
    static BUILDING_ENGINE: [std::sync::Mutex<()>; 5] = [const { std::sync::Mutex::new(()) }; 5];
    // An unrelated engine must not hold up a page behind background warm-up.
    // Cache hits return above; only cold publications select a lock.
    let slot = match key { "regex" => 0, "normalizer" => 1, "Temporal" => 2, "Intl" => 3, _ => 4 };
    let _building = store.map(|_| BUILDING_ENGINE[slot].lock().unwrap_or_else(|e| e.into_inner()));
    if let (Some(store), Some(name)) = (store, name) {
        if let Some(module) = map_native(engine, store, name) { return Ok(module); }
    }
    crate::runtime::note_compiled(name);
    let phase = if exact_target {
        "engine intl compile"
    } else {
        match key {
            "regex" => "engine regex compile",
            "normalizer" => "engine normalizer compile",
            _ => "engine other compile",
        }
    };
    let wasm = wasm()?;
    let mut builder = wasmtime::CodeBuilder::new(engine);
    builder.wasm_binary(wasm.as_ref(), None)
        .map_err(|err| anyhow::anyhow!("{err:#}"))?;
    // Keep the published file's mapping, not an anonymous copy of the image.
    if let (Some(store), Some(name)) = (store, name) {
        let native = crate::timings::time(phase, || builder.compile_module_serialized())
            .map_err(|err| anyhow::anyhow!("{err:#}"))?;
        let mapped = crate::timings::time("engine cache publication", || {
            store.write(name, &native).ok().and_then(|()| map_native(engine, store, name))
        });
        if let Some(module) = mapped {
            return Ok(module);
        }
        // SAFETY: these bytes were compiled in this function for this engine.
        return unsafe { wasmtime::Module::deserialize(engine, &native) }
            .map_err(|err| anyhow::anyhow!("{err:#}"));
    }
    crate::timings::time(phase, || builder.compile_module())
        .map_err(|err| anyhow::anyhow!("{err:#}"))
}

/// The compiled module for an artifact (a program unit or a whole module):
/// its native code is mapped from the private cache when this build stored
/// it for the same Wasm and engine configuration, and otherwise compiled and
/// stored.
pub fn cached_module(engine: &wasmtime::Engine, wasm: &[u8]) -> Result<wasmtime::Module> {
    cached_module_for(engine, wasm, None)
}

/// The cache name of a program's native code by its sources: a cached visit
/// maps it without reading, hashing or even having the unit's Wasm.
fn program_native_name(engine: &wasmtime::Engine, sources: &[&str], options: crate::JavascriptOptions) -> Option<String> {
    let (_, current) = unit_tokens()?;
    Some(format!(
        "unit-v{VERSION}{current}-{:03x}-{}-{:016x}.cwasm",
        option_bits(options),
        program_key(sources),
        engine_hash(engine)
    ))
}

/// The unit compiled from `sources` (one script, or a page's scripts in
/// order) from its native code in the private cache, registering the
/// sources for `Function.prototype.toString`.
pub fn cached_program_module(
    engine: &wasmtime::Engine,
    sources: &[&str],
    options: crate::JavascriptOptions,
) -> Option<wasmtime::Module> {
    let module = map_native(engine, &FileStore::open()?, &program_native_name(engine, sources, options)?)?;
    for source in sources {
        crate::script_sources::register_unhashed(source);
    }
    Some(module)
}

/// Strict native TypeScript has a separate source namespace: the same text
/// compiled in checked-JavaScript mode must never satisfy this lookup. The
/// executable identity covers the compiler and embedded runtime; the engine
/// identity covers target/configuration compatibility. Files share the private
/// unit cache's 512 MiB bound and atomic publication, without retaining Modules
/// or source text in a process-global cache.
pub(crate) fn native_program_module(
    engine: &wasmtime::Engine, source: &str, linked: Option<bool>,
) -> Result<(wasmtime::Module, Option<wasmtime::Module>)> {
    let files = FileStore::open();
    // Hash source/configuration once, even if automatic selection probes both
    // link modes. No source, Module or readiness decision survives this call.
    let identity = unit_tokens().map(|(_, current)|
        (current, format!("{}-{:016x}", sha256(source.as_bytes()), engine_hash(engine))));
    let name = |linked| identity.as_ref().map(|(current, suffix)| format!(
        "unit-native-ts-v2-u{VERSION}{current}-{}-{suffix}.cwasm",
        if linked { "runtime" } else { "whole" }));
    let cached = |linked| map_native(engine, files.as_ref()?, &name(linked)?);
    let reused = |module, runtime| {
        crate::load_timings::note("native TypeScript: mapped from the cache");
        Ok((module, runtime))
    };
    let automatic = linked.is_none();
    let mut runtime = None;
    let mut seed = None;
    let linked = match linked {
        Some(linked) => linked,
        None => {
            if let Some(module) = cached(false) { return reused(module, None); }
            if let Some(module) = cached(true) {
                if let Some(runtime) = runtime_id(&module)
                    .and_then(|id| cached_script_runtime_module(engine, files.as_ref(), &id))
                { return reused(module, Some(runtime)); }
                false
            } else {
                // Loading metadata is read-only and never builds a missing runtime.
                // Require mapped compatible code, not just a manifest or an
                // unrelated precompiled configuration. A linked source hit above
                // already tried its runtime, so never decode metadata again there.
                if let Some((metadata, image)) = load(Variant::Script, crate::JavascriptOptions::default(), false) {
                    runtime = cached_script_runtime_module(engine, files.as_ref(), &metadata.manifest.id);
                    if runtime.is_some() {
                        seed = Some(NativeRuntimeSeed(std::sync::Arc::new(Built {
                            baseline: metadata.shared_baseline, lookups: metadata.lookups,
                            wasm: image, manifest: metadata.manifest,
                        })));
                    }
                }
                runtime.is_some()
            }
        }
    };
    // Automatic selection has already checked this link mode's source cache.
    if !automatic {
        if let Some(module) = cached(linked) { return reused(module, None); }
    }
    crate::load_timings::note(if linked { "native TypeScript: runtime linking" } else { "native TypeScript: whole linking" });
    let artifact = crate::timings::time("native TypeScript prepare", || {
        crate::compile_native_with_link(source, linked, seed)
    })?;
    let module = crate::timings::time("Wasmtime compile", || compile_native(engine, &artifact.wasm))
        .map_err(|error| anyhow::anyhow!("{error:#}"))?;
    if let (Some(files), Some(name)) = (&files, name(linked)) {
        if let Ok(bytes) = crate::timings::time("native TypeScript serialize", || module.serialize()) {
            if bytes.len() as u64 <= NATIVE_LIMIT {
                let _ = files.write(&name, &bytes);
                if let Some((owner, current)) = build_tokens() {
                    files.retire(&owner, &current);
                }
            }
        }
    }
    Ok((module, runtime))
}

/// Probe only native code already present for this exact runtime and engine.
/// Unlike script_runtime_module this never compiles on a cache miss. The caller
/// carries a hit into execution rather than mapping the same code twice.
fn cached_script_runtime_module(
    engine: &wasmtime::Engine, files: Option<&FileStore>, id: &str,
) -> Option<wasmtime::Module> {
    let options = crate::JavascriptOptions::default();
    if crate::precompiled::available() {
        if let Some(module) = crate::precompiled::module(engine, &runtime_key(Variant::Script, options, id)) {
            return Some(module);
        }
    }
    map_native(engine, files?, &precompiled::private_runtime_name(engine, Variant::Script, options, id)?)
}

/// Lower the proven native IR into an ordinary linked unit. Reusing the same
/// baseline/partitioner keeps the runtime type, name and global ABI identical
/// to JavaScript units, including precompiled runtime distributions.
pub(crate) fn compile_native_unit(
    program: &crate::ir::Program, seed: Option<NativeRuntimeSeed>,
) -> Result<crate::Artifact> {
    let options = crate::JavascriptOptions::default();
    // Reuse the ordinary per-configuration slot, including its shared native
    // view across later compiler threads. Only its first initialization may
    // consume readiness metadata; no extra cache or retention root is added.
    let runtime = match seed {
        Some(seed) => runtime_view_seeded(Variant::Script, options, false, Some(seed))?,
        None => runtime_metadata(Variant::Script, options)?,
    };
    if !program.records.iter().any(|record| record.escapes) {
        if let Some(entry) = &runtime.manifest.entry {
            let mut module = crate::native_runtime::unit_module();
            module.add_function(entry.restore());
            module.freeze_functions();
            module.shared_data_lookups.push(runtime.compact_names()?);
            module.data_offset = runtime.manifest.data_end as usize;
            let mut translator = WasmTranslator::new(Interner::default(), module);
            crate::lower::lower_native(program, &mut translator)?;
            return finish_unit(translator, &runtime, &HashSet::new(), None, None, &[], None, true);
        }
    }
    let mut translator = runtime.baseline()?.fork_unit(Interner::default());
    detach_runtime_bodies(&mut translator.module);
    crate::lower::lower_native(program, &mut translator)?;
    finish_unit(translator, &runtime, runtime.baseline_globals()?, None, None, &[], None, false)
}

/// Prepare fixed tier-0 entry code alongside the shared runtime/engines. This
/// optional bootstrap performs no source parse and creates no compiler worker.
pub fn prepare_tier0_entry(engine: &wasmtime::Engine, runtime: &Runtime, full: bool) -> Result<wasmtime::Module> {
    let wasm = script_record::template(runtime, 0, 0)?;
    script_record::module(engine, &wasm, full)?.context("tier0 entry template missing")
}

/// Compile an independent script's entry; guarded data-only entries reuse one
/// immutable Module per runtime and exact Engine, outside source cache keys.
/// Quick bootstrap modules up to 64 KiB reuse the bounded private disk cache.
/// Hosts excluding origin code from that cache should use `quick_module`.
pub fn script_module(engine: &wasmtime::Engine, wasm: &[u8], full: bool) -> Result<wasmtime::Module> {
    if !full { return quick_module_with_cache(engine, wasm, true); }
    if let Some(module) = script_record::module(engine, wasm, true)? { return Ok(module); }
    compile_native(engine, wasm).map_err(|error| anyhow::anyhow!("{error:#}"))
}

/// Compile a waiting script with the Engine's quick compiler. Data-only
/// entries share fixed code; native bodies are not stored on disk. Use
/// `script_module` to reuse small bootstrap artifacts across processes too.
pub fn quick_module(engine: &wasmtime::Engine, wasm: &[u8]) -> Result<wasmtime::Module> {
    quick_module_with_cache(engine, wasm, false)
}

fn quick_module_with_cache(engine: &wasmtime::Engine, wasm: &[u8], disk_cache: bool) -> Result<wasmtime::Module> {
    if let Some(module) = script_record::module(engine, wasm, false)? { return Ok(module); }
    // Hashing/serializing large source-specific units would add work to cold
    // preparation. Bootstrap shells are small; bound this path independently
    // of FileStore's aggregate 512 MiB unit budget. No Engine/Module roots are
    // retained in process by this cache.
    let files = (disk_cache && small_quick_bootstrap(wasm)).then(FileStore::open).flatten();
    let name = files.as_ref().and_then(|_| quick_module_cache_name(engine, wasm));
    if let (Some(files), Some(name)) = (&files, &name) {
        if let Some(module) = map_native(engine, files, name) { return Ok(module); }
    }
    let convert = |error: wasmtime::Error| anyhow::anyhow!("{error:#}");
    let _types = hold_runtime_types(engine, wasm);
    let mut builder = wasmtime::CodeBuilder::new(engine);
    builder.wasm_binary(wasm, None).map_err(convert)?.offscript_quick(true);
    let module = crate::timings::time("Wasmtime compile (quick)", || builder.compile_module()).map_err(convert)?;
    if name.is_some() || crate::timings::enabled() {
        if let Ok(native) = module.serialize() {
            if let (Some(files), Some(name)) = (&files, &name) {
                if native.len() as u64 <= NATIVE_LIMIT { let _ = files.write(name, &native); }
            }
            if crate::timings::enabled() {
                crate::timings::size("native code (serialized, quick)", native.len());
            }
        }
    }
    Ok(module)
}

fn small_quick_bootstrap(wasm: &[u8]) -> bool {
    if wasm.len() > 64 << 10 { return false; }
    // Native dynamic bodies already have a policy-controlled cache including
    // their link records. Do not serialize/store them a second time here.
    // Stop at exports; neither code bodies nor data need to be decoded.
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload {
            Ok(wasmparser::Payload::ExportSection(exports)) => return exports.into_iter().any(|export| {
                export.is_ok_and(|export| export.kind == wasmparser::ExternalKind::Func && export.name == "wasi:cli/run@0.2.1#run")
            }),
            Err(_) => return false,
            _ => {}
        }
    }
    false
}

fn quick_module_cache_name(engine: &wasmtime::Engine, wasm: &[u8]) -> Option<String> {
    use sha2::{Digest, Sha256};
    let (_, current) = unit_tokens()?;
    let mut digest = Sha256::new();
    digest.update(b"offscript-small-quick-module-v1\0");
    digest.update(engine_hash(engine).to_le_bytes());
    // Compatibility deliberately excludes optimization/regalloc settings.
    // Include the actual host configuration, including the no-quick fallback.
    digest.update(format!("{:?}", engine.offscript_quick_compiler_settings()));
    digest.update(wasm);
    Some(format!("unit-v{VERSION}{current}-Q{:x}.cwasm", digest.finalize()))
}

/// `cached_module`, also storing the native code under the name of the
/// program it was compiled from.
pub fn cached_module_for(
    engine: &wasmtime::Engine,
    wasm: &[u8],
    program: Option<(&[&str], crate::JavascriptOptions)>,
) -> Result<wasmtime::Module> {
    let convert = |error: wasmtime::Error| anyhow::anyhow!("{error:#}");
    // Measurement: OFFSCRIPT_QUICK_UNITS=1 compiles program units as
    // inline scripts are, and does not cache them.
    if std::env::var_os("OFFSCRIPT_QUICK_UNITS").is_some_and(|value| value == "1") {
        return quick_module(engine, wasm);
    }
    let store = FileStore::open();
    let name = unit_tokens().map(|(_, current)| {
        format!("unit-v{VERSION}{current}-n{}-{:016x}.cwasm", sha256(wasm), engine_hash(engine))
    });
    let by_program = || program.and_then(|(sources, options)| program_native_name(engine, sources, options));
    if let (Some(store), Some(name)) = (&store, &name) {
        if let Some(module) = map_native(engine, store, name) {
            crate::load_timings::note("unit native code: mapped from the cache");
            // Key it by program too, so later visits skip the unit's Wasm.
            if let Some(by_program) = by_program() {
                if let Some(bytes) = store.read(name, NATIVE_LIMIT) {
                    let _ = store.write(&by_program, &bytes);
                }
            }
            return Ok(module);
        }
    }
    let module = crate::timings::time("Wasmtime compile", || compile_native(engine, wasm)).map_err(convert)?;
    if crate::timings::enabled() {
        if let Ok(native) = module.serialize() {
            crate::timings::size("native code (serialized)", native.len());
        }
    }
    if let (Some(store), Some(name)) = (&store, &name) {
        if let Ok(bytes) = module.serialize() {
            if (bytes.len() as u64) <= NATIVE_LIMIT {
                let _ = store.write(name, &bytes);
                if let Some(by_program) = by_program() {
                    let _ = store.write(&by_program, &bytes);
                }
            }
        }
    }
    Ok(module)
}

/// `compile_script` for one source, `compile_page` for several, with the
/// unit kept in the private cache by the sources' hashes, options and this
/// executable build. A hit registers the sources for
/// `Function.prototype.toString` as compiling would.
pub fn compile_program_cached(sources: &[&str], options: crate::JavascriptOptions) -> Result<crate::Artifact> {
    compile_program_cached_hinted(sources, options, &crate::TypeHints::default())
}

/// Compile a checked TypeScript script as a cached linked unit. The hint table
/// belongs to this source; its complete contents distinguish cached units.
pub fn compile_script_cached_with_hints(source: &str, options: crate::JavascriptOptions, hints: &crate::TypeHints) -> Result<crate::Artifact> {
    compile_program_cached_hinted(&[source], options, hints)
}

fn compile_program_cached_hinted(sources: &[&str], options: crate::JavascriptOptions, hints: &crate::TypeHints) -> Result<crate::Artifact> {
    // Debug covers every hint field in deterministic source order. This
    // representation is scoped to the executable build by unit_tokens.
    // Empty hints preserve ordinary JS keys and allocate no extra string.
    let hint_key = if hints.is_empty() { String::new() } else { format!("-h{}", hints.cache_key()) };
    cached_program(sources, options, &hint_key, || match sources {
        [source] => compile_script_with_hints(source, options, hints),
        _ => compile_page(sources, options),
    })
}

/// A program unit of `sources` from the cache, or compiled by `compile`
/// and stored; `kind` tells apart programs of the same sources compiled
/// differently.
fn cached_program(sources: &[&str], options: crate::JavascriptOptions, kind: &str,
    compile: impl FnOnce() -> Result<crate::Artifact>) -> Result<crate::Artifact> {
    // A lazily compiled unit (lazy.rs) runs only where it was compiled.
    let store = FileStore::open().filter(|_| !crate::lazy::forced());
    let name = unit_tokens().map(|(_, current)| {
        format!("unit-v{VERSION}{current}-{:03x}-{}{kind}.wasm", option_bits(options), program_key(sources))
    });
    if let (Some(store), Some(name)) = (&store, &name) {
        if let Some(wasm) = store.read(name, NATIVE_LIMIT) {
            for source in sources {
                crate::script_sources::register_unhashed(source);
            }
            crate::load_timings::note("unit: loaded from the cache");
            return Ok(crate::Artifact { legacy_wat: String::new(), wat: String::new(), wasm, lazy_program: None });
        }
    }
    let artifact = compile()?;
    if let (Some(store), Some(name)) = (&store, &name) {
        let _ = store.write(name, &artifact.wasm);
    }
    Ok(artifact)
}

/// The seed of a page's link chain (`linked_script`): this build, its
/// options and runtime, and the bootstrap page unit every page starts with.
pub fn link_chain_seed(runtime_id: &str, options: crate::JavascriptOptions) -> Option<String> {
    let (_, current) = unit_tokens()?;
    Some(sha256(format!("offscript link chain\0{current}\0{:03x}\0{runtime_id}", option_bits(options)).as_bytes()))
}

/// The next link in a page's chain: the store's link state after linking
/// `source` follows from the state before it (`chain`) and `source`.
pub fn link_chain_next(chain: &str, source: &str) -> String {
    sha256(format!("{chain}\0{}", sha256(source.as_bytes())).as_bytes())
}

/// The entry of `source` linked into `store` as a script unit
/// (`dynamic::link_script_unit`), whose link state is `chain` (the link
/// chain before it plus `source`, `link_chain_next`). Its native code and
/// link record are mapped from the private cache when this build stored them
/// for the same chain and engine, and otherwise compiled against the store's
/// state and stored.
pub fn linked_script(
    store: &mut wasmtime::Store<crate::host::Host>,
    chain: &str,
    source: &str,
) -> Result<wasmtime::Func> {
    let engine = store.engine().clone();
    let files = FileStore::open();
    let names = unit_tokens().map(|(_, current)| {
        (
            format!("unit-v{VERSION}{current}-c{chain}.link"),
            format!("unit-v{VERSION}{current}-c{chain}-{:016x}.cwasm", engine_hash(&engine)),
        )
    });
    if let (Some(files), Some((link, native))) = (&files, &names) {
        let record = files.read(link, NATIVE_LIMIT).and_then(|bytes| crate::dynamic::decode_script_unit(&bytes));
        if let (Some(record), Some(module)) = (record, map_native(&engine, files, native)) {
            match crate::dynamic::link_script_unit(store, &record, &module) {
                Ok(entry) => {
                    crate::script_sources::register_unhashed(source);
                    crate::load_timings::note("script unit: mapped from the cache");
                    return Ok(entry);
                }
                Err(error) => report(&error.context("cached script unit")),
            }
        }
    }
    let unit = crate::dynamic::compile_script_unit(store, source)?;
    let module = wasmtime::Module::new(&engine, &unit.wasm).map_err(|error| anyhow::anyhow!("{error:#}"))?;
    if let (Some(files), Some((link, native))) = (&files, &names) {
        if let Ok(bytes) = module.serialize() {
            if (bytes.len() as u64) <= NATIVE_LIMIT && files.write(native, &bytes).is_ok() {
                let _ = files.write(link, &crate::dynamic::encode_script_unit(&unit));
            }
        }
    }
    crate::dynamic::link_script_unit(store, &unit, &module)
}

/// Compile a page's scripts, in document order, as one page unit
/// (`Runtime::compile_page`) against the ordinary runtime.
pub fn compile_page(scripts: &[&str], options: crate::JavascriptOptions) -> Result<crate::Artifact> {
    on_compiler_thread(|| runtime_metadata(Variant::Script, options)?.compile_page(scripts))
}

fn load(variant: Variant, options: crate::JavascriptOptions, keep_wasm: bool) -> Option<(Runtime, RuntimeImage)> {
    #[cfg(target_arch = "wasm32")]
    if let Some(runtime) = load_seeded(variant, options, keep_wasm) { return Some(runtime); }
    #[cfg(unix)]
    if let Some(files) = crate::precompiled::files() {
        if let Some(runtime) = load_from(files, &distribution_stem(variant, options), variant, options, keep_wasm) { return Some(runtime); }
    }
    #[cfg(feature = "embed-precompiled-runtimes")]
    if let Some(runtime) = precompiled::load_embedded(variant, options, keep_wasm) { return Some(runtime); }
    let store = FileStore::open()?;
    let name = stored_name(variant, options)?;
    load_from(&store, &name, variant, options, keep_wasm)
}

/// The runtime that the self-hosted unikernel compiler (`wasm32`) links
/// units against: the KVM host's build of it, the one the guest runs, rather
/// than one rebuilt inside the guest (its manifest, as stored, and Wasm).
#[cfg(target_arch = "wasm32")]
static SEEDED_RUNTIME: std::sync::Mutex<Option<(Variant, u64, Manifest, Vec<u8>)>> = std::sync::Mutex::new(None);

/// Returns the options the seeded runtime was built with (its manifest's
/// option bits), which every unit linked against it must be compiled with.
#[cfg(target_arch = "wasm32")]
pub(crate) fn seed_runtime(variant: Variant, manifest: &[u8], wasm: Vec<u8>) -> Result<crate::JavascriptOptions> {
    let mut manifest: Manifest = postcard::from_bytes(manifest).context("runtime manifest")?;
    ensure!(manifest.version == VERSION, "runtime manifest version {} is not {VERSION}", manifest.version);
    ensure!(manifest.variant == variant.name(), "seeded runtime is {}, not {}", manifest.variant, variant.name());
    let options = options_from_bits(manifest.options);
    // foldhash output differs between the 64-bit host that stored this pair
    // and wasm32, so `wasm_check` cannot be compared here; the host's Slot 0
    // digest covers the seed. Re-key it for this target's later reads.
    manifest.wasm_check = wasm_check(&wasm);
    *SEEDED_RUNTIME.lock().unwrap_or_else(|error| error.into_inner()) = Some((variant, option_bits(options), manifest, wasm));
    Ok(options)
}

#[cfg(target_arch = "wasm32")]
fn load_seeded(variant: Variant, options: crate::JavascriptOptions, keep: bool) -> Option<(Runtime, RuntimeImage)> {
    let mut seeded = SEEDED_RUNTIME.lock().unwrap_or_else(|error| error.into_inner());
    if !seeded.as_ref().is_some_and(|(v, bits, _, _)| *v == variant && *bits == option_bits(options)) {
        return None;
    }
    let (_, _, manifest, wasm) = seeded.take()?;
    let image = RuntimeImage::Owned(wasm);
    let wasm = image.read(keep, manifest.wasm_check).ok()?;
    let fingerprint = manifest.fingerprint.clone();
    Some((Runtime {
        variant,
        options,
        wasm,
        manifest: std::sync::Arc::new(manifest),
        baseline_globals: Default::default(),
        baseline: Default::default(), release_after_native_view: Default::default(),
        shared_baseline: Default::default(),
        fingerprint,
        lookups: Default::default(),
    }, image))
}

fn load_from(store: &FileStore, name: &str, variant: Variant, options: crate::JavascriptOptions, keep_wasm: bool) -> Option<(Runtime, RuntimeImage)> {
    use crate::timings::time;
    // Binary (postcard): its JSON took 3-4 ms of every process's first unit.
    let manifest = time("runtime manifest", || {
        manifest_storage::load(&store, &format!("{name}.manifest"))
    })?;
    #[cfg(unix)]
    let image = RuntimeImage::File(store.bytes(&format!("{name}.wasm"), STORED_LIMIT)?);
    #[cfg(not(unix))]
    let image = RuntimeImage::Owned(store.read(&format!("{name}.wasm"), STORED_LIMIT)?);
    if manifest.version != VERSION {
        return None;
    }
    let wasm = image.read(keep_wasm, manifest.wasm_check).ok()?;
    let fingerprint = manifest.fingerprint.clone();
    Some((Runtime {
        variant,
        options,
        wasm,
        manifest: std::sync::Arc::new(manifest),
        baseline_globals: Default::default(),
        baseline: Default::default(), release_after_native_view: Default::default(),
        shared_baseline: Default::default(),
        fingerprint,
        lookups: Default::default(),
    }, image))
}

fn save(runtime: &Runtime) -> Option<RuntimeImage> {
    let (Some(store), Some(stored)) = (FileStore::open(), stored(runtime.variant, runtime.options))
    else {
        return None;
    };
    let name = &stored.name;
    // The manifest goes last: a reader checks the Wasm against its id.
    let saved = store.write(&format!("{name}.wasm"), &runtime.wasm).and_then(|()| {
        store.write(&format!("{name}.manifest"), &postcard::to_allocvec(&*runtime.manifest)?)
    });
    if saved.is_ok() {
        store.retire(&stored.owner, &stored.current);
        #[cfg(unix)]
        if let Some(bytes) = store.bytes(&format!("{name}.wasm"), STORED_LIMIT) {
            return Some(RuntimeImage::File(bytes));
        }
    }
    None
}

/// The runtime a unit links against, compiled for `engine`. Native code is
/// reused from the private cache when possible; otherwise `wasm` provides the
/// runtime with id `id`, which is compiled and stored.
pub fn runtime_module(
    engine: &wasmtime::Engine,
    variant: Variant,
    options: crate::JavascriptOptions,
    id: &str,
    wasm: impl FnOnce() -> Result<Vec<u8>>,
) -> Result<wasmtime::Module> {
    runtime_module_bytes(engine, variant, options, id, || Ok(RuntimeBytes::Owned(wasm()?)))
}

fn runtime_module_bytes(
    engine: &wasmtime::Engine,
    variant: Variant,
    options: crate::JavascriptOptions,
    id: &str,
    wasm: impl FnOnce() -> Result<RuntimeBytes>,
) -> Result<wasmtime::Module> {
    if crate::precompiled::available() {
        if let Some(module) = crate::precompiled::module(engine, &runtime_key(variant, options, id)) { return Ok(module); }
    }
    let convert = |error: wasmtime::Error| anyhow::anyhow!("{error:#}");
    let store = FileStore::open();
    let native = precompiled::private_runtime_name(engine, variant, options, id);
    if let (Some(store), Some(native)) = (&store, &native) {
        if let Some(module) = map_native(engine, store, native) {
            return Ok(module);
        }
    }
    // Invoke the host's provider before taking our publication lock: providers
    // may prepare other runtimes themselves.
    let wasm = wasm()?;
    let wasm = wasm.as_ref();
    ensure!(format!("{:016x}", fnv(wasm)) == id, "unit was compiled against another runtime");
    // Publish one complete bootstrap package per cold cache miss. Concurrent
    // hosts otherwise compile the same runtime, and a losing same-process
    // temporary-file writer can return before the winner publishes its code.
    // Cache hits and hosts without a disk cache take no lock.
    static BUILDING_NATIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _building = if store.is_some() && native.is_some() {
        Some(BUILDING_NATIVE.lock().unwrap_or_else(|e| e.into_inner()))
    } else { None };
    if let (Some(store), Some(native)) = (&store, &native) {
        if let Some(module) = map_native(engine, store, native) { return Ok(module); }
    }
    crate::runtime::note_compiled(native.as_deref());
    let module = wasmtime::CodeBuilder::new(engine)
        .wasm_binary(wasm, None)
        .and_then(|builder| builder.offscript_assign_type_ids(true).compile_module())
        .map_err(convert)?;
    // Package the source-independent tier-0 shell and entry with the native
    // runtime. An eager cache seed must also support a later interpreter-only
    // process without constructing either native compiler.
    if variant == Variant::Script && store.is_some() {
        tier0_program_shell(engine, options)?;
        on_compiler_thread(|| {
            let runtime = runtime_metadata(variant, options)?;
            prepare_tier0_entry(engine, &runtime, true)?;
            if engine.offscript_has_quick_compiler() {
                prepare_tier0_entry(engine, &runtime, false)?;
            }
            Ok(())
        })?;
    }
    // The runtime artifact is the readiness marker: publish it only after
    // its fixed tier-0 shell and entries can be loaded without compilation.
    if let (Some(store), Some(native)) = (&store, &native) {
        let published = module.serialize().is_ok_and(|bytes| store.write(native, &bytes).is_ok());
        // Keep the file's mapping, as every later process does, instead of
        // this compile's anonymous image of the whole runtime.
        if published && let Some(mapped) = map_native(engine, store, native) { return Ok(mapped); }
    }
    Ok(module)
}

/// Compile a script as a unit against the ordinary runtime.
pub fn compile_script(source: &str, options: crate::JavascriptOptions) -> Result<crate::Artifact> {
    compile_script_with_hints(source, options, &crate::TypeHints::default())
}

/// Compile a linked script with guarded TypeScript hints, without caching it.
pub fn compile_script_with_hints(source: &str, options: crate::JavascriptOptions, hints: &crate::TypeHints) -> Result<crate::Artifact> {
    on_compiler_thread(|| {
        let runtime = crate::timings::time("runtime", || runtime_metadata(Variant::Script, options))?;
        compile_script_in_runtime(&runtime, source, hints)
    })
}

// Keep the user's directive prologue and type-hint offsets intact. A
// restricted host cannot compile deferred functions during execution.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn compile_sandbox_script(source: &str, bridge: &str, hints: &crate::TypeHints) -> Result<crate::Artifact> {
    let runtime = runtime_metadata(Variant::Script, Default::default())?;
    compile_unit(&runtime, &[source, bridge], |_, _| {}, false, None, false, Some(hints))
}

pub(crate) fn compile_script_in_runtime(runtime: &Runtime, source: &str, hints: &crate::TypeHints) -> Result<crate::Artifact> {
    crate::timings::time("compile unit", || {
        if hints.is_empty() { return runtime.compile(&[source, "__fsDrain();"], |_, _| {}); }
        // Hints are compilation-local; eager lowering retains all guarded
        // entries instead of deferring bodies without their side table.
        compile_unit(runtime, &[source, "__fsDrain();"], |_, _| {}, false, None, false, Some(hints))
    })
}

/// `compile_script`, numbered like the unit `previous` records where that
/// applies (src/layout.rs), and the new unit's layout record, which a host
/// keeps for the next version of the script.
pub fn compile_script_layout(
    source: &str,
    options: crate::JavascriptOptions,
    previous: Option<crate::layout::LayoutRecord>,
) -> Result<(crate::Artifact, crate::layout::LayoutRecord)> {
    compile_script_layout_with_hints(source, options, previous, &crate::TypeHints::default())
}

/// `compile_script_layout`, also applying guarded TypeScript hints.
pub fn compile_script_layout_with_hints(
    source: &str,
    options: crate::JavascriptOptions,
    previous: Option<crate::layout::LayoutRecord>,
    hints: &crate::TypeHints,
) -> Result<(crate::Artifact, crate::layout::LayoutRecord)> {
    on_compiler_thread(|| {
        let runtime = crate::timings::time("runtime", || runtime_metadata(Variant::Script, options))?;
        crate::layout::session(previous, || {
            compile_script_in_runtime(&runtime, source, hints)
        })
    })
}

/// The CLI's fixed realm shell, independent of source and tier threshold.
/// Keep it with shared runtime artifacts so a fresh script does not invoke
/// Cranelift merely to wrap its data-only entry.
pub(crate) fn tier0_program_shell(engine: &wasmtime::Engine, options: crate::JavascriptOptions) -> Result<wasmtime::Module> {
    tier0_program_shell_with_runtime(engine, options, None)
}

// Warm-up already owns a compiler-thread runtime view. Reuse it on a cold
// shell miss instead of restoring another full view on a nested pool worker.
fn tier0_program_shell_with_runtime(engine: &wasmtime::Engine, options: crate::JavascriptOptions, runtime: Option<&Runtime>) -> Result<wasmtime::Module> {
    if crate::precompiled::available() {
        if let Some(module) = crate::precompiled::module(engine, &shell_key(options)) { return Ok(module); }
    }
    let files = FileStore::open();
    let stem = unit_tokens().map(|(_, current)| format!("runtime-tier0-shell-v1{current}-{:03x}", option_bits(options)));
    let native = stem.as_ref().map(|stem| format!("{stem}-{:016x}.cwasm", engine_hash(engine)));
    if let (Some(files), Some(native)) = (&files, &native) {
        if let Some(module) = map_native(engine, files, native) { return Ok(module); }
    }
    static BUILDING_SHELL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _building = if files.is_some() && native.is_some() {
        Some(BUILDING_SHELL.lock().unwrap_or_else(|e| e.into_inner()))
    } else { None };
    if let (Some(files), Some(native)) = (&files, &native) {
        if let Some(module) = map_native(engine, files, native) { return Ok(module); }
    }
    let raw = stem.as_ref().map(|stem| format!("{stem}.wasm"));
    let wasm = match (&files, &raw) {
        (Some(files), Some(raw)) => files.read(raw, NATIVE_LIMIT),
        _ => None,
    };
    let wasm = match wasm {
        Some(wasm) => wasm,
        None => {
            let wasm = match runtime {
                Some(runtime) => runtime.compile_page(&[])?,
                None => compile_page(&[], options)?,
            }.wasm;
            if let (Some(files), Some(raw)) = (&files, &raw) { let _ = files.write(raw, &wasm); }
            wasm
        }
    };
    crate::runtime::note_compiled(native.as_deref());
    let module = compile_native(engine, &wasm).map_err(|error| anyhow::anyhow!("{error:#}"))?;
    if let (Some(files), Some(native)) = (&files, &native) {
        if let Ok(bytes) = module.serialize() { let _ = files.write(native, &bytes); }
    }
    Ok(module)
}

/// Prepare a standalone tiered script using the same independently linked
/// representation as browser workers. Source-specific records stay on disk,
/// outside the shared entry's native key, and leave memory after linking.
/// The flag reports source preparation, for the host's allocator reclaimer.
pub(crate) fn tier0_program_script(
    engine: &wasmtime::Engine, source: std::borrow::Cow<'_, str>, options: crate::JavascriptOptions,
    lazy: &crate::lazy::LazyOptions,
) -> Result<(crate::embedding::LazyScriptUnit, wasmtime::Module, bool)> {
    tier0_program_script_with(engine, source, options, lazy, true, None)
}

/// `tier0_program_script` without reading the cached record: the script
/// compiled now, its record written again. For a cached unit that failed its
/// link-time checks (the store is unchanged then), so the run continues as
/// if the record had been a miss.
pub(crate) fn tier0_program_script_fresh(
    engine: &wasmtime::Engine, source: &str, options: crate::JavascriptOptions, lazy: &crate::lazy::LazyOptions,
) -> Result<(crate::embedding::LazyScriptUnit, wasmtime::Module)> {
    let (unit, module, _) = tier0_program_script_with(engine, std::borrow::Cow::Borrowed(source), options, lazy, false, None)?;
    Ok((unit, module))
}

pub(crate) fn tier0_program_script_identified(
    engine: &wasmtime::Engine, source: std::borrow::Cow<'_, str>, options: crate::JavascriptOptions,
    lazy: &crate::lazy::LazyOptions, identity: crate::SourceIdentity,
) -> Result<(crate::embedding::LazyScriptUnit, wasmtime::Module, bool)> {
    tier0_program_script_with(engine, source, options, lazy, true, Some(identity))
}

fn tier0_program_script_with(
    engine: &wasmtime::Engine, source: std::borrow::Cow<'_, str>, options: crate::JavascriptOptions,
    lazy: &crate::lazy::LazyOptions, read: bool, supplied_identity: Option<crate::SourceIdentity>,
) -> Result<(crate::embedding::LazyScriptUnit, wasmtime::Module, bool)> {
    use crate::embedding::{LazyScriptSnapshot, LazyScriptUnit};
    // Keep the owned buffer in a snapshot on both cold and cached visits.
    // The registry can share its immutable request before decoding descriptors.
    let (snapshot, borrowed) = match source {
        std::borrow::Cow::Borrowed(source) => (None, source),
        std::borrow::Cow::Owned(source) => (Some(LazyScriptSnapshot::independent(
            Variant::Script, options, source, 0, lazy.clone())), ""),
    };
    let source = snapshot.as_ref().map_or(borrowed, LazyScriptSnapshot::source);
    let files = FileStore::open();
    let source_key = if supplied_identity.is_some() {
        lazy_identity_with_source_identity(Variant::Script, source, options, lazy, supplied_identity.unwrap(), files.as_ref()).bytes()
    } else { lazy_identity(Variant::Script, &[source], options, lazy).bytes() };
    let stem = unit_tokens().map(|(_, current)| format!("unit-v{VERSION}{current}-independent-{}", sha256(&source_key)));
    let names = stem.as_ref().map(|stem| (format!("{stem}.wasm"), format!("{stem}.lazy-link")));
    // First-call bytecode of the program's deferred functions, which earlier
    // runs emitted (tier0::deferred `load_stored`); written back after the
    // run (`store_tier0_bodies`).
    if let (Some(files), Some(stem)) = (&files, &stem) && lazy.tier_threshold.is_some() && crate::tier0::deferred::storable() {
        let name = format!("{stem}.tier0-bodies");
        if let Some(bytes) = files.read(&name, crate::tier0::deferred::STORED_LIMIT) {
            crate::tier0::deferred::load_stored(bytes);
        }
        *BODY_RECORD.lock().unwrap_or_else(|e| e.into_inner()) = Some(name);
    }
    let cached = match (&files, &names) {
        (Some(files), Some((wasm, link))) if read => files.read(wasm, NATIVE_LIMIT).zip(files.open_file(link, LAZY_DESCRIPTOR_LIMIT))
            .and_then(|(wasm, (link, size))| {
                let restore = || LazyScriptUnit::restore_file(wasm, link, size, source, source_key, names.as_ref().map(|(_, link)| link.clone())).ok();
                if let Some(snapshot) = &snapshot { snapshot.with_source(restore) } else { restore() }
            }),
        _ => None,
    };
    let prepared = cached.is_none();
    let unit = if let Some(unit) = cached { unit } else {
        let snapshot = snapshot.unwrap_or_else(|| LazyScriptSnapshot::independent(
            Variant::Script, options, borrowed.to_owned(), 0, lazy.clone()));
        let unit = crate::timings::time("compile", || crate::embedding::compile_lazy_script_snapshot(&snapshot))?;
        if let (Some(files), Some((wasm, link))) = (&files, &names)
            && unit.unit.data.len() as u64 <= LAZY_DESCRIPTOR_LIMIT {
            // Keep tiny scripts' allocation/write order: their final record
            // costs less than adding a streaming buffer and another write.
            if unit.unit.data.len() < 64 << 10 {
                if let Ok(metadata) = unit.link_metadata_for(source_key) {
                    if metadata.len() as u64 <= LAZY_DESCRIPTOR_LIMIT && files.write(wasm, &unit.unit.wasm).is_ok() {
                        let _ = files.write(link, &metadata);
                    }
                }
            } else if files.write(wasm, &unit.unit.wasm).is_ok() {
                let _ = files.write_with(link, |file| unit.write_link_metadata(file, LAZY_DESCRIPTOR_LIMIT, source_key));
            }
        }
        unit
    };
    let full = matches!(LazyBootstrapTier::from_env(), LazyBootstrapTier::Full);
    // Shared entries already have their own bounded native cache. Native
    // islands keep the existing source-specific reuse policy as well.
    let native = if unit.uses_shared_entry()? { None } else { stem.map(|stem| format!("{stem}-{}-{:016x}-{}.cwasm",
        if full { "full" } else { "quick" }, engine_hash(engine), sha256(format!("{:?}", engine.offscript_quick_compiler_settings()).as_bytes()))) };
    let module = match (&files, &native) {
        (Some(files), Some(native)) => map_native(engine, files, native),
        _ => None,
    };
    let module = if let Some(module) = module { module } else {
        let module = script_module(engine, &unit.unit.wasm, full)?;
        if let (Some(files), Some(native)) = (&files, &native) {
            if let Ok(bytes) = module.serialize() { let _ = files.write(native, &bytes); }
        }
        module
    };
    Ok((unit, module, prepared))
}

static BODY_RECORD: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// After a run: store the program's deferred bodies with those this run
/// emitted, replacing the record by rename (a reader sees the old record or
/// the new one). Nothing when the run emitted none.
pub(crate) fn store_tier0_bodies() {
    let Some(name) = BODY_RECORD.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    let Some(record) = crate::tier0::deferred::stored_record() else { return };
    if let Some(files) = FileStore::open() { let _ = files.write(&name, &record); }
}

/// `compile_script` with functions that need not run at load compiled on
/// their first call (lazy.rs). The unit is not cached by its source: its
/// deferred functions' descriptors live in this process only.
pub fn compile_program_lazy(
    source: &str,
    options: crate::JavascriptOptions,
    lazy: &crate::lazy::LazyOptions,
) -> Result<crate::Artifact> {
    let artifact = on_compiler_thread(|| {
        let runtime = crate::timings::time("runtime", || runtime_metadata(Variant::Script, options))?;
        crate::timings::time("compile unit", || runtime.compile_lazy_program(&[source, LAZY_DRAIN], lazy))
    })?;
    // Its descriptors, for a later visit that maps its native code.
    if let Some(program) = &artifact.lazy_program {
        if let (Some(store), Some(name)) = (FileStore::open(), lazy_cache_name(program.key as i64, None))
    {
            let descriptors = crate::timings::time("lazy descriptor encode", || crate::lazy::encode(program));
            program.seed_native_digest(&descriptors);
            if descriptors.len() as u64 <= LAZY_DESCRIPTOR_LIMIT {
                let _ = store.write(&name, &descriptors);
            }
        }
    }
    Ok(artifact)
}

/// The script after a lazily compiled program's own: the microtask drain.
const LAZY_DRAIN: &str = "__fsDrain();";
/// Descriptor files have their own bound, independent of native code.
pub(crate) const LAZY_DESCRIPTOR_LIMIT: u64 = 64 << 20;

/// The initial lazy module has its own tier: batch optimization and eager
/// programs are independent. Read once so lookup and publication agree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LazyBootstrapTier { Full, Quick }

impl LazyBootstrapTier {
    fn from_env() -> Self {
        static TIER: std::sync::OnceLock<LazyBootstrapTier> = std::sync::OnceLock::new();
        *TIER.get_or_init(|| {
            if std::env::var("OFFSCRIPT_LAZY_BOOTSTRAP_TIER").is_ok_and(|tier| tier == "quick") {
                Self::Quick
            } else {
                Self::Full
            }
        })
    }
}

/// The cache name of a lazily compiled program's descriptors, or with an
/// engine, of its native code.
fn lazy_cache_name(key: i64, engine: Option<&wasmtime::Engine>) -> Option<String> {
    let (_, current) = unit_tokens()?;
    Some(match engine {
        Some(engine) => format!("unit-v{VERSION}{current}-L{:016x}-{:016x}.cwasm", key as u64, engine_hash(engine)),
        None => format!("unit-v{VERSION}{current}-L{:016x}.lazy", key as u64),
    })
}

fn lazy_bootstrap_cache_name(key: i64, engine: &wasmtime::Engine, tier: LazyBootstrapTier) -> Option<String> {
    if tier == LazyBootstrapTier::Full {
        return lazy_cache_name(key, Some(engine));
    }
    use sha2::{Digest, Sha256};
    let (_, current) = unit_tokens()?;
    let mut digest = Sha256::new();
    // The request itself matters: quick mode disables inlining even when a
    // custom engine has no quick compiler and falls back to its usual one.
    digest.update(b"offscript-lazy-bootstrap-quick-v1\0");
    digest.update(engine_hash(engine).to_le_bytes());
    // Compatibility deliberately excludes these settings. Use the actual
    // engine configuration, not the environment that a host may override.
    digest.update(format!("{:?}", engine.offscript_quick_compiler_settings()));
    Some(format!("unit-v{VERSION}{current}-L{:016x}-Q{:x}.cwasm", key as u64, digest.finalize()))
}

/// A lazily compiled program's descriptors from the private cache.
pub(crate) fn cached_lazy_program(key: u64) -> Option<crate::lazy::Program> {
    let bytes = FileStore::open()?.read(&lazy_cache_name(key as i64, None)?, LAZY_DESCRIPTOR_LIMIT)?;
    crate::lazy::decode_cached(bytes).filter(|program| program.key == key)
}

/// A lazily compiled program's native code and descriptors from the
/// private cache (its batches are compiled while it runs, as on its first
/// visit), registering its source and descriptors.
pub fn cached_lazy_module(
    engine: &wasmtime::Engine,
    source: &str,
    options: crate::JavascriptOptions,
    lazy: &crate::lazy::LazyOptions,
) -> Option<(wasmtime::Module, std::sync::Arc<crate::lazy::Program>)> {
    cached_lazy_module_with_tier(engine, source, options, lazy, LazyBootstrapTier::from_env())
}

fn cached_lazy_module_with_tier(
    engine: &wasmtime::Engine,
    source: &str,
    options: crate::JavascriptOptions,
    lazy: &crate::lazy::LazyOptions,
    tier: LazyBootstrapTier,
) -> Option<(wasmtime::Module, std::sync::Arc<crate::lazy::Program>)> {
    let store = FileStore::open()?;
    let sources = [source, LAZY_DRAIN];
    let identity = lazy_identity(Variant::Script, &sources, options, lazy);
    let key = identity.key();
    let descriptors = store.read(&lazy_cache_name(key, None)?, LAZY_DESCRIPTOR_LIMIT)?;
    let module = map_native(engine, &store, &lazy_bootstrap_cache_name(key, engine, tier)?)?;
    for source in [source, LAZY_DRAIN] {
        crate::script_sources::register(source);
    }
    let program = crate::lazy::decode_cached_identified(descriptors, identity, &sources)?;
    // Use the same stable process policy and actual options as the source key.
    // Descriptor-only recovery separately validates the flagged group itself.
    if !program.matches_policy(lazy) { return None; }
    let program = crate::lazy::register_verified(program)?;
    crate::load_timings::note("lazy unit: mapped from the cache");
    Some((module, program))
}

/// A lazily compiled program's module, its native code stored for
/// `cached_lazy_module`.
pub fn cached_lazy_module_for(
    engine: &wasmtime::Engine,
    wasm: &[u8],
    source: &str,
    options: crate::JavascriptOptions,
    lazy: &crate::lazy::LazyOptions,
) -> Result<wasmtime::Module> {
    cached_lazy_module_for_with_tier(engine, wasm, source, options, lazy, LazyBootstrapTier::from_env())
}

fn cached_lazy_module_for_with_tier(
    engine: &wasmtime::Engine,
    wasm: &[u8],
    source: &str,
    options: crate::JavascriptOptions,
    lazy: &crate::lazy::LazyOptions,
    tier: LazyBootstrapTier,
) -> Result<wasmtime::Module> {
    let module = match tier {
        LazyBootstrapTier::Quick => quick_module(engine, wasm)?,
        LazyBootstrapTier::Full => crate::timings::time("Wasmtime compile", || compile_native(engine, wasm))
            .map_err(|error| anyhow::anyhow!("{error:#}"))?,
    };
    let key = lazy_key(Variant::Script, &[source, LAZY_DRAIN], options, lazy);
    if let (Some(store), Some(name)) = (FileStore::open(), lazy_bootstrap_cache_name(key, engine, tier)) {
        if let Ok(bytes) = module.serialize() {
            if (bytes.len() as u64) <= NATIVE_LIMIT {
                let _ = store.write(&name, &bytes);
            }
        }
    }
    Ok(module)
}

/// A program unit that loads, links and evaluates the module at `path` and
/// its imports from the file system. Parse errors of the
/// entry are reported here, with the file's name.
pub fn compile_module_entry(path: &std::path::Path) -> Result<crate::Artifact> {
    compile_module_entry_with_options(path, crate::JavascriptOptions::default())
}

/// `compile_module_entry` against the runtime for `options` (for example the
/// opt-in Node.js layer, whose runtime resolves `node:` built-ins).
pub fn compile_module_entry_with_options(
    path: &std::path::Path, options: crate::JavascriptOptions,
) -> Result<crate::Artifact> {
    let path = std::fs::canonicalize(path).with_context(|| format!("reading {}", path.display()))?;
    let source = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    compile_module_source_with_options(&path, &source, options)
}

/// Link a virtual entry such as the CLI's `-e` script. Resolve its imports
/// relative to an absolute path without writing the entry to disk.
pub fn compile_module_source_with_options(
    path: &std::path::Path, source: &str, options: crate::JavascriptOptions,
) -> Result<crate::Artifact> {
    let link = format!(
        "__es.module_set_file_urls(); __es.module_link_entry({}, {});",
        serde_json::to_string(&path.to_string_lossy())?,
        serde_json::to_string(source)?
    );
    let sources = [link.as_str(), "__es.module_evaluate_entry();", "__fsDrain();", "__es.module_check();"];
    // The entry embeds the module's path and text, so a cached entry is one
    // whose module passed the early-error check below: a warm run neither
    // parses the module here nor compiles its entry again.
    cached_program(&sources, options, "-module-entry", || {
        crate::early_errors::module(source).with_context(|| path.display().to_string())?;
        on_compiler_thread(|| runtime_metadata(Variant::Script, options)?.compile(&sources, |_, _| {}))
    })
}

/// A program unit of the given scripts against the script runtime.
pub fn compile_script_unit(scripts: &[&str]) -> Result<crate::Artifact> {
    compile_script_unit_with_options(scripts, crate::JavascriptOptions::default())
}

/// `compile_script_unit` against the script runtime for `options`.
pub fn compile_script_unit_with_options(
    scripts: &[&str], options: crate::JavascriptOptions,
) -> Result<crate::Artifact> {
    on_compiler_thread(|| runtime_metadata(Variant::Script, options)?.compile(scripts, |_, _| {}))
}

/// A packaged HTTP shell knows its runtime configuration a priori. Do
/// not probe or build the ordinary Script runtime on a cache miss.
#[cfg(feature = "http")]
pub(crate) fn http_runtime_module(engine: &wasmtime::Engine, id: &str) -> Result<wasmtime::Module> {
    script_runtime_module_for(engine, id, crate::http::guest::runtime_options())
}

fn script_runtime_module_for(
    engine: &wasmtime::Engine, id: &str, options: crate::JavascriptOptions,
) -> Result<wasmtime::Module> {
    runtime_module_bytes(engine, Variant::Script, options, id, || {
        on_compiler_thread(|| {
            let runtime = runtime_metadata(Variant::Script, options)?;
            // The temporary mapping/owner lives only through compilation.
            runtime_image(&runtime)?.bytes(runtime.manifest.wasm_check)
        })
    })
}

/// The ordinary runtime with id `id`, compiled for `engine`.
pub fn script_runtime_module(engine: &wasmtime::Engine, id: &str) -> Result<wasmtime::Module> {
    script_runtime_module_with_options(engine, id).map(|(module, _)| module)
}

/// `script_runtime_module`, with the options the runtime was built with: a
/// configuration this process already built with that id, else the default
/// runtime, else the opt-in Node.js compatibility runtime.
pub fn script_runtime_module_with_options(
    engine: &wasmtime::Engine, id: &str,
) -> Result<(wasmtime::Module, crate::JavascriptOptions)> {
    script_runtime_module_with_hint(engine, id, false)
}

/// A cached entry can skip the compiler entirely, so BUILT may be empty.
/// Probing an absent configuration can build its whole runtime just to
/// reject the id. Try the requested configuration first, retaining id
/// validation and the normal fallbacks for precompiled inputs.
pub(crate) fn script_runtime_module_with_hint(
    engine: &wasmtime::Engine, id: &str, prefer_node: bool,
) -> Result<(wasmtime::Module, crate::JavascriptOptions)> {
    let candidates = script_runtime_candidates(built_runtime_options(Variant::Script, id), prefer_node);
    let mut first = None;
    for (index, &candidate) in candidates.iter().enumerate() {
        let Some(options) = candidate else { continue };
        if candidates[..index].iter().flatten().any(|&known| option_bits(known) == option_bits(options)) {
            continue;
        }
        match script_runtime_module_for(engine, id, options) {
            Ok(module) => return Ok((module, options)),
            Err(error) => { first.get_or_insert(error); }
        }
    }
    Err(first.unwrap_or_else(|| anyhow::anyhow!("unit was compiled against another runtime")))
}

/// Configurations to try for a script runtime of which only the id is known.
fn script_runtime_candidates(
    known: Option<crate::JavascriptOptions>, prefer_node: bool,
) -> [Option<crate::JavascriptOptions>; 5] {
    let default = crate::JavascriptOptions::default();
    let node = crate::JavascriptOptions { node_compat: true, host_fetch: cfg!(feature = "http"), ..default };
    [
        known,
        Some(if prefer_node { node } else { default }),
        Some(if prefer_node { default } else { node }),
        Some(crate::JavascriptOptions { node_compat: true, ..default }),
        Some(crate::JavascriptOptions { host_fetch: true, ..default }),
    ]
}

/// The options of a runtime this process built or loaded with id `id`.
fn built_runtime_options(variant: Variant, id: &str) -> Option<crate::JavascriptOptions> {
    let built = BUILT.lock().unwrap_or_else(|error| error.into_inner());
    built.as_ref()?.iter().find_map(|(&(built_variant, bits), slot)| {
        (built_variant == variant
            && slot.get().is_some_and(|runtime| runtime.as_ref().is_ok_and(|runtime| runtime.manifest.id == id)))
        .then(|| options_from_bits(bits))
    })
}

/// Run `work` on a compiler thread: the compiler's large stack, and a
/// thread-local runtime view (`runtime`) that later compiles on the same
/// thread reuse. Building a view costs about 35 M instructions and 30 MiB,
/// so finished threads wait for the next compile; at most
/// `IDLE_COMPILER_THREADS` stay (more run when compiles overlap, and exit
/// when done), each for at most `COMPILER_IDLE`: a server that has finished
/// compiling should not retain their views.
pub(crate) fn on_compiler_thread<R: Send>(work: impl FnOnce() -> Result<R> + Send) -> Result<R> {
    compiler_dispatch(&IDLE_COMPILERS, IDLE_COMPILER_THREADS, work)
}

/// A separate pool keeps the module fill worker's scheduling priority and
/// runtime views away from the page's ordinary compiler threads.
pub(crate) fn on_module_compiler_thread<R: Send>(work: impl FnOnce() -> Result<R> + Send) -> Result<R> {
    static IDLE: CompilerPool = std::sync::Mutex::new(Vec::new());
    compiler_dispatch(&IDLE, 1, work)
}

/// `wasm32` (the self-hosted unikernel compiler) has one thread: compile on it.
#[cfg(target_arch = "wasm32")]
fn compiler_dispatch<R: Send>(
    _pool: &CompilerPool, _idle_limit: usize, work: impl FnOnce() -> Result<R> + Send,
) -> Result<R> {
    crate::target::enter_compiler_thread();
    work()
}

#[cfg(not(target_arch = "wasm32"))]
fn compiler_dispatch<R: Send>(
    pool: &'static CompilerPool, idle_limit: usize, work: impl FnOnce() -> Result<R> + Send,
) -> Result<R> {
    use std::sync::mpsc;
    let worker = match pool.lock().unwrap_or_else(|error| error.into_inner()).pop() {
        Some(worker) => worker,
        None => crate::affinity::unpinned(|| compiler_thread(pool, COMPILER_IDLE))?,
    };
    let mut outcome: Option<std::thread::Result<Result<R>>> = None;
    let (done, finished) = mpsc::channel::<()>();
    {
        let slot = &mut outcome;
        let job: Box<dyn FnOnce() + Send + '_> = Box::new(move || {
            *slot = Some(std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)));
            let _ = done.send(());
        });
        // SAFETY: the job borrows `outcome` and whatever `work` borrows.
        // This function returns only after the job has run to completion
        // (`finished` receives its message) or has been dropped unrun (the
        // thread ended, so its sender and the job are gone), so no borrow
        // outlives its referent.
        let job: CompilerJob = unsafe { std::mem::transmute(job) };
        if worker.jobs.send(job).is_ok() {
            let _ = finished.recv();
        }
    }
    let returned = outcome.is_some();
    if returned {
        let mut idle = pool.lock().unwrap_or_else(|error| error.into_inner());
        if idle.len() < idle_limit {
            idle.push(worker);
        }
    }
    match outcome {
        Some(Ok(result)) => result,
        Some(Err(panic)) => std::panic::resume_unwind(panic),
        None => bail!("compiler thread stopped"),
    }
}

type CompilerJob = Box<dyn FnOnce() + Send + 'static>;

/// Compiler threads kept for the next compile (`on_compiler_thread`).
const IDLE_COMPILER_THREADS: usize = 2;

/// How long a finished compiler thread keeps its runtime views for the next
/// compile, which otherwise first pays to rebuild them (`on_compiler_thread`).
pub(crate) const COMPILER_IDLE: std::time::Duration = std::time::Duration::from_secs(30);

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
struct CompilerWorker {
    id: u64,
    jobs: std::sync::mpsc::Sender<CompilerJob>,
}
type CompilerPool = std::sync::Mutex<Vec<CompilerWorker>>;
static IDLE_COMPILERS: CompilerPool = std::sync::Mutex::new(Vec::new());

#[cfg(not(target_arch = "wasm32"))]
fn compiler_thread(pool: &'static CompilerPool, idle: std::time::Duration) -> Result<CompilerWorker> {
    use std::sync::mpsc::RecvTimeoutError;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (jobs, receiver) = std::sync::mpsc::channel::<CompilerJob>();
    std::thread::Builder::new()
        .name("offscript-unit".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            crate::target::enter_compiler_thread();
            loop {
                match receiver.recv_timeout(idle) {
                    Ok(job) => job(),
                    // No sender left (the idle list was full): exit and drop
                    // this thread's runtime views.
                    Err(RecvTimeoutError::Disconnected) => break,
                    // Expire only while listed. A dispatcher takes a worker
                    // out of the list under this lock before it sends a job,
                    // so an unlisted worker is about to receive one.
                    Err(RecvTimeoutError::Timeout) => {
                        let mut listed = pool.lock().unwrap_or_else(|error| error.into_inner());
                        if let Some(at) = listed.iter().position(|worker| worker.id == id) {
                            listed.remove(at);
                            break;
                        }
                    }
                }
            }
        })?;
    Ok(CompilerWorker { id, jobs })
}

#[cfg(test)]
#[test]
fn idle_compiler_threads_expire_only_while_listed() {
    use std::{sync::mpsc, time::Duration};
    static POOL: CompilerPool = std::sync::Mutex::new(Vec::new());
    let worker = compiler_thread(&POOL, Duration::from_millis(5)).unwrap();
    let run = |worker: &CompilerWorker| {
        let (done, finished) = mpsc::channel();
        worker.jobs.send(Box::new(move || done.send(()).unwrap())).unwrap();
        finished.recv().unwrap();
    };
    // Leased (unlisted): timeouts must not lose the next job.
    std::thread::sleep(Duration::from_millis(50));
    run(&worker);
    let jobs = worker.jobs.clone();
    POOL.lock().unwrap().push(worker);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !POOL.lock().unwrap().is_empty() {
        assert!(std::time::Instant::now() < deadline, "idle compiler thread did not expire");
        std::thread::sleep(Duration::from_millis(5));
    }
    while jobs.send(Box::new(|| {})).is_ok() {
        assert!(std::time::Instant::now() < deadline, "expired compiler thread did not exit");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// What library tests share instead of building runtimes and compiling
/// whole modules of their own: one engine, and each runtime configuration
/// built and compiled once per process. Each compiled runtime keeps its
/// native code (about 10 MB) for the life of the test process.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use std::sync::{Arc, Mutex, OnceLock};

    pub(crate) fn browser_with_falsy_callable() -> Result<Vec<u8>> {
        let options = Default::default();
        let mut translator = baseline(Variant::Browser, options)?;
        install_falsy_callable(&mut translator.module, (1 << 29) | 11);
        Ok(Runtime::from_baseline(translator, Variant::Browser, options)?.wasm)
    }

    pub(crate) fn install_falsy_callable(m: &mut WatModule, marker: i32) {
        use crate::target;
        target::add_wat_function(
            m,
            "mark_document_all",
            &[("$f", T::Anyref)],
            None,
            &[],
            &format!(
                "local.get $f ref.cast (ref $Function) i32.const {marker} struct.set $Function $builtin"
            ),
        );
        m.add_export("mark_document_all", "func", "$mark_document_all");
        target::add_wat_function(
            m,
            "is_document_all",
            &[("$v", T::Anyref)],
            Some(T::I32),
            &[],
            &format!(
                "block $other (result anyref)
                    local.get $v br_on_cast_fail $other anyref (ref $Function)
                    struct.get $Function $builtin i32.const {marker} i32.eq return
                    end drop i32.const 0"
            ),
        );
        for (name, prefix) in [
                ("type_of", "local.get $arg call $is_document_all if ref.null any local.set $arg end"),
                ("cast_ref_to_i32_bool", "local.get $arg call $is_document_all if i32.const 0 return end"),
                ("loose_equal", "local.get $arg1 call $is_document_all local.get $arg2 call $is_null_or_undefined i32.and
                    local.get $arg2 call $is_document_all local.get $arg1 call $is_null_or_undefined i32.and i32.or
                    if i32.const 1 ref.i31 return end"),
            ] {
                m.get_function_mut(name).unwrap().prepend_instructions(vec![target::wat_body(prefix)]);
            }
    }

    /// Private web entrypoints remain in the callable tables even though the
    /// host import manifest deliberately omits them.
    pub(crate) fn has_runtime_function(runtime: &Runtime, prefix: &str) -> bool {
        runtime.manifest.tables.values().any(|table| table.functions.iter()
            .any(|name| name.trim_start_matches('$').starts_with(prefix)))
    }

    /// Spawn the running test build even if another Cargo invocation replaced
    /// its pathname. Linux resolves this link in the spawning process.
    pub(crate) fn executable() -> std::path::PathBuf {
        #[cfg(target_os = "linux")]
        { "/proc/self/exe".into() }
        #[cfg(not(target_os = "linux"))]
        { std::env::current_exe().expect("test executable") }
    }

    /// The engine of every test that links units: the CLI's configuration,
    /// without fuel.
    pub(crate) fn engine() -> &'static wasmtime::Engine {
        static ENGINE: OnceLock<wasmtime::Engine> = OnceLock::new();
        ENGINE.get_or_init(|| {
            if std::env::var_os("OFFSCRIPT_BRAND_RELEASE").is_some() {
                let mut config = crate::host::runtime_config();
                config.compiler_inlining(wasmtime::Inlining::Yes).consume_fuel(false);
                wasmtime::Engine::new(&config).expect("release brand benchmark engine")
            } else if std::env::var_os("OFFSCRIPT_RETIRE_PROBE_FULL_ENGINE").is_some() {
                let mut config=crate::host::runtime_config();
                config.compiler_inlining(wasmtime::Inlining::Yes).gc_heap_initial_size(1024*1024).consume_fuel(false);
                wasmtime::Engine::new(&config).expect("release retirement probe engine")
            } else {crate::host::engine(false).expect("Wasmtime engine")}
        })
    }

    /// A runtime compiled for [`engine`].
    pub(crate) struct Linked {
        pub(crate) id: String,
        pub(crate) module: wasmtime::Module,
    }

    type LinkedSlot = Arc<OnceLock<Arc<Linked>>>;

    /// The runtime for this configuration, compiled once per process.
    /// Compiling a runtime takes about a gigabyte, so one at a time.
    pub(crate) fn linked(variant: Variant, options: crate::JavascriptOptions) -> Arc<Linked> {
        static LINKED: Mutex<Option<HashMap<(Variant, u64), LinkedSlot>>> = Mutex::new(None);
        static COMPILING: Mutex<()> = Mutex::new(());
        let slot = {
            let mut linked = LINKED.lock().unwrap_or_else(|error| error.into_inner());
            linked.get_or_insert_with(HashMap::new).entry((variant, option_bits(options))).or_default().clone()
        };
        slot.get_or_init(|| {
            let (id, wasm) = on_compiler_thread(|| {
                let runtime = runtime(variant, options)?;
                Ok((runtime.manifest.id.clone(), runtime.wasm.clone()))
            })
            .expect("runtime");
            let _compiling = COMPILING.lock().unwrap_or_else(|error| error.into_inner());
            let module = runtime_module(engine(), variant, options, &id, || Ok(wasm)).expect("runtime module");
            Arc::new(Linked { id, module })
        })
        .clone()
    }

    /// Each script compiled as a unit against the runtime of this
    /// configuration.
    pub(crate) fn units(variant: Variant, options: crate::JavascriptOptions, scripts: &[&str]) -> Vec<Vec<u8>> {
        on_compiler_thread(|| {
            let runtime = runtime(variant, options)?;
            scripts
                .iter()
                .map(|source| Ok(runtime.compile(&[source, "__fsDrain();"], |_, _| {})?.wasm))
                .collect()
        })
        .expect("unit compilation")
    }

    /// A unit instantiated with its runtime in a fresh store and run; the
    /// runtime can compile source at run time when `dynamic` is set. Returns
    /// the store, the runtime's instance and the run's result.
    pub(crate) fn start(
        options: crate::JavascriptOptions,
        unit: &[u8],
        dynamic: bool,
    ) -> (wasmtime::Store<crate::host::Host>, wasmtime::Instance, wasmtime::Result<i32>) {
        start_with_budget(options, unit, dynamic, None)
    }

    /// [`start`] with a microtask budget, as `RunOptions::microtask_budget`.
    pub(crate) fn start_with_budget(
        options: crate::JavascriptOptions,
        unit: &[u8],
        dynamic: bool,
        budget: Option<u32>,
    ) -> (wasmtime::Store<crate::host::Host>, wasmtime::Instance, wasmtime::Result<i32>) {
        let linked = linked(Variant::Script, options);
        let module = wasmtime::Module::new(engine(), unit).expect("unit module");
        assert_eq!(runtime_id(&module).as_deref(), Some(linked.id.as_str()));
        let linker = crate::host::linker(engine()).expect("linker");
        let mut store = wasmtime::Store::new(engine(), crate::host::Host::default());
        let (runtime_instance, instance) = instantiate(&mut store, &linker, &linked.module, &module).expect("instantiation");
        if dynamic {
            crate::dynamic::enable(&mut store, runtime_instance, Variant::Script, options).expect("dynamic code");
        }
        if let Some(budget) = budget {
            crate::host::set_microtask_budget(&mut store, &runtime_instance, budget).expect("microtask budget");
        }
        let run = instance.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").expect("run export");
        let result = run.call(&mut store, ());
        (store, runtime_instance, result)
    }

    /// Run `source` as a script unit with the default options, as `run`
    /// does, and return its output; panics if it throws.
    pub(crate) fn run(source: &str) -> String {
        run_with(crate::JavascriptOptions::default(), source)
    }

    pub(crate) fn run_with(options: crate::JavascriptOptions, source: &str) -> String {
        let unit = units(Variant::Script, options, &[source]).remove(0);
        try_run_unit(&unit, None).unwrap_or_else(|error| panic!("unit failed: {error:#}"))
    }

    /// Run a unit compiled against the default script runtime, as
    /// `crate::run_program` would: its output, or the error with the output
    /// so far.
    pub(crate) fn try_run_unit(unit: &[u8], budget: Option<u32>) -> anyhow::Result<String> {
        let (store, _, result) = start_with_budget(crate::JavascriptOptions::default(), unit, true, budget);
        let stdout = String::from_utf8(store.data().stdout.clone())?;
        match result {
            Ok(0) => Ok(stdout),
            Ok(code) => anyhow::bail!("guest returned exit code {code}; output: {stdout}"),
            Err(error) => anyhow::bail!("guest execution: {error:#}; output: {stdout}"),
        }
    }

    /// A unit of `source` against the default script runtime.
    pub(crate) fn unit(source: &str) -> Vec<u8> {
        units(Variant::Script, crate::JavascriptOptions::default(), &[source]).remove(0)
    }
}

#[cfg(test)]
mod tests {
    use crate::embedding::Host as _;
    use super::*;

    #[test]
    fn generator_and_async_sources_are_not_reclaimable() {
        for text in ["function* g() {}", "(function *() {})", "({ *g() {} })", "class C { static *g() {} }",
            "class C { a() {} *g() {} }", "async () => 1", "x = await y", "yield", "/* c */ *g"] {
            assert!(super::may_suspend(text), "{text}");
        }
        for text in ["1 + 2", "a * b", "f() * 2", "x[1] * y", "'s' * 2", "2 ** 3", "a ** b", "/a*b/.test(s)", "function f(a) { return a * 3; }"] {
            assert!(!super::may_suspend(text), "{text}");
        }
    }

    #[test]
    fn units_declare_only_functions_whose_address_is_taken() {
        on_compiler_thread(|| {
            let runtime = runtime(Variant::Script, Default::default())?;
            let mut imported = runtime.manifest.functions.iter().map(|function| function.name)
                .filter(|name| !matches!(*name, "$init" | "$fs_admit_set_shape"));
            let (runtime_called, runtime_taken) = (imported.next().unwrap(), imported.next().unwrap());
            let mut module = WatModule::new();
            for name in ["called", "tail", "raw_called", "both", "nested", "raw_taken", "in_global", "in_table", "exported"] {
                module.add_function(WatFunction::new(format!("declare_test_{name}")));
            }
            // The entry's exports name these two.
            for name in ["fs_dynamic_run", "fs_dynamic_link"] {
                module.add_function(WatFunction::new(name));
            }
            module.get_function_mut("fs_dynamic_run").unwrap().set_body(vec![
                W::call("$declare_test_called"),
                W::call("$declare_test_both"),
                W::RefFunc("$declare_test_both".into()), W::Drop,
                W::i32_const(1),
                W::r#if(vec![W::RefFunc("$declare_test_nested".into()), W::Drop], None),
                W::Identifier(format!("call $declare_test_raw_called (drop (ref.func $declare_test_raw_taken)) ref.func {runtime_taken} drop")),
                W::Identifier(format!("unreachable call {runtime_called} unreachable")),
            ]);
            module.get_function_mut("fs_dynamic_link").unwrap().set_body(vec![W::ReturnCall("$declare_test_tail".into())]);
            module.globals.insert("$declare_test_global".into(), Global {
                name: "$declare_test_global".into(),
                ty: T::r#ref("func"),
                init: vec![W::RefFunc("$declare_test_in_global".into())],
                mutable: false,
            });
            module.function_tables.insert("$declare_test_table".into(), tarnik_ast::StaticFunctionTable {
                growable: false,
                signature: "func".into(),
                functions: vec!["$declare_test_in_table".into()],
            });
            module.add_export("declare_test", "func", "$declare_test_exported");
            let print = |module: &WatModule| -> Result<(BTreeSet<String>, String)> {
                let wat = print_unit(module, &runtime.manifest, &HashSet::new(), &Entry::Dynamic, true)?.wat.unwrap();
                let mut declared = BTreeSet::new();
                for line in wat.lines().filter(|line| line.starts_with("(elem declare")) {
                    identifiers(line, &mut declared);
                }
                Ok((declared, wat))
            };
            let validate = |wat: &str| -> Result<()> {
                wasmtime::Module::validate(testing::engine(), &wat::parse_str(wat)?).map_err(|e| anyhow::anyhow!("{e:#}"))?;
                Ok(())
            };
            let (declared, wat) = print(&module)?;
            let expected: BTreeSet<String> = ["$declare_test_both", "$declare_test_nested", "$declare_test_raw_taken", runtime_taken]
                .into_iter().map(str::to_owned).collect();
            assert_eq!(declared, expected);
            validate(&wat)?;

            // Units that record their layout keep the whole list.
            let ((declared, wat), _) = crate::layout::session(None, || print(&module))?;
            for name in ["$declare_test_called", "$declare_test_in_table", "$declare_test_raw_taken", runtime_called] {
                assert!(declared.contains(name), "{name}");
            }
            validate(&wat)?;

            // So does one with a `ref.func` the walk cannot follow.
            for raw in ["ref.func 0 drop", "ref.func (; note ;) $declare_test_called drop", "ref.func;; note\n $declare_test_called drop"] {
                module.get_function_mut("declare_test_exported").unwrap().set_body(vec![W::Identifier(raw.into())]);
                let (declared, wat) = print(&module)?;
                assert!(declared.contains("$declare_test_called") && declared.contains("$declare_test_tail"), "{raw}");
                validate(&wat)?;
            }
            Ok(())
        }).unwrap();
    }

    #[test]
    fn relocation_globals_retire_with_classic_script_units() {
        use crate::{embedding, lazy::LazyOptions};
        use wasmtime::{ExternType, RootScope, Store, Val};

        let engine = testing::engine();
        let options = crate::JavascriptOptions::default();
        let linked = testing::linked(Variant::Browser, options);
        let mut linker = crate::host::linker(engine).unwrap();
        linker.alias("wasi_snapshot_preview1", "fd_write", "bowser_console_v1", "fd_write").unwrap();
        for import in linked.module.imports() {
            if matches!(import.module(), "bowser_document_v1" | "bowser_page_io_v1") {
                let ExternType::Func(ty) = import.ty() else { panic!("invalid browser bridge import") };
                let value = if import.name() == "trusted_script_next" { -1 } else { 0 };
                linker.func_new(import.module(), import.name(), ty, move |_, _, results| {
                    if let Some(result) = results.first_mut() {
                        *result = Val::I32(value);
                    }
                    Ok(())
                }).unwrap();
            }
        }

        let scripts = [
            "function row(n) { return {n, text: 'r'+n} } var rows = []; for (var n=0; n<8; n++) rows.push(row(n));",
            "if (rows[7].text !== 'r7') throw Error('row'); rows.length=0;",
            "if (rows.length !== 0) throw Error('rows not cleared');",
        ];
        let snapshot = |source: &str| embedding::ScriptSnapshot::independent(Variant::Browser, options, source.to_owned());
        for threshold in [None, Some(u32::MAX), Some(2)] {
            let mut store = Store::new(engine, crate::host::Host::default());
            crate::host::configure_gc_heap(&mut store);
            let runtime = linker.instantiate(&mut store, &linked.module).unwrap();
            embedding::enable_dynamic(&mut store, runtime, Variant::Browser, options).unwrap();
            runtime.get_typed_func::<(), ()>(&mut store, "func/fs_runtime_start")
                .unwrap().call(&mut store, ()).unwrap();
            runtime.get_typed_func::<(), i32>(&mut store, "page_init")
                .unwrap().call(&mut store, ()).unwrap();
            let bootstrap = embedding::compile_script_unit(&mut store, "function __offscriptJobs() { __fsDrain(); }").unwrap();
            let module = quick_module(engine, &bootstrap.wasm).unwrap();
            embedding::link_script_unit(&mut store, &bootstrap, &module)
                .unwrap().call(&mut store, &[], &mut [Val::null_any_ref()]).unwrap();

            let pos = runtime.get_typed_func::<i32, i32>(&mut store, "page_alloc")
                .unwrap().call(&mut store, 6).unwrap();
            runtime.get_memory(&mut store, "memory").unwrap()
                .write(&mut store, pos as usize, b"Object").unwrap();
            let mut key = [Val::null_any_ref()];
            runtime.get_func(&mut store, "func/br_decode").unwrap()
                .call(&mut store, &[Val::I32(pos), Val::I32(6)], &mut key).unwrap();
            let property = runtime.get_func(&mut store, "func/get_property_value_str").unwrap();
            let enter = runtime.get_func(&mut store, "func/fs_realm_enter_probe").unwrap();
            let restore = runtime.get_func(&mut store, "func/fs_realm_restore").unwrap();
            let jobs = runtime.get_typed_func::<(), i32>(&mut store, "page_jobs").unwrap();

            let mut eager = Vec::new();
            let mut lazy = Vec::new();
            for source in scripts {
                if let Some(threshold) = threshold {
                    let policy = LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
                    let snapshot = embedding::LazyScriptSnapshot::independent(
                        Variant::Browser, options, source.to_owned(), 0, policy);
                    let unit = embedding::compile_lazy_script_snapshot(&snapshot).unwrap();
                    let module = quick_module(engine, &unit.unit.wasm).unwrap();
                    lazy.push((unit, module));
                } else {
                    let unit = embedding::compile_script_snapshot(&snapshot(source)).unwrap();
                    let module = quick_module(engine, &unit.wasm).unwrap();
                    eager.push((unit, module));
                }
            }
            let mut first_round = None;
            for round in 1..=240 {
                {
                    let mut scope = RootScope::new(&mut store);
                    let child = embedding::create_realm(&mut scope, runtime, round).unwrap();
                    let mut probe = [Val::null_any_ref()];
                    property.call(&mut scope, &[Val::AnyRef(child), key[0]], &mut probe).unwrap();
                    let mut parent = [Val::null_any_ref()];
                    enter.call(&mut scope, &probe, &mut parent).unwrap();
                    for (unit, module) in &eager {
                        embedding::link_script_unit(&mut scope, unit, module)
                            .unwrap().call(&mut scope, &[], &mut [Val::null_any_ref()]).unwrap();
                    }
                    for (unit, module) in &lazy {
                        embedding::link_lazy_script_unit(&mut scope, unit, module)
                            .unwrap().call(&mut scope, &[], &mut [Val::null_any_ref()]).unwrap();
                    }
                    assert!(wasmtime::offscript::instance_retention_statistics(&scope).private_i32_imports > 0);
                    restore.call(&mut scope, &parent, &mut []).unwrap();
                }
                embedding::finish_tier_up(&mut store).unwrap();
                assert_eq!(jobs.call(&mut store, ()).unwrap(), 0);
                // Unit entry handles and child roots were dropped above.
                let retired = unsafe { embedding::release_unused_script_units(&mut store) }.unwrap();
                assert!(retired >= 3, "mode {threshold:?} round {round}: retired {retired}");
                if threshold == Some(2) {
                    assert!(retired > 3, "the callable should have tiered up");
                }
                store.gc(None).unwrap();
                let stats = wasmtime::offscript::instance_retention_statistics(&store);
                assert_eq!(stats.host_globals, 0, "mode {threshold:?} round {round}");
                assert_eq!(stats.private_i32_imports, 0, "mode {threshold:?} round {round}");
                // Root visits and live bytes are deterministic compilation- and
                // scheduler-independent proxies for the measured GC work.
                let costs = (stats.instances, stats.reference_global_scan_candidates, store.gc_heap_allocated_bytes());
                assert_eq!(costs, *first_round.get_or_insert(costs), "mode {threshold:?} round {round}");
            }
        }
    }

    #[test]
    fn private_constant_imports_require_unexported_immutable_i32() {
        use wasmtime::{Instance, Module, Store};
        let engine = testing::engine();
        let mut store = Store::new(engine, ());
        for source in [
            r#"(module (import "x" "constant" (global $v i32)) (export "escaped" (global $v)))"#,
            r#"(module (import "x" "constant" (global (mut i32))))"#,
            r#"(module (import "x" "constant" (global i64)))"#,
        ] {
            let module = Module::new(engine, source).unwrap();
            assert!(Instance::offscript_new_with_i32_imports(&mut store, &module, &[], &[(0, 7)]).is_err());
        }
        let module = Module::new(engine,
            r#"(module (import "x" "a" (global $a i32)) (import "x" "b" (global $b i32))
                (func (export "sum") (result i32) global.get $a global.get $b i32.add))"#).unwrap();
        for positions in [[(1, 7), (0, 8)], [(0, 7), (0, 8)], [(0, 7), (2, 8)]] {
            assert!(Instance::offscript_new_with_i32_imports(&mut store, &module, &[], &positions).is_err());
        }
        let instance = Instance::offscript_new_with_i32_imports(&mut store, &module, &[], &[(0, -7), (1, 8)]).unwrap();
        assert_eq!(instance.get_typed_func::<(), i32>(&mut store, "sum").unwrap().call(&mut store, ()).unwrap(), 1);
    }

    #[test]
    fn only_reference_definitions_hold_global_gc_roots() {
        use wasmtime::{ExternRef, Global, GlobalType, Instance, Module, Mutability, RootScope, Store, Val, ValType};
        let engine = testing::engine();
        let mut store = Store::new(engine, ());
        let module = Module::new(engine, format!(r#"(module
            (import "host" "root" (global (mut externref)))
            (global (export "guest") (mut externref) (ref.null extern))
            {})"#, "(global i32 (i32.const 1))".repeat(128))).unwrap();
        let root = Global::new(&mut store, GlobalType::new(ValType::EXTERNREF, Mutability::Var), Val::ExternRef(None)).unwrap();
        let instance = Instance::new(&mut store, &module, &[root.into()]).unwrap();
        let guest = instance.get_global(&mut store, "guest").unwrap();
        let ty = GlobalType::new(ValType::I32, Mutability::Const);
        for value in 0..128 {
            Global::new(&mut store, ty.clone(), Val::I32(value)).unwrap();
        }
        {
            let mut scope = RootScope::new(&mut store);
            for (global, value) in [(root, 41u32), (guest, 42)] {
                let reference = ExternRef::new(&mut scope, value).unwrap();
                global.set(&mut scope, Val::ExternRef(Some(reference))).unwrap();
            }
        }
        store.gc(None).unwrap();
        let stats = wasmtime::offscript::instance_retention_statistics(&store);
        assert_eq!(stats.host_globals, 129);
        assert_eq!(stats.host_reference_globals, 1);
        assert_eq!(stats.reference_global_scan_candidates, 2, "the imported root is visited once");
        for (global, expected) in [(root, 41u32), (guest, 42)] {
            let value = global.get(&mut store);
            let data = value.unwrap_externref().unwrap().data(&store).unwrap().unwrap();
            assert_eq!(data.downcast_ref::<u32>(), Some(&expected));
        }
    }

    #[test]
    fn native_unit_primitives_match_the_runtime_compiler_view() {
        on_compiler_thread(|| {
            let runtime = runtime(Variant::Script, Default::default())?;
            let baseline = runtime.baseline()?;
            let primitives = crate::native_runtime::unit_module();
            for definition in &primitives.types {
                for name in type_names(definition) {
                    assert_eq!(primitives.get_type_by_name(&name), baseline.module.get_type_by_name(&name), "{name}");
                }
            }
            for name in ["new_number", "new_static_string"] {
                assert_eq!(primitives.get_function(name).unwrap().to_string(),
                    baseline.module.get_function(name).unwrap().to_string(), "{name}");
            }
            Ok(())
        }).unwrap();
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn executable_identity_and_self_spawn_survive_unlink() {
        const CHILD: &str = "OFFSCRIPT_UNLINKED_EXECUTABLE_TEST";
        const TEST: &str = "units::tests::executable_identity_and_self_spawn_survive_unlink";
        if let Some(mode) = std::env::var_os(CHILD) {
            if mode == "spawned" { return; }
            let before = uncached_build_tokens().expect("identity before unlink");
            let executable = std::env::current_exe().unwrap();
            std::fs::remove_file(&executable).unwrap();
            // Reproduce the original failure: current_exe now names an unlinked
            // path, so both metadata and self-spawning through it fail.
            let deleted = std::env::current_exe().unwrap();
            assert!(std::fs::metadata(&deleted).is_err());
            assert!(std::process::Command::new(&deleted).arg("--list").status().is_err());
            assert_eq!(uncached_build_tokens().as_ref(), Some(&before), "running build retains its identity");
            assert_eq!(build_tokens().as_ref(), Some(&before));
            std::fs::write(&executable, b"replacement build").unwrap();
            assert_eq!(uncached_build_tokens().as_ref(), Some(&before), "replacement pathname is another build");
            let status = std::process::Command::new(testing::executable())
                .args(["--exact", TEST]).env(CHILD, "spawned").status().unwrap();
            assert!(status.success());
            return;
        }
        let directory = std::path::PathBuf::from(format!("target/executable-identity-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let executable = directory.join("test (deleted)");
        // Hard-linking preserves the running build without copying its bytes.
        if std::fs::hard_link(std::env::current_exe().unwrap(), &executable).is_err() {
            std::fs::copy(testing::executable(), &executable).unwrap();
        }
        let status = std::process::Command::new(&executable)
            .args(["--exact", TEST, "--nocapture"]).env(CHILD, "unlink").status().unwrap();
        std::fs::remove_dir_all(directory).unwrap();
        assert!(status.success());
    }

    #[test]
    fn oxc_function_probes_preserve_output_source_and_captures() {
        let path = std::path::PathBuf::from(format!("target/function-probes-{}.table", std::process::id()));
        let artifact = on_compiler_thread(|| {
            let runtime = runtime(Variant::Script, crate::JavascriptOptions::default())?;
            compile_oxc_unit(&runtime, &[include_str!("../tests/js/oxc-function-probes.js"), "__fsDrain();"],
                &mut |_, _| {}, false, None, Some(path.as_os_str()), None)
        }).unwrap();
        let output = testing::try_run_unit(&artifact.wasm, None).unwrap();
        let mut seen = std::collections::HashSet::new();
        let mut ordinary = String::new();
        for line in output.lines() {
            if let Some(id) = line.strip_prefix("probe ") {
                assert!(seen.insert(id.parse::<usize>().unwrap()), "duplicate probe: {line}");
            } else {
                ordinary.push_str(line);
                ordinary.push('\n');
            }
        }
        assert_eq!(ordinary, include_str!("../tests/js/oxc-function-probes.stdout"));
        let table = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(table.lines().count(), 20);
        assert_eq!(seen.len(), 19, "reflection-only function must remain uncalled");
        assert!(seen.iter().all(|id| table.lines().any(|line| line.starts_with(&format!("{id} 0 ")))));
        assert!(table.starts_with("0 0 3 3 3 37\n1 0 4 10 4 30\n2 0 2 1 5 2\n"));
    }

    #[test]
    fn lazy_coalesce_cold_and_native_replay_keep_semantics_and_policy_identity() {
        const CHILD: &str = "OFFSCRIPT_COALESCE_RUN_CHILD";
        let Ok(mode) = std::env::var(CHILD) else {
            for enabled in [false, true] {
                let status = std::process::Command::new(testing::executable())
                    .args(["--exact", "units::tests::lazy_coalesce_cold_and_native_replay_keep_semantics_and_policy_identity", "--nocapture"])
                    .env(CHILD, if enabled { "on" } else { "off" })
                    .env("OFFSCRIPT_COALESCE_TEST_SOURCE", std::process::id().to_string())
                    .env("OFFSCRIPT_LAZY_COALESCE", if enabled { "1" } else { "0" })
                    .env_remove("OFFSCRIPT_LAZY_BATCH_BYTES").env_remove("OFFSCRIPT_LAZY_TIER")
                    .status().unwrap();
                assert!(status.success());
            }
            return;
        };
        let selected = mode == "on";
        let pad = "p".repeat(40_000);
        let source = format!("// bounded policy process {}\nfunction coalesceOuter(seed) {{ /*{pad}*/ return function inner(x) {{ return seed + x; }}; }}\nfunction coalesceRead(object) {{ /*{pad}*/ return object.value; }}\nfunction coalesceUnused() {{ throw new Error('unused body executed'); }}\nvar closure = coalesceOuter(3); var object = {{value: 5}};\nif (closure(4) !== 7 || coalesceRead(object) !== 5) throw new Error('capture/read');\nobject.value = 11; if (coalesceRead(object) !== 11) throw new Error('mutation');\nif (coalesceOuter.prototype.constructor !== coalesceOuter || closure.name !== 'inner') throw new Error('identity');\nif (closure.toString() !== 'function inner(x) {{ return seed + x; }}' || coalesceOuter.toString().indexOf('{pad}') < 0) throw new Error('source');\nif (eval('closure(5)') !== 8) throw new Error('eval'); print('coalesced ok');", std::env::var("OFFSCRIPT_COALESCE_TEST_SOURCE").unwrap());
        let computed = format!("// computed policy process {}\nfunction coalesceName(fn) {{ return fn(); }}\nclass CoalesceClass {{ [coalesceName(function nestedKey() {{ /*{pad}*/ return 'go'; }})](x) {{ /*{pad}*/ return x + 1; }} }}\nvar value = new CoalesceClass(); if (value.go(4) !== 5 || value.go.toString().indexOf('nestedKey') < 0) throw new Error('computed method'); print('coalesced ok');", std::env::var("OFFSCRIPT_COALESCE_TEST_SOURCE").unwrap());
        for (source, overlapping) in [(source, false), (computed, true)] {
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let policy = crate::lazy::LazyOptions::default();
            assert_eq!(policy.coalescing(), selected);
            let sources = [&*source, LAZY_DRAIN];
            let plain_key = lazy_identity_for_policy(Variant::Script, &sources, options, &policy, false);
            let selected_key = lazy_identity_for_policy(Variant::Script, &sources, options, &policy, true);
            assert_ne!(plain_key, selected_key);
            let expected_key = if selected { selected_key } else { plain_key };
            assert_eq!(lazy_identity(Variant::Script, &sources, options, &policy), expected_key);
            for batch_bytes in [1, 262_144] {
                let explicit = crate::lazy::LazyOptions { batch_bytes, ..Default::default() };
                assert_eq!(lazy_identity(Variant::Script, &sources, options, &explicit),
                    lazy_identity_for_policy(Variant::Script, &sources, options, &explicit, false));
            }
            let engine = testing::engine();
            assert!(cached_lazy_module_with_tier(engine, &source, options, &policy, LazyBootstrapTier::Full).is_none(),
                "opposite-policy child artifacts must not satisfy this cold lookup");
            let artifact = compile_program_lazy(&source, options, &policy).unwrap();
            let program = artifact.lazy_program.as_ref().unwrap();
            // Oxc keeps class-side context eager.
            let eager_class = overlapping;
            assert_eq!(program.functions(), if eager_class { 1 } else { 3 });
            let merged = selected && !overlapping;
            assert_eq!(program.batches(), if merged || eager_class { 1 } else { 2 });
            assert_eq!(program.coalesced, merged);
            assert_eq!(program.full_tier(), merged);
            assert_eq!(program.input_identity, Some(expected_key));
            let bytes = crate::lazy::encode(program);
            let wrong_key = if selected { plain_key } else { selected_key };
            assert!(crate::lazy::decode_identified(&bytes, wrong_key, &sources).is_none());
            assert_eq!(crate::lazy::decode_identified(&bytes, expected_key, &sources).unwrap().coalesced, merged);
            let compiled = cached_lazy_module_for_with_tier(engine, &artifact.wasm, &source, options, &policy, LazyBootstrapTier::Full).unwrap();
            let linked = testing::linked(Variant::Script, options);
            for visit in 0..2 {
                let (module, recovered) = if visit == 0 { (compiled.clone(), program.clone()) } else {
                    cached_lazy_module_with_tier(engine, &source, options, &policy, LazyBootstrapTier::Full).expect("top native cache hit")
                };
                assert_eq!(recovered.coalesced, merged);
                assert_eq!(recovered.full_tier(), merged);
                let linker = crate::host::linker(engine).unwrap();
                let mut store = wasmtime::Store::new(engine, crate::host::Host::default());
                let (instance, unit) = instantiate(&mut store, &linker, &linked.module, &module).unwrap();
                crate::dynamic::enable(&mut store, instance, Variant::Script, options).unwrap();
                let run = unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").unwrap();
                assert_eq!(run.call(&mut store, ()).unwrap(), 0);
                assert_eq!(store.data().stdout, b"coalesced ok\n");
                let state = store.data().offscript().dynamic.as_ref().unwrap();
                let requests = if overlapping && !eager_class { 2 } else { 1 };
                assert_eq!((state.lazy_native_hits, state.lazy_translation_attempts),
                    if visit == 0 { (0, requests) } else { (requests, 0) }, "cold compilation then true fresh-store native reuse");
            }
        }
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn lazy_bootstrap_tiers_cache_separately_and_preserve_recovered_programs() {
        use LazyBootstrapTier::{Full, Quick};
        let fixtures = [
            include_str!("../tests/js/lazy-recovery-closures.js"),
            include_str!("../tests/js/lazy-recovery-protocol.js"),
            include_str!("../tests/js/lazy-recovery-reflection.js"),
            include_str!("../tests/js/lazy-recovery-fallback.js"),
        ];
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            // One runtime per engine (docs/type-indices.md).
            let mut custom = Vec::new();
            for settings in [
                Some((wasmtime::OptLevel::None, wasmtime::RegallocAlgorithm::Backtracking)),
                Some((wasmtime::OptLevel::Speed, wasmtime::RegallocAlgorithm::Backtracking)),
                None,
            ] {
                let mut config = crate::host::runtime_config();
                config.offscript_quick_compiler(settings);
                custom.push(wasmtime::Engine::new(&config).unwrap());
            }
            let engines = [&custom[0], &custom[1], &custom[2]];
            assert!(engines[0].offscript_has_quick_compiler());
            assert!(!engines[2].offscript_has_quick_compiler());
            let source = format!("// bootstrap cache process {}\nvar lazyRecoveryDynamic = true;\n{}",
                std::process::id(), fixtures.join("\n"));
            let lazy = crate::lazy::LazyOptions::default();
            let artifact = compile_program_lazy(&source, options, &lazy).unwrap();
            let owner = artifact.lazy_program.as_ref().unwrap();
            assert!(owner.functions() > 10, "exercise real deferred calls");
            let key = owner.key as i64;
            let full_name = lazy_bootstrap_cache_name(key, engines[0], Full).unwrap();
            assert_eq!(full_name, lazy_cache_name(key, Some(engines[0])).unwrap());
            let mut quick_names = HashSet::new();
            for engine in engines {
                // Quick settings are intentionally absent from Wasmtime's
                // compatibility hash; our requested-tier namespace adds them.
                assert_eq!(engine_hash(engine), engine_hash(engines[0]));
                assert_eq!(lazy_bootstrap_cache_name(key, engine, Full).unwrap(), full_name);
                let name = lazy_bootstrap_cache_name(key, engine, Quick).unwrap();
                assert_ne!(name, full_name);
                assert!(quick_names.insert(name));
                assert!(cached_lazy_module_with_tier(engine, &source, options, &lazy, Quick).is_none());
            }
            let full = cached_lazy_module_for_with_tier(engines[0], &artifact.wasm, &source, options, &lazy, Full).unwrap();
            let full_bytes = full.serialize().unwrap();
            // Publishing full native code must not satisfy any quick request.
            for engine in engines {
                assert!(cached_lazy_module_with_tier(engine, &source, options, &lazy, Quick).is_none());
            }
            let (id, wasm) = on_compiler_thread(|| {
                let runtime = runtime_metadata(Variant::Script, options)?;
                Ok((runtime.manifest.id.clone(), runtime_image(&runtime)?.bytes(runtime.manifest.wasm_check)?.as_ref().to_vec()))
            }).unwrap();
            let runtime_bytes = runtime_module(engines[0], Variant::Script, options, &id, || Ok(wasm)).unwrap().serialize().unwrap();
            let expected = b"lazy recovery closures ok\nlazy recovery protocol ok\nlazy recovery reflection ok\nlazy recovery fallback ok\n";
            for (engine, tier) in [(engines[0], Full), (engines[0], Quick), (engines[1], Quick), (engines[2], Quick)] {
                let compiled = if tier == Full { full.clone() } else {
                    cached_lazy_module_for_with_tier(engine, &artifact.wasm, &source, options, &lazy, tier).unwrap()
                };
                if tier == Quick && wasmtime::Engine::same(engine, engines[0]) {
                    assert_ne!(compiled.serialize().unwrap(), full_bytes, "quick must compile different native code");
                }
                // SAFETY: this runtime was serialized above by a compatible
                // engine; only quick compiler settings differ.
                let runtime = unsafe { wasmtime::Module::deserialize(engine, &runtime_bytes) }.unwrap();
                for visit in 0..2 {
                    let (module, recovered) = if visit == 0 { (compiled.clone(), owner.clone()) } else {
                        cached_lazy_module_with_tier(engine, &source, options, &lazy, tier).expect("native bootstrap hit")
                    };
                    assert!(std::sync::Arc::ptr_eq(owner, &recovered), "tier cannot replace descriptor identity");
                    let linker = crate::host::linker(engine).unwrap();
                    let mut store = wasmtime::Store::new(engine, crate::host::Host::default());
                    let (instance, unit) = instantiate(&mut store, &linker, &runtime, &module).unwrap();
                    assert!(std::sync::Arc::ptr_eq(owner, &crate::lazy::pinned(&mut store, &instance).unwrap().unwrap()));
                    crate::dynamic::enable(&mut store, instance, Variant::Script, options).unwrap();
                    let run = unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").unwrap();
                    assert_eq!(run.call(&mut store, ()).unwrap(), 0);
                    assert_eq!(store.data().stdout, expected);
                    let state = store.data().embedded.dynamic.as_ref().unwrap();
                    if visit != 0 {
                        assert!(state.lazy_native_hits > 0);
                        assert_eq!(state.lazy_translation_attempts, 0, "learned batches survive bootstrap tier/config");
                    }
                }
            }
        }
    }

    // Tier controls are process-stable OnceLocks. Exercise them in separate
    // child test processes rather than mutating the concurrent test environment.
    fn lazy_global_records_test_mode(test: &str, modes: &[&str]) -> Option<String> {
        const CHILD: &str = "OFFSCRIPT_LAZY_RECORDS_TEST_MODE";
        if let Ok(mode) = std::env::var(CHILD) {
            assert!(modes.contains(&mode.as_str()));
            assert_eq!(crate::lazy::full_tier(), mode == "full");
            assert_eq!(crate::lazy::LazyOptions::default().coalescing(), mode == "coalesced");
            return Some(mode);
        }
        for mode in modes {
            let status = std::process::Command::new(testing::executable())
                .args(["--exact", test, "--nocapture"])
                .env(CHILD, mode)
                .env("OFFSCRIPT_LAZY_TIER", if *mode == "full" { "full" } else { "quick" })
                .env("OFFSCRIPT_LAZY_COALESCE", if *mode == "coalesced" { "1" } else { "0" })
                .env_remove("OFFSCRIPT_LAZY_BATCH_BYTES")
                .env_remove("OFFSCRIPT_LAZY_MIN_BYTES")
                .env_remove("OFFSCRIPT_LAZY_EAGER")
                .status().unwrap();
            assert!(status.success(), "{test}: {mode}");
        }
        None
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn cached_descriptor_views_compile_and_native_replay() {
        const CHILD: &str = "OFFSCRIPT_DESCRIPTOR_VIEW_TEST_CHILD";
        const SOURCE: &str = "OFFSCRIPT_DESCRIPTOR_VIEW_TEST_SOURCE";
        if let Ok(stage) = std::env::var(CHILD) {
            let options = if std::env::var("OFFSCRIPT_DESCRIPTOR_VIEW_TEST_OPTIONS").unwrap() == "default" {
                crate::JavascriptOptions::default()
            } else { crate::JavascriptOptions::UNOPTIMIZED };
            let mut text = format!("// descriptor view test {}\n", std::env::var(SOURCE).unwrap());
            for i in 0..513 { text.push_str(&format!("function descriptorUnused{i}(n) {{ return n+{i}; }}\n")); }
            text.push_str("function descriptorOuter(seed) { return function descriptorInner(n) { 'use strict'; return seed+n; }; }\nvar makeDescriptor = descriptorOuter; var descriptorClosure = makeDescriptor(40);\nif (descriptorClosure(2) !== 42 || descriptorClosure(3) !== 43 || descriptorClosure.name !== 'descriptorInner' || descriptorClosure.length !== 1 || descriptorClosure.toString().indexOf('seed+n') < 0 || descriptorClosure === makeDescriptor(40)) throw new Error('descriptor semantics');\nprint('descriptor views ok');");
            text.push_str("var descriptorCaptured = (function(seed) { return function() { return seed; }; })(40); if (descriptorCaptured() !== 40) throw new Error('descriptor capture');");
            let source = crate::script_sources::register_owned(text);
            let lazy = crate::lazy::LazyOptions::default();
            assert!(lazy.coalescing(), "exercise policy-on large legacy fallback");
            let engine = testing::engine();
            let (module, program) = if stage == "populate" {
                let artifact = compile_program_lazy(&source, options, &lazy).unwrap();
                let program = artifact.lazy_program.unwrap();
                assert!(matches!(program.tables, crate::lazy::Tables::Owned(_)));
                let module = cached_lazy_module_for(engine, &artifact.wasm, &source, options, &lazy).unwrap();
                (module, program)
            } else {
                let pair = cached_lazy_module(engine, &source, options, &lazy).expect("actual cached bootstrap");
                assert!(matches!(pair.1.tables, crate::lazy::Tables::Encoded(_)), "fresh process must actually use Encoded");
                pair
            };
            assert!(program.functions() > 512 && !program.coalesced);
            assert!((0..program.functions()).any(|id| program.free(id as u32).iter().next().is_some()), "real captured free records");
            let weak = std::sync::Arc::downgrade(&program);
            let program_key = program.key;
            let linked = testing::linked(Variant::Script, options);
            let linker = crate::host::linker(engine).unwrap();
            let mut store = wasmtime::Store::new(engine, crate::host::Host::default());
            let (instance, unit) = instantiate(&mut store, &linker, &linked.module, &module).unwrap();
            assert!(std::sync::Arc::ptr_eq(&program, &crate::lazy::pinned(&mut store, &instance).unwrap().unwrap()));
            drop(program); // The runtime's root owns the backing before the first call.
            for number in 1..=300 {
                crate::lazy::register(crate::lazy::Program {
                    key: program_key.wrapping_add(number), scripts: Vec::new(),
                    tables: crate::lazy::Tables::Owned(crate::lazy::OwnedTables {
                        functions: Default::default(), free: Vec::new(), batches: Default::default(),
                    }), contexts: Default::default(), coalesced: false, tiered: false, input_identity: None, native_digest: Default::default(), source_lifetime: Default::default(),
                });
            }
            assert!(weak.upgrade().is_some(), "Store pin survives recent-cache eviction");
            crate::dynamic::enable(&mut store, instance, Variant::Script, options).unwrap();
            let run = unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").unwrap();
            assert_eq!(run.call(&mut store, ()).unwrap(), 0);
            assert_eq!(store.data().stdout, b"descriptor views ok\n");
            let state = store.data().offscript().dynamic.as_ref().unwrap();
            if stage == "replay" {
                assert!(state.lazy_native_hits > 0); assert_eq!(state.lazy_translation_attempts, 0);
            } else {
                assert_eq!(state.lazy_native_hits, 0); assert!(state.lazy_translation_attempts > 0);
            }
            eprintln!("descriptor-view real {stage}: functions={}, hits={}, attempts={}, optimized={}",
                weak.upgrade().unwrap().functions(), state.lazy_native_hits, state.lazy_translation_attempts, options.optimize_bindings);
            drop(store);
            assert!(weak.upgrade().is_none(), "Store drop releases evicted descriptor backing");
            return;
        }
        // Every child is a fresh process; no live Owned registry owner may hide
        // the cached representation. These are private test-only cache files.
        for variant in ["default", "unoptimized"] {
            let cache = std::env::temp_dir().join(format!("offscript-descriptor-views-{}-{variant}", std::process::id()));
            std::fs::create_dir(&cache).unwrap();
            for stage in ["populate", "replay", "miss"] {
                if stage == "miss" {
                    let mut removed = 0;
                    for file in std::fs::read_dir(cache.join("runtimes")).unwrap() {
                        let file = file.unwrap(); let name = file.file_name(); let name = name.to_string_lossy();
                        if name.contains("-B") && (name.ends_with(".cwasm") || name.ends_with(".link")) {
                            std::fs::remove_file(file.path()).unwrap(); removed += 1;
                        }
                    }
                    assert!(removed > 0, "force a real native-cache miss without removing descriptors/top/runtime");
                }
                let status = std::process::Command::new(testing::executable())
                    .args(["--exact", "units::tests::cached_descriptor_views_compile_and_native_replay", "--nocapture", "--test-threads=1"])
                    .env(CHILD, stage).env(SOURCE, format!("{}-{variant}", std::process::id()))
                    .env("OFFSCRIPT_DESCRIPTOR_VIEW_TEST_OPTIONS", variant)
                    .env("OFFSCRIPT_CACHE_DIR", &cache).env("OFFSCRIPT_LAZY_NATIVE_CACHE", "1")
                    .env("OFFSCRIPT_LAZY_COALESCE", "1").env("OFFSCRIPT_LAZY_BOOTSTRAP_TIER", "full")
                    .env_remove("OFFSCRIPT_LAZY").env_remove("OFFSCRIPT_LAZY_BATCH_BYTES")
                    .env_remove("OFFSCRIPT_LAZY_MIN_BYTES").env_remove("OFFSCRIPT_LAZY_EAGER")
                    .env_remove("OFFSCRIPT_LAZY_TIER").env_remove("OFFSCRIPT_TEST262_CACHE_DIR")
                    .env_remove("OFFSCRIPT_TEST262_CACHE_PARENT").env_remove("OFFSCRIPT_TEST262_CACHE_FAILURE")
                    .status().unwrap();
                assert!(status.success(), "{variant}/{stage}");
            }
            std::fs::remove_dir_all(cache).unwrap();
        }
    }

    #[test]
    fn lazy_global_records_track_inherited_names_and_emit_local_readers() {
        let Some(mode) = lazy_global_records_test_mode(
            "units::tests::lazy_global_records_track_inherited_names_and_emit_local_readers",
            &["quick", "full", "coalesced"],
        ) else { return; };
        let coalesced = mode == "coalesced";
        let full = mode != "quick";
        // The normal partition starts a new batch before the function after
        // reaching 64 KiB, so the first padded body must itself reach that bound.
        let padding = if coalesced { "p".repeat(65_536) } else { String::new() };
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions {
            optimize_call_arguments: false, ..crate::JavascriptOptions::default()
        }] {
            on_compiler_thread(|| {
                let runtime = runtime(Variant::Script, options)?;
                // Include the actual mutation fixture: direct eval anywhere
                // in its initial script would prevent global-name proof and
                // make a semantic-only lazy replay vacuous for this pass.
                let source = format!("{}\nfunction lazyRecordInherited(n) {{ /*{padding}*/ var value; for (var i = 0; i < n; i++) value = lazyRecordExternal; return value; }}\nfunction lazyRecordCold() {{ /*{padding}*/ return lazyRecordColdExternal; }}",
                    include_str!("../tests/js/lazy-global-records.js"));
                let artifact = runtime.compile_lazy_program(&[&source, "__fsDrain();"], &crate::lazy::LazyOptions::default())?;
                let program = artifact.lazy_program.context("deferred global body")?;
                assert!(program.functions() > 1);
                assert_eq!(program.batches(), 1);
                assert_eq!(program.coalesced, coalesced);
                assert_eq!(program.full_tier(), full);
                assert_eq!(&crate::lazy::encode(&program)[..8], if coalesced { b"FSLAZY02" } else { b"FSLAZY01" });
                let name = runtime.manifest.data_end + 64;
                let bytes: Vec<_> = "lazyRecordExternal".encode_utf16().flat_map(u16::to_le_bytes).collect();
                let request = crate::lazy::LazyRequest { call_feedback: Default::default(), param_feedback: Default::default(), compiled_call_targets: Default::default(), compiled_construct_targets: Default::default(),
                    id_base: 0,
                    batch: program.function_batch(0).unwrap(),
                    names_key: (program.key, 1),
                    late_names: Default::default(),
                    program,
                    names: std::sync::Arc::new(vec![(name, bytes.clone())]),
                    data_start: runtime.manifest.data_end + 512,
                    table_length: runtime.manifest.tables["$fs_js_code_table"].functions.len(),
                };
                let compiled = runtime.compile_lazy_for_cache(&request, true).map_err(|e| anyhow::anyhow!("{e:?}"))?;
                assert!(compiled.dependencies.contains(&(name, bytes)), "rewritten canonical key remains guarded");
                let mut imports = BTreeSet::new();
                let mut reader = None;
                let mut calls = Vec::new();
                let mut globals = BTreeSet::new();
                for payload in wasmparser::Parser::new(0).parse_all(&compiled.unit.wasm) {
                    match payload? {
                        wasmparser::Payload::ImportSection(section) => {
                            for import in section.into_imports() { imports.insert(import?.name.to_owned()); }
                        }
                        wasmparser::Payload::CodeSectionEntry(body) => {
                            use wasmparser::Operator;
                            let (mut previous, mut last) = (None, None);
                            for operator in body.get_operators_reader()? {
                                let operand = match operator? {
                                    Operator::I32Const { value } => Some(value as u32),
                                    Operator::GlobalGet { .. } => Some(u32::MAX),
                                    Operator::Call { function_index } => {
                                        if let (Some(key), Some(_slot)) = (previous, last) {
                                            calls.push((function_index, key));
                                        }
                                        None
                                    }
                                    _ => None,
                                };
                                previous = last;
                                last = operand;
                            }
                        }
                        wasmparser::Payload::CustomSection(section) => {
                            if let wasmparser::KnownCustom::Name(names) = section.as_known() {
                                for entry in names {
                                    match entry? {
                                        wasmparser::Name::Function(names) => {
                                            for name in names { let name = name?; if name.name == "fs_unit_binding_read" { reader = Some(name.index); } }
                                        }
                                        wasmparser::Name::Global(names) => {
                                            for name in names { globals.insert(name?.name.to_owned()); }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                assert_eq!(imports.contains("func/fs_binding_miss"), full);
                assert_eq!(imports.contains("global/fs_global_read_epoch"), full);
                assert_eq!(reader.is_some(), full);
                assert_eq!(globals.iter().any(|name| name.starts_with("gB")), full);

                let reads: BTreeSet<_> = calls.iter().filter(|(callee, _)| Some(*callee) == reader).map(|(_, key)| *key).collect();
                assert_eq!(reads.contains(&name), full, "the inherited name participates in full-tier caching");
                let key = |text: &str| {
                    let bytes: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
                    compiled.unit.names.iter().find(|(_, value)| value == &bytes).map(|(offset, _)| *offset)
                        .or_else(|| runtime.baseline().unwrap().module.data.iter().find(|(_, value)| value == &bytes).map(|(offset, _)| *offset as u32))
                        .expect("actual fixture's canonical key")
                };
                for text in ["Math", "lazyRecordProperty", "lazyRecordShadow"] {
                    assert_eq!(reads.contains(&key(text)), full, "actual {text} reader follows tier");
                }
                assert!(!reads.contains(&key("lazyRecordColdExternal")), "one-shot reads stay generic");
                let (helpers, bytes) = crate::global_records::reader_wasm_stats(&compiled.unit.wasm)?;
                assert_eq!(helpers, usize::from(full));
                assert_eq!(bytes > 0, full);
                assert!(!globals.iter().any(|name| name.starts_with("fs_global_record_")));
                Ok(())
            }).unwrap();
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn lazy_global_records_preserve_mutation_across_native_replays() {
        let Some(mode) = lazy_global_records_test_mode(
            "units::tests::lazy_global_records_preserve_mutation_across_native_replays",
            &["quick", "full"],
        ) else { return; };
        let full = mode == "full";
        let fixtures = [
            (include_str!("../tests/js/global-record-readers.js"), "global record readers ok\n"),
            (include_str!("../tests/js/global-record-writers.js"), "global record writers ok\n"),
            (include_str!("../tests/js/global-record-attributes.js"), "global record attributes ok\n"),
            (include_str!("../tests/js/global-record-mutation.js"), "global record mutation ok\n"),
            (include_str!("../tests/js/global-record-lexicals.js"), "global record lexicals ok\n"),
            (include_str!("../tests/js/lazy-global-records.js"), "lazy global records ok\n"),
        ];
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            for (fixture, expected) in fixtures {
                let source = format!("// deferred global records process {}\n{fixture}", std::process::id());
                let artifact = on_compiler_thread(|| runtime(Variant::Script, options)?.compile_lazy_program(
                    &[&source, "__fsDrain();"], &crate::lazy::LazyOptions::default(),
                )).unwrap();
                assert!(artifact.lazy_program.as_ref().unwrap().functions() > 0);
                assert_eq!(artifact.lazy_program.as_ref().unwrap().full_tier(), full);
                for visit in 0..3 {
                    let (mut store, _, result) = testing::start(options, &artifact.wasm, true);
                    assert_eq!(result.unwrap(), 0, "{options:?}, visit={visit}");
                    assert_eq!(store.data().stdout, expected.as_bytes());
                    let state = store.data().offscript().dynamic.as_ref().unwrap();
                    if visit == 0 {
                        assert!(state.lazy_translation_attempts > 0, "exercise cold body compilation");
                    } else {
                        assert!(state.lazy_native_hits > 0, "exercise native body replay in a new Store");
                        assert_eq!(state.lazy_translation_attempts, 0, "all learned bodies must hit");
                    }
                    if expected == "lazy global records ok\n" {
                        // Eval belongs to a separate script so it does not
                        // disable global-name proof in the initial bodies.
                        let script = r#"
lazyRecordCheck(lazyWriteShadow.toString() === 'function lazyWriteShadow(value) { lazyRecordShadow = value; }', 'source reflection');
lazyRecordCheck(lazyWriteShadow.prototype.constructor === lazyWriteShadow, 'function identity');
eval('let lazyRecordShadow = 90; lazyRecordCheck(lazyReadShadow() === 18, "eval lexical is local");');"#;
                        let unit = crate::dynamic::compile_script_unit(&mut store, script).unwrap();
                        let module = wasmtime::Module::new(testing::engine(), &unit.wasm).unwrap();
                        let entry = crate::dynamic::link_script_unit(&mut store, &unit, &module).unwrap();
                        entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
                        // Predeclaration changes the global epoch before this
                        // script runs. Previously cached readers/writers must
                        // respect TDZ, then the lexical value, in every Store.
                        let script = r#"
var lazyReadTdz = false, lazyWriteTdz = false;
try { lazyReadShadow(); } catch (error) { lazyReadTdz = error instanceof ReferenceError; }
try { lazyWriteShadow(99); } catch (error) { lazyWriteTdz = error instanceof ReferenceError; }
lazyRecordCheck(lazyReadTdz && lazyWriteTdz, 'later lexical TDZ');
let lazyRecordShadow = 31;
lazyRecordCheck(lazyReadShadow() === 31, 'later lexical read');
lazyWriteShadow(32);
lazyRecordCheck(lazyRecordShadow === 32 && globalThis.lazyRecordShadow === 18, 'later lexical write');
print('later lexical records ok');
"#;
                        let unit = crate::dynamic::compile_script_unit(&mut store, script).unwrap();
                        let module = wasmtime::Module::new(testing::engine(), &unit.wasm).unwrap();
                        let entry = crate::dynamic::link_script_unit(&mut store, &unit, &module).unwrap();
                        entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
                        assert_eq!(store.data().stdout, b"lazy global records ok\nlater lexical records ok\n");
                    }
                }
            }
        }
    }

    #[test]
    fn lazy_scalar_bodies_keep_property_sites() {
        on_compiler_thread(|| {
            let runtime = runtime(Variant::Script, crate::JavascriptOptions::default())?;
            let source = "function propertySites(object, value) { object.field = value; return object.field + object.method(); }";
            let artifact = runtime.compile_lazy_program(&[source, "__fsDrain();"], &crate::lazy::LazyOptions::default())?;
            let program = artifact.lazy_program.context("deferred property body")?;
            assert_eq!(program.functions(), 1);
            let request = crate::lazy::LazyRequest { call_feedback: Default::default(), param_feedback: Default::default(), compiled_call_targets: Default::default(), compiled_construct_targets: Default::default(),
                    id_base: 0,
                batch: program.function_batch(0).unwrap(),
                program,
                // This body has no outer free bindings. Let its own unit
                // place the property names after the runtime's data.
                names: Default::default(),
                names_key: (u64::MAX, 0),
                late_names: Default::default(),
                data_start: runtime.manifest.data_end,
                table_length: runtime.manifest.tables["$fs_js_code_table"].functions.len(),
            };
            let unit = runtime.compile_lazy(&request).map_err(|error| anyhow::anyhow!("{error:?}"))?;
            let mut imports = BTreeSet::new();
            for payload in wasmparser::Parser::new(0).parse_all(&unit.wasm) {
                if let wasmparser::Payload::ImportSection(section) = payload? {
                    for import in section.into_imports() {
                        imports.insert(import?.name.to_owned());
                    }
                }
            }
            assert!(imports.contains("table/fs_scalar_code_table"), "scalar lowering must run");
            // `object.field + ...` feeds an operator: its cached read is the
            // split one (src/element_reads.rs).
            for name in ["fs_property_split_at", "fs_read_method_at", "set_property_value_at"] {
                assert!(imports.contains(&format!("func/{name}")), "missing cached {name}");
            }
            for name in ["fs_read_named_property", "fs_get_call_property", "set_property_value"] {
                assert!(!imports.contains(&format!("func/{name}")), "uncached {name} survived scalar lowering");
            }
            Ok(())
        }).unwrap();
    }

    #[test]
    fn lazy_property_sites_preserve_mutation_and_invalidation() {
        let sources = [
            include_str!("../tests/js/property_site_caches.js"),
            include_str!("../tests/js/method-holder-sites.js"),
            include_str!("../tests/js/dictionary-inherited-mutations.js"),
            include_str!("../tests/js/property-site-hints.js"),
            include_str!("../tests/js/name-filter-dispersion.js"),
            include_str!("../tests/js/wave6-runtime-getters-apply-methods.js"),
        ];
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            for source in sources {
                let eager = on_compiler_thread(|| runtime(Variant::Script, options)?.compile(&[source, "__fsDrain();"], |_, _| {})).unwrap();
                let (store, _, result) = testing::start(options, &eager.wasm, true);
                assert_eq!(result.unwrap(), 0);
                let expected = store.data().stdout.clone();
                for batch_bytes in [64 * 1024, 1] {
                    let lazy = crate::lazy::LazyOptions { batch_bytes, ..Default::default() };
                    let artifact = on_compiler_thread(|| runtime(Variant::Script, options)?.compile_lazy_program(&[source, "__fsDrain();"], &lazy)).unwrap();
                    assert!(artifact.lazy_program.as_ref().unwrap().functions() > 0, "property cases must exercise deferred bodies");
                    let (store, _, result) = testing::start(options, &artifact.wasm, true);
                    assert_eq!(result.unwrap(), 0, "{options:?}, batch_bytes={batch_bytes}");
                    assert_eq!(store.data().stdout, expected, "{options:?}, batch_bytes={batch_bytes}");
                }
            }
        }
    }

    /// Every way to run forever meets an epoch check, although most of the
    /// runtime's functions have none (docs/epoch-checks.md).
    #[test]
    fn endless_scripts_are_interrupted() {
        const ENDLESS: &[&str] = &[
            "for (;;) {}",
            "var n = 0; while (true) n++;",
            "var n = 0; do { if (n++ % 3) continue; } while (n > 0);",
            "for (var i = 0; ; i++) for (var j = 0; j < 3; j++) ;",
            "a: for (;;) for (;;) continue a;",
            "var o = { x: 1 }; for (;;) { o.x = o.x + 1; o.y = String(o.x); }",
            "function f() { try { f(); } catch (e) {} } for (;;) f();",
            // Doubles at each level: stays below the call depth guard.
            "function f(n) { return n ? f(n - 1) + f(n - 1) : 1; } f(200);",
            "var f = (n) => n ? [0, 0].map(() => f(n - 1)) : 1; f(200);",
            "var f = (n) => n ? 'aa'.replace(/a/g, () => f(n - 1)) : 'b'; f(200);",
            "var f = (n) => n ? [3, 2, 1].sort(() => f(n - 1)).length : 1; f(200);",
            "var f = (n) => n ? f.call(null, n - 1) + f.apply(null, [n - 1]) : 1; f(200);",
            "var f = (n) => n ? f.bind(null, n - 1)() + Reflect.apply(f, null, [n - 1]) : 1; f(200);",
            "function o(n) { return { get x() { return n ? o(n - 1).x + o(n - 1).x : 1; } }; } o(200).x;",
            "function o(n) { return { toString() { return n ? '' + (`${o(n - 1)}` && `${o(n - 1)}`) : 'a'; } }; } '' + o(200);",
            "function p(n) { return new Proxy({}, { get() { return n ? p(n - 1).x + p(n - 1).x : 1; } }); } p(200).x;",
            "class A { constructor(n) { if (n) { new A(n - 1); new A(n - 1); } } } new A(200);",
            "var p = (n) => n ? JSON.stringify({ toJSON() { return p(n - 1) + p(n - 1); } }).length : 1; p(200);",
            "function* g() { for (;;) yield 1; } for (var x of g()) ;",
            "var it = { [Symbol.iterator]() { return { next() { return { done: false } } } } }; for (var x of it) ;",
            "var it = { [Symbol.iterator]() { return { next() { return { done: false } } } } }; Promise.all(it);",
            "function f() { Promise.resolve().then(f); } f();",
            "(async () => { for (;;) await 1; })();",
            "(async () => { for (;;) await { then(r) { r(); } }; })();",
            "/(a*)*b/.test('a'.repeat(64)); for (;;) /b/.test('aaa');",
            "var a = [1]; for (var x of a) a.push(x), a.shift(), a.unshift(x);",
            "var m = new Map([[0, 0]]); m.forEach((v, k) => { m.delete(k); m.set(k + 1, 0); });",
        ];
        let options = crate::JavascriptOptions::default();
        let mut config = crate::host::runtime_config();
        config.epoch_interruption(true).compiler_inlining(wasmtime::Inlining::No);
        let engine = wasmtime::Engine::new(&config).unwrap();
        let (id, wasm) = on_compiler_thread(|| {
            let runtime = runtime(Variant::Script, options)?;
            Ok((runtime.manifest.id.clone(), runtime.wasm.clone()))
        }).unwrap();
        let runtime = runtime_module(&engine, Variant::Script, options, &id, || Ok(wasm)).unwrap();
        let units = testing::units(Variant::Script, options, ENDLESS);
        let linker = crate::host::linker(&engine).unwrap();
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| while !done.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(5));
                engine.increment_epoch();
            });
            // Its panic must end the thread above as well.
            let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                for (source, unit) in ENDLESS.iter().zip(&units) {
                    let module = compile_native(&engine, unit).unwrap();
                    let mut store = wasmtime::Store::new(&engine, crate::host::Host::default());
                    store.set_epoch_deadline(1 << 20);
                    let (runtime, instance) = instantiate(&mut store, &linker, &runtime, &module).unwrap();
                    crate::dynamic::enable(&mut store, runtime, Variant::Script, options).unwrap();
                    crate::host::set_microtask_budget(&mut store, &runtime, 0).unwrap();
                    let run = instance.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").unwrap();
                    // A missing check would hang here.
                    store.set_epoch_deadline(20);
                    let error = run.call(&mut store, ()).expect_err(source);
                    assert_eq!(error.downcast_ref::<wasmtime::Trap>(), Some(&wasmtime::Trap::Interrupt), "{source}: {error:#}");
                }
            }));
            done.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Err(panic) = failed { std::panic::resume_unwind(panic); }
        });
    }

    /// A unit that takes a reference of a runtime function which it may only
    /// call gets one of its own (`reference_wrapper`).
    #[test]
    fn references_of_direct_only_functions_are_wrapped() {
        let (direct, wrapper) = reference_wrapper("$f", "(func $f (param i32) (param (ref null $T)) (result anyref))").unwrap();
        assert_eq!(direct, "(func $f$fs-direct-only (param i32) (param (ref null $T)) (result anyref))");
        assert_eq!(wrapper, "(func $f (param i32) (param (ref null $T)) (result anyref) local.get 0 local.get 1 return_call $f$fs-direct-only)\n");
        assert!(reference_wrapper("$f", "(func $g)").is_err());
    }

    /// A script's unit numbered like the unit of an earlier version
    /// (src/layout.rs) behaves exactly as the same script compiled on its
    /// own, across versions that insert code before everything, edit and
    /// remove functions, add strings and literals, and go back; and the
    /// functions that did not change keep their code-table indices.
    #[test]
    fn layout_units_follow_earlier_versions() {
        let first = r#"var lib = (function () {
  function add(a, b) { return a + b; }
  var mul = function (a, b) { return a * b; };
  var gone = function () { return "removed later"; };
  var table = [{ keyAa: 1, keyBb: "x" }, { keyAa: 2, keyBb: "y" }, { keyAa: 3, keyBb: "z" }, { keyAa: 4, keyBb: "w" }];
  var objs = [];
  for (var i = 0; i < 5; i++) objs.push({ key: "k" + i, value: add(i, mul(i, 2)) });
  function shout(s) { return s.toUpperCase() + "!"; }
  function maker() { return [function (a) { return a + 1; }, function (b) { return b * 2; }, function () { return "c"; }]; }
  return { add: add, mul: mul, objs: objs, table: table, shout: shout, gone: gone, maker: maker, label: "version one" };
})();
print([lib.add(2, 3), lib.maker().map(function (f) { return f(3); }).join(""), lib.mul(4, 5), lib.objs.map(function (o) { return o.key + "=" + o.value; }).join(","),
  lib.table.map(function (t) { return t.keyAa + t.keyBb; }).join(""), lib.shout("hey"), lib.label, lib.add.toString()].join(" | "));
"#;
        let second = r#"var lib = (function () {
  var inserted = function (x) { return { freshKeyQq: x, otherKeyQq: "a new string" }; };
  function add(a, b) { return a + b; }
  var mul = function (a, b) { return a * b; };
  var table = [{ keyAa: 1, keyBb: "x" }, { keyAa: 2, keyBb: "y" }, { keyAa: 3, keyBb: "z" }, { keyAa: 4, keyBb: "w" }];
  var objs = [];
  for (var i = 0; i < 5; i++) objs.push({ key: "k" + i, value: add(i, mul(i, 2)) });
  function shout(s) { return s.toUpperCase() + "!!"; }
  function maker() { return [function (a) { return a + 1; }, function (b) { return b * 2; }, function () { return "c"; }]; }
  return { add: add, mul: mul, objs: objs, table: table, shout: shout, inserted: inserted, maker: maker, label: "version two" };
})();
print([lib.add(2, 3), lib.maker().map(function (f) { return f(3); }).join(""), lib.mul(4, 5), lib.objs.map(function (o) { return o.key + "=" + o.value; }).join(","),
  lib.table.map(function (t) { return t.keyAa + t.keyBb; }).join(""), lib.shout("hey"), lib.label, lib.add.toString(),
  lib.inserted(7).freshKeyQq, lib.inserted(1).otherKeyQq].join(" | "));
"#;
        let run = |options, wasm: &[u8]| {
            let (store, _, code) = testing::start(options, wasm, false);
            let stdout = String::from_utf8(store.data().stdout.clone()).unwrap();
            assert!(code.is_ok_and(|code| code == 0), "unit failed: {stdout}");
            stdout
        };
        for options in [crate::JavascriptOptions::UNOPTIMIZED, Default::default()] {
            let mut previous: Option<crate::layout::LayoutRecord> = None;
            let mut records = Vec::new();
            // Cyclic property renames, also used by literal strings and
            // reflection, must only permute placement, never meaning.
            let renamed = second.replace("keyAa", "TEMP_KEY").replace("keyBb", "keyAa").replace("TEMP_KEY", "keyBb");
            for source in [first, second, renamed.as_str(), first] {
                crate::script_sources::register_unhashed(source);
                let (unit, record) = on_compiler_thread(|| {
                    let runtime = runtime(Variant::Script, options)?;
                    crate::layout::session(previous.clone(), || runtime.compile(&[source, "__fsDrain();"], |_, _| {}))
                })
                .unwrap();
                let plain = testing::units(Variant::Script, options, &[source]).remove(0);
                let expected = run(options, &plain);
                assert_eq!(run(options, &unit.wasm), expected, "{options:?}");
                // Lazy whole units canonicalize names before lowering and do
                // not follow eager memory placements. Reusing an eager record
                // must never overwrite that prefix with hinted literal data.
                let policy = crate::lazy::LazyOptions::default();
                let (lazy, _) = on_compiler_thread(|| {
                    let runtime = runtime(Variant::Script, options)?;
                    crate::layout::session(Some(record.clone()), ||
                        runtime.compile_lazy_program(&[source, "__fsDrain();"], &policy))
                }).unwrap();
                let (store, _, code) = testing::start(options, &lazy.wasm, true);
                let stdout = String::from_utf8(store.data().stdout.clone()).unwrap();
                assert!(code.is_ok_and(|code| code == 0), "lazy layout unit failed: {stdout}");
                assert_eq!(stdout, expected, "lazy follows eager record, {options:?}");
                previous = Some(crate::layout::LayoutRecord::decode(&record.encode().unwrap()).unwrap());
                records.push(record);
            }
            // `maker`, `add`, `mul` and others did not change: the
            // descriptors of the closures `maker` creates, and with function
            // tables their code-table indices, stay.
            let descriptors = |record: &crate::layout::LayoutRecord| -> HashMap<(crate::layout::Identity, u32), u32> {
                record.descriptors.iter().map(|(id, ordinal, address)| ((*id, *ordinal), *address)).collect()
            };
            let (one, two) = (descriptors(&records[0]), descriptors(&records[1]));
            let kept = one.iter().filter(|(key, address)| two.get(*key) == Some(*address)).count();
            assert!(kept >= 3, "{kept} of {} descriptors kept their addresses ({options:?})", one.len());
            let address = |record: &crate::layout::LayoutRecord, name: &str| {
                let bytes: Vec<_> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
                let key = tarnik_ast::data_hint_key(&bytes);
                record.strings.iter().find(|(k, _)| *k == key).unwrap().1
            };
            assert_eq!(address(&records[1], "keyAa"), address(&records[2], "keyBb"), "a cyclic rename follows its predecessor");
            assert_eq!(address(&records[1], "keyBb"), address(&records[2], "keyAa"));
            // A page of two scripts, the first updated.
            let mut previous: Option<crate::layout::LayoutRecord> = None;
            for library in [first, second] {
                let scripts = [library, "print(typeof lib.inserted);"];
                let (page, record) = on_compiler_thread(|| {
                    let runtime = runtime(Variant::Script, options)?;
                    crate::layout::session(previous.clone(), || runtime.compile_page(&scripts))
                })
                .unwrap();
                let plain = on_compiler_thread(|| runtime(Variant::Script, options)?.compile_page(&scripts)).unwrap();
                assert_eq!(run(options, &page.wasm), run(options, &plain.wasm), "page {options:?}");
                previous = Some(record);
            }
            if options.optimize_function_tables {
                let indices = |record: &crate::layout::LayoutRecord| -> HashMap<crate::layout::Identity, u32> { record.code.iter().copied().collect() };
                let (one, two) = (indices(&records[0]), indices(&records[1]));
                let kept = one.iter().filter(|(id, index)| two.get(*id) == Some(*index)).count();
                assert!(kept >= 3, "{kept} of {} functions kept their indices ({options:?})", one.len());
            }
        }
    }

    #[test]
    fn layout_unicode_function_sources() {
        let source = include_str!("../tests/js/oxc-layout-sources.js");
        let renamed = source.replace("keyBefore", "keyAfter");
        for options in [crate::JavascriptOptions::UNOPTIMIZED, Default::default()] {
            let mut previous = None;
            for source in [source, renamed.as_str(), source] {
                let (artifact, record) = on_compiler_thread(|| {
                    crate::layout::session(previous.clone(), || runtime(Variant::Script, options)?
                        .compile(&[source, "__fsDrain();"], |_, _| {}))
                }).unwrap();
                let (store, _, result) = testing::start(options, &artifact.wasm, false);
                assert_eq!(result.unwrap(), 0);
                assert_eq!(String::from_utf8(store.data().stdout.clone()).unwrap(),
                    include_str!("../tests/js/oxc-layout-sources.stdout"));
                assert!(!record.renames.functions.is_empty());
                previous = Some(record);
            }
        }
    }

    /// Compile each script as a unit against one runtime and run it in a
    /// fresh store; units must behave as the whole program would.
    fn run_units(options: crate::JavascriptOptions, scripts: &[&str]) -> Vec<String> {
        let units = testing::units(Variant::Script, options, scripts);
        units
            .iter()
            .enumerate()
            .map(|(index, wasm)| {
                assert!(wasm.len() < 100_000, "a unit excludes the runtime");
                // The last script runs as a host without a compiler would.
                let (store, _, code) = testing::start(options, wasm, index + 1 < units.len());
                let stdout = String::from_utf8(store.data().stdout.clone()).unwrap();
                assert!(code.is_ok_and(|code| code == 0), "unit failed: {stdout}");
                stdout
            })
            .collect()
    }

    /// Keys a script created at run time (JSON.parse, computed keys, a
    /// global property) become run-time names (fs_runtime_name), so a later
    /// dynamic unit that names them directly gets the same keys: reads,
    /// writes, `in`, descriptors, delete, prototypes, globals, `with`,
    /// spread and Proxy targets, without duplicate keys. Inline page scripts
    /// reading a JSON-created config were refused before. (The bug lane's
    /// acceptance test, branch agent/realworld-bugs-late-names.)
    #[test]
    fn dynamic_units_find_keys_maps_created_at_run_time() {
        let script = r#"// Run-time keys: JSON.parse, computed keys, split, global properties.
var config = JSON.parse('{"apiKeyZz": 7, "nested": {"flagQq": true, "listWw": [1, 2]}, "dropMe": 1, "order1": "a"}');
var counts = {}; "alphaX betaX gammaX".split(" ").forEach(function (w, i) { counts[w + "Zz"] = i; });
var proto = JSON.parse('{"protoKeyZz": "inherited", "methodZz": null}');
proto.methodZz = function () { return "called " + this.selfZz; };
var child = Object.create(proto); child["self" + "Zz"] = "child";
globalThis["glob" + "Zz"] = 5;
var accessor = {}; Object.defineProperty(accessor, "get" + "Zz", { get: function () { return "got"; }, enumerable: true, configurable: true });
var target = JSON.parse('{"proxiedZz": 3}');
var src = "var out = [];\nfunction add(label, value) { out.push(label + \"=\" + (typeof value === \"object\" && value !== null ? JSON.stringify(value) : String(value))); }\nadd(\"read\", config.apiKeyZz);\nadd(\"nested\", config.nested.flagQq + \",\" + config.nested.listWw.length);\nconfig.apiKeyZz = 8;\nadd(\"write\", config.apiKeyZz + \" \" + Object.keys(config).join(\"|\"));\nadd(\"computed\", config[\"apiKey\" + \"Zz\"]);\nadd(\"in\", (\"apiKeyZz\" in config) + \" \" + config.hasOwnProperty(\"apiKeyZz\") + \" \" + Object.prototype.hasOwnProperty.call(config, \"apiKey\" + \"Zz\"));\nadd(\"descriptor\", Object.getOwnPropertyDescriptor(config, \"apiKeyZz\"));\nadd(\"delete\", (delete config.dropMe) + \" \" + (\"dropMe\" in config) + \" \" + Object.keys(config).join(\"|\"));\nconfig.newKeyZz = 1;\nadd(\"json\", JSON.stringify(config));\nadd(\"counts\", counts.alphaXZz + counts.betaXZz + counts.gammaXZz);\ncounts.betaXZz += 10;\nadd(\"counts2\", JSON.stringify(counts));\nadd(\"proto\", child.protoKeyZz + \" \" + child.methodZz() + \" \" + (\"protoKeyZz\" in child) + \" \" + child.hasOwnProperty(\"protoKeyZz\"));\nadd(\"global\", globZz + \" \" + typeof globZz + \" \" + globalThis.globZz);\nglobZz = 6;\nadd(\"global2\", globZz + \" \" + globalThis[\"glob\" + \"Zz\"]);\nadd(\"accessor\", accessor.getZz);\nvar { apiKeyZz, order1 } = config;\nadd(\"destructure\", apiKeyZz + order1);\nadd(\"assign\", Object.assign({}, config).apiKeyZz);\nadd(\"spread\", ({ ...config }).apiKeyZz);\nadd(\"optional\", config?.nested?.flagQq);\nwith (config) { add(\"with\", apiKeyZz); }\nvar p = new Proxy(target, {}); add(\"proxy\", p.proxiedZz);\np.proxiedZz = 4; add(\"proxy2\", target.proxiedZz + \" \" + Object.keys(target).join());\nObject.defineProperty(config, \"apiKeyZz\", { value: 9, writable: false });\nadd(\"define\", config.apiKeyZz + \" \" + Object.getOwnPropertyDescriptor(config, \"apiKeyZz\").writable);\nvar fresh = { apiKeyZz: 1 }; fresh.flagQq = 2; add(\"fresh\", JSON.stringify(fresh));\nvar parsedAgain = JSON.parse('{\"apiKeyZz\": 11}'); add(\"parsedAgain\", parsedAgain.apiKeyZz + \" \" + Object.keys(parsedAgain));\nvar keys = []; for (var k in config) keys.push(k); add(\"forin\", keys.join(\"|\"));\nprint(out.join(\"\\n\"));\n";
(0, eval)(src);
"#;
        for options in [crate::JavascriptOptions::UNOPTIMIZED, Default::default()] {
            let outputs = run_units(options, &[script, "print(1);"]);
            assert_eq!(outputs[0], "read=7\nnested=true,2\nwrite=8 apiKeyZz|nested|dropMe|order1\ncomputed=8\nin=true true true\ndescriptor={\"value\":8,\"writable\":true,\"enumerable\":true,\"configurable\":true}\ndelete=true false apiKeyZz|nested|order1\njson={\"apiKeyZz\":8,\"nested\":{\"flagQq\":true,\"listWw\":[1,2]},\"order1\":\"a\",\"newKeyZz\":1}\ncounts=3\ncounts2={\"alphaXZz\":0,\"betaXZz\":11,\"gammaXZz\":2}\nproto=inherited called child true false\nglobal=5 number 5\nglobal2=6 6\naccessor=got\ndestructure=8a\nassign=8\nspread=8\noptional=true\nwith=8\nproxy=3\nproxy2=4 proxiedZz\ndefine=9 false\nfresh={\"apiKeyZz\":1,\"flagQq\":2}\nparsedAgain=11 apiKeyZz\nforin=apiKeyZz|nested|order1|newKeyZz\n", "{options:?}");
        }
    }

    /// Run-time names: keys that look like numbers
    /// keep array-index order; a parse's key cache meets a key registered
    /// since; keys past the budget (16,384 names) and longer than 64 units
    /// stay map-local beside registered ones without duplicate keys; and
    /// eval code names a run-time name, while one naming a key that stayed
    /// map-local finds its existing dictionary entry.
    #[test]
    fn runtime_names_order_budget_and_later_units() {
        let script = r#"function show() { print(Array.prototype.join.call(arguments, ' ')); }
var o = {}; o['b'] = 1; o[String(10)] = 2; o['2'] = 3; o['x' + 1] = 4; o['4294967295'] = 5; o['01'] = 6;
show(Object.keys(o).join());
var j = JSON.parse('{"b":1,"10":2,"2":3,"4294967294":4,"-1":5,"1.5":6}');
show(Object.keys(j).join(), JSON.stringify(j));
var key = function (prefix, i) { return prefix + i; };
var first = JSON.parse('{"cacheQq": 1}');
var other = {}; other[key('cache', 'Rr')] = 2;
var second = JSON.parse('{"cacheRr": 3, "cacheQq": 4}');
show(first[key('cache', 'Qq')], other[key('cache', 'Rr')], second[key('cache', 'Rr')], Object.keys(second).join());
var big = {}, many = [];
for (var i = 0; i < 20000; i++) { big[key('n', i)] = i; var m = {}; m[key('m', i)] = i; many.push(m); }
var long = 'L'.repeat(70); big[long] = 'long';
var sum = 0;
for (var i = 0; i < 20000; i++) sum += big[key('n', i)] + many[i][key('m', i)];
show(Object.keys(big).length, sum, big[long], key('n', 19999) in big, Object.keys(many[19999]).join());
delete big[key('n', 19999)]; delete big[key('n', 5)];
show(Object.keys(big).length, key('n', 19999) in big, key('n', 5) in big, big[key('n', 6)], big[key('n', 19998)]);
(0, eval)('show(big.n7, many[3].m3, second.cacheRr, other.cacheRr, big[long], JSON.stringify(Object.keys(big).slice(0, 2)))');
show((0, eval)('big.n19997'));
"#;
        for options in [crate::JavascriptOptions::UNOPTIMIZED, crate::JavascriptOptions::default()] {
            let outputs = run_units(options, &[script, "print(1);"]);
            assert_eq!(
                outputs[0],
                "2,10,b,x1,4294967295,01\n\
                 2,10,4294967294,b,-1,1.5 {\"2\":3,\"10\":2,\"4294967294\":4,\"b\":1,\"-1\":5,\"1.5\":6}\n\
                 1 2 3 cacheRr,cacheQq\n\
                 20001 399980000 long true m19999\n\
                 19999 false false 6 19998\n\
                 7 3 3 2 long [\"n0\",\"n1\"]\n\
                 19997\n",
                "{options:?}"
            );
        }
    }

    /// Everything of a baseline that forking a unit reads.
    fn baseline_state(translator: &WasmTranslator) -> String {
        let module = &translator.module;
        let mut text = String::new();
        for function in module.all_functions() {
            let _ = writeln!(
                text,
                "{} {:?} {:?} {:?} {:?} {:?}",
                function.name,
                function.params,
                function.results,
                function.locals,
                function.locals_counters,
                function.body.borrow()
            );
        }
        for definition in &module.types {
            text.push_str(&definition.to_string());
        }
        let mut globals: Vec<_> = module.globals.values().map(|global| format!("{global:?}")).collect();
        globals.sort();
        let mut offsets: Vec<_> = module.data_offsets.iter().collect();
        offsets.sort();
        let mut memories: Vec<_> = module.memories.iter().collect();
        memories.sort();
        let mut counters: Vec<_> = translator.function_name_counters.iter().collect();
        counters.sort();
        let _ = write!(
            text,
            "{globals:?} {:?} {:?} {:?} {} {offsets:?} {memories:?} {:?} {:?} {} {counters:?} {:?} {}",
            module.imports,
            module.tags,
            module.data,
            module.data_offset,
            module.exports,
            module.function_tables,
            module.growable_tables,
            translator.functions,
            translator.tagged_template_source,
        );
        text
    }

    #[test]
    fn data_only_units_leave_native_runtime_view_cold() {
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let (tiered, native) = on_compiler_thread(|| {
                let shared = runtime(Variant::Script, options)?;
                // A fresh view, as on a warm-cache process's first request.
                let runtime = Runtime {
                    variant: shared.variant, options, wasm: shared.wasm.clone(),
                    manifest: shared.manifest.clone(), fingerprint: shared.fingerprint.clone(),
                    baseline: Default::default(), release_after_native_view: Default::default(), shared_baseline: Default::default(),
                    baseline_globals: Default::default(), lookups: Default::default(),
                };
                let source = "function memoryView(a) { return a + 2; } print(memoryView(40)); print(memoryView.toString().includes('return a + 2'));";
                let tiered = runtime.compile_lazy_program(&[source, "__fsDrain();"], &crate::lazy::LazyOptions {
                    tier_threshold: Some(u32::MAX), batch_bytes: 1, ..Default::default()
                })?;
                assert!(runtime.baseline.get().is_none());
                assert!(runtime.shared_baseline.get().is_none());
                runtime.release_preparation_memory(|| true);
                assert!(runtime.baseline.get().is_none());
                assert!(runtime.release_after_native_view.get().is_some());
                let native = runtime.compile(&[source, "__fsDrain();"], |_, _| {})?;
                assert!(runtime.baseline.get().is_some());
                assert!(runtime.release_after_native_view.get().is_none());
                let names = runtime.names()?;
                for (bytes, offset) in names.iter() {
                    assert_eq!(runtime.baseline()?.module.data_offset_of(bytes), Some(*offset));
                }
                Ok((tiered, native))
            }).unwrap();
            for artifact in [tiered, native] {
                let (store, _, result) = testing::start(options, &artifact.wasm, true);
                assert_eq!(result.unwrap(), 0);
                assert_eq!(store.data().stdout, b"42\ntrue\n");
            }
        }
    }

    /// The fingerprint is FNV-1a of the text the helpers print, without
    /// building it.
    #[test]
    fn fingerprint_hashes_the_text_it_describes() {
        on_compiler_thread(|| {
            let runtime = runtime(Variant::Script, Default::default())?;
            let module = &runtime.baseline().unwrap().module;
            let mut text = format!("tier0-abi-{VERSION}\0");
            for function in module.all_functions() {
                text.push_str(&function_import(function));
            }
            let mut globals: Vec<_> = module.globals.values().collect();
            globals.sort_by(|a, b| a.name.cmp(&b.name));
            for global in globals {
                text.push_str(&global_text(global));
            }
            for definition in &module.types {
                text.push_str(&type_text(definition));
            }
            let mut hash = fnv(text.as_bytes());
            for (offset, bytes) in &module.data {
                hash = fnv(&[hash.to_le_bytes().as_slice(), &offset.to_le_bytes(), bytes].concat());
            }
            assert_eq!(fingerprint(module), format!("{hash:016x}"));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn metadata_runtime_preserves_public_wasm_in_both_request_orders() {
        for public_first in [false, true] {
            std::thread::spawn(move || crate::target::on_compiler_thread("runtime-images", |_| {
                let options = crate::JavascriptOptions::default();
                let (public, metadata) = if public_first {
                    let public = runtime(Variant::Script, options)?;
                    let metadata = runtime_metadata(Variant::Script, options)?;
                    assert!(std::rc::Rc::ptr_eq(&public, &metadata));
                    (public, metadata)
                } else {
                    let metadata = runtime_metadata(Variant::Script, options)?;
                    (runtime(Variant::Script, options)?, metadata)
                };
                assert!(!public.wasm.is_empty());
                assert_eq!(metadata.wasm.is_empty(), !public_first);
                assert_eq!(wasm_check(&public.wasm), public.manifest.wasm_check);
                assert!(std::sync::Arc::ptr_eq(&public.manifest, &metadata.manifest));
                assert!(std::sync::Arc::ptr_eq(&public.lookups, &metadata.lookups));
                let source = "function imageTest(x) { return x + 1; } print(imageTest(41));";
                let lazy = crate::lazy::LazyOptions { tier_threshold: Some(u32::MAX), ..Default::default() };
                assert_eq!(public.compile_lazy_program(&[source], &lazy)?.wasm,
                    metadata.compile_lazy_program(&[source], &lazy)?.wasm);
                Ok(())
            })).join().unwrap().unwrap();
        }
    }

    #[test]
    fn runtime_metadata_is_portable_and_forks_are_isolated() {
        fn portable<T: Send + Sync>() {}
        portable::<RuntimeBaseline>();
        let mut keys = WatModule::new();
        let original_key = keys.add_function(tarnik_ast::WatFunction::new("stable"));
        keys.freeze_functions();
        assert_eq!(keys.get_function_by_key_unchecked(original_key).name, "stable");
        let new_key = keys.add_function(tarnik_ast::WatFunction::new("new"));
        assert_ne!(original_key, new_key);
        assert_eq!(keys.get_function_by_key_unchecked(new_key).name, "new");
        on_compiler_thread(|| {
            let runtime = runtime(Variant::Script, Default::default())?;
            let metadata = std::sync::Arc::new(RuntimeBaseline::new(runtime.baseline().unwrap()));
            let original = baseline_state(runtime.baseline().unwrap());
            let manifest = runtime.manifest.clone();
            let lookups = runtime.lookups.clone();
            let restored = std::thread::spawn(move || {
                crate::target::on_compiler_thread("metadata-restore", |_| {
                    let shared = super::runtime(Variant::Script, Default::default())?;
                    assert!(std::sync::Arc::ptr_eq(&lookups, &shared.lookups));
                    Ok(baseline_state(&metadata.restore(Variant::Script, Default::default(), &manifest)))
                })
            }).join().unwrap()?;
            assert_eq!(original, restored);
            let mut unit = runtime.baseline().unwrap().fork_unit(Interner::default());
            assert!(unit.module.data.is_empty(), "runtime segments stay shared, never writable unit data");
            assert!(std::ptr::eq(unit.module.all_data().next().unwrap(), runtime.baseline().unwrap().module.data.first().unwrap()));
            let count = runtime.baseline().unwrap().module.data.len();
            unit.module.add_raw_data(vec![1, 2, 3]);
            assert_eq!(unit.module.all_data().count(), count + 1);
            let name = runtime.baseline().unwrap().module.all_functions()[0].name.clone();
            // A unit override and a same-name definition must leave the next
            // script's runtime view unchanged, including index/order metadata.
            unit.module.get_function_mut(&name).unwrap().set_body(vec![W::Nop]);
            unit.module.add_function(tarnik_ast::WatFunction::new(name.clone()));
            assert!(!unit.module.is_frozen(&name));
            unit.module.retain_defined_functions(|f| f.name != name);
            assert!(unit.module.is_frozen(&name));
            let global = runtime.baseline().unwrap().module.globals.keys().next().unwrap().clone();
            unit.module.globals.get_mut(&global).unwrap().init.clear();
            assert_eq!(original, baseline_state(runtime.baseline().unwrap()));
            Ok(())
        }).unwrap();
    }

    #[test]
    fn baseline_regenerates_the_bodies_it_needs() {
        on_compiler_thread(|| {
            for (variant, options) in [
                (Variant::Script, crate::JavascriptOptions::default()),
                (Variant::Script, crate::JavascriptOptions::UNOPTIMIZED),
                (Variant::Test262, crate::JavascriptOptions::default()),
                (Variant::Browser, crate::JavascriptOptions::default()),
            ] {
                let manifest = &runtime(variant, options)?.manifest;
                let full = unit_baseline_from(jawsm::wasm::generate_module(), variant, options, manifest)?;
                let filtered = unit_baseline(variant, options, manifest)?;
                let full_state = baseline_state(&full);
                let filtered_state = baseline_state(&filtered);
                if full_state != filtered_state {
                    for (left, right) in full_state.lines().zip(filtered_state.lines()) {
                        if left != right { eprintln!("baseline first difference:\nfull: {left}\nfiltered: {right}"); break; }
                    }
                }
                assert!(
                    full_state == filtered_state,
                    "{variant:?}: the installers read a body that INSTALL_BODIES does not keep"
                );
            }
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn runtimes_do_not_depend_on_source_embedding() {
        // `test262 compile` embeds source text and `test262 run` does not;
        // when the run process rebuilds the runtime after a cache miss, the
        // unit's runtime id must still match.
        let build = || {
            Runtime::build(Variant::Test262, Default::default())
                .map(|runtime| (runtime.manifest.id.clone(), runtime.wasm.clone()))
        };
        let (embedded, plain) = on_compiler_thread(|| {
            crate::script_sources::set_embedding(true);
            let embedded = build();
            crate::script_sources::set_embedding(false);
            Ok((embedded?, build()?))
        })
        .unwrap();
        assert_eq!(embedded.0, plain.0);
        assert!(embedded.1 == plain.1);
    }

    /// Dynamic units with large data (names, strings and literal texts:
    /// up to three times their source's bytes) link it once, and later units
    /// see what they created.
    #[test]
    fn large_dynamic_units_link_their_data() {
        let script = r#"var parts = [];
for (var i = 0; i < 5000; i++) parts.push("k" + i + ":" + i);
var o = (0, eval)("({" + parts.join(",") + "})");
var sum = 0;
for (var i = 0; i < 5000; i++) sum += o["k" + i];
print(sum);
print(Object.keys(o).length + " " + Object.keys(o)[4999]);
var read = (0, eval)("(function (n) { return o['k' + n] + o['k' + 0]; })");
print(read(4999));
var strings = [];
for (var i = 0; i < 3000; i++) strings.push("'value " + i + "'");
var values = (0, eval)("[" + strings.join(",") + "]");
print(values[0] + " " + values[1500] + " " + values[2999] + " " + values.length);
var text = (0, eval)('"' + "x".repeat(100000) + '\\u00e9"');
print(text.length + " " + text.charCodeAt(100000));
print(eval("var local = read(10); local * 2"));"#;
        let outputs = run_units(Default::default(), &[script, "print(1);"]);
        assert_eq!(outputs[0], "12497500\n5000 k4999\n4999\nvalue 0 value 1500 value 2999 3000\n100001 233\n20\n");
    }

    /// A unit with enough functions to encode them in parallel against a
    /// frozen interface (`encode::streaming`) and enough instructions to
    /// free its compiler trees as it goes (`RELEASE_INSTRUCTIONS`). Its
    /// property reads use lookup helpers whose raw text has blocks with
    /// parameters, which need function types the interface must declare.
    /// TypeScript's compiler failed to compile as a unit this way.
    #[test]
    fn large_units_stream_multi_value_block_types() {
        let reads = (0..48).map(|index| format!("o.x{}", index % 8)).collect::<Vec<_>>().join(" + ");
        let mut script = String::new();
        for index in 0..4100 {
            let _ = writeln!(script, "function f{index}(o) {{ return {reads}; }}");
        }
        script.push_str("var o = {x0: 0, x1: 1, x2: 2, x3: 3, x4: 4, x5: 5, x6: 6, x7: 7};\nprint(f0(o) + f4099(o));\n");
        let wasm = on_compiler_thread(|| {
            crate::parallel::with_threads(4, || {
                let runtime = runtime(Variant::Script, Default::default())?;
                Ok(runtime.compile(&[&script, "__fsDrain();"], |_, _| {})?.wasm)
            })
        })
        .expect("a large unit with multi-value block types compiles");
        let (store, _, code) = testing::start(Default::default(), &wasm, false);
        let stdout = String::from_utf8(store.data().stdout.clone()).unwrap();
        assert!(code.is_ok_and(|code| code == 0), "unit failed: {stdout}");
        assert_eq!(stdout, "336\n");
    }

    #[test]
    fn small_quick_module_cache_replays_and_separates_settings() {
        let mut names = std::collections::HashSet::new();
        for settings in [
            Some((wasmtime::OptLevel::None, wasmtime::RegallocAlgorithm::Backtracking)),
            Some((wasmtime::OptLevel::Speed, wasmtime::RegallocAlgorithm::Backtracking)),
            None,
        ] {
            let mut config = crate::runtime_config();
            config.offscript_quick_compiler(settings);
            let engine = wasmtime::Engine::new(&config).unwrap();
            // Unique to this test process, without altering executable code.
            let wasm = wat::parse_str(format!(
                "(module (@custom \"cache-test\" \"{}\") (func (export \"value\") (export \"wasi:cli/run@0.2.1#run\") (result i32) i32.const 42))",
                std::process::id()
            )).unwrap();
            let name = quick_module_cache_name(&engine, &wasm).unwrap();
            assert!(names.insert(name.clone()), "quick settings distinguish cache keys");
            let files = FileStore::open().expect("private native cache");
            quick_module(&engine, &wasm).unwrap();
            assert!(map_native(&engine, &files, &name).is_none(), "uncached API keeps native bodies off disk");
            let compiled = script_module(&engine, &wasm, false).unwrap();
            assert!(map_native(&engine, &files, &name).is_some(), "published native artifact");
            // A new Engine has its own type registry and no compiler contexts.
            let fresh = wasmtime::Engine::new(&config).unwrap();
            assert_eq!(quick_module_cache_name(&fresh, &wasm).unwrap(), name);
            let replayed = script_module(&fresh, &wasm, false).unwrap();
            let mut store = wasmtime::Store::new(&fresh, ());
            let instance = wasmtime::Instance::new(&mut store, &replayed, &[]).unwrap();
            assert_eq!(instance.get_typed_func::<(), i32>(&mut store, "value").unwrap().call(&mut store, ()).unwrap(), 42);
            assert_eq!(compiled.serialize().unwrap(), replayed.serialize().unwrap());
            // Failed deserialization must compile and replace the bad entry.
            files.write(&name, b"invalid native artifact").unwrap();
            assert!(map_native(&fresh, &files, &name).is_none());
            script_module(&fresh, &wasm, false).unwrap();
            assert!(map_native(&fresh, &files, &name).is_some());
            let other = wat::parse_str("(module)").unwrap();
            assert_ne!(quick_module_cache_name(&fresh, &other).unwrap(), name);
            assert!(!small_quick_bootstrap(&other));
            assert!(small_quick_bootstrap(&wasm));
            let mut large = wasm.clone();
            large.resize((64 << 10) + 1, 0);
            assert!(!small_quick_bootstrap(&large));
        }
    }

    #[test]
    fn artifact_module_names_preserve_atoms_and_owner() {
        use wasmtime_environ::{StringPool, prelude::TryClone};
        let mut pool = StringPool::new();
        let names = ["", "export", "é𝄞", "nul\0name"];
        let atoms: Vec<_> = names.iter().map(|name| pool.insert(name).unwrap()).collect();
        let wire = postcard::to_allocvec(&pool).unwrap();
        let bytes = std::sync::Arc::new(pool.artifact_bytes().unwrap());
        let weak = std::sync::Arc::downgrade(&bytes);
        // SAFETY: the Vec is immutable and retained by the supplied Arc.
        let mut mapped = StringPool::new();
        unsafe { mapped.use_artifact(&bytes, bytes.clone()) }.unwrap();
        for (&atom, &name) in atoms.iter().zip(&names) {
            assert_eq!(&mapped[atom], name);
            assert_eq!(mapped.get_atom(name), Some(atom));
            let ptr = mapped[atom].as_ptr() as usize;
            assert!((bytes.as_ptr() as usize..=bytes.as_ptr() as usize + bytes.len()).contains(&ptr));
        }
        assert_eq!(postcard::to_allocvec(&mapped).unwrap(), wire);
        // Freshly compiled pools retain their already-built hash index.
        unsafe { pool.use_artifact(&bytes, bytes.clone()) }.unwrap();
        assert_eq!(postcard::to_allocvec(&pool).unwrap(), wire);
        drop(pool);
        let cloned = mapped.try_clone().unwrap();
        mapped.insert("later").unwrap();
        // Force hash-table growth to rehash names in both storage representations.
        for i in 0..64 { mapped.insert(&format!("appended-{i}")).unwrap(); }
        for (&atom, &name) in atoms.iter().zip(&names) {
            assert_eq!(mapped.get_atom(name), Some(atom));
            assert_eq!(&mapped[atom], name);
        }
        assert!(cloned.get_atom("later").is_none());
        let extended = mapped.try_clone().unwrap();
        assert!(extended.get_atom("appended-63").is_some());
        drop(extended);
        drop(mapped);
        drop(bytes);
        assert!(weak.upgrade().is_some());
        assert_eq!(postcard::to_allocvec(&cloned).unwrap(), wire);
        drop(cloned);
        assert!(weak.upgrade().is_none(), "the pool releases its artifact owner");
        for data in [
            vec![], vec![1, 0, 0, 0],
            vec![1, 0, 0, 0, 1, 0, 0, 0, 0xff],
            vec![2, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 0xc3, 0xa9],
            vec![1, 0, 0, 0, 0, 0, 0, 0, b'x'],
            vec![2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ] {
            let owner = std::sync::Arc::new(data);
            // SAFETY: immutable storage has an independent retained owner.
            assert!(unsafe { StringPool::new().use_artifact(&owner, owner.clone()) }.is_err());
        }
        let empty = std::sync::Arc::new(StringPool::new().artifact_bytes().unwrap());
        // SAFETY: immutable storage has an independent retained owner.
        let mut empty_pool = StringPool::new();
        unsafe { empty_pool.use_artifact(&empty, empty.clone()) }.unwrap();
        assert_eq!(empty_pool.len(), 0);
    }

    #[test]
    fn mapped_function_locations_preserve_lookup_and_owner() {
        use wasmtime_environ::{
            CompiledFunctionsTable, CompiledFunctionsTableBuilder, DefinedFuncIndex,
            FilePos, FuncKey, FunctionLoc, StaticModuleIndex,
        };
        let key = |i| FuncKey::DefinedWasmFunction(
            StaticModuleIndex::from_u32(0), DefinedFuncIndex::from_u32(i),
        );
        let sparse = |i| FuncKey::ArrayToWasmTrampoline(
            StaticModuleIndex::from_u32(0), DefinedFuncIndex::from_u32(i),
        );
        // Functions in the order of their keys, and hot ones first.
        for starts in [[0, 20, 40, 60], [60, 0, 20, 40]] {
            let mut builder = CompiledFunctionsTableBuilder::new();
            for (at, function, source) in [
                (0, key(0), FilePos::new(11)), (1, key(3), FilePos::new(22)),
                (2, sparse(2), FilePos::none()), (3, sparse(7), FilePos::none()),
            ] {
                builder.push_func(function, FunctionLoc { start: starts[at], length: 10 }, source);
            }
            let mut table = builder.finish();
            assert_eq!(table.text_order().is_empty(), starts.is_sorted());
            let serialized = postcard::to_allocvec(&table).unwrap();
            let owner = std::sync::Arc::new((table.function_locations().to_vec(), table.text_order().to_vec()));
            let weak = std::sync::Arc::downgrade(&owner);
            // SAFETY: the retained Arc owns these immutable allocations.
            unsafe { table.set_mapped_function_locations(&owner.0, &owner.1, owner.clone()) };
            drop(owner);
            assert!(weak.upgrade().is_some());
            assert_eq!(postcard::to_allocvec(&table).unwrap(), serialized);
            let owned: CompiledFunctionsTable = postcard::from_bytes(&serialized).unwrap();
            for i in 0..10 {
                for k in [key(i), sparse(i)] {
                    assert_eq!(table.func_loc(k), owned.func_loc(k));
                    assert_eq!(table.src_loc(k), owned.src_loc(k));
                }
            }
            for offset in 0..80 {
                assert_eq!(table.func_by_text_offset(offset), owned.func_by_text_offset(offset));
            }
            assert_eq!(table.func_by_text_offset(starts[0]), Some(key(0)));
            drop(table);
            assert!(weak.upgrade().is_none(), "the table releases its artifact owner");
        }
    }

    /// A unit compiled by the engine's quick compiler (`quick_module`, as
    /// inline scripts and `eval` code are) is other native code than the
    /// engine's own, deserializes in the same engine and runs like it.
    #[test]
    fn quick_units_link_serialize_and_run() {
        let engine = testing::engine();
        assert!(engine.offscript_has_quick_compiler());
        let unit = testing::unit("function f(n) { var t = 0; for (var i = 0; i < n; i++) t += i * 2; return t; } print(f(10));");
        let full = wasmtime::Module::new(engine, &unit).unwrap().serialize().unwrap();
        let quick = quick_module(engine, &unit).unwrap().serialize().unwrap();
        assert_ne!(quick, full, "the quick compiler compiled this unit");
        let linked = testing::linked(Variant::Script, Default::default());
        // SAFETY: serialized just above by this engine.
        let module = unsafe { wasmtime::Module::deserialize(engine, &quick) }.unwrap();
        let linker = crate::host::linker(engine).unwrap();
        let mut store = wasmtime::Store::new(engine, crate::host::Host::default());
        let (_, instance) = instantiate(&mut store, &linker, &linked.module, &module).unwrap();
        let run = instance.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").unwrap();
        assert_eq!(run.call(&mut store, ()).unwrap(), 0);
        assert_eq!(String::from_utf8(store.data().stdout.clone()).unwrap(), "90\n");
    }

    /// Script units get the per-site property caches of whole modules
    /// (lookups::place_read_sites): their cells follow the unit's data,
    /// zeroed by its entry, and the unit's Wasm carries none of them.
    #[test]
    fn units_have_property_sites() {
        // A short version of tests/js/property_site_caches.js (run whole by
        // js_regressions): own, inherited, absent, dictionary and function
        // reads, adds, and chains that change under the cells.
        let script = r#"
            function check(a, e, l) { if (a !== e) throw new Error(l + ': ' + a); }
            class A { m() { return 'A'; } } class B extends A {} class C extends B {}
            function P(x) { this.x = x; } P.prototype.f = function () { return this.x; };
            function run(o, p) { return o.m() + p.x + p.f() + o.missing + Math.PI + P.name; }
            var c = new C(), last;
            for (var i = 0; i < 20; i++) last = run(c, new P(i));
            check(last, 'A1919undefined' + Math.PI + 'P', 'cached');
            B.prototype.m = function () { return 'B'; };
            Object.prototype.missing = 'present';
            Object.defineProperty(P.prototype, 'x', { set: function () {}, get: function () { return 'g'; } });
            check(run(c, new P(1)), 'Bggpresent' + Math.PI + 'P', 'changed');
            // Keys outside the names become run-time names (object-model-2)
            // and take the string-key paths with their offsets.
            var rec = JSON.parse('{"zqKeyOne": 1}'), key = 'zqKey' + 'One', fresh = 'zqKey' + 'Two';
            function get(o, k) { return o[k]; }
            for (var j = 0; j < 20; j++) check(get(rec, key), 1, 'run-time name read');
            rec[fresh] = 2;
            check(get(rec, fresh) + get(Object.create(rec), key), 3, 'run-time name store');
            check(rec.hasOwnProperty(fresh) && !rec.hasOwnProperty('zqKeyThree'), true, 'run-time name own');
            // The imports below must also cover property sites moved into
            // the generated blocks on both sides of a suspension.
            async function resume(o) {
                const message = o.before;
                await null;
                o.after = message;
                o.show();
            }
            resume({before: 'ok', show() { print(this.after); }});
        "#;
        let units = testing::units(Variant::Script, Default::default(), &[script]);
        let imports: Vec<String> = wasmparser::Parser::new(0)
            .parse_all(&units[0])
            .filter_map(|payload| match payload {
                Ok(wasmparser::Payload::ImportSection(reader)) => Some(
                    reader.into_imports().map(|import| import.unwrap().name.to_owned()).collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .flatten()
            .collect();
        for name in ["fs_read_named_property_at", "fs_read_method_at", "set_property_value_at"] {
            assert!(imports.iter().any(|import| import.ends_with(name)), "{name} in {imports:?}");
        }
        for name in ["fs_read_named_property", "fs_get_call_property", "set_property_value"] {
            assert!(!imports.iter().any(|import| import.ends_with(&format!("/{name}"))), "{name} in {imports:?}");
        }
        for options in [crate::JavascriptOptions::UNOPTIMIZED, Default::default()] {
            assert_eq!(run_units(options, &[script]), ["ok\n"]);
        }
    }

    /// Property sites and scalar adapters preserve behavior in linked scripts
    /// and in code compiled after the runtime starts.
    #[test]
    fn inherited_reads_and_self_tail_calls_linked_and_dynamic() {
        for (script, expected) in [
            (include_str!("../tests/js/scalar-self-tail-calls.js"), "ok\n"),
            (include_str!("../tests/js/dictionary-inherited-mutations.js"), ""),
        ] {
            let dynamic = format!("(0, eval)({});", serde_json::to_string(script).unwrap());
            for options in [crate::JavascriptOptions::UNOPTIMIZED, Default::default()] {
                assert_eq!(run_units(options, &[script]), [expected]);
                assert_eq!(run_units(options, &[&dynamic, "print(1);"]), [expected, "1\n"]);
            }
        }
    }

    /// Escapes in string literals: hex digits only (`\u+041` is a
    /// SyntaxError, as the grammar's Hex4Digits requires), and literals that
    /// end an expression in arrays, objects and calls (the legacy parser shortcut).
    #[test]
    fn string_escapes_and_literal_values() {
        let script = r#"
            print(eval('"\\u0041\\x42\\u{43}"'));
            try { eval('"\\u+041"'); print("accepted"); } catch (e) { print(e.name); }
            try { eval('"\\x+4"'); print("accepted"); } catch (e) { print(e.name); }
            var data = eval('({ a: [1, "two", true, null, 2.5], b: { c: "d" }, e: f("g") })'.replace("f(", "String("));
            print(JSON.stringify(data));
            print(eval('[1 / 2, "a" + "b", 3 > 2, (4), [5][0], "x".length]').join());
        "#;
        let outputs = run_units(Default::default(), &[script, "print(1);"]);
        assert_eq!(
            outputs[0],
            "ABC\nSyntaxError\nSyntaxError\n{\"a\":[1,\"two\",true,null,2.5],\"b\":{\"c\":\"d\"},\"e\":\"g\"}\n0.5,ab,true,4,5,1\n"
        );
    }

    /// Escapes and large literals of data in dynamic code: their keys are
    /// the unit's names, their encoding is not. Values remain valid after
    /// linking another unit, and every evaluation owns its mutable values.
    #[test]
    fn dynamic_escapes_and_data_literals() {
        let script = r#"
            var text = eval('"\\u0041\\x42\\n\\t\\"\\\'\\\\\\/\\0x\\b\\v\\f\\r\\q\\u00e9\\uD83D\\uDE00\\101\\u{1F600}\\\n."');
            var codes = []; for (var i = 0; i < text.length; i++) codes.push(text.charCodeAt(i));
            print(codes.join());
            try { eval('"\\08"'); print("legacy"); } catch (e) { print(e.name); }
            try { eval('"use strict"; "\\08"'); print("accepted"); } catch (e) { print(e.name); }
            var items = []; for (var i = 0; i < 300; i++) items.push(i % 3 ? '"s' + i + '\\u00e9"' : String(i - 150));
            var source = '({ a: 1, list: [' + items.join() + '], b: { k: "v", k2: -0, k: 2 }, a: 3 })';
            // Disqualify the nested array too, so the twin's contents use
            // ordinary lowering instead of another encoded data literal.
            var twinItems = items.slice(); twinItems[0] = '(-150 + 0)';
            var twin = '({ a: 1, list: [' + twinItems.join() + '], b: { k: "v", k2: -0, k: 2 }, a: 3, ["c"]: 4 })';
            var data = eval(source), other = eval(twin);
            delete other.c;
            print([JSON.stringify(data) === JSON.stringify(other), Object.keys(data).join("+"), Object.is(data.b.k2, -0)].join(" "));
            var key = data.list[1]; var map = {}; map[key] = key.length;
            print([key, map.s1é, eval(source) !== data, data.list.length].join(" "));
            var again = eval(source); again.list[1] = 'changed';
            print([data.list[1], again.list[1], data.b !== again.b].join(" "));
            eval('print([data.list[1], map[data.list[1]], Object.keys(data).join("+")].join(" "));');
        "#;
        for options in [crate::JavascriptOptions::UNOPTIMIZED, Default::default()] {
            let outputs = run_units(options, &[script, "print(1);"]);
            assert_eq!(
                outputs[0],
                "65,66,10,9,34,39,92,47,0,120,8,11,12,13,113,233,55357,56832,65,55357,56832,46\n\
                 legacy\nSyntaxError\ntrue a+list+b true\ns1é 3 true 300\ns1é changed true\ns1é 3 a+list+b\n"
            );
        }
    }

    #[test]
    fn dynamic_data_literals_resolve_map_local_keys() {
        let script = r#"
            var key = 'q'.repeat(80) + 'MapLocal';
            var old = {}; old[key] = 11;
            var setterCalls = 0;
            Object.defineProperty(Object.prototype, key, { set: function () { setterCalls++; }, configurable: true });
            var items = []; for (var i = 0; i < 300; i++) items.push(String(i));
            var source = 'var valueOnly = "' + key + '"; ({ "' + key + '": 1, "' + key + '": 7, list: [' + items.join() + '], nested: { "' + key + '": 12 } })';
            var fresh = eval(source);
            print([fresh[key], old[key], Object.keys(fresh)[0] === key, valueOnly === key].join(' '));
            var again = eval(source);
            print([again !== fresh, again[key], again.list !== fresh.list].join(' '));
            if (fresh.nested[key] !== 12 || again.nested === fresh.nested) throw new Error('nested fallback');
            var plain = eval('({ "' + key + '": 8, list: [' + items.join() + '] })');
            print([plain[key], Object.keys(plain)[0] === key].join(' '));
            // Exercise tagged keys before, between and after direct entries.
            for (var position of [0, 35, 70]) {
                var members = [];
                for (var p = 0; p <= 70; p++) {
                    if (p === position) members.push('"' + key + '": 9');
                    if (p < 70) members.push('member' + p + ': ' + p);
                }
                members.push('list: [' + items.join() + ']');
                var large = eval('({' + members.join() + '})');
                if (large[key] !== 9 || large.member0 !== 0 || large.member34 !== 34 || large.member69 !== 69) throw new Error('large values');
                if (Object.keys(large).length !== 72 || Object.keys(large)[position] !== key) throw new Error('large keys');
                var descriptor = Object.getOwnPropertyDescriptor(large, key);
                if (!descriptor.writable || !descriptor.enumerable || !descriptor.configurable) throw new Error('large attributes');
                large[key] = 10; delete large[key];
                if (Object.prototype.hasOwnProperty.call(large, key) || Object.keys(large).length !== 71) throw new Error('large mutation');
            }
            if (setterCalls !== 0) throw new Error('inherited setter');
            delete Object.prototype[key];
            print('large fallback');
        "#;
        for options in [crate::JavascriptOptions::UNOPTIMIZED, Default::default()] {
            let outputs = run_units(options, &[script, "print(1);"]);
            assert_eq!(outputs[0], "7 11 true true\ntrue 7 true\n8 true\nlarge fallback\n");
        }
    }

    #[test]
    fn linked_data_literals_resolve_map_local_keys_without_mutating_cached_data() {
        let setup = "var key = 'q'.repeat(80) + 'MapLocal'; var old = {}; old[key] = 11;";
        let key = format!("{}MapLocal", "q".repeat(80));
        let values = (0..300).map(|value| value.to_string()).collect::<Vec<_>>().join(",");
        let source = format!(r#"var valueOnly = "{key}"; var fresh = {{ "{key}": 7, list: [{values}] }};
            print([fresh[key], old[key], Object.keys(fresh)[0] === key, valueOnly === key].join(' '));"#);
        for options in [crate::JavascriptOptions::UNOPTIMIZED, Default::default()] {
            let setup = testing::units(Variant::Script, options, &[setup]).remove(0);
            let (mut store, _, result) = testing::start(options, &setup, true);
            assert_eq!(result.unwrap(), 0);
            let unit = crate::dynamic::compile_script_unit(&mut store, &source).unwrap();
            let encoded = crate::dynamic::encode_script_unit(&unit);
            let module = wasmtime::Module::new(testing::engine(), &unit.wasm).unwrap();
            let entry = crate::dynamic::link_script_unit(&mut store, &unit, &module).unwrap();
            let mut result = [wasmtime::Val::AnyRef(None)];
            entry.call(&mut store, &[], &mut result).unwrap();
            assert_eq!(store.data().stdout, b"7 11 true true\n");
            assert_eq!(crate::dynamic::encode_script_unit(&unit), encoded, "linking preserves cached bytes");

            let record = crate::dynamic::decode_script_unit(&encoded).unwrap();
            let (mut store, _, result) = testing::start(options, &setup, true);
            assert_eq!(result.unwrap(), 0);
            let entry = crate::dynamic::link_script_unit(&mut store, &record, &module).unwrap();
            let mut result = [wasmtime::Val::AnyRef(None)];
            entry.call(&mut store, &[], &mut result).unwrap();
            assert_eq!(store.data().stdout, b"7 11 true true\n");
        }
    }

    #[test]
    fn units_link_names_errors_async_code_and_fresh_state() {
        for options in [crate::JavascriptOptions::UNOPTIMIZED, Default::default()] {
            check_units(options);
        }
    }

    /// Direct eval inside `with` resolves through the caller's object
    /// environments, including var initializers and functions it creates;
    /// eval code may contain `with` itself; an `eval` property that is not
    /// %eval% is called with the object as this.
    #[test]
    fn eval_and_with_resolve_through_object_environments() {
        for options in [crate::JavascriptOptions::UNOPTIMIZED, Default::default()] {
            let outputs = run_units(options, &[
                r#"var o = { x: 1, y: 2 };
                   var x = "gx";
                   function f() {
                     var local = "L";
                     with (o) {
                       eval("x = 10");
                       eval("var y = 20; var z = 30");
                       var read = eval("x + ':' + y + ':' + local");
                       var made = eval("(function () { return x * 2; })");
                     }
                     o.x = 4;
                     return [read, o.x, o.y, typeof z, z, made()].join();
                   }
                   print(f());
                   print(x);
                   eval("with (o) { x = 'from eval'; }");
                   print(o.x);
                   with (o) { print(eval("eval('x')")); }
                   var base = { eval: function () { return this === base; } };
                   with (base) { print(eval()); }
                   with ({ eval: eval, q: "q" }) { print(eval("q")); }"#,
                "print(1);",
            ]);
            assert_eq!(outputs[0], "10:20:L,4,20,number,30,8\ngx\nfrom eval\nfrom eval\ntrue\nq\n");
        }
    }

    /// A host compiles an inline event handler: a function body whose scope
    /// is the element, its form and the document as object environments in
    /// front of the global environment.
    #[test]
    fn host_supplied_object_environments() {
        for options in [crate::JavascriptOptions::UNOPTIMIZED, Default::default()] {
            let outputs = run_units(options, &[
                r#"var title = "global title", shadowed = "global";
                   var document = { title: "doc", shadowed: "document" };
                   var form = { action: "/submit", shadowed: "form" };
                   var element = { id: "button", value: 41 };
                   var source = "value += event; return [id, action, title, shadowed, value, typeof missing, this === element].join();";
                   var handler = __es.scoped_function("event", source, document, form, element);
                   print(handler.call(element, 1));
                   print(element.value);
                   // The same source for another element reuses its unit.
                   var other = { id: "other", value: 0 };
                   print(__es.scoped_function("event", source, document, form, other).call(other, 2));
                   // Strictness comes from the body; the scope is the chain.
                   var strict = __es.scoped_function("", "'use strict'; id = 'changed'; undeclared = 1;", element);
                   try { strict.call(element); } catch (error) { print(element.id + " " + error.name); }
                   // Parameters and body are checked on their own.
                   try { __es.scoped_function("", "}); (function () {", element); } catch (error) { print(error.name); }
                   print(typeof __es.scoped_function("a, b", "return a + b", {})(1, 2));"#,
                "print(1);",
            ]);
            assert_eq!(
                outputs[0],
                "button,/submit,doc,form,42,undefined,true\n42\nother,/submit,doc,form,2,undefined,false\nchanged ReferenceError\nSyntaxError\nnumber\n"
            );
        }
    }

    /// Functions that eval and the Function constructors create report the
    /// text the specification gives them: CreateDynamicFunction's
    /// synthesized source, or the evaluated source itself.
    #[test]
    fn dynamic_code_reports_its_source_text() {
        for options in [crate::JavascriptOptions::UNOPTIMIZED, Default::default()] {
            let outputs = run_units(options, &[
                r#"function show(f) { print(JSON.stringify(Function.prototype.toString.call(f))); }
                   function /* unit */ own( a ) { return a; }
                   show(own);
                   show(Function("a", " /* a */ b, c /* b */ //", "/* c */ ; /* d */ //"));
                   show(new Function());
                   var G = Object.getPrototypeOf(function* () {}).constructor;
                   var A = Object.getPrototypeOf(async function () {}).constructor;
                   var AG = Object.getPrototypeOf(async function* () {}).constructor;
                   show(G("a", "yield a; function inner() {}"));
                   show(A("a", "await a"));
                   show(AG("a", "yield a"));
                   // A function made by a dynamic function reports its own text,
                   // after the inserted name has shifted every later offset.
                   show(Function("x", "return function inner(y) { return x + y; }")(1));
                   show(Function("x = function d(){}", "return x"));
                   var named = Function("return typeof anonymous");
                   print(named() + " " + named.name);
                   show((0, eval)("(function ev( p ) { return p; })"));
                   show((0, eval)("(class K { m() {} })"));
                   function direct() { return eval("(x => x + 1)"); }
                   show(direct());
                   show(Function("a", "return a").bind(null));"#,
                include_str!("../tests/js/oxc-dynamic-native.js"),
                "print(1);",
            ]);
            assert_eq!(
                outputs[0],
                [
                    r#""function /* unit */ own( a ) { return a; }""#,
                    r#""function anonymous(a, /* a */ b, c /* b */ //\n) {\n/* c */ ; /* d */ //\n}""#,
                    r#""function anonymous(\n) {\n\n}""#,
                    r#""function* anonymous(a\n) {\nyield a; function inner() {}\n}""#,
                    r#""async function anonymous(a\n) {\nawait a\n}""#,
                    r#""async function* anonymous(a\n) {\nyield a\n}""#,
                    r#""function inner(y) { return x + y; }""#,
                    r#""function anonymous(x = function d(){}\n) {\nreturn x\n}""#,
                    "undefined anonymous",
                    r#""function ev( p ) { return p; }""#,
                    r#""class K { m() {} }""#,
                    r#""x => x + 1""#,
                    r#""function () { [native code] }""#,
                    "",
                ]
                .join("\n"),
                "{options:?}"
            );
            assert_eq!(outputs[1], include_str!("../tests/js/oxc-dynamic-native.stdout"));
        }
    }

    /// A dynamic unit may contain a string that a property map interned
    /// under its own key before the unit existed (a computed key). If the
    /// unit only reads it as a string value, it stays out of the canonical
    /// names and lookups with it still find the map's key. Octane's
    /// code-load evaluates jQuery, which fills `class2type["[object " + name
    /// + "]"]`, then the Closure Library, which compares with
    /// '[object Function]'; the second eval was refused.
    #[test]
    fn dynamic_units_leave_strings_maps_interned_out_of_the_names() {
        for options in [crate::JavascriptOptions::UNOPTIMIZED, Default::default()] {
            let outputs = run_units(options, &[
                r#"var o = {}, k = "[object " + "Fun" + "ction]"; o[k] = 1; o["dyn" + "Key"] = 2;
                   var r = (0, eval)("var lit = '[object Function]'; [lit === k, o[lit], lit in o, typeof lit].join()");
                   var f = Function("x", "return x === '[object Function]' ? o[x] + o['[object ' + 'Function]'] : 0");
                   print(r + " " + f(k) + " " + Object.keys(o).join());
                   // A key the map holds under its own key is refused
                   // rather than compiled wrong.
                   var keyed; try { keyed = (0, eval)("o.dynKey"); } catch (e) { keyed = e.constructor.name; }
                   print(keyed === 2 || keyed === "TypeError");"#,
                "print(1);",
            ]);
            assert_eq!(outputs[0], "true,1,true,string 2 [object Function],dynKey\ntrue\n", "{options:?}");
        }
    }

    /// console.log and print stage their text in the scratch area in bounded
    /// batches: strings of any length (ASCII, one-byte, two-byte, surrogate
    /// pairs across piece boundaries), literals and many arguments are
    /// written whole and in order. A 70,000-character string trapped with an
    /// out-of-bounds store in fs_write_values.
    #[test]
    fn console_output_of_any_length() {
        let script = r#"
            var ascii = "x".repeat(70000) + "|";
            var latin = "\u00e9".repeat(30000) + "|";
            var wide = "\u4e2d".repeat(40000) + "|";
            var pairs = "\ud83d\ude00".repeat(20000) + "|";
            var mixed = "ab\u00e9\u4e2d\ud83d\ude00".repeat(9000);
            var literal = "literal \u00e9 \ud83d\ude00";
            console.log(ascii);
            console.log(latin, wide);
            console.log(pairs);
            console.log(mixed, literal, literal.repeat(4000), 1.5, null, true);
            var many = [];
            for (var i = 0; i < 3000; i++) many.push(i % 2 ? i : "w" + i);
            console.log(...many);
            var object = { toString: function () { console.log("nested", "y".repeat(20000).length); return "object"; } };
            console.log("before", object, "after");
            console.log();
            print("p".repeat(100000));
        "#;
        let literal = "literal \u{e9} \u{1f600}";
        let many: Vec<String> = (0..3000).map(|i| if i % 2 == 1 { i.to_string() } else { format!("w{i}") }).collect();
        let expected = [
            format!("{}|", "x".repeat(70000)),
            format!("{}| {}|", "\u{e9}".repeat(30000), "\u{4e2d}".repeat(40000)),
            format!("{}|", "\u{1f600}".repeat(20000)),
            format!("{} {literal} {} 1.5 null true", "ab\u{e9}\u{4e2d}\u{1f600}".repeat(9000), literal.repeat(4000)),
            many.join(" "),
            "before { toString: [Function: toString] } after".to_owned(),
            String::new(),
            "p".repeat(100000),
        ]
        .join("\n")
            + "\n";
        let artifact = crate::compile_javascript(script).unwrap();
        assert!(crate::execute_javascript(&artifact.wasm).unwrap() == expected, "whole module");
        for options in [crate::JavascriptOptions::UNOPTIMIZED, Default::default()] {
            let outputs = run_units(options, &[script, "print(1);"]);
            assert!(outputs[0] == expected, "{options:?}");
        }
    }

    #[test]
    fn value_names_are_offsets_only_made_into_string_values() {
        let mut wasm = wat::parse_str(
            r#"(module
                 (type $StaticString (struct (field i32) (field i32)))
                 (type $Other (struct (field i32) (field i32)))
                 (import "runtime" "func/new_static_string" (func $new_static_string (param i32 i32) (result (ref $StaticString))))
                 (import "runtime" "func/get_variable" (func $get_variable (param i32) (result i32)))
                 (global $s (ref $StaticString) (struct.new $StaticString (i32.const 100) (i32.const 1)))
                 (func
                   (drop (call $new_static_string (i32.const 200) (i32.const 1)))
                   (drop (call $get_variable (i32.const 200)))
                   (drop (call $new_static_string (i32.const 300) (i32.const 1)))
                   (drop (struct.new $Other (i32.const 500) (i32.const 1)))
                   (drop (i32.const 3000)) (drop (i32.const 600))))"#,
        )
        .unwrap();
        // 200 is also a binding name, 400 never appears, 500 builds another
        // struct and 600 is only dropped.
        assert_eq!(value_names(&wasm, &[100, 200, 300, 400, 500, 600]), vec![100, 300]);
        // Relocated raw keys have a safe string-key fallback. That does not
        // make an offset safe if ordinary Wasm also uses it as a bare key.
        use wasm_encoder::Encode;
        let relocations: Vec<u8> = [0_u32, 200, 8, 400].into_iter().flat_map(u32::to_le_bytes).collect();
        wasm.push(0);
        wasm_encoder::CustomSection {
            name: std::borrow::Cow::Borrowed(DATA_LITERAL_KEYS),
            data: std::borrow::Cow::Borrowed(&relocations),
        }.encode(&mut wasm);
        assert_eq!(value_names(&wasm, &[100, 200, 300, 400, 500, 600]), vec![100, 300, 400]);
    }

    fn check_units(options: crate::JavascriptOptions) {
        let outputs = run_units(options, &[
            // Literals new to the unit, matched by computed keys and printed
            // back from their unit offsets; runtime names keep theirs.
            r#"var o = {}; o["unit" + "Only"] = 1; var k = "zz" + "top"; o[k] = 2;
               o["len" + "gth"] = 3;
               if (o.unitOnly !== 1 || o.zztop !== 2 || o.length !== 3) throw new Error("names");
               for (var p in { anotherUnitName: 1 }) print(p);
               print(Object.keys(o).join());"#,
            r#"try { null.x; } catch (e) { print(e instanceof TypeError && e.constructor === TypeError); }
               async function f(x) { await null; return x + 1; }
               function* g() { yield 1; yield 2; }
               f(1).then(function (v) { print("async " + v + " " + [...g()].join()); });"#,
            // A global from the previous unit does not leak into this store.
            r#"print(typeof o + " " + typeof f + ` tpl ${1 + 1}`);"#,
            // Unit closures enter the runtime's code tables; numbers and
            // strings pooled by value are shared with the runtime's.
            r#"function adder(n) { return function (x) { return x + n + 0.5; }; }
               var add = adder(1), total = 0;
               for (var i = 0; i < 3; i++) total = add(total);
               print([1, 2, 3].map(function (v, i, a) { return v * a.length; }).join("-") + " " + total + " " + "ab".length);"#,
            // Dynamic functions compile as further units in the same store,
            // with names new to every unit so far and closures over globals.
            r#"var base = 40;
               var add = new Function("a", "b", "return a + b + base + this.dynamicOnlyName;");
               globalThis.dynamicOnlyName = 0;
               var nested = Function("return new Function('return \"nested\" + typeof anonymous')()")();
               var caught = "";
               try { Function("a", "}"); } catch (e) { caught = e.constructor.name; }
               var G = Object.getPrototypeOf(function* () {}).constructor;
               print(add(1, 1) + " " + add.name + " " + nested + " " + caught + " " + [...new G("yield 3")()].join());"#,
            // Indirect eval: completion values, deletable global vars and
            // lexical declarations in their own environment.
            r#"var e = eval, outer = 1;
               var r = e("var evalVar = outer + 1; let hidden = 3; if (true) { evalVar * hidden; }");
               var deleted = delete globalThis.evalVar;
               print(r + " " + deleted + " " + typeof hidden + " " + e({}).constructor.name + " " +
                     e("2; try { 3 } finally { 4 }") + " " + e("'use strict'; var local = 1; local") + typeof local);"#,
            // Direct eval sees and extends its caller's environments, even in
            // optimized functions, and cannot hoist over a lexical binding.
            r#"function f(a) { var local = a + 1; eval("var added = local * 2"); return added + a; }
               function g() { let x = 1; { try { eval("var x = 2"); } catch (e) { return e.constructor.name; } } }
               function h(p = eval("var arguments")) {}
               var caught = ""; try { h(); } catch (e) { caught = e.constructor.name; }
               var top = 5;
               print(f(3) + " " + g() + " " + caught + " " + eval("top + 1") + " " + typeof added);"#,
            // The caller's function context: new.target (also through an
            // arrow), super properties, and the early errors without them.
            r#"function F() { return (() => eval("new.target"))(); }
               var base = { m() { return "base"; } };
               var derived = { __proto__: base, m() { return eval("super.m()") + "!"; } };
               function plain() { return eval("super.m"); }
               var caught = ""; try { plain(); } catch (e) { caught = e.constructor.name; }
               class C { x = () => eval("arguments"); }
               try { new C().x(); } catch (e) { caught += " " + e.constructor.name; }
               print((new F() === F) + " " + derived.m() + " " + caught);"#,
            // Literal eval code compiles no unit, and errors still come from
            // the unit compiler; a shadowed undefined is not a literal.
            r#"var o = { lit: 1 }, e = eval;
               function u() { var undefined = 5; return eval("undefined"); }
               var errors = "";
               try { eval("08n"); } catch (x) { errors += x.constructor.name; }
               (function () { "use strict"; try { eval("'\\08'"); } catch (x) { errors += " " + x.constructor.name; } })();
               print([eval(" -2.5 ") + eval("(3);"), Object.is(eval("-0"), -0), eval("true"), eval("null"),
                      o[eval("'lit'")], e("'s'") + e("1"), u(), errors].join());
               var re = eval(" /a[/]+/g; ");
               try { eval("/(/"); } catch (x) { errors = x.constructor.name; }
               print(re.source + " " + re.flags + " " + (re !== eval("/a[/]+/g")) + " " + errors);"#,
            // The runtime carries the async generator driver; the global eval
            // is a built-in property, so a script may declare `let eval`.
            r#"let eval = 2;
               (async function () {
                 for await (const v of (async function* () { yield eval; })()) print(v + " " + typeof globalThis.eval);
               })();"#,
            r#"try { Function("return 1"); } catch (e) { print(e.constructor.name); }"#,
        ]);
        assert_eq!(
            outputs,
            [
                "anotherUnitName\nunitOnly,zztop,length\n",
                "true\nasync 2 1,2\n",
                "undefined undefined tpl 2\n",
                "3-6-9 4.5 2\n",
                "42 anonymous nestedundefined SyntaxError 3\n",
                "6 true undefined Object 3 1undefined\n",
                "11 SyntaxError SyntaxError 6 undefined\n",
                "true base! SyntaxError SyntaxError\n",
                "0.5,true,true,,1,s1,5,SyntaxError SyntaxError\na[/]+ g true SyntaxError\n",
                "2 function\n",
                "EvalError\n",
            ]
        );
    }

    #[test]
    fn decoded_module_strings_keep_atom_order_across_index_growth() {
        use wasmtime_environ::{StringPool, prelude::TryClone};
        // Shared prefixes, empty text, Unicode and duplicates span table growth.
        let names: Vec<_> = (0..4096).map(|i| format!("module::shared_prefix::é🦀::{i}")).collect();
        let mut sequence = vec![String::new()];
        for name in &names {
            sequence.push(name.clone());
            sequence.push(name.clone());
        }
        let mut pool: StringPool = postcard::from_bytes(&postcard::to_allocvec(&sequence).unwrap()).unwrap();
        assert_eq!(pool.len(), names.len() + 1);
        assert_eq!(pool.get_atom("").unwrap().index(), 0);
        for (i, name) in names.iter().enumerate() {
            let atom = pool.get_atom(name).unwrap();
            assert_eq!(atom.index(), i + 1);
            assert_eq!(&pool[atom], name);
            assert_eq!(pool.insert(name).unwrap(), atom);
        }
        let mut clone = pool.try_clone().unwrap();
        drop(pool);
        for i in 0..4096 {
            assert_eq!(clone.insert(&format!("new::{i}")).unwrap().index(), names.len() + 1 + i);
        }
        for (i, name) in names.iter().enumerate() {
            assert_eq!(clone.get_atom(name).unwrap().index(), i + 1);
        }
        assert!(clone.get_atom("module::shared_prefix::é🦀::absent").is_none());
        let encoded = postcard::to_allocvec(&clone).unwrap();
        let restored: StringPool = postcard::from_bytes(&encoded).unwrap();
        assert_eq!(postcard::to_allocvec(&restored).unwrap(), encoded);
    }

    #[test]
    fn decoded_module_strings_preserve_atoms_and_mutable_fallback() {
        use wasmtime_environ::{StringPool, prelude::TryClone};
        let names = ["zebra", "", "éclair", "a", "🦀"];
        let bytes = postcard::to_allocvec(&names.as_slice()).unwrap();
        let mut pool: StringPool = postcard::from_bytes(&bytes).unwrap();
        let atoms: Vec<_> = names.iter().map(|name| pool.get_atom(name).unwrap()).collect();
        assert_eq!(postcard::to_allocvec(&pool).unwrap(), bytes);
        assert!(pool.get_atom("absent").is_none());
        for (i, (atom, name)) in atoms.iter().zip(names).enumerate() {
            assert_eq!(atom.index(), i);
            assert_eq!(&pool[*atom], name);
            assert_eq!(pool.insert(name).unwrap(), *atom);
        }
        let mut cloned = pool.try_clone().unwrap();
        let added = pool.insert("new name").unwrap();
        assert_eq!(added.index(), names.len());
        assert_eq!(pool.insert("new name").unwrap(), added);
        drop(pool);
        for (atom, name) in atoms.iter().zip(names) {
            assert_eq!(&cloned[*atom], name);
        }
        assert_eq!(cloned.insert("clone only").unwrap().index(), names.len());
        let roundtrip: StringPool = postcard::from_bytes(&postcard::to_allocvec(&cloned).unwrap()).unwrap();
        assert_eq!(roundtrip.get_atom("clone only").unwrap().index(), names.len());
        // Arbitrary serialized sequences keep first-occurrence interning.
        let duplicates = postcard::to_allocvec(&["b", "a", "b", "", "a"].as_slice()).unwrap();
        let pool: StringPool = postcard::from_bytes(&duplicates).unwrap();
        assert_eq!(pool.len(), 3);
        assert_eq!(pool.get_atom("b").unwrap().index(), 0);
        assert_eq!(pool.get_atom("a").unwrap().index(), 1);
        assert_eq!(pool.get_atom("").unwrap().index(), 2);
        let empty: StringPool = postcard::from_bytes(&postcard::to_allocvec(&Vec::<String>::new()).unwrap()).unwrap();
        assert_eq!(empty.len(), 0);
        assert!(empty.get_atom("").is_none());
    }
}

#[cfg(test)]
mod non_collecting_tests {
    use super::*;

    fn required(mut wasm: Vec<u8>, indices: &[u32]) -> Vec<u8> {
        use wasm_encoder::Encode;
        wasm.push(0);
        wasm_encoder::CustomSection {
            name: "offscript.non-collecting-imports.v1".into(),
            data: indices.iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<_>>().into(),
        }.encode(&mut wasm);
        wasm
    }

    #[test]
    fn non_collecting_abi_rejects_legacy_artifacts() {
        const MARKER: &str = "offscript-call-proof-test";
        let mut config = crate::runtime_config();
        config.module_version(wasmtime::ModuleVersionStrategy::Custom(MARKER.into())).unwrap();
        let engine = wasmtime::Engine::new(&config).unwrap();
        let module = wasmtime::Module::new(&engine, "(module (func (export \"leaf\")))").unwrap();
        let mut bytes = module.serialize().unwrap();
        // This unique version string locates the engine section's two-byte
        // header without depending on ELF section order or private metadata.
        let at = bytes.windows(MARKER.len() + 2).position(|w|
            w[1] as usize == MARKER.len() && &w[2..] == MARKER.as_bytes()).unwrap();
        // ABI 8/9 requires the reserved null header for compiled type
        // tests, 10/11 the order of functions in the text, and 12/13 shared
        // type indices in the context. No earlier layout supplies all.
        assert!((12..=13).contains(&bytes[at]));
        // SAFETY: this is this engine's own trusted artifact. Only its engine
        // version tag is altered below; executable code and relocations stay
        // intact even if rejection were accidentally broken.
        assert!(unsafe { wasmtime::Module::deserialize(&engine, &bytes) }.is_ok());
        for legacy in 0..12 {
            bytes[at] = legacy;
            let error = unsafe { wasmtime::Module::deserialize(&engine, &bytes) }.err().unwrap();
            assert!(format!("{error:#}").contains("mismatched version in engine section"));
        }
    }

    #[test]
    fn non_collecting_graph_fails_closed() {
        let wasm = wat::parse_str(r#"(module
          (type $s (struct (field i32)))
          (import "h" "unknown" (func $host))
          (func $leaf i32.const 1 drop)
          (func $chain call $leaf)
          (func $alloc i32.const 1 struct.new $s drop)
          (func $alloc_chain return_call $alloc)
          (func $recur call $recur)
          (func $loop loop br 0 end)
          (func $unknown call $host)
          (func $grow i32.const 0 memory.grow drop)
          (memory 1)
        )"#).unwrap();
        assert_eq!(wasmtime::Module::offscript_non_collecting_functions(&wasm).unwrap(),
            [false, true, true, false, false, false, false, false, false]);
        // Metadata cannot assert anything about a definition, nor partially
        // apply a malformed requirement section.
        assert_eq!(wasmtime::Module::offscript_non_collecting_functions(&required(wasm.clone(), &[0, 1])).unwrap(),
            wasmtime::Module::offscript_non_collecting_functions(&wasm).unwrap());
        let mut exponential = "(module (func $f0 nop)".to_owned();
        for i in 1..20 { exponential.push_str(&format!("(func $f{i} call $f{} call $f{})", i-1, i-1)); }
        exponential.push(')');
        let facts = wasmtime::Module::offscript_non_collecting_functions(&wat::parse_str(exponential).unwrap()).unwrap();
        assert!(facts[0] && !facts[19], "acyclic does not imply bounded work");
    }

    #[test]
    fn non_collecting_imports_are_checked_for_every_collector() {
        for collector in [wasmtime::Collector::Copying, wasmtime::Collector::MarkCompact, wasmtime::Collector::Generational] {
            let mut config = crate::runtime_config();
            config.collector(collector).epoch_interruption(true).compiler_inlining(wasmtime::Inlining::No);
            let engine = wasmtime::Engine::new(&config).unwrap();
            let mut store = wasmtime::Store::new(&engine, ());
            store.set_epoch_deadline(1);
            let leaf = wasmtime::Module::new(&engine, "(module (func (export \"leaf\")))").unwrap();
            let leaf = wasmtime::Instance::new(&mut store, &leaf, &[]).unwrap().get_func(&mut store, "leaf").unwrap();
            let unit = required(wat::parse_str(r#"(module
              (type $s (struct (field i32)))
              (import "r" "leaf" (func $leaf))
              (func (export "run") (result i32) (local $x (ref null $s))
                (local $again i32)
                (loop $twice (br_if $twice (local.tee $again (i32.eqz (local.get $again)))))
                i32.const 42 struct.new $s local.set $x
                call $leaf
                local.get $x struct.get $s 0)
            )"#).unwrap(), &[0]);
            let module = wasmtime::Module::new(&engine, &unit).unwrap();
            let instance = wasmtime::Instance::new(&mut store, &module, &[leaf.into()]).unwrap();
            let run = instance.get_typed_func::<(), i32>(&mut store, "run").unwrap();
            for _ in 0..1000 { assert_eq!(run.call(&mut store, ()).unwrap(), 42); }
            store.gc(None).unwrap();
            assert_eq!(run.call(&mut store, ()).unwrap(), 42);
            let alloc = wasmtime::Module::new(&engine, r#"(module (type $s (struct))
                (func (export "alloc") struct.new $s drop))"#).unwrap();
            let alloc = wasmtime::Instance::new(&mut store, &alloc, &[]).unwrap().get_func(&mut store, "alloc").unwrap();
            assert!(wasmtime::Instance::new(&mut store, &module, &[alloc.into()]).is_err());
            let host = wasmtime::Func::wrap(&mut store, || {});
            assert!(wasmtime::Instance::new(&mut store, &module, &[host.into()]).is_err());
            let mut linker = wasmtime::Linker::new(&engine);
            linker.func_wrap("r", "leaf", || {}).unwrap();
            // Also covers InstancePre's pre-typechecked fast path.
            let pre = linker.instantiate_pre(&module).unwrap();
            assert!(pre.instantiate(&mut store).is_err());
            // A trap inside a non-collecting call must not poison a reused
            // store's debug guard (nor hide a later actual collection).
            let trap = wasmtime::Module::new(&engine, "(module (func (export \"leaf\") unreachable))").unwrap();
            let trap = wasmtime::Instance::new(&mut store, &trap, &[]).unwrap().get_func(&mut store, "leaf").unwrap();
            let trapped = wasmtime::Instance::new(&mut store, &module, &[trap.into()]).unwrap();
            assert!(trapped.get_typed_func::<(), i32>(&mut store, "run").unwrap().call(&mut store, ()).is_err());
            store.gc(None).unwrap();
            // The caller has a loop, which checks the epoch when it repeats and
            // interrupts the next call.
            engine.increment_epoch();
            assert!(run.call(&mut store, ()).is_err());
        }
    }
}

#[cfg(test)]
mod fresh_zero_tests {
    #[test]
    fn fresh_zero_producer_builds_a_real_script_entry() {
        let source = include_str!("../tests/js/startup-fresh-zero.js");
        let artifact = super::compile_script(source, Default::default()).unwrap();
        assert_eq!(crate::host::run_program(&artifact.wasm, Default::default()).unwrap(),
            include_str!("../tests/js/startup-fresh-zero.stdout"));
    }

    #[test]
    fn clears_existing_bytes_and_leaves_fresh_pages_zero_including_4gib() {
        let engine = super::testing::engine();
        let cases = [(1, 4, 60000, 100000), (4, 4, 4097, 99999),
            (1, 4, 65536, 65536), (65536, 65536, 65534 * 65536 + 1, 100)];
        for (old, new, start, len) in cases {
            for clipped in [false, true] {
                let fill = super::unit_zero_fill(start, len, "$old", clipped);
                let wat = format!("(module (memory (export \"memory\") {old} {new})
                    (func (export \"go\") (local $old i32)
                     memory.size local.set $old i32.const {} memory.grow drop {fill}))", new-old);
                let module = wasmtime::Module::new(engine, wat).unwrap();
                let mut store = wasmtime::Store::new(engine, ());
                let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
                let memory = instance.get_memory(&mut store, "memory").unwrap();
                let points = [0, start-1, start, start+len/2, start+len-1, start+len];
                for &at in &points {
                    if at < old as usize * 65536 { memory.write(&mut store, at, &[0xa5]).unwrap(); }
                }
                instance.get_typed_func::<(), ()>(&mut store, "go").unwrap().call(&mut store, ()).unwrap();
                for &at in &points {
                    let expected = if at >= start && at < start+len || at >= old as usize*65536 { 0 } else { 0xa5 };
                    assert_eq!(memory.data(&store)[at], expected, "old={old} new={new} range={start}+{len} at={at} clipped={clipped}");
                }
            }
        }
    }

    #[test]
    fn leaf_budget_and_spec_inline_switches_distinctly_key_caches() {
        const CHILD: &str = "OFFSCRIPT_LEAF_CACHE_KEY_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let (_, current) = super::unit_tokens().expect("unit tokens");
            let runtime = super::stored_name(super::Variant::Script, Default::default()).expect("stored runtime");
            let lazy = super::lazy_identity(
                super::Variant::Script,
                &["function f(x) { return x + 1; } f(1);"],
                Default::default(),
                &crate::lazy::LazyOptions::default(),
            );
            println!("\nTOKENS={current}");
            println!("RUNTIME={runtime}");
            println!("LAZY={:016x}", lazy.key() as u64);
            return;
        }
        let probe = |lb: &str, si: &str| {
            let out = std::process::Command::new(super::testing::executable())
                .args(["--exact", "units::fresh_zero_tests::leaf_budget_and_spec_inline_switches_distinctly_key_caches", "--nocapture", "--test-threads=1"])
                .env(CHILD, "1")
                .env("OFFSCRIPT_LEAF_BUDGET", lb)
                .env("OFFSCRIPT_SPEC_INLINE", si)
                .output()
                .unwrap();
            assert!(out.status.success(), "child failed ({lb},{si}): {}", String::from_utf8_lossy(&out.stderr));
            let text = String::from_utf8(out.stdout).unwrap();
            let get = |prefix: &str| text.lines().find_map(|l| l.strip_prefix(prefix)).unwrap_or_else(|| panic!("missing {prefix} in:\n{text}")).to_owned();
            (get("TOKENS="), get("RUNTIME="), get("LAZY="))
        };
        let on_on = probe("1", "1");
        let off_on = probe("0", "1");
        let on_off = probe("1", "0");
        let off_off = probe("0", "0");
        let tokens = [&on_on.0, &off_on.0, &on_off.0, &off_off.0];
        let lazies = [&on_on.2, &off_on.2, &on_off.2, &off_off.2];
        assert_eq!(tokens.iter().collect::<std::collections::BTreeSet<_>>().len(), 4, "unit_tokens must distinguish all 4 (leaf_budget, spec_inline) combinations: {tokens:?}");
        assert_eq!(lazies.iter().collect::<std::collections::BTreeSet<_>>().len(), 4, "lazy_identity must distinguish all 4 (leaf_budget, spec_inline) combinations: {lazies:?}");
        assert_ne!(on_on.1, off_on.1, "stored runtime key must distinguish OFFSCRIPT_LEAF_BUDGET");
        assert_eq!(on_on.1, on_off.1, "runtime key stays shared across OFFSCRIPT_SPEC_INLINE");
    }
}
