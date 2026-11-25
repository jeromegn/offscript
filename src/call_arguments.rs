//! Pass small argument lists in Wasm parameters when their storage cannot escape.
//!
//! A parallel code table shares one adapter for all ineligible callees. Function
//! objects do not grow. Eligible functions keep one body: their original ABI is
//! a small adapter, which also handles calls with more than four arguments.
use anyhow::{Result, ensure};
use tarnik_ast::{
    Signature, StaticFunctionTable, WasmType as T, WatFunction, WatInstruction as W, WatModule,
    cursor::InstructionsCursor,
};

use crate::call_protocol::{AGNOSTIC, LEAF_BUILTIN, PLAIN};

const WIDTH: usize = 4;
const COUNT: &str = "$fs_scalar_count";
/// The callee's code index, for the shared fallback: set by each dispatch
/// through the scalar table instead of passed, so that scalar calls keep one
/// stack argument fewer (`fs_call_scalar`'s tail call needs no larger frame).
const CODE: &str = "$fs_scalar_code";
const THROW: &str = "$fs_throw_not_callable_ref";
const THROW_TYPE: &str = "$fs_throw_type";
const FLIP: &str = "$fs_call_scalar_flip_ref";
const FLIP_TYPE: &str = "$fs_call_scalar_flip_type";
const TABLE: &str = "$fs_scalar_code_table";
const SIGNATURE: &str = "$fs_scalar_signature";
const FALLBACK: &str = "$fs_scalar_fallback";

#[derive(Default, Debug)]
pub(crate) struct Stats {
    pub eligible: usize,
    pub fallback: usize,
    pub reads: usize,
}

fn arg(index: usize) -> String {
    format!("$fs_scalar_arg{index}")
}

fn values() -> Vec<W> {
    (0..WIDTH).map(|i| W::local_get(arg(i))).collect()
}

fn scalar_params(function: &mut WatFunction) {
    for i in 0..WIDTH {
        function.add_param(arg(i), &T::Anyref);
    }
    function.add_param(COUNT, &T::I32);
}

/// Only the fallback needs storage. Zero-argument calls retain the existing
/// shared-empty-buffer optimization instead of allocating another empty array.
fn buffer(function: &mut WatFunction) -> Vec<W> {
    let array = "$fs_scalar_buffer";
    function.add_local_exact(array, T::ref_null("$JSArgs"));
    // Initialize the common fixed-size arrays directly. A null-filled array
    // followed by array.set repeats bounds checks and write barriers for each
    // argument; array.new_fixed gives the GC their values at allocation time.
    // Keep the general allocation for counts outside the scalar width too.
    let done = "$fs_scalar_buffer_done";
    let mut body = format!("block {done} (result (ref null $JSArgs)) ");
    for i in 0..=WIDTH {
        body.push_str(&format!("block $fs_scalar_buffer_{i} "));
    }
    body.push_str(&format!("block $fs_scalar_buffer_general local.get {COUNT} br_table "));
    for i in 0..=WIDTH {
        body.push_str(&format!("$fs_scalar_buffer_{i} "));
    }
    body.push_str("$fs_scalar_buffer_general end ");
    // The default reaches this path only for count > WIDTH (a negative
    // count still traps at allocation as it did before).
    body.push_str(&format!("ref.null any local.get {COUNT} array.new $JSArgs local.set {array} "));
    for i in 0..WIDTH {
        body.push_str(&format!("local.get {array} i32.const {i} local.get {} array.set $JSArgs ", arg(i)));
    }
    body.push_str(&format!("local.get {array} br {done} "));
    for i in (0..=WIDTH).rev() {
        body.push_str("end ");
        if i == 0 {
            body.push_str("call $create_arguments_0 ");
        } else {
            for index in 0..i {
                body.push_str(&format!("local.get {} ", arg(index)));
            }
            body.push_str(&format!("array.new_fixed $JSArgs {i} "));
        }
        body.push_str(&format!("br {done} "));
    }
    body.push_str(&format!("end local.set {array} "));
    vec![W::Identifier(crate::allocator::flat_body(&body))]
}

/// Natives that read any number of arguments (`push`, `Math.max`, ...). The
/// scalar ABI gives them at most four values and the count; their scalar
/// body reads those, and builds a vector of them only where the vector body
/// passes its vector on (`variadic_body`).
///
/// `Array_push` is left out: its scalar body made tooling-acorn 0.7% slower
/// (bisected; one-argument pushes take the `push` intrinsic either way).
const VARIADIC: &[&str] = &[
    "Array_unshift", "Array_splice", "Array_concat", "Array_toSpliced", "Array_of",
    "Array_constructor", "Object_assign", "fs_js_math_max", "fs_js_math_min", "fs_js_math_hypot",
    "String_concat", "String_fromCharCode", "String_fromCodePoint", "Function_bind",
];
/// Whether `name` (without `$`) is a variadic native with a scalar body.
pub(crate) fn is_variadic(name: &str) -> bool {
    VARIADIC.contains(&name)
}

const ARG_AT: &str = "$fs_scalar_arg_at";
const ARG_OR_NULL: &str = "$fs_scalar_arg_or_null";
const VECTOR: &str = "$fs_scalar_arguments";

/// The scalar body of a variadic native: a copy of its vector body in which
/// the argument vector's count and reads become the scalar parameters (a
/// read at a computed index selects among them), and any other use, such as
/// passing the vector to a helper, gets a fresh vector of the scalar values,
/// as the shared fallback would have built. `None` when the body assigns the
/// vector to a local (an alias whose writes the scalars would not see).
fn variadic_body(function: &WatFunction, parameter: &str) -> Option<WatFunction> {
    let mut scalar = function.clone();
    scalar.name = format!("fs_scalar_body_{}", function.name).into();
    change_params(&mut scalar);
    let mut body = detach(&function.body.borrow());
    variadic_reads(&mut body, parameter)?;
    scalar.set_body(body);
    Some(scalar)
}

/// Tier-up constructors whose argument vector escapes retain that vector
/// body. Publish an adapter in the existing scalar ABI instead of the shared
/// fallback's second indirect dispatch. It allocates exactly the same vector.
pub(crate) fn construct_adapters(module: &mut WatModule, candidates: &std::collections::BTreeSet<String>) -> usize {
    if candidates.is_empty() { return 0; }
    let Some(table) = module.function_tables.get(tarnik_ast::NameText::new("$fs_js_code_table")) else { return 0; };
    let entries = table.functions.clone();
    let mut added = 0;
    for (index, name) in entries.into_iter().enumerate() {
        if !candidates.contains(name.trim_start_matches('$')) { continue; }
        if module.get_function(&format!("fs_scalar_body_{}", name.trim_start_matches('$'))).is_some() { continue; }
        // This is an adapter, not a moved JS implementation: do not give it
        // the scalar-body prefix that maps a second Error.stack frame.
        let scalar = format!("fs_construct_adapter_{}", name.trim_start_matches('$'));
        if module.get_function(&scalar).is_some() { continue; }
        let mut adapter = WatFunction::new(&scalar);
        adapter.add_param("$scope", &T::r#ref("$Scope"));
        adapter.add_param("$this", &T::Anyref);
        scalar_params(&mut adapter);
        adapter.add_param("$meta", &T::Anyref);
        adapter.add_result(T::Anyref);
        // The vector entry still owns its implementation. Keep both entries
        // protocol-counted, including wide calls to the vector entry. This
        // proof barrier is dead at native lowering and allocates nothing.
        let mut body = vec![W::Identifier("global.get $current_function drop".into())];
        // The shared fallback has this allocation in its own module. Reuse
        // its sequence here too, avoiding a runtime import call per vector.
        body.extend(buffer(&mut adapter));
        body.extend([W::local_get("$scope"), W::local_get("$this"),
            W::local_get("$fs_scalar_buffer"), W::RefAsNonNull, W::local_get("$meta"), W::ReturnCall(name)]);
        adapter.set_body(body);
        module.add_function(adapter);
        added += 1;
        if let Some(table) = module.function_tables.get_mut(tarnik_ast::NameText::new(TABLE)) { table.functions[index] = format!("${scalar}").into(); }
    }
    added
}

/// A fresh vector of the scalar values. Each use gets its own: the natives
/// never write into their vector or compare it, and building it once and
/// keeping it in a local measured slower (`splice`, `concat`).
fn fresh_vector() -> String {
    let values: String = (0..WIDTH).map(|i| format!("local.get {} ", arg(i))).collect();
    format!("{values}local.get {COUNT} call {VECTOR} ")
}

fn variadic_reads(list: &mut Vec<W>, parameter: &str) -> Option<()> {
    let count = || W::local_get(COUNT);
    let mut i = 0;
    while i < list.len() {
        match &mut list[i] {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                variadic_reads(&mut instructions.borrow_mut(), parameter)?;
            }
            W::If { then, r#else } => {
                variadic_reads(&mut then.borrow_mut(), parameter)?;
                if let Some(arm) = r#else { variadic_reads(&mut arm.borrow_mut(), parameter)?; }
            }
            W::Try { try_block, catches, catch_all } => {
                variadic_reads(&mut try_block.borrow_mut(), parameter)?;
                for (_, arm) in catches.iter_mut() { variadic_reads(&mut arm.borrow_mut(), parameter)?; }
                if let Some(arm) = catch_all { variadic_reads(&mut arm.borrow_mut(), parameter)?; }
            }
            W::LocalSet(name) | W::LocalTee(name) if name == parameter => return None,
            W::Identifier(text) if raw_tokens(text).any(|token| token == parameter) => {
                let rewritten = variadic_raw(text, parameter)?;
                list[i] = W::Identifier(rewritten);
            }
            W::LocalGet(name) if name == parameter => {
                let following = &list[i + 1..];
                let (end, code): (usize, Vec<W>) = match following {
                    [W::ArrayLen, ..] => (i + 2, vec![count()]),
                    [W::Call(name), ..] if name == "$first_argument_or_null" => (i + 2, vec![W::local_get(arg(0))]),
                    [W::Call(name), ..] if name == "$second_argument_or_null" => (i + 2, vec![W::local_get(arg(1))]),
                    [W::I32Const(index), W::Call(name), ..] if name == "$get_arguments_element" && (0..WIDTH as i32).contains(index) => {
                        (i + 3, vec![W::local_get(arg(*index as usize))])
                    }
                    [index @ (W::LocalGet(_) | W::I32Const(_)), W::Call(name), ..] if name == "$get_arguments_element" => {
                        let mut code = vec![index.clone()];
                        code.extend(values());
                        code.extend([count(), W::call(ARG_OR_NULL)]);
                        (i + 3, code)
                    }
                    [index @ (W::LocalGet(_) | W::I32Const(_)), W::ArrayGet(name), ..] if name == "$JSArgs" => {
                        let mut code = vec![index.clone()];
                        code.extend(values());
                        code.extend([count(), W::call(ARG_AT)]);
                        (i + 3, code)
                    }
                    _ => {
                        let mut code = values();
                        code.extend([count(), W::call(VECTOR)]);
                        (i + 1, code)
                    }
                };
                let added = code.len();
                list.splice(i..end, code);
                i += added;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    Some(())
}

/// `variadic_reads` for a raw fragment (`fs_js_math_max`'s loop): the count,
/// a read at a local index, else a fresh vector.
fn variadic_raw(text: &str, parameter: &str) -> Option<String> {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let values: String = (0..WIDTH).map(|i| format!("local.get {} ", arg(i))).collect();
    let mut out = String::with_capacity(text.len() + 64);
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i] == "local.get" && tokens.get(i + 1) == Some(&parameter) {
            match &tokens[i + 2..] {
                ["array.len", ..] => { out.push_str(&format!("local.get {COUNT} ")); i += 3; }
                ["local.get", index, "array.get", "$JSArgs", ..] => {
                    out.push_str(&format!("local.get {index} {values}local.get {COUNT} call {ARG_AT} "));
                    i += 6;
                }
                _ => { out.push_str(&fresh_vector()); i += 2; }
            }
            continue;
        }
        if matches!(tokens[i], "local.set" | "local.tee") && tokens.get(i + 1) == Some(&parameter) {
            return None;
        }
        out.push_str(tokens[i]);
        out.push(' ');
        i += 1;
    }
    Some(crate::allocator::flat_body(&out))
}

/// The helpers of variadic scalar bodies, in the runtime: the value at a
/// computed index (a trap past the count, as `array.get` would), or null
/// there (`get_arguments_element`), and a vector of the scalar values.
fn variadic_helpers(module: &mut WatModule) {
    for (name, missing) in [(ARG_AT, "unreachable"), (ARG_OR_NULL, "ref.null any return")] {
        let mut function = WatFunction::new(name.trim_start_matches('$'));
        function.add_param("$index", &T::I32);
        scalar_params(&mut function);
        function.add_result(T::Anyref);
        function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "local.get $index local.get {COUNT} i32.ge_u if {missing} end
             block $none block $a3 block $a2 block $a1 block $a0
               local.get $index br_table $a0 $a1 $a2 $a3 $none
             end local.get {a0} return
             end local.get {a1} return
             end local.get {a2} return
             end local.get {a3} return
             end ref.null any",
            a0 = arg(0), a1 = arg(1), a2 = arg(2), a3 = arg(3)
        ))));
        module.add_function(function);
    }
    let mut vector = WatFunction::new(VECTOR.trim_start_matches('$'));
    scalar_params(&mut vector);
    vector.add_result(T::r#ref("$JSArgs"));
    let mut body = buffer(&mut vector);
    body.extend([W::local_get("$fs_scalar_buffer"), W::ref_cast(T::r#ref("$JSArgs"))]);
    vector.set_body(body);
    module.add_function(vector);
}

/// Declare the frontend call signature before async/hoisting passes need it.
/// Its complete fallback keeps intermediate modules executable as well.
pub(crate) fn install_stub(module: &mut WatModule) {
    let mut function = WatFunction::new("fs_call_scalar");
    function.add_param("$func", &T::Anyref);
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_param("$meta", &T::Anyref);
    function.add_result(T::Anyref);
    let mut body = buffer(&mut function);
    body.extend([
        W::local_get("$func"),
        W::local_get("$this"),
        W::local_get("$fs_scalar_buffer"),
        W::ref_cast(T::r#ref("$JSArgs")),
        W::local_get("$meta"),
        W::call("$call_function"),
    ]);
    function.set_body(body);
    module.add_function(function);
    crate::numeric_returns::install(module);
    crate::wide_calls::install_stub(module);
}

#[derive(Default, Copy, Clone, PartialEq, Eq)]
pub(crate) struct ArgumentUses {
    pub(crate) slots: u8,
    // A vector entry can receive more arguments than the scalar ABI carries.
    // A function that forwards them must retain its original vector entry.
    forwards_all: bool,
}

/// Prove every use of the argument parameter is a recognized read. Writes,
/// aliases, raw instruction fragments and passing the array elsewhere reject
/// specialization. This includes observable arguments and suspension frames.
pub(crate) fn reads(
    cursor: &mut InstructionsCursor<'_>,
    parameter: &str,
    apply: bool,
    used: &mut ArgumentUses,
    width: usize,
) -> Option<usize> {
    let mut count = 0;
    // 0: other, 1: a read of the parameter, 2: a write or raw code.
    while let Some((found, block)) = cursor.next_with(|instruction| {
        let found = match instruction {
            W::LocalSet(name) | W::LocalTee(name) if name == parameter => 2,
            // Raw code that names the parameter (an inline integer
            // conversion of a typed entry does not).
            W::Identifier(text) if raw_tokens(text).any(|token| token == parameter) => 2,
            W::LocalGet(name) if name == parameter => 1,
            _ => 0,
        };
        (found, instruction.is_block_type())
    }) {
        match found {
            2 => return None,
            1 => {
                let position = cursor.current_position();
                let list = cursor.current_instructions_list();
                let list = list.borrow();
                let following = &list[position + 1..];
                let (end, code) = match following {
                    [W::ArrayLen, ..] => (position + 1, vec![W::local_get(COUNT)]),
                    [W::Call(name), ..] if width == WIDTH &&
                        matches!(name.as_str(), "$fs_forward_apply" | "$fs_forward_slice") => {
                        used.forwards_all = true;
                        let mut forwarded = values();
                        forwarded.extend([W::local_get(COUNT), W::call(format!("{name}_scalar"))]);
                        (position + 1, forwarded)
                    }
                    // Only the cold missing-index path exposes the receiver.
                    [W::I32Const(_), W::I32Const(_), W::Call(name), ..]
                        if width == WIDTH && name == "$fs_missing_actual" => {
                        let mut vector = values();
                        vector.extend([W::local_get(COUNT), W::call(VECTOR)]);
                        (position, vector)
                    }
                    [W::Call(name), ..] if name == "$first_argument_or_null" => {
                        (position + 1, vec![W::local_get(arg(0))])
                    }
                    [W::Call(name), ..] if name == "$second_argument_or_null" => {
                        (position + 1, vec![W::local_get(arg(1))])
                    }
                    [W::I32Const(index), W::Call(name), ..]
                        if name == "$get_arguments_element"
                            && (0..width as i32).contains(index) =>
                    {
                        (position + 2, vec![W::local_get(arg(*index as usize))])
                    }
                    [W::I32Const(index), W::ArrayGet(name), ..]
                        if name == "$JSArgs" && (0..width as i32).contains(index) =>
                    {
                        // Raw array.get traps when missing; do not turn it
                        // into the undefined-producing JS parameter helper.
                        (
                            position + 2,
                            vec![
                                W::local_get(COUNT),
                                W::i32_const(*index),
                                W::I32LeU,
                                W::r#if(vec![W::Identifier("unreachable\n".into())], None),
                                W::local_get(arg(*index as usize)),
                            ],
                        )
                    }
                    _ => return None,
                };
                for i in 0..width {
                    if code
                        .iter()
                        .any(|instruction| *instruction == W::local_get(arg(i)))
                    {
                        used.slots |= 1 << i;
                    }
                }
                drop(list);
                if apply {
                    let last = position + code.len() - 1;
                    cursor.replace_range(position, end, code);
                    // Replacements contain no argument-array reference. Skip
                    // the generated trap guard rather than re-analyzing it.
                    cursor.set_position(last);
                } else {
                    cursor.set_position(end);
                }
                count += 1;
            }
            _ => {}
        }
        if block {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                count += reads(cursor, parameter, apply, used, width)?;
            }
            cursor.exit_block();
        }
    }
    Some(count)
}

/// The tokens of a raw instruction fragment.
pub(crate) fn raw_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || c == '(' || c == ')').filter(|token| !token.is_empty())
}

fn replace_dispatch(cursor: &mut InstructionsCursor<'_>, explicit: bool) {
    while let Some(instruction) = cursor.next() {
        match &instruction {
            W::LocalGet(name) if name == "$arguments" => {
                let mut code = values();
                code.push(W::local_get(COUNT));
                cursor.replace_current(code);
            }
            W::Call(name) if name == "$fs_call_explicit" => {
                // The cross-realm helper has entered the target (or adopted
                // the current tag for a detached function). Recheck the
                // protocol-free guard there, preserving its resolved receiver.
                let target = if explicit { "$fs_call_scalar_explicit" } else { "$fs_call_scalar_this" };
                cursor.replace_current(vec![W::call(target)]);
            }
            W::Call(name) if name == "$fs_call_in_function_realm" => {
                cursor.replace_current(vec![W::call("$fs_call_scalar_in_function_realm")]);
            }
            W::CallIndirect { table, .. } if explicit && table == "$fs_js_code_table" => {
                // The code index is the scalar table's dispatch index, and
                // the shared fallback's (CODE).
                cursor.replace_current(vec![
                    W::local_get("$js_func"),
                    W::global_set(CODE),
                    W::CallIndirect {
                        table: TABLE.into(),
                        signature: SIGNATURE.into(),
                    },
                ]);
            }
            _ => {}
        }
        if instruction.is_block_type() {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                replace_dispatch(cursor, explicit);
            }
            cursor.exit_block();
        }
    }
}

fn change_params(function: &mut WatFunction) {
    let meta = function.params.pop().unwrap();
    function.params.pop(); // arguments
    scalar_params(function);
    function.params.push(meta);
}

/// A self tail call (oxc's strict self-tail path) builds the generic
/// arguments: `local.get $parentScope`, the receiver, at most four plain
/// operands, `array.new_fixed $JSArgs n`, `ref.null`, `return_call $self`.
/// With `scalar`, rewrite each into the scalar body's own call (operands,
/// `ref.null any` for the rest, `i32.const n`, the meta). Whether every self
/// tail call in `list` has that form (and was rewritten).
fn scalar_self_calls(list: &mut Vec<W>, function_name: &str, scalar: Option<&str>) -> bool {
    let mut ok = true;
    let mut i = 0;
    while i < list.len() {
        let mut nested = true;
        match &list[i] {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                nested = scalar_self_calls(&mut instructions.borrow_mut(), function_name, scalar);
            }
            W::If { then, r#else } => {
                nested = scalar_self_calls(&mut then.borrow_mut(), function_name, scalar)
                    && r#else.as_ref().is_none_or(|arm| scalar_self_calls(&mut arm.borrow_mut(), function_name, scalar));
            }
            W::Try { try_block, catches, catch_all } => {
                nested = scalar_self_calls(&mut try_block.borrow_mut(), function_name, scalar)
                    && catches.iter().all(|(_, arm)| scalar_self_calls(&mut arm.borrow_mut(), function_name, scalar))
                    && catch_all.as_ref().is_none_or(|arm| scalar_self_calls(&mut arm.borrow_mut(), function_name, scalar));
            }
            W::ReturnCall(target) if target == function_name => {
                let count = match (i.checked_sub(2).map(|at| &list[at]), list.get(i - 1)) {
                    (Some(W::ArrayNewFixed(ty, n)), Some(W::RefNull(_))) if ty == "$JSArgs" && usize::from(*n) <= WIDTH => usize::from(*n),
                    _ => return false,
                };
                // The operands, the receiver and the scope: one push each.
                let first = match i.checked_sub(2 + count + 2) {
                    Some(first) => first,
                    None => return false,
                };
                let single = |w: &W| matches!(w, W::LocalGet(_) | W::RefNull(_) | W::GlobalGet(_));
                if !list[first..i - 2].iter().all(single) || !matches!(&list[first], W::LocalGet(scope) if scope == "$parentScope") {
                    return false;
                }
                if let Some(scalar) = scalar {
                    let mut call: Vec<W> = list[first..i - 2].to_vec();
                    call.extend((count..WIDTH).map(|_| W::ref_null_any()));
                    call.extend([W::i32_const(count as i32), W::ref_null_any(), W::ReturnCall(scalar.into())]);
                    let added = call.len();
                    list.splice(first..=i, call);
                    i = first + added;
                    continue;
                }
            }
            _ => {}
        }
        ok &= nested;
        if !ok {
            return false;
        }
        i += 1;
    }
    ok
}

pub(crate) fn contains_self_return_call(body: &[W], function_name: &str) -> bool {
    body.iter().any(|instruction| match instruction {
        W::ReturnCall(target) => target == function_name,
        W::Block { instructions, .. } | W::Loop { instructions, .. } => {
            contains_self_return_call(&instructions.borrow(), function_name)
        }
        W::If { then, r#else } => {
            contains_self_return_call(&then.borrow(), function_name)
                || r#else.as_ref().is_some_and(|body| {
                    contains_self_return_call(&body.borrow(), function_name)
                })
        }
        W::Try {
            try_block,
            catches,
            catch_all,
        } => {
            contains_self_return_call(&try_block.borrow(), function_name)
                || catches.iter().any(|(_, body)| {
                    contains_self_return_call(&body.borrow(), function_name)
                })
                || catch_all.as_ref().is_some_and(|body| {
                    contains_self_return_call(&body.borrow(), function_name)
                })
        }
        _ => false,
    })
}

/// For a script unit (docs/runtime-split.md), `base` is the runtime tables'
/// length: the unit's entries follow the runtime's, whose fallback, signature
/// and dispatchers it imports.
pub(crate) fn lower(module: &mut WatModule, base: Option<usize>, program: Option<&std::collections::BTreeSet<String>>) -> Result<Stats> {
    let entries = module
        .function_tables
        .get(tarnik_ast::NameText::new("$fs_js_code_table"))
        .ok_or_else(|| anyhow::anyhow!("scalar arguments require indexed JS functions"))?
        .functions
        .clone();
    ensure!(
        module.get_function("fs_call_scalar").is_some(),
        "missing scalar frontend stub"
    );
    let mut stats = Stats::default();
    // A hole of a unit numbered like an earlier version (src/layout.rs) is
    // an empty name: no function has its index, and its scalar entry is
    // the fallback.
    let names: Vec<_> = entries.iter().map(|name| name.as_str()).filter(|name| !name.is_empty()).collect();
    let computed = crate::parallel::local_functions(module, &names, |module, name| -> Result<_> {
        let function = module.get_function(name).unwrap();
        // Direct self-tail calls require the function's generic JSFunc ABI so
        // return_call replaces the current frame instead of entering an
        // adapter that adds another call frame, unless each passes at most
        // four plain arguments: the scalar body then calls itself
        // (`scalar_self_calls`).
        // This hidden getter runs once per realm. Keep one generic entry
        // instead of generating scalar bodies/wrappers for an unused group.
        if name.trim_start_matches('$')=="fs_web_lazy_materialize" || contains_self_return_call(&function.body.borrow(), name)
            && !scalar_self_calls(&mut function.body.borrow_mut().clone(), name, None)
        {
            return Ok((
                name.to_owned(),
                function.params[2].0.clone().unwrap(),
                None,
                ArgumentUses::default(),
            ));
        }
        let parameter = function.params[2].0.clone().unwrap();
        let reserved = [
            COUNT.to_owned(),
            CODE.to_owned(),
            arg(0),
            arg(1),
            arg(2),
            arg(3),
        ];
        ensure!(
            reserved
                .iter()
                .all(|name| !function.locals.contains_key(tarnik_ast::NameText::new(name))
                    && !function
                        .params
                        .iter()
                        .any(|(param, _)| param.as_deref() == Some(name.as_str()))),
            "scalar argument local collision"
        );
        let mut used = ArgumentUses::default();
        let eligible = {
            let mut cursor = module.cursor();
            cursor.set_current_function(name)?;
            reads(&mut cursor, &parameter, false, &mut used, WIDTH)
        };
        Ok((name.to_owned(), parameter, eligible, used))
    }).into_iter().collect::<Result<Vec<_>>>()?;
    let mut computed = computed.into_iter();
    let candidates: Vec<_> = entries
        .iter()
        .map(|name| if name.is_empty() { (String::new(), tarnik_ast::Name::default(), None, ArgumentUses::default()) } else { computed.next().unwrap() })
        .collect();
    let mut scalar_proofs = Vec::new();
    let mut table = Vec::new();
    for (index, (name, parameter, eligible, used)) in candidates.into_iter().enumerate() {
        let index = index + base.unwrap_or(0);
        if base.is_none() && name == "$Function_call" {
            stats.fallback += 1;
            table.push(format!("${CALL_ENTRY}").into());
            continue;
        }
        if base.is_none() && name == "$Function_invoke" {
            stats.fallback += 1;
            table.push(format!("${INVOKE_ENTRY}"));
            continue;
        }
        if base.is_none() {
            let bound = match name.as_str() {
                "$BoundFunction_scalar_invoke" => Some(BOUND_ENTRY),
                "$BoundFunction_collection_invoke" => Some(BOUND_COLLECTION),
                _ => None,
            };
            if let Some(bound) = bound {
                stats.fallback += 1;
                table.push(format!("${bound}"));
                continue;
            }
        }
        let Some(read_count) = eligible else {
            // A variadic native keeps its vector body for every call through
            // the vector ABI, and gets a scalar body for the scalar ABI
            // (docs/runtime-builtins-app.md, round 13).
            if base.is_none() && VARIADIC.contains(&name.trim_start_matches('$')) {
                if let Some(scalar) = variadic_body(module.get_function(&name).unwrap(), &parameter) {
                    let scalar_name = scalar.name.to_string();
                    module.add_function(scalar);
                    stats.eligible += 1;
                    table.push(format!("${scalar_name}"));
                    continue;
                }
            }
            stats.fallback += 1;
            table.push(FALLBACK.into());
            continue;
        };
        let mut scalar = module.get_function(&name).unwrap().clone();
        let scalar_name = format!("fs_scalar_body_{}", scalar.name);
        scalar.name = scalar_name.clone().into();
        change_params(&mut scalar);
        // Rewriting shared instruction lists is safe when the vector entry
        // becomes an adapter. Forwarders need an independent wide body.
        let self_tail = contains_self_return_call(&scalar.body.borrow(), &name);
        if self_tail || used.forwards_all {
            let mut body = scalar.body.borrow().iter().map(W::deep_clone).collect::<Vec<_>>();
            if self_tail {
                let rewritten = scalar_self_calls(&mut body, &name, Some(&format!("${scalar_name}")));
                debug_assert!(rewritten, "self-call proof changed");
            }
            scalar.set_body(body);
        }
        let relocatable = module.unit_table_base.is_some();
        if !used.forwards_all {
            let original = module.get_function_mut(&name).unwrap();
            let mut adapter = vec![
                W::local_get(original.params[0].0.as_ref().unwrap()),
                W::local_get(original.params[1].0.as_ref().unwrap()),
            ];
            for i in 0..WIDTH {
                if used.slots & (1 << i) != 0 {
                    adapter.extend([
                        W::local_get(&parameter),
                        W::i32_const(i as i32),
                        W::call("$get_arguments_element"),
                    ]);
                } else {
                    adapter.push(W::ref_null_any());
                }
            }
            adapter.extend([
                W::local_get(&parameter),
                W::ArrayLen,
                W::local_get(original.params[3].0.as_ref().unwrap()),
                // Its own entry is never the fallback, which alone reads CODE.
                if relocatable {W::global_get(format!("$fs_unit_code_{index}"))}else{W::i32_const(index as i32)},
                // Keep one machine-code implementation too: a direct adapter call
                // lets Wasmtime inline the whole scalar body into the legacy entry.
                W::CallIndirect {
                    table: TABLE.into(),
                    signature: SIGNATURE.into(),
                },
            ]);
            original.set_body(adapter);
            original.locals.clear();
            original.locals_counters.clear();
        }
        module.add_function(scalar);
        scalar_proofs.push((scalar_name.clone(), parameter, read_count, used));
        stats.eligible += 1;
        stats.reads += read_count;
        table.push(format!("${scalar_name}"));
    }
    // Scalar signatures and table order are fixed above. Body rewriting is
    // independent; verify each proof against the same immutable interface.
    let proofs: std::collections::BTreeMap<_, _> = scalar_proofs.into_iter()
        .map(|(name, parameter, count, used)| (name, (parameter, count, used))).collect();
    let names: Vec<_> = proofs.keys().map(|name| name.as_str()).collect();
    for result in crate::parallel::local_functions(module, &names, |module, name| -> Result<()> {
        let (parameter, read_count, used) = &proofs[name];
        let mut cursor = module.cursor();
        cursor.set_current_function(name)?;
        let mut actual_used = ArgumentUses::default();
        ensure!(reads(&mut cursor, parameter, true, &mut actual_used, WIDTH) == Some(*read_count)
            && actual_used == *used, "scalar argument proof changed");
        Ok(())
    }) { result?; }
    if base.is_some() {
        module.function_tables.insert(
            TABLE.into(),
            StaticFunctionTable {
                growable: false,
                signature: SIGNATURE.into(),
                functions: table.into_iter().map(Into::into).collect(),
            },
        );
        crate::wide_calls::lower(module, base, program)?;
        return Ok(stats);
    }
    tighten_vector_dispatch(module);
    variadic_helpers(module);
    actual_forwarders(module);
    let mut fallback = WatFunction::new(FALLBACK.trim_start_matches('$'));
    fallback.add_param("$scope", &T::r#ref("$Scope"));
    fallback.add_param("$this", &T::Anyref);
    scalar_params(&mut fallback);
    fallback.add_param("$meta", &T::Anyref);
    fallback.add_result(T::Anyref);
    module.globals.insert(
        CODE.into(),
        tarnik_ast::Global {
            name: CODE.into(),
            ty: T::I32,
            init: vec![W::I32Const(0)],
            mutable: true,
        },
    );
    module.add_type(
        SIGNATURE,
        T::Func {
            name: None,
            signature: Box::new(Signature {
                params: fallback.params.clone(),
                result: Some(T::Anyref),
            }),
        },
    );
    let mut body = buffer(&mut fallback);
    body.extend([
        W::local_get("$scope"),
        W::local_get("$this"),
        W::local_get("$fs_scalar_buffer"),
        W::ref_cast(T::r#ref("$JSArgs")),
        W::local_get("$meta"),
        W::global_get(CODE),
        W::CallIndirect {
            table: "$fs_js_code_table".into(),
            signature: "$JSFunc".into(),
        },
    ]);
    fallback.set_body(body);
    module.add_function(fallback);
    module.function_tables.insert(
        TABLE.into(),
        StaticFunctionTable {
            growable: false,
            signature: SIGNATURE.into(),
            functions: table.into_iter().map(Into::into).collect(),
        },
    );
    module.add_type(
        THROW_TYPE,
        T::Func {
            name: None,
            signature: Box::new(Signature {
                params: Vec::new(),
                result: Some(T::Anyref),
            }),
        },
    );
    for (global, function) in [
        (THROW, "$fs_throw_not_callable"),
        ("$fs_call_target_not_callable_ref", "$fs_call_target_not_callable"),
    ] {
        module.globals.insert(
            global.into(),
            tarnik_ast::Global {
                name: global.into(),
                ty: T::r#ref(THROW_TYPE),
                init: vec![W::RefFunc(function.into())],
                mutable: false,
            },
        );
    }
    let flip = flip();
    module.add_type(
        FLIP_TYPE,
        T::Func {
            name: None,
            signature: Box::new(Signature {
                params: flip.params.clone(),
                result: Some(T::Anyref),
            }),
        },
    );
    module.globals.insert(
        FLIP.into(),
        tarnik_ast::Global {
            name: FLIP.into(),
            ty: T::r#ref(FLIP_TYPE),
            init: vec![W::RefFunc("$fs_call_scalar_flip".into())],
            mutable: false,
        },
    );
    module.add_function(flip);
    let frontend = frontend();
    module.get_function_mut("fs_call_scalar").unwrap().replace(frontend);
    module.add_function(frontend_named("fs_call_scalar_this", false));
    module.add_function(call_entry());
    if module.get_function("BoundFunction_scalar_invoke").is_some() {
        let forward = bound_entry();
        let mut entry = forward.clone();
        entry.name = BOUND_ENTRY.into();
        counted_bound_entry(&mut entry, BOUND_FORWARD);
        module.add_function(entry);
        let mut collection = forward.clone();
        collection.name = BOUND_COLLECTION.into();
        counted_bound_entry(&mut collection, BOUND_COLLECTION_FORWARD);
        module.add_function(collection);
        module.add_function(bound_collection_forward(&forward));
        module.add_function(forward);
        // The legacy JSArgs ABI takes the same one level as the scalar entry.
        // Its forwarding body still gives the actual target its own context.
        counted_bound_entry(
            module.get_function_mut("BoundFunction_scalar_invoke").unwrap(),
            "BoundFunction_invoke",
        );
        counted_bound_entry(
            module.get_function_mut("BoundFunction_collection_invoke").unwrap(),
            "BoundFunction_invoke",
        );
        if let Some(marker) = module.get_function_mut("fs_mark_bound_wrapper") {
            marker.set_body(vec![
                W::local_get("$function"),
                W::local_get("$function"),
                W::struct_get("$Function", "$strict"),
                W::i32_const(96),
                W::I32Or,
                W::struct_set("$Function", "$strict"),
                W::local_get("$function"),
            ]);
        }
        module.add_function(bound_construct_entry());
        module.globals.insert(BOUND_CONSTRUCT_REF.into(), tarnik_ast::Global {
            name: BOUND_CONSTRUCT_REF.into(), ty: T::r#ref(SIGNATURE), mutable: false,
            init: vec![W::RefFunc(format!("${BOUND_CONSTRUCT}").into())],
        });
    }
    if module.get_function("Function_invoke").is_some() {
        module.add_function(invoke_entry());
    }
    for (old, new, explicit) in [
        ("fs_call_explicit", "fs_call_scalar_explicit", true),
        // The cross-realm slow path of fs_call_explicit (docs/realms.md).
        ("fs_call_in_function_realm", "fs_call_scalar_in_function_realm", false),
    ] {
        let mut function = module.get_function(old).unwrap().clone();
        function.name = new.into();
        // Deep-copy blocks through the module's textual converter would lose
        // some modern instructions. Instead detach each block recursively.
        let body = detach(&function.body.borrow());
        function.set_body(body);
        change_params(&mut function);
        if let Some(existing) = module.get_function_mut(new) {
            existing.replace(function);
        } else {
            module.add_function(function);
        }
        let mut cursor = module.cursor();
        cursor.set_current_function(new)?;
        replace_dispatch(&mut cursor, explicit);
    }
    scalar_callback_calls(module)?;
    scalar_apply_calls(module);
    crate::wide_calls::lower(module, base, program)?;
    Ok(stats)
}

/// Vector calls are still used by runtime re-entry and wide call paths.
fn tighten_vector_dispatch(module: &mut WatModule) {
    let function = module.get_function_mut("call_function").unwrap();
    function.add_local_exact("$builtin_flags", T::I32);
    function.add_local_exact("$mismatch", T::I32);
    function.set_body(vec![W::Identifier(crate::allocator::flat_body(&format!(
        "block $not_function (result anyref)
           local.get $func br_on_cast_fail $not_function anyref (ref $Function)
           local.tee $function struct.get $Function $builtin local.set $builtin_flags
           local.get $this ref.is_null local.get $builtin_flags i32.const 0 i32.lt_s i32.or
           if local.get $function struct.get $Function $this local.set $this end

           local.get $function struct.get $Function $strict
           global.get $fs_realm_tag global.get $global_strict_mode i32.or i32.const {PLAIN} i32.or
           i32.xor local.tee $mismatch i32.const {mask} i32.and
           local.get $mismatch i32.const {flip_bits} i32.and i32.const 1 i32.eq i32.or
           if
             local.get $function local.get $this local.get $arguments local.get $meta
             return_call $fs_call_explicit
           end
           local.get $builtin_flags i32.const {LEAF_BUILTIN} i32.and
           if
             global.get $fs_call_budget local.tee $previous_budget i32.const 0 i32.le_s
             if return_call $fs_call_depth_exceeded end
             local.get $previous_budget i32.const 1 i32.sub global.set $fs_call_budget
             local.get $function struct.get $Function $scope local.get $this local.get $arguments local.get $meta
             local.get $function struct.get $Function $func call_indirect $fs_js_code_table (type $JSFunc)
             local.get $previous_budget global.set $fs_call_budget return
           end
           local.get $function struct.get $Function $scope local.get $this local.get $arguments local.get $meta
           local.get $function struct.get $Function $func return_call_indirect $fs_js_code_table (type $JSFunc)
         end
         drop return_call $fs_throw_not_callable",
        mask = !(0xff ^ PLAIN), flip_bits = 1 | AGNOSTIC,
    )))]);
}

/// Small passive forwarders already have their actuals in scalar parameters.
/// The replaced-method arms reconstruct the exact argument count on demand.
fn actual_forwarders(module: &mut WatModule) {
    let actuals = (0..WIDTH).map(|i| format!("local.get {} ", arg(i))).collect::<String>();
    // The optimized Function.prototype.apply still occupies a call-depth
    // level while user code runs. Restore it on both normal and Wasm-EH exits.
    if module.get_function("fs_forward_apply").is_some() {
        let mut invoke = WatFunction::new("fs_forward_actual_target");
        invoke.add_param("$target", &T::Anyref);
        invoke.add_param("$receiver", &T::Anyref);
        scalar_params(&mut invoke);
        invoke.add_result(T::Anyref);
        invoke.add_local_exact("$level", T::I32);
        invoke.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "global.get $fs_call_budget local.tee $level i32.const 1 i32.sub global.set $fs_call_budget
             block $thrown (result (ref exn)) try_table (catch_all_ref $thrown)
               local.get $target local.get $receiver {actuals}local.get {COUNT} ref.null any call $fs_call_scalar_this
               local.get $level global.set $fs_call_budget return
             end unreachable end local.get $level global.set $fs_call_budget throw_ref"
        ))));
        module.add_function(invoke);
    }
    for slice in [false, true] {
        let name = if slice { "fs_forward_slice" } else { "fs_forward_apply" };
        if module.get_function(name).is_none() { continue; }
        let mut function = WatFunction::new(format!("{name}_scalar"));
        function.add_param("$method", &T::Anyref);
        function.add_param("$target", &T::Anyref);
        let mut original = String::from("local.get $method local.get $target ");
        if slice {
            function.add_param("$start", &T::I32);
            function.add_param("$flags", &T::I32);
            original.push_str("local.get $start local.get $flags ");
        } else {
            function.add_param("$receiver", &T::Anyref);
            original.push_str("local.get $receiver ");
        }
        scalar_params(&mut function);
        function.add_result(T::Anyref);
        let mut fast = String::from("block $fallback ");
        if slice {
            function.add_local_exact("$result", T::r#ref("$Array"));
            function.add_local_exact("$cells", T::r#ref("$AnyrefArray"));
            fast.push_str("local.get $method local.get $target local.get $flags call $fs_can_forward_slice i32.eqz br_if $fallback
                local.get $start i32.const 1 i32.gt_s br_if $fallback
                local.get $fs_scalar_count i32.const 2 i32.eq if
                  local.get $start i32.const 1 i32.eq if
                    local.get $fs_scalar_arg1 i32.const 3 ref.i31 i32.const 3 ref.i31
                    array.new_fixed $AnyrefArray 3 i32.const 1 return_call $fs_array_from_literal
                  end
                  local.get $fs_scalar_arg0 local.get $fs_scalar_arg1 i32.const 3 ref.i31
                  array.new_fixed $AnyrefArray 3 i32.const 2 return_call $fs_array_from_literal
                end
                local.get $start i32.const 1 i32.eq local.get $fs_scalar_count i32.const 0 i32.gt_u i32.and local.set $start
                local.get $fs_scalar_count local.get $start i32.sub call $create_array local.tee $result
                struct.get $Array $array local.set $cells ");
            for i in 0..WIDTH {
                fast.push_str(&format!("local.get $fs_scalar_count i32.const {i} i32.le_u
                    if local.get $result return end "));
                if i == 0 { fast.push_str("local.get $start i32.eqz if "); }
                fast.push_str(&format!("local.get $cells i32.const {i} local.get $start i32.sub
                    local.get {} array.set $AnyrefArray ", arg(i)));
                if i == 0 { fast.push_str("end "); }
            }
            fast.push_str("local.get $result return ");
        } else {
            fast.push_str(&format!("global.get $fs_call_budget i32.const 2 i32.lt_s br_if $fallback
                local.get $method ref.test (ref $Function) i32.eqz br_if $fallback
                local.get $method ref.cast (ref $Function) global.get $fs_builtin_apply ref.eq i32.eqz br_if $fallback
                local.get $target ref.test (ref $Function) i32.eqz br_if $fallback
                local.get $target local.get $receiver {actuals} local.get {COUNT}
                return_call $fs_forward_actual_target "));
        }
        function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "{fast}end {original}{actuals}local.get {COUNT} call {VECTOR} return_call ${name}"
        ))));
        module.add_function(function);
    }
    // An interpreter activation and a wide native caller own a rooted JSArgs.
    // Transfer a small list to scalar parameters before invoking user code.
    if let Some(function) = module.get_function_mut("fs_forward_apply") {
        let slots = (0..WIDTH).map(|i| format!("local.get $source i32.const {i} call $get_arguments_element ")).collect::<String>();
        function.body.borrow_mut().insert(0, W::Identifier(crate::allocator::flat_body(&format!(
            "block $vector global.get $fs_call_budget i32.const 2 i32.lt_s br_if $vector
             local.get $source array.len i32.const {WIDTH} i32.gt_u br_if $vector
             local.get $method ref.test (ref $Function) i32.eqz br_if $vector
             local.get $method ref.cast (ref $Function) global.get $fs_builtin_apply ref.eq i32.eqz br_if $vector
             local.get $target ref.test (ref $Function) i32.eqz br_if $vector
             local.get $target local.get $this_arg {slots}local.get $source array.len return_call $fs_forward_actual_target end"
        ))));
    }
}

/// CreateListFromArrayLike can pass small lists in scalar slots. Keep the
/// buffer path for protocol observers (notably arguments) so they do not pay
/// for an extra dispatcher and then materialize the same buffer anyway.
fn scalar_apply_calls(module: &mut WatModule) {
    let Some(function) = module.get_function_mut("fs_apply_dispatch") else { return; };
    let mut body = format!(
        "block $buffer
           local.get $size i32.const {WIDTH} i32.gt_u br_if $buffer ",
    );
    for count in 0..=WIDTH {
        body.push_str(&format!("block $apply_{count} "));
    }
    body.push_str("local.get $size br_table ");
    for count in 0..=WIDTH {
        body.push_str(&format!("$apply_{count} "));
    }
    body.push_str("$apply_4 ");
    for count in (0..=WIDTH).rev() {
        body.push_str("end local.get $target local.get $this ");
        for index in 0..WIDTH {
            if index < count {
                body.push_str(&format!("local.get $source i32.const {index} call $fs_apply_get_index "));
            } else {
                body.push_str("ref.null any ");
            }
        }
        body.push_str(&format!("i32.const {count} ref.null any return_call $fs_call_scalar_this "));
    }
    body.push_str("end ");
    function.body.borrow_mut().insert(0, W::Identifier(crate::allocator::flat_body(&body)));
}

/// The scalar call frontend: `call_function` for four argument slots. A
/// callee marked by `call_protocol` that runs in the caller's realm (and
/// strictness, unless it never reads it) is entered directly by a tail call;
/// any other callee gets `fs_call_scalar_explicit`, also by a tail call. One
/// cast tests the callee, and no path keeps a frame of its own.
fn frontend() -> WatFunction {
    frontend_named("fs_call_scalar", true)
}

/// `missing`: whether a missing receiver (null) is the function's own, as in
/// `call_function`; `fs_call_explicit` passes it on (`fs_call_scalar_this`).
fn frontend_named(name: &str, missing: bool) -> WatFunction {
    let mut function = WatFunction::new(name);
    function.add_param("$func", &T::Anyref);
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_param("$meta", &T::Anyref);
    function.add_result(T::Anyref);
    function.add_local_exact("$function", T::r#ref("$Function"));
    function.add_local_exact("$strict", T::I32);
    function.add_local_exact("$code", T::I32);
    let arguments = "local.get $fs_scalar_arg0 local.get $fs_scalar_arg1 \
                     local.get $fs_scalar_arg2 local.get $fs_scalar_arg3 \
                     local.get $fs_scalar_count local.get $meta";
    let missing = if missing {
        "local.get $this\n           ref.is_null"
    } else {
        "i32.const 0"
    };
    let plain = crate::call_protocol::PLAIN;
    // `strict ^ (tag | PLAIN | strictness)` is zero in the bits kept by
    // -224 (the realm tag and the marker) for a marked callee of this realm;
    // its bit 0 then says whether the strictness differs (bits 1..4 are the
    // callee's other flags).
    let mask = !(0xff ^ plain);
    // Bit 6 of `strict` is the callee's own `AGNOSTIC` bit: no other operand
    // of the xor has it.
    let flip_bits = 1 | AGNOSTIC;
    // Small enough for Wasmtime to inline at call sites: sloppy marked
    // callees convert their own receiver (`call_protocol`), and every exit
    // is a tail call.
    function.add_instruction(W::Identifier(format!(
        "block $fs_call_not_function (result anyref)
           local.get $func
           br_on_cast_fail $fs_call_not_function anyref (ref $Function)
           local.set $function
           ;; As call_function and fs_call_explicit compute it: a missing
           ;; receiver, and an arrow's (bit 31), is the function's own.
           {missing}
           local.get $function
           struct.get $Function $builtin
           i32.const 0
           i32.lt_s
           i32.or
           if
             local.get $function
             struct.get $Function $this
             local.set $this
           end
           local.get $function
           struct.get $Function $strict
           global.get $fs_realm_tag
           global.get $global_strict_mode
           i32.or
           i32.const {plain}
           i32.or
           i32.xor
           local.tee $strict
           i32.const {mask}
           i32.and
           if
             local.get $function
             local.get $this
             {arguments}
             return_call $fs_call_scalar_explicit
           end
           ;; Only the strictness differs, and the callee is not agnostic.
           local.get $strict
           i32.const {flip_bits}
           i32.and
           i32.const 1
           i32.eq
           if
             local.get $function
             local.get $this
             {arguments}
             global.get {FLIP}
             return_call_ref {FLIP_TYPE}
           end
           local.get $function
           struct.get $Function $scope
           local.get $this
           {arguments}
           local.get $function
           struct.get $Function $func
           local.tee $code
           global.set {CODE}
           local.get $code
           return_call_indirect {TABLE} (type {SIGNATURE})
         end
         drop
         ;; Cold paths go through references, which Wasmtime cannot inline:
         ;; the throw's allocation would otherwise give the hot path a frame.
         global.get {THROW}
         return_call_ref {THROW_TYPE}
"
    )));
    function
}

/// Small bound calls and constructions concatenate arguments in the scalar ABI.
/// Selected wrappers take their call-depth level in their own entry; each
/// target's frontend owns its execution context. Construction preserves the
/// receiver and substitutes new.target at each bind layer; wider lists retain the original
/// implementation and overflow check.
const BOUND_ENTRY: &str = "fs_scalar_bound_invoke";
const BOUND_FORWARD: &str = "fs_scalar_bound_forward";
const BOUND_COLLECTION: &str = "fs_scalar_collection_bound";
const BOUND_COLLECTION_FORWARD: &str = "fs_scalar_collection_bound_forward";
const BOUND_CONSTRUCT: &str = "fs_scalar_bound_construct";
const BOUND_CONSTRUCT_REF: &str = "$fs_scalar_bound_construct_ref";

/// A selected bound wrapper observes none of the caller's execution context.
/// Keep its call-depth level live across forwarding, as the ordinary protocol
/// does, and let the target's frontend install any context it observes. Shared
/// forwarding keeps allocation and constructor branches out of this wrapper.
fn counted_bound_entry(function: &mut WatFunction, forward: &str) {
    const LEVEL: &str = "$fs_frame_budget";
    function.locals.clear();
    function.locals_counters.clear();
    function.add_local_exact(LEVEL, T::I32);
    let mut body = vec![W::call("$fs_call_enter"), W::local_set(LEVEL)];
    body.extend(function.params.iter().map(|(name, _)| W::local_get(name.as_ref().unwrap())));
    body.extend([W::call(format!("${forward}")), W::local_get(LEVEL), W::call("$fs_call_leave")]);
    function.set_body(body);
}

/// Only no-prefix collection bindings select this entry at bind time. Normal
/// source targets keep their existing scalar forwarding body and its cost.
fn bound_collection_forward(signature: &WatFunction) -> WatFunction {
    let mut f = signature.clone();
    f.name = BOUND_COLLECTION_FORWARD.into();
    f.locals.clear();
    f.locals_counters.clear();
    f.add_local_exact("$bound", T::r#ref("$BoundFunctionRecord"));
    f.add_local_exact("$selector", T::I32);
    let mut body = vec![W::Identifier(crate::allocator::flat_body(
        "block $other
           local.get $meta ref.is_null i32.eqz br_if $other
           local.get $scope struct.get $Scope $entries i32.const 0 array.get $EntriesArray
           ref.cast (ref $BoundFunctionRecord) local.tee $bound
           struct.get $BoundFunctionRecord $bound_function struct.get $Function $source local.tee $selector
           i32.const 3 i32.and local.get $fs_scalar_count i32.ne br_if $other
           local.get $selector i32.const 2 i32.shr_u local.get $bound struct.get $BoundFunctionRecord $target
           local.get $bound struct.get $BoundFunctionRecord $bound_this
           local.get $fs_scalar_arg0 local.get $fs_scalar_arg1 return_call $fs_collection_call_known end"
    ))];
    body.extend(f.params.iter().map(|(name, _)| W::local_get(name.as_ref().unwrap())));
    body.push(W::return_call(format!("${BOUND_FORWARD}")));
    f.set_body(body);
    f
}

fn bound_entry() -> WatFunction {
    let mut function = WatFunction::new(BOUND_FORWARD);
    function.add_param("$scope", &T::r#ref("$Scope"));
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_param("$meta", &T::Anyref);
    function.add_result(T::Anyref);
    function.add_local_exact("$bound", T::r#ref("$BoundFunctionRecord"));
    function.add_local_exact("$bound_args", T::r#ref("$JSArgs"));
    function.add_local_exact("$bound_count", T::I32);
    let mut body = String::from(
        "block $fallback
           local.get $meta ref.is_null i32.eqz
           if
             local.get $scope local.get $this
             local.get $fs_scalar_arg0 local.get $fs_scalar_arg1
             local.get $fs_scalar_arg2 local.get $fs_scalar_arg3
             local.get $fs_scalar_count local.get $meta
             global.get $fs_scalar_bound_construct_ref
             return_call_ref $fs_scalar_signature
           end
           local.get $scope struct.get $Scope $entries
           i32.const 0 array.get $EntriesArray
           ref.cast (ref $BoundFunctionRecord) local.tee $bound
           struct.get $BoundFunctionRecord $bound_arguments local.tee $bound_args
           array.len local.set $bound_count
           local.get $bound_count i32.const 4 i32.gt_u br_if $fallback
           local.get $fs_scalar_count i32.const 4 local.get $bound_count i32.sub
           i32.gt_u br_if $fallback ",
    );
    for i in 0..=WIDTH {
        body.push_str(&format!("block $bound_{i} "));
    }
    body.push_str("local.get $bound_count br_table ");
    for i in 0..=WIDTH {
        body.push_str(&format!("$bound_{i} "));
    }
    body.push_str("$bound_4 ");
    for count in (0..=WIDTH).rev() {
        body.push_str("end ");
        body.push_str("local.get $bound struct.get $BoundFunctionRecord $target ");
        body.push_str("local.get $bound struct.get $BoundFunctionRecord $bound_this ");
        for i in 0..WIDTH {
            if i < count {
                body.push_str(&format!("local.get $bound_args i32.const {i} array.get $JSArgs "));
            } else {
                body.push_str(&format!("local.get {} ", arg(i - count)));
            }
        }
        body.push_str(
            "local.get $bound_count local.get $fs_scalar_count i32.add
             ref.null any return_call $fs_call_scalar_this ",
        );
    }
    body.push_str("end ");
    let mut code = vec![W::Identifier(crate::allocator::flat_body(&body))];
    code.extend(buffer(&mut function));
    code.extend([
        W::local_get("$scope"),
        W::local_get("$this"),
        W::local_get("$fs_scalar_buffer"),
        W::ref_cast(T::r#ref("$JSArgs")),
        W::local_get("$meta"),
        W::return_call("$BoundFunction_invoke"),
    ]);
    function.set_body(code);
    function
}

// Keep allocating constructor metadata behind a reference: inlining it into
// the ordinary entry adds spills even when the metadata is null. Width and
// target guards select scalar forwarding; other constructions keep vectors.
fn bound_construct_entry() -> WatFunction {
    let mut function = WatFunction::new(BOUND_CONSTRUCT);
    function.add_param("$scope", &T::r#ref("$Scope"));
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_param("$meta", &T::Anyref);
    function.add_result(T::Anyref);
    function.add_local_exact("$bound", T::r#ref("$BoundFunctionRecord"));
    function.add_local_exact("$bound_args", T::r#ref("$JSArgs"));
    function.add_local_exact("$bound_count", T::I32);
    function.add_local_exact("$new_target", T::Anyref);
    let mut body = String::from(
        "local.get $scope struct.get $Scope $entries
         i32.const 0 array.get $EntriesArray
         ref.cast (ref $BoundFunctionRecord) local.tee $bound
         struct.get $BoundFunctionRecord $bound_arguments local.tee $bound_args
         array.len local.set $bound_count
         block $fallback
           local.get $bound_count i32.const 4 i32.gt_u br_if $fallback
           local.get $fs_scalar_count i32.const 4 local.get $bound_count i32.sub
           i32.gt_u br_if $fallback
           local.get $bound struct.get $BoundFunctionRecord $target
           struct.get $Function $strict i32.const 32 i32.and i32.eqz br_if $fallback
           local.get $meta call $is_new_target
           if
             local.get $meta ref.cast (ref $FunctionMetadata)
             struct.get $FunctionMetadata $new_target local.set $new_target
             local.get $new_target ref.cast (ref $Function)
             local.get $bound struct.get $BoundFunctionRecord $bound_function ref.eq
             if
               local.get $bound struct.get $BoundFunctionRecord $target local.set $new_target
             end
             local.get $new_target
             local.get $bound struct.get $BoundFunctionRecord $target
             call $fs_create_function_metadata local.set $meta
           else
             local.get $bound struct.get $BoundFunctionRecord $bound_this local.set $this
             ref.null any local.set $meta
           end ",
    );
    for i in 0..=WIDTH {
        body.push_str(&format!("block $bound_{i} "));
    }
    body.push_str("local.get $bound_count br_table ");
    for i in 0..=WIDTH {
        body.push_str(&format!("$bound_{i} "));
    }
    body.push_str("$bound_4 ");
    for count in (0..=WIDTH).rev() {
        body.push_str("end ");
        body.push_str("local.get $bound struct.get $BoundFunctionRecord $target ");
        body.push_str("local.get $this ");
        for i in 0..WIDTH {
            if i < count {
                body.push_str(&format!("local.get $bound_args i32.const {i} array.get $JSArgs "));
            } else {
                body.push_str(&format!("local.get {} ", arg(i - count)));
            }
        }
        body.push_str(
            "local.get $bound_count local.get $fs_scalar_count i32.add
             local.get $meta return_call $fs_call_scalar_this ",
        );
    }
    body.push_str("end ");
    let mut code = vec![W::Identifier(crate::allocator::flat_body(&body))];
    code.extend(buffer(&mut function));
    code.extend([
        W::local_get("$scope"), W::local_get("$this"),
        W::local_get("$fs_scalar_buffer"), W::ref_cast(T::r#ref("$JSArgs")),
        W::local_get("$meta"), W::return_call("$BoundFunction_invoke"),
    ]);
    function.set_body(code);
    function
}

/// `Function.prototype.call`'s scalar entry: `Function_call` (the receiver
/// is the target, the first argument its receiver, the others its
/// arguments) without a `JSArgs` list or the protocol for itself. The target
/// gets the call `fs_call_explicit` would give it, through the frontend.
const CALL_ENTRY: &str = "fs_scalar_function_call";

fn call_entry() -> WatFunction {
    let mut function = WatFunction::new(CALL_ENTRY);
    function.add_param("$scope", &T::r#ref("$Scope"));
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_param("$meta", &T::Anyref);
    function.add_result(T::Anyref);
    // Function_call is a counted call (docs/stack-overflow.md): take its
    // level, as fs_call_explicit would, and give it back on return.
    function.add_local_exact("$fs_call_level", T::I32);
    function.add_instruction(W::Identifier(
        "call $fs_call_enter
         local.set $fs_call_level
         local.get $this
         ref.test (ref $Function)
         i32.eqz
         if
           ;; A reference: inlined, the throw's allocation needs a frame.
           global.get $fs_call_target_not_callable_ref
           return_call_ref $fs_throw_type
         end
         local.get $this
         local.get $fs_scalar_arg0
         local.get $fs_scalar_arg1
         local.get $fs_scalar_arg2
         local.get $fs_scalar_arg3
         ref.null any
         local.get $fs_scalar_count
         i32.const 1
         i32.sub
         i32.const 0
         local.get $fs_scalar_count
         select
         ref.null any
         call $fs_call_scalar_this
         local.get $fs_call_level
         call $fs_call_leave
"
        .into(),
    ));
    function
}

/// The preludes' `invoke(f, receiver, ...args)` (`Function_invoke`), as
/// `fs_scalar_function_call` with the target and its receiver taken from the
/// first two arguments: one counted call, the target's through the frontend.
const INVOKE_ENTRY: &str = "fs_scalar_invoke";

fn invoke_entry() -> WatFunction {
    let mut function = WatFunction::new(INVOKE_ENTRY);
    function.add_param("$scope", &T::r#ref("$Scope"));
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_param("$meta", &T::Anyref);
    function.add_result(T::Anyref);
    function.add_local_exact("$fs_call_level", T::I32);
    function.add_instruction(W::Identifier(
        "call $fs_call_enter
         local.set $fs_call_level
         local.get $fs_scalar_arg0
         ref.test (ref $Function)
         i32.eqz
         if
           global.get $fs_call_target_not_callable_ref
           return_call_ref $fs_throw_type
         end
         local.get $fs_scalar_arg0
         local.get $fs_scalar_arg1
         local.get $fs_scalar_arg2
         local.get $fs_scalar_arg3
         ref.null any
         ref.null any
         local.get $fs_scalar_count
         i32.const 2
         i32.sub
         i32.const 0
         local.get $fs_scalar_count
         i32.const 2
         i32.gt_s
         select
         ref.null any
         call $fs_call_scalar_this
         local.get $fs_call_level
         call $fs_call_leave
"
        .into(),
    ));
    function
}

/// A marked callee (`call_protocol`) whose strictness differs from the
/// caller's: the call with only the strictness switched, and restored on
/// every exit as `fs_call_explicit` restores it.
fn flip() -> WatFunction {
    let mut function = WatFunction::new("fs_call_scalar_flip");
    function.add_param("$function", &T::r#ref("$Function"));
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_param("$meta", &T::Anyref);
    function.add_result(T::Anyref);
    function.add_local_exact("$previous", T::I32);
    function.add_local_exact("$code", T::I32);
    function.add_local_exact("$result", T::Anyref);
    function.add_local_exact("$exception", T::Anyref);
    let strictness = "$global_strict_mode";
    let restore = || vec![W::local_get("$previous"), W::global_set(strictness)];
    let mut call = vec![
        W::local_get("$function"),
        W::struct_get("$Function", "$scope"),
        W::local_get("$this"),
    ];
    call.extend(values());
    call.extend([
        W::local_get(COUNT),
        W::local_get("$meta"),
        W::local_get("$function"),
        W::struct_get("$Function", "$func"),
        W::local_tee("$code"),
        W::global_set(CODE),
        W::local_get("$code"),
        W::CallIndirect {
            table: TABLE.into(),
            signature: SIGNATURE.into(),
        },
        W::local_set("$result"),
    ]);
    // An AST try (raw text may not hold legacy exception instructions): the
    // handlers restore the strictness and rethrow, as fs_call_explicit's do.
    let rethrow = |tag: &str| {
        let mut handler = vec![W::local_set("$exception")];
        handler.extend(restore());
        handler.extend([W::local_get("$exception"), W::throw(tag)]);
        (tag.into(), handler)
    };
    let mut body = vec![
        W::global_get(strictness),
        W::local_set("$previous"),
        W::local_get("$function"),
        W::struct_get("$Function", "$strict"),
        W::i32_const(1),
        W::I32And,
        W::global_set(strictness),
        W::r#try(call, vec![rethrow("$JSException"), rethrow("$GeneratorReturn")], None),
    ];
    body.extend(restore());
    body.push(W::local_get("$result"));
    function.set_body(body);
    function
}

/// The runtime's fixed-arity callback calls (`fs_call_callbackN(callback,
/// this, a1 .. aN)` in vendor/jawsm/src/wasm.rs, made for every element of
/// an Array method) pass their values in the scalar slots instead of
/// allocating an arguments vector.
fn scalar_callback_calls(module: &mut WatModule) -> Result<()> {
    for arity in 2..=WIDTH {
        let Some(function) = module.get_function_mut(&format!("fs_call_callback{arity}")) else {
            continue;
        };
        ensure!(
            function.params.len() == arity + 2
                && function.params.iter().all(|(_, ty)| *ty == T::Anyref)
                && function.results == [T::Anyref],
            "unexpected fs_call_callback{arity} signature"
        );
        let mut body: Vec<W> = function
            .params
            .iter()
            .map(|(name, _)| W::local_get(name.clone().unwrap()))
            .collect();
        body.extend((arity..WIDTH).map(|_| W::ref_null_any()));
        body.extend([
            W::i32_const(arity as i32),
            W::ref_null_any(),
            W::return_call("$fs_call_scalar"),
        ]);
        function.set_body(body);
        function.locals.clear();
        function.locals_counters.clear();
    }
    Ok(())
}

pub(crate) fn detach(body: &[W]) -> Vec<W> {
    use std::{cell::RefCell, rc::Rc};
    let copy =
        |body: &tarnik_ast::InstructionsListWrapped| Rc::new(RefCell::new(detach(&body.borrow())));
    body.iter()
        .map(|instruction| match instruction {
            W::Block {
                label,
                signature,
                instructions,
            } => W::Block {
                label: label.clone(),
                signature: signature.clone(),
                instructions: copy(instructions),
            },
            W::Loop {
                label,
                instructions,
            } => W::Loop {
                label: label.clone(),
                instructions: copy(instructions),
            },
            W::If { then, r#else } => W::If {
                then: copy(then),
                r#else: r#else.as_ref().map(copy),
            },
            W::Try {
                try_block,
                catches,
                catch_all,
            } => W::Try {
                try_block: copy(try_block),
                catches: catches
                    .iter()
                    .map(|(tag, body)| (tag.clone(), copy(body)))
                    .collect(),
                catch_all: catch_all.as_ref().map(copy),
            },
            other => other.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argument_escape_proof_rejects_aliases_writes_raw_code_and_unknown_uses() {
        for body in [
            vec![W::local_get("$args"), W::local_set("$alias")],
            vec![W::local_get("$args"), W::call("$retain")],
            vec![W::local_get("$other"), W::local_set("$args")],
            vec![W::local_get("$other"), W::local_tee("$args")],
            vec![W::Identifier("local.get $args\n".into())],
            vec![
                W::local_get("$args"),
                W::i32_const(4),
                W::call("$get_arguments_element"),
            ],
            vec![
                W::local_get("$args"),
                W::i32_const(-1),
                W::call("$get_arguments_element"),
            ],
        ] {
            let mut module = WatModule::default();
            let mut function = WatFunction::new("probe");
            function.set_body(body);
            module.add_function(function);
            let mut cursor = module.cursor();
            cursor.set_current_function("probe").unwrap();
            assert_eq!(reads(&mut cursor, "$args", false, &mut ArgumentUses::default(), WIDTH), None);
        }
    }

    #[test]
    fn argument_escape_proof_accepts_raw_code_without_the_parameter() {
        let mut module = WatModule::default();
        let mut function = WatFunction::new("probe");
        function.set_body(vec![
            W::local_get("$args"),
            W::i32_const(0),
            W::call("$get_arguments_element"),
            W::Drop,
            W::Identifier("f64.abs f64.const 9223372036854775807 f64.lt call $args_helper\n".into()),
        ]);
        module.add_function(function);
        let mut cursor = module.cursor();
        cursor.set_current_function("probe").unwrap();
        assert_eq!(reads(&mut cursor, "$args", false, &mut ArgumentUses::default(), WIDTH), Some(1));
    }

    #[test]
    fn scalar_and_fallback_calls_preserve_evaluation_receivers_escape_and_extra_arguments() {
        let source = r#"
            function eq(a,b) {if(a!==b)throw new Error('scalar arguments: '+a+' != '+b);}
            var order='', saved;
            function mark(x){order+=x;return x;}
            function four(a,b,c,d){return ''+a+b+c+d;}
            eq(four(1,2,3,4),'1234'); eq(four(1),'1undefinedundefinedundefined');
            eq(four.apply(null,[1,2,3,4,5,6]),'1234');
            eq(four(1,2,3,4,mark('x')),'1234'); eq(order,'x');
            function retain(a){saved=arguments;return a;}
            eq(retain(7,8),7);eq(saved.length,2);saved[0]=9;
            four(1,2,3,4);eq(saved[0],9);eq(saved[1],8);
            function many(a,b,c,d,e,f){return a+f;}
            eq(many(1,2,3,4,5,6),7);eq(many.apply(null,[2,3,4,5,6,7]),9);
            var receiver={value:10,method:function(a){return this.value+a;}};
            eq(receiver.method(3),13);eq(receiver.method.call({value:20},4),24);
            var bound=receiver.method.bind({value:30});eq(bound(5),35);
            var getter={};Object.defineProperty(getter,'method',{get:function(){order+='g';return receiver.method;}});
            getter.value=40;order='';eq(getter.method((mark('a'),2)),42);eq(order,'ga');
            var bad={};order='';try{bad(mark('b'));}catch(e){eq(order,'b');}
            function reentrant(a,b){return a+b;}
            eq(reentrant(mark('c'),reentrant('d','e')),'cde');
            function make(a){return function(b){return a+b;};}var closure=make(8);
            for(var i=0;i<1000;i++)four({value:i},i,'a','b');
            eq(closure(9),17);
            function C(a,b){this.value=a+b;}var instance=new C(3,4);eq(instance.value,7);
            function caught(a){try{if(a)throw a;return 'zero';}catch(e){return e;}}
            eq(caught(12),12);eq(caught(0),'zero');
            eq(Array.isArray([]),true);eq(Array.isArray(),false);
            eq(String.fromCharCode(65,66,67,68,69),'ABCDE');
            console.log('scalar calls ok');
        "#;
        for optimize_call_arguments in [false, true] {
            let artifact = crate::compile_javascript_with_options(
                source,
                crate::JavascriptOptions {
                    optimize_call_arguments,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                crate::run_program(
                    &artifact.wasm,
                    crate::RunOptions {
                        initial_heap_bytes: Some(256 * 1024),
                        ..Default::default()
                    }
                )
                .unwrap_or_else(|error| panic!("scalar={optimize_call_arguments}: {error:#}")),
                "scalar calls ok\n"
            );
            assert_eq!(
                artifact.wat.contains(";; JS scalar argument ABI:"),
                optimize_call_arguments
            );
        }
    }

    #[test]
    fn ordinary_small_dynamic_calls_eliminate_per_call_argument_allocations() {
        // The callee has a loop so that guarded leaf inlining leaves the call
        // in place; inlined, neither configuration allocates for it.
        let source = r#"
            function scalarArgumentIdentity(value){for(var once=0;once<1;once++);return value;}
            function scalarArgumentAllocationRun(){
                var value=0;for(var i=0;i<1000;i++)value=scalarArgumentIdentity(42);return value;
            }
        "#;
        let mut counts = Vec::new();
        for optimize_call_arguments in [false, true] {
            let mut artifact = crate::compile_javascript_with_options(
                source,
                crate::JavascriptOptions {
                    optimize_call_arguments,
                    ..Default::default()
                },
            )
            .unwrap();
            artifact.wat.insert_str(
                artifact.wat.rfind(')').unwrap(),
                r#"
                (func (export "exercise")
                    global.get $global_scope ref.as_non_null ref.null any
                    call $create_arguments_0 ref.null any
                    call $scalarArgumentAllocationRun-1 drop)
            "#,
            );
            let engine = crate::host::engine(false).unwrap();
            let module = wasmtime::Module::new(
                &engine,
                crate::benchmark::instrument_allocations(&artifact.wat),
            )
            .unwrap();
            let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
            store.gc(None).unwrap();
            let counter = instance
                .get_global(&mut store, "ferroscript.allocations")
                .unwrap();
            let before = counter.get(&mut store).i64().unwrap();
            instance
                .get_typed_func::<(), ()>(&mut store, "exercise")
                .unwrap()
                .call(&mut store, ())
                .unwrap();
            counts.push(counter.get(&mut store).i64().unwrap() - before);
        }
        assert!(
            counts[0] - counts[1] >= 1000,
            "allocation counts: {counts:?}"
        );
    }
}
