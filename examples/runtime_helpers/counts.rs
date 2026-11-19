//! Optional measurement-only counters, injected after normal compilation.
//! No guest allocation, host call or cache publication occurs per helper entry.
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeMap, convert::Infallible};
use wasm_encoder::{
    Instruction as I,
    reencode::{self, Reencode},
};

pub struct Counted {
    pub wasm: Vec<u8>,
    pub names: Vec<String>,
}
impl Counted {
    pub fn report<T>(
        &self,
        store: &mut wasmtime::Store<T>,
        unit: &wasmtime::Instance,
    ) -> Result<serde_json::Value> {
        let rows = self
            .names
            .iter()
            .enumerate()
            .map(|(slot, name)| {
                let entries = unit
                    .get_global(&mut *store, &format!("probe-helper-{slot}"))
                    .context("helper counter export")?
                    .get(&mut *store)
                    .i64()
                    .context("helper counter type")?;
                Ok(serde_json::json!({"name":name, "entries":entries}))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(
            serde_json::json!({"rows":rows, "counter_bytes":self.names.len() * 8,
            "note":"Runtime entries are complete, including calls from dynamic units. Unit helper entries cover the initial unit only. Never use counted code for speed or memory measurements."}),
        )
    }
}

pub fn instrument(wasm: &[u8], runtime: bool) -> Result<Counted> {
    instrument_selected(wasm, runtime, |_| true)
}

pub fn instrument_selected(wasm: &[u8], runtime: bool, select: impl Fn(&str) -> bool) -> Result<Counted> {
    let mut imports = 0;
    let mut globals = 0;
    let mut named = BTreeMap::new();
    let mut number_type = None;
    let (mut has_globals, mut has_exports) = (false, false);
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload? {
            wasmparser::Payload::ImportSection(section) => {
                for import in section.into_imports() {
                    match import?.ty {
                        wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_) => {
                            imports += 1
                        }
                        wasmparser::TypeRef::Global(_) => globals += 1,
                        _ => {}
                    }
                }
            }
            wasmparser::Payload::GlobalSection(section) => {
                globals += section.count();
                has_globals = true;
            }
            wasmparser::Payload::ExportSection(_) => has_exports = true,
            wasmparser::Payload::CustomSection(section) if section.name() == "name" => {
                for subsection in wasmparser::NameSectionReader::new(wasmparser::BinaryReader::new(
                    section.data(),
                    section.data_offset(),
                )) {
                    let subsection = subsection?;
                    if let wasmparser::Name::Type(types) = &subsection {
                        for entry in types.clone() {
                            let entry = entry?;
                            if entry.name == "Number" {
                                number_type = Some(entry.index);
                            }
                        }
                    }
                    if let wasmparser::Name::Function(functions) = subsection {
                        for entry in functions {
                            let entry = entry?;
                            if select(entry.name) && (runtime
                                || entry.name.starts_with("fs_")
                                    && !entry.name.starts_with("fs_scalar_body_")
                                    && !entry.name.starts_with("fs_local_"))
                            {
                                named.insert(entry.index, entry.name.to_owned());
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if named.is_empty() {
        return Ok(Counted {
            wasm: wasm.to_vec(),
            names: Vec::new(),
        });
    }
    ensure!(
        has_globals && has_exports,
        "helper counter input needs globals and exports"
    );
    let mut names: Vec<_> = named.values().cloned().collect();
    let mut box_bins = BTreeMap::new();
    let mut arithmetic_bins = BTreeMap::new();
    let mut truth_bins = BTreeMap::new();
    for (&index, name) in &named {
        if name == "cast_ref_to_i32_bool" {
            truth_bins.insert(index, names.len() as u32);
            names.extend(
                ["number", "immediate", "undefined", "falsy-number"]
                    .map(|bin| format!("{name}/{bin}")),
            );
        }
    }
    for (&index, name) in &named {
        let labels: &[&str] = match name.as_str() {
            "fs_box_number" => &[
                "negative-integer-256",
                "pooled-positive",
                "positive-zero",
                "one",
            ],
            "fs_box_int32" => &["negative-integer-256", "positive-zero", "one"],
            _ => continue,
        };
        box_bins.insert(index, (names.len() as u32, name == "fs_box_int32"));
        names.extend(labels.iter().map(|label| format!("{name}/{label}")));
    }
    // Result-identity counters justify reuse guards before adding their cost
    // to every operation. Only this diagnostic module contains these roots.
    for (&index, name) in &named {
        if matches!(name.as_str(), "add" | "sub" | "mul" | "div") {
            arithmetic_bins.insert(index, (names.len() as u32, name.clone()));
            names.extend(["numbers", "same-left", "same-right"].map(|bin| format!("{name}/{bin}")));
        }
    }
    ensure!(
        (arithmetic_bins.is_empty() && truth_bins.is_empty()) || number_type.is_some(),
        "Number type name in helper diagnostic"
    );
    let slots = named
        .keys()
        .enumerate()
        .map(|(slot, &index)| (index, slot as u32))
        .collect();
    let mut counter = Counters {
        slots,
        global_base: globals,
        function: imports,
        box_bins,
        arithmetic_bins,
        truth_bins,
        number_type,
        counters: names.len() as u32,
    };
    let mut module = wasm_encoder::Module::new();
    counter.parse_core_module(&mut module, wasmparser::Parser::new(0), wasm)?;
    Ok(Counted {
        wasm: module.finish(),
        names,
    })
}

struct Counters {
    slots: BTreeMap<u32, u32>,
    global_base: u32,
    function: u32,
    box_bins: BTreeMap<u32, (u32, bool)>,
    arithmetic_bins: BTreeMap<u32, (u32, String)>,
    truth_bins: BTreeMap<u32, u32>,
    number_type: Option<u32>,
    counters: u32,
}
impl Reencode for Counters {
    type Error = Infallible;
    fn parse_global_section(
        &mut self,
        globals: &mut wasm_encoder::GlobalSection,
        section: wasmparser::GlobalSectionReader<'_>,
    ) -> Result<(), reencode::Error<Self::Error>> {
        reencode::utils::parse_global_section(self, globals, section)?;
        for _ in 0..self.counters {
            globals.global(
                wasm_encoder::GlobalType {
                    val_type: wasm_encoder::ValType::I64,
                    mutable: true,
                    shared: false,
                },
                &wasm_encoder::ConstExpr::i64_const(0),
            );
        }
        Ok(())
    }
    fn parse_export_section(
        &mut self,
        exports: &mut wasm_encoder::ExportSection,
        section: wasmparser::ExportSectionReader<'_>,
    ) -> Result<(), reencode::Error<Self::Error>> {
        reencode::utils::parse_export_section(self, exports, section)?;
        for slot in 0..self.counters {
            exports.export(
                &format!("probe-helper-{slot}"),
                wasm_encoder::ExportKind::Global,
                self.global_base + slot,
            );
        }
        Ok(())
    }
    fn parse_function_body(
        &mut self,
        code: &mut wasm_encoder::CodeSection,
        body: wasmparser::FunctionBody<'_>,
    ) -> Result<(), reencode::Error<Self::Error>> {
        let slot = self.slots.get(&self.function).copied();
        let box_bin = self.box_bins.get(&self.function).copied();
        let arithmetic_bin = self.arithmetic_bins.get(&self.function).cloned();
        let truth_bin = self.truth_bins.get(&self.function).copied();
        self.function += 1;
        let Some(slot) = slot else {
            return reencode::utils::parse_function_body(self, code, body);
        };
        let mut function = self.new_function_with_parsed_locals(&body)?;
        function
            .instruction(&I::GlobalGet(self.global_base + slot))
            .instruction(&I::I64Const(1))
            .instruction(&I::I64Add)
            .instruction(&I::GlobalSet(self.global_base + slot));
        if let Some(bin) = truth_bin {
            let number_type = self.number_type.expect("validated Number type name");
            function
                .instruction(&I::LocalGet(0))
                .instruction(&I::RefTestNonNull(wasm_encoder::HeapType::Concrete(
                    number_type,
                )))
                .instruction(&I::If(wasm_encoder::BlockType::Empty))
                .instruction(&I::GlobalGet(self.global_base + bin))
                .instruction(&I::I64Const(1))
                .instruction(&I::I64Add)
                .instruction(&I::GlobalSet(self.global_base + bin));
            for _ in 0..2 {
                function
                    .instruction(&I::LocalGet(0))
                    .instruction(&I::RefCastNonNull(wasm_encoder::HeapType::Concrete(
                        number_type,
                    )))
                    .instruction(&I::StructGet {
                        struct_type_index: number_type,
                        field_index: 0,
                    });
            }
            function
                .instruction(&I::F64Ne)
                .instruction(&I::LocalGet(0))
                .instruction(&I::RefCastNonNull(wasm_encoder::HeapType::Concrete(
                    number_type,
                )))
                .instruction(&I::StructGet {
                    struct_type_index: number_type,
                    field_index: 0,
                })
                .instruction(&I::F64Const(0.0.into()))
                .instruction(&I::F64Eq)
                .instruction(&I::I32Or)
                .instruction(&I::If(wasm_encoder::BlockType::Empty))
                .instruction(&I::GlobalGet(self.global_base + bin + 3))
                .instruction(&I::I64Const(1))
                .instruction(&I::I64Add)
                .instruction(&I::GlobalSet(self.global_base + bin + 3))
                .instruction(&I::End)
                .instruction(&I::End);
            for (offset, predicate) in [
                (
                    1,
                    I::RefTestNonNull(wasm_encoder::HeapType::Abstract {
                        shared: false,
                        ty: wasm_encoder::AbstractHeapType::I31,
                    }),
                ),
                (2, I::RefIsNull),
            ] {
                function
                    .instruction(&I::LocalGet(0))
                    .instruction(&predicate)
                    .instruction(&I::If(wasm_encoder::BlockType::Empty))
                    .instruction(&I::GlobalGet(self.global_base + bin + offset))
                    .instruction(&I::I64Const(1))
                    .instruction(&I::I64Add)
                    .instruction(&I::GlobalSet(self.global_base + bin + offset))
                    .instruction(&I::End);
            }
        }
        if let Some((bin, operation)) = arithmetic_bin {
            let number_type = self.number_type.expect("validated Number type name");
            for operand in 0..2 {
                function
                    .instruction(&I::LocalGet(operand))
                    .instruction(&I::RefTestNonNull(wasm_encoder::HeapType::Concrete(
                        number_type,
                    )));
            }
            function
                .instruction(&I::I32And)
                .instruction(&I::If(wasm_encoder::BlockType::Empty));
            function
                .instruction(&I::GlobalGet(self.global_base + bin))
                .instruction(&I::I64Const(1))
                .instruction(&I::I64Add)
                .instruction(&I::GlobalSet(self.global_base + bin));
            for operand in 0..2 {
                for input in 0..2 {
                    function
                        .instruction(&I::LocalGet(input))
                        .instruction(&I::RefCastNonNull(wasm_encoder::HeapType::Concrete(
                            number_type,
                        )))
                        .instruction(&I::StructGet {
                            struct_type_index: number_type,
                            field_index: 0,
                        });
                }
                function
                    .instruction(&match operation.as_str() {
                        "add" => I::F64Add,
                        "sub" => I::F64Sub,
                        "mul" => I::F64Mul,
                        "div" => I::F64Div,
                        _ => unreachable!(),
                    })
                    .instruction(&I::I64ReinterpretF64)
                    .instruction(&I::LocalGet(operand))
                    .instruction(&I::RefCastNonNull(wasm_encoder::HeapType::Concrete(
                        number_type,
                    )))
                    .instruction(&I::StructGet {
                        struct_type_index: number_type,
                        field_index: 0,
                    })
                    .instruction(&I::I64ReinterpretF64)
                    .instruction(&I::I64Eq)
                    .instruction(&I::If(wasm_encoder::BlockType::Empty))
                    .instruction(&I::GlobalGet(self.global_base + bin + operand + 1))
                    .instruction(&I::I64Const(1))
                    .instruction(&I::I64Add)
                    .instruction(&I::GlobalSet(self.global_base + bin + operand + 1))
                    .instruction(&I::End);
            }
            function.instruction(&I::End);
        }
        // Extra diagnostic counters measure how much allocation a signed
        // small-integer pool could remove. They never enter published caches.
        if let Some((bin, integer)) = box_bin {
            function.instruction(&I::LocalGet(0));
            if integer {
                function
                    .instruction(&I::I32Const(-256))
                    .instruction(&I::I32GeS)
                    .instruction(&I::LocalGet(0))
                    .instruction(&I::I32Const(0))
                    .instruction(&I::I32LtS);
            } else {
                function
                    .instruction(&I::F64Const((-256.0).into()))
                    .instruction(&I::F64Ge)
                    .instruction(&I::LocalGet(0))
                    .instruction(&I::F64Const(0.0.into()))
                    .instruction(&I::F64Lt)
                    .instruction(&I::I32And)
                    .instruction(&I::LocalGet(0))
                    .instruction(&I::F64Trunc)
                    .instruction(&I::LocalGet(0))
                    .instruction(&I::F64Eq);
            }
            function
                .instruction(&I::I32And)
                .instruction(&I::If(wasm_encoder::BlockType::Empty))
                .instruction(&I::GlobalGet(self.global_base + bin))
                .instruction(&I::I64Const(1))
                .instruction(&I::I64Add)
                .instruction(&I::GlobalSet(self.global_base + bin))
                .instruction(&I::End);
            if !integer {
                function
                    .instruction(&I::LocalGet(0))
                    .instruction(&I::I64ReinterpretF64)
                    .instruction(&I::I64Const(256.0_f64.to_bits() as i64))
                    .instruction(&I::I64LtU)
                    .instruction(&I::LocalGet(0))
                    .instruction(&I::F64Trunc)
                    .instruction(&I::LocalGet(0))
                    .instruction(&I::F64Eq)
                    .instruction(&I::I32And)
                    .instruction(&I::If(wasm_encoder::BlockType::Empty))
                    .instruction(&I::GlobalGet(self.global_base + bin + 1))
                    .instruction(&I::I64Const(1))
                    .instruction(&I::I64Add)
                    .instruction(&I::GlobalSet(self.global_base + bin + 1))
                    .instruction(&I::End);
            }
            // Distinguish frequent individual boxes before adding a guard to
            // every allocation. IEEE bits keep -0 out of the positive-zero bin.
            let start = if integer { 1 } else { 2 };
            for value in 0..2 {
                function.instruction(&I::LocalGet(0));
                if integer {
                    function
                        .instruction(&I::I32Const(value))
                        .instruction(&I::I32Eq);
                } else {
                    function
                        .instruction(&I::I64ReinterpretF64)
                        .instruction(&I::I64Const(f64::from(value).to_bits() as i64))
                        .instruction(&I::I64Eq);
                }
                function
                    .instruction(&I::If(wasm_encoder::BlockType::Empty))
                    .instruction(&I::GlobalGet(self.global_base + bin + start + value as u32))
                    .instruction(&I::I64Const(1))
                    .instruction(&I::I64Add)
                    .instruction(&I::GlobalSet(self.global_base + bin + start + value as u32))
                    .instruction(&I::End);
            }
        }
        let mut reader = body.get_operators_reader()?;
        while !reader.eof() {
            function.instruction(&self.parse_instruction(&mut reader)?);
        }
        code.function(&function);
        Ok(())
    }
}
