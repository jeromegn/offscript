//! Destructuring assignment uses the same iterator and property helpers as
//! bindings, while resolving each reference at its specified evaluation point.
use super::*;

/// A default and the name it gives an anonymous function.
type Default<'a, 'b> = (&'b Expression<'a>, Option<&'b str>);

fn maybe<'a, 'b>(p: &'b AssignmentTargetMaybeDefault<'a>) -> (&'b AssignmentTarget<'a>, Option<Default<'a, 'b>>) {
    match p {
        AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(p) => (&p.binding, Some((&p.init, inferred_target_name(&p.binding, p.span.start)))),
        p => (p.as_assignment_target().unwrap(), None),
    }
}
pub(super) fn supports(p: &AssignmentTarget<'_>) -> bool {
    if assignment_target(p).is_some() { return true; }
    match p {
        AssignmentTarget::CallExpression(call) => call_supported(call),
        AssignmentTarget::ArrayAssignmentTarget(p) => p.elements.iter().flatten().all(|p| { let (p, d) = maybe(p); supports(p) && d.is_none_or(|(d, _)| expression(d)) }) && p.rest.as_ref().is_none_or(|r| supports(&r.target)),
        AssignmentTarget::ObjectAssignmentTarget(p) => p.properties.iter().all(|p| match p {
            AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(p) => p.init.as_ref().is_none_or(expression),
            AssignmentTargetProperty::AssignmentTargetPropertyProperty(p) => {
                let (target, default) = maybe(&p.binding);
                (!p.computed || p.name.as_expression().is_some_and(expression)) && supports(target) && default.is_none_or(|(d, _)| expression(d))
            }
        }) && p.rest.as_ref().is_none_or(|r| supports(&r.target)),
        _ => false,
    }
}
impl WasmTranslator {
    fn oxc_assignment_reference(&mut self, place: Target<'_, '_>, value: &str)
        -> (InstructionsList, InstructionsList) {
        let first = self.current_function().locals.len();
        let (resolve, _, mut write) = self.oxc_reference(place, value, false);
        // Reference evaluation owns these nullable temporaries. Release them
        // once PutValue finishes instead of retaining receivers/environments
        // across a later suspension in this function. Source bindings are not
        // introduced by a reference expression and are outside this range.
        for (name, ty) in self.current_function().locals.iter().skip(first) {
            let null = match ty {
                WasmType::Anyref => Some(W::ref_null_any()),
                WasmType::Ref(_, tarnik_ast::Nullable::True) => Some(W::ref_null(ty.clone())),
                _ => None,
            };
            if let Some(null) = null { write.extend([null, W::local_set(name)]); }
        }
        (resolve, write)
    }
    fn oxc_assign_default(&mut self, mut value: InstructionsList, default: Option<Default<'_, '_>>) -> InstructionsList {
        if let Some((default, name)) = default {
            let selected = self.current_function().add_local("$assign_default", WasmType::Anyref);
            let mut fallback = self.oxc_named_expression(default, name);
            fallback.push(W::local_set(&selected));
            value.extend([W::local_set(&selected), W::local_get(&selected), W::RefTest(WasmType::NullRef), W::r#if(fallback, None),
                W::local_get(&selected), W::ref_null_any(), W::local_set(&selected)]);
        }
        value
    }
    fn oxc_assign_selected(&mut self, target: &AssignmentTarget<'_>, default: Option<Default<'_, '_>>, value: InstructionsList) -> InstructionsList {
        if let Some(place) = assignment_target(target) { self.oxc_assign_leaf(place, default, value) }
        else {
            let value = self.oxc_assign_default(value, default);
            self.oxc_assignment_pattern(target, value)
        }
    }
    fn oxc_assign_leaf(&mut self, place: Target<'_, '_>, default: Option<Default<'_, '_>>, value: InstructionsList) -> InstructionsList {
        let selected = self.current_function().add_local("$assign_selected", WasmType::Anyref);
        let (mut code, write) = self.oxc_assignment_reference(place, &selected);
        code.extend(self.oxc_assign_default(value, default));
        code.push(W::local_set(&selected)); code.extend(write);
        code.extend([W::ref_null_any(), W::local_set(selected)]);
        code
    }
    pub(super) fn oxc_assignment_pattern(&mut self, target: &AssignmentTarget<'_>, value: InstructionsList) -> InstructionsList {
        if let AssignmentTarget::CallExpression(call) = target {
            return self.oxc_invalid_call_target(call);
        }
        if let Some(place) = assignment_target(target) { return self.oxc_assign_leaf(place, None, value); }
        match target {
            AssignmentTarget::ObjectAssignmentTarget(p) => {
                let source = self.current_function().add_local("$assign_source", WasmType::Anyref);
                let excluded = (p.rest.is_some() && !p.properties.is_empty()).then(|| self.current_function().add_local("$assign_excluded", WasmType::Anyref));
                let mut code = value;
                code.extend([W::local_set(&source), W::local_get(&source), W::call("$fs_object_pattern_require")]);
                if let Some(excluded) = &excluded { code.extend([W::ref_null_any(), W::i32_const(p.properties.len() as i32), W::array_new("$AnyrefArray"), W::local_set(excluded)]); }
                for (index, property) in p.properties.iter().enumerate() {
                    let (key, dynamic) = match property {
                        AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(p) => (Some(self.oxc_key(p.binding.name.as_str())), None),
                        AssignmentTargetProperty::AssignmentTargetPropertyProperty(p) => {
                            let key = self.oxc_static_property_key(&p.name, p.computed);
                            let dynamic = key.is_none().then(|| {
                                let key = self.current_function().add_local("$assign_key", WasmType::Anyref);
                                code.extend(self.oxc_expression(p.name.as_expression().unwrap()));
                                code.extend([W::call("$ToPropertyKey"), W::local_set(&key)]); key
                            });
                            (key, dynamic)
                        }
                    };
                    let mut selected = vec![W::local_get(&source)];
                    if let Some(key) = key.filter(|_| excluded.is_none()) {
                        selected.extend([self.module.data_address(key), W::call("$get_property_value")]);
                    } else {
                        if let Some(key) = key { selected.extend([self.module.data_address(key), W::call("$offset_to_string")]); }
                        else { let key = dynamic.as_ref().unwrap(); selected.extend([W::local_get(key), W::ref_null_any(), W::local_set(key)]); }
                        if let Some(excluded) = &excluded { selected.extend([W::local_get(excluded), W::ref_cast(WasmType::r#ref("$AnyrefArray")), W::i32_const(index as i32), W::call("$fs_destructure_get_property")]); }
                        else { selected.push(W::call("$get_property_or_array_value")); }
                    }
                    match property {
                        AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(p) => code.extend(self.oxc_assign_leaf(Target::Identifier(p.binding.name.as_str()), p.init.as_ref().map(|init| (init, Some(p.binding.name.as_str()))), selected)),
                        AssignmentTargetProperty::AssignmentTargetPropertyProperty(p) => { let (target, default) = maybe(&p.binding); code.extend(self.oxc_assign_selected(target, default, selected)); }
                    }
                }
                if let Some(rest) = &p.rest {
                    let mut value = vec![W::local_get(&source)];
                    if let Some(excluded) = &excluded { value.extend([W::local_get(excluded), W::ref_cast(WasmType::r#ref("$AnyrefArray")), W::call("$fs_copy_object_rest")]); }
                    else { value.push(W::call("$fs_copy_object_rest_empty")); }
                    code.extend(self.oxc_assignment_pattern(&rest.target, value));
                }
                code.extend([W::ref_null_any(), W::local_set(&source)]);
                if let Some(excluded) = excluded { code.extend([W::ref_null_any(), W::local_set(excluded)]); }
                code
            }
            AssignmentTarget::ArrayAssignmentTarget(p) => {
                let source = self.current_function().add_local("$assign_source", WasmType::Anyref);
                let iterator = self.current_function().add_local("$assign_iterator", WasmType::Anyref);
                let next = self.current_function().add_local("$assign_next", WasmType::Anyref);
                let step = self.current_function().add_local("$assign_step", WasmType::Anyref);
                let selected = self.current_function().add_local("$assign_value", WasmType::Anyref);
                let done = self.current_function().add_local("$assign_done", WasmType::I32);
                let mut code = value;
                code.extend([W::local_set(&source), W::i32_const(1), W::local_set(&done)]);
                let mut bindings = vec![W::local_get(&source),
                    // An elision calls next with the iterator itself.
                    W::call(if p.elements.iter().any(Option::is_none) { "$get_iterator" } else { "$fs_loop_iterator" }), W::local_set(&iterator), W::ref_null_any(), W::local_set(&source),
                    W::local_get(&iterator), W::call("$get_iterator_next_method"), W::local_set(&next), W::i32_const(0), W::local_set(&done)];
                for element in &p.elements {
                    if element.is_none() { self.ensure_pattern_elision_step(); }
                    let (resolve, write, default) = if let Some(element) = element {
                        let (target, default) = maybe(element);
                        if let Some(place) = assignment_target(target) {
                            let (resolve, write) = self.oxc_assignment_reference(place, &selected);
                            (resolve, Some(write), default)
                        } else { (vec![], None, default) }
                    } else { (vec![], None, None) };
                    bindings.extend(resolve);
                    bindings.extend(Self::pattern_iterator_step(&iterator, &next, &done, &step, &selected, element.is_some()));
                    if let Some(element) = element {
                        let value = self.oxc_assign_default(vec![W::local_get(&selected)], default);
                        if let Some(write) = write { bindings.extend(value); bindings.push(W::local_set(&selected)); bindings.extend(write); }
                        else { bindings.extend(self.oxc_assignment_pattern(maybe(element).0, value)); }
                    }
                }
                let rest_array = p.rest.as_ref().map(|rest| {
                    let array = self.current_function().add_local("$assign_rest", WasmType::Anyref);
                    let break_label = self.fresh_block_name(); let loop_label = format!("{break_label}_loop");
                    let mut consume = vec![W::i32_const(0), W::call("$create_array"), W::local_set(&array)];
                    let mut iteration = vec![W::local_get(&done), W::br_if(&break_label)];
                    iteration.extend(Self::pattern_iterator_step(&iterator, &next, &done, &step, &selected, true));
                    iteration.extend([W::local_get(&done), W::br_if(&break_label), W::local_get(&array), W::ref_cast(WasmType::r#ref("$Array")), W::local_get(&selected), W::call("$fs_spread_append"), W::br(&loop_label)]);
                    consume.push(W::block(&break_label, Signature::default(), vec![W::r#loop(&loop_label, iteration)])); consume.push(W::local_get(&array));
                    bindings.extend(self.oxc_assignment_pattern(&rest.target, consume)); array
                });
                code.extend(crate::finally::lower_with_completion(self.current_function(), bindings, |kind| {
                    let mut cleanup = Vec::new();
                    for local in [&source, &next, &step, &selected] { cleanup.extend([W::ref_null_any(), W::local_set(local)]); }
                    if let Some(array) = rest_array { cleanup.extend([W::ref_null_any(), W::local_set(array)]); }
                    cleanup.extend([W::local_get(&done), W::I32Eqz, W::r#if(vec![W::local_get(&iterator), W::ref_null_any(), W::local_set(&iterator),
                        W::local_get(kind), W::i32_const(2), W::I32Eq, W::call("$fs_iterator_close")], Some(vec![W::ref_null_any(), W::local_set(&iterator)]))]); cleanup
                })); code
            }
            _ => unreachable!("supported assignment pattern"),
        }
    }
}
