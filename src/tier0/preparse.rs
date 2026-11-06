//! Opt-in lifetime spike, not a syntax-only parser. Validation and capture
//! analysis still see every node. Only independently deferred leaf interiors
//! are evicted before reachable emission; their original source ranges survive.
use super::deferred::{Leaf, PreparedBody};
use crate::function_catalog::{FunctionCatalog, Kind};
use foldhash::HashMap as FastMap;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, VisitMut, walk, walk_mut};
use oxc_span::Span;

pub(super) fn plans<'a>(program: &'a Program<'a>, scopes: &oxc_semantic::Scoping, catalog: &FunctionCatalog) -> FastMap<u32, Leaf> {
    struct Plans<'s> {
        scopes: &'s oxc_semantic::Scoping,
        catalog: &'s FunctionCatalog,
        leaves: FastMap<u32, Leaf>,
        has_children: Vec<bool>,
        contextual_key: Option<u32>,
    }
    impl<'a> Visit<'a> for Plans<'_> {
        fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
            let previous = self.contextual_key;
            self.contextual_key = if property.computed && property.key.as_expression()
                .is_some_and(|key| !super::deferred::standalone_key(key)) {
                match &property.value { Expression::FunctionExpression(f) => Some(f.span.start), _ => None }
            } else { None };
            walk::walk_object_property(self, property);
            self.contextual_key = previous;
        }
        fn visit_function(&mut self, f: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            let id = self.catalog.scopes[f.scope_id.get().unwrap().index()].function;
            let facts = &self.catalog.functions[id as usize];
            // Methods can need creation-key context. Keep the established path.
            if self.contextual_key != Some(f.span.start) && !self.has_children[id as usize] && !facts.method && !matches!(facts.kind, Kind::BaseConstructor | Kind::DerivedConstructor) {
                if let Ok(PreparedBody::Leaf(leaf)) = super::deferred::function_plan(f, self.scopes, self.catalog, 0, false) {
                    self.leaves.insert(f.span.start, leaf);
                }
            }
            walk::walk_function(self, f, flags);
        }
        fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
            let id = self.catalog.scopes[f.scope_id.get().unwrap().index()].function;
            if !self.has_children[id as usize] && matches!(f.body, ArrowFunctionBody::FunctionBody(_)) {
                if let Ok(PreparedBody::Leaf(leaf)) = super::deferred::arrow_plan(f, self.scopes, self.catalog) {
                    self.leaves.insert(f.span.start, leaf);
                }
            }
            walk::walk_arrow_function_expression(self, f);
        }
    }
    let mut has_children = vec![false; catalog.functions.len()];
    for f in &catalog.functions { if let Some(parent) = f.parent { has_children[parent as usize] = true; } }
    let mut plans = Plans { scopes, catalog, leaves: FastMap::default(), has_children, contextual_key: None };
    plans.visit_program(program);
    plans.leaves
}

pub(super) fn strip(program: &mut Program<'_>, plans: &FastMap<u32, Leaf>) {
    struct Strip<'s>(&'s FastMap<u32, Leaf>);
    impl<'a> VisitMut<'a> for Strip<'_> {
        fn visit_function(&mut self, f: &mut Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            if self.0.contains_key(&f.span.start) {
                // Keep directives, parameter expressions, spans and semantic IDs.
                f.body.as_mut().unwrap().statements.clear();
            } else { walk_mut::walk_function(self, f, flags); }
        }
        fn visit_arrow_function_expression(&mut self, f: &mut ArrowFunctionExpression<'a>) {
            if self.0.contains_key(&f.span.start) {
                if let ArrowFunctionBody::FunctionBody(body) = &mut f.body { body.statements.clear(); }
            } else { walk_mut::walk_arrow_function_expression(self, f); }
        }
    }
    Strip(plans).visit_program(program);
}

pub(super) struct Accounting {
    arena: usize,
    semantic: usize,
    allocations: Vec<(Span, usize)>,
    references: Vec<usize>,
}
impl Accounting {
    pub fn new<'a>(arena: &oxc_allocator::Allocator, scopes: &oxc_semantic::Scoping, catalog: &FunctionCatalog, allocations: &[(Span, usize)], program: &'a Program<'a>) -> Self {
        struct Refs<'s> { catalog: &'s FunctionCatalog, owner: usize, counts: Vec<usize> }
        impl<'a> Visit<'a> for Refs<'_> {
            fn visit_function(&mut self, f: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
                let owner = self.owner;
                self.owner = self.catalog.scopes[f.scope_id.get().unwrap().index()].function as usize;
                walk::walk_function(self, f, flags);
                self.owner = owner;
            }
            fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
                let owner = self.owner;
                self.owner = self.catalog.scopes[f.scope_id.get().unwrap().index()].function as usize;
                walk::walk_arrow_function_expression(self, f);
                self.owner = owner;
            }
            fn visit_identifier_reference(&mut self, _: &IdentifierReference<'a>) { self.counts[self.owner] += 1; }
        }
        let mut refs = Refs { catalog, owner: 0, counts: vec![0; catalog.functions.len()] };
        refs.visit_program(program);
        let mut allocations = allocations.to_vec();
        allocations.sort_unstable_by_key(|(span, _)| (span.start, std::cmp::Reverse(span.end)));
        Self { arena: arena.used_bytes(), semantic: scopes.capacity_bytes(), allocations, references: refs.counts }
    }
    pub fn report(&self, scoping: &oxc_semantic::Scoping, catalog: &FunctionCatalog, bodies: &FastMap<u32, PreparedBody>) {
        let deferred: Vec<_> = catalog.functions.iter().enumerate().map(|(i, _)|
            i != 0 && bodies.get(&(i as u32)).is_none_or(PreparedBody::deferred)).collect();
        let mut ranges: Vec<_> = catalog.functions.iter().enumerate().filter(|(i, _)| deferred[*i])
            .map(|(_, f)| (f.start.byte, f.end.byte)).collect();
        ranges.sort_unstable_by_key(|&(start, end)| (start, std::cmp::Reverse(end)));
        let mut union = Vec::<(u32, u32)>::new();
        for (start, end) in ranges {
            if let Some(last) = union.last_mut().filter(|last| start < last.1) { last.1 = last.1.max(end); }
            else { union.push((start, end)); }
        }
        let mut bytes = 0;
        let mut end = 0;
        for &(span, allocation) in &self.allocations {
            if span.start < end { continue; }
            let at = union.partition_point(|&(_, end)| end <= span.start);
            if union.get(at).is_some_and(|&(start, end)| start <= span.start && end >= span.end) {
                bytes += allocation;
                end = span.end;
            }
        }
        let included: Vec<_> = catalog.scopes.iter().map(|s| deferred[s.function as usize]).collect();
        let semantic_payload = scoping.scope_payload_bytes(&included);
        let total_semantic_payload = scoping.scope_payload_bytes(&vec![true; included.len()]);
        let references: usize = self.references.iter().enumerate().filter(|(i, _)| deferred[*i]).map(|(_, n)| n).sum();
        let scopes = catalog.scopes.iter().filter(|s| deferred[s.function as usize]).count();
        let bindings = catalog.bindings.iter().filter(|b| deferred[catalog.scopes[b.scope as usize].function as usize]).count();
        let catalog_bytes = catalog.functions.capacity() * size_of::<crate::function_catalog::Function>()
            + catalog.scopes.capacity() * size_of::<crate::function_catalog::Scope>()
            + catalog.bindings.capacity() * size_of::<crate::function_catalog::Binding>()
            + catalog.captures.capacity() * size_of::<crate::function_catalog::Capture>()
            + catalog.scope_bindings.capacity() * size_of::<u32>()
            + catalog.names.capacity() * size_of::<Box<str>>()
            + catalog.names.iter().map(|n| n.len()).sum::<usize>();
        // Descriptor/capture headers and captured locals remain necessary. This
        // is attribution, not a promise that all these bytes can be removed.
        let catalog_owned = deferred.iter().filter(|&&d| d).count() * size_of::<crate::function_catalog::Function>()
            + scopes * size_of::<crate::function_catalog::Scope>()
            + bindings * (size_of::<crate::function_catalog::Binding>() + size_of::<u32>())
            + catalog.functions.iter().enumerate().filter(|(i, _)| deferred[*i])
                .map(|(_, f)| f.captures.len() * size_of::<crate::function_catalog::Capture>()).sum::<usize>();
        eprintln!("ferroscript-preparse-accounting: {}", serde_json::json!({
            "arena_used_bytes": self.arena, "deferred_body_arena_bytes": bytes,
            "semantic_capacity_bytes": self.semantic,
            "deferred_semantic_payload_bytes": semantic_payload, "total_semantic_payload_bytes": total_semantic_payload, "catalog_capacity_bytes": catalog_bytes,
            "functions": catalog.functions.len() - 1, "deferred_functions": deferred.iter().filter(|&&d| d).count(),
            "deferred_references": references, "total_references": self.references.iter().sum::<usize>(),
            "deferred_reference_bytes": references * size_of::<oxc_syntax::reference::Reference>(),
            "deferred_scopes": scopes, "total_scopes": catalog.scopes.len(),
            "deferred_bindings": bindings, "total_bindings": catalog.bindings.len(),
            "deferred_catalog_live_bytes": catalog_owned,
        }));
    }
}
