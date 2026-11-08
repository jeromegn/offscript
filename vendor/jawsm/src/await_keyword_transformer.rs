use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
    usize,
};

use rand::Rng;
use tarnik_ast::{
    cursor::{InstructionsCursor, StackState},
    FunctionKey, IndexMap, InstructionsList, Nullable, StructField, TypeDefinition, VecDebug,
    WasmType, WatFunction, WatInstruction as W, WatModule,
};
use velcro::vec;
use walrus::Type;

use crate::{VarType, WasmTranslator};

// TODO: now that this handles both await and yield keywords, this should be renamed
pub struct AwaitKeywordTransformer<'a> {
    module: &'a mut WatModule,
}

impl<'a> AwaitKeywordTransformer<'a> {
    pub fn new(module: &'a mut WatModule) -> Self {
        Self { module }
    }

    pub fn transform(mut self) {
        self._transform();
    }

    fn _transform(&mut self) {
        let keys: Vec<FunctionKey> = self.module.function_keys();
        let mut cursor = self.module.cursor();
        transform(&mut cursor, keys);
        compact_state_transfers(self.module);
    }
}

/// The split functions of a coroutine pass one state struct along. As
/// split, each continuation restored every field into locals on entry and
/// built a new struct of every local at each exit, so a continuation's code
/// grew with the coroutine's locals rather than with what it does, and every
/// transfer allocated. A coroutine activation runs one continuation at a
/// time, and a continuation leaves through exactly one save, after which no
/// earlier state is read again, so one mutable struct can carry the state:
/// a continuation that starts by restoring the state now restores only the
/// locals it uses, and each save stores back only the locals it writes. The
/// first function of a coroutine, which has no state yet, still creates it.
fn compact_state_transfers(module: &mut WatModule) {
    let mut states: HashMap<String, Vec<String>> = HashMap::new();
    for definition in module.types.iter_mut() {
        let types: Vec<(&tarnik_ast::Name, &mut WasmType)> = match definition {
            TypeDefinition::Rec(types) => types.iter_mut().map(|(name, ty)| (&*name, ty)).collect(),
            TypeDefinition::Type(name, ty) => vec![(&*name, ty)],
        };
        for (name, ty) in types {
            if !name.starts_with("$function-state-") {
                continue;
            }
            let WasmType::Struct(fields) = ty else { continue };
            let mut names = Vec::new();
            for field in fields.iter_mut() {
                let field_name = with_dollar(field.name.as_deref().unwrap_or_default());
                if field_name != "$stack" {
                    field.mutable = true;
                    names.push(field_name);
                }
            }
            states.insert(name.to_string(), names);
        }
    }
    if states.is_empty() {
        return;
    }
    for function in module.functions_mut() {
        compact_function(function, &states);
    }
}

/// `local.get $state; struct.get $S $f; local.set $f` at `list[at..]`.
fn restore_at<'l>(list: &'l [W], at: usize) -> Option<(&'l str, &'l str)> {
    match list.get(at..at + 3)? {
        [W::LocalGet(state), W::StructGet(ty, field), W::LocalSet(local)]
            if state == "$state" && field == local && ty.starts_with("$function-state-") =>
        {
            Some((ty, field))
        }
        _ => None,
    }
}

/// The length of a save of every field of `ty` at `list[at..]`: an empty
/// stack, `local.get` of each field, `struct.new` and `local.set $state`.
fn save_at(list: &[W], at: usize, states: &HashMap<String, Vec<String>>) -> Option<(String, usize)> {
    match list.get(at..at + 3)? {
        [W::RefNull(WasmType::Anyref), W::I32Const(0), W::ArrayNew(stack)] if stack == "$StackArray" => {}
        _ => return None,
    }
    let start = at + 3;
    let mut end = start;
    while matches!(list.get(end), Some(W::LocalGet(_))) {
        end += 1;
    }
    let (Some(W::StructNew(ty)), Some(W::LocalSet(state))) = (list.get(end), list.get(end + 1)) else {
        return None;
    };
    let fields = states.get(ty.as_str())?;
    let matches = state == "$state"
        && fields.len() == end - start
        && fields.iter().zip(&list[start..end]).all(|(field, get)| matches!(get, W::LocalGet(name) if name == field));
    matches.then(|| (ty.to_string(), end + 2 - at))
}

fn compact_function(function: &mut WatFunction, states: &HashMap<String, Vec<String>>) {
    let body = function.body.clone();
    // The restore at entry: possibly after the state is taken from the
    // receiver, a run of field restores of one state type.
    let (ty, restore_start, restore_end) = {
        let list = body.borrow();
        let Some(start) = (0..list.len().min(16)).find(|&at| restore_at(&list, at).is_some()) else {
            return;
        };
        let ty = restore_at(&list, start).unwrap().0.to_string();
        let mut end = start;
        while restore_at(&list, end).is_some_and(|(other, _)| other == ty) {
            end += 3;
        }
        (ty, start, end)
    };
    let Some(fields) = states.get(&ty) else { return };
    // What the rest of the function reads and writes, outside saves.
    fn scan(
        list: &[W],
        states: &HashMap<String, Vec<String>>,
        ty: &str,
        skip: std::ops::Range<usize>,
        used: &mut std::collections::HashSet<String>,
        written: &mut std::collections::HashSet<String>,
    ) {
        let mut at = 0;
        while at < list.len() {
            if skip.contains(&at) {
                at = skip.end;
                continue;
            }
            if let Some((_, len)) = save_at(list, at, states).filter(|(save, _)| save == ty) {
                at += len;
                continue;
            }
            match &list[at] {
                W::LocalGet(name) => {
                    used.insert(name.to_string());
                }
                W::LocalSet(name) | W::LocalTee(name) => {
                    used.insert(name.to_string());
                    written.insert(name.to_string());
                }
                W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                    scan(&instructions.borrow(), states, ty, 0..0, used, written)
                }
                W::If { then, r#else } => {
                    scan(&then.borrow(), states, ty, 0..0, used, written);
                    if let Some(arm) = r#else {
                        scan(&arm.borrow(), states, ty, 0..0, used, written);
                    }
                }
                W::Try { try_block, catches, catch_all } => {
                    scan(&try_block.borrow(), states, ty, 0..0, used, written);
                    for (_, arm) in catches {
                        scan(&arm.borrow(), states, ty, 0..0, used, written);
                    }
                    if let Some(arm) = catch_all {
                        scan(&arm.borrow(), states, ty, 0..0, used, written);
                    }
                }
                _ => {}
            }
            at += 1;
        }
    }
    let mut used = std::collections::HashSet::new();
    let mut written = std::collections::HashSet::new();
    let raw = contains_raw_text(&body.borrow());
    if raw {
        return;
    }
    scan(&body.borrow(), states, &ty, restore_start..restore_end, &mut used, &mut written);
    fn rewrite(list: &mut InstructionsList, ty: &str, fields: &[String], states: &HashMap<String, Vec<String>>, written: &std::collections::HashSet<String>) {
        let mut at = 0;
        while at < list.len() {
            if let Some((save_ty, len)) = save_at(list, at, states) {
                if save_ty == ty {
                    let mut code = Vec::new();
                    for field in fields.iter().filter(|field| written.contains(*field)) {
                        code.extend([W::local_get("$state"), W::local_get(field), W::struct_set(ty, field)]);
                    }
                    let count = code.len();
                    list.splice(at..at + len, code);
                    at += count;
                } else {
                    at += len;
                }
                continue;
            }
            match &list[at] {
                W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                    rewrite(&mut instructions.borrow_mut(), ty, fields, states, written)
                }
                W::If { then, r#else } => {
                    rewrite(&mut then.borrow_mut(), ty, fields, states, written);
                    if let Some(arm) = r#else {
                        rewrite(&mut arm.borrow_mut(), ty, fields, states, written);
                    }
                }
                W::Try { try_block, catches, catch_all } => {
                    rewrite(&mut try_block.borrow_mut(), ty, fields, states, written);
                    for (_, arm) in catches {
                        rewrite(&mut arm.borrow_mut(), ty, fields, states, written);
                    }
                    if let Some(arm) = catch_all {
                        rewrite(&mut arm.borrow_mut(), ty, fields, states, written);
                    }
                }
                _ => {}
            }
            at += 1;
        }
    }
    let mut list = body.borrow_mut();
    // Saves first: they come after the restore, whose positions stay valid.
    let mut tail = list.split_off(restore_end);
    rewrite(&mut tail, &ty, fields, states, &written);
    let restores: Vec<W> = list.drain(restore_start..).collect();
    for triple in restores.chunks(3) {
        if let W::LocalSet(local) = &triple[2] {
            if used.contains(local.as_str()) {
                list.extend(triple.iter().cloned());
            }
        }
    }
    list.append(&mut tail);
}

fn contains_raw_text(list: &[W]) -> bool {
    list.iter().any(|instruction| match instruction {
        W::Identifier(_) => true,
        W::Block { instructions, .. } | W::Loop { instructions, .. } => contains_raw_text(&instructions.borrow()),
        W::If { then, r#else } => {
            contains_raw_text(&then.borrow()) || r#else.as_ref().is_some_and(|arm| contains_raw_text(&arm.borrow()))
        }
        W::Try { try_block, catches, catch_all } => {
            contains_raw_text(&try_block.borrow())
                || catches.iter().any(|(_, arm)| contains_raw_text(&arm.borrow()))
                || catch_all.as_ref().is_some_and(|arm| contains_raw_text(&arm.borrow()))
        }
        _ => false,
    })
}

fn transform<'a>(cursor: &mut InstructionsCursor<'a>, keys: Vec<FunctionKey>) {
    for key in keys {
        transform_inner(cursor, key);
    }
}

fn transform_inner<'a>(cursor: &mut InstructionsCursor<'a>, key: FunctionKey) {
    let uses_suspension = {
        let function = cursor.get_function_by_key_unchecked(key);
        uses_await_or_yield(&function.body.borrow())
    };
    if uses_suspension {
        // Before the state type captures the function's locals.
        spill_block_operands(cursor.module_mut(), key);
        add_join_points(cursor.module_mut(), key);
        let mut transformer = FunctionTranformer::new(cursor, key);
        transformer.transform(key);
    }
}

/// Splitting turns every block, loop and suspension of a coroutine into
/// functions that start with an empty operand stack, so operands live beneath
/// a structured instruction containing one (as with `yield*` in an
/// initializer or argument, or a suspension in a conditional operand) would be
/// lost. Move them into locals around such an instruction; the state record
/// then preserves them. Only operand stacks whose shape is known exactly are
/// moved.
fn spill_block_operands(module: &mut WatModule, key: FunctionKey) {
    struct Spill {
        list: Rc<RefCell<InstructionsList>>,
        index: usize,
        beneath: Vec<WasmType>,
        consumed: Vec<WasmType>,
        results: Vec<WasmType>,
    }
    fn splits(list: &[W]) -> bool {
        list.iter().any(|instruction| match instruction {
            W::Block { .. } | W::Loop { .. } => true,
            W::Call(name) => is_generator_suspension(name) || name == "$__await__" || name == "$__await_drop__",
            W::If { then, r#else } => {
                splits(&then.borrow()) || r#else.as_ref().is_some_and(|arm| splits(&arm.borrow()))
            }
            W::Try { try_block, catches, catch_all } => {
                splits(&try_block.borrow())
                    || catches.iter().any(|(_, arm)| splits(&arm.borrow()))
                    || catch_all.as_ref().is_some_and(|arm| splits(&arm.borrow()))
            }
            _ => false,
        })
    }
    fn plan(
        module: &WatModule,
        function: &WatFunction,
        list: &Rc<RefCell<InstructionsList>>,
        entry: Vec<WasmType>,
        spills: &mut Vec<Spill>,
    ) {
        let instructions = list.borrow();
        let mut stack = Shape::Known(entry);
        for (index, instruction) in instructions.iter().enumerate() {
            let consumed = match instruction {
                W::Block { instructions: inner, signature, .. } => {
                    plan(module, function, inner, vec![], spills);
                    signature.params.is_empty().then_some(0)
                }
                W::Loop { instructions: inner, .. } => {
                    plan(module, function, inner, vec![], spills);
                    Some(0)
                }
                W::If { then, r#else } => {
                    plan(module, function, then, vec![], spills);
                    if let Some(r#else) = r#else {
                        plan(module, function, r#else, vec![], spills);
                    }
                    let nested = splits(&then.borrow())
                        || r#else.as_ref().is_some_and(|arm| splits(&arm.borrow()));
                    nested.then_some(1)
                }
                W::Try { try_block, catches, catch_all } => {
                    plan(module, function, try_block, vec![], spills);
                    // A tagged catch arm starts with the exception payload.
                    for (_, catch) in catches {
                        plan(module, function, catch, vec![WasmType::Anyref], spills);
                    }
                    if let Some(catch_all) = catch_all {
                        plan(module, function, catch_all, vec![], spills);
                    }
                    splits(std::slice::from_ref(instruction)).then_some(0)
                }
                _ => None,
            };
            if let (Some(consumed), Shape::Known(operands)) = (consumed, &stack) {
                if operands.len() > consumed {
                    let mut after = operands.clone();
                    if stack_effect(module, function, instruction, &mut after) == Some(true) {
                        let base = operands.len() - consumed;
                        spills.push(Spill {
                            list: list.clone(),
                            index,
                            beneath: operands[..base].to_vec(),
                            consumed: operands[base..].to_vec(),
                            results: after.get(base..).map(<[WasmType]>::to_vec).unwrap_or_default(),
                        });
                    }
                }
            }
            if let Shape::Known(operands) = &mut stack {
                stack = match stack_effect(module, function, instruction, operands) {
                    Some(true) => stack,
                    Some(false) => Shape::Unreachable,
                    None => Shape::Unknown,
                };
            }
        }
    }

    let function = module.get_function_by_key_unchecked(key);
    let mut spills = Vec::new();
    plan(module, function, &function.body.clone(), vec![], &mut spills);
    if spills.is_empty() {
        return;
    }
    let function = module.get_function_by_key_unchecked_mut(key);
    // Later positions first, so earlier indexes in the same list stay valid.
    spills.sort_by(|a, b| b.index.cmp(&a.index));
    for spill in spills {
        let mut locals = |types: &[WasmType], name: &str| -> Vec<(tarnik_ast::Name, WasmType)> {
            types.iter().map(|ty| (function.add_local(name, spilled_type(ty)), ty.clone())).collect()
        };
        let beneath = locals(&spill.beneath, "$block_operand");
        let consumed = locals(&spill.consumed, "$block_input");
        let results = locals(&spill.results, "$block_result");
        let save = |values: &[(tarnik_ast::Name, WasmType)]| -> Vec<W> {
            values.iter().rev().map(|(name, _)| W::local_set(name)).collect()
        };
        let restore = |values: &[(tarnik_ast::Name, WasmType)]| -> Vec<W> {
            let mut code = Vec::new();
            for (name, ty) in values {
                code.push(W::local_get(name));
                if spilled_type(ty) != *ty {
                    code.push(W::ref_cast(ty.clone()));
                }
            }
            code
        };
        let mut before = save(&consumed);
        before.extend(save(&beneath));
        before.extend(restore(&consumed));
        let mut after = save(&results);
        after.extend(restore(&beneath));
        after.extend(restore(&results));
        let mut list = spill.list.borrow_mut();
        list.splice(spill.index + 1..spill.index + 1, after);
        list.splice(spill.index..spill.index, before);
    }
}

/// Whether splitting takes `list` apart: it contains a block, a loop or a
/// suspension.
fn splits(list: &[W]) -> bool {
    list.iter().any(|instruction| match instruction {
        W::Block { .. } | W::Loop { .. } => true,
        W::Call(name) => is_generator_suspension(name) || name == "$__await__" || name == "$__await_drop__",
        W::If { then, r#else } => {
            splits(&then.borrow()) || r#else.as_ref().is_some_and(|arm| splits(&arm.borrow()))
        }
        W::Try { try_block, catches, catch_all } => {
            splits(&try_block.borrow())
                || catches.iter().any(|(_, arm)| splits(&arm.borrow()))
                || catch_all.as_ref().is_some_and(|arm| splits(&arm.borrow()))
        }
        _ => false,
    })
}

/// Code after an `if` or `try` that splitting takes apart ends up in every
/// continuation leaving it: a split inside one arm moves the rest of the
/// function into its continuation, while the other paths keep their own
/// copy. Sequential statements multiply the copies (n `if (c) yield;`
/// statements made 2^n continuations, and four `try` statements with a
/// `yield*` in YouTube's player 788 functions and 1.3 MB of code). Wrapping
/// such an instruction in a block gives the code after it one continuation,
/// the block's end function, which every path calls.
///
/// Only instructions followed by more than `JOIN_REST` instructions are
/// wrapped: a continuation transfers only the state it uses
/// (`compact_state_transfers`), but a short tail is cheaper to copy.
fn add_join_points(module: &mut WatModule, key: FunctionKey) {
    struct Joins {
        conditions: usize,
        labels: usize,
    }
    const JOIN_REST: usize = 32;
    /// What a path leaving a join copies: the save and the tail call.
    const JOIN_CALL: usize = 4;
    fn visit(list: &Rc<RefCell<InstructionsList>>, rest_after: usize, joins: &mut Joins) {
        let items = std::mem::take(&mut *list.borrow_mut());
        let mut out = Vec::with_capacity(items.len() + 2);
        // The size of what follows the current instruction.
        let mut rest = rest_after;
        for instruction in items.into_iter().rev() {
            let size = tarnik_ast::instruction_count(std::slice::from_ref(&instruction));
            let splitting = matches!(instruction, W::If { .. } | W::Try { .. })
                && splits(std::slice::from_ref(&instruction));
            let join = splitting && rest > JOIN_REST;
            // Code inside continues into the join's call, or into the rest.
            let inner_rest = if join { JOIN_CALL } else { rest };
            match &instruction {
                W::If { then, r#else } => {
                    visit(then, inner_rest, joins);
                    if let Some(arm) = r#else {
                        visit(arm, inner_rest, joins);
                    }
                }
                W::Try { try_block, catches, catch_all } => {
                    visit(try_block, inner_rest, joins);
                    for (_, arm) in catches {
                        visit(arm, inner_rest, joins);
                    }
                    if let Some(arm) = catch_all {
                        visit(arm, inner_rest, joins);
                    }
                }
                W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                    visit(instructions, rest, joins);
                }
                _ => {}
            }
            rest = if join { size + JOIN_CALL } else { size.saturating_add(rest) };
            if !join {
                out.push(instruction);
                continue;
            }
            joins.labels += 1;
            let label = format!("$fs_join_{}", joins.labels);
            if matches!(instruction, W::If { .. }) {
                // The condition is the only operand left beneath (operands
                // under a splitting construct were spilled); a block takes
                // none, so the condition waits in a local.
                joins.conditions += 1;
                let condition = format!("$fs_join_condition-{}", joins.conditions);
                out.push(W::block(&label, Default::default(), vec![W::local_get(&condition), instruction]));
                out.push(W::local_set(&condition));
            } else {
                out.push(W::block(&label, Default::default(), vec![instruction]));
            }
        }
        out.reverse();
        *list.borrow_mut() = out;
    }
    let function = module.get_function_by_key_unchecked_mut(key);
    let mut joins = Joins { conditions: 0, labels: 0 };
    visit(&function.body.clone(), 0, &mut joins);
    for index in 1..=joins.conditions {
        function.add_local_exact(format!("$fs_join_condition-{index}"), WasmType::I32);
    }
}

enum Shape {
    Known(Vec<WasmType>),
    Unreachable,
    Unknown,
}

/// Locals cannot start out holding a non-nullable reference.
fn spilled_type(ty: &WasmType) -> WasmType {
    match ty {
        WasmType::Ref(name, Nullable::False) => WasmType::ref_null(name),
        WasmType::NullRef => WasmType::Anyref,
        other => other.clone(),
    }
}

/// The operands on entry to the cursor's current list: a tagged catch arm
/// starts with the exception payload.
fn entry_operands(cursor: &InstructionsCursor) -> Vec<WasmType> {
    match cursor.current_arm_type() {
        Some(tarnik_ast::cursor::BlockArmType::Catch(_)) => vec![WasmType::Anyref],
        _ => vec![],
    }
}

/// The net shape of a structured list starting from an empty stack.
fn list_shape(module: &WatModule, function: &WatFunction, list: &[W]) -> Shape {
    list_shape_from(module, function, vec![], list)
}

fn list_shape_from(module: &WatModule, function: &WatFunction, mut stack: Vec<WasmType>, list: &[W]) -> Shape {
    for instruction in list {
        match stack_effect(module, function, instruction, &mut stack) {
            Some(true) => {}
            Some(false) => return Shape::Unreachable,
            None => return Shape::Unknown,
        }
    }
    Shape::Known(stack)
}

/// Apply one instruction's effect. Some(false) means the following code is
/// unreachable and None that the effect is not known exactly.
fn stack_effect(
    module: &WatModule,
    function: &WatFunction,
    instruction: &W,
    stack: &mut Vec<WasmType>,
) -> Option<bool> {
    fn pop(stack: &mut Vec<WasmType>, count: usize) -> Option<()> {
        let length = stack.len().checked_sub(count)?;
        stack.truncate(length);
        Some(())
    }
    let field = |name: &str, field: &str| -> Option<WasmType> {
        let Some(WasmType::Struct(fields)) = module.get_type_by_name(name) else { return None };
        fields
            .iter()
            .find(|f| f.name.as_deref().map(|n| n.trim_start_matches('$')) == Some(field.trim_start_matches('$')))
            .map(|f| f.ty.clone())
    };
    match instruction {
        W::Nop | W::Empty => {}
        W::I32Const(_) => stack.push(WasmType::I32),
        W::I64Const(_) => stack.push(WasmType::I64),
        W::F32Const(_) => stack.push(WasmType::F32),
        W::F64Const(_) | W::F64Inf | W::F64NegInf | W::F64Nan => stack.push(WasmType::F64),
        W::LocalGet(name) => {
            let ty = function.locals.get(name).cloned().or_else(|| {
                function.params.iter().find(|(n, _)| n.as_deref() == Some(name)).map(|(_, t)| t.clone())
            })?;
            stack.push(ty);
        }
        W::LocalSet(_) | W::GlobalSet(_) | W::Drop | W::BrIf(_) => pop(stack, 1)?,
        W::LocalTee(name) => {
            pop(stack, 1)?;
            stack.push(function.locals.get(name)?.clone());
        }
        W::GlobalGet(name) => stack.push(module.globals.get(name.as_str())?.ty.clone()),
        W::Call(name) => {
            if is_generator_suspension(name) || name == "$__await__" || name == "$__await_drop__" {
                pop(stack, 1)?;
                if generator_suspension_uses_value(name) || name == "$__await__" {
                    stack.push(WasmType::Anyref);
                }
            } else {
                let callee = module.get_function(name)?;
                pop(stack, callee.params.len())?;
                stack.extend(callee.results.iter().cloned());
            }
        }
        W::RefNull(ty) => stack.push(match ty {
            WasmType::Anyref | WasmType::NullRef => WasmType::Anyref,
            other => spilled_type(other),
        }),
        W::RefCast(ty) => {
            pop(stack, 1)?;
            stack.push(ty.clone());
        }
        W::RefTest(_) | W::I31GetS | W::I31GetU | W::ArrayLen => {
            pop(stack, 1)?;
            stack.push(WasmType::I32);
        }
        W::RefI31 => {
            pop(stack, 1)?;
            stack.push(WasmType::I31Ref);
        }
        W::RefEq => {
            pop(stack, 2)?;
            stack.push(WasmType::I32);
        }
        W::RefFunc(_) => stack.push(WasmType::r#ref("$JSFunc")),
        W::StructNew(name) => {
            let Some(WasmType::Struct(fields)) = module.get_type_by_name(name) else { return None };
            pop(stack, fields.len())?;
            stack.push(WasmType::r#ref(name));
        }
        W::StructGet(name, member) => {
            pop(stack, 1)?;
            stack.push(field(name, member)?);
        }
        W::StructSet(..) => pop(stack, 2)?,
        W::ArrayNew(name) => {
            pop(stack, 2)?;
            stack.push(WasmType::r#ref(name));
        }
        W::ArrayNewFixed(name, count) => {
            pop(stack, *count as usize)?;
            stack.push(WasmType::r#ref(name));
        }
        W::ArrayGet(name) | W::ArrayGetU(name) => {
            let Some(WasmType::Array { ty, .. }) = module.get_type_by_name(name) else { return None };
            pop(stack, 2)?;
            stack.push(*ty);
        }
        W::ArraySet(_) => pop(stack, 3)?,
        W::Block { signature, .. } => {
            if !signature.params.is_empty() {
                return None;
            }
            stack.extend(signature.result.clone());
        }
        W::Loop { .. } => {}
        W::If { then, r#else } => {
            pop(stack, 1)?;
            let then = list_shape(module, function, &then.borrow());
            let otherwise = match r#else {
                Some(r#else) => list_shape(module, function, &r#else.borrow()),
                None => Shape::Known(vec![]),
            };
            match (then, otherwise) {
                (Shape::Known(a), Shape::Known(b)) if a == b => stack.extend(a),
                (Shape::Known(a), Shape::Unreachable) | (Shape::Unreachable, Shape::Known(a)) => stack.extend(a),
                (Shape::Unreachable, Shape::Unreachable) => return Some(false),
                _ => return None,
            }
        }
        W::Try { try_block, catches, catch_all } => {
            // A tagged catch arm starts with the exception payload.
            let mut arms = vec![list_shape(module, function, &try_block.borrow())];
            arms.extend(catches.iter().map(|(_, arm)| {
                list_shape_from(module, function, vec![WasmType::Anyref], &arm.borrow())
            }));
            arms.extend(catch_all.iter().map(|arm| list_shape(module, function, &arm.borrow())));
            let mut result: Option<Vec<WasmType>> = None;
            for arm in arms {
                match arm {
                    Shape::Known(values) => match &result {
                        Some(previous) if *previous != values => return None,
                        _ => result = Some(values),
                    },
                    Shape::Unreachable => {}
                    Shape::Unknown => return None,
                }
            }
            match result {
                Some(values) => stack.extend(values),
                None => return Some(false),
            }
        }
        W::Return | W::ReturnCall(_) | W::Br(_) | W::Throw(_) => return Some(false),
        other => {
            // Numeric instructions, classified by their text form.
            let text = other.to_string();
            let (ty, operation) = text.trim().split_once('.')?;
            if operation.contains(char::is_whitespace) {
                return None;
            }
            let ty = match ty {
                "i32" => WasmType::I32,
                "i64" => WasmType::I64,
                "f32" => WasmType::F32,
                "f64" => WasmType::F64,
                _ => return None,
            };
            let (count, result) = match operation {
                "eq" | "ne" | "lt" | "lt_s" | "lt_u" | "le" | "le_s" | "le_u" | "gt" | "gt_s"
                | "gt_u" | "ge" | "ge_s" | "ge_u" => (2, WasmType::I32),
                "eqz" => (1, WasmType::I32),
                "add" | "sub" | "mul" | "div" | "div_s" | "div_u" | "rem_s" | "rem_u" | "and"
                | "or" | "xor" | "shl" | "shr_s" | "shr_u" | "min" | "max" | "copysign" => (2, ty),
                "neg" | "abs" | "floor" | "ceil" | "trunc" | "nearest" | "sqrt" => (1, ty),
                operation if operation.starts_with("convert_")
                    || operation.starts_with("trunc_")
                    || operation.starts_with("reinterpret_")
                    || operation.starts_with("extend")
                    || operation.starts_with("wrap_")
                    || operation.starts_with("promote_")
                    || operation.starts_with("demote_") => (1, ty),
                _ => return None,
            };
            pop(stack, count)?;
            stack.push(result);
        }
    }
    Some(true)
}

struct FunctionTranformer<'a, 'b> {
    key: FunctionKey,
    cursor: &'a mut InstructionsCursor<'b>,
    func_name: String,
    state_fields: Vec<StructField>,
    type_name: String,
    counter: usize,
    replaced_await: bool,
    label_to_func: HashMap<String, String>,
    // Branch targets visible in each split function. Sibling blocks and
    // loops reuse labels, so a continuation must not see the mapping of a
    // later sibling that happened to be split first.
    inherited_labels: HashMap<FunctionKey, HashMap<String, String>>,
    // This is a simplification. If this converter was to work on the most general case
    // it would have to handle multiple catch arms and catch_all. So far we always
    // use only one cactch block with a label
    try_blocks_stack: VecDeque<(InstructionsList, String, InstructionsList)>,
}

impl<'a, 'b> FunctionTranformer<'a, 'b> {
    fn new(cursor: &'a mut InstructionsCursor<'b>, key: FunctionKey) -> Self {
        let func = cursor.module_mut().get_function_by_key_unchecked_mut(key);
        let func_name = func.name.clone();

        let type_name = get_type_name(&func_name);

        // the state type is a struct that keeps the entire state of the function: stack values and
        // all variables. It will be used to save the current state and allow us to restore from
        // the saved state when calling a promise callback or a result of a split function
        let ty = create_state_type(func);

        // now that the state type has been created we can add stuff that doesn't have to be on the
        // state stack, like state elements itselfs
        if func.locals.get(tarnik_ast::NameText::new("$state")).is_none() {
            func.add_local_exact("$stack_state", WasmType::r#ref("$StackArray"));
            func.add_local_exact("$state", WasmType::r#ref(&type_name));
            func.add_local_exact("$stack_temp", WasmType::Anyref);
            cursor.module_mut().add_type(&type_name, ty.clone());
        }

        let WasmType::Struct(fields) = ty else {
            unreachable!("state type is a struct")
        };

        FunctionTranformer {
            cursor,
            key,
            func_name: func_name.to_string(),
            type_name,
            state_fields: fields,
            counter: 0,
            replaced_await: false,
            label_to_func: Default::default(),
            inherited_labels: Default::default(),
            try_blocks_stack: Default::default(),
        }
    }

    fn transform(&mut self, key: FunctionKey) {
        self.cursor.set_current_function_by_key(key).unwrap();
        if let Some(labels) = self.inherited_labels.remove(&key) {
            self.label_to_func = labels;
        }

        // Block-scope locals restore `$scope` when leaving lexical blocks.
        // They are assigned at block entry, but the first loop split can
        // capture them before that block has run. Seed these bookkeeping
        // locals from the established parent scope on initial function entry.
        // Resumed callbacks restore their saved locals and do not run here.
        self.initialize_block_scope_locals();

        let additional_keys = self.split_blocks(vec![]);

        // reset the cursor
        self.cursor.set_current_function_by_key(key).unwrap();

        self.transform_brs();

        // reset the cursor
        self.cursor.set_current_function_by_key(key).unwrap();

        let additional_keys = self.transform_await_keywords(additional_keys);

        if self.replaced_await {
            // A transformed function needs a result on fallthrough. Keep one
            // null result when needed, but do not leave result values after a
            // terminal instruction. In particular, a callback may already
            // end in a tail call; a null appended here can later be moved into
            // another callback when that callback is split at a subsequent
            // yield, making the generated Wasm invalid.
            let instructions = self.cursor.current_instructions_list();
            ensure_single_fallthrough_result(&mut instructions.borrow_mut());
        }

        if !additional_keys.is_empty() {
            for key in additional_keys {
                self.replaced_await = false;
                self.transform(key);
            }
        }
    }

    fn initialize_block_scope_locals(&mut self) {
        let (has_parent_scope, block_scope_locals) = {
            let func = self.cursor.current_function();
            let has_parent_scope = func
                .params
                .iter()
                .any(|(name, _)| name.as_deref() == Some("$parentScope"));
            let block_scope_locals = func
                .locals
                .keys()
                .filter(|name| name.starts_with("$block_scope-"))
                .cloned()
                .collect::<Vec<_>>();
            (has_parent_scope, block_scope_locals)
        };
        if !has_parent_scope || block_scope_locals.is_empty() {
            return;
        }

        let body = self.cursor.current_instructions_list();
        let mut body = body.borrow_mut();
        let Some(scope_init) = body
            .windows(2)
            .position(|pair| {
                matches!(&pair[0], W::LocalGet(name) if name == "$parentScope")
                    && matches!(&pair[1], W::LocalSet(name) if name == "$scope")
            })
        else {
            // Generated resume callbacks also carry `$parentScope`, but load
            // `$scope` from their saved state instead. Their block-scope
            // locals must remain the restored values.
            return;
        };
        let mut initializers = Vec::with_capacity(block_scope_locals.len() * 2);
        for name in block_scope_locals {
            initializers.push(W::local_get("$scope"));
            initializers.push(W::local_set(name));
        }
        body.splice(scope_init + 2..scope_init + 2, initializers);
    }

    // TODO: do we even need this? it looks like brs are transformed in split_blocks already
    fn transform_brs(&mut self) {
        while let Some(instr) = self.cursor.next() {
            match instr {
                W::If { .. } => {
                    let mut iterator = self.cursor.enter_block().unwrap();

                    while iterator.next(self.cursor) {
                        self.transform_brs();
                    }

                    self.cursor.exit_block();
                }
                W::Try { .. } => {
                    let mut iterator = self.cursor.enter_block().unwrap();

                    while iterator.next(self.cursor) {
                        self.transform_brs();
                    }

                    self.cursor.exit_block();
                }
                W::Loop { .. } => {
                    let mut iterator = self.cursor.enter_block().unwrap();

                    while iterator.next(self.cursor) {
                        self.transform_brs();
                    }

                    self.cursor.exit_block();
                }
                W::Block { .. } => {
                    let mut iterator = self.cursor.enter_block().unwrap();

                    while iterator.next(self.cursor) {
                        self.transform_brs();
                    }

                    self.cursor.exit_block();
                }
                W::BrIf(label) => {
                    if let Some(func_name) = self.label_to_func.get(label.as_str()) {
                        let old_position = self.cursor.current_position();
                        self.cursor.replace_current(vec![W::r#if(
                            vec![
                                ..self.save_state_instructions(),
                                W::local_get("$state"),
                                W::return_call(with_dollar(func_name)),
                            ],
                            None,
                        )]);

                        // TODO: why do we have to return to the previous position?
                        self.cursor.set_position(old_position);
                    }
                }
                W::Br(label) => {
                    if let Some(func_name) = self.label_to_func.get(label.as_str()) {
                        let old_position = self.cursor.current_position();
                        self.cursor.replace_current(vec![
                            ..self.save_state_instructions(),
                            W::local_get("$state"),
                            W::return_call(with_dollar(func_name)),
                        ]);

                        self.cursor.set_position(old_position);
                    }
                }
                _ => {}
            }
        }
    }

    fn transform_await_keywords(
        &mut self,
        mut additional_keys: Vec<FunctionKey>,
    ) -> Vec<FunctionKey> {
        while let Some(instr) = self.cursor.next() {
            match instr {
                W::If { .. } => {
                    // This looks like it's quite common, might be nice to prepare a standard way to
                    // traversing all of the blocks, maybe sth like a visitor pattern
                    let mut iterator = self.cursor.enter_block().unwrap();

                    while iterator.next(self.cursor) {
                        additional_keys = self.transform_await_keywords(additional_keys);
                    }

                    self.cursor.exit_block();
                }
                W::Try {
                    try_block,
                    mut catches,
                    catch_all: _,
                } => {
                    let mut iterator = self.cursor.enter_block().unwrap();

                    let mut i = 0;
                    while iterator.next(self.cursor) {
                        if i == 0 {
                            // We always have at least one catch block at the moment, so it should
                            // be safe to unwrap()
                            let (catch_label, catch_instructions) = catches.pop().unwrap();

                            self.try_blocks_stack.push_back((
                                try_block.borrow().clone(),
                                catch_label.to_string(),
                                catch_instructions.borrow().clone(),
                            ));
                        } else {
                            self.try_blocks_stack.pop_back();
                        }
                        additional_keys = self.transform_await_keywords(additional_keys);
                        i += 1;
                    }

                    self.cursor.exit_block();
                }
                W::Loop { .. } => {
                    let mut iterator = self.cursor.enter_block().unwrap();

                    while iterator.next(self.cursor) {
                        additional_keys = self.transform_await_keywords(additional_keys);
                    }

                    self.cursor.exit_block();
                }
                W::Block { .. } => {
                    let mut iterator = self.cursor.enter_block().unwrap();

                    while iterator.next(self.cursor) {
                        additional_keys = self.transform_await_keywords(additional_keys);
                    }

                    self.cursor.exit_block();
                }
                W::Call(name) if name == "$__await__" || name == "$__await_drop__" => {
                    let function = self.split_at_await(name.to_string());

                    let key = self.add_split_function(function);
                    additional_keys.push(key);
                }
                W::Call(name) if is_generator_suspension(&name) => {
                    // An earlier split can leave code after a try whose arms
                    // all transferred control. That code never runs; drop it
                    // rather than splitting a suspension of unknown operands.
                    let unreachable = {
                        let list = self.cursor.current_instructions_list();
                        let instructions = list.borrow();
                        let prefix = &instructions[0..self.cursor.current_position()];
                        let entry = entry_operands(self.cursor);
                        matches!(
                            list_shape_from(self.cursor.module(), self.cursor.current_function(), entry, prefix),
                            Shape::Unreachable
                        )
                    };
                    if unreachable {
                        // The Wasm validator still treats code after the
                        // try as reachable, so end it with a throw that
                        // never runs.
                        self.cursor.replace_till_the_end_of_the_block(vec![
                            W::ref_null_any(),
                            W::throw("$JSException"),
                        ]);
                        continue;
                    }
                    let function = self.split_at_yield(name.to_string());

                    let key = self.add_split_function(function);
                    additional_keys.push(key);
                }
                _ => {}
            }
        }

        additional_keys
    }

    fn split_blocks(&mut self, mut additional_keys: Vec<FunctionKey>) -> Vec<FunctionKey> {
        while let Some(instr) = self.cursor.next() {
            match instr {
                W::If { .. } => {
                    // This looks like it's quite common, might be nice to prepare a standard way to
                    // traversing all of the blocks, maybe sth like a visitor pattern
                    let mut iterator = self.cursor.enter_block().unwrap();

                    while iterator.next(self.cursor) {
                        additional_keys = self.split_blocks(additional_keys);
                    }

                    self.cursor.exit_block();
                }
                W::Try { .. } => {
                    let mut iterator = self.cursor.enter_block().unwrap();

                    while iterator.next(self.cursor) {
                        additional_keys = self.split_blocks(additional_keys);
                    }

                    self.cursor.exit_block();
                }
                W::Loop {
                    label,
                    instructions,
                } => {
                    let start = self.split_name(loop_start_name(&self.func_name, &label));
                    let end = self.split_name(loop_end_name(&self.func_name, &label));
                    self.label_to_func.insert(label.to_string(), start.clone());
                    self.split_loop(label.to_string(), instructions, start, end, &mut additional_keys);
                }
                W::Block {
                    signature: _,
                    label: block_label,
                    instructions: block_instructions,
                } => {
                    let end = self.split_name(block_end_name(&self.func_name, &block_label));
                    self.label_to_func.insert(block_label.to_string(), end.clone());
                    self.split_block(block_label.to_string(), block_instructions, end, &mut additional_keys);
                }
                _ => {}
            }
        }

        additional_keys
    }

    fn add_split_function(&mut self, function: WatFunction) -> FunctionKey {
        let key = self.cursor.module_mut().add_function(function);
        self.inherited_labels.insert(key, self.label_to_func.clone());
        key
    }

    fn get_func_name(&mut self) -> String {
        self.counter += 1;
        format!("fc-{}-{}", self.func_name, self.counter)
    }

    /// Labels are reused by sibling blocks and loops, which can be split in
    /// the same coroutine (for example two loops after one suspension).
    fn split_name(&mut self, base: String) -> String {
        self.counter += 1;
        format!("{base}-{}", self.counter)
    }

    fn split_block(
        &mut self,
        block_label: String,
        instructions: Rc<RefCell<InstructionsList>>,
        block_end_name: String,
        mut additional_keys: &mut Vec<FunctionKey>,
    ) {
        // We're splitting a block here, so we need to put a split point at the *end* of the block
        // cause any br or br_if instructions can jump to the end of the block. We don't care as
        // much about the beginning of the block. So in essence we want to replace the block body
        // and everything that came before the block with straight code (like the block haven't
        // happened) and create a new function that will lead to the code after the block
        let func = self.cursor.current_function().clone();
        let mut block_end_func = self.create_block_func(&func, without_dollar(&block_end_name));

        let mut block_instructions = instructions.borrow().clone();
        if block_instructions.is_empty() {
            // An empty block (such as an empty loop body) still needs one
            // instruction in its place for the cursor to replace.
            block_instructions.push(W::Nop);
        }

        let old_position = self.cursor.current_position();

        // Replace the block with the insides of the block
        self.cursor.replace_current(block_instructions);
        // Now the cursor is at the end of the inserted code, so let's hop to the next instruction
        self.cursor.next();

        let new_instructions = vec![
            ..self.save_state_instructions(),
            W::local_get("$state"),
            W::return_call(with_dollar(&block_end_name)),
        ];

        if self.cursor.is_last() {
            // insert something to replace, so we can run the next step, if there's nothing
            // TODO: this could also be done by fixing
            // replace_till_the_end_of_function_try_catch_aware to work properly without a next
            // instruction
            self.cursor.insert_after_current(vec![W::Nop]);
            self.cursor.next();
        }

        // replace the rest of the code with a call to the "end of the block". We will extract all
        // this code into an "end of the block" callback function
        let rest = self
            .cursor
            .replace_till_the_end_of_function_try_catch_aware(new_instructions)
            .unwrap();

        // the end of the block function includes everything that was places after the block
        // Expression-statement continuations discard their values, while
        // return paths terminate. A live fallthrough therefore needs one
        // callback result sentinel; terminal paths must not retain one.
        let mut block_end_body = vec![
            ..self.extract_state_instructions(),
            ..rest,
            W::ref_null_any(),
        ];
        ensure_single_fallthrough_result(&mut block_end_body);
        block_end_func.set_body(block_end_body);

        // The caller scans with `next()`. Rewind one position so it sees the
        // first instruction that replaced this block; otherwise that first
        // nested block/loop is skipped and its labels never get rewritten.
        if old_position == 0 {
            self.cursor.reset();
        } else {
            self.cursor.set_position(old_position - 1);
        }

        // we will need to transform the newly added function, so pass it to additional_keys
        let key = self.add_split_function(block_end_func);
        additional_keys.push(key);
    }

    fn split_loop(
        &mut self,
        label: String,
        instructions: Rc<RefCell<InstructionsList>>,
        loop_start_name: String,
        loop_end_name: String,
        additional_keys: &mut Vec<FunctionKey>,
    ) {
        // We split the loop in two places - beginning and the end of the loop. I *think* it would
        // be enough to split only in the beginning cause this is where any of the jumps would go,
        // but I was unable to remove the "end of the loop" split without breaking the code
        // TODO: try to remove the end of the loop function
        let func = self.cursor.current_function().clone();

        let mut loop_start_func = self.create_block_func(&func, without_dollar(&loop_start_name));
        let mut loop_end_func = self.create_block_func(&func, without_dollar(&loop_end_name));

        // Get the loop body instructions, append the call to the end function and put them in the
        // context of try/catch parent blocks
        let mut loop_instructions = instructions.borrow().clone();
        loop_instructions.append(&mut vec![
            ..self.save_state_instructions(),
            W::local_get("$state"),
            W::return_call(loop_end_name),
        ]);
        let loop_instructions = self
            .cursor
            .fetch_till_the_end_of_function_try_catch_aware(Some(loop_instructions))
            .unwrap();

        // Replace the loop with a call to the start function
        let old_position = self.cursor.current_position();
        self.cursor.replace_current(vec![
            ..self.save_state_instructions(),
            W::local_get("$state"),
            W::return_call(loop_start_name),
        ]);

        if self.cursor.is_last() {
            // insert something to replace, so we can run the next step, if there's nothing
            // TODO: this could also be done by fixing
            // replace_till_the_end_of_function_try_catch_aware to work properly without a next
            // instruction
            self.cursor.insert_after_current(vec![W::Nop]);
        }
        self.cursor.next();

        let rest = self
            .cursor
            .replace_till_the_end_of_function_try_catch_aware(vec![])
            .unwrap();

        // Set up loop start function body
        loop_start_func.set_body(vec![
            ..self.extract_state_instructions(),
            ..loop_instructions,
        ]);
        // Set up loop start function body
        loop_end_func.set_body(vec![..self.extract_state_instructions(), ..rest]);

        self.cursor.set_position(old_position);

        // Add both functions to module
        let start_key = self.add_split_function(loop_start_func);
        additional_keys.push(start_key);
        let end_key = self.add_split_function(loop_end_func);
        additional_keys.push(end_key);
    }

    fn split_at_yield(&mut self, name: String) -> WatFunction {
        // The temporary must exist before `func` is cloned: code after an
        // `if` containing a suspension point is shared with the callbacks of
        // earlier suspension points, so callbacks must declare it as well.
        self.cursor
            .current_function_mut()
            .add_local_exact("$yield_arg", WasmType::Anyref);
        // we need to break the function into two
        let func = self.cursor.current_function().clone();
        // new function name
        let callback_function_name = self.get_func_name();
        // type holding the state
        let type_name = &self.type_name;

        let mut stack = {
            let instructions_list = self.cursor.current_instructions_list();
            let instructions = instructions_list.borrow();
            let prefix = &instructions[0..self.cursor.current_position()];
            // Prefer the exact operand shape; the cursor's approximation
            // ignores parameters and some GC instruction results.
            let entry = entry_operands(self.cursor);
            match list_shape_from(self.cursor.module(), self.cursor.current_function(), entry, prefix) {
                Shape::Known(types) => {
                    let mut stack = StackState::new();
                    for ty in types {
                        stack.push(ty);
                    }
                    stack
                }
                _ => self.cursor.analyze_stack_state(prefix),
            }
        };

        let mut stack_instructions = vec![
            W::ref_null_any(),
            if stack.is_empty() {
                W::I32Const(0)
            } else {
                W::I32Const((stack.len() - 1) as i32)
            },
            W::array_new("$StackArray"),
            W::local_set("$stack_state"),
        ];
        let mut stack_extraction_instructions = vec![
            W::local_get("$state"),
            W::struct_get(type_name, "$stack"),
            W::local_set("$stack_state"),
        ];

        let mut stack_extraction_temp = VecDeque::new();
        stack.pop(); // pop type being the current promise
        let mut i = 0;
        while let Some(ty) = stack.pop() {
            if matches!(ty, WasmType::I32 | WasmType::I64 | WasmType::F32 | WasmType::F64) {
                // a primitive, first create a heap allocated value
                let primitive_name = match ty {
                    WasmType::I32 => "$StackI32",
                    WasmType::I64 => "$StackI64",
                    WasmType::F32 => "$StackF32",
                    WasmType::F64 => "$StackF64",
                    _ => unreachable!(),
                };
                stack_instructions.append(&mut vec![
                    W::struct_new(primitive_name),
                    W::local_set("$stack_temp"),
                    W::local_get("$stack_state"),
                    W::I32Const(i),
                    W::local_get("$stack_temp"),
                    W::array_set("$StackArray"),
                ]);

                stack_extraction_temp.push_front(vec![
                    W::local_get("$stack_state"),
                    W::I32Const(i),
                    W::array_get("$StackArray"),
                    W::ref_cast(WasmType::r#ref(primitive_name)),
                    W::struct_get(primitive_name, "$value"),
                ]);
            } else {
                // it's an allocated object, just add to the array
                stack_instructions.append(&mut vec![
                    W::local_set("$stack_temp"),
                    W::local_get("$stack_state"),
                    W::I32Const(i),
                    W::local_get("$stack_temp"),
                    W::array_set("$StackArray"),
                ]);

                stack_extraction_temp.push_front(vec![
                    W::local_get("$stack_state"),
                    W::I32Const(i),
                    W::array_get("$StackArray"),
                    W::ref_cast(ty),
                ]);
            }
            i += 1;
        }

        for mut se in stack_extraction_temp {
            stack_extraction_instructions.append(&mut se);
        }

        stack_instructions.push(W::local_get("$stack_state"));

        // TODO: at the moment I assume all of the params/locals are always named, which is
        // the case so far, but it might change in the future, so it might be good to fix
        // this
        let params_and_locals_instructions: InstructionsList = self
            .state_fields
            .iter()
            .filter_map(|struct_field| {
                let name = struct_field.clone().name.unwrap();
                if name != "$stack" {
                    Some(W::local_get(with_dollar(&name)))
                } else {
                    None
                }
            })
            .collect();

        let yield_arg_local = "$yield_arg".to_string();

        let mut callback_function = WatFunction::new(callback_function_name.clone());
        callback_function.params = vec![
            (Some("$parentScope".into()), WasmType::r#ref("$Scope")),
            (Some("$this".into()), WasmType::Anyref),
            (Some("$arguments".into()), WasmType::r#ref("$JSArgs")),
            (Some("$meta".into()), WasmType::Anyref),
        ];
        // we need to filter out locals that may have been defined in parent functions that don't
        // ahdere to the JSFunc format
        callback_function.locals = func
            .locals
            .clone()
            .into_iter()
            .filter(|(name, _)| {
                *name != "$this"
                    && *name != "$arguments"
                    && *name != "$parentScope"
                    && *name != "$meta"
            })
            .collect::<tarnik_ast::Locals>();

        if !self.cursor.current_function().local_exists("$state") {
            callback_function
                .locals
                .insert("$state".into(), WasmType::r#ref(type_name));
        }

        callback_function.results = vec![WasmType::Anyref];
        callback_function.add_local_exact("$__yield_result__", WasmType::Anyref);
        callback_function.add_local_exact("$__resume_packet__", WasmType::Anyref);

        let resume_restore_instructions = stack_extraction_instructions.len();

        // replace await
        let replacement_instructions = if generator_suspension_uses_value(&name) {
            vec![
                ..stack_extraction_instructions,
                W::local_get("$__yield_result__"),
            ]
        } else {
            vec![..stack_extraction_instructions, W::Nop]
        };

        let old_position = self.cursor.current_position();
        let _ = self.cursor.replace_current(replacement_instructions);
        self.cursor.set_position(old_position);
        self.replaced_await = true;

        let active_try_arm_path = self.cursor.active_try_arm_path();

        let return_generator_callback = match name.as_str() {
            "$__yield_delegate__" => "$return_custom_generator_result",
            "$__yield_await__" | "$__yield_await_drop__" => "$fs_generator_suspend_await",
            "$__yield_async__" | "$__yield_async_drop__" => "$fs_generator_suspend_async_yield",
            _ => "$return_custom_generator_callback",
        };

        // Here, we have to replace the await by creating a thenable. The old code (ie. the code
        // that will be executed after the thenable resolves) goes into the callback function
        let old_instructions = self
            .cursor
            .replace_till_the_end_of_function_try_catch_aware(vec![
                W::local_set(&yield_arg_local),
                // save the entire function state in a prepared struct
                // stack state should be on the stack here
                ..stack_instructions,
                ..params_and_locals_instructions,
                W::struct_new(type_name),
                W::local_set("$state"),
                // W::local_get(&thenable_obj_local),
                // we're setting scope to global scope for now, it will be fetched from state
                // anyway
                W::global_get("$global_scope"),
                W::ref_cast(WasmType::r#ref("$Scope")),
                // second argument is the function ref
                W::ref_func(format!("${callback_function_name}")),
                // third argument is `this`, we will keep the state here
                W::local_get("$state"),
                // this will be the callback function
                W::call("$new_function"),
                W::global_get("$current_home_object"),
                W::call("$fs_set_function_execution_context"),
                W::local_get(&yield_arg_local),
                W::return_call(return_generator_callback),
            ]);

        let params_and_locals_extraction: InstructionsList = self
            .state_fields
            .iter()
            // TODO: remove these clones
            .filter(|s| {
                s.name.clone().unwrap() != "$stack"
                    && s.name.clone().unwrap() != "$__yield_result__"
            })
            .flat_map(|struct_field| {
                let name = &struct_field.clone().name.unwrap();
                vec![
                    W::local_get("$state"),
                    W::struct_get(type_name, name),
                    W::local_set(name),
                ]
            })
            .collect();

        let resume_value = vec![
            W::local_get("$__resume_packet__"),
            W::ref_cast(WasmType::r#ref("$GeneratorResume")),
            W::struct_get("$GeneratorResume", "$value"),
        ];
        let resume_kind = vec![
            W::local_get("$__resume_packet__"),
            W::ref_cast(WasmType::r#ref("$GeneratorResume")),
            W::struct_get("$GeneratorResume", "$kind"),
        ];
        let mut resume_dispatch = vec![
            W::local_get("$__resume_packet__"),
            W::ref_test(WasmType::r#ref("$GeneratorResume")),
            W::r#if(
                vec![
                    ..resume_kind.clone(), W::i32_const(1), W::I32Eq,
                    W::r#if(vec![..resume_value.clone(), W::throw("$GeneratorReturn")], None),
                    ..resume_kind, W::i32_const(2), W::I32Eq,
                    W::r#if(vec![..resume_value.clone(), W::throw("$JSException")], None),
                    ..resume_value, W::local_set("$__yield_result__"),
                ],
                Some(vec![W::local_get("$__resume_packet__"), W::local_set("$__yield_result__")]),
            ),
        ];
        let mut continuation = old_instructions.unwrap_or_default();
        assert!(Self::prepend_at_active_handler(
            &mut continuation,
            &active_try_arm_path,
            &mut resume_dispatch,
            resume_restore_instructions,
        ), "generator continuation did not preserve its active try/catch arm path");
        let body: InstructionsList = vec![
            W::local_get("$arguments"),
            W::call("$first_argument_or_null"),
            W::local_set("$__resume_packet__"),
            W::local_get("$this"),
            W::ref_cast(WasmType::r#ref(type_name)),
            W::local_set("$state"),
            ..params_and_locals_extraction,
            // `$stack_state` is a non-null reference local added after the state
            // type is created, so it is not restored by the generic fields loop.
            // Initialize it before injected abrupt completions can enter a handler.
            W::local_get("$state"),
            W::struct_get(type_name, "$stack"),
            W::local_set("$stack_state"),
            ..continuation,
            W::return_call("$empty_generator_callback"),
        ];

        self.cursor.set_position(old_position);

        callback_function.set_body(body);
        callback_function
    }

    fn prepend_at_active_handler(
        body: &mut InstructionsList,
        path: &[tarnik_ast::cursor::BlockArm],
        prefix: &mut InstructionsList,
        insertion_index: usize,
    ) -> bool {
        use tarnik_ast::cursor::BlockArmType;
        let Some((arm, remaining)) = path.split_first() else {
            if insertion_index > body.len() {
                return false;
            }
            body.splice(insertion_index..insertion_index, std::mem::take(prefix));
            return true;
        };
        let Some(W::Try { try_block, catches, catch_all }) = body.first() else {
            return false;
        };
        match &arm.arm_type {
            BlockArmType::Try => Self::prepend_at_active_handler(&mut try_block.borrow_mut(), remaining, prefix, insertion_index),
            BlockArmType::Catch(tag) => {
                if let Some((_, instructions)) = catches.iter().find(|(name, _)| name == tag) {
                    Self::prepend_at_active_handler(&mut instructions.borrow_mut(), remaining, prefix, insertion_index)
                } else { false }
            }
            BlockArmType::CatchAll => {
                if let Some(instructions) = catch_all {
                    Self::prepend_at_active_handler(&mut instructions.borrow_mut(), remaining, prefix, insertion_index)
                } else { false }
            }
            _ => unreachable!("active try path only contains try/catch arms"),
        }
    }

    fn split_at_await(&mut self, name: String) -> WatFunction {
        // The temporary must exist before `func` is cloned: code after an
        // `if` containing a suspension point is shared with the callbacks of
        // earlier suspension points, so callbacks must declare it as well.
        self.cursor
            .current_function_mut()
            .add_local_exact("$thenable_obj", WasmType::Anyref);
        // we need to break the function into two
        let func = self.cursor.current_function().clone();
        // new function name
        let callback_function_name = self.get_func_name();
        // type holding the state
        let type_name = &self.type_name;

        let mut stack = {
            let instructions_list = self.cursor.current_instructions_list();
            let instructions = instructions_list.borrow();
            self.cursor
                .analyze_stack_state(&instructions[0..self.cursor.current_position()])
        };

        let mut stack_instructions = vec![
            W::ref_null_any(),
            if stack.is_empty() {
                W::I32Const(0)
            } else {
                W::I32Const((stack.len() - 1) as i32)
            },
            W::array_new("$StackArray"),
            W::local_set("$stack_state"),
        ];
        let mut stack_extraction_instructions = vec![
            W::local_get("$state"),
            W::struct_get(type_name, "$stack"),
            W::local_set("$stack_state"),
        ];

        let mut stack_extraction_temp = VecDeque::new();
        stack.pop(); // pop type being the current promise
        let mut i = 0;
        while let Some(ty) = stack.pop() {
            if ty.is_numeric() {
                // a primitive, first create a heap allocated value
                let primitive_name = match ty {
                    WasmType::I32 => "$StackI32",
                    WasmType::I64 => "$StackI64",
                    WasmType::F32 => "$StackF32",
                    WasmType::F64 => "$StackF64",
                    _ => unreachable!(),
                };
                stack_instructions.append(&mut vec![
                    W::struct_new(primitive_name),
                    W::local_set("$stack_temp"),
                    W::local_get("$stack_state"),
                    W::I32Const(i),
                    W::local_get("$stack_temp"),
                    W::array_set("$StackArray"),
                ]);

                stack_extraction_temp.push_front(vec![
                    W::local_get("$stack_state"),
                    W::I32Const(i),
                    W::array_get("$StackArray"),
                    W::ref_cast(WasmType::r#ref(primitive_name)),
                    W::struct_get(primitive_name, "$value"),
                ]);
            } else {
                // it's an allocated object, just add to the array
                stack_instructions.append(&mut vec![
                    W::local_set("$stack_temp"),
                    W::local_get("$stack_state"),
                    W::I32Const(i),
                    W::local_get("$stack_temp"),
                    W::array_set("$StackArray"),
                ]);

                stack_extraction_temp.push_front(vec![
                    W::local_get("$stack_state"),
                    W::I32Const(i),
                    W::array_get("$StackArray"),
                    W::ref_cast(ty),
                ]);
            }
            i += 1;
        }

        for mut se in stack_extraction_temp {
            stack_extraction_instructions.append(&mut se);
        }

        stack_instructions.push(W::local_get("$stack_state"));

        // TODO: at the moment I assume all of the params/locals are always named, which is
        // the case so far, but it might change in the future, so it might be good to fix
        // this
        let params_and_locals_instructions: InstructionsList = self
            .state_fields
            .iter()
            .filter_map(|struct_field| {
                let name = struct_field.clone().name.unwrap();
                if name != "$stack" {
                    Some(W::local_get(with_dollar(&name)))
                } else {
                    None
                }
            })
            .collect();

        let thenable_obj_local = "$thenable_obj".to_string();

        let mut callback_function = WatFunction::new(callback_function_name.clone());
        callback_function.params = vec![
            (Some("$parentScope".into()), WasmType::r#ref("$Scope")),
            (Some("$this".into()), WasmType::Anyref),
            (Some("$arguments".into()), WasmType::r#ref("$JSArgs")),
            (Some("$meta".into()), WasmType::Anyref),
        ];
        // we need to filter out locals that may have been defined in parent functions that don't
        // ahdere to the JSFunc format
        callback_function.locals = func
            .locals
            .clone()
            .into_iter()
            .filter(|(name, _)| {
                *name != "$this"
                    && *name != "$arguments"
                    && *name != "$parentScope"
                    && *name != "$meta"
            })
            .collect::<tarnik_ast::Locals>();

        if !self.cursor.current_function().local_exists("$state") {
            callback_function
                .locals
                .insert("$state".into(), WasmType::r#ref(type_name));
        }

        callback_function.results = vec![WasmType::Anyref];
        callback_function.add_local_exact("$__resolved_value__", WasmType::Anyref);

        // replace await
        let replacement_instructions = if name == "$__await__" {
            vec![
                ..stack_extraction_instructions,
                W::local_get("$__resolved_value__"),
            ]
        } else {
            vec![..stack_extraction_instructions, W::Nop]
        };

        let old_position = self.cursor.current_position();
        let _ = self.cursor.replace_current(replacement_instructions);
        self.cursor.set_position(old_position);
        self.replaced_await = true;

        // Here, we have to replace the await by creating a thenable. The old code (ie. the code
        // that will be executed after the thenable resolves) goes into the callback function
        let old_instructions = self
            .cursor
            .replace_till_the_end_of_function_try_catch_aware(vec![
                W::local_set(&thenable_obj_local),
                // save the entire function state in a prepared struct
                // stack state should be on the stack here
                ..stack_instructions,
                ..params_and_locals_instructions,
                W::struct_new(type_name),
                W::local_set("$state"),
                // W::local_get(&thenable_obj_local),
                // we're setting scope to global scope for now, it will be fetched from state
                // anyway
                W::global_get("$global_scope"),
                W::ref_cast(WasmType::r#ref("$Scope")),
                // second argument is the function ref
                W::ref_func(format!("${callback_function_name}")),
                // third argument is `this`, we will keep the state here
                W::local_get("$state"),
                // this will be the callback function
                W::call("$new_function"),
                W::global_get("$current_home_object"),
                W::call("$fs_set_function_execution_context"),
                W::local_get(&thenable_obj_local),
                W::return_call("$push_thenable"),
            ]);

        let params_and_locals_extraction: InstructionsList = self
            .state_fields
            .iter()
            // TODO: remove these clones
            .filter(|s| s.name.clone().unwrap() != "$stack")
            .flat_map(|struct_field| {
                let name = &struct_field.clone().name.unwrap();
                vec![
                    W::local_get("$state"),
                    W::struct_get(type_name, name),
                    W::local_set(name),
                ]
            })
            .collect();

        let body: InstructionsList = vec![
            W::local_get("$arguments"),
            W::I32Const(0),
            W::call("$get_arguments_element"),
            W::local_set("$__resolved_value__"),
            W::local_get("$this"),
            W::ref_cast(WasmType::r#ref(type_name)),
            W::local_set("$state"),
            ..params_and_locals_extraction,
            ..old_instructions.unwrap_or_default(),
            // TODO: this instruction creates a problem with nested awaits and it seems the code
            // works without it cause `old_instructions` usually end with a return anyway, but I
            // want to keep an eye on it, if this part breaks
            // W::ref_null_any(),
        ];

        self.cursor.set_position(old_position);

        callback_function.set_body(body);
        callback_function
    }

    fn create_block_func(&mut self, func: &WatFunction, name: String) -> WatFunction {
        let mut block_func = WatFunction::new(name);
        // here the callback function gets the scope, state, and this as arguments
        block_func.params = vec![(Some("$state".into()), WasmType::r#ref(&self.type_name))];
        block_func.locals = func
            .locals
            .clone()
            .into_iter()
            .filter(|(name, _)| *name != "$state")
            .collect::<tarnik_ast::Locals>();
        block_func
            .locals
            .insert("$arguments".into(), WasmType::r#ref("$JSArgs"));
        block_func
            .locals
            .insert("$parentScope".into(), WasmType::r#ref("$Scope"));
        block_func
            .locals
            .insert("$this".into(), WasmType::Anyref);
        block_func
            .locals
            .insert("$meta".into(), WasmType::Anyref);
        block_func.results = vec![WasmType::Anyref];
        block_func
    }

    fn save_state_instructions(&self) -> InstructionsList {
        // TODO: at the moment I assume all of the params/locals are always named, which is
        // the case so far, but it might change in the future, so it might be good to fix
        // this
        let params_and_locals_instructions: InstructionsList = self
            .state_fields
            .iter()
            .filter_map(|struct_field| {
                let name = struct_field.clone().name.unwrap();
                if name != "$stack" {
                    Some(W::local_get(with_dollar(&name)))
                } else {
                    None
                }
            })
            .collect();

        // We don't need stack, so we create an empty stack
        let stack_instructions = vec![
            W::ref_null_any(),
            W::I32Const(0),
            W::array_new("$StackArray"),
        ];

        vec![
            ..stack_instructions,
            ..params_and_locals_instructions,
            W::struct_new(&self.type_name),
            W::local_set("$state"),
        ]
    }

    fn extract_state_instructions(&self) -> InstructionsList {
        // TODO: this could be optimized a bit. we don't really have to restore the entire state,
        // or even define all of the locals if they're not used
        self.state_fields
            .iter()
            // TODO: remove these clones
            .filter(|s| s.name.clone().unwrap() != "$stack")
            .flat_map(|struct_field| {
                let name = &struct_field.clone().name.unwrap();
                vec![
                    W::local_get("$state"),
                    W::struct_get(&self.type_name, name),
                    W::local_set(name),
                ]
            })
            .collect()
    }
}

fn ensure_single_fallthrough_result(instructions: &mut InstructionsList) {
    let trailing_nulls = instructions
        .iter()
        .rev()
        .take_while(|instruction| matches!(instruction, W::RefNull(WasmType::Anyref)))
        .count();
    let terminal_before_nulls = instructions
        .get(instructions.len().saturating_sub(trailing_nulls + 1))
        .is_some_and(|instruction| {
            matches!(instruction, W::Return | W::ReturnCall(_) | W::Throw(_))
        });

    if terminal_before_nulls {
        // A terminal instruction cannot fall through to a result sentinel.
        instructions.truncate(instructions.len() - trailing_nulls);
    } else if trailing_nulls == 0 {
        instructions.push(W::ref_null_any());
    } else if trailing_nulls > 1 {
        // Preserve one fallthrough result; these suffix nulls cannot consume
        // or reorder any earlier operand-stack values.
        instructions.truncate(instructions.len() - trailing_nulls + 1);
    }
}

fn block_end_name(func_name: &str, block_label: &str) -> String {
    format!(
        "${}-block-{}-end",
        without_dollar(func_name),
        without_dollar(block_label)
    )
}

fn loop_start_name(func_name: &str, label: &str) -> String {
    format!(
        "${}-loop-{}-start",
        without_dollar(func_name),
        without_dollar(label)
    )
}

fn loop_end_name(func_name: &str, label: &str) -> String {
    format!(
        "${}-loop-{}-end",
        without_dollar(func_name),
        without_dollar(label)
    )
}

fn get_type_name(name: &str) -> String {
    format!("$function-state-{name}")
}

fn create_state_type(func: &WatFunction) -> WasmType {
    let params: Vec<StructField> = func
        .params
        .iter()
        .map(|(name, ty)| StructField {
            name: name.clone(),
            ty: ty.clone(),
            mutable: false,
        })
        .collect();
    let locals: Vec<StructField> = func
        .locals
        .iter()
        .map(|(name, ty)| StructField {
            name: Some(name.clone()),
            ty: ty.clone(),
            mutable: false,
        })
        .collect();

    WasmType::Struct(vec![
        // this will hold a list of values from the stack
        StructField {
            name: Some("$stack".into()),
            ty: WasmType::r#ref("$StackArray"),
            mutable: false,
        },
        ..params.clone(),
        ..locals.clone(),
    ])
}

/// Read-only presence check: traversing a mutation cursor clones every
/// instruction and structured arm. Borrow the lists instead; keep the same
/// call-opcode test and depth-first arm order, stopping at the first marker.
fn uses_await_or_yield(instructions: &[W]) -> bool {
    instructions.iter().any(|instruction| match instruction {
        W::Call(name) => name == "$__await__"
            || name == "$__await_drop__"
            || is_generator_suspension(name),
        W::Block { instructions, .. } | W::Loop { instructions, .. } => {
            uses_await_or_yield(&instructions.borrow())
        }
        W::If { then, r#else } => {
            uses_await_or_yield(&then.borrow())
                || r#else.as_ref().is_some_and(|arm| uses_await_or_yield(&arm.borrow()))
        }
        W::Try { try_block, catches, catch_all } => {
            uses_await_or_yield(&try_block.borrow())
                || catches.iter().any(|(_, arm)| uses_await_or_yield(&arm.borrow()))
                || catch_all.as_ref().is_some_and(|arm| uses_await_or_yield(&arm.borrow()))
        }
        _ => false,
    })
}

/// Generator coroutine suspensions. Async generator bodies use the await and
/// async-yield forms; their driver distinguishes them by the result code.
fn is_generator_suspension(name: &str) -> bool {
    matches!(
        name,
        "$__yield__"
            | "$__yield_drop__"
            | "$__yield_delegate__"
            | "$__yield_await__"
            | "$__yield_await_drop__"
            | "$__yield_async__"
            | "$__yield_async_drop__"
    )
}

/// Whether the resumption value replaces the suspension on the operand stack.
fn generator_suspension_uses_value(name: &str) -> bool {
    matches!(
        name,
        "$__yield__" | "$__yield_delegate__" | "$__yield_await__" | "$__yield_async__"
    )
}

fn without_dollar(name: &str) -> String {
    if name.starts_with("$") {
        let mut chars = name.chars();
        chars.next();
        chars.as_str().to_string()
    } else {
        format!("{name}")
    }
}

fn with_dollar(name: &str) -> String {
    if name.starts_with("$") {
        name.to_string()
    } else {
        format!("${name}")
    }
}

#[cfg(test)]
mod tests {
    use crate::await_keyword_transformer::with_dollar;

    use super::AwaitKeywordTransformer;
    use tarnik_ast::{
        InstructionsList, Nullable, WasmType, WatFunction, WatInstruction as W, WatModule,
    };
    use wast::{
        core::{Instruction, ValType},
        token::Index,
    };

    use crate::{test_helpers::assert_functions_eq, wat_converter::parse_wat_function};

    fn presence_arm(list: InstructionsList) -> std::rc::Rc<std::cell::RefCell<InstructionsList>> {
        std::rc::Rc::new(std::cell::RefCell::new(list))
    }

    #[test]
    fn suspension_presence_matches_recursive_cursor_oracle_at_deep_nesting() {
        // The previous production detector itself recursed once per arm
        // (48a await_keyword_transformer.rs:1973); the cursor's explicit stack
        // did not eliminate that Rust recursion. Retain it here as an oracle.
        fn old(cursor: &mut tarnik_ast::cursor::InstructionsCursor<'_>, key: Option<tarnik_ast::FunctionKey>) -> bool {
            if let Some(key) = key { cursor.set_current_function_by_key(key).unwrap(); }
            while let Some(instruction) = cursor.next() {
                match instruction {
                    instruction if instruction.is_block_type() => {
                        let mut arms = cursor.enter_block().unwrap();
                        while arms.next(cursor) { if old(cursor, None) { return true; } }
                        cursor.exit_block();
                    }
                    W::Call(name) if name == "$__await__" || name == "$__await_drop__"
                        || super::is_generator_suspension(&name) => return true,
                    _ => {}
                }
            }
            false
        }
        // Compiler threads already use16MiB. Exercise both absent/present
        // worst-depth walks without assuming a source/parser nesting limit.
        std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn(|| {
            for depth in [0, 1, 128, 4096] {
                for present in [false, true] {
                    let mut body = vec![W::Call(if present { "$__await__" } else { "$ordinary" }.into())];
                    for _ in 0..depth {
                        body = vec![W::Block { label: "$deep".into(), signature: Default::default(), instructions: presence_arm(body) }];
                    }
                    assert_eq!(super::uses_await_or_yield(&body), present);
                    let mut module = WatModule::new();
                    let mut function = WatFunction::new("presence");
                    function.set_body(body);
                    module.add_function(function);
                    let key = module.function_keys()[0];
                    let mut cursor = module.cursor();
                    assert_eq!(old(&mut cursor, Some(key)), present, "depth={depth}");
                }
            }
        }).unwrap().join().unwrap();
    }

    #[test]
    fn suspension_presence_matches_only_exact_call_opcodes() {
        for marker in ["$__await__", "$__await_drop__", "$__yield__", "$__yield_drop__",
            "$__yield_delegate__", "$__yield_await__", "$__yield_await_drop__",
            "$__yield_async__", "$__yield_async_drop__"] {
            assert!(super::uses_await_or_yield(&[W::Call(marker.into())]));
            for instruction in [W::CallRef(marker.into()), W::ReturnCall(marker.into()),
                W::Identifier(marker.into()), W::LocalGet(marker.into())] {
                assert!(!super::uses_await_or_yield(&[instruction]));
            }
            for name in [format!("{marker}-suffix"), format!("prefix-{marker}"), marker[1..].into()] {
                assert!(!super::uses_await_or_yield(&[W::Call(name.into())]));
            }
        }
        assert!(!super::uses_await_or_yield(&[]));
    }

    #[test]
    fn suspension_presence_descends_into_every_structured_arm() {
        let marker = || presence_arm(vec![W::Call("$__yield__".into())]);
        let empty = || presence_arm(Vec::new());
        for instruction in [
            W::Block { label: "$b".into(), signature: Default::default(), instructions: marker() },
            W::Loop { label: "$l".into(), instructions: marker() },
            W::If { then: marker(), r#else: None },
            W::If { then: empty(), r#else: Some(marker()) },
            W::Try { try_block: marker(), catches: Vec::new(), catch_all: None },
            W::Try { try_block: empty(), catches: vec![("$tag".into(), empty()), ("$other".into(), marker())], catch_all: None },
            W::Try { try_block: empty(), catches: vec![("$tag".into(), empty())], catch_all: Some(marker()) },
        ] {
            let nested = W::Block { label: "$outer".into(), signature: Default::default(), instructions: presence_arm(vec![instruction]) };
            assert!(super::uses_await_or_yield(&[nested]));
        }
        let absent = W::Try { try_block: empty(), catches: vec![("$__await__".into(), empty())], catch_all: Some(empty()) };
        assert!(!super::uses_await_or_yield(&[absent]));
    }

    #[test]
    fn suspension_presence_short_circuits_without_borrowing_later_arms() {
        let blocked = presence_arm(vec![W::Call("$__yield__".into())]);
        let _exclusive = blocked.borrow_mut();
        let marker = || presence_arm(vec![W::Call("$__await__".into())]);
        // Visiting a later arm would panic while it has an exclusive borrow.
        // This checks actual short-circuit behavior, not a mirrored traversal.
        assert!(super::uses_await_or_yield(&[W::Call("$__await__".into()),
            W::Loop { label: "$later".into(), instructions: blocked.clone() }]));
        assert!(super::uses_await_or_yield(&[W::If { then: marker(), r#else: Some(blocked.clone()) }]));
        assert!(super::uses_await_or_yield(&[W::Try { try_block: marker(),
            catches: vec![("$tag".into(), blocked.clone())], catch_all: Some(blocked.clone()) }]));
        assert!(super::uses_await_or_yield(&[W::Try { try_block: presence_arm(Vec::new()),
            catches: vec![("$first".into(), marker()), ("$later".into(), blocked.clone())], catch_all: Some(blocked.clone()) }]));
    }

    #[test]
    fn test_nested_block_transformation() {
        let mut module = WatModule::new();

        // Input function in WAT format
        let input_wat = r#"
            (func $foo 
                (param $parentScope (ref $Scope))
                (param $this anyref)
                (param $arguments (ref $JSArgs))
                (local $local1-1 i32)

                i32.const 10
                local.set $local1-1
                block $outer
                    call $before-middle-block
                    block $middle
                        call $before-inner-block
                        block $inner
                            i32.const 5
                            call $__await_drop__
                            i32.const 1
                            br_if $outer
                            i32.const 20
                        end
                        call $after-inner-block
                    end
                    call $after-middle-block
                end
                local.get $local1-1
                i32.add
            )"#;

        // Expected main function after transformation
        let expected_main_wat = r#"
            (func $foo
                (param $parentScope (ref $Scope))
                (param $this anyref) 
                (param $arguments (ref $JSArgs))
                (local $local1-1 i32)
                (local $stack_state (ref $StackArray))
                (local $state (ref $function-state-foo))
                (local $stack_temp anyref)
                (local $thenable_obj-1 anyref)

                i32.const 10
                local.set $local1-1
                call $before-middle-block
                call $before-inner-block
                i32.const 5
                local.set $thenable_obj-1
                ref.null any
                i32.const 0
                array.new $StackArray
                local.set $stack_state
                local.get $stack_state
                local.get $parentScope
                local.get $this
                local.get $arguments
                local.get $local1-1
                struct.new $function-state-foo
                local.set $state
                global.get $global_scope
                ref.cast (ref  $Scope)
                ref.func $fc-foo-1
                local.get $state
                call $new_function
                local.get $thenable_obj-1
                return_call $push_thenable
                ref.null any
            )"#;

        let expected_foo_callback = r#"
            (func $fc-foo-1
                (param $parentScope (ref  $Scope))
                (param $this anyref)
                (param $arguments (ref  $JSArgs))
                (result anyref )
                (local $local1-1 i32)
                (local $stack_state (ref  $StackArray))
                (local $state (ref  $function-state-foo))
                (local $stack_temp anyref)
                (local $__resolved_value__ anyref)
           
                local.get $arguments
                i32.const 0
                call $get_arguments_element
                local.set $__resolved_value__
                local.get $this
                ref.cast (ref  $function-state-foo)
                local.set $state
                local.get $state
                struct.get $function-state-foo $parentScope
                local.set $parentScope
                local.get $state
                struct.get $function-state-foo $this
                local.set $this
                local.get $state
                struct.get $function-state-foo $arguments
                local.set $arguments
                local.get $state
                struct.get $function-state-foo $local1-1
                local.set $local1-1
                local.get $state
                struct.get $function-state-foo $stack
                local.set $stack_state
                nop
                i32.const 1
                if
                  ref.null any
                  i32.const 0
                  array.new $StackArray
                  local.get $parentScope
                  local.get $this
                  local.get $arguments
                  local.get $local1-1
                  struct.new $function-state-foo
                  local.set $state
                  local.get $state
                  return_call $foo-block-outer-end
                end
                i32.const 20
                ref.null any
                i32.const 0
                array.new $StackArray
                local.get $parentScope
                local.get $this
                local.get $arguments
                local.get $local1-1
                struct.new $function-state-foo
                local.set $state
                local.get $state
                return_call $foo-block-inner-end
            )
        "#;

        // Expected end block function for $inner-block
        let expected_end_inner_block_wat = r#"
            (func $foo-block-inner-end
                (param $state (ref $function-state-foo))
                (result anyref)
                (local $local1-1 i32)
                (local $stack_state (ref $StackArray))
                (local $stack_temp anyref)
                (local $arguments (ref $JSArgs))
                (local $parentScope (ref $Scope))
                (local $this anyref)

                local.get $state
                struct.get $function-state-foo $parentScope
                local.set $parentScope
                local.get $state
                struct.get $function-state-foo $this
                local.set $this
                local.get $state
                struct.get $function-state-foo $arguments
                local.set $arguments
                local.get $state
                struct.get $function-state-foo $local1-1
                local.set $local1-1
                call $after-inner-block
                ref.null any
                i32.const 0
                array.new $StackArray
                local.get $parentScope
                local.get $this
                local.get $arguments
                local.get $local1-1
                struct.new $function-state-foo
                local.set $state
                local.get $state
                return_call $foo-block-middle-end
                ref.null any
            )"#;

        let expected_end_middle_block_wat = r#"
            (func $foo-block-middle-end
                (param $state (ref $function-state-foo))
                (result anyref)
                (local $local1-1 i32)
                (local $stack_state (ref $StackArray))
                (local $stack_temp anyref)
                (local $arguments (ref $JSArgs))
                (local $parentScope (ref $Scope))
                (local $this anyref)

                local.get $state
                struct.get $function-state-foo $parentScope
                local.set $parentScope
                local.get $state
                struct.get $function-state-foo $this
                local.set $this
                local.get $state
                struct.get $function-state-foo $arguments
                local.set $arguments
                local.get $state
                struct.get $function-state-foo $local1-1
                local.set $local1-1
                call $after-middle-block
                ref.null any
                i32.const 0
                array.new $StackArray
                local.get $parentScope
                local.get $this
                local.get $arguments
                local.get $local1-1
                struct.new $function-state-foo
                local.set $state
                local.get $state
                return_call $foo-block-outer-end
                ref.null any
            )"#;

        // Expected end block function for $outer-block
        let expected_end_outer_block_wat = r#"
            (func $foo-block-outer-end
                (param $state (ref $function-state-foo))
                (result anyref)
                (local $local1-1 i32)
                (local $stack_state (ref $StackArray))
                (local $stack_temp anyref)
                (local $arguments (ref $JSArgs))
                (local $parentScope (ref $Scope))
                (local $this anyref)

                local.get $state
                struct.get $function-state-foo $parentScope
                local.set $parentScope
                local.get $state
                struct.get $function-state-foo $this
                local.set $this
                local.get $state
                struct.get $function-state-foo $arguments
                local.set $arguments
                local.get $state
                struct.get $function-state-foo $local1-1
                local.set $local1-1
                local.get $local1-1
                i32.add
                ref.null any
            )"#;

        // Parse and add input function
        let input_func = parse_wat_function(input_wat);
        module.add_function(input_func);

        // Transform
        let transformer = AwaitKeywordTransformer::new(&mut module);
        transformer.transform();

        // Parse expected functions
        let expected_main = parse_wat_function(expected_main_wat);
        let expected_end_inner_block = parse_wat_function(expected_end_inner_block_wat);
        let expected_end_middle_block = parse_wat_function(expected_end_middle_block_wat);
        let expected_end_outer_block = parse_wat_function(expected_end_outer_block_wat);
        let expected_foo_callback = parse_wat_function(&expected_foo_callback);

        // Compare results
        let main_func = module.get_function("$foo").unwrap();
        println!(
            "{:?}",
            module
                .functions()
                .iter()
                .map(|f| f.name.to_string())
                .collect::<Vec<String>>()
        );
        let end_inner_block_func = module.get_function("$foo-block-inner-end").unwrap();
        let end_middle_block_func = module.get_function("$foo-block-middle-end").unwrap();
        let end_outer_block_func = module.get_function("$foo-block-outer-end").unwrap();
        let foo_callback_func = module.get_function("$fc-foo-1").unwrap();

        assert_functions_eq(&expected_main, main_func);
        assert_functions_eq(&expected_end_inner_block, end_inner_block_func);
        assert_functions_eq(&expected_end_middle_block, end_middle_block_func);
        assert_functions_eq(&expected_end_outer_block, end_outer_block_func);
        assert_functions_eq(&expected_foo_callback, foo_callback_func);
    }

    #[test]
    fn test_block_transformation() {
        let mut module = WatModule::new();

        // Input function in WAT format
        let input_wat = r#"
            (func $foo 
                (param $parentScope (ref $Scope))
                (param $this anyref)
                (param $arguments (ref $JSArgs))
                (local $local1-1 i32)

                i32.const 10
                local.set $local1-1
                block $test-block
                    i32.const 101
                    call $__await_drop__
                    i32.const 1
                    br_if $test-block
                    i32.const 20
                end
                local.get $local1-1
                i32.add
            )"#;

        // Expected main function after transformation
        let expected_main_wat = r#"
            (func $foo
                (param $parentScope (ref $Scope))
                (param $this anyref) 
                (param $arguments (ref $JSArgs))
                (local $local1-1 i32)
                (local $stack_state (ref $StackArray))
                (local $state (ref $function-state-foo))
                (local $stack_temp anyref)
                (local $thenable_obj-1 anyref)

                i32.const 10
                local.set $local1-1
                i32.const 101
                local.set $thenable_obj-1
                ref.null any
                i32.const 0
                array.new $StackArray
                local.set $stack_state
                local.get $stack_state
                local.get $parentScope
                local.get $this
                local.get $arguments
                local.get $local1-1
                struct.new $function-state-foo
                local.set $state
                global.get $global_scope
                ref.cast (ref  $Scope)
                ref.func $fc-foo-1
                local.get $state
                call $new_function
                local.get $thenable_obj-1
                return_call $push_thenable
                ref.null any
            )"#;

        let expected_callback_function = r#"
            (func $fc-foo-1
                (param $parentScope (ref  $Scope))
                (param $this anyref)
                (param $arguments (ref  $JSArgs))
                (result anyref )
                (local $local1-1 i32)
                (local $stack_state (ref  $StackArray))
                (local $state (ref  $function-state-foo))
                (local $stack_temp anyref)
                (local $__resolved_value__ anyref)

                local.get $arguments
                i32.const 0
                call $get_arguments_element
                local.set $__resolved_value__
                local.get $this
                ref.cast (ref  $function-state-foo)
                local.set $state
                local.get $state
                struct.get $function-state-foo $parentScope
                local.set $parentScope
                local.get $state
                struct.get $function-state-foo $this
                local.set $this
                local.get $state
                struct.get $function-state-foo $arguments
                local.set $arguments
                local.get $state
                struct.get $function-state-foo $local1-1
                local.set $local1-1
                local.get $state
                struct.get $function-state-foo $stack
                local.set $stack_state
                nop
                i32.const 1
                if
                  ref.null any
                  i32.const 0
                  array.new $StackArray
                  local.get $parentScope
                  local.get $this
                  local.get $arguments
                  local.get $local1-1
                  struct.new $function-state-foo
                  local.set $state
                  local.get $state
                  return_call $foo-block-test-block-end
                end
                i32.const 20
                ref.null any
                i32.const 0
                array.new $StackArray
                local.get $parentScope
                local.get $this
                local.get $arguments
                local.get $local1-1
                struct.new $function-state-foo
                local.set $state
                local.get $state
                return_call $foo-block-test-block-end
            )"#;

        // Expected end block function
        let expected_end_block_wat = r#"
            (func $foo-block-test-block-end
                (param $state (ref $function-state-foo))
                (result anyref)
                (local $local1-1 i32)
                (local $stack_state (ref $StackArray))
                (local $stack_temp anyref)
                (local $arguments (ref $JSArgs))
                (local $parentScope (ref $Scope))
                (local $this anyref)

                local.get $state
                struct.get $function-state-foo $parentScope
                local.set $parentScope
                local.get $state
                struct.get $function-state-foo $this
                local.set $this
                local.get $state
                struct.get $function-state-foo $arguments
                local.set $arguments
                local.get $state
                struct.get $function-state-foo $local1-1
                local.set $local1-1
                local.get $local1-1
                i32.add
                ref.null any
            )"#;

        // Parse and add input function
        let input_func = parse_wat_function(input_wat);
        module.add_function(input_func);

        // Transform
        let transformer = AwaitKeywordTransformer::new(&mut module);
        transformer.transform();

        // Parse expected functions
        let expected_main = parse_wat_function(expected_main_wat);
        let expected_end_block = parse_wat_function(expected_end_block_wat);
        let expected_callback_func = parse_wat_function(&expected_callback_function);

        // Compare results
        let main_func = module.get_function("$foo").unwrap();
        let end_block_func = module.get_function("$foo-block-test-block-end").unwrap();
        let callback_func = module.get_function("$fc-foo-1").unwrap();

        assert_functions_eq(&expected_main, main_func);
        assert_functions_eq(&expected_end_block, end_block_func);
        assert_functions_eq(&expected_callback_func, callback_func);
    }

    #[test]
    fn test_loop_transformation() {
        let mut module = WatModule::new();

        // Input function in WAT format
        let input_wat = r#"
            (func $foo 
                (param $parentScope (ref $Scope))
                (param $this anyref)
                (param $arguments (ref $JSArgs))
                (local $counter i32)

                i32.const 0
                local.set $counter
                loop $test_loop
                    local.get $counter
                    i32.const 1
                    i32.add
                    local.set $counter
                    i32.const 101
                    call $__await_drop__
                    local.get $counter
                    i32.const 5
                    i32.lt_s
                    br_if $test_loop
                    call $after_br_if
                end
                local.get $counter
                drop
            )"#;

        // Expected main function after transformation
        let expected_main_wat = r#"
            (func $foo
                (param $parentScope (ref $Scope))
                (param $this anyref)
                (param $arguments (ref $JSArgs))
                (local $counter i32)
                (local $stack_state (ref $StackArray))
                (local $state (ref $function-state-foo))
                (local $stack_temp anyref)

                i32.const 0
                local.set $counter
                ref.null any
                i32.const 0
                array.new $StackArray
                local.get $parentScope
                local.get $this
                local.get $arguments
                local.get $counter
                struct.new $function-state-foo
                local.set $state
                local.get $state
                return_call $foo-loop-test_loop-start
            )"#;

        // Expected loop function after transformation
        let expected_loop_wat = r#"
            (func $foo-loop-test_loop-start
                (param $state (ref $function-state-foo))
                (result anyref)
                (local $counter i32)
                (local $stack_state (ref $StackArray))
                (local $stack_temp anyref)
                (local $arguments (ref $JSArgs))
                (local $parentScope (ref $Scope))
                (local $this anyref)
                (local $thenable_obj-1 anyref)

                local.get $state
                struct.get $function-state-foo $parentScope
                local.set $parentScope
                local.get $state
                struct.get $function-state-foo $this
                local.set $this
                local.get $state
                struct.get $function-state-foo $arguments
                local.set $arguments
                local.get $state
                struct.get $function-state-foo $counter
                local.set $counter
                local.get $counter
                i32.const 1
                i32.add
                local.set $counter
                i32.const 101
                local.set $thenable_obj-1
                ref.null any
                i32.const 0
                array.new $StackArray
                local.set $stack_state
                local.get $stack_state
                local.get $parentScope
                local.get $this
                local.get $arguments
                local.get $counter
                struct.new $function-state-foo
                local.set $state
                global.get $global_scope
                ref.cast (ref  $Scope)
                ref.func $fc-foo-1
                local.get $state
                call $new_function
                local.get $thenable_obj-1
                return_call $push_thenable
                ref.null any
            )"#;

        let expected_callback_wat = r#"
            (func $fc-foo-1
                (param $parentScope (ref  $Scope))
                (param $this anyref)
                (param $arguments (ref  $JSArgs))
                (result anyref )
                (local $counter i32)
                (local $stack_state (ref  $StackArray))
                (local $stack_temp anyref)
                (local $state (ref  $function-state-foo))
                (local $__resolved_value__ anyref)

                local.get $arguments
                i32.const 0
                call $get_arguments_element
                local.set $__resolved_value__
                local.get $this
                ref.cast (ref  $function-state-foo)
                local.set $state
                local.get $state
                struct.get $function-state-foo $parentScope
                local.set $parentScope
                local.get $state
                struct.get $function-state-foo $this
                local.set $this
                local.get $state
                struct.get $function-state-foo $arguments
                local.set $arguments
                local.get $state
                struct.get $function-state-foo $counter
                local.set $counter
                local.get $state
                struct.get $function-state-foo $stack
                local.set $stack_state
                nop
                local.get $counter
                i32.const 5
                i32.lt_s
                if
                  ref.null any
                  i32.const 0
                  array.new $StackArray
                  local.get $parentScope
                  local.get $this
                  local.get $arguments
                  local.get $counter
                  struct.new $function-state-foo
                  local.set $state
                  local.get $state
                  return_call $foo-loop-test_loop-start
                end
                call $after_br_if
                ref.null any
                i32.const 0
                array.new $StackArray
                local.get $parentScope
                local.get $this
                local.get $arguments
                local.get $counter
                struct.new $function-state-foo
                local.set $state
                local.get $state
                return_call $foo-loop-test_loop-end
            )"#;

        // Parse and add input function
        let input_func = parse_wat_function(input_wat);
        module.add_function(input_func);

        // Transform
        let transformer = AwaitKeywordTransformer::new(&mut module);
        transformer.transform();

        // Parse expected functions
        let expected_main = parse_wat_function(expected_main_wat);
        let expected_loop = parse_wat_function(expected_loop_wat);
        let expected_callback = parse_wat_function(&expected_callback_wat);

        // Compare results
        let main_func = module.get_function("$foo").unwrap();
        let loop_func = module.get_function("$foo-loop-test_loop-start").unwrap();
        let callback_func = module.get_function("$fc-foo-1").unwrap();

        assert_functions_eq(&expected_main, main_func);
        assert_functions_eq(&expected_loop, loop_func);
        assert_functions_eq(&expected_callback, callback_func);
    }

    #[test]
    fn test_loop_transformation_with_try_catch() {
        let mut module = WatModule::new();

        // Input function in WAT format
        let input_wat = r#"
            (func $foo 
                (param $parentScope (ref $Scope))
                (param $this anyref)
                (param $arguments (ref $JSArgs))
                (local $counter i32)

                try
                    i32.const 0
                    local.set $counter
                    loop $test_loop
                        local.get $counter
                        i32.const 1
                        i32.add
                        local.set $counter
                        i32.const 101
                        call $__await_drop__
                        local.get $counter
                        i32.const 5
                        i32.lt_s
                        br_if $test_loop
                        call $after_br_if
                    end
                    local.get $counter
                    drop
                catch $Exception
                    call $log
                end

                i32.const 202
                call $log
            )"#;

        // Expected main function after transformation
        let expected_main_wat = r#"
            (func $foo
                (param $parentScope (ref $Scope))
                (param $this anyref)
                (param $arguments (ref $JSArgs))
                (local $counter i32)
                (local $stack_state (ref $StackArray))
                (local $state (ref $function-state-foo))
                (local $stack_temp anyref)

                try
                  i32.const 0
                  local.set $counter
                  ref.null any
                  i32.const 0
                  array.new $StackArray
                  local.get $parentScope
                  local.get $this
                  local.get $arguments
                  local.get $counter
                  struct.new $function-state-foo
                  local.set $state
                  local.get $state
                  return_call $foo-loop-test_loop-start
                catch $Exception
                  call $log
                end
                i32.const 202
                call $log
            )"#;

        // Expected loop function after transformation
        let expected_loop_wat = r#"
            (func $foo-loop-test_loop-start
                (param $state (ref $function-state-foo))
                (result anyref)
                (local $counter i32)
                (local $stack_state (ref $StackArray))
                (local $stack_temp anyref)
                (local $arguments (ref $JSArgs))
                (local $parentScope (ref $Scope))
                (local $this anyref)
                (local $thenable_obj-1 anyref)

                local.get $state
                struct.get $function-state-foo $parentScope
                local.set $parentScope
                local.get $state
                struct.get $function-state-foo $this
                local.set $this
                local.get $state
                struct.get $function-state-foo $arguments
                local.set $arguments
                local.get $state
                struct.get $function-state-foo $counter
                local.set $counter
                try
                  local.get $counter
                  i32.const 1
                  i32.add
                  local.set $counter
                  i32.const 101
                  local.set $thenable_obj-1
                  ref.null any
                  i32.const 0
                  array.new $StackArray
                  local.set $stack_state
                  local.get $stack_state
                  local.get $parentScope
                  local.get $this
                  local.get $arguments
                  local.get $counter
                  struct.new $function-state-foo
                  local.set $state
                  global.get $global_scope
                  ref.cast (ref  $Scope)
                  ref.func $fc-foo-1
                  local.get $state
                  call $new_function
                  local.get $thenable_obj-1
                  return_call $push_thenable
                catch $Exception
                  call $log
                end
                i32.const 202
                call $log
                ref.null any
            )"#;

        let expected_callback_wat = r#"
            (func $fc-foo-1
                (param $parentScope (ref  $Scope))
                (param $this anyref)
                (param $arguments (ref  $JSArgs))
                (result anyref )
                (local $counter i32)
                (local $stack_state (ref  $StackArray))
                (local $stack_temp anyref)
                (local $state (ref  $function-state-foo))
                (local $__resolved_value__ anyref)

                local.get $arguments
                i32.const 0
                call $get_arguments_element
                local.set $__resolved_value__
                local.get $this
                ref.cast (ref  $function-state-foo)
                local.set $state
                local.get $state
                struct.get $function-state-foo $parentScope
                local.set $parentScope
                local.get $state
                struct.get $function-state-foo $this
                local.set $this
                local.get $state
                struct.get $function-state-foo $arguments
                local.set $arguments
                local.get $state
                struct.get $function-state-foo $counter
                local.set $counter
                try
                  local.get $state
                  struct.get $function-state-foo $stack
                  local.set $stack_state
                  nop
                  local.get $counter
                  i32.const 5
                  i32.lt_s
                  if
                    ref.null any
                    i32.const 0
                    array.new $StackArray
                    local.get $parentScope
                    local.get $this
                    local.get $arguments
                    local.get $counter
                    struct.new $function-state-foo
                    local.set $state
                    local.get $state
                    return_call $foo-loop-test_loop-start
                  end
                  call $after_br_if
                  ref.null any
                  i32.const 0
                  array.new $StackArray
                  local.get $parentScope
                  local.get $this
                  local.get $arguments
                  local.get $counter
                  struct.new $function-state-foo
                  local.set $state
                  local.get $state
                  return_call $foo-loop-test_loop-end
                catch $Exception
                  call $log
                end
                i32.const 202
                call $log
            )"#;

        // Parse and add input function
        let input_func = parse_wat_function(input_wat);
        module.add_function(input_func);

        // Transform
        let transformer = AwaitKeywordTransformer::new(&mut module);
        transformer.transform();

        // Parse expected functions
        let expected_main = parse_wat_function(expected_main_wat);
        let expected_loop = parse_wat_function(expected_loop_wat);
        let expected_callback = parse_wat_function(&expected_callback_wat);

        // Compare results
        let main_func = module.get_function("$foo").unwrap();
        let loop_func = module.get_function("$foo-loop-test_loop-start").unwrap();
        let callback_func = module.get_function("$fc-foo-1").unwrap();

        assert_functions_eq(&expected_main, main_func);
        assert_functions_eq(&expected_loop, loop_func);
        assert_functions_eq(&expected_callback, callback_func);
    }

    #[test]
    fn test_simple_try_catch() {
        let mut module = WatModule::new();

        // Input function in WAT format
        let input_wat = r#"
            (func $foo 
                (param $parentScope (ref $Scope))
                (param $this anyref)
                (param $arguments (ref $JSArgs))

                call $before-try-catch
                try
                    call $before-await
                    call $__await_drop__
                    call $after-await
                catch $Exception
                    call $inside-catch
                end
                call $after-try-catch
            )"#;

        // Expected main function after transformation
        let expected_main_wat = r#"
            (func $foo
                (param $parentScope (ref $Scope))
                (param $this anyref)
                (param $arguments (ref $JSArgs))
                (local $stack_state (ref $StackArray))
                (local $state (ref $function-state-foo))
                (local $stack_temp anyref)
                (local $thenable_obj-1 anyref)

                call $before-try-catch
                try
                  call $before-await
                  local.set $thenable_obj-1
                  ref.null any
                  i32.const 0
                  array.new $StackArray
                  local.set $stack_state
                  local.get $stack_state
                  local.get $parentScope
                  local.get $this
                  local.get $arguments
                  struct.new $function-state-foo
                  local.set $state
                  global.get $global_scope
                  ref.cast (ref  $Scope)
                  ref.func $fc-foo-1
                  local.get $state
                  call $new_function
                  local.get $thenable_obj-1
                  return_call $push_thenable
                catch $Exception
                  call $inside-catch
                end
                call $after-try-catch
                ref.null any
            )"#;

        let expected_callback_wat = r#"
            (func $fc-foo-1
                (param $parentScope (ref  $Scope))
                (param $this anyref)
                (param $arguments (ref  $JSArgs))
                (result anyref )
                (local $stack_state (ref  $StackArray))
                (local $state (ref  $function-state-foo))
                (local $stack_temp anyref)
                (local $__resolved_value__ anyref)
                
                local.get $arguments
                i32.const 0
                call $get_arguments_element
                local.set $__resolved_value__
                local.get $this
                ref.cast (ref  $function-state-foo)
                local.set $state
                local.get $state
                struct.get $function-state-foo $parentScope
                local.set $parentScope
                local.get $state
                struct.get $function-state-foo $this
                local.set $this
                local.get $state
                struct.get $function-state-foo $arguments
                local.set $arguments
                try
                    local.get $state
                    struct.get $function-state-foo $stack
                    local.set $stack_state
                    nop
                    call $after-await
                catch $Exception
                  call $inside-catch
                end
                call $after-try-catch
            )"#;

        // Parse and add input function
        let input_func = parse_wat_function(input_wat);
        module.add_function(input_func);

        // Transform
        let transformer = AwaitKeywordTransformer::new(&mut module);
        transformer.transform();

        // Parse expected functions
        let expected_main = parse_wat_function(expected_main_wat);
        let expected_callback = parse_wat_function(expected_callback_wat);

        // Compare results
        let main_func = module.get_function("$foo").unwrap();
        let callback_func = module.get_function("$fc-foo-1").unwrap();

        assert_functions_eq(&expected_main, main_func);
        assert_functions_eq(&expected_callback, callback_func);
    }

    #[test]
    fn test_try_catch_in_a_loop() {
        let mut module = WatModule::new();

        // Input function in WAT format
        let input_wat = r#"
            (func $foo 
                (param $parentScope (ref $Scope))
                (param $this anyref)
                (param $arguments (ref $JSArgs))

                call $before-loop
                loop $loop
                    block $break
                        call $before-try-catch
                        try
                            call $before-await
                            call $__await__
                            call $after-await
                        catch $Exception
                            call $inside-catch
                        end
                        call $after-try-catch

                        br $loop
                    end
                end
                call $after-loop
            )"#;

        // Expected main function after transformation
        let expected_main_wat = r#"
            (func $foo
                (param $parentScope (ref $Scope))
                (param $this anyref)
                (param $arguments (ref $JSArgs))
                (local $stack_state (ref $StackArray))
                (local $state (ref $function-state-foo))
                (local $stack_temp anyref)

                call $before-loop
                ref.null any
                i32.const 0
                array.new $StackArray
                local.get $parentScope
                local.get $this
                local.get $arguments
                struct.new $function-state-foo
                local.set $state
                local.get $state
                return_call $foo-loop-loop-start
            )"#;

        let expected_callback_wat = r#"
            (func $fc-foo-1
                (param $parentScope (ref  $Scope))
                (param $this anyref)
                (param $arguments (ref  $JSArgs))
                (result anyref )
                (local $stack_state (ref  $StackArray))
                (local $stack_temp anyref)
                (local $state (ref  $function-state-foo))
                (local $__resolved_value__ anyref)

                local.get $arguments
                i32.const 0
                call $get_arguments_element
                local.set $__resolved_value__
                local.get $this
                ref.cast (ref  $function-state-foo)
                local.set $state
                local.get $state
                struct.get $function-state-foo $parentScope
                local.set $parentScope
                local.get $state
                struct.get $function-state-foo $this
                local.set $this
                local.get $state
                struct.get $function-state-foo $arguments
                local.set $arguments
                try
                    local.get $state
                    struct.get $function-state-foo $stack
                    local.set $stack_state
                    local.get $__resolved_value__
                    call $after-await
                catch $Exception
                  call $inside-catch
                end
                call $after-try-catch
                ref.null any
                i32.const 0
                array.new $StackArray
                local.get $parentScope
                local.get $this
                local.get $arguments
                struct.new $function-state-foo
                local.set $state
                local.get $state
                return_call $foo-loop-loop-start
                ref.null any
                i32.const 0
                array.new $StackArray
                local.get $parentScope
                local.get $this
                local.get $arguments
                struct.new $function-state-foo
                local.set $state
                local.get $state
                return_call $foo-block-break-end
            )"#;

        // Parse and add input function
        let input_func = parse_wat_function(input_wat);
        module.add_function(input_func);

        // Transform
        let transformer = AwaitKeywordTransformer::new(&mut module);
        transformer.transform();

        // Parse expected functions
        let expected_main = parse_wat_function(expected_main_wat);
        let expected_callback = parse_wat_function(expected_callback_wat);

        // Compare results
        let main_func = module.get_function("$foo").unwrap();
        let callback_func = module.get_function("$fc-foo-1").unwrap();

        assert_functions_eq(&expected_main, main_func);
        assert_functions_eq(&expected_callback, callback_func);
    }
}
