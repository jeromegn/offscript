//! Resolve function bindings in the generic JS backend, after var hoisting.
//!
//! Ordinary functions with var/parameter/function bindings use Wasm locals and
//! indexed closure cells, including functions that need an arguments object.
//! Functions with lexical, catch, block, loop, class or parameter scopes keep
//! their environments: `environments.rs` follows them and resolves each
//! binding to a Wasm local or a fixed slot. A third
//! path, for functions whose environments it cannot follow, promotes uncaptured
//! function bindings and caches the remaining unshadowed mutable cells.
//! Legacy suspension, direct eval, `with` and unfamiliar scope operations keep
//! the original path; native HTTP async lowering can spill promoted locals into
//! its GC frame.
//!
//! Uncaptured values live in Wasm locals. Captured values occupy fixed slots in
//! their owning Scope; descendants load that owner's entries at entry, one
//! local per distance (`resolve_outer`). Optimized and unoptimized descendants share the
//! same packed storage. Globals keep their dynamic lookup semantics.
use crate::name_collections::{NameMap, NameSet};
use tarnik_ast::Name;
use crate::module_sites::{STABLE_READ, IMPORT_READ};
use std::collections::{BTreeMap, BTreeSet};

use tarnik_ast::{
    InstructionsList, InstructionsListWrapped, WasmType, WatFunction, WatInstruction as W,
    WatModule, cursor::InstructionsCursor,
};

use crate::environments::{OuterBinding, Resolved};

// Large initializers need compact shared storage on every optimization path,
// including functions whose try/catch scopes require environment analysis.
const MAX_PROMOTED_BINDINGS: usize = 512;

#[derive(Default)]
struct Function {
    eligible: bool,
    ordinary_entry: bool,
    owns_arguments: bool,
    needs_arguments: bool,
    root_bindings: BTreeSet<i32>,
    shadowed: BTreeSet<i32>,
    scope_snapshots: NameSet,
    declarations: BTreeMap<i32, i32>,
    uses: BTreeSet<i32>,
    writes: BTreeSet<i32>,
    /// Bindings whose address is materialized by `$fs_resolve_binding`. The
    /// full-function rewrite turns reference reads and writes of its own
    /// bindings into the same local or cell accesses as ordinary ones. The
    /// fallback keeps them in Scope storage: compound assignments can read and
    /// write the reference without passing through the ordinary helpers.
    resolved_bindings: BTreeSet<i32>,
    children: NameSet,
    parents: NameSet,
    free: BTreeSet<i32>,
    free_writes: BTreeSet<i32>,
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
    /// The function's environments, when it keeps them and they can be
    /// followed (environments.rs).
    env: Option<crate::environments::Analysis>,
    env_failure: Option<String>,
    /// Keys its own environment declares that no reference of it or its
    /// descendants resolves beyond it.
    sealed: BTreeSet<i32>,
    /// A lazily compiled body (lazy.rs): where its references beyond itself
    /// resolve from its `$parentScope`, as its stub's did in the unit that
    /// creates it. Keys it lacks are found by name from there.
    lazy_outer: Option<BTreeMap<i32, OuterBinding>>,
    tier0_owner: Option<Tier0Owner>,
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
    pub lazy_scopes: usize,
    pub env: crate::environments::Stats,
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

/// Analysis borrows operand slices instead of cloning instructions and names.
struct ReadCursor<'a> { module: &'a WatModule, list: &'a [W], at: usize, depth: usize }
impl<'a> ReadCursor<'a> {
    fn current_position(&self) -> usize { self.at }
    fn is_in_top_level_block(&self) -> bool { self.depth == 0 }
    fn get_call_arguments(&self) -> Option<Vec<&'a [W]>> {
        Some(tarnik_ast::cursor::argument_slices_before(self.module, &self.list[..self.at],
            tarnik_ast::cursor::stack_effect(self.module, &self.list[self.at]).0))
    }
}
fn read_walk(module: &WatModule, list: &[W], depth: usize, visit: &mut impl FnMut(&ReadCursor<'_>, &W)) {
    for (at, instruction) in list.iter().enumerate() {
        visit(&ReadCursor { module, list, at, depth }, instruction);
        crate::instruction_facts::children(instruction, |child| read_walk(module, &child.borrow(), depth + 1, visit));
    }
}

fn scope_argument<A: AsRef<[W]>>(args: &[A]) -> bool {
    args.first().is_some_and(|a| a.as_ref() == [W::local_get("$scope")])
}

fn identifier<A: AsRef<[W]>>(args: &[A]) -> Option<i32> {
    match args.get(1)?.as_ref() {
        [value] => value.i32_identity(),
        _ => None,
    }
}

/// Exception and loop lowering save/restore a scope in a dedicated local.
/// Accept only snapshots whose every use is a save, restore or catch-scope
/// creation; an unfamiliar escape still disables binding optimization.
fn scope_snapshots(cursor: &ReadCursor<'_>) -> NameSet {
    let mut snapshots = NameSet::new();
    let mut invalid = NameSet::new();
    read_walk(cursor.module, cursor.list, 0, &mut |cursor, instruction| {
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
        let list = cursor.list;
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

fn analyze(cursor: &ReadCursor<'_>, instruction: &W, info: &mut Function) {
    match instruction {
        W::LocalGet(name) if name == "$scope" => {
            info.scope_gets += 1;
            let list = cursor.list;
            if let Some(W::LocalSet(local) | W::LocalTee(local)) =
                list.get(cursor.current_position() + 1)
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
            let list = cursor.list;
            if let Some(W::LocalGet(local)) = cursor
                .current_position()
                .checked_sub(1)
                .and_then(|at| list.get(at))
                && info.scope_snapshots.contains(local)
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
                    | "$get_variable" | STABLE_READ | IMPORT_READ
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
                        .is_some_and(|args| args.iter().any(|arg| *arg == [W::local_get("$scope")]))
                {
                    info.unfamiliar.insert(name.to_string());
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
                info.writes.insert(id);
                return;
            }
            if scope_argument(&args) {
                info.known_scope_gets += 1;
            } else {
                let entry_scope =
                    name == "$new_scope" && args.as_slice() == [&[W::local_get("$parentScope")][..]];
                let snapshot_scope = name == "$new_scope"
                    && matches!(args.as_slice(), [arg] if matches!(*arg,
                        [W::LocalGet(local)] if info.scope_snapshots.contains(local)));
                // A block saves its outer scope while creating its own; the
                // `local.get $scope` was already counted with the snapshot.
                // (The cursor lists an argument's instructions in either order.)
                let block_scope = name == "$new_scope"
                    && matches!(args.as_slice(), [arg] if matches!(*arg,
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
                let list = cursor.list;
                if list.get(cursor.current_position() + 1) == Some(&W::local_set("$scope"))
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
                    if let [W::I32Const(flag @ (4 | 8 | 16))] = args[3] {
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
                    if name == "$assign_variable" {
                        info.writes.insert(id);
                    }
                }
            }
        }
        _ => {}
    }
}

/// A var, parameter or function binding of an enclosing function, which a
/// cached access may read and write without checks: (depth, slot).
fn outer_slot(name: &str, id: i32, functions: &NameMap<Function>) -> Option<(usize, usize)> {
    match resolve_outer(name, id, functions) {
        OuterBinding::Slot { depth, slot, binding, .. }
            if !binding.tdz && binding.flags & (crate::environments::VARIABLE_CONST | crate::environments::VARIABLE_LET) == 0 =>
        {
            Some((depth, slot))
        }
        _ => None,
    }
}

/// Where `id` is for `name`'s references beyond its own environments:
/// through the enclosing functions' environments, each in the layout its
/// rewrite gives it (one environment of captured bindings for a fully
/// rewritten function, one per created node for one that keeps its
/// environments), counting from `name`'s `$parentScope`.
fn resolve_outer(name: &str, id: i32, functions: &NameMap<Function>) -> OuterBinding {
    let start = Name::from(name);
    let mut current = &start;
    let mut depth = 0;
    let mut visited = BTreeSet::new();
    loop {
        if !visited.insert(current) {
            return OuterBinding::Dynamic { depth };
        }
        let Some(info) = functions.get(current) else {
            return OuterBinding::Dynamic { depth };
        };
        if let Some(owner) = &info.tier0_owner {
            if let Some(binding) = owner.private.filter(|binding| binding.id == id) {
                return OuterBinding::Slot { depth, slot: 0, binding, fixed: true };
            }
            for (at, environment) in owner.environments.iter().rev().enumerate() {
                if let Some(&OuterBinding::Slot { slot, binding, fixed, .. }) = environment.get(&id) {
                    return OuterBinding::Slot { depth: depth + usize::from(owner.private.is_some()) + at, slot, binding, fixed };
                }
            }
            if let Some(&binding) = owner.bindings.get(&id) {
                let depth = depth + usize::from(owner.private.is_some()) + owner.environments.len();
                return match binding {
                    OuterBinding::Slot { depth: at, slot, binding, fixed } => OuterBinding::Slot { depth: depth + at, slot, binding, fixed },
                    OuterBinding::Dynamic { depth: at } => OuterBinding::Dynamic { depth: depth + at },
                };
            }
            if owner.dynamic {
                return OuterBinding::Dynamic { depth: depth + usize::from(owner.private.is_some()) + owner.environments.len() };
            }
            depth += owner.hops;
            current = &owner.parent;
            continue;
        }
        if let Some(outer) = &info.lazy_outer {
            return match outer.get(&id).copied() {
                Some(OuterBinding::Slot { depth: at, slot, binding, fixed }) => {
                    OuterBinding::Slot { depth: depth + at, slot, binding, fixed }
                }
                Some(OuterBinding::Dynamic { depth: at }) => OuterBinding::Dynamic { depth: depth + at },
                None => OuterBinding::Dynamic { depth },
            };
        }
        let (1, Some(parent)) = (info.parents.len(), info.parents.iter().next()) else {
            return OuterBinding::Dynamic { depth };
        };
        let Some(outer) = functions.get(parent) else {
            return OuterBinding::Dynamic { depth };
        };
        if outer.eligible {
            if let Some(&flags) = outer.declarations.get(&id) {
                return match outer.captures.get(&id) {
                    Some(&slot) => OuterBinding::Slot {
                        depth,
                        slot,
                        binding: crate::environments::Binding { id, flags, tdz: false },
                        fixed: true,
                    },
                    None => OuterBinding::Dynamic { depth },
                };
            }
            depth += usize::from(!outer.captures.is_empty());
        } else if let Some(env) = &outer.env {
            let Some(value) = env.children.get(current.as_str()) else {
                return OuterBinding::Dynamic { depth };
            };
            match env.resolve(value, id) {
                Resolved::Slot { node, hops, slot, binding } => {
                    let fixed = env.nodes[node].late.is_empty() && !env.nodes[node].appended;
                    return OuterBinding::Slot { depth: depth + hops, slot, binding, fixed };
                }
                Resolved::Dynamic { hops } => return OuterBinding::Dynamic { depth: depth + hops },
                Resolved::Outer => match env.depth_to_outer(value) {
                    Some(hops) => depth += hops,
                    None => return OuterBinding::Dynamic { depth },
                },
                Resolved::Local | Resolved::Unknown => return OuterBinding::Dynamic { depth },
            }
        } else {
            return OuterBinding::Dynamic { depth };
        }
        current = parent;
    }
}

/// Settle each kept environment: which root bindings become Wasm locals
/// (as the full rewrite's: not needed by a closure, not reachable by name),
/// which environments are left without bindings and so not created, and
/// which references are static.
fn plan_environments(functions: &mut NameMap<Function>, arguments_id: Option<i32>) {
    use crate::environments::{Kind, VARIABLE_FUNC, VARIABLE_PARAM, VARIABLE_VAR};
    let names: Vec<Name> = functions.iter().filter(|(_, info)| info.env.is_some()).map(|(name, _)| name.clone()).collect();
    for name in &names {
        let child_captures: BTreeMap<String, Option<BTreeSet<i32>>> = functions[name]
            .env
            .as_ref()
            .unwrap()
            .children
            .keys()
            .map(|child| {
                let free = functions
                    .get(tarnik_ast::NameText::new(child.as_str()))
                    .filter(|info| !info.opaque)
                    .map(|info| info.free.clone());
                (child.clone(), free)
            })
            .collect();
        let needed: BTreeSet<i32> = functions[name]
            .children
            .iter()
            .filter_map(|child| functions.get(child))
            .flat_map(|child| child.free.iter().copied())
            .collect();
        let info = functions.get_mut(name).unwrap();
        let opaque = info.opaque;
        let mapped = info.env.as_ref().unwrap().mapped;
        // `delete arguments` and the like name it too.
        let named = arguments_id.is_some_and(|id| info.env.as_ref().unwrap().ops.iter().any(|op| op.id == Some(id)));
        if (opaque || mapped || named) && info.owns_arguments && arguments_id.is_some() {
            info.needs_arguments = true;
        }
        let needs_arguments = info.needs_arguments;
        let env = info.env.as_mut().unwrap();
        env.set_arguments(if needs_arguments { arguments_id } else { None });
        let root = env.root.unwrap();
        // A hoisted var can be a parameter's first declaration, so its
        // stored flags alone do not identify cells observed by arguments.
        // Build this set once, rather than rescanning operations per binding.
        let mapped_parameters: BTreeSet<i32> = if mapped {
            env.ops.iter().filter(|op| op.prologue == Some(root)
                && matches!(op.kind, Kind::Declare { flags: Some(VARIABLE_PARAM) } | Kind::PredeclareParameter))
                .filter_map(|op| op.id).collect()
        } else { BTreeSet::new() };
        let promote = !opaque && env.nodes[root].layout.len() <= MAX_PROMOTED_BINDINGS;
        let mut ids: BTreeSet<i32> = if !promote {
            // Localizing a large kept environment defeats the same guard in
            // the full rewrite: native EH/SSA then tracks every promoted value
            // at thousands of throwing calls. Keep the existing Scope cells.
            BTreeSet::new()
        } else {
            env.nodes[root]
                .layout
                .iter()
                .filter(|binding| {
                    !binding.tdz
                        && matches!(binding.flags, VARIABLE_VAR | VARIABLE_PARAM | VARIABLE_FUNC)
                        && !needed.contains(&binding.id)
                        && !(mapped && (binding.flags == VARIABLE_PARAM || mapped_parameters.contains(&binding.id)))
                })
                .map(|binding| binding.id)
                .collect()
        };
        env.check_references(&|_| false);
        for (index, op) in env.ops.iter().enumerate() {
            let Some(id) = op.id.filter(|id| ids.contains(id)) else { continue };
            let resolved = match op.kind {
                Kind::Resolve | Kind::GetReference | Kind::PutReference => env.resolution(index),
                _ => env.resolve(&op.value, id),
            };
            let keep = match resolved {
                Resolved::Slot { node, .. } if node == root => !match op.kind {
                    Kind::Read
                    | Kind::Typeof
                    | Kind::Write
                    | Kind::Resolve
                    | Kind::GetReference
                    | Kind::PutReference
                    | Kind::Arguments => true,
                    Kind::Declare { flags } => matches!(flags, Some(1 | 2 | 4 | 8 | 16 | 17)),
                    _ => false,
                },
                Resolved::Slot { .. } | Resolved::Outer => false,
                _ => true,
            };
            if keep {
                ids.remove(&id);
            }
        }
        env.localize(&ids);
        env.localized = ids;
        // Localize uncaptured lexical bindings in the root scope and inner
        // blocks per-binding (rather than all-or-nothing per scope node).
        env.elide(promote, &child_captures);
    }
    for name in &names {
        let env = functions[name].env.as_ref().unwrap();
        let mut outer_static = BTreeSet::new();
        for op in &env.ops {
            if let Some(id) = op.id
                && env.resolve(&op.value, id) == Resolved::Outer
                && let OuterBinding::Slot { binding, .. } = resolve_outer(name, id, functions)
                && crate::environments::writable(&binding)
            {
                outer_static.insert(id);
            }
        }
        let env = functions.get_mut(name).unwrap().env.as_mut().unwrap();
        env.check_references(&|id| outer_static.contains(&id));
    }
}

fn local(id: i32) -> String {
    format!("$fs_binding_{id}")
}

/// A fully rewritten function's own environment's entries.
const OWN: &str = "$fs_own_entries";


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

/// A slot's value, in its environment's entries.
/// Record `name`'s entries-local slots that hold a JS function's name, by
/// the `i32.const` index its reads use (`WatModule::slot_names`).
fn record_slot_names<L: AsRef<str>>(
    module: &mut WatModule,
    name: &str,
    slots: impl Iterator<Item = (L, usize, i32)>,
    function_names: &std::cell::OnceCell<BTreeSet<i32>>,
    names: &[String],
) {
    let mut found = Vec::new();
    for (local, slot, id) in slots {
        let functions = function_names.get_or_init(|| {
            names
                .iter()
                .filter_map(|name| {
                    let (base, number) = name.rsplit_once('-')?;
                    number.parse::<u32>().ok()?;
                    let bytes: Vec<u8> = base.encode_utf16().flat_map(u16::to_le_bytes).collect();
                    i32::try_from(module.data_offset_of(&bytes)?).ok()
                })
                .collect()
        });
        if functions.contains(&id) && let Ok(index) = i32::try_from(slot * 2 + 1) {
            found.push((Name::from(local.as_ref()), index, id));
        }
    }
    if !found.is_empty() {
        std::sync::Arc::make_mut(&mut module.slot_names).insert(Name::from(name), found);
    }
}

fn value_address(owner: &crate::environments::Owner, slot: usize) -> InstructionsList {
    crate::environments::address(owner.clone(), slot)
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

pub(crate) fn clean_scopes(list: &InstructionsListWrapped) {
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
    optimize_lazy(module, names, suspended, &Lazy::default()).0
}

/// Only signature metadata and this function's body are read here.
fn analyze_environments(module: &WatModule, name: &str, info: &mut Function) {
    match crate::environments::analyze(module, name) {
        Ok(analysis) => {
            info.opaque = false;
            info.opaque_why = None;
            // Kept operations naming a binding (e.g. `$fs_delete_identifier`)
            // still observe that name in enclosing environments.
            for op in &analysis.ops {
                if op.kind == crate::environments::Kind::Keep
                    && let Some(id) = op.id
                {
                    info.uses.insert(id);
                }
            }
            info.sealed = analysis.sealed_root_ids().unwrap_or_default();
            info.env = Some(analysis);
        }
        Err(why) => info.env_failure = Some(why),
    }
}

/// Scope storage inserted by the interpreter, outside the native creation graph.
#[derive(Clone)]
pub(crate) struct Tier0Owner {
    pub parent: Name,
    pub bindings: std::sync::Arc<BTreeMap<i32, OuterBinding>>,
    pub private: Option<crate::environments::Binding>,
    pub environments: Vec<std::sync::Arc<BTreeMap<i32, OuterBinding>>>,
    pub hops: usize,
    pub dynamic: bool,
}

/// What lazy compilation (lazy.rs) tells the binding optimizer.
#[derive(Default)]
pub(crate) struct Lazy {
    /// Stubs of deferred functions, with the keys their bodies may resolve
    /// beyond themselves: kept in Scope storage as a child's would be.
    pub stubs: BTreeMap<String, BTreeSet<i32>>,
    /// Lazily compiled bodies, with where their references beyond
    /// themselves resolve from their `$parentScope`.
    pub outer: BTreeMap<String, BTreeMap<i32, OuterBinding>>,
    pub tier0_owners: BTreeMap<String, Tier0Owner>,
}

/// `optimize`, which also reports where each stub's keys resolve from the
/// stub's `$parentScope` (all of them by name when the module was left as
/// it was).
pub(crate) fn optimize_lazy(
    module: &mut WatModule,
    names: &[String],
    suspended: &BTreeSet<String>,
    lazy: &Lazy,
) -> (Stats, crate::lazy::Resolved) {
    let arguments: Vec<_> = "arguments"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let arguments_id = module.data_offset_of(&arguments).map(|offset| offset as i32);
    // The name ids of the JS functions (`name-N`), found when a slot first
    // needs one: a call through an entries slot holding such a name can
    // become a direct call (`WatModule::slot_names`).
    let function_names: std::cell::OnceCell<BTreeSet<i32>> = std::cell::OnceCell::new();
    // Follow independent environments while the function is on its worker,
    // before the parent/capture fixed point. Reuse that body ownership instead
    // of detaching it for a second pass. The uncommon newly-ineligible parent
    // cases are handled after graph construction below.
    let environments = std::env::var_os("OFFSCRIPT_ENVIRONMENTS").is_none_or(|value| value != "0");
    let mut functions = NameMap::<Function>::new();
    let top = crate::backend::top_level(module);
    {
        let names: Vec<_> = names.iter().chain(&top).map(String::as_str).collect();
        let analyzed = crate::parallel::functions(module, &names, |module, name| {
            let prefix = [
                W::local_get("$parentScope"),
                W::call("$new_scope"),
                W::local_set("$scope"),
            ];
            let ordinary_entry = !top.iter().any(|top| top == name)
                && !suspended.contains(name)
                && module.get_function(name).unwrap().body.borrow().starts_with(&prefix);
            let body = module.get_function(name).unwrap().body.borrow();
            let cursor = ReadCursor { module, list: &body, at: 0, depth: 0 };
            let scope_snapshots = scope_snapshots(&cursor);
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
            read_walk(module, &body, 0, &mut |cursor, instruction| analyze(cursor, instruction, &mut info));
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
            if let Some(ids) = lazy.stubs.get(name) {
                // A stub's body only forwards its call; what the deferred body
                // will name stays where a child's references would keep it.
                info.uses = ids.clone();
                info.writes = ids.clone();
                info.eligible = false;
                info.ordinary_entry = false;
                info.opaque = false;
                info.opaque_why = None;
                info.why = Some("lazy stub");
            }
            info.lazy_outer = lazy.outer.get(name).cloned();
            info.tier0_owner = lazy.tier0_owners.get(name).cloned();
            info.free = info.uses.clone();
            info.free_writes = info.writes.clone();
            if environments && !info.eligible && info.ordinary_entry && !suspended.contains(name) {
                analyze_environments(module, name, &mut info);
            }
            info
        });
        functions.extend(names.into_iter().map(Name::from).zip(analyzed));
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
    // Functions that keep their environments: follow them. Those this
    // models expose no binding to code the pass cannot see.
    // OFFSCRIPT_ENVIRONMENTS=0 leaves them as before, for comparisons.
    let analysis_phase = crate::timings::phase("environments: analysis");
    for (name, info) in &mut functions {
        if environments && !info.eligible && info.ordinary_entry && !suspended.contains(name.as_str())
            && info.env.is_none() && info.env_failure.is_none()
        {
            analyze_environments(module, name, info);
        }
    }
    drop(analysis_phase);
    // Monotone fixed point also handles unfamiliar/shared function references
    // conservatively. Unoptimized functions do not hide potentially shadowed
    // names from their ancestors' capture analysis.
    loop {
        let mut changes = Vec::new();
        for (name, info) in &functions {
            let mut free = info.uses.clone();
            let mut free_writes = info.writes.clone();
            let mut opaque = info.opaque;
            let mut opaque_why = None;
            let mut child_needs_arguments = false;
            for child in &info.children {
                if let Some(child) = functions.get(child) {
                    free.extend(&child.free);
                    free_writes.extend(&child.free_writes);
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
                free_writes.retain(|id| !info.declarations.contains_key(id));
            } else if !info.sealed.is_empty() {
                free.retain(|id| !info.sealed.contains(id));
                free_writes.retain(|id| !info.sealed.contains(id));
            }
            if let Some(id) = arguments_id {
                if info.owns_arguments {
                    free.remove(&id);
                    free_writes.remove(&id);
                }
            }
            let needs_arguments =
                info.needs_arguments || (info.owns_arguments && child_needs_arguments);
            if free != info.free
                || free_writes != info.free_writes
                || opaque != info.opaque
                || needs_arguments != info.needs_arguments
            {
                changes.push((name.clone(), free, free_writes, opaque, opaque_why, needs_arguments));
            }
        }
        if changes.is_empty() {
            break;
        }
        for (name, free, free_writes, opaque, opaque_why, needs_arguments) in changes {
            let info = functions.get_mut(&name).unwrap();
            info.free = free;
            info.free_writes = free_writes;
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
                // Thousands of long-lived Wasm locals in a large initializer
                // explode the native backend's SSA/block state. Use the same
                // compact Scope cells as captured bindings instead. Small
                // functions keep their existing local-register fast path.
                .filter(|id| info.opaque || needed.contains(id) || info.declarations.len() > MAX_PROMOTED_BINDINGS)
                .enumerate()
                .map(|(slot, id)| (id, slot))
                .collect();
            (name.clone(), captures)
        })
        .collect();
    for (name, captures) in captured {
        functions.get_mut(&name).unwrap().captures = captures;
    }

    crate::timings::time("environments: plan", || plan_environments(&mut functions, arguments_id));
    let mut stats = Stats::default();
    for info in functions.values() {
        // array.new_fixed's AST representation uses u16. Leave very large
        // functions on the original path instead of truncating their layout.
        // (Checked below before any function is rewritten.)
        if info.eligible && info.captures.len() > u16::MAX as usize / 2 {
            return (Stats::default(), Default::default());
        }
    }
    let lazy_resolved: crate::lazy::Resolved = lazy
        .stubs
        .iter()
        .map(|(stub, ids)| (stub.clone(), ids.iter().map(|&id| (id, resolve_outer(stub, id, &functions))).collect()))
        .collect();
    for (name, info) in &functions {
        if !info.eligible {
            continue;
        }
        let resolved: BTreeMap<_, _> = info
            .uses
            .iter()
            .filter(|id| !info.declarations.contains_key(id))
            .map(|id| (*id, resolve_outer(name, *id, &functions)))
            .collect();
        let outer: BTreeMap<_, _> = resolved
            .iter()
            .filter_map(|(id, outer)| match outer {
                OuterBinding::Slot { depth, slot, binding, fixed } => Some((*id, (*depth, *slot, *binding, *fixed))),
                _ => None,
            })
            .collect();
        // A sloppy function's own name binding ignores writes: those keep
        // the runtime's lookup, so its references do too.
        let readonly: BTreeSet<i32> = outer
            .iter()
            .filter(|(_, (_, _, binding, _))| !crate::environments::writable(binding))
            .map(|(id, _)| *id)
            .collect();
        let cells: BTreeSet<_> = info.captures.keys().chain(outer.keys()).copied().collect();
        let slots: BTreeMap<_, _> = info
            .captures
            .iter()
            .map(|(id, slot)| (*id, *slot))
            .chain(outer.iter().map(|(id, (_, slot, _, _))| (*id, *slot)))
            .collect();
        let locals: BTreeSet<_> = info
            .declarations
            .keys()
            .filter(|id| !cells.contains(id))
            .copied()
            .collect();
        let mut prologue = environment(module, info);
        // The entries holding each slot, loaded once: the function's own
        // environment's, which nothing appends to (`$scope` is also
        // reassigned where scopes were saved and restored, which the code
        // generator cannot see through), or an enclosing one's, one local
        // per distance.
        let owners: BTreeMap<i32, crate::environments::Owner> = info
            .captures
            .keys()
            .map(|id| (*id, crate::environments::Owner::Entries(OWN.to_owned())))
            .chain(outer.iter().map(|(id, (depth, _, _, fixed))| {
                (*id, crate::environments::outer_slot_owner(*depth, *fixed))
            }))
            .collect();
        if !info.captures.is_empty() {
            prologue.extend([W::local_get("$scope"), W::struct_get("$Scope", "$entries"), W::local_set(OWN)]);
        }
        record_slot_names(
            module,
            name,
            owners.iter().filter_map(|(id, owner)| match owner {
                crate::environments::Owner::Entries(local) => Some((local.as_str(), slots[id], *id)),
                crate::environments::Owner::Scope(_) => None,
            }),
            &function_names,
            names,
        );
        let depths: BTreeSet<usize> =
            outer.values().filter(|(_, _, _, fixed)| *fixed).map(|(depth, _, _, _)| *depth).collect();
        prologue.extend(crate::environments::load_outer_entries(&depths));
        let function = module.get_function_mut(name).unwrap();
        for id in &locals {
            function.add_local_exact(local(*id), WasmType::Anyref);
        }
        let checked = outer.values().any(|(_, _, binding, fixed)| binding.tdz || binding.flags & 1 != 0 || !fixed);
        if checked {
            function.add_local_exact("$fs_environment_value", WasmType::Anyref);
            function.add_local_exact(crate::environments::CHECKED, WasmType::Anyref);
        }
        for depth in &depths {
            function.add_local_exact(crate::environments::outer_entries(*depth), WasmType::r#ref("$EntriesArray"));
        }
        if !info.captures.is_empty() {
            function.add_local_exact(OWN, WasmType::r#ref("$EntriesArray"));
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
                    | "$get_variable" | STABLE_READ | IMPORT_READ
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
                        code.extend(value_address(&owners[&id], slots[&id]));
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
                "$get_variable" | STABLE_READ | IMPORT_READ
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
            if readonly.contains(&id) && !matches!(target.as_str(), "$get_variable" | STABLE_READ | IMPORT_READ | "$get_variable_for_typeof") {
                return Some(instruction);
            }
            if !cells.contains(&id) && !locals.contains(&id) {
                // Globals or a reference crossing an unoptimized scope. A read
                // skips the environments that cannot hold the name.
                if matches!(target.as_str(), "$get_variable" | STABLE_READ | IMPORT_READ | "$get_variable_for_typeof")
                    && scope_argument(&args)
                    && let Some(OuterBinding::Dynamic { depth }) = resolved.get(&id).copied()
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
                "$get_variable" | STABLE_READ | IMPORT_READ | "$get_variable_for_typeof" | "$fs_get_binding_reference"
            );
            let code = if target == "$declare_variable" && args[3] == [W::i32_const(4)] {
                // Hoisted vars start undefined. Cells and Wasm locals already do.
                vec![W::Nop]
            } else if let Some((_, slot, binding, fixed)) = outer.get(&id).filter(|(_, _, b, _)| b.tdz || b.flags & 1 != 0) {
                // An enclosing function's lexical binding: check its marker,
                // and a constant throws on assignment.
                let mut env_stats = crate::environments::Stats::default();
                let owner = owners[&id].clone();
                if read {
                    crate::environments::read(owner, *slot, binding, &args[1][0], &mut env_stats)
                } else {
                    crate::environments::write(owner, *slot, binding, &args[1][0], args[2].clone(), !fixed, &mut env_stats)
                }
            } else if let Some((_, slot, binding, false)) = outer.get(&id).filter(|_| !read) {
                // An environment that can grow: its entries are found after
                // the value, which may wait for a promise.
                let mut env_stats = crate::environments::Stats::default();
                crate::environments::write(owners[&id].clone(), *slot, binding, &args[1][0], args[2].clone(), true, &mut env_stats)
            } else if cells.contains(&id) {
                let mut code = value_address(&owners[&id], slots[&id]);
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
    let rewrite_phase = crate::timings::phase("environments: rewrite");
    for (name, info) in &functions {
        let Some(env) = &info.env else { continue };
        let outer: BTreeMap<_, _> = env
            .ops
            .iter()
            .enumerate()
            .filter_map(|(index, op)| {
                let id = op.id?;
                (env.resolve(&op.value, id) == Resolved::Outer || env.resolution(index) == Resolved::Outer)
                    .then(|| (id, resolve_outer(name, id, &functions)))
            })
            .collect();
        record_slot_names(
            module,
            name,
            outer.iter().filter_map(|(id, outer)| match outer {
                OuterBinding::Slot { depth, slot, fixed: true, .. } => {
                    Some((crate::environments::outer_entries(*depth), *slot, *id))
                }
                _ => None,
            }),
            &function_names,
            names,
        );
        let plan = crate::environments::Plan {
            analysis: env,
            outer: &outer,
            needs_arguments: info.needs_arguments,
            arguments_id,
        };
        crate::environments::rewrite(module, name, &plan, &mut stats.env);
    }
    drop(rewrite_phase);
    crate::timings::time("lazy cold scopes", || {
        sink_cold_root_scopes(module, &functions, suspended, &mut stats);
    });
    cache_fallback_bindings(module, &functions, arguments_id, &mut stats);
    if crate::binding_report::enabled() {
        eprintln!("binding-report: environments {:?} lazy_scopes={}", stats.env, stats.lazy_scopes);
        for (name, info) in &functions {
            let status = if info.eligible {
                "optimized".to_owned()
            } else if info.env.is_some() {
                "environments".to_owned()
            } else if info.ordinary_entry && !info.opaque && info.parents.len() == 1 {
                format!("fallback: {} ({})", info.why.unwrap_or("?"), info.env_failure.as_deref().unwrap_or("-"))
            } else if info.opaque {
                format!(
                    "opaque: {} ({})",
                    info.opaque_why.as_deref().unwrap_or("?"),
                    info.env_failure.as_deref().unwrap_or("-")
                )
            } else {
                format!("kept: {}", info.why.unwrap_or("?"))
            };
            crate::binding_report::record_function(name, info.parents.iter().next().map(Name::as_str), status);
        }
    }
    (stats, lazy_resolved)
}

const LAZY_SCOPE: &str = "$fs_lazy_scope";
const LAZY_ENTRIES: &str = "$fs_lazy_entries";
const LAZY_TMP: &str = "$fs_lazy_tmp";
const MAX_LAZY_SLOTS: usize = 64;
const MAX_LAZY_ESCAPES: usize = 8;
const MAX_LAZY_ESCAPE_SLOTS: usize = 128;

fn wrap_list(list: InstructionsList) -> InstructionsListWrapped {
    std::rc::Rc::new(std::cell::RefCell::new(list))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ScopeVal {
    Depth(usize),
    Null,
    Mixed,
}

#[derive(Clone, PartialEq, Eq)]
struct LazyState {
    reachable: bool,
    /// Some path to this point has materialized the root environment.
    escaped: bool,
    scopes: BTreeMap<Name, ScopeVal>,
}

impl LazyState {
    fn unreachable() -> Self {
        Self {
            reachable: false,
            escaped: false,
            scopes: BTreeMap::new(),
        }
    }

    fn entry() -> Self {
        let mut scopes = BTreeMap::new();
        scopes.insert(Name::from("$scope"), ScopeVal::Depth(0));
        Self {
            reachable: true,
            escaped: false,
            scopes,
        }
    }

    fn join(&mut self, other: &Self) -> bool {
        if !other.reachable {
            return false;
        }
        if !self.reachable {
            *self = other.clone();
            return true;
        }
        let mut changed = false;
        if other.escaped && !self.escaped {
            self.escaped = true;
            changed = true;
        }
        for (local, value) in &mut self.scopes {
            if *value != ScopeVal::Mixed && other.scopes.get(local) != Some(value) {
                *value = ScopeVal::Mixed;
                changed = true;
            }
        }
        for local in other.scopes.keys() {
            if let std::collections::btree_map::Entry::Vacant(entry) =
                self.scopes.entry(local.clone())
            {
                entry.insert(ScopeVal::Mixed);
                changed = true;
            }
        }
        changed
    }
}

/// Locate the exact `(start, end)` index ranges of the `count` operands
/// consumed by the instruction at `at` in `list`, stopping `args[0]` as soon
/// as its value is produced (without swallowing preceding void statements).
fn exact_arg_spans_before<const N: usize>(
    module: &WatModule,
    list: &[W],
    at: usize,
) -> Option<[(usize, usize); N]> {
    let mut result = [(0, 0); N];
    let mut left = N;
    let mut stack_size = 0isize;
    let mut pos = at;
    let mut arg_end = at;
    let mut cur = 0isize;
    while left > 0 {
        if pos == 0 {
            return None;
        }
        pos -= 1;
        let (takes, produces) = tarnik_ast::cursor::stack_effect(module, &list[pos]);
        stack_size += produces - takes as isize;
        cur += produces - takes as isize;
        if cur == 1 {
            if left == 1 && stack_size == N as isize {
                result[0] = (pos, arg_end);
                return Some(result);
            }
            if left > 1 {
                let can_finish =
                    pos == 0 || tarnik_ast::cursor::stack_effect(module, &list[pos - 1]).1 != 0;
                if can_finish {
                    left -= 1;
                    result[left] = (pos, arg_end);
                    cur = 0;
                    arg_end = pos;
                }
            }
        }
    }
    None
}

struct EntryScope<'a> {
    start: usize,
    end: usize,
    metadata: Vec<&'a [W]>,
}

/// Match the fixed-layout constructor emitted by either binding rewrite.
/// Keep the exact metadata operands, including relocatable globals.
fn entry_scope<'a>(
    body: &'a [W],
    layout: &[crate::environments::Binding],
    has_own_entries: bool,
) -> Option<EntryScope<'a>> {
    let mut pos = 0;
    // Skip leading `load_outer_entries` sequences:
    //   local.get $parentScope (struct.get $Scope $parent ref.cast (ref $Scope))* struct.get $Scope $entries local.set $fs_outer_entries_N
    while pos < body.len() && body[pos] == W::local_get("$parentScope") {
        let mut scan = pos + 1;
        while scan + 1 < body.len()
            && body[scan] == W::struct_get("$Scope", "$parent")
            && body[scan + 1] == W::ref_cast(WasmType::r#ref("$Scope"))
        {
            scan += 2;
        }
        if scan + 1 < body.len()
            && body[scan] == W::struct_get("$Scope", "$entries")
            && matches!(&body[scan + 1], W::LocalSet(name) if name.starts_with("$fs_outer_entries_"))
        {
            pos = scan + 2;
        } else {
            break;
        }
    }
    if body.get(pos) != Some(&W::local_get("$parentScope")) {
        return None;
    }
    let mut end = pos + 1;
    let mut metadata = Vec::with_capacity(layout.len());
    for binding in layout {
        let len = match body.get(end..)? {
            [W::I32Const(_), W::RefI31, ..] => 2,
            [W::GlobalGet(_), ..] => 1,
            _ => return None,
        };
        metadata.push(&body[end..end + len]);
        end += len;
        if binding.tdz {
            if !body[end..].starts_with(&[W::i32_const(4), W::RefI31]) {
                return None;
            }
            end += 2;
        } else {
            if body.get(end) != Some(&W::ref_null_any()) {
                return None;
            }
            end += 1;
        }
    }
    let tail = [
        W::ArrayNewFixed("$EntriesArray".into(), (layout.len() * 2) as u16),
        W::i32_const(layout.len() as i32),
        W::ref_null(WasmType::ref_null("$I32Array")),
        W::struct_new("$Scope"),
        W::local_set("$scope"),
    ];
    if !body[end..].starts_with(&tail) {
        return None;
    }
    end += tail.len();
    if has_own_entries {
        if !body[end..].starts_with(&[
            W::local_get("$scope"),
            W::struct_get("$Scope", "$entries"),
            W::local_set(OWN),
        ]) {
            return None;
        }
        end += 3;
    }
    Some(EntryScope {
        start: pos,
        end,
        metadata,
    })
}

struct ReadSpan {
    scope_local: Option<Name>,
    end: usize,
    slot: usize,
}

struct WriteSpan {
    scope_local: Option<Name>,
    hops: usize,
    prefix_end: usize,
    set_at: usize,
    slot: usize,
}

struct ChildScopeStart {
    struct_new_at: usize,
    end: usize,
    parent_local: Name,
    tee_snap: Option<Name>,
}

struct ListIndex {
    reads: BTreeMap<usize, ReadSpan>,
    writes: BTreeMap<usize, WriteSpan>,
    child_starts: BTreeMap<usize, ChildScopeStart>,
    child_ends: BTreeSet<usize>,
    scope_uses: BTreeSet<usize>,
}

fn match_scope_entries_chain(
    slice: &[W],
    scope_locals: &NameSet,
    has_own_entries: bool,
) -> Option<(Option<Name>, usize)> {
    if has_own_entries && slice == [W::local_get(OWN)] {
        return Some((None, 0));
    }
    let W::LocalGet(local) = slice.first()? else {
        return None;
    };
    if !scope_locals.contains(local) {
        return None;
    }
    if slice.last() != Some(&W::struct_get("$Scope", "$entries")) {
        return None;
    }
    let mid = &slice[1..slice.len() - 1];
    if mid.len() % 2 != 0 {
        return None;
    }
    for pair in mid.chunks_exact(2) {
        if pair[0] != W::struct_get("$Scope", "$parent")
            || pair[1] != W::ref_cast(WasmType::r#ref("$Scope"))
        {
            return None;
        }
    }
    Some((Some(local.clone()), mid.len() / 2))
}

fn index_list(
    module: &WatModule,
    list: &[W],
    scope_locals: &NameSet,
    slot_count: usize,
    has_own_entries: bool,
) -> Option<ListIndex> {
    let mut reads = BTreeMap::new();
    let mut writes = BTreeMap::new();
    let mut child_starts = BTreeMap::new();
    let mut child_ends = BTreeSet::new();
    let mut scope_uses = BTreeSet::new();
    for (at, ins) in list.iter().enumerate() {
        match ins {
            W::ArrayGet(ty) if ty == "$EntriesArray" => {
                if let Some(spans) = exact_arg_spans_before::<2>(module, list, at) {
                    let arg0 = &list[spans[0].0..spans[0].1];
                    let arg1 = &list[spans[1].0..spans[1].1];
                    if let [W::I32Const(idx)] = arg1
                        && *idx > 0
                        && *idx % 2 == 1
                        && ((*idx as usize) / 2) < slot_count
                        && let Some((scope_local, 0)) =
                            match_scope_entries_chain(arg0, scope_locals, has_own_entries)
                    {
                        reads.insert(
                            spans[0].0,
                            ReadSpan {
                                scope_local,
                                end: at + 1,
                                slot: (*idx as usize) / 2,
                            },
                        );
                    }
                }
            }
            W::ArraySet(ty) if ty == "$EntriesArray" => {
                if let Some(spans) = exact_arg_spans_before::<3>(module, list, at) {
                    let arg0 = &list[spans[0].0..spans[0].1];
                    let arg1 = &list[spans[1].0..spans[1].1];
                    if let [W::I32Const(idx)] = arg1
                        && *idx > 0
                        && *idx % 2 == 1
                        && ((*idx as usize) / 2) < slot_count
                        && let Some((scope_local, hops)) =
                            match_scope_entries_chain(arg0, scope_locals, has_own_entries)
                    {
                        writes.insert(
                            spans[0].0,
                            WriteSpan {
                                scope_local,
                                hops,
                                prefix_end: spans[1].1,
                                set_at: at,
                                slot: (*idx as usize) / 2,
                            },
                        );
                    }
                }
            }
            W::StructNew(ty) if ty == "$Scope" => {
                if list.get(at + 1) != Some(&W::local_set("$scope")) {
                    return None;
                }
                let spans = exact_arg_spans_before::<4>(module, list, at)?;
                let arg0 = &list[spans[0].0..spans[0].1];
                let (parent_local, tee_snap) = match arg0 {
                    [W::LocalGet(s)] if scope_locals.contains(s) => (s.clone(), None),
                    [W::LocalGet(s), W::LocalTee(t)]
                        if scope_locals.contains(s) && scope_locals.contains(t) =>
                    {
                        (s.clone(), Some(t.clone()))
                    }
                    _ => return None,
                };
                child_starts.insert(
                    spans[0].0,
                    ChildScopeStart {
                        struct_new_at: at,
                        end: spans[0].1,
                        parent_local,
                        tee_snap,
                    },
                );
                child_ends.insert(at);
            }
            W::Call(name)
                if matches!(
                    name.as_str(),
                    "$new_function" | "$get_variable" | STABLE_READ | IMPORT_READ | "$get_variable_for_typeof"
                ) =>
            {
                let scope = if name == "$new_function" {
                    exact_arg_spans_before::<3>(module, list, at)
                        .filter(|[_, (start, end), _]| {
                            matches!(&list[*start..*end], [W::RefFunc(_)])
                        })
                        .map(|spans| spans[0])
                } else {
                    exact_arg_spans_before::<2>(module, list, at).map(|spans| spans[0])
                };
                if let Some((start, end)) = scope
                    && matches!(&list[start..end], [W::LocalGet(local)] if scope_locals.contains(local))
                {
                    scope_uses.insert(start);
                }
            }
            _ => {}
        }
    }
    Some(ListIndex {
        reads,
        writes,
        child_starts,
        child_ends,
        scope_uses,
    })
}

struct LazyWalker<'a> {
    module: &'a WatModule,
    scope_locals: &'a NameSet,
    values: &'a [Name],
    has_own_entries: bool,
    meta_ops: &'a [&'a [W]],
    entries_written: Vec<bool>,
    escape_count: usize,
    labels: Vec<(Name, LazyState)>,
    handlers: Vec<LazyState>,
    emit: bool,
}

impl<'a> LazyWalker<'a> {
    fn notify_handlers(&mut self, state: &LazyState) {
        for handler in &mut self.handlers {
            handler.join(state);
        }
    }

    fn emit_materialize(&self) -> InstructionsList {
        let mut init = vec![W::local_get("$parentScope")];
        for (slot, meta) in self.meta_ops.iter().enumerate() {
            init.extend(meta.iter().cloned());
            init.push(W::local_get(self.values[slot].clone()));
        }
        init.extend([
            W::ArrayNewFixed("$EntriesArray".into(), (self.values.len() * 2) as u16),
            W::local_tee(LAZY_ENTRIES),
            W::ref_cast(WasmType::r#ref("$EntriesArray")),
            W::i32_const(self.values.len() as i32),
            W::ref_null(WasmType::ref_null("$I32Array")),
            W::struct_new("$Scope"),
            W::local_set(LAZY_SCOPE),
        ]);
        vec![
            W::local_get(LAZY_SCOPE),
            W::RefTest(WasmType::NullRef),
            W::r#if(init, None),
            W::local_get(LAZY_SCOPE),
            W::ref_cast(WasmType::r#ref("$Scope")),
        ]
    }

    fn emit_read(&self, slot: usize, escaped: bool) -> InstructionsList {
        if !escaped || !self.entries_written[slot] {
            return vec![W::local_get(self.values[slot].clone())];
        }
        vec![
            W::local_get(LAZY_ENTRIES),
            W::RefTest(WasmType::NullRef),
            W::r#if(
                vec![
                    W::local_get(self.values[slot].clone()),
                    W::local_set(LAZY_TMP),
                ],
                Some(vec![
                    W::local_get(LAZY_ENTRIES),
                    W::ref_cast(WasmType::r#ref("$EntriesArray")),
                    W::i32_const((slot * 2 + 1) as i32),
                    W::ArrayGet("$EntriesArray".into()),
                    W::local_set(LAZY_TMP),
                ]),
            ),
            W::local_get(LAZY_TMP),
        ]
    }

    fn emit_write(&self, slot: usize, escaped: bool) -> InstructionsList {
        let mut code = vec![W::local_set(self.values[slot].clone())];
        if escaped {
            code.extend([
                W::local_get(LAZY_ENTRIES),
                W::RefTest(WasmType::NullRef),
                W::I32Eqz,
                W::r#if(
                    vec![
                        W::local_get(LAZY_ENTRIES),
                        W::ref_cast(WasmType::r#ref("$EntriesArray")),
                        W::i32_const((slot * 2 + 1) as i32),
                        W::local_get(self.values[slot].clone()),
                        W::ArraySet("$EntriesArray".into()),
                    ],
                    None,
                ),
            ]);
        }
        code
    }

    fn walk_slice(
        &mut self,
        list: &[W],
        state: &mut LazyState,
        uncond_entry: &mut bool,
    ) -> Option<InstructionsList> {
        let index = index_list(
            self.module,
            list,
            self.scope_locals,
            self.values.len(),
            self.has_own_entries,
        )?;
        let mut out = if self.emit {
            Vec::with_capacity(list.len())
        } else {
            Vec::new()
        };
        let mut active_writes: BTreeMap<usize, usize> = BTreeMap::new();
        let mut active_child_depths: BTreeMap<usize, usize> = BTreeMap::new();
        let mut i = 0;
        while i < list.len() {
            if !state.reachable {
                if self.emit {
                    out.extend(list[i..].iter().cloned());
                }
                break;
            }
            // 1. Root slot read.
            if let Some(span) = index.reads.get(&i) {
                let is_root = match &span.scope_local {
                    None => true,
                    Some(local) => match state.scopes.get(local).copied() {
                        Some(ScopeVal::Depth(0)) => true,
                        Some(ScopeVal::Depth(_)) => false,
                        _ => return None,
                    },
                };
                if is_root {
                    if self.emit {
                        out.extend(self.emit_read(span.slot, state.escaped));
                    }
                    i = span.end;
                    continue;
                }
            }
            // 2. Root slot write prefix (or child-scope write to root slot).
            if let Some(span) = index.writes.get(&i) {
                if span.hops == 0 {
                    let is_root = match &span.scope_local {
                        None => true,
                        Some(local) => match state.scopes.get(local).copied() {
                            Some(ScopeVal::Depth(0)) => true,
                            Some(ScopeVal::Depth(_)) => false,
                            _ => return None,
                        },
                    };
                    if is_root {
                        active_writes.insert(span.set_at, span.slot);
                        i = span.prefix_end;
                        continue;
                    }
                } else if let Some(local) = &span.scope_local {
                    match state.scopes.get(local).copied() {
                        Some(ScopeVal::Depth(d)) if d == span.hops => {
                            self.entries_written[span.slot] = true;
                        }
                        Some(ScopeVal::Depth(_)) => {}
                        _ => return None,
                    }
                }
            }
            // 3. Matching `array.set $EntriesArray` for an active root write.
            if let Some(&slot) = active_writes.get(&i) {
                if self.emit {
                    out.extend(self.emit_write(slot, state.escaped));
                }
                i += 1;
                continue;
            }
            // 4. Child `struct.new $Scope` parent operand.
            if let Some(cs) = index.child_starts.get(&i) {
                let Some(ScopeVal::Depth(d)) = state.scopes.get(&cs.parent_local).copied() else {
                    return None;
                };
                active_child_depths.insert(cs.struct_new_at, d);
                if let Some(snap) = &cs.tee_snap {
                    state.scopes.insert(snap.clone(), ScopeVal::Depth(d));
                }
                if d == 0 {
                    if *uncond_entry {
                        return None;
                    }
                    state.escaped = true;
                    self.escape_count += 1;
                    self.notify_handlers(state);
                    if self.emit {
                        out.extend(self.emit_materialize());
                    }
                } else if self.emit {
                    out.extend(list[i..cs.end].iter().cloned());
                }
                i = cs.end;
                continue;
            }
            // 5. Matching `struct.new $Scope; local.set $scope` for child scope.
            if index.child_ends.contains(&i) {
                let d = *active_child_depths.get(&i)?;
                if self.emit {
                    out.push(list[i].clone());
                    out.push(list[i + 1].clone());
                }
                state
                    .scopes
                    .insert(Name::from("$scope"), ScopeVal::Depth(d + 1));
                self.notify_handlers(state);
                i += 2;
                continue;
            }
            // 6. Snapshot copy (optionally with elided-block `local.tee snap`
            //    and/or elided-node local resets in between):
            //    `local.get src; [local.tee snap]; [node_resets...]; local.set dst`.
            if let W::LocalGet(src) = &list[i]
                && self.scope_locals.contains(src)
            {
                let mut scan = i + 1;
                let mut tee_snap = None;
                if let Some(W::LocalTee(snap)) = list.get(scan)
                    && self.scope_locals.contains(snap)
                {
                    tee_snap = Some(snap.clone());
                    scan += 1;
                }
                let resets_start = scan;
                while scan < list.len() {
                    if scan + 1 < list.len()
                        && list[scan] == W::ref_null_any()
                        && matches!(&list[scan + 1], W::LocalSet(nl) if nl.starts_with("$fs_node_"))
                    {
                        scan += 2;
                    } else if scan + 2 < list.len()
                        && list[scan] == W::i32_const(4)
                        && list[scan + 1] == W::RefI31
                        && matches!(&list[scan + 2], W::LocalSet(nl) if nl.starts_with("$fs_node_"))
                    {
                        scan += 3;
                    } else {
                        break;
                    }
                }
                if let Some(W::LocalSet(dst)) = list.get(scan)
                    && self.scope_locals.contains(dst)
                {
                    let Some(ScopeVal::Depth(d)) = state.scopes.get(src).copied() else {
                        return None;
                    };
                    if let Some(snap) = tee_snap {
                        state.scopes.insert(snap, ScopeVal::Depth(d));
                    }
                    state.scopes.insert(dst.clone(), ScopeVal::Depth(d));
                    self.notify_handlers(state);
                    if self.emit {
                        if d >= 1 {
                            out.extend(list[i..=scan].iter().cloned());
                        } else if scan > resets_start {
                            out.extend(list[resets_start..scan].iter().cloned());
                        }
                    }
                    i = scan + 1;
                    continue;
                }
            }
            // 7. ExtractParent: `local.get s; struct.get $Scope $parent; ref.cast (ref $Scope) [; local.set $scope]`.
            if i + 2 < list.len()
                && let W::LocalGet(s) = &list[i]
                && self.scope_locals.contains(s)
                && list[i + 1] == W::struct_get("$Scope", "$parent")
                && list[i + 2] == W::ref_cast(WasmType::r#ref("$Scope"))
            {
                let Some(ScopeVal::Depth(d)) = state.scopes.get(s).copied() else {
                    return None;
                };
                if list.get(i + 3) == Some(&W::local_set("$scope")) {
                    if d == 0 {
                        return None;
                    }
                    state
                        .scopes
                        .insert(Name::from("$scope"), ScopeVal::Depth(d - 1));
                    self.notify_handlers(state);
                    if d >= 2 && self.emit {
                        out.extend(list[i..i + 4].iter().cloned());
                    }
                    i += 4;
                    continue;
                }
                if d == 0 {
                    // Parent of root is always `$parentScope`.
                    if self.emit {
                        out.push(W::local_get("$parentScope"));
                    }
                    i += 3;
                    continue;
                }
                if self.emit {
                    out.extend(list[i..i + 3].iter().cloned());
                }
                i += 3;
                continue;
            }
            // 8. Remaining instructions and structured control flow.
            match &list[i] {
                W::Identifier(_) => return None,
                W::Call(name)
                    if matches!(
                        name.as_str(),
                        "$async_function_start" | "$__await__" | "$__await_drop__"
                    ) =>
                {
                    return None;
                }
                W::LocalGet(s) if self.scope_locals.contains(s) => {
                    match state.scopes.get(s).copied() {
                        Some(ScopeVal::Depth(0)) => {
                            if *uncond_entry || !index.scope_uses.contains(&i) {
                                return None;
                            }
                            state.escaped = true;
                            self.escape_count += 1;
                            self.notify_handlers(state);
                            if self.emit {
                                out.extend(self.emit_materialize());
                            }
                        }
                        Some(ScopeVal::Depth(_)) => {
                            // A dynamic operation on a descendant can reach
                            // the materialized root through its parent chain.
                            if !index.scope_uses.contains(&i)
                                && list.get(i + 1) != Some(&W::struct_get("$Scope", "$entries"))
                            {
                                self.entries_written.fill(true);
                            }
                            if self.emit {
                                out.push(list[i].clone());
                            }
                        }
                        Some(ScopeVal::Null) => {
                            if self.emit {
                                out.push(list[i].clone());
                            }
                        }
                        _ => return None,
                    }
                }
                W::LocalSet(s) | W::LocalTee(s) if self.scope_locals.contains(s) => {
                    if i > 0 && list[i - 1] == W::ref_null(WasmType::ref_null("$Scope")) {
                        state.scopes.insert(s.clone(), ScopeVal::Null);
                        self.notify_handlers(state);
                        if self.emit {
                            out.push(list[i].clone());
                        }
                        i += 1;
                        continue;
                    }
                    return None;
                }
                W::LocalGet(s) | W::LocalSet(s) | W::LocalTee(s)
                    if self.has_own_entries && s == OWN =>
                {
                    return None;
                }
                W::Block {
                    label,
                    signature,
                    instructions,
                } => {
                    self.labels.push((label.clone(), LazyState::unreachable()));
                    let inner = instructions.borrow();
                    let rewritten = self.walk_slice(&inner, state, uncond_entry)?;
                    drop(inner);
                    let (_, exit_state) = self.labels.pop().unwrap();
                    state.join(&exit_state);
                    if self.emit {
                        out.push(W::Block {
                            label: label.clone(),
                            signature: signature.clone(),
                            instructions: wrap_list(rewritten),
                        });
                    }
                }
                W::Loop {
                    label,
                    instructions,
                } => {
                    *uncond_entry = false;
                    let mut entry = state.clone();
                    let inner = instructions.borrow();
                    let saved_emit = self.emit;
                    let saved_escapes = self.escape_count;
                    self.emit = false;
                    let mut stable = None;
                    for _ in 0..8 {
                        self.labels.push((label.clone(), LazyState::unreachable()));
                        let mut body_state = entry.clone();
                        let mut u = false;
                        self.escape_count = saved_escapes;
                        self.walk_slice(&inner, &mut body_state, &mut u)?;
                        let (_, backedge) = self.labels.pop().unwrap();
                        if !entry.join(&backedge) {
                            stable = Some(body_state);
                            break;
                        }
                    }
                    let mut exit_state = stable?;
                    self.emit = saved_emit;
                    if self.emit {
                        self.labels.push((label.clone(), LazyState::unreachable()));
                        let mut body_state = entry.clone();
                        let mut u = false;
                        let rewritten = self.walk_slice(&inner, &mut body_state, &mut u)?;
                        let _ = self.labels.pop();
                        exit_state = body_state;
                        out.push(W::Loop {
                            label: label.clone(),
                            instructions: wrap_list(rewritten),
                        });
                    }
                    drop(inner);
                    *state = exit_state;
                }
                W::If { then, r#else } => {
                    let entry = state.clone();
                    let mut then_state = entry.clone();
                    let mut u_then = false;
                    let then_inner = then.borrow();
                    let then_out = self.walk_slice(&then_inner, &mut then_state, &mut u_then)?;
                    drop(then_inner);
                    let (mut else_state, else_out) = if let Some(else_list) = r#else {
                        let mut es = entry;
                        let mut u_else = false;
                        let else_inner = else_list.borrow();
                        let eo = self.walk_slice(&else_inner, &mut es, &mut u_else)?;
                        drop(else_inner);
                        (es, Some(wrap_list(eo)))
                    } else {
                        (entry, None)
                    };
                    else_state.join(&then_state);
                    *state = else_state;
                    *uncond_entry = false;
                    if self.emit {
                        out.push(W::If {
                            then: wrap_list(then_out),
                            r#else: else_out,
                        });
                    }
                }
                W::Try {
                    try_block,
                    catches,
                    catch_all,
                } => {
                    *uncond_entry = false;
                    self.handlers.push(state.clone());
                    let mut try_state = state.clone();
                    let mut u = false;
                    let tb = try_block.borrow();
                    let tb_out = self.walk_slice(&tb, &mut try_state, &mut u)?;
                    drop(tb);
                    let catch_entry = self.handlers.pop().unwrap();
                    let mut merged = try_state;
                    let mut catches_out = Vec::with_capacity(catches.len());
                    for (tag, body) in catches {
                        let mut cs = catch_entry.clone();
                        let mut uc = false;
                        let cb = body.borrow();
                        let co = self.walk_slice(&cb, &mut cs, &mut uc)?;
                        drop(cb);
                        merged.join(&cs);
                        if self.emit {
                            catches_out.push((tag.clone(), wrap_list(co)));
                        }
                    }
                    let catch_all_out = if let Some(body) = catch_all {
                        let mut cs = catch_entry;
                        let mut uc = false;
                        let cb = body.borrow();
                        let co = self.walk_slice(&cb, &mut cs, &mut uc)?;
                        drop(cb);
                        merged.join(&cs);
                        if self.emit { Some(wrap_list(co)) } else { None }
                    } else {
                        None
                    };
                    *state = merged;
                    if self.emit {
                        out.push(W::Try {
                            try_block: wrap_list(tb_out),
                            catches: catches_out,
                            catch_all: catch_all_out,
                        });
                    }
                }
                W::Br(label) => {
                    self.labels
                        .iter_mut()
                        .rev()
                        .find(|(l, _)| l == label)?
                        .1
                        .join(state);
                    state.reachable = false;
                    *uncond_entry = false;
                    if self.emit {
                        out.push(list[i].clone());
                    }
                }
                W::BrIf(label) => {
                    self.labels
                        .iter_mut()
                        .rev()
                        .find(|(l, _)| l == label)?
                        .1
                        .join(state);
                    *uncond_entry = false;
                    if self.emit {
                        out.push(list[i].clone());
                    }
                }
                W::Return | W::ReturnCall(_) => {
                    state.reachable = false;
                    *uncond_entry = false;
                    if self.emit {
                        out.push(list[i].clone());
                    }
                }
                W::Throw(_) => {
                    self.notify_handlers(state);
                    state.reachable = false;
                    *uncond_entry = false;
                    if self.emit {
                        out.push(list[i].clone());
                    }
                }
                _ => {
                    if self.emit {
                        out.push(list[i].clone());
                    }
                }
            }
            i += 1;
        }
        Some(out)
    }
}

/// Sink eager root `$Scope` + `$EntriesArray` allocations into cold closure or
/// cold child-scope creation branches. Captured bindings live in Wasm locals on
/// hot synchronous paths and materialize the shared heap `$Scope` lazily on
/// demand at the first escape site, keeping any post-escape writes (and any
/// child-mutated reads) synchronized with `$EntriesArray`.
fn sink_cold_root_scopes(
    module: &mut WatModule,
    functions: &NameMap<Function>,
    suspended: &BTreeSet<String>,
    stats: &mut Stats,
) {
    for (name, info) in functions {
        if info.opaque || suspended.contains(name.as_str()) {
            continue;
        }
        let (layout, has_own_entries) = if info.eligible {
            if info.captures.is_empty() || info.captures.len() > MAX_LAZY_SLOTS {
                continue;
            }
            let mut by_slot = vec![
                crate::environments::Binding {
                    id: 0,
                    flags: 0,
                    tdz: false
                };
                info.captures.len()
            ];
            for (&id, &slot) in &info.captures {
                by_slot[slot] = crate::environments::Binding {
                    id,
                    flags: info.declarations[&id],
                    tdz: false,
                };
            }
            (by_slot, true)
        } else if let Some(env) = &info.env {
            let Some(root) = env.root else { continue };
            let node = &env.nodes[root];
            if env.mapped
                || node.elided
                || node.layout.is_empty()
                || node.layout.len() > MAX_LAZY_SLOTS
                || !node.late.is_empty()
                || node.appended
            {
                continue;
            }
            (node.layout.clone(), false)
        } else {
            continue;
        };
        let all_children_known = info.children.iter().all(|c| functions.contains_key(c));
        let child_written: Vec<bool> = if !all_children_known {
            vec![true; layout.len()]
        } else {
            layout
                .iter()
                .map(|b| {
                    info.children
                        .iter()
                        .any(|c| functions[c].free_writes.contains(&b.id))
                })
                .collect()
        };
        let (new_body, values, needs_read_temp) = {
            let Some(function) = module.get_function(name.as_str()) else {
                continue;
            };
            let body = function.body.borrow();
            let Some(entry) = entry_scope(&body, &layout, has_own_entries) else {
                continue;
            };
            let values: Vec<Name> = (0..layout.len())
                .map(|slot| format!("$fs_lazy_v_{slot}").into())
                .collect();
            let mut scope_locals = NameSet::new();
            scope_locals.insert(Name::from("$scope"));
            for (local_name, ty) in &function.locals {
                if matches!(ty, WasmType::Ref(t, _) if t == "$Scope") {
                    scope_locals.insert(local_name.clone());
                }
            }
            // Verify every path and discover writes through descendants before
            // choosing which outer reads can always use their Wasm local.
            let mut walker = LazyWalker {
                module,
                scope_locals: &scope_locals,
                values: &values,
                has_own_entries,
                meta_ops: &entry.metadata,
                entries_written: child_written,
                escape_count: 0,
                labels: Vec::new(),
                handlers: Vec::new(),
                emit: false,
            };
            let mut state = LazyState::entry();
            let mut uncond_entry = true;
            if walker
                .walk_slice(&body[entry.end..], &mut state, &mut uncond_entry)
                .is_none()
            {
                continue;
            }
            if walker.escape_count == 0
                || walker.escape_count > MAX_LAZY_ESCAPES
                || walker.escape_count * layout.len() > MAX_LAZY_ESCAPE_SLOTS
            {
                continue;
            }
            walker.emit = true;
            walker.escape_count = 0;
            let Some(tail) =
                walker.walk_slice(&body[entry.end..], &mut LazyState::entry(), &mut true)
            else {
                continue;
            };
            let mut assembled = Vec::with_capacity(
                entry.start + layout.len() * 3 + scope_locals.len() * 2 + tail.len(),
            );
            assembled.extend(body[..entry.start].iter().cloned());
            // Keep any non-nullable `(ref $Scope)` local definitely assigned for
            // Wasm GC validation.
            for (local_name, ty) in &function.locals {
                if scope_locals.contains(local_name)
                    && matches!(ty, WasmType::Ref(_, tarnik_ast::Nullable::False))
                {
                    assembled.extend([
                        W::local_get("$parentScope"),
                        W::local_set(local_name.clone()),
                    ]);
                }
            }
            for (value, binding) in values.iter().zip(&layout) {
                if binding.tdz {
                    assembled.extend([W::i32_const(4), W::RefI31, W::local_set(value.clone())]);
                }
            }
            assembled.extend(tail);
            let needs_read_temp = walker.entries_written.contains(&true);
            (assembled, values, needs_read_temp)
        };
        let function = module.get_function_mut(name.as_str()).unwrap();
        function.add_local_exact(LAZY_SCOPE, WasmType::ref_null("$Scope"));
        function.add_local_exact(LAZY_ENTRIES, WasmType::ref_null("$EntriesArray"));
        if needs_read_temp {
            function.add_local_exact(LAZY_TMP, WasmType::Anyref);
        }
        for value in values {
            function.add_local_exact(value, WasmType::Anyref);
        }
        *function.body.borrow_mut() = new_body;
        if has_own_entries {
            if let Some(entries) = std::sync::Arc::make_mut(&mut module.slot_names).get_mut(name) {
                entries.retain(|(local, _, _)| local.as_str() != OWN);
            }
        }
        stats.lazy_scopes += 1;
    }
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
    functions: &NameMap<Function>,
    arguments_id: Option<i32>,
    stats: &mut Stats,
) {
    let cache = |id| format!("$fs_cached_binding_{id}");
    let cache_slot = |id| format!("$fs_cached_slot_{id}");
    let mut installed = false;
    for (name, info) in functions {
        if info.eligible || info.env.is_some() || !info.ordinary_entry || info.opaque || info.parents.len() != 1 {
            continue;
        }
        // Keep large fallback environments in their existing Scope storage,
        // rather than adding one local/cache pair for every binding.
        if info.root_bindings.len() > MAX_PROMOTED_BINDINGS { continue; }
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
                        cursor.get_call_arguments().unwrap()[1][0].clone(),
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
                        args[1][0].clone(),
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
    fn unrenamed_root_lexicals_use_checked_locals() {
        // As with a relocatable name, make the front end leave the actual
        // binding key in place. Ordinary scripts can otherwise use a renamed
        // key and bypass environment analysis entirely.
        let artifact = crate::compile_javascript_with_options(
            include_str!("../tests/js/promoted-root-lexicals.js"),
            crate::JavascriptOptions { optimize_forwarding: false, ..Default::default() },
        ).unwrap();
        let body = artifact.wat.split("\n    (func ")
            .filter(|s| s.lines().next().is_some_and(|line| line.contains("calculate-")))
            .max_by_key(|s| s.len()) // Select the body, skipping its argument adapter.
            .expect("calculate body");
        assert!(body.contains("$fs_node_") && !body.contains("array.new_fixed $EntriesArray"), "{body}");
        assert_eq!(
            crate::run_program(&artifact.wasm, Default::default()).unwrap(),
            include_str!("../tests/js/promoted-root-lexicals.stdout"),
        );
    }

    #[test]
    fn kept_environments_bound_promoted_locals_and_leave_small_functions_fast() {
        fn source(name: &str, count: usize) -> String {
            let mut source = format!("function {name}(x){{");
            for n in 0..count { source.push_str(&format!("var v{n}=x;")); }
            source.push_str("try { if(x===null)throw x; return [");
            for n in 0..count { source.push_str(&format!("v{n},")); }
            source.push_str("];} catch(error){return [error];}}\n");
            source
        }
        let source = source("largeKeptBindings", 600) + &source("smallKeptBindings", 20);
        let artifact = crate::compile_javascript(&source).unwrap();
        let counts: Vec<_> = ["largeKeptBindings-", "smallKeptBindings-"].iter().map(|name| {
            let bodies: Vec<_> = artifact.wat.split("\n    (func ")
                .filter(|body| body.lines().next().is_some_and(|line| line.contains(name))).collect();
            assert!(!bodies.is_empty(), "missing {name}");
            bodies.iter().map(|body| body.matches("$fs_binding_").count()).sum::<usize>()
        }).collect();
        assert_eq!(counts[0], 0, "large kept environment still promoted binding locals");
        assert!(counts[1] > 0, "small kept environment lost its local fast path");
    }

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

    #[test]
    fn per_binding_scope_elision_with_non_capturing_and_partial_closures() {
        let source = r#"
            function nonCapturingInner(tag, input) {
                const isHtmlTag = tag.tag === "meta";
                for (const prop in input) {
                    const isData = prop.startsWith("data-");
                    let key = prop;
                    if (isHtmlTag && !isData) {
                        key = prop.replace(/[A-Z]/g, (letter) => letter.toLowerCase());
                    }
                    const value = input[prop];
                    if (value !== void 0) {
                        const preserveString = isData || key === "content";
                        tag.props[key] = preserveString ? String(value) : value;
                    }
                }
                return tag;
            }
            function partialCaptureBlock(x) {
                let reader;
                {
                    const captured = x + 1;
                    const uncap1 = x + 2;
                    let uncap2 = uncap1 * 3;
                    uncap2 += 1;
                    reader = () => captured;
                    if (uncap2 !== (x + 2) * 3 + 1) throw new Error("bad uncap2");
                }
                return reader();
            }
            const out = nonCapturingInner({ tag: "meta", props: {} }, { fetchPriority: "high", content: 7 });
            print(out.props.fetchpriority + "|" + out.props.content + "|" + partialCaptureBlock(4));
        "#;
        // Disable lexical renaming so `environments.rs` handles all block/root lexicals directly.
        let artifact = crate::compile_javascript_with_options(
            source,
            crate::JavascriptOptions {
                optimize_forwarding: false,
                ..Default::default()
            },
        )
        .unwrap();
        let find_body = |prefix: &str| {
            artifact
                .wat
                .split("\n    (func ")
                .filter(|s| s.lines().next().is_some_and(|line| line.contains(prefix)))
                .max_by_key(|s| s.len())
                .unwrap_or_else(|| panic!("missing {prefix}"))
        };
        let non_cap = find_body("nonCapturingInner-");
        assert!(
            !non_cap.contains("struct.new $Scope") && !non_cap.contains("array.new_fixed $EntriesArray"),
            "nonCapturingInner kept a heap Scope despite non-capturing arrow:\n{non_cap}"
        );
        let partial = find_body("partialCaptureBlock-");
        assert!(
            partial.contains("$fs_node_")
                && partial.contains("array.new_fixed $EntriesArray 2")
                && !partial.contains("array.new_fixed $EntriesArray 6"),
            "partialCaptureBlock did not shrink Scope to captured-only slot:\n{partial}"
        );
        assert_eq!(
            crate::run_program(&artifact.wasm, Default::default()).unwrap(),
            "high|7|5\n"
        );
    }
}
