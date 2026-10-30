//! Resolve function bindings in the generic JS backend, after var hoisting.
//!
//! Ordinary functions with var/parameter/function bindings use Wasm locals and
//! indexed closure cells, including functions that need an arguments object.
//! A second path promotes uncaptured function bindings in functions with lexical
//! or exception scopes, and caches the remaining unshadowed mutable cells.
//! Lexical/catch bindings and their scope lifetimes remain unchanged.
//! Legacy suspension and unfamiliar scope operations keep the original path;
//! native HTTP async lowering can spill promoted locals into its GC frame.
//!
//! Uncaptured values live in Wasm locals. Captured values occupy fixed slots in
//! their owning Scope; descendants cache that owner at entry. Optimized and
//! unoptimized descendants share the same packed storage. Globals keep their
//! dynamic lookup semantics.
use std::collections::{BTreeMap, BTreeSet};

use tarnik_ast::{
    InstructionsList, InstructionsListWrapped, WasmType, WatFunction, WatInstruction as W,
    WatModule, cursor::InstructionsCursor,
};

#[derive(Default)]
struct Function {
    eligible: bool,
    ordinary_entry: bool,
    owns_arguments: bool,
    needs_arguments: bool,
    root_bindings: BTreeSet<i32>,
    shadowed: BTreeSet<i32>,
    scope_snapshots: BTreeSet<String>,
    declarations: BTreeMap<i32, i32>,
    uses: BTreeSet<i32>,
    /// Bindings whose address is materialized by `$fs_resolve_binding`. The
    /// full-function rewrite turns reference reads and writes of its own
    /// bindings into the same local or cell accesses as ordinary ones. The
    /// fallback keeps them in Scope storage: compound assignments can read and
    /// write the reference without passing through the ordinary helpers.
    resolved_bindings: BTreeSet<i32>,
    children: BTreeSet<String>,
    parents: BTreeSet<String>,
    free: BTreeSet<i32>,
    opaque: bool,
    captures: BTreeMap<i32, usize>,
    scope_gets: usize,
    known_scope_gets: usize,
    scope_sets: usize,
    known_scope_sets: usize,
    /// Why the function keeps its Scope, and why it is opaque (the first
    /// reason found; reported by binding_report).
    why: Option<&'static str>,
    opaque_why: Option<String>,
    /// Calls that take the scope as an argument the pass does not model
    /// (collected only for binding_report).
    unfamiliar: BTreeSet<String>,
}

impl Function {
    /// The function keeps its own Scope and its lexical/catch environments.
    fn ineligible(&mut self, why: &'static str) {
        self.eligible = false;
        self.why.get_or_insert(why);
    }

    /// Its bindings may be reached by name from code the pass cannot see.
    fn make_opaque(&mut self, why: &'static str) {
        self.ineligible(why);
        self.opaque = true;
        self.opaque_why.get_or_insert_with(|| why.to_owned());
    }
}

#[derive(Default, Debug)]
pub(crate) struct Stats {
    pub functions: usize,
    pub locals: usize,
    pub captured: usize,
    pub environments: usize,
    pub arguments_functions: usize,
    pub cached_functions: usize,
    pub cached_bindings: usize,
    pub cached_reads: usize,
    pub cached_writes: usize,
    pub fallback_local_functions: usize,
    pub fallback_locals: usize,
    pub elided_fallback_arguments: usize,
    pub skipped_scope_reads: usize,
}

/// Visit every instruction with the cursor at it; `visit` also gets the
/// instruction, as it was before `visit` ran.
fn walk(
    cursor: &mut InstructionsCursor<'_>,
    visit: &mut impl FnMut(&mut InstructionsCursor<'_>, &W),
) {
    while let Some(instruction) = cursor.next() {
        visit(cursor, &instruction);
        if instruction.is_block_type() {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                walk(cursor, visit);
            }
            cursor.exit_block();
        }
    }
}

fn scope_argument(args: &[InstructionsList]) -> bool {
    args.first().is_some_and(|a| a == &[W::local_get("$scope")])
}

fn identifier(args: &[InstructionsList]) -> Option<i32> {
    match args.get(1)?.as_slice() {
        [W::I32Const(id)] => Some(*id),
        _ => None,
    }
}

/// Exception and loop lowering save/restore a scope in a dedicated local.
/// Accept only snapshots whose every use is a save, restore or catch-scope
/// creation; an unfamiliar escape still disables binding optimization.
fn scope_snapshots(cursor: &mut InstructionsCursor<'_>) -> BTreeSet<String> {
    let mut snapshots = BTreeSet::new();
    let mut invalid = BTreeSet::new();
    walk(cursor, &mut |cursor, instruction| {
        let (W::LocalGet(name) | W::LocalSet(name) | W::LocalTee(name)) = instruction else {
            return;
        };
        if !name.starts_with("$try_scope-")
            && !name.starts_with("$iteration_scope-")
            && !name.starts_with("$block_scope-")
            && !name.starts_with("$for_lexical_outer-")
            && !name.starts_with("$for_of_scope-")
            && !name.starts_with("$for_in_scope-")
        {
            return;
        }
        let list = cursor.current_instructions_list();
        let list = list.borrow();
        let at = cursor.current_position();
        let valid = match instruction {
            W::LocalSet(_) => at > 0 && list[at - 1] == W::local_get("$scope"),
            // A block saves its outer scope while creating its own.
            W::LocalTee(_) => {
                at > 0
                    && list[at - 1] == W::local_get("$scope")
                    && list.get(at + 1) == Some(&W::call("$new_scope"))
                    && list.get(at + 2) == Some(&W::local_set("$scope"))
            }
            W::LocalGet(_) => {
                list.get(at + 1) == Some(&W::local_set("$scope"))
                    || (list.get(at + 1) == Some(&W::call("$new_scope"))
                        && list.get(at + 2) == Some(&W::local_set("$scope")))
            }
            _ => false,
        };
        if valid {
            snapshots.insert(name.clone());
        } else {
            invalid.insert(name.clone());
        }
    });
    snapshots.difference(&invalid).cloned().collect()
}

fn analyze(cursor: &mut InstructionsCursor<'_>, instruction: &W, info: &mut Function) {
    match instruction {
        W::LocalGet(name) if name == "$scope" => {
            info.scope_gets += 1;
            let list = cursor.current_instructions_list();
            if let Some(W::LocalSet(local) | W::LocalTee(local)) =
                list.borrow().get(cursor.current_position() + 1)
            {
                if info.scope_snapshots.contains(local) {
                    info.known_scope_gets += 1;
                } else if crate::binding_report::enabled() {
                    let base = local.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end_matches('-');
                    info.unfamiliar.insert(format!("snapshot {base}"));
                }
            }
        }
        W::LocalSet(name) if name == "$scope" => {
            info.scope_sets += 1;
            let list = cursor.current_instructions_list();
            if let Some(W::LocalGet(local)) = cursor
                .current_position()
                .checked_sub(1)
                .and_then(|at| list.borrow().get(at).cloned())
                && info.scope_snapshots.contains(&local)
            {
                info.known_scope_sets += 1;
            }
        }
        W::LocalTee(name) if name == "$scope" => info.make_opaque("scope tee"),
        W::RefFunc(name) => {
            info.children.insert(name.trim_start_matches('$').into());
        }
        W::Try { .. } => info.ineligible("try"),
        W::Call(name) => {
            // A predeclared lexical binding holds a private uninitialized
            // sentinel until its declaration runs. Like any lexical binding it
            // stays in its Scope, read through the checked helpers: the function
            // takes the fallback path, which never promotes or caches a shadowed
            // name, so its var and parameter bindings can still become locals.
            // Renamed lexical bindings that stayed in their Scope (see
            // lexical_locals.rs) are predeclared the same way.
            if name == "$fs_predeclare_lexical" || name == "$fs_predeclare_local_lexical" {
                let args = cursor.get_call_arguments().unwrap();
                match identifier(&args).filter(|_| scope_argument(&args)) {
                    Some(id) => {
                        info.known_scope_gets += 1;
                        info.ineligible("lexical declaration");
                        info.shadowed.insert(id);
                    }
                    None => info.make_opaque("dynamic lexical declaration"),
                }
                return;
            }
            // Predeclared parameters are root bindings that read the sentinel
            // before initialization; keep their checked scope access. Direct
            // eval code resolves this function's bindings, and its
            // ancestors', through the scope chain: keep them all in Scopes.
            // Code inside `with` resolves names through the scope chain by
            // name (jawsm::object_environments), as direct eval code does.
            if name == "$fs_predeclare_parameter"
                || name == "$fs_predeclare_global_lexical"
                || name == "$fs_direct_eval"
                || name == "$fs_module_environment"
                || name.starts_with("$fs_with_")
            {
                info.make_opaque(match name.as_str() {
                    "$fs_predeclare_parameter" => "parameter TDZ",
                    "$fs_predeclare_global_lexical" => "global lexical",
                    "$fs_direct_eval" => "direct eval",
                    "$fs_module_environment" => "module environment",
                    _ => "with",
                });
                return;
            }
            let binding = matches!(
                name.as_str(),
                "$declare_variable"
                    | "$assign_variable"
                    | "$get_variable"
                    | "$get_variable_for_typeof"
            );
            let resolves_binding = name == "$fs_resolve_binding";
            let scope_operation = matches!(
                name.as_str(),
                "$new_scope" | "$extract_parent_scope" | "$new_function" | "$declare_arguments"
            );
            // Arrow functions can read the enclosing arguments binding. A
            // function owns one only when its translated body emits this
            // declaration; the recursive walk also sees nested setup blocks.
            if name == "$declare_arguments" {
                info.owns_arguments = true;
            }
            if !binding && !scope_operation && !resolves_binding {
                if crate::binding_report::enabled()
                    && cursor
                        .get_call_arguments()
                        .is_some_and(|args| args.iter().any(|arg| arg == &[W::local_get("$scope")]))
                {
                    info.unfamiliar.insert(name.clone());
                }
                return;
            }
            let args = cursor.get_call_arguments().unwrap();
            if resolves_binding {
                // Binding references escape the ordinary read/write helpers.
                // Track static IDs and keep those bindings scope backed. A
                // dynamic ID or unfamiliar scope operand cannot be modeled.
                if args.len() != 2 || !scope_argument(&args) {
                    info.make_opaque("reference in another scope");
                    return;
                }
                info.known_scope_gets += 1;
                let Some(id) = identifier(&args) else {
                    info.make_opaque("dynamic reference");
                    return;
                };
                info.resolved_bindings.insert(id);
                info.uses.insert(id);
                return;
            }
            if scope_argument(&args) {
                info.known_scope_gets += 1;
            } else {
                let entry_scope =
                    name == "$new_scope" && args == [vec![W::local_get("$parentScope")]];
                let snapshot_scope = name == "$new_scope"
                    && matches!(args.as_slice(), [arg] if matches!(arg.as_slice(),
                        [W::LocalGet(local)] if info.scope_snapshots.contains(local)));
                // A block saves its outer scope while creating its own; the
                // `local.get $scope` was already counted with the snapshot.
                // (The cursor lists an argument's instructions in either order.)
                let block_scope = name == "$new_scope"
                    && matches!(args.as_slice(), [arg] if matches!(arg.as_slice(),
                        [W::LocalGet(scope), W::LocalTee(local)] | [W::LocalTee(local), W::LocalGet(scope)]
                            if scope == "$scope" && info.scope_snapshots.contains(local)));
                if block_scope {
                    info.ineligible("block scope");
                } else if snapshot_scope {
                    info.ineligible("snapshot scope");
                } else if !entry_scope {
                    info.make_opaque(if name == "$new_scope" {
                        "unfamiliar new scope"
                    } else {
                        "binding operation on another scope"
                    });
                }
            }
            if name == "$new_scope" || name == "$extract_parent_scope" {
                let list = cursor.current_instructions_list();
                if list.borrow().get(cursor.current_position() + 1) == Some(&W::local_set("$scope"))
                {
                    info.known_scope_sets += 1;
                } else {
                    info.make_opaque("scope escapes");
                }
            }
            if binding {
                let Some(id) = identifier(&args) else {
                    info.make_opaque("dynamic name");
                    return;
                };
                if name == "$declare_variable" {
                    if let [W::I32Const(flag @ (4 | 8 | 16))] = args[3].as_slice() {
                        *info.declarations.entry(id).or_default() |= flag;
                        if cursor.is_in_top_level_block() {
                            info.root_bindings.insert(id);
                        } else {
                            info.shadowed.insert(id);
                        }
                        // A parameter in a nested region is a catch binding.
                        if *flag == 8 && !cursor.is_in_top_level_block() {
                            info.ineligible("catch parameter");
                        }
                    } else {
                        info.ineligible("lexical initialization");
                        info.shadowed.insert(id);
                    }
                } else {
                    info.uses.insert(id);
                }
            }
        }
        _ => {}
    }
}

/// The reference is relative to the captured parent environment, not the
/// function's own environment. Empty lexical environments contribute no hop.
fn outer_slot(
    name: &str,
    id: i32,
    functions: &BTreeMap<String, Function>,
) -> Option<(usize, usize)> {
    let mut current = name;
    let mut depth = 0;
    let mut visited = BTreeSet::new();
    loop {
        if !visited.insert(current) {
            return None;
        }
        let parent = functions.get(current)?.parents.iter().next()?;
        let info = functions.get(parent)?;
        if !info.eligible {
            return None;
        }
        if info.declarations.contains_key(&id) {
            return info.captures.get(&id).map(|slot| (depth, *slot));
        }
        depth += usize::from(!info.captures.is_empty());
        current = parent;
    }
}

/// The number of captured environments between a function's parent scope
/// and the scope its outermost eligible ancestor was created in, when no
/// eligible ancestor declares `id`. Those environments hold exactly their
/// owners' captured declarations, so a lookup of `id` that passes through
/// them may start beyond them: at the global scope when that ancestor was
/// created by top-level script code, where reads hit the global read cache.
fn free_depth(name: &str, id: i32, functions: &BTreeMap<String, Function>) -> Option<usize> {
    let mut current = name;
    let mut depth = 0;
    let mut visited = BTreeSet::new();
    loop {
        if !visited.insert(current) {
            return None;
        }
        let parent = functions.get(current)?.parents.iter().next()?;
        let info = functions.get(parent)?;
        if !info.eligible {
            return Some(depth);
        }
        if info.declarations.contains_key(&id) {
            return None;
        }
        depth += usize::from(!info.captures.is_empty());
        current = parent;
    }
}

fn local(id: i32) -> String {
    format!("$fs_binding_{id}")
}

fn cell(id: i32) -> String {
    format!("$fs_cell_{id}")
}

fn owner_load(scope: &str, depth: usize) -> InstructionsList {
    let mut code = vec![W::local_get(scope)];
    for _ in 0..depth {
        code.extend([
            W::struct_get("$Scope", "$parent"),
            W::ref_cast(WasmType::r#ref("$Scope")),
        ]);
    }
    code
}

fn value_address(owner: &str, slot: usize) -> InstructionsList {
    vec![
        W::local_get(owner),
        W::struct_get("$Scope", "$entries"),
        W::i32_const((slot * 2 + 1) as i32),
    ]
}

fn environment(module: &mut WatModule, info: &Function) -> InstructionsList {
    let mut code = vec![W::local_get("$parentScope")];
    if !info.captures.is_empty() {
        for id in info.captures.keys() {
            code.extend(crate::scope_storage::reference(
                module,
                *id,
                info.declarations[id],
            ));
            code.push(W::ref_null_any());
        }
        code.extend([
            W::ArrayNewFixed("$EntriesArray".into(), (info.captures.len() * 2) as u16),
            W::i32_const(info.captures.len() as i32),
            W::ref_null(WasmType::ref_null("$I32Array")),
            W::struct_new("$Scope"),
        ]);
    }
    code.push(W::local_set("$scope"));
    code
}

fn clean_scopes(list: &InstructionsListWrapped) {
    let mut instructions = list.borrow_mut();
    for instruction in instructions.iter() {
        match instruction {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                clean_scopes(instructions)
            }
            W::If { then, r#else } => {
                clean_scopes(then);
                if let Some(otherwise) = r#else {
                    clean_scopes(otherwise);
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                clean_scopes(try_block);
                for (_, body) in catches {
                    clean_scopes(body);
                }
                if let Some(body) = catch_all {
                    clean_scopes(body);
                }
            }
            _ => {}
        }
    }
    let mut i = 0;
    while i + 2 < instructions.len() {
        if instructions[i..i + 3] == [W::local_get("$scope"), W::Nop, W::local_set("$scope")] {
            instructions.drain(i..i + 3);
        } else {
            i += 1;
        }
    }
    instructions.retain(|i| *i != W::Nop);
}

pub(crate) fn optimize(
    module: &mut WatModule,
    names: &[String],
    suspended: &BTreeSet<String>,
) -> Stats {
    let arguments: Vec<_> = "arguments"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let arguments_id = module
        .data
        .iter()
        .find(|(_, b)| b == &arguments)
        .map(|(o, _)| *o as i32);
    let mut functions = BTreeMap::<String, Function>::new();
    let top = crate::backend::top_level(module);
    {
        let mut cursor = module.cursor();
        for name in names.iter().chain(&top).map(String::as_str) {
            cursor.set_current_function(name).unwrap();
            let prefix = [
                W::local_get("$parentScope"),
                W::call("$new_scope"),
                W::local_set("$scope"),
            ];
            let ordinary_entry = !top.iter().any(|top| top == name)
                && !suspended.contains(name)
                && cursor.current_function().body.borrow().starts_with(&prefix);
            let scope_snapshots = scope_snapshots(&mut cursor);
            cursor.set_current_function(name).unwrap();
            let mut info = Function {
                eligible: ordinary_entry,
                ordinary_entry,
                scope_snapshots,
                why: (!ordinary_entry).then_some(if top.iter().any(|top| top == name) {
                    "top level"
                } else if suspended.contains(name) {
                    "suspended"
                } else {
                    "entry"
                }),
                ..Function::default()
            };
            walk(&mut cursor, &mut |cursor, instruction| analyze(cursor, instruction, &mut info));
            if info.scope_gets != info.known_scope_gets || info.scope_sets != info.known_scope_sets
            {
                // An unfamiliar operation might expose bindings to dynamic code.
                info.make_opaque("unfamiliar scope use");
                if !info.unfamiliar.is_empty() {
                    let calls: Vec<_> = info.unfamiliar.iter().map(String::as_str).collect();
                    info.opaque_why = Some(format!("scope passed to {}", calls.join(" ")));
                }
            }
            if let Some(id) = arguments_id {
                info.needs_arguments = info.owns_arguments
                    && (info.uses.contains(&id) || info.declarations.contains_key(&id));
                if info.needs_arguments {
                    *info.declarations.entry(id).or_default() |= 8;
                    info.root_bindings.insert(id);
                }
            }
            info.free = info.uses.clone();
            functions.insert(name.into(), info);
        }
    }
    let edges: Vec<_> = functions
        .iter()
        .flat_map(|(parent, info)| {
            info.children
                .iter()
                .map(|child| (parent.clone(), child.clone()))
        })
        .collect();
    for (parent, child) in edges {
        if let Some(info) = functions.get_mut(&child) {
            info.parents.insert(parent);
        }
    }
    for info in functions.values_mut() {
        if info.parents.len() != 1 {
            info.ineligible(if info.parents.is_empty() { "no parent" } else { "several parents" });
        }
    }
    // Monotone fixed point also handles unfamiliar/shared function references
    // conservatively. Unoptimized functions do not hide potentially shadowed
    // names from their ancestors' capture analysis.
    loop {
        let mut changes = Vec::new();
        for (name, info) in &functions {
            let mut free = info.uses.clone();
            let mut opaque = info.opaque;
            let mut opaque_why = None;
            let mut child_needs_arguments = false;
            for child in &info.children {
                if let Some(child) = functions.get(child) {
                    free.extend(&child.free);
                    if child.opaque && !opaque {
                        opaque = true;
                        opaque_why = child.opaque_why.as_ref().map(|why| format!("inner: {why}"));
                    }
                    if let Some(id) = arguments_id {
                        child_needs_arguments |= child.free.contains(&id);
                    }
                }
            }
            if info.eligible {
                free.retain(|id| !info.declarations.contains_key(id));
            }
            if let Some(id) = arguments_id {
                if info.owns_arguments {
                    free.remove(&id);
                }
            }
            let needs_arguments =
                info.needs_arguments || (info.owns_arguments && child_needs_arguments);
            if free != info.free || opaque != info.opaque || needs_arguments != info.needs_arguments {
                changes.push((name.clone(), free, opaque, opaque_why, needs_arguments));
            }
        }
        if changes.is_empty() {
            break;
        }
        for (name, free, opaque, opaque_why, needs_arguments) in changes {
            let info = functions.get_mut(&name).unwrap();
            info.free = free;
            info.opaque = opaque;
            if info.opaque_why.is_none() {
                info.opaque_why = opaque_why;
            }
            info.needs_arguments = needs_arguments;
        }
    }
    // A descendant arrow may need its parent's arguments object even when the
    // parent never reads `arguments` directly.
    if let Some(id) = arguments_id {
        for info in functions.values_mut() {
            if info.owns_arguments && info.needs_arguments {
                *info.declarations.entry(id).or_default() |= 8;
                info.root_bindings.insert(id);
            }
        }
    }
    let captured: Vec<_> = functions
        .iter()
        .map(|(name, info)| {
            let needed: BTreeSet<_> = info
                .children
                .iter()
                .filter_map(|c| functions.get(c))
                .flat_map(|c| c.free.iter().copied())
                .collect();
            let captures = info
                .declarations
                .keys()
                .copied()
                .filter(|id| info.opaque || needed.contains(id))
                .enumerate()
                .map(|(slot, id)| (id, slot))
                .collect();
            (name.clone(), captures)
        })
        .collect();
    for (name, captures) in captured {
        functions.get_mut(&name).unwrap().captures = captures;
    }

    let mut stats = Stats::default();
    for info in functions.values() {
        // array.new_fixed's AST representation uses u16. Leave very large
        // functions on the original path instead of truncating their layout.
        // (Checked below before any function is rewritten.)
        if info.eligible && info.captures.len() > u16::MAX as usize / 2 {
            return Stats::default();
        }
    }
    for (name, info) in &functions {
        if !info.eligible {
            continue;
        }
        let outer: BTreeMap<_, _> = info
            .uses
            .iter()
            .filter(|id| !info.declarations.contains_key(id))
            .filter_map(|id| outer_slot(name, *id, &functions).map(|slot| (*id, slot)))
            .collect();
        let cells: BTreeSet<_> = info.captures.keys().chain(outer.keys()).copied().collect();
        let slots: BTreeMap<_, _> = info
            .captures
            .iter()
            .map(|(id, slot)| (*id, *slot))
            .chain(outer.iter().map(|(id, (_, slot))| (*id, *slot)))
            .collect();
        let locals: BTreeSet<_> = info
            .declarations
            .keys()
            .filter(|id| !cells.contains(id))
            .copied()
            .collect();
        let mut prologue = environment(module, info);
        for id in info.captures.keys() {
            prologue.extend(owner_load("$scope", 0));
            prologue.push(W::local_set(cell(*id)));
        }
        for (id, (depth, _)) in &outer {
            prologue.extend(owner_load("$parentScope", *depth));
            prologue.push(W::local_set(cell(*id)));
        }
        let function = module.get_function_mut(name).unwrap();
        for id in &locals {
            function.add_local_exact(local(*id), WasmType::Anyref);
        }
        for id in &cells {
            function.add_local_exact(cell(*id), WasmType::r#ref("$Scope"));
        }
        function.body.borrow_mut().drain(..3); // Original function scope setup.
        let body = function.body.clone();
        // Rewritten into a new list, so each site costs its own length; lists
        // without a call this rewrites stay as they are.
        let rewritten = |instruction: &W| {
            matches!(instruction, W::Call(target) if matches!(
                target.as_str(),
                "$new_scope"
                    | "$extract_parent_scope"
                    | "$declare_arguments"
                    | "$get_variable"
                    | "$get_variable_for_typeof"
                    | "$assign_variable"
                    | "$declare_variable"
                    | "$fs_resolve_binding"
                    | "$fs_get_binding_reference"
                    | "$fs_put_binding_reference"
            ))
        };
        tarnik_ast::rewrite::rewrite_where(module, &body, &rewritten, &mut |rewriter, instruction| {
            let W::Call(target) = &instruction else {
                return Some(instruction);
            };
            if matches!(target.as_str(), "$new_scope" | "$extract_parent_scope") {
                rewriter.extend([W::Nop]); // Identity on the parent scope.
                return None;
            }
            let replace = |rewriter: &mut tarnik_ast::rewrite::Rewriter<'_>, code| {
                rewriter.replace_call_with_arguments(&instruction, code).is_none().then(|| instruction.clone())
            };
            if target == "$declare_arguments" {
                let call_args = rewriter.arguments(&instruction);
                let code = if info.needs_arguments {
                    let id = arguments_id.unwrap();
                    let mut code = Vec::new();
                    if cells.contains(&id) {
                        code.extend(value_address(&cell(id), slots[&id]));
                    }
                    code.extend([W::local_get("$arguments")]);
                    code.extend(call_args[2].clone());
                    code.push(W::call("$fs_arguments_object"));
                    code.push(if cells.contains(&id) {
                        W::ArraySet("$EntriesArray".into())
                    } else {
                        W::local_set(local(id))
                    });
                    code
                } else {
                    vec![W::Nop]
                };
                return replace(rewriter, code);
            }
            if !matches!(
                target.as_str(),
                "$get_variable"
                    | "$get_variable_for_typeof"
                    | "$assign_variable"
                    | "$declare_variable"
                    | "$fs_resolve_binding"
                    | "$fs_get_binding_reference"
                    | "$fs_put_binding_reference"
            ) {
                return Some(instruction);
            }
            let args = rewriter.arguments(&instruction);
            let id = identifier(&args).unwrap();
            if !cells.contains(&id) && !locals.contains(&id) {
                // Globals or a reference crossing an unoptimized scope. A read
                // skips the environments that cannot hold the name.
                if matches!(target.as_str(), "$get_variable" | "$get_variable_for_typeof")
                    && scope_argument(&args)
                    && let Some(depth) = free_depth(name, id, &functions)
                    && (depth > 0 || !info.captures.is_empty())
                {
                    let mut code = owner_load("$parentScope", depth);
                    code.extend(args[1].clone());
                    code.push(W::call(target.clone()));
                    stats.skipped_scope_reads += 1;
                    return replace(rewriter, code);
                }
                return Some(instruction);
            }
            // A function-level var/parameter binding cannot be deleted or
            // shadowed while an assignment evaluates its right-hand side, so
            // its resolved reference is the binding itself: reads and writes
            // through the reference become the same local or cell accesses.
            if target == "$fs_resolve_binding" {
                return replace(rewriter, vec![W::ref_null(WasmType::ref_null("$Scope"))]);
            }
            let read = matches!(
                target.as_str(),
                "$get_variable" | "$get_variable_for_typeof" | "$fs_get_binding_reference"
            );
            let code = if target == "$declare_variable" && args[3] == [W::i32_const(4)] {
                // Hoisted vars start undefined. Cells and Wasm locals already do.
                vec![W::Nop]
            } else if cells.contains(&id) {
                let mut code = value_address(&cell(id), slots[&id]);
                if read {
                    code.push(W::ArrayGet("$EntriesArray".into()));
                } else {
                    code.extend(args[2].clone());
                    code.push(W::ArraySet("$EntriesArray".into()));
                }
                code
            } else if read {
                vec![W::local_get(local(id))]
            } else {
                let mut code = args[2].clone();
                code.push(W::local_set(local(id)));
                code
            };
            replace(rewriter, code)
        });
        let function = module.get_function_mut(name).unwrap();
        clean_scopes(&function.body);
        function.prepend_instructions(prologue);
        stats.functions += 1;
        stats.locals += locals.len();
        stats.captured += info.captures.len();
        stats.environments += usize::from(!info.captures.is_empty());
        stats.arguments_functions += usize::from(info.needs_arguments);
    }
    cache_fallback_bindings(module, &functions, arguments_id, &mut stats);
    if crate::binding_report::enabled() {
        for (name, info) in &functions {
            let status = if info.eligible {
                "optimized".to_owned()
            } else if info.ordinary_entry && !info.opaque && info.parents.len() == 1 {
                format!("fallback: {}", info.why.unwrap_or("?"))
            } else if info.opaque {
                format!("opaque: {}", info.opaque_why.as_deref().unwrap_or("?"))
            } else {
                format!("kept: {}", info.why.unwrap_or("?"))
            };
            crate::binding_report::record_function(name, info.parents.iter().next(), status);
        }
    }
    stats
}

/// Keep lexical/exception scopes intact. Uncaptured, unshadowed function-level
/// mutable bindings can live in Wasm locals even when a catch or lexical binding
/// prevents replacing the whole environment. Only unshadowed owners/slots are
/// cached. Nullable
/// caches preserve accesses during initialization: before a declaration, the
/// original lookup/assignment still runs (and can still throw). Descendants
/// continue to share the same mutable values through the owning Scope.
fn cache_fallback_bindings(
    module: &mut WatModule,
    functions: &BTreeMap<String, Function>,
    arguments_id: Option<i32>,
    stats: &mut Stats,
) {
    let cache = |id| format!("$fs_cached_binding_{id}");
    let cache_slot = |id| format!("$fs_cached_slot_{id}");
    let mut installed = false;
    for (name, info) in functions {
        if info.eligible || !info.ordinary_entry || info.opaque || info.parents.len() != 1 {
            continue;
        }
        // Resolved references to these unshadowed function-level bindings
        // always reach the binding itself, so they become local accesses too;
        // references to cached cells become cached accesses.
        let locals: BTreeSet<_> = info
            .root_bindings
            .difference(&info.shadowed)
            .filter(|id| !info.captures.contains_key(id))
            .copied()
            .collect();
        let own: BTreeSet<_> = info
            .root_bindings
            .difference(&info.shadowed)
            .filter(|id| info.uses.contains(id) && !locals.contains(id))
            .copied()
            .collect();
        let outer: BTreeMap<_, _> = info
            .uses
            .iter()
            .filter(|id| !info.declarations.contains_key(id) && !info.shadowed.contains(id))
            .filter_map(|id| outer_slot(name, *id, functions).map(|slot| (*id, slot)))
            .collect();
        let ids: BTreeSet<_> = own.iter().chain(outer.keys()).copied().collect();
        if ids.is_empty() && locals.is_empty() && info.needs_arguments {
            continue;
        }
        if !ids.is_empty() && !installed {
            install_cached_access(module);
            installed = true;
        }
        let function = module.get_function_mut(name).unwrap();
        for id in &locals {
            function.add_local_exact(local(*id), WasmType::Anyref);
        }
        for id in &ids {
            function.add_local_exact(cache(*id), WasmType::ref_null("$Scope"));
            function.add_local_exact(cache_slot(*id), WasmType::I32);
        }
        let mut prologue = Vec::new();
        for (id, (depth, slot)) in &outer {
            prologue.extend(owner_load("$parentScope", *depth));
            prologue.push(W::local_set(cache(*id)));
            prologue.extend([W::i32_const(*slot as i32), W::local_set(cache_slot(*id))]);
        }
        function.prepend_instructions(prologue);
        let mut cursor = module.cursor();
        cursor.set_current_function(name).unwrap();
        walk(&mut cursor, &mut |cursor, instruction| {
            let W::Call(target) = instruction else {
                return;
            };
            if target == "$declare_arguments" || target == "$declare_variable" {
                if !cursor.is_in_top_level_block() {
                    return;
                }
                // Keeping lexical/catch scopes does not make an unread
                // arguments binding observable. In particular, retaining this
                // snapshot also retained constructor executors and their parent
                // closure chains in HTTP promises. Eligibility above excludes
                // legacy suspension and unfamiliar scope exposure.
                if target == "$declare_arguments" && !info.needs_arguments {
                    cursor.replace_current_call_with_arguments(vec![W::Nop]);
                    stats.elided_fallback_arguments += 1;
                    return;
                }
                let id = if target == "$declare_arguments" {
                    arguments_id
                } else {
                    identifier(&cursor.get_call_arguments().unwrap())
                };
                if let Some(id) = id.filter(|id| locals.contains(id)) {
                    let code = if target == "$declare_arguments" {
                        let args = cursor.get_call_arguments().unwrap();
                        let mut code = vec![W::local_get("$arguments")];
                        code.extend(args[2].clone());
                        code.extend([W::call("$fs_arguments_object"), W::local_set(local(id))]);
                        code
                    } else {
                        let args = cursor.get_call_arguments().unwrap();
                        if args[3] == [W::i32_const(4)] {
                            vec![W::Nop] // Hoisted vars start undefined.
                        } else {
                            let mut code = args[2].clone();
                            code.push(W::local_set(local(id)));
                            code
                        }
                    };
                    cursor.replace_current_call_with_arguments(code);
                    return;
                }
                if let Some(id) = id.filter(|id| own.contains(id)) {
                    cursor.replace_current(vec![
                        W::call(target),
                        W::local_get("$scope"),
                        W::i32_const(id),
                        W::call("$variablemap_get"),
                        W::local_set(cache_slot(id)),
                        W::local_get("$scope"),
                        W::local_set(cache(id)),
                    ]);
                }
                return;
            }
            if matches!(
                target.as_str(),
                "$fs_resolve_binding" | "$fs_get_binding_reference" | "$fs_put_binding_reference"
            ) {
                let args = cursor.get_call_arguments().unwrap();
                let Some(id) = identifier(&args) else {
                    return;
                };
                let code = if locals.contains(&id) {
                    match target.as_str() {
                        "$fs_resolve_binding" => vec![W::ref_null(WasmType::ref_null("$Scope"))],
                        "$fs_get_binding_reference" => vec![W::local_get(local(id))],
                        _ => {
                            let mut code = args[2].clone();
                            code.push(W::local_set(local(id)));
                            code
                        }
                    }
                } else if ids.contains(&id) {
                    // A cached binding is an unshadowed function-level var or
                    // parameter, so its reference always resolves to the cached
                    // cell; the helpers fall back to the current scope as reads
                    // and writes do.
                    let mut code = vec![
                        W::local_get(cache(id)),
                        W::local_get(cache_slot(id)),
                        W::local_get("$scope"),
                        W::i32_const(id),
                    ];
                    match target.as_str() {
                        "$fs_resolve_binding" => code = vec![W::ref_null(WasmType::ref_null("$Scope"))],
                        "$fs_get_binding_reference" => {
                            code.push(W::call("$fs_cached_binding_read"));
                            stats.cached_reads += 1;
                        }
                        _ => {
                            code.extend(args[2].clone());
                            code.push(W::call("$fs_cached_binding_write"));
                            stats.cached_writes += 1;
                        }
                    }
                    code
                } else {
                    return;
                };
                cursor.replace_current_call_with_arguments(code);
                return;
            }
            let helper = match target.as_str() {
                "$get_variable" => "$fs_cached_binding_read",
                "$get_variable_for_typeof" => "$fs_cached_binding_typeof",
                "$assign_variable" => "$fs_cached_binding_write",
                _ => return,
            };
            let args = cursor.get_call_arguments().unwrap();
            if let Some(id) = identifier(&args).filter(|id| locals.contains(id)) {
                let code = if target == "$assign_variable" {
                    let mut code = args[2].clone();
                    code.push(W::local_set(local(id)));
                    code
                } else {
                    vec![W::local_get(local(id))]
                };
                cursor.replace_current_call_with_arguments(code);
                return;
            }
            let Some(id) = identifier(&args).filter(|id| ids.contains(id)) else {
                return;
            };
            let mut code = vec![W::local_get(cache(id)), W::local_get(cache_slot(id))];
            code.extend(args.into_iter().flatten());
            code.push(W::call(helper));
            cursor.replace_current_call_with_arguments(code);
            if target == "$assign_variable" {
                stats.cached_writes += 1;
            } else {
                stats.cached_reads += 1;
            }
        });
        stats.cached_functions += usize::from(!ids.is_empty());
        stats.cached_bindings += ids.len();
        stats.fallback_local_functions += usize::from(!locals.is_empty());
        stats.fallback_locals += locals.len();
    }
}

fn install_cached_access(module: &mut WatModule) {
    for (name, fallback, write) in [
        ("read", "get_variable", false),
        ("typeof", "get_variable_for_typeof", false),
        ("write", "assign_variable", true),
    ] {
        let mut function = WatFunction::new(format!("fs_cached_binding_{name}"));
        function.add_param("$owner", &WasmType::ref_null("$Scope"));
        function.add_param("$slot", &WasmType::I32);
        function.add_param("$scope", &WasmType::r#ref("$Scope"));
        function.add_param("$name", &WasmType::I32);
        function.add_local_exact("$entries", WasmType::ref_null("$EntriesArray"));
        let (value, access) = if write {
            function.add_param("$value", &WasmType::Anyref);
            (
                "local.get $value",
                "local.get $value array.set $EntriesArray return",
            )
        } else {
            function.add_result(WasmType::Anyref);
            ("", "array.get $EntriesArray return")
        };
        function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            r#"
            local.get $owner ref.is_null i32.eqz
            if
                local.get $slot local.get $owner struct.get $Scope $size i32.lt_u
                if
                    local.get $owner struct.get $Scope $entries local.tee $entries
                    local.get $slot i32.const 1 i32.shl array.get $EntriesArray
                    call $fs_binding_key local.get $name i32.eq
                    if
                        local.get $entries local.get $slot i32.const 1 i32.shl i32.const 1 i32.add
                        {access}
                    end
                end
            end
            local.get $scope local.get $name {value} call ${fallback}
        "#
        ))));
        module.add_function(function);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn unread_arguments_in_catch_functions_do_not_escape_but_observed_ones_survive() {
        let source = r#"
            function eq(a,b) { if(a!==b) throw new Error(a+' != '+b); }
            function unused(x) {
                var held=x;
                try { if(x<0) throw x; } catch(e) { held=-e; }
                return function(){return held;};
            }
            function noBindings() { try {throw 3;} catch(e) {return e;} }
            function keep(x) {
                var saved;
                try { saved=arguments; if(x<0) throw -x; }
                catch(e) { saved[0]=e; }
                return function(){return saved[0];};
            }
            function assigned(x) {
                try {arguments=[x+1];return arguments[0];}
                catch(e) {return -1;}
            }
            function nested(x) {
                try {return function(){try{return arguments[0];}catch(e){return 0;}};}
                catch(e) {return null;}
            }
            function shadowed(x) { try {throw 7;}catch(arguments){return arguments+x;} }
            var a=unused(4),b=unused(-5),c=keep(6),d=keep(-7),e=nested(8);
            var churn=[];for(var i=0;i<2000;i++)churn[i%16]=[i,{value:i},'x'+i];
            eq(a(),4);eq(b(),5);eq(c(),6);eq(d(),7);eq(e(99),99);
            eq(assigned(8),9);eq(noBindings(),3);eq(shadowed(2),9);
            print('fallback arguments ok');
        "#;
        for optimize_bindings in [false, true] {
            let artifact = crate::compile_javascript_with_options(
                source,
                crate::JavascriptOptions {
                    optimize_bindings,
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
                .unwrap_or_else(|e| panic!("bindings={optimize_bindings}: {e:#}")),
                "fallback arguments ok\n"
            );
            for name in ["unused", "noBindings"] {
                let at = artifact.wat.find(&format!("    (func ${name}-")).unwrap();
                let body = artifact.wat[at..].split("\n    (func ").next().unwrap();
                assert_eq!(
                    body.contains("call $declare_arguments"),
                    !optimize_bindings,
                    "{body}"
                );
            }
        }
    }
}
