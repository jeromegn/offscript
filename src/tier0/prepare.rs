//! Compact facts for a body whose executable representation is already bytecode.
//!
//! The native shell still needs binding/escape facts, but does not need the
//! expressions of an interpreted leaf. Never lower the summary as native code:
//! callers must verify selection and stub emission, or retry the original source.
use super::Body;
use boa_ast::{Statement, StatementListItem, declaration::{LexicalDeclaration, VarDeclaration, Variable, VariableList}, expression::{Expression as E, Identifier}, function::FunctionBody, visitor::{VisitWith, VisitorMut}};
use boa_interner::{Interner, Sym};
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_semantic::Scoping;
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeId;
use std::{collections::{BTreeSet, HashSet}, ops::ControlFlow};

pub(super) struct Summary {
    pub start: u32,
    pub end: u32,
    interior: std::ops::Range<usize>,
    method_start: u32,
    concise: bool,
    context: Context,
    private: Vec<String>,
    header: Option<Header>,
    children: Vec<(u32, u32)>,
    strict: bool,
    root: Vec<String>,
    nested: Vec<String>,
    references: Vec<String>,
    canonical: Vec<String>,
}

struct Header { kind: u8, name: Option<String>, params: Vec<String> }

#[derive(Default)]
struct Context { this: bool, new_target: bool, super_property: bool, super_call: bool }

impl Summary {
    pub fn bytes(&self) -> usize { self.interior.len() }
    pub fn buffers(&self) -> usize {
        [&self.root, &self.nested, &self.references, &self.canonical, &self.private].into_iter()
            .map(|names| names.capacity() * std::mem::size_of::<String>() + names.iter().map(String::capacity).sum::<usize>()).sum()
    }
    pub fn function(function: &Function<'_>, body: &Body, scopes: &Scoping, method_start: Option<u32>) -> Option<Self> {
        let source_body = function.body.as_ref()?;
        let mut summary = Self::build(function.span, Some(source_body), None, &function.params, function.scope_id.get()?, body, scopes, method_start)?;
        if !function.r#async && !function.generator && method_start.is_none() {
            summary.header = Some(Header { kind: if function.r#type == FunctionType::FunctionDeclaration { 0 } else { 1 },
                name: function.id.as_ref().map(|id| id.name.to_string()), params: parameter_names(&function.params) });
        }
        Some(summary)
    }
    pub fn arrow(function: &ArrowFunctionExpression<'_>, body: &Body, scopes: &Scoping) -> Option<Self> {
        let (block, expression) = match &function.body {
            ArrowFunctionBody::FunctionBody(block) => (Some(block.as_ref()), None),
            body => (None, body.as_expression()),
        };
        let mut summary = Self::build(function.span, block, expression, &function.params, function.scope_id.get()?, body, scopes, None)?;
        if !function.r#async { summary.header = Some(Header { kind: 2, name: None, params: parameter_names(&function.params) }); }
        Some(summary)
    }
    fn build(span: oxc_span::Span, source_body: Option<&oxc_ast::ast::FunctionBody<'_>>, expression: Option<&Expression<'_>>, params: &FormalParameters<'_>, root: ScopeId, body: &Body, scopes: &Scoping, method_start: Option<u32>) -> Option<Self> {
        // Creation and island ASTs still belong to native lowering. Leaf
        // metadata is independent of ordinary/method/arrow creation syntax.
        if params.rest.is_some()
            || params.items.iter().any(|p| p.initializer.is_some() || !matches!(p.pattern, BindingPattern::BindingIdentifier(_)))
            || !body.islands.is_empty() || !body.patterns.is_empty()
        { return None; }
        let concise = expression.is_some();
        let interior = if let Some(e) = expression { e.span().start as usize..e.span().end as usize }
            else { let source_body = source_body?; source_body.span.start as usize + 1..source_body.span.end as usize - 1 };
        if interior.len() < 32 { return None; }
        // Bulk string literals are cheap for Boa and become expensive trivia
        // if replaced by one space per source character. Reuse emitted code
        // density as a conservative proxy for syntax work, without scanning
        // those literal payloads again just to make an elision decision.
        if body.code.len() < interior.len() / 8 { return None; }
        struct Facts<'s> {
            scopes: &'s Scoping,
            root: ScopeId,
            locals: BTreeSet<String>,
            nested: BTreeSet<String>,
            references: BTreeSet<String>,
            canonical: BTreeSet<String>,
            utf16_key: bool,
            context: Context,
            private: BTreeSet<String>,
        }
        impl<'a> Visit<'a> for Facts<'_> {
            // Child summaries retain their own bindings, references and lexical
            // witnesses. Visit each body once, rather than once per ancestor.
            fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
            fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}

            fn visit_this_expression(&mut self, _: &ThisExpression) { self.context.this = true; }
            fn visit_new_target(&mut self, _: &NewTarget) { self.context.new_target = true; }
            fn visit_super(&mut self, _: &Super) { self.context.super_property = true; }
            fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
                if matches!(call.callee, Expression::Super(_)) { self.context.super_call = true; }
                walk::walk_call_expression(self, call);
            }
            fn visit_private_identifier(&mut self, id: &PrivateIdentifier<'a>) { self.private.insert(id.name.to_string()); }

            fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
                let Some(symbol) = id.symbol_id.get() else { return; };
                let names = if self.scopes.symbol_scope_id(symbol) == self.root { &mut self.locals } else { &mut self.nested };
                names.insert(id.name.to_string());
                self.canonical.insert(id.name.to_string());
            }
            fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
                self.canonical.insert(id.name.to_string());
                let local = id.reference_id.get().and_then(|id| self.scopes.get_reference(id).symbol_id())
                    .is_some_and(|symbol| self.scopes.scope_ancestors(self.scopes.symbol_scope_id(symbol)).any(|scope| scope == self.root));
                if !local { self.references.insert(id.name.to_string()); }
            }
            fn visit_identifier_name(&mut self, id: &IdentifierName<'a>) {
                self.canonical.insert(id.name.to_string());
            }
            fn visit_binary_expression(&mut self, e: &BinaryExpression<'a>) {
                if e.operator == oxc_syntax::operator::BinaryOperator::In {
                    if let Expression::StringLiteral(key) = &e.left {
                        if let Some(key) = key.value.as_str() { self.canonical.insert(key.to_string()); }
                        else { self.utf16_key = true; }
                    }
                }
                walk::walk_binary_expression(self, e);
            }
        }
        let mut facts = Facts { scopes, root, locals: BTreeSet::new(), nested: BTreeSet::new(), references: BTreeSet::new(), canonical: BTreeSet::new(), utf16_key: false, context: Context::default(), private: BTreeSet::new() };
        if let Some(block) = source_body { facts.visit_function_body(block); }
        if let Some(expression) = expression { facts.visit_expression(expression); }
        if facts.utf16_key { return None; }
        facts.canonical.extend(body.names.iter().cloned());
        Some(Self {
            start: span.start, end: span.end, interior,
            header: None, children: body.creations.iter().map(|child| (child.start, child.end)).collect(),
            method_start: method_start.unwrap_or(span.start), concise, context: facts.context, private: facts.private.into_iter().collect(),
            strict: scopes.scope_flags(root).is_strict_mode(),
            root: facts.locals.into_iter().collect(), nested: facts.nested.into_iter().collect(),
            references: facts.references.into_iter().collect(), canonical: facts.canonical.into_iter().collect(),
        })
    }

    pub fn children(&self) -> &[(u32, u32)] { &self.children }
    pub fn synthesizable(&self) -> bool { self.header.is_some() }
    fn body(&self, interner: &mut Interner, index: &crate::lazy::SourceIndex<'_>, summaries: &std::collections::HashMap<(u32, u32), &Summary>) -> FunctionBody {
        let variables = |names: &[String], interner: &mut Interner| -> Option<VariableList> {
            VariableList::new(names.iter().map(|name| Variable::from_identifier(Identifier::new(interner.get_or_intern(name.as_str())), None)).collect())
        };
        let mut statements = Vec::<StatementListItem>::with_capacity(self.references.len() + 2);
        if let Some(vars) = variables(&self.root, interner) { statements.push(Statement::Var(VarDeclaration(vars)).into()); }
        // Nested lexical declarations must not become var-declared names of
        // this function. A same-spelled outer reference can coexist with them.
        if let Some(vars) = variables(&self.nested, interner) {
            let declaration: StatementListItem = boa_ast::Declaration::Lexical(LexicalDeclaration::Let(vars)).into();
            statements.push(Statement::Block(vec![declaration].into()).into());
        }
        for name in &self.references {
            statements.push(Statement::Expression(E::Identifier(Identifier::new(interner.get_or_intern(name.as_str())))).into());
        }
        // These are non-executable metadata witnesses. Native creation and
        // promotion inspect lexical context through Boa's contains operations.
        if self.context.this { statements.push(Statement::Expression(E::This).into()); }
        if self.context.new_target { statements.push(Statement::Expression(E::NewTarget).into()); }
        if self.context.super_property {
            let field = boa_ast::expression::access::PropertyAccessField::Expr(Box::new(E::This));
            statements.push(Statement::Expression(E::PropertyAccess(boa_ast::expression::access::SuperPropertyAccess::new(field).into())).into());
        }
        if self.context.super_call { statements.push(Statement::Expression(E::SuperCall(boa_ast::expression::SuperCall::new(Vec::new()))).into()); }
        for name in &self.private {
            let name = boa_ast::function::PrivateName::new(interner.get_or_intern(name.as_str()));
            statements.push(Statement::Expression(E::PropertyAccess(boa_ast::expression::access::PrivatePropertyAccess::new(E::This, name).into())).into());
        }
        for child in &self.children {
            let summary = summaries[child];
            let header = summary.header.as_ref().expect("validated source child");
            let params = boa_ast::function::FormalParameterList::from_parameters(header.params.iter().map(|name|
                boa_ast::function::FormalParameter::new(Variable::from_identifier(Identifier::new(interner.get_or_intern(name.as_str())), None), false)).collect());
            let name = header.name.as_ref().map(|name| Identifier::new(interner.get_or_intern(name.as_str())));
            let span = boa_ast::Span::new(index.position(child.0 as usize), index.position(child.1 as usize));
            let body = FunctionBody::default().with_source_span(span);
            let node = match header.kind {
                0 => boa_ast::Declaration::FunctionDeclaration(boa_ast::function::FunctionDeclaration::new(name.expect("named declaration"), params, body)).into(),
                1 => Statement::Expression(E::FunctionExpression(boa_ast::function::FunctionExpression::new(name, params, body, name.is_some()))).into(),
                2 => Statement::Expression(E::ArrowFunction(boa_ast::function::ArrowFunction::new(None, params, body))).into(),
                _ => unreachable!(),
            };
            statements.push(node);
        }
        FunctionBody::new(statements, self.strict)
    }
}

fn parameter_names(params: &FormalParameters<'_>) -> Vec<String> {
    params.items.iter().map(|p| match &p.pattern { BindingPattern::BindingIdentifier(id) => id.name.to_string(), _ => unreachable!("simple parameter proof") }).collect()
}

/// Source-ordered, nonoverlapping maximal omitted interiors. Descendants are
/// restored directly from the oxc catalog and do not need their own shell text.
pub(super) fn outer<'a>(summaries: &[&'a Summary]) -> Vec<&'a Summary> {
    let mut result = Vec::new();
    let mut end = 0;
    for &summary in summaries {
        if summary.interior.start >= end {
            end = summary.interior.end;
            result.push(summary);
        }
    }
    result
}

/// Only native source ranges and function headers are materialized. Each
/// omission occupies a single space (a block for concise arrows), independent
/// of the omitted byte count. The map dies after restoring source metadata.
pub(crate) struct Shell {
    pub text: String,
    anchors: Vec<(usize, usize)>,
}
pub(super) fn shell(source: &str, summaries: &[&Summary]) -> Shell {
    let summaries = outer(summaries);
    let removed = summaries.iter().map(|summary| summary.interior.len()).sum::<usize>();
    let mut text = String::with_capacity(source.len() - removed + summaries.len() * 3);
    let mut anchors = Vec::with_capacity(summaries.len() * 2 + 1);
    anchors.push((0, 0));
    let mut at = 0;
    for summary in summaries {
        text.push_str(&source[at..summary.interior.start]);
        anchors.push((text.len(), summary.interior.start));
        text.push_str(if summary.concise { "{ }" } else { " " });
        anchors.push((text.len(), summary.interior.end));
        at = summary.interior.end;
    }
    text.push_str(&source[at..]);
    Shell { text, anchors }
}
impl Shell {
    pub fn restore_positions(&self, script: &mut boa_ast::Script, source: &str) {
        struct Positions<'a> {
            original: crate::lazy::SourceIndex<'a>,
            compact: crate::lazy::SourceIndex<'a>,
            anchors: &'a [(usize, usize)],
        }
        impl Positions<'_> {
            fn position(&self, position: boa_ast::Position) -> boa_ast::Position {
                let (byte, _) = self.compact.offsets(position);
                let index = self.anchors.partition_point(|&(at, _)| at <= byte).saturating_sub(1);
                let (at, original) = self.anchors[index];
                self.original.position(original + byte - at)
            }
            fn span(&self, span: boa_ast::Span) -> boa_ast::Span {
                boa_ast::Span::new(self.position(span.start()), self.position(span.end()))
            }
        }
        impl<'ast> VisitorMut<'ast> for Positions<'_> {
            type BreakTy = ();
            fn visit_function_body_mut(&mut self, body: &'ast mut FunctionBody) -> ControlFlow<()> {
                if let Some(span) = body.source_span() { body.set_source_span(self.span(span)); }
                body.visit_with_mut(self)
            }
            fn visit_class_declaration_mut(&mut self, class: &'ast mut boa_ast::function::ClassDeclaration) -> ControlFlow<()> {
                if let Some(span) = class.source_span() { class.set_source_span(self.span(span)); }
                class.visit_with_mut(self)
            }
            fn visit_class_expression_mut(&mut self, class: &'ast mut boa_ast::function::ClassExpression) -> ControlFlow<()> {
                if let Some(span) = class.source_span() { class.set_source_span(self.span(span)); }
                class.visit_with_mut(self)
            }
            fn visit_tagged_template_mut(&mut self, template: &'ast mut boa_ast::expression::TaggedTemplate) -> ControlFlow<()> {
                if let Some(position) = template.position() { template.set_position(self.position(position)); }
                template.visit_with_mut(self)
            }
        }
        let mut positions = Positions { original: crate::lazy::SourceIndex::new(source), compact: crate::lazy::SourceIndex::new(&self.text), anchors: &self.anchors };
        let _ = script.visit_with_mut(&mut positions);
    }
}

pub(super) fn restore(script: &mut boa_ast::Script, source: &str, summaries: &[&Summary], interner: &mut Interner, script_index: u32) -> (HashSet<jawsm::lazy::BodyKey>, Vec<Sym>) {
    let index = crate::lazy::SourceIndex::new(source);
    let mut by_end: std::collections::HashMap<u32, Vec<&Summary>> = std::collections::HashMap::new();
    for &summary in summaries { by_end.entry(summary.end).or_default().push(summary); }
    let by_span = summaries.iter().map(|&summary| ((summary.start, summary.end), summary)).collect();
    struct Restore<'a> {
        index: crate::lazy::SourceIndex<'a>,
        by_end: std::collections::HashMap<u32, Vec<&'a Summary>>,
        by_span: std::collections::HashMap<(u32, u32), &'a Summary>,
        interner: &'a mut Interner,
        bodies: HashSet<jawsm::lazy::BodyKey>,
        script: u32,
    }
    impl<'ast> VisitorMut<'ast> for Restore<'_> {
        type BreakTy = ();
        fn visit_function_body_mut(&mut self, body: &'ast mut FunctionBody) -> ControlFlow<()> {
            if let Some(span) = body.source_span() {
                let (end, _) = self.index.offsets(span.end());
                let (start, _) = self.index.offsets(span.start());
                if let Some(summary) = self.by_end.get(&(end as u32)).and_then(|summaries| summaries.iter().copied().find(|summary| (summary.method_start..=summary.start).contains(&(start as u32)))) {
                    // Concise arrows can end at the same token as the function
                    // they return. Descend through those enclosing bodies;
                    // only the complete ordinary-function range is opaque.
                    if (summary.method_start..=summary.start).contains(&(start as u32)) {
                        *body = summary.body(self.interner, &self.index, &self.by_span).with_source_span(span);
                        self.bodies.insert(jawsm::lazy::BodyKey { script: self.script, span });
                        return body.visit_with_mut(self);
                    }
                }
            }
            body.visit_with_mut(self)
        }
    }
    let mut restore = Restore { index, by_end, by_span, interner, bodies: HashSet::new(), script: script_index };
    let _ = script.visit_with_mut(&mut restore);
    assert_eq!(restore.bodies.len(), summaries.len(), "tier0 shell lost a source body");
    let bodies = restore.bodies;
    let mut names = Vec::new();
    for summary in summaries { names.extend(summary.canonical.iter().map(|name| interner.get_or_intern(name.as_str()))); }
    (bodies, names)
}

#[cfg(test)]
mod tests {
    #[test]
    fn literal_payloads_and_sparse_callbacks_keep_the_original_parse() {
        let payload = "x".repeat(64 * 1024);
        let sources = [
            format!("(function() {{ return '{payload}'; }})();"),
            format!("var data = '{payload}'; function callback(value) {{ return value + data.length + 1; }}"),
        ];
        let options = crate::lazy::LazyOptions { tier_threshold: Some(2), batch_bytes: 1, ..Default::default() };
        for source in &sources {
            let mut catalogs = vec![crate::tier0::Catalog::prepare(source)];
            let (scripts, interner, elided) = crate::script_frontend::parse_tiered_scripts(&[source], &mut catalogs, &options).unwrap();
            assert!(elided.is_empty(), "do not replace a cheap literal parse with source-sized whitespace");
            let selection = crate::lazy::select_catalogs(&scripts, &[source], &interner, &options, catalogs);
            assert_eq!(selection.found.len(), 1, "the original parse still selects bytecode");
        }
    }

    #[test]
    fn native_shell_executes_leaf_summaries_without_whole_source_retry() {
        for (source, stdout) in [
            (include_str!("../../tests/js/tier0-lazy-parse.js"), include_str!("../../tests/js/tier0-lazy-parse.stdout")),
            (include_str!("../../tests/js/tier0-lazy-context.js"), include_str!("../../tests/js/tier0-lazy-context.stdout")),
        ] {
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            for threshold in [0, 2, u32::MAX] {
                let policy = crate::lazy::LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
                let (artifact, phases) = crate::units::on_compiler_thread(|| {
                    let (artifact, phases) = crate::timings::capture(|| {
                        crate::units::runtime(crate::units::Variant::Script, options)?.compile_lazy_program(&[source, "__fsDrain();"], &policy)
                    });
                    Ok((artifact?, phases))
                }).unwrap();
                assert!(!phases.iter().any(|phase| phase.name == "tier0 Boa fallback"), "fixture must execute the native shell at threshold {threshold}");
                let (store, _, result) = crate::units::testing::start(options, &artifact.wasm, true);
                assert_eq!(result.unwrap(), 0);
                assert_eq!(String::from_utf8_lossy(&store.data().stdout), stdout);
            }
        }
    }

    }

    #[test]
    fn leaf_summaries_are_selected_and_keep_global_binding_facts() {
        eprintln!("leaf preparation layouts: summary={} catalog={} body={} program={}",
            std::mem::size_of::<super::Summary>(), std::mem::size_of::<crate::tier0::Catalog>(),
            std::mem::size_of::<crate::tier0::Body>(), std::mem::size_of::<crate::lazy::Program>());
        let source = include_str!("../../tests/js/tier0-lazy-parse.js");
        let options = crate::lazy::LazyOptions { tier_threshold: Some(2), batch_bytes: 1, ..Default::default() };
        let (original, original_names) = crate::script_frontend::parse_scripts(&[source]).unwrap();
        let mut catalogs = vec![crate::tier0::Catalog::prepare(source)];
        let (scripts, interner, elided) = crate::script_frontend::parse_tiered_scripts(&[source], &mut catalogs, &options).unwrap();
        assert!(elided.len() >= 4, "exercise range parsing, not the eager fallback");
        let nested_names = |script: &boa_ast::Script, interner: &boa_interner::Interner| {
            jawsm::global_names::nested_bindings(script).unwrap().into_iter()
                .map(|sym| interner.resolve_expect(sym).to_string()).collect::<std::collections::BTreeSet<_>>()
        };
        assert_eq!(nested_names(&original[0], &original_names), nested_names(&scripts[0], &interner));
        let selection = crate::lazy::select_catalogs(&scripts, &[source], &interner, &options, catalogs);
        assert!(elided.iter().all(|key| selection.candidates.contains_key(key)));
        assert_eq!(selection.tier0_coverage[0].boa_elided_functions, elided.len());
    }
}
