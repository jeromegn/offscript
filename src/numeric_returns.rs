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
    let mut split = WatFunction::new(SPLIT.trim_start_matches('$'));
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
    module.add_function(split);
    let mut call = module.get_function("fs_call_scalar").unwrap().clone();
    call.name = CALL.trim_start_matches('$').into();
    call.locals.clear();
    call.locals_counters.clear();
    call.results = vec![T::F64, T::Anyref];
    let mut body: Vec<_> = call
        .params
        .iter()
        .map(|(n, _)| W::local_get(n.as_ref().unwrap()))
        .collect();
    body.extend([W::call("$fs_call_scalar"), W::call(SPLIT)]);
    call.set_body(body);
    module.add_function(call);
}

fn numeric_box(name: &str) -> Option<&'static str> {
    match name {
        "$new_number" | "$fs_box_number" => Some("$fs_return_number"),
        "$fs_pair_local_box" => Some("$fs_return_sum"),
        _ => None,
    }
}

/// No try/finally (a saved return could outlive a nested call), raw returns,
/// tail calls, or suspension. Other returns keep their ordinary JS value.
fn eligible(list: &[W], found: &mut bool) -> bool {
    for (i, w) in list.iter().enumerate() {
        if matches!(w, W::Try { .. } | W::Identifier(_) | W::ReturnCall(_)) {
            return false;
        }
        if matches!(w, W::Call(n) if numeric_box(n).is_some())
            && list.get(i + 1) == Some(&W::Return)
        {
            *found = true;
        }
        for child in tarnik_ast::rewrite::nested_lists(w) {
            if !eligible(&child.borrow(), found) {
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
    function.results == [T::Anyref] && eligible(&function.body.borrow(), &mut found) && found
}

fn rewrite(list: &tarnik_ast::InstructionsListWrapped) {
    let mut list = list.borrow_mut();
    for i in 0..list.len() {
        if list.get(i + 1) == Some(&W::Return)
            && let W::Call(name) = &list[i]
            && let Some(returned) = numeric_box(name)
        {
            list[i] = W::call(returned);
        }
        for child in tarnik_ast::rewrite::nested_lists(&list[i]) {
            rewrite(&child);
        }
    }
}

pub(crate) fn body_name(scalar: &str) -> String {
    format!("{scalar}_numeric_return")
}

/// Move once, after all direct sites have been rewritten. The moved body keeps
/// its call-depth local; the small ordinary adapter does not count twice.
pub(crate) fn lower(module: &mut WatModule, scalars: &std::collections::BTreeSet<String>) {
    if crate::timings::enabled() {
        eprintln!("[timings] numeric return bodies: {}", scalars.len());
    }
    for scalar in scalars {
        let original = module.get_function_mut(scalar).unwrap();
        let mut body = original.clone();
        body.name = body_name(scalar);
        rewrite(&body.body);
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
