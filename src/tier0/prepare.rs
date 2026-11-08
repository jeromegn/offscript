//! Compact facts for a body whose executable representation is already bytecode.
//!
//! The native shell still needs binding/escape facts, but does not need the
//! expressions of an interpreted body. Never lower the summary as native code:
//! callers must verify selection and stub emission, or retry the original source.
use super::Body;
use boa_ast::{Statement, StatementListItem, declaration::{LexicalDeclaration, VarDeclaration, Variable, VariableList}, expression::{Expression as E, Identifier}, function::FunctionBody, visitor::{VisitWith, VisitorMut}};
use ferroscript_interner::{Interner, Sym};
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_semantic::Scoping;
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeId;
use std::{collections::{BTreeMap, BTreeSet, HashSet}, ops::ControlFlow};

pub(super) struct Summary {
    pub start: u32,
    pub end: u32,
    interior: std::ops::Range<usize>,
    method_start: u32,
    concise: bool,
    context: Context,
    private: Vec<String>,
    header: Option<Header>,
    parameters: Vec<String>,
    children: Vec<(u32, u32)>,
    fragments: Vec<Fragment>,
    direct: bool,
    strict: bool,
    root: Vec<String>,
    nested: Vec<String>,
    references: Vec<String>,
    scope: ScopeId,
    captures: Vec<(u32, Option<ScopeId>)>,
    canonical: Vec<String>,
}

#[derive(Clone, Copy)]
struct Fragment { start: u32, end: u32, expression: bool }

struct Header { kind: u8, name: Option<String> }

/// Interned oxc facts for a complete reconstructed creation tree. Native
/// boundaries and unsupported headers retain the general AST selection path.
/// This packet dies at selection; the Body remains the sole Scope-layout owner.
pub(crate) struct SelectionPlan {
    pub identifiers: Vec<Sym>,
    pub declared: Vec<Sym>,
    pub arguments: bool,
}


#[derive(Default)]
struct Context { this: bool, new_target: bool, super_property: bool, super_call: bool }

impl Summary {
    pub fn bytes(&self) -> usize { self.interior.len() }
    pub fn buffers(&self) -> usize {
        let names = |names: &Vec<String>| names.capacity() * std::mem::size_of::<String>() + names.iter().map(String::capacity).sum::<usize>();
        [&self.root, &self.nested, &self.references, &self.canonical, &self.private].into_iter().map(names).sum::<usize>()
            + names(&self.parameters)
            + self.captures.capacity() * std::mem::size_of::<(u32, Option<ScopeId>)>()
            + self.children.capacity() * std::mem::size_of::<(u32, u32)>()
            + self.fragments.capacity() * std::mem::size_of::<Fragment>()
            + self.header.as_ref().map_or(0, |header| header.name.as_ref().map_or(0, String::capacity))
    }
    // A source-range upper bound is useful only after the cheap header and
    // density guards: a single giant literal IIFE otherwise masks sparse
    // callbacks and triggers facts work that the coverage guard discards.
    pub fn function_possible(function: &Function<'_>, body: &Body) -> bool {
        function.body.as_ref().is_some_and(|block| Self::possible(&function.params, body, (block.span.end - block.span.start).saturating_sub(2) as usize))
    }
    pub fn arrow_possible(function: &ArrowFunctionExpression<'_>, body: &Body) -> bool {
        let length = match &function.body {
            ArrowFunctionBody::FunctionBody(block) => (block.span.end - block.span.start).saturating_sub(2) as usize,
            expression => { let span = expression.span(); (span.end - span.start) as usize },
        };
        Self::possible(&function.params, body, length)
    }
    fn possible(params: &FormalParameters<'_>, body: &Body, length: usize) -> bool {
        if body.dynamic_bindings || length < 32 || params.rest.is_some()
            || params.items.iter().any(|p| p.initializer.is_some() || !matches!(p.pattern, BindingPattern::BindingIdentifier(_))) { return false; }
        let children = body.creations.iter().map(|child| (child.end - child.start) as usize).sum::<usize>();
        !body.islands.is_empty() || body.preparation_cost() >= length.saturating_sub(children) / 8
    }
    pub fn function(function: &Function<'_>, body: &Body, scopes: &Scoping, fields: &super::islands::Captures, method_start: Option<u32>) -> Option<Self> {
        let source_body = function.body.as_ref()?;
        let mut summary = Self::build(function.span, Some(source_body), None, &function.params, function.scope_id.get()?, body, scopes, fields, method_start)?;
        if !function.r#async && !function.generator && method_start.is_none() {
            summary.header = Some(Header { kind: if function.r#type == FunctionType::FunctionDeclaration { 0 } else { 1 },
                name: function.id.as_ref().map(|id| id.name.to_string()) });
        }
        Some(summary)
    }
    pub fn arrow(function: &ArrowFunctionExpression<'_>, body: &Body, scopes: &Scoping, fields: &super::islands::Captures) -> Option<Self> {
        let (block, expression) = match &function.body {
            ArrowFunctionBody::FunctionBody(block) => (Some(block.as_ref()), None),
            body => (None, body.as_expression()),
        };
        let mut summary = Self::build(function.span, block, expression, &function.params, function.scope_id.get()?, body, scopes, fields, None)?;
        if !function.r#async { summary.header = Some(Header { kind: 2, name: None }); }
        Some(summary)
    }
    fn build(span: oxc_span::Span, source_body: Option<&oxc_ast::ast::FunctionBody<'_>>, expression: Option<&Expression<'_>>, params: &FormalParameters<'_>, root: ScopeId, body: &Body, scopes: &Scoping, fields: &super::islands::Captures, method_start: Option<u32>) -> Option<Self> {
        // Native lowering retains the smallest creation/island source ranges.
        // oxc supplies the binding and lexical facts for the rest of the body.
        // Binding/name analysis must still see direct eval and its dynamic environment.
        if body.dynamic_bindings { return None; }
        let concise = expression.is_some();
        let interior = if let Some(e) = expression { e.span().start as usize..e.span().end as usize }
            else { let source_body = source_body?; source_body.span.start as usize + 1..source_body.span.end as usize - 1 };
        if !Self::possible(params, body, interior.len()) { return None; }
        // Bulk literal payloads parse cheaply. Use emitted-code density after
        // excluding native ranges to avoid building facts for those payloads.
        // The existing bytecode supplies this test without another source scan.
        struct Facts<'a, 's> {
            scopes: &'s Scoping,
            fields: &'s super::islands::Captures,
            captures: BTreeMap<&'a str, Option<ScopeId>>,
            root: ScopeId,
            locals: BTreeSet<&'a str>,
            nested: BTreeSet<&'a str>,
            references: BTreeSet<&'a str>,
            canonical: BTreeSet<&'a str>,
            utf16_key: bool,
            context: Context,
            private: BTreeSet<&'a str>,
            fragments: Vec<Fragment>,
        }
        impl<'a> Visit<'a> for Facts<'a, '_> {
            // Child summaries retain their own bindings, references and lexical
            // witnesses. Visit each body once, rather than once per ancestor.
            fn visit_function(&mut self, function: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {
                self.fragments.push(Fragment { start: function.span.start, end: function.span.end, expression: function.r#type != FunctionType::FunctionDeclaration });
            }
            fn visit_arrow_function_expression(&mut self, function: &ArrowFunctionExpression<'a>) {
                self.fragments.push(Fragment { start: function.span.start, end: function.span.end, expression: true });
            }
            fn visit_class(&mut self, class: &Class<'a>) {
                self.fragments.push(Fragment { start: class.span.start, end: class.span.end, expression: class.r#type != ClassType::ClassDeclaration });
            }
            fn visit_statement(&mut self, statement: &oxc_ast::ast::Statement<'a>) {
                if super::islands::statement_kind(statement).is_some() {
                    let span = statement.span(); self.fragments.push(Fragment { start: span.start, end: span.end, expression: false });
                } else { walk::walk_statement(self, statement); }
            }
            fn visit_variable_declaration(&mut self, declaration: &VariableDeclaration<'a>) {
                if super::islands::variable_island(declaration) {
                    let span = declaration.span; self.fragments.push(Fragment { start: span.start, end: span.end, expression: false });
                } else { walk::walk_variable_declaration(self, declaration); }
            }
            fn visit_expression(&mut self, expression: &Expression<'a>) {
                if super::islands::expression_kind(expression).is_some() {
                    let span = expression.span(); self.fragments.push(Fragment { start: span.start, end: span.end, expression: true });
                } else { walk::walk_expression(self, expression); }
            }

            fn visit_this_expression(&mut self, _: &ThisExpression) { self.context.this = true; }
            fn visit_new_target(&mut self, _: &NewTarget) { self.context.new_target = true; }
            fn visit_super(&mut self, _: &Super) { self.context.super_property = true; }
            fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
                if matches!(call.callee, Expression::Super(_)) { self.context.super_call = true; }
                walk::walk_call_expression(self, call);
            }
            fn visit_private_identifier(&mut self, id: &PrivateIdentifier<'a>) { self.private.insert(id.name.as_str()); }

            fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
                let Some(symbol) = id.symbol_id.get() else { return; };
                let names = if self.scopes.symbol_scope_id(symbol) == self.root { &mut self.locals } else { &mut self.nested };
                names.insert(id.name.as_str());
                self.canonical.insert(id.name.as_str());
            }
            fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
                self.canonical.insert(id.name.as_str());
                let reference = id.reference_id.get().map(|id| self.scopes.get_reference(id));
                let symbol = reference.and_then(|reference| reference.symbol_id());
                let binding = symbol.map(|symbol| self.scopes.symbol_scope_id(symbol));
                let local = binding.is_some_and(|binding| self.scopes.scope_ancestors(binding).any(|scope| scope == self.root));
                if !local {
                    self.references.insert(id.name.as_str());
                    if let Some(binding) = binding {
                        let class_self = self.fields.class_self(symbol.unwrap(), reference.unwrap().scope_id(), self.scopes);
                        if self.scopes.scope_flags(binding).is_top() && !class_self { return; }
                        // Native ancestors still use Boa's escape evidence to
                        // decide whether lexical keys may be renamed. Class
                        // self-names and non-function scopes keep witnesses;
                        // function captures can omit them only when that owner
                        // is itself represented by a verified summary.
                        let owner = (self.scopes.scope_flags(binding).is_function()
                            && !class_self).then_some(binding);
                        self.captures.entry(id.name.as_str()).and_modify(|old| { if *old != owner { *old = None; } }).or_insert(owner);
                    }
                }
            }
            fn visit_identifier_name(&mut self, id: &IdentifierName<'a>) {
                self.canonical.insert(id.name.as_str());
            }
            fn visit_binary_expression(&mut self, e: &BinaryExpression<'a>) {
                if e.operator == oxc_syntax::operator::BinaryOperator::In {
                    if let Expression::StringLiteral(key) = &e.left {
                        if let Some(key) = key.value.as_str() { self.canonical.insert(key); }
                        else { self.utf16_key = true; }
                    }
                }
                walk::walk_binary_expression(self, e);
            }
        }
        let mut facts = Facts { scopes, fields, captures: BTreeMap::new(), root, locals: BTreeSet::new(), nested: BTreeSet::new(), references: BTreeSet::new(), canonical: BTreeSet::new(), utf16_key: false, context: Context::default(), private: BTreeSet::new(), fragments: Vec::new() };
        if let Some(block) = source_body { facts.visit_function_body(block); }
        if let Some(expression) = expression { facts.visit_expression(expression); }
        if facts.utf16_key { return None; }
        let retained = facts.fragments.iter().map(|fragment| (fragment.end - fragment.start) as usize).sum::<usize>();
        if body.preparation_cost() < interior.len().saturating_sub(retained) / 8 { return None; }
        let mut canonical: BTreeSet<String> = facts.canonical.iter().map(|name| (*name).to_owned()).collect();
        canonical.extend(body.names.iter().map(str::to_owned));
        let mut locals: BTreeSet<String> = facts.locals.into_iter().map(str::to_owned).collect();
        // Declarations inside retained native ranges still bind the owner (or
        // a lexical child). Own declarations must shadow external free names
        // even though their frontier copies are isolated in metadata blocks.
        for name in scopes.get_bindings(root).keys() {
            let name = name.as_str();
            if !locals.contains(name) { locals.insert(name.to_owned()); }
            if !canonical.contains(name) { canonical.insert(name.to_owned()); }
        }
        let parameters = parameter_names(params);
        // A simple parameter belongs to this function's own binding set.
        // Retain the general parser if the semantic scope ever differs. The
        // selection plan can then use one declaration set for both facts.
        if parameters.iter().any(|name| !locals.contains(name)) { return None; }
        facts.fragments.sort_unstable_by_key(|fragment| fragment.start);
        Some(Self {
            fragments: facts.fragments, direct: body.islands.is_empty(),
            start: span.start, end: span.end, interior,
            header: None, parameters, children: body.creations.iter().map(|child| (child.start, child.end)).collect(),
            method_start: method_start.unwrap_or(span.start), concise, context: facts.context, private: facts.private.into_iter().map(str::to_owned).collect(),
            strict: fields.functions[fields.scopes[root.index()].function as usize].strict,
            root: locals.into_iter().collect(), nested: facts.nested.into_iter().map(str::to_owned).collect(),
            scope: root,
            captures: facts.references.iter().enumerate().filter_map(|(index, name)| facts.captures.get(name).map(|&owner| (index as u32, owner))).collect(),
            references: facts.references.into_iter().map(str::to_owned).collect(), canonical: canonical.into_iter().collect(),
        })
    }

    pub fn scope(&self) -> ScopeId { self.scope }
    pub fn resolve_captures(&mut self, interpreted: &HashSet<ScopeId>) {
        self.captures.retain(|&(_, owner)| owner.is_none_or(|owner| !interpreted.contains(&owner)));
    }
    pub fn children(&self) -> &[(u32, u32)] { &self.children }
    pub fn resolve_children(&mut self, complete: bool) {
        self.direct &= complete && self.fragments.len() == self.children.len();
    }
    pub fn synthesizable(&self) -> bool { self.header.is_some() && self.direct }
    fn body(&self, interner: &mut Interner, index: &crate::lazy::SourceIndex, summaries: &std::collections::HashMap<(u32, u32), &Summary>, parsed: Vec<StatementListItem>, compact: bool) -> FunctionBody {
        let variables = |names: &[String], interner: &mut Interner| -> Option<VariableList> {
            VariableList::new(names.iter().map(|name| Variable::from_identifier(Identifier::new(interner.get_or_intern(name.as_str())), None)).collect())
        };
        let references = if compact && self.direct { self.captures.len() + usize::from(self.references.iter().any(|name| name == "arguments")) } else { self.references.len() };
        let capacity = references + usize::from(!self.root.is_empty()) + usize::from(!self.nested.is_empty())
            + usize::from(self.context.this) + usize::from(self.context.new_target)
            + usize::from(self.context.super_property) + usize::from(self.context.super_call)
            + self.private.len() + if self.direct { self.children.len() } else { parsed.len() };
        let mut statements = Vec::<StatementListItem>::with_capacity(capacity);
        if let Some(vars) = variables(&self.root, interner) { statements.push(Statement::Var(VarDeclaration(vars)).into()); }
        // Nested lexical declarations must not become var-declared names of
        // this function. A same-spelled outer reference can coexist with them.
        if let Some(vars) = variables(&self.nested, interner) {
            let declaration: StatementListItem = boa_ast::Declaration::Lexical(LexicalDeclaration::Let(vars)).into();
            statements.push(Statement::Block(vec![declaration].into()).into());
        }
        for (index, name) in self.references.iter().enumerate() {
            // Selection reads these from the interned catalog plan. Only the
            // lexical arguments and native-boundary capture witnesses are needed
            // by native creation and Boa escape analysis.
            if compact && self.direct && name != "arguments" && self.captures.binary_search_by_key(&(index as u32), |&(index, _)| index).is_err() { continue; }
            statements.push(Statement::Expression(E::Identifier(Identifier::new(interner.get_or_intern(name.as_str())))).into());
        }
        // These are non-executable metadata witnesses. Native creation and
        // promotion inspect lexical context through Boa's contains operations.
        if self.context.this { statements.push(Statement::Expression(E::This).into()); }
        if self.context.new_target { statements.push(Statement::Expression(E::NewTarget).into()); }
        if self.context.super_property {
            let field = boa_ast::expression::access::PropertyAccessField::Expr(Box::new(E::Literal(boa_ast::expression::literal::Literal::Null)));
            statements.push(Statement::Expression(E::PropertyAccess(boa_ast::expression::access::SuperPropertyAccess::new(field).into())).into());
        }
        if self.context.super_call { statements.push(Statement::Expression(E::SuperCall(boa_ast::expression::SuperCall::new(Vec::new()))).into()); }
        for name in &self.private {
            let name = boa_ast::function::PrivateName::new(interner.get_or_intern(name.as_str()));
            statements.push(Statement::Expression(E::PropertyAccess(boa_ast::expression::access::PrivatePropertyAccess::new(E::Literal(boa_ast::expression::literal::Literal::Null), name).into())).into());
        }
        if self.direct {
        for child in &self.children {
            let summary = summaries[child];
            let header = summary.header.as_ref().expect("validated source child");
            let params = boa_ast::function::FormalParameterList::from_parameters(summary.parameters.iter().map(|name|
                boa_ast::function::FormalParameter::new(Variable::from_identifier(Identifier::new(interner.get_or_intern(name.as_str())), None), false)).collect());
            let name = header.name.as_ref().map(|name| Identifier::new(interner.get_or_intern(name.as_str())));
            let span = boa_ast::Span::new(native_position(index, child.0 as usize), native_position(index, child.1 as usize));
            let body = FunctionBody::default().with_source_span(span);
            let node = match header.kind {
                0 => boa_ast::Declaration::FunctionDeclaration(boa_ast::function::FunctionDeclaration::new(name.expect("named declaration"), params, body)).into(),
                1 => Statement::Expression(E::FunctionExpression(boa_ast::function::FunctionExpression::new(name, params, body, name.is_some()))).into(),
                2 => Statement::Expression(E::ArrowFunction(boa_ast::function::ArrowFunction::new(None, params, body))).into(),
                _ => unreachable!(),
            };
            statements.push(node);
        }
        }
        // Native fragments retain their own lexical/class AST; their captures
        // are bridged against the owner's immutable oxc Scope layout.
        statements.extend(parsed);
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

/// Only native source ranges and function headers are materialized. Discarded
/// code has fixed-size scaffolding instead of source-sized whitespace. The map
/// dies after restoring source metadata.
pub(crate) struct Shell {
    pub text: String,
    pub omitted_bytes: usize,
    anchors: Vec<(usize, usize)>,
}
pub(super) fn shell(source: &str, summaries: &[&Summary]) -> Shell {
    struct Render<'a> { source: &'a str, summaries: &'a [&'a Summary], shell: Shell }
    impl Render<'_> {
        fn insert(&mut self, text: &str, start: usize, end: usize) {
            self.shell.anchors.push((self.shell.text.len(), start));
            self.shell.text.push_str(text);
            self.shell.anchors.push((self.shell.text.len(), end));
        }
        fn copy(&mut self, start: usize, end: usize) {
            self.shell.anchors.push((self.shell.text.len(), start));
            self.shell.text.push_str(&self.source[start..end]);
            self.shell.omitted_bytes -= end - start;
            self.shell.anchors.push((self.shell.text.len(), end));
        }
        fn range(&mut self, mut at: usize, end: usize, first: usize) {
            let mut index = first.max(self.summaries.partition_point(|summary| summary.interior.start < at));
            while let Some(summary) = self.summaries.get(index).copied() {
                if summary.interior.end > end { break; }
                if summary.interior.start < at { index += 1; continue; }
                self.copy(at, summary.interior.start);
                self.insert(if summary.concise { "{ " } else { " " }, summary.interior.start, summary.interior.start);
                if !summary.direct {
                    for fragment in &summary.fragments {
                        let (start, end) = (fragment.start as usize, fragment.end as usize);
                        self.insert(if fragment.expression { "{(" } else { "{ " }, start, start);
                        self.range(start, end, index + 1);
                        self.insert(if fragment.expression { ");}" } else { ";}" }, end, end);
                    }
                }
                self.insert(if summary.concise { " }" } else { " " }, summary.interior.end, summary.interior.end);
                at = summary.interior.end;
                index += 1;
            }
            self.copy(at, end);
        }
    }
    let mut render = Render { source, summaries, shell: Shell { text: String::new(), omitted_bytes: source.len(), anchors: Vec::new() } };
    render.range(0, source.len(), 0);
    render.shell
}

// The compatibility shell is the only consumer that needs a native AST
// position. Source indexing and its tests use the engine-owned record.
fn native_position(index: &crate::lazy::SourceIndex, byte: usize) -> boa_ast::Position {
    let position = index.position(byte);
    boa_ast::Position::new(position.line, position.column)
}

impl Shell {
    pub fn restore_positions(&self, script: &mut boa_ast::Script, source: &str) -> crate::lazy::SourceIndex {
        struct Positions<'a> {
            original: &'a crate::lazy::SourceIndex,
            compact: crate::lazy::SourceIndex,
            anchors: &'a [(usize, usize)],
        }
        impl Positions<'_> {
            fn position(&self, position: boa_ast::Position) -> boa_ast::Position {
                let (byte, _) = self.compact.offsets(position.line_number(), position.column_number());
                let index = self.anchors.partition_point(|&(at, _)| at <= byte).saturating_sub(1);
                let (at, original) = self.anchors[index];
                native_position(self.original, original + byte - at)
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
        let original = crate::lazy::SourceIndex::new(source);
        let mut positions = Positions { original: &original, compact: crate::lazy::SourceIndex::new(&self.text), anchors: &self.anchors };
        let _ = script.visit_with_mut(&mut positions);
        original
    }
}

pub(super) fn restore(script: &mut boa_ast::Script, index: &crate::lazy::SourceIndex, summaries: &[&Summary], interner: &mut Interner, script_index: u32, compact: bool) -> (HashSet<jawsm::lazy::BodyKey>, Vec<Sym>, std::collections::HashMap<jawsm::lazy::BodyKey, SelectionPlan>) {
    let mut names = Vec::with_capacity(summaries.iter().map(|summary| summary.canonical.len() + summary.private.len()).sum());
    for summary in summaries { names.extend(summary.canonical.iter().chain(&summary.private).map(|name| interner.get_or_intern(name.as_str()))); }
    let methods = summaries.iter().copied().filter(|summary| summary.method_start < summary.start)
        .map(|summary| (summary.end, summary)).collect();
    let by_span = summaries.iter().map(|&summary| ((summary.start, summary.end), summary)).collect();
    struct Restore<'a> {
        index: &'a crate::lazy::SourceIndex,
        methods: std::collections::HashMap<u32, &'a Summary>,
        by_span: std::collections::HashMap<(u32, u32), &'a Summary>,
        interner: &'a mut Interner,
        bodies: HashSet<jawsm::lazy::BodyKey>,
        script: u32,
        compact: bool,
        plans: std::collections::HashMap<jawsm::lazy::BodyKey, SelectionPlan>,
        keys: std::collections::HashMap<(u32, u32), jawsm::lazy::BodyKey>,
    }
    impl<'ast> VisitorMut<'ast> for Restore<'_> {
        type BreakTy = ();
        fn visit_function_body_mut(&mut self, body: &'ast mut FunctionBody) -> ControlFlow<()> {
            if let Some(span) = body.source_span() {
                let (end, _) = self.index.offsets(span.end().line_number(), span.end().column_number());
                let (start, _) = self.index.offsets(span.start().line_number(), span.start().column_number());
                let summary = self.by_span.get(&(start as u32, end as u32)).copied().or_else(||
                    self.methods.get(&(end as u32)).copied().filter(|summary|
                        (summary.method_start..=summary.start).contains(&(start as u32))));
                if let Some(summary) = summary {
                    let parsed = if summary.direct { Vec::new() } else { body.take_statements() };
                    *body = summary.body(self.interner, self.index, &self.by_span, parsed, self.compact).with_source_span(span);
                    let key = jawsm::lazy::BodyKey { script: self.script, span };
                    self.bodies.insert(key);
                    let result = body.visit_with_mut(self);
                    if summary.direct {
                        // Children have already been resolved, once each. Match
                        // the old conservative identifier set, including child
                        // locals, without walking their synthetic AST again.
                        let intern = |name: &String| self.interner.get(name.as_str()).expect("restored name");
                        let own_names = summary.root.len() + summary.nested.len() + summary.references.len();
                        let child_names = summary.children.iter().map(|child| {
                            let plan = &self.plans[&self.keys[child]];
                            plan.identifiers.len() + 1
                        }).sum::<usize>();
                        let mut identifiers = Vec::with_capacity(own_names + child_names);
                        identifiers.extend(summary.root.iter().chain(&summary.nested).chain(&summary.references).map(intern));
                        let mut declared: Vec<_> = summary.root.iter().map(intern).collect();
                        let mut arguments = identifiers.contains(&Sym::ARGUMENTS);
                        for child in &summary.children {
                            let child_summary = self.by_span[child];
                            let header = child_summary.header.as_ref().expect("direct child header");
                            let child_plan = &self.plans[&self.keys[child]];
                            identifiers.extend(child_plan.identifiers.iter().copied());
                            if let Some(name) = &header.name {
                                let name = intern(name);
                                identifiers.push(name);
                                if header.kind == 0 { declared.push(name); }
                            }
                            if header.kind == 2 { arguments |= child_plan.arguments; }
                        }
                        identifiers.sort_unstable(); identifiers.dedup();
                        declared.sort_unstable(); declared.dedup();
                        self.keys.insert((summary.start, summary.end), key);
                        self.plans.insert(key, SelectionPlan { identifiers, declared, arguments });
                    }
                    return result;
                }
            }
            body.visit_with_mut(self)
        }
    }
    let mut restore = Restore { index, methods, by_span, interner, bodies: HashSet::new(), script: script_index, compact, plans: std::collections::HashMap::new(), keys: std::collections::HashMap::new() };
    let _ = script.visit_with_mut(&mut restore);
    assert_eq!(restore.bodies.len(), summaries.len(), "tier0 shell lost a source body");
    let Restore { bodies, plans, .. } = restore;
    (bodies, names, plans)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_positions_roundtrip_sparse_unicode_and_line_terminators() {
        let source = "aé😀b\r\nc\u{2028}dé\u{2029}last\n";
        let index = crate::lazy::SourceIndex::new(source);
        for (at, ch) in source.char_indices() {
            if ch == '\n' && at != 0 && source.as_bytes()[at - 1] == b'\r' { continue; }
            let position = index.position(at);
            let (byte, unit) = index.offsets(position.line, position.column);
            assert_eq!((position.byte as usize, position.utf16 as usize), (byte, unit));
            assert_eq!(byte, at);
            assert_eq!(unit, source[..at].encode_utf16().count());
        }
    }

    #[test]
    fn ascii_source_positions_preserve_crlf_and_empty_lines() {
        let source = "a\r\nb\rc\n\nlast";
        let index = crate::lazy::SourceIndex::new(source);
        for (byte, line, column) in [(0, 1, 1), (1, 1, 2), (3, 2, 1), (5, 3, 1), (7, 4, 1), (8, 5, 1), (12, 5, 5)] {
            let position = index.position(byte);
            assert_eq!((position.line, position.column), (line, column));
            assert_eq!((position.byte as usize, position.utf16 as usize), (byte, byte));
            assert_eq!(index.offsets(line, column), (byte, byte));
        }
    }

    #[test]
    fn lexical_witnesses_preserve_actual_arrow_context() {
        use boa_ast::visitor::{VisitWith, Visitor};
        use boa_ast::operations::{contains, ContainsSymbol};
        use std::{collections::HashMap, ops::ControlFlow};
        struct Arrows(HashMap<boa_ast::Span, (bool, bool, bool, bool)>);
        impl<'a> Visitor<'a> for Arrows {
            type BreakTy = ();
            fn visit_arrow_function(&mut self, arrow: &'a boa_ast::function::ArrowFunction) -> ControlFlow<()> {
                let body = arrow.body();
                self.0.insert(body.source_span().unwrap(), (
                    contains(body, ContainsSymbol::This), contains(body, ContainsSymbol::NewTarget),
                    contains(body, ContainsSymbol::Super), boa_ast::operations::all_private_identifiers_valid(body, Vec::new())));
                arrow.visit_with(self)
            }
        }
        let source = include_str!("../../tests/js/tier0-lazy-context.js");
        let original = [crate::script_frontend::parse(source, &mut ferroscript_interner::Interner::default()).unwrap()];
        let mut catalogs = vec![crate::tier0::Catalog::prepare(source)];
        let options = crate::lazy::LazyOptions { tier_threshold: Some(2), batch_bytes: 1, ..Default::default() };
        let (prepared, _, omitted) = crate::script_frontend::parse_tiered_scripts(&[source], &mut catalogs, &options).unwrap();
        assert!(!omitted.is_empty());
        let mut before = Arrows(HashMap::new()); let mut after = Arrows(HashMap::new());
        let _ = original[0].visit_with(&mut before); let _ = prepared[0].visit_with(&mut after);
        assert_eq!(before.0, after.0, "private/super witnesses must not invent a receiver capture");
    }

    #[test]
    fn direct_catalog_plans_match_general_selection() {
        for source in [
            include_str!("../../tests/js/tier0-lazy-parse.js"),
            include_str!("../../tests/js/tier0-lazy-context.js"),
            include_str!("../../tests/js/tier0-catalog-plan.js"),
            include_str!("../../tests/js/tier0-native-binding-witness.js"),
        ] {
            let policy = crate::lazy::LazyOptions { tier_threshold: Some(2), batch_bytes: 1, ..Default::default() };
            let mut catalogs = vec![crate::tier0::Catalog::prepare(source)];
            let (scripts, interner, _) = crate::script_frontend::parse_tiered_scripts(&[source], &mut catalogs, &policy).unwrap();
            let mut reference_catalogs = vec![crate::tier0::Catalog::prepare(source)];
            reference_catalogs[0].retain_witnesses = true;
            let (reference_scripts, reference_interner, _) = crate::script_frontend::parse_tiered_scripts(&[source], &mut reference_catalogs, &policy).unwrap();
            reference_catalogs[0].discard_plans();
            let reference = crate::lazy::select_catalogs(&reference_scripts, &[source], &reference_interner, &policy, reference_catalogs);
            let planned = crate::lazy::select_catalogs(&scripts, &[source], &interner, &policy, catalogs);
            assert!(planned.tier0_coverage[0].boa_selection_plans > 0);
            assert_eq!(planned.found, reference.found);
            let names = |values: &HashSet<Sym>, interner: &Interner| values.iter().map(|sym| interner.resolve_expect(*sym).to_string()).collect::<BTreeSet<_>>();
            assert_eq!(names(&planned.names, &interner), names(&reference.names, &reference_interner), "canonical IDs");
            for (key, candidate) in &planned.candidates {
                assert_eq!(names(&candidate.free.iter().copied().collect(), &interner), names(&reference.candidates[key].free.iter().copied().collect(), &reference_interner), "free names at {key:?}");
            }
        }
    }

    #[test]
    fn literal_payloads_and_sparse_callbacks_keep_the_original_parse() {
        let payload = "x".repeat(64 * 1024);
        let sources = [
            (format!("(function() {{ return '{payload}'; }})();"), 1),
            (format!("var data = '{payload}'; function callback(value) {{ return value + data.length + 1; }}"), 1),
            (format!("(function() {{ return '{payload}'; }})(); function callback(value) {{ return value + 1 + 2 + 3; }}"), 2),
        ];
        let options = crate::lazy::LazyOptions { tier_threshold: Some(2), batch_bytes: 1, ..Default::default() };
        for (source, functions) in &sources {
            let (catalog, phases) = crate::timings::capture(|| crate::tier0::Catalog::prepare(source));
            assert!(!phases.iter().any(|phase| phase.name == "oxc preparation facts"), "coverage must reject before building facts");
            let mut catalogs = vec![catalog];
            let (scripts, interner, elided) = crate::script_frontend::parse_tiered_scripts(&[source], &mut catalogs, &options).unwrap();
            assert!(elided.is_empty(), "do not replace a cheap literal parse with source-sized whitespace");
            let selection = crate::lazy::select_catalogs(&scripts, &[source], &interner, &options, catalogs);
            assert_eq!(selection.found.len(), *functions, "the original parse still selects bytecode");
        }
    }

    #[test]
    fn native_shell_executes_leaf_summaries_without_whole_source_retry() {
        for (source, stdout) in [
            (include_str!("../../tests/js/tier0-lazy-parse.js"), include_str!("../../tests/js/tier0-lazy-parse.stdout")),
            (include_str!("../../tests/js/tier0-lazy-context.js"), include_str!("../../tests/js/tier0-lazy-context.stdout")),
            (include_str!("../../tests/js/tier0-native-binding-witness.js"), include_str!("../../tests/js/tier0-native-binding-witness.stdout")),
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
        eprintln!("preparation layouts: summary={} catalog={} body={} program={} key={} index={} translator={}",
            std::mem::size_of::<super::Summary>(), std::mem::size_of::<crate::tier0::Catalog>(),
            std::mem::size_of::<crate::tier0::Body>(), std::mem::size_of::<crate::lazy::Program>(),
            std::mem::size_of::<jawsm::lazy::BodyKey>(), std::mem::size_of::<crate::lazy::SourceIndex>(),
            std::mem::size_of::<jawsm::WasmTranslator>());
        let source = include_str!("../../tests/js/tier0-lazy-parse.js");
        let options = crate::lazy::LazyOptions { tier_threshold: Some(2), batch_bytes: 1, ..Default::default() };
        let mut original_names = ferroscript_interner::Interner::default();
        let original = [crate::script_frontend::parse(source, &mut original_names).unwrap()];
        let mut catalogs = vec![crate::tier0::Catalog::prepare(source)];
        let (scripts, interner, elided) = crate::script_frontend::parse_tiered_scripts(&[source], &mut catalogs, &options).unwrap();
        assert!(elided.len() >= 4, "exercise range parsing, not the eager fallback");
        let nested_names = |script: &boa_ast::Script, interner: &ferroscript_interner::Interner| {
            jawsm::global_names::nested_bindings(script).unwrap().into_iter()
                .map(|sym| interner.resolve_expect(sym).to_string()).collect::<std::collections::BTreeSet<_>>()
        };
        assert_eq!(nested_names(&original[0], &original_names), nested_names(&scripts[0], &interner));
        let selection = crate::lazy::select_catalogs(&scripts, &[source], &interner, &options, catalogs);
        assert!(elided.iter().all(|key| selection.candidates.contains_key(key)));
        assert_eq!(selection.tier0_coverage[0].boa_elided_functions, elided.len());
    }
}
