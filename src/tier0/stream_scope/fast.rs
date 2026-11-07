//! Binding ownership for flat statements and validated deferred scope packets.
//! Unsupported syntax discards these borrowed facts and uses semantic collection.
use super::*;
use oxc_span::GetSpan;

struct Environment<'a> {
    packet: Option<&'a oxc_ast::preparse::ScopeSummary<'a>>,
    params: Option<&'a FormalParameters<'a>>,
    name: Option<&'a str>,
    ordinary: bool,
}
impl Environment<'_> {
    fn owns(&self, name: &str) -> bool {
        self.name == Some(name) || (self.ordinary && name == "arguments")
            || self.packet.is_some_and(|p| p.declarations.iter().any(|(_, n, _)| n == name))
            || self.params.is_some_and(|p| p.items.iter().any(|p| matches!(
                &p.pattern, BindingPattern::BindingIdentifier(id) if id.name == name)))
    }
}

struct Selected<'a> { body: u32, params: &'a FormalParameters<'a>, arrow: bool, replay: bool }
#[derive(Default)]
struct Facts<'a> {
    packets: &'a [oxc_ast::preparse::ScopeSummary<'a>],
    bodies: &'a [u32],
    environments: Vec<Environment<'a>>,
    declarations: Vec<(&'a str, Span, SymbolFlags)>,
    uses: Vec<(&'a str, bool)>,
    selected: Vec<Selected<'a>>,
    supported: bool,
}
impl<'a> Facts<'a> {
    fn packet(&self, span: Span) -> Option<&'a oxc_ast::preparse::ScopeSummary<'a>> {
        self.packets.binary_search_by_key(&span.start, |p| p.span.start).ok()
            .map(|i| &self.packets[i]).filter(|p| p.span == span)
    }
    fn reference(&mut self, name: &'a str) {
        if !self.environments.iter().rev().any(|e| e.owns(name)) {
            self.uses.push((name, self.environments.iter().any(|e| e.params.is_some())));
        }
    }
    fn function(&mut self, span: Span, body: Option<&'a FunctionBody<'a>>, params: &'a FormalParameters<'a>,
        name: Option<&'a str>, arrow: bool, replay: bool,
    ) {
        if !self.supported { return; }
        if params.items.len() > 32 || params.rest.is_some() || params.items.iter().any(|p| p.initializer.is_some()
            || !matches!(p.pattern, BindingPattern::BindingIdentifier(_))) {
            self.supported = false; return;
        }
        if self.bodies.binary_search(&span.start).is_ok() {
            if !self.environments.is_empty() || name.is_some() { self.supported = false; return; }
            self.selected.push(Selected { body: span.start, params, arrow, replay });
            return;
        }
        let packet = self.packet(span);
        // Bound linear name checks; wide scopes retain the hash-based collector.
        if packet.is_some_and(|p| p.declarations.len() > 32)
            || packet.is_none() && body.is_none_or(|b| !b.statements.is_empty()) {
            self.supported = false; return;
        }
        self.environments.push(Environment { packet, params: Some(params), name, ordinary: !arrow });
        if let Some(packet) = packet {
            for (id, _) in &packet.references { self.reference(id.name.as_str()); }
        }
        if let Some(body) = body { self.visit_statements(&body.statements); }
        self.environments.pop();
    }
}
impl<'a> Visit<'a> for Facts<'a> {
    fn enter_scope(&mut self, _: oxc_syntax::scope::ScopeFlags, _: &std::cell::Cell<Option<ScopeId>>) {
        self.supported = false;
    }
    fn visit_statement(&mut self, statement: &Statement<'a>) {
        if !self.supported { return; }
        if self.environments.is_empty() && !matches!(statement,
            Statement::VariableDeclaration(_) | Statement::ExpressionStatement(_) | Statement::FunctionDeclaration(_)
            | Statement::ReturnStatement(_) | Statement::ThrowStatement(_) | Statement::EmptyStatement(_)) {
            self.supported = false; return;
        }
        walk::walk_statement(self, statement);
    }
    fn visit_variable_declaration(&mut self, v: &VariableDeclaration<'a>) {
        if !self.environments.is_empty() { self.supported = false; return; }
        let flags = match v.kind {
            VariableDeclarationKind::Var => SymbolFlags::FunctionScopedVariable,
            VariableDeclarationKind::Let => SymbolFlags::BlockScopedVariable,
            VariableDeclarationKind::Const => SymbolFlags::BlockScopedVariable | SymbolFlags::ConstVariable,
            _ => { self.supported = false; return; }
        };
        for d in &v.declarations {
            let BindingPattern::BindingIdentifier(id) = &d.id else { self.supported = false; return; };
            self.declarations.push((id.name.as_str(), id.span, flags));
            if let Some(init) = &d.init { self.visit_expression(init); }
        }
    }
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) { self.reference(id.name.as_str()); }
    fn visit_function(&mut self, f: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {
        let f = self.alloc(f);
        if self.environments.is_empty() && f.is_declaration() {
            let Some(id) = &f.id else { self.supported = false; return; };
            let mut flags = SymbolFlags::Function;
            if f.r#async || f.generator { flags |= SymbolFlags::AsyncOrGeneratorFunction; }
            self.declarations.push((id.name.as_str(), id.span, flags));
        }
        let Some(body) = f.body.as_deref() else { self.supported = false; return; };
        self.function(body.span, Some(body), &f.params,
            f.is_expression().then(|| f.id.as_ref().map(|id| id.name.as_str())).flatten(), false,
            !f.r#async && !f.generator && f.id.is_none());
    }
    fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
        let f = self.alloc(f);
        let (span, body) = match &f.body {
            ArrowFunctionBody::FunctionBody(body) => (body.span, Some(body.as_ref())),
            _ => (f.body.span(), None),
        };
        self.function(span, body, &f.params, None, true, !f.r#async);
    }
    fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
        let Some(packet) = self.packet(block.span) else { self.supported = false; return; };
        if packet.declarations.len() > 32 { self.supported = false; return; }
        self.environments.push(Environment { packet: Some(packet), params: None, name: None, ordinary: false });
        for (id, _) in &packet.references { self.reference(id.name.as_str()); }
        self.visit_statements(&block.body);
        self.environments.pop();
    }
    fn visit_class(&mut self, _: &Class<'a>) { self.supported = false; }
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if matches!(&call.callee, Expression::Identifier(id) if id.name == "eval") { self.supported = false; return; }
        walk::walk_call_expression(self, call);
    }
}

pub(super) fn collect<'a>(summary: &mut Summary, index: usize, bodies: &'a [u32],
    statement: &'a Statement<'a>, packets: &'a [oxc_ast::preparse::ScopeSummary<'a>],
) -> Result<bool, &'static str> {
    let mut facts = Facts { packets, bodies, supported: true, ..Facts::default() };
    facts.visit_statement(statement);
    if !facts.supported { return Ok(false); }
    for (name, span, flags) in facts.declarations { summary.declare(index, name, span, flags)?; }
    if let Statement::FunctionDeclaration(f) = statement {
        summary.lists[index].hoists.push((f.span, f.id.as_ref().unwrap().name.as_str().into()));
    }
    for (name, nested) in facts.uses { summary.usage(index, name, Use { nested }); }
    for selected in facts.selected {
        let child = summary.index(Some(selected.body)).ok_or("missing selected-list facts")?;
        summary.lists[child].parent = Some(index);
        summary.lists[child].arrow = selected.arrow;
        summary.lists[child].replay_context = index == 0 && selected.replay;
        summary.lists[child].parameters = selected.params.items.iter().map(|p| {
            let BindingPattern::BindingIdentifier(id) = &p.pattern else { unreachable!() };
            id.name.as_str().into()
        }).collect();
        for param in &selected.params.items {
            let BindingPattern::BindingIdentifier(id) = &param.pattern else { unreachable!() };
            summary.declare(child, id.name.as_str(), id.span, SymbolFlags::FunctionScopedVariable)?;
        }
    }
    Ok(true)
}
