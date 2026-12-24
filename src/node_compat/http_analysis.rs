//! Recognize synchronous request listeners whose two arguments stay private.
//! The caller supplies the intrinsic function source once per registration and
//! guards the active listener and library hooks separately at dispatch.
//! EventEmitter's rejection capture must be off so a returned response
//! cannot be observed via its `then` property.

use oxc_ast::ast::*;
use oxc_span::SourceType;

// The guest uses the same values to select its private response methods.
#[derive(Debug, PartialEq)]
pub(crate) enum Plan {
    Guarded = 1,
    Direct = 2,
}

pub(crate) fn classify(source: &str) -> Option<Plan> {
    // This optional parse happens on the worker. Bound both source and AST
    // complexity before parsing, including arbitrarily nested expressions.
    if source.len() > 4096 || source.bytes().filter(u8::is_ascii_punctuation).count() > 256 {
        return None;
    }
    let arena = oxc_allocator::Allocator::default();
    let Ok(expression) =
        oxc_parser::Parser::new(&arena, source, SourceType::mjs()).parse_expression()
    else {
        return None;
    };
    enum Body<'a> {
        Block(&'a FunctionBody<'a>),
        Concise(&'a Expression<'a>),
    }
    let (parameters, body) = match &expression {
        Expression::ArrowFunctionExpression(f) if !f.r#async => {
            let body = match &f.body {
                ArrowFunctionBody::FunctionBody(body) => Body::Block(body),
                expr => {
                    let Some(expr) = expr.as_expression() else {
                        return None;
                    };
                    Body::Concise(expr)
                }
            };
            (&f.params, body)
        }
        Expression::FunctionExpression(f) if !f.r#async && !f.generator => {
            let Some(body) = &f.body else { return None };
            (&f.params, Body::Block(body))
        }
        _ => return None,
    };
    let [first, second] = &parameters.items[..] else {
        return None;
    };
    if parameters.rest.is_some() || first.initializer.is_some() || second.initializer.is_some() {
        return None;
    }
    let (BindingPattern::BindingIdentifier(req), BindingPattern::BindingIdentifier(res)) =
        (&first.pattern, &second.pattern)
    else {
        return None;
    };
    let request = req.name.as_str();
    let response = res.name.as_str();
    if request == response
        || matches!(request, "arguments" | "eval")
        || matches!(response, "arguments" | "eval")
    {
        return None;
    }
    let mut listener = Listener {
        request,
        response,
        reentrant: false,
    };
    match body {
        Body::Block(b) => {
            listener.block(&b.statements, true)?;
        }
        Body::Concise(expr) => {
            listener.response_call(expr, true).then_some(())?;
        }
    }
    Some(if listener.reentrant {
        Plan::Guarded
    } else {
        Plan::Direct
    })
}

struct Listener<'a> {
    request: &'a str,
    response: &'a str,
    reentrant: bool,
}

impl Listener<'_> {
    // Only the last statement may finish the response. If it branches, both
    // arms must finish. Return the maximum number of headers on any path,
    // or None for unsupported code. A second header always needs streams.
    fn block(&mut self, statements: &[Statement<'_>], finish: bool) -> Option<u8> {
        if finish && statements.is_empty() {
            return None;
        }
        let mut headers = 0;
        for (index, statement) in statements.iter().enumerate() {
            headers += self.statement(statement, finish && index + 1 == statements.len())?;
            if headers > 1 {
                return None;
            }
        }
        Some(headers)
    }

    fn statement(&mut self, statement: &Statement<'_>, finish: bool) -> Option<u8> {
        match statement {
            Statement::BlockStatement(b) => self.block(&b.body, finish),
            Statement::IfStatement(i) if self.value(&i.test) => {
                let yes = self.statement(&i.consequent, finish)?;
                let no = match &i.alternate {
                    Some(s) => self.statement(s, finish)?,
                    None if !finish => 0,
                    None => return None,
                };
                Some(yes.max(no))
            }
            Statement::VariableDeclaration(decl) if !finish && decl.kind == VariableDeclarationKind::Const => {
                decl.declarations.iter().all(|d| {
                    matches!(&d.id, BindingPattern::BindingIdentifier(id) if self.other(id.name.as_str()))
                        && d.init.as_ref().is_some_and(|e| self.value(e))
                }).then_some(0)
            }
            Statement::ExpressionStatement(s) => self.response_call(&s.expression, finish)
                .then_some(u8::from(!finish)),
            Statement::ReturnStatement(s) if finish => self.response_call(s.argument.as_ref()?, true)
                .then_some(0),
            _ => None,
        }
    }

    fn response_call(&mut self, expr: &Expression<'_>, finish: bool) -> bool {
        let Expression::CallExpression(call) = expr else {
            return false;
        };
        let Expression::StaticMemberExpression(member) = &call.callee else {
            return false;
        };
        let allowed = match (finish, member.property.name.as_str()) {
            (true, "end") => call.arguments.len() <= 1,
            (false, "setHeader") => call.arguments.len() == 2,
            _ => false,
        };
        allowed
            && !call.optional
            && !member.optional
            && member.object.is_specific_id(self.response)
            && self.arguments(&call.arguments)
    }

    fn other(&self, name: &str) -> bool {
        name != self.request && name != self.response && !matches!(name, "arguments" | "eval")
    }

    fn arguments(&mut self, args: &[Argument<'_>]) -> bool {
        args.iter()
            .all(|a| a.as_expression().is_some_and(|e| self.value(e)))
    }

    // Call arguments and local values can use the two string fields. There
    // is no other way to refer to either parameter. Keep dynamic scope,
    // assignments, nested functions and unfamiliar syntax on the general path.
    fn value(&mut self, e: &Expression<'_>) -> bool {
        // Only primitive operations and reads of the two private strings
        // are free of application callbacks. Even a bare name might resolve
        // through a getter. In that case recheck hooks before committing.
        match e {
            Expression::StaticMemberExpression(m) if m.object.is_specific_id(self.request) => {}
            Expression::StringLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::TemplateLiteral(_)
            | Expression::BinaryExpression(_)
            | Expression::LogicalExpression(_)
            | Expression::ConditionalExpression(_)
            | Expression::ParenthesizedExpression(_) => {}
            _ => self.reentrant = true,
        }
        match e {
            Expression::Identifier(id) => self.other(id.name.as_str()),
            Expression::StringLiteral(_) | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_) | Expression::NumericLiteral(_) => true,
            Expression::StaticMemberExpression(m) if m.object.is_specific_id(self.request) => {
                !m.optional && matches!(m.property.name.as_str(), "url" | "method")
            }
            Expression::StaticMemberExpression(m) => !m.optional && self.value(&m.object),
            Expression::CallExpression(c) => {
                // The callee's receiver is an implicit argument.
                !c.optional
                    && !matches!(c.callee.get_inner_expression(), Expression::StaticMemberExpression(m)
                        if m.object.is_specific_id(self.request))
                    && self.value(&c.callee) && self.arguments(&c.arguments)
            }
            Expression::NewExpression(c) => self.value(&c.callee) && self.arguments(&c.arguments),
            Expression::TemplateLiteral(t) => t.expressions.iter().all(|e| self.value(e)),
            Expression::BinaryExpression(b) => self.value(&b.left) && self.value(&b.right),
            Expression::LogicalExpression(b) => self.value(&b.left) && self.value(&b.right),
            Expression::ConditionalExpression(c) => {
                self.value(&c.test) && self.value(&c.consequent) && self.value(&c.alternate)
            }
            Expression::ParenthesizedExpression(p) => self.value(&p.expression),
            Expression::ObjectExpression(o) => o.properties.iter().all(|p| {
                matches!(p, ObjectPropertyKind::ObjectProperty(p)
                    if !p.method && !p.computed && p.kind == PropertyKind::Init && self.value(&p.value))
            }),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Plan, classify};

    fn eligible(source: &str) -> bool {
        classify(source).is_some()
    }

    #[test]
    fn only_skip_rechecks_when_no_application_code_can_intervene() {
        for (body, plan) in [
            ("b.end(a.method + a.url)", Plan::Direct),
            ("b.setHeader('x', 'y'); b.end('hello')", Plan::Direct),
            ("b.end(body)", Plan::Guarded),
            ("b.end(getBody())", Plan::Guarded),
            (
                "b.setHeader('x', helper.value); b.end('hello')",
                Plan::Guarded,
            ),
        ] {
            assert_eq!(classify(&format!("(a,b) => {{ {body} }}")), Some(plan));
        }
    }

    #[test]
    fn accepts_synchronous_terminal_paths() {
        for source in [
            "(request, response) => { response.end(); }",
            "(req,res) => res.end()",
            "(req,res) => res.end(JSON.stringify({ url: req.url }))",
            "(req,res) => { return res.end(req.method); }",
            "function send(a,b) { b.setHeader('x', a.url); return b.end(body); }",
            "(a,b) => { if (ok) return b.end(); else b.end(body); }",
            "function send(a, b) { 'use strict'; b.end(a.method + ' ' + a.url); }",
            "(a,b) => { if (a.method === 'GET') b.setHeader('x', a.url); b.end(body); }",
            r#"(req,res) => {
                const url = new URL(req.url, 'http://localhost');
                const name = url.searchParams.get('name');
                if (url.pathname === '/greet') {
                    res.setHeader('content-type', 'application/json');
                    res.end(JSON.stringify({name}));
                } else {
                    res.setHeader('content-type', 'text/plain');
                    res.end(`Hello ${name}`);
                }
            }"#,
        ] {
            assert!(eligible(source), "{source}");
        }
    }

    #[test]
    fn allows_at_most_one_header_per_path() {
        let header = "res.setHeader('x', req.url);";
        let other = "res.setHeader('y', '2');";
        assert!(eligible(&format!(
            "(req,res) => {{ if (ok) {header} else {other} return res.end(); }}"
        )));
        for prefix in [
            format!("{header} {other}"),
            format!("{header} {header}"),
            format!("if (ok) {header} {other}"),
            format!("if (ok) {header} else {other} {header}"),
            format!("{header} if (ok) {{ if (x) {other} }}"),
        ] {
            assert!(
                !eligible(&format!("(req,res) => {{ {prefix} res.end() }}")),
                "{prefix}"
            );
        }
        assert!(!eligible(&format!(
            "(req,res) => {{ {header} if (ok) res.end(); else {{ {other} res.end(); }} }}"
        )));
    }

    #[test]
    fn requires_a_complete_listener_with_two_simple_parameters() {
        for source in [
            "function () { [native code] }",
            "(req,res) => { res.end() } extra",
            "async (req,res) => { res.end() }",
            "async (req,res) => res.end()",
            "(req,res) => res.setHeader('x', '1')",
            "(req,res) => res.end(req)",
            "(req,res) => res.end().then(done)",
            "(req,res) => (res.end(), res)",
            "function* gen(req,res) { res.end() }",
            "({ url },res) => { res.end(url) }",
            "(req,res=f()) => { res.end() }",
            "(req,res,...args) => { res.end() }",
            "function f(r,r) { r.end() }",
            "function f(arguments,res) { res.end() }",
        ] {
            assert!(!eligible(source), "{source}");
        }
        assert!(!eligible(&format!(
            "(a,b)=>{{b.end('{}')}}",
            "a".repeat(4096)
        )));
        assert!(!eligible(&format!(
            "(a,b)=>{{b.end({}1{})}}",
            "(".repeat(128),
            ")".repeat(128)
        )));
    }

    #[test]
    fn rejects_escapes_dynamic_scope_and_extra_operations() {
        for body in [
            "const r = req; res.end(r.url)",
            "const r = res; r.end()",
            "const leak = {req}; res.end()",
            "const leak = {get x(){return res}}; res.end()",
            "const k = {[capture(req)]:0}; res.end()",
            "const leak = () => req.url; res.end()",
            "function f() { res.end() } res.end()",
            "if (ready) { const res = other; res.end() } else res.end()",
            "req = other; res.end()",
            "res.end(expose(res))",
            "res.end(req.url())",
            "res.end(arguments[0])",
            "res.end(this)",
            "res.end((eval)('req'))",
            r#"res.end(\u0065val('res'))"#,
            r#"res.end(\u0072eq)"#,
            "with (obj) { res.end() }",
            "res.end(req.headers)",
            "res.end(res.socket)",
            "res.setHeader('x', res.end())",
            "res.setHeader('x', 1).end()",
            "res.end('body', callback)",
            "res.end(...values)",
            "res?.end()",
            "res['end']()",
            "res.end(); res.end()",
            "if (ready) res.end()",
            "if (ready) res.end(); res.end()",
            "return res",
            "return res.setHeader('x', '1')",
            "return res.end(); res.end()",
            "return res.end(res)",
            "return res.end() && later()",
            "if (ready) return res.end(); res.end()",
            "res.end(); later()",
        ] {
            assert!(!eligible(&format!("(req,res) => {{ {body} }}")), "{body}");
        }
    }
}
