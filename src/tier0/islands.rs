//! Native expression boundaries. Ordinals count only maximal islands, never
//! nested functions; both parsers walk the same selected construct kinds.
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use std::collections::{HashMap, HashSet};

pub(super) fn anonymous_class(e: &Expression<'_>) -> bool {
    match e {
        Expression::ClassExpression(c) => c.id.is_none(),
        Expression::ParenthesizedExpression(p) => anonymous_class(&p.expression),
        _ => false,
    }
}

pub(super) fn variable_island(v: &VariableDeclaration<'_>) -> bool {
    v.declarations
        .iter()
        .all(|d| matches!(d.id, BindingPattern::BindingIdentifier(_)))
        && v.declarations
            .iter()
            .any(|d| d.init.as_ref().is_some_and(anonymous_class))
}

pub(super) fn safe_variable<'a>(v: &'a VariableDeclaration<'a>) -> bool {
    v.declarations
        .iter()
        .all(|d| d.init.as_ref().is_none_or(safe))
}

pub(super) fn expression_kind(e: &Expression<'_>) -> Option<u8> {
    Some(match e {
        Expression::RegExpLiteral(_) => 0,
        Expression::AssignmentExpression(a) if anonymous_class(&a.right) => 13,
        Expression::ClassExpression(_) => 1,
        Expression::ObjectExpression(o)
            if o.properties.iter().any(|p| match p {
                ObjectPropertyKind::SpreadProperty(_) => true,
                ObjectPropertyKind::ObjectProperty(p) => {
                    p.method || p.kind != PropertyKind::Init || anonymous_class(&p.value)
                }
            }) =>
        {
            2
        }
        Expression::ArrayExpression(a)
            if a.elements
                .iter()
                .any(|e| matches!(e, ArrayExpressionElement::SpreadElement(_))) =>
        {
            3
        }
        Expression::CallExpression(c)
            if c.arguments
                .iter()
                .any(|a| matches!(a, Argument::SpreadElement(_))) =>
        {
            4
        }
        Expression::NewExpression(c)
            if c.arguments
                .iter()
                .any(|a| matches!(a, Argument::SpreadElement(_))) =>
        {
            5
        }
        Expression::FunctionExpression(f) if f.generator || f.r#async => 6,
        Expression::ArrowFunctionExpression(f) if f.r#async => 6,
        _ => return None,
    })
}

// No island may borrow constructor metadata, suspend its caller, or change
// dynamic name resolution. Ordinary nested functions have their own context.
// Class methods/fields likewise own their super/private/constructor context;
// heritage and computed names are evaluated in the caller and are checked.
pub(super) fn safe_class<'a>(class: &'a Class<'a>) -> bool {
    class.heritage.as_ref().is_none_or(|h| safe(&h.expression))
        && class.body.body.iter().all(|element| {
            let expression = match element {
                ClassElement::MethodDefinition(m) if m.computed => m.key.as_expression(),
                ClassElement::PropertyDefinition(p) if p.computed => p.key.as_expression(),
                _ => None,
            };
            expression.is_none_or(safe)
        })
}

pub(super) fn safe<'a>(expression: &'a Expression<'a>) -> bool {
    struct Safe(bool);
    impl<'a> Visit<'a> for Safe {
        fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
        fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
            walk::walk_arrow_function_expression(self, f);
        }
        fn visit_class(&mut self, c: &Class<'a>) {
            if let Some(h) = &c.heritage {
                self.visit_expression(&h.expression);
            }
            for element in &c.body.body {
                match element {
                    ClassElement::MethodDefinition(m) if m.computed => {
                        if let Some(e) = m.key.as_expression() {
                            self.visit_expression(e);
                        }
                    }
                    ClassElement::PropertyDefinition(p) if p.computed => {
                        if let Some(e) = p.key.as_expression() {
                            self.visit_expression(e);
                        }
                    }
                    _ => {}
                }
            }
        }
        fn visit_expression(&mut self, e: &Expression<'a>) {
            if matches!(
                e,
                Expression::NewTarget(_)
                    | Expression::ImportMeta(_)
                    | Expression::Super(_)
                    | Expression::AwaitExpression(_)
                    | Expression::YieldExpression(_)
            ) {
                self.0 = false;
            }
            walk::walk_expression(self, e);
        }
    }
    let mut scan = Safe(true);
    // Creating an async arrow does not suspend the caller. Its lexical
    // constructor metadata remains unsupported, as with ordinary arrows.
    if let Expression::ArrowFunctionExpression(f) = expression {
        return safe_arrow(f);
    }
    scan.visit_expression(expression);
    scan.0
}

pub(super) fn statement_kind(s: &Statement<'_>) -> Option<u8> {
    match s {
        Statement::TryStatement(_) => Some(9),
        Statement::ForOfStatement(_) => Some(10),
        Statement::ForInStatement(_) => Some(11),
        _ => None,
    }
}

pub(super) fn safe_statement<'a>(s: &'a Statement<'a>) -> bool {
    struct Safe {
        ok: bool,
        breaks: usize,
        loops: usize,
        catch_names: Vec<String>,
    }
    impl<'a> Visit<'a> for Safe {
        fn visit_catch_clause(&mut self, catch: &CatchClause<'a>) {
            let saved = self.catch_names.len();
            if let Some(parameter) = &catch.param {
                self.catch_names.extend(
                    super::pattern_names(&parameter.pattern)
                        .iter()
                        .map(|id| id.name.to_string()),
                );
            }
            walk::walk_catch_clause(self, catch);
            self.catch_names.truncate(saved);
        }
        fn visit_variable_declaration(&mut self, v: &VariableDeclaration<'a>) {
            // Annex B permits a var initializer to assign the catch cell
            // rather than the function var cell. Keep that native function's
            // complete hoisting context until the island bridge models it.
            if v.kind == VariableDeclarationKind::Var
                && v.declarations.iter().any(|d| {
                    super::pattern_names(&d.id)
                        .iter()
                        .any(|id| self.catch_names.iter().any(|name| name == id.name.as_str()))
                })
            {
                self.ok = false;
            }
            walk::walk_variable_declaration(self, v);
        }
        fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
        fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
            self.ok &= safe_arrow(f);
        }
        fn visit_class(&mut self, c: &Class<'a>) {
            self.ok &= safe_class(c);
        }
        fn visit_expression(&mut self, e: &Expression<'a>) {
            if matches!(
                e,
                Expression::NewTarget(_)
                    | Expression::ImportMeta(_)
                    | Expression::Super(_)
                    | Expression::AwaitExpression(_)
                    | Expression::YieldExpression(_)
            ) {
                self.ok = false;
            }
            walk::walk_expression(self, e);
        }
        fn visit_statement(&mut self, s: &Statement<'a>) {
            match s {
                Statement::ReturnStatement(_)
                | Statement::WithStatement(_)
                | Statement::FunctionDeclaration(_) => self.ok = false,
                Statement::BreakStatement(b) if b.label.is_some() || self.breaks == 0 => {
                    self.ok = false
                }
                Statement::ContinueStatement(c) if c.label.is_some() || self.loops == 0 => {
                    self.ok = false
                }
                Statement::ForOfStatement(f) if f.r#await => self.ok = false,
                _ => {}
            }
            let loop_ = matches!(
                s,
                Statement::ForOfStatement(_)
                    | Statement::ForInStatement(_)
                    | Statement::ForStatement(_)
                    | Statement::WhileStatement(_)
                    | Statement::DoWhileStatement(_)
            );
            let break_ = loop_ || matches!(s, Statement::SwitchStatement(_));
            self.breaks += usize::from(break_);
            self.loops += usize::from(loop_);
            walk::walk_statement(self, s);
            self.breaks -= usize::from(break_);
            self.loops -= usize::from(loop_);
        }
    }
    let mut scan = Safe {
        ok: true,
        breaks: 0,
        loops: 0,
        catch_names: Vec::new(),
    };
    scan.visit_statement(s);
    scan.ok
}

pub(super) struct Plan {
    pub sites: HashMap<u32, (u8, u32)>,
    counts: [u32; 14],
}
impl Plan {
    pub fn new() -> Self {
        Self {
            sites: HashMap::new(),
            counts: [0; 14],
        }
    }
    fn site(&mut self, start: u32, kind: u8) {
        let ordinal = &mut self.counts[kind as usize];
        self.sites.insert(start, (kind, *ordinal));
        *ordinal += 1;
    }
}
impl<'a> Visit<'a> for Plan {
    fn visit_expression(&mut self, e: &Expression<'a>) {
        if let Some(kind) = expression_kind(e) {
            self.site(e.span().start, kind);
        } else {
            walk::walk_expression(self, e);
        }
    }
    fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
    fn visit_variable_declaration(&mut self, v: &VariableDeclaration<'a>) {
        if variable_island(v) {
            self.site(v.span.start, 12);
            return;
        }
        if v.declarations
            .iter()
            .all(|d| matches!(d.id, BindingPattern::BindingIdentifier(_)))
        {
            walk::walk_variable_declaration(self, v);
        }
    }
    fn visit_statement(&mut self, s: &Statement<'a>) {
        if let Some(kind) = statement_kind(s) {
            self.site(s.span().start, kind);
            return;
        }
        match s {
            Statement::ClassDeclaration(c) => self.site(c.span.start, 7),
            Statement::FunctionDeclaration(f) if f.generator || f.r#async => {
                self.site(f.span.start, 8)
            }
            _ => walk::walk_statement(self, s),
        }
    }
}

fn safe_arrow(f: &ArrowFunctionExpression<'_>) -> bool {
    struct Metadata(bool);
    impl<'a> Visit<'a> for Metadata {
        fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
        fn visit_expression(&mut self, e: &Expression<'a>) {
            if matches!(e, Expression::NewTarget(_) | Expression::Super(_)) {
                self.0 = false;
            }
            walk::walk_expression(self, e);
        }
    }
    let mut metadata = Metadata(true);
    metadata.visit_arrow_function_expression(f);
    metadata.0
}

// Instance initializers execute when a later construction occurs. oxc does not
// put an implicit constructor Function scope around those reference nodes.
// Class declarations also reuse one semantic symbol for the mutable outer
// name and the class's private immutable self-name; only the former is ours.
pub(super) struct Captures {
    fields: HashSet<oxc_syntax::symbol::SymbolId>,
    class_scopes: HashMap<oxc_syntax::symbol::SymbolId, oxc_syntax::scope::ScopeId>,
}
impl Captures {
    fn class_self(
        &self,
        symbol: oxc_syntax::symbol::SymbolId,
        scope: oxc_syntax::scope::ScopeId,
        scopes: &oxc_semantic::Scoping,
    ) -> bool {
        self.class_scopes
            .get(&symbol)
            .is_some_and(|&class| scopes.scope_ancestors(scope).any(|id| id == class))
    }
    pub fn captured(
        &self,
        symbol: oxc_syntax::symbol::SymbolId,
        scopes: &oxc_semantic::Scoping,
    ) -> bool {
        if self.fields.contains(&symbol) {
            return true;
        }
        let root = scopes.symbol_scope_id(symbol);
        let Some(&class) = self.class_scopes.get(&symbol) else {
            return scopes.get_resolved_references(symbol).any(|reference| {
                scopes
                    .scope_ancestors(reference.scope_id())
                    .take_while(|&id| id != root)
                    .any(|id| scopes.scope_flags(id).is_function())
            });
        };
        scopes.get_resolved_references(symbol).any(|reference| {
            let mut function = false;
            for scope in scopes
                .scope_ancestors(reference.scope_id())
                .take_while(|&id| id != root)
            {
                if scope == class {
                    return false;
                }
                function |= scopes.scope_flags(scope).is_function();
            }
            function
        })
    }
}

// One script walk and one shared result, not one scan/copy per factory.
pub(super) fn field_captures<'a>(
    program: &'a Program<'a>,
    scopes: &oxc_semantic::Scoping,
) -> Captures {
    struct Fields<'s> {
        scopes: &'s oxc_semantic::Scoping,
        delayed: usize,
        captures: Captures,
    }
    impl<'a> Visit<'a> for Fields<'_> {
        fn visit_class(&mut self, c: &Class<'a>) {
            if let (Some(symbol), Some(scope)) = (
                c.id.as_ref().and_then(|id| id.symbol_id.get()),
                c.scope_id.get(),
            ) {
                if self.scopes.symbol_scope_id(symbol) != scope {
                    self.captures.class_scopes.insert(symbol, scope);
                }
            }
            walk::walk_class(self, c);
        }
        fn visit_property_definition(&mut self, p: &PropertyDefinition<'a>) {
            self.visit_property_key(&p.key);
            if let Some(value) = &p.value {
                self.delayed += usize::from(!p.r#static);
                self.visit_expression(value);
                self.delayed -= usize::from(!p.r#static);
            }
        }
        fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
            if self.delayed != 0 {
                if let Some(reference) = id
                    .reference_id
                    .get()
                    .map(|id| self.scopes.get_reference(id))
                {
                    if let Some(symbol) = reference.symbol_id() {
                        if !self
                            .captures
                            .class_self(symbol, reference.scope_id(), self.scopes)
                        {
                            self.captures.fields.insert(symbol);
                        }
                    }
                }
            }
        }
    }
    let mut fields = Fields {
        scopes,
        delayed: 0,
        captures: Captures {
            fields: HashSet::new(),
            class_scopes: HashMap::new(),
        },
    };
    fields.visit_program(program);
    fields.captures
}
