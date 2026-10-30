//! A separately compiled runtime and script units linked against it; see
//! docs/runtime-split.md. A unit is an optimization of whole-module
//! compilation: any unexpected case is an error, and callers then compile the
//! program as one module.
use anyhow::{Context, Result, ensure};
use boa_ast::scope::Scope;
use boa_interner::Interner;
use boa_parser::{Parser, Source};
use jawsm::{
    WasmTranslator, async_functions_transformer::AsyncFunctionsTransformer,
    await_keyword_transformer::AwaitKeywordTransformer,
    generator_functions_transformer::GeneratorFunctionsTransformer,
    hoisting_transformer::HoistingTransformer,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use tarnik_ast::{Global, TypeDefinition, WasmType as T, WatFunction, WatInstruction as W, WatModule};

/// Bumped whenever the manifest or the linkage changes meaning.
const VERSION: u32 = 3;
/// Precedes every name a runtime exports for units.
const IMPORT_NAMESPACE: &str = "ferroscript-runtime:";
const UNIT_DATA: &str = "$fs_unit_data";
/// The scratch area after static data, as `lookups::reserve_scratch` keeps it.
const SCRATCH_BYTES: usize = 65_536 - 30_000;

/// Which runtime a unit links against.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Variant {
    /// Ordinary scripts (`compile_javascript`).
    Script,
    /// The conformance executor's instrumented runtime.
    Test262,
}

impl Variant {
    fn name(self) -> &'static str {
        match self {
            Variant::Script => "script",
            Variant::Test262 => "test262",
        }
    }
}

fn option_bits(options: crate::JavascriptOptions) -> u32 {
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
    ]
    .iter()
    .enumerate()
    .map(|(bit, enabled)| u32::from(*enabled) << bit)
    .sum()
}

/// What a script unit needs to know about the compiled runtime.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub variant: String,
    pub options: u32,
    /// The runtime state every unit compilation regenerates (`unit_baseline`).
    pub fingerprint: String,
    /// Function-name counters after the runtime's passes, so unit names
    /// continue rather than collide.
    pub counters: BTreeMap<String, u32>,
    pub template_source: u64,
    pub template_sites: usize,
    /// Hash of the runtime Wasm; part of every unit's import namespace.
    pub id: String,
    /// Final type definitions in order: the names each defines, and its text.
    pub types: Vec<(Vec<String>, String)>,
    /// Code tables: element signature and entries, which units extend.
    pub tables: BTreeMap<String, Table>,
    /// Name (with `$`) to import declaration and definition hash.
    pub functions: BTreeMap<String, Entity>,
    pub globals: BTreeMap<String, GlobalEntity>,
    /// Tag name to its type name.
    pub tags: BTreeMap<String, String>,
    /// The name table: offset and UTF-16 bytes as hex.
    pub names: Vec<(u32, String)>,
    pub data_end: u32,
    pub memory_pages: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Table {
    pub signature: String,
    pub functions: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entity {
    /// For example `(func $name (param i32) (result anyref))`.
    pub import: String,
    pub hash: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GlobalEntity {
    pub import: String,
    pub hash: String,
    /// The value of an immutable `i32.const` global.
    pub constant: Option<i32>,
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

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn hash(text: &str) -> String {
    format!("{:016x}", fnv(text.as_bytes()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn unhex(text: &str) -> Result<Vec<u8>> {
    ensure!(text.len() % 2 == 0, "odd hex length");
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).context("invalid hex"))
        .collect()
}

fn type_text(definition: &TypeDefinition) -> String {
    definition.to_string()
}

fn type_names(definition: &TypeDefinition) -> Vec<String> {
    match definition {
        TypeDefinition::Type(name, _) => vec![name.clone()],
        TypeDefinition::Rec(types) => types.iter().map(|(name, _)| name.clone()).collect(),
    }
}

fn function_import(function: &WatFunction) -> String {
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

fn global_type(global: &Global) -> String {
    if global.mutable {
        format!("(mut {})", global.ty)
    } else {
        global.ty.to_string()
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

/// Names, signatures and data of the regenerated pre-pass runtime.
fn fingerprint(module: &WatModule) -> String {
    let mut text = String::new();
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
    format!("{hash:016x}")
}

/// Argument forwarding and the scalar call ABI, as the whole-module path
/// lowers each variant.
fn call_options(variant: Variant, options: crate::JavascriptOptions) -> (bool, bool) {
    match variant {
        // The conformance compiler always lowers with both call options.
        Variant::Test262 => (true, true),
        Variant::Script => (
            options.optimize_forwarding && options.optimize_bindings,
            options.optimize_call_arguments && options.optimize_function_tables,
        ),
    }
}

/// The runtime prelude every program shares, lowered but not yet optimized.
fn baseline(variant: Variant, options: crate::JavascriptOptions) -> Result<WasmTranslator> {
    let sources = [
        include_str!("javascript.js"),
        crate::ecmascript::SOURCE,
        include_str!("iterables.js"),
        include_str!("collections.js"),
    ];
    let (forwarding, scalar) = call_options(variant, options);
    let mut translator = crate::backend::start_scripts(&sources, forwarding, scalar, true)?;
    install(&mut translator, variant)?;
    Ok(translator)
}

fn install(translator: &mut WasmTranslator, variant: Variant) -> Result<()> {
    crate::javascript::install(translator)?;
    crate::ecmascript::install(translator, false)?;
    if variant == Variant::Test262 {
        crate::conformance::instrument(&mut translator.module)?;
    }
    Ok(())
}

/// What a unit is compiled against, without lowering the JavaScript
/// preludes again: unit code never refers to their functions, only to the
/// `wasm!` runtime and the installed helpers, which are regenerated here.
/// Names, data and counters come from the manifest. Must run on a compiler
/// thread.
fn unit_baseline(
    variant: Variant,
    options: crate::JavascriptOptions,
    manifest: &Manifest,
) -> Result<WasmTranslator> {
    let (forwarding, scalar) = call_options(variant, options);
    let mut module = jawsm::wasm::generate_module();
    if scalar {
        crate::call_arguments::install_stub(&mut module);
    }
    let names: Vec<(usize, Vec<u8>)> = manifest
        .names
        .iter()
        .map(|(offset, bytes)| Ok((*offset as usize, unhex(bytes)?)))
        .collect::<Result<_>>()?;
    // Literals that the runtime already has keep its canonical offsets,
    // including the installers' own; new data follows the runtime's.
    module.data_offsets = names.iter().map(|(o, b)| (b.clone(), *o)).collect();
    module.data_offset = manifest.data_end as usize;
    let mut translator = WasmTranslator::new(Interner::default(), module);
    translator.optimize_argument_forwarding = forwarding;
    // As in `backend::start_scripts_with_hook`.
    translator.localize_lexicals = forwarding;
    translator.optimize_scalar_arguments = scalar;
    translator.legacy_timers = true;
    install(&mut translator, variant)?;
    let data_end = manifest.data_end as usize;
    ensure!(
        translator.module.data.iter().all(|(offset, _)| *offset < data_end),
        "runtime installers added data the runtime lacks"
    );
    translator.module.data = names;
    translator.function_name_counters =
        manifest.counters.iter().map(|(name, count)| (name.clone(), *count)).collect();
    translator.tagged_template_source = manifest.template_source;
    translator.tagged_template_site_count = manifest.template_sites;
    // Fold the runtime's final configuration, not the pre-pass values.
    for (name, global) in &manifest.globals {
        if let (Some(value), Some(local)) =
            (global.constant, translator.module.globals.get_mut(name))
        {
            if !local.mutable {
                local.init = vec![W::I32Const(value)];
            }
        }
    }
    Ok(translator)
}


/// A compiled runtime unit and what is needed to compile units against it.
pub struct Runtime {
    pub variant: Variant,
    pub options: crate::JavascriptOptions,
    pub wasm: Vec<u8>,
    pub manifest: Manifest,
    baseline: WasmTranslator,
    fingerprint: String,
}

impl Runtime {
    /// Build the runtime unit with every pass. Like `compile`, this needs a
    /// compiler thread's large stack.
    pub fn build(variant: Variant, options: crate::JavascriptOptions) -> Result<Self> {
        let translator = baseline(variant, options)?;
        let mut state = crate::backend::RuntimeState::default();
        let mut manifest = None;
        let artifact = crate::backend::finish_with_partition(
            translator,
            options,
            crate::backend::Partition::Runtime(&mut state),
            |module| {
                manifest = Some(describe(module, variant, options)?);
                Ok(())
            },
        )?;
        let mut manifest = manifest.context("runtime manifest")?;
        manifest.id = format!("{:016x}", fnv(&artifact.wasm));
        manifest.names = state
            .names
            .iter()
            .map(|(offset, bytes)| Ok((u32::try_from(*offset)?, hex(bytes))))
            .collect::<Result<_>>()?;
        manifest.counters = state.counters.into_iter().collect();
        manifest.template_source = state.template_source;
        manifest.template_sites = state.template_sites;
        let baseline = unit_baseline(variant, options, &manifest)?;
        let fingerprint = fingerprint(&baseline.module);
        manifest.fingerprint = fingerprint.clone();
        Ok(Self {
            variant,
            options,
            wasm: artifact.wasm,
            manifest,
            baseline,
            fingerprint,
        })
    }

    /// Compile scripts as one unit against this runtime. `hook` runs before
    /// each script with its index, as in `backend::start_scripts_with_hook`.
    pub fn compile(
        &self,
        sources: &[&str],
        hook: impl FnMut(&mut WasmTranslator, usize),
    ) -> Result<crate::Artifact> {
        compile_unit(self, sources, hook)
    }
}

/// Export every function, global, tag and table under a namespaced name and
/// record the interface units import.
fn describe(
    module: &mut WatModule,
    variant: Variant,
    options: crate::JavascriptOptions,
) -> Result<Manifest> {
    // Units append to the code tables.
    module.growable_tables = true;
    let tables: BTreeMap<_, _> = module
        .function_tables
        .iter()
        .map(|(name, table)| {
            (
                name.clone(),
                Table {
                    signature: table.signature.clone(),
                    functions: table.functions.clone(),
                },
            )
        })
        .collect();
    let mut start = WatFunction::new("fs_runtime_start");
    start.add_instructions(vec![
        W::call("$install_globals"),
        W::i32_const(1),
        W::global_set("$fs_intrinsic_registry_ready"),
        W::call("$init"),
    ]);
    module.add_function(start);
    let mut functions = BTreeMap::new();
    for function in module.functions() {
        let name = format!("${}", function.name);
        functions.insert(
            name,
            Entity {
                import: function_import(function),
                hash: hash(&function.to_string()),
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
                name.clone(),
                Entity {
                    hash: hash(&import),
                    import,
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
            global.name.clone(),
            GlobalEntity {
                import: format!("(global {} {})", global.name, global_type(global)),
                hash: hash(&global_text(global)),
                constant,
            },
        );
    }
    let exports: Vec<_> = functions
        .keys()
        .map(|name| (format!("func/{}", &name[1..]), "func", name.clone()))
        .chain(
            globals
                .keys()
                .map(|name| (format!("global/{}", &name[1..]), "global", name.clone())),
        )
        .chain(
            module
                .tags
                .keys()
                .map(|name| (format!("tag/{}", &name[1..]), "tag", name.clone())),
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
    let types = module
        .types
        .iter()
        .map(|definition| (type_names(definition), type_text(definition)))
        .collect();
    let data_end = module.data_offset.checked_add(3).context("data overflow")? & !3;
    Ok(Manifest {
        version: VERSION,
        variant: variant.name().into(),
        options: option_bits(options),
        fingerprint: String::new(),
        counters: BTreeMap::new(),
        template_source: 0,
        template_sites: 0,
        id: String::new(),
        types,
        tables,
        functions,
        globals,
        tags: module
            .tags
            .iter()
            .map(|(name, ty)| (name.clone(), ty.clone()))
            .collect(),
        names: Vec::new(),
        data_end: u32::try_from(data_end)?,
        memory_pages: u32::try_from(module.memories["$memory"].0)?,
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
    "add",
    "sub",
    "mul",
    "div",
    "fs_bitwise",
    "fs_bit_and",
    "fs_bit_or",
    "fs_bit_xor",
    "fs_bit_shl",
    "fs_bit_shr",
    "fs_bit_ushr",
    "fs_bit_not",
];

fn compile_unit(
    runtime: &Runtime,
    sources: &[&str],
    mut hook: impl FnMut(&mut WasmTranslator, usize),
) -> Result<crate::Artifact> {
    let manifest = &runtime.manifest;
    ensure!(
        manifest.version == VERSION && manifest.fingerprint == runtime.fingerprint,
        "stale runtime manifest"
    );
    let mut interner = Interner::default();
    let mut scripts = Vec::new();
    for source in sources {
        scripts.push(
            Parser::new(Source::from_bytes(*source))
                .parse_script(&Scope::default(), &mut interner)
                .map_err(|e| anyhow::anyhow!("JAWSM parse: {e}"))?,
        );
    }
    for script in &scripts {
        crate::syntax_support::check(script, &interner)?;
    }
    let mut translator = runtime.baseline.fork_unit(interner);
    let baseline_globals: HashSet<String> = translator.module.globals.keys().cloned().collect();
    {
        let module = &mut translator.module;
        for name in module
            .all_functions()
            .iter()
            .map(|f| f.name.clone())
            .collect::<Vec<_>>()
        {
            let function = module.get_function_mut(&name).unwrap();
            let body = if READ_BODIES.contains(&name.as_str()) {
                crate::call_arguments::detach(&function.body.borrow())
            } else {
                Vec::new()
            };
            function.set_body(body);
        }
    }
    for (index, script) in scripts.iter().enumerate() {
        hook(&mut translator, index);
        translator
            .translate_script(script)
            .map_err(|error| anyhow::anyhow!("JAWSM lowering: {error}"))?;
    }
    // The async generator driver is lowered only into whole programs that
    // use async iteration, so such scripts are compiled as one module.
    ensure!(
        translator.async_generator_functions.is_empty() && !translator.has_async_iteration,
        "async iteration is compiled as a whole module"
    );
    finish_unit(translator, runtime, &baseline_globals)
}

fn finish_unit(
    mut translator: WasmTranslator,
    runtime: &Runtime,
    baseline_globals: &HashSet<String>,
) -> Result<crate::Artifact> {
    let manifest = &runtime.manifest;
    let options = runtime.options;
    translator.exit_function();
    let scope_type = T::r#ref("$Scope");
    let init = translator.module.get_function_mut("init").context("unit init")?;
    init.add_local_exact("$scope", scope_type.clone());
    init.prepend_instructions(vec![
        W::global_get("$global_scope"),
        W::ref_cast(scope_type),
        W::local_set("$scope"),
    ]);
    // The same passes as `backend::finish_with_partition`, over the unit's
    // functions; the runtime's installed helpers and tables are imported.
    let mut module = translator.module.clone();
    HoistingTransformer::new(&mut module).transform();
    let native_async = module.get_function("fs_http_async_start").is_some();
    if options.optimize_bindings {
        let suspended = translator
            .async_functions
            .iter()
            .filter(|_| !native_async)
            .chain(&translator.generator_functions)
            .chain(&translator.async_generator_functions)
            .cloned()
            .collect();
        crate::lexical_locals::promote(
            &mut module,
            &translator.localized_lexicals,
            &translator.translated_functions,
            &suspended,
        );
        crate::bindings::optimize(&mut module, &translator.translated_functions, &suspended);
    }
    GeneratorFunctionsTransformer::new(&mut module, &mut translator).transform();
    if native_async {
        crate::ecmascript::async_lower::lower(&mut module, &translator.async_functions)?;
        translator.async_functions.clear();
    }
    AsyncFunctionsTransformer::new(&mut module, &mut translator).transform();
    AwaitKeywordTransformer::new(&mut module).transform();
    if options.optimize_numbers {
        crate::numeric_locals::optimize(
            &mut module,
            &translator.translated_functions,
            options.optimize_additions,
        )?;
    }
    crate::numeric_helpers::inline(&mut module)?;
    if options.optimize_constants {
        crate::constant_numbers::pool(&mut module)?;
    }
    if options.optimize_empty_arguments {
        crate::empty_arguments::share(&mut module)?;
    }
    if options.optimize_bindings {
        crate::scope_storage::pool_declarations(&mut module)?;
    }
    if options.optimize_strings {
        crate::constant_strings::install(&mut module)?;
        crate::string_lengths::install(&mut module)?;
    }
    if options.optimize_lookups {
        // The runtime already has these names; this only checks that.
        crate::lookups::small_index_names(&mut module)?;
    }
    let data_start = manifest.data_end as usize;
    let names: Vec<_> = module
        .data
        .iter()
        .filter(|(offset, _)| *offset >= data_start)
        .cloned()
        .collect();
    let (table, index) = if options.optimize_lookups {
        (
            crate::lookups::ordered_names(&names)?,
            Some(crate::lookups::string_index(&names)?),
        )
    } else {
        (jawsm::generate_data_string(&names), None)
    };
    let (names_offset, _) = module.add_data(table);
    let index = match index {
        Some(index) => {
            let mask = index.len() / 8 - 1;
            let (offset, _) = module.add_data(index);
            Some((offset, mask))
        }
        None => None,
    };
    crate::lookups::specialize_configuration(&mut module)?;
    if options.optimize_function_tables {
        let runtime_entries = &manifest
            .tables
            .get("$fs_js_code_table")
            .context("runtime code table")?
            .functions;
        crate::function_tables::lower(&mut module, Some(runtime_entries))?;
        if options.optimize_call_arguments && module.get_function("fs_call_scalar").is_some() {
            crate::call_arguments::lower(&mut module, Some(runtime_entries.len()))?;
        }
    }
    let entry = entry(&module)?;
    module.add_function(entry);
    let data_end = module.data_offset.checked_add(3).context("data overflow")? & !3;
    let scratch = data_end.max(30_000);
    let pages = (scratch + SCRATCH_BYTES).div_ceil(65_536);
    let mut bytes = vec![0_u8; data_end - data_start];
    for (offset, value) in module.data.iter().filter(|(offset, _)| *offset >= data_start) {
        bytes[offset - data_start..offset - data_start + value.len()].copy_from_slice(value);
    }
    let mut link = format!(
        "memory.size i32.const {pages} i32.lt_u
         if
           i32.const {pages} memory.size i32.sub memory.grow i32.const -1 i32.eq
           if unreachable end
         end
         i32.const {data_start} i32.const 0 i32.const {length} memory.init {UNIT_DATA}
         data.drop {UNIT_DATA}
         i32.const {scratch} global.set $free_memory_offset
         i32.const {data_start} global.set $fs_unit_data_start
         i32.const {names_offset} global.set $fs_unit_names
        ",
        length = bytes.len(),
    );
    if let Some((offset, mask)) = index {
        let _ = write!(
            link,
            " i32.const {offset} global.set $fs_unit_index_offset
              i32.const {mask} global.set $fs_unit_index_mask "
        );
    }
    for (name, table) in &module.function_tables {
        if table.functions.is_empty() {
            continue;
        }
        let base = manifest.tables.get(name).context("unit table without runtime table")?;
        let _ = write!(
            link,
            " table.size {name} i32.const {base} i32.ne if unreachable end
              ref.null {signature} i32.const {count} table.grow {name}
              i32.const -1 i32.eq if unreachable end
              i32.const {base} i32.const 0 i32.const {count} table.init {name} {elements}
              elem.drop {elements} ",
            base = base.functions.len(),
            signature = table.signature,
            count = table.functions.len(),
            elements = elements(name),
        );
    }
    module
        .get_function_mut("fs_unit_run")
        .unwrap()
        .prepend_instructions(vec![W::Identifier(crate::allocator::flat_body(&link))]);
    let wat = print_unit(&module, manifest, baseline_globals, &bytes, runtime.variant)?;
    let wat = crate::exceptions::modernize(&wat)?;
    let wasm = wat::parse_str(&wat)?;
    Ok(crate::Artifact {
        legacy_wat: String::new(),
        wat,
        wasm,
    })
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

/// `$identifier` tokens, to find what a unit references.
fn identifiers(text: &str, out: &mut BTreeSet<String>) {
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

fn print_unit(
    module: &WatModule,
    manifest: &Manifest,
    baseline_globals: &HashSet<String>,
    data: &[u8],
    variant: Variant,
) -> Result<String> {
    let namespace = manifest.namespace();
    let runtime_types: HashMap<&str, &str> = manifest
        .types
        .iter()
        .flat_map(|(names, text)| names.iter().map(move |name| (name.as_str(), text.as_str())))
        .collect();
    let mut body = String::new();
    // Types the unit adds; the runtime's own come from the manifest verbatim,
    // and the unit's view of them must agree.
    for definition in &module.types {
        let names = type_names(definition);
        let text = type_text(definition);
        if names.iter().any(|name| runtime_types.contains_key(name.as_str())) {
            ensure!(
                names.iter().all(|name| runtime_types.get(name.as_str()) == Some(&text.as_str())),
                "unit type {} differs from the runtime's",
                names[0]
            );
            continue;
        }
        body.push_str(&text);
    }
    let mut defined_globals = HashSet::new();
    let mut globals: Vec<_> = module
        .globals
        .values()
        .filter(|g| !baseline_globals.contains(&g.name))
        .collect();
    globals.sort_by(|a, b| a.name.cmp(&b.name));
    let mut code = String::new();
    for global in globals {
        let text = global_text(global);
        if let Some(existing) = manifest.globals.get(&global.name) {
            // Immutable pooled values may be shared; state never is.
            ensure!(
                !global.mutable && existing.hash == hash(&text),
                "unit global {} conflicts",
                global.name
            );
            continue;
        }
        defined_globals.insert(global.name.clone());
        code.push_str(&text);
        code.push('\n');
    }
    let mut defined_functions = HashSet::new();
    for function in module.functions() {
        let name = format!("${}", function.name);
        let text = function.to_string();
        // The unit's top-level code has the same name as the runtime's.
        if let Some(existing) = manifest.functions.get(&name).filter(|_| name != "$init") {
            ensure!(existing.hash == hash(&text), "unit function {name} conflicts");
            continue;
        }
        defined_functions.insert(name);
        code.push_str(&text);
    }
    for (name, table) in &module.function_tables {
        if table.functions.is_empty() {
            continue;
        }
        let _ = write!(code, "(elem {} (ref {})", elements(name), table.signature);
        for function in &table.functions {
            let _ = write!(code, " (ref.func {function})");
        }
        code.push_str(")\n");
    }
    let mut referenced = BTreeSet::new();
    identifiers(&code, &mut referenced);
    if variant == Variant::Test262 {
        // Re-exported for the executor.
        referenced.insert("$fs_test_phase".into());
        referenced.insert("$fs_test_exception".into());
    }
    let mut imports = String::new();
    let _ = writeln!(
        imports,
        "(import \"{namespace}\" \"memory\" (memory $memory {}))",
        manifest.memory_pages
    );
    let mut declared = Vec::new();
    for name in &referenced {
        if let Some(function) = manifest.functions.get(name) {
            if !defined_functions.contains(name) {
                let _ = writeln!(
                    imports,
                    "(import \"{namespace}\" \"func/{}\" {})",
                    &name[1..],
                    function.import
                );
            }
            declared.push(name.clone());
        } else if defined_functions.contains(name) {
            declared.push(name.clone());
        }
        if let Some(global) = manifest.globals.get(name) {
            if !defined_globals.contains(name) {
                let _ = writeln!(
                    imports,
                    "(import \"{namespace}\" \"global/{}\" {})",
                    &name[1..],
                    global.import
                );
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
    let mut wat = String::from("(module\n");
    wat.push_str(&imports);
    for (_, text) in &manifest.types {
        wat.push_str(text);
    }
    wat.push_str(&body);
    wat.push_str(&format!("(data {UNIT_DATA} \""));
    for byte in data {
        let _ = write!(wat, "\\{byte:02x}");
    }
    wat.push_str("\")\n");
    if !declared.is_empty() {
        wat.push_str("(elem declare func");
        for name in &declared {
            wat.push(' ');
            wat.push_str(name);
        }
        wat.push_str(")\n");
    }
    wat.push_str(&code);
    wat.push_str("(export \"wasi:cli/run@0.2.1#run\" (func $fs_unit_run))\n");
    wat.push_str("(export \"memory\" (memory $memory))\n");
    if variant == Variant::Test262 {
        for name in ["fs_test_phase", "fs_test_exception"] {
            let _ = writeln!(wat, "(export \"ferroscript.test.{name}\" (global ${name}))");
        }
    }
    wat.push_str(")\n");
    Ok(wat)
}

/// Report why a program was compiled whole when `FERROSCRIPT_UNITS_DEBUG` is set.
pub fn report(error: &anyhow::Error) {
    if std::env::var_os("FERROSCRIPT_UNITS_DEBUG").is_some() {
        eprintln!("ferroscript: compiling as one module: {error:#}");
    }
}

/// Instantiate a runtime and a unit in one store; returns the unit instance.
pub fn instantiate<T>(
    store: &mut wasmtime::Store<T>,
    linker: &wasmtime::Linker<T>,
    runtime: &wasmtime::Module,
    unit: &wasmtime::Module,
) -> wasmtime::Result<wasmtime::Instance> {
    let instance = linker.instantiate(&mut *store, runtime)?;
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
    wasmtime::Instance::new(store, unit, &imports)
}

thread_local! {
    static RUNTIMES: std::cell::RefCell<HashMap<(Variant, u32), std::rc::Rc<Runtime>>> =
        Default::default();
}

/// The runtime for this configuration: built at most once per thread, and
/// shared between processes through the private cache when one is configured.
/// Must run on a compiler thread.
pub fn runtime(variant: Variant, options: crate::JavascriptOptions) -> Result<std::rc::Rc<Runtime>> {
    let key = (variant, option_bits(options));
    if let Some(runtime) = RUNTIMES.with(|cache| cache.borrow().get(&key).cloned()) {
        return Ok(runtime);
    }
    let runtime = match load(variant, options) {
        Some(runtime) => runtime,
        None => {
            let runtime = Runtime::build(variant, options)?;
            save(&runtime);
            runtime
        }
    };
    let runtime = std::rc::Rc::new(runtime);
    RUNTIMES.with(|cache| cache.borrow_mut().insert(key, runtime.clone()));
    Ok(runtime)
}

#[cfg(target_os = "linux")]
use crate::runtime_cache::FileStore;

/// Elsewhere there is no runtime cache.
#[cfg(not(target_os = "linux"))]
struct FileStore;
#[cfg(not(target_os = "linux"))]
impl FileStore {
    fn open() -> Option<Self> {
        None
    }
    fn read(&self, _: &str, _: u64) -> Option<Vec<u8>> {
        None
    }
    fn write(&self, _: &str, _: &[u8]) -> Result<()> {
        Ok(())
    }
}

const STORED_LIMIT: u64 = 256 << 20;

/// Stored runtimes belong to one executable: its passes produced them.
fn stored_name(variant: Variant, options: crate::JavascriptOptions) -> Option<String> {
    let executable = std::env::current_exe().ok()?;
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
    Some(format!(
        "runtime-v{VERSION}-{}-{:03x}-{:016x}",
        variant.name(),
        option_bits(options),
        fnv(identity.as_bytes())
    ))
}

fn load(variant: Variant, options: crate::JavascriptOptions) -> Option<Runtime> {
    let store = FileStore::open()?;
    let name = stored_name(variant, options)?;
    let manifest: Manifest =
        serde_json::from_slice(&store.read(&format!("{name}.json"), STORED_LIMIT)?).ok()?;
    let wasm = store.read(&format!("{name}.wasm"), STORED_LIMIT)?;
    if manifest.version != VERSION || manifest.id != format!("{:016x}", fnv(&wasm)) {
        return None;
    }
    let baseline = unit_baseline(variant, options, &manifest).ok()?;
    let fingerprint = fingerprint(&baseline.module);
    (fingerprint == manifest.fingerprint).then_some(Runtime {
        variant,
        options,
        wasm,
        manifest,
        baseline,
        fingerprint,
    })
}

fn save(runtime: &Runtime) {
    let (Some(store), Some(name)) = (FileStore::open(), stored_name(runtime.variant, runtime.options))
    else {
        return;
    };
    // The manifest goes last: a reader checks the Wasm against its id.
    let _ = store.write(&format!("{name}.wasm"), &runtime.wasm).and_then(|()| {
        store.write(&format!("{name}.json"), &serde_json::to_vec(&runtime.manifest)?)
    });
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
    use std::hash::{Hash, Hasher};
    let convert = |error: wasmtime::Error| anyhow::anyhow!("{error:#}");
    let store = FileStore::open();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    engine.precompile_compatibility_hash().hash(&mut hasher);
    let native = stored_name(variant, options)
        .map(|name| format!("{name}-{id}-{:016x}.cwasm", hasher.finish()));
    if let (Some(store), Some(native)) = (&store, &native) {
        if let Some(bytes) = store.read(native, STORED_LIMIT) {
            // SAFETY: the private cache directory and file were verified to
            // belong to this user; the name binds the executable, runtime and
            // engine configuration. Wasmtime rejects incompatible artifacts.
            if let Ok(module) = unsafe { wasmtime::Module::deserialize(engine, &bytes) } {
                return Ok(module);
            }
        }
    }
    let wasm = wasm()?;
    ensure!(format!("{:016x}", fnv(&wasm)) == id, "unit was compiled against another runtime");
    let module = wasmtime::Module::new(engine, &wasm).map_err(convert)?;
    if let (Some(store), Some(native)) = (&store, &native) {
        if let Ok(bytes) = module.serialize() {
            let _ = store.write(native, &bytes);
        }
    }
    Ok(module)
}

/// Compile a script as a unit against the ordinary runtime.
pub fn compile_script(source: &str, options: crate::JavascriptOptions) -> Result<crate::Artifact> {
    on_compiler_thread(|| runtime(Variant::Script, options)?.compile(&[source, "__fsDrain();"], |_, _| {}))
}

/// The ordinary runtime with id `id`, compiled for `engine`.
pub fn script_runtime_module(engine: &wasmtime::Engine, id: &str) -> Result<wasmtime::Module> {
    let options = crate::JavascriptOptions::default();
    runtime_module(engine, Variant::Script, options, id, || {
        on_compiler_thread(|| Ok(runtime(Variant::Script, options)?.wasm.clone()))
    })
}

fn on_compiler_thread<R: Send>(work: impl FnOnce() -> Result<R> + Send) -> Result<R> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("ferroscript-unit".into())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, work)?
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compile each script as a unit against one runtime and run it in a
    /// fresh store; units must behave as the whole program would.
    fn run_units(options: crate::JavascriptOptions, scripts: &[&str]) -> Vec<String> {
        let (runtime, id, units) = std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn({
                let scripts: Vec<String> = scripts.iter().map(|s| s.to_string()).collect();
                move || {
                    let runtime = Runtime::build(Variant::Script, options).unwrap();
                    let units: Vec<_> = scripts
                        .iter()
                        .map(|source| {
                            runtime
                                .compile(&[source.as_str(), "__fsDrain();"], |_, _| {})
                                .unwrap()
                                .wasm
                        })
                        .collect();
                    (runtime.wasm.clone(), runtime.manifest.id.clone(), units)
                }
            })
            .unwrap()
            .join()
            .unwrap();
        let engine = crate::host::engine(false).unwrap();
        let runtime = runtime_module(&engine, Variant::Script, options, &id, || Ok(runtime)).unwrap();
        units
            .iter()
            .map(|wasm| {
                assert!(wasm.len() < 100_000, "a unit excludes the runtime");
                let module = wasmtime::Module::new(&engine, wasm).unwrap();
                assert_eq!(runtime_id(&module).as_deref(), Some(id.as_str()));
                let linker = crate::host::linker(&engine).unwrap();
                let mut store = wasmtime::Store::new(&engine, crate::host::Host::default());
                let instance = instantiate(&mut store, &linker, &runtime, &module).unwrap();
                let run = instance
                    .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
                    .unwrap();
                let code = run.call(&mut store, ());
                let stdout = String::from_utf8(store.data().stdout.clone()).unwrap();
                assert!(code.is_ok_and(|code| code == 0), "unit failed: {stdout}");
                stdout
            })
            .collect()
    }

    #[test]
    fn units_link_names_errors_async_code_and_fresh_state() {
        for options in [crate::JavascriptOptions::UNOPTIMIZED, Default::default()] {
            check_units(options);
        }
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
        ]);
        assert_eq!(
            outputs,
            [
                "anotherUnitName\nunitOnly,zztop,length\n",
                "true\nasync 2 1,2\n",
                "undefined undefined tpl 2\n",
                "3-6-9 4.5 2\n",
            ]
        );
    }
}
