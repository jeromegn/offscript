//! Static linking of the embedded engines: the ECMAScript regular expression
//! engine and the Unicode normalizer.
//!
//! `regex_engine.wasm` is the `regress` crate compiled for
//! `wasm32-unknown-unknown` (crates/regex-engine, rebuilt by
//! scripts/build-regex-engine.sh). The generated runtime declares a second,
//! empty memory exported as `fs-regex:memory` and one stub function per engine
//! export it calls, exported as `fs-regex:NAME`. After the WAT is encoded,
//! [`link`] appends the engine's types, functions, tables, globals, elements
//! and data to the module, gives the engine the placeholder memory, and
//! replaces each stub body with a direct call. Existing sections are copied
//! byte for byte; only the engine's code is re-encoded with shifted indices.
//! See docs/regexp-engine.md.
//!
//! `normalizer.wasm` (crates/normalizer, scripts/build-normalizer.sh) is
//! linked the same way under the `fs-norm:` prefix, independently: a runtime
//! that declares neither placeholder gets neither engine, so a program that
//! cannot reach `normalize` or `localeCompare` carries no Unicode tables
//! (docs/string-normalize.md).
//!
//! `temporal.wasm` (crates/temporal, scripts/build-temporal.sh) is linked
//! under `fs-temporal:` into programs that can reach Temporal
//! (docs/temporal.md). Its imports are the host's time zone data and clock:
//! each resolves to the runtime's own import of the same module and name, so
//! the linked module imports nothing new.
//!
//! `intl.wasm` (crates/intl, scripts/build-intl.sh) is linked under
//! `fs-intl:` into programs that can reach Intl (docs/intl.md). Its imports,
//! the host's locale data and services, resolve the same way.
use anyhow::{Context, Result, bail, ensure};
use std::collections::HashMap;
use wasm_encoder::reencode::{self, Reencode};
use wasm_encoder::{Encode, Function, Instruction};
use wasmparser::{ExternalKind, Parser, Payload, TypeRef};

mod module_hashes {
    include!(concat!(env!("OUT_DIR"), "/engine_hashes.rs"));
}

/// One engine: its module, and the names under which a runtime declares its
/// placeholder memory and call stubs.
pub(crate) struct Spec {
    name: &'static str,
    module: &'static [u8],
    module_hash: &'static str,
    pub(crate) memory_export: &'static str,
    /// The placeholder memory's name in the runtime's WAT, without `$`.
    pub(crate) memory_name: &'static str,
    pub(crate) function_prefix: &'static str,
    /// What a program loses without the engine, for the TypeError a host
    /// that cannot load it reports: "<feature> is not available in this host".
    pub(crate) feature: &'static str,
    /// Host functions the engine imports, for loading it on first use; a
    /// statically linked engine reaches them through the runtime's imports.
    pub(crate) host: Option<fn(&mut wasmtime::Linker<crate::host::Host>) -> wasmtime::Result<()>>,
}

/// The embedder's limits on the RegExp engine, in bytes: its heap budget
/// and its backtrack stack (`FERROSCRIPT_REGEX_MEMORY_LIMIT`,
/// `FERROSCRIPT_REGEX_BACKTRACK_LIMIT`; 0 or unset keeps the engine's
/// defaults of 1 GiB and 64 MiB). A host that loads the engine on first use
/// passes them to its `fs_regex_set_limits` export.
pub(crate) fn embedder_limits() -> Option<(u32, u32)> {
    static LIMITS: std::sync::OnceLock<Option<(u32, u32)>> = std::sync::OnceLock::new();
    *LIMITS.get_or_init(|| {
        let read = |name: &str| std::env::var(name).ok().and_then(|value| value.trim().parse::<u32>().ok()).unwrap_or(0);
        let limits = (read("FERROSCRIPT_REGEX_MEMORY_LIMIT"), read("FERROSCRIPT_REGEX_BACKTRACK_LIMIT"));
        (limits != (0, 0)).then_some(limits)
    })
}

pub(crate) static REGEX: Spec = Spec {
    name: "regex",
    module: include_bytes!("regex_engine.wasm"),
    module_hash: module_hashes::REGEX,
    memory_export: "fs-regex:memory",
    memory_name: "fs_regex_memory",
    function_prefix: "fs-regex:",
    feature: "RegExp",
    host: None,
};

pub(crate) static NORMALIZER: Spec = Spec {
    name: "normalizer",
    module: include_bytes!("normalizer.wasm"),
    module_hash: module_hashes::NORMALIZER,
    memory_export: "fs-norm:memory",
    memory_name: "fs_norm_memory",
    function_prefix: "fs-norm:",
    feature: "String.prototype.normalize",
    host: None,
};

/// The Temporal engine; its imports are the runtime's `ferroscript:temporal`
/// host imports.
pub(crate) static TEMPORAL: Spec = Spec {
    name: "Temporal",
    module: include_bytes!("temporal.wasm"),
    module_hash: module_hashes::TEMPORAL,
    memory_export: "fs-temporal:memory",
    memory_name: "fs_temporal_memory",
    function_prefix: "fs-temporal:",
    feature: "Temporal",
    host: Some(crate::temporal::link_host),
};

/// The ECMA-402 engine; its imports are the runtime's `ferroscript:intl`
/// host imports.
pub(crate) static INTL: Spec = Spec {
    name: "Intl",
    module: include_bytes!("intl.wasm"),
    module_hash: module_hashes::INTL,
    memory_export: "fs-intl:memory",
    memory_name: "fs_intl_memory",
    function_prefix: "fs-intl:",
    feature: "Intl",
    host: Some(crate::intl::link_host),
};

impl Spec {
    /// The engine's name in exports and cache files.
    pub(crate) fn key(&self) -> &'static str {
        self.name
    }

    pub(crate) fn module(&self) -> &'static [u8] {
        self.module
    }

    /// SHA-256 of the exact embedded bytes, generated when those bytes change.
    pub(crate) fn module_hash(&self) -> &'static str {
        self.module_hash
    }
}

/// The engines a runtime can declare, in link order. An engine's index here
/// is its number in `ferroscript:engines` `load` (docs/lazy-engines.md).
pub(crate) static ENGINES: [&Spec; 4] = [&REGEX, &NORMALIZER, &TEMPORAL, &INTL];

/// Whether an export of a generated runtime is an engine's placeholder
/// memory or call stub.
pub(crate) fn is_engine_export(name: &str) -> bool {
    ENGINES.iter().any(|spec| name == spec.memory_export || name.starts_with(spec.function_prefix))
}

/// Section order of the core module binary format, by section id.
const ORDER: [u8; 13] = [1, 2, 3, 4, 5, 13, 6, 7, 8, 9, 12, 10, 11];

impl Shift {
    /// The module's index of engine function `func`: an import resolves to
    /// the module's import of the same name, a definition follows the
    /// module's own functions.
    fn function(&self, func: u32) -> u32 {
        match self.imports.get(func as usize) {
            Some(&index) => index,
            None => self.functions + func - self.imports.len() as u32,
        }
    }
}

fn rank(id: u8) -> usize {
    ORDER.iter().position(|&known| known == id).unwrap_or(usize::MAX)
}

/// Index shifts applied to the engine's code.
struct Shift {
    types: u32,
    functions: u32,
    /// The module's function index of each engine import, in order.
    imports: Vec<u32>,
    tables: u32,
    memory: u32,
    globals: u32,
    data: u32,
    elements: u32,
}

impl Reencode for Shift {
    type Error = std::convert::Infallible;

    fn type_index(&mut self, ty: u32) -> Result<u32, reencode::Error<Self::Error>> {
        Ok(self.types + ty)
    }
    fn function_index(&mut self, func: u32) -> Result<u32, reencode::Error<Self::Error>> {
        Ok(self.function(func))
    }
    fn table_index(&mut self, table: u32) -> Result<u32, reencode::Error<Self::Error>> {
        Ok(self.tables + table)
    }
    fn memory_index(&mut self, _memory: u32) -> Result<u32, reencode::Error<Self::Error>> {
        Ok(self.memory)
    }
    fn global_index(&mut self, global: u32) -> Result<u32, reencode::Error<Self::Error>> {
        Ok(self.globals + global)
    }
    fn data_index(&mut self, data: u32) -> Result<u32, reencode::Error<Self::Error>> {
        Ok(self.data + data)
    }
    fn element_index(&mut self, element: u32) -> Result<u32, reencode::Error<Self::Error>> {
        Ok(self.elements + element)
    }
}

fn leb(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn read_leb(bytes: &[u8]) -> Result<(u64, usize)> {
    let mut value = 0u64;
    for (index, byte) in bytes.iter().enumerate().take(10) {
        value |= u64::from(byte & 0x7f) << (7 * index);
        if byte & 0x80 == 0 {
            return Ok((value, index + 1));
        }
    }
    bail!("malformed LEB128 integer")
}

/// Split vector-section contents into its item count and encoded items.
fn items(contents: &[u8]) -> Result<(u64, &[u8])> {
    if contents.is_empty() {
        return Ok((0, contents));
    }
    let (count, used) = read_leb(contents)?;
    Ok((count, &contents[used..]))
}

/// The count and encoded items of a wasm-encoder section.
fn encoded_items(section: &impl Encode) -> Result<(u64, Vec<u8>)> {
    let mut bytes = Vec::new();
    section.encode(&mut bytes);
    let (_, used) = read_leb(&bytes)?;
    let (count, items) = items(&bytes[used..])?;
    Ok((count, items.to_vec()))
}

fn section(out: &mut Vec<u8>, id: u8, contents: &[u8]) {
    out.push(id);
    leb(out, contents.len() as u64);
    out.extend_from_slice(contents);
}

/// A vector section with `extra` items appended to the existing ones.
fn append(out: &mut Vec<u8>, id: u8, existing: &[u8], extra: (u64, Vec<u8>)) -> Result<()> {
    let (count, old) = items(existing)?;
    let mut contents = Vec::with_capacity(old.len() + extra.1.len() + 5);
    leb(&mut contents, count + extra.0);
    contents.extend_from_slice(old);
    contents.extend_from_slice(&extra.1);
    section(out, id, &contents);
    Ok(())
}

/// The engine's sections, re-encoded for the target module's index spaces.
struct Engine {
    types: (u64, Vec<u8>),
    functions: (u64, Vec<u8>),
    tables: (u64, Vec<u8>),
    globals: (u64, Vec<u8>),
    elements: (u64, Vec<u8>),
    code: Vec<(u32, wasmparser::FunctionBody<'static>)>,
    data: (u64, Vec<u8>),
    data_count: u32,
    memory: wasm_encoder::MemoryType,
    exports: HashMap<&'static str, u32>,
}

fn engine(
    spec: &Spec,
    shift: &mut Shift,
    module_imports: &HashMap<(String, String), u32>,
) -> Result<Engine> {
    let mut types = wasm_encoder::TypeSection::new();
    let mut functions = wasm_encoder::FunctionSection::new();
    let mut tables = wasm_encoder::TableSection::new();
    let mut globals = wasm_encoder::GlobalSection::new();
    let mut elements = wasm_encoder::ElementSection::new();
    let mut data = wasm_encoder::DataSection::new();
    let mut code = Vec::new();
    let mut memory = None;
    let mut exports = HashMap::new();
    let mut data_count = 0;
    let mut index = 0;
    let mut start = None;
    for payload in Parser::new(0).parse_all(spec.module) {
        match payload? {
            Payload::TypeSection(reader) => shift.parse_type_section(&mut types, reader)?,
            // An engine imports its memory (docs/lazy-engines.md), which
            // becomes the placeholder memory, and Temporal also imports
            // host functions, which resolve to the runtime's own imports.
            Payload::ImportSection(reader) => {
                for import in reader.into_imports() {
                    let import = import?;
                    match import.ty {
                        TypeRef::Memory(ty) => {
                            ensure!(memory.is_none(), "the {} engine must have one memory", spec.name);
                            memory = Some(shift.memory_type(ty)?);
                        }
                        TypeRef::Func(_) => {
                            let index = module_imports
                                .get(&(import.module.to_owned(), import.name.to_owned()))
                                .with_context(|| {
                                    format!(
                                        "the {} engine imports {} {}, which the runtime does not",
                                        spec.name, import.module, import.name
                                    )
                                })?;
                            shift.imports.push(*index);
                        }
                        _ => bail!("the {} engine may import only its memory and functions", spec.name),
                    }
                }
            }
            Payload::FunctionSection(reader) => shift.parse_function_section(&mut functions, reader)?,
            Payload::TableSection(reader) => shift.parse_table_section(&mut tables, reader)?,
            Payload::MemorySection(reader) => {
                for entry in reader {
                    ensure!(memory.is_none(), "the {} engine must have one memory", spec.name);
                    memory = Some(shift.memory_type(entry?)?);
                }
            }
            Payload::GlobalSection(reader) => shift.parse_global_section(&mut globals, reader)?,
            Payload::ExportSection(reader) => {
                for export in reader {
                    let export = export?;
                    if export.kind == ExternalKind::Func {
                        exports.insert(export.name, export.index);
                    }
                }
            }
            Payload::ElementSection(reader) => shift.parse_element_section(&mut elements, reader)?,
            Payload::DataSection(reader) => {
                data_count = reader.count();
                shift.parse_data_section(&mut data, reader)?;
            }
            Payload::CodeSectionEntry(body) => {
                code.push((index, body));
                index += 1;
            }
            Payload::StartSection { func, .. } => start = Some(func),
            Payload::TagSection(_) => bail!("unsupported {} engine section", spec.name),
            _ => {}
        }
    }
    // With an imported memory, wasm-ld zeroes the engine's .bss from a start
    // function. A linked engine's placeholder memory is new and zeroed, so
    // that start is redundant; any other start would have to run.
    if let Some(start) = start {
        let imported = shift.imports.len() as u32;
        let (_, body) = code
            .iter()
            .find(|(index, _)| *index + imported == start)
            .with_context(|| format!("the {} engine's start function is imported", spec.name))?;
        let operators: Vec<_> = body.get_operators_reader()?.into_iter().collect::<Result<_, _>>()?;
        ensure!(
            matches!(
                operators.as_slice(),
                [
                    wasmparser::Operator::I32Const { .. },
                    wasmparser::Operator::I32Const { value: 0 },
                    wasmparser::Operator::I32Const { .. },
                    wasmparser::Operator::MemoryFill { mem: 0 },
                    wasmparser::Operator::End,
                ]
            ),
            "the {} engine's start function does more than zero its memory",
            spec.name
        );
    }
    Ok(Engine {
        types: encoded_items(&types)?,
        functions: encoded_items(&functions)?,
        tables: encoded_items(&tables)?,
        globals: encoded_items(&globals)?,
        elements: encoded_items(&elements)?,
        code,
        data: encoded_items(&data)?,
        data_count,
        memory: memory.with_context(|| format!("the {} engine has no memory", spec.name))?,
        exports,
    })
}

/// Link each engine into `module` whose placeholder memory the runtime
/// declares; return the module unchanged if it declares none.
pub(crate) fn link(module: Vec<u8>) -> Result<Vec<u8>> {
    ENGINES.iter().try_fold(module, |module, spec| link_with(module, false, spec))
}

/// Link as [`link`], but keep the marker exports: the REPL's later cells
/// import the first cell's engine memory and functions under those names.
pub(crate) fn link_shared(module: Vec<u8>) -> Result<Vec<u8>> {
    ENGINES.iter().try_fold(module, |module, spec| link_with(module, true, spec))
}

fn link_with(module: Vec<u8>, keep_exports: bool, spec: &Spec) -> Result<Vec<u8>> {
    // Index spaces and section ranges of the generated module.
    let mut sections: Vec<(u8, std::ops::Range<usize>)> = Vec::new();
    let mut type_count = 0u32;
    let mut func_type_params: Vec<Option<u32>> = Vec::new();
    let (mut functions, mut tables, mut memories, mut globals) = (0u32, 0u32, 0u32, 0u32);
    let mut defined_function_types = Vec::new();
    let mut element_count = 0u32;
    let mut data_count = 0u32;
    let mut placeholder = None;
    let mut stubs: HashMap<u32, &str> = HashMap::new();
    let mut bodies = Vec::new();
    let mut module_imports: HashMap<(String, String), u32> = HashMap::new();
    for payload in Parser::new(0).parse_all(&module) {
        let payload = payload?;
        if let Some((id, range)) = payload.as_section() {
            sections.push((id, range.start as usize..range.end as usize));
        }
        match payload {
            Payload::TypeSection(reader) => {
                for group in reader {
                    for ty in group?.into_types() {
                        type_count += 1;
                        func_type_params.push(match &ty.composite_type.inner {
                            wasmparser::CompositeInnerType::Func(func) => {
                                Some(func.params().len() as u32)
                            }
                            _ => None,
                        });
                    }
                }
            }
            Payload::ImportSection(reader) => {
                for import in reader.into_imports() {
                    let import = import?;
                    if matches!(import.ty, TypeRef::Func(_) | TypeRef::FuncExact(_)) {
                        module_imports.insert((import.module.to_owned(), import.name.to_owned()), functions);
                    }
                    match import.ty {
                        TypeRef::Func(_) | TypeRef::FuncExact(_) => functions += 1,
                        TypeRef::Table(_) => tables += 1,
                        TypeRef::Memory(_) => memories += 1,
                        TypeRef::Global(_) => globals += 1,
                        _ => {}
                    }
                }
            }
            Payload::FunctionSection(reader) => {
                for ty in reader {
                    defined_function_types.push(ty?);
                }
            }
            Payload::TableSection(reader) => tables += reader.count(),
            Payload::MemorySection(reader) => memories += reader.count(),
            Payload::GlobalSection(reader) => globals += reader.count(),
            Payload::ExportSection(reader) => {
                for export in reader {
                    let export = export?;
                    if export.name == spec.memory_export {
                        ensure!(export.kind == ExternalKind::Memory, "{} must be a memory", spec.memory_export);
                        placeholder = Some(export.index);
                    } else if let Some(name) = export.name.strip_prefix(spec.function_prefix) {
                        ensure!(export.kind == ExternalKind::Func, "{} must be a function", export.name);
                        stubs.insert(export.index, name);
                    }
                }
            }
            Payload::ElementSection(reader) => element_count = reader.count(),
            Payload::DataSection(reader) => data_count = reader.count(),
            Payload::CodeSectionEntry(body) => bodies.push(body),
            _ => {}
        }
    }
    let Some(placeholder) = placeholder else {
        return Ok(module);
    };
    let imported_functions = functions;
    functions += defined_function_types.len() as u32;
    let mut shift = Shift {
        types: type_count,
        functions,
        imports: Vec::new(),
        tables,
        memory: placeholder,
        globals,
        data: data_count,
        elements: element_count,
    };
    let mut engine = engine(spec, &mut shift, &module_imports)?;

    let mut out = Vec::with_capacity(module.len() + spec.module.len() * 2);
    out.extend_from_slice(&module[..8]);
    let mut contributed = vec![
        (1u8, std::mem::take(&mut engine.types)),
        (3, std::mem::take(&mut engine.functions)),
        (4, std::mem::take(&mut engine.tables)),
        (6, std::mem::take(&mut engine.globals)),
        (9, std::mem::take(&mut engine.elements)),
        (11, std::mem::take(&mut engine.data)),
    ];
    contributed.retain(|(_, (count, _))| *count != 0);
    let mut code_done = false;
    let mut emit_code = |out: &mut Vec<u8>| -> Result<()> {
        let mut code = wasm_encoder::CodeSection::new();
        for (offset, body) in bodies.iter().enumerate() {
            let index = imported_functions + offset as u32;
            if let Some(name) = stubs.get(&index) {
                let target = *engine
                    .exports
                    .get(name)
                    .with_context(|| format!("the {} engine does not export {name}", spec.name))?;
                let params = func_type_params
                    .get(defined_function_types[offset] as usize)
                    .copied()
                    .flatten()
                    .context("engine stub without a function type")?;
                let mut function = Function::new([]);
                for param in 0..params {
                    function.instruction(&Instruction::LocalGet(param));
                }
                function.instruction(&Instruction::Call(shift.function(target)));
                function.instruction(&Instruction::End);
                code.function(&function);
            } else {
                let range = body.range();
                code.raw(&module[range.start as usize..range.end as usize]);
            }
        }
        for (_, body) in &engine.code {
            shift.parse_function_body(&mut code, body.clone())?;
        }
        code.encode(out);
        Ok(())
    };
    // Insert engine sections the module lacks before the first later section.
    let flush = |out: &mut Vec<u8>,
                 contributed: &mut Vec<(u8, (u64, Vec<u8>))>,
                 before: usize|
     -> Result<()> {
        contributed.sort_by_key(|(id, _)| rank(*id));
        while contributed.first().is_some_and(|(id, _)| rank(*id) < before) {
            let (id, extra) = contributed.remove(0);
            append(out, id, &[], extra)?;
        }
        Ok(())
    };
    for (id, range) in &sections {
        let (id, range) = (*id, range.clone());
        let contents = &module[range];
        if id == 0 {
            section(&mut out, 0, contents);
            continue;
        }
        flush(&mut out, &mut contributed, rank(id))?;
        if id == 10 {
            out.push(10);
            let mut encoded = Vec::new();
            emit_code(&mut encoded)?;
            out.extend_from_slice(&encoded);
            code_done = true;
            continue;
        }
        match id {
            5 => {
                let mut memory_section = wasm_encoder::MemorySection::new();
                let reader = wasmparser::MemorySectionReader::new(wasmparser::BinaryReader::new(
                    contents, 0,
                ))?;
                let imported = memories - reader.count();
                for (index, memory) in reader.into_iter().enumerate() {
                    let memory = memory?;
                    if imported + index as u32 == placeholder {
                        memory_section.memory(engine.memory);
                    } else {
                        memory_section.memory(memory.into());
                    }
                }
                let (count, items) = encoded_items(&memory_section)?;
                let mut contents = Vec::new();
                leb(&mut contents, count);
                contents.extend_from_slice(&items);
                section(&mut out, 5, &contents);
            }
            7 => {
                let mut exports = wasm_encoder::ExportSection::new();
                let reader = wasmparser::ExportSectionReader::new(wasmparser::BinaryReader::new(
                    contents, 0,
                ))?;
                for export in reader {
                    let export = export?;
                    if keep_exports || !(export.name == spec.memory_export || export.name.starts_with(spec.function_prefix)) {
                        exports.export(export.name, export.kind.into(), export.index);
                    }
                }
                let mut encoded = Vec::new();
                exports.encode(&mut encoded);
                out.push(7);
                out.extend_from_slice(&encoded);
            }
            12 => {
                let (count, _) = read_leb(contents)?;
                let mut contents = Vec::new();
                leb(&mut contents, count + u64::from(engine.data_count));
                section(&mut out, 12, &contents);
            }
            _ => {
                if let Some(position) = contributed.iter().position(|(known, _)| *known == id) {
                    let (_, extra) = contributed.remove(position);
                    append(&mut out, id, contents, extra)?;
                } else {
                    section(&mut out, id, contents);
                }
            }
        }
    }
    ensure!(code_done, "module without a code section");
    flush(&mut out, &mut contributed, usize::MAX)?;
    Ok(out)
}
