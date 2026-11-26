//! Numeric results at guarded direct calls, without copying the callee body.
//!
//! The numeric pass offers named calls to arithmetic consumers as element
//! pairs. call_protocol gives eligible sites the same identity/realm guard as
//! its ordinary direct calls. Only a reached, plain scalar body with an
//! immediately boxed numeric return gets another entry: its body moves there,
//! its ordinary entry materializes the result, and the numeric caller takes
//! the private tagged result immediately. No JS runs between return and read.
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W, WatModule};

pub(crate) const CALL: &str = "$fs_call_scalar_split";
pub(crate) const SPLIT: &str = "$fs_call_result_split";

pub(crate) fn install(module: &mut WatModule) {
    if !crate::numeric_locals::install_tagged_helpers(module) {
        return;
    }
    module.add_function(split_function(SPLIT));
    let mut call = module.get_function("fs_call_scalar").unwrap().clone();
    call.name = CALL.trim_start_matches('$').into();
    call.locals.clear();
    call.locals_counters.clear();
    call.results = vec![T::F64, T::Anyref];
    call.add_local_exact("$fs_call_result", T::Anyref);
    let mut body: Vec<_> = call
        .params
        .iter()
        .map(|(n, _)| W::local_get(n.as_ref().unwrap()))
        .collect();
    body.extend([
        W::call("$fs_call_scalar"),
        W::local_set("$fs_call_result"),
        // The ordinary JS ABI always materializes private numeric returns
        // in its adapter (`lower`). Only guarded direct numeric callers can
        // receive the private marker, and still use split_function below.
        // Avoid testing that marker on every ordinary dynamic numeric call.
        W::Identifier(crate::allocator::flat_body(
            "block $boxed (result (ref $Number))
               local.get $fs_call_result br_on_cast $boxed anyref (ref $Number)
               drop
               f64.const 0 local.get $fs_call_result call $fs_element_other
               return
             end
             struct.get $Number $value ref.null any",
        )),
    ]);
    call.set_body(body);
    module.add_function(call);
}

fn split_function(name: &str) -> WatFunction {
    let mut split = WatFunction::new(name.trim_start_matches('$'));
    split.add_param("$value", &T::Anyref);
    split.results = vec![T::F64, T::Anyref];
    split.add_instruction(W::Identifier(format!(
        "local.get $value ref.test (ref {})
         if
           global.get {} ref.null any return
         end
         (block $other
           (block $number (result (ref $Number))
             local.get $value br_on_cast $number anyref (ref $Number)
             drop br $other)
           struct.get $Number $value ref.null any return)
         f64.const 0 local.get $value call $fs_element_other",
        crate::addition_pairs::NUMBER_TAG_TYPE,
        crate::numeric_locals::TYPED_RESULT_NUMBER,
    )));
    split
}

/// Unit-local copies use the runtime's globals: no crossing to return a number
/// or read it immediately after the guarded call. Whole modules already inline
/// the runtime helpers.
pub(crate) fn direct_split(unit: bool) -> &'static str {
    if unit {
        "$fs_local_call_result_split"
    } else {
        SPLIT
    }
}

/// A unit's own result split (`direct_split`), for direct calls whose
/// callee returns ordinary values.
pub(crate) fn install_local_split(module: &mut WatModule) {
    let name = direct_split(true);
    if module.get_function(name.trim_start_matches('$')).is_none() {
        module.add_function(split_function(name));
    }
}

fn local_returns(module: &mut WatModule) {
    install_local_split(module);
    let mut number = WatFunction::new("fs_local_return_number");
    number.add_param("$number", &T::F64);
    number.add_result(T::Anyref);
    number.set_body(vec![
        W::local_get("$number"),
        W::global_set(crate::numeric_locals::TYPED_RESULT_NUMBER),
        W::global_get(crate::addition_pairs::NUMBER_TAG),
    ]);
    module.add_function(number);
    let mut sum = WatFunction::new("fs_local_return_sum");
    sum.add_param("$number", &T::F64);
    sum.add_param("$other", &T::Anyref);
    sum.add_result(T::Anyref);
    sum.set_body(vec![
        W::local_get("$other"),
        W::ref_test(T::NullRef),
        W::r#if(
            vec![
                W::local_get("$number"),
                W::call("$fs_local_return_number"),
                W::Return,
            ],
            None,
        ),
        W::local_get("$other"),
    ]);
    module.add_function(sum);
}

fn numeric_box(name: &str) -> Option<&'static str> {
    match name {
        "$new_number" | "$fs_box_number" => Some("$fs_return_number"),
        "$fs_pair_local_box" | "$fs_local_fs_pair_local_box" => Some("$fs_return_sum"),
        _ => None,
    }
}

/// The split variant of a pair helper that boxes its result
/// (`$fs_pair_add_sn_value` -> `$fs_pair_add_sn_split`), when the module has
/// it: returning its pair through `$fs_return_sum` skips the box.
fn split_pair(module: &WatModule, name: &str) -> Option<String> {
    let (local, rest) = match name.strip_prefix("$fs_local_fs_pair_") {
        Some(r) => (true, r),
        None => (false, name.strip_prefix("$fs_pair_")?),
    };
    let base = rest.strip_suffix("_value")?;
    if local {
        let local_split = format!("fs_local_fs_pair_{base}_split");
        if let Some(function) = module.get_function(&local_split)
            && function.results == [T::F64, T::Anyref]
        {
            return Some(format!("${local_split}"));
        }
    }
    let split = format!("fs_pair_{base}_split");
    let function = module.get_function(&split)?;
    (function.results == [T::F64, T::Anyref]).then(|| format!("${split}"))
}

/// No try/finally (a saved return could outlive a nested call), raw returns,
/// tail calls, or suspension. Other returns keep their ordinary JS value.
fn eligible(module: &WatModule, list: &[W], found: &mut bool) -> bool {
    for (i, w) in list.iter().enumerate() {
        if matches!(w, W::Try { .. } | W::ReturnCall(_)) {
            return false;
        }
        if let W::Identifier(text) = w
            && crate::call_arguments::raw_tokens(text).any(|token| token.starts_with("return"))
        {
            return false;
        }
        if list.get(i + 1) == Some(&W::Return)
            && (matches!(w, W::StructNew(ty) if ty == "$Number")
                || matches!(w, W::Call(n) if numeric_box(n).is_some() || split_pair(module, n).is_some()))
        {
            *found = true;
        }
        for child in tarnik_ast::rewrite::nested_lists(w) {
            if !eligible(module, &child.borrow(), found) {
                return false;
            }
        }
    }
    true
}

pub(crate) fn available(module: &WatModule, scalar: &str) -> bool {
    let Some(function) = module.get_function(scalar) else {
        return false;
    };
    let mut found = false;
    function.results == [T::Anyref] && eligible(module, &function.body.borrow(), &mut found) && found
}

fn rewrite(module: &WatModule, list: &tarnik_ast::InstructionsListWrapped, local: bool) {
    let returned = |name: &str| if local { name.replace("$fs_", "$fs_local_") } else { name.to_owned() };
    let mut list = list.borrow_mut();
    let mut i = 0;
    while i < list.len() {
        if list.get(i + 1) == Some(&W::Return) {
            match &list[i] {
                W::StructNew(ty) if ty == "$Number" => {
                    list[i] = W::call(returned("$fs_return_number"));
                }
                W::Call(name) => {
                    if let Some(boxed) = numeric_box(name) {
                        list[i] = W::call(returned(boxed));
                    } else if let Some(split) = split_pair(module, name) {
                        list[i] = W::call(split);
                        list.insert(i + 1, W::call(returned("$fs_return_sum")));
                        i += 1;
                    }
                }
                _ => {}
            }
        }
        for child in tarnik_ast::rewrite::nested_lists(&list[i]) {
            rewrite(module, &child, local);
        }
        i += 1;
    }
}

/// Return Numbers from a copy of a scalar body without boxing them, as
/// `lower` does for the body it moves.
pub(crate) fn return_numbers(module: &WatModule, function: &WatFunction, local: bool) {
    rewrite(module, &function.body, local);
}

pub(crate) fn body_name(scalar: &str) -> String {
    format!("{scalar}_numeric_return")
}

/// Move once, after all direct sites have been rewritten. The moved body keeps
/// its call-depth local; the small ordinary adapter does not count twice.
pub(crate) fn lower(
    module: &mut WatModule,
    scalars: &std::collections::BTreeSet<String>,
    local: bool,
) {
    if crate::timings::enabled() {
        eprintln!("[timings] numeric return bodies: {}", scalars.len());
    }
    if local && !scalars.is_empty() {
        local_returns(module);
    }
    for scalar in scalars {
        let mut body = module.get_function(scalar).unwrap().clone();
        body.name = body_name(scalar).into();
        rewrite(module, &body.body, local);
        let original = module.get_function_mut(scalar).unwrap();
        let mut adapter: Vec<_> = original
            .params
            .iter()
            .map(|(n, _)| W::local_get(n.as_ref().unwrap()))
            .collect();
        adapter.extend([
            W::call(format!("${}", body.name)),
            W::call(crate::numeric_locals::TYPED_RESULT),
        ]);
        original.set_body(adapter);
        original.locals.clear();
        original.locals_counters.clear();
        module.add_function(body);
    }
}
