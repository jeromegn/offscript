//! Optional numeric entries for JavaScript callbacks imported by author Wasm.
//! Only Wasm-using source units request these; no runtime types or tables grow.
use anyhow::Result;
use std::collections::HashMap;
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W, WatModule};

pub(crate) const PREFIX: &str = "ferroscript.wasm-import/";

/// Make a separate all-Number entry. The ordinary JS body and its ABI stay
/// unchanged. The existing hint copier rejects arguments aliasing, patterns,
/// defaults, opaque instructions, suspension and protocol observers.
pub(crate) fn prepare(
    module: &mut WatModule,
    names: &[String],
    additions: bool,
    runtime: Option<&crate::numeric_locals::RuntimeArities>,
) -> Result<()> {
    let readers = crate::type_hints::protocol_readers(module);
    let mut entries = Vec::new();
    let mut generated = Vec::new();
    let mut sources = Vec::new();
    for name in names.iter().take(64) {
        let Some(original) = module.get_function(name) else {
            continue;
        };
        fn small(list: &[W], remaining: &mut usize) -> bool {
            for w in list {
                // A generic tail call returns one JS value and carries the
                // existing proper-tail-call budget rules. Keep that body on
                // its ordinary scalar path instead of changing its result ABI.
                if *remaining == 0 || matches!(w, W::ReturnCall(_)) {
                    return false;
                }
                *remaining -= 1;
                for child in tarnik_ast::rewrite::nested_lists(w) {
                    if !small(&child.borrow(), remaining) {
                        return false;
                    }
                }
            }
            true
        }
        if original.params.len() != 4 || !small(&original.body.borrow(), &mut 256) {
            continue;
        }
        fn reads(list: &[W], name: &str) -> bool {
            list.iter().any(|w| {
                matches!(w,W::LocalGet(n)if n.as_str()==name)
                    || tarnik_ast::rewrite::nested_lists(w)
                        .iter()
                        .any(|c| reads(&c.borrow(), name))
            })
        }
        if reads(
            &original.body.borrow(),
            original.params[1].0.as_ref().unwrap(),
        ) {
            continue;
        }
        sources.push((name.clone(), format!("${name}")));
        let hint = crate::type_hints::FunctionHint {
            facts: vec![Some(crate::type_hints::Fact::Number); 4],
            ..Default::default()
        };
        let Some(typed) =
            crate::type_hints::specialize(original, &hint, true, &readers, false, None)
        else {
            continue;
        };
        let Some(separate) = typed.separate else {
            continue;
        };
        if reads(&typed.body, original.params[1].0.as_ref().unwrap()) {
            continue;
        }
        let required = separate.required;
        let original_params = original.params.clone();
        let mut function = WatFunction::new(format!("{name}_wasm_numbers"));
        function.params = vec![(Some("$fs_import_callback".into()), T::Anyref)];
        for i in 0..4 {
            function.add_param(crate::type_hints::slot_number(i), &T::F64);
        }
        function.add_param(crate::type_hints::TYPED_COUNT, &T::I32);
        function.results = original.results.clone();
        function.locals = original.locals.clone();
        function.locals.extend(typed.locals);
        for (_, t) in original_params.iter().enumerate().filter(|(i, _)| *i != 2) {
            function.add_local_exact(t.0.clone().unwrap(), t.1.clone());
        }
        function.add_local_exact(crate::type_hints::TYPED_FUNCTION, T::ref_null("$Function"));
        let mut body = vec![
            W::local_get("$fs_import_callback"),
            W::ref_cast(T::r#ref("$Function")),
            W::local_tee(crate::type_hints::TYPED_FUNCTION),
            W::struct_get("$Function", "$scope"),
            W::local_set(original_params[0].0.clone().unwrap()),
        ];
        // The private entry receives only guaranteed numeric argument slots.
        // Remove the hint copier's tag/box alternative, not an author guard.
        let mut at = 0;
        while at < typed.body.len() {
            if let [W::LocalGet(slot), W::RefTest(t), W::I32Eqz, W::If { .. }] =
                typed.body.get(at..at + 4).unwrap_or(&[])
                && slot.starts_with("$fs_typed_r")
                && *t == T::r#ref(crate::addition_pairs::NUMBER_TAG_TYPE)
            {
                at += 4;
                continue;
            }
            body.push(typed.body[at].deep_clone());
            at += 1;
        }
        function.set_body(body);
        let entry = function.name.to_string();
        module.add_function(function);
        generated.push(entry.clone());
        entries.push((format!("${name}"), format!("${entry}"), required));
    }
    for (name, original) in sources {
        module.add_export(format!("{PREFIX}{name}/source"), "func", original);
    }
    for (original, entry, required) in &entries {
        module.add_export(
            format!(
                "{PREFIX}{}/numeric/{required}",
                original.trim_start_matches('$')
            ),
            "func",
            entry,
        );
    }
    if generated.is_empty() {
        return Ok(());
    }
    crate::numeric_locals::optimize(
        module,
        &generated,
        additions,
        &HashMap::new(),
        &Default::default(),
        runtime,
    )?;
    for entry in generated {
        // Numeric locals now leave numbers unboxed at returns. Preserve all
        // other JS values as the second result for ToWebAssemblyValue.
        let mut function = module.get_function(&entry).unwrap().clone();
        returns(&mut function.body.borrow_mut(), module);
        // Pure arithmetic does not read closure state. The hint copier keeps
        // the ordinary Scope prologue; remove it only when all its products
        // are unused. The adapter has already guarded the live Function.
        {
            let mut body = function.body.borrow_mut();
            if let [
                W::LocalGet(cb),
                W::RefCast(_),
                W::LocalTee(fn_local),
                W::StructGet(_, _),
                W::LocalSet(parent),
                W::LocalGet(parent_get),
                W::LocalSet(scope),
                rest @ ..,
            ] = &body[..]
            {
                if cb == "$fs_import_callback"
                    && parent == parent_get
                    && !uses(rest, &[parent, scope, fn_local])
                {
                    body.drain(..7);
                }
            }
        }
        let agnostic = pure(&function.body.borrow());
        function.results = vec![T::F64, T::Anyref];
        *module.get_function_mut(&entry).unwrap() = function;
        budget(module, &entry, true, agnostic);
    }
    Ok(())
}

// A deliberately small sufficient proof; unknown calls keep strictness setup.
fn pure(list: &[W]) -> bool {
    for w in list {
        if matches!(w,W::GlobalGet(n)|W::GlobalSet(n) if n=="$global_strict_mode")
            || matches!(w, W::Identifier(_) | W::CallRef(_) | W::CallIndirect { .. })
        {
            return false;
        }
        if let W::Call(n) = w {
            if !matches!(
                n.as_str(),
                "$arguments_declared"
                    | "$fs_call_result_split"
                    | "$fs_element_other"
                    | "$fs_element_value"
            ) {
                return false;
            }
        }
        if tarnik_ast::rewrite::nested_lists(w)
            .iter()
            .any(|c| !pure(&c.borrow()))
        {
            return false;
        }
        if matches!(w, W::Return | W::Throw(_)) {
            break;
        }
    }
    true
}
fn uses(list: &[W], names: &[&tarnik_ast::Name]) -> bool {
    list.iter().any(|w| {
        matches!(w,W::LocalGet(n)|W::LocalTee(n) if names.contains(&n))
            || matches!(w,W::Identifier(text) if names.iter().any(|n|text.contains(n.as_str())))
            || tarnik_ast::rewrite::nested_lists(w)
                .iter()
                .any(|c| uses(&c.borrow(), names))
    })
}

fn returns(body: &mut Vec<W>, module: &WatModule) {
    for w in body.iter() {
        for child in tarnik_ast::rewrite::nested_lists(w) {
            returns(&mut child.borrow_mut(), module);
        }
    }
    let mut at = 0;
    while at < body.len() {
        if body[at] == W::Return {
            if at > 0
                && (body[at - 1] == W::call("$new_number")
                    || body[at - 1] == W::call("$fs_box_number")
                    || body[at - 1] == W::StructNew("$Number".into()))
            {
                body[at - 1] = W::ref_null_any();
            } else if at > 0
                && matches!(&body[at-1],W::Call(n) if n.starts_with("$fs_pair_") && n.ends_with("_value") && module.get_function(&format!("{}_split",n.trim_end_matches("_value"))).is_some())
            {
                let W::Call(n) = &body[at - 1] else {
                    unreachable!()
                };
                body[at - 1] = W::call(format!("{}_split", n.trim_end_matches("_value")));
            } else {
                body.insert(at, W::call(crate::numeric_returns::SPLIT));
                at += 1;
            }
        }
        at += 1;
    }
}

/// A scalar reference/void bridge calls the already lowered scalar body.
/// It remains behind the live Function code/realm/PLAIN guard; its wrapper
/// preserves the callback's strictness and the ordinary call-depth budget.
pub(crate) fn scalar_bridges(module: &mut WatModule) {
    let sources: Vec<_> = module
        .exports
        .iter()
        .filter_map(|(name, kind, original)| {
            (kind == "func" && name.starts_with(PREFIX) && name.ends_with("/source")).then(|| {
                (
                    name.trim_end_matches("/source").to_owned(),
                    original.to_string(),
                )
            })
        })
        .collect();
    for (key, original) in sources {
        let scalar = format!("$fs_scalar_body_{}", original.trim_start_matches('$'));
        let Some(body) = module.get_function(scalar.trim_start_matches('$')) else {
            continue;
        };
        if body.params.len() != 8 || body.results != [T::Anyref] {
            continue;
        }
        // The vector table deduplicates argument adapters. Only its scalar
        // slot identifies this particular compiled function body.
        for (name, kind, target) in &mut module.exports {
            if kind == "func" && name == &format!("{key}/source") {
                *target = scalar.clone().into();
            }
        }
        let mut f = WatFunction::new(format!("{}_wasm_scalar", original.trim_start_matches('$')));
        for name in ["$callback", "$a", "$b"] {
            f.add_param(name, &T::Anyref);
        }
        f.add_param("$count", &T::I32);
        f.add_result(T::Anyref);
        f.set_body(vec![W::Identifier(crate::allocator::flat_body(&format!(
            "local.get $callback ref.cast (ref $Function) struct.get $Function $scope ref.null any local.get $a local.get $b ref.null any ref.null any local.get $count ref.null any call {scalar}")))]);
        let name = format!("${}", f.name);
        let original = f.name.to_string();
        module.add_function(f);
        budget(module, &original, false, false);
        module.add_export(format!("{key}/scalar"), "func", name);
    }
}

/// Exactly one ordinary JS call-depth frame, restored on every language throw.
/// No microtask checkpoint or host activation is added to a callback call.
fn budget(module: &mut WatModule, name: &str, count: bool, agnostic: bool) {
    let mut body = module.get_function(name).unwrap().clone();
    body.name = format!("{name}_body").into();
    let mut wrapper = WatFunction::new(name);
    wrapper.params = body.params.clone();
    wrapper.results = body.results.clone();
    wrapper.add_local_exact("$budget", T::I32);
    wrapper.add_local_exact("$previous_strict", T::I32);
    for (i, t) in body.results.iter().enumerate() {
        wrapper.add_local_exact(format!("$result{i}"), t.clone());
    }
    let params = body
        .params
        .iter()
        .map(|(n, _)| format!("local.get {}", n.as_ref().unwrap()))
        .collect::<Vec<_>>()
        .join(" ");
    let save = (0..body.results.len())
        .rev()
        .map(|i| format!("local.set $result{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let result = (0..body.results.len())
        .map(|i| format!("local.get $result{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let callback = body.params[0].0.as_ref().unwrap();
    let strict_enter = if agnostic {
        String::new()
    } else {
        format!(
            "global.get $global_strict_mode local.set $previous_strict local.get {callback} ref.cast (ref $Function) struct.get $Function $strict i32.const 1 i32.and global.set $global_strict_mode"
        )
    };
    let strict_leave = if agnostic {
        ""
    } else {
        "local.get $previous_strict global.set $global_strict_mode"
    };
    // The original marked scalar body counts itself. A newly generated numeric
    // body does not. Both restore the entering strictness on a language throw.
    let enter = if count {
        "global.get $fs_call_budget local.tee $budget i32.const 0 i32.le_s if global.get $fs_call_depth_exceeded_ref call_ref $fs_call_depth_type drop unreachable end local.get $budget i32.const 1 i32.sub global.set $fs_call_budget"
    } else {
        "global.get $fs_call_budget local.set $budget"
    };
    let leave = if count {
        "local.get $budget global.set $fs_call_budget"
    } else {
        ""
    };
    let unwind = "local.get $budget global.set $fs_call_budget";
    wrapper.set_body(vec![W::Identifier(crate::allocator::flat_body(&format!(
        "{enter} {strict_enter} block $escaped (result (ref exn)) try_table (catch_all_ref $escaped) {params} call ${} {save} {leave} {strict_leave} {result} return end unreachable end {unwind} {strict_leave} throw_ref",body.name)))]);
    module.add_function(body);
    *module.get_function_mut(name).unwrap() = wrapper;
}
