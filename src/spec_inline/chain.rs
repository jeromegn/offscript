//! Inline through call chains that cross promoted units
//! (default on when late calls are enabled; `OFFSCRIPT_CHAIN_OPT=0` disables it).
//!
//! Functions are promoted in small batches, so most observed calls between
//! two of them leave the caller's unit, where the callee's body is not
//! available to `spec_inline`, `numeric_arguments` or `numeric_returns`. A
//! batch then also compiles private *clones* of a few small functions that it
//! was seen calling, and of the ones those call. A clone is an ordinary body
//! of the unit, except that:
//!
//! - it is never installed. No Function ever has its code index;
//! - a call site enters it (inlined, or by a direct call) only after checking
//!   that the live callee has the code index *published* for that source
//!   function, in the cell `$fs_external_code_<id>`, along with the usual
//!   realm, strictness and receiver tests (`call_protocol::inline_target`).
//!
//! The live closure still supplies the scope and receiver, so captured
//! bindings, imports and rebound callees behave as in the original body: both
//! are compiled from one source function for one scope layout, as the
//! interpreted and promoted bodies are. Every other callee makes the original
//! call. Inlined code has no effects before its last check, so a failed check
//! can run the whole clone. That call also fills the clone's own property
//! cells, which the published body would not.
//!
//! The selection depends only on the program and on feedback that already
//! names the unit's cache record.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use tarnik_ast::{Name, WasmType as T, WatFunction, WatInstruction as W, WatModule};

use crate::call_feedback::{Bodies, Snapshot};
use crate::lazy::{LazyRequest, Program};

/// Clones of one unit, and their source text.
const MAX_CLONES: usize = 32;
const MAX_UNIT_BYTES: usize = 6 * 1024;
const MAX_CLONE_BYTES: usize = 480;
/// Calls between a function of the batch and its deepest clone.
const MAX_DEPTH: usize = 3;

pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| match std::env::var("OFFSCRIPT_CHAIN_OPT").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => std::env::var("OFFSCRIPT_LATE_CALLS").as_deref() != Ok("0"),
    })
}

/// Whether a clone of `id` could plausibly be inlined. Cheap and textual: the
/// passes that use a clone prove everything they need from its code.
fn eligible(program: &Program, id: u32) -> Option<usize> {
    use jawsm::lazy::LazyKind::{Arrow, Declaration, Expression, Method};
    let function = program.function(id as usize)?;
    let candidate = &function.candidate;
    let (start, end) = (candidate.start, candidate.end);
    let size = end.checked_sub(start)? as usize;
    if !matches!(candidate.kind, Arrow | Declaration | Expression | Method)
        || size > MAX_CLONE_BYTES
        || !(0..=4).contains(&function.expected_arguments)
        || program.contexts.get(&id).is_some_and(|context| context.preparation.is_some())
    {
        return None;
    }
    let text = program.scripts.get(candidate.script as usize)?.text.get(start as usize..end as usize)?;
    const REJECTED: [&str; 14] = [
        "for(", "for (", "while(", "while (", "do{", "do {", "try{", "try {",
        "arguments", "eval", "yield", "await", "super", "import",
    ];
    if REJECTED.iter().any(|word| text.contains(word))
        || (candidate.kind == Arrow && text.contains("this"))
    {
        return None;
    }
    // A closure it creates cannot be inlined, and would be compiled again.
    let (arrows, functions) = (text.matches("=>").count(), text.matches("function").count());
    let own = match candidate.kind {
        Arrow => (1, 0),
        Method => (0, 0),
        _ => (0, 1),
    };
    (arrows <= own.0 && functions <= own.1).then_some(size)
}

struct Selection<'a> {
    program: &'a Program,
    ids: &'a [u32],
    chosen: BTreeSet<u32>,
    bytes: usize,
}

impl<'a> Selection<'a> {
    fn new(program: &'a Program, ids: &'a [u32]) -> Self {
        Self { program, ids, chosen: BTreeSet::new(), bytes: 0 }
    }

    /// Add the targets of `callers`, those called from most sites first.
    /// Returns the ones added.
    fn round(&mut self, callers: &[u32], calls: &Snapshot, allowed: impl Fn(u32) -> bool) -> Vec<u32> {
        let mut sites = BTreeMap::<u32, usize>::new();
        for site in callers.iter().filter_map(|id| calls.get(id)).flatten() {
            // Tagged built-ins and Wasm targets are not function ids.
            if !site.construct && site.target < 0x8000_0000
                && self.ids.binary_search(&site.target).is_err()
                && !self.chosen.contains(&site.target)
                && allowed(site.target)
            {
                *sites.entry(site.target).or_default() += 1;
            }
        }
        let mut ranked: Vec<_> = sites.into_iter().map(|(id, count)| (std::cmp::Reverse(count), id)).collect();
        ranked.sort_unstable();
        let limit = MAX_CLONES.min(4 + 2 * self.ids.len());
        let mut added = Vec::new();
        for (_, id) in ranked {
            if self.chosen.len() == limit { break; }
            let Some(size) = eligible(self.program, id) else { continue };
            if self.bytes + size > MAX_UNIT_BYTES { continue; }
            self.bytes += size;
            self.chosen.insert(id);
            added.push(id);
        }
        added
    }
}

/// On the Store's thread: add the call feedback of possible clones to a
/// batch's own, so that calls below the first level have known targets too.
/// Returns the functions that may be cloned.
pub(crate) fn extend(
    data: &[u8], directory: usize, base: u32, program: &Program, ids: &[u32], calls: &mut Snapshot,
) -> Vec<u32> {
    if calls.is_empty() { return Vec::new(); }
    let mut selection = Selection::new(program, ids);
    let mut frontier = Vec::new();
    for depth in 0..MAX_DEPTH {
        frontier = selection.round(if depth == 0 { ids } else { &frontier }, calls, |_| true);
        if frontier.is_empty() { break; }
        calls.extend(crate::call_feedback::snapshot(data, directory, base, program, &frontier));
    }
    selection.chosen.into_iter().collect()
}

/// The functions to clone into the unit of `ids`, sorted: those whose
/// published entry the unit can look up when it is linked.
pub(crate) fn select(request: &LazyRequest, ids: &[u32]) -> Vec<u32> {
    if request.call_feedback.is_empty()
        || !enabled()
        || !request.program.tiered
        || !request.program.batch_full_tier(request.batch)
        || !request.program.scripts.iter().all(|script| script.module)
    {
        return Vec::new();
    }
    let mut selection = Selection::new(&request.program, ids);
    let mut frontier = Vec::new();
    for depth in 0..MAX_DEPTH {
        frontier = selection.round(if depth == 0 { ids } else { &frontier }, &request.call_feedback, |id| request.compiled_call_targets.contains(&id));
        if frontier.is_empty() { break; }
    }
    selection.chosen.into_iter().collect()
}

/// Order `names` so that an inlineable body follows the ones it calls. Each
/// caller then sees its callees with their own calls already inlined, and a
/// chain of any depth collapses in one walk. Other bodies keep their order.
pub(crate) fn callees_first(names: &mut Vec<Name>, inlineable: &HashSet<&str>, feedback: &Bodies) {
    const PREFIX: &str = "fs_scalar_body_";
    let order = {
        let positions: HashMap<&str, usize> = names.iter().enumerate()
            .filter(|(_, name)| inlineable.contains(name.as_str()))
            .map(|(at, name)| (name.as_str().trim_start_matches(PREFIX), at)).collect();
        let mut seen = vec![false; names.len()];
        let mut order = Vec::with_capacity(names.len());
        let mut stack = Vec::new();
        for at in 0..names.len() {
            if seen[at] { continue; }
            stack.push((at, false));
            while let Some((at, done)) = stack.pop() {
                if done {
                    order.push(at);
                    continue;
                }
                if std::mem::replace(&mut seen[at], true) { continue; }
                stack.push((at, true));
                if !inlineable.contains(names[at].as_str()) { continue; }
                let sites = feedback.get(names[at].as_str().trim_start_matches(PREFIX));
                stack.extend(sites.into_iter().flat_map(|sites| sites.values())
                    .filter_map(|target| positions.get(target.body.as_str()))
                    .map(|&callee| (callee, false)));
            }
        }
        order
    };
    *names = order.into_iter().map(|at| names[at].clone()).collect();
}

/// The unit's top level creates a clone's Function only so that the call
/// protocol proves its body like any other, then drops it. `finish` removes
/// this again.
pub(crate) fn creation(wat: &str, strict: bool, length: i32) -> Vec<W> {
    vec![
        W::local_get("$scope"),
        W::ref_func(format!("${wat}")),
        W::ref_null_any(),
        W::call("$new_function"),
        W::i32_const(i32::from(strict)),
        W::call("$fs_function_with_strict"),
        W::i32_const(length),
        W::call("$fs_function_with_length"),
        W::Drop,
    ]
}

fn strip_creations(list: &mut Vec<W>) -> usize {
    let mut stripped = 0;
    let mut at = 0;
    while at < list.len() {
        let created = matches!(list.get(at..at + 9), Some([
            W::LocalGet(scope), code, W::RefNull(_), W::Call(new), W::I32Const(_), W::Call(strict),
            W::I32Const(_), W::Call(length), W::Drop,
        ]) if scope == "$scope" && code.i32_identity().is_some() && new == "$new_function"
            && strict == "$fs_function_with_strict" && length == "$fs_function_with_length");
        if created {
            list.drain(at..at + 9);
            stripped += 1;
        } else {
            at += 1;
        }
    }
    stripped
}

/// Every function that `list` calls or refers to.
fn references(list: &[W], visit: &mut impl FnMut(&str)) {
    for instruction in list {
        match instruction {
            W::Call(name) | W::ReturnCall(name) | W::RefFunc(name) => visit(name.as_str()),
            W::Identifier(text) => text.split(|c: char| c.is_whitespace() || c == '(' || c == ')')
                .filter(|token| token.starts_with('$')).for_each(&mut *visit),
            _ => {}
        }
        crate::late_cleanup::for_each_list(instruction, |list| references(list, visit));
    }
}

/// After the call protocol: drop the clones' creations, and the code of each
/// clone entry that nothing in the unit calls. Its table slot remains, so that
/// no code index moves. Returns the clones that still have a called body.
pub(crate) fn finish(module: &mut WatModule, clones: &[String]) -> usize {
    let stripped = module.get_function_mut("init").map_or(0, |init| strip_creations(&mut init.body.borrow_mut()));
    // Without that, a creation could still publish an entry: keep them all.
    if stripped != clones.len() { return clones.len(); }
    // The table entry and the scalar body. Anything else that was derived
    // from a clone (a Number entry, say) counts as a caller.
    let parts: HashSet<String> = clones.iter()
        .flat_map(|name| [name.clone(), format!("fs_scalar_body_{name}")]).collect();
    let mut used = HashSet::<String>::new();
    let mut pending = Vec::new();
    let scan = |function: &WatFunction, used: &mut HashSet<String>, pending: &mut Vec<String>| {
        references(&function.body.borrow(), &mut |name| {
            let name = name.trim_start_matches('$');
            if parts.contains(name) && used.insert(name.to_owned()) { pending.push(name.to_owned()); }
        });
    };
    for function in module.functions() {
        if !parts.contains(function.name.as_str().trim_start_matches('$')) {
            scan(function, &mut used, &mut pending);
        }
    }
    while let Some(name) = pending.pop() {
        if let Some(function) = module.get_function(&name) { scan(function, &mut used, &mut pending); }
    }
    for name in parts.iter().filter(|name| !used.contains(*name)) {
        if let Some(function) = module.get_function_mut(name) {
            function.set_body(vec![W::Identifier("unreachable".into())]);
            function.locals = Default::default();
        }
    }
    clones.iter().filter(|name| used.contains(&format!("fs_scalar_body_{name}"))).count()
}

/// Reads of module bindings for inlined bodies. The ordinary entries
/// (`module_sites`) throw for an uninitialized binding and call the runtime
/// for a cell that is not filled. These return `UNINIT_SENTINEL` instead, never
/// throw and write nothing but the unit's disposable copy of a constant.
pub(crate) const READ_PREFIX: &str = "$fs_chain_read_";
const READ: &str = "$fs_chain_read_binding";

/// The inlineable entry for the module read `name`.
pub(super) fn reader(module: &WatModule, name: &str) -> Option<String> {
    use crate::module_sites::{CONSTANT_PREFIX, LOCAL_READ};
    if !enabled() { return None; }
    let reader = if name == LOCAL_READ { READ.to_owned() } else { format!("{READ_PREFIX}{}", name.strip_prefix(CONSTANT_PREFIX)?) };
    module.get_function(&reader[1..]).is_some().then_some(reader)
}

/// The instructions that follow a call of such an entry: the value, unless it
/// is the sentinel, which leaves for `bail`.
pub(super) const READ_CHECK: usize = 4;
pub(super) fn read_check(slot: &str, bail: &str) -> [W; READ_CHECK] {
    [
        W::local_tee(slot),
        W::ref_test(T::r#ref("i31")),
        W::r#if(vec![
            W::local_get(slot), W::ref_cast(T::r#ref("i31")), W::I31GetU,
            W::I32Const(crate::module_sites::UNINIT_SENTINEL), W::I32Eq,
            W::r#if(vec![W::br(bail)], None),
        ], None),
        W::local_get(slot),
    ]
}

/// Before the call protocol inlines anything: an entry for each kind of module
/// read in the unit. `drop_unused_reads` removes those that no site took.
pub(crate) fn install_reads(module: &mut WatModule) {
    use crate::module_sites::{CONSTANT_PREFIX, LOCAL_READ, UNINIT_SENTINEL, WALK, locals};
    let params = [("$scope", T::r#ref("$Scope")), ("$name", T::I32), ("$cell", T::I32)];
    if module.get_function(&READ[1..]).is_some() { return; }
    let local = module.get_function(&LOCAL_READ[1..]).is_some();
    if local {
        // `LOCAL_READ`, whose value is already the sentinel for a binding
        // that is not initialized.
        crate::ecmascript::raw(module, &READ[1..], &params, Some(T::Anyref), &locals(), &format!(
            "block $slow
               local.get $cell i32.load local.tee $cache i32.const 0 i32.le_s br_if $slow
               {WALK}
               local.get $value ref.test (ref $ModuleImport) br_if $slow
               local.get $value return
             end
             i32.const {UNINIT_SENTINEL} ref.i31"));
    }
    let constants: Vec<(String, bool)> = module.functions().into_iter().filter_map(|function| {
        let name = format!("${}", function.name.as_str().trim_start_matches('$'));
        name.starts_with(CONSTANT_PREFIX).then_some(())?;
        // Only a linked unit's entries, whose empty copy is null.
        let global = module.globals.get(format!("{name}_value").as_str())?;
        matches!(global.init.as_slice(), [W::RefNull(_)]).then_some(())?;
        let mut import = false;
        references(&function.body.borrow(), &mut |callee| import |= callee == "$fs_module_read_at");
        (import || local).then_some((name, import))
    }).collect();
    for (name, import) in constants {
        let global = format!("{name}_value");
        let miss = if import {
            // Only the exporting record can vouch for the value. The ordinary
            // entry keeps it once that record has.
            format!("i32.const {UNINIT_SENTINEL} ref.i31")
        } else {
            format!("local.get $scope local.get $name local.get $cell call {READ} local.tee $value
                ref.test (ref i31) i32.eqz if local.get $value global.set {global} end
                local.get $value")
        };
        let reader = format!("{READ_PREFIX}{}", &name[CONSTANT_PREFIX.len()..]);
        crate::ecmascript::raw(module, &reader[1..], &params, Some(T::Anyref), &[("$value", T::Anyref)], &format!(
            "global.get {global} local.tee $value ref.is_null i32.eqz
             if local.get $value return end
             {miss}"));
    }
}

/// Remove the entries of `install_reads` that nothing calls.
pub(crate) fn drop_unused_reads(module: &mut WatModule) {
    let entry = |name: &str| name.trim_start_matches('$').starts_with(&READ_PREFIX[1..]);
    let mut used = HashSet::<String>::new();
    // A constant's entry calls the general one.
    for of_entry in [false, true] {
        for function in module.functions() {
            let name = function.name.as_str().trim_start_matches('$');
            if entry(name) != of_entry || of_entry && !used.contains(name) { continue; }
            let mut found = Vec::new();
            references(&function.body.borrow(), &mut |callee| if entry(callee) { found.push(callee.trim_start_matches('$').to_owned()) });
            used.extend(found);
        }
    }
    module.retain_defined_functions(|function| {
        let name = function.name.as_str().trim_start_matches('$');
        !entry(name) || used.contains(name)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call_feedback::Target;

    fn target(body: &str) -> Target {
        Target { body: body.into(), construct: false, protocol: false, arrow: false, clone_of: None }
    }

    #[test]
    fn chains_are_ordered_from_their_last_callee() {
        let mut names: Vec<Name> = ["top", "a", "b", "c", "loop"].iter()
            .map(|name| format!("fs_scalar_body_{name}").into()).collect();
        let inlineable = HashSet::from(["fs_scalar_body_a", "fs_scalar_body_b", "fs_scalar_body_c"]);
        // a -> b -> c -> a: a cycle must end, and `top` must not move.
        let feedback: Bodies = [("top", "a"), ("a", "b"), ("b", "c"), ("c", "a")].into_iter()
            .map(|(caller, callee)| (caller.to_owned(), BTreeMap::from([(1, target(callee))]))).collect();
        names.rotate_left(1); // The inlineable bodies come first, as after the stable sort.
        names.swap(3, 4);
        callees_first(&mut names, &inlineable, &feedback);
        let names: Vec<_> = names.iter().map(|name| name.as_str().trim_start_matches("fs_scalar_body_")).collect();
        assert_eq!(names, ["c", "b", "a", "top", "loop"]);
    }

    #[test]
    fn unused_clones_keep_only_their_table_entries() {
        let mut module = WatModule::new();
        let mut add = |name: &str, body: Vec<W>| {
            let mut function = WatFunction::new(name);
            function.set_body(body);
            module.add_function(function);
        };
        let created = |code: i32| {
            let mut list = creation("x", true, 1);
            list[1] = W::i32_const(code);
            list
        };
        add("init", [created(7), vec![W::Nop], created(8)].concat());
        add("fs_scalar_body_caller", vec![W::call("$fs_scalar_body_used")]);
        for name in ["used", "idle", "inner"] {
            add(name, vec![W::call(format!("$fs_scalar_body_{name}"))]);
        }
        add("fs_scalar_body_used", vec![W::r#if(vec![W::call("$fs_scalar_body_inner")], None)]);
        add("fs_scalar_body_idle", vec![W::Nop]);
        add("fs_scalar_body_inner", vec![W::Nop]);
        let clones = ["used", "idle", "inner"].map(String::from);
        // A creation that a pass rewrote leaves every clone as it was.
        let before = module.get_function("idle").unwrap().body.borrow().clone();
        assert_eq!(finish(&mut module, &clones), 3);
        assert_eq!(*module.get_function("idle").unwrap().body.borrow(), before);

        module.get_function_mut("init").unwrap().set_body([created(7), created(8), vec![W::Nop], created(9)].concat());
        assert_eq!(finish(&mut module, &clones), 2);
        let dead = [W::Identifier("unreachable".into())];
        let body = |name: &str| module.get_function(name).unwrap().body.borrow().clone();
        assert_eq!(body("init"), [W::Nop]);
        for name in ["used", "idle", "inner", "fs_scalar_body_idle"] { assert_eq!(body(name), dead, "{name}"); }
        for name in ["fs_scalar_body_used", "fs_scalar_body_inner"] { assert_ne!(body(name), dead, "{name}"); }
    }
}
