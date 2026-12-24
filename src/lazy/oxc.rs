//! Ordinary lazy selection from checked syntax and the engine catalog.
//! No parser positions, source rescans, or compatibility scope graph.
use super::{Candidate, LazyOptions, Selection};
use crate::function_catalog::{FunctionCatalog, Kind};
use offscript_interner::Interner;
use jawsm::lazy::{LazyCandidate, LazyKind, OxcLazyCandidate};
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use std::collections::{HashMap, HashSet};

pub(crate) fn select(
    program: &Program<'_>, catalog: &FunctionCatalog, source: &str,
    script: usize, identity: (u64, u32), options: &LazyOptions, interner: &mut Interner,
    selection: &mut Selection,
) -> HashMap<u32, OxcLazyCandidate> {
    select_mode(&program.body, catalog, source, script, identity, options, interner, selection, false, &[])
}

/// Native lazy eval bodies keep all captures in the caller's environment.
/// The ordinary selector still excludes eval, with, super and class contexts.
pub(crate) fn select_dynamic(
    program: &Program<'_>, catalog: &FunctionCatalog, source: &str,
    identity: (u64, u32), options: &LazyOptions, interner: &mut Interner,
    selection: &mut Selection,
) -> HashMap<u32, OxcLazyCandidate> {
    select_mode(&program.body, catalog, source, 0, identity, options, interner, selection, true, &[])
}

pub(crate) fn select_module_native(
    statements: &[Statement<'_>], catalog: &FunctionCatalog, source: &str,
    identity: (u64, u32), options: &LazyOptions, interner: &mut Interner,
    selection: &mut Selection, eager: &[bool],
) -> HashMap<u32, OxcLazyCandidate> {
    select_mode(statements, catalog, source, 0, identity, options, interner, selection, true, eager)
}

fn select_mode(
    statements: &[Statement<'_>], catalog: &FunctionCatalog, source: &str,
    script: usize, identity: (u64, u32), options: &LazyOptions, interner: &mut Interner,
    selection: &mut Selection, dynamic: bool, eager: &[bool],
) -> HashMap<u32, OxcLazyCandidate> {
    let static_scope = !dynamic && catalog.global_resolution();
    selection.nested.push(static_scope);
    if script < options.eager_prefix || options.eager_scripts.as_ref().is_some_and(|scripts| scripts.contains(&script))
        || options.tier_threshold == Some(0) { return HashMap::new(); }
    let nested = static_scope.then(|| {
        let mut names = catalog.bindings.iter().filter(|binding| binding.scope != 0)
            .map(|binding| binding.name).collect::<HashSet<_>>();
        // Annex B can merge block/if declarations into root var symbols.
        // Walk only top-level statement structure: expressions and function
        // bodies cannot introduce another global block declaration.
        let mut blocks = GlobalBlocks { catalog, names: &mut names };
        for statement in statements {
            if !matches!(statement, Statement::FunctionDeclaration(_)) {
                blocks.visit_statement(statement);
            }
        }
        names
    });
    // Standalone bodies must not depend on the creator's dynamic/class state.
    // Propagate subtree rejection in one reverse pass, rather than rescan every
    // enclosing function in a deeply nested script.
    let mut unsafe_body: Vec<_> = catalog.functions.iter().enumerate().map(|(id, f)|
        f.direct_eval || f.with || f.super_property || f.super_call
            || eager.get(id).copied().unwrap_or(false)).collect();
    for class in &catalog.classes {
        unsafe_body[catalog.scopes[class.scope as usize].function as usize] = true;
    }
    // A direct eval can add bindings to its function's environments: keep
    // every function below one eager, under the creator's scope walks.
    if static_scope && catalog.nested_direct_eval() {
        let mut below_eval = vec![false; unsafe_body.len()];
        for index in 1..unsafe_body.len() {
            if let Some(parent) = catalog.functions[index].parent.map(|p| p as usize) {
                debug_assert!(parent < index);
                below_eval[index] = below_eval[parent] || catalog.functions[parent].direct_eval;
                unsafe_body[index] |= below_eval[index];
            }
        }
    }
    for index in (1..unsafe_body.len()).rev() {
        if unsafe_body[index] {
            if let Some(parent) = catalog.functions[index].parent { unsafe_body[parent as usize] = true; }
        }
    }
    let mut select = Select {
        catalog, interner, selection, options, script: script as u32,
        identity, nested,
        ranges: options.eager_profile.as_ref().and_then(|profile| profile.ranges(script, source)),
        invoked: HashSet::new(), unsafe_body, blocked: 0, candidates: HashMap::new(),
    };
    for statement in statements { select.visit_statement(statement); }
    select.candidates
}

/// All captures in eval resolve through the eval environment, including
/// globals: there is no classic-script nested-name optimization here.
pub(crate) fn select_eval(
    catalog: &FunctionCatalog, bodies: Vec<crate::tier0::EvalBody>,
    source: &str, identity: (u64, u32), options: &LazyOptions, interner: &mut Interner,
    selection: &mut Selection,
) -> HashMap<u32, OxcLazyCandidate> {
    selection.nested.push(false);
    let mut candidates = HashMap::with_capacity(bodies.len());
    let ranges = options.eager_profile.as_ref().and_then(|profile| profile.ranges(0, source));
    for leaf in bodies {
        let f = &catalog.functions[leaf.function as usize];
        debug_assert!(leaf.function != 0);
        // Deferred arrows must not depend on the creator's home object
        // (call_protocol::home_capture). The eval-tree filters establish it.
        debug_assert!(f.kind != Kind::Arrow || !(f.super_property || f.super_call || f.direct_eval || f.with));
        selection.stats.functions += 1;
        if options.eager_prefix != 0 || options.eager_scripts.as_ref().is_some_and(|s| s.contains(&0))
            || ((f.end.byte - f.start.byte) as usize) < options.min_bytes
            || options.eager.as_ref().is_some_and(|s| s.contains(&(f.start.line, f.start.column)))
            || ranges.is_some_and(|ranges| ranges.range(..=f.start.byte).next_back().is_some_and(|(_, end)| f.end.byte <= *end)) {
            continue;
        }
        let mut free: Vec<_> = catalog.captures[f.captures.start as usize..f.captures.end as usize].iter()
            .map(|capture| interner.get_or_intern(catalog.name(capture.name))).collect();
        free.sort_unstable();
        free.dedup();
        let kind = if f.kind == Kind::BaseConstructor { LazyKind::BaseConstructor }
            else if f.kind == Kind::DerivedConstructor { LazyKind::DerivedConstructor }
            else if f.kind == Kind::Arrow { LazyKind::Arrow }
            else if f.method { LazyKind::Method }
            else if leaf.expression { LazyKind::Expression } else { LazyKind::Declaration };
        let candidate = u32::try_from(selection.found.len()).expect("eval candidate count");
        if matches!(kind, LazyKind::BaseConstructor | LazyKind::DerivedConstructor) {
            let class = &catalog.classes[f.class.expect("constructor class") as usize];
            selection.constructor_prefixes.insert(candidate, f.start.byte - class.start);
        }
        selection.found.push(Candidate { script: 0, start: f.start.byte, end: f.end.byte,
            start_unit: f.start.utf16, kind, global_name: false, initializers: false });
        let outline = leaf.body.needs_creations();
        // Ordinals are per owner/kind. Sort once so helper admission does not
        // repeatedly scan a long literal list while walking checked syntax.
        let mut islands = leaf.body.island_requests();
        islands.sort_unstable();
        islands.dedup();
        selection.tier0_bodies.insert(candidate, leaf.body);
        candidates.insert(f.start.byte, OxcLazyCandidate {
            candidate: LazyCandidate { kind, candidate, free, tier0: true, islands, initializers: false },
            identity, start: f.start.utf16, end: f.end.utf16, outline,
        });
        selection.stats.deferred += 1;
        selection.stats.deferred_bytes += (f.end.byte - f.start.byte) as usize;
    }
    candidates
}

struct GlobalBlocks<'a> {
    catalog: &'a FunctionCatalog,
    names: &'a mut HashSet<u32>,
}
impl<'a> Visit<'a> for GlobalBlocks<'_> {
    fn visit_expression(&mut self, _: &Expression<'a>) {}
    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
    fn visit_class(&mut self, _: &Class<'a>) {}
    fn visit_function(&mut self, function: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {
        if function.r#type == FunctionType::FunctionDeclaration {
            let scope = function.scope_id.get().unwrap();
            let f = &self.catalog.functions[self.catalog.scopes[scope.index()].function as usize];
            if let Some(name) = f.name { self.names.insert(name); }
        }
    }
}

struct Select<'a> {
    catalog: &'a FunctionCatalog,
    interner: &'a mut Interner,
    selection: &'a mut Selection,
    options: &'a LazyOptions,
    script: u32,
    identity: (u64, u32),
    nested: Option<HashSet<u32>>,
    ranges: Option<&'a std::collections::BTreeMap<u32, u32>>,
    invoked: HashSet<u32>,
    unsafe_body: Vec<bool>,
    blocked: usize,
    candidates: HashMap<u32, OxcLazyCandidate>,
}

impl Select<'_> {
    fn consider(&mut self, scope: oxc_syntax::scope::ScopeId, kind: LazyKind) -> bool {
        let id = self.catalog.scopes[scope.index()].function as usize;
        let f = &self.catalog.functions[id];
        let stats = &mut self.selection.stats;
        stats.functions += 1;
        if self.blocked != 0 || self.unsafe_body[id] || f.generator || f.asynchronous
            || (f.kind == Kind::Arrow && f.new_target)
            || matches!(f.kind, Kind::BaseConstructor | Kind::DerivedConstructor) {
            stats.unsupported += 1;
            return false;
        }
        if self.invoked.contains(&f.start.byte) {
            stats.invoked += 1;
            return false;
        }
        if self.options.eager.as_ref().is_some_and(|eager| eager.contains(&(f.start.line, f.start.column)))
            || self.ranges.and_then(|ranges| ranges.range(..=f.start.byte).next_back())
                .is_some_and(|(_, &end)| f.end.byte <= end) {
            stats.profiled += 1;
            return false;
        }
        if ((f.end.byte - f.start.byte) as usize) < self.options.min_bytes {
            stats.small += 1;
            return false;
        }
        let mut free: Vec<_> = self.catalog.captures[f.captures.start as usize..f.captures.end as usize].iter()
            .filter(|capture| self.nested.as_ref().is_none_or(|nested|
                capture.scope().is_some_and(|scope| scope != 0) || nested.contains(&capture.name) || self.catalog.name(capture.name) == "arguments"))
            .map(|capture| self.interner.get_or_intern(self.catalog.name(capture.name))).collect();
        free.sort_unstable();
        free.dedup();
        if free.capacity() > free.len().saturating_mul(4).max(64) { free.shrink_to_fit(); }
        let global_name = kind == LazyKind::Declaration && f.name.is_some_and(|name|
            self.nested.as_ref().is_some_and(|nested| !nested.contains(&name)));
        let candidate = u32::try_from(self.selection.found.len()).expect("lazy candidate count");
        self.selection.found.push(Candidate {
            script: self.script, start: f.start.byte, end: f.end.byte, start_unit: f.start.utf16,
            kind, global_name, initializers: false,
        });
        self.candidates.insert(f.start.byte, OxcLazyCandidate {
            candidate: LazyCandidate { kind, candidate, free, tier0: false, islands: Vec::new(), initializers: false },
            identity: self.identity, start: f.start.utf16, end: f.end.utf16, outline: false,
        });
        stats.deferred += 1;
        stats.deferred_bytes += (f.end.byte - f.start.byte) as usize;
        true
    }

    fn invoked(&mut self, expression: &Expression<'_>) -> bool {
        let expression = expression.get_inner_expression();
        let start = match expression {
            Expression::FunctionExpression(f) => f.span.start,
            Expression::ArrowFunctionExpression(f) => f.span.start,
            Expression::StaticMemberExpression(member) if matches!(member.property.name.as_str(), "call" | "apply") => {
                return self.invoked(&member.object);
            }
            _ => return false,
        };
        self.invoked.insert(start);
        true
    }
}

impl<'a> Visit<'a> for Select<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if self.invoked(&call.callee) {
            for argument in &call.arguments {
                if let Some(expression) = argument.as_expression() { self.invoked(expression); }
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
        let kind = if function.r#type == FunctionType::FunctionDeclaration { LazyKind::Declaration } else { LazyKind::Expression };
        if !self.consider(function.scope_id.get().unwrap(), kind) { walk::walk_function(self, function, flags); }
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        if !self.consider(arrow.scope_id.get().unwrap(), LazyKind::Arrow) { walk::walk_arrow_function_expression(self, arrow); }
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        if property.method || property.kind != PropertyKind::Init {
            if let Expression::FunctionExpression(function) = &property.value {
                if self.consider(function.scope_id.get().unwrap(), LazyKind::Method) {
                    // Computed keys run now, even when their method body is deferred.
                    self.visit_property_key(&property.key);
                    return;
                }
                self.visit_property_key(&property.key);
                walk::walk_function(self, function, oxc_syntax::scope::ScopeFlags::empty());
                return;
            }
        }
        walk::walk_object_property(self, property);
    }

    fn visit_with_statement(&mut self, statement: &WithStatement<'a>) {
        self.visit_expression(&statement.object);
        self.blocked += 1;
        self.visit_statement(&statement.body);
        self.blocked -= 1;
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        // Class-side fields, private environments and super hooks remain eager.
        self.blocked += 1;
        walk::walk_class(self, class);
        self.blocked -= 1;
    }
}
