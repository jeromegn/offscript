use std::collections::HashMap;

use tarnik_ast::{
    cursor::InstructionsCursor, FunctionKey, IndexMap, InstructionsList, Nullable, VecDebug,
    StructField, WasmType, WatFunction, WatInstruction as W, WatModule,
};
use velcro::vec;

use crate::{VarType, WasmTranslator};

pub struct GeneratorFunctionsTransformer<'a> {
    module: &'a mut WatModule,
    translator: &'a mut WasmTranslator,
}

impl<'a> GeneratorFunctionsTransformer<'a> {
    pub fn new(module: &'a mut WatModule, translator: &'a mut WasmTranslator) -> Self {
        Self { module, translator }
    }

    pub fn transform(mut self) {
        self._transform();
    }

    fn _transform(&mut self) {
        let keys: Vec<FunctionKey> = self.module.function_keys();
        let mut cursor = self.module.cursor();
        for key in keys {
            let name = cursor.get_function_by_key_unchecked(key).name.clone();
            if self.translator.generator_functions.iter().any(|n| n == &name) {
                cursor.set_current_function_by_key(key).unwrap();
                let func = cursor.get_function_by_key_unchecked_mut(key);
                // we can't pass a mutable module further down as `cursor_for_function` borrows it
                // immutably. Does it's eaisest to modify the current function here.
                // TODO: maybe it's best if cursor takes a mutable reference to a module, which
                // would also solve the problem with multiple cursor instances potentially
                // invalidating each other's instruction sets
                let constructor_local =
                    func.add_local("$constructor", WasmType::ref_null("$Function"));
                let locals = func.locals.clone();
                let asynchronous = self.translator.async_generator_functions.iter().any(|n| n == &name);
                let function = transform_generator_function(
                    constructor_local.to_string(),
                    locals,
                    &mut cursor,
                    self.translator,
                    asynchronous,
                );
                self.translator.source_table.record_derived_function(&name, &function.name);
                let name = function.name.clone();
                cursor.add_function(function);

                cursor.set_current_function(&name).unwrap();
                replace_returns(&mut cursor)
            }
        }
    }
}

fn replace_returns(cursor: &mut InstructionsCursor) {
    while let Some(instr) = cursor.next() {
        if instr.is_block_type() {
            let mut run = true;
            let mut iterator = cursor.enter_block().unwrap();
            while iterator.next(cursor) {
                replace_returns(cursor);
            }
            cursor.exit_block();
        } else if instr == W::Return {
            cursor.replace_current(vec![W::return_call("$return_generator_callback")]);
        }
    }
}

fn local_uses(code: &[W], reads: &mut std::collections::HashSet<String>, writes: &mut std::collections::HashSet<String>) {
    for op in code {
        match op {
            W::LocalGet(name) => { reads.insert(name.to_string()); }
            W::LocalSet(name) | W::LocalTee(name) => { writes.insert(name.to_string()); }
            W::Block { instructions, .. } | W::Loop { instructions, .. } => local_uses(&instructions.borrow(), reads, writes),
            W::If { then, r#else } => {
                local_uses(&then.borrow(), reads, writes);
                if let Some(arm) = r#else { local_uses(&arm.borrow(), reads, writes); }
            }
            W::Try { try_block, catches, catch_all } => {
                local_uses(&try_block.borrow(), reads, writes);
                for (_, arm) in catches { local_uses(&arm.borrow(), reads, writes); }
                if let Some(arm) = catch_all { local_uses(&arm.borrow(), reads, writes); }
            }
            _ => {}
        }
    }
}

// TODO: what do we do here?
// We have to return a generator instance here. It has to keep the callback function inside.
// When someone calls next, it should call the function until it yields. Yield will be return
// then, and the return should be two things I think: a continuation and a returned value.
// If next() is called with an argument, it should be passed to the callback. If yield is used
// anywhere, the passed value should be returned then (but this will be handled on yield
// transformations).
fn transform_generator_function(
    constructor_local: String,
    locals: tarnik_ast::Locals,
    cursor: &mut InstructionsCursor,
    translator: &mut WasmTranslator,
    asynchronous: bool,
) -> WatFunction {
    // TODO: I really need to change the implementation to always use $ prefixed names
    let callback_name = translator.gen_function_name(Some("generator-callback".to_string()));
    let mut function = WatFunction::new(&callback_name);
    function.add_param("$parentScope", &WasmType::r#ref("$Scope"));
    function.add_param("$this", &WasmType::Anyref);
    function.add_param("$arguments", &WasmType::r#ref("$JSArgs"));
    function.add_param("$meta", &WasmType::Anyref);
    function.add_result(WasmType::Anyref);

    // The source function's prologue is not part of the generator callback body
    // copied below. A yield snapshots every local, including the non-nullable
    // scope locals of a try, loop, switch or class that has not been entered
    // yet, so seed them all in the callback itself.
    let try_scope_locals: Vec<tarnik_ast::Name> = locals
        .iter()
        .filter(|(name, ty)| *name != "$scope" && **ty == WasmType::r#ref("$Scope"))
        .map(|(name, _)| name.clone())
        .collect();
    function.locals = locals;

    function.add_local_exact("$__yield_result__", WasmType::Anyref);
    function.add_local_exact("$resolve-call-argument", WasmType::Anyref);

    // we need to leave arguments declaration so that we don't loose them later
    while cursor.next() != Some(W::call("$arguments_declared")) {}

    let start = cursor.current_position() + 1;
    while cursor.next().is_some() {}
    let end = cursor.current_position();

    // Binding optimization runs before the coroutine split. Values prepared
    // before arguments_declared must survive until the first next(), just as
    // later suspensions save their locals. Capture only initialized locals
    // read by the body; the scope itself travels through Function.scope.
    let source = cursor.current_function().body.borrow();
    let mut reads = std::collections::HashSet::new();
    let mut initialized = std::collections::HashSet::new();
    local_uses(&source[start..], &mut reads, &mut Default::default());
    local_uses(&source[..start], &mut Default::default(), &mut initialized);
    let owns_scope = initialized.contains("$scope");
    let mut fields: Vec<StructField> = function.locals.iter()
        .filter(|(name, _)| name.as_str() != "$scope" && initialized.contains(name.as_str()) && reads.contains(name.as_str()))
        .map(|(name, ty)| StructField { name: Some(name.clone()), ty: ty.clone(), mutable: false })
        .collect();
    drop(source);
    let initial_type = format!("${callback_name}-initial");
    let mut initial_value = vec![W::local_get("$this")];
    let mut initial_restore = vec![];
    if !fields.is_empty() {
        for (name, ty) in &cursor.current_function().params {
            let name = name.as_ref().unwrap();
            if name == "$this" || reads.contains(name.as_str()) {
                fields.push(StructField { name: Some(name.clone()), ty: ty.clone(), mutable: false });
            }
        }
        initial_value = fields.iter().map(|field| W::local_get(field.name.clone().unwrap())).collect();
        initial_value.push(W::struct_new(&initial_type));
        // Restore the source receiver last: it currently carries this packet.
        for field in fields.iter().filter(|f| f.name.as_ref().unwrap() != "$this")
            .chain(fields.iter().filter(|f| f.name.as_ref().unwrap() == "$this")) {
            let name = field.name.as_ref().unwrap();
            initial_restore.extend([W::local_get("$this"), W::ref_cast(WasmType::r#ref(&initial_type)),
                W::struct_get(&initial_type, name), W::local_set(name)]);
        }
        cursor.module_mut().add_type(&initial_type, WasmType::Struct(fields));
    }

    let new_generator_instructions = vec![
        W::local_get(if owns_scope { "$scope" } else { "$parentScope" }),
        W::ref_func(format!("${callback_name}")),
        // The callback is resumed later through call_function with a null
        // receiver, which selects the function's captured receiver. Preserve
        // the generator invocation's already-normalized `this` here so that
        // strict and sloppy generator bodies observe the same receiver after
        // every suspension.
        ..initial_value,
        W::call("$new_function"),
        W::global_get("$current_home_object"),
        W::call("$fs_set_function_execution_context"),
        // An async generator wraps the same coroutine in an AsyncGenerator
        // object whose request queue is driven by the shared promise runtime.
        W::call(if asynchronous {
            "$fs_create_async_generator"
        } else {
            "$create_generator_from_current_function"
        }),
    ];

    let old_body = cursor
        .replace_range(start, end, new_generator_instructions)
        .unwrap();

    function.add_local_exact("$scope", WasmType::r#ref("$Scope"));
    let mut callback_body = vec![W::local_get("$parentScope"), W::local_set("$scope")];
    for name in try_scope_locals {
        callback_body.extend([
            W::local_get("$scope"),
            W::local_set(name),
        ]);
    }
    callback_body.extend(initial_restore);
    callback_body.extend(old_body);
    // if nothing was returned, return an empty generator result
    callback_body.push(W::return_call("$empty_generator_callback"));

    function.set_body(callback_body);

    function
}
