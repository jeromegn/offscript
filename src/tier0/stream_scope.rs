//! Whole-list facts for guarded streaming preparation. Only owned facts survive
//! a statement callback. Unsupported contexts select the checked whole-file
//! fallback before any executable output is published.
use compact_str::CompactString;
use foldhash::HashMap;
use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::{Parser, StatementEvent};
use oxc_semantic::Scoping;
use oxc_span::{SourceType, Span};
use oxc_syntax::{reference::ReferenceId, scope::ScopeId, symbol::SymbolFlags};
mod fast;
pub(super) mod flat;

#[derive(Debug)]
pub(super) struct Declaration {
    /// Deterministic identity for diagnostic scan/replay, unused by production.
    pub id: u32,
    pub span: Span,
    pub flags: SymbolFlags,
    pub captured: bool,
}
#[derive(Clone, Copy, Debug, Default)]
struct Use { nested: bool }
impl Use {
    fn include(&mut self, other: Self) {
        self.nested |= other.nested;
    }
}
#[derive(Default, Debug)]
pub(super) struct List {
    pub body: Option<u32>,
    pub parent: Option<usize>,
    pub strict: bool,
    pub declarations: HashMap<CompactString, Declaration>,
    uses: HashMap<CompactString, Use>,
    pub arrow: bool,
    pub replay_context: bool,
    pub parameters: Vec<CompactString>,
    pub hoists: Vec<(Span, CompactString)>,
    pub arguments: bool,
    pub captured_arguments: bool,
}
impl List {
    pub fn implicit_arguments(&self) -> bool {
        self.body.is_some() && !self.arrow
            && !self.parameters.iter().any(|name| name == "arguments")
            && !self.hoists.iter().any(|(_, name)| name == "arguments")
            && !self.declarations.get("arguments").is_some_and(|d| d.flags.intersects(SymbolFlags::BlockScoped))
    }
    pub fn needs_arguments(&self) -> bool { self.arguments && self.implicit_arguments() }
}
#[derive(Default, Debug)]
pub(super) struct Summary {
    pub lists: Vec<List>,
    pub statements: usize,
    pub fast_statements: usize,
    pub deferred: usize,
    pub peak_statement_bytes: usize,
    pub header_bytes: usize,
}
impl Summary {
    pub fn counts(&self) -> (usize, usize, usize) {
        let bindings = self.lists.iter().map(|list| list.declarations.len()).sum();
        let captured = self.lists.iter().flat_map(|list| list.declarations.values()).filter(|d| d.captured).count();
        let external = self.lists.first().map_or(0, |list| list.uses.len());
        (bindings, captured, external)
    }
    fn index(&self, body: Option<u32>) -> Option<usize> {
        self.lists.binary_search_by_key(&body, |list| list.body).ok()
    }
    fn declare(&mut self, list: usize, name: &str, span: Span, flags: SymbolFlags) -> Result<(), &'static str> {
        if let Some(prior) = self.lists[list].declarations.get_mut(name) {
            if prior.span != span && (prior.flags | flags).intersects(SymbolFlags::BlockScoped) {
                return Err("cross-statement lexical redeclaration");
            }
            prior.flags |= flags;
            if span.start < prior.span.start { prior.span = span; }
        } else {
            self.lists[list].declarations.insert(name.into(), Declaration { id: 0, span, flags, captured: false });
        }
        Ok(())
    }
    fn bindings(&mut self, list: usize, root: ScopeId, scopes: &Scoping) -> Result<(), &'static str> {
        for &symbol in scopes.get_bindings(root).values() {
            self.declare(list, scopes.symbol_name(symbol), scopes.symbol_span(symbol), scopes.symbol_flags(symbol))?;
        }
        Ok(())
    }
    fn reference(&mut self, list: usize, root: ScopeId, scopes: &Scoping, name: &str, id: ReferenceId) {
        let reference = scopes.get_reference(id);
        if name == "arguments" && reference.symbol_id().is_none()
            && scopes.scope_ancestors(reference.scope_id()).take_while(|&scope| scope != root)
                .any(|scope| { let flags = scopes.scope_flags(scope); flags.is_function() && !flags.is_arrow() })
        { return; }
        let nested = scopes.scope_ancestors(reference.scope_id()).take_while(|&scope| scope != root)
            .any(|scope| scopes.scope_flags(scope).is_function());
        self.usage(list, name, Use { nested });
    }
    fn usage(&mut self, list: usize, name: &str, usage: Use) {
        if name == "arguments" {
            self.lists[list].arguments = true;
            self.lists[list].captured_arguments |= usage.nested;
        }
        if let Some(prior) = self.lists[list].uses.get_mut(name) { prior.include(usage); }
        else { self.lists[list].uses.insert(name.into(), usage); }
    }
    pub(super) fn resolve(&mut self) -> Result<(), &'static str> {
        for list in &mut self.lists { list.hoists.sort_unstable_by_key(|(span, _)| span.start); }
        // Lists begin before descendants; headers attach their final parent
        // later. Resolve only after every sibling declaration has been seen.
        for index in (0..self.lists.len()).rev() {
            if index != 0 && self.lists[index].parent.is_none() { return Err("missing selected-list header"); }
            let uses = std::mem::take(&mut self.lists[index].uses);
            for (name, mut usage) in uses {
                if let Some(binding) = self.lists[index].declarations.get_mut(&name) {
                    binding.captured |= usage.nested;
                } else if name == "arguments" && index != 0 && !self.lists[index].arrow {
                    // Ordinary functions own their implicit arguments binding.
                } else if let Some(parent) = self.lists[index].parent {
                    if parent >= index { return Err("non-tree selected-list ownership"); }
                    usage.nested = true;
                    self.lists[parent].uses.entry(name).or_default().include(usage);
                } else { self.lists[index].uses.insert(name, usage); }
            }
        }
        Ok(())
    }
    fn resolve_for_replay(&mut self) -> Result<(), &'static str> {
        self.resolve()?;
        // Production resolves captures by name/scope and orders bindings at
        // emission. Only diagnostic replay needs this extra sorted identity.
        // Hash iteration must not affect the replay ABI. IDs are grouped by
        // list and then first declaration offset, with spelling as a tie break.
        let mut next = 0;
        for list in &mut self.lists {
            let mut bindings: Vec<_> = list.declarations.iter_mut().collect();
            bindings.sort_unstable_by(|(a, x), (b, y)| x.span.start.cmp(&y.span.start).then_with(|| a.cmp(b)));
            for (_, binding) in bindings { binding.id = next; next += 1; }
        }
        Ok(())
    }
}

pub(super) const CONTEXT_HEADERS: [&str; 6] = ["", "'use strict';", "function __stream__(){}", "function __stream__(){'use strict';}", "()=>{};", "()=>{'use strict';};"];

pub(super) fn context_headers<'a>(source: &'a str, arena: &'a Allocator) -> Vec<Program<'a>> {
    // Six tiny immutable headers per scan; their node/scope cells are reused
    // only after the previous fragment's semantic result has been dropped.
    CONTEXT_HEADERS.into_iter().map(|text| context_header(source, text, arena)).collect()
}

pub(super) fn context_header<'a>(source: &'a str, text: &'a str, arena: &'a Allocator) -> Program<'a> {
            fn directives(directives: &mut [Directive<'_>]) {
                // These known-safe literals supply context, not application
                // syntax. Template offsets can split a source UTF-8 character
                // (or exceed a short source) during strict escape validation.
                for directive in directives {
                    directive.span = Span::new(0, 0);
                    directive.expression.span = Span::new(0, 0);
                }
            }
            let mut program = Parser::new(arena, text, SourceType::script()).parse().program;
            program.source_text = source;
            program.span = Span::new(0, source.len() as u32);
            directives(&mut program.directives);
            if let Some(Statement::FunctionDeclaration(f)) = program.body.first_mut() {
                // This is a context witness, not a real declaration. A named
                // wrapper would incorrectly resolve free uses of that name.
                f.id = None;
                f.span = program.span;
                directives(&mut f.body.as_mut().unwrap().directives);
                f.body.as_mut().unwrap().span = Span::new(u32::MAX - 1, u32::MAX);
            }
            if let Some(Statement::ExpressionStatement(s)) = program.body.first_mut()
                && let Expression::ArrowFunctionExpression(f) = &mut s.expression
            {
                f.span = program.span;
                let ArrowFunctionBody::FunctionBody(body) = &mut f.body else { unreachable!() };
                directives(&mut body.directives);
                body.span = Span::new(u32::MAX - 1, u32::MAX);
            }
            program
}

pub(super) fn context_root(program: &Program<'_>, body: Option<u32>) -> ScopeId {
    if body.is_some() {
        match &program.body[0] {
            Statement::FunctionDeclaration(f) => f.scope_id.get().unwrap(),
            Statement::ExpressionStatement(s) => {
                let Expression::ArrowFunctionExpression(f) = &s.expression else { unreachable!() };
                f.scope_id.get().unwrap()
            }
            _ => unreachable!(),
        }
    } else { program.scope_id.get().unwrap() }
}

/// Collect hoists and uses before emission. Callers must validate replayed
/// fragments and their enclosing headers, and discard the entire transaction
/// on unsupported contexts, parser rewinds or incomplete summaries.
pub(super) fn scan(source: &str, bodies: &[u32]) -> Result<Summary, &'static str> {
    scan_with(source, bodies, true)
}

fn scan_with(source: &str, bodies: &[u32], compact: bool) -> Result<Summary, &'static str> {
    let stable = Allocator::new();
    let header_arena = Allocator::new();
    let headers = context_headers(source, &header_arena);
    let mut summary = Summary::default();
    // Scan-local tables only; no names or AST roots survive clear_for_reuse.
    // Bound both flat table capacity and the reusable semantic arena.
    let mut reusable_scopes = Scoping::default();
    let mut stack = Vec::new();
    let mut failure = None;
    let result = Parser::new(&stable, source, SourceType::script())
        .with_options(oxc_parser::ParseOptions {
            preparse_function_body: Some(super::preparse::summarize_function),
            preparse_syntax_only: true,
            ..crate::early_errors::options(Default::default())
        }).parse_statements(bodies, &mut |event| {
            if failure.is_some() { return; }
            match event {
                StatementEvent::Header { .. } => {}
                StatementEvent::Begin { body } => {
                    let strict = stack.last().is_some_and(|&index: &usize| summary.lists[index].strict);
                    stack.push(summary.lists.len());
                    summary.lists.push(List { body, strict, ..List::default() });
                }
                StatementEvent::Directive { directive, .. } => {
                    if directive.directive == "use strict" { summary.lists[*stack.last().unwrap()].strict = true; }
                }
                StatementEvent::End { .. } => { stack.pop(); }
                StatementEvent::Statement { body, statement, scopes, .. } => {
                    let index = *stack.last().unwrap();
                    if compact {
                        match fast::collect(&mut summary, index, bodies, statement, scopes) {
                            Ok(true) => { summary.fast_statements += 1; return; }
                            Ok(false) => {}
                            Err(reason) => { failure = Some(reason); return; }
                        }
                    }
                    let program = &headers[usize::from(body.is_some()) * 2 + usize::from(summary.lists[index].strict)];
                    let checked = crate::early_errors::semantics(Default::default())
                        .with_preparsed_scopes(scopes)
                        .with_streamed_statements(body.map(|_| u32::MAX - 1), std::slice::from_ref(statement))
                        .with_reusable_scoping(std::mem::take(&mut reusable_scopes))
                        .with_stats(oxc_semantic::Stats::new(0, 16, 32, 64)).build(program);
                    if !checked.diagnostics.is_empty() { failure = Some("statement early error or enclosing context"); }
                    else {
                        let scopes = checked.semantic.scoping();
                        let root = context_root(program, body);
                        if let Err(reason) = collect(&mut summary, index, root, scopes, statement, false) { failure = Some(reason); }
                    }
                    if failure.is_none() {
                        let mut scopes = checked.semantic.into_scoping();
                        scopes.clear_for_reuse(2 << 20);
                        if scopes.reusable_capacity_bytes() <= 2 << 20 { reusable_scopes = scopes; }
                    }
                    // Packet/context admission is still the full compiler's
                    // responsibility. This pass supplies binding facts only.
                }
            }
        }).ok_or("unsupported streaming goal or body offsets")?;
    if let Some(reason) = failure { return Err(reason); }
    if !result.diagnostics.is_empty() { return Err("parser diagnostics"); }
    if result.needs_full_parse { return Err("parser rewind or missing selected list"); }
    summary.header_bytes = header_arena.used_bytes();
    summary.statements = result.statements;
    summary.deferred = result.preparsed_functions;
    summary.peak_statement_bytes = result.peak_statement_bytes;
    summary.resolve_for_replay()?;
    Ok(summary)
}

/// The catalog has already reduced references to distinct closure captures.
/// Reuse those facts rather than walking every reference and AST a second time.
pub(super) fn collect_catalog_group(summary: &mut Summary, index: usize, root: ScopeId, scopes: &Scoping,
    statements: &[&Statement<'_>], catalog: &crate::function_catalog::FunctionCatalog,
) -> Result<(), &'static str> {
    use oxc_span::GetSpan;
    let span = Span::new(statements.first().unwrap().span().start, statements.last().unwrap().span().end);
    let selected = summary.lists.partition_point(|list| list.body.is_none_or(|body| body < span.start));
    let context = usize::from(index != 0);
    let contextual_header = summary.lists.get(selected).is_some_and(|list| list.body.is_some_and(|body| body < span.end));
    let block_function = catalog.functions.iter().skip(context + 1).any(|f| {
        f.kind == crate::function_catalog::Kind::Function && f.name.is_some()
            && scopes.scope_parent_id(ScopeId::from_usize(f.scope as usize)).is_some_and(|parent| {
                parent != root && catalog.scopes[parent.index()].function as usize == context
            })
    });
    if contextual_header || !catalog.classes.is_empty() || block_function {
        return collect_group(summary, index, root, scopes, statements, true);
    }
    for statement in statements {
        if let Statement::FunctionDeclaration(f) = statement {
            if let Some(id) = &f.id { summary.lists[index].hoists.push((f.span, id.name.as_str().into())); }
        }
    }
    for &symbol in scopes.get_bindings(root).values() {
        let name = scopes.symbol_name(symbol);
        summary.declare(index, name, scopes.symbol_span(symbol), scopes.symbol_flags(symbol))?;
        summary.lists[index].declarations.get_mut(name).unwrap().captured |= catalog.bindings[symbol.index()].captured;
    }
    let function = &catalog.functions[context];
    if function.needs_arguments {
        summary.usage(index, "arguments", Use { nested: function.captured_arguments });
    }
    for (id, function) in catalog.functions.iter().enumerate().skip(context) {
        let nested = id != context;
        for capture in &catalog.captures[function.captures.start as usize..function.captures.end as usize] {
            if capture.scope().is_none() || nested && capture.scope() == Some(root.index() as u32) {
                summary.usage(index, catalog.name(capture.name), Use { nested });
            }
        }
    }
    Ok(())
}

pub(super) fn collect(summary: &mut Summary, index: usize, root: ScopeId, scopes: &Scoping, statement: &Statement<'_>, deferred: bool) -> Result<(), &'static str> {
    collect_group(summary, index, root, scopes, &[statement], deferred)
}

fn collect_group(summary: &mut Summary, index: usize, root: ScopeId, scopes: &Scoping, statements: &[&Statement<'_>], deferred: bool) -> Result<(), &'static str> {
    for statement in statements {
        if let Statement::FunctionDeclaration(f) = statement {
            if let Some(id) = &f.id { summary.lists[index].hoists.push((f.span, id.name.as_str().into())); }
        }
    }
    for &symbol in scopes.get_bindings(root).values() {
        summary.declare(index, scopes.symbol_name(symbol), scopes.symbol_span(symbol), scopes.symbol_flags(symbol))?;
        for &reference in scopes.get_resolved_reference_ids(symbol) {
            summary.reference(index, root, scopes, scopes.symbol_name(symbol), reference);
        }
    }
    for (name, references) in scopes.root_unresolved_references() {
        for &reference in references { summary.reference(index, root, scopes, name, reference); }
    }
    struct Headers<'s> { summary: &'s mut Summary, index: usize, root: ScopeId, scopes: &'s Scoping, failure: Option<&'static str>, delayed: bool, deferred: bool }
    impl Headers<'_> {
        fn selected(&mut self, body: u32, scope: ScopeId, params: &FormalParameters<'_>, arrow: bool) {
            let Some(index) = self.summary.index(Some(body)) else { return; };
            if self.scopes.scope_parent_id(scope) != Some(self.root) || params.rest.is_some()
                || params.items.iter().any(|p| p.initializer.is_some() || !matches!(p.pattern, BindingPattern::BindingIdentifier(_))) {
                self.failure = Some("selected list has lexical or non-simple parameter context");
                return;
            }
            self.summary.lists[index].parent = Some(self.index);
            self.summary.lists[index].arrow = arrow;
            self.summary.lists[index].parameters = params.items.iter().map(|p| {
                let BindingPattern::BindingIdentifier(id) = &p.pattern else { unreachable!() };
                id.name.as_str().into()
            }).collect();
            self.summary.lists[index].replay_context = self.index == 0;
            if let Err(reason) = self.summary.bindings(index, scope, self.scopes) { self.failure = Some(reason); }
        }
    }
    impl<'a> Visit<'a> for Headers<'_> {
        fn visit_property_definition(&mut self, p: &PropertyDefinition<'a>) {
            self.visit_property_key(&p.key);
            let delayed = self.delayed;
            self.delayed |= !p.r#static;
            if let Some(value) = &p.value { self.visit_expression(value); }
            self.delayed = delayed;
        }
        fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
            if !self.delayed { return; }
            let reference = self.scopes.get_reference(id.reference_id.get().unwrap());
            if reference.symbol_id().is_some_and(|symbol| self.scopes.symbol_scope_id(symbol) != self.root) { return; }
            if id.name == "arguments" && reference.symbol_id().is_none()
                && self.scopes.scope_ancestors(reference.scope_id()).take_while(|&scope| scope != self.root)
                    .any(|scope| { let flags = self.scopes.scope_flags(scope); flags.is_function() && !flags.is_arrow() })
            { return; }
            self.summary.usage(self.index, id.name.as_str(), Use { nested: true });
        }
        fn visit_function(&mut self, f: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            if self.deferred && f.is_declaration()
                && let Some(parent) = self.scopes.scope_parent_id(f.scope_id.get().unwrap())
                && parent != self.root
                && !self.scopes.scope_ancestors(parent).take_while(|&id| id != self.root)
                    .any(|id| self.scopes.scope_flags(id).is_function())
            {
                self.failure = Some("streamed block function needs whole-list Annex B resolution");
                return;
            }
            if let Some(body) = &f.body {
                self.selected(body.span.start, f.scope_id.get().unwrap(), &f.params, false);
                if let Some(index) = self.summary.index(Some(body.span.start)) {
                    // Replay currently uses an anonymous function witness.
                    self.summary.lists[index].replay_context &= !f.r#async && !f.generator && f.id.is_none();
                }
            }
            walk::walk_function(self, f, flags);
        }
        fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
            if let ArrowFunctionBody::FunctionBody(body) = &f.body {
                self.selected(body.span.start, f.scope_id.get().unwrap(), &f.params, true);
                if let Some(index) = self.summary.index(Some(body.span.start)) {
                    self.summary.lists[index].replay_context &= !f.r#async;
                }
            }
            walk::walk_arrow_function_expression(self, f);
        }
        fn visit_with_statement(&mut self, _: &WithStatement<'a>) { self.failure = Some("dynamic with scope"); }
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            if matches!(&call.callee, Expression::Identifier(id) if id.name == "eval") { self.failure = Some("possible direct eval"); }
            walk::walk_call_expression(self, call);
        }
    }
    let mut headers = Headers { summary, index, root, scopes, failure: None, delayed: false, deferred };
    for statement in statements { headers.visit_statement(statement); }
    headers.failure.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    type Bindings = BTreeMap<String, bool>;
    fn oracle(source: &str, bodies: &[u32]) {
        let actual = scan(source, bodies).unwrap_or_else(|why| panic!("{why}: {source}"));
        let semantic = scan_with(source, bodies, false).unwrap();
        assert_eq!(actual.lists.len(), semantic.lists.len());
        for (a, b) in actual.lists.iter().zip(&semantic.lists) {
            let bindings = |list: &List| -> BTreeMap<_, _> { list.declarations.iter()
                .map(|(name, d)| (name.to_string(), (d.id, d.span, d.flags, d.captured))).collect() };
            assert_eq!(bindings(a), bindings(b), "compact bindings: {source}");
            assert_eq!((&a.parameters, &a.hoists, a.parent, a.arrow, a.replay_context, a.arguments, a.captured_arguments),
                (&b.parameters, &b.hoists, b.parent, b.arrow, b.replay_context, b.arguments, b.captured_arguments),
                "compact context: {source}");
        }
        let arena = Allocator::new();
        let parsed = Parser::new(&arena, source, SourceType::script())
            .with_options(crate::early_errors::options(Default::default())).parse();
        assert!(parsed.diagnostics.is_empty());
        let checked = crate::early_errors::semantics(Default::default()).build(&parsed.program);
        assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
        let scopes = checked.semantic.scoping();
        struct Roots<'s> { bodies: &'s [u32], roots: BTreeMap<Option<u32>, ScopeId> }
        impl<'a> Visit<'a> for Roots<'_> {
            fn visit_function(&mut self, f: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
                if let Some(body) = &f.body { if self.bodies.contains(&body.span.start) { self.roots.insert(Some(body.span.start), f.scope_id.get().unwrap()); } }
                walk::walk_function(self, f, flags);
            }
            fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
                if let ArrowFunctionBody::FunctionBody(body) = &f.body { if self.bodies.contains(&body.span.start) { self.roots.insert(Some(body.span.start), f.scope_id.get().unwrap()); } }
                walk::walk_arrow_function_expression(self, f);
            }
        }
        let mut roots = Roots { bodies, roots: BTreeMap::from([(None, scopes.root_scope_id())]) };
        roots.visit_program(&parsed.program);
        for list in &actual.lists {
            let root = roots.roots[&list.body];
            let expected: Bindings = scopes.get_bindings(root).values().map(|&symbol| {
                let captured = scopes.get_resolved_reference_ids(symbol).iter().any(|&id| {
                    scopes.scope_ancestors(scopes.get_reference(id).scope_id()).take_while(|&s| s != root)
                        .any(|s| scopes.scope_flags(s).is_function())
                });
                (scopes.symbol_name(symbol).to_string(), captured)
            }).collect();
            let bindings: Bindings = list.declarations.iter().map(|(name, d)| (name.to_string(), d.captured)).collect();
            assert_eq!(bindings, expected, "list {:?}: {source}", list.body);
        }
    }
    #[test]
    fn stream_scope_whole_list_hoists_and_captures_match_semantics() {
        for source in [
            "print(later); var later = 1; later++; function read() { return later; }",
            "var shared; { let local = 3; shared = () => local + later; } var later = 4;",
            "let outer = 1; function f(outer) { return outer + missing; } function g() { return outer; }",
            "try { throw 3; } catch (error) { var fromCatch = () => error; } print(fromCatch);",
            "for (let i = 0; i < 3; ++i) { var f = () => i + later; } var later;",
            "var value = 1; class C { #x = value; read() { return value + this.#x; } }",
            "var value = 1; var value; function value() {}",
            "var value; { function read() { return value; } }",
            "if (true) function read() { return later; } var later;",
            "var value; var f = (value) => function(){ return value; };",
            "var \\u0061 = 1; function f(){ return a; }",
        ] { oracle(source, &[]); }
        for source in [
            "var outside = 3; (function(arg) { read(); var later = arg; function read() { return later + outside; } })(2);",
            "var outside = 3; var arrow = (arg) => { let local = arg; return () => local + outside; };",
            "var value; (function(){ var read = function(){ return value + later; }; var later = 1; })();",
            "'use strict'; (function(arg) { var later = arg; return () => later; })(2);",
            "var outside; (function named(arg){ function read(){ return named + arg + outside; } return read; })();",
            "var outside; (function named(named){ var local = named; return () => named + local + outside; })();",
            "var __stream__ = 3; (function(){ return () => __stream__; })();",
            "(function(){ function read(){ return __stream__; } var __stream__ = 3; return read; })();",
        ] {
            let body = source.find('{').unwrap() as u32;
            oracle(source, &[body]);
        }
        oracle(include_str!("../../tests/js/tier0-stream-packet-bindings.js"), &[22]);
        let source = "var outside; (function(){ var local; (function(){ function read(){return local + outside;} })(); })();";
        oracle(source, &source.match_indices('{').take(2).map(|(at, _)| at as u32).collect::<Vec<_>>());
    }
    #[test]
    fn stream_scope_rejects_incomplete_or_dynamic_summaries() {
        for source in ["let x; var x;", "var x; const x = 1;", "var x; eval('x');", "var x; with (o) { x; }"] {
            assert!(scan(source, &[]).is_err(), "{source}");
        }
        let source = "{ let x; var f = function(){ return x; }; }";
        assert!(scan(source, &[source.find("{ return").unwrap() as u32]).is_err());
        assert!(scan("var object = { x: 1 };", &[13]).is_err());
    }
    #[test]
    #[ignore = "external scope oracle; set FERROSCRIPT_STREAMING_SOURCE and FERROSCRIPT_STREAMING_BODIES"]
    fn stream_scope_external_oracle() {
        let source = std::fs::read_to_string(std::env::var("FERROSCRIPT_STREAMING_SOURCE").unwrap()).unwrap();
        let bodies = std::env::var("FERROSCRIPT_STREAMING_BODIES").unwrap().split(',')
            .filter(|s| !s.is_empty()).map(|s| s.parse().unwrap()).collect::<Vec<_>>();
        oracle(&source, &bodies);
    }
}
