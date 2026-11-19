//! Name resolution through object environment records: `with` statements
//! and host-supplied object scopes (docs/with-statement.md).
//!
//! The translator lowers every identifier the same way inside and outside
//! `with`: `get_variable`, `assign_variable`, `fs_resolve_binding` and their
//! siblings on `$scope`. Code that runs with an object environment on its
//! scope chain (the body of a `with` statement, every function nested in
//! one, and direct eval code called there) is then rewritten here to the
//! runtime's `fs_with_` variants, which resolve through the binding objects.
//! A `with` statement's body is a block labelled `BODY_LABEL`; a function
//! nested in `with` is rewritten whole. The rewrite runs when the
//! translator finishes a function, before hoisting turns var declarations
//! into assignments.
use std::collections::HashSet;

use tarnik_ast::{cursor::InstructionsCursor, WasmType, WatInstruction as W, WatModule};

use crate::{VarType, RENAMED_TAG, VAR_WITHOUT_INITIALIZER};

/// The runtime functions that resolve names through object environments.
/// Only programs that contain `with` carry them.
pub const RUNTIME_PREFIX: &str = "fs_with_";

/// The label of the block holding a `with` statement's body.
pub(crate) const BODY_LABEL: &str = "$fs_with_body";

/// Remove the object environment runtime from a module none of whose code
/// can run inside `with`, before anything is translated into it.
pub fn strip(module: &mut WatModule) {
    module.retain_functions(|function| !function.name.starts_with(RUNTIME_PREFIX));
}

/// Rewrite the binding operations of `function`: all of them when `whole`,
/// otherwise those inside `with` bodies. Already rewritten operations are
/// left alone, so code added to a function later (class field
/// initializers, which join their constructor) can be rewritten again.
///
/// A function nested in `with` keeps the ordinary operations for the names
/// it declares itself at function level (parameters, var and function
/// declarations, its arguments object), except inside `with` statements of
/// its own: its function scope lies between them and every outer object
/// environment, so they never resolve through one. A function that only
/// names its own bindings stays visible to the binding optimizer.
pub(crate) fn rewrite(module: &mut WatModule, function: &str, whole: bool) {
    let first = module
        .get_function(function)
        .expect("translated function")
        .locals
        .keys()
        .filter(|local| local.starts_with("$fs_with_reference-"))
        .count();
    let arguments = module.data_offset_of(&utf16("arguments")).map(|offset| offset as i32);
    let mut state = Rewrite { references: first, own: HashSet::new() };
    {
        let mut cursor = module.cursor();
        cursor.set_current_function(function).expect("translated function");
        if whole && function != "init" {
            state.own = own_names(&mut cursor, arguments);
            cursor.set_current_function(function).expect("translated function");
        }
        visit(&mut cursor, whole, false, &mut state);
    }
    let function = module.get_function_mut(function).expect("translated function");
    for index in first..state.references {
        function.add_local_exact(reference(index), WasmType::ref_null("$Scope"));
    }
}

struct Rewrite {
    references: usize,
    /// Names declared at the function's own level (see `rewrite`).
    own: HashSet<i32>,
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn reference(index: usize) -> String {
    format!("$fs_with_reference-{index}")
}

fn visit(cursor: &mut InstructionsCursor<'_>, active: bool, in_body: bool, state: &mut Rewrite) {
    while let Some(instruction) = cursor.next() {
        if active {
            site(cursor, in_body, state);
        }
        if instruction.is_block_type() {
            let body = matches!(&instruction, W::Block { label, .. } if label.starts_with(BODY_LABEL) || label == "$fs_field_initializer_boundary");
            let mut arms = cursor.enter_block().expect("block");
            while arms.next(cursor) {
                visit(cursor, active || body, in_body || body, state);
            }
            cursor.exit_block();
        }
    }
}

/// The names a function declares in its own function-level environments.
/// Var and function declarations count only when the function has one
/// such environment: after a parameter list with expressions, the body's
/// vars are not visible to the parameters.
fn own_names(cursor: &mut InstructionsCursor<'_>, arguments: Option<i32>) -> HashSet<i32> {
    let mut parameters = HashSet::new();
    let mut body = HashSet::new();
    let mut separate = false;
    collect(cursor, arguments, &mut parameters, &mut body, &mut separate);
    if !separate {
        parameters.extend(body);
    }
    parameters
}

fn collect(
    cursor: &mut InstructionsCursor<'_>,
    arguments: Option<i32>,
    parameters: &mut HashSet<i32>,
    body: &mut HashSet<i32>,
    separate: &mut bool,
) {
    while let Some(instruction) = cursor.next() {
        if let W::Call(name) = &instruction {
            let top = cursor.is_in_top_level_block();
            match name.as_str() {
                "$fs_body_variable_scope" => *separate = true,
                "$declare_arguments" if top => parameters.extend(arguments),
                "$declare_variable" | "$fs_predeclare_parameter" => {
                    let arguments = cursor.get_call_arguments().unwrap_or_default();
                    if arguments.first().map(Vec::as_slice) == Some(&[W::local_get("$scope")]) {
                        if let Some(id) = binding_key(&arguments) {
                            let kind = match name.as_str() {
                                "$declare_variable" => match arguments.get(3).and_then(|kind| kind.last()) {
                                    Some(W::I32Const(kind)) => *kind,
                                    _ => 0,
                                },
                                _ => VarType::Param.to_i32(),
                            };
                            if kind == VarType::Var.to_i32() || kind == VAR_WITHOUT_INITIALIZER {
                                body.insert(id);
                            } else if top && kind == VarType::Function.to_i32() {
                                body.insert(id);
                            } else if top && kind == VarType::Param.to_i32() {
                                parameters.insert(id);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if instruction.is_block_type() {
            let mut arms = cursor.enter_block().expect("block");
            while arms.next(cursor) {
                collect(cursor, arguments, parameters, body, separate);
            }
            cursor.exit_block();
        }
    }
}

/// Binding operations take the name as their second argument. In portable
/// units it can be an immutable data-address import. Use its compile-time
/// identity for analysis and keep the operand itself when rewriting calls.
fn binding_key(arguments: &[Vec<W>]) -> Option<i32> {
    let [operand] = arguments.get(1)?.as_slice() else { return None };
    operand.i32_identity()
}

/// A source name: a data offset. Renamed lexical keys (RENAMED_TAG and up)
/// are bound in their own block, inside every object environment, and
/// negative keys are internal entries.
fn source_name(id: i32) -> bool {
    id > 0 && id < RENAMED_TAG
}

fn site(cursor: &mut InstructionsCursor<'_>, in_body: bool, state: &mut Rewrite) {
    let Some(W::Call(name)) = cursor.current_instruction() else {
        return;
    };
    let renamed = match name.as_str() {
        // A reference used inside the region was resolved there, by
        // fs_with_resolve_binding unless the name is the function's own.
        "$fs_get_binding_reference" => Some("$fs_with_get_binding_reference"),
        "$fs_put_binding_reference" => Some("$fs_with_put_binding_reference"),
        "$get_variable" | "$get_variable_for_typeof" | "$fs_resolve_binding"
        | "$fs_delete_identifier" | "$assign_variable" | "$declare_variable" => None,
        _ => return,
    };
    let Some(arguments) = cursor.get_call_arguments() else {
        return;
    };
    let Some(id) = binding_key(&arguments) else { return };
    if !source_name(id) || (!in_body && state.own.contains(&id)) {
        return;
    }
    if let Some(target) = renamed {
        cursor.replace_current(vec![W::call(target)]);
        return;
    }
    // Field initializers use their class-side environment, independent of
    // constructor parameters/vars. Their explicit boundary also makes own
    // constructor names irrelevant to reference operations inside the field.
    let Some([W::LocalGet(scope)]) = arguments.first().map(Vec::as_slice) else { return };
    if scope != "$scope" && !scope.starts_with("$field_scope-") { return; }
    let scope = scope.clone();
    let simple = match name.as_str() {
        "$get_variable" => Some("$fs_with_get_variable"),
        "$get_variable_for_typeof" => Some("$fs_with_typeof_variable"),
        "$fs_resolve_binding" => Some("$fs_with_resolve_binding"),
        "$fs_delete_identifier" => Some("$fs_with_delete_identifier"),
        _ => None,
    };
    if let Some(target) = simple {
        cursor.replace_current(vec![W::call(target)]);
        return;
    }
    // Assignments, and var declarations with an initializer, which hoisting
    // would turn into one: PutValue(ResolveBinding(name), value), resolving
    // before the value is evaluated.
    let mut code = Vec::new();
    // Instructions that follow the value without changing the stack, such as
    // clearing a temporary, stay after it.
    let mut after = Vec::new();
    if name == "$declare_variable" {
        let Some((kind, rest)) = arguments.get(3).and_then(|kind| kind.split_last()) else {
            return;
        };
        if *kind != W::I32Const(VarType::Var.to_i32()) {
            return;
        }
        after.extend(rest.iter().cloned());
        // Hoisting still declares the binding in the variable environment.
        code.extend([
            W::local_get(&scope),
            arguments[1][0].clone(),
            W::ref_null_any(),
            W::i32_const(VAR_WITHOUT_INITIALIZER),
            W::call("$declare_variable"),
        ]);
    }
    let local = reference(state.references);
    state.references += 1;
    code.extend([
        W::local_get(&scope),
        arguments[1][0].clone(),
        W::call("$fs_with_resolve_binding"),
        W::local_set(&local),
        W::local_get(&local),
        arguments[1][0].clone(),
    ]);
    code.extend(arguments[2].iter().cloned());
    code.extend(after);
    // The reference may be an object environment that the body leaves; do
    // not keep it, and its object, alive for the rest of the function.
    code.extend([
        W::call("$fs_with_put_binding_reference"),
        W::ref_null(WasmType::ref_null("$Scope")),
        W::local_set(&local),
    ]);
    cursor.replace_current_call_with_arguments(code);
}
