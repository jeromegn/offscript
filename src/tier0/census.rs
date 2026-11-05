//! Diagnostic-only, exhaustive direct-body blockers. Nested functions own their
//! own rows; overlapping categories must never be added as disjoint savings.
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Default, Serialize)]
pub(super) struct Details {
    pub blockers: BTreeMap<&'static str, usize>,
    pub bindings: usize,
    pub captured_bindings: usize,
}
struct Scan {
    details: Details,
}
impl Scan {
    fn block(&mut self, reason: &'static str) {
        *self.details.blockers.entry(reason).or_default() += 1;
    }
}
impl<'a> Visit<'a> for Scan {
    fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
    fn visit_class(&mut self, _: &Class<'a>) {}
    fn visit_statement(&mut self, node: &Statement<'a>) {
        if super::islands::statement_kind(node).is_some() {
            if !super::islands::safe_statement(node) { self.block("native island completion/context"); }
            return;
        }
        match node {
            Statement::ClassDeclaration(c) if !super::islands::safe_class(c) => self.block("native island context"),
            Statement::TryStatement(_) => self.block("try/catch/finally"),
            Statement::ForInStatement(_) => self.block("for-in"),
            Statement::ForOfStatement(_) => self.block("for-of"),
            Statement::LabeledStatement(_) => self.block("labelled branch"),
            Statement::BreakStatement(s) if s.label.is_some() => self.block("labelled branch"),
            Statement::ContinueStatement(s) if s.label.is_some() => self.block("labelled branch"),
            Statement::WithStatement(_) => self.block("with"),
            _ => {}
        }
        walk::walk_statement(self, node);
    }
    fn visit_variable_declaration(&mut self, node: &VariableDeclaration<'a>) {
        if super::islands::variable_island(node) {
            if !super::islands::safe_variable(node) { self.block("native island context"); }
            return;
        }
        if !matches!(node.kind, VariableDeclarationKind::Var | VariableDeclarationKind::Let | VariableDeclarationKind::Const) { self.block("resource binding"); }
        else if node.declarations.iter().any(|d| !matches!(d.id, BindingPattern::BindingIdentifier(_))) {
            if super::pattern_island_safe(node) { return; }
            self.block("pattern context");
        }
        walk::walk_variable_declaration(self, node);
    }
    fn visit_expression(&mut self, node: &Expression<'a>) {
        if super::islands::expression_kind(node).is_some() {
            if !super::islands::safe(node) { self.block("native island context"); }
            return;
        }
        match node {
            Expression::FunctionExpression(f) if f.generator || f.r#async => self.block("suspending function creation"),
            Expression::ArrowFunctionExpression(f) if f.r#async => self.block("suspending function creation"),
            Expression::ClassExpression(_) => self.block("class"),
            Expression::RegExpLiteral(_) => self.block("regexp"),
            Expression::TemplateLiteral(_) | Expression::TaggedTemplateExpression(_) => self.block("template"),
            Expression::AwaitExpression(_) | Expression::YieldExpression(_) => self.block("suspension"),
            Expression::ChainExpression(_) => self.block("optional chain"),
            Expression::PrivateFieldExpression(_) => self.block("private property"),
            Expression::Super(_) => self.block("super"),
            Expression::NewTarget(_) | Expression::ImportMeta(_) => self.block("meta property"),
            Expression::BigIntLiteral(_) => self.block("bigint"),
            Expression::LogicalExpression(e) if e.operator.as_str() == "??" => self.block("nullish coalescing"),
            Expression::BinaryExpression(e) if super::binary_op(e.operator.as_str()).is_none() => self.block("binary operator"),
            Expression::UnaryExpression(e) if e.operator.as_str() == "delete" => self.block("delete"),
            Expression::AssignmentExpression(e) => {
                if e.left.as_simple_assignment_target().is_none() { self.block("destructuring"); }
                if e.operator.as_str() != "=" && e.operator.as_str().strip_suffix('=').and_then(super::binary_op).is_none() {
                    self.block("assignment operator");
                }
            }
            Expression::CallExpression(c) => {
                if c.arguments.len() > 255 { self.block("call arity"); }
            }
            Expression::NewExpression(c) if c.arguments.len() > 255 => self.block("call arity"),
            Expression::Identifier(id) if id.name == "eval" => self.block("eval"),
            _ => {}
        }
        walk::walk_expression(self, node);
    }
    fn visit_spread_element(&mut self, node: &SpreadElement<'a>) {
        self.block("spread");
        walk::walk_spread_element(self, node);
    }
    fn visit_object_property(&mut self, node: &ObjectProperty<'a>) {
        if node.method || node.kind != PropertyKind::Init { self.block("object method/accessor"); }
        walk::walk_object_property(self, node);
    }
}
fn bindings(details: &mut Details, scope: Option<oxc_syntax::scope::ScopeId>, scopes: &oxc_semantic::Scoping) {
    let Some(scope) = scope else { return };
    let bindings = scopes.get_bindings(scope);
    details.bindings = bindings.len();
    details.captured_bindings = bindings.values().filter(|&&symbol| {
        scopes.get_resolved_references(symbol).any(|reference| {
            scopes.scope_ancestors(reference.scope_id()).take_while(|&id| id != scope)
                .any(|id| scopes.scope_flags(id).is_function())
        })
    }).count();
}
fn params<'a>(scan: &mut Scan, params: &FormalParameters<'a>) {
    if params.rest.is_some() { scan.block("rest parameter"); }
    for param in &params.items {
        if param.initializer.is_some() { scan.block("parameter initializer"); }
        if !matches!(param.pattern, BindingPattern::BindingIdentifier(_)) { scan.block("destructured parameter"); }
        scan.visit_binding_pattern(&param.pattern);
        if let Some(initializer) = &param.initializer { scan.visit_expression(initializer); }
    }
}
pub(super) fn function<'a>(f: &Function<'a>, scopes: &oxc_semantic::Scoping) -> Details {
    let mut scan = Scan { details: Details::default() };
    if f.generator || f.r#async { scan.block("suspension"); }
    params(&mut scan, &f.params);
    if let Some(body) = &f.body { scan.visit_function_body(body); }
    bindings(&mut scan.details, f.scope_id.get(), scopes);
    scan.details
}
pub(super) fn arrow<'a>(f: &ArrowFunctionExpression<'a>, scopes: &oxc_semantic::Scoping) -> Details {
    let mut scan = Scan { details: Details::default() };
    if f.r#async { scan.block("suspension"); }
    params(&mut scan, &f.params);
    scan.visit_arrow_function_body(&f.body);
    bindings(&mut scan.details, f.scope_id.get(), scopes);
    scan.details
}
