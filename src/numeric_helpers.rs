//! Inline tiny numeric helpers while preserving fresh boxed values.
//!
//! This removes call boundaries, not allocations or dynamic type checks. It
//! intentionally does not mutate existing Number boxes: primitive values may
//! share a box through aliases, arrays, captured bindings, or postfix results.
//! A later pass may pool immutable literal boxes after numeric lowering.
use anyhow::{Result, ensure};
use tarnik_ast::{WasmType as T, WatInstruction as W, WatModule, cursor::InstructionsCursor};

#[derive(Default, Debug)]
pub(crate) struct Stats {
    pub constructors: usize,
    pub updates: usize,
}

fn inline_raw_new_number(body: &str) -> Option<String> {
    if !body.contains("$new_number") {
        return None;
    }
    let bytes = body.as_bytes();
    let mut out = String::with_capacity(body.len() + 16);
    let mut from = 0;
    let mut changed = false;
    let mut cursor = 0;
    while let Some(rel) = body[cursor..].find("$new_number") {
        let name_at = cursor + rel;
        let after = name_at + "$new_number".len();
        cursor = after;
        // Must end at token boundary.
        if after < bytes.len() && !matches!(bytes[after], b' ' | b'\t' | b'\n' | b'\r' | b')') {
            continue;
        }
        // Skip whitespace before `$new_number` to find preceding opcode token.
        let mut op_end = name_at;
        while op_end > from && matches!(bytes[op_end - 1], b' ' | b'\t' | b'\n' | b'\r') {
            op_end -= 1;
        }
        let mut op_start = op_end;
        while op_start > from && !matches!(bytes[op_start - 1], b' ' | b'\t' | b'\n' | b'\r' | b'(' | b')') {
            op_start -= 1;
        }
        // Do not rewrite folded s-expressions like `(call $new_number ...)`.
        if op_start > 0 && bytes[op_start - 1] == b'(' {
            continue;
        }
        let replacement = match &body[op_start..op_end] {
            "call" => "struct.new $Number",
            "return_call" => "struct.new $Number\nreturn",
            _ => continue,
        };
        out.push_str(&body[from..op_start]);
        out.push_str(replacement);
        from = after;
        changed = true;
    }
    if !changed {
        return None;
    }
    out.push_str(&body[from..]);
    Some(out)
}

fn rewrite(
    cursor: &mut InstructionsCursor<'_>,
    temp: &mut Option<tarnik_ast::Name>,
    inline_raw: bool,
    stats: &mut Stats,
) {
    while let Some(instruction) = cursor.next() {
        if let W::Call(name) = &instruction {
            if name == "$new_number" {
                cursor.replace_current(vec![W::StructNew("$Number".into())]);
                stats.constructors += 1;
            } else if name == "$increment_number" || name == "$decrement_number" {
                let temp = temp.get_or_insert_with(|| {
                    cursor
                        .current_function_mut()
                        .add_local("$fs_numeric_update", T::Anyref)
                });
                cursor.replace_current(vec![
                    W::local_tee(&*temp),
                    W::ref_test(T::r#ref("$Number")),
                    W::r#if(
                        vec![
                            W::local_get(&*temp),
                            W::ref_cast(T::r#ref("$Number")),
                            W::struct_get("$Number", "$value"),
                            W::F64Const(1.0),
                            if name == "$increment_number" {
                                W::F64Add
                            } else {
                                W::F64Sub
                            },
                            W::StructNew("$Number".into()),
                            W::local_set(&*temp),
                        ],
                        Some(vec![
                            W::local_get(&*temp),
                            W::call(name),
                            W::local_set(&*temp),
                        ]),
                    ),
                    W::local_get(&*temp),
                ]);
                stats.updates += 1;
            }
        } else if inline_raw
            && let W::Identifier(body) = &instruction
            && let Some(rewritten) = inline_raw_new_number(body)
        {
            cursor.replace_current(vec![W::Identifier(rewritten)]);
            stats.constructors += 1;
        }
        // Visit only the original blocks. The inserted slow-path update call
        // must remain a call, rather than recursively expanding itself.
        if instruction.is_block_type() {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                rewrite(cursor, temp, inline_raw, stats);
            }
            cursor.exit_block();
        }
    }
}

pub(crate) fn validate(module: &WatModule) -> Result<()> {
    let constructor = module.get_function("new_number").unwrap();
    // Fail visibly if the runtime constructor ever acquires other semantics.
    ensure!(
        *constructor.body.borrow()
            == vec![
                W::local_get("$number"),
                W::StructNew("$Number".into()),
                W::Return,
            ],
        "numeric inlining requires new_number to be a plain fresh allocation"
    );
    Ok(())
}

pub(crate) fn inline(module: &mut WatModule) -> Result<Stats> {
    validate(module)?;
    if !module.is_frozen("fs_number_int32") {
        if let Some(function) = module.get_function_mut("fs_number_int32") {
            compact_int32_guard(function);
        }
    }
    if !module.is_frozen("cast_ref_to_i32_bool") {
        if let Some(function) = module.get_function_mut("cast_ref_to_i32_bool") {
            compact_truthiness_guard(function);
        }
    }
    let inline_raw = crate::constant_numbers::immediate_integers();
    let keys = module.function_keys();
    let mut cursor = module.cursor();
    let mut stats = Stats::default();
    for key in keys {
        cursor.set_current_function_by_key(key)?;
        let is_constructor = cursor.current_function().name == "new_number";
        rewrite(&mut cursor, &mut None, inline_raw && !is_constructor, &mut stats);
    }
    Ok(stats)
}

/// Separate undefined from non-null i31 immediates. The nullable i31 test
/// otherwise materializes `is_null | is_i31` before branching, even for every
/// ordinary heap value. Keep the readable runtime contract and all other kinds.
fn compact_truthiness_guard(function: &mut tarnik_ast::WatFunction) {
    let mut body = function.body.borrow_mut();
    if !body.starts_with(&[W::local_get("$arg"), W::ref_test(T::I31Ref)]) {
        return;
    }
    let Some(W::If { then, r#else: None }) = body.get(2) else { return; };
    let immediate = then.borrow();
    if !immediate.starts_with(&[W::local_get("$arg"), W::ref_test(T::NullRef)]) {
        return;
    }
    let Some(W::If { then, r#else: None }) = immediate.get(2) else { return; };
    if *then.borrow() != [W::I32Const(0), W::Return] { return; }
    let mut prefix = immediate[..3].to_vec();
    prefix.extend([
        W::local_get("$arg"),
        W::ref_test(T::r#ref("i31")),
        W::r#if(immediate[3..].to_vec(), None),
    ]);
    drop(immediate);
    body.splice(..3, prefix);
    // Move the signed-ordering bias onto the constant limit. Cranelift can
    // fold that side, leaving one unsigned comparison per Number instead of
    // an XOR of every payload followed by a signed comparison. This identity
    // also holds for a dynamic limit; retain the exact source-shape guard.
    let signed = [
        W::I32Const(1), W::I64ExtendI32S, W::I32Const(63), W::I64ExtendI32S,
        W::I64Shl, W::I64Xor, W::local_get("$limit"), W::I64LtS, W::Return,
    ];
    for instruction in body.iter() {
        let W::If { then, .. } = instruction else { continue; };
        let mut arm = then.borrow_mut();
        if arm.ends_with(&signed) {
            let at = arm.len() - signed.len();
            arm.splice(at.., [
                W::local_get("$limit"), W::I64Const(i64::MIN), W::I64Xor,
                W::I64LtU, W::Return,
            ]);
        }
    }
}

/// Compare the IEEE magnitude directly, as unit-local ToInt32 already does.
/// The exponent local is dead after this guard; retain the original cold path.
fn compact_int32_guard(function: &mut tarnik_ast::WatFunction) {
    use tarnik_ast::rewrite::nested_lists;
    let prefix = [
        W::local_get("$value"), W::I64ReinterpretF64, W::I32Const(52), W::I64ExtendI32S, W::I64ShrS,
        W::I32WrapI64, W::I32Const(2047), W::I32And, W::local_set("$exponent"),
        W::local_get("$exponent"), W::I32Const(1086), W::I32LtS,
    ];
    fn reads_exponent(list: &[W]) -> bool {
        list.iter().any(|instruction| {
            matches!(instruction, W::LocalGet(name) if name == "$exponent")
                || nested_lists(instruction).iter().any(|child| reads_exponent(&child.borrow()))
        })
    }
    let mut body = function.body.borrow_mut();
    if !body.starts_with(&prefix) || reads_exponent(&body[prefix.len()..]) {
        return;
    }
    body.splice(..prefix.len(), [
        W::local_get("$value"), W::I64ReinterpretF64, W::I64Const(1), W::I64Shl,
        W::I64Const((0x43e0_0000_0000_0000_u64 << 1) as i64), W::I64LtU,
    ]);
}

/// Outline coercion while retaining primitive fast dispatch. Readable/frozen
/// runtime contracts stay unchanged, so arithmetic pair proofs still inspect
/// the original body. The split happens only when installing owned helpers.
pub(crate) fn outline_add_fallback(module: &mut WatModule) {
    if module.is_frozen("add") || module.get_function("fs_add_general").is_some() {
        return;
    }
    let Some(function) = module.get_function("add") else { return; };
    let body = function.body.borrow();
    // Retain primitive Number and string dispatch in `add` while outlining
    // ToPrimitive/ToString/ToNumeric/BigInt coercion so the hot entry stays
    // compact and register-light. Verify a Number fast return precedes coercion.
    fn has_number_return(list: &[W]) -> bool {
        list.windows(2).any(|pair| {
            matches!(pair, [W::StructNew(ty), W::Return] if ty == "$Number")
                || matches!(pair, [W::Call(name), W::Return] if name == "$new_number")
        }) || list.iter().any(|w| {
            tarnik_ast::rewrite::nested_lists(w)
                .iter()
                .any(|child| has_number_return(&child.borrow()))
        })
    }
    let conversion = [W::local_get("$arg1"), W::I32Const(0), W::call("$ToPrimitive"), W::local_set("$arg1")];
    let Some(at) = body.windows(conversion.len()).position(|part| part == conversion) else { return; };
    if at == 0 || !has_number_return(&body[..at]) { return; }
    let fast = body[..at].to_vec();
    let slow = body[at..].to_vec();
    drop(body);
    let mut fallback = function.clone();
    fallback.name = "fs_add_general".into();
    fallback.set_body(slow);
    let function = module.get_function_mut("add").unwrap();
    let mut body = fast;
    body.extend([
        W::local_get("$arg1"), W::local_get("$arg2"),
        W::ReturnCall("$fs_add_general".into()),
    ]);
    function.set_body(body);
    module.add_function(fallback);
}

/// Branch directly on the runtime's two-Number guard, preserving its numeric
/// body and coercion fallback. Call only after the return-contract checks.
pub(crate) fn compact_number_guard(function: &mut tarnik_ast::WatFunction) {
    use tarnik_ast::{InstructionsListWrapped, Signature, rewrite::nested_lists};
    fn arm(list: &[W], arg: &str) -> Option<InstructionsListWrapped> {
        if list.len() < 3 || list[0] != W::local_get(arg)
            || list[1] != W::ref_test(T::r#ref("$Number")) { return None; }
        match &list[2] {
            W::If { then, r#else: None } => Some(then.clone()),
            _ => None,
        }
    }
    fn writes_arguments(list: &[W]) -> bool {
        list.iter().any(|instruction| {
            matches!(instruction, W::LocalSet(name) | W::LocalTee(name)
                if name == "$arg1" || name == "$arg2")
                || nested_lists(instruction).iter().any(|child| writes_arguments(&child.borrow()))
        })
    }
    let mut fast = {
        let body = function.body.borrow();
        let Some(left) = arm(&body, "$arg1") else { return; };
        let left = left.borrow();
        // Nothing may execute between the guards or after the inner guard.
        if left.len() != 3 { return; }
        let Some(right) = arm(&left, "$arg2") else { return; };
        let right = right.borrow();
        if !matches!(right.last(), Some(W::Return)) || writes_arguments(&right) { return; }
        right.clone()
    };
    let left = function.add_local("$fs_guard_left", T::r#ref("$Number"));
    let right = function.add_local("$fs_guard_right", T::r#ref("$Number"));
    fn narrow(list: &mut Vec<W>, left: &str, right: &str) {
        let mut written = 0;
        for read in 0..list.len() {
            if list[read] == W::ref_cast(T::r#ref("$Number")) && written != 0 {
                let name = match &list[written - 1] {
                    W::LocalGet(name) if name == "$arg1" => Some(left),
                    W::LocalGet(name) if name == "$arg2" => Some(right),
                    _ => None,
                };
                if let Some(name) = name {
                    list[written - 1] = W::local_get(name);
                    continue;
                }
            }
            for child in nested_lists(&list[read]) { narrow(&mut child.borrow_mut(), left, right); }
            if written != read { list.swap(written, read); }
            written += 1;
        }
        list.truncate(written);
    }
    // Narrow casts to the guarded typed locals; other uses stay unchanged.
    narrow(&mut fast, &left, &right);
    fast.insert(0, W::Identifier(crate::allocator::flat_body(&format!(
        "block $fs_guard_l (result (ref $Number))
           local.get $arg1 br_on_cast $fs_guard_l anyref (ref $Number)
           drop br $fs_guard_miss
         end local.set {left}
         block $fs_guard_r (result (ref $Number))
           local.get $arg2 br_on_cast $fs_guard_r anyref (ref $Number)
           drop br $fs_guard_miss
         end local.set {right}"
    ))));
    function.body.borrow_mut().splice(..3, [W::block("$fs_guard_miss", Signature::default(), fast)]);
}

#[cfg(test)]
mod guard_tests {
    use super::*;

    fn guard(arg: &str, body: Vec<W>) -> Vec<W> {
        vec![W::local_get(arg), W::ref_test(T::r#ref("$Number")), W::r#if(body, None)]
    }

    #[test]
    fn cast_guard_declines_argument_mutation_and_intervening_effects() {
        let result = vec![W::local_get("$arg1"), W::ref_cast(T::r#ref("$Number")), W::Return];
        let mut reassigned = vec![W::local_get("$arg2"), W::local_set("$arg1")];
        reassigned.extend(result.clone());
        let mut effect = guard("$arg2", result);
        effect.insert(0, W::call("$observable"));
        for body in [guard("$arg1", guard("$arg2", reassigned)), guard("$arg1", effect)] {
            let mut function = tarnik_ast::WatFunction::new("fs_bit_or");
            function.set_body(body.clone());
            compact_number_guard(&mut function);
            assert!(function.locals.is_empty());
            assert_eq!(*function.body.borrow(), body);
        }
    }
}
