//! Module feature selection on the checked oxc AST. Names share the legacy
//! policy; uncertain keys retain the engines rather than guessing at values.
use super::{Class, Feature, Use, classify, dangerous_key, safe_prefix};
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_semantic::Scoping;
use oxc_syntax::operator::{AssignmentOperator, BinaryOperator, LogicalOperator, UnaryOperator};
use std::collections::HashSet;

const FEATURES: [Feature; 4] = [
    Feature::RegExp,
    Feature::Normalizer,
    Feature::Temporal,
    Feature::Intl,
];

pub(crate) fn features(program: &Program<'_>, scoping: &Scoping, found: [bool; 4]) -> [bool; 4] {
    if found.iter().all(|&flag| flag) {
        return found;
    }
    let mut uses = Uses {
        found,
        program,
        scoping,
        numeric: None,
    };
    uses.visit_program(program);
    uses.found
}

struct Numeric<'s> {
    scoping: &'s Scoping,
    candidates: HashSet<oxc_syntax::symbol::SymbolId>,
    updates: HashSet<oxc_syntax::reference::ReferenceId>,
}
impl<'a> Visit<'a> for Numeric<'_> {
    fn visit_variable_declaration(&mut self, declaration: &VariableDeclaration<'a>) {
        for declarator in &declaration.declarations {
            if let BindingPattern::BindingIdentifier(id) = &declarator.id {
                if declarator
                    .init
                    .as_ref()
                    .is_some_and(|init| primitive(init, &|_| false, 0))
                {
                    if let Some(symbol) = id.symbol_id.get() {
                        // A var can share its binding with parameters, other
                        // declarations, or hoisted functions. Do not infer its
                        // initial value from just one of those declarations.
                        if self.scoping.symbol_declarations(symbol).nth(1).is_none() {
                            self.candidates.insert(symbol);
                        }
                    }
                }
            }
        }
        walk::walk_variable_declaration(self, declaration);
    }
    fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = &update.argument {
            // Semantic references also include writes inside nested closures.
            if id
                .reference_id
                .get()
                .is_some_and(|r| self.scoping.get_reference(r).symbol_id().is_some())
            {
                self.updates.insert(id.reference_id.get().unwrap());
            }
        }
        walk::walk_update_expression(self, update);
    }
}

fn primitive(
    expression: &Expression<'_>,
    identifier: &impl Fn(&IdentifierReference<'_>) -> bool,
    depth: usize,
) -> bool {
    if depth > 64 {
        return false;
    }
    let recur = |e| primitive(e, identifier, depth + 1);
    match expression.without_parentheses() {
        Expression::NumericLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        Expression::Identifier(id) => identifier(id),
        Expression::UnaryExpression(e) => e.operator != UnaryOperator::Typeof,
        Expression::UpdateExpression(_) => true,
        Expression::BinaryExpression(e) => {
            e.operator != BinaryOperator::Addition || (recur(&e.left) && recur(&e.right))
        }
        Expression::LogicalExpression(e) => recur(&e.left) && recur(&e.right),
        Expression::ConditionalExpression(e) => recur(&e.consequent) && recur(&e.alternate),
        Expression::SequenceExpression(e) => e.expressions.last().is_some_and(recur),
        Expression::AssignmentExpression(e) => match e.operator {
            AssignmentOperator::Assign => recur(&e.right),
            AssignmentOperator::Addition
            | AssignmentOperator::LogicalAnd
            | AssignmentOperator::LogicalOr
            | AssignmentOperator::LogicalNullish => false,
            _ => true,
        },
        _ => false,
    }
}

fn constant<'b>(expression: &'b Expression<'_>) -> Option<&'b str> {
    match expression.without_parentheses() {
        Expression::StringLiteral(s) => s.value.as_str(),
        Expression::TemplateLiteral(t) if t.expressions.is_empty() => {
            t.quasis.first()?.value.cooked.as_ref()?.as_str()
        }
        _ => None,
    }
}
fn property_name<'b>(key: &'b PropertyKey<'_>) -> Option<&'b str> {
    match key {
        PropertyKey::StaticIdentifier(id) => Some(id.name.as_str()),
        PropertyKey::StringLiteral(s) => s.value.as_str(),
        _ => None,
    }
}

fn member<'a, 'b>(expression: &'b Expression<'a>) -> Option<(&'b Expression<'a>, &'b str)> {
    match expression.without_parentheses() {
        Expression::StaticMemberExpression(m) => Some((&m.object, m.property.name.as_str())),
        Expression::ComputedMemberExpression(m) => Some((&m.object, constant(&m.expression)?)),
        Expression::ChainExpression(c) => match &c.expression {
            ChainElement::StaticMemberExpression(m) => Some((&m.object, m.property.name.as_str())),
            ChainElement::ComputedMemberExpression(m) => {
                Some((&m.object, constant(&m.expression)?))
            }
            _ => None,
        },
        _ => None,
    }
}
fn reflect(expression: &Expression<'_>) -> bool {
    matches!(expression.without_parentheses(), Expression::Identifier(id) if id.name == "Reflect")
}

struct Uses<'s, 'a> {
    program: &'s Program<'a>,
    found: [bool; 4],
    scoping: &'s Scoping,
    numeric: Option<HashSet<oxc_syntax::symbol::SymbolId>>,
}
impl<'a> Uses<'_, 'a> {
    fn numeric_bindings(&mut self) {
        if self.numeric.is_some() {
            return;
        }
        // Only uncertain computed keys need a binding proof. Pure data and
        // static accesses allocate neither candidate nor update tables.
        let mut numeric = Numeric {
            scoping: self.scoping,
            candidates: HashSet::new(),
            updates: HashSet::new(),
        };
        numeric.visit_program(self.program);
        numeric.candidates.retain(|&symbol| {
            self.scoping
                .get_resolved_reference_ids(symbol)
                .iter()
                .all(|reference| {
                    !self.scoping.get_reference(*reference).is_write()
                        || numeric.updates.contains(reference)
                })
        });
        self.numeric = Some(numeric.candidates);
    }

    fn engines(&mut self) {
        self.found[0] = true;
        self.found[1] = true;
    }
    fn dynamic(&mut self) {
        self.found = [true; 4];
    }
    fn name(&mut self, name: &str, usage: Use) {
        for (index, feature) in FEATURES.into_iter().enumerate() {
            self.found[index] =
                self.found[index] || matches!(classify(name, feature), Class::Trigger(_));
        }
        match (classify(name, Feature::RegExp), usage) {
            (Class::Reflect | Class::GetOwnPropertyDescriptor | Class::Stringify, Use::Value) => {
                self.engines()
            }
            (Class::Constructor, Use::Callee) => self.dynamic(),
            _ => {}
        }
    }
    fn string(&mut self, name: &str) {
        self.name(name, Use::Definition);
    }
    fn harmless(&self, key: &Expression<'_>, feature: Feature, depth: usize) -> bool {
        if depth > 64 {
            return false;
        }
        let key = key.without_parentheses();
        if let Some(text) = constant(key) {
            return !dangerous_key(text, feature);
        }
        if primitive(
            key,
            &|id| {
                id.reference_id
                    .get()
                    .and_then(|r| self.scoping.get_reference(r).symbol_id())
                    .is_some_and(|symbol| {
                        self.numeric
                            .as_ref()
                            .is_some_and(|numeric| numeric.contains(&symbol))
                    })
            },
            depth,
        ) {
            return true;
        }
        let recur = |e| self.harmless(e, feature, depth + 1);
        match key {
            // A lone surrogate cannot equal any ASCII trigger name.
            Expression::StringLiteral(_) => true,
            Expression::UnaryExpression(e) if e.operator == UnaryOperator::Typeof => true,
            Expression::BinaryExpression(e) if e.operator == BinaryOperator::Addition => {
                constant(&e.left).is_some_and(|s| safe_prefix(s, feature))
                    || primitive(&e.left, &|_| false, depth + 1)
                    || primitive(&e.right, &|_| false, depth + 1)
            }
            Expression::LogicalExpression(e) => {
                (e.operator == LogicalOperator::And || recur(&e.left)) && recur(&e.right)
            }
            Expression::ConditionalExpression(e) => recur(&e.consequent) && recur(&e.alternate),
            Expression::SequenceExpression(e) => e.expressions.last().is_some_and(recur),
            Expression::AssignmentExpression(e) if e.operator == AssignmentOperator::Assign => {
                recur(&e.right)
            }
            Expression::TemplateLiteral(t) => t
                .quasis
                .first()
                .and_then(|q| q.value.cooked.as_ref())
                .and_then(|s| s.as_str())
                .is_some_and(|s| safe_prefix(s, feature)),
            _ => false,
        }
    }
    fn key(&mut self, key: &Expression<'_>) {
        for (index, feature) in FEATURES[..2].iter().copied().enumerate() {
            if !self.found[index] && !self.harmless(key, feature, 0) {
                self.numeric_bindings();
                self.found[index] |= !self.harmless(key, feature, 0);
            }
        }
    }

    fn access(
        &mut self,
        object: &Expression<'a>,
        name: Option<&str>,
        key: Option<&Expression<'a>>,
        usage: Use,
    ) {
        if reflect(object) && name.is_some() {
            let name = name.unwrap();
            self.name(name, Use::Callee);
            if usage == Use::Value && matches!(name, "get" | "getOwnPropertyDescriptor") {
                self.engines();
            }
        } else {
            self.visit_expression(object);
            if let Some(name) = name {
                self.name(name, usage);
            } else if let Some(key) = key {
                self.key(key);
            }
        }
        if let Some(key) = key {
            self.visit_expression(key);
        }
    }
    fn key_argument(&mut self, arguments: &[Argument<'_>], index: usize) {
        if arguments
            .iter()
            .take(index + 1)
            .any(|a| matches!(a, Argument::SpreadElement(_)))
        {
            self.engines();
        } else if let Some(key) = arguments.get(index).and_then(Argument::as_expression) {
            self.key(key);
        }
    }
    fn stringify(&mut self, arguments: &[Argument<'_>]) {
        if arguments
            .iter()
            .take(2)
            .any(|a| matches!(a, Argument::SpreadElement(_)))
        {
            self.engines();
            return;
        }
        let Some(replacer) = arguments.get(1).and_then(Argument::as_expression) else {
            return;
        };
        let harmless = match replacer.without_parentheses() {
            Expression::NullLiteral(_)
            | Expression::FunctionExpression(_)
            | Expression::ArrowFunctionExpression(_) => true,
            Expression::ArrayExpression(array) => {
                array.elements.iter().all(|element| match element {
                    ArrayExpressionElement::StringLiteral(s) => {
                        s.value.as_str().is_none_or(|text| {
                            !dangerous_key(text, Feature::RegExp)
                                && !dangerous_key(text, Feature::Normalizer)
                        })
                    }
                    ArrayExpressionElement::NumericLiteral(_) => true,
                    _ => false,
                })
            }
            _ => false,
        };
        if !harmless {
            self.engines();
        }
    }
}
impl<'a> Visit<'a> for Uses<'_, 'a> {
    fn visit_expression(&mut self, expression: &Expression<'a>) {
        if !self.found.iter().all(|&f| f) {
            walk::walk_expression(self, expression);
        }
    }
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        // Plain identifiers only treat Reflect as a conditional trigger.
        self.string(id.name.as_str());
        if id.name == "Reflect" {
            self.engines();
        }
    }
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.string(id.name.as_str());
    }
    fn visit_identifier_name(&mut self, id: &IdentifierName<'a>) {
        self.string(id.name.as_str());
    }
    fn visit_string_literal(&mut self, literal: &StringLiteral<'a>) {
        if let Some(text) = literal.value.as_str() {
            self.string(text);
        }
    }
    fn visit_template_element(&mut self, element: &TemplateElement<'a>) {
        if let Some(text) = element.value.cooked.as_ref().and_then(|s| s.as_str()) {
            self.string(text);
        }
        self.string(element.value.raw.as_str());
    }
    fn visit_reg_exp_literal(&mut self, _: &RegExpLiteral<'a>) {
        self.found[0] = true;
    }
    fn visit_import_expression(&mut self, _: &ImportExpression<'a>) {
        self.dynamic();
    }
    fn visit_with_statement(&mut self, _: &WithStatement<'a>) {
        self.dynamic();
    }
    fn visit_static_member_expression(&mut self, m: &StaticMemberExpression<'a>) {
        self.access(&m.object, Some(m.property.name.as_str()), None, Use::Value);
    }
    fn visit_computed_member_expression(&mut self, m: &ComputedMemberExpression<'a>) {
        self.access(
            &m.object,
            constant(&m.expression),
            Some(&m.expression),
            Use::Value,
        );
    }
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Some((target, name)) = member(&call.callee) {
            self.access(target, Some(name), None, Use::Callee);
            if name == "getOwnPropertyDescriptor" || (reflect(target) && name == "get") {
                self.key_argument(&call.arguments, 1);
            }
            if name == "stringify" {
                self.stringify(&call.arguments);
            }
            if matches!(name, "call" | "apply" | "bind")
                && member(target).is_some_and(|(_, name)| name == "constructor")
            {
                self.dynamic();
            }
        } else {
            self.visit_expression(&call.callee);
        }
        for argument in &call.arguments {
            self.visit_argument(argument);
        }
    }
    fn visit_object_pattern(&mut self, pattern: &ObjectPattern<'a>) {
        for property in &pattern.properties {
            if property.computed {
                if let Some(key) = property.key.as_expression() {
                    self.key(key);
                }
            } else if let Some(name) = property_name(&property.key) {
                self.name(name, Use::Value);
            }
        }
        walk::walk_object_pattern(self, pattern);
    }
    fn visit_assignment_target_property_property(
        &mut self,
        property: &AssignmentTargetPropertyProperty<'a>,
    ) {
        if property.computed {
            if let Some(key) = property.name.as_expression() {
                self.key(key);
            }
        } else if let Some(name) = property_name(&property.name) {
            self.name(name, Use::Value);
        }
        walk::walk_assignment_target_property_property(self, property);
    }
    fn visit_assignment_target_property_identifier(
        &mut self,
        property: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.name(property.binding.name.as_str(), Use::Value);
        walk::walk_assignment_target_property_identifier(self, property);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn analyze(source: &str) -> [bool; 4] {
        let arena = oxc_allocator::Allocator::default();
        let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::mjs())
            .with_options(crate::early_errors::options(Default::default()))
            .parse();
        assert!(
            parsed.diagnostics.is_empty(),
            "{source}: {:?}",
            parsed.diagnostics
        );
        let checked = crate::early_errors::semantics(Default::default()).build(&parsed.program);
        assert!(
            checked.diagnostics.is_empty(),
            "{source}: {:?}",
            checked.diagnostics
        );
        features(&parsed.program, checked.semantic.scoping(), [false; 4])
    }

    #[test]
    fn module_feature_selection_preserves_safe_shapes() {
        for source in [
            "const a = [1, 2]; for (let i = 0; i < a.length; i++) print(a[i]);",
            "const i = 0; const a = []; print(a[i]);",
            "var a = [1, 2]; for (var i = 0; i < a.length; i++) print(a[i]);",
            "print(Reflect.get({}, 'x'));",
            "print(Object.getOwnPropertyDescriptor({}, 'x'));",
            "print(JSON.stringify({}, ['x', 0]));",
            "print(JSON.stringify({}));",
            "const a = {}; print(a['safe' + unknown]);",
            "const a = {}; print(a[typeof unknown]);",
            "const a = {}; print(a['\\ud800']);",
            "const { x } = {};",
        ] {
            assert_eq!(analyze(source), [false; 4], "{source}");
        }
    }

    #[test]
    fn module_feature_selection_keeps_unsafe_shapes() {
        for source in [
            "let key = 0; function f() { key = 'ma' + 'tch'; } f(); const a = {}; a[key];",
            "const a = []; for (let i = 0; i < 1; i++) a[i]; function f(i) { return a[i]; }",
            "const a = {}; print(a[unknown]);",
            "var i = 0; var i = 'ma' + 'tch'; const a = {}; a[i];",
            "function f(i) { const a = {}; a[i]; var i = 0; }",
            "Object.getOwnPropertyDescriptor({}, unknown);",
            "Reflect.get({}, unknown);",
            "const get = Reflect.get;",
            "const {getOwnPropertyDescriptor: f} = Object;",
            "let f; ({ getOwnPropertyDescriptor: f } = Object);",
            "JSON.stringify({}, unknown);",
            "JSON.stringify({}, [...unknown]);",
        ] {
            assert_eq!(analyze(source), [true, true, false, false], "{source}");
        }
        for source in [
            "import('a');",
            "eval('1');",
            "const f = Function;",
            "x.constructor();",
            "x?.constructor();",
            "x.constructor?.();",
            "x.constructor.call(null);",
        ] {
            assert_eq!(analyze(source), [true; 4], "{source}");
        }
        assert_eq!(analyze("/a/;"), [true, false, false, false]);
        assert_eq!(analyze("'x'.normalize();"), [false, true, false, false]);
        assert_eq!(analyze("Temporal.Now;"), [false, false, true, false]);
        assert_eq!(analyze("Intl.Collator;"), [false, false, false, true]);
        assert_eq!(
            analyze("'x'.localeCompare('y');"),
            [false, true, false, true]
        );
    }
}
