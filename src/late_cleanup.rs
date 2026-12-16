//! Remove work every function carried whether or not it needed it, after
//! every pass that reads it.
//!
//! - The prologue computes `new.target` from the call metadata into
//!   `$new_target`. When nothing reads that local, the computation is dead,
//!   but Cranelift keeps it: the guarded `ref.cast` can trap as far as it
//!   knows, about 130 bytes of machine code per function.
//! - Lowering and the transformations place calls to empty marker functions
//!   ([`MARKERS`]) that later passes look for. A whole module's calls to them
//!   are inlined away by Wasmtime; a unit imports them, so every call is a
//!   real call into the runtime (in YouTube's player, 15,700 sites, one per
//!   function invocation).
//! - A scalar call passes four argument slots, the argument count and the
//!   call metadata (`fs_call_scalar`); most pass fewer arguments and no
//!   metadata, padding with constants that each cost a move or a stack
//!   store at every site. `fs_call_scalarN` takes the function, the receiver
//!   and N arguments and tail-calls `fs_call_scalar`; Wasmtime inlines it in
//!   a whole module, so only the constants move.
//! - Creating a function is `new_function` with a null receiver followed by
//!   `fs_function_with_site` with two constants; `fs_new_function_at` does
//!   both (one call into the runtime per function created, 15,700 sites in
//!   base.js).
//! - Lowering and the runtime DSL cast nullable locals and globals to their
//!   own non-null type (`ref.cast (ref $T)` of a `(ref null $T)`), which
//!   Wasmtime compiles as a full type check; `ref.as_non_null` is the null
//!   test it needs (one byte instead of three or four). A cast to a type the
//!   operand already has is dropped.
//! - A comparison's result is an i31 boolean that a branch converts back
//!   with `cast_ref_to_i32_bool`, a call; for a comparison the conversion
//!   is `i31.get_u`, and for an i32 boolean boxed by `ref.i31` nothing.
use anyhow::{Result, ensure};
use tarnik_ast::{InstructionsList, Nullable, WasmType, WatFunction, WatInstruction as W, WatModule};

/// Empty runtime functions that only mark a position for a pass.
pub(crate) const MARKERS: [&str; 4] = [
    "$arguments_declared",
    "$async_function_start",
    "$fs_body_variable_scope",
    "$fs_script_lexicals_instantiated",
];

#[derive(Debug, Default)]
pub(crate) struct Stats {
    pub new_target: usize,
    pub markers: usize,
    pub scalar_calls: usize,
    pub function_creations: usize,
    pub casts_to_null_tests: usize,
    pub casts_removed: usize,
    pub boolean_tests: usize,
    /// Locals tested once before a loop, and the helper calls that then
    /// take an unboxed arm (loop_invariants.rs).
    pub invariant_locals: usize,
    pub invariant_sites: usize,
    pub receiver_reads: usize,
}

const FUNCTION_AT: &str = "fs_new_function_at";

/// Initialize source metadata before allocation. Updating the three fields
/// after `new_function` keeps the allocation live across the realm branch and
/// repeats the builtin/strict/source stores. Match the ordinary field order;
/// a different Function layout keeps the composed fallback. Use the
/// shared type, since a unit sees the runtime constructor without its body and
/// must generate an identical helper for manifest matching.
fn function_at_body(module: &WatModule) -> Option<Vec<W>> {
    let WasmType::Struct(fields) = module.get_type_by_name("$Function")? else { return None; };
    let expected = ["scope", "func", "this", "home_object", "properties", "own_prototype", "builtin", "strict", "source"];
    if fields.iter().map(|field| field.name.as_deref()).ne(expected.map(Some)) { return None; }
    Some(vec![W::Identifier(crate::allocator::flat_body(
        "local.get $strict i32.const 512 i32.and i32.const 19 i32.shl i32.const 32 i32.or local.set $builtin
         local.get $strict i32.const 255 i32.and i32.const 16 i32.or local.set $strict
         global.get $fs_realm_count
         if
           local.get $strict global.get $fs_realm_tag i32.or local.set $strict
         end
         local.get $scope local.get $code
         ref.null any ref.null any ref.null any
         global.get $global_function_prototype
         local.get $builtin local.get $strict local.get $site
         struct.new $Function",
    ))])
}

/// `fs_new_function_at(scope, code, strict, site)`: `new_function(scope,
/// code, null)`, then `fs_function_with_site(function, strict, site)`, with
/// `new_function`'s own parameter types (a code index or a function
/// reference, as function table lowering left them).
fn install_function_at(module: &mut WatModule) -> bool {
    let (Some(create), Some(site)) = (module.get_function("new_function"), module.get_function("fs_function_with_site")) else {
        return false;
    };
    let [(_, scope), (_, code), (_, WasmType::Anyref)] = create.params.as_slice() else {
        return false;
    };
    if site.params.len() != 3 || site.params[1].1 != WasmType::I32 || site.params[2].1 != WasmType::I32 {
        return false;
    }
    let fused = function_at_body(module);
    let (scope, code, result) = (scope.clone(), code.clone(), site.results.clone());
    if module.get_function(FUNCTION_AT).is_none() {
        let mut function = WatFunction::new(FUNCTION_AT);
        function.add_param("$scope", &scope);
        function.add_param("$code", &code);
        function.add_param("$strict", &WasmType::I32);
        function.add_param("$site", &WasmType::I32);
        function.set_results(result);
        if fused.is_some() {
            function.add_local_exact("$builtin", WasmType::I32);
        }
        function.set_body(fused.unwrap_or_else(|| vec![
            W::local_get("$scope"),
            W::local_get("$code"),
            W::RefNull(WasmType::Anyref),
            W::call("$new_function"),
            W::local_get("$strict"),
            W::local_get("$site"),
            W::return_call("$fs_function_with_site"),
        ]));
        module.add_function(function);
    }
    true
}

/// `ref.null any; call $new_function; i32.const s; i32.const t; call
/// $fs_function_with_site` becomes `i32.const s; i32.const t; call
/// $fs_new_function_at`.
#[cfg(test)]
fn use_function_at(list: &mut InstructionsList) -> usize {
    let mut rewritten = 0;
    let mut out = Vec::with_capacity(list.len());
    for instruction in std::mem::take(list) {
        if matches!(&instruction, W::Call(name) if name == "$fs_function_with_site") {
            if let [.., W::RefNull(WasmType::Anyref), W::Call(create), W::I32Const(_), W::I32Const(_)] = out.as_slice() {
                if create == "$new_function" {
                    let at = out.len() - 4;
                    out.drain(at..at + 2);
                    out.push(W::call(format!("${FUNCTION_AT}")));
                    rewritten += 1;
                    continue;
                }
            }
        }
        for_each_list(&instruction, |nested| rewritten += use_function_at(nested));
        out.push(instruction);
    }
    *list = out;
    rewritten
}

/// The arities with a padded scalar call entry.
const SCALAR_ARITIES: std::ops::RangeInclusive<i32> = 0..=4;

fn scalar_call_name(arity: i32, split: bool) -> String {
    let suffix = if split { "_split" } else { "" };
    format!("fs_call_scalar{arity}{suffix}")
}

/// `fs_call_scalarN(func, this, a0 .. aN-1)`: `fs_call_scalar` with the
/// remaining argument slots and the metadata null.
fn scalar_call_entry(arity: i32, split: bool, wasm: bool) -> WatFunction {
    let mut function = WatFunction::new(scalar_call_name(arity, split));
    function.add_param("$func", &WasmType::Anyref);
    function.add_param("$this", &WasmType::Anyref);
    let mut body = vec![W::local_get("$func"), W::local_get("$this")];
    for index in 0..arity {
        let name = format!("$a{index}");
        function.add_param(&name, &WasmType::Anyref);
        body.push(W::local_get(name));
    }
    body.extend((arity..4).map(|_| W::RefNull(WasmType::Anyref)));
    body.extend([W::I32Const(arity), W::RefNull(WasmType::Anyref), W::return_call(if split { crate::numeric_returns::CALL } else { "$fs_call_scalar" })]);
    if split { function.add_result(WasmType::F64); }
    function.add_result(WasmType::Anyref);
    if arity==2 && split && wasm {
        function.add_local_exact("$native",WasmType::ref_null("$Function"));
        function.add_local_exact("$wasm_frame",WasmType::I32);
        body.insert(0,W::Identifier(crate::allocator::flat_body(
            "local.get $func ref.test (ref $Function) if
               local.get $func ref.cast (ref $Function) local.tee $native struct.get $Function $source i32.const -524288 i32.ge_u if
               local.get $native ref.as_non_null struct.get $Function $source i32.const 7 i32.and i32.eqz
               local.get $native ref.as_non_null struct.get $Function $strict i32.const 16 i32.and i32.eqz i32.and
               local.get $native ref.as_non_null struct.get $Function $strict global.get $fs_realm_tag i32.xor i32.const -256 i32.and i32.eqz i32.and
               local.get $a0 call $fs_is_small_integer i32.and local.get $a1 call $fs_is_small_integer i32.and
               if
                 call $fs_call_enter local.set $wasm_frame
                 local.get $native ref.as_non_null struct.get $Function $scope struct.get $Scope $size
                 local.get $a0 call $fs_small_integer_value local.get $a1 call $fs_small_integer_value i64.extend_i32_s
                 i32.const 0 local.get $native ref.as_non_null struct.get $Function $source i32.sub i32.const 3 i32.shr_u i32.const 1 i32.sub
                 call_indirect $fs_external_table (type $ExternalStore) global.get $fs_typed_result_number
                 local.get $wasm_frame call $fs_call_leave ref.null any return
               end
             end end")));
    }
    if arity==1 && split && wasm {
        function.add_local_exact("$native",WasmType::ref_null("$Function"));
        function.add_local_exact("$wasm_frame",WasmType::I32);
        function.add_local_exact("$wasm_small",WasmType::I32);
        body.insert(0,W::Identifier(crate::allocator::flat_body(
            "local.get $func ref.test (ref $Function) if
               local.get $func ref.cast (ref $Function) local.tee $native struct.get $Function $source i32.const -524288 i32.ge_u if
               local.get $native ref.as_non_null struct.get $Function $source i32.const 7 i32.and i32.const 1 i32.eq
               local.get $native ref.as_non_null struct.get $Function $strict i32.const 16 i32.and i32.eqz i32.and
               local.get $native ref.as_non_null struct.get $Function $strict global.get $fs_realm_tag i32.xor i32.const -256 i32.and i32.eqz i32.and
               local.get $a0 call $fs_is_small_integer local.tee $wasm_small local.get $a0 ref.test (ref $Number) i32.or i32.and
               if
                 call $fs_call_enter local.set $wasm_frame
                 local.get $native ref.as_non_null struct.get $Function $scope struct.get $Scope $size i32.const 0
                 local.get $wasm_small if (result f64) local.get $a0 call $fs_small_integer_value f64.convert_i32_s else local.get $a0 ref.cast (ref $Number) struct.get $Number $value end i64.reinterpret_f64
                 i32.const 0 local.get $native ref.as_non_null struct.get $Function $source i32.const -8 i32.and i32.sub i32.const 3 i32.shr_u i32.const 1 i32.sub
                 call_indirect $fs_external_table (type $ExternalStore) global.get $fs_typed_result_number
                 local.get $wasm_frame call $fs_call_leave ref.null any return
               end end end")));
    }
    function.set_body(body);
    function
}

/// The scalar call entries, for a module with the scalar call ABI. A unit
/// defines the runtime's identical ones, which it then imports instead.
fn install_scalar_call_entries(module: &mut WatModule) -> (bool, bool) {
    let Some(call) = module.get_function("fs_call_scalar") else {
        return (false, false);
    };
    // The ABI this rewrite assumes: function, receiver, four slots, count, metadata.
    let expected = [
        WasmType::Anyref,
        WasmType::Anyref,
        WasmType::Anyref,
        WasmType::Anyref,
        WasmType::Anyref,
        WasmType::Anyref,
        WasmType::I32,
        WasmType::Anyref,
    ];
    if call.params.iter().map(|(_, ty)| ty).ne(expected.iter()) || call.results != [WasmType::Anyref] {
        return (false, false);
    }
    let split = module.get_function(crate::numeric_returns::CALL.trim_start_matches('$'))
        .is_some_and(|call| call.params.iter().map(|(_, ty)| ty).eq(expected.iter())
            && call.results == [WasmType::F64, WasmType::Anyref]);
    for split_entry in [false, true] {
        if split_entry && !split { continue; }
        for arity in SCALAR_ARITIES {
            if module.get_function(&scalar_call_name(arity, split_entry)).is_none() {
                module.add_function(scalar_call_entry(arity, split_entry, module.globals.contains_key("$fs_web_lazy_configured")));
            }
        }
    }
    (true, split)
}

/// Replace the padding before `call $fs_call_scalar` with a call of the
/// entry for the arity: `(4 - N)` null slots, `i32.const N` and a null
/// metadata.
#[cfg(test)]
fn use_scalar_call_entries(list: &mut InstructionsList) -> usize {
    let mut rewritten = 0;
    let mut out = Vec::with_capacity(list.len());
    for instruction in std::mem::take(list) {
        let is_call = matches!(&instruction, W::Call(name) if name == "$fs_call_scalar");
        let arity = is_call.then(|| padded_arity(&out)).flatten();
        if let Some(arity) = arity {
            out.truncate(out.len() - (4 - arity as usize) - 2);
            out.push(W::call(format!("${}", scalar_call_name(arity, false))));
            rewritten += 1;
            continue;
        }
        for_each_list(&instruction, |nested| rewritten += use_scalar_call_entries(nested));
        out.push(instruction);
    }
    *list = out;
    rewritten
}

fn padded_arity(before: &[W]) -> Option<i32> {
    let [.., W::I32Const(count), W::RefNull(WasmType::Anyref)] = before else {
        return None;
    };
    let arity = *count;
    if !SCALAR_ARITIES.contains(&arity) {
        return None;
    }
    let padding = (4 - arity) as usize;
    let end = before.len() - 2;
    let start = end.checked_sub(padding)?;
    before[start..end]
        .iter()
        .all(|instruction| *instruction == W::RefNull(WasmType::Anyref))
        .then_some(arity)
}

const TRUTHINESS: &str = "$cast_ref_to_i32_bool";

/// The comparison functions, whose results are the i31 booleans 0 and 1
/// (never null, which `i31.get_u` would trap on), and their negations.
pub(crate) fn comparison(name: &str) -> Option<Option<&'static str>> {
    // A unit's own copy of a helper (numeric_locals::localize).
    let local = name.strip_prefix("$fs_local_").map(|rest| format!("${rest}"));
    let name = local.as_deref().unwrap_or(name);
    // A comparison's pair helper (src/addition_pairs.rs, `$fs_pair_{op}_{inputs}_value`,
    // such as `i < v.length` with a split length) returns that comparison's
    // i31 boolean: its fast path `ref.i31` of an f64 comparison, otherwise
    // the comparison function's result.
    if let Some(rest) = name.strip_prefix("$fs_pair_") {
        let operation = rest.strip_suffix("_value").and_then(|rest| rest.rsplit_once('_')).map(|(operation, _)| operation);
        return matches!(
            operation,
            Some("strict_equal" | "loose_equal" | "strict_not_equal" | "loose_not_equal" | "less_than"
                | "less_than_or_equal" | "greater_than" | "greater_than_or_equal")
        )
        .then_some(None);
    }
    // A value-kind strict equality (`numeric_locals::value_kind_sites`).
    if crate::numeric_locals::is_value_equal(name) {
        return Some(None);
    }
    let base = name.strip_prefix("$fs_unboxed_").and_then(|rest| rest.rsplit_once('_')).map_or(name, |(op, _)| op);
    let base = base.strip_prefix('$').unwrap_or(base);
    Some(match base {
        "strict_equal" | "loose_equal" | "less_than" | "less_than_or_equal" | "greater_than"
        | "greater_than_or_equal" => None,
        // `"key" in object` (oxc's literal-key form and its site variant)
        // returns new_boolean's i31 0 or 1.
        "fs_query_in" | "fs_query_in_at" => None,
        // Not inverted helpers: their generated bodies compare directly.
        "strict_not_equal" if !name.starts_with("$fs_unboxed_") => Some(if local.is_some() {
            "$fs_local_strict_equal"
        } else { "$strict_equal" }),
        "loose_not_equal" if !name.starts_with("$fs_unboxed_") => Some("$loose_equal"),
        "strict_not_equal" | "loose_not_equal" => None,
        _ => return None,
    })
}

/// Whether `w` leaves an i32 that is 0 or 1.
fn boolean_i32(w: &W) -> bool {
    match w {
        W::I32Eqz | W::I32Eq | W::I32Ne | W::RefEq | W::RefTest(_) => true,
        // Unboxed comparisons (src/numeric_locals.rs): `f64.lt ref.i31`
        // feeding a branch.
        W::F64Eq | W::F64Ne | W::F64Lt | W::F64Le | W::F64Gt | W::F64Ge => true,
        W::I32LtS | W::I32LtU | W::I32LeS | W::I32LeU | W::I32GtS | W::I32GtU | W::I32GeS | W::I32GeU => true,
        W::I64Eqz | W::I64Eq | W::I64Ne => true,
        W::Call(name) => matches!(name.as_str().trim_start_matches('$').strip_prefix("fs_local_")
            .unwrap_or_else(|| name.trim_start_matches('$')),
            "fs_typeof_is" | "fs_equal_literal" | "fs_is_immediate" | "fs_loose_nullish"
            | "is_string" | "cast_ref_to_i32_bool" | "is_boolean" | "fs_typeof_named_function"
            | "fs_typeof_named_function_at" | "fs_typeof_is_function" | "fs_typeof_is_object"
            | "fs_typeof_is_undefined" | "fs_loose_equal_literal")
            || crate::numeric_locals::is_value_truthy(name),
        _ => false,
    }
}

/// Locals whose every write is a canonical JS Boolean. Copies stay general:
/// their source could still hold its default null on an uninitialized path.
/// `boolean_tests_assigned` separately proves initialization
/// at each read; no initialization facts escape a nested control-flow list.
fn boolean_locals(function: &WatFunction) -> crate::name_collections::NameSet {
    use crate::name_collections::NameSet;
    fn scan(list: &[W], bad: &mut NameSet) -> bool {
        let mut opaque = false;
        for (index, instruction) in list.iter().enumerate() {
            opaque |= matches!(instruction, W::Identifier(_));
            if let W::LocalSet(name) | W::LocalTee(name) = instruction {
                let value = index.checked_sub(1).and_then(|at| list.get(at));
                let boolean = match value {
                    Some(W::Call(name)) => comparison(name).is_some()
                        || matches!(name.as_str(), "$ToBoolean" | "$logical_not"),
                    Some(W::RefI31) => index >= 2 && boolean_i32(&list[index - 2]),
                    _ => false,
                };
                if !boolean { bad.insert(name.clone()); }
            }
            for_each_list(instruction, |child| opaque |= scan(child, bad));
        }
        opaque
    }
    let mut candidates: NameSet = function.locals.keys().cloned().collect();
    let mut bad = NameSet::default();
    if scan(&function.body.borrow(), &mut bad) { return NameSet::default(); }
    candidates.retain(|name| !bad.contains(name));
    candidates
}

/// `cast_ref_to_i32_bool` of a comparison becomes `i31.get_u` (a negated
/// one, the comparison and `i32.eqz`), and of `ref.i31` of an i32 boolean
/// nothing.
#[cfg(test)]
fn boolean_tests(list: &mut InstructionsList) -> usize {
    boolean_tests_assigned(list, &Default::default(), Default::default(), true)
}

fn boolean_tests_assigned(
    list: &mut InstructionsList,
    booleans: &crate::name_collections::NameSet,
    mut assigned: crate::name_collections::NameSet,
    within: bool,
) -> usize {
    let mut count = 0;
    let mut output: InstructionsList = Vec::with_capacity(list.len());
    for instruction in std::mem::take(list) {
        let nested = within || matches!(&instruction, W::Loop { .. });
        for_each_list(&instruction, |child| {
            count += boolean_tests_assigned(child, booleans, assigned.clone(), nested);
        });
        if let W::LocalSet(name) | W::LocalTee(name) = &instruction {
            if booleans.contains(name) { assigned.insert(name.clone()); }
        }
        // An unconditional exit cannot establish initialization for a later
        // instruction in this list, even when that instruction is unreachable.
        if matches!(&instruction, W::Br(_) | W::Return | W::Throw(_) | W::ReturnCall(_)) {
            assigned.clear();
        }
        if matches!(&instruction, W::Call(name) if matches!(name.as_str(), "$logical_not" | "$fs_local_logical_not")) {
            match output.last() {
                Some(W::Call(name)) if matches!(name.as_str(), "$logical_not" | "$fs_local_logical_not") => {
                    output.pop();
                    let helper = if matches!(&instruction, W::Call(name) if name == "$fs_local_logical_not") {
                        "$fs_local_cast_ref_to_i32_bool"
                    } else { "$cast_ref_to_i32_bool" };
                    output.extend([W::call(helper), W::ref_i31()]);
                    count += 1;
                    continue;
                }
                Some(W::Call(name)) if matches!(name.as_str(), "$ToBoolean" | "$fs_local_ToBoolean") => {
                    *output.last_mut().unwrap() = instruction;
                    count += 1;
                    continue;
                }
                Some(W::Call(name)) if comparison(name).is_some() => {
                    output.extend([W::I31GetU, W::I32Eqz, W::ref_i31()]);
                    count += 1;
                    continue;
                }
                _ => {}
            }
        }
        if matches!(&instruction, W::Call(name) if name == TRUTHINESS || name == "$fs_local_cast_ref_to_i32_bool") {
            // ToBoolean and logical_not already return canonical booleans.
            // Branches can consume the original value's truthiness directly,
            // with the parity of any number of ! wrappers. No coercion runs
            // user code, and no input expression is evaluated twice.
            let mut negate = false;
            while let Some(W::Call(name)) = output.last() {
                match name.as_str() {
                    "$logical_not" | "$fs_local_logical_not" => negate = !negate,
                    "$ToBoolean" | "$fs_local_ToBoolean" => {}
                    _ => break,
                }
                output.pop();
                count += 1;
            }
            match output.as_slice() {
                [.., W::LocalGet(name) | W::LocalTee(name)]
                    if within && booleans.contains(name) && assigned.contains(name) =>
                {
                    output.push(W::ref_cast(WasmType::r#ref("i31")));
                    output.push(W::I31GetU);
                    count += 1;
                }
                [.., W::Call(name)] if comparison(name).is_some() => {
                    if let Some(Some(positive)) = comparison(name) {
                        *output.last_mut().unwrap() = W::call(positive);
                        negate = !negate;
                    }
                    output.push(W::I31GetU);
                    count += 1;
                }
                [.., boolean, W::RefI31] if boolean_i32(boolean) => {
                    output.pop();
                    count += 1;
                }
                _ => output.push(instruction),
            }
            if negate { output.push(W::I32Eqz); }
            continue;
        }
        // Strict tests of the three JS immediates need just reference
        // equality when the operand is already proven an i31/eqref. An
        // arbitrary anyref is not an eqref (internalized host references are
        // possible), so unknown operands retain the general helper.
        if matches!(&instruction, W::Call(name) if name == "$fs_is_immediate")
            && matches!(output.last(), Some(W::I32Const(0..=2)))
            && output.get(output.len().wrapping_sub(2)).is_some_and(|value| match value {
                W::RefI31 => true,
                W::Call(name) => matches!(name.as_str(), "$ToBoolean" | "$logical_not") || comparison(name).is_some(),
                _ => false,
            })
        {
            output.extend([W::RefI31, W::RefEq]);
            count += 1;
            continue;
        }
        output.push(instruction);
    }
    *list = output;
    count
}

/// The two call-pattern rewrites have disjoint terminal calls. Visit each
/// child once and reuse one output vector instead of rebuilding every list
/// separately for each pattern.
fn cleanup_calls(list: &mut InstructionsList, scalar: bool, split: bool, function_at: bool) -> (usize, usize) {
    let mut counts = (0,0);
    let mut output = Vec::with_capacity(list.len());
    for instruction in std::mem::take(list) {
        // The runtime implements !== as === followed by boolean negation.
        // Keeping the negation here also shares one comparison import.
        if matches!(&instruction, W::Call(name) if name == "$strict_not_equal") {
            output.extend([W::call("$strict_equal"), W::I31GetU, W::I32Eqz, W::ref_i31()]);
            continue;
        }
        let split_call = matches!(&instruction, W::Call(name) if name == crate::numeric_returns::CALL);
        if (scalar && matches!(&instruction, W::Call(name) if name == "$fs_call_scalar"))
            || (split && split_call) {
            if let Some(arity) = padded_arity(&output) {
                output.truncate(output.len() - (4 - arity as usize) - 2);
                output.push(W::call(format!("${}", scalar_call_name(arity, split_call)))); counts.0 += 1; continue;
            }
        }
        if function_at && matches!(&instruction, W::Call(name) if name == "$fs_function_with_site") {
            if let [.., W::RefNull(WasmType::Anyref), W::Call(create), W::I32Const(_), site] = output.as_slice()
                && crate::call_protocol::address(site) {
                if create == "$new_function" {
                    let at=output.len()-4; output.drain(at..at+2);
                    output.push(W::call(format!("${FUNCTION_AT}"))); counts.1 += 1; continue;
                }
            }
        }
        for_each_list(&instruction, |child| { let nested=cleanup_calls(child,scalar,split,function_at); counts.0+=nested.0; counts.1+=nested.1; });
        output.push(instruction);
    }
    *list=output; counts
}

/// The runtime's markers must stay empty for units to drop their calls.
pub(crate) fn check_markers(module: &WatModule) -> Result<()> {
    for name in MARKERS {
        if let Some(function) = module.get_function(&name[1..]) {
            ensure!(
                function.params.is_empty() && function.results.is_empty() && function.body.borrow().is_empty(),
                "marker {name} is not an empty function"
            );
        }
    }
    Ok(())
}

/// Called after truthiness cleanup, when a direct test is a canonical
/// comparison followed by i31.get_u and a (possibly negated) branch.
fn branch_comparisons(list: &mut Vec<W>, used: &mut std::collections::BTreeSet<String>) {
    let mut fused = false;
    let mut at = 0;
    while at < list.len() {
        for_each_list(&list[at], |child| branch_comparisons(child, used));
        if matches!(list[at], W::I31GetU) && at > 0 {
            let branch = at + 1 + usize::from(matches!(list.get(at + 1), Some(W::I32Eqz)));
            if matches!(list.get(branch), Some(W::BrIf(_) | W::If { .. }))
                && let W::Call(name) = &list[at - 1]
                && (matches!(name.as_str(), "$fs_local_strict_equal" | "$less_than" | "$less_than_or_equal"
                    | "$greater_than" | "$greater_than_or_equal")
                    || ((name.starts_with("$fs_local_fs_unboxed_") || name.starts_with("$fs_local_fs_pair_"))
                        && comparison(name).is_some()))
            {
                used.insert(name.to_string());
                list[at - 1] = W::call(format!("$fs_branch_{}", &name[1..]));
                list[at] = W::Nop;
                fused = true;
            }
        }
        at += 1;
    }
    if fused { list.retain(|w| !matches!(w, W::Nop)); }
}

/// Localized numeric/predicate helpers start out as private direct calls.
/// Once every caller consumes the raw result, discard the boxed copy.
fn keep_referenced(list: &[W], dead: &mut std::collections::BTreeSet<String>) {
    for instruction in list {
        match instruction {
            W::Call(n) | W::ReturnCall(n) | W::RefFunc(n) => { dead.remove(n.as_str()); }
            W::Identifier(text) if text.contains("$fs_local_") => {
                for word in text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')')) {
                    dead.remove(word);
                }
            }
            _ => {}
        }
        if dead.is_empty() { return; }
        for_each_list(instruction, |nested| keep_referenced(nested, dead));
    }
}

pub(crate) fn run(module: &mut WatModule) -> Result<Stats> {
    let mut stats = Stats::default();
    crate::construction::outline_constructor_guard(module);
    crate::class_self::run(module);
    // A unit sees the runtime's functions without bodies; a whole module
    // has them, and keeps a marker that is not empty.
    let removable: Vec<&str> = MARKERS
        .into_iter()
        .filter(|name| {
            module.is_frozen(&name[1..])
                || module.get_function(&name[1..]).is_none_or(|function| {
                    function.params.is_empty() && function.results.is_empty() && function.body.borrow().is_empty()
                })
        })
        .collect();
    let scalar_entries = install_scalar_call_entries(module);
    let function_at = install_function_at(module);
    // Moved out while the functions are borrowed mutably; nothing below
    // changes a global or a type.
    let linked_predicates = module.get_function("fs_local_cast_ref_to_i32_bool").is_some()
        || module.own_function_values().any(|f| f.name.starts_with("fs_local_fs_") || f.name == "fs_local_strict_equal");
    let mut branches = std::collections::BTreeSet::new();
    let globals = std::mem::take(&mut module.globals);
    let types = std::mem::take(&mut module.types);
    let named = NamedTypes { types: &types, index: Default::default() };
    // A unit sees the runtime's functions without bodies and keeps its own
    // copy of the test; a whole module has one for everything.
    let linked = module.is_frozen("new_number");
    let invariant_test = if linked {
        crate::loop_invariants::UNIT_TEST
    } else {
        crate::loop_invariants::MODULE_TEST
    };
    for function in module.functions_mut() {
        let casts = narrow_casts(
            &mut function.body.borrow_mut(),
            &Operands { function_params: &function.params, locals: &function.locals, globals: &globals, types: &named },
        );
        stats.casts_to_null_tests += casts.0;
        stats.casts_removed += casts.1;
        stats.markers += remove_markers(&mut function.body.borrow_mut(), &removable);
        if remove_unused_new_target(function) {
            stats.new_target += 1;
        }
        let booleans = boolean_locals(function);
        // In a function containing loops, do not change a cold outer guard's
        // register allocation throughout its hot loops. Its repeated Boolean
        // reads still specialize inside the loops. Loop-free functions keep
        // the optimization throughout.
        let within = !crate::type_hints::contains_loop(&function.body.borrow());
        stats.boolean_tests += boolean_tests_assigned(&mut function.body.borrow_mut(), &booleans, Default::default(), within);
        // After the Boolean tests: a comparison's `i31.get_u` is in place.
        // Run loop-invariant unboxed specialization before `branch_comparisons`
        // renames comparison helpers to `$fs_branch_*`.
        let invariants = crate::loop_invariants::run(function, invariant_test);
        stats.invariant_locals += invariants.locals;
        stats.invariant_sites += invariants.sites;
        if linked { stats.receiver_reads += crate::object_cse::run(function); }
        if linked_predicates { branch_comparisons(&mut function.body.borrow_mut(), &mut branches); }
        let calls=cleanup_calls(&mut function.body.borrow_mut(), scalar_entries.0 && !function.name.starts_with("fs_call_scalar"), scalar_entries.1 && !function.name.starts_with("fs_call_scalar"), function_at && function.name != FUNCTION_AT);
        stats.scalar_calls += calls.0;
        stats.function_creations += calls.1;
    }
    let mut dead = branches.iter().filter(|n| n.starts_with("$fs_local_")).cloned()
        .collect::<std::collections::BTreeSet<_>>();
    // The truthiness pass may have removed the last call to this local
    // helper when it converted a comparison's result into a branch.
    if module.get_function("fs_local_cast_ref_to_i32_bool").is_some() {
        dead.insert("$fs_local_cast_ref_to_i32_bool".to_owned());
    }
    for original in branches {
        let helper = crate::equality::branch_helper(module, &original)
            .ok_or_else(|| anyhow::anyhow!("missing comparison body for {original}"))?;
        module.add_function(helper);
    }
    if !dead.is_empty() && module.is_frozen("new_number") {
        for f in module.own_function_values() {
            keep_referenced(&f.body.borrow(), &mut dead);
            if dead.is_empty() { break; }
        }
        for (_, _, name) in &module.exports { dead.remove(name.as_str()); }
        for table in module.function_tables.values() {
            for name in &table.functions { dead.remove(name.as_str()); }
        }
        if !dead.is_empty() {
            let dead: std::collections::BTreeSet<_> = dead.iter().map(|n| &n[1..]).collect();
            module.retain_defined_functions(|f| !dead.contains(f.name.as_str()));
        }
    }
    module.globals = globals;
    module.types = types;
    if stats.invariant_locals != 0 && module.get_function(invariant_test.trim_start_matches('$')).is_none() {
        module.add_function(crate::loop_invariants::number_test(invariant_test));
    }
    crate::element_reads::localize_stores(module);
    Ok(stats)
}

/// Where the type of a cast's operand can be read.
struct Operands<'f, 't> {
    function_params: &'f [(Option<tarnik_ast::Name>, WasmType)],
    locals: &'f tarnik_ast::Locals,
    globals: &'t tarnik_ast::Globals,
    types: &'t NamedTypes<'t>,
}

/// The module's types by name, indexed when a field's or element's type is
/// first needed.
struct NamedTypes<'t> {
    types: &'t [tarnik_ast::TypeDefinition],
    index: std::cell::OnceCell<std::collections::HashMap<&'t str, &'t WasmType>>,
}

impl<'t> NamedTypes<'t> {
    fn get(&self, name: &str) -> Option<&'t WasmType> {
        let index = self.index.get_or_init(|| {
            let mut index = std::collections::HashMap::new();
            for definition in self.types {
                match definition {
                    tarnik_ast::TypeDefinition::Rec(types) => {
                        for (name, ty) in types {
                            index.insert(name.as_str(), ty);
                        }
                    }
                    tarnik_ast::TypeDefinition::Type(name, ty) => {
                        index.insert(name.as_str(), ty);
                    }
                }
            }
            index
        });
        index.get(name).copied()
    }
}

impl Operands<'_, '_> {
    /// The type of the value `instruction` leaves on the stack, for the
    /// instructions whose type is declared in the function or the module.
    fn type_of<'b>(&'b self, instruction: &'b W) -> Option<&'b WasmType> {
        match instruction {
            W::LocalGet(name) | W::LocalTee(name) => self.locals.get(name).or_else(|| {
                self.function_params
                    .iter()
                    .find(|(param, _)| param.as_deref() == Some(name.as_str()))
                    .map(|(_, ty)| ty)
            }),
            W::GlobalGet(name) => self.globals.get(name.as_str()).map(|global| &global.ty),
            W::RefCast(ty) => Some(ty),
            W::StructGet(name, field) => match self.types.get(name)? {
                WasmType::Struct(fields) => fields
                    .iter()
                    // DSL fields are named without the `$` of the instruction.
                    .find(|candidate| {
                        candidate.name.as_deref().is_some_and(|name| {
                            name == field || field.strip_prefix('$') == Some(name)
                        })
                    })
                    .map(|field| &field.ty),
                _ => None,
            },
            W::ArrayGet(name) => match self.types.get(name)? {
                WasmType::Array { ty, .. } => Some(&**ty),
                _ => None,
            },
            _ => None,
        }
    }
}

/// Replace each `ref.cast` whose operand already has the target's heap type
/// with the null test it still needs, or drop it; returns how many casts
/// became `ref.as_non_null` and how many were dropped.
fn narrow_casts(list: &mut InstructionsList, operands: &Operands) -> (usize, usize) {
    let (mut tests, mut removed) = (0, 0);
    let mut drop = Vec::new();
    for index in 0..list.len() {
        for_each_list(&list[index], |nested| {
            let (t, r) = narrow_casts(nested, operands);
            tests += t;
            removed += r;
        });
        let W::RefCast(WasmType::Ref(target, target_nullable)) = &list[index] else {
            continue;
        };
        let Some(previous) = index.checked_sub(1).map(|i| &list[i]) else {
            continue;
        };
        let Some(WasmType::Ref(operand, operand_nullable)) = operands.type_of(previous) else {
            continue;
        };
        if operand != target {
            continue;
        }
        if *target_nullable == Nullable::True || *operand_nullable == Nullable::False {
            drop.push(index);
        } else {
            list[index] = W::RefAsNonNull;
            tests += 1;
        }
    }
    if !drop.is_empty() {
        removed += drop.len();
        let mut next = drop.into_iter().peekable();
        let mut index = 0;
        list.retain(|_| {
            let keep = next.peek() != Some(&index);
            if !keep {
                next.next();
            }
            index += 1;
            keep
        });
    }
    (tests, removed)
}

fn remove_markers(list: &mut InstructionsList, markers: &[&str]) -> usize {
    let before = list.len();
    list.retain(|instruction| !matches!(instruction, W::Call(name) if markers.contains(&name.as_str())));
    let mut removed = before - list.len();
    for instruction in list.iter() {
        for_each_list(instruction, |nested| removed += remove_markers(nested, markers));
    }
    removed
}

pub(crate) fn for_each_list(instruction: &W, mut f: impl FnMut(&mut InstructionsList)) {
    match instruction {
        W::Block { instructions, .. } | W::Loop { instructions, .. } => f(&mut instructions.borrow_mut()),
        W::If { then, r#else } => {
            f(&mut then.borrow_mut());
            if let Some(arm) = r#else {
                f(&mut arm.borrow_mut());
            }
        }
        W::Try { try_block, catches, catch_all } => {
            f(&mut try_block.borrow_mut());
            for (_, arm) in catches {
                f(&mut arm.borrow_mut());
            }
            if let Some(arm) = catch_all {
                f(&mut arm.borrow_mut());
            }
        }
        _ => {}
    }
}

/// Whether `list` reads `$new_target`, or has raw text that might.
fn reads_new_target(list: &[W]) -> bool {
    list.iter().any(|instruction| {
        let mut nested = false;
        for_each_list(instruction, |list| nested |= reads_new_target(list));
        nested
            || match instruction {
                W::LocalGet(name) | W::LocalTee(name) => name == "$new_target",
                W::Identifier(text) => text.contains("$new_target"),
                _ => false,
            }
    })
}

/// The prologue's `new.target` computation: `$meta` is null for a call, and
/// otherwise the call's `FunctionMetadata`.
fn is_new_target_prologue(code: &[W]) -> bool {
    let [W::LocalGet(meta), W::RefTest(WasmType::NullRef), W::If { then, r#else: Some(otherwise) }] = code else {
        return false;
    };
    if meta != "$meta" {
        return false;
    }
    let null = [W::RefNull(WasmType::Anyref), W::local_set("$new_target")];
    let read = [
        W::local_get("$meta"),
        W::RefCast(WasmType::Ref("$FunctionMetadata".into(), Nullable::False)),
        W::struct_get("$FunctionMetadata", "$new_target"),
        W::local_set("$new_target"),
    ];
    *then.borrow() == null && *otherwise.borrow() == read
}

fn remove_unused_new_target(function: &mut WatFunction) -> bool {
    let mut body = function.body.borrow_mut();
    // It follows the scope setup at the start of the body.
    let Some(at) = (0..body.len().min(16)).find(|&at| body.get(at..at + 3).is_some_and(is_new_target_prologue)) else {
        return false;
    };
    if reads_new_target(&body[..at]) || reads_new_target(&body[at + 3..]) {
        return false;
    }
    body.drain(at..at + 3);
    true
}

#[cfg(test)]
mod fused_tests {
    use super::*;
    #[test]
    fn combined_call_cleanup_matches_ordered_passes() {
        let mut body=vec![W::RefNull(WasmType::Anyref),W::RefNull(WasmType::Anyref),W::call("$new_function"),W::I32Const(1),W::I32Const(2),W::call("$fs_function_with_site")];
        body.extend((0..6).map(|_|W::RefNull(WasmType::Anyref)));
        body.extend([W::I32Const(0),W::RefNull(WasmType::Anyref),W::call("$fs_call_scalar")]);
        body.push(W::r#if(body.clone(),Some(vec![W::Nop])));
        let mut reference=tarnik_ast::deep_clone_instructions(&body);
        let counts=(use_scalar_call_entries(&mut reference),use_function_at(&mut reference));
        assert_eq!(cleanup_calls(&mut body,true,false,true),counts);
        assert_eq!(body,reference);
    }
}
