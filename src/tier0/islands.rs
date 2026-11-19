//! Native expression boundaries. Ordinals count only maximal islands, never
//! nested functions; both parsers walk the same selected construct kinds.
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use std::collections::HashSet;
use foldhash::{HashMap, HashMapExt};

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
        .all(|d| d.init.as_ref().is_none_or(|e| safe(e)))
}

pub(super) fn expression_kind(e: &Expression<'_>) -> Option<u8> {
    Some(match e {
        Expression::RegExpLiteral(_) => 0,
        Expression::TaggedTemplateExpression(_) => 14,
        Expression::AssignmentExpression(a) if anonymous_class(&a.right) => 13,
        Expression::ClassExpression(_) => 1,
        Expression::ObjectExpression(o)
            if o.properties.iter().any(|p| match p {
                ObjectPropertyKind::SpreadProperty(_) => false,
                ObjectPropertyKind::ObjectProperty(p) => {
                    p.method || p.kind != PropertyKind::Init || anonymous_class(&p.value)
                }
            }) =>
        {
            2
        }
        Expression::FunctionExpression(f) if f.generator || f.r#async => 6,
        Expression::ArrowFunctionExpression(f) if f.r#async => 6,
        _ => return None,
    })
}

// Islands borrow the owner's lexical/constructor metadata, but may not
// suspend their caller or change dynamic name resolution. Ordinary nested functions have their own context.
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
                Expression::ImportMeta(_)
                    | Expression::AwaitExpression(_)
                    | Expression::YieldExpression(_)
            ) {
                self.0 = false;
            }
            walk::walk_expression(self, e);
        }
    }
    let mut scan = Safe(true);
    // Creating an async arrow does not suspend the caller; its lexical
    // constructor metadata uses the same bridge as an ordinary arrow.
    if let Expression::ArrowFunctionExpression(f) = expression {
        return safe_arrow(f);
    }
    scan.visit_expression(expression);
    scan.0
}

pub(super) fn statement_kind(_: &Statement<'_>) -> Option<u8> {
    // The bytecode emitter already handles for-in, including abrupt exits and
    // per-iteration lexical environments. Do not compile a whole native loop
    // merely because it would also fit the borrowed-frame island ABI.
    None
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
    pub receiver_reads: u32,
    pub direct: bool,
    pub sites: HashMap<u32, (u8, u32, u32)>,
    counts: [u32; 15],
    pub closures: bool,
    pub lexical: bool,
    pub patterns: bool,
    pub declarations: bool,
    facts: bool,
}
impl Plan {
    pub fn new() -> Self {
        Self {
            direct: false,
            receiver_reads: 0,
            sites: HashMap::new(),
            counts: [0; 15],
            closures: false, lexical: false, patterns: false,
            declarations: false, facts: true,
        }
    }
    fn site(&mut self, span: oxc_span::Span, kind: u8) {
        let ordinal = &mut self.counts[kind as usize];
        self.sites.insert(span.start, (kind, *ordinal, span.end));
        *ordinal += 1;
    }
}
impl<'a> Visit<'a> for Plan {
    fn visit_expression(&mut self, e: &Expression<'a>) {
        if self.facts && matches!(e, Expression::StaticMemberExpression(m) if matches!(m.object, Expression::ThisExpression(_))) {
            self.receiver_reads += 1;
        }
        if let Some(kind) = expression_kind(e) {
            self.site(e.span(), kind);
            if self.facts && kind != 14 { self.closures |= kind != 0; }
            if kind == 14 || self.direct && matches!(kind, 1 | 2 | 13) {
                let facts = self.facts;
                self.facts &= kind == 14;
                walk::walk_expression(self, e);
                self.facts = facts;
            }
        } else {
            walk::walk_expression(self, e);
        }
    }
    fn visit_class(&mut self, class: &Class<'a>) {
        self.closures |= self.facts;
        let facts = std::mem::replace(&mut self.facts, false);
        if let Some(heritage) = &class.heritage { self.visit_expression(&heritage.expression); }
        for element in &class.body.body {
            let key = match element {
                ClassElement::MethodDefinition(m) if m.computed => Some(&m.key),
                ClassElement::PropertyDefinition(p) if p.computed => Some(&p.key),
                _ => None,
            };
            if let Some(expression) = key.and_then(PropertyKey::as_expression) { self.visit_expression(expression); }
        }
        self.facts = facts;
    }
    fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) { self.closures |= self.facts; }
    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) { self.closures |= self.facts; }
    fn visit_catch_clause(&mut self, c: &CatchClause<'a>) {
        self.lexical |= self.facts && c.param.is_some();
        walk::walk_catch_clause(self, c);
    }
    fn visit_variable_declaration(&mut self, v: &VariableDeclaration<'a>) {
        let island = variable_island(v);
        if self.facts {
            self.declarations = true;
            if island { self.closures = true; }
            else {
                self.patterns |= v.declarations.iter().any(|d| !matches!(d.id, BindingPattern::BindingIdentifier(_)));
                self.lexical |= v.kind != VariableDeclarationKind::Var;
            }
        }
        if !self.direct && island { self.site(v.span, 12); return; }
        let facts = self.facts;
        self.facts &= !island;
        walk::walk_variable_declaration(self, v);
        self.facts = facts;
    }
    fn visit_statement(&mut self, s: &Statement<'a>) {
        if let Some(kind) = statement_kind(s) {
            self.site(s.span(), kind);
            if !safe_statement(s) { walk::walk_statement(self, s); }
            else { self.closures |= self.facts; }
            return;
        }
        match s {
            Statement::ClassDeclaration(c) => {
                self.closures |= self.facts;
                self.site(c.span, 7);
                if self.direct { self.visit_class(c); }
            },
            Statement::FunctionDeclaration(f) if f.generator || f.r#async => {
                self.closures |= self.facts;
                self.site(f.span, 8)
            }
            _ => walk::walk_statement(self, s),
        }
    }
}

fn safe_arrow(_: &ArrowFunctionExpression<'_>) -> bool {
    // Creation borrows the owner's native lexical context. The arrow's own
    // suspension/body is selected independently.
    true
}

// Instance initializers execute when a later construction occurs. oxc does not
// put an implicit constructor Function scope around those reference nodes.
// Class declarations also reuse one semantic symbol for the mutable outer
// name and the class's private immutable self-name; only the former is ours.
pub(super) type Captures = crate::function_catalog::FunctionCatalog;
