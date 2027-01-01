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
//!   and N arguments. The runtime dispatches from that same entry, adding
//!   padding only when entering the callee.
//! - Creating a function is `new_function` with a null receiver followed by
//!   `fs_function_with_site` with two constants; `fs_new_function_at` does
//!   both (one call into the runtime per function created, 15,700 sites in
//!   base.js). Methods and arrows can also set the constructor flags and
//!   capture the lexical receiver and home object in this allocation.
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

#[path = "linked_string_guards.rs"]
mod linked_string_guards;
#[path = "module_updates.rs"]
mod module_updates;
#[path = "predicate_regions.rs"]
mod predicate_regions;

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
    pub inline_guards: usize,
}

const FUNCTION_AT: &str = "fs_new_function_at";
const METHOD_AT: &str = "fs_new_method_at";
const ARROW_AT: &str = "fs_new_arrow_at";

#[derive(Clone, Copy, PartialEq)]
enum Constructors {
    None,
    Ordinary,
    All,
}

/// Initialize source metadata before allocation. Updating the three fields
/// after `new_function` keeps the allocation live across the realm branch and
/// repeats the builtin/strict/source stores. Match the ordinary field order;
/// a different Function layout keeps the composed fallback. Use the
/// shared type, since a unit sees the runtime constructor without its body and
/// must generate an identical helper for manifest matching.
fn function_at_body(module: &WatModule, name: &str) -> Option<Vec<W>> {
    let WasmType::Struct(fields) = module.get_type_by_name("$Function")? else { return None; };
    let expected = ["scope", "func", "this", "home_object", "properties", "own_prototype", "builtin", "strict", "source"];
    if fields.iter().map(|field| field.name.as_deref()).ne(expected.map(Some)) { return None; }
    // fs_nonconstructible_without_prototype sets bits 1 and 3. Both
    // bind_this and bind_derived_this_cell store the receiver and set bit 31.
    let (flags, captures) = match name {
        ARROW_AT => (32 | 2 | 8 | i32::MIN, "local.get $this local.get $home"),
        METHOD_AT => (32 | 2 | 8, "ref.null any ref.null any"),
        _ => (32, "ref.null any ref.null any"),
    };
    let binding = crate::call_protocol::BINDING_BUILTIN;
    Some(vec![W::Identifier(crate::allocator::flat_body(&format!(
        "local.get $strict i32.const 512 i32.and i32.const 19 i32.shl i32.const {flags} i32.or
         local.get $strict i32.const 4 i32.shr_u i32.const {binding} i32.and i32.or local.set $builtin
         local.get $strict i32.const 255 i32.and i32.const 16 i32.or local.set $strict
         global.get $fs_realm_count
         if
           local.get $strict global.get $fs_realm_tag i32.or local.set $strict
         end
         local.get $scope local.get $code
         {captures} ref.null any
         global.get $global_function_prototype
         local.get $builtin local.get $strict local.get $site
         struct.new $Function",
    )))])
}

/// `fs_new_function_at(scope, code, strict, site)`: `new_function(scope,
/// code, null)`, then `fs_function_with_site(function, strict, site)`, with
/// `new_function`'s own parameter types (a code index or a function
/// reference, as function table lowering left them).
fn install_function_at(module: &mut WatModule) -> Constructors {
    let (Some(create), Some(site)) = (module.get_function("new_function"), module.get_function("fs_function_with_site")) else {
        return Constructors::None;
    };
    let [(_, scope), (_, code), (_, WasmType::Anyref)] = create.params.as_slice() else {
        return Constructors::None;
    };
    if site.params.len() != 3 || site.params[1].1 != WasmType::I32 || site.params[2].1 != WasmType::I32 {
        return Constructors::None;
    }
    let (scope, code, result) = (scope.clone(), code.clone(), site.results.clone());
    for name in [FUNCTION_AT, METHOD_AT, ARROW_AT] {
        if module.get_function(name).is_some() {
            continue;
        }
        let fused = function_at_body(module, name);
        if fused.is_none() && name != FUNCTION_AT {
            return Constructors::Ordinary;
        }
        let mut function = WatFunction::new(name);
        function.add_param("$scope", &scope);
        function.add_param("$code", &code);
        function.add_param("$strict", &WasmType::I32);
        function.add_param("$site", &WasmType::I32);
        if name == ARROW_AT {
            function.add_param("$home", &WasmType::Anyref);
            function.add_param("$this", &WasmType::Anyref);
        }
        function.set_results(result.clone());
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
    Constructors::All
}

/// Fold the setup of a fresh closure into its allocator. No call or
/// observable side effect can intervene. Keep the operands in source order,
/// including a receiver read from a suspended function's frame.
fn finish_closure(out: &mut Vec<W>) -> bool {
    let created = |w: &W| matches!(w, W::Call(name) if name == "$fs_new_function_at");
    if out.last().is_some_and(created) {
        *out.last_mut().unwrap() = W::call("$fs_new_method_at");
        return true;
    }
    let read = |w: &W| matches!(w, W::LocalGet(_) | W::GlobalGet(_) | W::RefNull(_));
    let start = match out.as_slice() {
        [.., W::LocalGet(_), W::StructGet(..), _] if out.len() >= 6 => out.len() - 6,
        [.., this, _] if out.len() >= 5 && read(this) => out.len() - 5,
        _ => return false,
    };
    if !created(&out[start]) || !read(&out[start + 1])
        || !matches!(&out[start + 2], W::Call(n) if n == "$fs_set_function_home_object")
        || !matches!(out.last(), Some(W::Call(n)) if n == "$bind_this" || n == "$bind_derived_this_cell")
    {
        return false;
    }
    out.remove(start + 2);
    out.remove(start);
    *out.last_mut().unwrap() = W::call("$fs_new_arrow_at");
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
/// defines the runtime's identical ones, which it then imports instead:
/// `dispatch` says whether the runtime's entries dispatch themselves. A
/// unit's view of the runtime does not show that (its scalar stub is frozen).
fn install_scalar_call_entries(module: &mut WatModule, dispatch: bool) -> (bool, bool) {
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
            let name = scalar_call_name(arity, split_entry);
            if module.get_function(&name).is_some() { continue; }
            if dispatch && !split_entry {
                module.add_function(crate::call_arguments::fixed_frontend(&name, arity as usize));
            } else {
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
        // `"key" in object` (oxc's literal-key form, named form, and dynamic `in`)
        // returns i31 0 or 1.
        "fs_query_in" | "fs_query_in_at" | "operator_in" | "fs_operator_in_named" => None,
        // Likewise every return of instance_of; a hook's goes through ToBoolean.
        "instance_of" => None,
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
        W::I32Const(0 | 1) => true,
        // Unboxed comparisons (src/numeric_locals.rs): `f64.lt ref.i31`
        // feeding a branch.
        W::F64Eq | W::F64Ne | W::F64Lt | W::F64Le | W::F64Gt | W::F64Ge => true,
        W::I32LtS | W::I32LtU | W::I32LeS | W::I32LeU | W::I32GtS | W::I32GtU | W::I32GeS | W::I32GeU => true,
        W::I64Eqz | W::I64Eq | W::I64Ne => true,
        W::Call(name) => {
            let bare = name.as_str().trim_start_matches('$');
            let base = bare.strip_prefix("fs_local_").unwrap_or(bare);
            base.starts_with("fs_branch_")
                || matches!(
                    base,
                    "fs_typeof_is" | "fs_equal_literal" | "fs_is_immediate" | "fs_loose_nullish"
                    | "fs_loose_nullish_fn" | "is_null_or_undefined" | "is_string"
                    | "cast_ref_to_i32_bool" | "is_boolean" | "fs_typeof_named_function"
                    | "fs_typeof_named_function_at" | "fs_typeof_is_function" | "fs_typeof_is_object"
                    | "fs_typeof_is_undefined" | "fs_loose_equal_literal"
                    | "fs_is_small_integer" | "fs_ordinary_callable"
                    | "fs_string_equals" | "fs_memory_equals" | "compare_string_and_static_string"
                    | "fs_has_property_key" | "fs_has_named_property"
                )
                || crate::numeric_locals::is_value_truthy(name)
        }
        _ => false,
    }
}

fn is_truthiness_call(name: &str) -> bool {
    name == TRUTHINESS || name == "$fs_local_cast_ref_to_i32_bool"
}

fn is_logical_not_call(name: &str) -> bool {
    name == "$logical_not" || name == "$fs_local_logical_not"
}

fn is_to_boolean_call(name: &str) -> bool {
    name == "$ToBoolean" || name == "$fs_local_ToBoolean"
}

/// Propagate truthiness across the compiler's logical and conditional
/// temporaries. A temporary must have exactly the reads and writes in the
/// matched pattern. Value consumers and nullish coalescing keep the boxed value.
fn unbox_logical_booleans(function: &mut WatFunction) -> usize {
    #[derive(Default)]
    struct Uses {
        sets: usize,
        gets: usize,
        other: bool,
    }

    use tarnik_ast::{Name, NameText};
    type UseMap = std::collections::HashMap<Name, Uses>;

    fn count_uses(list: &[W], counts: &mut UseMap) {
        for w in list {
            match w {
                W::LocalSet(n) => {
                    if let Some(count) = counts.get_mut(n) {
                        count.sets += 1;
                    }
                }
                W::LocalGet(n) => {
                    if let Some(count) = counts.get_mut(n) {
                        count.gets += 1;
                    }
                }
                W::LocalTee(n) => {
                    if let Some(count) = counts.get_mut(n) {
                        count.other = true;
                    }
                }
                W::Identifier(raw) => {
                    for word in raw.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')')) {
                        if word.starts_with('$')
                            && let Some(count) = counts.get_mut(NameText::new(word))
                        {
                            count.other = true;
                        }
                    }
                }
                _ => {}
            }
            for_each_list(w, |child| count_uses(child, counts));
        }
    }

    fn rewrite(list: &mut InstructionsList, counts: &UseMap, to_i32: &mut Vec<Name>) -> usize {
        let mut changed = 0;
        // Work from the consumer towards its producer so a rewritten outer
        // expression exposes the truthiness call of a left-nested chain.
        let mut i = list.len();
        while i >= 3 {
            i -= 1;
            let truthiness = match &list[i] {
                W::Drop => None,
                W::Call(c) if is_truthiness_call(c) || is_logical_not_call(c) || is_to_boolean_call(c) => {
                    Some(if c.starts_with("$fs_local_") {
                        "$fs_local_cast_ref_to_i32_bool"
                    } else {
                        TRUTHINESS
                    })
                }
                _ => continue,
            };
            let W::LocalGet(name) = &list[i - 1] else { continue };
            let Some(Uses { sets: 2, gets, other: false }) = counts.get(name) else { continue };
            let W::If { then, r#else } = &list[i - 2] else { continue };
            if !matches!(then.borrow().last(), Some(W::LocalSet(n)) if n == name) {
                continue;
            }
            let logical = if let Some(otherwise) = r#else {
                if *gets != 1 || !matches!(otherwise.borrow().last(), Some(W::LocalSet(n)) if n == name) {
                    continue;
                }
                None
            } else {
                if *gets != 2 || i < 5 {
                    continue;
                }
                let is_or = matches!(list[i - 3], W::I32Eqz);
                let test = i - 3 - usize::from(is_or);
                if test < 2
                    || !matches!(&list[test], W::Call(c) if is_truthiness_call(c))
                    || !matches!(&list[test - 1], W::LocalGet(n) if n == name)
                    || !matches!(&list[test - 2], W::LocalSet(n) if n == name)
                {
                    continue;
                }
                Some((test - 2, is_or, list[test].clone()))
            };

            for arm in std::iter::once(then).chain(r#else.iter()) {
                let mut arm = arm.borrow_mut();
                if let Some(test) = truthiness {
                    let at = arm.len() - 1;
                    arm.insert(at, W::call(test));
                } else {
                    *arm.last_mut().unwrap() = W::Drop;
                }
            }

            if truthiness.is_some() {
                let name = name.clone();
                let W::Call(consumer) = &list[i] else { unreachable!() };
                let negate = is_logical_not_call(consumer);
                let box_result = negate || is_to_boolean_call(consumer);
                to_i32.push(name.clone());
                list.remove(i);
                if let Some((start, is_or, test)) = logical {
                    let eqz = is_or.then_some(W::I32Eqz);
                    list.splice(start..i - 2, [test, W::LocalTee(name)].into_iter().chain(eqz));
                    let tail = start + 4 + usize::from(is_or);
                    list.splice(tail..tail, negate.then_some(W::I32Eqz).into_iter().chain(box_result.then_some(W::RefI31)));
                    i = start + 1;
                } else {
                    list.splice(i..i, negate.then_some(W::I32Eqz).into_iter().chain(box_result.then_some(W::RefI31)));
                    i -= 2;
                }
            } else {
                list.drain(i - 1..=i);
                if let Some((start, is_or, test)) = logical {
                    list.splice(start..i - 2, std::iter::once(test).chain(is_or.then_some(W::I32Eqz)));
                    i = start + 1;
                } else {
                    i -= 2;
                }
            }
            changed += 1;
        }
        for w in list.iter() {
            for_each_list(w, |child| changed += rewrite(child, counts, to_i32));
        }
        changed
    }

    let mut counts: UseMap = function.locals.iter()
        .filter(|(_, ty)| **ty == WasmType::Anyref)
        .map(|(name, _)| (name.clone(), Uses::default()))
        .collect();
    if counts.is_empty() {
        return 0;
    }
    count_uses(&function.body.borrow(), &mut counts);
    counts.retain(|_, c| c.sets == 2 && matches!(c.gets, 1 | 2) && !c.other);
    if counts.is_empty() {
        return 0;
    }
    let mut to_i32 = Vec::new();
    let changed = rewrite(&mut function.body.borrow_mut(), &counts, &mut to_i32);
    for name in to_i32 {
        function.locals.insert(name, WasmType::I32);
    }
    changed
}

/// Flatten left-nested value-context logical chains (`(a || b) || c`,
/// `(a && b) && c`, `(a ?? b) ?? c`) into a single temporary and nested `if`
/// arms. When an earlier arm short-circuits, later arms skip both the local
/// copy and the redundant truthiness/nullish test.
fn flatten_logical_chains(function: &mut WatFunction) -> usize {
    #[derive(Default)]
    struct Uses {
        sets: usize,
        gets: usize,
        other: bool,
    }
    use tarnik_ast::{Name, NameText};
    type UseMap = std::collections::HashMap<Name, Uses>;

    fn count_uses(list: &[W], counts: &mut UseMap) {
        for w in list {
            match w {
                W::LocalSet(n) => {
                    if let Some(c) = counts.get_mut(n) { c.sets += 1; }
                }
                W::LocalGet(n) => {
                    if let Some(c) = counts.get_mut(n) { c.gets += 1; }
                }
                W::LocalTee(n) => {
                    if let Some(c) = counts.get_mut(n) { c.other = true; }
                }
                W::Identifier(raw) => {
                    for word in raw.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')')) {
                        if word.starts_with('$')
                            && let Some(c) = counts.get_mut(NameText::new(word))
                        {
                            c.other = true;
                        }
                    }
                }
                _ => {}
            }
            for_each_list(w, |child| count_uses(child, counts));
        }
    }

    fn mentions(list: &[W], target: &Name) -> bool {
        list.iter().any(|w| {
            let direct = match w {
                W::LocalGet(n) | W::LocalSet(n) | W::LocalTee(n) => n == target,
                W::Identifier(raw) => raw.contains(target.as_str()),
                _ => false,
            };
            if direct { return true; }
            let mut nested = false;
            for_each_list(w, |child| nested |= mentions(child, target));
            nested
        })
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum LogicalOp {
        And,
        Or,
        Coalesce,
    }

    fn match_test(list: &[W], if_idx: usize) -> Option<(usize, Name, LogicalOp, W)> {
        if if_idx < 3 { return None; }
        let is_or = matches!(list[if_idx - 1], W::I32Eqz);
        let test_idx = if_idx - 1 - usize::from(is_or);
        if test_idx < 2 { return None; }
        let W::Call(callee) = &list[test_idx] else { return None };
        let op = if is_truthiness_call(callee) {
            if is_or { LogicalOp::Or } else { LogicalOp::And }
        } else if !is_or && matches!(callee.as_str(), "$is_null_or_undefined" | "$fs_local_is_null_or_undefined") {
            LogicalOp::Coalesce
        } else {
            return None;
        };
        let W::LocalGet(g) = &list[test_idx - 1] else { return None };
        let W::LocalSet(s) = &list[test_idx - 2] else { return None };
        if s != g { return None; }
        Some((test_idx - 2, s.clone(), op, list[test_idx].clone()))
    }

    fn rewrite(list: &mut InstructionsList, counts: &UseMap) -> usize {
        let mut changed = 0;
        // Traverse right-to-left so a 3+-way left-nested chain fuses cleanly
        // into the outermost temporary in one pass.
        let mut i = list.len();
        while i >= 1 {
            i -= 1;
            if i + 1 >= list.len() { continue; }
            let W::If { r#else: None, .. } = &list[i] else { continue };
            let Some((outer_start, outer_name, outer_op, outer_test)) = match_test(list, i) else { continue };
            if !matches!(&list[i + 1], W::LocalGet(g) if g == &outer_name) { continue; }
            if outer_start < 5 { continue; }
            let W::LocalGet(inner_name) = &list[outer_start - 1] else { continue };
            if inner_name == &outer_name { continue; }
            if !matches!(counts.get(inner_name), Some(Uses { sets: 2, gets: 2, other: false })) { continue; }
            let inner_if_idx = outer_start - 2;
            let W::If { then: inner_then, r#else: None } = &list[inner_if_idx] else { continue };
            let Some((inner_start, inner_test_name, inner_op, _)) = match_test(list, inner_if_idx) else { continue };
            if inner_test_name != *inner_name || inner_op != outer_op { continue; }
            if !matches!(inner_then.borrow().last(), Some(W::LocalSet(n)) if n == inner_name) { continue; }
            if mentions(&inner_then.borrow(), &outer_name) { continue; }

            let outer_if = list[i].clone();
            {
                let mut inner_body = inner_then.borrow_mut();
                *inner_body.last_mut().unwrap() = W::LocalSet(outer_name.clone());
                inner_body.push(W::LocalGet(outer_name.clone()));
                inner_body.push(outer_test);
                if outer_op == LogicalOp::Or {
                    inner_body.push(W::I32Eqz);
                }
                inner_body.push(outer_if);
            }
            list[inner_start] = W::LocalSet(outer_name.clone());
            list[inner_start + 1] = W::LocalGet(outer_name.clone());
            // Drop `local.get $inner; local.set $outer; local.get $outer; call test; [i32.eqz]; outer_if`,
            // leaving `local.get $outer` right after the fused `inner_if`.
            list.drain(inner_if_idx + 1..=i);
            changed += 1;
            // Re-inspect at `inner_if_idx` so a further left-nested arm fuses too.
            i = inner_if_idx + 1;
        }
        for w in list.iter() {
            for_each_list(w, |child| changed += rewrite(child, counts));
        }
        changed
    }

    let mut counts: UseMap = function.locals.iter()
        .filter(|(_, ty)| **ty == WasmType::Anyref)
        .map(|(name, _)| (name.clone(), Uses::default()))
        .collect();
    if counts.len() < 2 {
        return 0;
    }
    count_uses(&function.body.borrow(), &mut counts);
    let has_candidate = counts.values().any(|c| c.sets == 2 && c.gets == 2 && !c.other);
    if !has_candidate {
        return 0;
    }
    rewrite(&mut function.body.borrow_mut(), &counts)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LocalFact {
    /// Canonical JS boolean: `i31(0)` or `i31(1)` (never null).
    Bool,
    /// Non-null `(ref $Object)` or `(ref $Array)` (always truthy, non-nullish, typeof !== function).
    Object,
    /// Non-null `(ref $String)` (never nullish, typeof === "string").
    StringObj,
    /// Non-null `(ref $String)` or `(ref $StaticString)` (never nullish, typeof === "string").
    AnyString,
    /// `(ref null $String)`: `null` or `(ref $String)` (from `fs_for_in_iterator_next`).
    NullableStringObj,
}

type FactMap = crate::name_collections::NameMap<LocalFact>;

fn is_site_marker(w0: &W, w1: &W) -> bool {
    matches!((w0, w1), (W::I32Const(tag), W::Drop) if tag & !jawsm::SITE_RESET == jawsm::SITE_MARKER)
}

/// Index right past the stack value at the end of `output`, skipping trailing
/// stack-neutral source site markers (`i32.const MARKER; drop`).
fn value_end(output: &[W]) -> usize {
    let mut end = output.len();
    while end >= 2 && is_site_marker(&output[end - 2], &output[end - 1]) {
        end -= 2;
    }
    end
}

/// Calls whose return type is `i31ref` and whose value is always `0` or `1`
/// (never null or `2`). Safe to unbox directly with `i31.get_u`.
fn boolean_i31_call(name: &str) -> bool {
    comparison(name).is_some()
        || matches!(
            name,
            "$new_boolean"
                | "$fs_delete_property_value"
                | "$fs_delete_property_raw"
                | "$fs_delete_identifier"
                | "$fs_delete_global_binding"
                | "$fs_with_delete_identifier"
                | "$fs_delete_result"
        )
}

fn canonical_boolean_call(name: &str) -> bool {
    boolean_i31_call(name)
        || is_to_boolean_call(name)
        || is_logical_not_call(name)
}

fn producer_fact(slice: &[W], facts: &FactMap, for_in_strings: bool) -> Option<LocalFact> {
    let end = value_end(slice);
    let slice = &slice[..end];
    match slice {
        [.., W::LocalGet(src) | W::LocalTee(src)] => facts.get(src).copied(),
        [.., W::I32Const(1), W::I32And, W::RefI31] => Some(LocalFact::Bool),
        [.., boolean, W::RefI31] if boolean_i32(boolean) => Some(LocalFact::Bool),
        [.., W::Call(name)] => {
            if canonical_boolean_call(name) {
                Some(LocalFact::Bool)
            } else {
                match name.as_str() {
                    "$create_object_literal"
                    | "$fs_object_with_site_shape"
                    | "$create_array"
                    | "$fs_create_number_array" => Some(LocalFact::Object),
                    "$ToString"
                    | "$add_strings"
                    | "$fs_char_string"
                    | "$NumberToString"
                    | "$fs_integer_string"
                    | "$create_empty_string"
                    | "$create_string_from_array" => Some(LocalFact::StringObj),
                    "$fs_concat_string" | "$fs_indexed_slice" | "$type_of" => Some(LocalFact::AnyString),
                    "$fs_for_in_iterator_next" => Some(LocalFact::NullableStringObj),
                    _ => None,
                }
            }
        }
        [.., W::GlobalGet(name)] if name.starts_with("$fs_constant_string_") => Some(LocalFact::AnyString),
        [.., W::ArrayGet(ty)] if for_in_strings && ty == "$StringArray" => Some(LocalFact::StringObj),
        _ => None,
    }
}

fn collect_written_locals(list: &[W], written: &mut crate::name_collections::NameSet, unknown: &mut bool) {
    for w in list {
        match w {
            W::LocalSet(n) | W::LocalTee(n) => { written.insert(n.clone()); }
            W::Identifier(raw) => {
                let mut words = raw.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')'));
                while let Some(word) = words.next() {
                    if matches!(word, "local.set" | "local.tee") {
                        match words.next() {
                            Some(target) if target.starts_with('$') => { written.insert(target.into()); }
                            _ => *unknown = true,
                        }
                    }
                }
            }
            _ => {}
        }
        for_each_list(w, |child| collect_written_locals(child, written, unknown));
    }
}

fn has_branch_or_opaque(list: &[W], label: &str) -> bool {
    list.iter().any(|w| {
        let hit = match w {
            W::Br(l) | W::BrIf(l) => l == label,
            W::Identifier(raw) => raw.contains("br ") || raw.contains("br_if") || raw.contains("br_on_") || raw.contains("br_table"),
            _ => false,
        };
        if hit { return true; }
        let mut nested = false;
        for_each_list(w, |child| nested |= has_branch_or_opaque(child, label));
        nested
    })
}

fn intersect_facts(a: &FactMap, b: &FactMap) -> FactMap {
    let mut out = FactMap::default();
    for (k, &va) in a {
        if let Some(&vb) = b.get(k) {
            if va == vb {
                out.insert(k.clone(), va);
            } else if matches!((va, vb), (LocalFact::StringObj, LocalFact::AnyString) | (LocalFact::AnyString, LocalFact::StringObj)) {
                out.insert(k.clone(), LocalFact::AnyString);
            }
        }
    }
    out
}

/// Flow-sensitive truthiness & known-type propagation over `Anyref` locals.
///
/// `cast_ref_to_i32_bool` of a comparison becomes `i31.get_u` (a negated one,
/// the comparison and `i32.eqz`), of `ref.i31` of an i32 boolean nothing, of a
/// proven canonical-boolean local `ref.cast (ref i31); i31.get_u`, of a proven
/// non-null Object/Array `i32.const 1`, and of a proven `$String` (e.g. a
/// `for..in` key) a direct `$String.$length != 0` check.
#[cfg(test)]
fn boolean_tests(list: &mut InstructionsList) -> usize {
    boolean_tests_flow(list, &Default::default(), &mut FactMap::default(), false, false).0
}

fn boolean_tests_flow(
    list: &mut InstructionsList,
    anyref_locals: &crate::name_collections::NameSet,
    facts: &mut FactMap,
    has_string_type: bool,
    for_in_strings: bool,
) -> (usize, bool) {
    let mut count = 0;
    let mut falls_through = true;
    let mut output: InstructionsList = Vec::with_capacity(list.len());
    for instruction in std::mem::take(list) {
        if !falls_through {
            output.push(instruction);
            continue;
        }
        match &instruction {
            W::If { then, r#else } => {
                // Inspect the condition just before `if` to refine facts inside `then`.
                let mut then_facts = facts.clone();
                let mut else_facts = facts.clone();
                let cond_end = value_end(&output);
                match &output[..cond_end] {
                    [.., W::LocalGet(x), W::RefTest(WasmType::Ref(ty, Nullable::False))]
                        if anyref_locals.contains(x) && matches!(ty.as_str(), "$Object" | "$Array") =>
                    {
                        then_facts.insert(x.clone(), LocalFact::Object);
                    }
                    [.., W::LocalGet(x), W::Call(c)]
                        if anyref_locals.contains(x) && matches!(c.as_str(), "$is_string" | "$fs_local_is_string") =>
                    {
                        then_facts.insert(x.clone(), LocalFact::AnyString);
                    }
                    [.., W::LocalGet(x), W::Call(c)]
                        if anyref_locals.contains(x) && c == "$is_boolean" =>
                    {
                        then_facts.insert(x.clone(), LocalFact::Bool);
                    }
                    _ => {}
                }
                let (c1, then_falls) = boolean_tests_flow(
                    &mut then.borrow_mut(),
                    anyref_locals,
                    &mut then_facts,
                    has_string_type,
                    for_in_strings,
                );
                count += c1;
                if let Some(arm) = r#else {
                    let (c2, else_falls) = boolean_tests_flow(
                        &mut arm.borrow_mut(),
                        anyref_locals,
                        &mut else_facts,
                        has_string_type,
                        for_in_strings,
                    );
                    count += c2;
                    match (then_falls, else_falls) {
                        (true, true) => *facts = intersect_facts(&then_facts, &else_facts),
                        (true, false) => *facts = then_facts,
                        (false, true) => *facts = else_facts,
                        (false, false) => {
                            facts.clear();
                            falls_through = false;
                        }
                    }
                } else if then_falls {
                    *facts = intersect_facts(facts, &then_facts);
                }
                output.push(instruction);
                continue;
            }
            W::Loop { instructions, .. } => {
                let mut written = crate::name_collections::NameSet::default();
                let mut unknown = false;
                collect_written_locals(&instructions.borrow(), &mut written, &mut unknown);
                if unknown {
                    facts.clear();
                } else {
                    for w in &written {
                        facts.remove(w);
                    }
                }
                let saved = facts.clone();
                let (c, _) = boolean_tests_flow(
                    &mut instructions.borrow_mut(),
                    anyref_locals,
                    facts,
                    has_string_type,
                    for_in_strings,
                );
                count += c;
                *facts = saved;
                output.push(instruction);
                continue;
            }
            W::Block { label, instructions, .. } => {
                let before = facts.clone();
                let branches = has_branch_or_opaque(&instructions.borrow(), label);
                let mut written = crate::name_collections::NameSet::default();
                let mut unknown = false;
                if branches {
                    collect_written_locals(&instructions.borrow(), &mut written, &mut unknown);
                }
                let (c, body_falls) = boolean_tests_flow(
                    &mut instructions.borrow_mut(),
                    anyref_locals,
                    facts,
                    has_string_type,
                    for_in_strings,
                );
                count += c;
                if branches {
                    *facts = before;
                    if unknown {
                        facts.clear();
                    } else {
                        for w in &written {
                            facts.remove(w);
                        }
                    }
                } else if !body_falls {
                    facts.clear();
                    falls_through = false;
                }
                output.push(instruction);
                continue;
            }
            W::Try { try_block, catches, catch_all } => {
                let before = facts.clone();
                let mut written = crate::name_collections::NameSet::default();
                let mut unknown = false;
                collect_written_locals(&try_block.borrow(), &mut written, &mut unknown);
                let (c, try_falls) = boolean_tests_flow(
                    &mut try_block.borrow_mut(),
                    anyref_locals,
                    facts,
                    has_string_type,
                    for_in_strings,
                );
                count += c;
                let mut catch_entry = before;
                if unknown {
                    catch_entry.clear();
                } else {
                    for w in &written {
                        catch_entry.remove(w);
                    }
                }
                let mut merged = try_falls.then(|| facts.clone());
                for (_, arm) in catches {
                    let mut arm_facts = catch_entry.clone();
                    let (c, arm_falls) = boolean_tests_flow(
                        &mut arm.borrow_mut(),
                        anyref_locals,
                        &mut arm_facts,
                        has_string_type,
                        for_in_strings,
                    );
                    count += c;
                    if arm_falls {
                        merged = Some(match merged {
                            Some(prev) => intersect_facts(&prev, &arm_facts),
                            None => arm_facts,
                        });
                    }
                }
                if let Some(arm) = catch_all {
                    let mut arm_facts = catch_entry;
                    let (c, arm_falls) = boolean_tests_flow(
                        &mut arm.borrow_mut(),
                        anyref_locals,
                        &mut arm_facts,
                        has_string_type,
                        for_in_strings,
                    );
                    count += c;
                    if arm_falls {
                        merged = Some(match merged {
                            Some(prev) => intersect_facts(&prev, &arm_facts),
                            None => arm_facts,
                        });
                    }
                }
                match merged {
                    Some(m) => *facts = m,
                    None => {
                        facts.clear();
                        falls_through = false;
                    }
                }
                output.push(instruction);
                continue;
            }
            W::Identifier(raw) => {
                let mut words = raw.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')'));
                while let Some(word) = words.next() {
                    if matches!(word, "local.set" | "local.tee") {
                        match words.next() {
                            Some(target) if target.starts_with('$') => {
                                facts.remove(tarnik_ast::NameText::new(target));
                            }
                            _ => facts.clear(),
                        }
                    }
                }
                output.push(instruction);
                continue;
            }
            W::BrIf(_) => {
                // `local.tee $k; ref.test nullref; br_if $exit` on a NullableStringObj
                // proves `$k` is non-null `StringObj` on the fall-through path.
                let end = value_end(&output);
                if let [.., W::LocalTee(x) | W::LocalGet(x), W::RefTest(WasmType::NullRef)] = &output[..end]
                    && facts.get(x) == Some(&LocalFact::NullableStringObj)
                {
                    facts.insert(x.clone(), LocalFact::StringObj);
                }
                output.push(instruction);
                continue;
            }
            W::Br(_) | W::Return | W::Throw(_) | W::ReturnCall(_) => {
                facts.clear();
                falls_through = false;
                output.push(instruction);
                continue;
            }
            _ => {}
        }

        if let W::LocalSet(name) | W::LocalTee(name) = &instruction {
            if anyref_locals.contains(name) {
                if let Some(fact) = producer_fact(&output, facts, for_in_strings) {
                    facts.insert(name.clone(), fact);
                } else {
                    facts.remove(name);
                }
            }
            output.push(instruction);
            continue;
        }

        if matches!(&instruction, W::Call(name) if is_to_boolean_call(name)) {
            let end = value_end(&output);
            let already_bool = match &output[..end] {
                [.., W::Call(c)] if canonical_boolean_call(c) => true,
                [.., W::I32Const(1), W::I32And, W::RefI31] => true,
                [.., boolean, W::RefI31] if boolean_i32(boolean) => true,
                [.., W::LocalGet(name) | W::LocalTee(name)]
                    if facts.get(name) == Some(&LocalFact::Bool) =>
                {
                    true
                }
                _ => false,
            };
            if already_bool {
                count += 1;
                continue;
            }
        }
        if matches!(&instruction, W::Call(name) if is_logical_not_call(name)) {
            let end = value_end(&output);
            match &output[..end] {
                [.., W::Call(name)] if end == output.len() && is_logical_not_call(name) => {
                    output.pop();
                    let helper = if matches!(&instruction, W::Call(name) if name == "$fs_local_logical_not") {
                        "$fs_local_cast_ref_to_i32_bool"
                    } else { "$cast_ref_to_i32_bool" };
                    output.extend([W::call(helper), W::ref_i31()]);
                    count += 1;
                    continue;
                }
                [.., W::Call(name)] if end == output.len() && is_to_boolean_call(name) => {
                    *output.last_mut().unwrap() = instruction;
                    count += 1;
                    continue;
                }
                [.., W::Call(name)] if boolean_i31_call(name) => {
                    output.extend([W::I31GetU, W::I32Eqz, W::ref_i31()]);
                    count += 1;
                    continue;
                }
                [.., W::I32Const(1), W::I32And, W::RefI31] => {
                    output.remove(end - 1);
                    output.extend([W::I32Eqz, W::ref_i31()]);
                    count += 1;
                    continue;
                }
                [.., boolean, W::RefI31] if boolean_i32(boolean) => {
                    output.remove(end - 1);
                    output.extend([W::I32Eqz, W::ref_i31()]);
                    count += 1;
                    continue;
                }
                [.., W::LocalGet(name) | W::LocalTee(name)]
                    if facts.get(name) == Some(&LocalFact::Bool) =>
                {
                    output.extend([W::ref_cast(WasmType::r#ref("i31")), W::I31GetU, W::I32Eqz, W::ref_i31()]);
                    count += 1;
                    continue;
                }
                [.., W::LocalGet(name)] if end == output.len() && facts.get(name) == Some(&LocalFact::Object) => {
                    output.pop();
                    output.extend([W::I32Const(0), W::ref_i31()]);
                    count += 1;
                    continue;
                }
                _ => {}
            }
        }
        if matches!(&instruction, W::Call(name) if is_truthiness_call(name)) {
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
            let end = value_end(&output);
            match &output[..end] {
                [.., W::LocalGet(name) | W::LocalTee(name)]
                    if facts.get(name) == Some(&LocalFact::Bool) =>
                {
                    output.push(W::ref_cast(WasmType::r#ref("i31")));
                    output.push(W::I31GetU);
                    count += 1;
                }
                [.., W::LocalGet(name)]
                    if end == output.len() && facts.get(name) == Some(&LocalFact::Object) =>
                {
                    output.pop();
                    output.push(W::I32Const(1));
                    count += 1;
                }
                [.., W::LocalGet(name) | W::LocalTee(name)]
                    if has_string_type && facts.get(name) == Some(&LocalFact::StringObj) =>
                {
                    output.extend([
                        W::ref_cast(WasmType::r#ref("$String")),
                        W::struct_get("$String", "$length"),
                        W::I32Const(0),
                        W::I32Ne,
                    ]);
                    count += 1;
                }
                [.., W::I32Const(1), W::I32And, W::RefI31, W::LocalSet(s), W::LocalGet(g)] if s == g => {
                    output.push(W::ref_cast(WasmType::r#ref("i31")));
                    output.push(W::I31GetU);
                    count += 1;
                }
                [.., boolean, W::RefI31, W::LocalSet(s), W::LocalGet(g)]
                    if s == g && boolean_i32(boolean) =>
                {
                    output.push(W::ref_cast(WasmType::r#ref("i31")));
                    output.push(W::I31GetU);
                    count += 1;
                }
                [.., W::Call(cmp), W::LocalSet(s), W::LocalGet(g)]
                    if s == g && canonical_boolean_call(cmp) =>
                {
                    output.push(W::ref_cast(WasmType::r#ref("i31")));
                    output.push(W::I31GetU);
                    count += 1;
                }
                [.., W::Call(name)] if boolean_i31_call(name) => {
                    if let Some(Some(positive)) = comparison(name) {
                        output[end - 1] = W::call(positive);
                        negate = !negate;
                    }
                    output.push(W::I31GetU);
                    count += 1;
                }
                [.., W::I32Const(1), W::I32And, W::RefI31] => {
                    output.remove(end - 1);
                    count += 1;
                }
                [.., boolean, W::RefI31] if boolean_i32(boolean) => {
                    output.remove(end - 1);
                    count += 1;
                }
                _ => output.push(instruction),
            }
            if negate { output.push(W::I32Eqz); }
            continue;
        }
        // Known-type folds for nullish / typeof / is_string / immediate checks.
        if let W::Call(callee) = &instruction {
            let bare = callee.as_str().trim_start_matches('$');
            let base = bare.strip_prefix("fs_local_").unwrap_or(bare);
            if let Some(W::LocalGet(name)) = output.last()
                && let Some(&fact) = facts.get(name)
            {
                let folded = match (base, fact) {
                    ("fs_loose_nullish" | "is_null_or_undefined" | "fs_typeof_is_function" | "fs_typeof_is_undefined",
                        LocalFact::Bool | LocalFact::Object | LocalFact::StringObj | LocalFact::AnyString) => Some(0),
                    ("fs_typeof_is_object", LocalFact::Object) => Some(1),
                    ("fs_typeof_is_object", LocalFact::Bool | LocalFact::StringObj | LocalFact::AnyString) => Some(0),
                    ("is_string", LocalFact::StringObj | LocalFact::AnyString) => Some(1),
                    ("is_string", LocalFact::Bool | LocalFact::Object) => Some(0),
                    ("is_boolean", LocalFact::Bool) => Some(1),
                    ("is_boolean", LocalFact::Object | LocalFact::StringObj | LocalFact::AnyString) => Some(0),
                    _ => None,
                };
                if let Some(val) = folded {
                    output.pop();
                    output.push(W::I32Const(val));
                    count += 1;
                    continue;
                }
            }
            if base == "fs_is_immediate"
                && let [.., W::LocalGet(name), W::I32Const(imm @ 0..=2)] = output.as_slice()
                && let Some(&fact) = facts.get(name)
            {
                let imm = *imm;
                match fact {
                    LocalFact::Object | LocalFact::StringObj | LocalFact::AnyString => {
                        output.truncate(output.len() - 2);
                        output.push(W::I32Const(0));
                        count += 1;
                        continue;
                    }
                    LocalFact::Bool => {
                        output.pop();
                        if imm == 2 {
                            output.pop();
                            output.push(W::I32Const(0));
                        } else {
                            output.extend([W::ref_cast(WasmType::r#ref("i31")), W::I31GetU, W::I32Const(imm), W::I32Eq]);
                        }
                        count += 1;
                        continue;
                    }
                    LocalFact::NullableStringObj => {}
                }
            }
        }
        // Strict tests of the three JS immediates need just reference
        // equality when the operand is already proven an i31/eqref. An
        // arbitrary anyref is not an eqref (internalized host references are
        // possible), so unknown operands retain the general helper.
        if matches!(&instruction, W::Call(name) if name == "$fs_is_immediate")
            && matches!(output.last(), Some(W::I32Const(0..=2)))
            && output.get(output.len().wrapping_sub(2)).is_some_and(|value| match value {
                W::RefI31 => true,
                W::Call(name) => canonical_boolean_call(name),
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
    (count, falls_through)
}

/// The two call-pattern rewrites have disjoint terminal calls. Visit each
/// child once and reuse one output vector instead of rebuilding every list
/// separately for each pattern.
fn cleanup_calls(list: &mut InstructionsList, scalar: bool, split: bool, function_at: Constructors) -> (usize, usize) {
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
        if function_at == Constructors::All
            && matches!(&instruction, W::Call(name) if name == "$fs_nonconstructible_without_prototype")
            && finish_closure(&mut output)
        {
            continue;
        }
        if function_at != Constructors::None && matches!(&instruction, W::Call(name) if name == "$fs_function_with_site") {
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
fn branch_comparisons(list: &mut Vec<W>, used: &mut std::collections::BTreeSet<String>, whole: bool) {
    let mut fused = false;
    let mut at = 0;
    while at < list.len() {
        for_each_list(&list[at], |child| branch_comparisons(child, used, whole));
        if matches!(list[at], W::I31GetU) && at > 0 {
            let branch = at + 1 + usize::from(matches!(list.get(at + 1), Some(W::I32Eqz)));
            if matches!(
                list.get(branch),
                Some(W::BrIf(_) | W::If { .. } | W::LocalTee(_) | W::LocalSet(_))
            )
                && let W::Call(name) = &list[at - 1]
                && (matches!(name.as_str(), "$fs_local_strict_equal" | "$less_than" | "$less_than_or_equal"
                    | "$greater_than" | "$greater_than_or_equal")
                    || (whole && name == "$strict_equal")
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

pub(crate) fn flat_tobool_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OFFSCRIPT_FLAT_TOBOOL").is_none_or(|v| v != "0"))
}

const MAX_MODULE_LOOP_GUARDS: usize = 320;
const MAX_MODULE_FLAT_GUARDS: usize = 200;
const MAX_FUNC_LOOP_GUARDS: usize = 64;
const MAX_FUNC_FLAT_GUARDS: usize = 40;
const MEGA_FUNC_MIN_INSNS: usize = 1200;
const MAX_MEGA_FUNC_FLAT_GUARDS: usize = 160;
const MAX_MODULE_MEGA_FLAT_GUARDS: usize = 360;
const MAX_INLINE_ESM_READS: usize = 4096;
// Linked units are compiled and cached separately. Bound growth per unit.
const MAX_UNIT_ESM_READS: usize = 128;
const GUARD_BOOL: &str = "$fs_guard_bool";
const GUARD_TMP: &str = "$fs_guard_tmp";
const GUARD_LIT: &str = "$fs_guard_lit";

#[derive(Default)]
struct GuardBudget {
    string_checks: usize,
    string_inputs: Vec<tarnik_ast::Name>,
    string_sites: usize,
    loop_sites: usize,
    flat_sites: usize,
    mega_flat_sites: usize,
    esm_read_sites: usize,
    length_sites: usize,
    linked_arrays: usize,
    module_updates: usize,
}

struct GuardContext<'a, 'f, 't> {
    operands: &'a Operands<'f, 't>,
    budget: &'a mut GuardBudget,
    empty_reads: &'a linked_string_guards::EmptyReads,
    linked: bool,
    is_esm_top_fn: bool,
    fn_insns: usize,
    fn_loop_sites: usize,
    fn_flat_sites: usize,
    gid: usize,
    used_bool: bool,
    used_tmp: bool,
    used_lit: bool,
    has_typeof_fn: bool,
    has_local_typeof_fn: bool,
    has_loose_nullish_fn: bool,
    has_smi_inc: bool,
    has_stock_ordinary_callable: bool,
    has_string_type: bool,
    has_array_type: bool,
    array_code: Option<i32>,
    count: usize,
}

fn body_has_i32_const(list: &[W], target: i32) -> bool {
    list.iter().any(|w| {
        if matches!(w, W::I32Const(n) if *n == target) {
            return true;
        }
        let mut hit = false;
        for_each_list(w, |child| hit |= body_has_i32_const(child, target));
        hit
    })
}

// Collect a small set of likely string locals during the size walk.
// Reuse its storage across functions. Only linked units have this helper.
fn guard_inputs(list: &[W], strings: &mut Vec<tarnik_ast::Name>) -> usize {
    let mut n = list.len();
    for (at, w) in list.iter().enumerate() {
        if let W::Call(f) = w
            && f == "$fs_local_is_string"
            && strings.len() < 16
            && let Some(W::LocalGet(x)) = list.get(at.wrapping_sub(1))
            && !strings.contains(x)
        {
            strings.push(x.clone());
        }
        for_each_list(w, |child| n += guard_inputs(child, strings));
    }
    n
}

pub(crate) fn is_program_function(name: &str, program: Option<&std::collections::BTreeSet<String>>) -> bool {
    if name.starts_with("fs_local_")
        || name.starts_with("fs_call_scalar")
        || name.starts_with("fs_unit_")
        || name.starts_with("fs_branch_")
        || matches!(name, FUNCTION_AT | METHOD_AT | ARROW_AT)
    {
        return false;
    }
    let Some(set) = program else {
        return true;
    };
    if set.is_empty() {
        return false;
    }
    let mut base = name;
    for tag in ["_split", "_nested"] {
        if let Some((head, tail)) = base.rsplit_once(tag)
            && !tail.is_empty()
            && tail.bytes().all(|b| b.is_ascii_digit())
        {
            base = head;
        }
    }
    base = base.strip_prefix("fs_wide_body_").unwrap_or(base);
    set.contains(base)
        || crate::wasm_names::derived_base(base).is_some_and(|derived| set.contains(derived))
}

impl GuardContext<'_, '_, '_> {
    fn take_anyref_operand(&mut self, out: &mut Vec<W>) -> String {
        if let Some(W::LocalGet(local)) = out.last()
            && self.operands.type_of(&W::LocalGet(local.clone())) == Some(&WasmType::Anyref)
        {
            let Some(W::LocalGet(local)) = out.pop() else { unreachable!() };
            return local.to_string();
        }
        out.push(W::local_set(GUARD_TMP));
        self.used_tmp = true;
        GUARD_TMP.to_owned()
    }

    fn allow_expand(&mut self, in_loop: bool) -> bool {
        // Keep medium Whole callers below Wasmtime's 2,000-value Cranelift
        // helper-inlining sum threshold (`spec_inline::MAX_CALLER_INSNS = 560`).
        // Megafunctions (`>= 1,200` ops, e.g. `_renderToString`) are already
        // far past Cranelift's helper-inlining threshold, so expanding flat
        // guards inside them costs zero inlining.
        let (min_loop, min_flat) = if self.linked {
            (81, 180)
        } else {
            (320, 560)
        };
        if in_loop {
            if self.fn_insns >= min_loop
                && self.budget.loop_sites < MAX_MODULE_LOOP_GUARDS
                && self.fn_loop_sites < MAX_FUNC_LOOP_GUARDS
            {
                self.budget.loop_sites += 1;
                self.fn_loop_sites += 1;
                return true;
            }
            false
        } else if !self.linked && self.fn_insns >= MEGA_FUNC_MIN_INSNS {
            if self.budget.mega_flat_sites < MAX_MODULE_MEGA_FLAT_GUARDS
                && self.fn_flat_sites < MAX_MEGA_FUNC_FLAT_GUARDS
            {
                self.budget.mega_flat_sites += 1;
                self.fn_flat_sites += 1;
                true
            } else {
                false
            }
        } else if self.fn_insns >= min_flat
            && self.budget.flat_sites < MAX_MODULE_FLAT_GUARDS
            && self.fn_flat_sites < MAX_FUNC_FLAT_GUARDS
        {
            self.budget.flat_sites += 1;
            self.fn_flat_sites += 1;
            true
        } else {
            false
        }
    }

    fn emit_typeof_fn_guard(&mut self, out: &mut Vec<W>, x: &str, fn_callee: &str) {
        if self.has_stock_ordinary_callable {
            self.gid += 1;
            let gid = self.gid;
            out.push(W::Identifier(crate::allocator::flat_body(&format!(
                "block $fs_gf_d_{gid} (result i32)
                   block $fs_gf_m_{gid} (result anyref)
                     local.get {x} br_on_cast_fail $fs_gf_m_{gid} anyref (ref $Function)
                     struct.get $Function $builtin i32.const 536870912 i32.and i32.eqz
                     if i32.const 1 br $fs_gf_d_{gid} end
                     local.get {x} call {fn_callee} br $fs_gf_d_{gid}
                   end
                   drop i32.const 0
                 end"
            ))));
        } else {
            out.push(W::Identifier(crate::allocator::flat_body(&format!(
                "local.get {x} ref.test (ref $Function)
                 if (result i32) local.get {x} call {fn_callee} else i32.const 0 end"
            ))));
        }
    }

    fn pop_or_drop_pure(out: &mut Vec<W>) {
        if matches!(out.last(), Some(W::LocalGet(_) | W::GlobalGet(_) | W::RefNull(_))) {
            out.pop();
        } else {
            out.push(W::Drop);
        }
    }

    fn rewrite(&mut self, list: &mut InstructionsList, in_loop: bool) {
        let mut out = Vec::with_capacity(list.len());
        // Remember the original call before the module-read inliner
        // replaces it. A different instruction or control edge breaks the pair.
        let mut empty_read = None;
        for instruction in std::mem::take(list) {
            let rhs = empty_read.take();
            let child_loop = in_loop || matches!(&instruction, W::Loop { .. });
            match &instruction {
                // Skip cold exception handlers and already-guarded miss paths
                // so we never bloat cold code with inline guards.
                W::Try { try_block, .. } => self.rewrite(&mut try_block.borrow_mut(), child_loop),
                W::Block { label, .. }
                    if matches!(
                        label.as_str(),
                        "$fs_regex_tested"
                            | "$fs_array_boolean"
                            | "$fs_cse_done"
                            | "$fs_cic_done"
                            | "$fs_split_done"
                            | "$fs_store_done"
                    ) => {}
                _ => for_each_list(&instruction, |child| self.rewrite(child, child_loop)),
            }

            if let W::Call(callee) = &instruction {
                let bare = callee.as_str().trim_start_matches('$');
                let is_local = bare.starts_with("fs_local_");
                let base = bare.strip_prefix("fs_local_").unwrap_or(bare);

                if self.linked && self.has_string_type && self.budget.string_sites < linked_string_guards::MAX_SITES {
                    if callee.starts_with(crate::module_sites::CONSTANT_PREFIX) {
                        empty_read = self.empty_reads.get(callee.as_str());
                    }
                    if linked_string_guards::rewrite(&mut out, callee, rhs, &mut self.used_tmp) {
                        self.budget.string_sites += 1;
                        self.count += 1;
                        continue;
                    }
                }
                if self.linked && self.has_string_type && self.fn_insns >= MEGA_FUNC_MIN_INSNS
                    && self.budget.string_checks < 64
                    && predicate_regions::string_test(&mut out, callee, &self.budget.string_inputs)
                {
                    self.budget.string_checks += 1;
                    self.count += 1;
                    continue;
                }
                if self.linked && callee == "$fs_local_fs_pair_local_box"
                    && self.budget.module_updates < 64
                    && module_updates::rewrite(&mut out, &instruction)
                {
                    self.budget.module_updates += 1;
                    self.used_tmp = true;
                    self.count += 1;
                    continue;
                }
                if !self.linked && self.has_string_type && self.has_array_type
                    && callee == "$fs_branch_strict_equal"
                    && self.budget.length_sites < 48
                    && predicate_regions::length_comparison(&mut out, self.gid)
                {
                    self.budget.length_sites += 1;
                    self.gid += 1;
                    self.count += 1;
                    continue;
                }

                // Zero-cost static non-null known-type folds (always shrink code).
                if matches!(base, "cast_ref_to_i32_bool" | "fs_loose_nullish" | "fs_typeof_is_function")
                    && let Some(prev) = out.last()
                    && let Some(WasmType::Ref(ty, Nullable::False)) = self.operands.type_of(prev)
                {
                    let folded = match (base, ty.as_str()) {
                        ("cast_ref_to_i32_bool", "$Object" | "$Array") => Some(1),
                        ("fs_loose_nullish", "$Object" | "$Array" | "$StaticString" | "$String" | "$Number") => Some(0),
                        ("fs_typeof_is_function", "$Object" | "$Array" | "$StaticString" | "$String" | "$Number") => Some(0),
                        _ => None,
                    };
                    if let Some(val) = folded {
                        Self::pop_or_drop_pure(&mut out);
                        out.push(W::i32_const(val));
                        self.count += 1;
                        continue;
                    }
                }

                match base {
                    "fs_is_immediate" if matches!(out.last(), Some(W::I32Const(0..=2))) => {
                        if let Some(prev) = out.get(out.len().wrapping_sub(2))
                            && let Some(WasmType::Ref(ty, Nullable::False)) = self.operands.type_of(prev)
                            && matches!(ty.as_str(), "$Object" | "$Array" | "$StaticString" | "$String" | "$Number")
                        {
                            out.pop();
                            Self::pop_or_drop_pure(&mut out);
                            out.push(W::i32_const(0));
                            self.count += 1;
                            continue;
                        }
                        if self.allow_expand(in_loop) {
                            let Some(W::I32Const(imm)) = out.pop() else { unreachable!() };
                            let x = self.take_anyref_operand(&mut out);
                            self.gid += 1;
                            let gid = self.gid;
                            out.push(W::Identifier(crate::allocator::flat_body(&format!(
                                "block $fs_gi_d_{gid} (result i32)
                                   block $fs_gi_m_{gid} (result anyref)
                                     local.get {x} br_on_cast_fail $fs_gi_m_{gid} anyref (ref i31)
                                     i31.get_u i32.const {imm} i32.eq br $fs_gi_d_{gid}
                                   end
                                   drop i32.const 0
                                 end"
                            ))));
                            self.count += 1;
                            continue;
                        }
                    }
                    "fs_typeof_is_function" => {
                        if self.allow_expand(in_loop) {
                            let x = self.take_anyref_operand(&mut out);
                            self.emit_typeof_fn_guard(&mut out, &x, callee);
                            self.count += 1;
                            continue;
                        }
                    }
                    "fs_typeof_is"
                        if matches!(out.last(), Some(W::I32Const(5)))
                            && (self.has_typeof_fn || (is_local && self.has_local_typeof_fn)) =>
                    {
                        if self.allow_expand(in_loop) {
                            out.pop();
                            let fn_callee = if is_local && self.has_local_typeof_fn {
                                "$fs_local_fs_typeof_is_function"
                            } else {
                                "$fs_typeof_is_function"
                            };
                            let x = self.take_anyref_operand(&mut out);
                            self.emit_typeof_fn_guard(&mut out, &x, fn_callee);
                            self.count += 1;
                            continue;
                        }
                    }
                    "fs_loose_nullish" => {
                        if self.allow_expand(in_loop) {
                            let x = self.take_anyref_operand(&mut out);
                            self.gid += 1;
                            let gid = self.gid;
                            let body = if !self.linked && self.has_loose_nullish_fn {
                                format!(
                                    "block $fs_gn_d_{gid} (result i32)
                                       block $fs_gn_u_{gid}
                                         block $fs_gn_h_{gid} (result (ref any))
                                           local.get {x} br_on_null $fs_gn_u_{gid}
                                           br_on_cast_fail $fs_gn_h_{gid} (ref any) (ref i31)
                                           i31.get_u i32.const 2 i32.eq br $fs_gn_d_{gid}
                                         end
                                         block $fs_gn_f_{gid} (param (ref any)) (result (ref any))
                                           br_on_cast_fail $fs_gn_f_{gid} (ref any) (ref $Function)
                                           call $fs_loose_nullish_fn br $fs_gn_d_{gid}
                                         end
                                         drop i32.const 0 br $fs_gn_d_{gid}
                                       end
                                       i32.const 1
                                     end"
                                )
                            } else {
                                format!(
                                    "block $fs_gn_d_{gid} (result i32)
                                       block $fs_gn_u_{gid}
                                         block $fs_gn_h_{gid} (result (ref any))
                                           local.get {x} br_on_null $fs_gn_u_{gid}
                                           br_on_cast_fail $fs_gn_h_{gid} (ref any) (ref i31)
                                           i31.get_u i32.const 2 i32.eq br $fs_gn_d_{gid}
                                         end
                                         ref.test (ref $Function)
                                         if (result i32) local.get {x} call {callee} else i32.const 0 end
                                         br $fs_gn_d_{gid}
                                       end
                                       i32.const 1
                                     end"
                                )
                            };
                            out.push(W::Identifier(crate::allocator::flat_body(&body)));
                            self.count += 1;
                            continue;
                        }
                    }
                    "increment_number" | "decrement_number"
                    | "fs_pair_increment_number_r_split" | "fs_pair_decrement_number_r_split"
                        if !self.linked
                            && self.has_smi_inc
                            && matches!(out.last(), Some(W::GlobalGet(g)) if g.starts_with("$fs_esm_var_")) =>
                    {
                        let op = if base.contains("increment") { "i32.add" } else { "i32.sub" };
                        let (result, finish) = if base.ends_with("_split") {
                            ("f64 anyref", "ref.null any")
                        } else {
                            ("anyref", "call $new_number")
                        };
                        self.used_tmp = true;
                        out.push(W::Identifier(crate::allocator::flat_body(&format!(
                            "local.tee {GUARD_TMP} call $fs_is_small_integer
                             if (result {result})
                               local.get {GUARD_TMP} call $fs_small_integer_value i32.const 1 {op}
                               f64.convert_i32_s {finish}
                             else
                               local.get {GUARD_TMP} call {callee}
                             end"
                        ))));
                        self.count += 1;
                        continue;
                    }
                    "cast_ref_to_i32_bool" => {
                        // Reserve a few fused intrinsic branches in large units.
                        // Flat truthiness guards often exhaust the shared budget
                        // long before the first intrinsic call in a big function.
                        if self.linked && self.fn_insns >= MEGA_FUNC_MIN_INSNS
                            && self.budget.linked_arrays < 12
                            && let Some(code) = self.array_code
                            && predicate_regions::array_branch(&mut out, code, callee.as_str())
                        {
                            self.budget.linked_arrays += 1;
                            self.used_bool = true;
                            self.count += 1;
                            continue;
                        }
                        let expand_tobool = !self.linked || in_loop || flat_tobool_enabled();
                        let is_array_site = self.array_code.is_some()
                            && {
                                let end = value_end(&out);
                                matches!(out.get(end.wrapping_sub(1)), Some(W::Call(op)) if op == "$fs_intrinsic_isArray_1")
                            };
                        if (is_array_site || expand_tobool) && self.allow_expand(in_loop) {
                            if let Some(code) = self.array_code
                                && predicate_regions::array_branch(&mut out, code, callee.as_str())
                            {
                                self.used_bool = true;
                                self.count += 1;
                                continue;
                            }
                            if !expand_tobool {
                                out.push(instruction);
                                continue;
                            }
                            let x = self.take_anyref_operand(&mut out);
                            self.gid += 1;
                            let gid = self.gid;
                            let body = if !self.linked && self.has_array_type && self.has_string_type {
                                format!(
                                    "block $fs_gb_d_{gid} (result i32)
                                       block $fs_gb_u_{gid}
                                         block $fs_gb_h_{gid} (result (ref any))
                                           local.get {x} br_on_null $fs_gb_u_{gid}
                                           br_on_cast_fail $fs_gb_h_{gid} (ref any) (ref i31)
                                           i31.get_u i32.const -3 i32.and i32.const 0 i32.ne br $fs_gb_d_{gid}
                                         end
                                         ref.test (ref $Object)
                                         if i32.const 1 br $fs_gb_d_{gid} end
                                         local.get {x} ref.test (ref $Array)
                                         if i32.const 1 br $fs_gb_d_{gid} end
                                         block $fs_gb_s_{gid} (result anyref)
                                           local.get {x} br_on_cast_fail $fs_gb_s_{gid} anyref (ref $StaticString)
                                           struct.get $StaticString $length i32.const 0 i32.ne br $fs_gb_d_{gid}
                                         end
                                         block $fs_gb_t_{gid} (param anyref) (result anyref)
                                           br_on_cast_fail $fs_gb_t_{gid} anyref (ref $String)
                                           struct.get $String $length i32.const 0 i32.ne br $fs_gb_d_{gid}
                                         end
                                         drop local.get {x} call {callee} br $fs_gb_d_{gid}
                                       end
                                       i32.const 0
                                     end"
                                )
                            } else {
                                format!(
                                    "block $fs_gb_d_{gid} (result i32)
                                       block $fs_gb_u_{gid}
                                         block $fs_gb_h_{gid} (result (ref any))
                                           local.get {x} br_on_null $fs_gb_u_{gid}
                                           br_on_cast_fail $fs_gb_h_{gid} (ref any) (ref i31)
                                           i31.get_u i32.const -3 i32.and i32.const 0 i32.ne br $fs_gb_d_{gid}
                                         end
                                         ref.test (ref $Object)
                                         if (result i32) i32.const 1 else local.get {x} call {callee} end
                                         br $fs_gb_d_{gid}
                                       end
                                       i32.const 0
                                     end"
                                )
                            };
                            out.push(W::Identifier(crate::allocator::flat_body(&body)));
                            self.count += 1;
                            continue;
                        }
                    }
                    "fs_equal_literal" | "fs_loose_equal_literal"
                        if out.len() >= 2
                            && matches!(
                                &out[out.len() - 2..],
                                [W::I32Const(_) | W::GlobalGet(_), W::I32Const(len)]
                                    if *len == 0 || (*len > 0 && callee != "$fs_local_fs_equal_literal")
                            ) =>
                    {
                        if self.allow_expand(in_loop) {
                            let Some(W::I32Const(len)) = out.pop() else { unreachable!() };
                            let off_wat = match out.pop().unwrap() {
                                W::I32Const(off) => format!("i32.const {off}"),
                                W::GlobalGet(g) => format!("global.get {g}"),
                                _ => unreachable!(),
                            };
                            let x = self.take_anyref_operand(&mut out);
                            self.gid += 1;
                            let gid = self.gid;
                            if len == 0 && base == "fs_equal_literal" && self.has_string_type {
                                out.push(W::Identifier(crate::allocator::flat_body(&format!(
                                    "block $fs_ge_d_{gid} (result i32)
                                       block $fs_ge_m_{gid} (result anyref)
                                         local.get {x} br_on_cast_fail $fs_ge_m_{gid} anyref (ref $StaticString)
                                         struct.get $StaticString $length i32.eqz br $fs_ge_d_{gid}
                                       end
                                       ref.test (ref $String)
                                       if (result i32) local.get {x} ref.cast (ref $String) struct.get $String $length i32.eqz else i32.const 0 end
                                     end"
                                ))));
                            } else {
                                self.used_lit = true;
                                let match_check = if len == 0 {
                                    format!("i32.const 1 br $fs_gs_d_{gid}")
                                } else {
                                    format!(
                                        "local.get {GUARD_LIT} ref.as_non_null struct.get $StaticString $offset {off_wat} i32.eq
                                         if i32.const 1 br $fs_gs_d_{gid} end"
                                    )
                                };
                                out.push(W::Identifier(crate::allocator::flat_body(&format!(
                                    "block $fs_gs_d_{gid} (result i32)
                                       block $fs_gs_m_{gid} (result anyref)
                                         local.get {x} br_on_cast_fail $fs_gs_m_{gid} anyref (ref $StaticString)
                                         local.set {GUARD_LIT}
                                         local.get {GUARD_LIT} ref.as_non_null struct.get $StaticString $length i32.const {len} i32.ne
                                         if i32.const 0 br $fs_gs_d_{gid} end
                                         {match_check}
                                         local.get {x}
                                       end
                                       drop local.get {x} {off_wat} i32.const {len} call {callee}
                                     end"
                                ))));
                            }
                            self.count += 1;
                            continue;
                        }
                    }
                    _ if !self.is_esm_top_fn
                        && self.budget.esm_read_sites < (if self.linked { MAX_UNIT_ESM_READS } else { MAX_INLINE_ESM_READS })
                        && callee.starts_with(crate::module_sites::CONSTANT_PREFIX)
                        && out.len() >= 3
                        && matches!(out[out.len() - 2], W::I32Const(_) | W::GlobalGet(_))
                        && matches!(out[out.len() - 1], W::I32Const(_) | W::GlobalGet(_)) =>
                    {
                        let sc_len = match &out[..out.len() - 2] {
                            [.., W::LocalGet(_) | W::GlobalGet(_)] => Some(1),
                            [.., W::LocalGet(_) | W::GlobalGet(_), W::RefAsNonNull | W::RefCast(_)] => Some(2),
                            _ => None,
                        };
                        let val_global = format!("{callee}_value");
                        if let Some(sc_len) = sc_len
                            && self.operands.globals.contains_key(val_global.as_str())
                        {
                            let address = |op: W| match op {
                                W::I32Const(k) => format!("i32.const {k}"),
                                W::GlobalGet(g) => format!("global.get {g}"),
                                _ => unreachable!(),
                            };
                            let cell_wat = address(out.pop().unwrap());
                            let key_wat = address(out.pop().unwrap());
                            let sc_ops: Vec<W> = out.drain(out.len() - sc_len..).collect();
                            let sc_wat = sc_ops
                                .into_iter()
                                .map(|w| match w {
                                    W::LocalGet(sc) => format!("local.get {sc}"),
                                    W::GlobalGet(sc) => format!("global.get {sc}"),
                                    W::RefAsNonNull => "ref.as_non_null".to_owned(),
                                    W::RefCast(ty) => format!("ref.cast {ty}"),
                                    _ => unreachable!(),
                                })
                                .collect::<Vec<_>>()
                                .join(" ");
                            self.budget.esm_read_sites += 1;
                            self.gid += 1;
                            let gid = self.gid;
                            // Match module_sites::constant_entry. Unit GC
                            // clears the cached reference to null. A whole
                            // program can cache undefined as well.
                            let hit = if self.linked {
                                format!("global.get {val_global} br_on_non_null $fs_mc_{gid}")
                            } else {
                                let sentinel = crate::module_sites::UNINIT_SENTINEL;
                                format!("global.get {val_global}
                                         br_on_cast_fail $fs_mc_{gid} anyref (ref i31)
                                         i31.get_u i32.const {sentinel} i32.ne
                                         if global.get {val_global} br $fs_mc_{gid} end")
                            };
                            out.push(W::Identifier(crate::allocator::flat_body(&format!(
                                "block $fs_mc_{gid} (result anyref)
                                   {hit}
                                   {sc_wat} {key_wat} {cell_wat} call {callee}
                                 end"
                            ))));
                            self.count += 1;
                            continue;
                        }
                    }
                    _ if !self.linked
                        && !self.is_esm_top_fn
                        && self.budget.esm_read_sites < MAX_INLINE_ESM_READS
                        && callee.starts_with(crate::module_sites::VAR_PREFIX)
                        && callee.ends_with("_read")
                        && out.len() >= 2
                        && matches!(out[out.len() - 1], W::I32Const(_) | W::GlobalGet(_)) =>
                    {
                        let sc_len = match &out[..out.len() - 1] {
                            [.., W::LocalGet(_) | W::GlobalGet(_)] => Some(1),
                            [.., W::LocalGet(_) | W::GlobalGet(_), W::RefAsNonNull | W::RefCast(_)] => Some(2),
                            _ => None,
                        };
                        let var_global = callee.strip_suffix("_read").unwrap();
                        let hit_global = format!("{var_global}_hit");
                        if let Some(sc_len) = sc_len
                            && self.operands.globals.contains_key(hit_global.as_str())
                            && self.operands.globals.contains_key(var_global)
                        {
                            let key_wat = match out.pop().unwrap() {
                                W::I32Const(k) => format!("i32.const {k}"),
                                W::GlobalGet(g) => format!("global.get {g}"),
                                _ => unreachable!(),
                            };
                            let sc_ops: Vec<W> = out.drain(out.len() - sc_len..).collect();
                            let sc_wat = sc_ops
                                .into_iter()
                                .map(|w| match w {
                                    W::LocalGet(sc) => format!("local.get {sc}"),
                                    W::GlobalGet(sc) => format!("global.get {sc}"),
                                    W::RefAsNonNull => "ref.as_non_null".to_owned(),
                                    W::RefCast(ty) => format!("ref.cast {ty}"),
                                    _ => unreachable!(),
                                })
                                .collect::<Vec<_>>()
                                .join(" ");
                            self.budget.esm_read_sites += 1;
                            out.push(W::Identifier(crate::allocator::flat_body(&format!(
                                "global.get {hit_global}
                                 if (result anyref) global.get {var_global}
                                 else {sc_wat} {key_wat} call {callee} end"
                            ))));
                            self.count += 1;
                            continue;
                        }
                    }
                    _ => {}
                }
            }
            out.push(instruction);
        }
        *list = out;
    }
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

pub(crate) fn run_unit(
    module: &mut WatModule,
    chars: &crate::constant_strings::Delimiters,
    linked_tags: bool,
    array_code: Option<i32>,
    scalar_dispatch: bool,
) -> Result<Stats> {
    cleanup(module, None, chars, linked_tags, array_code, scalar_dispatch)
}

pub(crate) fn run_with_program(
    module: &mut WatModule,
    program: Option<&std::collections::BTreeSet<String>>,
) -> Result<Stats> {
    let scalar_dispatch = module.globals.contains_key(crate::call_arguments::FLIP);
    cleanup(module, program, &crate::constant_strings::Delimiters::new(), false, None, scalar_dispatch)
}

fn cleanup(
    module: &mut WatModule,
    program: Option<&std::collections::BTreeSet<String>>,
    chars: &crate::constant_strings::Delimiters,
    linked_tags: bool,
    linked_array_code: Option<i32>,
    scalar_dispatch: bool,
) -> Result<Stats> {
    let mut stats = Stats::default();
    crate::construction::outline_constructor_guard(module);
    crate::class_self::run(module);
    if !module.is_frozen("new_number") {
        crate::spec_inline::inline_committed_direct_sites(
            module,
            program,
            &Default::default(),
            true,
        );
    }
    for function in module.functions_mut() {
        if is_program_function(&function.name, program) {
            stats.boolean_tests += unbox_logical_booleans(function);
            stats.boolean_tests += flatten_logical_chains(function);
        }
    }
    crate::object_cse::sroa::run(module, program);
    crate::spec_inline::strip_dead_inl_bails(module, false);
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
    let scalar_entries = install_scalar_call_entries(module, scalar_dispatch);
    let function_at = install_function_at(module);
    // Moved out while the functions are borrowed mutably; nothing below
    // changes a global or a type.
    let linked_predicates = module.get_function("fs_local_cast_ref_to_i32_bool").is_some()
        || module.own_function_values().any(|f| f.name.starts_with("fs_local_fs_") || f.name == "fs_local_strict_equal");
    let has_typeof_fn = module.get_function("fs_typeof_is_function").is_some() || module.is_frozen("fs_typeof_is_function");
    let has_local_typeof_fn = module.get_function("fs_local_fs_typeof_is_function").is_some();
    let has_local_is_immediate = module.get_function("fs_local_fs_is_immediate").is_some();
    let has_loose_nullish_fn = module.get_function("fs_loose_nullish_fn").is_some();
    let linked = module.is_frozen("new_number");
    // A linked unit can call only the helpers supplied by its runtime.
    let joins = !linked || [
        "fs_string_concat_parts", "fs_concat_checked_operand",
        "fs_string_concat_fields", "fs_string_concat_start", "fs_string_concat2",
        "fs_string_concat_seed", "fs_string_finish_seed", "fs_string_checked_seed", "fs_string_private_fields",
    ].into_iter().all(|name| module.is_frozen(name));
    let loop_joins = ["fs_string_loop_append", "fs_string_loop_parts", "fs_string_loop_template", "fs_string_loop_finish"]
        .into_iter().all(|name| module.is_frozen(name) || module.get_function(name).is_some());
    // Only units: the setting is part of their cache identity, and must not
    // change the shared runtime they link against.
    use crate::string_builders::Mode;
    let builders = crate::string_builders::mode();
    let bulk_strings = linked && joins && builders != Mode::Off
        && crate::string_builders::HELPERS.iter().all(|name| module.is_frozen(name));
    let has_smi_inc = !linked
        && module.get_function("fs_is_small_integer").is_some()
        && module.get_function("fs_small_integer_value").is_some()
        && module.get_function("new_number").is_some();
    let esm_top_fns = crate::module_bundle::take_top_fns();
    let has_stock_ordinary_callable = linked
        || module
            .get_function("fs_ordinary_callable")
            .is_some_and(|f| body_has_i32_const(&f.body.borrow(), 536870912));
    let can_branch_whole = !linked && module.get_function("fs_is_small_integer").is_some() && module.get_function("strict_equal").is_some();
    let typeof_names = if can_branch_whole || linked_tags {
        predicate_regions::TypeNames::new(module, linked_tags)
    } else { None };
    let mut branches = std::collections::BTreeSet::new();
    let array_code = linked_array_code.or_else(|| crate::intrinsics::array_is_array_code(module));
    let mut regexp = crate::intrinsics::regexp_tests::Sites::new(module);
    let globals = std::mem::take(&mut module.globals);
    let types = std::mem::take(&mut module.types);
    let named = NamedTypes { types: &types, index: Default::default() };
    let has_gc_types = named.get("$Object").is_some()
        && named.get("$Function").is_some()
        && named.get("$StaticString").is_some();
    let has_string_type = named.get("$String").is_some();
    let has_array_type = named.get("$Array").is_some();
    let can_branch_whole = can_branch_whole && named.get("$Number").is_some() && named.get("$Object").is_some();
    let mut guard_budget = GuardBudget::default();
    let mut property_checks = crate::object_cse::checks::Budget::default();
    // Whole-program receiver guards can hide the reads that live Tier 2
    // needs to hoist slots. Linked copies use the shared helper instead.
    // Its miss path preserves the original loop for instrumentation.
    let mut copies = crate::object_cse::for_in::Copies::new(module, linked);
    let static_shapes = !linked && !crate::tier2::enabled();
    let can_copy = static_shapes || (linked && module.is_frozen("fs_shared_for_in_copy"));
    let mut shape_budget = static_shapes
        .then(crate::object_cse::WholeBudget::default);
    let invariant_test = if linked {
        crate::loop_invariants::UNIT_TEST
    } else {
        crate::loop_invariants::MODULE_TEST
    };
    let functions = module.functions_mut();
    let empty_reads = if linked && has_gc_types && has_string_type {
        linked_string_guards::candidates(&functions, &globals)
    } else {
        Default::default()
    };
    for function in functions {
        let is_prog = is_program_function(&function.name, program);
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
        if is_prog {
            if let Some(names) = &typeof_names { names.run(function); }
            stats.boolean_tests += unbox_logical_booleans(function);
            stats.boolean_tests += flatten_logical_chains(function);
        }
        let anyref_locals: crate::name_collections::NameSet = function
            .locals
            .iter()
            .filter(|(_, ty)| **ty == WasmType::Anyref)
            .map(|(name, _)| name.clone())
            .chain(
                function
                    .params
                    .iter()
                    .filter(|(_, ty)| *ty == WasmType::Anyref)
                    .filter_map(|(name, _)| name.clone()),
            )
            .collect();
        let within = !crate::type_hints::contains_loop(&function.body.borrow());
        stats.boolean_tests += boolean_tests_flow(
            &mut function.body.borrow_mut(),
            &anyref_locals,
            &mut FactMap::default(),
            has_string_type,
            is_prog && has_string_type,
        ).0;
        // After the Boolean tests: a comparison's `i31.get_u` is in place.
        // Run loop-invariant unboxed specialization before `branch_comparisons`
        // renames comparison helpers to `$fs_branch_*`.
        let invariants = crate::loop_invariants::run(function, invariant_test);
        stats.invariant_locals += invariants.locals;
        stats.invariant_sites += invariants.sites;
        // Inspect loop accesses before object CSE emits opaque code.
        if is_prog && !within && loop_joins { crate::string_fusion::append_loops(function); }
        // The loops above keep their specialized builders.
        let bulk_accumulators = if is_prog && !within && bulk_strings { crate::string_builders::run(function, builders == Mode::All) } else { 0 };
        // Copies have their own limit and can still specialize after all
        // read sites are used. Linked units share the runtime's helpers.
        if can_copy && is_prog && has_gc_types {
            copies.rewrite(function);
        }
        if linked {
            stats.receiver_reads += crate::object_cse::run(function);
        } else if is_prog && has_gc_types && let Some(budget) = shape_budget.as_mut() {
            stats.receiver_reads += crate::object_cse::run_whole(function, budget);
        }
        if is_prog && joins { crate::string_fusion::run(function, chars); }
        // After the field joins above exist.
        if is_prog && bulk_strings {
            let fields = if builders == Mode::All { crate::string_builders::flatten_fields(&mut function.body.borrow_mut()) } else { 0 };
            crate::string_builders::report(&function.name, bulk_accumulators, fields);
        }
        if linked_predicates || (can_branch_whole && is_prog) {
            branch_comparisons(&mut function.body.borrow_mut(), &mut branches, can_branch_whole && is_prog);
        }
        // Keep init and the runtime helpers in the form understood by
        // Tier 0's recipe encoder. Only JS bodies have a source name.
        let constructors = match function_at {
            _ if function.name == FUNCTION_AT => Constructors::None,
            Constructors::All if !function.name.contains('-') => Constructors::Ordinary,
            mode => mode,
        };
        let scalar = !function.name.starts_with("fs_call_scalar");
        let calls = cleanup_calls(&mut function.body.borrow_mut(), scalar_entries.0 && scalar,
            scalar_entries.1 && scalar, constructors);
        stats.scalar_calls += calls.0;
        stats.function_creations += calls.1;
        if has_gc_types && is_prog {
            if let Some(sites) = &mut regexp { stats.inline_guards += sites.rewrite(function); }
            if linked && linked_tags {
                stats.receiver_reads += crate::object_cse::checks::run(function, &globals, &mut property_checks);
            }
            guard_budget.string_inputs.clear();
            let fn_insns = guard_inputs(&function.body.borrow(), &mut guard_budget.string_inputs);
            let is_esm_top_fn = !esm_top_fns.is_empty() && {
                let mut base = function.name.as_str();
                for tag in ["_split", "_nested"] {
                    if let Some((head, tail)) = base.rsplit_once(tag)
                        && !tail.is_empty()
                        && tail.bytes().all(|b| b.is_ascii_digit())
                    {
                        base = head;
                    }
                }
                base = base.strip_prefix("fs_wide_body_").unwrap_or(base);
                esm_top_fns.contains(base)
                    || crate::wasm_names::derived_base(base).is_some_and(|d| esm_top_fns.contains(d))
            };
            if !is_esm_top_fn && has_array_type && typeof_names.is_some() {
                stats.inline_guards += predicate_regions::guard_objects(function, &globals);
            }
            if !linked { crate::string_fusion::specialize(&mut function.body.borrow_mut()); }
            let length_sites = guard_budget.length_sites;
            let (used_tmp, used_lit, used_bool, guards) = {
                let operands = Operands {
                    function_params: &function.params,
                    locals: &function.locals,
                    globals: &globals,
                    types: &named,
                };
                let mut ctx = GuardContext {
                    operands: &operands,
                    budget: &mut guard_budget,
                    empty_reads: &empty_reads,
                    linked,
                    is_esm_top_fn,
                    fn_insns,
                    fn_loop_sites: 0,
                    fn_flat_sites: 0,
                    gid: 0,
                    used_bool: false,
                    used_tmp: false,
                    used_lit: false,
                    has_typeof_fn,
                    has_local_typeof_fn,
                    has_loose_nullish_fn,
                    has_smi_inc,
                    has_stock_ordinary_callable,
                    has_string_type,
                    has_array_type,
                    array_code,
                    count: 0,
                };
                ctx.rewrite(&mut function.body.borrow_mut(), false);
                (ctx.used_tmp, ctx.used_lit, ctx.used_bool, ctx.count)
            };
            if guard_budget.length_sites != length_sites {
                crate::lookups::add_array_length_local(function);
            }
            if used_bool {
                function.add_local_exact(GUARD_BOOL, WasmType::I32);
            }
            if used_tmp {
                function.add_local_exact(GUARD_TMP, WasmType::Anyref);
            }
            if used_lit {
                function.add_local_exact(GUARD_LIT, WasmType::ref_null("$StaticString"));
            }
            stats.inline_guards += guards;
        }
    }
    let mut dead = branches.iter().filter(|n| n.starts_with("$fs_local_")).cloned()
        .collect::<std::collections::BTreeSet<_>>();
    // The truthiness pass may have removed the last call to this local
    // helper when it converted a comparison's result into a branch.
    if module.get_function("fs_local_cast_ref_to_i32_bool").is_some() {
        dead.insert("$fs_local_cast_ref_to_i32_bool".to_owned());
    }
    if has_local_is_immediate {
        dead.insert("$fs_local_fs_is_immediate".to_owned());
    }
    // A module may use every .test result as a branch. In that case
    // only the planned miss helper is needed. Keep any value calls.
    if regexp.is_some() {
        dead.insert("$fs_test_method".to_owned());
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
    copies.install(module);
    if guard_budget.module_updates != 0 { module_updates::install(module); }
    if let Some(sites) = regexp { sites.install(module); }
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
    fn fold_only_uninterrupted_closure_setup() {
        let create = W::call("$fs_new_function_at");
        let home = W::global_get("$current_home_object");
        let store = W::call("$fs_set_function_home_object");
        let this = W::local_get("$this");
        let bind = W::call("$bind_this");
        let finish = W::call("$fs_nonconstructible_without_prototype");
        let cleanup = |mut body: Vec<W>| {
            cleanup_calls(&mut body, false, false, Constructors::All);
            body
        };
        let arrow = vec![create.clone(), home.clone(), store, this.clone(), bind, finish.clone()];
        assert_eq!(cleanup(arrow.clone()), [home.clone(), this, W::call("$fs_new_arrow_at")]);
        assert_eq!(cleanup(vec![create, finish]), [W::call("$fs_new_method_at")]);

        let mut suspended = arrow.clone();
        suspended.splice(3..5, [
            W::local_get("$frame"), W::struct_get("$Frame", "$cell"), W::call("$bind_derived_this_cell"),
        ]);
        assert_eq!(cleanup(suspended), [
            home, W::local_get("$frame"), W::struct_get("$Frame", "$cell"), W::call("$fs_new_arrow_at"),
        ]);

        for (at, other) in [(0, "$fs_async_function"), (1, "$get_home"), (3, "$get_this")] {
            let mut calls = arrow.clone();
            calls[at] = W::call(other);
            assert_eq!(cleanup(calls.clone()), calls);
        }
        let mut ordinary = arrow.clone();
        cleanup_calls(&mut ordinary, false, false, Constructors::Ordinary);
        assert_eq!(ordinary, arrow);
    }

    #[test]
    fn combined_call_cleanup_matches_ordered_passes() {
        let mut body=vec![W::RefNull(WasmType::Anyref),W::RefNull(WasmType::Anyref),W::call("$new_function"),W::I32Const(1),W::I32Const(2),W::call("$fs_function_with_site")];
        body.extend((0..6).map(|_|W::RefNull(WasmType::Anyref)));
        body.extend([W::I32Const(0),W::RefNull(WasmType::Anyref),W::call("$fs_call_scalar")]);
        body.push(W::r#if(body.clone(),Some(vec![W::Nop])));
        let mut reference=tarnik_ast::deep_clone_instructions(&body);
        let counts=(use_scalar_call_entries(&mut reference),use_function_at(&mut reference));
        assert_eq!(cleanup_calls(&mut body,true,false,Constructors::All),counts);
        assert_eq!(body,reference);
    }

    #[test]
    fn flatten_logical_or_chain_fuses_temp() {
        let mut f = WatFunction::new("f");
        f.add_local_exact("$l1", WasmType::Anyref);
        f.add_local_exact("$l2", WasmType::Anyref);
        f.add_local_exact("$a", WasmType::Anyref);
        f.add_local_exact("$b", WasmType::Anyref);
        f.add_local_exact("$c", WasmType::Anyref);
        f.set_body(vec![
            W::local_get("$a"),
            W::local_set("$l1"),
            W::local_get("$l1"),
            W::call("$cast_ref_to_i32_bool"),
            W::I32Eqz,
            W::r#if(vec![W::local_get("$b"), W::local_set("$l1")], None),
            W::local_get("$l1"),
            W::local_set("$l2"),
            W::local_get("$l2"),
            W::call("$cast_ref_to_i32_bool"),
            W::I32Eqz,
            W::r#if(vec![W::local_get("$c"), W::local_set("$l2")], None),
            W::local_get("$l2"),
            W::Drop,
        ]);
        assert_eq!(flatten_logical_chains(&mut f), 1);
        let text = f.to_string();
        assert!(!text.contains("local.get $l1") && !text.contains("local.set $l1"), "inner temporary should be fused away: {text}");
        assert_eq!(text.matches("call $cast_ref_to_i32_bool").count(), 2, "{text}");
    }

    #[test]
    fn flow_sensitive_boolean_and_string_facts_fold_tests() {
        let mut locals = crate::name_collections::NameSet::default();
        for n in ["$b1", "$b2", "$obj", "$key"] {
            locals.insert(n.into());
        }
        let mut body = vec![
            // $b1 = canonical bool; $b2 = $b1; ToBoolean($b2) -> ref.cast (ref i31); i31.get_u
            W::call("$strict_equal"),
            W::local_set("$b1"),
            W::local_get("$b1"),
            W::local_set("$b2"),
            W::local_get("$b2"),
            W::call("$cast_ref_to_i32_bool"),
            W::Drop,
            // $obj = create_object_literal(); ToBoolean($obj) -> i32.const 1
            W::call("$create_object_literal"),
            W::local_set("$obj"),
            W::local_get("$obj"),
            W::call("$cast_ref_to_i32_bool"),
            W::Drop,
            // for..in key null check refines NullableStringObj -> StringObj
            W::call("$fs_for_in_iterator_next"),
            W::local_tee("$key"),
            W::RefTest(WasmType::NullRef),
            W::br_if("$done"),
            W::local_get("$key"),
            W::call("$cast_ref_to_i32_bool"),
            W::Drop,
        ];
        let mut facts = FactMap::default();
        let (folded, falls) = boolean_tests_flow(&mut body, &locals, &mut facts, true, true);
        assert!(falls);
        assert!(folded >= 3, "expected >=3 folds, got {folded}");
        let mut f = WatFunction::new("t");
        f.set_body(body);
        let text = f.to_string();
        assert!(!text.contains("$cast_ref_to_i32_bool"), "all 3 ToBoolean calls should fold: {text}");
        assert!(text.contains("i31.get_u"), "{text}");
        assert!(text.contains("i32.const 1"), "{text}");
        assert!(text.contains("struct.get $String $length"), "{text}");
    }

    #[test]
    fn boolean_producers_and_redundant_to_boolean_elide_truthiness_tree() {
        let mut locals = crate::name_collections::NameSet::default();
        locals.insert("$flag".into());
        let mut body = vec![
            // operator_in -> i31.get_u
            W::call("$operator_in"),
            W::call("$cast_ref_to_i32_bool"),
            W::Drop,
            // fs_operator_in_named -> i31.get_u
            W::call("$fs_operator_in_named"),
            W::call("$cast_ref_to_i32_bool"),
            W::Drop,
            // instance_of -> i31.get_u
            W::call("$instance_of"),
            W::call("$cast_ref_to_i32_bool"),
            W::Drop,
            // fs_delete_property_raw + logical_not -> i31.get_u i32.eqz ref.i31
            W::call("$fs_delete_property_raw"),
            W::call("$logical_not"),
            W::Drop,
            // ToBoolean(instance_of(...)) -> elided completely
            W::call("$instance_of"),
            W::call("$ToBoolean"),
            W::local_set("$flag"),
            W::local_get("$flag"),
            W::call("$ToBoolean"),
            W::Drop,
            // fs_has_property_key -> ref.i31 -> cast_ref_to_i32_bool folds to direct i32
            W::call("$fs_has_property_key"),
            W::ref_i31(),
            W::call("$cast_ref_to_i32_bool"),
            W::Drop,
        ];
        let mut facts = FactMap::default();
        let (folded, falls) = boolean_tests_flow(&mut body, &locals, &mut facts, false, true);
        assert!(falls);
        assert_eq!(folded, 7, "all 7 boolean tests/elisions should fold");
        let mut f = WatFunction::new("t");
        f.set_body(body);
        let text = f.to_string();
        assert!(!text.contains("$cast_ref_to_i32_bool"), "{text}");
        assert!(!text.contains("$ToBoolean"), "{text}");
        assert!(!text.contains("$logical_not"), "{text}");
        assert_eq!(text.matches("i31.get_u").count(), 4, "{text}");
    }
}
