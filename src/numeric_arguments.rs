//! Number arguments at guarded direct calls (docs/typed-arrays.md).
//!
//! A scalar body whose prologue tests parameters for Number boxes and then
//! runs a typed copy of the rest of the body (a typed inline entry,
//! `type_hints::specialize`) gets another entry for the direct call sites
//! (`call_protocol::direct_calls`) that hold every tested argument as an f64:
//! it receives those arguments unboxed and runs only the typed copy, reading
//! the f64 where the copy read the box's value. The site keeps its identity
//! guard; a site with any other argument calls the scalar body as before, so
//! the entry runs exactly the code the scalar body would have run, without
//! allocating the boxes.
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W, WatModule};

const ARG: &str = "$fs_scalar_arg";
const NUMBER: &str = "$fs_scalar_number";

/// The entry of `scalar` (or of its numeric-return body) for Number
/// arguments.
pub(crate) fn entry_name(body: &str) -> String {
    format!("{}_numbers", body.trim_start_matches('$'))
}

/// One tested parameter: its argument slot, the anyref local the prologue
/// reads it into, and the `(ref $Number)` local of the typed copy.
struct Parameter {
    slot: u8,
    local: tarnik_ast::Name,
    typed: tarnik_ast::Name,
}

struct Plan {
    /// Top-level positions: the guard's start and its `if`.
    guard: usize,
    entry: usize,
    parameters: Vec<Parameter>,
}

fn number() -> T {
    T::r#ref("$Number")
}

fn slot(name: &str) -> Option<u8> {
    name.strip_prefix(ARG)?.parse().ok().filter(|slot| *slot < 4)
}

/// Visit every instruction at any depth with the list holding it and its
/// position; stops when `visit` returns false.
fn all(list: &[W], visit: &mut impl FnMut(&[W], usize) -> bool) -> bool {
    for (at, w) in list.iter().enumerate() {
        if !visit(list, at) {
            return false;
        }
        for child in tarnik_ast::rewrite::nested_lists(w) {
            if !all(&child.borrow(), visit) {
                return false;
            }
        }
    }
    true
}

fn names_local(w: &W, local: &str) -> bool {
    match w {
        W::LocalGet(name) | W::LocalSet(name) | W::LocalTee(name) => name == local,
        W::Identifier(text) => crate::call_arguments::raw_tokens(text).any(|token| token == local),
        _ => false,
    }
}

/// The parameters an inline entry's guard tests, from its last instruction
/// backwards: `local.get p ref.test (ref $Number)`, joined by `i32.and`.
fn guard(body: &[W], entry: usize) -> Option<(usize, Vec<tarnik_ast::Name>)> {
    let mut locals = Vec::new();
    let mut end = entry;
    loop {
        let joined = end > 0 && body[end - 1] == W::I32And;
        let test = end - usize::from(joined);
        match body.get(test.checked_sub(2)?..test)? {
            [W::LocalGet(local), W::RefTest(ty)] if *ty == number() => locals.push(local.clone()),
            _ => return None,
        }
        end = test - 2;
        if !joined {
            break;
        }
    }
    locals.reverse();
    Some((end, locals))
}

fn plan(function: &WatFunction) -> Option<Plan> {
    let body = function.body.borrow();
    let (entry, then) = body.iter().enumerate().find_map(|(at, w)| match w {
        W::If { then, r#else: None } => Some((at, then.clone())),
        _ => None,
    })?;
    let (start, locals) = guard(&body, entry)?;
    if locals.is_empty() || locals.len() > 4 {
        return None;
    }
    let then = then.borrow();
    // The typed copy casts each tested local first and always returns.
    let casts = 3 * locals.len();
    if then.len() <= casts || !matches!(then.last(), Some(W::Return)) {
        return None;
    }
    let mut parameters = Vec::new();
    for (i, local) in locals.iter().enumerate() {
        let [W::LocalGet(read), W::RefCast(ty), W::LocalSet(typed)] = &then[3 * i..3 * i + 3] else {
            return None;
        };
        if read != local || *ty != number() || function.locals.get(typed) != Some(&number())
            || function.locals.get(local) != Some(&T::Anyref)
        {
            return None;
        }
        // The prologue reads the argument into the local once, directly.
        let mut reads = body[..start].windows(2).enumerate().filter_map(|(at, pair)| match pair {
            [W::LocalGet(argument), W::LocalSet(set)] if set == local => Some((at, slot(argument)?)),
            _ => None,
        });
        let (_, slot) = reads.next()?;
        if reads.next().is_some() || parameters.iter().any(|p: &Parameter| p.slot == slot) {
            return None;
        }
        let argument = format!("{ARG}{slot}");
        // Neither the argument nor the local has any other use, in the
        // prologue or the typed copy; the original body after the entry
        // is not part of the new entry.
        let mut uses = 0;
        let prologue_ok = all(&body[..start], &mut |list, position| {
            let w = &list[position];
            if names_local(w, &argument) || names_local(w, local) {
                uses += 1;
            }
            true
        });
        if !prologue_ok || uses != 2 {
            return None;
        }
        parameters.push(Parameter { slot, local: local.clone(), typed: typed.clone() });
    }
    // In the typed copy: the boxes are only unwrapped, never passed on or
    // replaced, and no raw code could branch by depth or name them.
    let copy_ok = all(&then[casts..], &mut |list, position| {
        let w = &list[position];
        if let W::Identifier(text) = w
            && crate::call_arguments::raw_tokens(text).any(|token| token.starts_with("br") || token.starts_with(ARG))
        {
            return false;
        }
        if matches!(w, W::Br(label) | W::BrIf(label) if label.parse::<u32>().is_ok()) {
            return false;
        }
        if matches!(w, W::LocalGet(name) if name.starts_with(ARG)) {
            return false;
        }
        parameters.iter().all(|p| {
            if names_local(w, &p.local) {
                return false;
            }
            match w {
                W::LocalGet(name) if *name == p.typed => {
                    list.get(position + 1) == Some(&W::struct_get("$Number", "$value"))
                }
                _ => !names_local(w, &p.typed),
            }
        })
    });
    copy_ok.then_some(Plan { guard: start, entry, parameters })
}

/// The argument slots `scalar`'s Number entry takes unboxed (bit N: slot
/// N), when it can have one.
pub(crate) fn slots(module: &WatModule, scalar: &str) -> Option<u8> {
    let function = module.get_function(scalar)?;
    if function.results != [T::Anyref] {
        return None;
    }
    let plan = plan(function)?;
    Some(plan.parameters.iter().fold(0, |mask, p| mask | 1 << p.slot))
}

/// Strip the unwrapping of a typed local's box: the local holds the f64.
fn unwrap_reads(list: &[W], typed: &[tarnik_ast::Name]) -> Vec<W> {
    let mut out = Vec::with_capacity(list.len());
    let mut skip = false;
    for w in crate::call_arguments::detach(list) {
        if std::mem::take(&mut skip) {
            continue;
        }
        if let W::LocalGet(name) = &w
            && typed.contains(name)
        {
            skip = true;
        }
        for child in tarnik_ast::rewrite::nested_lists(&w) {
            let inner = unwrap_reads(&child.borrow(), typed);
            *child.borrow_mut() = inner;
        }
        out.push(w);
    }
    out
}

/// Build the Number entry of `source` (a scalar body, or the same body
/// with numeric returns) named `entry_name(source)`.
pub(crate) fn build(module: &WatModule, source: &str) -> Option<WatFunction> {
    let function = module.get_function(source)?;
    let plan = plan(function)?;
    let body = function.body.borrow();
    let mut entry = function.clone();
    entry.name = entry_name(source).into();
    for (name, ty) in &mut entry.params {
        if let Some(slot) = name.as_deref().and_then(slot)
            && plan.parameters.iter().any(|p| p.slot == slot)
        {
            *name = Some(format!("{NUMBER}{slot}").into());
            *ty = T::F64;
        }
    }
    let typed: Vec<_> = plan.parameters.iter().map(|p| p.typed.clone()).collect();
    for p in &plan.parameters {
        entry.locals.insert(p.typed.clone(), T::F64);
    }
    let mut out = crate::call_arguments::detach(&body[..plan.guard]);
    for p in &plan.parameters {
        let at = out
            .windows(2)
            .position(|pair| matches!(pair, [W::LocalGet(_), W::LocalSet(set)] if *set == p.local))?;
        out[at] = W::local_get(format!("{NUMBER}{}", p.slot));
        out[at + 1] = W::local_set(&p.typed);
    }
    let W::If { then, .. } = &body[plan.entry] else { return None };
    out.extend(unwrap_reads(&then.borrow()[3 * plan.parameters.len()..], &typed));
    drop(body);
    entry.set_body(out);
    Some(entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scalar(then_tail: Vec<W>) -> WatModule {
        let mut module = WatModule::default();
        let mut function = WatFunction::new("fs_scalar_body_a-1");
        function.add_param("$parentScope", &T::r#ref("$Scope"));
        function.add_param("$this", &T::Anyref);
        for i in 0..4 {
            function.add_param(format!("{ARG}{i}"), &T::Anyref);
        }
        function.add_param("$fs_scalar_count", &T::I32);
        function.add_param("$meta", &T::Anyref);
        function.add_result(T::Anyref);
        function.add_local_exact("$a", T::Anyref);
        function.add_local_exact("$b", T::Anyref);
        function.add_local_exact("$a_typed", number());
        function.add_local_exact("$b_typed", number());
        let mut then = vec![
            W::local_get("$a"),
            W::ref_cast(number()),
            W::local_set("$a_typed"),
            W::local_get("$b"),
            W::ref_cast(number()),
            W::local_set("$b_typed"),
        ];
        then.extend(then_tail);
        function.set_body(vec![
            W::local_get(format!("{ARG}1")),
            W::local_set("$a"),
            W::local_get(format!("{ARG}0")),
            W::local_set("$b"),
            W::local_get("$a"),
            W::ref_test(number()),
            W::local_get("$b"),
            W::ref_test(number()),
            W::I32And,
            W::r#if(then, None),
            W::local_get("$a"),
            W::Return,
        ]);
        module.add_function(function);
        module
    }

    fn sum() -> Vec<W> {
        vec![
            W::local_get("$a_typed"),
            W::struct_get("$Number", "$value"),
            W::local_get("$b_typed"),
            W::struct_get("$Number", "$value"),
            W::F64Add,
            W::call("$fs_box_number"),
            W::Return,
        ]
    }

    #[test]
    fn number_entry_reads_the_tested_arguments_unboxed() {
        let module = scalar(sum());
        assert_eq!(slots(&module, "fs_scalar_body_a-1"), Some(0b11));
        let entry = build(&module, "fs_scalar_body_a-1").unwrap();
        assert_eq!(entry.name.as_str(), "fs_scalar_body_a-1_numbers");
        assert_eq!(entry.params[2], (Some(format!("{NUMBER}0").into()), T::F64));
        assert_eq!(entry.params[3], (Some(format!("{NUMBER}1").into()), T::F64));
        assert_eq!(entry.locals.get(tarnik_ast::NameText::new("$a_typed")), Some(&T::F64));
        assert_eq!(
            *entry.body.borrow(),
            vec![
                W::local_get(format!("{NUMBER}1")),
                W::local_set("$a_typed"),
                W::local_get(format!("{NUMBER}0")),
                W::local_set("$b_typed"),
                W::local_get("$a_typed"),
                W::local_get("$b_typed"),
                W::F64Add,
                W::call("$fs_box_number"),
                W::Return,
            ]
        );
        // The original body is unchanged.
        assert_eq!(module.get_function("fs_scalar_body_a-1").unwrap().body.borrow().len(), 12);
    }

    #[test]
    fn number_entry_requires_unwrapped_boxes_and_a_returning_copy() {
        // The box is passed on.
        let mut passed = sum();
        passed.insert(0, W::local_get("$a_typed"));
        passed.insert(1, W::call("$retain"));
        assert_eq!(slots(&scalar(passed), "fs_scalar_body_a-1"), None);
        // The copy reads the untyped local.
        let mut untyped = sum();
        untyped.insert(0, W::local_get("$a"));
        untyped.insert(1, W::Drop);
        assert_eq!(slots(&scalar(untyped), "fs_scalar_body_a-1"), None);
        // The copy can fall through to the original body.
        let mut falls = sum();
        falls.pop();
        falls.push(W::Drop);
        assert_eq!(slots(&scalar(falls), "fs_scalar_body_a-1"), None);
    }
}
