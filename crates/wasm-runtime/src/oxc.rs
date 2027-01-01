//! Direct oxc lowering. The caller checks the complete body before mutating the
//! translator; unsupported syntax can therefore use the legacy compiler safely.
//! Environment decisions belong to the engine catalog, not this AST adapter.
use crate::{VarType, WasmTranslator};
use oxc_ast::ast::*;
use oxc_span::GetSpan;
use oxc_syntax::operator::{
    AssignmentOperator as A, BinaryOperator as B, LogicalOperator as L, UnaryOperator as U,
    UpdateOperator,
};
use tarnik_ast::{InstructionsList, Signature, WasmType, WatFunction, WatInstruction as W};

#[path = "oxc_annex.rs"]
mod annex;
#[path = "oxc_chain.rs"]
mod chain;
#[path = "oxc_assign_pattern.rs"]
mod assign_pattern;
#[path = "oxc_data.rs"]
mod data;
#[path = "oxc_creations.rs"]
mod creations;

enum ClassBody<'a, 'b> {
    Fields(&'b Class<'a>, bool, &'b [(u32, i32)]),
    StaticBlock(&'b StaticBlock<'a>),
}

pub struct Function<'a, 'b> {
    pub params: &'b FormalParameters<'a>,
    pub body: Option<&'b FunctionBody<'a>>,
    pub expression: Option<&'b Expression<'a>>,
    pub arrow: bool,
    pub suspension: u8,
}

// Spread lowering contains opaque control flow. Keep it outside the canonical
// declaration arguments so the hoisting pass can still extract the binding.
fn initializer_contains_spread(expression: &Expression<'_>) -> bool {
    use oxc_ast_visit::{Visit, walk};
    struct Find(bool);
    impl<'a> Visit<'a> for Find {
        fn visit_spread_element(&mut self, _: &SpreadElement<'a>) { self.0 = true; }
        fn visit_expression(&mut self, expression: &Expression<'a>) {
            if !self.0 { walk::walk_expression(self, expression); }
        }
        fn visit_function(&mut self, _: &oxc_ast::ast::Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
    }
    let mut find = Find(false);
    find.visit_expression(expression);
    find.0
}

/// An unmapped (or zero-formal) function can keep the implicit binding in its own
/// activation. Only accept expression reads we lower, with no binding changes,
/// dynamic scope or nested code that could reach the binding independently.
pub fn local_actuals(statements: &[Statement<'_>], mapped: Option<&FormalParameters<'_>>) -> bool {
    use oxc_ast_visit::{Visit, walk};
    struct Proof<'a, 'b> { valid: bool, reads: bool, mapped: Option<&'b FormalParameters<'a>> }
    impl Proof<'_, '_> {
        fn formal(&self, name: &str) -> bool {
            self.mapped.is_some_and(|params| params.items.iter().any(|p|
                matches!(&p.pattern, BindingPattern::BindingIdentifier(id) if id.name == name)))
        }
    }
    impl<'a> Visit<'a> for Proof<'_, '_> {
        fn visit_statement(&mut self, s: &Statement<'a>) {
            if !self.valid { return; }
            if matches!(s, Statement::BlockStatement(_) | Statement::ReturnStatement(_)
                | Statement::VariableDeclaration(_) | Statement::ExpressionStatement(_)
                | Statement::IfStatement(_) | Statement::ForStatement(_)) {
                walk::walk_statement(self, s);
            } else { self.valid = false; }
        }
        fn visit_expression(&mut self, e: &Expression<'a>) {
            if !self.valid { return; }
            match e {
                Expression::Identifier(id) if id.name == "arguments" => self.reads = true,
                Expression::CallExpression(c) if matches!(c.callee.get_inner_expression(),
                    Expression::Identifier(id) if id.name == "arguments" || id.name == "eval") => self.valid = false,
                Expression::UnaryExpression(u) if matches!(u.operator, U::Delete | U::Typeof) => self.valid = false,
                Expression::Identifier(_) | Expression::ThisExpression(_) | Expression::NullLiteral(_)
                | Expression::NumericLiteral(_) | Expression::StringLiteral(_) | Expression::BooleanLiteral(_)
                | Expression::CallExpression(_) | Expression::BinaryExpression(_) | Expression::LogicalExpression(_)
                | Expression::ConditionalExpression(_) | Expression::ParenthesizedExpression(_)
                | Expression::ArrayExpression(_) | Expression::ComputedMemberExpression(_)
                | Expression::StaticMemberExpression(_) | Expression::AssignmentExpression(_)
                | Expression::UnaryExpression(_) | Expression::UpdateExpression(_) => walk::walk_expression(self, e),
                _ => self.valid = false,
            }
        }
        fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
            if id.name == "arguments" || self.formal(&id.name) { self.valid = false; }
        }
        fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
            // An occurrence outside an expression operand, e.g. an assignment target.
            if id.name == "arguments" || self.formal(&id.name) { self.valid = false; }
        }
    }
    let mut proof = Proof { valid: true, reads: false, mapped };
    for s in statements { proof.visit_statement(s); }
    proof.valid && proof.reads
}

pub fn actual_identifier(e: &Expression<'_>) -> bool {
    matches!(e.get_inner_expression(), Expression::Identifier(id) if id.name == "arguments")
}

/// A fresh rest array's own length before it can be observed or mutated.
/// Keep the ordinary parameter path if initializing any formal can run code.
pub fn returned_rest_length(params: &FormalParameters<'_>, statements: &[Statement<'_>]) -> Option<i32> {
    let BindingPattern::BindingIdentifier(rest) = &params.rest.as_ref()?.rest.argument else { return None };
    if params.items.iter().any(|p| p.initializer.is_some() || !matches!(p.pattern, BindingPattern::BindingIdentifier(_))) {
        return None;
    }
    let [Statement::ReturnStatement(ret)] = statements else { return None };
    let Expression::StaticMemberExpression(member) = ret.argument.as_ref()?.get_inner_expression() else { return None };
    (member.property.name == "length" && matches!(member.object.get_inner_expression(),
        Expression::Identifier(id) if id.name == rest.name)).then(|| params.items.len() as i32)
}

fn is_pure_pattern_literal(e: &Expression<'_>) -> bool {
    match e.get_inner_expression() {
        Expression::NumericLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::BigIntLiteral(_) => true,
        Expression::UnaryExpression(u) if u.operator == U::Void => matches!(
            u.argument.get_inner_expression(),
            Expression::NumericLiteral(_)
                | Expression::StringLiteral(_)
                | Expression::BooleanLiteral(_)
                | Expression::NullLiteral(_)
        ),
        _ => false,
    }
}

fn const_nonneg_i32(e: &Expression<'_>) -> Option<i32> {
    let Expression::NumericLiteral(n) = e.get_inner_expression() else {
        return None;
    };
    if !n.value.is_finite() || n.value < 0.0 || n.value > i32::MAX as f64 || n.value.fract() != 0.0 {
        return None;
    }
    Some(n.value as i32)
}

fn is_fast_array_pattern(p: &ArrayPattern<'_>) -> bool {
    if p.elements.len() > 32 {
        return false;
    }
    let elements_ok = p.elements.iter().all(|el| match el {
        None => true,
        Some(BindingPattern::BindingIdentifier(_)) => true,
        Some(BindingPattern::AssignmentPattern(ap)) => {
            matches!(ap.left, BindingPattern::BindingIdentifier(_))
                && is_pure_pattern_literal(&ap.right)
        }
        _ => false,
    });
    let rest_ok = p
        .rest
        .as_ref()
        .is_none_or(|r| matches!(r.argument, BindingPattern::BindingIdentifier(_)));
    elements_ok && rest_ok
}

enum ElidedRest<'a, 'b> {
    /// A single top-level `const/let/var [e0, e1, ...] = rest_id;` consumes the
    /// rest parameter, which is otherwise unused anywhere in the function.
    Destructure {
        start: i32,
        stmt_index: usize,
        kind: VarType,
        pattern: &'b ArrayPattern<'a>,
    },
    /// `rest_id` is never mutated, captured, or passed as a receiver; it is
    /// either unused or read only via `rest_id.length` / `rest_id[const_i]`.
    Indexed { name: &'a str, start: i32 },
}

fn rest_pattern_binds_name(p: &ArrayPattern<'_>, name: &str) -> bool {
    let in_el = p.elements.iter().any(|el| match el {
        Some(BindingPattern::BindingIdentifier(id)) => id.name == name,
        Some(BindingPattern::AssignmentPattern(ap)) => {
            matches!(&ap.left, BindingPattern::BindingIdentifier(id) if id.name == name)
        }
        _ => false,
    });
    let in_rest = p
        .rest
        .as_ref()
        .is_some_and(|r| matches!(&r.argument, BindingPattern::BindingIdentifier(id) if id.name == name));
    in_el || in_rest
}

fn rest_unused_outside(name: &str, statements: &[Statement<'_>], skip_index: usize) -> bool {
    use oxc_ast_visit::{Visit, walk};
    struct Check<'a> {
        name: &'a str,
        valid: bool,
        in_non_arrow_fn: bool,
    }
    impl<'a> Visit<'a> for Check<'_> {
        fn visit_with_statement(&mut self, _: &WithStatement<'a>) {
            self.valid = false;
        }
        fn visit_function(&mut self, f: &oxc_ast::ast::Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            if !self.valid {
                return;
            }
            let prev = std::mem::replace(&mut self.in_non_arrow_fn, true);
            walk::walk_function(self, f, flags);
            self.in_non_arrow_fn = prev;
        }
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            if !self.valid {
                return;
            }
            if matches!(call.callee.get_inner_expression(), Expression::Identifier(id) if id.name == "eval") {
                self.valid = false;
                return;
            }
            walk::walk_call_expression(self, call);
        }
        fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
            if id.name == self.name {
                self.valid = false;
            }
        }
        fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
            if id.name == self.name || (!self.in_non_arrow_fn && id.name == "arguments") {
                self.valid = false;
            }
        }
    }
    let mut check = Check {
        name,
        valid: true,
        in_non_arrow_fn: false,
    };
    for (idx, stmt) in statements.iter().enumerate() {
        if idx == skip_index {
            continue;
        }
        check.visit_statement(stmt);
        if !check.valid {
            return false;
        }
    }
    true
}

fn rest_only_indexed_or_unused(name: &str, start: i32, statements: &[Statement<'_>]) -> bool {
    use oxc_ast_visit::{Visit, walk};
    struct Check<'a> {
        name: &'a str,
        start: i32,
        valid: bool,
        in_nested: bool,
        in_non_arrow_fn: bool,
        in_target: bool,
    }
    impl Check<'_> {
        fn is_rest_member(&self, e: &Expression<'_>) -> bool {
            match e.get_inner_expression() {
                Expression::StaticMemberExpression(m) => {
                    matches!(m.object.get_inner_expression(), Expression::Identifier(id) if id.name == self.name)
                }
                Expression::ComputedMemberExpression(m) => {
                    matches!(m.object.get_inner_expression(), Expression::Identifier(id) if id.name == self.name)
                }
                _ => false,
            }
        }
    }
    impl<'a> Visit<'a> for Check<'_> {
        fn visit_with_statement(&mut self, _: &WithStatement<'a>) {
            self.valid = false;
        }
        fn visit_function(&mut self, f: &oxc_ast::ast::Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            if !self.valid {
                return;
            }
            let prev = std::mem::replace(&mut self.in_nested, true);
            let prev_fn = std::mem::replace(&mut self.in_non_arrow_fn, true);
            walk::walk_function(self, f, flags);
            self.in_non_arrow_fn = prev_fn;
            self.in_nested = prev;
        }
        fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
            if !self.valid {
                return;
            }
            let prev = std::mem::replace(&mut self.in_nested, true);
            walk::walk_arrow_function_expression(self, f);
            self.in_nested = prev;
        }
        fn visit_class(&mut self, c: &Class<'a>) {
            if !self.valid {
                return;
            }
            let prev = std::mem::replace(&mut self.in_nested, true);
            walk::walk_class(self, c);
            self.in_nested = prev;
        }
        fn visit_assignment_target(&mut self, target: &AssignmentTarget<'a>) {
            if !self.valid {
                return;
            }
            let prev = std::mem::replace(&mut self.in_target, true);
            walk::walk_assignment_target(self, target);
            self.in_target = prev;
        }
        fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
            if !self.valid {
                return;
            }
            let prev = std::mem::replace(&mut self.in_target, true);
            walk::walk_simple_assignment_target(self, target);
            self.in_target = prev;
        }
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            if !self.valid {
                return;
            }
            if matches!(call.callee.get_inner_expression(), Expression::Identifier(id) if id.name == "eval")
                || self.is_rest_member(&call.callee)
            {
                self.valid = false;
                return;
            }
            walk::walk_call_expression(self, call);
        }
        fn visit_tagged_template_expression(&mut self, expr: &TaggedTemplateExpression<'a>) {
            if !self.valid {
                return;
            }
            if self.is_rest_member(&expr.tag) {
                self.valid = false;
                return;
            }
            walk::walk_tagged_template_expression(self, expr);
        }
        fn visit_unary_expression(&mut self, expr: &UnaryExpression<'a>) {
            if !self.valid {
                return;
            }
            if expr.operator == U::Delete && self.is_rest_member(&expr.argument) {
                self.valid = false;
                return;
            }
            walk::walk_unary_expression(self, expr);
        }
        fn visit_expression(&mut self, e: &Expression<'a>) {
            if !self.valid {
                return;
            }
            if !self.in_nested && !self.in_target {
                match e {
                    Expression::StaticMemberExpression(m)
                        if !m.optional
                            && m.property.name == "length"
                            && matches!(m.object.get_inner_expression(), Expression::Identifier(id) if id.name == self.name) =>
                    {
                        return;
                    }
                    Expression::ComputedMemberExpression(m)
                        if !m.optional
                            && matches!(m.object.get_inner_expression(), Expression::Identifier(id) if id.name == self.name) =>
                    {
                        if const_nonneg_i32(&m.expression)
                            .and_then(|k| self.start.checked_add(k))
                            .is_none()
                        {
                            self.valid = false;
                        }
                        return;
                    }
                    _ => {}
                }
            }
            walk::walk_expression(self, e);
        }
        fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
            if id.name == self.name {
                self.valid = false;
            }
        }
        fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
            if id.name == self.name || (!self.in_non_arrow_fn && id.name == "arguments") {
                self.valid = false;
            }
        }
    }
    let mut check = Check {
        name,
        start,
        valid: true,
        in_nested: false,
        in_non_arrow_fn: false,
        in_target: false,
    };
    for stmt in statements {
        check.visit_statement(stmt);
        if !check.valid {
            return false;
        }
    }
    true
}

fn analyze_elided_rest<'a, 'b>(
    params: &'b FormalParameters<'a>,
    statements: &'b [Statement<'a>],
    has_rest_guard: bool,
) -> Option<ElidedRest<'a, 'b>> {
    let BindingPattern::BindingIdentifier(rest_id) = &params.rest.as_ref()?.rest.argument else {
        return None;
    };
    if rest_id.name == "arguments" {
        return None;
    }
    if params.items.iter().any(|p| {
        !matches!(&p.pattern, BindingPattern::BindingIdentifier(id) if id.name != rest_id.name && id.name != "arguments")
            || p.initializer
                .as_ref()
                .is_some_and(|e| !is_pure_pattern_literal(e))
    }) {
        return None;
    }
    let start = i32::try_from(params.items.len()).ok()?;
    if has_rest_guard {
        for (idx, stmt) in statements.iter().enumerate() {
            let Statement::VariableDeclaration(decl) = stmt else {
                continue;
            };
            if matches!(
                decl.kind,
                VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing
            ) || decl.declarations.len() != 1
            {
                continue;
            }
            let d = &decl.declarations[0];
            let Some(init) = d.init.as_ref() else {
                continue;
            };
            if !matches!(init.get_inner_expression(), Expression::Identifier(id) if id.name == rest_id.name) {
                continue;
            }
            let BindingPattern::ArrayPattern(pat) = &d.id else {
                continue;
            };
            if !is_fast_array_pattern(pat)
                || rest_pattern_binds_name(pat, rest_id.name.as_str())
                || rest_pattern_binds_name(pat, "arguments")
            {
                continue;
            }
            if start.checked_add(pat.elements.len() as i32).is_none() {
                continue;
            }
            if rest_unused_outside(rest_id.name.as_str(), statements, idx) {
                let kind = match decl.kind {
                    VariableDeclarationKind::Let => VarType::Let,
                    VariableDeclarationKind::Const => VarType::Const,
                    _ => VarType::Var,
                };
                return Some(ElidedRest::Destructure {
                    start,
                    stmt_index: idx,
                    kind,
                    pattern: pat,
                });
            }
        }
    }
    if rest_only_indexed_or_unused(rest_id.name.as_str(), start, statements) {
        return Some(ElidedRest::Indexed {
            name: rest_id.name.as_str(),
            start,
        });
    }
    None
}

/// The entire body reads one property of its implicit arguments binding.
pub fn returned_actual(statements: &[Statement<'_>]) -> Option<i32> {
    let [Statement::ReturnStatement(ret)] = statements else { return None };
    let (object, index) = match ret.argument.as_ref()?.get_inner_expression() {
        Expression::StaticMemberExpression(m) if m.property.name == "length" => (&m.object, -1),
        Expression::ComputedMemberExpression(m) => {
            let Expression::NumericLiteral(n) = m.expression.get_inner_expression() else { return None };
            if n.value < 0.0 || n.value > i32::MAX as f64 || n.value.fract() != 0.0 { return None; }
            (&m.object, n.value as i32)
        }
        _ => return None,
    };
    matches!(object.get_inner_expression(), Expression::Identifier(id) if id.name == "arguments").then_some(index)
}

/// The base still has to be evaluated. Only a fresh empty literal or the
/// active intrinsic Array with its immutable prototype can omit the chain.
pub fn slice_base<'a, 'b>(target: &'b Expression<'a>) -> Option<(&'b Expression<'a>, u8)> {
    let Expression::StaticMemberExpression(slice) = target.get_inner_expression() else { return None };
    if slice.optional || slice.property.name != "slice" { return None; }
    match slice.object.get_inner_expression() {
        Expression::StaticMemberExpression(proto) if !proto.optional && proto.property.name == "prototype" => Some((&proto.object, 2)),
        Expression::ArrayExpression(array) if array.elements.is_empty() => Some((&slice.object, 4)),
        _ => None,
    }
}

/// A sole use of the implicit binding as a call's arguments-list operand.
#[derive(Clone, Copy)]
pub enum ActualCall<'a, 'b> {
    Apply(&'b Expression<'a>, &'b Expression<'a>),
    Slice(&'b Expression<'a>, i32),
}

pub fn returned_actual_call<'a, 'b>(statements: &'b [Statement<'a>]) -> Option<ActualCall<'a, 'b>> {
    let [Statement::ReturnStatement(ret)] = statements else { return None };
    actual_call(ret.argument.as_ref()?)
}

fn actual_call<'a, 'b>(expression: &'b Expression<'a>) -> Option<ActualCall<'a, 'b>> {
    let Expression::CallExpression(call) = expression.get_inner_expression() else { return None };
    let Expression::StaticMemberExpression(method) = &call.callee else { return None };
    if method.optional || call.optional { return None; }
    fn operand(e: &Expression<'_>) -> bool {
        match e.get_inner_expression() {
            Expression::ThisExpression(_) | Expression::NumericLiteral(_)
            | Expression::StringLiteral(_) | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_) => true,
            Expression::Identifier(id) => id.name != "arguments",
            Expression::ArrayExpression(a) => a.elements.is_empty(),
            Expression::StaticMemberExpression(m) => !m.optional && operand(&m.object),
            _ => false,
        }
    }
    if !operand(&method.object) { return None; }
    let actuals = |a: &Argument<'_>| matches!(a.as_expression(), Some(Expression::Identifier(id)) if id.name == "arguments");
    match (method.property.name.as_str(), call.arguments.as_slice()) {
        ("apply", [receiver, args]) if actuals(args) && operand(receiver.as_expression()?) =>
            Some(ActualCall::Apply(&method.object, receiver.as_expression()?)),
        ("call", args) if matches!(&method.object, Expression::StaticMemberExpression(m) if m.property.name == "slice") => {
            let start = match args {
                [list] if actuals(list) => -1,
                [list, n] if actuals(list) => {
                    let Expression::NumericLiteral(n) = n.as_expression()? else { return None };
                    if n.value < 0.0 || n.value > i32::MAX as f64 || n.value.fract() != 0.0 { return None; }
                    n.value as i32
                }
                _ => return None,
            };
            Some(ActualCall::Slice(&method.object, start))
        }
        _ => None,
    }
}

pub fn supports_script(program: &Program<'_>) -> bool {
    program.body.iter().all(|s| match s {
        Statement::FunctionDeclaration(f) => ordinary_function(f),
        s => statement(s),
    })
}

pub fn supports(f: &Function<'_, '_>) -> bool {
    f.params
        .rest
        .as_ref()
        .is_none_or(|r| pattern(&r.rest.argument))
        && f.params
            .items
            .iter()
            .all(|p| pattern(&p.pattern) && p.initializer.as_ref().is_none_or(|e| expression(e)))
        && f.body.is_none_or(|b| {
            b.statements.iter().all(|s| match s {
                Statement::FunctionDeclaration(f) => ordinary_function(f),
                s => statement(s),
            })
        })
        && f.expression.is_none_or(expression)
}
/// Diagnostic-only walk: report rejected syntax without retaining
/// ASTs or doing any extra work on successful native compilations.
pub fn rejection(f: &Function<'_, '_>) -> &'static str {
    use oxc_ast_visit::{Visit, walk};
    struct Check(&'static str);
    impl<'a> Visit<'a> for Check {
        fn visit_function_body(&mut self, body: &FunctionBody<'a>) {
            for s in &body.statements {
                if let Statement::FunctionDeclaration(f) = s {
                    if ordinary_function(f) { continue; }
                }
                self.visit_statement(s);
            }
        }
        fn visit_statement(&mut self, s: &Statement<'a>) {
            if statement(s) { return; }
            {
                self.0 = match s {
                    Statement::FunctionDeclaration(_) => "block-function",
                    Statement::ClassDeclaration(_) => "class-declaration",
                    Statement::ForInStatement(_) => "for-in",
                    Statement::ForOfStatement(_) => "for-of",
                    Statement::DoWhileStatement(_) => "do-while",
                    Statement::SwitchStatement(_) => "switch",
                    Statement::BreakStatement(_) => "break",
                    Statement::ContinueStatement(_) => "continue",
                    Statement::LabeledStatement(_) => "label",
                    Statement::TryStatement(_) => "catch-pattern",
                    Statement::WithStatement(_) => "with",
                    _ => "statement",
                };
            }
            walk::walk_statement(self, s);
        }
        fn visit_expression(&mut self, e: &Expression<'a>) {
            // Super is accepted by its reference/call parent, never on its own.
            if matches!(e, Expression::Super(_)) || expression(e) { return; }
            {
                self.0 = match e {
                    Expression::BigIntLiteral(_) => "bigint",
                    Expression::AssignmentExpression(_) => "assignment",
                    Expression::UpdateExpression(_) => "update",
                    Expression::UnaryExpression(_) => "delete",
                    Expression::CallExpression(_) => "call",
                    Expression::ChainExpression(_) => "optional-chain",
                    Expression::TaggedTemplateExpression(_) => "tagged-template",
                    Expression::ClassExpression(_) => "class-expression",
                    _ => "expression",
                };
            }
            walk::walk_expression(self, e);
        }
    }
    let mut check = Check("parameters");
    check.visit_formal_parameters(f.params);
    if let Some(b) = f.body { check.visit_function_body(b); }
    if let Some(e) = f.expression { check.visit_expression(e); }
    check.0
}
fn pattern(p: &BindingPattern<'_>) -> bool {
    match p {
        BindingPattern::BindingIdentifier(_) => true,
        BindingPattern::AssignmentPattern(p) => pattern(&p.left) && expression(&p.right),
        BindingPattern::ObjectPattern(p) => {
            p.properties.iter().all(|p| {
                (if p.computed {
                    p.key.as_expression().is_some_and(expression)
                } else {
                    matches!(
                        p.key,
                        PropertyKey::StaticIdentifier(_) | PropertyKey::StringLiteral(_)
                    ) || p.key.as_expression().is_some_and(expression)
                }) && pattern(&p.value)
            }) && p.rest.as_ref().is_none_or(|r| pattern(&r.argument))
        }
        BindingPattern::ArrayPattern(p) => {
            p.elements.iter().all(|p| p.as_ref().is_none_or(pattern))
                && p.rest.as_ref().is_none_or(|r| pattern(&r.argument))
        }
    }
}
fn bound_names<'a, 'b>(p: &'b BindingPattern<'a>, out: &mut Vec<&'b BindingIdentifier<'a>>) {
    match p {
        BindingPattern::BindingIdentifier(id) => out.push(id),
        BindingPattern::AssignmentPattern(p) => bound_names(&p.left, out),
        BindingPattern::ObjectPattern(p) => {
            for p in &p.properties {
                bound_names(&p.value, out);
            }
            if let Some(r) = &p.rest {
                bound_names(&r.argument, out);
            }
        }
        BindingPattern::ArrayPattern(p) => {
            for p in p.elements.iter().flatten() {
                bound_names(p, out);
            }
            if let Some(r) = &p.rest {
                bound_names(&r.argument, out);
            }
        }
    }
}
fn parameter_expressions(p: &BindingPattern<'_>) -> bool {
    match p {
        BindingPattern::BindingIdentifier(_) => false,
        BindingPattern::AssignmentPattern(_) => true,
        BindingPattern::ObjectPattern(p) => {
            p.properties
                .iter()
                .any(|p| p.computed || parameter_expressions(&p.value))
                || p.rest
                    .as_ref()
                    .is_some_and(|r| parameter_expressions(&r.argument))
        }
        BindingPattern::ArrayPattern(p) => {
            p.elements.iter().flatten().any(parameter_expressions)
                || p.rest
                    .as_ref()
                    .is_some_and(|r| parameter_expressions(&r.argument))
        }
    }
}
fn simple_parameters(p: &FormalParameters<'_>) -> bool {
    p.rest.is_none()
        && p.items.iter().all(|p| {
            p.initializer.is_none() && matches!(p.pattern, BindingPattern::BindingIdentifier(_))
        })
}
pub(crate) fn ordinary_function(f: &oxc_ast::ast::Function<'_>) -> bool {
    f.body.as_ref().is_some_and(|body| {
        supports(&Function {
            params: &f.params,
            body: Some(body),
            expression: None,
            arrow: false,
            suspension: u8::from(f.generator) | (u8::from(f.r#async) << 1),
        })
    })
}
pub(crate) fn arrow_function<'a, 'b>(f: &'b ArrowFunctionExpression<'a>) -> Function<'a, 'b> {
    Function {
        params: &f.params,
        body: match &f.body {
            ArrowFunctionBody::FunctionBody(b) => Some(b),
            _ => None,
        },
        expression: f.body.as_expression(),
        arrow: true,
        suspension: u8::from(f.r#async) << 1,
    }
}
pub(crate) fn statement(s: &Statement<'_>) -> bool {
    match s {
        Statement::EmptyStatement(_) | Statement::DebuggerStatement(_) => true,
        Statement::FunctionDeclaration(f) => ordinary_function(f),
        Statement::ExpressionStatement(s) => expression(&s.expression),
        Statement::ReturnStatement(s) => s.argument.as_ref().is_none_or(expression),
        Statement::ThrowStatement(s) => expression(&s.argument),
        Statement::BlockStatement(s) => s.body.iter().all(statement),
        Statement::IfStatement(s) => {
            expression(&s.test)
                && statement(&s.consequent)
                && s.alternate.as_ref().is_none_or(statement)
        }
        Statement::WhileStatement(s) => expression(&s.test) && statement(&s.body),
        Statement::WithStatement(s) => expression(&s.object) && statement(&s.body),
        Statement::DoWhileStatement(s) => expression(&s.test) && statement(&s.body),
        Statement::SwitchStatement(s) => expression(&s.discriminant) && s.cases.iter()
            .all(|c| c.test.as_ref().is_none_or(expression) && c.consequent.iter().all(statement)),
        Statement::BreakStatement(_) | Statement::ContinueStatement(_) => true,
        Statement::LabeledStatement(s) => statement(&s.body),
        Statement::ForInStatement(s) => for_in(s),
        Statement::ForOfStatement(s) => {
            (match &s.left {
                ForStatementLeft::VariableDeclaration(v) => v.declarations.len() == 1 && (variable(v)
                    || (matches!(v.kind, VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing)
                        && matches!(v.declarations[0].id, BindingPattern::BindingIdentifier(_)))),
                left => left.as_assignment_target().is_some_and(assign_pattern::supports),
            }) && expression(&s.right) && statement(&s.body)
        },
        Statement::ForStatement(s) => {
            s.init.as_ref().is_none_or(|i| match i {
                ForStatementInit::VariableDeclaration(v) => variable(v) || resource_head(v),
                i => i.as_expression().is_some_and(expression),
            }) && s.test.as_ref().is_none_or(expression)
                && s.update.as_ref().is_none_or(expression)
                && statement(&s.body)
        }
        Statement::TryStatement(s) => {
            s.block.body.iter().all(statement)
                && s.handler.as_ref().is_none_or(|c| {
                    c.param.as_ref().is_none_or(|p| pattern(&p.pattern))
                        && c.body.body.iter().all(statement)
                })
                && s.finalizer.as_ref().is_none_or(|b| b.body.iter().all(statement))
        }
        Statement::ClassDeclaration(c) => crate::oxc_classes::supports(c),
        Statement::VariableDeclaration(s) => variable(s) || resource_head(s),
        // Annex B block declarations, abrupt loop targets and suspension
        // still need their own lowering plans.
        _ => false,
    }
}
pub(crate) fn for_in(s: &ForInStatement<'_>) -> bool {
    let left = match &s.left {
        ForStatementLeft::VariableDeclaration(v) => v.declarations.len() == 1 && variable(v),
        left => left.as_assignment_target().is_some_and(assign_pattern::supports),
    };
    left && expression(&s.right) && statement(&s.body)
}

fn resource_head(v: &VariableDeclaration<'_>) -> bool {
    matches!(v.kind, VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing)
        && v.declarations.iter().all(|d| matches!(d.id, BindingPattern::BindingIdentifier(_)) && d.init.as_ref().is_some_and(expression))
}
fn variable(s: &VariableDeclaration<'_>) -> bool {
    matches!(
        s.kind,
        VariableDeclarationKind::Var
            | VariableDeclarationKind::Let
            | VariableDeclarationKind::Const
    ) && s
        .declarations
        .iter()
        .all(|d| pattern(&d.id) && d.init.as_ref().is_none_or(expression))
}
fn assignment(op: A) -> Option<&'static str> {
    Some(match op {
        A::Addition => "$add",
        A::Subtraction => "$sub",
        A::Multiplication => "$mul",
        A::Division => "$div",
        A::Remainder => "$mod_op",
        A::Exponential => "$exp",
        A::BitwiseAnd => "$fs_bit_and",
        A::BitwiseOR => "$fs_bit_or",
        A::BitwiseXOR => "$fs_bit_xor",
        A::ShiftLeft => "$fs_bit_shl",
        A::ShiftRight => "$fs_bit_shr",
        A::ShiftRightZeroFill => "$fs_bit_ushr",
        _ => return None,
    })
}
enum Target<'a, 'b> {
    Identifier(&'b str),
    Named(&'b Expression<'a>, &'b str),
    Computed(&'b Expression<'a>, &'b Expression<'a>),
    Private(&'b Expression<'a>, &'b str),
}
fn primitive_key(e: &Expression<'_>) -> bool {
    matches!(
        e.get_inner_expression(),
        Expression::NumericLiteral(_)
            | Expression::StringLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
    )
}

/// Use the same property sites for `value["name"]` and `value.name`.
/// Only fold effect-free strings. Keep potential numeric indices on the
/// element path, including the canonical numeric names used by typed arrays.
/// Offset zero is reserved and lone surrogates have no UTF-8 name.
pub fn constant_key<'b>(key: &'b Expression<'_>) -> Option<&'b str> {
    let name = match key.get_inner_expression() {
        Expression::StringLiteral(s) => s.value.as_str(),
        Expression::TemplateLiteral(t) if t.expressions.is_empty() => t.quasis.first()?.value.cooked.as_ref()?.as_str(),
        _ => None,
    }?;
    match name.as_bytes().first()? {
        b'0'..=b'9' | b'-' => None,
        _ if matches!(name, "Infinity" | "NaN") => None,
        _ => Some(name),
    }
}

/// The object and name of a member expression whose key is known here.
fn named_member<'a, 'b>(e: &'b Expression<'a>) -> Option<(&'b Expression<'a>, &'b str)> {
    match e {
        Expression::StaticMemberExpression(m) => Some((&m.object, m.property.name.as_str())),
        Expression::ComputedMemberExpression(m) => Some((&m.object, constant_key(&m.expression)?)),
        _ => None,
    }
}
macro_rules! target {
    ($target:expr, $kind:ident) => {
        match $target {
            $kind::AssignmentTargetIdentifier(id) => Some(Target::Identifier(id.name.as_str())),
            $kind::PrivateFieldExpression(e) if !e.optional && expression(&e.object) => {
                Some(Target::Private(&e.object, e.field.name.as_str()))
            }
            $kind::StaticMemberExpression(e) if !e.optional && member_base(&e.object) => {
                Some(Target::Named(&e.object, e.property.name.as_str()))
            }
            $kind::ComputedMemberExpression(e)
                if !e.optional && member_base(&e.object) && expression(&e.expression) =>
            {
                Some(match constant_key(&e.expression) {
                    Some(name) => Target::Named(&e.object, name),
                    None => Target::Computed(&e.object, &e.expression),
                })
            }
            _ => None,
        }
    };
}
fn assignment_target<'a, 'b>(target: &'b AssignmentTarget<'a>) -> Option<Target<'a, 'b>> {
    target!(target, AssignmentTarget)
}
/// The name an assignment to `target` gives an anonymous function
/// (NamedEvaluation): the target must be a bare identifier reference.
/// oxc drops the parentheses of `(x) = function () {}`, whose
/// IsIdentifierRef is false, but the enclosing assignment or default, which
/// starts at `start`, still begins at the parenthesis.
pub fn inferred_target_name<'b>(target: &'b AssignmentTarget<'_>, start: u32) -> Option<&'b str> {
    match target {
        AssignmentTarget::AssignmentTargetIdentifier(id) if id.span.start == start => Some(id.name.as_str()),
        _ => None,
    }
}
fn call_supported(call: &CallExpression<'_>) -> bool {
    !call.optional
        && (matches!(call.callee, Expression::Super(_)) || expression(&call.callee))
        && call.arguments.iter().all(argument)
}
fn argument(a: &Argument<'_>) -> bool {
    match a { Argument::SpreadElement(a) => expression(&a.argument), a => a.as_expression().is_some_and(expression) }
}
fn update_target<'a, 'b>(target: &'b SimpleAssignmentTarget<'a>) -> Option<Target<'a, 'b>> {
    target!(target, SimpleAssignmentTarget)
}
fn object_property(p: &ObjectPropertyKind<'_>) -> bool {
    match p {
        ObjectPropertyKind::SpreadProperty(p) => expression(&p.argument),
        ObjectPropertyKind::ObjectProperty(p) => {
            let key = if p.computed {
                p.key.as_expression().is_some_and(expression)
            } else {
                matches!(
                    p.key,
                    PropertyKey::StaticIdentifier(_) | PropertyKey::StringLiteral(_)
                ) || p.key.as_expression().is_some_and(expression)
            };
            key && expression(&p.value)
        }
    }
}
fn deletable(e: &Expression<'_>) -> bool {
    match e.get_inner_expression() {
        Expression::Identifier(_) => true,
        Expression::StaticMemberExpression(e) => !e.optional && member_base(&e.object),
        Expression::ComputedMemberExpression(e) => !e.optional && member_base(&e.object) && expression(&e.expression),
        // Optional chains still need the chain's own reference plan.
        Expression::ChainExpression(c) => chain::supports(c),
        Expression::PrivateFieldExpression(_) => false,
        e => expression(e),
    }
}
fn member_base(e: &Expression<'_>) -> bool {
    matches!(e, Expression::Super(_)) || expression(e)
}
pub(crate) fn expression(e: &Expression<'_>) -> bool {
    match e {
        Expression::NumericLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::Identifier(_)
        | Expression::ThisExpression(_)
        | Expression::NewTarget(_)
        | Expression::RegExpLiteral(_) => true,
        Expression::ArrayExpression(a) => a.elements.iter().all(|e| match e {
            ArrayExpressionElement::Elision(_) => true,
            ArrayExpressionElement::SpreadElement(e) => expression(&e.argument),
            e => e.as_expression().is_some_and(expression),
        }),
        Expression::ChainExpression(c) => chain::supports(c),
        Expression::ClassExpression(c) => crate::oxc_classes::supports(c),
        Expression::ObjectExpression(o) => o.properties.iter().all(object_property),
        Expression::TemplateLiteral(t) => {
            t.quasis.len() + t.expressions.len() <= u16::MAX as usize
                && t.quasis.iter().all(|q| q.value.cooked.is_some())
                && t.expressions.iter().all(expression)
        }
        Expression::TaggedTemplateExpression(t) => {
            expression(&t.tag) && t.quasi.quasis.len() <= i32::MAX as usize
                && t.quasi.expressions.iter().all(expression)
        }
        Expression::FunctionExpression(f) => ordinary_function(f),
        Expression::ArrowFunctionExpression(f) => supports(&arrow_function(f)),
        Expression::ParenthesizedExpression(e) => expression(&e.expression),
        Expression::BinaryExpression(e) => {
            binary(e.operator).is_some() && expression(&e.left) && expression(&e.right)
        }
        Expression::LogicalExpression(e) => expression(&e.left) && expression(&e.right),
        Expression::ConditionalExpression(e) => {
            expression(&e.test) && expression(&e.consequent) && expression(&e.alternate)
        }
        Expression::SequenceExpression(e) => e.expressions.iter().all(expression),
        Expression::UnaryExpression(e) => {
            if e.operator == U::Delete { deletable(&e.argument) } else { expression(&e.argument) }
        },
        Expression::PrivateFieldExpression(e) => !e.optional && expression(&e.object),
        Expression::PrivateInExpression(e) => expression(&e.right),
        Expression::YieldExpression(e) => e.argument.as_ref().is_none_or(expression),
        Expression::AwaitExpression(e) => expression(&e.argument),
        Expression::StaticMemberExpression(e) => !e.optional && member_base(&e.object),
        Expression::ComputedMemberExpression(e) => {
            !e.optional && member_base(&e.object) && expression(&e.expression)
        }
        // Wide calls stream directly into one JSArgs; ordinary calls retain
        // their compact scalar and fixed-array paths.
        Expression::ImportMeta(_) => true,
        Expression::ImportExpression(e) => e.phase != Some(ImportPhase::Defer) && expression(&e.source) && e.options.as_ref().is_none_or(expression),
        Expression::NewExpression(e) => {
            expression(&e.callee)
                && e.arguments.iter().all(argument)
        }
        Expression::CallExpression(e) => call_supported(e),
        Expression::UpdateExpression(e) => update_target(&e.argument).is_some()
            || matches!(&e.argument, SimpleAssignmentTarget::CallExpression(call) if call_supported(call)),
        Expression::AssignmentExpression(e) => {
            (e.operator.is_assign() || e.operator.is_logical() || assignment(e.operator).is_some())
                && (assignment_target(&e.left).is_some()
                    || matches!(&e.left, AssignmentTarget::CallExpression(call) if call_supported(call))
                    || (e.operator.is_assign() && assign_pattern::supports(&e.left)))
                && expression(&e.right)
        }
        _ => false,
    }
}
/// Borrowed-frame expressions cannot own native children or suspension state.
/// This guard runs before any translator mutation.
pub(crate) fn simple_island_expression(e: &Expression<'_>) -> bool {
    use oxc_ast_visit::{Visit, walk};
    struct Check(bool);
    impl<'a> Visit<'a> for Check {
        fn visit_function(&mut self, _: &oxc_ast::ast::Function<'a>, _: oxc_syntax::scope::ScopeFlags) { self.0 = false; }
        fn visit_expression(&mut self, e: &Expression<'a>) {
            if matches!(e, Expression::FunctionExpression(_) | Expression::ArrowFunctionExpression(_)
                | Expression::ClassExpression(_) | Expression::TaggedTemplateExpression(_) | Expression::YieldExpression(_)
                | Expression::AwaitExpression(_) | Expression::Super(_)
                | Expression::PrivateFieldExpression(_) | Expression::PrivateInExpression(_)) {
                self.0 = false;
            } else { walk::walk_expression(self, e); }
        }
    }
    let mut check = Check(true);
    check.visit_expression(e);
    check.0 && expression(e)
}

fn function_facts(f: &Function<'_, '_>) -> (bool, bool) {
    use oxc_ast_visit::{Visit, walk};
    struct Eval(bool, bool);
    impl<'a> Visit<'a> for Eval {
        fn visit_function_body(&mut self, body: &FunctionBody<'a>) {
            // Ordinary hoisted declarations never require an Annex B plan.
            // Child function bodies cannot supply facts for their creator.
            for s in &body.statements {
                if !matches!(annex::unlabel(s), Statement::FunctionDeclaration(_)) { self.visit_statement(s); }
            }
        }
        fn visit_statement(&mut self, s: &Statement<'a>) {
            self.1 |= matches!(s, Statement::FunctionDeclaration(_));
            walk::walk_statement(self, s);
        }
        fn visit_function(&mut self, _: &oxc_ast::ast::Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
        fn visit_class(&mut self, _: &Class<'a>) {}
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            self.0 |= !call.optional && matches!(call.callee.get_inner_expression(), Expression::Identifier(id) if id.name == "eval");
            walk::walk_call_expression(self, call);
        }
    }
    let mut eval = Eval(false, false);
    eval.visit_formal_parameters(f.params);
    if let Some(body) = f.body { eval.visit_function_body(body); }
    if let Some(e) = f.expression { eval.visit_expression(e); }
    (eval.0, eval.1)
}

fn has_direct_eval(f: &Function<'_, '_>) -> bool { function_facts(f).0 }

/// Whether `f` holds a direct eval of its own: in its parameters or body,
/// including classes there (computed keys and heritage evaluate in `f`'s
/// environment; their initializers are counted too, conservatively), but not
/// in nested functions, which make their own check.
fn own_direct_eval(f: &Function<'_, '_>) -> bool {
    use oxc_ast_visit::{Visit, walk};
    struct Eval(bool);
    impl<'a> Visit<'a> for Eval {
        fn visit_function(&mut self, _: &oxc_ast::ast::Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            self.0 |= matches!(call.callee.without_parentheses().get_inner_expression(), Expression::Identifier(id) if id.name == "eval");
            if !self.0 { walk::walk_call_expression(self, call); }
        }
    }
    let mut eval = Eval(false);
    eval.visit_formal_parameters(f.params);
    if let Some(body) = f.body { eval.visit_function_body(body); }
    if let Some(expression) = f.expression { eval.visit_expression(expression); }
    eval.0
}

/// Whether a direct eval in a class field initializer or static block that
/// `class_body` evaluates (the class is walked whole, conservatively). Such
/// an eval declares its vars in that initializer's own environment.
fn class_body_direct_eval(class_body: &ClassBody<'_, '_>) -> bool {
    use oxc_ast_visit::{Visit, walk};
    struct Eval(bool);
    impl<'a> Visit<'a> for Eval {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            self.0 |= matches!(call.callee.without_parentheses().get_inner_expression(), Expression::Identifier(id) if id.name == "eval");
            if !self.0 { walk::walk_call_expression(self, call); }
        }
    }
    let mut eval = Eval(false);
    match class_body {
        ClassBody::Fields(class, ..) => eval.visit_class(class),
        ClassBody::StaticBlock(block) => eval.visit_static_block(block),
    }
    eval.0
}

fn body_lexical_arguments(body: Option<&FunctionBody<'_>>) -> bool {
    use oxc_ast_visit::Visit;
    struct Binding(bool);
    impl<'a> Visit<'a> for Binding {
        fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) { self.0 |= id.name == "arguments"; }
        fn visit_expression(&mut self, _: &Expression<'a>) {}
    }
    let mut binding = Binding(false);
    if let Some(body) = body {
        for statement in &body.statements {
            if let Statement::VariableDeclaration(v) = statement {
                if v.kind != VariableDeclarationKind::Var {
                    for declaration in &v.declarations { binding.visit_binding_pattern(&declaration.id); }
                }
            }
        }
    }
    binding.0
}

// Leaf bodies have no child functions or eval. An arguments reference can
// therefore be classified without constructing scopes: parameters shadow the
// implicit binding, and a body lexical binding needs the object only when a
// parameter initializer actually reads the outer arguments binding.
fn leaf_own_arguments(f: &oxc_ast::ast::Function<'_>, referenced: bool) -> bool {
    use oxc_ast_visit::Visit;
    if !referenced { return false; }
    struct Binding(bool);
    impl<'a> Visit<'a> for Binding {
        fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) { self.0 |= id.name == "arguments"; }
    }
    let mut binding = Binding(false);
    for param in &f.params.items { binding.visit_binding_pattern(&param.pattern); }
    if let Some(rest) = &f.params.rest { binding.visit_binding_pattern(&rest.rest.argument); }
    if binding.0 { return false; }
    if !body_lexical_arguments(f.body.as_deref()) { return true; }
    struct Reference(bool);
    impl<'a> Visit<'a> for Reference {
        fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) { self.0 |= id.name == "arguments"; }
    }
    let mut reference = Reference(false);
    reference.visit_formal_parameters(&f.params);
    reference.0
}

/// Native leaf creations need no retained child plan or compatibility body.
pub(crate) fn leaf_function(f: &oxc_ast::ast::Function<'_>) -> bool {
    use oxc_ast_visit::{Visit, walk};
    struct Children(bool);
    impl<'a> Visit<'a> for Children {
        fn visit_function(&mut self, _: &oxc_ast::ast::Function<'a>, _: oxc_syntax::scope::ScopeFlags) { self.0 = true; }
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) { self.0 = true; }
        fn visit_class(&mut self, _: &Class<'a>) { self.0 = true; }
        // Borrowed legacy creations do not own the catalog's template offsets.
        fn visit_tagged_template_expression(&mut self, _: &TaggedTemplateExpression<'a>) { self.0 = true; }
    }
    let mut children = Children(false);
    walk::walk_function(&mut children, f, oxc_syntax::scope::ScopeFlags::empty());
    !children.0 && ordinary_function(f) && !has_direct_eval(&Function { params: &f.params, body: f.body.as_deref(), expression: None, arrow: false, suspension: 0 })
}

pub(crate) fn leaf_arrow(f: &ArrowFunctionExpression<'_>) -> bool {
    use oxc_ast_visit::{Visit, walk};
    struct Children(bool);
    impl<'a> Visit<'a> for Children {
        fn visit_function(&mut self, _: &oxc_ast::ast::Function<'a>, _: oxc_syntax::scope::ScopeFlags) { self.0 = true; }
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) { self.0 = true; }
        fn visit_class(&mut self, _: &Class<'a>) { self.0 = true; }
        fn visit_tagged_template_expression(&mut self, _: &TaggedTemplateExpression<'a>) { self.0 = true; }
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            if matches!(call.callee, Expression::Super(_)) { self.0 = true; }
            else { walk::walk_call_expression(self, call); }
        }
    }
    let mut children = Children(false);
    walk::walk_arrow_function_expression(&mut children, f);
    !children.0 && supports(&arrow_function(f)) && !has_direct_eval(&arrow_function(f))
}

/// A tuple field has a known primitive representation. Keep arithmetic on
/// fields in f64 until the enclosing JS expression needs its tagged result.
/// Arguments, optional calls and user bindings take the usual lowering.
fn prelude_arithmetic(expr: &Expression<'_>, lookup: fn(&str) -> Option<crate::PreludeCall>,
    code: &mut InstructionsList) -> Option<bool> {
    match expr.get_inner_expression() {
        Expression::CallExpression(call) if !call.optional && call.arguments.is_empty() => {
            let Expression::Identifier(id) = call.callee.get_inner_expression() else { return None };
            if !id.name.contains('$') { return None; }
            let field = lookup(id.name.as_str())?;
            if !field.direct_field || (!field.numeric_result && !field.bool_field) { return None; }
            code.push(W::call(field.target));
            if field.i32_result || field.bool_field { code.push(W::F64ConvertI32S); }
            Some(true)
        }
        Expression::NumericLiteral(n) => {
            code.push(W::F64Const(n.value));
            Some(false)
        }
        Expression::BinaryExpression(b) => {
            let op = match b.operator {
                B::Addition => W::F64Add, B::Subtraction => W::F64Sub,
                B::Multiplication => W::F64Mul, B::Division => W::F64Div, _ => return None,
            };
            let left = prelude_arithmetic(&b.left, lookup, code)?;
            let right = prelude_arithmetic(&b.right, lookup, code)?;
            code.push(op);
            Some(left || right)
        }
        _ => None,
    }
}

/// ECMAScript ToInt32.
fn to_int32(value: f64) -> i32 {
    // The remainder is exact and below 2^32 in magnitude; NaN casts to 0.
    (value.trunc() % 4_294_967_296.0) as i64 as i32
}

/// The value of an expression of number literals and the identifiers `value`
/// knows. Only operators that are exact on IEEE doubles: evaluating it can
/// have no effect but an identifier's TDZ check. `nodes` bounds the walk.
pub fn numeric_constant(
    e: &Expression<'_>,
    nodes: &mut u32,
    value: &dyn Fn(&IdentifierReference<'_>) -> Option<f64>,
) -> Option<f64> {
    *nodes = nodes.checked_sub(1)?;
    Some(match e.get_inner_expression() {
        Expression::NumericLiteral(n) => n.value,
        Expression::Identifier(id) => value(id)?,
        Expression::UnaryExpression(e) => {
            if !matches!(e.operator, U::UnaryNegation | U::UnaryPlus | U::BitwiseNot) {
                return None;
            }
            let n = numeric_constant(&e.argument, nodes, value)?;
            match e.operator {
                U::UnaryNegation => -n,
                U::UnaryPlus => n,
                _ => f64::from(!to_int32(n)),
            }
        }
        Expression::BinaryExpression(e) => {
            if !matches!(e.operator, B::Addition | B::Subtraction
                | B::BitwiseAnd | B::BitwiseOR | B::BitwiseXOR | B::ShiftLeft | B::ShiftRight | B::ShiftRightZeroFill) {
                return None;
            }
            // The right side first: a long chain leans left, and one that is
            // not constant usually shows it here.
            let right = numeric_constant(&e.right, nodes, value)?;
            let left = numeric_constant(&e.left, nodes, value)?;
            let (a, b) = (to_int32(left), to_int32(right));
            let count = b as u32 & 31;
            match e.operator {
                B::Addition => left + right,
                B::Subtraction => left - right,
                B::BitwiseAnd => f64::from(a & b),
                B::BitwiseOR => f64::from(a | b),
                B::BitwiseXOR => f64::from(a ^ b),
                B::ShiftLeft => f64::from(a << count),
                B::ShiftRight => f64::from(a >> count),
                B::ShiftRightZeroFill => f64::from(a as u32 >> count),
                _ => unreachable!(),
            }
        }
        _ => return None,
    })
}

type ModuleNumbers = std::collections::HashMap<oxc_syntax::reference::ReferenceId, (u32, f64)>;

/// The identifiers of a `numeric_constant` whose TDZ check can fail when it is
/// reached, in evaluation order. A module's top level runs its declarations in
/// order and numeric initializers cannot throw, so an identifier declared
/// before one already read is initialized.
fn checked_reads<'a, 'b>(e: &'b Expression<'a>, numbers: &ModuleNumbers, reads: &mut Vec<(u32, &'b Expression<'a>)>) {
    match e.get_inner_expression() {
        inner @ Expression::Identifier(id) => {
            let order = id.reference_id.get().and_then(|id| numbers.get(&id)).map(|&(order, _)| order);
            if let Some(order) = order {
                if reads.last().map_or(true, |&(last, _)| last < order) { reads.push((order, inner)); }
            }
        }
        Expression::UnaryExpression(e) => checked_reads(&e.argument, numbers, reads),
        Expression::BinaryExpression(e) => {
            checked_reads(&e.left, numbers, reads);
            checked_reads(&e.right, numbers, reads);
        }
        _ => {}
    }
}

fn binary(op: B) -> Option<&'static str> {
    Some(match op {
        B::Addition => "$add",
        B::Subtraction => "$sub",
        B::Multiplication => "$mul",
        B::Division => "$div",
        B::Remainder => "$mod_op",
        B::Exponential => "$exp",
        B::Equality => "$loose_equal",
        B::Inequality => "$loose_not_equal",
        B::StrictEquality => "$strict_equal",
        B::StrictInequality => "$strict_not_equal",
        B::LessThan => "$less_than",
        B::LessEqualThan => "$less_than_or_equal",
        B::GreaterThan => "$greater_than",
        B::GreaterEqualThan => "$greater_than_or_equal",
        B::In => "$operator_in",
        B::Instanceof => "$instance_of",
        B::BitwiseAnd => "$fs_bit_and",
        B::BitwiseOR => "$fs_bit_or",
        B::BitwiseXOR => "$fs_bit_xor",
        B::ShiftLeft => "$fs_bit_shl",
        B::ShiftRight => "$fs_bit_shr",
        B::ShiftRightZeroFill => "$fs_bit_ushr",
    })
}

/// Arena-free nested-function metadata, owned only during one native compile.
#[derive(Clone, Copy)]
pub struct Plan {
    pub start: u32,
    pub strict: bool,
    pub own_arguments: bool,
    pub mapped_arguments: bool,
    pub captures_lexical: bool,
    pub new_target: bool,
    pub super_cell: bool,
    pub name: Option<offscript_interner::Sym>,
    /// Negative source descriptor placeholder, or native-code arity.
    pub site: i32,
    pub constructor: bool,
    pub derived: bool,
}

#[derive(Clone, Copy)]
pub struct ClassSite { pub start: u32, pub site: i32 }


/// Immutable native compile scratch shared by eager children of one owner.
pub struct Metadata {
    pub plans: Vec<Plan>,
    pub classes: Vec<ClassSite>,
    pub templates: Vec<(u32, u32)>,
    pub captured: std::collections::HashSet<u32>,
    /// Source starts of references to a class's own name from functions
    /// nested in the class (`FunctionCatalog::class_self_references`).
    pub class_self: std::collections::HashSet<u32>,
}

/// Catalog-owned instantiation facts. Captured cells retain the normal Scope
/// ABI; the binding pass may localize uncaptured declarations.
pub struct Environment<'a> {
    pub preparation: Option<u8>,
    pub strict: bool,
    pub derived: bool,
    pub lexical_cell: bool,
    pub constructor_hooks: bool,
    pub super_cell: bool,
    pub new_target: bool,
    pub own_arguments: bool,
    pub mapped_arguments: bool,
    pub name: Option<&'a str>,
    pub non_global: Option<Vec<&'a str>>,
    pub undefined_constant: bool,
}
impl WasmTranslator {
    pub fn finish_oxc_constructor(&mut self, name: &str, initializers: bool, derived: bool) {
        self.insert_class_constructor_check(name);
        if initializers {
            // Base fields run before parameter initialization, using the same
            // class-side hook installed by the tier-0 class evaluator.
            let hook = [
                W::local_get("$this"),
                W::local_get("$meta"),
                W::call("$fs_tier0_initialize_fields"),
            ];
            let function = self.module.get_function_mut(name).unwrap();
            if derived {
                crate::expand_derived_field_markers(&mut function.body.borrow_mut(), &hook);
            } else {
                let mut body = function.body.borrow_mut();
                let at = body.iter().position(|w| matches!(w, W::If { .. })).expect("constructor check") + 1;
                body.splice(at..at, hook);
            }
        }
    }

    /// The private environments of a direct eval's caller (`private_frames`),
    /// for its own accesses and for the evals nested in it. The code runs
    /// inside the caller's scope chain, where the environments themselves are.
    pub fn inherit_eval_private_names(&mut self, names: &str) {
        let first = self.private_name_environments.len();
        for names in crate::private_frames(names) {
            let private = names.enumerate().map(|(slot, name)|
                (self.interner.get_or_intern(name), slot as i32, 0, 0)).collect();
            self.private_name_environments.insert(first, private);
        }
    }

    /// Lower a checked classic script directly into the existing initializer.
    /// All metadata is compile-local and released at the script boundary.
    pub fn translate_oxc_script(
        &mut self,
        body: &FunctionBody<'_>,
        strict: bool,
        metadata: Metadata,
        non_global: Option<std::collections::HashSet<offscript_interner::Sym>>,
        undefined_constant: bool,
    ) {
        self.strict = strict;
        self.tagged_template_source += 1;
        self.nested_names = non_global;
        self.undefined_reads = undefined_constant.then(|| self.interner.get_or_intern("undefined"));
        self.oxc_plans = metadata.plans;
        self.oxc_classes = metadata.classes;
        self.oxc_templates = metadata.templates;
        self.oxc_captured = metadata.captured;
        self.oxc_class_self = metadata.class_self;
        let arena = oxc_allocator::Allocator::default();
        let builder = oxc_ast::builder::AstBuilder::new(&arena);
        let params = FormalParameters::new(Default::default(), FormalParameterKind::FormalParameter,
            oxc_allocator::Vec::new_in(&builder), None, &builder);
        let f = Function { params: &params, body: Some(body), expression: None, arrow: false, suspension: 0 };
        let (direct_eval, block_functions) = function_facts(&f);
        self.oxc_annex = annex::plan(self, &f, strict, false, block_functions);
        // Oxc can merge an Annex B block function into its root var symbol.
        // That symbol's scope does not prove that every use is global: the
        // block still has a distinct lexical binding. Reuse the declaration
        // plan to keep both reads and writes on ordinary scope resolution.
        if let Some(names) = self.nested_names.as_mut() {
            for name in self.oxc_annex.values() { names.insert(*name); }
        }
        if !self.current_function().params.iter().any(|(name, _)| name.as_ref().is_some_and(|name| name == "$this")) {
            self.current_function().add_local_exact("$this", WasmType::Anyref);
        }
        let this = self.init_this();
        self.current_function().add_instructions(vec![this, W::local_set("$this")]);
        if let Some(environment) = self.eval_environment.clone() {
            self.current_function().add_local_exact("$new_target", WasmType::Anyref);
            self.current_function().add_instructions(vec![W::global_get(&environment.new_target), W::local_set("$new_target")]);
        }
        if direct_eval || !self.oxc_annex.is_empty() {
            self.current_function().add_local_exact("$annex_b_var_scope", WasmType::r#ref("$Scope"));
            // Eval installs its declaration environment in oxc_eval_declarations.
            if !self.eval_code {
                self.current_function().add_instructions(vec![W::local_get("$scope"), W::local_set("$annex_b_var_scope")]);
            }
        }
        let completion = self.completion_target();
        if completion.is_some() {
            self.current_function().add_local_exact("$__oxc_script_completion", WasmType::Anyref);
            self.current_function().add_instructions(vec![W::ref_null_any(), W::local_set("$__oxc_script_completion")]);
        }
        let code = self.oxc_script(body, strict);
        self.current_function().add_instructions(code);
        if let Some(completion) = completion {
            self.current_function().add_instructions(vec![W::local_get("$__oxc_script_completion"), W::global_set(completion),
                W::ref_null_any(), W::local_set("$__oxc_script_completion")]);
        }
        self.oxc_annex = Default::default();
        self.oxc_plans = Vec::new();
        self.oxc_classes = Vec::new();
        self.oxc_templates = Vec::new();
        self.oxc_captured = Default::default();
        self.oxc_class_self = Default::default();
        self.nested_names = None;
        self.eval_subtrees = false;
        self.undefined_reads = None;
    }

    /// The module generator closes over a runtime-owned module environment.
    /// Registration uses the same info JSON and call ABI as the script frontend.
    /// `non_global`: every name the module or its functions bind (module
    /// code is strict and has no `with`, so nothing else can bind a name
    /// below the global environment): other references read the global
    /// environment directly, as a classic script's do.
    pub fn translate_oxc_module(&mut self, f: &Function<'_, '_>, metadata: Metadata, info: &str, non_global: Option<Vec<&str>>) {
        self.translate_oxc_module_sources(f, metadata, info, non_global, None);
    }

    /// Source metadata is installed by the source-bearing unit itself; an
    /// ordinary module keeps its existing registration entry and data format.
    pub fn translate_oxc_module_sources(&mut self, f: &Function<'_, '_>, metadata: Metadata, info: &str, non_global: Option<Vec<&str>>, sources: Option<&str>) {
        let previous = std::mem::replace(&mut self.module_code, true);
        self.module_wrapper = true;
        let name = self.translate_oxc_body(f, Environment {
            preparation: None, strict: true, derived: false, lexical_cell: false,
            constructor_hooks: false, super_cell: false, new_target: false,
            own_arguments: false, mapped_arguments: false, name: None,
            non_global, undefined_constant: false,
        }, metadata.plans, metadata.classes, metadata.templates, metadata.captured, None);
        self.module_code = previous;
        let receiver = self.current_function().add_local("$module_receiver", WasmType::Anyref);
        let mut code = self.oxc_read("__es", false);
        let key = self.oxc_key("module_register");
        code.extend([W::local_tee(&receiver), self.module.data_address(key),
            W::call("$fs_get_call_property"), W::local_get(&receiver)]);
        let units: Vec<u16> = info.encode_utf16().collect();
        let (offset, length) = self.insert_data(&units);
        code.extend([self.module.data_address(offset), W::i32_const(length), W::call("$new_static_string"),
            W::local_get("$scope"), W::ref_func(format!("${name}")), W::ref_null_any(), W::call("$new_function"),
            W::i32_const(1), W::call("$fs_function_with_strict"), W::i32_const(0), W::call("$fs_function_with_length"),
            W::call(if f.suspension == 3 { "$fs_async_generator_function" } else { "$fs_generator_function" })]);
        self.oxc_fixed_call(&mut code, 2);
        if let Some(sources) = sources {
            let record = self.current_function().add_local("$module_record", WasmType::Anyref);
            code.push(W::local_set(&record));
            let key = self.oxc_key("module_native");
            code.extend([W::local_get(&receiver), self.module.data_address(key), W::call("$fs_get_call_property"), W::local_get(&receiver),
                W::f64_const(6.0), W::call("$new_number"), W::local_get(&record)]);
            let units: Vec<u16> = sources.encode_utf16().collect();
            let (offset, length) = self.insert_data(&units);
            code.extend([self.module.data_address(offset), W::i32_const(length), W::call("$new_static_string")]);
            self.oxc_fixed_call(&mut code, 3);
        }
        code.push(self.completion_target().map_or(W::Drop, W::global_set));
        code.extend([W::ref_null_any(), W::local_set(receiver)]);
        self.current_function().add_instructions(code);
    }

    pub fn translate_oxc_body(
        &mut self,
        f: &Function<'_, '_>,
        mut env: Environment<'_>,
        plans: Vec<Plan>,
        classes: Vec<ClassSite>,
        templates: Vec<(u32, u32)>,
        captured: std::collections::HashSet<u32>,
        context: Option<&crate::lazy::BodyContext>,
    ) -> String {
        debug_assert!(supports(f));
        // Deferred bodies hold no direct eval in or above them (lazy selection).
        let previous_eval_subtrees = std::mem::replace(&mut self.eval_subtrees, false);
        let previous_nested = std::mem::replace(
            &mut self.nested_names,
            env.non_global.take().map(|names| {
                names
                    .into_iter()
                    .map(|name| self.interner.get_or_intern(name))
                    .collect()
            }),
        );
        let previous_undefined = std::mem::replace(
            &mut self.undefined_reads,
            env.undefined_constant
                .then(|| self.interner.get_or_intern("undefined")),
        );
        self.tagged_template_source += 1;
        let previous_templates = std::mem::replace(&mut self.oxc_templates, templates);
        let previous_classes = std::mem::replace(&mut self.oxc_classes, classes);
        let previous_plans = std::mem::replace(&mut self.oxc_plans, plans);
        let previous_captured = std::mem::replace(&mut self.oxc_captured, captured);
        let previous_private = std::mem::take(&mut self.private_name_environments);
        if let Some(context) = context {
            self.private_name_environments = context
                .private_names
                .iter()
                .map(|names| {
                    names
                        .iter()
                        .enumerate()
                        .map(|(slot, name)| {
                            (
                                self.interner.get_or_intern(name.as_str()),
                                slot as i32,
                                0,
                                0,
                            )
                        })
                        .collect()
                })
                .collect();
        }
        let name = self.oxc_body(f, env);
        self.private_name_environments = previous_private;
        self.oxc_plans = previous_plans;
        self.oxc_classes = previous_classes;
        self.oxc_templates = previous_templates;
        self.oxc_captured = previous_captured;
        self.nested_names = previous_nested;
        self.eval_subtrees = previous_eval_subtrees;
        self.undefined_reads = previous_undefined;
        name
    }
    fn oxc_body(&mut self, f: &Function<'_, '_>, env: Environment<'_>) -> String {
        self.oxc_body_with_fields(f, env, None)
    }

    fn oxc_body_with_fields(&mut self, f: &Function<'_, '_>, env: Environment<'_>, class_body: Option<ClassBody<'_, '_>>) -> String {
        // In a script whose functions hold direct eval (`eval_subtrees`), a
        // function with its own direct eval (in its parameters or body, not
        // in nested functions) can gain var bindings in its environments:
        // nothing in its subtree may assume the global environment.
        let outer_global_proof = (self.eval_subtrees && self.nested_names.is_some()
            && (own_direct_eval(f) || class_body.as_ref().is_some_and(class_body_direct_eval)))
            .then(|| self.nested_names.take());
        let name = self.oxc_body_checked(f, env, class_body);
        if let Some(names) = outer_global_proof { self.nested_names = names; }
        name
    }

    fn oxc_body_checked(&mut self, f: &Function<'_, '_>, env: Environment<'_>, class_body: Option<ClassBody<'_, '_>>) -> String {
        // Script and class-field code reads names of other environments.
        let _strings = StringBindingsFrame::enter((env.preparation.is_none() && class_body.is_none()).then_some(f));
        let anchor = self.oxc_pending_anchor.take();
        let outer_anchor = std::mem::replace(&mut self.oxc_frame_anchor, anchor);
        let name = self.oxc_body_anchored(f, env, class_body);
        self.oxc_frame_anchor = outer_anchor;
        name
    }

    fn oxc_body_anchored(&mut self, f: &Function<'_, '_>, env: Environment<'_>, class_body: Option<ClassBody<'_, '_>>) -> String {
        let (direct_eval, block_functions) = function_facts(f);
        // A creator's finally/resource regions cannot protect a child call.
        let outer_barrier = std::mem::replace(&mut self.tail_call_barrier_depth, 0);
        let outer_annex = std::mem::take(&mut self.oxc_annex);
        self.oxc_annex = annex::plan(self, f, env.strict, env.own_arguments, block_functions);
        let inherit_initializer = f.arrow || env.derived;
        let outer_initializer = if inherit_initializer { None } else { self.oxc_constructor_initializer.take() };
        let name = self.gen_function_name(env.name.map(str::to_owned));
        let hint_key = f.body.map(|body| body as *const FunctionBody<'_> as usize)
            .or_else(|| f.expression.map(|expression| expression as *const Expression<'_> as usize));
        if let Some(hint) = hint_key.and_then(|key| self.function_hints.get(&key)) {
            self.translated_function_hints.insert(name.clone(), hint.clone());
            if env.strict { self.strict_hinted_functions.insert(name.clone()); }
        }
        let mut wat = WatFunction::new(name.clone());
        wat.add_param("$parentScope", &WasmType::r#ref("$Scope"));
        wat.add_param("$this", &WasmType::Anyref);
        wat.add_param("$arguments", &WasmType::r#ref("$JSArgs"));
        wat.add_param("$meta", &WasmType::Anyref);
        wat.set_results(vec![WasmType::Anyref]);
        wat.add_local_exact("$scope", WasmType::r#ref("$Scope"));
        let borrowed = env.preparation.is_some();
        if borrowed {
            wat.add_instruction(W::Identifier("local.get $parentScope local.set $scope \n".into()));
        } else {
            wat.add_instructions(vec![W::local_get("$parentScope"), W::call("$new_scope"), W::local_set("$scope")]);
        }
        if env.preparation == Some(0) {
            wat.add_local_exact("$__oxc_script_completion", WasmType::Anyref);
            wat.add_instructions(vec![W::global_get("$global_this"), W::local_set("$this")]);
        }
        self.enter_function(wat);
        // Script code (a prepared script's completion body) has no new.target either.
        self.arrow_frames.push(f.arrow || env.preparation == Some(0));
        self.derived_constructor_frames.push(env.derived);
        self.derived_super_cell_frames.push(env.super_cell);
        self.derived_lexical_context_frames
            .push(env.derived || env.lexical_cell);
        if env.derived {
            self.current_function()
                .add_local_exact("$__fs_derived_this_initialized", WasmType::I32);
            self.current_function()
                .add_local_exact("$__fs_derived_this_cell", WasmType::ref_null("$JSArgs"));
            self.current_function()
                .add_local_exact("$__fs_derived_return_value", WasmType::Anyref);
            self.current_function().add_instructions(vec![
                W::i32_const(0),
                W::local_set("$__fs_derived_this_initialized"),
            ]);
        }
        if env.derived || env.new_target {
            self.current_function()
                .add_local_exact("$new_target", WasmType::Anyref);
            let capture = if env.lexical_cell {
                vec![
                    W::local_get("$this"),
                    W::ref_cast(WasmType::r#ref("$JSArgs")),
                    W::i32_const(1),
                    W::array_get("$JSArgs"),
                    W::local_set("$new_target"),
                ]
            } else {
                vec![
                    W::local_get("$meta"),
                    W::RefTest(WasmType::NullRef),
                    W::I32Eqz,
                    W::r#if(
                        vec![
                            W::local_get("$meta"),
                            W::ref_cast(WasmType::r#ref("$FunctionMetadata")),
                            W::struct_get("$FunctionMetadata", "$new_target"),
                            W::local_set("$new_target"),
                        ],
                        None,
                    ),
                ]
            };
            self.current_function().add_instructions(capture);
        }
        if env.super_cell {
            self.current_function().add_instructions(vec![
                W::local_get("$this"),
                W::local_get("$new_target"),
                W::local_get("$meta"),
                W::call("$fs_create_derived_super_cell"),
                W::local_set("$__fs_derived_this_cell"),
            ]);
        }
        self.suspending_function_stack.push(f.suspension != 0);
        self.async_function_scopes.push(f.suspension == 2);
        self.suspendable_function_scopes.push(f.suspension != 0);
        self.enter_lexical_function(
            !borrowed && (f.suspension == 0 || (f.suspension == 2 && self.native_async_locals)),
        );
        if f.suspension & 1 != 0 {
            self.current_function()
                .add_local_exact("$__generator_context", WasmType::I32);
            self.generator_functions.push(name.clone());
        }
        if f.suspension == 2 {
            self.async_functions.push(name.clone());
        }
        if f.suspension == 3 {
            self.async_generator_functions.push(name.clone());
        }
        self.tail_self_targets.push(
            (env.strict && !f.arrow && !env.derived && f.suspension == 0).then(|| {
                crate::TailSelfTarget {
                    name: None,
                    function: name.clone(),
                    resource_depth: 0,
                }
            }),
        );
        let outer_static = self.in_static_initialization;
        self.in_static_initialization &= f.arrow;
        let outer_field = self.in_field_initializer;
        self.in_field_initializer &= f.arrow;
        let outer_strict = std::mem::replace(&mut self.strict, env.strict);
        let outer_hooks =
            std::mem::replace(&mut self.tier0_constructor_hooks, env.constructor_hooks);
        let non_simple = !simple_parameters(f.params);
        // Literal defaults cannot read a TDZ or capture the parameter scope.
        // Keep their ordinary single-frame call path, including rest identifiers.
        let literal_defaults = f.params.items.iter().all(|p| {
            matches!(p.pattern, BindingPattern::BindingIdentifier(_))
                && p.initializer.as_ref().is_none_or(|e| {
                    matches!(
                        e.get_inner_expression(),
                        Expression::NumericLiteral(_)
                            | Expression::BooleanLiteral(_)
                            | Expression::NullLiteral(_)
                            | Expression::StringLiteral(_)
                    )
                })
        }) && f
            .params
            .rest
            .as_ref()
            .is_none_or(|r| matches!(r.rest.argument, BindingPattern::BindingIdentifier(_)));
        // A materialized implicit arguments binding must stay outside body
        // lexicals even when literal defaults otherwise permit one frame.
        let parameter_scope = (!literal_defaults
            || (env.own_arguments && non_simple && body_lexical_arguments(f.body)))
            && (f
                .params
                .items
                .iter()
                .any(|p| p.initializer.is_some() || parameter_expressions(&p.pattern))
                || f.params
                    .rest
                    .as_ref()
                    .is_some_and(|r| parameter_expressions(&r.rest.argument)));
        let actual_body = if env.own_arguments && !f.arrow && f.suspension == 0 && !env.derived
            && !env.constructor_hooks && env.preparation.is_none() && !non_simple
            && f.params.items.iter().all(|p| matches!(&p.pattern, BindingPattern::BindingIdentifier(id) if id.name != "arguments")) {
            f.body.map(|body| body.statements.as_slice())
        } else { None };
        let unmapped = f.params.items.is_empty() || env.strict;
        // A literal property return never references a formal. Even a missing
        // index can expose only the receiver, with no other observer of the alias.
        let rest_length = f.body.filter(|_| f.suspension == 0 && !env.derived && !env.constructor_hooks && env.preparation.is_none())
            .and_then(|body| returned_rest_length(f.params, &body.statements));
        let has_rest_guard = self.module.get_function("fs_destructure_rest_guard").is_some();
        let elided_rest = f
            .body
            .filter(|_| {
                rest_length.is_none()
                    && !borrowed
                    && !direct_eval
                    && !parameter_scope
                    && f.suspension == 0
                    && !env.derived
                    && !env.constructor_hooks
                    && env.preparation.is_none()
                    && self.with_depth == 0
            })
            .and_then(|body| analyze_elided_rest(f.params, &body.statements, has_rest_guard));
        let outer_elided_rest = std::mem::replace(
            &mut self.elided_rest,
            match &elided_rest {
                Some(ElidedRest::Indexed { name, start }) => Some(((*name).to_owned(), *start)),
                _ => None,
            },
        );
        let returned_actual = actual_body.and_then(returned_actual);
        let slice = actual_body.filter(|_| f.params.items.is_empty()).and_then(returned_actual_call).and_then(|call| match call {
            ActualCall::Slice(target, start) => Some((target, start)),
            _ => None,
        });
        let local_actuals = returned_actual.is_none() && slice.is_none()
            && actual_body.is_some_and(|body| returned_actual_call(body).is_none() && local_actuals(body, (!unmapped).then_some(f.params)));
        if local_actuals {
            self.current_function().add_local_exact("$fs_actual_object", WasmType::Anyref);
        } else if env.own_arguments && returned_actual.is_none() && rest_length.is_none() && slice.is_none() && elided_rest.is_none() {
            self.current_function().add_instructions(vec![
                W::local_get("$scope"),
                W::local_get("$arguments"),
                W::i32_const(i32::from(env.strict || non_simple)),
                W::call("$declare_arguments"),
            ]);
        }
        // Predeclare every non-simple formal before running any initializer.
        // Default closures retain this scope; body vars get independent cells.
        if f.suspension == 2 {
            self.current_function()
                .add_instruction(W::call("$async_function_start"));
        }
        if parameter_scope {
            let mut names = Vec::new();
            for p in &f.params.items {
                bound_names(&p.pattern, &mut names);
            }
            if let Some(r) = &f.params.rest {
                bound_names(&r.rest.argument, &mut names);
            }
            for id in names {
                let key = self.oxc_key(id.name.as_str());
                let address = self.module.data_address(key);
                self.current_function().add_instructions(vec![
                    W::local_get("$scope"),
                    address,
                    W::call("$fs_predeclare_parameter"),
                ]);
            }
        }
        let outer_parameter_context = self.parameter_context.replace(!f.arrow);
        for (index, parameter) in f.params.items.iter().enumerate() {
            let value = vec![
                W::local_get("$arguments"),
                W::i32_const(index as i32),
                W::call("$get_arguments_element"),
            ];
            let value =
                self.oxc_default(value, parameter.initializer.as_deref(), &parameter.pattern);
            let code = self.oxc_pattern(&parameter.pattern, value, VarType::Param);
            self.current_function().add_instructions(code);
        }
        if let Some(rest) = f
            .params
            .rest
            .as_ref()
            .filter(|_| rest_length.is_none() && elided_rest.is_none())
        {
            let value = vec![
                W::local_get("$arguments"),
                W::i32_const(f.params.items.len() as i32),
                W::call("$get_arguments_rest"),
            ];
            let code = self.oxc_pattern(&rest.rest.argument, value, VarType::Param);
            self.current_function().add_instructions(code);
        }
        self.parameter_context = None;
        if env.mapped_arguments && !f.params.items.is_empty() && returned_actual.is_none() && !local_actuals {
            let mapping = self.current_function().add_local(
                "$arguments_mapping", WasmType::ref_null("$MappedArguments"),
            );
            self.current_function().add_instructions(vec![
                W::local_get("$scope"),
                W::i32_const(f.params.items.len() as i32),
                W::call("$fs_init_mapped_arguments"),
                W::local_set(&mapping),
            ]);
            let mut mapped = std::collections::HashSet::new();
            let mut install_mapping = Vec::new();
            for (index, parameter) in f.params.items.iter().enumerate().rev() {
                let BindingPattern::BindingIdentifier(id) = &parameter.pattern else {
                    unreachable!()
                };
                if mapped.insert(id.name.as_str()) {
                    let key = self.oxc_key(id.name.as_str());
                    install_mapping.extend([
                        W::local_get(&mapping),
                        W::ref_cast(WasmType::r#ref("$MappedArguments")),
                        W::i32_const(index as i32),
                        self.module.data_address(key),
                        W::call("$fs_map_argument"),
                    ]);
                }
            }
            self.current_function().add_instructions(vec![
                W::local_get(&mapping),
                W::ref_test(WasmType::NullRef),
                W::I32Eqz,
                W::r#if(install_mapping, None),
            ]);
            if mapped.len() < f.params.items.len() {
                self.current_function().add_instructions(vec![
                    W::local_get(&mapping),
                    W::call("$fs_finish_mapped_arguments"),
                ]);
            }
            // This is prologue bookkeeping, not an activation root. An
            // escaped arguments object owns any mapping it still needs.
            self.current_function().add_instructions(vec![
                W::ref_null(WasmType::ref_null("$MappedArguments")),
                W::local_set(&mapping),
            ]);
        }
        if parameter_scope {
            self.current_function().add_instructions(vec![
                W::local_get("$scope"),
                W::call("$new_scope"),
                W::local_set("$scope"),
                W::call("$fs_body_variable_scope"),
            ]);
        }
        if std::mem::take(&mut self.module_wrapper) {
            self.current_function().add_instructions(vec![W::local_get("$scope"), W::call("$fs_module_environment")]);
        }
        // Eval may run inside a nested block. Preserve its variable scope once
        // per activation, before entering any body lexical environments.
        if (direct_eval || !self.oxc_annex.is_empty()) && (!borrowed || env.preparation == Some(0)) {
            self.current_function().add_local_exact("$annex_b_var_scope", WasmType::r#ref("$Scope"));
            self.current_function().add_instructions(vec![W::local_get("$scope"), W::local_set("$annex_b_var_scope")]);
        }
        if !borrowed && !self.oxc_annex.is_empty() {
            let mut variables: Vec<_> = self.oxc_annex.values().copied().collect();
            variables.sort_unstable(); variables.dedup();
            for sym in variables {
                let key = self.add_symbol(sym);
                let address = self.module.data_address(key);
                self.current_function().add_instructions(vec![W::local_get("$scope"), address, W::ref_null_any(),
                    W::i32_const(crate::VAR_WITHOUT_INITIALIZER), W::call("$declare_variable")]);
            }
        }
        if let Some(body) = f.body.filter(|_| !borrowed) {
            let (predeclared, _) = self.oxc_lexicals(body.statements.iter(), false);
            self.current_function().add_instructions(predeclared);
        }
        self.current_function()
            .add_instruction(W::call("$arguments_declared"));
        let forwarding = if self.optimize_argument_forwarding
            && !f.arrow
            && !env.derived
            && f.suspension == 0
            && f.params.items.is_empty()
            && f.params.rest.is_none()
            && env.own_arguments
        {
            f.body.and_then(|body| self.oxc_arguments_forwarder(body))
        } else {
            None
        };
        if let Some(start) = rest_length {
            let count = self.current_function().add_local("$rest_count", WasmType::I32);
            self.current_function().add_instructions(vec![
                W::local_get("$arguments"), W::ArrayLen, W::local_tee(&count),
                W::i32_const(start), W::I32LtU, W::r#if(vec![W::i32_const(start), W::local_set(&count)], None),
                W::local_get(&count), W::i32_const(start), W::I32Sub, W::F64ConvertI32U,
                W::call("$new_number"), W::Return,
            ]);
        } else if let Some(index) = returned_actual {
            let mut code = vec![W::local_get("$arguments"), W::ArrayLen];
            if index < 0 {
                code.extend([W::F64ConvertI32U, W::call("$new_number")]);
            } else {
                code.extend([W::i32_const(index), W::I32LeU, W::r#if(vec![
                    W::local_get("$arguments"), W::i32_const(index), W::i32_const(i32::from(env.strict)),
                    W::call("$fs_missing_actual"), W::Return,
                ], None), W::local_get("$arguments"), W::i32_const(index), W::call("$get_arguments_element")]);
            }
            code.push(W::Return);
            self.current_function().add_instructions(code);
        } else if let Some((target, start)) = slice {
            let (mut code, kind) = if let Some((base, kind)) = slice_base(target) {
                let mut code = vec![W::ref_null_any()];
                if kind == 4 { code.push(W::ref_null_any()); } else { code.extend(self.oxc_expression(base)); }
                (code, kind)
            } else {
                let mut code = self.oxc_expression(target);
                let receiver = self.current_function().add_local("$slice_receiver", WasmType::Anyref);
                let key = self.insert_data_string("call").0;
                code.extend([W::local_tee(&receiver), self.module.data_address(key), W::call("$fs_read_named_property"), W::local_get(receiver)]);
                (code, 0)
            };
            code.extend([W::i32_const(start), W::i32_const(i32::from(kind) | i32::from(env.strict)),
                W::local_get("$arguments"), W::call("$fs_forward_slice"), W::Return]);
            self.current_function().add_instructions(code);
        } else if let Some(code) = forwarding {
            self.forwarded_functions.push(name.clone());
            self.current_function().add_instructions(code);
        } else if env.preparation == Some(0) {
            let code = self.oxc_script(f.body.expect("script body"), env.strict);
            self.current_function().add_instructions(code);
        } else if let Some(body) = f.body {
            let resources = self.oxc_begin_resources(body.statements.iter());
            if let Some(resources) = resources {
                let mut code = Vec::new();
                for (idx, s) in body.statements.iter().enumerate() {
                    match &elided_rest {
                        Some(ElidedRest::Destructure {
                            start,
                            stmt_index,
                            kind,
                            pattern,
                        }) if idx == *stmt_index => {
                            code.extend(self.oxc_rest_destructure(*start, kind.clone(), pattern));
                        }
                        _ => code.extend(self.oxc_statement(s)),
                    }
                }
                let code = self.oxc_end_resources(code, resources);
                self.current_function().add_instructions(code);
            } else {
                if let Some(view) = (self.optimize_scalar_arguments && f.suspension == 0 && env.preparation.is_none() && elided_rest.is_none())
                    .then(|| crate::intrinsics::own_queries::projection(&body.statements)).flatten()
                    .filter(|view| self.can_project_query(view))
                {
                    let code = self.oxc_own_projection(view);
                    self.current_function().add_instructions(code);
                } else {
                // A leading run of `this.name = value` (oxc_field_run).
                let (start, run) = if !f.arrow && f.suspension == 0 { field_run(&body.statements, f.params) } else { (0, 0) };
                let mut parts: Vec<InstructionsList> = Vec::with_capacity(body.statements.len());
                for (idx, s) in body.statements[..start].iter().enumerate() {
                    match &elided_rest {
                        Some(ElidedRest::Destructure {
                            start: rest_start,
                            stmt_index,
                            kind,
                            pattern,
                        }) if idx == *stmt_index => {
                            parts.push(self.oxc_rest_destructure(*rest_start, kind.clone(), pattern));
                        }
                        _ => parts.push(self.oxc_statement(s)),
                    }
                }
                if run > 0 { parts.push(self.oxc_field_run(&body.statements[start..start + run])); }
                for (offset, s) in body.statements[start + run..].iter().enumerate() {
                    let idx = start + run + offset;
                    match &elided_rest {
                        Some(ElidedRest::Destructure {
                            start: rest_start,
                            stmt_index,
                            kind,
                            pattern,
                        }) if idx == *stmt_index => {
                            parts.push(self.oxc_rest_destructure(*rest_start, kind.clone(), pattern));
                        }
                        _ => parts.push(self.oxc_statement(s)),
                    }
                }
                let code = self.oxc_split_parts(parts);
                self.current_function().add_instructions(code);
                }
            }
        }
        if let Some(class_body) = class_body {
            let code = match class_body {
                ClassBody::Fields(class, is_static, keys) => self.oxc_field_initializers(class, is_static, keys),
                ClassBody::StaticBlock(block) => {
                    let previous = std::mem::replace(&mut self.in_static_initialization, true);
                    let frame = std::mem::replace(&mut self.static_initialization_frame, self.function_stack.len());
                    let resources = self.oxc_begin_resources(block.body.iter());
                    let (mut code, _) = self.oxc_lexicals(block.body.iter(), false);
                    for statement in &block.body { code.extend(self.oxc_statement(statement)); }
                    if let Some(resources) = resources { code = self.oxc_end_resources(code, resources); }
                    self.in_static_initialization = previous;
                    self.static_initialization_frame = frame;
                    code
                }
            };
            self.current_function().add_instructions(code);
        }
        if let Some(expression) = f.expression {
            let code = self.oxc_return(expression);
            self.current_function().add_instructions(code);
        }
        let result = if env.preparation == Some(0) { W::local_get("$__oxc_script_completion") } else { W::ref_null_any() };
        self.current_function().add_instructions(vec![result, W::r#return()]);
        if env.derived {
            crate::validate_derived_constructor_returns(
                &mut self.current_function().body.borrow_mut(),
                env.super_cell,
            );
        }
        self.oxc_annex = outer_annex;
        self.tail_call_barrier_depth = outer_barrier;
        self.parameter_context = outer_parameter_context;
        self.suspending_function_stack.pop();
        self.async_function_scopes.pop();
        self.suspendable_function_scopes.pop();
        self.derived_constructor_frames.pop();
        self.arrow_frames.pop();
        self.derived_super_cell_frames.pop();
        self.derived_lexical_context_frames.pop();
        self.exit_lexical_function();
        self.exit_function();
        self.tail_self_targets.pop();
        if !inherit_initializer { self.oxc_constructor_initializer = outer_initializer; }
        self.in_static_initialization = outer_static;
        self.in_field_initializer = outer_field;
        self.strict = outer_strict;
        self.tier0_constructor_hooks = outer_hooks;
        self.elided_rest = outer_elided_rest;
        // Pattern helpers initialize cells selected by the interpreter. The
        // declaration scope travels in meta; nested class static blocks own
        // their declarations and must keep ordinary declaration semantics.
        if matches!(env.preparation, Some(25..=28)) {
            fn initialize(cursor: &mut tarnik_ast::cursor::InstructionsCursor<'_>) {
                while let Some(instruction) = cursor.next() {
                    if matches!(&instruction, W::Block { label, .. } if label == "$fs_static_block_boundary") { continue; }
                    if instruction == W::call("$declare_variable") {
                        cursor.replace_current(vec![W::local_get("$meta"), W::ref_cast(WasmType::r#ref("$Scope")), W::call("$fs_tier0_initialize_binding")]);
                    }
                    if instruction.is_block_type() {
                        let mut arms = cursor.enter_block().unwrap();
                        while arms.next(cursor) { initialize(cursor); }
                        cursor.exit_block();
                    }
                }
            }
            let mut cursor = self.module.cursor();
            cursor.set_current_function(&name).expect("deferred native helper");
            initialize(&mut cursor);
        }
        self.translated_functions.push(name.clone());
        name
    }
    fn oxc_script(&mut self, body: &FunctionBody<'_>, strict: bool) -> InstructionsList {
        use oxc_ast_visit::Visit;
        // Script vars include nested statement lists, but never child functions
        // or classes. Deduplicate once rather than repeating runtime checks.
        struct Vars<'a, 'b>(Vec<&'a str>, &'b std::collections::HashMap<u32, offscript_interner::Sym>);
        impl<'a> Visit<'a> for Vars<'a, '_> {
            fn visit_variable_declaration(&mut self, v: &VariableDeclaration<'a>) {
                if v.kind == VariableDeclarationKind::Var {
                    let mut names = Vec::new();
                    for d in &v.declarations { bound_names(&d.id, &mut names); }
                    self.0.extend(names.into_iter().map(|id| id.name.as_str()));
                }
            }
            fn visit_function(&mut self, f: &oxc_ast::ast::Function<'a>, _: oxc_syntax::scope::ScopeFlags) {
                if self.1.contains_key(&f.span.start) { self.0.push(f.id.as_ref().unwrap().name.as_str()); }
            }
            fn visit_class(&mut self, _: &Class<'a>) {}
        }
        let mut vars = Vars(Vec::new(), &self.oxc_annex);
        vars.visit_function_body(body);
        let mut variables = vars.0;
        let mut functions = Vec::new();
        let mut lexicals = Vec::new();
        for s in &body.statements {
            match annex::unlabel(s) {
                Statement::VariableDeclaration(v) if v.kind != VariableDeclarationKind::Var => {
                    let mut names = Vec::new();
                    for d in &v.declarations { bound_names(&d.id, &mut names); }
                    let kind = if v.kind == VariableDeclarationKind::Const { VarType::Const } else { VarType::Let };
                    lexicals.extend(names.into_iter().map(|id| (id.name.as_str(), kind.to_i32())));
                }
                Statement::ClassDeclaration(c) => lexicals.push((c.id.as_ref().expect("class binding").name.as_str(), VarType::Let.to_i32())),
                Statement::FunctionDeclaration(f) => {
                    let name = f.id.as_ref().expect("script function name").name.as_str();
                    variables.push(name);
                    functions.push(name);
                }
                _ => {}
            }
        }
        if self.eval_code {
            // Eval var creation is observable through global property order.
            // Keep source order while deduplicating without quadratic scans.
            let mut seen = std::collections::HashSet::with_capacity(variables.len());
            variables.retain(|name| seen.insert(*name));
        } else { variables.sort_unstable(); variables.dedup(); }
        functions.sort_unstable(); functions.dedup();
        let mut code = vec![W::i32_const(i32::from(strict)), W::global_set("$global_strict_mode")];
        if self.eval_code {
            code.extend(self.oxc_eval_declarations(strict, &variables, &functions, &lexicals));
        } else {
        for (name, _) in &lexicals {
            let key = self.oxc_key(name);
            code.extend([W::local_get("$scope"), self.module.data_address(key), W::call("$fs_validate_global_lexical")]);
        }
        let mut validation = Vec::new();
        let mut declarations = Vec::new();
        for name in variables {
            let key = self.oxc_key(name);
            validation.extend([W::local_get("$scope"), self.module.data_address(key), W::call("$fs_validate_global_var")]);
            declarations.extend([W::local_get("$scope"), self.module.data_address(key), W::ref_null_any(),
                W::i32_const(crate::VAR_WITHOUT_INITIALIZER), W::call("$declare_variable")]);
        }
        if !validation.is_empty() {
            code.extend([W::global_get("$fs_global_lexical_filter"), W::I64Const(0), W::I64Ne, W::r#if(validation, None)]);
        }
        for name in functions {
            let key = self.oxc_key(name);
            code.extend([self.module.data_address(key), W::call("$fs_validate_global_function")]);
        }
        for (name, kind) in lexicals {
            let key = self.oxc_key(name);
            self.global_lexical_names.insert(key);
            if kind == VarType::Const.to_i32() {
                self.global_const_names.insert(key);
            }
            code.extend([W::local_get("$scope"), self.module.data_address(key), W::i32_const(kind), W::call("$fs_predeclare_global_lexical")]);
        }
        code.extend(declarations);
        code.push(W::call("$fs_script_lexicals_instantiated"));
        }
        if let Some(directive) = body.directives.last().filter(|_| self.current_function().locals.contains_key(tarnik_ast::NameText::new("$__oxc_script_completion"))) {
            let units: Vec<u16> = directive.expression.value.encode_utf16().collect();
            let (offset, length) = if units.is_empty() { (-1, 0) } else { self.insert_data(&units) };
            code.extend([self.module.data_address(offset), W::i32_const(length), W::call("$new_static_string"), W::local_set("$__oxc_script_completion")]);
        }
        let parts = body.statements.iter().map(|s| self.oxc_statement(s)).collect();
        code.extend(self.oxc_split_parts(parts));
        vec![W::block("$fs_script_boundary", Signature::default(), code)]
    }

    fn oxc_eval_declarations(&mut self, strict: bool, variables: &[&str], functions: &[&str], lexicals: &[(&str, i32)]) -> InstructionsList {
        let environment = self.eval_environment.clone();
        let caller_scope = |name: &str| [W::global_get(name), W::ref_cast(WasmType::r#ref("$Scope"))];
        let mut code = Vec::new();
        if strict {
            if let Some(environment) = &environment { code.extend(caller_scope(&environment.scope)); }
            else { code.push(W::local_get("$scope")); }
            code.extend([W::call("$new_scope"), W::local_set("$scope")]);
        } else {
            code.extend([W::i32_const(4), W::global_set("$fs_eval_configurable")]);
            if let Some(environment) = &environment {
                let check = if !environment.global && environment.parameter_expressions { "$fs_eval_check_parameter" } else { "$fs_eval_check_var" };
                for name in variables {
                    let key = self.oxc_key(name);
                    code.extend(caller_scope(&environment.scope));
                    code.extend(caller_scope(&environment.var_scope));
                    code.extend([self.module.data_address(key), W::call(check)]);
                }
                if !environment.global { code.extend(caller_scope(&environment.var_scope)); code.push(W::local_set("$scope")); }
            }
            if environment.as_ref().is_none_or(|environment| environment.global) {
                for name in variables {
                    let key = self.oxc_key(name);
                    code.extend([W::local_get("$scope"), self.module.data_address(key), W::call("$fs_validate_global_var")]);
                }
                for name in functions {
                    let key = self.oxc_key(name);
                    code.extend([self.module.data_address(key), W::call("$fs_validate_global_function")]);
                }
            }
        }
        for name in variables {
            let key = self.oxc_key(name);
            code.extend([W::local_get("$scope"), self.module.data_address(key), W::ref_null_any(),
                W::i32_const(crate::VAR_WITHOUT_INITIALIZER), W::call("$declare_variable")]);
        }
        code.push(W::call("$fs_script_lexicals_instantiated"));
        // Nested direct eval declares into this eval's variable environment:
        // the strict eval's new scope, or the sloppy eval's caller var scope.
        // Save it before creating the sloppy eval's separate lexical scope.
        if self.current_function().locals.contains_key(tarnik_ast::NameText::new("$annex_b_var_scope")) {
            code.extend([W::local_get("$scope"), W::local_set("$annex_b_var_scope")]);
        }
        if !strict {
            self.current_function().add_local_exact("$fs_eval_var_environment", WasmType::r#ref("$Scope"));
            self.current_function().add_local_exact("$fs_eval_lexical_scope", WasmType::r#ref("$Scope"));
            code.extend([W::local_get("$scope"), W::local_set("$fs_eval_var_environment")]);
            if let Some(environment) = &environment { code.extend(caller_scope(&environment.scope)); }
            else { code.push(W::local_get("$scope")); }
            code.extend([W::call("$new_scope"), W::local_set("$scope")]);
        }
        for &(name, kind) in lexicals {
            let key = self.oxc_key(name);
            code.extend([W::local_get("$scope"), self.module.data_address(key), W::i32_const(kind), W::call("$fs_predeclare_lexical")]);
        }
        if !strict {
            code.extend([W::local_get("$scope"), W::local_set("$fs_eval_lexical_scope"), W::i32_const(0), W::global_set("$fs_eval_configurable")]);
        }
        code
    }

    fn oxc_arguments_forwarder(&mut self, body: &FunctionBody<'_>) -> Option<InstructionsList> {
        let [statement] = body.statements.as_slice() else { return None; };
        let (expression, returns) = match statement {
            Statement::ExpressionStatement(s) => (&s.expression, false),
            Statement::ReturnStatement(s) => (s.argument.as_ref()?, true),
            _ => return None,
        };
        let ActualCall::Apply(target, this_arg) = actual_call(expression)? else { return None };
        let receiver = self.oxc_expression(target);
        let this_arg = self.oxc_expression(this_arg);
        Some(self.emit_arguments_forwarder(receiver, this_arg, returns))
    }

    fn oxc_class(&mut self, class: &Class<'_>, inferred: Option<&str>) -> InstructionsList {
        self.oxc_class_with_key(class, inferred, None)
    }

    fn oxc_class_with_key(&mut self, class: &Class<'_>, inferred: Option<&str>, inferred_key: Option<crate::oxc_classes::InferredKey>) -> InstructionsList {
        let inner_name = class.id.as_ref().map(|id| crate::Identifier::new(self.interner.get_or_intern(id.name.as_str())));
        if let Some(name) = inner_name { self.push_lexical_shadows([name]); }
        let plan = crate::oxc_classes::native_plan(class).expect("guarded class");
        let private = plan.private_layout(self);
        let has_private = !private.is_empty();
        // Raw offsets cannot alias source identifiers or enter the public name directory.
        let field_keys: Vec<_> = class.body.body.iter().filter_map(|e| {
            let ClassElement::PropertyDefinition(f) = e else { return None; };
            f.computed.then(|| {
                let name = format!("$__oxc_field_{}_{}", class.span.start, f.span.start);
                let key = self.module.add_raw_data(name.encode_utf16().flat_map(u16::to_le_bytes).collect()) as i32;
                (f.span.start, key)
            })
        }).collect();
        let has_field_keys = !field_keys.is_empty();

        let site = self.oxc_classes[self.oxc_classes.binary_search_by_key(&class.span.start, |p| p.start).expect("class source plan")].site;
        let previous_strict = std::mem::replace(&mut self.strict, true);
        let constructor = class.body.body.iter().find_map(|element| match element {
            ClassElement::MethodDefinition(m) if m.kind == MethodDefinitionKind::Constructor => Some(m),
            _ => None,
        });
        let has_initializers = class.body.body.iter().any(|e| matches!(e, ClassElement::PropertyDefinition(f) if !f.r#static))
            || private.iter().any(|(_, _, kind, _)| matches!(*kind, crate::PRIVATE_INSTANCE_METHOD | crate::PRIVATE_INSTANCE_ACCESSOR));
        if has_private { self.private_name_environments.push(private); }
        let allocator = oxc_allocator::Allocator::default();
        let builder = oxc_ast::builder::AstBuilder::new(&allocator);
        let params = FormalParameters::new(Default::default(), FormalParameterKind::FormalParameter, oxc_allocator::Vec::new_in(&builder), None, &builder);
        let empty = Function { params: &params, body: None, expression: None, arrow: false, suspension: 0 };
        let has_static_fields = class.body.body.iter().any(|e| matches!(e, ClassElement::PropertyDefinition(f) if f.r#static) || matches!(e, ClassElement::StaticBlock(_)));
        let initializer = has_initializers.then(|| self.oxc_body_with_fields(&empty, Environment {
            preparation: Some(1), strict: true, derived: false, lexical_cell: false, constructor_hooks: false,
            super_cell: false, new_target: false, own_arguments: false, mapped_arguments: false,
            name: None, non_global: None, undefined_constant: false,
        }, Some(ClassBody::Fields(class, false, &field_keys))));
        let static_initializer = has_static_fields.then(|| self.oxc_body_with_fields(&empty, Environment {
            preparation: Some(1), strict: true, derived: false, lexical_cell: false, constructor_hooks: false,
            super_cell: false, new_target: false, own_arguments: false, mapped_arguments: false,
            name: None, non_global: None, undefined_constant: false,
        }, Some(ClassBody::Fields(class, true, &field_keys))));
        let previous_initializer = std::mem::replace(&mut self.oxc_constructor_initializer, initializer.clone());
        let code = if let Some(m) = constructor {
            // A constructor's frame is the class's: its text is the class.
            self.oxc_class_anchor = (site < 0).then_some(class.span.start);
            self.oxc_closure(&Function { params: &m.value.params, body: m.value.body.as_deref(), expression: None, arrow: false, suspension: 0 }, m.span.start, false)
        } else if has_initializers {
            self.oxc_pending_anchor = (site < 0).then_some(class.span.start);
            let body = self.oxc_body(&empty, Environment {
                preparation: None, strict: true, derived: false, lexical_cell: false, constructor_hooks: false,
                super_cell: false, new_target: class.heritage.is_some(), own_arguments: false, mapped_arguments: false,
                name: None, non_global: None, undefined_constant: false,
            });
            self.insert_class_constructor_check(&body);
            let mut code = vec![W::local_get("$scope"), W::ref_func(format!("${body}")), W::ref_null_any(), W::call("$new_function")];
            self.oxc_source_metadata(&mut code, Some(&body), true, site);
            code
        } else {
            let mut code = vec![W::local_get("$scope"), W::ref_null_any(), W::call(if class.heritage.is_some() { "$fs_tier0_default_derived_function" } else { "$fs_tier0_default_base_function" })];
            self.oxc_source_metadata(&mut code, None, true, site);
            code
        };
        self.oxc_constructor_initializer = previous_initializer;
        if let Some(initializer) = initializer {
            let body = code.iter().find_map(|w| match w { W::RefFunc(name) => Some(name.to_string().trim_start_matches('$').to_owned()), _ => None }).expect("constructor function");
            // Preserve transitive class-side captures in the binding fixed point.
            self.source_table.record_derived_function(&body, &initializer);
            let mut hook = vec![W::ref_func(format!("${initializer}")), W::Drop, W::local_get("$parentScope"), W::local_get("$this"),
                W::global_get("$fs_empty_js_args"), W::ref_null_any(), W::call(format!("${initializer}")), W::Drop];
            let function = self.module.get_function_mut(&body).unwrap();
            if class.heritage.is_some() && constructor.is_some() {
                crate::expand_derived_field_markers(&mut function.body.borrow_mut(), &hook);
            } else if class.heritage.is_some() {
                let super_local = function.add_local("$oxc_default_super", WasmType::r#ref("$Function"));
                let mut code = vec![W::local_get("$meta"), W::call("$fs_current_constructor"), W::call("$get_own_prototype"),
                    W::call("$fs_require_constructor"), W::local_set(&super_local),
                    W::local_get("$this"), W::local_get("$new_target"), W::local_get(&super_local), W::call("$fs_prepare_derived_super_receiver"), W::local_set("$this"),
                    W::local_get("$meta"), W::local_get(&super_local), W::local_get("$this"), W::local_get("$arguments"), W::call("$fs_call_super"),
                    W::local_get("$this"), W::call("$fs_super_constructor_result"), W::local_set("$this")];
                code.append(&mut hook);
                code.extend([W::local_get("$this"), W::Return]);
                let mut body = function.body.borrow_mut();
                let at = body.iter().position(|w| *w == W::call("$arguments_declared")).expect("constructor prologue") + 1;
                body.splice(at..at, code);
            } else {
                // Fields precede parameter defaults and body bindings.
                let mut body = function.body.borrow_mut();
                let at = body.iter().position(|w| matches!(w, W::If { .. })).expect("constructor check") + 1;
                body.splice(at..at, hook);
            }
        }
        let methods: Vec<_> = class.body.body.iter().filter_map(|e| match e {
            ClassElement::MethodDefinition(m) if m.kind != MethodDefinitionKind::Constructor => Some(m),
            _ => None,
        }).collect();
        let heritage_code = class.heritage.as_ref().map(|h| self.oxc_expression(&h.expression));
        // Interleave field-key evaluation with method creation in source order.
        // Initializer bodies execute only after every key has been evaluated.
        let elements = (has_field_keys || methods.iter().any(|m| m.computed)).then(|| {
            let mut prefixes = Vec::with_capacity(methods.len());
            let mut pending = Vec::new();
            for element in &class.body.body {
                match element {
                    ClassElement::PropertyDefinition(f) if f.computed => {
                        let key = field_keys[field_keys.binary_search_by_key(&f.span.start, |(start, _)| *start).unwrap()].1;
                        pending.extend([W::local_get("$scope"), self.module.data_address(key)]);
                        pending.extend(self.oxc_expression(f.key.as_expression().unwrap()));
                        pending.extend([W::call("$ToPropertyKey"), W::i32_const(VarType::Const.to_i32()), W::call("$declare_variable")]);
                    }
                    ClassElement::MethodDefinition(m) if m.kind != MethodDefinitionKind::Constructor => {
                        if m.computed {
                            pending.extend(self.oxc_expression(m.key.as_expression().unwrap()));
                            pending.push(W::call("$ToPropertyKey"));
                        }
                        prefixes.push(std::mem::take(&mut pending));
                    }
                    _ => {}
                }
            }
            (prefixes, pending)
        });
        let mut code = self.oxc_class_setup(&plan, class.id.as_ref().map(|id| id.name.as_str()).or(inferred), inferred_key.filter(|_| class.id.is_none()), heritage_code, elements, code, |translator, index| {
            let m = methods[index];
            translator.oxc_closure(&Function { params: &m.value.params, body: m.value.body.as_deref(), expression: None, arrow: false, suspension: u8::from(m.value.generator) | (u8::from(m.value.r#async) << 1) }, translator.oxc_method_start(m), false)
        });
        if has_private { self.private_name_environments.pop(); }
        if class.id.is_none() && !has_private && !has_field_keys {
            if let Some(helper) = &static_initializer {
                let value = self.current_function().add_local("$oxc_static_class", WasmType::Anyref);
                code.push(W::local_set(&value));
                code.extend(self.oxc_static_fields_call(helper, &value));
                code.extend([W::local_get(&value), W::ref_null_any(), W::local_set(value)]);
            }
        }
        if class.id.is_some() || has_private || has_field_keys {
            let key = class.id.as_ref().map(|id| self.oxc_key(id.name.as_str()));
            let outer = self.current_function().add_local("$oxc_outer_class_scope", WasmType::ref_null("$Scope"));
            let value = self.current_function().add_local("$oxc_named_class", WasmType::Anyref);
            let mut body = vec![
                W::local_get("$scope"), W::call("$new_scope"), W::local_set("$scope"),
            ];
            if let Some(key) = key { body.extend([W::local_get("$scope"), self.module.data_address(key),
                W::i32_const(VarType::Const.to_i32()), W::call("$fs_predeclare_lexical")]); }
            body.append(&mut code);
            body.push(W::local_set(&value));
            if let Some(key) = key { body.extend([W::local_get("$scope"), self.module.data_address(key),
                W::local_get(&value), W::i32_const(VarType::Const.to_i32()), W::call("$declare_variable")]); }
            if let Some(helper) = &static_initializer {
                body.extend(self.oxc_static_fields_call(helper, &value));
            }
            let cleanup = vec![W::local_get(&outer), W::ref_cast(WasmType::r#ref("$Scope")), W::local_set("$scope"),
                W::ref_null(WasmType::ref_null("$Scope")), W::local_set(&outer)];
            code = vec![W::local_get("$scope"), W::local_set(&outer)];
            if class.heritage.is_some() || has_static_fields || has_field_keys || methods.iter().any(|m| m.computed) {
                code.extend(crate::finally::lower(self.current_function(), body, cleanup));
            } else {
                code.extend(body); code.extend(cleanup);
            }
            code.extend([W::local_get(&value), W::ref_null_any(), W::local_set(value)]);
            if class.id.is_some() { self.pop_lexical_renames(); }
        }
        self.strict = previous_strict;
        code
    }
    fn oxc_static_fields_call(&mut self, helper: &str, constructor: &str) -> InstructionsList {
        let home = self
            .current_function()
            .add_local("$oxc_static_home", WasmType::Anyref);
        let body = vec![
            W::ref_func(format!("${helper}")),
            W::Drop,
            W::local_get(constructor),
            W::global_set("$current_home_object"),
            W::local_get("$scope"),
            W::local_get(constructor),
            W::global_get("$fs_empty_js_args"),
            W::ref_null_any(),
            W::call(format!("${helper}")),
            W::Drop,
        ];
        let cleanup = vec![
            W::local_get(&home),
            W::global_set("$current_home_object"),
            W::ref_null_any(),
            W::local_set(&home),
        ];
        let mut code = vec![W::global_get("$current_home_object"), W::local_set(&home)];
        code.extend(crate::finally::lower_with_completion(
            self.current_function(),
            body,
            |kind| {
                let mut cleanup = cleanup;
                cleanup.extend([
                    W::local_get(kind),
                    W::i32_const(2),
                    W::I32Eq,
                    W::r#if(vec![W::ref_null_any(), W::local_set(constructor)], None),
                ]);
                cleanup
            },
        ));
        code
    }
    fn oxc_field_initializers(&mut self, class: &Class<'_>, is_static: bool, keys: &[(u32, i32)]) -> InstructionsList {
        let mut code = Vec::new();
        let mut pending: Vec<(i32, InstructionsList, InstructionsList)> = Vec::new();
        // Methods/accessors are branded before any field initializer executes.
        let own_private = class.body.body.iter().any(|e| match e {
            ClassElement::MethodDefinition(m) => matches!(m.key, PropertyKey::PrivateIdentifier(_)),
            ClassElement::PropertyDefinition(f) => {
                matches!(f.key, PropertyKey::PrivateIdentifier(_))
            }
            _ => false,
        });
        // The class's own private names all resolve in the same immutable
        // lexical environment, even if an initializer evaluates another class.
        // Share that lookup only within this invocation of the initializer.
        let shared_environment = (!is_static && own_private
            && self.private_name_environments.last().is_some_and(|names| {
                names.iter().filter(|(_, _, kind, _)| *kind == crate::PRIVATE_INSTANCE_FIELD).take(2).count() == 2
            })).then(|| {
                let local = self.current_function().add_local("$field_environment", WasmType::r#ref("$PrivateEnvironment"));
                code.extend(self.private_environment_instructions(0));
                code.push(W::local_set(&local));
                local
            });
        for (_, slot, kind, _) in self
            .private_name_environments
            .last()
            .filter(|_| own_private && !is_static)
            .into_iter()
            .flatten()
        {
            if matches!(
                *kind,
                crate::PRIVATE_INSTANCE_METHOD | crate::PRIVATE_INSTANCE_ACCESSOR
            ) {
                code.extend([
                    W::local_get("$this"),
                    W::local_get("$parentScope"),
                    W::i32_const(0),
                    W::call("$fs_private_environment_at"),
                    W::i32_const(*slot),
                    W::call("$fs_brand_private_element"),
                ]);
            }
        }
        for element in &class.body.body {
            if let ClassElement::StaticBlock(block) = element {
                if is_static {
                    let allocator = oxc_allocator::Allocator::default();
                    let builder = oxc_ast::builder::AstBuilder::new(&allocator);
                    let params = FormalParameters::new(
                        Default::default(),
                        FormalParameterKind::FormalParameter,
                        oxc_allocator::Vec::new_in(&builder),
                        None,
                        &builder,
                    );
                    let empty = Function {
                        params: &params,
                        body: None,
                        expression: None,
                        arrow: false,
                        suspension: 0,
                    };
                    let helper = self.oxc_body_with_fields(
                        &empty,
                        Environment {
                            preparation: None,
                            strict: true,
                            derived: false,
                            lexical_cell: false,
                            constructor_hooks: false,
                            super_cell: false,
                            new_target: false,
                            own_arguments: false,
                            mapped_arguments: false,
                            name: None,
                            non_global: None,
                            undefined_constant: false,
                        },
                        Some(ClassBody::StaticBlock(block)),
                    );
                    code.extend([
                        W::ref_func(format!("${helper}")),
                        W::Drop,
                        W::local_get("$scope"),
                        W::local_get("$this"),
                        W::global_get("$fs_empty_js_args"),
                        W::ref_null_any(),
                        W::call(format!("${helper}")),
                        W::Drop,
                    ]);
                }
                continue;
            }
            let ClassElement::PropertyDefinition(field) = element else {
                if !matches!(element, ClassElement::MethodDefinition(_)) { self.oxc_flush_field_run(&mut code, &mut pending); }
                continue;
            };
            if field.r#static != is_static {
                continue;
            }
            let mark = code.len();
            let private = match &field.key {
                PropertyKey::PrivateIdentifier(id) => Some(id.name.as_str()),
                _ => None,
            };
            let numeric_name = if let PropertyKey::NumericLiteral(n) = &field.key {
                use oxc_syntax::number::ToJsString;
                Some(n.value.to_js_string())
            } else { None };
            let public_name = if numeric_name.is_none() { field.key.static_name() } else { None };
            let private_name = private.map(|s| format!("#{s}"));
            let name = private_name
                .as_deref()
                .or(numeric_name.as_deref())
                .or_else(|| public_name.as_ref().and_then(|n| n.as_str()));
            code.push(W::local_get("$this"));
            if let Some(name) = private {
                let sym = self.interner.get_or_intern(name);
                let (depth, slot) = self
                    .resolve_private_name(sym)
                    .expect("field private descriptor");
                if let Some(environment) = shared_environment.as_ref().filter(|_| depth == 0) {
                    code.push(W::local_get(environment));
                } else {
                    code.extend(self.private_environment_instructions(depth));
                }
                code.push(W::i32_const(slot));
            } else if field.computed {
                let key = keys[keys.binary_search_by_key(&field.span.start, |(start, _)| *start).unwrap()].1;
                code.extend([W::local_get("$parentScope"), self.module.data_address(key), W::call("$get_variable")]);
            } else {
                let key = if let Some(name) = &numeric_name { self.oxc_key(name) } else { self.oxc_property_key(public_name.as_ref().unwrap()) };
                code.push(self.module.data_address(key));
            }
            let previous = std::mem::replace(&mut self.in_field_initializer, true);
            if let Some(value) = field.value.as_ref() {
                if field.computed {
                    let key = keys[keys.binary_search_by_key(&field.span.start, |(start, _)| *start).unwrap()].1;
                    if let Expression::ClassExpression(class) = value.get_inner_expression() {
                        code.extend(self.oxc_class_with_key(class, None, Some(crate::oxc_classes::InferredKey::Computed(key))));
                    } else {
                        code.extend(self.oxc_expression(value));
                        if matches!(value.get_inner_expression(), Expression::ArrowFunctionExpression(_))
                            || matches!(value.get_inner_expression(), Expression::FunctionExpression(f) if f.id.is_none()) {
                            let function = self.current_function().add_local("$oxc_field_function", WasmType::Anyref);
                            code.extend([W::local_tee(&function), W::ref_cast(WasmType::r#ref("$Function")),
                                W::local_get("$parentScope"), self.module.data_address(key), W::call("$get_variable"),
                                W::i32_const(0), W::call("$fs_literal_function_name"), W::local_get(&function),
                                W::ref_null_any(), W::local_set(function)]);
                        }
                    }
                } else if name.is_none() {
                    // A lone surrogate is a valid property/function name. Keep
                    // its UTF-16 key through NamedEvaluation, before a class's
                    // static initializers can observe its name.
                    let key = if let Some(name) = &numeric_name { self.oxc_key(name) } else { self.oxc_property_key(public_name.as_ref().unwrap()) };
                    if let Expression::ClassExpression(class) = value.get_inner_expression() {
                        code.extend(self.oxc_class_with_key(class, None, Some(crate::oxc_classes::InferredKey::Static(key))));
                    } else {
                        code.extend(self.oxc_expression(value));
                        if matches!(
                            value.get_inner_expression(),
                            Expression::ArrowFunctionExpression(_)
                        ) || matches!(value.get_inner_expression(), Expression::FunctionExpression(f) if f.id.is_none())
                        {
                            code.extend([
                                self.module.data_address(key),
                                W::call("$offset_to_string"),
                                W::call("$fs_set_function_name"),
                            ]);
                        }
                    }
                } else {
                    code.extend(self.oxc_named_expression(value, name));
                }
            } else {
                code.push(W::ref_null_any());
            }
            self.in_field_initializer = previous;
            code.push(W::call(if private.is_some() {
                "$fs_define_private_field"
            } else if field.computed {
                "$fs_define_class_field"
            } else {
                "$fs_define_field"
            }));
            // A run of instance fields with literal values (or none) to
            // distinct plain names: one cached step (oxc_cached_run).
            let literal = |value: &Expression<'_>| match value.get_inner_expression() {
                Expression::NumericLiteral(_) | Expression::StringLiteral(_) | Expression::BooleanLiteral(_)
                | Expression::NullLiteral(_) => true,
                Expression::UnaryExpression(u) => u.operator == oxc_syntax::operator::UnaryOperator::UnaryNegation
                    && matches!(u.argument, Expression::NumericLiteral(_)),
                _ => false,
            };
            let defined = code.split_off(mark);
            let key = (!is_static && private.is_none() && !field.computed && numeric_name.is_none() && field.decorators.is_empty()
                && field.value.as_ref().is_none_or(literal))
                .then(|| name.filter(|name| *name != "__proto__").map(|name| self.oxc_key(name))).flatten()
                .filter(|key| !pending.iter().any(|(other, _, _)| other == key) && pending.len() < 16);
            if let Some(key) = key {
                let value = match field.value.as_ref() { Some(value) => self.oxc_expression(value), None => vec![W::ref_null_any()] };
                pending.push((key, value, defined));
            } else {
                self.oxc_flush_field_run(&mut code, &mut pending);
                code.extend(defined);
            }
        }
        self.oxc_flush_field_run(&mut code, &mut pending);
        code
    }

    /// Field definitions held for a run (oxc_field_initializers): two or more
    /// become one cached run, fewer stay as they were.
    fn oxc_flush_field_run(&mut self, code: &mut InstructionsList, pending: &mut Vec<(i32, InstructionsList, InstructionsList)>) {
        if pending.len() >= 2 {
            let (keys, values, ordinary): (Vec<_>, Vec<_>, Vec<_>) = pending.drain(..).fold((Vec::new(), Vec::new(), Vec::new()), |(mut k, mut v, mut o), (key, value, defined)| {
                k.push(key); v.push(value); o.extend(defined); (k, v, o)
            });
            code.extend(self.oxc_cached_run(values, keys, ordinary, false));
        } else {
            for (_, _, defined) in pending.drain(..) { code.extend(defined); }
        }
    }
    fn oxc_method_start(&self, method: &MethodDefinition<'_>) -> u32 {
        if !method.r#static {
            return method.span.start;
        }
        // The catalog's source range excludes `static` and its trivia, while
        // oxc's method span includes them. The method's own plan precedes any
        // functions in its computed key. Locate it without rescanning source
        // or allocating another index; async/get/set/* remain in the range.
        let at = self.oxc_plans.partition_point(|p| p.start < method.span.start);
        let start = self.oxc_plans[at].start;
        assert!(start <= method.key.span().start, "catalog static method plan");
        start
    }

    fn oxc_source_metadata(&mut self, code: &mut InstructionsList, body: Option<&str>, strict: bool, site: i32) {
        if site < 0 {
            if let Some(body) = body { self.source_table.record_function(body, site); }
            code.extend([W::i32_const(i32::from(strict)), W::i32_const(site), W::call("$fs_function_with_site")]);
        } else {
            code.extend([W::i32_const(i32::from(strict)), W::call("$fs_function_with_strict"),
                W::i32_const(site), W::call("$fs_function_with_length")]);
        }
    }

    pub(crate) fn oxc_leaf_creation(
        &mut self,
        f: &oxc_ast::ast::Function<'_>,
        site: i32,
    ) -> InstructionsList {
        self.oxc_leaf_creation_with_name(f, site, true)
    }

    pub(crate) fn oxc_leaf_creation_with_name(
        &mut self,
        f: &oxc_ast::ast::Function<'_>,
        site: i32,
        named: bool,
    ) -> InstructionsList {
        use oxc_ast_visit::Visit;
        struct Arguments(bool, bool);
        impl<'a> Visit<'a> for Arguments {
            fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
                self.0 |= id.name == "arguments";
            }
            fn visit_new_target(&mut self, _: &NewTarget) {
                self.1 = true;
            }
        }
        let mut arguments = Arguments(false, false);
        arguments.visit_function(f, oxc_syntax::scope::ScopeFlags::empty());
        arguments.0 = leaf_own_arguments(f, arguments.0);
        let strict = self.strict
            || f.body
                .as_ref()
                .is_some_and(|b| b.directives.iter().any(|d| d.directive == "use strict"));
        let name =
            f.id.as_ref()
                .map(|id| self.interner.get_or_intern(id.name.as_str()));
        let plans = std::mem::replace(
            &mut self.oxc_plans,
            vec![Plan {
                start: f.span.start,
                strict,
                own_arguments: arguments.0,
                mapped_arguments: arguments.0 && !strict && simple_parameters(&f.params),
                name,
                site,
                constructor: false,
                derived: false,
                captures_lexical: false,
                new_target: arguments.1,
                super_cell: false,
            }],
        );
        let code = self.oxc_closure(
            &Function {
                params: &f.params,
                body: f.body.as_deref(),
                expression: None,
                arrow: false,
                suspension: u8::from(f.generator) | (u8::from(f.r#async) << 1),
            },
            f.span.start,
            named,
        );
        self.oxc_plans = plans;
        code
    }

    pub(crate) fn oxc_leaf_arrow_creation(&mut self, f: &ArrowFunctionExpression<'_>, site: i32) -> InstructionsList {
        use oxc_ast_visit::Visit;
        struct Target(bool);
        impl<'a> Visit<'a> for Target {
            fn visit_new_target(&mut self, _: &NewTarget) { self.0 = true; }
        }
        let mut target = Target(false);
        target.visit_arrow_function_expression(f);
        let native = arrow_function(f);
        let strict = self.strict || native.body.is_some_and(|body| body.directives.iter().any(|d| d.directive == "use strict"));
        let plans = std::mem::replace(&mut self.oxc_plans, vec![Plan {
            start: f.span.start, strict, own_arguments: false, mapped_arguments: false,
            name: None, site, constructor: false, derived: false,
            captures_lexical: true, new_target: target.0, super_cell: false,
        }]);
        let code = self.oxc_closure(&native, f.span.start, false);
        self.oxc_plans = plans;
        code
    }

    pub(crate) fn oxc_closure(&mut self, f: &Function<'_, '_>, start: u32, named: bool) -> InstructionsList {
        let at = self
            .oxc_plans
            .binary_search_by_key(&start, |p| p.start)
            .expect("catalog closure plan");
        let plan = self.oxc_plans[at];
        self.oxc_closure_with_plan(f, start, named, plan)
    }

    fn oxc_closure_with_plan(&mut self, f: &Function<'_, '_>, start: u32, named: bool, plan: Plan) -> InstructionsList {
        let anchor = self.oxc_class_anchor.take().unwrap_or(start);
        let name = plan
            .name
            .map(|sym| self.interner.resolve_expect(sym).to_string());
        let in_derived = self
            .derived_constructor_frames
            .last()
            .copied()
            .unwrap_or(false);
        let in_cell = self.uses_derived_lexical_this_cell();
        let lexical_cell =
            f.arrow && plan.captures_lexical && (in_derived || in_cell || plan.new_target);
        let bind = if !f.arrow {
            vec![]
        } else if lexical_cell && in_derived {
            vec![
                W::local_get("$__fs_derived_this_cell"),
                W::local_get("$this"),
                W::local_get("$__fs_derived_this_initialized"),
                self.new_target_value(),
                W::call("$fs_ensure_derived_this_cell"),
                W::local_set("$__fs_derived_this_cell"),
                W::local_get("$__fs_derived_this_cell"),
                W::call("$bind_derived_this_cell"),
            ]
        } else if lexical_cell && in_cell {
            vec![W::local_get("$this"), W::call("$bind_derived_this_cell")]
        } else if lexical_cell {
            vec![
                W::local_get("$this"),
                self.new_target_value(),
                W::call("$fs_create_lexical_arrow_context"),
                W::call("$bind_derived_this_cell"),
            ]
        } else if plan.captures_lexical || (!in_derived && !in_cell) {
            vec![W::local_get("$this"), W::call("$bind_this")]
        } else {
            vec![]
        };
        let (body, site) = if let Some(mut candidate) = self.oxc_lazy_candidates.remove(&start) {
            let first = self.tier0_creators.len();
            let owner = candidate.candidate.candidate;
            let outline = candidate.outline;
            let requests = std::mem::take(&mut candidate.candidate.islands);
            // Reserve the owner's namespace before any template helper emits.
            // Its interpreter helper and later native body must share the site.
            let result = self.oxc_lazy_stub(candidate, name.as_deref(), plan.strict, plan.site, lexical_cell);
            if outline {
                // Creation callers identify this body by the final entry. Move
                // its name around the walk without cloning or changing the IR.
                let body = self.translated_functions.pop().unwrap();
                self.outline_oxc_creations(owner, f, plan.strict, &requests, lexical_cell, plan.new_target);
                self.translated_functions.push(body);
            }
            if self.source_table.records_origins() {
                for creator in self.tier0_creators[first..].iter().filter(|creator| creator.owner == owner) {
                    self.source_table.record_derived_function(&result.0, &creator.helper);
                }
            }
            result
        } else { self.oxc_pending_anchor = (plan.site < 0).then_some(anchor); (self.oxc_body(
            f,
            Environment {
                preparation: None,
                strict: plan.strict,
                derived: plan.derived,
                lexical_cell,
                constructor_hooks: f.arrow && self.tier0_constructor_hooks,
                super_cell: plan.super_cell,
                new_target: plan.new_target,
                own_arguments: plan.own_arguments,
                mapped_arguments: plan.mapped_arguments,
                name: name.as_deref(),
                non_global: None,
                undefined_constant: false,
            },
        ), plan.site) };
        if plan.constructor {
            self.finish_oxc_constructor(&body, false, plan.derived);
        }
        let mut code = Vec::with_capacity(8);
        code.extend([
            W::local_get("$scope"), W::ref_func(format!("${body}")),
            W::ref_null_any(), W::call("$new_function"),
        ]);
        self.oxc_source_metadata(&mut code, Some(&body), plan.strict, site);
        match f.suspension {
            1 => code.push(W::call("$fs_generator_function")),
            2 => code.push(W::call("$fs_async_function")),
            3 => code.push(W::call("$fs_async_generator_function")),
            _ => {}
        }
        if f.arrow {
            code.extend([
                W::global_get("$current_home_object"),
                W::call("$fs_set_function_home_object"),
            ]);
            code.extend(bind);
            code.extend([W::call("$fs_nonconstructible_without_prototype")]);
        } else if named && !plan.constructor {
            let id = plan.name.map(crate::Identifier::new);
            code = self.translate_named_function_expression(id, code);
        }
        code
    }
    /// The value of a numeric constant expression, and the TDZ checks of the
    /// module constants it uses. The checks run no JavaScript and leave
    /// nothing on the stack.
    fn oxc_checked_number(&mut self, e: &Expression<'_>) -> Option<(InstructionsList, f64)> {
        if self.with_depth != 0 { return None; }
        let mut reads = Vec::new();
        let value = {
            let numbers = &self.module_numbers;
            let value = numeric_constant(e, &mut 64, &|id| {
                id.reference_id.get().and_then(|id| numbers.get(&id)).map(|&(_, value)| value)
            })?;
            checked_reads(e, numbers, &mut reads);
            value
        };
        if !value.is_finite() { return None; }
        let mut code = Vec::with_capacity(4 * reads.len());
        for (_, read) in &reads {
            let read = self.oxc_expression(read);
            // A read by name, which the binding passes and module_sites know.
            if !matches!(read.as_slice(), [W::LocalGet(_), key, W::Call(_)] if key.data_identity().is_some()) {
                return None;
            }
            code.extend(read);
            code.push(W::Drop);
        }
        Some((code, value))
    }

    /// Whether `object[key]` is a read or update by a module's own symbol
    /// (`module_symbols`, docs/symbol-flags.md).
    fn oxc_symbol_key(&self, object: &Expression<'_>, key: &Expression<'_>) -> bool {
        !self.module_symbols.is_empty() && self.with_depth == 0
            && !matches!(object, Expression::Super(_)) && !actual_identifier(object)
            && matches!(key.get_inner_expression(), Expression::Identifier(id)
                if id.reference_id.get().is_some_and(|id| self.module_symbols.contains(&id)))
    }

    /// The `object[symbol]` and mask of `object[symbol] & mask`.
    fn oxc_symbol_mask<'a, 'b>(&self, e: &'b Expression<'a>) -> Option<(&'b Expression<'a>, &'b Expression<'a>)> {
        // A coroutine snapshots locals only, not the operand stack.
        if self.module_symbols.is_empty() || self.oxc_suspends() { return None; }
        let Expression::BinaryExpression(e) = e.get_inner_expression() else { return None };
        if e.operator != B::BitwiseAnd { return None; }
        let Expression::ComputedMemberExpression(member) = e.left.get_inner_expression() else { return None };
        (!member.optional && self.oxc_symbol_key(&member.object, &member.expression)).then_some((&e.left, &e.right))
    }

    /// `object[symbol] & mask` with a constant mask, as an i32.
    fn oxc_symbol_test(&mut self, e: &Expression<'_>) -> Option<InstructionsList> {
        let (read, mask) = self.oxc_symbol_mask(e)?;
        let (checks, mask) = self.oxc_checked_number(mask)?;
        let mut code = self.oxc_expression(read);
        code.extend(checks);
        code.extend([W::i32_const(to_int32(mask)), W::call("$fs_symbol_test")]);
        self.module_symbol_helpers |= crate::SYMBOL_TEST;
        Some(code)
    }

    /// `(object[symbol] & mask) === constant` and the other equalities. Both
    /// sides are Numbers, or the `&` throws, so strictness does not matter.
    fn oxc_symbol_comparison(&mut self, e: &BinaryExpression<'_>) -> Option<InstructionsList> {
        let equal = match e.operator {
            B::StrictEquality | B::Equality => true,
            B::StrictInequality | B::Inequality => false,
            _ => return None,
        };
        // Before translating the constant, which most comparisons do not need.
        self.oxc_symbol_mask(&e.left)?;
        let (checks, value) = self.oxc_checked_number(&e.right)?;
        let expected = value as i32;
        if f64::from(expected) != value { return None; }
        let mut code = self.oxc_symbol_test(&e.left)?;
        code.extend(checks);
        if expected == 0 && equal {
            code.push(W::I32Eqz);
        } else {
            code.extend([W::i32_const(expected), if equal { W::I32Eq } else { W::I32Ne }]);
        }
        code.push(W::ref_i31());
        Some(code)
    }

    /// `object[symbol] |= mask`, and `&=` and `^=`, with a constant mask. The
    /// receiver and key are evaluated once, for the read, the store and
    /// whatever either does in the runtime.
    fn oxc_symbol_update(&mut self, e: &AssignmentExpression<'_>) -> Option<InstructionsList> {
        if self.module_symbols.is_empty() || self.oxc_suspends() { return None; }
        let (helper, call) = match e.operator {
            A::BitwiseAnd => (crate::SYMBOL_AND, "$fs_symbol_and"),
            A::BitwiseOR => (crate::SYMBOL_OR, "$fs_symbol_or"),
            A::BitwiseXOR => (crate::SYMBOL_XOR, "$fs_symbol_xor"),
            _ => return None,
        };
        let AssignmentTarget::ComputedMemberExpression(member) = &e.left else { return None };
        if member.optional || !self.oxc_symbol_key(&member.object, &member.expression) { return None; }
        let (checks, mask) = self.oxc_checked_number(&e.right)?;
        let receiver = self.current_function().add_local("$receiver", WasmType::Anyref);
        let key = self.current_function().add_local("$key", WasmType::Anyref);
        let mut code = self.oxc_expression(&member.object);
        code.push(W::local_set(&receiver));
        code.extend(self.oxc_expression(&member.expression));
        code.extend([
            W::local_set(&key),
            // Only if the global `Symbol` was replaced: convert the key once.
            W::local_get(&key), W::ref_test(WasmType::r#ref("$Symbol")), W::I32Eqz,
            W::r#if(vec![W::local_get(&receiver), W::local_get(&key),
                W::call("$fs_reference_key"), W::local_set(&key)], None),
            W::local_get(&receiver), W::local_get(&key),
            W::local_get(&receiver), W::local_get(&key), W::call("$fs_symbol_cell"),
        ]);
        code.extend(checks);
        code.extend([W::i32_const(to_int32(mask)), W::call(call)]);
        self.module_symbol_helpers |= crate::SYMBOL_CELL | helper;
        Some(code)
    }

    fn oxc_named_expression(&mut self, e: &Expression<'_>, name: Option<&str>) -> InstructionsList {
        if let Expression::ClassExpression(c) = e.get_inner_expression() {
            return self.oxc_class(c, name);
        }
        let mut code = self.oxc_expression(e);
        if matches!(
            e.get_inner_expression(),
            Expression::ArrowFunctionExpression(_)
        ) || matches!(e.get_inner_expression(), Expression::FunctionExpression(f) if f.id.is_none())
        {
            if let Some(name) = name {
                let id = crate::Identifier::new(self.interner.get_or_intern(name));
                code = self.with_declared_function_name(code, &id);
            }
        }
        code
    }
    fn oxc_key(&mut self, name: &str) -> i32 {
        let sym = self.interner.get_or_intern(name);
        self.add_symbol(sym)
    }
    fn oxc_static_property_key(&mut self, key: &PropertyKey<'_>, computed: bool) -> Option<i32> {
        if computed {
            return None;
        }
        match key {
            PropertyKey::StaticIdentifier(_) | PropertyKey::StringLiteral(_) => {
                Some(self.oxc_property_key(&key.static_name().unwrap()))
            }
            PropertyKey::NumericLiteral(n) => {
                use oxc_syntax::number::ToJsString;
                Some(self.oxc_key(&n.value.to_js_string()))
            }
            // Oxc already canonicalizes radix and separators to exact decimal
            // digits. Literal names need no guest BigInt or ToPropertyKey call.
            PropertyKey::BigIntLiteral(n) => Some(self.oxc_key(n.value.as_str())),
            _ => None,
        }
    }
    fn oxc_property_key(&mut self, name: &oxc_ast::StaticPropertyName<'_>) -> i32 {
        let symbol = self.oxc_property_symbol(name);
        self.add_symbol(symbol)
    }
    fn oxc_property_symbol(&mut self, name: &oxc_ast::StaticPropertyName<'_>) -> crate::Sym {
        if let Some(name) = name.as_str() {
            return self.interner.get_or_intern(name);
        }
        let units: Vec<u16> = name.as_js_str().encode_utf16().collect();
        self.interner.get_or_intern(units.as_slice())
    }
    fn oxc_binding_key(&mut self, name: &str) -> i32 {
        let sym = self.interner.get_or_intern(name);
        self.add_identifier(&crate::Identifier::new(sym))
    }

    // Catalog capture positions prove which lexical cells cannot escape.
    // Reuse the renamed-key ABI to reset their TDZ without allocating a Scope
    // per block/iteration. Captures, arguments and exhausted keys keep Scopes.
    fn oxc_lexicals<'a, 'b>(
        &mut self,
        statements: impl Iterator<Item = &'b Statement<'a>>,
        block: bool,
    ) -> (InstructionsList, bool)
    where
        'a: 'b,
    {
        let mut names = Vec::new();
        let mut functions = false;
        for statement in statements {
            match annex::unlabel(statement) {
                Statement::VariableDeclaration(v) if v.kind != VariableDeclarationKind::Var => {
                    let mut bound = Vec::new();
                    for d in &v.declarations { bound_names(&d.id, &mut bound); }
                    names.extend(bound.into_iter().map(|id| (id, v.kind)));
                }
                Statement::ClassDeclaration(c) => names.push((c.id.as_ref().expect("class binding"), VariableDeclarationKind::Let)),
                Statement::FunctionDeclaration(f) if block => {
                    functions = true;
                    let id = f.id.as_ref().unwrap();
                    if !names.iter().any(|(old, _): &(&BindingIdentifier<'_>, VariableDeclarationKind)| old.name == id.name) { names.push((id, VariableDeclarationKind::Let)); }
                }
                _ => {}
            }
        }
        let localized = self.localize_lexicals;
        if functions { self.localize_lexicals = false; }
        let result = self.oxc_declaration_names(names, block);
        self.localize_lexicals = localized;
        result
    }

    fn oxc_next_iteration(&mut self, v: &VariableDeclaration<'_>) -> InstructionsList {
        let mut code = Vec::new();
        let mut copies = Vec::with_capacity(v.declarations.len());
        let mut names = Vec::new();
        for d in &v.declarations {
            bound_names(&d.id, &mut names);
        }
        for id in names {
            let key = self.oxc_binding_key(id.name.as_str());
            if key >= crate::RENAMED_TAG {
                continue;
            }
            let value = self
                .current_function()
                .add_local("$iteration_copy", WasmType::Anyref);
            code.extend([
                W::local_get("$scope"),
                self.module.data_address(key),
                W::call("$get_variable"),
                W::local_set(&value),
            ]);
            copies.push((key, value));
        }
        code.extend([
            W::local_get("$scope"),
            W::call("$extract_parent_scope"),
            W::call("$new_scope"),
            W::local_set("$scope"),
        ]);
        for (key, value) in copies {
            code.extend([
                W::local_get("$scope"),
                self.module.data_address(key),
                W::local_get(&value),
                W::i32_const(VarType::Let.to_i32()),
                W::call("$declare_variable"),
                W::ref_null_any(),
                W::local_set(value),
            ]);
        }
        code
    }
    fn oxc_for_lexicals(&mut self, v: &VariableDeclaration<'_>) -> (InstructionsList, bool) {
        if v.kind == VariableDeclarationKind::Var {
            return (vec![], false);
        }
        self.oxc_declaration_lexicals(std::iter::once(v), true)
    }
    fn oxc_declaration_lexicals<'a, 'b>(
        &mut self,
        declarations: impl Iterator<Item = &'b VariableDeclaration<'a>>,
        block: bool,
    ) -> (InstructionsList, bool)
    where
        'a: 'b,
    {
        let declared: Vec<_> = declarations
            .flat_map(|v| {
                let mut names = Vec::new();
                for d in &v.declarations {
                    bound_names(&d.id, &mut names);
                }
                names.into_iter().map(move |id| (id, v.kind))
            })
            .collect();
        self.oxc_declaration_names(declared, block)
    }
    fn oxc_declaration_names(
        &mut self,
        declared: Vec<(&BindingIdentifier<'_>, VariableDeclarationKind)>,
        block: bool,
    ) -> (InstructionsList, bool) {
        let can_rename = self.localize_lexicals
            && self
                .lexical_functions
                .last()
                .is_some_and(|f| f.allow_renames);
        let mut remaining = crate::RENAMED_MAX_IDS.saturating_sub(self.next_renamed_id);
        let mut plan = Vec::with_capacity(declared.len());
        for (id, _) in &declared {
            let name = crate::Identifier::new(self.interner.get_or_intern(id.name.as_str()));
            let localize = can_rename
                && remaining > 0
                && name.sym() != offscript_interner::Sym::ARGUMENTS
                && !self.oxc_captured.contains(&id.span.start);
            if localize {
                remaining -= 1;
            }
            plan.push((name, localize));
        }
        let keys = self.push_lexical_frame(&plan);
        let scope = block && plan.iter().any(|(_, localize)| !*localize);
        let mut code = Vec::new();
        if scope {
            code.extend([
                W::local_get("$scope"),
                W::call("$new_scope"),
                W::local_set("$scope"),
            ]);
        }
        for (((_, kind), (_, localize)), key) in declared.iter().zip(&plan).zip(keys) {
            code.extend([
                W::local_get("$scope"),
                self.module.data_address(key),
                W::i32_const(
                    if matches!(kind, VariableDeclarationKind::Const | VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing) {
                        VarType::Const
                    } else {
                        VarType::Let
                    }
                    .to_i32(),
                ),
                W::call(if *localize {
                    "$fs_predeclare_local_lexical"
                } else {
                    "$fs_predeclare_lexical"
                }),
            ]);
        }
        (code, scope)
    }

    fn actual_object(&mut self) -> InstructionsList {
        vec![W::local_get("$fs_actual_object"), W::ref_test(WasmType::NullRef),
            W::r#if(vec![W::local_get("$arguments"), W::i32_const(i32::from(self.strict)),
                W::call("$fs_arguments_object"), W::local_set("$fs_actual_object")], None),
            W::local_get("$fs_actual_object")]
    }

    fn actual_read(&mut self, key: Option<&Expression<'_>>) -> InstructionsList {
        let mut fast = vec![W::local_get("$arguments")];
        let mut slow = self.actual_object();
        let result = self.current_function().add_local("$actual_value", WasmType::Anyref);
        let mut code = Vec::new();
        if let Some(key) = key {
            let value = self.current_function().add_local("$actual_key", WasmType::Anyref);
            let index = self.current_function().add_local("$actual_index", WasmType::I32);
            code.extend(self.oxc_expression(key));
            code.extend([W::local_tee(&value), W::call("$fs_actual_integer"), W::local_tee(&index),
                W::local_get("$arguments"), W::ArrayLen, W::I32LtU]);
            fast.extend([W::local_get(index), W::ArrayGet("$JSArgs".into())]);
            slow.extend([W::local_get(value), W::call("$get_property_or_array_value")]);
        } else {
            fast.extend([W::ArrayLen, W::F64ConvertI32U, W::call("$new_number")]);
            let length = self.oxc_key("length");
            slow.extend([self.module.data_address(length), W::call("$fs_read_named_property")]);
        }
        fast.push(W::local_set(&result));
        slow.push(W::local_set(&result));
        code.extend([W::local_get("$fs_actual_object"), W::ref_test(WasmType::NullRef)]);
        if key.is_some() { code.push(W::I32And); }
        code.extend([W::r#if(fast, Some(slow)), W::local_get(result)]);
        code
    }

    pub(crate) fn oxc_read(&mut self, name: &str, typeof_: bool) -> InstructionsList {
        if name == "arguments" && self.current_function().locals.contains_key(tarnik_ast::NameText::new("$fs_actual_object")) {
            return self.actual_object();
        }
        let sym = self.interner.get_or_intern(name);
        if self.with_depth == 0 && self.undefined_reads == Some(sym) {
            return vec![W::ref_null_any()];
        }
        let key = self.oxc_binding_key(name);
        if let Some((helper, _)) = self.module_vars.get(&key) {
            let read = W::call(helper.as_str());
            return vec![W::local_get("$scope"), self.module.data_address(key), read];
        }
        // `typeof` resolves the name as any read does. Only the result for a
        // name without a binding differs, which the helper supplies.
        if self.with_depth == 0
            && sym != offscript_interner::Sym::ARGUMENTS
            && self
                .nested_names
                .as_ref()
                .is_some_and(|names| !names.contains(&sym))
        {
            return vec![self.module.data_address(key), W::call(if typeof_ {
                "$fs_global_typeof"
            } else {
                "$fs_global_get"
            })];
        }
        vec![
            W::local_get("$scope"),
            self.module.data_address(key),
            W::call(if typeof_ {
                "$get_variable_for_typeof"
            } else {
                "$get_variable"
            }),
        ]
    }
    fn oxc_statement(&mut self, s: &Statement<'_>) -> InstructionsList {
        if self.current_function().locals.contains_key(tarnik_ast::NameText::new("$__oxc_script_completion")) {
            if let Statement::ExpressionStatement(s) = s {
                let mut code = self.oxc_expression(&s.expression);
                code.push(W::local_set("$__oxc_script_completion"));
                return code;
            }
            if matches!(s, Statement::IfStatement(_) | Statement::WhileStatement(_)
                | Statement::DoWhileStatement(_) | Statement::ForStatement(_)
                | Statement::SwitchStatement(_) | Statement::TryStatement(_) | Statement::ForInStatement(_) | Statement::ForOfStatement(_) | Statement::WithStatement(_)) {
                let mut code = vec![W::ref_null_any(), W::local_set("$__oxc_script_completion")];
                code.extend(self.oxc_statement_inner(s));
                return code;
            }
        }
        let mut code = self.oxc_statement_inner(s);
        // A statement's end closes the calls of its last call site: the
        // runtime calls after it (a property read) get no call's position.
        if self.oxc_frame_anchor.is_some() && crate::site_markers()
            && !matches!(s, Statement::EmptyStatement(_) | Statement::BlockStatement(_) | Statement::FunctionDeclaration(_))
        {
            code.extend([W::i32_const(crate::SITE_MARKER | crate::SITE_RESET), W::Drop]);
        }
        code
    }
    fn oxc_statement_inner(&mut self, s: &Statement<'_>) -> InstructionsList {
        match s {
            Statement::EmptyStatement(_) | Statement::DebuggerStatement(_) => vec![],
            Statement::ExpressionStatement(s) => self.oxc_discard(&s.expression),
            Statement::ReturnStatement(s) => s.argument.as_ref().map_or_else(
                || vec![W::ref_null_any(), W::r#return()],
                |e| self.oxc_return(e),
            ),
            Statement::ThrowStatement(s) => {
                let mut c = self.oxc_expression(&s.argument);
                c.push(W::throw("$JSException"));
                c
            }
            Statement::BlockStatement(s) => self.oxc_block(s),
            Statement::WithStatement(s) => self.oxc_with(s),
            Statement::IfStatement(s) => {
                let mut c = self.oxc_expression(&s.test);
                c.push(W::call("$cast_ref_to_i32_bool"));
                let yes = self.oxc_branch(&s.consequent);
                let no = s.alternate.as_ref().map(|s| self.oxc_branch(s));
                c.push(W::r#if(yes, no));
                c
            }
            Statement::BreakStatement(s) => {
                let target = if let Some(label) = &s.label {
                    let sym = self.interner.get_or_intern(label.name.as_str());
                    self.labelled_break_targets.iter().rev().find(|(name, _)| *name == sym).expect("validated break label").1.clone()
                } else { self.active_break_target() };
                vec![W::br(target)]
            }
            Statement::ContinueStatement(s) => {
                let target = if let Some(label) = &s.label {
                    let sym = self.interner.get_or_intern(label.name.as_str());
                    self.labelled_continue_targets.iter().rev().find(|(name, _)| *name == sym).expect("validated continue label").1.clone()
                } else { self.active_continue_target() };
                vec![W::br(target)]
            }
            Statement::LabeledStatement(s) => {
                let declaration = annex::unlabel(&s.body);
                if matches!(declaration, Statement::FunctionDeclaration(_)) {
                    return self.oxc_statement_inner(declaration);
                }
                let target = self.fresh_block_name();
                let sym = self.interner.get_or_intern(s.label.name.as_str());
                self.labelled_break_targets.push((sym, target.clone()));
                let iteration = matches!(s.body, Statement::WhileStatement(_) | Statement::ForStatement(_) | Statement::DoWhileStatement(_) | Statement::ForInStatement(_) | Statement::ForOfStatement(_) | Statement::LabeledStatement(_));
                if iteration { self.pending_loop_labels.push(sym); }
                let locals = self.current_function().locals.len();
                let body = self.oxc_branch(&s.body);
                if iteration { self.pending_loop_labels.pop(); }
                self.labelled_break_targets.pop();
                let (mut code, body, cleanup) = self.oxc_scope_target(body, &target, locals, false);
                if cleanup.is_empty() { code.push(W::block(&target, Signature::default(), body)); }
                else { code.extend(body); }
                code.extend(cleanup);
                code
            }
            Statement::SwitchStatement(s) => self.oxc_switch(s),
            Statement::WhileStatement(s) => self.oxc_while(&s.test, &s.body, false),
            Statement::DoWhileStatement(s) => self.oxc_while(&s.test, &s.body, true),
            Statement::ForInStatement(s) => self.oxc_for_in(s),
            Statement::ForOfStatement(s) => self.oxc_for_of(s),
            Statement::ForStatement(s) => self.oxc_for_loop(s),
            Statement::FunctionDeclaration(f) => {
                let id = f.id.as_ref().unwrap();
                let key = self.oxc_key(id.name.as_str());
                let mut code = vec![W::local_get("$scope"), self.module.data_address(key)];
                let native = Function {
                    params: &f.params,
                    body: f.body.as_deref(),
                    expression: None,
                    arrow: false,
                    suspension: u8::from(f.generator) | (u8::from(f.r#async) << 1),
                };
                let creation = self.oxc_closure(&native, f.span.start, false);
                let name = crate::Identifier::new(self.interner.get_or_intern(id.name.as_str()));
                code.extend(self.with_declared_function_name(creation, &name));
                code.extend([
                    W::i32_const(VarType::Function.to_i32()),
                    W::call("$declare_variable"),
                ]);
                code
            }
            Statement::ClassDeclaration(c) => {
                let id = c.id.as_ref().expect("class binding");
                let value = self.oxc_class(c, None);
                let key = self.oxc_binding_key(id.name.as_str());
                let mut code = vec![W::local_get("$scope"), self.module.data_address(key)];
                code.extend(value);
                code.extend([W::i32_const(VarType::Let.to_i32()), W::call("$declare_variable")]);
                code
            }
            Statement::TryStatement(s) => self.oxc_try(s),
            Statement::VariableDeclaration(s) => self.oxc_variable(s),
            _ => unreachable!("checked before lowering"),
        }
    }
    fn oxc_for_loop(&mut self, s: &ForStatement<'_>) -> InstructionsList {
        let resources = match &s.init {
            Some(ForStatementInit::VariableDeclaration(v)) if resource_head(v) => {
                Some(self.oxc_resource_frame(v.kind == VariableDeclarationKind::AwaitUsing))
            }
            _ => None,
        };
        let localized = self.localize_lexicals;
        if resources.is_some() { self.localize_lexicals = false; }
        let lexical = matches!(&s.init, Some(ForStatementInit::VariableDeclaration(v)) if v.kind != VariableDeclarationKind::Var);
        let (mut c, scope) = if let Some(ForStatementInit::VariableDeclaration(v)) = &s.init
        {
            // Oxc inherits statement variants into ForStatementInit;
            // use the same declaration setup without an AST clone.
            self.oxc_for_lexicals(v)
        } else {
            (vec![], false)
        };
        self.localize_lexicals = localized;
        c.extend(match s.init.as_ref() {
            Some(ForStatementInit::VariableDeclaration(v)) => self.oxc_variable(v),
            Some(i) => {
                let mut c = self.oxc_expression(i.as_expression().unwrap());
                c.push(W::Drop);
                c
            }
            None => vec![],
        });
        let next_iteration = if scope {
            match &s.init {
                Some(ForStatementInit::VariableDeclaration(v))
                    if v.kind == VariableDeclarationKind::Let =>
                {
                    self.oxc_next_iteration(v)
                }
                _ => vec![],
            }
        } else {
            vec![]
        };
        c.extend(next_iteration.iter().cloned());
        let label = self.fresh_block_name();
        let mut body = vec![];
        if let Some(test) = &s.test {
            body.extend(self.oxc_expression(test));
            body.extend([
                W::call("$cast_ref_to_i32_bool"),
                W::I32Eqz,
                W::br_if(&label),
            ]);
        }
        let (init, iteration, cleanup) = self.oxc_iteration(&s.body, &label);
        c.extend(init);
        body.extend(iteration);
        body.extend(next_iteration);
        if let Some(update) = &s.update {
            body.extend(self.oxc_discard(update));
        }
        body.push(W::br(format!("{label}_loop")));
        c.push(W::block(
            &label,
            Signature::default(),
            vec![W::r#loop(format!("{label}_loop"), body)],
        ));
        c.extend(cleanup);
        if lexical {
            self.pop_lexical_renames();
        }
        if scope && resources.is_none() {
            c.extend([
                W::local_get("$scope"),
                W::call("$extract_parent_scope"),
                W::local_set("$scope"),
            ]);
        }
        if let Some(resources) = resources { return self.oxc_end_resources(c, resources); }
        c
    }
    // Restore scope at control targets, after any intervening finally clauses.
    // Only bodies with escaping branches need a snapshot; ordinary loops keep
    // their existing instruction path. Roots of abandoned nested loops are
    // cleared here as well, including a labelled continue over several loops.
    fn oxc_scope_target(&mut self, body: InstructionsList, target: &str, locals: usize, repeat: bool)
        -> (InstructionsList, InstructionsList, InstructionsList) {
        // A branch cannot abandon a lexical environment when the body never
        // changes $scope. Besides avoiding the snapshot on every iteration,
        // keep this common path in the binding optimizer's ordinary local ABI.
        fn changes_scope(body: &[W]) -> bool {
            body.iter().any(|instruction| match instruction {
                W::LocalSet(name) | W::LocalTee(name) => name == "$scope",
                // Raw instructions are not proven scope preserving.
                W::Identifier(_) => true,
                W::Block { instructions, .. } | W::Loop { instructions, .. } =>
                    changes_scope(&instructions.borrow()),
                W::If { then, r#else } => changes_scope(&then.borrow())
                    || r#else.as_ref().is_some_and(|body| changes_scope(&body.borrow())),
                W::Try { try_block, catches, catch_all } => changes_scope(&try_block.borrow())
                    || catches.iter().any(|(_, body)| changes_scope(&body.borrow()))
                    || catch_all.as_ref().is_some_and(|body| changes_scope(&body.borrow())),
                _ => false,
            })
        }
        if !crate::finally::branches_out(&body) {
            return (vec![], body, vec![]);
        }
        if !changes_scope(&body) {
            // Iterations still need their continue target. Non-iteration
            // callers wrap the body in the target when cleanup is empty.
            let body = if repeat { vec![W::block(target, Signature::default(), body)] } else { body };
            return (vec![], body, vec![]);
        }
        let nested: Vec<_> = self.current_function().locals.keys().skip(locals)
            .filter(|name| name.starts_with("$oxc_loop_scope")).cloned().collect();
        let saved = self.current_function().add_local("$oxc_loop_scope", WasmType::ref_null("$Scope"));
        let save = vec![W::local_get("$scope"), W::local_set(&saved)];
        let restore = vec![W::local_get(&saved), W::ref_cast(WasmType::r#ref("$Scope")), W::local_set("$scope")];
        let clear_nested: InstructionsList = nested.iter().flat_map(|name|
            [W::ref_null(WasmType::ref_null("$Scope")), W::local_set(name)]).collect();
        let mut iteration = if repeat { save.clone() } else { vec![] };
        iteration.push(W::block(target, Signature::default(), body));
        if repeat {
            iteration.extend(restore.iter().cloned());
            iteration.extend(clear_nested.iter().cloned());
        }
        let mut cleanup = restore;
        cleanup.extend(clear_nested);
        cleanup.extend([W::ref_null(WasmType::ref_null("$Scope")), W::local_set(saved)]);
        (save, iteration, cleanup)
    }
    fn oxc_iteration(&mut self, body: &Statement<'_>, label: &str)
        -> (InstructionsList, InstructionsList, InstructionsList) {
        let next = format!("{label}_continue");
        let token = self.begin_iteration_body(label, &next);
        let locals = self.current_function().locals.len();
        let body = self.oxc_statement(body);
        self.end_iteration_body(token);
        self.oxc_scope_target(body, &next, locals, true)
    }
    fn oxc_is_enumerated_key(&self, key: &Expression<'_>) -> bool {
        matches!(key.get_inner_expression(), Expression::Identifier(id) if self.enumerated_key.as_deref() == Some(id.name.as_str()))
    }
    pub(crate) fn oxc_for_in(&mut self, s: &ForInStatement<'_>) -> InstructionsList {
        let label = self.fresh_block_name();
        let outer = self.current_function().add_local("$oxc_for_in_scope", WasmType::r#ref("$Scope"));
        let target = self.current_function().add_local("$oxc_for_in_target", WasmType::Anyref);
        let current = self.current_function().add_local("$oxc_for_in_key", WasmType::Anyref);
        let keys = self.current_function().add_local("$oxc_for_in_keys", WasmType::ref_null("$StringArray"));
        let iterator = self.current_function().add_local("$oxc_for_in_iterator", WasmType::Anyref);
        let index = self.current_function().add_local("$oxc_for_in_index", WasmType::I32);
        let length = self.current_function().add_local("$oxc_for_in_length", WasmType::I32);
        let epoch = self.current_function().add_local("$oxc_for_in_epoch", WasmType::I32);
        let declaration = match &s.left { ForStatementLeft::VariableDeclaration(v) => Some(v.as_ref()), _ => None };
        let lexical = declaration.is_some_and(|v| v.kind != VariableDeclarationKind::Var);
        let (head, scope) = declaration.map_or((vec![], false), |v| self.oxc_for_lexicals(v));
        let mut code = vec![W::local_get("$scope"), W::local_set(&outer)];
        let mut evaluation = head.clone();
        if let Some(v) = declaration.filter(|v| v.kind == VariableDeclarationKind::Var && v.declarations[0].init.is_some()) {
            evaluation.extend(self.oxc_variable(v));
        }
        evaluation.extend(self.oxc_expression(&s.right));
        evaluation.extend([W::local_set(&target), W::local_get(&outer), W::local_set("$scope"),
            W::local_get(&target), W::RefTest(WasmType::r#ref("$Object")), W::I32Eqz,
            W::r#if(vec![W::local_get(&target), W::call("$fs_for_in_object"), W::local_set(&target)], None),
            W::local_get(&target),
            W::call("$fs_for_in_native_keys"), W::local_tee(&iterator), W::RefTest(WasmType::r#ref("$StringArray")),
            W::r#if(vec![W::local_get(&iterator), W::ref_cast(WasmType::r#ref("$StringArray")), W::local_tee(&keys),
                W::ArrayLen, W::local_set(&length), W::ref_null_any(), W::local_set(&iterator)], None),
            W::i32_const(0), W::local_set(&index),
            W::global_get("$fs_property_delete_epoch"), W::local_set(&epoch)]);
        let mut body = vec![W::local_get(&iterator), W::RefTest(WasmType::NullRef), W::I32Eqz,
            W::r#if(vec![W::local_get(&iterator), W::call("$fs_for_in_iterator_next"), W::local_tee(&current),
                W::RefTest(WasmType::NullRef), W::br_if(&label)], Some(vec![
                W::local_get(&index), W::local_get(&length), W::I32GeS, W::br_if(&label),
                W::local_get(&keys), W::local_get(&index), W::ArrayGet("$StringArray".into()), W::local_set(&current),
                W::global_get("$fs_property_delete_epoch"), W::local_get(&epoch), W::I32Ne,
                W::r#if(vec![W::local_get(&target), W::local_get(&current), W::call("$fs_for_in_snapshot_key_live"), W::I32Eqz,
                    W::r#if(vec![W::local_get(&index), W::i32_const(1), W::I32Add, W::local_set(&index), W::br(format!("{label}_loop"))], None)], None)]))];
        body.extend(head);
        if let Some(v) = declaration {
            let kind = match v.kind { VariableDeclarationKind::Let => VarType::Let, VariableDeclarationKind::Const => VarType::Const, _ => VarType::Var };
            body.extend(self.oxc_pattern(&v.declarations[0].id, vec![W::local_get(&current)], kind));
        } else {
            let target = s.left.as_assignment_target().unwrap();
            if let Some(target) = assignment_target(target) {
                let (resolve, _, write) = self.oxc_reference(target, &current, false);
                body.extend(resolve); body.extend(write);
            } else { body.extend(self.oxc_assignment_pattern(target, vec![W::local_get(&current)])); }
        }
        let barrier = self.tail_call_barrier_depth;
        if scope { self.tail_call_barrier_depth += 1; }
        let binding = match &s.left {
            ForStatementLeft::VariableDeclaration(v) => match &v.declarations[0].id {
                BindingPattern::BindingIdentifier(id) => Some(id.name.as_str()),
                _ => None,
            },
            ForStatementLeft::AssignmentTargetIdentifier(id) => Some(id.name.as_str()),
            _ => None,
        };
        let previous_key = std::mem::replace(&mut self.enumerated_key, binding.map(str::to_owned));
        let (init, iteration, cleanup) = self.oxc_iteration(&s.body, &label);
        self.enumerated_key = previous_key;
        self.tail_call_barrier_depth = barrier;
        evaluation.extend(init);
        body.extend(iteration);
        body.extend([W::local_get(&index), W::i32_const(1), W::I32Add, W::local_set(&index),
            W::local_get(&outer), W::local_set("$scope"), W::br(format!("{label}_loop"))]);
        evaluation.push(W::block(&label, Signature::default(), vec![W::r#loop(format!("{label}_loop"), body)]));
        evaluation.extend(cleanup);
        let mut release = vec![W::local_get(&outer), W::local_set("$scope")];
        release.extend([W::ref_null(WasmType::ref_null("$StringArray")), W::local_set(&keys)]);
        for local in [&target, &current, &iterator] { release.extend([W::ref_null_any(), W::local_set(local)]); }
        if scope { code.extend(crate::finally::lower(self.current_function(), evaluation, release)); }
        else { code.extend(evaluation); code.extend(release); }
        if lexical { self.pop_lexical_renames(); }
        code
    }
    fn oxc_for_of(&mut self, s: &ForOfStatement<'_>) -> InstructionsList {
        let label = self.fresh_block_name();
        let outer = self.current_function().add_local("$oxc_for_of_scope", WasmType::r#ref("$Scope"));
        let iterator = self.current_function().add_local("$oxc_for_of_iterator", WasmType::Anyref);
        let next = self.current_function().add_local("$oxc_for_of_next", WasmType::Anyref);
        let value = self.current_function().add_local("$oxc_for_of_value", WasmType::Anyref);
        let result = self.current_function().add_local("$oxc_for_of_result", WasmType::Anyref);
        let close_needed = self.current_function().add_local("$oxc_for_of_close", WasmType::I32);
        let declaration = match &s.left { ForStatementLeft::VariableDeclaration(v) => Some(v.as_ref()), _ => None };
        let lexical = declaration.is_some_and(|v| v.kind != VariableDeclarationKind::Var);
        let (head, _) = declaration.map_or((vec![], false), |v| self.oxc_for_lexicals(v));
        let mut evaluation = vec![W::i32_const(0), W::local_set(&close_needed)];
        evaluation.extend(head.iter().cloned());
        evaluation.extend(self.oxc_expression(&s.right));
        evaluation.extend([W::local_set(&value), W::local_get(&outer), W::local_set("$scope"),
            W::local_get(&value), W::call(if s.r#await { "$fs_get_async_iterator" } else { "$fs_loop_iterator" }), W::local_set(&iterator),
            W::ref_null_any(), W::local_set(&value),
            W::local_get(&iterator), W::call("$get_iterator_next_method"), W::local_set(&next)]);
        let mut body = if s.r#await {
            self.has_async_iteration = true;
            vec![W::local_get(&iterator), W::local_get(&next), W::call("$create_arguments_0"),
                W::call("$fs_async_iterator_call"), self.await_marker(true), W::call("$fs_async_iterator_result"),
                W::local_tee(&result), W::call("$is_iterator_done"), W::br_if(&label),
                W::local_get(&result), W::call("$get_iterator_result_value"), W::local_set(&value)]
        } else {
            vec![W::local_get(&iterator), W::local_get(&next), W::call("$fs_iterator_step"),
                W::local_tee(&result), W::call("$fs_iterator_step_done"), W::br_if(&label),
                W::local_get(&result), W::local_set(&value)]
        };
        body.extend([W::ref_null_any(), W::local_set(&result), W::i32_const(1), W::local_set(&close_needed)]);
        let binding_start = body.len();
        let resources = declaration.filter(|v| matches!(v.kind, VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing))
            .map(|v| self.oxc_resource_frame(v.kind == VariableDeclarationKind::AwaitUsing));
        body.extend(head);
        if let Some((resources, _, asynchronous)) = &resources {
            body.extend([W::local_get(resources), W::local_get(&value)]);
            if *asynchronous {
                body.extend([W::call("$fs_async_resource_scope_add_await"), W::local_set(&value)]);
            } else { body.push(W::call("$fs_add_disposable_resource")); }
        }
        if let Some(v) = declaration {
            let kind = match v.kind { VariableDeclarationKind::Let => VarType::Let, VariableDeclarationKind::Const | VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing => VarType::Const, _ => VarType::Var };
            body.extend(self.oxc_pattern(&v.declarations[0].id, vec![W::local_get(&value)], kind));
        } else {
            let target = s.left.as_assignment_target().unwrap();
            if let Some(target) = assignment_target(target) {
                let (resolve, _, write) = self.oxc_reference(target, &value, false);
                body.extend(resolve); body.extend(write);
            } else { body.extend(self.oxc_assignment_pattern(target, vec![W::local_get(&value)])); }
        }
        body.extend([W::ref_null_any(), W::local_set(&value)]);
        // Every abrupt completion after binding must close the iterator. In
        // particular, calls in return position cannot bypass this finalizer.
        self.tail_call_barrier_depth += 1;
        let (init, iteration, cleanup) = self.oxc_iteration(&s.body, &label);
        self.tail_call_barrier_depth -= 1;
        evaluation.extend(init);
        body.extend(iteration);
        if let Some(resources) = resources {
            let binding = body.split_off(binding_start);
            body.extend(self.oxc_end_resources(binding, resources));
        }
        body.extend([W::i32_const(0), W::local_set(&close_needed),
            W::local_get(&outer), W::local_set("$scope"), W::br(format!("{label}_loop"))]);
        evaluation.push(W::block(&label, Signature::default(), vec![W::r#loop(format!("{label}_loop"), body)]));
        evaluation.extend(cleanup);
        let awaits = s.r#await.then(|| (self.await_marker(true), self.await_marker(false)));
        let mut code = vec![W::local_get("$scope"), W::local_set(&outer)];
        code.extend(crate::finally::lower_with_completion(self.current_function(), evaluation, |kind| {
            let close = if let Some((used, dropped)) = &awaits {
                crate::async_iterator_close(&iterator, &result, kind, used, dropped)
            } else { vec![W::local_get(&iterator), W::ref_null_any(), W::local_set(&iterator),
                W::local_get(kind), W::i32_const(2), W::I32Eq, W::call("$fs_iterator_close")] };
            vec![W::local_get(&outer), W::local_set("$scope"),
                W::ref_null_any(), W::local_set(&next), W::ref_null_any(), W::local_set(&value),
                W::ref_null_any(), W::local_set(&result), W::local_get(&close_needed),
                W::r#if(close, Some(vec![W::ref_null_any(), W::local_set(&iterator)]))]
        }));
        if lexical { self.pop_lexical_renames(); }
        code
    }
    fn oxc_while(&mut self, test: &Expression<'_>, body: &Statement<'_>, do_while: bool) -> InstructionsList {
        let label = self.fresh_block_name();
        let mut condition = self.oxc_expression(test);
        condition.extend([W::call("$cast_ref_to_i32_bool"), W::I32Eqz, W::br_if(&label)]);
        let (mut code, iteration, cleanup) = self.oxc_iteration(body, &label);
        let mut body = vec![];
        if !do_while { body.extend(condition.iter().cloned()); }
        body.extend(iteration);
        if do_while { body.extend(condition); }
        body.push(W::br(format!("{label}_loop")));
        code.push(W::block(&label, Signature::default(), vec![W::r#loop(format!("{label}_loop"), body)]));
        code.extend(cleanup);
        code
    }
    // A string-only switch needs one type guard and one UTF-16 length
    // read for the entire dispatch. Literal tests have no side effects.
    // Only equal-length labels can match, so preserve their source order
    // (including duplicates) and retain the original case indices for
    // default and fallthrough. Mixed switches keep their ordered checks.
    fn oxc_string_cases(
        &mut self,
        statement: &SwitchStatement<'_>,
        discriminant: &str,
        selected: &str,
    ) -> Option<W> {
        if !self.optimize_scalar_arguments || self.oxc_suspends()
            || !(4..=128).contains(&statement.cases.len())
            || !statement.cases.iter().all(|case| case.test.as_ref().is_none_or(
                |test| matches!(test.get_inner_expression(), Expression::StringLiteral(_))))
        {
            return None;
        }
        let done = self.fresh_block_name();
        let length = self.current_function().add_local("$switch_length", WasmType::I32);
        let hint = self.current_function().add_local("$switch_hint", WasmType::I32);
        let mut groups = std::collections::BTreeMap::<i32, InstructionsList>::new();
        for (index, case) in statement.cases.iter().enumerate() {
            let Some(test) = &case.test else { continue };
            let Expression::StringLiteral(text) = test.get_inner_expression() else { unreachable!() };
            let (offset, length) = self.oxc_literal_address(text);
            let select = vec![W::i32_const(index as i32), W::local_set(selected), W::br(&done)];
            let group = groups.entry(length).or_default();
            if length == 0 {
                if group.is_empty() { group.extend(select); }
                continue;
            }
            // Equal lengths and equal nonzero offsets prove equality. A miss
            // does not prove inequality: equal text can live at two offsets.
            group.extend([
                W::local_get(&hint), W::i32_const(0), W::I32Ne,
                W::local_get(&hint), offset.clone(), W::I32Eq, W::I32And,
                W::r#if(select.clone(), None),
                W::local_get(discriminant), offset, W::i32_const(length),
                W::call("$fs_equal_literal"), W::r#if(select, None),
            ]);
        }
        // Classify the primitive once. Decoded enumeration keys may carry a
        // packed canonical name and six slot bits. Other dynamic strings use
        // the ordinary content comparison without computing a name.
        let field = |ty: &str, name: &str| [
            W::local_get(discriminant), W::ref_cast(WasmType::r#ref(ty)), W::struct_get(ty, name),
        ];
        let mut dynamic = Vec::from(field("$String", "$length"));
        dynamic.extend([
            W::local_set(&length), W::local_get(discriminant), W::ref_cast(WasmType::r#ref("$String")),
            W::call("$fs_enumerated_hint"), W::i32_const(6), W::I32ShrU, W::local_set(&hint),
        ]);
        let mut other = vec![
            W::local_get(discriminant), W::ref_test(WasmType::r#ref("$StaticString")),
            W::I32Eqz, W::br_if(&done),
        ];
        other.extend(field("$StaticString", "$length"));
        other.push(W::local_set(&length));
        other.extend(field("$StaticString", "$offset"));
        other.push(W::local_set(&hint));
        let mut code = vec![
            W::local_get(discriminant), W::ref_test(WasmType::r#ref("$String")),
            W::r#if(dynamic, Some(other)),
        ];
        for (len, mut matches) in groups {
            // A miss in this group cannot match any other group.
            matches.push(W::br(&done));
            code.extend([W::local_get(&length), W::i32_const(len), W::I32Eq, W::r#if(matches, None)]);
        }
        Some(W::block(done, Signature::default(), code))
    }

    fn oxc_switch(&mut self, statement: &SwitchStatement<'_>) -> InstructionsList {
        let resources = self.oxc_begin_resources(statement.cases.iter().flat_map(|c| c.consequent.iter()));
        let target = self.fresh_block_name();
        let discriminant = self.current_function().add_local("$switch_value", WasmType::Anyref);
        let selected = self.current_function().add_local("$switch_case", WasmType::I32);
        let mut code = self.oxc_expression(&statement.discriminant);
        code.extend([W::local_set(&discriminant), W::i32_const(-1), W::local_set(&selected)]);
        let locals = self.current_function().locals.len();
        let (mut body, scope) = self.oxc_lexicals(statement.cases.iter().flat_map(|c| c.consequent.iter()), true);
        body.extend(self.oxc_block_entries(statement.cases.iter().flat_map(|c| c.consequent.iter())));
        let default = statement.cases.iter().position(|case| case.test.is_none());
        if let Some(dispatch) = self.oxc_string_cases(statement, &discriminant, &selected) {
            body.push(dispatch);
        } else {
            for (index, case) in statement.cases.iter().enumerate() {
                if let Some(test) = &case.test {
                    // Coroutine transforms require an empty operand stack while
                    // evaluating a test; ordinary switches need no extra local.
                    let literal = matches!(test.get_inner_expression(), Expression::StringLiteral(_));
                    let (mut check, value) = if let Expression::StringLiteral(text) = test.get_inner_expression() {
                        let mut check = vec![W::local_get(&discriminant)];
                        self.oxc_equal_literal(&mut check, text);
                        (check, None)
                    } else if self.oxc_suspends() {
                        let value = self.current_function().add_local("$case_value", WasmType::Anyref);
                        let mut check = self.oxc_expression(test);
                        check.extend([W::local_set(&value), W::local_get(&discriminant), W::local_get(&value)]);
                        (check, Some(value))
                    } else {
                        let mut check = vec![W::local_get(&discriminant)];
                        check.extend(self.oxc_expression(test));
                        (check, None)
                    };
                    if !literal { check.extend([W::call("$strict_equal"), W::call("$cast_ref_to_i32_bool")]); }
                    check.push(W::r#if(vec![W::i32_const(index as i32), W::local_set(&selected)], None));
                    if let Some(value) = value { check.extend([W::ref_null_any(), W::local_set(value)]); }
                    body.extend([W::local_get(&selected), W::i32_const(-1), W::I32Eq, W::r#if(check, None)]);
                }
            }
        }
        body.extend([W::ref_null_any(), W::local_set(discriminant)]);
        if let Some(default) = default {
            body.extend([W::local_get(&selected), W::i32_const(-1), W::I32Eq,
                W::r#if(vec![W::i32_const(default as i32), W::local_set(&selected)], None)]);
        }
        self.break_targets.push(target.clone());
        let mut cases = vec![];
        for (index, case) in statement.cases.iter().enumerate() {
            let mut consequent = vec![];
            for statement in &case.consequent { consequent.extend(self.oxc_block_item(statement)); }
            cases.extend([W::local_get(&selected), W::i32_const(index as i32), W::I32LeS, W::r#if(consequent, None)]);
        }
        self.break_targets.pop();
        self.pop_lexical_renames();
        body.extend([W::local_get(&selected), W::i32_const(-1), W::I32Ne, W::r#if(cases, None)]);
        if scope { body.extend([W::local_get("$scope"), W::call("$extract_parent_scope"), W::local_set("$scope")]); }
        let (init, body, cleanup) = self.oxc_scope_target(body, &target, locals, false);
        code.extend(init);
        if cleanup.is_empty() { code.push(W::block(&target, Signature::default(), body)); }
        else { code.extend(body); }
        code.extend(cleanup);
        if let Some(resources) = resources { code = self.oxc_end_resources(code, resources); }
        code
    }
    fn oxc_with(&mut self, s: &WithStatement<'_>) -> InstructionsList {
        let object = self.current_function().add_local("$with_object", WasmType::Anyref);
        let outer = self.current_function().add_local("$with_outer_scope", WasmType::r#ref("$Scope"));
        let mut code = self.oxc_expression(&s.object);
        code.extend([W::call("$ToObject"), W::local_set(&object)]);
        self.with_depth += 1;
        let body = self.oxc_branch(&s.body);
        self.with_depth -= 1;
        if self.with_depth == 0 { let name = self.current_function().name.to_string(); self.with_functions.insert(name); }
        let body = vec![W::block(format!("{}{}", crate::object_environments::BODY_LABEL, outer.trim_start_matches("$with_outer_scope")), Signature::default(), body)];
        code.extend([W::local_get("$scope"), W::local_set(&outer), W::local_get("$scope"), W::local_get(&object),
            W::call("$fs_with_scope"), W::local_set("$scope"), W::ref_null_any(), W::local_set(&object)]);
        let cleanup = vec![W::local_get(&outer), W::local_set("$scope")];
        if self.oxc_suspends() || crate::finally::branches_out(&body) {
            code.extend(crate::finally::lower(self.current_function(), body, cleanup));
        } else { code.extend(body); code.extend(cleanup); }
        code
    }
    // Only lists that declare resources allocate a stack or protected region.
    fn oxc_begin_resources<'a, 'b>(&mut self, statements: impl Iterator<Item = &'b Statement<'a>>)
        -> Option<(tarnik_ast::Name, tarnik_ast::Name, bool)> where 'a: 'b {
        let mut found = false;
        let mut asynchronous = false;
        for s in statements {
            if let Statement::VariableDeclaration(v) = s {
                found |= matches!(v.kind, VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing);
                asynchronous |= v.kind == VariableDeclarationKind::AwaitUsing;
            }
        }
        found.then(|| self.oxc_resource_frame(asynchronous))
    }
    fn oxc_resource_frame(&mut self, asynchronous: bool) -> (tarnik_ast::Name, tarnik_ast::Name, bool) {
        let resources = self.current_function().add_local("$resources", WasmType::Anyref);
        let outer = self.current_function().add_local("$resource_outer", WasmType::r#ref("$Scope"));
        self.resource_stack_locals.push(resources.clone());
        self.resource_stack_async.push(asynchronous);
        self.tail_call_barrier_depth += 1;
        (resources, outer, asynchronous)
    }
    fn oxc_end_resources(&mut self, body: InstructionsList,
        (resources, outer, asynchronous): (tarnik_ast::Name, tarnik_ast::Name, bool)) -> InstructionsList {
        self.resource_stack_locals.pop(); self.resource_stack_async.pop(); self.tail_call_barrier_depth -= 1;
        // Implicit awaits must use the same resume protocol as explicit awaits
        // in this body. An async generator's driver expects a GeneratorResult.
        let await_dropped = asynchronous.then(|| self.await_marker(false));
        let mut code = vec![W::local_get("$scope"), W::local_set(&outer),
            W::call(if asynchronous { "$fs_async_resource_scope_create" } else { "$fs_create_disposable_resources" }), W::local_set(&resources)];
        code.extend(crate::finally::lower_with_completion_and_value(self.current_function(), body, |function, kind, value| {
            let disposal = if let Some(await_dropped) = await_dropped {
                crate::lower_async_resource_scope_disposal(function, &resources, kind, value, await_dropped)
            } else {
                vec![W::local_get(&resources), W::local_get(kind), W::local_get(value), W::call("$fs_dispose_resources")]
            };
            crate::finally::lower(function, disposal, vec![W::local_get(&outer), W::local_set("$scope"), W::ref_null_any(), W::local_set(&resources)])
        }));
        code
    }
    // Retain stack-neutral boundaries only in large, non-suspending regions.
    // Move the instruction vectors; never clone growing bodies or AST nodes.
    /// A run of stores of pure values to distinct names of `this` at the start
    /// of a function (`field_run`). Its unit globals cache the shape `this`
    /// had before the run and after it, with the prototype chain's proof
    /// (runtime `fs_ctor_proof`); while they hold, the run is one
    /// `fs_ctor_install`. Otherwise the stores run one by one as before, and
    /// the first such run records the cache (state 1) or gives up (-1).
    /// The values have no effects and observe nothing, so evaluating them
    /// before the stores, or twice, is not observable.
    fn oxc_field_run(&mut self, statements: &[Statement<'_>]) -> InstructionsList {
        let mut values = Vec::with_capacity(statements.len());
        let mut keys = Vec::with_capacity(statements.len());
        for statement in statements {
            let Statement::ExpressionStatement(s) = statement else { unreachable!() };
            let Expression::AssignmentExpression(a) = &s.expression else { unreachable!() };
            let AssignmentTarget::StaticMemberExpression(member) = &a.left else { unreachable!() };
            keys.push(self.oxc_key(member.property.name.as_str()));
            values.push(self.oxc_expression(&a.right));
        }
        let ordinary = statements.iter().flat_map(|statement| self.oxc_statement(statement)).collect();
        self.oxc_cached_run(values, keys, ordinary, true)
    }

    /// The cache around a run of stores or field definitions (`ordinary`)
    /// of `values` to the names `keys` on `this` (oxc_field_run); `stores`
    /// reads `this` as the function's own code does (a derived constructor
    /// checks it), field definitions have it in `$this`.
    pub(crate) fn oxc_cached_run(&mut self, values: Vec<InstructionsList>, keys: Vec<i32>, ordinary: InstructionsList, stores: bool) -> InstructionsList {
        use tarnik_ast::Global;
        let n = self.field_runs;
        self.field_runs += 1;
        let global = |what: &str| format!("$fs_field_{what}_{}_{n}", self.tagged_template_namespace);
        let (initial, after, prototype, epoch, state) = (global("initial"), global("final"), global("prototype"), global("epoch"), global("state"));
        // State 1 counts down on each miss of the fast path: a run that sees
        // other shapes stops building values it cannot install.
        let misses = global("misses");
        for (name, ty, init) in [
            (&initial, WasmType::ref_null("$PropertyShape"), W::RefNull(WasmType::ref_null("$PropertyShape"))),
            (&after, WasmType::ref_null("$PropertyShape"), W::RefNull(WasmType::ref_null("$PropertyShape"))),
            (&prototype, WasmType::I32, W::i32_const(0)),
            (&epoch, WasmType::I32, W::i32_const(0)),
            (&state, WasmType::I32, W::i32_const(0)),
            (&misses, WasmType::I32, W::i32_const(0)),
        ] {
            self.module.globals.insert(name.clone().into(), Global { name: name.clone().into(), ty, init: vec![init], mutable: true });
        }
        let before = self.current_function().add_local("$field_shape", WasmType::ref_null("$PropertyShape"));
        let word = self.current_function().add_local("$field_word", WasmType::I32);
        // `this`, checked once in a derived constructor (a run there follows
        // `super()`; before it, the check throws as the first store would).
        let this_code = if stores { self.derived_this_access_value() } else { vec![W::local_get("$this")] };
        let (enter, this) = if this_code == [W::local_get("$this")] { (Vec::new(), "$this".to_owned()) } else {
            let local = self.current_function().add_local("$field_this", WasmType::Anyref);
            ([this_code, vec![W::local_set(&local)]].concat(), local.to_string())
        };
        let label = format!("$fs_field_run_{n}");
        let count = values.len();
        let mut fast = vec![
            W::local_get(&this), W::global_get(&initial), W::global_get(&after),
            W::global_get(&prototype), W::global_get(&epoch),
        ];
        fast.extend(values.into_iter().flatten());
        fast.extend([
            W::ArrayNewFixed("$PropertyValuesArray".into(), count as u16),
            W::call("$fs_ctor_install"),
            W::br_if(&label),
            W::global_get(&misses), W::i32_const(1), W::I32Add, W::global_set(&misses),
            W::global_get(&misses), W::i32_const(16), W::I32GtU,
            W::r#if(vec![W::i32_const(-1), W::global_set(&state)], None),
        ]);
        let mut code = enter;
        code.extend([
            W::global_get(&state), W::i32_const(1), W::I32Eq, W::r#if(fast, None),
            W::global_get(&state), W::I32Eqz,
            W::r#if(vec![W::local_get(&this), W::call("$fs_ctor_shape"), W::local_set(&before)],
                Some(vec![W::RefNull(WasmType::ref_null("$PropertyShape")), W::local_set(&before)])),
        ]);
        code.extend(ordinary);
        let mut record = vec![W::local_get(&this), W::local_get(&before)];
        record.extend(keys.iter().map(|&key| self.module.data_address(key)));
        record.push(W::ArrayNewFixed("$I32Array".into(), count as u16));
        // Only adds: compiled stores to existing properties are as fast one
        // by one (3 stores over initialised fields: 1,201 instructions per
        // `new` one by one, 1,261 as a run).
        record.extend([W::i32_const(0), W::call("$fs_ctor_proof"), W::local_tee(&word)]);
        let recorded = vec![
            W::local_get(&before), W::global_set(&initial),
            W::local_get(&this), W::call("$fs_ctor_shape"), W::global_set(&after),
            W::local_get(&word), W::global_set(&prototype),
            W::call("$fs_ctor_epoch"), W::global_set(&epoch),
            W::i32_const(1), W::global_set(&state),
        ];
        record.push(W::r#if(recorded, Some(vec![W::i32_const(-1), W::global_set(&state)])));
        code.extend([W::global_get(&state), W::I32Eqz, W::r#if(record, None)]);
        vec![W::block(&label, Signature::default(), code)]
    }

    fn oxc_split_parts(&self, parts: Vec<InstructionsList>) -> InstructionsList {
        let split = parts.len() > 1 && self.can_split_expression_sequence()
            && parts.iter().map(|code| tarnik_ast::instruction_count(code)).sum::<usize>() >= crate::SPLIT_BODY_INSTRUCTIONS;
        parts.into_iter().flat_map(|code| {
            if split && !code.is_empty() { vec![W::block(crate::SPLIT_BLOCK_LABEL, Signature::default(), code)] }
            else { code }
        }).collect()
    }

    fn oxc_block(&mut self, block: &BlockStatement<'_>) -> InstructionsList {
        let resources = self.oxc_begin_resources(block.body.iter());
        let (mut code, scope) = self.oxc_lexicals(block.body.iter(), true);
        code.extend(self.oxc_block_entries(block.body.iter()));
        let parts = block.body.iter().map(|s| self.oxc_block_item(s)).collect();
        code.extend(self.oxc_split_parts(parts));
        self.pop_lexical_renames();
        if scope {
            code.extend([
                W::local_get("$scope"),
                W::call("$extract_parent_scope"),
                W::local_set("$scope"),
            ]);
        }
        if let Some(resources) = resources { code = self.oxc_end_resources(code, resources); }
        code
    }
    fn oxc_try(&mut self, statement: &TryStatement<'_>) -> InstructionsList {
        let scope = self
            .current_function()
            .add_local("$try_scope", WasmType::r#ref("$Scope"));
        let barrier = self.tail_call_barrier_depth;
        self.tail_call_barrier_depth += 1;
        let locals = self.current_function().locals.len();
        let mut body = self.oxc_block(&statement.block);
        if let Some(catch) = &statement.handler {
            let mut handler = vec![
                W::local_get(&scope),
                W::call("$new_scope"),
                W::local_set("$scope"),
            ];
            let mut names = Vec::new();
            if let Some(parameter) = &catch.param {
                bound_names(&parameter.pattern, &mut names);
            }
            let names: Vec<_> = names
                .into_iter()
                .map(|id| crate::Identifier::new(self.interner.get_or_intern(id.name.as_str())))
                .collect();
            // Annex B can merge a simple catch/var redeclaration into a root
            // semantic symbol. At these use sites it still shadows the global.
            // Update the existing fast-path proof once per catch, rather than
            // searching lexical frames on every identifier read or assignment.
            let catch_name = catch.param.as_ref().and_then(|parameter| {
                matches!(parameter.pattern, BindingPattern::BindingIdentifier(_))
                    .then(|| names[0].sym())
            });
            let restore_global = catch_name.is_some_and(|name| {
                self.nested_names.as_mut().is_some_and(|names| names.insert(name))
            });
            let undefined_reads = self.undefined_reads;
            if catch_name == self.undefined_reads { self.undefined_reads = None; }
            self.push_lexical_shadows(names.iter().cloned());
            if let Some(parameter) = &catch.param {
                let thrown = self
                    .current_function()
                    .add_local("$caught", WasmType::Anyref);
                handler.push(W::local_set(&thrown));
                let kind = if matches!(parameter.pattern, BindingPattern::BindingIdentifier(_)) {
                    VarType::Param
                } else {
                    // All catch bindings exist uninitialized before any key,
                    // iterator step or default runs. Keep the simple-identifier
                    // path's Annex B var compatibility unchanged.
                    for name in &names {
                        let key = self.add_identifier(name);
                        handler.extend([W::local_get("$scope"), self.module.data_address(key),
                            W::i32_const(VarType::Let.to_i32()), W::call("$fs_predeclare_lexical")]);
                    }
                    VarType::Let
                };
                handler.extend(self.oxc_pattern(
                    &parameter.pattern,
                    vec![W::local_get(&thrown)],
                    kind,
                ));
                handler.extend([W::ref_null_any(), W::local_set(&thrown)]);
            } else {
                handler.push(W::Drop);
            }
            if statement.finalizer.is_none() {
                self.tail_call_barrier_depth = barrier;
            }
            if self.current_function().locals.contains_key(tarnik_ast::NameText::new("$__oxc_script_completion")) {
                handler.extend([W::ref_null_any(), W::local_set("$__oxc_script_completion")]);
            }
            handler.extend(self.oxc_block(&catch.body));
            self.pop_lexical_renames();
            if restore_global {
                self.nested_names.as_mut().expect("catch global proof").remove(&catch_name.unwrap());
            }
            self.undefined_reads = undefined_reads;
            self.tail_call_barrier_depth = barrier + 1;
            body = vec![W::r#try(body, vec![("$JSException".into(), handler)], None)];
        }
        let mut result = vec![W::local_get("$scope"), W::local_set(&scope)];
        let mut cleanup = vec![W::local_get(&scope), W::local_set("$scope")];
        let loop_roots: Vec<_> = self.current_function().locals.keys().skip(locals)
            .filter(|name| name.starts_with("$oxc_loop_scope")).cloned().collect();
        for root in loop_roots {
            cleanup.extend([W::ref_null(WasmType::ref_null("$Scope")), W::local_set(root)]);
        }
        self.tail_call_barrier_depth = barrier;
        if let Some(finalizer) = &statement.finalizer {
            let completion = self.current_function().locals.contains_key(tarnik_ast::NameText::new("$__oxc_script_completion")).then(|| {
                let saved = self.current_function().add_local("$saved_completion", WasmType::Anyref);
                // Normal exit restores the try/catch completion below. A break or
                // continue out of finally skips that restore and must only see
                // values produced inside finally (undefined for an empty exit).
                cleanup.extend([
                    W::local_get("$__oxc_script_completion"), W::local_set(&saved),
                    W::ref_null_any(), W::local_set("$__oxc_script_completion"),
                ]);
                saved
            });
            cleanup.extend(self.oxc_block(finalizer));
            if let Some(saved) = completion {
                cleanup.extend([W::local_get(&saved), W::local_set("$__oxc_script_completion"), W::ref_null_any(), W::local_set(saved)]);
            }
        }
        result.extend(crate::finally::lower(
            self.current_function(),
            body,
            cleanup,
        ));
        result
    }
    fn oxc_suspends(&self) -> bool {
        self.suspending_function_stack
            .last()
            .copied()
            .unwrap_or(false)
    }
    // Coroutine transforms snapshot locals, not the Wasm operand stack.
    fn oxc_pair(&mut self, left: &Expression<'_>, right: &Expression<'_>) -> InstructionsList {
        let code = self.oxc_expression(left);
        let right = self.oxc_expression(right);
        self.oxc_pair_code(code, right)
    }
    fn oxc_pair_code(&mut self, mut code: InstructionsList, right: InstructionsList) -> InstructionsList {
        if self.oxc_suspends() {
            let lhs = self
                .current_function()
                .add_local("$operand_lhs", WasmType::Anyref);
            let rhs = self
                .current_function()
                .add_local("$operand_rhs", WasmType::Anyref);
            code.push(W::local_set(&lhs));
            code.extend(right);
            code.extend([
                W::local_set(&rhs),
                W::local_get(&lhs),
                W::local_get(&rhs),
                W::ref_null_any(),
                W::local_set(&lhs),
                W::ref_null_any(),
                W::local_set(&rhs),
            ]);
        } else {
            code.extend(right);
        }
        code
    }
    fn oxc_default(
        &mut self,
        mut value: InstructionsList,
        default: Option<&Expression<'_>>,
        pattern: &BindingPattern<'_>,
    ) -> InstructionsList {
        if let Some(default) = default {
            let selected = self
                .current_function()
                .add_local("$pattern_default", WasmType::Anyref);
            let name = match pattern {
                BindingPattern::BindingIdentifier(id) => Some(id.name.as_str()),
                _ => None,
            };
            let mut fallback = self.oxc_named_expression(default, name);
            fallback.push(W::local_set(&selected));
            value.extend([
                W::local_set(&selected),
                W::local_get(&selected),
                W::RefTest(WasmType::NullRef),
                W::r#if(fallback, None),
                W::local_get(&selected),
                W::ref_null_any(),
                W::local_set(&selected),
            ]);
        }
        value
    }

    fn oxc_with_pattern_reference(&mut self, p: &BindingPattern<'_>, kind: &VarType)
        -> Option<(InstructionsList, tarnik_ast::Name)> {
        if self.with_depth == 0 || !matches!(kind, VarType::Var) { return None; }
        let id = match p {
            BindingPattern::BindingIdentifier(id) => id,
            BindingPattern::AssignmentPattern(p) => return self.oxc_with_pattern_reference(&p.left, kind),
            _ => return None,
        };
        let key = self.oxc_key(id.name.as_str());
        let reference = self.current_function().add_local("$with_pattern_reference", WasmType::ref_null("$Scope"));
        let mut code = Vec::new();
        if !(self.current_function().name == "init" || self.current_function().locals.contains_key(tarnik_ast::NameText::new("$__oxc_script_completion"))) {
            code.extend([W::local_get("$scope"), self.module.data_address(key), W::ref_null_any(),
                W::i32_const(crate::VAR_WITHOUT_INITIALIZER), W::call("$declare_variable")]);
        }
        code.extend([W::local_get("$scope"), self.module.data_address(key), W::call("$fs_with_resolve_binding"), W::local_set(&reference)]);
        Some((code, reference))
    }
    fn oxc_with_pattern_binding(&mut self, p: &BindingPattern<'_>, value: InstructionsList, reference: &tarnik_ast::Name) -> InstructionsList {
        let id = match p {
            BindingPattern::BindingIdentifier(id) => id,
            BindingPattern::AssignmentPattern(p) => {
                let value = self.oxc_default(value, Some(&p.right), &p.left);
                return self.oxc_with_pattern_binding(&p.left, value, reference);
            }
            _ => unreachable!("simple with pattern target"),
        };
        let key = self.oxc_key(id.name.as_str());
        let selected = self.current_function().add_local("$with_pattern_value", WasmType::Anyref);
        let mut code = value;
        code.extend([W::local_set(&selected), W::local_get(reference), self.module.data_address(key), W::local_get(&selected),
            W::ref_null(WasmType::ref_null("$Scope")), W::local_set(reference), W::ref_null_any(), W::local_set(&selected),
            W::call("$fs_with_put_binding_reference")]);
        code
    }
    fn oxc_pattern(
        &mut self,
        p: &BindingPattern<'_>,
        value: InstructionsList,
        kind: VarType,
    ) -> InstructionsList {
        if matches!(p, BindingPattern::BindingIdentifier(_)) {
            if let Some((mut code, reference)) = self.oxc_with_pattern_reference(p, &kind) {
                code.extend(self.oxc_with_pattern_binding(p, value, &reference));
                return code;
            }
        }
        match p {
            BindingPattern::BindingIdentifier(id) => {
                let key = if matches!(kind, VarType::Var | VarType::Param) {
                    self.oxc_key(id.name.as_str())
                } else {
                    self.oxc_binding_key(id.name.as_str())
                };
                let declaration = !(matches!(kind, VarType::Var) && (self.current_function().name == "init" || self.current_function().locals.contains_key(tarnik_ast::NameText::new("$__oxc_script_completion"))));
                let kind = declaration.then_some(&kind);
                let mut code = Vec::new();
                if self.oxc_suspends() {
                    let saved = self
                        .current_function()
                        .add_local("$binding_selected", WasmType::Anyref);
                    code.extend(value);
                    code.push(W::local_set(&saved));
                    self.append_pattern_binding(
                        &mut code,
                        key,
                        vec![W::local_get(&saved)],
                        kind,
                    );
                    code.extend([W::ref_null_any(), W::local_set(&saved)]);
                } else {
                    self.append_pattern_binding(&mut code, key, value, kind);
                }
                code
            }
            BindingPattern::AssignmentPattern(p) => {
                let value = self.oxc_default(value, Some(&p.right), &p.left);
                self.oxc_pattern(&p.left, value, kind)
            }
            BindingPattern::ObjectPattern(p) => {
                let source = self
                    .current_function()
                    .add_local("$pattern_source", WasmType::Anyref);
                let mut code = value;
                code.extend([
                    W::local_set(&source),
                    W::local_get(&source),
                    W::call("$fs_object_pattern_require"),
                ]);
                // No exclusion array or key wrapper on the ordinary no-rest path.
                let excluded = (p.rest.is_some() && !p.properties.is_empty()).then(|| {
                    self.current_function()
                        .add_local("$pattern_excluded", WasmType::Anyref)
                });
                if let Some(excluded) = &excluded {
                    code.extend([
                        W::ref_null_any(),
                        W::i32_const(p.properties.len() as i32),
                        W::array_new("$AnyrefArray"),
                        W::local_set(excluded),
                    ]);
                }
                for (index, property) in p.properties.iter().enumerate() {
                    let mut selected = vec![W::local_get(&source)];
                    let key = self.oxc_static_property_key(&property.key, property.computed);
                    let named = key.is_some();
                    if named && excluded.is_none() {
                        selected.extend([
                            self.module.data_address(key.unwrap()),
                            W::call("$get_property_value"),
                        ]);
                    } else {
                        if !named {
                            selected
                                .extend(self.oxc_expression(property.key.as_expression().unwrap()));
                            selected.push(W::call("$ToPropertyKey"));
                        } else {
                            selected.extend([
                                self.module.data_address(key.unwrap()),
                                W::call("$offset_to_string"),
                            ]);
                        }
                        if let Some(excluded) = &excluded {
                            selected.extend([
                                W::local_get(excluded),
                                W::ref_cast(WasmType::r#ref("$AnyrefArray")),
                                W::i32_const(index as i32),
                                W::call("$fs_destructure_get_property"),
                            ]);
                        } else {
                            selected.push(W::call("$get_property_or_array_value"));
                        }
                    }
                    if property.computed && self.with_depth > 0 && matches!(kind, VarType::Var) {
                        // ToPropertyKey precedes resolving the target binding in
                        // an object environment; GetValue follows that lookup.
                        let key = self.current_function().add_local("$pattern_with_key", WasmType::Anyref);
                        let suffix = if excluded.is_some() { 4 } else { 1 };
                        let tail = selected.split_off(selected.len() - suffix);
                        selected.remove(0);
                        code.extend(selected);
                        code.push(W::local_set(&key));
                        selected = vec![W::local_get(&source), W::local_get(&key), W::ref_null_any(), W::local_set(&key)];
                        selected.extend(tail);
                    } else if property.computed && self.oxc_suspends() {
                        // Everything between receiver and the get/exclusion suffix
                        // computes one key; materialize it with an empty stack.
                        let key = self
                            .current_function()
                            .add_local("$pattern_computed_key", WasmType::Anyref);
                        let suffix = if excluded.is_some() { 4 } else { 1 };
                        let tail = selected.split_off(selected.len() - suffix);
                        selected.remove(0);
                        selected.extend([
                            W::local_set(&key),
                            W::local_get(&source),
                            W::local_get(&key),
                            W::ref_null_any(),
                            W::local_set(&key),
                        ]);
                        selected.extend(tail);
                    }
                    code.extend(self.oxc_pattern(&property.value, selected, kind.clone()));
                }
                if let Some(rest) = &p.rest {
                    let mut value = vec![W::local_get(&source)];
                    if let Some(excluded) = &excluded {
                        value.extend([
                            W::local_get(excluded),
                            W::ref_cast(WasmType::r#ref("$AnyrefArray")),
                            W::call("$fs_copy_object_rest"),
                        ]);
                    } else {
                        value.push(W::call("$fs_copy_object_rest_empty"));
                    }
                    code.extend(self.oxc_pattern(&rest.argument, value, kind));
                }
                let mut cleanup = vec![W::ref_null_any(), W::local_set(&source)];
                if let Some(excluded) = excluded {
                    cleanup.extend([W::ref_null_any(), W::local_set(excluded)]);
                }
                // Completed straight-line patterns release roots without adding
                // a try region. On throws the function frame is discarded.
                code.extend(cleanup);
                code
            }
            BindingPattern::ArrayPattern(p) => {
                let source = self
                    .current_function()
                    .add_local("$pattern_source", WasmType::Anyref);
                let mut code = value;
                code.push(W::local_set(&source));
                let script_var = matches!(kind, VarType::Var)
                    && (self.current_function().name == "init"
                        || self
                            .current_function()
                            .locals
                            .contains_key(tarnik_ast::NameText::new("$__oxc_script_completion")));
                let can_fast = !self.oxc_suspends()
                    && self.with_depth == 0
                    && !script_var
                    && is_fast_array_pattern(p)
                    && self.module.get_function("fs_destructure_array_guard").is_some();
                if can_fast {
                    let hoist = self.oxc_pattern_can_hoist(p, &kind);
                    let fast_arr = self
                        .current_function()
                        .add_local("$pattern_fast_array", WasmType::ref_null("$Array"));
                    let elem_locals: Vec<Option<tarnik_ast::Name>> = if hoist {
                        p.elements
                            .iter()
                            .map(|el| {
                                el.as_ref().map(|_| {
                                    self.current_function()
                                        .add_local("$pattern_fast_el", WasmType::Anyref)
                                })
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    let rest_local = if hoist {
                        p.rest.as_ref().map(|_| {
                            self.current_function()
                                .add_local("$pattern_fast_rest", WasmType::Anyref)
                        })
                    } else {
                        None
                    };
                    let mut fast = vec![W::ref_null_any(), W::local_set(&source)];
                    for (idx, element) in p.elements.iter().enumerate() {
                        let Some(element) = element else { continue };
                        let read = vec![
                            W::local_get(&fast_arr),
                            W::i32_const(idx as i32),
                            W::call("$fs_destructure_array_get"),
                        ];
                        if hoist {
                            fast.extend(read);
                            fast.push(W::local_set(elem_locals[idx].as_ref().unwrap()));
                        } else {
                            fast.extend(self.oxc_pattern(element, read, kind.clone()));
                        }
                    }
                    if let Some(rest) = &p.rest {
                        let read = vec![
                            W::local_get(&fast_arr),
                            W::i32_const(p.elements.len() as i32),
                            W::call("$fs_destructure_array_rest"),
                        ];
                        if hoist {
                            fast.extend(read);
                            fast.push(W::local_set(rest_local.as_ref().unwrap()));
                        } else {
                            fast.extend(self.oxc_pattern(&rest.argument, read, kind.clone()));
                        }
                    }
                    fast.extend([
                        W::ref_null(WasmType::ref_null("$Array")),
                        W::local_set(&fast_arr),
                    ]);
                    let slow = self.oxc_array_pattern_iterator(
                        p,
                        &source,
                        kind.clone(),
                        hoist.then_some((elem_locals.as_slice(), rest_local.as_ref())),
                    );
                    code.extend([
                        W::local_get(&source),
                        W::i32_const(i32::from(p.rest.is_some())),
                        W::call("$fs_destructure_array_guard"),
                        W::local_tee(&fast_arr),
                        W::ref_test(WasmType::NullRef),
                        W::I32Eqz,
                        W::r#if(fast, Some(slow)),
                    ]);
                    if hoist {
                        code.extend(self.oxc_bind_hoisted_array_pattern(
                            p,
                            &elem_locals,
                            rest_local.as_ref(),
                            kind,
                        ));
                    }
                    code
                } else {
                    code.extend(self.oxc_array_pattern_iterator(p, &source, kind, None));
                    code
                }
            }
        }
    }

    fn oxc_pattern_can_hoist(&mut self, p: &ArrayPattern<'_>, kind: &VarType) -> bool {
        if !matches!(kind, VarType::Let | VarType::Const) {
            return false;
        }
        let elements_ok = p.elements.iter().all(|el| match el {
            None => true,
            Some(BindingPattern::BindingIdentifier(id)) => {
                self.oxc_binding_key(id.name.as_str()) >= crate::RENAMED_TAG
            }
            Some(BindingPattern::AssignmentPattern(ap)) => {
                matches!(&ap.left, BindingPattern::BindingIdentifier(id)
                    if self.oxc_binding_key(id.name.as_str()) >= crate::RENAMED_TAG)
            }
            _ => false,
        });
        let rest_ok = p.rest.as_ref().is_none_or(|r| {
            matches!(&r.argument, BindingPattern::BindingIdentifier(id)
                if self.oxc_binding_key(id.name.as_str()) >= crate::RENAMED_TAG)
        });
        elements_ok && rest_ok
    }

    fn oxc_bind_hoisted_array_pattern(
        &mut self,
        p: &ArrayPattern<'_>,
        elem_locals: &[Option<tarnik_ast::Name>],
        rest_local: Option<&tarnik_ast::Name>,
        kind: VarType,
    ) -> InstructionsList {
        let mut code = Vec::new();
        for (idx, element) in p.elements.iter().enumerate() {
            let Some(element) = element else { continue };
            let local = elem_locals[idx].as_ref().unwrap();
            let target = match element {
                BindingPattern::AssignmentPattern(ap) => {
                    let mut fallback = self.oxc_expression(&ap.right);
                    fallback.push(W::local_set(local));
                    code.extend([
                        W::local_get(local),
                        W::RefTest(WasmType::NullRef),
                        W::r#if(fallback, None),
                    ]);
                    &ap.left
                }
                other => other,
            };
            code.extend(self.oxc_pattern(target, vec![W::local_get(local)], kind.clone()));
            code.extend([W::ref_null_any(), W::local_set(local)]);
        }
        if let Some(rest) = &p.rest {
            let local = rest_local.unwrap();
            code.extend(self.oxc_pattern(&rest.argument, vec![W::local_get(local)], kind));
            code.extend([W::ref_null_any(), W::local_set(local)]);
        }
        code
    }

    fn oxc_array_pattern_iterator(
        &mut self,
        p: &ArrayPattern<'_>,
        source: &tarnik_ast::Name,
        kind: VarType,
        hoisted: Option<(&[Option<tarnik_ast::Name>], Option<&tarnik_ast::Name>)>,
    ) -> InstructionsList {
        let iterator = self
            .current_function()
            .add_local("$pattern_iterator", WasmType::Anyref);
        let next = self
            .current_function()
            .add_local("$pattern_next", WasmType::Anyref);
        let step = self
            .current_function()
            .add_local("$pattern_step", WasmType::Anyref);
        let value_local = self
            .current_function()
            .add_local("$pattern_value", WasmType::Anyref);
        let done = self
            .current_function()
            .add_local("$pattern_done", WasmType::I32);
        let mut code = vec![W::i32_const(1), W::local_set(&done)];
        let mut bindings = vec![
            W::local_get(source),
            // An elision calls next with the iterator itself.
            W::call(if p.elements.iter().any(Option::is_none) {
                "$get_iterator"
            } else {
                "$fs_loop_iterator"
            }),
            W::local_set(&iterator),
            W::ref_null_any(),
            W::local_set(source),
            W::local_get(&iterator),
            W::call("$get_iterator_next_method"),
            W::local_set(&next),
            W::i32_const(0),
            W::local_set(&done),
        ];
        for (idx, element) in p.elements.iter().enumerate() {
            if element.is_none() {
                self.ensure_pattern_elision_step();
            }
            let reference = if hoisted.is_some() {
                None
            } else {
                element
                    .as_ref()
                    .and_then(|p| self.oxc_with_pattern_reference(p, &kind))
                    .map(|(resolve, reference)| {
                        bindings.extend(resolve);
                        reference
                    })
            };
            bindings.extend(Self::pattern_iterator_step(
                &iterator,
                &next,
                &done,
                &step,
                &value_local,
                element.is_some(),
            ));
            if let Some(element) = element {
                if let Some((elem_locals, _)) = hoisted {
                    bindings.extend([
                        W::local_get(&value_local),
                        W::local_set(elem_locals[idx].as_ref().unwrap()),
                    ]);
                } else if let Some(reference) = reference {
                    bindings.extend(self.oxc_with_pattern_binding(
                        element,
                        vec![W::local_get(&value_local)],
                        &reference,
                    ));
                } else {
                    bindings.extend(self.oxc_pattern(
                        element,
                        vec![W::local_get(&value_local)],
                        kind.clone(),
                    ));
                }
            }
        }
        let rest_array = p.rest.as_ref().map(|rest| {
            let array = self
                .current_function()
                .add_local("$pattern_rest", WasmType::Anyref);
            let loop_label = format!("{array}_loop");
            let break_label = format!("{array}_break");
            let mut consume = vec![
                W::i32_const(0),
                W::call("$create_array"),
                W::local_set(&array),
            ];
            let mut iteration = vec![W::local_get(&done), W::br_if(&break_label)];
            iteration.extend(Self::pattern_iterator_step(
                &iterator,
                &next,
                &done,
                &step,
                &value_local,
                true,
            ));
            iteration.extend([
                W::local_get(&done),
                W::br_if(&break_label),
                W::local_get(&array),
                W::ref_cast(WasmType::r#ref("$Array")),
                W::local_get(&value_local),
                W::call("$fs_spread_append"),
                W::br(&loop_label),
            ]);
            consume.push(W::block(
                &break_label,
                Signature::default(),
                vec![W::r#loop(&loop_label, iteration)],
            ));
            consume.push(W::local_get(&array));
            if let Some((_, rest_local)) = hoisted {
                bindings.extend(consume);
                bindings.push(W::local_set(rest_local.unwrap()));
            } else {
                bindings.extend(self.oxc_pattern(&rest.argument, consume, kind));
            }
            array
        });
        code.extend(crate::finally::lower_with_completion(
            self.current_function(),
            bindings,
            |completion| {
                let mut cleanup = vec![
                    W::ref_null_any(),
                    W::local_set(source),
                    W::ref_null_any(),
                    W::local_set(&next),
                    W::ref_null_any(),
                    W::local_set(&step),
                    W::ref_null_any(),
                    W::local_set(&value_local),
                ];
                if let Some(array) = rest_array {
                    cleanup.extend([W::ref_null_any(), W::local_set(array)]);
                }
                if let Some((elem_locals, rest_local)) = hoisted {
                    let mut clear_hoisted = Vec::new();
                    for local in elem_locals.iter().flatten() {
                        clear_hoisted.extend([W::ref_null_any(), W::local_set(local)]);
                    }
                    if let Some(rest_local) = rest_local {
                        clear_hoisted.extend([W::ref_null_any(), W::local_set(rest_local)]);
                    }
                    if !clear_hoisted.is_empty() {
                        cleanup.extend([
                            W::local_get(completion),
                            W::r#if(clear_hoisted, None),
                        ]);
                    }
                }
                cleanup.extend([
                    W::local_get(&done),
                    W::I32Eqz,
                    W::r#if(
                        vec![
                            W::local_get(&iterator),
                            W::ref_null_any(),
                            W::local_set(&iterator),
                            W::local_get(completion),
                            W::i32_const(2),
                            W::I32Eq,
                            W::call("$fs_iterator_close"),
                        ],
                        Some(vec![W::ref_null_any(), W::local_set(&iterator)]),
                    ),
                ]);
                cleanup
            },
        ));
        code
    }

    fn oxc_rest_destructure(
        &mut self,
        start: i32,
        kind: VarType,
        p: &ArrayPattern<'_>,
    ) -> InstructionsList {
        let hoist = self.oxc_pattern_can_hoist(p, &kind);
        let elem_locals: Vec<Option<tarnik_ast::Name>> = if hoist {
            p.elements
                .iter()
                .map(|el| {
                    el.as_ref().map(|_| {
                        self.current_function()
                            .add_local("$rest_fast_el", WasmType::Anyref)
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        let rest_local = if hoist {
            p.rest.as_ref().map(|_| {
                self.current_function()
                    .add_local("$rest_fast_tail", WasmType::Anyref)
            })
        } else {
            None
        };
        let mut fast = Vec::new();
        for (idx, element) in p.elements.iter().enumerate() {
            let Some(element) = element else { continue };
            let read = vec![
                W::local_get("$arguments"),
                W::i32_const(start + idx as i32),
                W::call("$get_arguments_element"),
            ];
            if hoist {
                fast.extend(read);
                fast.push(W::local_set(elem_locals[idx].as_ref().unwrap()));
            } else {
                fast.extend(self.oxc_pattern(element, read, kind.clone()));
            }
        }
        if let Some(rest) = &p.rest {
            let read = vec![
                W::local_get("$arguments"),
                W::i32_const(start + p.elements.len() as i32),
                W::call("$get_arguments_rest"),
            ];
            if hoist {
                fast.extend(read);
                fast.push(W::local_set(rest_local.as_ref().unwrap()));
            } else {
                fast.extend(self.oxc_pattern(&rest.argument, read, kind.clone()));
            }
        }
        let source = self
            .current_function()
            .add_local("$pattern_source", WasmType::Anyref);
        let mut slow = vec![
            W::local_get("$arguments"),
            W::i32_const(start),
            W::call("$get_arguments_rest"),
            W::local_set(&source),
        ];
        slow.extend(self.oxc_array_pattern_iterator(
            p,
            &source,
            kind.clone(),
            hoist.then_some((elem_locals.as_slice(), rest_local.as_ref())),
        ));
        let mut code = vec![
            W::i32_const(i32::from(p.rest.is_some())),
            W::call("$fs_destructure_rest_guard"),
            W::r#if(fast, Some(slow)),
        ];
        if hoist {
            code.extend(self.oxc_bind_hoisted_array_pattern(
                p,
                &elem_locals,
                rest_local.as_ref(),
                kind,
            ));
        }
        code
    }

    fn oxc_elided_rest_length(&mut self, start: i32) -> InstructionsList {
        if start == 0 {
            return vec![
                W::local_get("$arguments"),
                W::ArrayLen,
                W::F64ConvertI32U,
                W::call("$new_number"),
            ];
        }
        let count = self.current_function().add_local("$rest_count", WasmType::I32);
        vec![
            W::local_get("$arguments"),
            W::ArrayLen,
            W::local_tee(&count),
            W::i32_const(start),
            W::I32LtU,
            W::r#if(vec![W::i32_const(start), W::local_set(&count)], None),
            W::local_get(&count),
            W::i32_const(start),
            W::I32Sub,
            W::F64ConvertI32U,
            W::call("$new_number"),
        ]
    }

    fn oxc_elided_rest_index(&mut self, start: i32, index: i32) -> InstructionsList {
        let slot = start + index;
        let result = self
            .current_function()
            .add_local("$rest_elem", WasmType::Anyref);
        let in_bounds = vec![
            W::local_get("$arguments"),
            W::i32_const(slot),
            W::call("$get_arguments_element"),
            W::local_set(&result),
        ];
        let slow_oob = vec![
            W::local_get("$arguments"),
            W::i32_const(start),
            W::call("$get_arguments_rest"),
            W::F64Const(index as f64),
            W::call("$new_number"),
            W::call("$get_property_or_array_value"),
            W::local_set(&result),
        ];
        let slow = vec![
            W::local_get("$arguments"),
            W::ArrayLen,
            W::i32_const(slot),
            W::I32GtU,
            W::r#if(in_bounds.clone(), Some(slow_oob)),
        ];
        vec![
            W::global_get("$fs_array_indexed_prototype_clean"),
            W::r#if(in_bounds, Some(slow)),
            W::local_get(&result),
            W::ref_null_any(),
            W::local_set(&result),
        ]
    }
    fn oxc_variable(&mut self, s: &VariableDeclaration<'_>) -> InstructionsList {
        let mut c = vec![];
        let split = s.kind == VariableDeclarationKind::Var && s.declarations.len() > 1
            && self.can_split_expression_sequence();
        let mut ends = Vec::new();
        for d in &s.declarations {
            if matches!(s.kind, VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing) {
                let BindingPattern::BindingIdentifier(id) = &d.id else { unreachable!("resource head binding") };
                let resources = self.resource_stack_locals.last().expect("resource head scope").clone();
                let key = self.oxc_binding_key(id.name.as_str());
                let selected = self.current_function().add_local("$resource_value", WasmType::Anyref);
                c.extend(self.oxc_named_expression(d.init.as_ref().unwrap(), Some(id.name.as_str())));
                c.push(W::local_set(&selected));
                c.extend([W::local_get(&resources), W::local_get(&selected)]);
                if s.kind == VariableDeclarationKind::AwaitUsing {
                    c.extend([W::call("$fs_async_resource_scope_add_await"), W::local_set(&selected)]);
                } else if self.resource_stack_async.last().copied().unwrap_or(false) {
                    c.extend([W::call("$fs_async_resource_scope_add_sync"), W::local_set(&selected)]);
                } else { c.push(W::call("$fs_add_disposable_resource")); }
                c.extend([W::local_get("$scope"), self.module.data_address(key), W::local_get(&selected), W::i32_const(VarType::Const.to_i32()),
                    W::call("$declare_variable"), W::ref_null_any(), W::local_set(&selected)]);
                continue;
            }

            let kind = match s.kind {
                VariableDeclarationKind::Let => VarType::Let,
                VariableDeclarationKind::Const => VarType::Const,
                _ => VarType::Var,
            };
            let script_var = matches!(kind, VarType::Var) && (self.current_function().name == "init" || self.current_function().locals.contains_key(tarnik_ast::NameText::new("$__oxc_script_completion")));
            if script_var && d.init.is_none() { continue; }
            if let BindingPattern::BindingIdentifier(id) = &d.id {
                let key = if s.kind == VariableDeclarationKind::Var {
                    self.oxc_key(id.name.as_str())
                } else {
                    self.oxc_binding_key(id.name.as_str())
                };
                let mut value = d.init.as_ref().map_or_else(
                    || vec![W::ref_null_any()],
                    |e| self.oxc_named_expression(e, Some(id.name.as_str())),
                );
                // A value whose code ends after the value, such as an array or
                // object literal releasing its temporary (`ref.null`,
                // `local.set`), would read as part of the kind argument: the
                // declaration would neither hoist nor resolve to a slot. Pass
                // such a value through a local.
                let trailing = value.last().is_some_and(|last| tarnik_ast::cursor::stack_effect(&self.module, last).1 == 0);
                let saved = if trailing || d.init.as_ref().is_some_and(|init| self.oxc_suspends() || initializer_contains_spread(init)) {
                    let saved = self
                        .current_function()
                        .add_local("$declaration_value", WasmType::Anyref);
                    c.append(&mut value);
                    c.push(W::local_set(&saved));
                    value.push(W::local_get(&saved));
                    Some(saved)
                } else {
                    None
                };
                c.extend([W::local_get("$scope"), self.module.data_address(key)]);
                c.extend(value);
                if script_var { c.push(W::call("$assign_variable")); }
                else {
                c.extend([
                    W::i32_const(
                        if d.init.is_none() && s.kind == VariableDeclarationKind::Var {
                            crate::VAR_WITHOUT_INITIALIZER
                        } else {
                            kind.to_i32()
                        },
                    ),
                    W::call("$declare_variable"),
                ]);
                }
                // A var initializer can follow a call that read or wrote the
                // hoisted binding. Discard its old copy after initialization.
                if let Some((_, global)) = self.module_vars.get(&key) {
                    c.extend([
                        W::i32_const(0),
                        W::global_set(format!("{global}_hit")),
                        W::ref_null_any(),
                        W::global_set(global.as_str()),
                    ]);
                }
                if let Some(saved) = saved {
                    c.extend([W::ref_null_any(), W::local_set(saved)]);
                }
            } else {
                let value = self.oxc_expression(d.init.as_ref().expect("pattern initializer"));
                c.extend(self.oxc_pattern(&d.id, value, kind));
            }
            if split { ends.push(c.len()); }
        }
        if split && tarnik_ast::instruction_count(&c) >= crate::SPLIT_BODY_INSTRUCTIONS {
            let mut instructions = c.into_iter();
            let mut start = 0;
            return ends.into_iter().map(|end| {
                let code = instructions.by_ref().take(end - start).collect();
                start = end;
                W::block(crate::SPLIT_BLOCK_LABEL, Signature::default(), code)
            }).collect();
        }
        c
    }
    pub(crate) fn oxc_island_assignment(&mut self, e: &AssignmentExpression<'_>, rhs: impl FnOnce(&mut Self, Option<&str>) -> InstructionsList) -> Option<InstructionsList> {
        if !e.operator.is_assign() { return None; }
        let target = assignment_target(&e.left)?;
        match target {
            Target::Identifier(_) => {}
            Target::Named(object, _) if simple_island_expression(object) => {}
            Target::Computed(object, key) if simple_island_expression(object) && simple_island_expression(key) => {}
            _ => return None,
        }
        let inferred = inferred_target_name(&e.left, e.span.start);
        let value = self.current_function().add_local("$assigned_class", WasmType::Anyref);
        let (mut code, _, write) = self.oxc_reference(target, &value, false);
        code.extend(rhs(self, inferred));
        code.push(W::local_set(&value));
        code.extend(write);
        code.extend([W::local_get(&value), W::ref_null_any(), W::local_set(&value)]);
        Some(code)
    }

    fn oxc_reference(
        &mut self,
        target: Target<'_, '_>,
        value: &str,
        will_read: bool,
    ) -> (InstructionsList, InstructionsList, InstructionsList) {
        match target {
            Target::Identifier(name) => {
                let sym = self.interner.get_or_intern(name);
                let global = self.with_depth == 0 && sym != offscript_interner::Sym::ARGUMENTS
                    && self
                        .nested_names
                        .as_ref()
                        .is_some_and(|names| !names.contains(&sym));
                let key = self.oxc_binding_key(name);
                let reference = self
                    .current_function()
                    .add_local("$reference", WasmType::ref_null("$Scope"));
                let mut resolve = Vec::with_capacity(4);
                if !global {
                    resolve.push(W::local_get("$scope"));
                }
                resolve.extend([
                    self.module.data_address(key),
                    W::call(if global {
                        "$fs_global_resolve_binding"
                    } else {
                        "$fs_resolve_binding"
                    }),
                    W::local_set(&reference),
                ]);
                let mut read = vec![W::local_get(&reference), self.module.data_address(key)];
                let mut write = vec![W::local_get(&reference), self.module.data_address(key),
                    W::local_get(value), W::call("$fs_put_binding_reference")];
                if let Some((helper, global)) = self.module_vars.get(&key) {
                    read.push(W::call(helper.as_str()));
                    // Publish after PutValue: a TDZ error leaves the cache cold.
                    write.extend([
                        W::local_get(value),
                        W::global_set(global.as_str()),
                        W::i32_const(1),
                        W::global_set(format!("{global}_hit")),
                    ]);
                } else {
                    read.push(W::call("$fs_get_binding_reference"));
                }
                (resolve, read, write)
            }
            Target::Private(object, name) => {
                let sym = self.interner.get_or_intern(name);
                let (depth, slot) = self
                    .resolve_private_name(sym)
                    .expect("validated private name");
                let receiver = self
                    .current_function()
                    .add_local("$private_receiver", WasmType::Anyref);
                let mut prefix = self.oxc_expression(object);
                prefix.push(W::local_set(&receiver));
                let mut read = vec![W::local_get(&receiver)];
                read.extend(self.private_environment_instructions(depth));
                read.extend([W::i32_const(slot), W::call("$fs_get_private_field")]);
                let mut write = vec![W::local_get(&receiver)];
                write.extend(self.private_environment_instructions(depth));
                write.extend([
                    W::i32_const(slot),
                    W::local_get(value),
                    W::call("$fs_set_private_field"), W::Drop,
                ]);
                (prefix, read, write)
            }
            Target::Named(object, name) => {
                let receiver = self
                    .current_function()
                    .add_local("$receiver", WasmType::Anyref);
                if matches!(object, Expression::Super(_)) {
                    let key = self.oxc_key(name);
                    return (
                        [
                            self.oxc_super_guard(),
                            vec![W::call("$get_super"), W::local_set(&receiver)],
                        ]
                        .concat(),
                        vec![
                            W::local_get(&receiver),
                            self.module.data_address(key),
                            self.oxc_super_receiver(),
                            W::call("$fs_get_named_property_with_receiver"),
                        ],
                        vec![
                            W::local_get(&receiver),
                            self.module.data_address(key),
                            self.oxc_super_receiver(),
                            W::local_get(value),
                            W::call("$fs_set_named_super_property"),
                        ],
                    );
                }
                let mut prefix = self.oxc_expression(object);
                prefix.push(W::local_set(&receiver));
                let key = self.oxc_key(name);
                (
                    prefix,
                    vec![
                        W::local_get(&receiver),
                        self.module.data_address(key),
                        W::call("$fs_read_named_property"),
                    ],
                    vec![
                        W::local_get(&receiver),
                        self.module.data_address(key),
                        W::local_get(value),
                        W::call("$set_property_value"),
                    ],
                )
            }
            Target::Computed(object, expression) => {
                // Preserve numeric keys for the runtime array fast path. Only
                // compound reads/updates must convert object keys before the
                // RHS and share that converted key with the subsequent write.
                let receiver = self
                    .current_function()
                    .add_local("$receiver", WasmType::Anyref);
                let key = self.current_function().add_local("$key", WasmType::Anyref);
                if matches!(object, Expression::Super(_)) {
                    let mut prefix = self.oxc_super_guard();
                    prefix.extend(self.oxc_expression(expression));
                    prefix.extend([W::local_set(&key), W::call("$get_super"), W::local_set(&receiver)]);
                    if will_read {
                        prefix.extend([W::local_get(&key), W::call("$ToPropertyKey"), W::local_set(&key)]);
                    }
                    let mut write = vec![W::local_get(&receiver), W::local_get(&key)];
                    if !will_read { write.push(W::call("$ToPropertyKey")); }
                    write.extend([self.oxc_super_receiver(), W::local_get(value), W::call("$fs_set_super_property")]);
                    return (
                        prefix,
                        vec![
                            W::local_get(&receiver),
                            W::local_get(&key),
                            self.oxc_super_receiver(),
                            W::call("$fs_get_property_with_receiver"),
                        ],
                        write,
                    );
                }
                let enumeration = self.oxc_is_enumerated_key(expression);
                let symbol = !enumeration && self.oxc_symbol_key(object, expression);
                let mut prefix = self.oxc_expression(object);
                prefix.push(W::local_set(&receiver));
                prefix.extend(self.oxc_expression(expression));
                prefix.push(W::local_set(&key));
                if will_read && !primitive_key(expression) {
                    prefix.extend([W::local_get(&receiver), W::local_get(&key),
                        W::call("$fs_reference_key"), W::local_set(&key)]);
                }
                if symbol {
                    self.module_symbol_helpers |= crate::SYMBOL_STORE;
                    if will_read {
                        self.module_symbol_helpers |= crate::SYMBOL_READ;
                    }
                }
                (
                    prefix,
                    vec![
                        W::local_get(&receiver),
                        W::local_get(&key),
                        W::call(if enumeration {
                            "$fs_read_enumerated"
                        } else if symbol && will_read {
                            "$fs_symbol_read"
                        } else {
                            "$get_property_or_array_value"
                        }),
                    ],
                    vec![
                        W::local_get(&receiver),
                        W::local_get(&key),
                        W::local_get(value),
                        W::call(if enumeration {
                            "$fs_write_enumerated"
                        } else if symbol {
                            "$fs_symbol_store"
                        } else {
                            "$set_property_or_array_value"
                        }),
                    ],
                )
            }
        }
    }
    // A typed installer import has a Wasm calling convention and no JS
    // function value. Preserve its ordinary lowering in either call here.
    fn can_project_query(&self, view: &crate::intrinsics::own_queries::Projection<'_, '_>) -> bool {
        let Some(lookup) = self.prelude_call else { return true };
        let typed = |callee: &Expression<'_>| {
            matches!(callee, Expression::Identifier(id) if lookup(id.name.as_str()).is_some())
        };
        !typed(&view.call.callee)
            && !matches!(&view.tail, crate::intrinsics::own_queries::Tail::Guard { has, .. } if typed(has))
    }
    fn oxc_own_projection(&mut self, view: crate::intrinsics::own_queries::Projection<'_, '_>) -> InstructionsList {
        use crate::intrinsics::own_queries::Tail;
        let value = self.current_function().add_local("$query_value", WasmType::Anyref);
        let state = self.current_function().add_local("$query_state", WasmType::I32);
        let (mut c, func, receiver, _) = self.oxc_callee(&view.call.callee);
        c.extend([W::local_get(func), receiver]);
        c.extend(self.oxc_expression(view.target));
        let key = if let Expression::StringLiteral(s) = view.key { s.value.as_str().filter(|k| !k.is_empty()) } else { None };
        if key.is_some() { c.push(W::ref_null_any()); } else { c.extend(self.oxc_expression(view.key)); }
        c.push(if let Some(key) = key { let name=self.oxc_key(key); self.module.data_address(name) } else { W::i32_const(0) });
        c.extend([W::i32_const(view.getter as i32), W::call("$fs_own_view"), W::local_set(&value),
            W::global_get("$fs_own_view_state"), W::local_set(&state)]);
        let test = match &view.tail { Tail::Field => None, Tail::Conditional{test,..} | Tail::Guard{test,..} => Some(*test) };
        if let Some(test) = test {
            // Even a shadowed or accessor-backed "undefined" is evaluated in order.
            c.push(W::local_get(&value));
            c.extend(self.oxc_expression(test));
            c.extend([W::local_get(&state), W::call("$fs_view_different"), W::I32Eqz]);
            let mut absent = match &view.tail {
                Tail::Conditional {absent,..} => self.oxc_expression(absent),
                _ => vec![W::i32_const(0), W::RefI31],
            };
            absent.push(W::r#return());
            c.push(W::r#if(absent,None));
        }
        if let Tail::Guard {has,expected,..} = view.tail {
            let (read,callee,this,_) = self.oxc_callee(has);
            c.extend(read);
            c.extend([W::local_get(callee),this,W::local_get(&value),W::local_get(&state),
                W::call("$fs_view_has_value"), W::local_set(&value), W::global_get("$fs_own_view_state"),
                W::I32Eqz, W::r#if(vec![W::local_get(&value), W::r#return()],None), W::local_get(value)]);
            c.extend(self.oxc_expression(expected));
            c.push(W::call("$fs_view_equal"));
        } else {
            c.extend([W::local_get(value),W::local_get(state),W::i32_const(view.getter as i32),W::call("$fs_view_field")]);
        }
        c.push(W::r#return());
        c
    }

    fn oxc_return(&mut self, expression: &Expression<'_>) -> InstructionsList {
        if let Some(target) = (self.tail_call_barrier_depth == 0)
            .then(|| {
                self.tail_self_targets
                    .last()
                    .and_then(|target| target.as_ref())
                    .map(|target| target.function.clone())
            })
            .flatten()
        {
            return self.oxc_tail_return(expression, &target);
        }
        let mut code = self.oxc_expression(expression);
        if self.in_async_generator() { code.push(self.await_marker(true)); }
        code.push(W::r#return());
        code
    }
    fn oxc_tail_return(&mut self, expression: &Expression<'_>, target: &str) -> InstructionsList {
        match expression {
            Expression::ParenthesizedExpression(e) => self.oxc_tail_return(&e.expression, target),
            Expression::CallExpression(e) => self.oxc_call(e, Some(target)),
            Expression::TaggedTemplateExpression(e) => self.oxc_tagged(e, Some(target)),
            Expression::ConditionalExpression(e) => {
                let mut code = self.oxc_expression(&e.test);
                code.push(W::call("$cast_ref_to_i32_bool"));
                let yes = self.oxc_tail_return(&e.consequent, target);
                let no = self.oxc_tail_return(&e.alternate, target);
                code.push(W::r#if(yes, Some(no)));
                code
            }
            Expression::SequenceExpression(e) => {
                let (last, before) = e.expressions.split_last().unwrap();
                let mut code = vec![];
                for item in before {
                    code.extend(self.oxc_expression(item));
                    code.push(W::Drop);
                }
                code.extend(self.oxc_tail_return(last, target));
                code
            }
            Expression::LogicalExpression(e) => {
                let value = self
                    .current_function()
                    .add_local("$tail_lhs", WasmType::Anyref);
                let mut code = self.oxc_expression(&e.left);
                code.extend([W::local_set(&value), W::local_get(&value)]);
                code.push(W::call(if e.operator == L::Coalesce {
                    "$is_null_or_undefined"
                } else {
                    "$cast_ref_to_i32_bool"
                }));
                if e.operator == L::Or {
                    code.push(W::I32Eqz);
                }
                let rhs = self.oxc_tail_return(&e.right, target);
                code.push(W::r#if(
                    rhs,
                    Some(vec![W::local_get(&value), W::r#return()]),
                ));
                code
            }
            _ => {
                let mut code = self.oxc_expression(expression);
                code.push(W::r#return());
                code
            }
        }
    }
    fn oxc_array(&mut self, a: &ArrayExpression<'_>) -> InstructionsList {
        // Evaluate before allocating, as with shaped object literals. The
        // unfinished Array cannot escape, and array.new_fixed initializes its
        // backing once instead of filling holes and then storing every value.
        // Bound the extra value locals; spreads retain their iterator path.
        if !self.prelude && !a.elements.is_empty() && a.elements.len() <= 16
            && !a.elements.iter().any(|e| matches!(e, ArrayExpressionElement::SpreadElement(_)))
        {
            let mut code = Vec::new();
            let mut values = Vec::with_capacity(a.elements.len());
            for element in &a.elements {
                if matches!(element, ArrayExpressionElement::Elision(_)) {
                    values.push(None);
                } else {
                    let value = self.current_function().add_local("$literal_element", WasmType::Anyref);
                    code.extend(self.oxc_expression(element.as_expression().unwrap()));
                    code.push(W::local_set(&value));
                    values.push(Some(value));
                }
            }
            // Preserve the existing capacity/growth policy, including holes
            // beyond the logical length. No later resize can reveal nulls.
            let capacity = values.len() | 3;
            for index in 0..capacity {
                if let Some(Some(value)) = values.get(index) {
                    code.push(W::local_get(value));
                } else {
                    code.extend([W::i32_const(3), W::ref_i31()]);
                }
            }
            code.extend([
                W::ArrayNewFixed("$AnyrefArray".into(), capacity as u16),
                W::i32_const(values.len() as i32),
                W::call("$fs_array_from_literal"),
            ]);
            for value in values.iter().flatten() {
                code.extend([W::ref_null_any(), W::local_set(value)]);
            }
            return code;
        }
        let spread = a
            .elements
            .iter()
            .any(|e| matches!(e, ArrayExpressionElement::SpreadElement(_)));
        let array = self
            .current_function()
            .add_local("$literal_array", WasmType::ref_null("$Array"));
        let value = self
            .current_function()
            .add_local("$literal_element", WasmType::Anyref);
        let mut code = vec![
            W::i32_const(if spread { 0 } else { a.elements.len() as i32 }),
            W::call("$create_array"),
            W::local_set(&array),
        ];
        let data = (!spread
            && a.elements
                .iter()
                .any(|e| !matches!(e, ArrayExpressionElement::Elision(_))))
        .then(|| {
            self.current_function()
                .add_local("$literal_array_data", WasmType::ref_null("$AnyrefArray"))
        });
        if let Some(data) = &data {
            code.extend([
                W::local_get(&array),
                W::ref_cast(WasmType::r#ref("$Array")),
                W::struct_get("$Array", "$array"),
                W::local_set(data),
            ]);
        }
        for (index, element) in a.elements.iter().enumerate() {
            if !spread && matches!(element, ArrayExpressionElement::Elision(_)) {
                continue;
            }
            let (selected, helper) = match element {
                ArrayExpressionElement::Elision(_) => {
                    (vec![W::ref_null_any()], "$fs_spread_append_hole")
                }
                ArrayExpressionElement::SpreadElement(e) => {
                    (self.oxc_expression(&e.argument), "$fs_spread_into_array")
                }
                e => (
                    self.oxc_expression(e.as_expression().unwrap()),
                    "$fs_spread_append",
                ),
            };
            code.extend(selected);
            code.push(W::local_set(&value));
            if spread {
                code.extend([W::local_get(&array), W::ref_cast(WasmType::r#ref("$Array"))]);
                if helper != "$fs_spread_append_hole" {
                    code.push(W::local_get(&value));
                }
                code.push(W::call(helper));
            } else {
                code.extend([
                    W::local_get(data.as_ref().unwrap()),
                    W::ref_cast(WasmType::r#ref("$AnyrefArray")),
                    W::i32_const(index as i32),
                    W::local_get(&value),
                    W::array_set("$AnyrefArray"),
                ]);
            }
            code.extend([W::ref_null_any(), W::local_set(&value)]);
        }
        if let Some(data) = data {
            code.extend([
                W::ref_null(WasmType::ref_null("$AnyrefArray")),
                W::local_set(data),
            ]);
        }
        code.extend([
            W::local_get(&array),
            W::ref_null(WasmType::ref_null("$Array")),
            W::local_set(&array),
        ]);
        code
    }
    fn oxc_object(&mut self, o: &ObjectExpression<'_>) -> InstructionsList {
        self.oxc_object_values(o, |translator, _, p, inferred| {
            if let (Expression::ClassExpression(class), Some(inferred)) = (p.value.get_inner_expression(), inferred) {
                (translator.oxc_class_with_key(class, None, Some(inferred)), true)
            } else { (translator.oxc_object_value(p), false) }
        })
    }

    fn oxc_object_value(&mut self, p: &ObjectProperty<'_>) -> InstructionsList {
        if p.method || p.kind != PropertyKind::Init {
            let Expression::FunctionExpression(f) = &p.value else { unreachable!() };
            let native = Function {
                params: &f.params, body: f.body.as_deref(), expression: None, arrow: false,
                suspension: u8::from(f.generator) | (u8::from(f.r#async) << 1),
            };
            let mut code = self.oxc_closure(&native, p.span.start, false);
            if !f.generator { code.push(W::call("$fs_nonconstructible_without_prototype")); }
            code
        } else { self.oxc_expression(&p.value) }
    }

    pub(crate) fn oxc_object_values(&mut self, o: &ObjectExpression<'_>, mut value_code: impl FnMut(&mut Self, usize, &ObjectProperty<'_>, Option<crate::oxc_classes::InferredKey>) -> (InstructionsList, bool)) -> InstructionsList {
        if let Some(code) = self.oxc_shaped_literal(o, &mut value_code) {
            return code;
        }
        let capacity = o
            .properties
            .iter()
            .filter(|p| {
                !matches!(p,
            ObjectPropertyKind::ObjectProperty(p) if !p.method && p.kind == PropertyKind::Init
                && !p.shorthand && !p.computed && p.key.is_specific_static_name("__proto__"))
            })
            .count();
        let (mut code, defined) = match self.oxc_layout_prefix(o, capacity, &mut value_code) {
            // The whole literal: its object stays on the operand stack.
            Some((code, defined)) if defined == o.properties.len() => return code,
            Some(prefix) => prefix,
            None => (vec![W::i32_const(capacity as i32), W::call("$create_object_literal")], 0),
        };
        let target = self
            .current_function()
            .add_local("$literal_object", WasmType::ref_null("$Object"));
        let value = self
            .current_function()
            .add_local("$literal_value", WasmType::Anyref);
        code.push(W::local_set(&target));
        // Computed keys are retained only until that property's definition.
        let mut key_local: Option<tarnik_ast::Name> = None;
        for (index, property) in o.properties.iter().enumerate().skip(defined) {
            let ObjectPropertyKind::ObjectProperty(p) = property else {
                let ObjectPropertyKind::SpreadProperty(p) = property else {
                    unreachable!()
                };
                code.extend(self.oxc_expression(&p.argument));
                code.extend([
                    W::local_set(&value),
                    W::local_get(&target),
                    W::ref_cast(WasmType::r#ref("$Object")),
                    W::local_get(&value),
                    W::call("$fs_copy_literal_spread"),
                    W::ref_null_any(),
                    W::local_set(&value),
                ]);
                continue;
            };
            let key = self.oxc_static_property_key(&p.key, p.computed);
            let named = key.is_some();
            if !named {
                key_local.get_or_insert_with(|| {
                    self.current_function()
                        .add_local("$literal_key", WasmType::Anyref)
                });
                code.extend(self.oxc_expression(p.key.as_expression().unwrap()));
                code.extend([
                    W::call("$ToPropertyKey"),
                    W::local_set(key_local.as_ref().unwrap()),
                ]);
            }
            let method = p.method || p.kind != PropertyKind::Init;
            let prototype =
                named && !method && !p.shorthand && p.key.is_specific_static_name("__proto__");
            let inferred = (!method && !prototype && matches!(p.value.get_inner_expression(), Expression::ClassExpression(c) if c.id.is_none()))
                .then(|| key.map(crate::oxc_classes::InferredKey::Static).unwrap_or_else(|| crate::oxc_classes::InferredKey::Local(key_local.as_ref().unwrap().clone())));
            let (selected, named_before_initialization) = value_code(self, index, p, inferred);
            code.extend(selected);
            code.push(W::local_set(&value));
            let anonymous = matches!(p.value.get_inner_expression(), Expression::ClassExpression(c) if c.id.is_none())
                || matches!(p.value.get_inner_expression(), Expression::FunctionExpression(f) if f.id.is_none())
                || matches!(
                    p.value.get_inner_expression(),
                    Expression::ArrowFunctionExpression(_)
                );
            if !method && !prototype && anonymous && !named_before_initialization {
                code.extend([
                    W::local_get(&value),
                    W::ref_cast(WasmType::r#ref("$Function")),
                ]);
                if let Some(key) = key {
                    code.extend([self.module.data_address(key), W::call("$offset_to_string")]);
                } else {
                    code.push(W::local_get(key_local.as_ref().unwrap()));
                }
                code.extend([W::i32_const(0), W::call("$fs_literal_function_name")]);
            }
            code.extend([
                W::local_get(&target),
                W::ref_cast(WasmType::r#ref("$Object")),
            ]);
            if prototype {
                code.extend([W::local_get(&value), W::call("$fs_set_literal_prototype")]);
            } else {
                if let Some(key) = key {
                    code.push(self.module.data_address(key));
                } else {
                    code.push(W::local_get(key_local.as_ref().unwrap()));
                }
                code.push(W::local_get(&value));
                if method {
                    code.push(W::ref_cast(WasmType::r#ref("$Function")));
                    if p.kind != PropertyKind::Init {
                        code.push(W::i32_const(i32::from(p.kind == PropertyKind::Set)));
                        code.push(W::call(if named {
                            "$fs_define_literal_accessor_named"
                        } else {
                            "$fs_define_literal_accessor"
                        }));
                    } else {
                        code.push(W::call(if named {
                            "$fs_define_literal_method_named"
                        } else {
                            "$fs_define_literal_method"
                        }));
                    }
                } else {
                    code.push(W::call(if named {
                        "$fs_define_literal_named"
                    } else {
                        "$fs_define_literal_property"
                    }));
                }
            }
            code.extend([W::ref_null_any(), W::local_set(&value)]);
            if !named {
                code.extend([W::ref_null_any(), W::local_set(key_local.as_ref().unwrap())]);
            }
        }
        code.extend([
            W::local_get(&target),
            W::ref_null(WasmType::ref_null("$Object")),
            W::local_set(&target),
        ]);
        code
    }
    /// The leading properties of a literal that `oxc_shaped_literal` does not
    /// take, up to the first spread, computed or repeated name or `__proto__:`:
    /// data properties, methods and accessors. Their values are evaluated in
    /// order onto the operand stack, as call arguments are (`oxc_arguments`),
    /// then one call makes the object with its layout's cached shape. Nothing can
    /// reach the object, its methods or its accessors before the literal
    /// completes, so making it after these values is not observable; neither is
    /// a method's [[HomeObject]], which that call sets. The caller defines the
    /// other properties one by one. Leaves the object on the stack and returns
    /// how many properties it holds.
    ///
    /// A site adds no locals (one for an accessor whose halves are apart), so
    /// functions full of such literals stay smaller than with a call per
    /// property. Only for ordinary functions: a coroutine cannot keep operands
    /// across a suspension, and top-level code runs once, so a cached shape
    /// gains nothing.
    fn oxc_layout_prefix(&mut self, o: &ObjectExpression<'_>, capacity: usize, value_code: &mut impl FnMut(&mut Self, usize, &ObjectProperty<'_>, Option<crate::oxc_classes::InferredKey>) -> (InstructionsList, bool)) -> Option<(InstructionsList, usize)> {
        use tarnik_ast::Global;
        const GET: u8 = 1;
        const SET: u8 = 2;
        // A larger literal starts with property entries, not a shape.
        if self.layout_operands + capacity > LAYOUT_KEYS || self.suspending_function_stack.last() != Some(&false) { return None; }
        // Values follow each key's first occurrence. Track the accessor
        // halves by slot and borrow names from the interner only as needed.
        let mut keys: Vec<(i32, u8)> = Vec::with_capacity(capacity);
        let mut parts = Vec::with_capacity(capacity);
        for property in &o.properties {
            let ObjectPropertyKind::ObjectProperty(p) = property else { break };
            let half = match p.kind { PropertyKind::Init => 0, PropertyKind::Get => GET, PropertyKind::Set => SET };
            if p.computed { break; }
            if half == 0 && !p.method && !p.shorthand && p.key.is_specific_static_name("__proto__") { break; }
            // Use the same spelling for the key and the function name.
            // A number such as 1e21 needs JavaScript's formatting.
            let symbol = match &p.key {
                PropertyKey::StaticIdentifier(_) | PropertyKey::StringLiteral(_) => {
                    self.oxc_property_symbol(&p.key.static_name().unwrap())
                }
                PropertyKey::NumericLiteral(n) => {
                    use oxc_syntax::number::ToJsString;
                    self.interner.get_or_intern(n.value.to_js_string().as_str())
                }
                _ => break,
            };
            if self.interner.resolve_expect(symbol).utf16().is_empty() { break; }
            let key = self.add_symbol(symbol);
            if key <= 0 { break; }
            let slot = match keys.iter().position(|(known, _)| *known == key) {
                // The other half of an accessor joins the first one's slot.
                Some(slot) if half != 0 && keys[slot].1 != 0 && keys[slot].1 & half == 0 => { keys[slot].1 |= half; slot }
                Some(_) => break,
                None => { keys.push((key, half)); keys.len() - 1 }
            };
            parts.push((slot, symbol));
        }
        // One data property or method is no cheaper this way.
        if keys.len() < 2 && keys.first().is_none_or(|(_, halves)| *halves == 0) { return None; }

        let mut code = Vec::new();
        // The accessors made so far whose other half is not the next property.
        let mut apart: Vec<(usize, tarnik_ast::Name)> = Vec::new();
        // The keys whose functions take the object as their [[HomeObject]].
        let mut homes = 0u64;
        // How many keys have their value on the stack.
        let mut made = 0;
        let defined = parts.len();
        for (index, &(slot, symbol)) in parts.iter().enumerate() {
            let ObjectPropertyKind::ObjectProperty(p) = &o.properties[index] else { unreachable!() };
            let key = keys[slot].0;
            // A second half completes an accessor that is already a value.
            let second = slot < made;
            made = made.max(slot + 1);
            let separate = if second {
                apart.iter().find(|(other, _)| *other == slot).map(|(_, local)| local)
            } else { None };
            code.extend(separate.map(W::local_get));
            let class = matches!(p.value.get_inner_expression(), Expression::ClassExpression(c) if c.id.is_none());
            let inferred = (class && !p.method && p.kind == PropertyKind::Init).then_some(crate::oxc_classes::InferredKey::Static(key));
            // At a call, earlier operands may need stack-map slots. Charge
            // enclosing literals too, so a nested expression cannot multiply
            // the spill area of a recursive function. Count the current slot
            // as well, reserving space for a separated accessor pair.
            self.layout_operands += made;
            let (selected, named_before_initialization) = value_code(self, index, p, inferred);
            self.layout_operands -= made;
            code.extend(selected);
            match p.kind {
                PropertyKind::Init => {
                    if p.method { homes |= 1 << slot; }
                    let anonymous = class
                        || matches!(p.value.get_inner_expression(), Expression::FunctionExpression(f) if f.id.is_none())
                        || matches!(p.value.get_inner_expression(), Expression::ArrowFunctionExpression(_));
                    if p.method || (anonymous && !named_before_initialization) {
                        let length = self.interner.resolve_expect(symbol).utf16().len();
                        code.extend(self.oxc_literal_name(key, length));
                    }
                }
                PropertyKind::Get | PropertyKind::Set => {
                    homes |= 1 << slot;
                    let prefix = if p.kind == PropertyKind::Get { "get " } else { "set " };
                    let name = self.interner.resolve_expect(symbol);
                    let units = prefix.encode_utf16().chain(name.utf16().iter().copied()).collect::<Vec<_>>();
                    code.extend(self.oxc_units(units.into_iter()));
                    if second {
                        code.push(W::call("$fs_literal_accessor_pair"));
                        if let Some(local) = separate { code.extend([W::Drop, W::ref_null_any(), W::local_set(local)]); }
                    } else {
                        code.extend([W::i32_const(i32::from(p.kind == PropertyKind::Set)), W::call("$fs_literal_accessor")]);
                        // Later values cover this one on the stack: keep the
                        // accessor at hand for a half that comes after them.
                        if keys[slot].1 == (GET | SET) && parts[index + 1].0 != slot {
                            let local = self.current_function().add_local("$literal_accessor", WasmType::Anyref);
                            code.push(W::local_tee(&local));
                            apart.push((slot, local));
                        }
                    }
                }
            }
        }

        let count = keys.len();
        // A complete literal keeps oxc_shaped_literal's capacity; one that
        // goes on keeps create_object_literal's.
        let slots = if defined == o.properties.len() {
            if matches!(count, 1 | 3) { count + 1 } else { count }
        } else { (capacity + 1) & !1 };
        code.extend((count..slots).map(|_| W::ref_null_any()));
        code.push(W::ArrayNewFixed("$PropertyValuesArray".into(), slots as u16));

        let accessors = keys.iter().enumerate().fold(0u64, |mask, (slot, (_, halves))| mask | u64::from(*halves != 0) << slot);
        // One global per layout and module: its shape depends on nothing else,
        // and whichever literal runs first makes it for all of them.
        let layout: (Vec<i32>, u64) = (keys.iter().map(|(key, _)| *key).collect(), accessors);
        let known = self.layout_sites.get(&layout).cloned();
        let site = known.unwrap_or_else(|| {
            let site = format!("$fs_new_site_{}_{}", self.tagged_template_namespace, self.new_sites);
            self.new_sites += 1;
            self.module.globals.insert(site.clone().into(), Global {
                name: site.clone().into(), ty: WasmType::ref_null("$PropertyShape"),
                init: vec![W::RefNull(WasmType::ref_null("$PropertyShape"))], mutable: true,
            });
            self.layout_sites.insert(layout, site.clone());
            site
        });
        let mut init: InstructionsList = keys.iter().map(|(key, _)| self.module.data_address(*key)).collect();
        init.extend([
            W::ArrayNewFixed("$I32Array".into(), count as u16), W::I64Const(accessors as i64),
            W::call("$fs_literal_layout"), W::global_set(&site),
        ]);
        code.extend([
            W::global_get(&site), W::ref_test(WasmType::NullRef), W::r#if(init, None),
            W::global_get(&site), W::ref_cast(WasmType::r#ref("$PropertyShape")), W::i32_const(count as i32),
        ]);
        if homes == 0 {
            code.push(W::call("$fs_object_with_site_shape"));
        } else {
            code.extend([W::I64Const(homes as i64), W::call("$fs_object_with_literal_methods")]);
        }
        Some((code, defined))
    }
    /// Names the function on the stack after a literal's property. The string
    /// is a constant that `constant_strings` can share between sites and runs.
    /// call_protocol.rs (literal_method) reads this sequence to find the body
    /// of a method; only literals use this helper.
    fn oxc_literal_name(&mut self, key: i32, length: usize) -> InstructionsList {
        vec![
            self.module.data_address(key), W::i32_const(length as i32),
            W::call("$new_static_string"), W::call("$fs_literal_name"),
        ]
    }
    /// A literal of one to six plain data properties with distinct static
    /// names (no methods, accessors, spreads, computed keys or `__proto__`):
    /// its values are evaluated in order into locals, then `fs_new_literal`
    /// makes the object at once with its compact shape (from a cache by key
    /// sequence), or as before when the keys leave the compact form. The
    /// object is unreachable until the literal completes, so making it last
    /// is not observable.
    fn oxc_shaped_literal(&mut self, o: &ObjectExpression<'_>, value_code: &mut impl FnMut(&mut Self, usize, &ObjectProperty<'_>, Option<crate::oxc_classes::InferredKey>) -> (InstructionsList, bool)) -> Option<InstructionsList> {
        if o.properties.is_empty() || o.properties.len() > WIDE_LITERAL_KEYS {
            return None;
        }
        let mut keys = Vec::with_capacity(o.properties.len());
        // The cache slot is only a hint: the runtime still verifies every
        // relocated key and the shape's attributes. Hash names here so each
        // execution avoids repeating a six-key hash, and identical layouts
        // in separately linked units use the same slot.
        let mut hash = 2_166_136_261u32;
        for property in &o.properties {
            let ObjectPropertyKind::ObjectProperty(p) = property else { return None };
            if p.method || p.kind != PropertyKind::Init || p.computed {
                return None;
            }
            if !p.shorthand && p.key.is_specific_static_name("__proto__") {
                return None;
            }
            let key = self.oxc_static_property_key(&p.key, p.computed)?;
            if key <= 0 || keys.contains(&key) {
                return None;
            }
            keys.push(key);
            for unit in p.key.static_name()?.as_js_str().encode_utf16() {
                hash = (hash ^ u32::from(unit)).wrapping_mul(16_777_619);
            }
            // A separator outside UTF-16 distinguishes key boundaries.
            hash = (hash ^ 65_536).wrapping_mul(16_777_619);
        }
        let mut code = Vec::new();
        // Simple reads and constants produce exactly one stack value. Keep
        // earlier fields on the operand stack while later fields execute.
        // Suspending code and fields with inferred names still use GC locals.
        let direct = !self.oxc_suspends() && o.properties.iter().all(|entry| {
            let ObjectPropertyKind::ObjectProperty(p) = entry else { return false };
            match p.value.get_inner_expression() {
                Expression::Identifier(_) | Expression::ThisExpression(_) | Expression::NumericLiteral(_)
                | Expression::BooleanLiteral(_) | Expression::NullLiteral(_) | Expression::StringLiteral(_) => true,
                Expression::StaticMemberExpression(m) => !m.optional && matches!(m.object.get_inner_expression(),
                    Expression::Identifier(_) | Expression::ThisExpression(_)),
                _ => false,
            }
        });
        let mut values = Vec::new();
        for (index, property) in o.properties.iter().enumerate() {
            let ObjectPropertyKind::ObjectProperty(p) = property else { unreachable!() };
            if direct {
                let (selected, _) = value_code(self, index, p, None);
                code.extend(selected);
                continue;
            }
            let value = self.current_function().add_local("$literal_value", WasmType::Anyref);
            let inferred = matches!(p.value.get_inner_expression(), Expression::ClassExpression(c) if c.id.is_none())
                .then(|| crate::oxc_classes::InferredKey::Static(keys[index]));
            let (selected, named_before_initialization) = value_code(self, index, p, inferred);
            if matches!(p.value.get_inner_expression(), Expression::Identifier(_)) {
                if let [.., key, W::Call(get)] = selected.as_slice() {
                    if get == "$get_variable" || get == "$fs_global_get" {
                        if let Some(binding) = key.i32_identity().filter(|id| *id != keys[index]) {
                            self.module.literal_binding_aliases.push((keys[index], binding));
                        }
                    }
                }
            }
            code.extend(selected);
            code.push(W::local_set(&value));
            let anonymous = matches!(p.value.get_inner_expression(), Expression::ClassExpression(c) if c.id.is_none())
                || matches!(p.value.get_inner_expression(), Expression::FunctionExpression(f) if f.id.is_none())
                || matches!(p.value.get_inner_expression(), Expression::ArrowFunctionExpression(_));
            if anonymous && !named_before_initialization {
                code.extend([
                    W::local_get(&value),
                    W::ref_cast(WasmType::r#ref("$Function")),
                    self.module.data_address(keys[index]),
                    W::call("$offset_to_string"),
                    W::i32_const(0),
                    W::call("$fs_literal_function_name"),
                ]);
            }
            values.push(value);
        }
        code.extend(values.iter().map(W::local_get));
        // GC allocations align to eight bytes, while a reference uses four.
        // Expose the already-paid slot only where subsequent growth rejoins
        // the old capacity sequence (1 -> 2 -> 4, 3 -> 4 -> 6). Padding five
        // to six would later double to twelve instead of ten and retain more.
        let capacity = match keys.len() {
            1 | 3 => keys.len() + 1,
            count => count,
        };
        if capacity != keys.len() {
            code.push(W::ref_null_any());
        }
        code.push(W::ArrayNewFixed("$PropertyValuesArray".into(), capacity as u16));
        let slot = (hash ^ (hash >> 8) ^ (hash >> 16)) & 255;
        if keys.len() > 6 {
            code.extend(self.oxc_wide_literal(&keys, slot));
            for value in &values {
                code.extend([W::ref_null_any(), W::local_set(value)]);
            }
            return Some(code);
        }
        if !self.prelude {
            code.extend(self.oxc_site_literal(&keys));
            for value in &values {
                code.extend([W::ref_null_any(), W::local_set(value)]);
            }
            return Some(code);
        }
        code.push(W::i32_const((keys.len() as u32 | (slot << 3)) as i32));
        for slot in 0..6 {
            code.push(match keys.get(slot) {
                Some(key) => self.module.data_address(*key),
                None => W::i32_const(0),
            });
        }
        code.push(W::call("$fs_new_literal"));
        for value in &values {
            code.extend([W::ref_null_any(), W::local_set(value)]);
        }
        Some(code)
    }
    /// A shaped literal of one to six keys in user scripts/modules. Each site
    /// caches its own agent-wide `$PropertyShape` in a mutable `$fs_new_site_*`
    /// global (reset with the unit/cell and realm-safe because `$Object` takes
    /// the running realm's `$global_object_prototype` on creation), avoiding
    /// 6-key runtime verification and 256-slot hash collisions while keeping
    /// the `$PropertyValuesArray` on the operand stack without extra locals.
    fn oxc_site_literal(&mut self, keys: &[i32]) -> InstructionsList {
        use tarnik_ast::Global;
        let site = format!("$fs_new_site_{}_{}", self.tagged_template_namespace, self.new_sites);
        self.new_sites += 1;
        self.module.globals.insert(site.clone().into(), Global {
            name: site.clone().into(),
            ty: WasmType::ref_null("$PropertyShape"),
            init: vec![W::RefNull(WasmType::ref_null("$PropertyShape"))],
            mutable: true,
        });
        let count = keys.len() as i32;
        let mut init = Vec::with_capacity(keys.len() + 2);
        init.extend(keys.iter().map(|key| self.module.data_address(*key)));
        init.extend([
            W::call(format!("$fs_init_literal_site_{count}")),
            W::global_set(&site),
        ]);
        vec![
            W::global_get(&site),
            W::ref_test(WasmType::NullRef),
            W::r#if(init, None),
            W::global_get(&site),
            W::ref_cast(WasmType::r#ref("$PropertyShape")),
            W::i32_const(count),
            W::call("$fs_object_with_site_shape"),
        ]
    }
    /// A shaped literal of more than six keys. `fs_new_literal` passes and
    /// verifies at most six, so each such site caches its own shape in a
    /// mutable global (`$fs_new_site_*`, so REPL cells, units and cache resets
    /// treat it as a site cache). Only this site writes it, with the shape
    /// of an object it made from exactly these keys, in order, with default
    /// attributes (`fs_wide_literal_shape`). A hit therefore needs no key
    /// comparison: one null test, then `fs_object_with_literal_values`.
    /// Shapes are immutable and agent-wide, their ids are never recycled
    /// (a census keeps a retained shape valid, as field-run caches do), and
    /// the prototype is the current realm's `%Object.prototype%`. The miss
    /// is one call (`fs_new_wide_literal`) with the keys as an array, so the
    /// site's code stays small; it defines the properties as any literal
    /// does. Expects the values array on the stack; leaves the object.
    fn oxc_wide_literal(&mut self, keys: &[i32], _slot: u32) -> InstructionsList {
        use tarnik_ast::Global;
        let n = self.field_runs;
        self.field_runs += 1;
        let (hit, miss) = (format!("$fs_wide_literal_{n}"), format!("$fs_wide_literal_miss_{n}"));
        // Numbered as new-expression sites are: a unit continues the
        // runtime's count, so its site globals never share a name.
        let site = format!("$fs_new_site_{}_{}", self.tagged_template_namespace, self.new_sites);
        self.new_sites += 1;
        self.module.globals.insert(site.clone().into(), Global {
            name: site.clone().into(), ty: WasmType::ref_null("$PropertyShape"),
            init: vec![W::RefNull(WasmType::ref_null("$PropertyShape"))], mutable: true,
        });
        let (values, object) = ("$literal_site_values", "$literal_site_object");
        let function = self.current_function();
        function.add_local_exact(values, WasmType::ref_null("$PropertyValuesArray"));
        function.add_local_exact(object, WasmType::ref_null("$Object"));
        let count = keys.len() as i32;
        let lookup = vec![
            W::global_get(&site), W::ref_test(WasmType::r#ref("$PropertyShape")), W::i32_eqz(), W::br_if(&miss),
            W::local_get(values), W::ref_cast(WasmType::r#ref("$PropertyValuesArray")),
            W::global_get(&site), W::ref_cast(WasmType::r#ref("$PropertyShape")), W::i32_const(count),
            W::call("$fs_object_with_literal_values"), W::local_set(object), W::br(&hit),
        ];
        let mut code = vec![W::block(&miss, Signature::default(), lookup),
            W::local_get(values), W::ref_cast(WasmType::r#ref("$PropertyValuesArray"))];
        code.extend(keys.iter().map(|key| self.module.data_address(*key)));
        code.extend([
            W::ArrayNewFixed("$I32Array".into(), keys.len() as u16),
            W::call("$fs_new_wide_literal"), W::local_tee(object),
            W::ref_cast(WasmType::r#ref("$Object")), W::i32_const(count), W::call("$fs_wide_literal_shape"), W::global_set(&site),
        ]);
        let mut code = vec![W::local_set(values), W::block(&hit, Signature::default(), code)];
        code.extend([W::local_get(object), W::ref_null(WasmType::ref_null("$Object")), W::local_set(object),
            W::ref_null(WasmType::ref_null("$PropertyValuesArray")), W::local_set(values)]);
        code
    }

    fn oxc_literal_address(&mut self, text: &StringLiteral<'_>) -> (W, i32) {
        let units = text.value.encode_utf16().collect::<Vec<_>>();
        let (offset, length) = if units.is_empty() { (-1, 0) } else { self.insert_data(&units) };
        (self.module.data_address(offset), length)
    }

    fn oxc_equal_literal(&mut self, code: &mut InstructionsList, text: &StringLiteral<'_>) -> i32 {
        let (address, length) = self.oxc_literal_address(text);
        code.extend([address, W::i32_const(length), W::call("$fs_equal_literal")]);
        length
    }

    pub(crate) fn oxc_units(&mut self, units: impl Iterator<Item = u16>) -> InstructionsList {
        let units: Vec<u16> = units.collect();
        let (offset, length) = if units.is_empty() {
            (-1, 0)
        } else {
            self.insert_data(&units)
        };
        vec![
            self.module.data_address(offset),
            W::i32_const(length),
            W::call("$new_static_string"),
        ]
    }
    /// A left-associative run of `+` from its first string operand on, as
    /// one call of $fs_string_concat2 or $fs_string_concat_parts (three to
    /// five parts) per group of parts, instead of one `add` and one
    /// intermediate string per `+`. Operands before that
    /// first string are summed as usual (`1 + 2 + "px"` is "3px"). Each part
    /// converts as `+` would (ToPrimitive, then ToString): the helper
    /// converts its arguments in order, and a part converts itself first
    /// when a later part of its call could observe the order. Adjacent
    /// literals join at compile time. Suspending functions keep `add`,
    /// whose operands are saved across a suspension.
    fn oxc_string_chain(&mut self, e: &BinaryExpression<'_>) -> Option<InstructionsList> {
        enum Part<'x, 'y> { Text(Vec<u16>), Value(&'x Expression<'y>, bool) }
        if e.operator != B::Addition || self.oxc_suspends() { return None; }
        let mut rights = Vec::new();
        let mut node = e;
        let first_left = loop {
            rights.push(&node.right);
            match node.left.get_inner_expression() {
                Expression::BinaryExpression(inner) if inner.operator == B::Addition => node = inner,
                _ => break &node.left,
            }
        };
        rights.reverse();
        // operand(k): op0 is the innermost left operand.
        let count = rights.len() + 1;
        let operand = |k: usize| if k == 0 { first_left } else { rights[k - 1] };
        let anchor = (0..count).find(|&k| string_valued(operand(k)))?;
        let mut parts: Vec<Part> = Vec::new();
        if anchor > 0 {
            // The sum before the anchor converts after the anchor's
            // evaluation, so the anchor itself must be unobservable.
            pure_text(operand(anchor))?;
            // e.left sums operands 0 .. count - 1; each left step drops one.
            let mut prefix: &Expression<'_> = &e.left;
            for _ in anchor..count - 1 {
                let Expression::BinaryExpression(inner) = prefix.get_inner_expression() else { unreachable!() };
                prefix = &inner.left;
            }
            parts.push(Part::Value(prefix, false));
        }
        for k in anchor..count {
            let item = operand(k);
            match (pure_text(item), parts.last_mut()) {
                (Some(units), _) if units.is_empty() => {}
                (Some(units), Some(Part::Text(previous))) => previous.extend(units),
                (Some(units), _) => parts.push(Part::Text(units)),
                (None, _) => parts.push(Part::Value(item, string_valued(item))),
            }
        }
        if parts.is_empty() { return Some(self.oxc_units(std::iter::empty())); }
        if let [single] = parts.as_slice() {
            return Some(match single {
                Part::Text(units) => self.oxc_units(units.iter().copied()),
                Part::Value(item, string) => {
                    let mut code = self.oxc_expression(item);
                    if !string { code.push(W::call("$fs_add_empty_string")); }
                    code
                }
            });
        }
        // A trailing single character would need a second join after a
        // five-piece group. Pass both one-byte delimiters as immediates.
        // Only a known string binding is likely to be an accumulator.
        if let [Part::Value(a, true), Part::Text(left), Part::Value(b, sb),
                Part::Text(middle), Part::Value(c, _), Part::Text(right)] = parts.as_slice() {
            if matches!(a.get_inner_expression(), Expression::Identifier(_))
                && left.len() == 1 && right.len() == 1
                && left[0] < 128 && right[0] < 128
                && self.module.get_function("fs_string_concat_fields").is_some()
            {
                let mut code = self.oxc_expression(a);
                code.extend(self.oxc_expression(b));
                if !sb { code.push(W::call("$fs_add_empty_string")); }
                code.extend(self.oxc_units(middle.iter().copied()));
                code.extend(self.oxc_expression(c));
                code.push(W::i32_const(i32::from(left[0]) | (i32::from(right[0]) << 8)));
                code.push(W::call("$fs_string_concat_fields"));
                return Some(code);
            }
        }
        let mut code = Vec::new();
        let mut start = 0;
        while start < parts.len() {
            // The first call takes up to five parts, each later one the
            // running result and up to four more.
            let width = if start == 0 { 5 } else { 4 };
            let end = (start + width).min(parts.len());
            let last_value = (start..end).rev().find(|&at| matches!(parts[at], Part::Value(..)));
            for at in start..end {
                match &parts[at] {
                    Part::Text(units) => code.extend(self.oxc_units(units.iter().copied())),
                    Part::Value(item, string) => {
                        code.extend(self.oxc_expression(item));
                        if !string && last_value.is_some_and(|last| last > at) {
                            code.push(W::call("$fs_add_empty_string"));
                        }
                    }
                }
            }
            let arity = end - start + usize::from(start > 0);
            if arity == 2 {
                code.push(W::call("$fs_string_concat2"));
            } else {
                // Absent parts are padding; the count says which are present.
                code.extend((arity..5).map(|_| W::ref_null_any()));
                code.extend([W::i32_const(arity as i32), W::call("$fs_string_concat_parts")]);
            }
            start = end;
        }
        Some(code)
    }
    fn oxc_template(&mut self, t: &TemplateLiteral<'_>) -> InstructionsList {
        if t.expressions.len() == 1 && t.quasis.iter().all(|q| q.value.cooked.is_some_and(|s| s.is_empty())) {
            let mut code = self.oxc_expression(&t.expressions[0]);
            code.push(W::call("$fs_concat_string"));
            return code;
        }
        if t.expressions.is_empty() {
            return self.oxc_units(t.quasis[0].value.cooked.unwrap().encode_utf16());
        }
        let mut parts = Vec::new();
        // Measure the cooked literals during the existing UTF-16
        // collection. Empty interior chunks disappear, putting adjacent
        // substitutions together and breaking the alternating layout.
        let mut alternating = true;
        let mut literal_units = 0usize;
        let mut literal_bits = 0u16;
        for (index, quasi) in t.quasis.iter().enumerate() {
            let cooked = quasi.value.cooked.unwrap();
            if cooked.is_empty() {
                alternating &= index == 0 || index == t.expressions.len();
            } else {
                parts.push(self.oxc_units(cooked.encode_utf16().inspect(|&unit| {
                    literal_units += 1;
                    literal_bits |= unit;
                })));
            }
            if let Some(e) = t.expressions.get(index) {
                let mut value = self.oxc_expression(e);
                value.push(W::call("$fs_concat_string"));
                parts.push(value);
            }
        }
        let mut code = Vec::new();
        if self.oxc_suspends() {
            let array = self
                .current_function()
                .add_local("$template_parts", WasmType::ref_null("$JSArgs"));
            let value = self
                .current_function()
                .add_local("$template_part", WasmType::Anyref);
            code.extend([
                W::ref_null_any(),
                W::i32_const(parts.len() as i32),
                W::array_new("$JSArgs"),
                W::local_set(&array),
            ]);
            for (index, part) in parts.into_iter().enumerate() {
                code.extend(part);
                code.extend([
                    W::local_set(&value),
                    W::local_get(&array),
                    W::ref_cast(WasmType::r#ref("$JSArgs")),
                    W::i32_const(index as i32),
                    W::local_get(&value),
                    W::array_set("$JSArgs"),
                    W::ref_null_any(),
                    W::local_set(&value),
                ]);
            }
            code.extend([
                W::local_get(&array),
                W::ref_cast(WasmType::r#ref("$JSArgs")),
                W::ref_null(WasmType::ref_null("$JSArgs")),
                W::local_set(&array),
            ]);
        } else {
            let count = parts.len() as u16;
            for part in parts {
                code.extend(part);
            }
            code.push(W::ArrayNewFixed("$JSArgs".into(), count));
        }
        if alternating && literal_units > 0 && literal_units <= i32::MAX as usize
            && self.module.get_function("fs_template_concat_measured").is_some()
        {
            let first_substitution = i32::from(!t.quasis[0].value.cooked.unwrap().is_empty());
            let kind = if literal_bits > 255 { 2 } else { i32::from(literal_bits > 127) };
            code.push(W::i32_const(literal_units as i32));
            code.push(W::i32_const(first_substitution));
            code.push(W::i32_const(kind));
            code.push(W::call("$fs_template_concat_measured"));
            return code;
        }
        code.push(W::call("$fs_template_concat"));
        code
    }
    fn oxc_super_guard(&mut self) -> InstructionsList {
        if self.uses_derived_lexical_this_cell() {
            // Resolve once before key evaluation; the initialized binding is
            // immutable, including across reentrant getters and suspension.
            self.current_function()
                .add_local_exact("$__fs_oxc_super_this", WasmType::Anyref);
            vec![
                W::local_get("$this"),
                W::call("$fs_derived_this_from_cell"),
                W::local_set("$__fs_oxc_super_this"),
            ]
        } else {
            self.derived_this_access_guard()
        }
    }
    fn oxc_super_receiver(&self) -> W {
        W::local_get(if self.uses_derived_lexical_this_cell() {
            "$__fs_oxc_super_this"
        } else {
            "$this"
        })
    }
    fn oxc_arrow_super_call(&mut self, call: &CallExpression<'_>) -> InstructionsList {
        let mut code = self.translate_arrow_super_call_with(|translator, arguments, _| {
            let mut code = translator.oxc_arguments(&call.arguments);
            code.push(W::local_set(arguments));
            code
        });
        if self.oxc_constructor_initializer.is_some() {
            let receiver = self
                .current_function()
                .add_local("$oxc_arrow_fields_receiver", WasmType::Anyref);
            let helper = self.oxc_constructor_initializer.as_deref().unwrap();
            // The lexical super cell retains the original constructor. Its
            // class-side scope remains correct for parameter/block arrows and
            // arrows invoked after the constructor has returned.
            code.extend([
                W::local_set(&receiver),
                W::ref_func(format!("${helper}")),
                W::Drop,
                W::local_get("$this"),
                W::ref_cast(WasmType::r#ref("$JSArgs")),
                W::i32_const(3),
                W::array_get("$JSArgs"),
                W::ref_cast(WasmType::r#ref("$Function")),
                W::struct_get("$Function", "$scope"),
                W::local_get(&receiver),
                W::global_get("$fs_empty_js_args"),
                W::ref_null_any(),
                W::call(format!("${helper}")),
                W::Drop,
                W::local_get(&receiver),
                W::ref_null_any(),
                W::local_set(&receiver),
            ]);
        }
        code
    }
    fn oxc_arguments(&mut self, arguments: &[Argument<'_>]) -> InstructionsList {
        if !arguments
            .iter()
            .any(|a| matches!(a, Argument::SpreadElement(_)))
        {
            if arguments.len() > 64 {
                let (mut code, args) = self.oxc_stream_arguments(arguments);
                code.extend(Self::oxc_take_arguments(&args));
                return code;
            }
            let mut code = Vec::new();
            let mut saved = Vec::new();
            for argument in arguments {
                code.extend(self.oxc_expression(argument.as_expression().unwrap()));
                if self.oxc_suspends() {
                    let local = self
                        .current_function()
                        .add_local("$super_argument", WasmType::Anyref);
                    code.push(W::local_set(&local));
                    saved.push(local);
                }
            }
            code.extend(saved.iter().map(W::local_get));
            code.push(W::ArrayNewFixed(
                "$JSArgs".into(),
                arguments.len() as u16,
            ));
            for local in saved {
                code.extend([W::ref_null_any(), W::local_set(local)]);
            }
            return code;
        }
        let array = self
            .current_function()
            .add_local("$super_spread", WasmType::ref_null("$Array"));
        let value = self
            .current_function()
            .add_local("$super_spread_value", WasmType::Anyref);
        let mut code = vec![
            W::i32_const(0),
            W::call("$create_array"),
            W::local_set(&array),
        ];
        for argument in arguments {
            let (expression, helper) = match argument {
                Argument::SpreadElement(a) => (&a.argument, "$fs_spread_into_array"),
                a => (a.as_expression().unwrap(), "$fs_spread_append"),
            };
            code.extend(self.oxc_expression(expression));
            code.extend([
                W::local_set(&value),
                W::local_get(&array),
                W::ref_cast(WasmType::r#ref("$Array")),
                W::local_get(&value),
                W::call(helper),
                W::ref_null_any(),
                W::local_set(&value),
            ]);
        }
        code.extend([
            W::local_get(&array),
            W::ref_cast(WasmType::r#ref("$Array")),
            W::call("$fs_spread_array_to_arguments"),
            W::ref_null(WasmType::ref_null("$Array")),
            W::local_set(&array),
        ]);
        code
    }
    fn oxc_super_call(&mut self, e: &CallExpression<'_>) -> InstructionsList {
        if self.uses_derived_lexical_this_cell() {
            return self.oxc_arrow_super_call(e);
        }
        debug_assert_eq!(self.derived_constructor_frames.last(), Some(&true));
        let super_ctor = self
            .current_function()
            .add_local("$super_ctor", WasmType::Anyref);
        let receiver = self
            .current_function()
            .add_local("$super_receiver", WasmType::Anyref);
        let returned = self
            .current_function()
            .add_local("$super_returned", WasmType::Anyref);
        let args = self
            .current_function()
            .add_local("$super_arguments", WasmType::ref_null("$JSArgs"));
        let mut code = vec![
            W::local_get("$meta"),
            W::call("$fs_current_constructor"),
            W::call("$get_own_prototype"),
            W::local_set(&super_ctor),
        ];
        code.extend(self.oxc_arguments(&e.arguments));
        code.extend([
            W::local_set(&args),
            W::local_get(&super_ctor),
            W::call("$fs_require_constructor"),
            W::local_set(&super_ctor),
            W::local_get("$this"),
            W::local_get("$new_target"),
            W::local_get(&super_ctor),
            W::call("$fs_prepare_derived_super_receiver"),
            W::local_set(&receiver),
            W::local_get("$meta"),
            W::local_get(&super_ctor),
            W::ref_cast(WasmType::r#ref("$Function")),
            W::local_get(&receiver),
            W::local_get(&args),
            W::ref_cast(WasmType::r#ref("$JSArgs")),
            W::call("$fs_call_super"),
            W::local_set(&returned),
            W::ref_null(WasmType::ref_null("$JSArgs")),
            W::local_set(&args),
            W::ref_null_any(),
            W::local_set(&super_ctor),
        ]);
        if self
            .derived_super_cell_frames
            .last()
            .copied()
            .unwrap_or(false)
        {
            code.extend(crate::derived_cell_refresh());
        }
        code.extend([
            W::local_get("$__fs_derived_this_initialized"),
            W::I32Eqz,
            W::r#if(vec![], Some(vec![W::call("$fs_derived_super_twice_error")])),
            W::local_get(&returned),
            W::local_get(&receiver),
            W::call("$fs_super_constructor_result"),
            W::local_set("$this"),
            W::ref_null_any(),
            W::local_set(&returned),
            W::ref_null_any(),
            W::local_set(&receiver),
            W::i32_const(1),
            W::local_set("$__fs_derived_this_initialized"),
            W::local_get("$__fs_derived_this_cell"),
            W::RefTest(WasmType::NullRef),
            W::I32Eqz,
            W::r#if(
                vec![
                    W::local_get("$__fs_derived_this_cell"),
                    W::ref_cast(WasmType::r#ref("$JSArgs")),
                    W::i32_const(0),
                    W::local_get("$this"),
                    W::array_set("$JSArgs"),
                    W::local_get("$__fs_derived_this_cell"),
                    W::ref_cast(WasmType::r#ref("$JSArgs")),
                    W::i32_const(2),
                    W::global_get("$global_this"),
                    W::array_set("$JSArgs"),
                ],
                None,
            ),
            W::call("$fs_derived_field_init_marker"),
            W::local_get("$this"),
        ]);
        code
    }
    // Calls and tags share reference evaluation, receiver binding and cleanup.
    fn oxc_callee<'a, 'b>(&mut self, expression: &'b Expression<'a>)
        -> (InstructionsList, tarnik_ast::Name, W, Option<&'b str>) {
        let callee = self
            .current_function()
            .add_local("$callee", WasmType::Anyref);
        let mut call_this = W::ref_null_any();
        let mut method_name = None;
        let mut c = match expression.get_inner_expression() {
            Expression::ChainExpression(chain) => {
                let (code, receiver) = self.oxc_chain(chain, false, true);
                call_this = W::local_get(receiver);
                code
            }
            Expression::Identifier(id) if self.with_depth > 0 => {
                let id = crate::Identifier::new(self.interner.get_or_intern(id.name.as_str()));
                let (code, receiver) = self.with_identifier_callee(&id);
                call_this = receiver;
                code
            }
            Expression::PrivateFieldExpression(m) => {
                let receiver = self
                    .current_function()
                    .add_local("$private_receiver", WasmType::Anyref);
                call_this = W::local_get(&receiver);
                let sym = self.interner.get_or_intern(m.field.name.as_str());
                let (depth, slot) = self
                    .resolve_private_name(sym)
                    .expect("validated private name");
                let mut code = self.oxc_expression(&m.object);
                code.push(W::local_tee(&receiver));
                code.extend(self.private_environment_instructions(depth));
                code.extend([W::i32_const(slot), W::call("$fs_get_private_field")]);
                code
            }
            Expression::StaticMemberExpression(m) if matches!(m.object, Expression::Super(_)) => {
                call_this = self.oxc_super_receiver();
                self.oxc_expression(expression)
            }
            Expression::ComputedMemberExpression(m) if matches!(m.object, Expression::Super(_)) => {
                call_this = self.oxc_super_receiver();
                self.oxc_expression(expression)
            }
            member if let Some((object, name)) = named_member(member) => {
                let receiver = self
                    .current_function()
                    .add_local("$receiver", WasmType::Anyref);
                call_this = W::local_get(&receiver);
                let mut c = self.oxc_expression(object);
                c.push(W::local_tee(&receiver));
                method_name = Some(name);
                if matches!(object.get_inner_expression(), Expression::Identifier(id) if id.name == "Object")
                    && matches!(method_name, Some("create" | "defineProperty" | "defineProperties" | "hasOwn" | "getOwnPropertyDescriptor"))
                {
                    let key = self.oxc_key(name);
                    c.push(self.module.data_address(key));
                    c.push(W::global_get(if matches!(method_name, Some("create" | "hasOwn")) { "$fs_create_method_slot" } else { "$fs_define_method_slot" }));
                    let delta = match method_name { Some("hasOwn") => -1, Some("defineProperties") => 1, Some("getOwnPropertyDescriptor") => 9, _ => 0 };
                    if delta != 0 { c.extend([W::i32_const(delta), W::I32Add]); }
                    c.push(W::call("$fs_read_object_method"));
                } else {
                    let key = self.oxc_key(name);
                    let lookup = if self.optimize_scalar_arguments && matches!(method_name, Some("call" | "apply" | "hasOwnProperty" | "propertyIsEnumerable")) {
                        "$fs_query_method"
                    } else { "$fs_get_call_property" };
                    c.extend([self.module.data_address(key), W::call(lookup)]);
                }
                c
            }
            Expression::ComputedMemberExpression(m) => {
                let receiver = self
                    .current_function()
                    .add_local("$receiver", WasmType::Anyref);
                call_this = W::local_get(&receiver);
                let mut c = self.oxc_expression(&m.object);
                if self.oxc_suspends() {
                    let key = self
                        .current_function()
                        .add_local("$call_key", WasmType::Anyref);
                    c.push(W::local_set(&receiver));
                    c.extend(self.oxc_expression(&m.expression));
                    c.extend([
                        W::local_set(&key),
                        W::local_get(&receiver),
                        W::local_get(&key),
                        W::ref_null_any(),
                        W::local_set(&key),
                    ]);
                } else {
                    c.push(W::local_tee(&receiver));
                    c.extend(self.oxc_expression(&m.expression));
                }
                c.push(W::call("$fs_get_computed_call_property"));
                c
            }
            _ => self.oxc_expression(expression),
        };
        c.push(W::local_set(&callee));
        (c, callee, call_this, method_name)
    }
    // A bounded compiler live set: one buffer and one reusable value local,
    // rather than an argument local (and interference edge) per expression.
    fn oxc_stream_arguments(&mut self, arguments: &[Argument<'_>]) -> (InstructionsList, tarnik_ast::Name) {
        let args = self.current_function().add_local("$stream_arguments", WasmType::ref_null("$JSArgs"));
        let value = self.current_function().add_local("$stream_argument", WasmType::Anyref);
        let mut code = vec![W::ref_null_any(), W::i32_const(arguments.len() as i32), W::array_new("$JSArgs"), W::local_set(&args)];
        for (index, argument) in arguments.iter().enumerate() {
            // Evaluate before loading the buffer: a yield/await must see an
            // empty operand stack, with earlier arguments rooted in the frame.
            code.extend(self.oxc_expression(argument.as_expression().unwrap()));
            code.extend([W::local_set(&value), W::local_get(&args), W::ref_cast(WasmType::r#ref("$JSArgs")),
                W::i32_const(index as i32), W::local_get(&value), W::array_set("$JSArgs"),
                W::ref_null_any(), W::local_set(&value)]);
        }
        (code, args)
    }
    fn oxc_take_arguments(args: &tarnik_ast::Name) -> InstructionsList {
        vec![W::local_get(args), W::ref_cast(WasmType::r#ref("$JSArgs")),
            W::ref_null(WasmType::ref_null("$JSArgs")), W::local_set(args)]
    }
    fn oxc_call(&mut self, e: &CallExpression<'_>, tail: Option<&str>) -> InstructionsList {
        let mut code = self.oxc_call_unmarked(e, tail);
        let at = match e.callee.get_inner_expression() {
            Expression::StaticMemberExpression(member) => member.property.span.start,
            Expression::ComputedMemberExpression(member) => member.expression.span().start,
            Expression::PrivateFieldExpression(member) => member.field.span.start,
            callee => callee.span().start,
        };
        self.oxc_site_marker(&mut code, at);
        code
    }

    /// Mark the end of a call or `new` (docs/error-stack.md): `i32.const
    /// SITE_MARKER | offset; drop`, the offset of the site from the frame's
    /// anchor. `wasm_names::locate_frames` gives the calls before it their
    /// position and removes it.
    fn oxc_site_marker(&mut self, code: &mut InstructionsList, at: u32) {
        let Some(anchor) = self.oxc_frame_anchor else { return };
        let Some(offset) = at.checked_sub(anchor).filter(|offset| *offset < crate::SITE_RESET as u32) else { return };
        if !crate::site_markers() { return; }
        code.extend([W::i32_const(crate::SITE_MARKER | offset as i32), W::Drop]);
    }

    fn oxc_call_unmarked(&mut self, e: &CallExpression<'_>, tail: Option<&str>) -> InstructionsList {
        if matches!(e.callee, Expression::Super(_)) {
            return self.oxc_super_call(e);
        }
        if let Expression::Identifier(id) = e.callee.get_inner_expression() {
            if let Some(mut binding) = self.prelude_call.and_then(|lookup| lookup(id.name.as_str())) {
                if e.optional || binding.operands.len() != e.arguments.len()
                    || e.arguments.iter().any(|arg| arg.as_expression().is_none()) {
                    self.prelude_call_error = Some(format!("{} expects {} positional arguments", id.name, binding.operands.len()));
                    return vec![W::ref_null_any()];
                }
                let mut code = Vec::new();
                let mut operands = Vec::new();
                for (arg, operand) in e.arguments.iter().zip(binding.operands) {
                    let numeric = operand != crate::PreludeOperand::Value;
                    let handle = operand == crate::PreludeOperand::Handle;
                    let mut value = self.oxc_expression(arg.as_expression().unwrap());
                    let unboxed = numeric && value.last() == Some(&W::call("$new_number"));
                    if unboxed { value.pop(); }
                    code.extend(value);
                    // Evaluate every argument before rejecting a non-Number.
                    // Locals also leave an empty stack for a later await/yield.
                    if e.arguments.len() > 1 {
                        let ty = if unboxed { WasmType::F64 } else { WasmType::Anyref };
                        let local = self.current_function().add_local("$host_operand", ty);
                        code.push(W::local_set(&local));
                        operands.push(W::local_get(&local));
                        if !unboxed {
                            operands.extend([W::ref_null_any(), W::local_set(local)]);
                        }
                    }
                    if handle && unboxed {
                        operands.push(W::call("$bp_typed_float_handle"));
                    } else if numeric && !unboxed {
                        if handle || binding.handle_import.is_some() {
                            // Preserve the integer representation all the way to the import.
                            // Only a wide, negative or nonnumeric operand needs the full check.
                            let value = self.current_function().add_local("$host_value", WasmType::Anyref);
                            let integer = self.current_function().add_local("$host_int", WasmType::I32);
                            let handle = self.current_function().add_local("$host_i64", WasmType::I64);
                            let small = vec![
                                W::local_get(&value), W::call("$fs_is_small_integer"),
                                W::I32Eqz, W::br_if("$host_wide"),
                                W::local_get(&value), W::call("$fs_small_integer_value"), W::local_tee(&integer),
                                W::i32_const(0), W::I32LtS, W::br_if("$host_wide"),
                                W::local_get(integer), W::I64ExtendI32S, W::local_set(&handle), W::br("$host_handle"),
                            ];
                            operands.push(W::local_set(&value));
                            operands.push(W::block("$host_handle", Signature::default(), vec![W::block("$host_wide", Signature::default(), small),
                                W::local_get(&value), W::call("$bp_typed_wide_handle"), W::local_set(&handle)]));
                            operands.push(W::local_get(handle));
                            operands.extend([W::ref_null_any(), W::local_set(value)]);
                            if let Some(import) = binding.handle_import.take() {
                                binding.target = import;
                            }
                        } else {
                            operands.push(W::call("$bp_typed_number"));
                        }
                    }
                }
                code.extend(operands);
                code.push(W::call(binding.target));
                if binding.bool_field { code.push(W::call("$new_boolean")); }
                if binding.i32_result { code.push(W::F64ConvertI32S); }
                if binding.numeric_result { code.push(W::call("$new_number")); }
                if tail.is_some() { code.push(W::r#return()); }
                return code;
            }
            let special = if id.name == "__fsLog" {
                let mut code = self.oxc_arguments(&e.arguments);
                code.extend([W::call("$log"), W::ref_null_any()]);
                Some(code)
            } else if id.name == "setTimeout" && self.legacy_timers && self.with_depth == 0 {
                if self.module.get_function("fs_web_timer_text").is_some() {
                    let (mut code, callee, call_this, _) = self.oxc_callee(&e.callee);
                    let args = self.current_function().add_local("$timer_arguments", WasmType::ref_null("$JSArgs"));
                    code.extend(self.oxc_arguments(&e.arguments));
                    code.push(W::local_set(&args));
                    code.extend([W::local_get(&callee), W::ref_null_any(), W::local_set(&callee), call_this]);
                    code.extend(Self::oxc_take_arguments(&args));
                    code.extend([W::ref_null_any(), W::call("$fs_direct_timer_call")]);
                    Some(code)
                } else if e.arguments.iter().any(|a| matches!(a, Argument::SpreadElement(_))) {
                    let mut code = self.oxc_arguments(&e.arguments);
                    code.push(W::call("$fs_set_timeout_from_arguments"));
                    Some(code)
                } else {
                    // Keep the legacy timer ABI: only the first two scalar
                    // operands are evaluated. Release their temporary roots.
                    let callback = self.current_function().add_local("$callback", WasmType::Anyref);
                    let duration = self.current_function().add_local("$duration", WasmType::Anyref);
                    let mut code = e.arguments.first().map_or_else(|| vec![W::ref_null_any()], |a| self.oxc_expression(a.as_expression().unwrap()));
                    code.push(W::local_set(&callback));
                    code.extend(e.arguments.get(1).map_or_else(|| vec![W::ref_null_any()], |a| self.oxc_expression(a.as_expression().unwrap())));
                    code.extend([W::local_set(&duration), W::local_get(&callback), W::ref_null_any(), W::local_set(callback),
                        W::local_get(&duration), W::ref_null_any(), W::local_set(duration), W::call("$set_timeout")]);
                    Some(code)
                }
            } else { None };
            if let Some(mut code) = special {
                if tail.is_some() { code.push(W::r#return()); }
                return code;
            }
        }
        let (mut c, callee, call_this, method_name) = self.oxc_callee(&e.callee);
        if self.direct_eval && matches!(e.callee.get_inner_expression(), Expression::Identifier(id) if id.name == "eval") {
            let args = self.current_function().add_local("$eval_arguments", WasmType::ref_null("$JSArgs"));
            c.extend(self.oxc_arguments(&e.arguments));
            c.push(W::local_set(&args));
            let mut eval = self.finish_direct_eval(&callee, &args, (self.with_depth > 0).then(|| call_this.clone()));
            eval.extend([W::ref_null_any(), W::local_set(&callee), W::ref_null(WasmType::ref_null("$JSArgs")), W::local_set(&args)]);
            if let Some(target) = tail {
                // The running function is never %eval%: its own call through
                // the name `eval` transfers like any other.
                let mut same = vec![W::local_get("$parentScope"), call_this];
                same.extend(Self::oxc_take_arguments(&args));
                same.extend([W::ref_null_any(), W::ReturnCall(format!("${target}").into())]);
                eval.push(W::r#return());
                c.extend([W::local_get(&callee), W::call("$fs_is_current_function"), W::r#if(same, Some(eval))]);
            } else { c.extend(eval); }
            return c;
        }
        if e.arguments.iter().any(|a| matches!(a, Argument::SpreadElement(_))) {
            let args = self.current_function().add_local("$spread_arguments", WasmType::ref_null("$JSArgs"));
            c.extend(self.oxc_arguments(&e.arguments));
            c.push(W::local_set(&args));
            let mut call = vec![W::local_get(&callee), W::ref_null_any(), W::local_set(&callee), call_this.clone()];
            if let W::LocalGet(receiver) = &call_this {
                if receiver != "$this" { call.extend([W::ref_null_any(), W::local_set(receiver)]); }
            }
            call.extend(Self::oxc_take_arguments(&args));
            call.extend([W::ref_null_any(), W::call("$call_function")]);
            if let Some(target) = tail {
                let mut same = vec![W::local_get("$parentScope"), call_this];
                same.extend(Self::oxc_take_arguments(&args));
                same.extend([W::ref_null_any(), W::ReturnCall(format!("${target}").into())]);
                call.push(W::r#return());
                c.extend([W::local_get(&callee), W::call("$fs_is_current_function"), W::r#if(same, Some(call))]);
            } else { c.extend(call); }
            return c;
        }
        if e.arguments.len() > 64 {
            let (arguments, args) = self.oxc_stream_arguments(&e.arguments);
            c.extend(arguments);
            let mut call = vec![W::local_get(&callee), call_this.clone()];
            call.extend(Self::oxc_take_arguments(&args));
            call.extend([W::ref_null_any(), W::call("$call_function")]);
            if let Some(target) = tail {
                let mut same = vec![W::local_get("$parentScope"), call_this];
                same.extend(Self::oxc_take_arguments(&args));
                same.extend([W::ref_null_any(), W::ReturnCall(format!("${target}").into())]);
                call.push(W::r#return());
                c.extend([W::local_get(&callee), W::call("$fs_is_current_function"), W::r#if(same, Some(call))]);
            } else {
                c.extend(call);
                c.extend([W::ref_null_any(), W::local_set(&callee)]);
                if let W::LocalGet(receiver) = call_this {
                    if receiver != "$this" { c.extend([W::ref_null_any(), W::local_set(receiver)]); }
                }
            }
            return c;
        }
        // A dense literal has no observable indexed getters. Save its values
        // in evaluation order. The helper constructs the ordinary JS Array
        // only on a miss, after evaluating the already-resolved callee.
        if self.optimize_scalar_arguments && tail.is_none() && !self.oxc_suspends()
            && (method_name == Some("apply") || matches!(e.callee.get_inner_expression(), Expression::Identifier(id) if id.name == "apply"))
            && matches!(e.arguments.len(), 2 | 3)
        {
            if let Some(list) = e.arguments.last().and_then(|a| a.as_expression()).and_then(|expr| match expr {
                Expression::ArrayExpression(list) if matches!(list.elements.len(), 1 | 2)
                    && list.elements.iter().all(|e| e.as_expression().is_some()) => Some(list),
                _ => None,
            }) {
                let prefix = e.arguments.len() - 1;
                c.extend([W::local_get(&callee), W::ref_null_any(), W::local_set(&callee), call_this.clone()]);
                if let W::LocalGet(receiver) = &call_this {
                    if receiver != "$this" { c.extend([W::ref_null_any(), W::local_set(receiver)]); }
                }
                for arg in &e.arguments[..prefix] { c.extend(self.oxc_expression(arg.as_expression().unwrap())); }
                if prefix == 1 { c.push(W::ref_null_any()); }
                for element in &list.elements { c.extend(self.oxc_expression(element.as_expression().unwrap())); }
                if list.elements.len() == 1 { c.push(W::ref_null_any()); }
                c.extend([W::i32_const(list.elements.len() as i32), W::i32_const(prefix as i32), W::call("$fs_apply_literal")]);
                return c;
            }
        }
        let descriptor = (self.optimize_scalar_arguments
            && tail.is_none() && e.arguments.len() == 3)
            .then(|| crate::intrinsics::descriptor_literal(e.arguments[2].as_expression().unwrap())).flatten();
        if let Some((value, flags)) = descriptor {
            let mut operands = vec![W::local_get(&callee), call_this.clone()];
            let key = e.arguments[1].as_expression().unwrap();
            let known = if let Expression::StringLiteral(k) = key {
                k.value.as_str().filter(|name| !name.is_empty()).map(|name| self.oxc_key(name))
            } else { None };
            for (index, expr) in [e.arguments[0].as_expression().unwrap(), key, value].into_iter().enumerate() {
                if index == 1 {
                    if let Some(name) = known { operands.push(self.module.data_address(name)); continue; }
                }
                let temp = self.current_function().add_local("$define_operand", WasmType::Anyref);
                c.extend(self.oxc_expression(expr));
                c.push(W::local_set(&temp));
                operands.extend([W::local_get(&temp), W::ref_null_any(), W::local_set(temp)]);
            }
            c.extend(operands);
            c.extend([W::i32_const(flags), W::call(if known.is_some() { "$fs_call_define_named_literal" } else { "$fs_call_define_literal" }),
                W::ref_null_any(), W::local_set(callee)]);
            if let W::LocalGet(receiver) = call_this {
                if receiver != "$this" { c.extend([W::ref_null_any(), W::local_set(receiver)]); }
            }
            return c;
        }
        let observed = if self.object_intrinsic_sites.is_empty() { None } else {
            let position = match e.callee.get_inner_expression() {
                Expression::StaticMemberExpression(m) => m.property.span.start,
                Expression::ComputedMemberExpression(m) => m.expression.span().start,
                Expression::PrivateFieldExpression(m) => m.field.span.start,
                other => other.span().start,
            };
            self.object_intrinsic_sites.binary_search_by_key(&position, |&(at,_)| at)
                .ok().map(|index| self.object_intrinsic_sites[index].1)
        };
        let query = observed.or(method_name).filter(|_| self.optimize_scalar_arguments)
            .and_then(|method| crate::intrinsics::own_query(method, e.arguments.len()));
        let literal_key = query.and_then(|_| e.arguments.last()?.as_expression()).and_then(|expr| {
            if let Expression::StringLiteral(s) = expr { s.value.as_str().filter(|k| !k.is_empty()) } else { None }
        });
        let mut args = Vec::with_capacity(e.arguments.len());
        for (i, arg) in e.arguments.iter().enumerate() {
            let local = self.current_function().add_local("$arg", WasmType::Anyref);
            if i + 1 == e.arguments.len() && literal_key.is_some() { c.push(W::ref_null_any()); }
            else { c.extend(self.oxc_expression(arg.as_expression().unwrap())); }
            c.push(W::local_set(&local));
            args.push(local);
        }
        let width = if args.len() <= 4 { 4 } else { 6 };
        let mut call = vec![W::local_get(&callee), call_this.clone()];
        // A returned call takes the same helper: the guard below has already
        // sent a call of the running function to its self transfer.
        let intrinsic = observed.or(method_name)
            .filter(|_| self.optimize_scalar_arguments)
            .and_then(|method| crate::intrinsics::find(method, args.len()));
        if let Some(mode) = query {
            call.extend(args.iter().map(W::local_get));
            if args.len() == 1 { call.push(W::ref_null_any()); }
            call.push(if let Some(key) = literal_key { let name = self.oxc_key(key); self.module.data_address(name) } else { W::i32_const(0) });
            call.extend([W::i32_const(i32::from(mode)), W::call("$fs_call_own_query")]);
        } else if let Some(intrinsic) = intrinsic {
            // Share the identity-guarded helper. It calls the already resolved
            // callee with the same receiver/arguments when the builtin changed.
            call.extend(args.iter().map(W::local_get));
            call.push(W::call(intrinsic.helper()));
        } else if self.optimize_scalar_arguments && args.len() <= 6 {
            for i in 0..width {
                call.push(
                    args.get(i)
                        .map(W::local_get)
                        .unwrap_or_else(W::ref_null_any),
                );
            }
            call.extend([
                W::i32_const(args.len() as i32),
                W::ref_null_any(),
                W::call(if width == 4 {
                    "$fs_call_scalar"
                } else {
                    "$fs_call_wide"
                }),
            ]);
        } else {
            call.extend(args.iter().map(W::local_get));
            call.extend([
                W::ArrayNewFixed("$JSArgs".into(), args.len() as u16),
                W::ref_null_any(),
                W::call("$call_function"),
            ]);
        }
        if let Some(target) = tail {
            let mut same = vec![W::local_get("$parentScope"), call_this];
            // The ordinary query fallback reconstructs an elided literal.
            // A self transfer bypasses that helper and needs the JS value too.
            if literal_key.is_some() {
                same.extend(args[..args.len() - 1].iter().map(W::local_get));
                same.extend(self.oxc_expression(e.arguments.last().unwrap().as_expression().unwrap()));
            } else {
                same.extend(args.iter().map(W::local_get));
            }
            same.extend([
                W::ArrayNewFixed("$JSArgs".into(), args.len() as u16),
                W::ref_null_any(),
                W::ReturnCall(format!("${target}").into()),
            ]);
            call.push(W::r#return());
            c.extend([
                W::local_get(&callee),
                W::call("$fs_is_current_function"),
                W::r#if(same, Some(call)),
            ]);
        } else {
            c.extend(call);
            // Do not snapshot completed callees/argument buffers into later
            // coroutine frames. Ordinary calls keep their compact code path.
            if self.oxc_suspends() {
                c.extend([W::ref_null_any(), W::local_set(&callee)]);
                for arg in &args {
                    c.extend([W::ref_null_any(), W::local_set(arg)]);
                }
                if let W::LocalGet(receiver) = call_this {
                    if receiver != "$this" {
                        c.extend([W::ref_null_any(), W::local_set(receiver)]);
                    }
                }
            }
        }
        c
    }
    fn oxc_template_object(&mut self, e: &TaggedTemplateExpression<'_>) -> (String, InstructionsList) {
        let at = self.oxc_templates.binary_search_by_key(&e.quasi.span.start, |&(start, _)| start)
            .expect("catalog template offset");
        let offset = self.oxc_templates[at].1;
        self.emit_template_object_at(u64::from(e.quasi.span.start), Some(offset), e.quasi.quasis.len(), |translator, index| {
            let quasi = &e.quasi.quasis[index];
            let raw = translator.oxc_units(quasi.value.raw.encode_utf16());
            let cooked = quasi.value.cooked.map_or_else(|| vec![W::ref_null_any()],
                |cooked| translator.oxc_units(cooked.encode_utf16()));
            (raw, cooked)
        })
    }
    fn oxc_tagged(&mut self, e: &TaggedTemplateExpression<'_>, tail: Option<&str>) -> InstructionsList {
        let (mut code, callee, call_this, _) = self.oxc_callee(&e.tag);
        let (site, initialize) = self.oxc_template_object(e);
        code.extend(initialize);
        let args = self.current_function().add_local("$tag_args", WasmType::ref_null("$JSArgs"));
        let value = self.current_function().add_local("$tag_arg", WasmType::Anyref);
        code.extend([W::ref_null_any(), W::i32_const((e.quasi.expressions.len() + 1) as i32),
            W::array_new("$JSArgs"), W::local_set(&args),
            W::local_get(&args), W::ref_cast(WasmType::r#ref("$JSArgs")), W::i32_const(0),
            W::local_get(&site), W::array_set("$JSArgs"), W::ref_null_any(), W::local_set(&site)]);
        for (index, expression) in e.quasi.expressions.iter().enumerate() {
            code.extend(self.oxc_expression(expression));
            code.extend([W::local_set(&value), W::local_get(&args), W::ref_cast(WasmType::r#ref("$JSArgs")),
                W::i32_const((index + 1) as i32), W::local_get(&value), W::array_set("$JSArgs")]);
        }
        let mut call = vec![W::local_get(&callee), call_this.clone(), W::local_get(&args),
            W::ref_cast(WasmType::r#ref("$JSArgs")), W::ref_null_any(), W::call("$call_function")];
        if let Some(target) = tail {
            call.push(W::r#return());
            let same = vec![W::local_get("$parentScope"), call_this, W::local_get(&args),
                W::ref_cast(WasmType::r#ref("$JSArgs")), W::ref_null_any(), W::ReturnCall(format!("${target}").into())];
            code.extend([W::local_get(&callee), W::call("$fs_is_current_function"), W::r#if(same, Some(call))]);
        } else {
            code.extend(call);
            if self.oxc_suspends() {
                code.extend([W::ref_null_any(), W::local_set(&callee), W::ref_null_any(), W::local_set(&value),
                    W::ref_null(WasmType::ref_null("$JSArgs")), W::local_set(&args)]);
                if let W::LocalGet(receiver) = call_this {
                    if receiver != "$this" { code.extend([W::ref_null_any(), W::local_set(receiver)]); }
                }
            }
        }
        code
    }
    fn oxc_named_read(&mut self, object: &Expression<'_>, name: &str) -> InstructionsList {
        if matches!(object, Expression::Super(_)) {
            let key = self.oxc_key(name);
            let mut code = self.oxc_super_guard();
            code.extend([W::call("$get_super"), self.module.data_address(key), self.oxc_super_receiver(),
                W::call("$fs_get_named_property_with_receiver")]);
            return code;
        }
        let mut code = self.oxc_expression(object);
        let key = self.oxc_key(name);
        code.extend([self.module.data_address(key), W::call("$fs_read_named_property")]);
        code
    }
    fn oxc_delete(&mut self, expression: &Expression<'_>) -> InstructionsList {
        match expression.get_inner_expression() {
            Expression::ChainExpression(chain) => self.oxc_chain(chain, true, false).0,
            Expression::Identifier(id) => {
                let key = self.oxc_binding_key(id.name.as_str());
                vec![W::local_get("$scope"), self.module.data_address(key), W::call("$fs_delete_identifier")]
            }
            Expression::StaticMemberExpression(e) if matches!(e.object, Expression::Super(_)) => {
                let mut code = self.oxc_super_guard();
                code.push(W::call("$fs_delete_super_reference"));
                code
            }
            Expression::ComputedMemberExpression(e) if matches!(e.object, Expression::Super(_)) => {
                // Resolve this before evaluating the key; do not fetch the
                // super base, coerce the key or invoke a property getter.
                let mut code = self.oxc_super_guard();
                code.extend(self.oxc_discard(&e.expression));
                code.push(W::call("$fs_delete_super_reference"));
                code
            }
            Expression::StaticMemberExpression(e) => {
                let mut code = self.oxc_expression(&e.object);
                code.extend(self.oxc_units(e.property.name.as_str().encode_utf16()));
                code.push(W::call("$fs_delete_property_value"));
                code
            }
            Expression::ComputedMemberExpression(e) => {
                let mut code = self.oxc_pair(&e.object, &e.expression);
                code.push(W::call("$fs_delete_property_value"));
                code
            }
            e => {
                let mut code = self.oxc_discard(e);
                code.extend([W::i32_const(1), W::ref_i31()]);
                code
            }
        }
    }
    fn oxc_discard(&mut self, expression: &Expression<'_>) -> InstructionsList {
        if let Expression::UpdateExpression(update) = expression.get_inner_expression() {
            return self.oxc_update(update, false);
        }
        let mut code = self.oxc_expression(expression);
        code.push(W::Drop);
        code
    }
    fn oxc_invalid_call_target(&mut self, call: &CallExpression<'_>) -> InstructionsList {
        let mut code = self.oxc_call(call, None);
        code.extend([W::Drop, W::call("$fs_annexb_call_assignment_error"), W::throw("$JSException")]);
        code
    }
    fn oxc_update(&mut self, e: &UpdateExpression<'_>, used: bool) -> InstructionsList {
        if let SimpleAssignmentTarget::CallExpression(call) = &e.argument {
            return self.oxc_invalid_call_target(call);
        }
        let counter = match &e.argument {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(id) if !self.module_counters.is_empty() =>
                id.reference_id.get().and_then(|id| self.module_counters.get(&id)),
            _ => None,
        };
        if let Some(name) = counter {
            let mut code = Vec::with_capacity(6);
            if used && !e.prefix { code.push(W::global_get(name)); }
            code.extend([W::global_get(name), W::F64Const(1.0),
                if e.operator == UpdateOperator::Increment { W::F64Add } else { W::F64Sub },
                W::global_set(name)]);
            if used {
                if e.prefix { code.push(W::global_get(name)); }
                code.push(W::call("$new_number"));
            }
            return code;
        }
        let old = (used && !e.prefix)
            .then(|| self.current_function().add_local("$old", WasmType::Anyref));
        let value = self
            .current_function()
            .add_local("$updated", WasmType::Anyref);
        let (mut c, read, write) = self.oxc_reference(update_target(&e.argument).unwrap(), &value, true);
        c.extend(read);
        if let Some(old) = &old {
            c.extend([W::call("$ToNumeric"), W::local_tee(old)]);
        }
        c.extend([
            W::call(if e.operator == UpdateOperator::Increment {
                "$increment_number"
            } else {
                "$decrement_number"
            }),
            W::local_set(&value),
        ]);
        c.extend(write);
        if used {
            c.push(W::local_get(old.as_ref().unwrap_or(&value)));
        }
        c
    }
    fn oxc_new(&mut self, e: &NewExpression<'_>) -> InstructionsList {
        let mut code = self.oxc_new_unmarked(e);
        self.oxc_site_marker(&mut code, e.span.start);
        code
    }

    fn oxc_new_unmarked(&mut self, e: &NewExpression<'_>) -> InstructionsList {
        // Each nested expression owns its locals; coroutine snapshots must keep
        // the callee/earlier arguments across a yield in a later argument.
        let callee = self.current_function().add_local("$new_callee", WasmType::Anyref);
        let mut code = self.oxc_expression(&e.callee);
        code.push(W::local_set(&callee));
        let spread = e.arguments.iter().any(|a| matches!(a, Argument::SpreadElement(_)));
        let streamed = if spread {
            let args = self.current_function().add_local("$new_arguments", WasmType::ref_null("$JSArgs"));
            code.extend(self.oxc_arguments(&e.arguments));
            code.push(W::local_set(&args));
            Some(args)
        } else { (e.arguments.len() > 64).then(|| {
            let (arguments, args) = self.oxc_stream_arguments(&e.arguments);
            code.extend(arguments);
            args
        }) };
        let mut args = Vec::new();
        if streamed.is_none() { args.reserve(e.arguments.len()); }
        for argument in e.arguments.iter().filter(|_| streamed.is_none()) {
            let local = self.current_function().add_local("$new_arg", WasmType::Anyref);
            code.extend(self.oxc_expression(argument.as_expression().unwrap()));
            code.push(W::local_set(&local));
            args.push(local);
        }
        let constructor = self.current_function().add_local("$constructor", WasmType::ref_null("$Function"));
        let instance = self.current_function().add_local("$new_instance", WasmType::ref_null("$Object"));
        let metadata = self.current_function().add_local("$metadata", WasmType::ref_null("$FunctionMetadata"));
        let deferred = self.current_function().add_local("$defer_receiver", WasmType::I32);
        let site = self.current_function().add_local("$new_site", WasmType::ref_null("$NewSite"));
        code.extend(self.cached_new_setup(&callee, &constructor, &instance, &metadata, &deferred, &site));
        code.extend([W::local_get(&constructor), W::local_get(&instance)]);
        if let Some(args) = streamed {
            code.extend(Self::oxc_take_arguments(&args));
            code.extend([W::local_get(&metadata), W::call("$call_function")]);
        } else if self.optimize_scalar_arguments && args.len() <= 6 {
            let width = if args.len() <= 4 { 4 } else { 6 };
            for i in 0..width {
                code.push(args.get(i).map(W::local_get).unwrap_or_else(W::ref_null_any));
            }
            code.extend([
                W::i32_const(args.len() as i32), W::local_get(&metadata),
                W::call(if width == 4 { "$fs_call_scalar" } else { "$fs_call_wide" }),
            ]);
        } else {
            code.extend(args.iter().map(W::local_get));
            code.extend([
                W::ArrayNewFixed("$JSArgs".into(), args.len() as u16),
                W::local_get(&metadata), W::call("$call_function"),
            ]);
        }
        let returned = self.current_function().add_local("$new_result", WasmType::Anyref);
        code.extend([
            W::local_set(&returned), W::local_get(&deferred), W::I32Eqz,
            W::r#if(vec![
                W::local_get(&returned), W::local_get(&instance),
                W::ref_cast(WasmType::r#ref("$Object")), W::local_get(&site),
                W::call("$fs_constructor_result_site"),
                W::local_set(&returned),
            ], None),
            W::local_get(&returned),
        ]);
        // Do not retain completed constructors, receivers or arguments in a
        // suspended frame. The site itself intentionally lives with the unit.
        if self.oxc_suspends() {
            for local in args.iter().chain([&callee, &returned]) {
                code.extend([W::ref_null_any(), W::local_set(local)]);
            }
            for (local, ty) in [(&constructor, "$Function"), (&instance, "$Object"),
                                (&metadata, "$FunctionMetadata"), (&site, "$NewSite")] {
                code.extend([W::ref_null(WasmType::ref_null(ty)), W::local_set(local)]);
            }
        }
        code
    }
    // Match ordinary calls: eligible runtimes avoid materializing a JSArgs
    // array, while the general ABI remains available when scalar calls are off.
    fn oxc_fixed_call(&self, code: &mut InstructionsList, length: usize) {
        if self.optimize_scalar_arguments && length <= 4 {
            for _ in length..4 { code.push(W::ref_null_any()); }
            code.extend([W::i32_const(length as i32), W::ref_null_any(), W::call("$fs_call_scalar")]);
        } else {
            code.extend([W::ArrayNewFixed("$JSArgs".into(), length as u16), W::ref_null_any(), W::call("$call_function")]);
        }
    }

    fn oxc_import(&mut self, e: &ImportExpression<'_>) -> InstructionsList {
        let receiver = self.current_function().add_local("$import_receiver", WasmType::Anyref);
        let callee = self.current_function().add_local("$import_callee", WasmType::Anyref);
        let mut code = self.oxc_read("__es", false);
        let key = self.oxc_key("module_import");
        code.extend([W::local_tee(&receiver), self.module.data_address(key), W::call("$fs_get_call_property"), W::local_set(&callee)]);
        let mut arguments = Vec::with_capacity(3);
        let referrer = self.current_function().add_local("$import_referrer", WasmType::Anyref);
        if self.module_code { code.extend(self.oxc_read("*referrer*", false)); }
        else { code.push(W::ref_null_any()); }
        code.push(W::local_set(&referrer));
        arguments.push(referrer);
        for expression in std::iter::once(&e.source).chain(e.options.as_ref()) {
            let value = self.current_function().add_local("$import_argument", WasmType::Anyref);
            code.extend(self.oxc_expression(expression));
            code.push(W::local_set(&value));
            arguments.push(value);
        }
        if e.phase == Some(ImportPhase::Source) {
            if e.options.is_none() {
                let options = self.current_function().add_local("$import_options", WasmType::Anyref);
                code.extend([W::ref_null_any(), W::local_set(&options)]);
                arguments.push(options);
            }
            let phase = self.current_function().add_local("$import_phase", WasmType::Anyref);
            code.extend([W::f64_const(16.0), W::call("$new_number"), W::local_set(&phase)]);
            arguments.push(phase);
        }
        code.extend([W::local_get(&callee), W::ref_null_any(), W::local_set(callee),
            W::local_get(&receiver), W::ref_null_any(), W::local_set(receiver)]);
        let length = arguments.len();
        for argument in arguments {
            code.extend([W::local_get(&argument), W::ref_null_any(), W::local_set(argument)]);
        }
        self.oxc_fixed_call(&mut code, length);
        code
    }

    pub(crate) fn oxc_expression(&mut self, e: &Expression<'_>) -> InstructionsList {
        if let Some((value, flags)) = crate::intrinsics::descriptor_literal(e) {
            let mut code = self.oxc_expression(value);
            code.extend([W::i32_const(flags), W::call("$fs_materialize_descriptor")]);
            return code;
        }
        let bag = match e { Expression::ObjectExpression(o) => crate::intrinsics::descriptor_bag(o), _ => None };
        if let Some((layout, fields)) = bag {
            let mut code = Vec::new();
            for &(_, value) in &fields { code.extend(self.oxc_expression(value)); }
            code.push(W::ArrayNewFixed("$PropertyValuesArray".into(), fields.len() as u16));
            code.push(W::i32_const(layout as i32));
            for i in 0..6 {
                if let Some(&(name, _)) = fields.get(i) {
                    let key = self.oxc_key(name);
                    code.push(self.module.data_address(key));
                } else { code.push(W::i32_const(0)); }
            }
            code.push(W::call("$fs_new_descriptor_bag"));
            return code;
        }
        if matches!(e, Expression::ArrayExpression(_) | Expression::ObjectExpression(_)) {
            if let Some((offset, keyed)) = self.oxc_data_literal(e) {
                let at = self.module.data_address(offset);
                return if keyed { vec![at, self.module.unit_key_table(), W::call("$fs_data_literal_keyed")] }
                    else { vec![at, W::call("$fs_data_literal")] };
            }
        }
        match e {
            Expression::ImportExpression(e) => self.oxc_import(e),
            Expression::ImportMeta(_) => self.oxc_read("*import.meta*", false),
            Expression::ChainExpression(chain) => self.oxc_chain(chain, false, false).0,
            Expression::RegExpLiteral(e) => self.emit_regexp_literal(&regexp(e)),
            Expression::NewExpression(e) => self.oxc_new(e),
            Expression::TaggedTemplateExpression(e) => self.oxc_tagged(e, None),
            Expression::ArrayExpression(a) => self.oxc_array(a),
            Expression::ObjectExpression(o) => self.oxc_object(o),
            Expression::TemplateLiteral(t) => self.oxc_template(t),
            Expression::BigIntLiteral(e) => {
                // Oxc normalizes every radix and separator to decimal digits.
                // Keep very large constants off the operand stack as well.
                let digits = e.value.as_str().as_bytes();
                let mut code = if digits.len() <= 64 {
                    let mut code: InstructionsList = digits.iter()
                        .map(|d| W::i32_const(i32::from(d - b'0'))).collect();
                    code.push(W::ArrayNewFixed("$I32Array".into(), digits.len() as u16));
                    code
                } else {
                    let array = self.current_function().add_local("$bigint_digits", WasmType::ref_null("$I32Array"));
                    let mut code = vec![W::i32_const(0), W::i32_const(digits.len() as i32),
                        W::ArrayNew("$I32Array".into()), W::local_set(&array)];
                    for (index, digit) in digits.iter().enumerate() {
                        code.extend([W::local_get(&array), W::i32_const(index as i32),
                            W::i32_const(i32::from(digit - b'0')), W::ArraySet("$I32Array".into())]);
                    }
                    code.extend([W::local_get(&array), W::ref_cast(WasmType::r#ref("$I32Array")),
                        W::ref_null(WasmType::ref_null("$I32Array")), W::local_set(array)]);
                    code
                };
                code.extend([W::i32_const(10), W::i32_const(0), W::call("$bigint_from_digits")]);
                code
            }
            Expression::NumericLiteral(e) => vec![W::f64_const(e.value), W::call("$new_number")],
            Expression::BooleanLiteral(e) => vec![W::i32_const(i32::from(e.value)), W::ref_i31()],
            Expression::NullLiteral(_) => vec![W::i32_const(2), W::ref_i31()],
            Expression::StringLiteral(e) => {
                let units: Vec<u16> = e.value.encode_utf16().collect();
                let (offset, len) = if units.is_empty() {
                    (-1, 0)
                } else {
                    self.insert_data(&units)
                };
                vec![
                    self.module.data_address(offset),
                    W::i32_const(len),
                    W::call("$new_static_string"),
                ]
            }
            Expression::ClassExpression(c) => self.oxc_class(c, None),
            Expression::FunctionExpression(f) => {
                let native = Function {
                    params: &f.params,
                    body: f.body.as_deref(),
                    expression: None,
                    arrow: false,
                    suspension: u8::from(f.generator) | (u8::from(f.r#async) << 1),
                };
                self.oxc_closure(&native, f.span.start, true)
            }
            Expression::ArrowFunctionExpression(f) => {
                self.oxc_closure(&arrow_function(f), f.span.start, false)
            }
            Expression::YieldExpression(e) => {
                let mut code = e
                    .argument
                    .as_ref()
                    .map_or_else(|| vec![W::ref_null_any()], |e| self.oxc_expression(e));
                if e.delegate {
                    return self.emit_yield_star(code, true);
                }
                code.push(W::call(if self.in_async_generator() {
                    "$__yield_async__"
                } else {
                    "$__yield__"
                }));
                code
            }
            Expression::AwaitExpression(e) => {
                let mut code = self.oxc_expression(&e.argument);
                code.push(self.await_marker(true));
                code
            }
            Expression::NewTarget(_) => vec![self.new_target_value()],
            Expression::ThisExpression(_) => self.derived_this_access_value(),
            Expression::Identifier(e) if self.with_depth == 0 && self.oxc_class_self.contains(&e.span.start) => {
                // A class's own immutable name, read from a function nested
                // in the class: src/class_self.rs may cache it per closure scope.
                let label = format!("{}{}_{}", crate::CLASS_SELF_PREFIX, self.tagged_template_namespace, self.new_sites);
                self.new_sites += 1;
                let mut read = self.oxc_read(e.name.as_str(), false);
                self.current_function().add_local_exact(crate::CLASS_SELF_LOCAL, WasmType::Anyref);
                read.push(W::local_set(crate::CLASS_SELF_LOCAL));
                vec![W::block(label, Signature::default(), read), W::local_get(crate::CLASS_SELF_LOCAL)]
            }
            Expression::Identifier(e) => {
                let mut read = self.oxc_read(e.name.as_str(), false);
                if self.with_depth == 0 && !self.module_reads.is_empty() {
                    let reader = e.reference_id.get().and_then(|id| self.module_reads.get(&id));
                    if let (Some(&reader), [W::LocalGet(_), key, W::Call(name)]) = (reader, read.as_mut_slice()) {
                        if key.i32_identity().is_some() && name == "$get_variable" {
                            *name = reader.into();
                        }
                    }
                }
                read
            },
            Expression::ParenthesizedExpression(e) => self.oxc_expression(&e.expression),
            original @ Expression::BinaryExpression(e) => {
                if let Some(mut code) = self.oxc_symbol_test(original) {
                    code.extend([W::F64ConvertI32S, W::call("$new_number")]);
                    return code;
                }
                if let Some(code) = self.oxc_symbol_comparison(e) { return code; }
                if e.operator == B::In && self.optimize_scalar_arguments {
                    if let Expression::StringLiteral(text) = e.left.get_inner_expression() {
                        if let Some(key) = text.value.as_str().filter(|s| !s.is_empty()) {
                            let name = self.oxc_key(key);
                            let mut code = self.oxc_expression(&e.right);
                            code.extend([self.module.data_address(name), W::call("$fs_query_in")]);
                            return code;
                        }
                    }
                }
                if let Some(value) = empty_string_addend(e) {
                    let mut code = self.oxc_expression(value);
                    code.push(W::call("$fs_add_empty_string"));
                    return code;
                }
                if let Some(lookup) = self.prelude_call {
                    let mut fields = Vec::new();
                    if prelude_arithmetic(original, lookup, &mut fields) == Some(true) {
                        fields.push(W::call("$new_number"));
                        return fields;
                    }
                }
                // `typeof x === "number"` (or ==, !=, !==; either side): the
                // kind test without typeof's string or a string comparison.
                if matches!(e.operator, B::Equality | B::Inequality | B::StrictEquality | B::StrictInequality) {
                    if let Some((argument, kind)) = typeof_literal(&e.left, &e.right).or_else(|| typeof_literal(&e.right, &e.left)) {
                        if let Some((object, name)) = typeof_function_member(argument, kind) {
                            let mut code = self.oxc_expression(object);
                            let name = self.oxc_key(name);
                            code.extend([self.module.data_address(name), W::call("$fs_typeof_named_function")]);
                            if matches!(e.operator, B::Inequality | B::StrictInequality) { code.push(W::I32Eqz); }
                            code.push(W::ref_i31());
                            return code;
                        }
                        let mut code = match argument.get_inner_expression() {
                            Expression::Identifier(id) => self.oxc_read(id.name.as_str(), true),
                            _ => self.oxc_expression(argument),
                        };
                        match kind {
                            0 => code.push(W::call("$fs_typeof_is_undefined")),
                            1 => code.push(W::call("$fs_typeof_is_object")),
                            2 => code.push(W::call("$is_boolean")),
                            4 => code.push(W::call("$is_string")),
                            3 => code.push(W::ref_test(WasmType::r#ref("$Number"))),
                            5 => code.push(W::call("$fs_typeof_is_function")),
                            6 => code.push(W::ref_test(WasmType::r#ref("$Symbol"))),
                            7 => code.push(W::ref_test(WasmType::r#ref("$BigInt"))),
                            _ => code.extend([W::i32_const(kind), W::call("$fs_typeof_is")]),
                        }
                        if matches!(e.operator, B::Inequality | B::StrictInequality) { code.push(W::I32Eqz); }
                        code.push(W::ref_i31());
                        return code;
                    }
                }
                if let Some((operand, text)) = strict_text_operands(e) {
                    let mut code = self.oxc_expression(operand);
                    self.oxc_equal_literal(&mut code, text);
                    if e.operator == B::StrictInequality { code.push(W::I32Eqz); }
                    code.push(W::ref_i31());
                    return code;
                }
                if let Some((operand, text)) = loose_text_operands(e) {
                    let mut code = self.oxc_expression(operand);
                    let units = text.value.encode_utf16().collect::<Vec<_>>();
                    let (offset, length) = self.insert_data(&units);
                    code.extend([self.module.data_address(offset), W::i32_const(length), W::call("$fs_loose_equal_literal")]);
                    if e.operator == B::Inequality { code.push(W::I32Eqz); }
                    code.push(W::ref_i31());
                    return code;
                }
                if let Some(code) = self.oxc_string_chain(e) {
                    return code;
                }
                let lhs = self.oxc_expression(&e.left);
                let rhs = self.oxc_expression(&e.right);
                if matches!(e.operator, B::Equality | B::Inequality | B::StrictEquality | B::StrictInequality) {
                    let strict = matches!(e.operator, B::StrictEquality | B::StrictInequality);
                    let negate = matches!(e.operator, B::Inequality | B::StrictInequality);
                    if let Some(test) = Self::immediate_comparison(&lhs, &rhs, strict, negate) {
                        return test;
                    }
                }
                let mut c = self.oxc_pair_code(lhs, rhs);
                c.push(W::call(binary(e.operator).unwrap()));
                c
            }
            Expression::LogicalExpression(e) => {
                let value = self
                    .current_function()
                    .add_local("$logical", WasmType::Anyref);
                let mut c = self.oxc_expression(&e.left);
                c.extend([W::local_set(&value), W::local_get(&value)]);
                c.push(W::call(if e.operator == L::Coalesce {
                    "$is_null_or_undefined"
                } else {
                    "$cast_ref_to_i32_bool"
                }));
                if e.operator == L::Or {
                    c.push(W::I32Eqz);
                }
                let mut rhs = self.oxc_expression(&e.right);
                rhs.push(W::local_set(&value));
                c.extend([W::r#if(rhs, None), W::local_get(&value)]);
                c
            }
            Expression::ConditionalExpression(e) => {
                let value = self
                    .current_function()
                    .add_local("$conditional", WasmType::Anyref);
                let mut c = self.oxc_expression(&e.test);
                c.push(W::call("$cast_ref_to_i32_bool"));
                let mut yes = self.oxc_expression(&e.consequent);
                yes.push(W::local_set(&value));
                let mut no = self.oxc_expression(&e.alternate);
                no.push(W::local_set(&value));
                c.extend([W::r#if(yes, Some(no)), W::local_get(&value)]);
                c
            }
            Expression::SequenceExpression(e) => {
                let (last, before) = e.expressions.split_last().unwrap();
                let parts = before.iter().map(|item| self.oxc_discard(item)).collect();
                let mut code = self.oxc_split_parts(parts);
                code.extend(self.oxc_expression(last));
                code
            }
            Expression::UnaryExpression(e) => {
                if e.operator == U::Delete { return self.oxc_delete(&e.argument); }
                if e.operator == U::UnaryNegation {
                    if let Expression::NumericLiteral(number) = e.argument.get_inner_expression() {
                        return vec![W::f64_const(-number.value), W::call("$new_number")];
                    }
                }
                // Minified constants: `!0`, `!1` and `void 0` are immediates,
                // so comparisons with them take immediate_comparison.
                match (e.operator, e.argument.get_inner_expression()) {
                    (U::LogicalNot, Expression::NumericLiteral(number)) => {
                        let falsy = number.value == 0.0 || number.value.is_nan();
                        return vec![W::i32_const(i32::from(falsy)), W::ref_i31()];
                    }
                    (U::LogicalNot, Expression::BooleanLiteral(value)) => {
                        return vec![W::i32_const(i32::from(!value.value)), W::ref_i31()];
                    }
                    (U::Void, Expression::NumericLiteral(_) | Expression::StringLiteral(_) | Expression::BooleanLiteral(_)) => {
                        return vec![W::ref_null_any()];
                    }
                    _ => {}
                }
                let mut c = match (e.operator, e.argument.get_inner_expression()) {
                    (U::Typeof, Expression::Identifier(id)) => {
                        self.oxc_read(id.name.as_str(), true)
                    }
                    _ => self.oxc_expression(&e.argument),
                };
                match e.operator {
                    U::Void => c.extend([W::Drop, W::ref_null_any()]),
                    op => c.push(W::call(match op {
                        U::UnaryNegation => "$op_minus",
                        U::UnaryPlus => "$ToNumber",
                        U::LogicalNot => "$logical_not",
                        U::BitwiseNot => "$fs_bit_not",
                        U::Typeof => "$type_of",
                        _ => unreachable!(),
                    })),
                }
                c
            }
            Expression::PrivateFieldExpression(e) => {
                let sym = self.interner.get_or_intern(e.field.name.as_str());
                let (depth, slot) = self
                    .resolve_private_name(sym)
                    .expect("validated private name");
                let mut code = self.oxc_expression(&e.object);
                code.extend(self.private_environment_instructions(depth));
                code.extend([W::i32_const(slot), W::call("$fs_get_private_field")]);
                code
            }
            Expression::PrivateInExpression(e) => {
                let sym = self.interner.get_or_intern(e.left.name.as_str());
                let (depth, slot) = self
                    .resolve_private_name(sym)
                    .expect("validated private name");
                let mut code = self.oxc_expression(&e.right);
                code.extend(self.private_environment_instructions(depth));
                code.extend([
                    W::i32_const(slot),
                    W::call("$fs_private_field_in"),
                    W::ref_i31(),
                ]);
                code
            }
            Expression::ComputedMemberExpression(e) if matches!(e.object, Expression::Super(_))
                && constant_key(&e.expression).is_none() => {
                let mut code = self.oxc_super_guard();
                if primitive_key(&e.expression) {
                    // Literal key evaluation has no observable side effects.
                    code.push(W::call("$get_super"));
                    code.extend(self.oxc_expression(&e.expression));
                } else {
                    let key = self.current_function().add_local("$super_key", WasmType::Anyref);
                    code.extend(self.oxc_expression(&e.expression));
                    code.extend([W::local_set(&key), W::call("$get_super"), W::local_get(&key),
                        W::ref_null_any(), W::local_set(key)]);
                }
                code.extend([W::call("$ToPropertyKey"), self.oxc_super_receiver(),
                    W::call("$fs_get_property_with_receiver")]);
                code
            }
            Expression::StaticMemberExpression(e) if e.property.name == "length" && actual_identifier(&e.object)
                && self.current_function().locals.contains_key(tarnik_ast::NameText::new("$fs_actual_object")) => self.actual_read(None),
            Expression::ComputedMemberExpression(e) if actual_identifier(&e.object)
                && self.current_function().locals.contains_key(tarnik_ast::NameText::new("$fs_actual_object")) => self.actual_read(Some(&e.expression)),
            Expression::StaticMemberExpression(e)
                if !e.optional
                    && e.property.name == "length"
                    && self.elided_rest.as_ref().is_some_and(|(name, _)| {
                        matches!(e.object.get_inner_expression(), Expression::Identifier(id) if id.name == name.as_str())
                    }) =>
            {
                let start = self.elided_rest.as_ref().unwrap().1;
                self.oxc_elided_rest_length(start)
            }
            Expression::ComputedMemberExpression(e)
                if !e.optional
                    && self.elided_rest.as_ref().is_some_and(|(name, start)| {
                        matches!(e.object.get_inner_expression(), Expression::Identifier(id) if id.name == name.as_str())
                            && const_nonneg_i32(&e.expression)
                                .and_then(|k| start.checked_add(k))
                                .is_some()
                    }) =>
            {
                let start = self.elided_rest.as_ref().unwrap().1;
                let index = const_nonneg_i32(&e.expression).unwrap();
                self.oxc_elided_rest_index(start, index)
            }
            Expression::StaticMemberExpression(e) => self.oxc_named_read(&e.object, e.property.name.as_str()),
            Expression::ComputedMemberExpression(e) => {
                if let Some(name) = constant_key(&e.expression) { return self.oxc_named_read(&e.object, name); }
                let mut c = self.oxc_pair(&e.object, &e.expression);
                c.push(W::call(if self.oxc_is_enumerated_key(&e.expression) {
                    "$fs_read_enumerated"
                } else if self.oxc_symbol_key(&e.object, &e.expression) {
                    self.module_symbol_helpers |= crate::SYMBOL_READ;
                    "$fs_symbol_read"
                } else { "$get_property_or_array_value" }));
                c
            }
            Expression::UpdateExpression(e) => self.oxc_update(e, true),
            Expression::AssignmentExpression(e) => {
                if !self.module_counters.is_empty() && e.operator.is_assign() {
                    if let (AssignmentTarget::AssignmentTargetIdentifier(id), Expression::NumericLiteral(n)) = (&e.left, &e.right) {
                        if let Some(name) = id.reference_id.get().and_then(|id| self.module_counters.get(&id)) {
                            return vec![W::F64Const(n.value), W::global_set(name),
                                W::global_get(name), W::call("$new_number")];
                        }
                    }
                }
                if let AssignmentTarget::CallExpression(call) = &e.left {
                    return self.oxc_invalid_call_target(call);
                }
                if assignment_target(&e.left).is_none() {
                    let result = self.current_function().add_local("$assignment_source", WasmType::Anyref);
                    let mut code = self.oxc_expression(&e.right);
                    code.push(W::local_set(&result));
                    code.extend(self.oxc_assignment_pattern(&e.left, vec![W::local_get(&result)]));
                    code.extend([W::local_get(&result), W::ref_null_any(), W::local_set(&result)]);
                    return code;
                }
                if let Some(code) = self.oxc_symbol_update(e) { return code; }

                let value = self
                    .current_function()
                    .add_local("$assigned", WasmType::Anyref);
                let (mut c, read, write) =
                    self.oxc_reference(assignment_target(&e.left).unwrap(), &value, !e.operator.is_assign());
                if e.operator.is_logical() {
                    c.extend(read);
                    c.extend([W::local_set(&value), W::local_get(&value),
                        W::call(if e.operator == A::LogicalNullish {
                            "$is_null_or_undefined"
                        } else { "$cast_ref_to_i32_bool" })]);
                    if e.operator == A::LogicalOr { c.push(W::I32Eqz); }
                    let inferred = inferred_target_name(&e.left, e.span.start);
                    let mut rhs = self.oxc_named_expression(&e.right, inferred);
                    rhs.push(W::local_set(&value));
                    rhs.extend(write);
                    c.extend([W::r#if(rhs, None), W::local_get(&value)]);
                    return c;
                }
                let previous = if !e.operator.is_assign() && self.oxc_suspends() {
                    let previous = self
                        .current_function()
                        .add_local("$compound_previous", WasmType::Anyref);
                    c.extend(read);
                    c.push(W::local_set(&previous));
                    Some(previous)
                } else {
                    if !e.operator.is_assign() {
                        c.extend(read);
                    }
                    None
                };
                let inferred = inferred_target_name(&e.left, e.span.start).filter(|_| e.operator.is_assign());
                c.extend(self.oxc_named_expression(&e.right, inferred));
                if let Some(previous) = previous {
                    c.extend([
                        W::local_set(&value),
                        W::local_get(&previous),
                        W::local_get(&value),
                        W::ref_null_any(),
                        W::local_set(previous),
                    ]);
                }
                let string_target = matches!(&e.left, AssignmentTarget::AssignmentTargetIdentifier(id)
                    if string_binding(id.name.as_str()));
                if e.operator == A::Addition && (string_target || string_valued(&e.right)) {
                    // `s += "text"`: a string sum without add's dispatch.
                    c.push(W::call("$fs_string_concat2"));
                } else if let Some(op) = assignment(e.operator) {
                    c.push(W::call(op));
                }
                c.push(W::local_set(&value));
                c.extend(write);
                c.push(W::local_get(&value));
                c
            }
            Expression::CallExpression(e) => self.oxc_call(e, None),
            _ => unreachable!("checked before lowering"),
        }
    }
}

/// An arena-free native island plan. Each emitted helper owns its regexp site;
/// equal patterns at different sites never share mutable lastIndex state.
pub struct RegExp {
    pub pattern: Vec<u16>,
    pub flags: Vec<u16>,
}
/// Transitional structural outlining still uses the legacy collector. Retrieve
/// the original owner range and lower only literal facts parsed by oxc. Matching
/// the complete pattern/flags guards the seam against differing traversal order.
pub fn regexp_islands(source: &str, kind: crate::lazy::LazyKind) -> Vec<RegExp> {
    use oxc_ast_visit::{walk, Visit};
    let arena = oxc_allocator::Allocator::default();
    let wrapped = match kind {
        crate::lazy::LazyKind::Method | crate::lazy::LazyKind::BaseConstructor => {
            format!("({{{source}}})")
        }
        crate::lazy::LazyKind::DerivedConstructor => format!("(class extends Object {{{source}}})"),
        _ => format!("({source})"),
    };
    let parsed = oxc_parser::Parser::new(&arena, &wrapped, oxc_span::SourceType::script()).parse();
    if !parsed.diagnostics.is_empty() {
        return Vec::new();
    }
    struct Collect {
        root: bool,
        literals: Vec<RegExp>,
    }
    impl<'a> Visit<'a> for Collect {
        fn visit_function(
            &mut self,
            function: &oxc_ast::ast::Function<'a>,
            flags: oxc_syntax::scope::ScopeFlags,
        ) {
            if self.root {
                self.root = false;
                walk::walk_function(self, function, flags);
            }
        }
        fn visit_arrow_function_expression(&mut self, function: &ArrowFunctionExpression<'a>) {
            if self.root {
                self.root = false;
                walk::walk_arrow_function_expression(self, function);
            }
        }
        fn visit_reg_exp_literal(&mut self, literal: &RegExpLiteral<'a>) {
            self.literals.push(regexp(literal));
        }
        // No other native island facts are materialized during this walk.
        fn visit_program(&mut self, program: &Program<'a>) {
            walk::walk_program(self, program);
        }
    }
    let mut collect = Collect {
        root: true,
        literals: Vec::new(),
    };
    collect.visit_program(&parsed.program);
    collect.literals
}
fn regexp(literal: &RegExpLiteral<'_>) -> RegExp {
    let flags = literal
        .raw
        .as_ref()
        .and_then(|s| s.rsplit_once('/').map(|(_, flags)| flags))
        .unwrap_or("");
    RegExp {
        pattern: literal.regex.pattern.text.encode_utf16().collect(),
        flags: flags.encode_utf16().collect(),
    }
}
/// The most keys a shaped object literal takes (`oxc_shaped_literal`).
const WIDE_LITERAL_KEYS: usize = 32;
/// The most properties of a literal that `oxc_layout_prefix` takes: the
/// runtime's FS_SHAPE_KEYS and the bits of its masks. It also bounds the values
/// a frame holds while a later one runs, as `oxc_arguments` does.
const LAYOUT_KEYS: usize = 64;

impl WasmTranslator {
    pub(crate) fn emit_regexp_literal(&mut self, literal: &RegExp) -> InstructionsList {
        use tarnik_ast::Global;
        let site = format!(
            "$fs_regexp_site_{}_{}",
            self.tagged_template_namespace, self.regexp_literal_sites
        );
        self.regexp_literal_sites += 1;
        self.module.globals.insert(
            site.clone().into(),
            Global {
                name: site.clone().into(),
                ty: WasmType::Anyref,
                init: vec![W::ref_null_any()],
                mutable: true,
            },
        );
        let (pattern, length) = if literal.pattern.is_empty() {
            (-1, 0)
        } else {
            self.insert_data(&literal.pattern)
        };
        let (flags, flag_length) = if literal.flags.is_empty() {
            (-1, 0)
        } else {
            self.insert_data(&literal.flags)
        };
        vec![
            W::global_get(&site),
            self.module.data_address(pattern),
            W::i32_const(length),
            self.module.data_address(flags),
            W::i32_const(flag_length),
            W::call("$fs_regexp_literal_record"),
            W::global_set(&site),
            W::global_get(&site),
            W::call("$fs_regexp_from_record"),
        ]
    }
}

/// Native declaration islands initialize bindings predeclared by tier 0.
pub(super) fn initialize_island_bindings(cursor: &mut tarnik_ast::cursor::InstructionsCursor<'_>) {
    while let Some(instruction) = cursor.next() {
        // Static blocks retain their own variable environment.
        if matches!(&instruction, W::Block { label, .. } if label == "$fs_static_block_boundary") { continue; }
        if instruction == W::call("$declare_variable") {
            cursor.replace_current(vec![W::local_get("$meta"), W::ref_cast(WasmType::r#ref("$Scope")), W::call("$fs_tier0_initialize_binding")]);
        }
        if instruction.is_block_type() {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) { initialize_island_bindings(cursor); }
            cursor.exit_block();
        }
    }
}

/// The first multi-field run of `this.name = value;` in a function body's
/// statement list (`oxc_field_run`), as (start, length): distinct names other
/// than `__proto__`, and values that are parameters, literals, or `||`, `&&`,
/// `??` and `?:` of those, so that no code runs between the stores. A run
/// of one leading store is used only if there is no longer run. (0, 0)
/// when there is none.
pub fn field_run(statements: &[Statement<'_>], params: &FormalParameters<'_>) -> (usize, usize) {
    let parameters: Vec<&str> = params.items.iter().filter_map(|item| match &item.pattern {
        BindingPattern::BindingIdentifier(id) => Some(id.name.as_str()),
        _ => None,
    }).collect();
    fn pure(e: &Expression<'_>, parameters: &[&str]) -> bool {
        match e {
            Expression::NumericLiteral(_) | Expression::StringLiteral(_) | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_) => true,
            Expression::Identifier(id) => parameters.contains(&id.name.as_str()),
            Expression::ParenthesizedExpression(p) => pure(&p.expression, parameters),
            Expression::LogicalExpression(l) => pure(&l.left, parameters) && pure(&l.right, parameters),
            Expression::ConditionalExpression(c) => pure(&c.test, parameters) && pure(&c.consequent, parameters) && pure(&c.alternate, parameters),
            Expression::UnaryExpression(u) => u.operator == U::UnaryNegation && matches!(u.argument, Expression::NumericLiteral(_)),
            _ => false,
        }
    }
    let store = |statement: &Statement<'_>, names: &[String]| -> Option<String> {
        let Statement::ExpressionStatement(s) = statement else { return None };
        let Expression::AssignmentExpression(a) = &s.expression else { return None };
        if a.operator != A::Assign { return None; }
        let AssignmentTarget::StaticMemberExpression(member) = &a.left else { return None };
        if !matches!(member.object, Expression::ThisExpression(_)) { return None; }
        let name = member.property.name.as_str();
        (name != "__proto__" && !names.iter().any(|seen| seen == name) && names.len() < 16 && pure(&a.right, &parameters)).then(|| name.to_owned())
    };
    // Only one store sequence gets a cache. A lone leading field must
    // not hide a longer sequence after a non-trivial initializer.
    let mut leading = 0;
    let mut start = 0;
    while start < statements.len() {
        let mut names: Vec<String> = Vec::new();
        while let Some(name) = statements.get(start + names.len()).and_then(|s| store(s, &names)) {
            names.push(name);
        }
        if names.len() >= 2 { return (start, names.len()); }
        if start == 0 { leading = names.len(); }
        start += names.len().max(1);
    }
    (0, leading)
}

/// A literal operand is pure and its UTF-16 data are already in the unit.
pub fn strict_text_operands<'a, 'b>(expr: &'b BinaryExpression<'a>) -> Option<(&'b Expression<'a>, &'b StringLiteral<'a>)> {
    if !matches!(expr.operator.as_str(), "===" | "!==") { return None; }
    match (expr.left.get_inner_expression(), expr.right.get_inner_expression()) {
        (_, Expression::StringLiteral(text)) => Some((&expr.left, text)),
        (Expression::StringLiteral(text), _) => Some((&expr.right, text)),
        _ => None,
    }
}

/// `==` or `!=` with a string literal whose ToNumber is NaN: no Number,
/// Boolean, BigInt, Symbol, null or undefined equals it, so only strings
/// (by their units) and objects (by ToPrimitive) need comparing. Literals
/// that are empty, padded with whitespace, or contain a digit or "Infinity"
/// could convert to a number and keep the general comparison.
pub fn loose_text_operands<'a, 'b>(expr: &'b BinaryExpression<'a>) -> Option<(&'b Expression<'a>, &'b StringLiteral<'a>)> {
    if !matches!(expr.operator, B::Equality | B::Inequality) { return None; }
    let (operand, text) = match (expr.left.get_inner_expression(), expr.right.get_inner_expression()) {
        (_, Expression::StringLiteral(text)) => (&expr.left, text),
        (Expression::StringLiteral(text), _) => (&expr.right, text),
        _ => return None,
    };
    let value = text.value.as_str()?;
    let space = |c: char| c.is_whitespace() || c == '\u{FEFF}';
    let nan = !value.is_empty()
        && !value.starts_with(space)
        && !value.ends_with(space)
        && !value.bytes().any(|b| b.is_ascii_digit())
        && value.trim_start_matches(['+', '-']) != "Infinity";
    nan.then_some((operand, text))
}

/// Whether `+` with this operand always yields a string: a literal, a
/// template, `typeof`, or a sum with such an operand.
pub fn string_valued(expr: &Expression<'_>) -> bool {
    string_valued_with(expr, &string_binding)
}

fn string_valued_with(expr: &Expression<'_>, string: &dyn Fn(&str) -> bool) -> bool {
    match expr.get_inner_expression() {
        Expression::StringLiteral(_) | Expression::TemplateLiteral(_) => true,
        Expression::UnaryExpression(unary) => unary.operator == U::Typeof,
        Expression::BinaryExpression(sum) => sum.operator == B::Addition
            && (string_valued_with(&sum.left, string) || string_valued_with(&sum.right, string)),
        Expression::ConditionalExpression(c) => string_valued_with(&c.consequent, string) && string_valued_with(&c.alternate, string),
        Expression::LogicalExpression(l) => string_valued_with(&l.left, string) && string_valued_with(&l.right, string),
        Expression::SequenceExpression(sequence) => sequence.expressions.last().is_some_and(|last| string_valued_with(last, string)),
        Expression::AssignmentExpression(a) => a.operator == A::Assign && string_valued_with(&a.right, string),
        Expression::Identifier(id) => string(id.name.as_str()),
        _ => false,
    }
}

/// A function being lowered and, once a query needed it, its proven string
/// bindings (`string_bindings`). The proof walks the whole body, nested
/// functions included, so it is computed only when lowering first asks about
/// a name: most functions never do.
struct StringBindings {
    // Erased borrows of the function being lowered: `StringBindingsFrame`
    // pops this entry before `oxc_body_checked` returns, while they are live.
    params: *const FormalParameters<'static>,
    body: Option<*const FunctionBody<'static>>,
    set: Option<std::collections::HashSet<String>>,
}

std::thread_local! {
    /// The functions being lowered, innermost last; `None` for one whose
    /// names may belong to other environments. A nested function reads its
    /// outer functions' sets: their proofs already account for every
    /// reference inside it.
    static STRING_BINDINGS: std::cell::RefCell<Vec<Option<StringBindings>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether `name` is a proven string binding of a function being lowered.
fn string_binding(name: &str) -> bool {
    STRING_BINDINGS.with(|frames| frames.borrow_mut().iter_mut().rev().flatten().any(|frame| {
        frame.set.get_or_insert_with(|| {
            // SAFETY: the frame is still on the stack, so `oxc_body_checked`
            // still borrows the function these pointers came from.
            let (params, body) = unsafe { (&*frame.params, frame.body.map(|body| &*body)) };
            string_bindings(params, body)
        }).contains(name)
    }))
}

/// Pops the function's frame of `STRING_BINDINGS` on every exit.
struct StringBindingsFrame;
impl StringBindingsFrame {
    fn enter(f: Option<&Function<'_, '_>>) -> Self {
        let frame = f.map(|f| StringBindings {
            params: std::ptr::from_ref(f.params).cast(),
            body: f.body.map(|body| std::ptr::from_ref(body).cast()),
            set: None,
        });
        STRING_BINDINGS.with(|frames| frames.borrow_mut().push(frame));
        StringBindingsFrame
    }
}
impl Drop for StringBindingsFrame {
    fn drop(&mut self) { STRING_BINDINGS.with(|frames| { frames.borrow_mut().pop(); }); }
}

/// The names of a function's own bindings that hold a string whenever any
/// code reads them, so `+` with them can take the string concatenation
/// helpers. A name qualifies when, in the function and everything nested in
/// it (names are compared as text, so any second declaration disqualifies):
/// - it has exactly one declaration, a `var`/`let`/`const` declarator of a
///   plain identifier with an initializer, which is a statement of a
///   statement list (or the `var` of a `for` statement's init);
/// - every reference to it lies after that declarator and inside that list
///   (or the `for` statement if it is not itself a list item), and none
///   is in a function declaration (hoisted and callable earlier).
///   The declarator has run first, so no read sees the `undefined` of a
///   hoisted `var` (a `let` or `const` read earlier throws instead, as before);
/// - its initializer and every write are string-valued (with the other
///   qualifying names, a greatest fixed point), the writes being `name =
///   string` or `name += anything` (a string plus anything is a string);
///   every other write (update, destructuring, `for-in`) disqualifies it;
/// - nothing in the function uses direct `eval` or `with`.
///
/// Bodies over 8 KiB of source prove nothing (see `MAX_PROOF_BYTES`).
fn string_bindings<'a>(params: &FormalParameters<'a>, body: Option<&FunctionBody<'a>>) -> std::collections::HashSet<String> {
    use oxc_ast_visit::{Visit, walk};
    use std::collections::{HashMap, HashSet};
    /// `string_valued_with` of an expression, as a formula over names.
    /// Names borrow the source text, so the walk allocates no strings.
    enum Form<'a> { Yes, No, Name(&'a str), Any(Box<Form<'a>>, Box<Form<'a>>), All(Box<Form<'a>>, Box<Form<'a>>) }
    impl<'a> Form<'a> {
        fn of(expr: &Expression<'a>) -> Form<'a> {
            let pair = |a: &Expression<'a>, b: &Expression<'a>| (Box::new(Form::of(a)), Box::new(Form::of(b)));
            match expr.get_inner_expression() {
                Expression::StringLiteral(_) | Expression::TemplateLiteral(_) => Form::Yes,
                Expression::UnaryExpression(unary) if unary.operator == U::Typeof => Form::Yes,
                Expression::BinaryExpression(sum) if sum.operator == B::Addition => { let (a, b) = pair(&sum.left, &sum.right); Form::Any(a, b) }
                Expression::ConditionalExpression(c) => { let (a, b) = pair(&c.consequent, &c.alternate); Form::All(a, b) }
                Expression::LogicalExpression(l) => { let (a, b) = pair(&l.left, &l.right); Form::All(a, b) }
                Expression::SequenceExpression(sequence) => sequence.expressions.last().map_or(Form::No, Form::of),
                Expression::AssignmentExpression(a) if a.operator == A::Assign => Form::of(&a.right),
                Expression::Identifier(id) => Form::Name(id.name.as_str()),
                _ => Form::No,
            }
        }
        fn holds(&self, names: &HashSet<&'a str>) -> bool {
            match self {
                Form::Yes => true,
                Form::No => false,
                Form::Name(name) => names.contains(name),
                Form::Any(a, b) => a.holds(names) || b.holds(names),
                Form::All(a, b) => a.holds(names) && b.holds(names),
            }
        }
    }
    struct Declaration<'a> { end: u32, region: Option<u32>, init: Option<Form<'a>> }
    #[derive(Default)]
    struct Facts<'a> {
        regions: HashMap<u32, u32>,
        declarations: HashMap<&'a str, Vec<Declaration<'a>>>,
        // The forms of `name = value`; `name += value` is always a string.
        writes: HashMap<&'a str, Vec<Form<'a>>>,
        reads: HashMap<&'a str, Vec<(u32, bool)>>,
        excluded: HashSet<&'a str>,
        target: bool,
        hoisted: u32,
        dynamic: bool,
    }
    impl<'a> Facts<'a> {
        fn region(&mut self, declaration: &VariableDeclaration<'a>, end: u32) {
            for declarator in &declaration.declarations { self.regions.entry(declarator.span.start).or_insert(end); }
        }
        fn for_region(&mut self, it: &ForStatement<'a>, end: u32) {
            if let Some(ForStatementInit::VariableDeclaration(declaration)) = &it.init {
                if declaration.kind == VariableDeclarationKind::Var { self.region(declaration, end); }
            }
        }
        fn read(&mut self, id: &IdentifierReference<'a>) {
            if id.name == "eval" { self.dynamic = true; }
            if self.target { self.excluded.insert(id.name.as_str()); return; }
            self.reads.entry(id.name.as_str()).or_default().push((id.span.start, self.hoisted > 0));
        }
    }
    impl<'a> Visit<'a> for Facts<'a> {
        fn visit_statements(&mut self, statements: &oxc_allocator::Vec<'a, Statement<'a>>) {
            if let Some(last) = statements.last() {
                let end = last.span().end;
                for statement in statements.iter() {
                    if let Statement::VariableDeclaration(declaration) = statement { self.region(declaration, end); }
                    // A minifier can fold `var s = ""; for (...)` into
                    // `for (var s = "", ...)`. Even a zero-trip loop runs
                    // its initializer before the rest of this same list.
                    // Nested or conditional loops keep the shorter region
                    // assigned in visit_for_statement.
                    if let Statement::ForStatement(it) = statement { self.for_region(it, end); }
                }
            }
            walk::walk_statements(self, statements);
        }
        fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
            self.for_region(it, it.span.end);
            walk::walk_for_statement(self, it);
        }
        fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
            if let BindingPattern::BindingIdentifier(id) = &it.id {
                let region = self.regions.get(&it.span.start).copied();
                self.declarations.entry(id.name.as_str()).or_default()
                    .push(Declaration { end: it.span.end, region, init: it.init.as_ref().map(Form::of) });
                if let Some(init) = &it.init { self.visit_expression(init); }
            } else {
                walk::walk_variable_declarator(self, it);
            }
        }
        fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
            self.excluded.insert(it.name.as_str());
        }
        fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
            self.read(it);
        }
        fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
            if let AssignmentTarget::AssignmentTargetIdentifier(id) = &it.left {
                match it.operator {
                    A::Assign => self.writes.entry(id.name.as_str()).or_default().push(Form::of(&it.right)),
                    // A read of the string, then a string.
                    A::Addition => self.read(id),
                    _ => { self.excluded.insert(id.name.as_str()); }
                }
                self.visit_expression(&it.right);
            } else {
                walk::walk_assignment_expression(self, it);
            }
        }
        fn visit_assignment_target(&mut self, it: &AssignmentTarget<'a>) {
            let outer = std::mem::replace(&mut self.target, true);
            walk::walk_assignment_target(self, it);
            self.target = outer;
        }
        fn visit_update_expression(&mut self, it: &UpdateExpression<'a>) {
            let outer = std::mem::replace(&mut self.target, true);
            walk::walk_update_expression(self, it);
            self.target = outer;
        }
        fn visit_function(&mut self, it: &oxc_ast::ast::Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            let declaration = it.is_declaration();
            self.hoisted += u32::from(declaration);
            walk::walk_function(self, it, flags);
            self.hoisted -= u32::from(declaration);
        }
        fn visit_with_statement(&mut self, it: &WithStatement<'a>) {
            self.dynamic = true;
            walk::walk_with_statement(self, it);
        }
    }
    let Some(body) = body else { return HashSet::new() };
    // The proof walks everything nested in the body, and every enclosing
    // function proves its own names over the same code, so large bodies
    // (module and bundle wrappers) would dominate its cost. Skipping them
    // only forgoes the fast path for their own names.
    const MAX_PROOF_BYTES: u32 = 8 * 1024;
    if body.span.end - body.span.start > MAX_PROOF_BYTES { return HashSet::new(); }
    let mut facts = Facts::default();
    facts.visit_formal_parameters(params);
    facts.visit_function_body(body);
    if facts.dynamic { return HashSet::new(); }
    let mut names: HashSet<&'a str> = facts.declarations.iter().filter_map(|(&name, declarations)| {
        let [Declaration { end, region: Some(region), init: Some(_) }] = declarations.as_slice() else { return None };
        if facts.excluded.contains(name) { return None; }
        let after = facts.reads.get(name).is_none_or(|reads| reads.iter().all(|&(at, hoisted)| !hoisted && at >= *end && at <= *region));
        after.then_some(name)
    }).collect();
    loop {
        let failed: Vec<&'a str> = names.iter().copied().filter(|name| {
            !facts.declarations[name][0].init.as_ref().unwrap().holds(&names)
                || facts.writes.get(name).is_some_and(|writes| writes.iter().any(|form| !form.holds(&names)))
        }).collect();
        if failed.is_empty() { return names.into_iter().map(str::to_owned).collect(); }
        for name in failed { names.remove(&name); }
    }
}

/// The UTF-16 units of an operand whose evaluation cannot be observed.
fn pure_text(expr: &Expression<'_>) -> Option<Vec<u16>> {
    match expr.get_inner_expression() {
        Expression::StringLiteral(text) => Some(text.value.encode_utf16().collect()),
        Expression::TemplateLiteral(t) if t.expressions.is_empty() => Some(t.quasis[0].value.cooked?.encode_utf16().collect()),
        _ => None,
    }
}

/// The other operand of literal empty-string addition uses a default primitive hint.
pub fn empty_string_addend<'b, 'a>(expr: &'b BinaryExpression<'a>) -> Option<&'b Expression<'a>> {
    if expr.operator != B::Addition { return None; }
    let empty = |value: &Expression<'a>| matches!(value.get_inner_expression(), Expression::StringLiteral(s) if s.value.encode_utf16().next().is_none());
    if empty(&expr.left) { Some(&expr.right) }
    else if empty(&expr.right) { Some(&expr.left) } else { None }
}

pub fn typeof_literal<'b, 'a>(typeof_side: &'b Expression<'a>, literal: &Expression<'_>) -> Option<(&'b Expression<'a>, i32)> {
    match (typeof_side.get_inner_expression(), literal.get_inner_expression()) {
        (Expression::UnaryExpression(unary), Expression::StringLiteral(name)) if unary.operator == U::Typeof => {
            let kind = ["undefined", "object", "boolean", "number", "string", "function", "symbol", "bigint"]
                .iter().position(|kind| kind.encode_utf16().eq(name.value.encode_utf16())).map_or(-1, |kind| kind as i32);
            Some((&unary.argument, kind))
        }
        _ => None,
    }
}


/// A plain named read whose result is being tested for callability.
pub fn typeof_function_member<'b, 'a>(argument: &'b Expression<'a>, kind: i32) -> Option<(&'b Expression<'a>, &'b str)> {
    let argument = argument.get_inner_expression();
    if kind != 5 || argument.as_member_expression().is_none_or(|member| member.optional()) { return None; }
    named_member(argument).filter(|(object, _)| !matches!(object, Expression::Super(_)))
}
