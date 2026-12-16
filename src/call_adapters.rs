//! Share legacy JSArgs entries by argument-read shape. Code identity stays in
//! the Function's table index; the dispatcher publishes it immediately before
//! dispatch, and an adapter snapshots it before reading arguments.
use std::collections::{BTreeMap, BTreeSet};
use tarnik_ast::{InstructionsList, WatFunction, WatInstruction as W, WatModule, WasmType as T, Name, NameText};

const CODE: &str = "$fs_scalar_code";
const TABLE: &str = "$fs_js_code_table";

fn children(instruction: &W, mut f: impl FnMut(&mut InstructionsList)) {
    match instruction {
        W::Block { instructions, .. } | W::Loop { instructions, .. } => f(&mut instructions.borrow_mut()),
        W::If { then, r#else } => {
            f(&mut then.borrow_mut());
            if let Some(body) = r#else { f(&mut body.borrow_mut()); }
        }
        W::Try { try_block, catches, catch_all } => {
            f(&mut try_block.borrow_mut());
            for (_, body) in catches { f(&mut body.borrow_mut()); }
            if let Some(body) = catch_all { f(&mut body.borrow_mut()); }
        }
        _ => {}
    }
}

fn publish(list: &mut InstructionsList) {
    let mut at = 0;
    while at < list.len() {
        children(&list[at], |body| publish(body));
        match &mut list[at] {
            W::CallIndirect { table, .. } if table == TABLE => {
                if !matches!(list.get(at.wrapping_sub(1)), Some(W::GlobalGet(name)) if name == CODE) {
                    list.splice(at..at, [W::global_set(CODE), W::global_get(CODE)]);
                    at += 2;
                }
            }
            W::Identifier(text) if text.contains("call_indirect $fs_js_code_table") => {
                // Raw generic dispatch (the lazy entry, tier 0 creators and
                // islands, with or without a tail call). The code index is
                // already on top of the stack, just as for the AST.
                if let Some(published) = publish_raw(text) { *text = published; }
            }
            _ => {}
        }
        at += 1;
    }
}

/// Publish the code index before every raw dispatch through the JS code
/// table that does not already read it from the channel.
fn publish_raw(text: &str) -> Option<String> {
    const DISPATCH: &str = "call_indirect $fs_js_code_table";
    let published = format!("global.set {CODE} global.get {CODE} ");
    let mut out = String::with_capacity(text.len() + 2 * published.len());
    let mut rest = text;
    let mut changed = false;
    while let Some(at) = rest.find(DISPATCH) {
        let start = if rest[..at].ends_with("return_") { at - "return_".len() } else { at };
        out.push_str(&rest[..start]);
        if !out.trim_end().ends_with(&format!("global.get {CODE}")) {
            out.push_str(&published);
            changed = true;
        }
        out.push_str(&rest[start..at + DISPATCH.len()]);
        rest = &rest[at + DISPATCH.len()..];
    }
    out.push_str(rest);
    changed.then_some(out)
}

fn entry(width: usize, mask: u8, target: W) -> Vec<W> {
    let mut body = vec![W::local_get("$scope"), W::local_get("$this")];
    for slot in 0..width {
        if mask & (1 << slot) != 0 {
            body.extend([W::local_get("$arguments"), W::i32_const(slot as i32), W::call("$get_arguments_element")]);
        } else { body.push(W::ref_null_any()); }
    }
    body.extend([
        W::local_get("$arguments"), W::ArrayLen, W::local_get("$meta"), target,
        W::CallIndirect {
            table: if width == 4 { "$fs_scalar_code_table" } else { "$fs_wide_code_table" }.into(),
            signature: if width == 4 { "$fs_scalar_signature" } else { "$fs_wide_signature" }.into(),
        },
    ]);
    body
}

/// An exact structural match, not a function-name heuristic. Arbitrary direct
/// entries, budget prologues, tail recursion and observable arguments stay put.
fn shape(function: &WatFunction) -> Option<(usize, u8)> {
    if function.params.len() != 4 || !function.locals.is_empty() { return None; }
    let body = function.body.borrow();
    let W::CallIndirect { table, .. } = body.last()? else { return None; };
    let width = match table.as_str() {
        "$fs_scalar_code_table" => 4,
        "$fs_wide_code_table" => crate::wide_calls::WIDTH,
        _ => return None,
    };
    let params: [&str; 4] = [
        function.params[0].0.as_deref()?, function.params[1].0.as_deref()?,
        function.params[2].0.as_deref()?, function.params[3].0.as_deref()?,
    ];
    let mut instructions = body.iter();
    for param in &params[..2] {
        if !matches!(instructions.next(), Some(W::LocalGet(name)) if name == param) { return None; }
    }
    let mut mask = 0;
    for slot in 0..width {
        match instructions.next()? {
            W::RefNull(T::Anyref) => {},
            W::LocalGet(args) if args == params[2] => {
                if !matches!(instructions.next(), Some(W::I32Const(index)) if *index == slot as i32)
                    || !matches!(instructions.next(), Some(W::Call(name)) if name == "$get_arguments_element")
                { return None; }
                mask |= 1 << slot;
            }
            _ => return None,
        }
    }
    if !matches!(instructions.next(), Some(W::LocalGet(name)) if name == params[2])
        || !matches!(instructions.next(), Some(W::ArrayLen))
        || !matches!(instructions.next(), Some(W::LocalGet(name)) if name == params[3])
        || !matches!(instructions.next(), Some(W::I32Const(_) | W::GlobalGet(_)))
        || !matches!(instructions.next(), Some(W::CallIndirect { table: actual, signature })
            if actual == table && signature == if width == 4 { "$fs_scalar_signature" } else { "$fs_wide_signature" })
        || instructions.next().is_some()
    { return None; }
    Some((width, mask))
}

fn references(list: &[W], candidates: &BTreeSet<Name>, used: &mut BTreeSet<Name>) {
    for instruction in list {
        match instruction {
            W::Call(name) | W::ReturnCall(name) | W::RefFunc(name) if candidates.contains(name) => { used.insert(name.clone()); }
            W::Identifier(text) => {
                for token in text.split(|c: char| !(c.is_alphanumeric() || "$_-.".contains(c))) {
                    if candidates.contains(NameText::new(token)) { used.insert(token.into()); }
                }
            }
            _ => {}
        }
        // Read-only traversal: don't clone nested instruction lists.
        match instruction {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => references(&instructions.borrow(), candidates, used),
            W::If { then, r#else } => {
                references(&then.borrow(), candidates, used);
                if let Some(body) = r#else { references(&body.borrow(), candidates, used); }
            }
            W::Try { try_block, catches, catch_all } => {
                references(&try_block.borrow(), candidates, used);
                for (_, body) in catches { references(&body.borrow(), candidates, used); }
                if let Some(body) = catch_all { references(&body.borrow(), candidates, used); }
            }
            _ => {}
        }
    }
}

/// A runtime keeps its table's names: later unit passes use those names to find
/// built-in code indices. It still publishes CODE, for units' shared entries.
pub(crate) fn run(module: &mut WatModule, runtime: bool, base: usize) -> usize {
    if !module.function_tables.contains_key(NameText::new("$fs_scalar_code_table")) { return 0; }
    let mut replacements = BTreeMap::<Name, Name>::new();
    let mut shapes = BTreeSet::new();
    // Whole-module consumers can add direct calls to named legacy entries in
    // the finalization hook or in the public WAT artifact. Units own all their
    // dispatch sites, so only they can remove those entries safely.
    if !runtime && module.is_frozen("fs_call_scalar") {
        if let Some(table) = module.function_tables.get(NameText::new(TABLE)) {
            for (index, name) in table.functions.iter().enumerate() {
                if module.is_frozen(name.trim_start_matches('$')) { continue; }
                if let Some(function) = module.get_function(name) {
                    let body = function.body.borrow();
                    let target = body.get(body.len().saturating_sub(2));
                    let index = index + base;
                    let correct = target == Some(&W::i32_const(index as i32))
                        || (module.unit_table_base.is_some() && target == Some(&W::global_get(format!("$fs_unit_code_{index}"))));
                    if !correct { continue; }
                    let Some(shape) = shape(function) else { continue; };
                    shapes.insert(shape);
                    replacements.insert(name.clone(), format!("$fs_args_entry_{}_{}", shape.0, shape.1).into());
                }
            }
        }
    }
    for (width, mask) in shapes {
        let mut f = WatFunction::new(format!("fs_args_entry_{width}_{mask}"));
        f.add_param("$scope", &T::r#ref("$Scope"));
        f.add_param("$this", &T::Anyref);
        f.add_param("$arguments", &T::r#ref("$JSArgs"));
        f.add_param("$meta", &T::Anyref);
        f.add_result(T::Anyref);
        f.add_local_exact("$code", T::I32);
        let mut body = vec![W::global_get(CODE), W::local_set("$code")];
        body.extend(entry(width, mask, W::local_get("$code")));
        f.set_body(body);
        module.add_function(f);
    }
    if let Some(table) = module.function_tables.get_mut(NameText::new(TABLE)) {
        for name in &mut table.functions {
            if let Some(shared) = replacements.get(name) { *name = shared.clone(); }
        }
    }
    // Preserve any direct references (including raw WAT and other tables).
    let candidates = replacements.keys().cloned().collect();
    let mut used = BTreeSet::new();
    if !replacements.is_empty() {
        for f in module.functions() { references(&f.body.borrow(), &candidates, &mut used); }
        for (_, _, name) in &module.exports { used.insert(name.clone()); }
        for table in module.function_tables.values() { used.extend(table.functions.iter().cloned()); }
        for global in module.globals.values() { references(&global.init, &candidates, &mut used); }
        module.retain_defined_functions(|f| {
            let name = format!("${}", f.name);
            !replacements.contains_key(NameText::new(name.as_str())) || used.contains(NameText::new(name.as_str()))
        });
    }
    for f in module.functions_mut() { publish(&mut f.body.borrow_mut()); }
    replacements.len()
}

#[cfg(test)]
mod tests {
    #[test]
    fn raw_dispatch_publishes_the_code_index_once() {
        let set = "global.set $fs_scalar_code global.get $fs_scalar_code ";
        let raw = "local.get $creator call_indirect $fs_js_code_table (type $JSFunc) i32.wrap_i64 return_call_indirect $fs_js_code_table (type $JSFunc)";
        let once = super::publish_raw(raw).unwrap();
        assert_eq!(once, format!("local.get $creator {set}call_indirect $fs_js_code_table (type $JSFunc) i32.wrap_i64 {set}return_call_indirect $fs_js_code_table (type $JSFunc)"));
        assert_eq!(super::publish_raw(&once), None);
        assert_eq!(super::publish_raw("call_indirect $fs_scalar_code_table (type $fs_scalar_signature)"), None);
    }
}
