//! Closed flat expressions have no lexical scopes or context-sensitive syntax.
//! They emit name-based operations; parser diagnostics still abort publication.
use super::*;

struct Facts<'a, const RECORD: bool> {
    source: &'a str,
    names: Vec<&'a str>,
    declarations: Vec<(&'a str, Span, SymbolFlags)>,
    uses: Vec<&'a str>,
    leaf: Option<Span>,
    function: Option<&'a Function<'a>>,
}
impl<'a, const RECORD: bool> Facts<'a, RECORD> {
    fn identifier(&mut self, name: &'a str, span: Span, reference: bool) -> bool {
        if matches!(name, "arguments" | "eval" | "let" | "yield" | "await" | "implements" | "interface"
            | "package" | "private" | "protected" | "public" | "static" | "enum")
            || self.source[span.start as usize..span.end as usize].contains('\\') { return false; }
        if RECORD { self.names.push(name); if reference { self.uses.push(name); } }
        true
    }
    fn static_member(&mut self, member: &'a StaticMemberExpression<'a>) -> bool {
        if RECORD { self.names.push(member.property.name.as_str()); }
        self.expression(&member.object)
    }
    fn computed_member(&mut self, member: &'a ComputedMemberExpression<'a>) -> bool {
        self.expression(&member.object) && self.expression(&member.expression)
    }
    fn target(&mut self, target: &'a SimpleAssignmentTarget<'a>) -> bool {
        match target {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => id.reference_id.get().is_none() && self.identifier(id.name.as_str(), id.span, true),
            SimpleAssignmentTarget::StaticMemberExpression(member) => self.static_member(member),
            SimpleAssignmentTarget::ComputedMemberExpression(member) => self.computed_member(member),
            _ => false,
        }
    }
    fn expression(&mut self, expression: &'a Expression<'a>) -> bool {
        match expression {
            Expression::FunctionExpression(function) if self.leaf == Some(function.span) && function.id.is_none() => {
                self.function = Some(function);
                true
            }
            Expression::Identifier(id) => id.reference_id.get().is_none() && self.identifier(id.name.as_str(), id.span, true),
            Expression::BooleanLiteral(_) | Expression::NullLiteral(_) => true,
            Expression::NumericLiteral(number) => {
                let raw = &self.source[number.span.start as usize..number.span.end as usize];
                !(raw.starts_with('0') && raw.as_bytes().get(1).is_some_and(u8::is_ascii_digit))
            }
            Expression::StringLiteral(string) => !self.source[string.span.start as usize..string.span.end as usize].contains('\\'),
            Expression::StaticMemberExpression(member) => self.static_member(member),
            Expression::ComputedMemberExpression(member) => self.computed_member(member),
            Expression::UnaryExpression(unary) => unary.operator != oxc_syntax::operator::UnaryOperator::Delete && self.expression(&unary.argument),
            Expression::BinaryExpression(binary) => {
                if binary.operator == oxc_syntax::operator::BinaryOperator::In
                    && let Expression::StringLiteral(string) = &binary.left
                    && let Some(name) = string.value.as_str() && RECORD { self.names.push(name); }
                self.expression(&binary.left) && self.expression(&binary.right)
            }
            Expression::LogicalExpression(logical) => self.expression(&logical.left) && self.expression(&logical.right),
            Expression::ConditionalExpression(conditional) => self.expression(&conditional.test)
                && self.expression(&conditional.consequent) && self.expression(&conditional.alternate),
            Expression::SequenceExpression(sequence) => sequence.expressions.iter().all(|e| self.expression(e)),
            Expression::AssignmentExpression(assignment) => assignment.left.as_simple_assignment_target()
                .is_some_and(|target| self.target(target)) && self.expression(&assignment.right),
            Expression::UpdateExpression(update) => self.target(&update.argument),
            Expression::CallExpression(call) => self.expression(&call.callee)
                && call.arguments.iter().all(|a| a.as_expression().is_some_and(|e| self.expression(e))),
            Expression::NewExpression(call) => self.expression(&call.callee)
                && call.arguments.iter().all(|a| a.as_expression().is_some_and(|e| self.expression(e))),
            Expression::ArrayExpression(array) => array.elements.iter().all(|element| matches!(element, ArrayExpressionElement::Elision(_))
                || element.as_expression().is_some_and(|e| self.expression(e))),
            Expression::ObjectExpression(object) => object.properties.iter().all(|property| match property {
                ObjectPropertyKind::SpreadProperty(spread) => self.expression(&spread.argument),
                ObjectPropertyKind::ObjectProperty(property) => {
                    if property.method || property.kind != PropertyKind::Init
                        || property.shorthand && !matches!(property.value, Expression::Identifier(_)) { return false; }
                    match &property.key {
                        PropertyKey::StaticIdentifier(id) => {
                            // Proto setters and duplicate-proto early errors
                            // retain the complete semantic validation path.
                            if id.name == "__proto__" { return false; }
                            if RECORD { self.names.push(id.name.as_str()); }
                        }
                        PropertyKey::StringLiteral(string) => {
                            let Some(name) = string.value.as_str() else { return false; };
                            if name == "__proto__" || self.source[string.span.start as usize..string.span.end as usize].contains('\\') { return false; }
                            if RECORD { self.names.push(name); }
                        }
                        key => if !key.as_expression().is_some_and(|e| self.expression(e)) { return false; },
                    }
                    self.expression(&property.value)
                }
            }),
            Expression::ParenthesizedExpression(parenthesized) => self.expression(&parenthesized.expression),
            _ => false,
        }
    }
    fn statement(&mut self, statement: &'a Statement<'a>) -> bool {
        match statement {
            Statement::EmptyStatement(_) => true,
            Statement::ExpressionStatement(expression) => self.expression(&expression.expression),
            Statement::VariableDeclaration(declaration) => {
                let flags = match declaration.kind {
                    VariableDeclarationKind::Var => SymbolFlags::FunctionScopedVariable,
                    VariableDeclarationKind::Let => SymbolFlags::BlockScopedVariable,
                    VariableDeclarationKind::Const => SymbolFlags::BlockScopedVariable | SymbolFlags::ConstVariable,
                    _ => return false,
                };
                declaration.declarations.iter().all(|d| {
                    if declaration.kind == VariableDeclarationKind::Const && d.init.is_none() { return false; }
                    let BindingPattern::BindingIdentifier(id) = &d.id else { return false; };
                    if id.symbol_id.get().is_some() { return false; }
                    if !self.identifier(id.name.as_str(), id.span, false) { return false; }
                    if RECORD { self.declarations.push((id.name.as_str(), id.span, flags)); }
                    d.init.as_ref().is_none_or(|e| self.expression(e))
                })
            }
            _ => false,
        }
    }
}

pub(in crate::tier0) fn collect<'a>(summary: &mut Summary, index: usize, source: &'a str, statement: &'a Statement<'a>,
    names: &mut crate::function_catalog::StaticNameSet,
) -> Result<Option<Vec<&'a str>>, &'static str> {
    let mut facts = Facts::<true> { source, names: Vec::new(), declarations: Vec::new(), uses: Vec::new(), leaf: None, function: None };
    if !facts.statement(statement) { return Ok(None); }
    for (name, span, flags) in facts.declarations { summary.declare(index, name, span, flags)?; }
    for &name in &facts.uses { summary.usage(index, name, Use { nested: false }); }
    names.include_names(facts.names);
    Ok(Some(facts.uses))
}

/// A deferred leaf's grammar and free uses are already validated by the
/// preparser. Admit only ordinary direct declarations with simple safe headers.
pub(in crate::tier0) fn leaf_declaration<'a>(summary: &mut Summary, index: usize, source: &'a str,
    statement: &'a Statement<'a>, packets: &'a [oxc_ast::preparse::ScopeSummary<'a>],
    functions: &[(Span, usize, bool)], names: &mut crate::function_catalog::StaticNameSet,
) -> Result<Option<(&'a Function<'a>, &'a oxc_ast::preparse::ScopeSummary<'a>, Vec<&'a str>)>, &'static str> {
    let Some((facts, f, packet)) = leaf_facts::<true>(source, statement, packets, functions) else { return Ok(None); };
    for (name, span, flags) in facts.declarations { summary.declare(index, name, span, flags)?; }
    for &name in &facts.uses { summary.usage(index, name, Use { nested: false }); }
    if f.is_declaration() { summary.lists[index].hoists.push((f.span, f.id.as_ref().unwrap().name.as_str().into())); }
    for (reference, _) in &packet.references {
        summary.usage(index, reference.name.as_str(), Use { nested: true });
    }
    names.include_names(facts.names);
    Ok(Some((f, packet, facts.uses)))
}

/// Allocation-free eligibility check before sparse semantic analysis.
pub(in crate::tier0) fn eligible<'a>(source: &'a str, statement: &'a Statement<'a>,
    packets: &'a [oxc_ast::preparse::ScopeSummary<'a>], functions: &[(Span, usize, bool)],
) -> bool {
    if packets.is_empty() && functions.is_empty() {
        return Facts::<false> { source, names: Vec::new(), declarations: Vec::new(), uses: Vec::new(), leaf: None, function: None }.statement(statement);
    }
    leaf_facts::<false>(source, statement, packets, functions).is_some()
}

fn leaf_facts<'a, const RECORD: bool>(source: &'a str, statement: &'a Statement<'a>,
    packets: &'a [oxc_ast::preparse::ScopeSummary<'a>], functions: &[(Span, usize, bool)],
) -> Option<(Facts<'a, RECORD>, &'a Function<'a>, &'a oxc_ast::preparse::ScopeSummary<'a>)> {
    if functions.len() != 1 || packets.len() != 1 { return None; }
    let mut facts = Facts::<RECORD> { source, names: Vec::new(), declarations: Vec::new(), uses: Vec::new(),
        leaf: Some(functions[0].0), function: None };
    let function = if let Statement::FunctionDeclaration(function) = statement {
        let id = function.id.as_ref()?;
        if !facts.identifier(id.name.as_str(), id.span, false) { return None; }
        if RECORD { facts.declarations.push((id.name.as_str(), id.span, SymbolFlags::Function)); }
        function.as_ref()
    } else {
        if !facts.statement(statement) { return None; }
        facts.function.take()?
    };
    let f = function;
    let body = f.body.as_ref()?;
    if f.r#async || f.generator || f.scope_id.get().is_some() || f.params.rest.is_some()
        || f.params.items.len() > 32 || !body.statements.is_empty() || packets.len() != 1 || functions.len() != 1
        || functions[0].0 != f.span || packets[0].span != body.span || packets[0].new_target
        || !packets[0].declarations.is_empty()
        || packets[0].references.iter().any(|(id, _)| matches!(id.name.as_str(), "arguments" | "eval"))
    { return None; }
    for (index, param) in f.params.items.iter().enumerate() {
        let BindingPattern::BindingIdentifier(id) = &param.pattern else { return None; };
        if param.initializer.is_some() || !facts.identifier(id.name.as_str(), id.span, false)
            || f.params.items[..index].iter().any(|p| matches!(&p.pattern, BindingPattern::BindingIdentifier(prior) if prior.name == id.name))
        { return None; }
    }
    if packets[0].references.iter().any(|(reference, _)| f.params.items.iter().any(|param|
        matches!(&param.pattern, BindingPattern::BindingIdentifier(id) if id.name == reference.name)))
    { return None; }
    Some((facts, f, &packets[0]))
}
