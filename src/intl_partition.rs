//! Split the embedded Rust Wasm guest at its operation entry points. A function
//! reachable from more than one part lives in the common module. The remaining
//! functions belong to exactly one part. All parts share the common module's
//! linear memory, stack pointer and indirect-call table.
use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeSet;
use wasm_encoder::reencode::{Error as ReencodeError, Reencode};
use wasm_encoder::{
    CodeSection, ConstExpr, ElementSection, Elements, EntityType, ExportKind, ExportSection,
    FunctionSection, GlobalSection, ImportSection, Instruction, Module, RawSection, StartSection,
    TableSection,
};
use wasmparser::{ExternalKind, Operator, Parser, Payload, TypeRef};

pub(crate) const COMMON_IMPORT: &str = "ferroscript:intl-common";
pub(crate) const LATE_IMPORT: &str = "ferroscript:intl-late";
pub(crate) const DISPATCH: &str = "fs_intl_call";
pub(crate) const CALLS: [&str; 11] = [
    "fs_intl_locale_basic",
    "fs_intl_number",
    "fs_intl_datetime",
    "fs_intl_collator",
    "fs_intl_list",
    "fs_intl_relative",
    "fs_intl_displaynames",
    "fs_intl_segmenter",
    "fs_intl_locale_info",
    "fs_intl_values",
    "fs_intl_duration",
];
pub(crate) const NAMES: [&str; CALLS.len()] = [
    "Intl",
    "IntlNumber",
    "IntlDateTime",
    "IntlCollator",
    "IntlList",
    "IntlRelative",
    "IntlDisplayNames",
    "IntlSegmenter",
    "IntlLocale",
    "IntlValues",
    "IntlDuration",
];
pub(crate) const IO: [&str; 4] = [
    "fs_intl_io",
    "fs_intl_text",
    "fs_intl_output",
    "fs_intl_output_length",
];

const COMMON: u8 = 0;
const UNREACHABLE: u8 = u8::MAX;
pub(crate) const MEMORY_EXPORT: &str = "ferroscript.intl.memory";

pub(crate) type Parts = u16;
pub(crate) const ALL: Parts = (1 << CALLS.len()) - 2;

pub(crate) fn part_for(op: i32) -> usize {
    match op {
        100..=799 => (op / 100) as usize,
        12..=16 | 18 => 8,
        19 => 9,
        20 => 10,
        _ => 0,
    }
}

pub(crate) fn late_slot(table_len: u64, part: usize) -> u64 {
    table_len - CALLS.len() as u64 + part as u64
}

struct References {
    functions: Vec<u32>,
    types: Vec<u32>,
}
struct Guest<'a> {
    sections: Vec<RawSection<'a>>,
    imports: Vec<wasmparser::Import<'a>>,
    types: Vec<u32>,
    bodies: Vec<wasmparser::FunctionBody<'a>>,
    exports: Vec<wasmparser::Export<'a>>,
    table: wasmparser::TableType,
    elements: Vec<(u32, u32)>,
    globals: Vec<wasmparser::Global<'a>>,
    start: Option<u32>,
}

impl<'a> Guest<'a> {
    fn read(bytes: &'a [u8]) -> Result<Self> {
        let mut sections = Vec::new();
        let mut imports = Vec::new();
        let mut types = Vec::new();
        let mut bodies = Vec::new();
        let mut exports = Vec::new();
        let mut table = None;
        let mut elements = Vec::new();
        let mut globals = Vec::new();
        let mut start = None;
        for payload in Parser::new(0).parse_all(bytes) {
            let payload = payload?;
            if let Some((id, range)) = payload.as_section() {
                if matches!(id, 1 | 11) {
                    sections.push(RawSection {
                        id,
                        data: &bytes[range.start as usize..range.end as usize],
                    });
                }
            }
            match payload {
                Payload::TypeSection(_) | Payload::DataSection(_) => {}
                Payload::ImportSection(reader) => {
                    for import in reader.into_imports() {
                        let import = import?;
                        match import.ty {
                            TypeRef::Func(ty) => types.push(ty),
                            TypeRef::Memory(_) => {}
                            _ => bail!("unexpected Intl import"),
                        }
                        imports.push(import);
                    }
                }
                Payload::FunctionSection(reader) => {
                    types.extend(
                        reader
                            .into_iter()
                            .collect::<std::result::Result<Vec<_>, _>>()?,
                    );
                }
                Payload::CodeSectionEntry(body) => bodies.push(body),
                Payload::StartSection { func, .. } => start = Some(func),
                Payload::ExportSection(reader) => {
                    exports = reader
                        .into_iter()
                        .collect::<std::result::Result<Vec<_>, _>>()?;
                }
                Payload::TableSection(reader) => {
                    for item in reader {
                        let item = item?;
                        ensure!(table.is_none(), "Intl must have one table");
                        ensure!(
                            matches!(item.init, wasmparser::TableInit::RefNull),
                            "Intl table initializer"
                        );
                        table = Some(item.ty);
                    }
                }
                Payload::GlobalSection(reader) => {
                    globals = reader
                        .into_iter()
                        .collect::<std::result::Result<Vec<_>, _>>()?;
                }
                Payload::ElementSection(reader) => {
                    for element in reader {
                        let element = element?;
                        let wasmparser::ElementKind::Active {
                            table_index,
                            offset_expr,
                        } = element.kind
                        else {
                            bail!("Intl element segment must be active");
                        };
                        ensure!(table_index.unwrap_or(0) == 0, "unexpected Intl table index");
                        let mut operators = offset_expr.get_operators_reader();
                        let Operator::I32Const { value } = operators.read()? else {
                            bail!("Intl element offset must be constant");
                        };
                        ensure!(
                            matches!(operators.read()?, Operator::End),
                            "Intl element offset expression"
                        );
                        let wasmparser::ElementItems::Functions(functions) = element.items else {
                            bail!("unexpected Intl element expressions");
                        };
                        for (slot, function) in (value as u32..).zip(functions) {
                            elements.push((slot, function?));
                        }
                    }
                }
                Payload::Version { .. }
                | Payload::CodeSectionStart { .. }
                | Payload::CustomSection(_)
                | Payload::End(_) => {}
                _ => bail!(
                    "unexpected section in embedded Intl guest: {:?}",
                    payload.as_section()
                ),
            }
        }
        let table = table.context("Intl must define its indirect-call table")?;
        Ok(Self {
            sections,
            imports,
            types,
            bodies,
            exports,
            table,
            elements,
            globals,
            start,
        })
    }

    fn imported_functions(&self) -> usize {
        self.types.len() - self.bodies.len()
    }

    fn references(&self) -> Result<Vec<References>> {
        self.bodies
            .iter()
            .map(|body| {
                let mut functions = Vec::new();
                let mut types = Vec::new();
                for op in body.get_operators_reader()? {
                    match op? {
                        Operator::Call { function_index } => functions.push(function_index),
                        Operator::CallIndirect {
                            type_index,
                            table_index: 0,
                        } => types.push(type_index),
                        Operator::RefFunc { .. }
                        | Operator::ReturnCall { .. }
                        | Operator::ReturnCallIndirect { .. }
                        | Operator::CallRef { .. }
                        | Operator::ReturnCallRef { .. }
                        | Operator::CallIndirect { .. }
                        | Operator::TableSet { .. }
                        | Operator::TableGrow { .. }
                        | Operator::TableFill { .. }
                        | Operator::TableGet { .. }
                        | Operator::TableSize { .. }
                        | Operator::TableCopy { .. }
                        | Operator::TableInit { .. }
                        | Operator::ElemDrop { .. }
                        | Operator::MemoryInit { .. }
                        | Operator::DataDrop { .. } => {
                            bail!(
                                "unsupported dispatch or segment operator in embedded Intl guest"
                            );
                        }
                        _ => {}
                    }
                }
                Ok(References { functions, types })
            })
            .collect()
    }

    fn root(&self, name: &str) -> Result<u32> {
        self.exports
            .iter()
            .find(|e| e.kind == ExternalKind::Func && e.name == name)
            .map(|e| e.index)
            .with_context(|| format!("missing Intl root {name}"))
    }

    fn owners(&self, references: &[References]) -> Result<Vec<u8>> {
        let imports = self.imported_functions();
        let mut owners = vec![UNREACHABLE; self.types.len()];
        let mut seen = vec![false; self.types.len()];
        for (part, root) in CALLS.iter().enumerate() {
            seen.fill(false);
            let mut pending = vec![self.root(root)?];
            if part == usize::from(COMMON) {
                pending.extend(self.start);
                for name in IO {
                    pending.push(self.root(name)?);
                }
            }
            while let Some(index) = pending.pop() {
                let i = index as usize;
                if i < imports || std::mem::replace(&mut seen[i], true) {
                    continue;
                }
                owners[i] = if owners[i] == UNREACHABLE {
                    part as u8
                } else {
                    COMMON
                };
                let refs = &references[i - imports];
                pending.extend(&refs.functions);
                if !refs.types.is_empty() {
                    // Rust emits one fixed function table. Take all targets
                    // for each indirect signature (the type section is
                    // checked to use unique structural function signatures).
                    pending.extend(self.elements.iter().filter_map(|&(_, f)| {
                        refs.types.contains(&self.types[f as usize]).then_some(f)
                    }));
                }
            }
        }
        Ok(owners)
    }

    fn module(&self, part: usize, selected: Parts, owners: &[u8], common: &[u32]) -> Result<Vec<u8>> {
        let mut module = Module::new();
        module.section(&self.sections[0]); // identical type indices in every part
        let imports = self.imported_functions();
        ensure!(
            self.types.len() == owners.len(),
            "invalid Intl partition plan"
        );
        let fused = part == 0 && selected != 0;
        let owns = |owner: u8| usize::from(owner) == part
            || (fused && owner != UNREACHABLE && selected & (1 << owner) != 0);
        let dispatch = fused.then(|| self.root(DISPATCH)).transpose()?;
        let mut defined = owners
            .iter()
            .enumerate()
            .filter_map(|(index, &owner)| owns(owner).then_some(index as u32))
            .collect::<Vec<_>>();
        defined.extend(dispatch);

        let original_table = mapper_table_size(self.table)?;
        let mut mapper = FunctionIndices {
            indices: vec![None; self.types.len()],
            table: if part == 0 { &[] } else { common },
            table_offset: original_table,
            types: &self.types,
            late: Vec::new(),
        };
        let mut table = mapper.table_type(self.table)?;
        table.minimum += common.len() as u64;
        // Sides must accept either form of the core's table. Only a
        // fused core uses the extra slots, initially wired to the loader.
        if fused {
            table.minimum += CALLS.len() as u64;
        }
        table.maximum = Some(table.minimum);
        let mut import_section = ImportSection::new();
        for import in &self.imports {
            match import.ty {
                TypeRef::Func(ty) => {
                    import_section.import(import.module, import.name, EntityType::Function(ty));
                }
                TypeRef::Memory(ty) => {
                    import_section.import(
                        import.module,
                        import.name,
                        EntityType::Memory(ty.into()),
                    );
                }
                _ => unreachable!(),
            }
        }
        if fused {
            let dispatcher = self.types[dispatch.unwrap() as usize];
            import_section.import(LATE_IMPORT, "dispatch", EntityType::Function(dispatcher));
            for (index, name) in CALLS.iter().enumerate().skip(1) {
                if selected & (1 << index) == 0 {
                    let root = self.root(name)?;
                    ensure!(self.types[root as usize] == dispatcher, "Intl dispatch signature");
                    mapper.late.push((root, i32::try_from(late_slot(table.minimum, index))?));
                }
            }
        }
        for i in 0..imports {
            mapper.indices[i] = Some(i as u32);
        }
        let mut next = imports as u32 + u32::from(fused);
        if part != usize::from(COMMON) {
            import_section.import(COMMON_IMPORT, "table", EntityType::Table(wasm_encoder::TableType {
                maximum: Some(table.minimum + CALLS.len() as u64),
                ..table
            }));
            for (index, global) in self.globals.iter().enumerate() {
                import_section.import(
                    COMMON_IMPORT,
                    &global_name(index),
                    EntityType::Global(global.ty.try_into()?),
                );
            }
        }
        module.section(&import_section);

        let mut function_section = FunctionSection::new();
        for &f in &defined {
            function_section.function(self.types[f as usize]);
            mapper.indices[f as usize] = Some(next);
            next += 1;
        }
        module.section(&function_section);

        let mut exports = ExportSection::new();
        exports.export(MEMORY_EXPORT, ExportKind::Memory, 0);
        let root = self.root(CALLS[part])?;
        if part == usize::from(COMMON) {
            let mut table_section = TableSection::new();
            table_section.table(table);
            module.section(&table_section);
            exports.export("table", ExportKind::Table, 0);

            let mut globals = GlobalSection::new();
            for (index, global) in self.globals.iter().enumerate() {
                globals.global(
                    global.ty.try_into()?,
                    &mapper.const_expr(global.init_expr.clone())?,
                );
                exports.export(&global_name(index), ExportKind::Global, index as u32);
            }
            module.section(&globals);
            for name in IO {
                exports.export(
                    name,
                    ExportKind::Func,
                    mapper.function_index(self.root(name)?)?,
                );
            }
            for (function, import) in self
                .imports
                .iter()
                .filter(|i| matches!(i.ty, TypeRef::Func(_)))
                .enumerate()
            {
                // Link all parts to the same host functions. Re-exporting an
                // import doesn't create native code or an additional closure.
                exports.export(import.name, ExportKind::Func, function as u32);
            }
        }
        if let Some(dispatch) = dispatch {
            exports.export(DISPATCH, ExportKind::Func, mapper.function_index(dispatch)?);
        } else {
            exports.export(CALLS[part], ExportKind::Func, mapper.function_index(root)?);
        }
        module.section(&exports);
        if part == usize::from(COMMON)
            && let Some(start) = self.start
        {
            module.section(&StartSection {
                function_index: mapper.function_index(start)?,
            });
        }

        let mut elements = ElementSection::new();
        let mut run = Vec::new();
        let mut first = 0;
        let mut append = |start, functions: &[u32]| {
            if !functions.is_empty() {
                elements.active(
                    None,
                    &ConstExpr::i32_const(start as i32),
                    Elements::Functions(std::borrow::Cow::Borrowed(functions)),
                );
            }
        };
        for &(slot, f) in &self.elements {
            if !owns(owners[f as usize]) {
                continue;
            }
            if slot != first + run.len() as u32 {
                append(first, &run);
                run.clear();
                first = slot;
            }
            run.push(mapper.function_index(f)?);
        }
        append(first, &run);
        if part == 0 {
            let funcs = common
                .iter()
                .map(|&f| mapper.function_index(f))
                .collect::<std::result::Result<Vec<_>, _>>()?;
            elements.active(
                None,
                &ConstExpr::i32_const(original_table),
                Elements::Functions(funcs.into()),
            );
            if fused {
                elements.active(
                    None,
                    &ConstExpr::i32_const(i32::try_from(late_slot(table.minimum, 0))?),
                    Elements::Functions(std::borrow::Cow::Borrowed(&[imports as u32; CALLS.len()])),
                );
            }
        }
        if !elements.is_empty() {
            module.section(&elements);
        }
        let mut code = CodeSection::new();
        for f in defined {
            mapper.parse_function_body(&mut code, self.bodies[f as usize - imports].clone())?;
        }
        module.section(&code);
        if part == usize::from(COMMON) {
            for section in &self.sections[1..] {
                module.section(section);
            }
        }
        Ok(module.finish())
    }
}

struct FunctionIndices<'a> {
    indices: Vec<Option<u32>>,
    table: &'a [u32],
    table_offset: i32,
    types: &'a [u32],
    late: Vec<(u32, i32)>,
}

impl Reencode for FunctionIndices<'_> {
    type Error = std::io::Error;
    fn function_index(&mut self, f: u32) -> Result<u32, ReencodeError<Self::Error>> {
        self.indices[f as usize].ok_or_else(|| {
            ReencodeError::UserError(std::io::Error::other(format!("unmapped Intl function {f}")))
        })
    }

    fn parse_function_body(
        &mut self,
        code: &mut CodeSection,
        body: wasmparser::FunctionBody<'_>,
    ) -> Result<(), ReencodeError<Self::Error>> {
        let mut function = self.new_function_with_parsed_locals(&body)?;
        let mut operators = body.get_operators_reader()?;
        while !operators.eof() {
            let operator = operators.read()?;
            if let Operator::Call { function_index } = operator
                && self.indices[function_index as usize].is_none()
                && let Some(slot) = self.table.binary_search(&function_index).ok()
                    .map(|slot| self.table_offset + slot as i32)
                    .or_else(|| self.late.iter().find_map(|&(root, slot)| (root == function_index).then_some(slot)))
            {
                function.instruction(&Instruction::I32Const(slot));
                function.instruction(&Instruction::CallIndirect {
                    type_index: self.types[function_index as usize],
                    table_index: 0,
                });
            } else {
                function.instruction(&self.instruction(operator)?);
            }
        }
        code.function(&function);
        Ok(())
    }
}

fn global_name(index: usize) -> String {
    format!("g{index}")
}

fn mapper_table_size(table: wasmparser::TableType) -> Result<i32> {
    ensure!(!table.table64, "unexpected Intl table64");
    Ok(i32::try_from(table.initial)?)
}

pub(crate) fn module(bytes: &[u8], part: usize, owners: &[u8], common: &[u32]) -> Result<Vec<u8>> {
    Guest::read(bytes)?.module(part, 0, owners, common)
}

pub(crate) fn fused(bytes: &[u8], parts: Parts, owners: &[u8], common: &[u32]) -> Result<Vec<u8>> {
    if parts == ALL {
        return Ok(bytes.to_vec());
    }
    Guest::read(bytes)?.module(0, parts | 1, owners, common)
}

/// Build-time work. Scan each function once, then retain only one owner byte
/// per function and the inter-part import indices. The loader never scans the
/// unrelated operators or rebuilds the dependency graph.
pub(crate) fn plan(bytes: &[u8]) -> Result<(Vec<u8>, Vec<u32>)> {
    for payload in Parser::new(0).parse_all(bytes) {
        if let Payload::TypeSection(reader) = payload? {
            let mut signatures = std::collections::HashSet::new();
            for signature in reader.into_iter_err_on_gc_types() {
                ensure!(
                    signatures.insert(signature?),
                    "duplicate Intl table signature"
                );
            }
        }
    }
    let guest = Guest::read(bytes)?;
    let mut slots = BTreeSet::new();
    ensure!(
        guest
            .elements
            .iter()
            .all(|(slot, _)| u64::from(*slot) < guest.table.initial && slots.insert(slot)),
        "invalid Intl table initializers"
    );
    let refs = guest.references()?;
    let owners = guest.owners(&refs)?;
    let mut shared = BTreeSet::new();
    let imports = guest.imported_functions();
    for (i, refs) in refs.iter().enumerate() {
        let part = owners[imports + i];
        if matches!(part, COMMON | UNREACHABLE) {
            continue;
        }
        for &target in &refs.functions {
            if owners[target as usize] == COMMON {
                shared.insert(target);
            }
        }
    }
    for (part, root) in CALLS.iter().enumerate().skip(1) {
        let f = guest.root(root)?;
        ensure!(
            owners[f as usize] == part as u8,
            "overlapping Intl entry roots"
        );
    }
    let original_table = mapper_table_size(guest.table)?;
    ensure!(
        i32::MAX - original_table >= i32::try_from(shared.len())?,
        "Intl table too large"
    );
    Ok((owners, shared.into_iter().collect()))
}
