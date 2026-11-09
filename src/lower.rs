//! Wasm emission from the owned, checked IR. Number values are f64; closed
//! records have immutable GC fields. Escaping records use JAWSM from creation.
use anyhow::{Result, ensure};
use jawsm::WasmTranslator;
use tarnik_ast::{Nullable, StructField, WasmType, WatFunction, WatInstruction as W};

use crate::ir::{self, BinaryOp, CompareOp, Expression, ExpressionKind, Program, Statement, Type};

pub fn lower(program: &Program, translator: &mut WasmTranslator) -> Result<Vec<(String, String)>> {
    lower_with_listings(program, translator, true)
}

/// Execution-only compilation does not need per-function WAT receipts.
pub(crate) fn lower_native(program: &Program, translator: &mut WasmTranslator) -> Result<()> {
    lower_with_listings(program, translator, false).map(|_| ())
}

fn lower_with_listings(program: &Program, translator: &mut WasmTranslator, listings_needed: bool) -> Result<Vec<(String, String)>> {
    crate::buffers::emit(translator, !program.buffers.is_empty());
    let sites: Vec<_> = program
        .records
        .iter()
        .enumerate()
        .filter_map(|(site, record)| {
            (!record.escapes && !record.scalar_replaced && record.group == site).then_some(site)
        })
        .collect();
    let mut vertices = vec![usize::MAX; program.records.len()];
    for (vertex, &site) in sites.iter().enumerate() {
        vertices[site] = vertex;
    }
    let edges: Vec<Vec<usize>> = sites
        .iter()
        .map(|&site| {
            program.records[site]
                .fields
                .iter()
                .filter_map(|(_, ty)| {
                    ty.record_id().and_then(|id| {
                        let vertex = vertices[program.records[id].group];
                        (vertex != usize::MAX).then_some(vertex)
                    })
                })
                .collect()
        })
        .collect();
    for component in crate::shapes::components(&edges) {
        if component.len() == 1 && !edges[component[0]].contains(&component[0]) {
            let (name, ty) = record_type(sites[component[0]], program);
            translator.module.add_type(name, ty);
        } else {
            let types = component
                .iter()
                .map(|&vertex| record_type(sites[vertex], program))
                .collect();
            translator
                .module
                .types
                .push(tarnik_ast::TypeDefinition::Rec(types));
        }
    }
    crate::arrays::emit_types_and_helpers(program, translator);
    let mut listings = Vec::new();
    for (index, function) in program.functions.iter().enumerate() {
        let function_wat =
            emit_function(program, function, &format!("typed_fn_{index}"), translator)?;
        if listings_needed {
            listings.push((function.name.clone(), function_wat.to_string()));
        }
        translator.module.add_function(function_wat);
    }
    let main = emit_function(program, &program.main, "typed_main", translator)?;
    translator.module.add_function(main);
    translator
        .function_stack
        .last_mut()
        .unwrap()
        .add_instruction(W::call("$typed_main"));
    Ok(listings)
}

fn record_type(site: usize, program: &Program) -> (tarnik_ast::Name, WasmType) {
    let record = &program.records[site];
    let fields = program.shapes[record.shape]
        .fields
        .iter()
        .enumerate()
        .map(|(index, (name, _))| StructField {
            name: Some(field_name(index).into()),
            ty: wasm_type(
                &record.fields.iter().find(|(n, _)| n == name).unwrap().1,
                program,
            ),
            mutable: program.shapes[record.shape].class.is_some(),
        })
        .collect();
    (record_name(site).into(), WasmType::Struct(fields))
}

fn record_name(site: usize) -> String {
    format!("$fs_record_{site}")
}
fn field_name(index: usize) -> String {
    format!("$field_{index}")
}

pub(crate) fn wasm_type(ty: &Type, program: &Program) -> WasmType {
    match ty {
        Type::Null => WasmType::NullRef,
        Type::Nullable(inner) => match wasm_type(inner, program) {
            WasmType::Ref(name, _) => WasmType::Ref(name, Nullable::True),
            _ => WasmType::Anyref,
        },
        Type::Void => unreachable!("void is not a value representation"),
        Type::Number => WasmType::F64,
        Type::Buffer(_) => WasmType::Ref("$fs_buffer".into(), Nullable::False),
        Type::Record(site) if !program.records[*site].escapes => WasmType::Ref(
            record_name(program.records[*site].group).into(),
            Nullable::False,
        ),
        Type::Array { id, .. } => WasmType::Ref(
            crate::arrays::name(program.arrays[*id].group).into(),
            Nullable::False,
        ),
        Type::String | Type::Record(_) => WasmType::Anyref,
    }
}

fn local_name(function: &ir::Function, id: usize) -> String {
    let name: String = function.locals[id]
        .name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("$local_{id}_{name}")
}

fn emit_function(
    program: &Program,
    source: &ir::Function,
    name: &str,
    translator: &mut WasmTranslator,
) -> Result<WatFunction> {
    let mut function = WatFunction::new(name);
    if let Some(result) = &source.return_type
        && *result != Type::Void
    {
        function.add_result(wasm_type(result, program));
    }
    for (id, local) in source.locals.iter().enumerate() {
        let name = local_name(source, id);
        if id < source.parameters {
            function.add_param(name, &wasm_type(&local.ty, program));
        } else {
            function.add_local_exact(name, wasm_type(&local.ty, program));
        }
    }
    let mut emitter = Emitter {
        program,
        source,
        translator,
        function: &mut function,
        next_loop: 0,
    };
    emitter.statements(&source.body)?;
    Ok(function)
}

struct Emitter<'a> {
    program: &'a Program,
    source: &'a ir::Function,
    translator: &'a mut WasmTranslator,
    function: &'a mut WatFunction,
    next_loop: usize,
}

impl Emitter<'_> {
    fn emit(&mut self, instruction: W) {
        self.function.add_instruction(instruction);
    }

    fn box_value(&mut self, ty: &Type) -> Result<()> {
        match ty {
            Type::Null => {
                self.emit(W::Drop);
                self.emit(W::i32_const(2));
                self.emit(W::RefI31);
            }
            Type::Nullable(inner) => {
                ensure!(
                    !matches!(inner.as_ref(), Type::Buffer(_)),
                    "native buffer at generic boundary"
                );
                if let Some(site) = inner.record_id() {
                    ensure!(
                        self.program.records[site].escapes,
                        "native record at generic boundary"
                    );
                }
                let temp = self.function.add_local("$boxed_nullable", WasmType::Anyref);
                self.emit(W::local_tee(&temp));
                self.emit(W::ref_test(WasmType::NullRef));
                self.emit(W::r#if(
                    vec![W::i32_const(2), W::RefI31, W::local_set(&temp)],
                    None,
                ));
                self.emit(W::local_get(temp));
            }
            Type::Void | Type::Buffer(_) => {
                anyhow::bail!("native buffer or void at generic boundary")
            }
            Type::Number => self.emit(W::call("$new_number")),
            Type::Record(site) => ensure!(
                self.program.records[*site].escapes,
                "internal error: a native record reached a generic boundary"
            ),
            Type::String => {}
            Type::Array { .. } => {
                anyhow::bail!("internal error: native collection at generic boundary")
            }
        }
        Ok(())
    }

    fn coerced(&mut self, value: &Expression, expected: &Type) -> Result<()> {
        self.expression(value)?;
        if matches!(expected, Type::Nullable(inner) if matches!(inner.as_ref(), Type::Number))
            && value.ty == Type::Number
        {
            self.emit(W::call("$new_number"));
        }
        Ok(())
    }

    fn unbox_nullable(&mut self) {
        let temp = self
            .function
            .add_local("$unboxed_nullable", WasmType::Anyref);
        self.emit(W::local_tee(&temp));
        self.emit(W::call("$is_null_or_undefined"));
        self.emit(W::r#if(vec![W::ref_null_any(), W::local_set(&temp)], None));
        self.emit(W::local_get(temp));
    }

    fn require_nonnull(&mut self, nullable: &Type, result: &Type) {
        let temp = self
            .function
            .add_local("$nullable", wasm_type(nullable, self.program));
        self.emit(W::local_tee(&temp));
        self.emit(W::ref_test(WasmType::NullRef));
        let error = self.null_error();
        self.emit(W::r#if(error, None));
        self.emit(W::local_get(temp));
        if *result == Type::Number {
            self.emit(W::ref_cast(WasmType::Ref(
                "$Number".into(),
                Nullable::False,
            )));
            self.emit(W::struct_get("$Number", "$value"));
        } else if matches!(wasm_type(result, self.program), WasmType::Ref(..)) {
            self.emit(W::ref_cast(wasm_type(result, self.program)));
        }
    }

    fn null_error(&mut self) -> Vec<W> {
        let (kind, _) = self.translator.insert_data_string("TypeError");
        let (offset, length) = self
            .translator
            .insert_data_string("Cannot access a property of null");
        vec![
            W::i32_const(kind),
            W::i32_const(offset),
            W::i32_const(length),
            W::call("$new_static_string"),
            W::call("$ToString"),
            W::call("$create_error"),
            W::throw("$JSException"),
        ]
    }

    fn statements(&mut self, statements: &[Statement]) -> Result<()> {
        for statement in statements {
            self.statement(statement)?;
        }
        Ok(())
    }

    fn statement(&mut self, statement: &Statement) -> Result<()> {
        match statement {
            Statement::FieldWrite {
                object,
                index,
                value,
            } => {
                let Type::Record(site) = object.ty else {
                    unreachable!()
                };
                let record = &self.program.records[site];
                ensure!(
                    !record.escapes,
                    "class instances cannot escape to the generic runtime"
                );
                let name = &record.fields[*index].0;
                let slot = self.program.shapes[record.shape]
                    .fields
                    .iter()
                    .position(|(n, _)| n == name)
                    .unwrap();
                if let ExpressionKind::NonNull(receiver) = &object.kind {
                    // PutValue checks the receiver after evaluating the RHS.
                    self.expression(receiver)?;
                    let saved_receiver = self
                        .function
                        .add_local("$write_receiver", wasm_type(&receiver.ty, self.program));
                    self.emit(W::local_set(&saved_receiver));
                    self.coerced(value, &record.fields[*index].1)?;
                    let saved_value = self.function.add_local(
                        "$write_value",
                        wasm_type(&record.fields[*index].1, self.program),
                    );
                    self.emit(W::local_set(&saved_value));
                    self.emit(W::local_get(saved_receiver));
                    self.require_nonnull(&receiver.ty, &object.ty);
                    self.emit(W::local_get(saved_value));
                } else {
                    self.expression(object)?;
                    self.coerced(value, &record.fields[*index].1)?;
                }
                self.emit(W::StructSet(
                    record_name(record.group).into(),
                    field_name(slot).into(),
                ));
            }
            Statement::If {
                condition,
                then_body,
                else_body,
            } => {
                self.condition(condition)?;
                let start = self.function.body.borrow().len();
                self.statements(then_body)?;
                let yes = self.function.body.borrow_mut().split_off(start);
                self.statements(else_body)?;
                let no = self.function.body.borrow_mut().split_off(start);
                self.emit(W::r#if(yes, Some(no)));
            }
            Statement::BufferWrite {
                buffer,
                index,
                value,
            } => {
                self.expression(buffer)?;
                self.expression(index)?;
                self.emit(W::I32TruncF64U);
                self.expression(value)?;
                self.emit(W::ArraySet("$fs_buffer".into()));
            }
            Statement::Bind(id, value) | Statement::Assign(id, value) => {
                self.coerced(value, &self.source.locals[*id].ty)?;
                self.emit(W::local_set(local_name(self.source, *id)));
            }
            Statement::Evaluate(value) => {
                self.expression(value)?;
                if value.ty != Type::Void {
                    self.emit(W::Drop);
                }
            }
            Statement::Log(value) => {
                self.expression(value)?;
                self.box_value(&value.ty)?;
                self.emit(W::call("$create_arguments_1"));
                self.emit(W::call("$log"));
            }
            Statement::Return(value) => {
                self.coerced(value, self.source.return_type.as_ref().unwrap())?;
                self.emit(W::Return);
            }
            Statement::Block(body) => self.statements(body)?,
            Statement::Push { array, value } => {
                let Type::Array { id, .. } = array.ty else {
                    unreachable!()
                };
                self.expression(array)?;
                self.coerced(value, &self.program.arrays[id].element)?;
                self.emit(W::call(crate::arrays::push_name(
                    self.program.arrays[id].group,
                )));
            }
            Statement::ForEach {
                array,
                binding,
                body,
            } => {
                let Type::Array { id, .. } = array.ty else {
                    unreachable!()
                };
                let group = self.program.arrays[id].group;
                let data_type = crate::arrays::data_name(group);
                let data = self.function.add_local(
                    "$iteration_data",
                    WasmType::Ref(data_type.clone().into(), Nullable::False),
                );
                let length = self.function.add_local("$iteration_length", WasmType::I32);
                let index = self.function.add_local("$iteration_index", WasmType::I32);
                let receiver = self
                    .function
                    .add_local("$iteration_array", wasm_type(&array.ty, self.program));
                self.expression(array)?;
                self.emit(W::local_set(&receiver));
                self.emit(W::local_get(&receiver));
                self.emit(W::struct_get(crate::arrays::name(group), "$data"));
                self.emit(W::local_set(&data));
                self.emit(W::local_get(&receiver));
                self.emit(W::struct_get(crate::arrays::name(group), "$length"));
                self.emit(W::local_set(&length));
                self.emit(W::i32_const(0));
                self.emit(W::local_set(&index));
                let loop_id = self.next_loop;
                self.next_loop += 1;
                let done = format!("$each_done_{loop_id}");
                let again = format!("$each_loop_{loop_id}");
                let start = self.function.body.borrow().len();
                self.emit(W::local_get(&index));
                self.emit(W::local_get(&length));
                self.emit(W::I32GeU);
                self.emit(W::br_if(&done));
                self.emit(W::local_get(&data));
                self.emit(W::local_get(&index));
                self.emit(W::ArrayGet(data_type.into()));
                let element = &self.program.arrays[id].element;
                if let WasmType::Ref(_, Nullable::False) = wasm_type(element, self.program) {
                    // Only the initialized prefix can be read, and push accepts
                    // exactly this nonnull element type. The cast only removes
                    // the nullability needed for spare capacity initialization.
                    self.emit(W::ref_cast(wasm_type(element, self.program)));
                }
                self.emit(W::local_set(local_name(self.source, *binding)));
                self.statements(body)?;
                self.emit(W::local_get(&index));
                self.emit(W::i32_const(1));
                self.emit(W::I32Add);
                self.emit(W::local_set(&index));
                self.emit(W::br(&again));
                let body = self.function.body.borrow_mut().split_off(start);
                self.emit(W::block(
                    done,
                    Default::default(),
                    vec![W::r#loop(again, body)],
                ));
            }
            Statement::For {
                initializer,
                condition,
                update,
                body,
            } => {
                self.statements(initializer)?;
                let id = self.next_loop;
                self.next_loop += 1;
                let done = format!("$typed_loop_done_{id}");
                let again = format!("$typed_loop_{id}");
                let start = self.function.body.borrow().len();
                self.condition(condition)?;
                self.emit(W::I32Eqz);
                self.emit(W::br_if(&done));
                self.statements(body)?;
                self.statement(update)?;
                self.emit(W::br(&again));
                let body = self.function.body.borrow_mut().split_off(start);
                self.emit(W::block(
                    done,
                    Default::default(),
                    vec![W::r#loop(again, body)],
                ));
            }
        }
        Ok(())
    }

    fn expression(&mut self, expression: &Expression) -> Result<()> {
        match &expression.kind {
            ExpressionKind::Null => {
                self.emit(W::ref_null(WasmType::Ref("none".into(), Nullable::True)))
            }
            ExpressionKind::Conditional { condition, yes, no } => {
                let result = self
                    .function
                    .add_local("$conditional", wasm_type(&expression.ty, self.program));
                self.condition(condition)?;
                let start = self.function.body.borrow().len();
                self.expression(yes)?;
                self.emit(W::local_set(&result));
                let yes = self.function.body.borrow_mut().split_off(start);
                self.expression(no)?;
                self.emit(W::local_set(&result));
                let no = self.function.body.borrow_mut().split_off(start);
                self.emit(W::r#if(yes, Some(no)));
                self.emit(W::local_get(result));
            }
            ExpressionKind::Narrowed(value) => {
                self.expression(value)?;
                if expression.ty == Type::Number {
                    self.emit(W::ref_cast(WasmType::Ref(
                        "$Number".into(),
                        Nullable::False,
                    )));
                    self.emit(W::struct_get("$Number", "$value"));
                } else if matches!(wasm_type(&expression.ty, self.program), WasmType::Ref(..)) {
                    self.emit(W::ref_cast(wasm_type(&expression.ty, self.program)));
                }
            }
            ExpressionKind::NonNull(value) => {
                self.expression(value)?;
                self.require_nonnull(&value.ty, &expression.ty);
            }

            ExpressionKind::NewBuffer { length, .. } => {
                self.emit(W::f64_const(0.0));
                self.emit(W::i32_const(*length as i32));
                self.emit(W::ArrayNew("$fs_buffer".into()));
            }
            ExpressionKind::BufferRead { buffer, index } => {
                self.expression(buffer)?;
                self.expression(index)?;
                self.emit(W::I32TruncF64U);
                self.emit(W::ArrayGet("$fs_buffer".into()));
            }
            ExpressionKind::BufferLength(buffer) => {
                self.expression(buffer)?;
                self.emit(W::ArrayLen);
                self.emit(W::F64ConvertI32U);
            }
            ExpressionKind::ToNumber(value) => {
                self.expression(value)?;
                self.emit(W::call("$ToNumber"));
                self.emit(W::struct_get("$Number", "$value"));
            }
            ExpressionKind::ToInt32(value) => {
                self.expression(value)?;
                self.emit(W::call("$fs_to_int32"));
            }
            ExpressionKind::Sqrt(value) => {
                self.expression(value)?;
                self.emit(W::Identifier("f64.sqrt\n".into()));
            }
            ExpressionKind::Sequence { statements, value } => {
                self.statements(statements)?;
                self.expression(value)?;
            }
            ExpressionKind::Number(number) => self.emit(W::f64_const(*number)),
            ExpressionKind::NewArray { id } => self.emit(W::call(crate::arrays::new_name(
                self.program.arrays[*id].group,
            ))),
            ExpressionKind::ArrayLength(array) => {
                let Type::Array { id, .. } = array.ty else {
                    unreachable!()
                };
                self.expression(array)?;
                self.emit(W::struct_get(
                    crate::arrays::name(self.program.arrays[id].group),
                    "$length",
                ));
                self.emit(W::F64ConvertI32U);
            }
            ExpressionKind::String(string) => {
                let (offset, length) = self.translator.insert_data_string(string);
                self.emit(W::i32_const(offset));
                self.emit(W::i32_const(length));
                self.emit(W::call("$new_static_string"));
            }
            ExpressionKind::Local(id) => self.emit(W::local_get(local_name(self.source, *id))),
            ExpressionKind::Negate(value) => {
                self.expression(value)?;
                self.emit(W::F64Neg);
            }
            ExpressionKind::Binary(op, left, right) => {
                if matches!(op, BinaryOp::ShiftLeft) {
                    self.expression(left)?;
                    self.emit(W::call("$fs_to_int32"));
                    self.emit(W::I32TruncF64S);
                    self.expression(right)?;
                    self.emit(W::call("$fs_to_int32"));
                    self.emit(W::I32TruncF64S);
                    self.emit(W::I32Shl);
                    self.emit(W::F64ConvertI32S);
                    return Ok(());
                }
                self.expression(left)?;
                self.expression(right)?;
                if expression.ty == Type::String {
                    // IR proves number/string operands and a string result.
                    // Both operands have run before any conversion. Small
                    // typed adapters retain number formatting and avoid the
                    // general addition helper's coercion/BigInt machinery.
                    let name = match (&left.ty, &right.ty) {
                        (Type::String, Type::String) => "$fs_concat_string_values",
                        (Type::Number, Type::String) => "$fs_native_concat_ns",
                        (Type::String, Type::Number) => "$fs_native_concat_sn",
                        _ => unreachable!("IR proves primitive string addition"),
                    };
                    if name != "$fs_concat_string_values"
                        && self.translator.module.get_function(name).is_none()
                    {
                        let mut helper = WatFunction::new(name.trim_start_matches('$'));
                        helper.add_param("$left", &wasm_type(&left.ty, self.program));
                        helper.add_param("$right", &wasm_type(&right.ty, self.program));
                        helper.add_result(WasmType::r#ref("$String"));
                        for (param, ty) in [("$left", &left.ty), ("$right", &right.ty)] {
                            helper.add_instruction(W::local_get(param));
                            if *ty == Type::Number {
                                helper.add_instructions(vec![W::call("$new_number"),
                                    W::i32_const(10), W::call("$NumberToString")]);
                            }
                        }
                        helper.add_instruction(W::call("$fs_concat_string_values"));
                        self.translator.module.add_function(helper);
                    }
                    self.emit(W::call(name));
                } else {
                    self.emit(match op {
                        BinaryOp::Add => W::F64Add,
                        BinaryOp::Subtract => W::F64Sub,
                        BinaryOp::Multiply => W::F64Mul,
                        BinaryOp::Divide => W::F64Div,
                        BinaryOp::ShiftLeft => unreachable!(),
                    });
                }
            }
            ExpressionKind::Call {
                function,
                arguments,
            } => {
                for (index, argument) in arguments.iter().enumerate() {
                    self.coerced(
                        argument,
                        &self.program.functions[*function].locals[index].ty,
                    )?;
                }
                self.emit(W::call(format!("$typed_fn_{function}")));
            }
            ExpressionKind::NewRecord { site, values } => {
                let record = &self.program.records[*site];
                if !record.escapes {
                    let layout = &self.program.shapes[record.shape];
                    if record
                        .fields
                        .iter()
                        .map(|(n, _)| n)
                        .eq(layout.fields.iter().map(|(n, _)| n))
                    {
                        for (index, value) in values.iter().enumerate() {
                            self.coerced(value, &record.fields[index].1)?;
                        }
                    } else {
                        let mut temps = Vec::new();
                        for (index, value) in values.iter().enumerate() {
                            self.coerced(value, &record.fields[index].1)?;
                            let temp = self.function.add_local(
                                "$field_initializer",
                                wasm_type(&record.fields[index].1, self.program),
                            );
                            self.emit(W::local_set(&temp));
                            temps.push(temp);
                        }
                        for (name, _) in &layout.fields {
                            let index = record.fields.iter().position(|(n, _)| n == name).unwrap();
                            self.emit(W::local_get(&temps[index]));
                        }
                    }
                    self.emit(W::StructNew(record_name(record.group).into()));
                } else {
                    self.emit(W::call("$create_object"));
                    let object = self.function.add_local("$object", WasmType::Anyref);
                    self.emit(W::local_set(&object));
                    for (index, value) in values.iter().enumerate() {
                        let (offset, _) =
                            self.translator.insert_data_string(&record.fields[index].0);
                        self.emit(W::local_get(&object));
                        self.emit(W::i32_const(offset));
                        self.expression(value)?;
                        self.box_value(&value.ty)?;
                        self.emit(W::call("$set_property_value"));
                    }
                    self.emit(W::local_get(object));
                }
            }
            ExpressionKind::Field { object, index } => {
                let Type::Record(site) = object.ty else {
                    unreachable!("IR fields have record receivers");
                };
                self.expression(object)?;
                let record = &self.program.records[site];
                if !record.escapes {
                    let name = &record.fields[*index].0;
                    let index = self.program.shapes[record.shape]
                        .fields
                        .iter()
                        .position(|(n, _)| n == name)
                        .unwrap();
                    self.emit(W::struct_get(record_name(record.group), field_name(index)));
                } else {
                    let (offset, _) = self.translator.insert_data_string(&record.fields[*index].0);
                    self.emit(W::i32_const(offset));
                    self.emit(W::call("$get_property_value"));
                    if matches!(expression.ty, Type::Nullable(_)) {
                        self.unbox_nullable();
                    }
                    if expression.ty == Type::Null {
                        self.emit(W::Drop);
                        self.emit(W::ref_null(WasmType::Ref("none".into(), Nullable::True)));
                    }
                    // The IR's closed-record provenance justifies this cast;
                    // the field cannot be changed or populated by unknown code.
                    if expression.ty == Type::Number {
                        self.emit(W::ref_cast(WasmType::Ref(
                            "$Number".into(),
                            Nullable::False,
                        )));
                        self.emit(W::struct_get("$Number", "$value"));
                    }
                }
            }
        }
        Ok(())
    }

    fn condition(&mut self, condition: &ir::Condition) -> Result<()> {
        match condition {
            ir::Condition::IsNull { value, negate } => {
                self.expression(value)?;
                if value.ty == Type::Number {
                    self.emit(W::Drop);
                    self.emit(W::i32_const(0));
                } else {
                    self.emit(W::ref_test(WasmType::NullRef));
                }
                if *negate {
                    self.emit(W::I32Eqz);
                }
            }
            ir::Condition::Compare { op, left, right } => {
                self.expression(left)?;
                self.expression(right)?;
                self.emit(match op {
                    CompareOp::Less => W::F64Lt,
                    CompareOp::LessEqual => W::F64Le,
                    CompareOp::Greater => W::F64Gt,
                    CompareOp::GreaterEqual => W::F64Ge,
                    CompareOp::Equal => W::F64Eq,
                    CompareOp::NotEqual => W::F64Ne,
                });
            }
            ir::Condition::And(a, b) | ir::Condition::Or(a, b) => {
                let temp = self.function.add_local("$condition", WasmType::I32);
                self.condition(a)?;
                self.emit(W::local_set(&temp));
                self.emit(W::local_get(&temp));
                if matches!(condition, ir::Condition::Or(..)) {
                    self.emit(W::I32Eqz);
                }
                let start = self.function.body.borrow().len();
                self.condition(b)?;
                self.emit(W::local_set(&temp));
                let rhs = self.function.body.borrow_mut().split_off(start);
                self.emit(W::r#if(rhs, None));
                self.emit(W::local_get(&temp));
            }
        }
        Ok(())
    }
}
