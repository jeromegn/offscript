//! Opt-in lifetime spike, not a syntax-only parser. Validation and capture
//! analysis still see every node. Only independently deferred leaf interiors
//! are evicted before reachable emission; their original source ranges survive.
use super::deferred::{Leaf, PreparedBody};
use crate::function_catalog::{FunctionCatalog, Kind};
use foldhash::HashMap as FastMap;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, VisitMut, walk, walk_mut};
use oxc_span::Span;

#[cfg(test)]
mod scratch_tests {
    fn inspect(source: &str, scratch: bool) -> (Vec<(String, Vec<String>, Vec<String>, bool, bool)>, Vec<Vec<u16>>, usize, bool) {
        let arena = oxc_allocator::Allocator::default();
        let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::script())
            .with_options(oxc_parser::ParseOptions {
                preparse_function_body: scratch.then_some(super::summarize_function),
                ..crate::early_errors::options(Default::default())
            }).parse();
        if !parsed.diagnostics.is_empty() { return (Vec::new(), Vec::new(), 0, false); }
        let checked = crate::early_errors::semantics(Default::default()).build(&parsed.program);
        if !checked.diagnostics.is_empty() { return (Vec::new(), Vec::new(), 0, false); }
        let (catalog, mut names) = crate::function_catalog::FunctionCatalog::build_with_names(source, &parsed.program, checked.semantic.scoping());
        names.include_preparsed(parsed.preparsed_names);
        let (names, _) = names.into_names(&catalog);
        let facts = catalog.functions.iter().filter(|f| f.name.is_some()).map(|f| {
            let mut captures: Vec<_> = catalog.captures[f.captures.start as usize..f.captures.end as usize].iter().map(|c| catalog.name(c.name).to_owned()).collect();
            captures.sort();
            let mut bindings: Vec<_> = catalog.bindings.iter().filter(|b| b.scope == f.scope).map(|b| catalog.name(b.name).to_owned()).collect();
            bindings.sort();
            (catalog.name(f.name.unwrap()).to_owned(), captures, bindings, f.needs_this, f.new_target)
        }).collect();
        (facts, names, parsed.preparsed_functions.len(), true)
    }

    #[test]
    fn scratch_summaries_preserve_leaf_capture_facts() {
        let source = r#"
            function factory(seed) {
                let shared = seed;
                function bump(delta) { var local = delta * 2; shared += local; return shared + this.offset; }
                function reader() { const key = 'value'; return shared + table[key] + ('field' in table) + table.method; }
                function target() { return new.target; }
                function argumentsRead(a) { arguments[0] = a + 1; return a; }
                function nestedLayout(a) { { let shared = a; a += shared; } return shared; }
                return [bump, reader, target, argumentsRead, nestedLayout];
            }
        "#;
        let eager = inspect(source, false);
        let scratch = inspect(source, true);
        assert!(eager.3 && scratch.3);
        assert!(scratch.2 >= 4, "nontrivial leaves were not summarized");
        assert_eq!(scratch.0, eager.0, "captures, root bindings and lexical context");
        assert_eq!(scratch.1, eager.1, "static property/name prefix");
    }

    #[test]
    fn scratch_summaries_preserve_early_errors_and_fallbacks() {
        for source in [
            "function unused(a) { let a; }",
            "function unused() { let x; let x; }",
            "function unused(a, a) { 'use strict'; }",
            "function unused() { '\\7'; 'use strict'; }",
            "'use strict'; function unused() { return 010; }",
            "function unused() { break missing; }",
            "function unused() { return /(/; }",
            "class C { m() { return function unused() { return this.#missing; }; } }",
            "function unused() { return 1 2; }",
        ] {
            assert!(!inspect(source, false).3, "invalid baseline: {source}");
            assert!(!inspect(source, true).3, "omitted early error: {source}");
        }
        for source in [
            "function sloppy(a, a) { return a + 1; }",
            "function sloppy() { return 010; }",
            "function dynamic() { return eval('1'); }",
            "function nested() { return () => { return 1; }; }",
            "class C { #x; m() { return () => this.#x; } }",
        ] {
            assert!(inspect(source, true).3, "fallback rejected valid code: {source}");
        }
        let source = format!("function large() {{ return '{}'; }} function after() {{ return outside + 1; }}", "x".repeat(33 * 1024));
        let scratch = inspect(&source, true);
        assert!(scratch.3);
        assert_eq!(scratch.2, 1, "budget fallback must not lose the next function");
    }
}

/// Full grammar has already run in the parser's bounded scratch arena. Check
/// semantic early errors before replacing this leaf by declaration/free-use
/// witnesses. Strict validation is deliberately conservative: a strict-only
/// failure retries the original eager path, where enclosing strictness is known.
pub(super) fn summarize_function(program: &Program<'_>) -> Option<oxc_parser::FunctionBodySummary> {
    let function = match program.body.first()? {
        Statement::FunctionDeclaration(f) => f.as_ref(),
        Statement::ExpressionStatement(s) => match &s.expression {
            Expression::FunctionExpression(f) => f.as_ref(),
            _ => return None,
        },
        _ => return None,
    };
    let (nodes, shareable) = super::deferred::scratch_leaf(function)?;
    let checked = crate::early_errors::semantics(crate::early_errors::Context { strict: true, ..Default::default() })
        .with_reusable_scoping(crate::preparation_memory::scoping(function.span.size() as usize))
        .with_stats(oxc_semantic::Stats::new(0, 16, 32, 64)).build(program);
    if !checked.diagnostics.is_empty() { return None; }
    let scoping = crate::preparation_memory::Scopes::new(checked.semantic.into_scoping());
    let scopes = &scoping;
    let root = function.scope_id.get()?;
    let block = function.body.as_ref()?;
    let mut declarations = Vec::new();
    for symbol in scopes.symbol_ids() {
        let span = scopes.symbol_span(symbol);
        if span.start < block.span.start { continue; } // parameters and self-name
        if scopes.symbol_scope_id(symbol) != root { return None; }
        let flags = scopes.symbol_flags(symbol);
        let kind = if flags.is_const_variable() { VariableDeclarationKind::Const }
            else if flags.is_block_scoped() { VariableDeclarationKind::Let }
            else { VariableDeclarationKind::Var };
        declarations.push(oxc_parser::SummaryDeclaration { span, name: scopes.symbol_name(symbol).to_owned(), kind });
    }
    struct Uses<'s, 'a> {
        scopes: &'s oxc_semantic::Scoping,
        root: oxc_syntax::scope::ScopeId,
        references: std::collections::BTreeMap<&'a str, (Span, bool, bool)>,
        names: std::collections::BTreeSet<&'a str>,
        utf16: bool,
        this: bool,
        new_target: bool,
    }
    impl<'a> Uses<'_, 'a> {
        fn key(&mut self, literal: &StringLiteral<'a>) {
            if let Some(name) = literal.value.as_str() { self.names.insert(name); }
            else { self.utf16 = true; }
        }
    }
    impl<'a> Visit<'a> for Uses<'_, 'a> {
        fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
            let reference = self.scopes.get_reference(id.reference_id.get().unwrap());
            if reference.symbol_id().is_some_and(|symbol| self.scopes.symbol_scope_id(symbol) == self.root) { return; }
            self.references.entry(id.name.as_str()).and_modify(|(_, read, write)| { *read |= reference.is_read(); *write |= reference.is_write(); })
                .or_insert((id.span, reference.is_read(), reference.is_write()));
        }
        fn visit_identifier_name(&mut self, id: &IdentifierName<'a>) { self.names.insert(id.name.as_str()); }
        fn visit_property_key(&mut self, key: &PropertyKey<'a>) {
            if let PropertyKey::StringLiteral(s) = key { self.key(s); }
            walk::walk_property_key(self, key);
        }
        fn visit_binary_expression(&mut self, e: &BinaryExpression<'a>) {
            if e.operator == oxc_syntax::operator::BinaryOperator::In {
                if let Expression::StringLiteral(s) = &e.left { self.key(s); }
            }
            walk::walk_binary_expression(self, e);
        }
        fn visit_this_expression(&mut self, _: &ThisExpression) { self.this = true; }
        fn visit_new_target(&mut self, _: &NewTarget) { self.new_target = true; }
    }
    let mut uses = Uses { scopes, root, references: Default::default(), names: Default::default(), utf16: false, this: false, new_target: false };
    uses.visit_function_body(block);
    if uses.utf16 { return None; }
    Some(oxc_parser::FunctionBodySummary {
        declarations,
        references: uses.references.into_iter().map(|(name, (span, read, write))| oxc_parser::SummaryReference { span, name: name.to_owned(), read, write }).collect(),
        names: uses.names.into_iter().map(str::to_owned).collect(),
        strict: block.directives.iter().find(|d| d.directive == "use strict").map(|d| d.span),
        this: uses.this, new_target: uses.new_target, nodes, shareable,
    })
}

/// Computed creation keys that need enclosing grammar context keep the existing
/// eager representation. These rare scripts retry before any scope/emission
/// work; no skeletal body can reach that fallback's eager emitter.
pub(super) fn contextual_summary<'a>(program: &'a Program<'a>, summaries: &[(Span, usize, bool)]) -> bool {
    struct Keys<'s> { summaries: &'s [(Span, usize, bool)], contextual: bool }
    impl<'a> Visit<'a> for Keys<'_> {
        fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
            if property.computed && property.key.as_expression().is_some_and(|key| !super::deferred::standalone_key(key)) {
                if let Expression::FunctionExpression(f) = &property.value {
                    self.contextual |= self.summaries.iter().any(|(span, ..)| span.start == f.span.start);
                }
            }
            walk::walk_object_property(self, property);
        }
    }
    if summaries.is_empty() { return false; }
    let mut keys = Keys { summaries, contextual: false };
    keys.visit_program(program);
    keys.contextual
}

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
