//! Feature selection on the checked oxc AST. Names share the legacy
//! policy; uncertain keys retain the engines rather than guessing at values.
use super::{Analysis, Class, Feature, Reason, Use, classify, dangerous_key, safe_prefix};
use oxc_span::GetSpan;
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
    let mut uses = Uses::<false> {
        found,
        web: None,
        program,
        scoping,
        numeric: None,
        reports: None,
        write: false,
        web_receiver: false,
        function_depth: 0,
        web_aliases: HashSet::new(),
    };
    uses.visit_program(program);
    uses.found
}

pub(crate) fn whole_features(program: &Program<'_>, scoping: &Scoping, found: [bool; 4]) -> ([bool; 4], u64) {
    let mut uses = Uses::<false> { found, web: Some(0), program, scoping, numeric: None, reports: None, write: false, web_receiver: false, function_depth: 0, web_aliases: super::web_aliases::global_aliases(program, scoping) };
    uses.visit_program(program);
    (uses.found, uses.web.unwrap())
}

/// Collect diagnostic reasons using the same proofs as the shipping selector.
/// The boolean-only instantiation compiles out reason/key collection entirely.
pub(crate) fn analyze(program: &Program<'_>, scoping: &Scoping) -> Box<[Analysis; 4]> {
    let mut uses = Uses::<true> {
        program, scoping, found: [false; 4], web: None, numeric: None, write: false,
        reports: Some(Box::new(std::array::from_fn(|_| Analysis::default()))),
        web_receiver: false,
        function_depth: 0,
        web_aliases: HashSet::new(),
    };
    uses.visit_program(program);
    uses.reports.unwrap()
}

// This graph is built only for an otherwise uncertain key. Constant numeric
// declarations allocate no dependency edges. Invalid values propagate once
// through reverse edges, rather than repeatedly scanning long assignment chains.
struct Numeric<'s> {
    scoping: &'s Scoping,
    script: bool,
    candidates: HashSet<oxc_syntax::symbol::SymbolId>,
    writes: HashSet<oxc_syntax::reference::ReferenceId>,
    edges: Vec<(oxc_syntax::symbol::SymbolId, oxc_syntax::symbol::SymbolId)>,
    blocked: Vec<oxc_syntax::symbol::SymbolId>,
}
impl Numeric<'_> {
    fn constrain(&mut self, target: oxc_syntax::symbol::SymbolId, expression: &Expression<'_>) -> bool {
        let start = self.edges.len();
        let scoping = self.scoping;
        let safe = primitive(expression, &mut |id| {
            if id.name == "arguments" { return false; }
            let Some(symbol) = id.reference_id.get().and_then(|id| scoping.get_reference(id).symbol_id()) else { return false };
            self.edges.push((target, symbol));
            true
        }, 0);
        if !safe { self.edges.truncate(start); }
        safe
    }
    fn block_head(&mut self, left: &ForStatementLeft<'_>) {
        if let ForStatementLeft::VariableDeclaration(v) = left {
            for d in &v.declarations {
                if let BindingPattern::BindingIdentifier(id) = &d.id
                    && let Some(symbol) = id.symbol_id.get() { self.blocked.push(symbol); }
            }
        }
    }
    fn finish(mut self) -> HashSet<oxc_syntax::symbol::SymbolId> {
        for symbol in self.blocked { self.candidates.remove(&symbol); }
        self.candidates.retain(|&symbol| self.scoping.get_resolved_reference_ids(symbol).iter().all(|r| {
            !self.scoping.get_reference(*r).is_write() || self.writes.contains(r)
        }));
        self.edges.retain(|(target, _)| self.candidates.contains(target));
        let mut reverse = std::collections::HashMap::<_, Vec<_>>::new();
        for (target, dependency) in self.edges { reverse.entry(dependency).or_default().push(target); }
        let mut invalid: Vec<_> = reverse.keys().filter(|key| !self.candidates.contains(key)).copied().collect();
        while let Some(symbol) = invalid.pop() {
            self.candidates.remove(&symbol);
            if let Some(dependents) = reverse.remove(&symbol) { invalid.extend(dependents); }
        }
        self.candidates
    }
}
impl<'a> Visit<'a> for Numeric<'_> {
    fn visit_variable_declaration(&mut self, declaration: &VariableDeclaration<'a>) {
        for declarator in &declaration.declarations {
            if let BindingPattern::BindingIdentifier(id) = &declarator.id
                && id.name != "arguments"
                && let Some(symbol) = id.symbol_id.get()
                && self.scoping.symbol_declarations(symbol).nth(1).is_none()
                && !self.scoping.symbol_flags(symbol).contains(oxc_syntax::symbol::SymbolFlags::CatchVariable)
                // Script vars are object properties, including writes outside
                // this AST. Module vars and script lexicals are closed bindings.
                && !(self.script && declaration.kind == VariableDeclarationKind::Var
                    && self.scoping.symbol_scope_id(symbol) == self.scoping.root_scope_id())
                && declarator.init.as_ref().is_none_or(|init| self.constrain(symbol, init)) {
                self.candidates.insert(symbol);
            }
        }
        walk::walk_variable_declaration(self, declaration);
    }
    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        if let AssignmentTarget::AssignmentTargetIdentifier(id) = &assignment.left
            && let Some(reference) = id.reference_id.get()
            && let Some(symbol) = self.scoping.get_reference(reference).symbol_id() {
            let safe = match assignment.operator {
                AssignmentOperator::Assign => self.constrain(symbol, &assignment.right),
                AssignmentOperator::Addition | AssignmentOperator::LogicalAnd
                | AssignmentOperator::LogicalOr | AssignmentOperator::LogicalNullish => {
                    let safe = self.constrain(symbol, &assignment.right);
                    if safe { self.edges.push((symbol, symbol)); }
                    safe
                }
                _ => true,
            };
            if safe { self.writes.insert(reference); }
        }
        walk::walk_assignment_expression(self, assignment);
    }
    fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = &update.argument
            && let Some(reference) = id.reference_id.get() { self.writes.insert(reference); }
        walk::walk_update_expression(self, update);
    }
    fn visit_for_in_statement(&mut self, statement: &ForInStatement<'a>) {
        self.block_head(&statement.left);
        walk::walk_for_in_statement(self, statement);
    }
    fn visit_for_of_statement(&mut self, statement: &ForOfStatement<'a>) {
        self.block_head(&statement.left);
        walk::walk_for_of_statement(self, statement);
    }
    fn visit_function(&mut self, function: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
        // Annex B can copy a block function into a distinct var symbol, without
        // an assignment reference in semantic tables. Invalidate that var too.
        if function.is_declaration() && let Some(id) = &function.id
            && let Some(symbol) = id.symbol_id.get() {
            let mut scope = self.scoping.symbol_scope_id(symbol);
            let flags = self.scoping.scope_flags(scope);
            if !flags.is_strict_mode() && !flags.is_var() {
                while !self.scoping.scope_flags(scope).is_var() {
                    let Some(parent) = self.scoping.scope_parent_id(scope) else { break };
                    scope = parent;
                }
                if let Some(symbol) = self.scoping.get_binding(scope, id.name) { self.blocked.push(symbol); }
            }
        }
        walk::walk_function(self, function, flags);
    }
}

fn primitive(
    expression: &Expression<'_>,
    identifier: &mut impl FnMut(&IdentifierReference<'_>) -> bool,
    depth: usize,
) -> bool {
    if depth > 64 {
        return false;
    }
    let mut recur = |e| primitive(e, identifier, depth + 1);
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
            | AssignmentOperator::LogicalNullish => recur(&e.right)
                && matches!(&e.left, AssignmentTarget::AssignmentTargetIdentifier(id) if identifier(id)),
            _ => true,
        },
        _ => false,
    }
}

fn literal_prefix<'b>(expression: &'b Expression<'_>, depth: usize) -> Option<&'b str> {
    if depth > 64 { return None; }
    match expression.without_parentheses() {
        Expression::StringLiteral(s) => s.value.as_str(),
        Expression::BinaryExpression(e) if e.operator == BinaryOperator::Addition => literal_prefix(&e.left, depth + 1),
        Expression::TemplateLiteral(t) => t.quasis.first()?.value.cooked.as_ref()?.as_str(),
        _ => None,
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

fn optional_member(mut expression: &Expression<'_>) -> bool {
    loop {
        expression = expression.without_parentheses();
        match expression {
            Expression::ChainExpression(_) => return true,
            Expression::StaticMemberExpression(m) if !m.optional => expression = &m.object,
            Expression::ComputedMemberExpression(m) if !m.optional => expression = &m.object,
            Expression::StaticMemberExpression(_) | Expression::ComputedMemberExpression(_) => return true,
            _ => return false,
        }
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

fn global_root(expression: &Expression<'_>) -> bool {
    match expression.without_parentheses() {
        Expression::ThisExpression(_) => true,
        Expression::Identifier(id) => matches!(id.name.as_str(), "globalThis" | "self" | "Object" | "Array" | "JSON" | "Reflect" | "Math" | "Date" | "console") || crate::web_platform::name_mask(id.name.as_str()) != 0,
        _ => false,
    }
}

struct Uses<'s, 'a, const REPORT: bool> {
    program: &'s Program<'a>,
    found: [bool; 4],
    web: Option<u64>,
    scoping: &'s Scoping,
    numeric: Option<HashSet<oxc_syntax::symbol::SymbolId>>,
    reports: Option<Box<[Analysis; 4]>>,
    write: bool,
    web_receiver: bool,
    function_depth: usize,
    web_aliases: HashSet<oxc_syntax::symbol::SymbolId>,
}
impl<'a, const REPORT: bool> Uses<'_, 'a, REPORT> {
    fn root(&self, e: &Expression<'_>) -> bool {
        global_root(e) || matches!(e.without_parentheses(), Expression::Identifier(id) if id.reference_id.get().and_then(|r| self.scoping.get_reference(r).symbol_id()).is_some_and(|s| self.web_aliases.contains(&s)))
    }
    fn alias_value(&self, e: &Expression<'_>) -> bool {
        match e.without_parentheses() {
            Expression::ThisExpression(_) => self.function_depth == 0,
            Expression::Identifier(id) => matches!(id.name.as_str(),"globalThis"|"self") || id.reference_id.get().and_then(|r|self.scoping.get_reference(r).symbol_id()).is_some_and(|s|self.web_aliases.contains(&s)),
            Expression::ConditionalExpression(c) => self.alias_value(&c.consequent) && self.alias_value(&c.alternate),
            Expression::LogicalExpression(c) => self.alias_value(&c.left) && self.alias_value(&c.right),
            _ => false,
        }
    }
    fn alias_expression(&mut self, e: &Expression<'a>) {
        match e.without_parentheses() {
            Expression::ConditionalExpression(c) => { self.visit_expression(&c.test);self.alias_expression(&c.consequent);self.alias_expression(&c.alternate); }
            Expression::LogicalExpression(c) => { self.alias_expression(&c.left);self.alias_expression(&c.right); }
            _ => { let old=std::mem::replace(&mut self.web_receiver,true);self.visit_expression(e);self.web_receiver=old; }
        }
    }
    fn numeric_bindings(&mut self) {
        if self.numeric.is_some() {
            return;
        }
        // Only uncertain computed keys need a binding proof. Pure data and
        // static accesses allocate neither candidate nor update tables.
        let mut numeric = Numeric {
            scoping: self.scoping, script: self.program.source_type.is_script(),
            candidates: HashSet::new(), writes: HashSet::new(), edges: Vec::new(), blocked: Vec::new(),
        };
        numeric.visit_program(self.program);
        self.numeric = Some(numeric.finish());
    }

    #[inline]
    fn reason(&mut self, index: usize, reason: Reason) {
        if index >= 4 { *self.web.as_mut().unwrap() |= 1 << (index - 4); return; }
        self.found[index] = true;
        if REPORT {
            let report = &mut self.reports.as_mut().unwrap()[index];
            if !report.reasons.contains(&reason) { report.reasons.push(reason); }
        }
    }
    fn engines(&mut self, reason: Reason) {
        self.reason(0, reason);
        self.reason(1, reason);
    }
    fn dynamic(&mut self, reason: &'static str) {
        for index in 0..4 { self.reason(index, Reason::DynamicCode(reason)); }
        if self.web.is_some() { self.web = Some(crate::web_platform::ALL); }
    }
    fn name(&mut self, name: &str, usage: Use) {
        if let Some(mask) = &mut self.web {
            *mask |= crate::web_platform::name_mask(name);
            if ["eval", "Function", "JAWSM", "__es"].contains(&name) || (name.starts_with(super::INTERNAL_PREFIX) && !super::HARMLESS_INTERNALS.contains(&name)) {
                *mask = crate::web_platform::ALL;
            }
        }
        for (index, feature) in FEATURES.into_iter().enumerate() {
            if REPORT || !self.found[index] {
                if let Class::Trigger(name) = classify(name, feature) {
                    self.reason(index, Reason::Name(name));
                }
            }
        }
        if self.web.is_some() && self.write && matches!(name,"call"|"apply"|"bind"|"keys"|"values"|"entries"|"getOwnPropertyDescriptor"|"getOwnPropertyDescriptors"|"defineProperty"|"defineProperties"|"create"|"assign"|"freeze"|"isFrozen"|"isArray"|"isPrototypeOf"|"hasOwnProperty"|"stringify"|"parse"|"log"|"info"|"warn"|"error") {self.web=Some(crate::web_platform::ALL);}
        if self.web.is_some() && matches!(name,"__proto__"|"getPrototypeOf"|"getOwnPropertyNames"|"getOwnPropertyDescriptors"|"ownKeys"|"Proxy"|"defineProperty"|"defineProperties"|"create"|"assign"|"__lookupGetter__"|"__lookupSetter__"|"caller"|"callee") {self.web=Some(crate::web_platform::ALL);}
        if self.web.is_some() && name=="constructor" {self.web=Some(crate::web_platform::ALL);}
        match (classify(name, Feature::RegExp), usage) {
            (Class::Reflect, Use::Value) => self.engines(Reason::Reflection("Reflect")),
            (Class::GetOwnPropertyDescriptor, Use::Value) => self.engines(Reason::Reflection("getOwnPropertyDescriptor")),
            (Class::Stringify, Use::Value) => self.engines(Reason::Reflection("JSON.stringify")),
            (Class::Constructor, Use::Callee) => self.dynamic("call of a constructor property"),
            _ => {}
        }
    }
    fn string(&mut self, name: &str) {
        self.name(name, Use::Definition);
    }
    fn primitive_key(&self, key: &Expression<'_>, depth: usize) -> bool {
        primitive(key, &mut |id| id.reference_id.get()
            .and_then(|r| self.scoping.get_reference(r).symbol_id())
            .is_some_and(|symbol| self.numeric.as_ref().is_some_and(|set| set.contains(&symbol))), depth)
    }
    fn harmless(&self, key: &Expression<'_>, feature: Feature, depth: usize) -> bool {
        if depth > 64 {
            return false;
        }
        let key = key.without_parentheses();
        if let Some(text) = constant(key) {
            return !dangerous_key(text, feature);
        }
        if self.primitive_key(key, depth) { return true; }
        let recur = |e| self.harmless(e, feature, depth + 1);
        match key {
            // A lone surrogate cannot equal any ASCII trigger name.
            Expression::StringLiteral(_) => true,
            Expression::UnaryExpression(e) if e.operator == UnaryOperator::Typeof => true,
            Expression::BinaryExpression(e) if e.operator == BinaryOperator::Addition => {
                literal_prefix(&e.left, depth + 1).is_some_and(|s| safe_prefix(s, feature))
                    || self.primitive_key(&e.left, depth + 1)
                    || self.primitive_key(&e.right, depth + 1)
            }
            Expression::LogicalExpression(e) => {
                (e.operator == LogicalOperator::And || recur(&e.left)) && recur(&e.right)
            }
            Expression::ConditionalExpression(e) => recur(&e.consequent) && recur(&e.alternate),
            Expression::SequenceExpression(e) => e.expressions.last().is_some_and(recur),
            Expression::AssignmentExpression(e) if e.operator == AssignmentOperator::Assign => {
                recur(&e.right)
            }
            Expression::TemplateLiteral(t) => t.quasis.first()
                .and_then(|q| q.value.cooked.as_ref()).and_then(|s| s.as_str())
                .is_some_and(|prefix| if prefix.is_empty() {
                    t.expressions.first().is_none_or(|e| self.primitive_key(e, depth + 1))
                } else { safe_prefix(prefix, feature) }),
            _ => false,
        }
    }
    fn key(&mut self, key: &Expression<'_>) {
        if self.web.is_some() && !self.harmless(key,Feature::RegExp,0) {
            self.numeric_bindings();
            if !self.harmless(key,Feature::RegExp,0) {self.web=Some(crate::web_platform::ALL);}
        }
        if self.web.is_some() && self.web_receiver && constant(key).is_none() {
            self.numeric_bindings();
            if !self.primitive_key(key,0) {self.web=Some(crate::web_platform::ALL);}
        }
        if let Some(mask) = self.web.filter(|_| self.web_receiver) {
            for row in crate::web_platform::GROUPS {
                let feature = Feature::Web(row.id);
                if mask & crate::web_platform::bit(row.id) == 0 && !self.harmless(key, feature, 0) {
                    self.numeric_bindings();
                    if !self.harmless(key, feature, 0) { self.reason(4 + row.id as usize, Reason::ComputedRead); }
                }
            }
        }
        for (index, feature) in FEATURES[..2].iter().copied().enumerate() {
            if (REPORT || !self.found[index]) && !self.harmless(key, feature, 0) {
                self.numeric_bindings();
                if !self.harmless(key, feature, 0) {
                    self.reason(index, if self.write { Reason::ComputedWrite } else { Reason::ComputedRead });
                    if REPORT {
                        let report = &mut self.reports.as_mut().unwrap()[index];
                        // Bound both example count and copied text. These are
                        // compile-local diagnostics, never retained syntax.
                        if report.keys.len() < 16 {
                            let span = key.span();
                            let text: String = self.program.source_text[span.start as usize..span.end as usize].chars().take(160).collect();
                            if !report.keys.contains(&text) { report.keys.push(text); }
                        }
                    }
                }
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
                self.engines(Reason::Reflection("Reflect.get"));
            }
        } else {
            let write = std::mem::replace(&mut self.write, false);
            let root = self.root(object);
            let receiver = std::mem::replace(&mut self.web_receiver, root);
            self.visit_expression(object);
            self.write = write;
            if let Some(name) = name {
                self.name(name, usage);
                // Reading an application-defined global property can obtain an
                // unbound callable or an alias exported by another script.
                if self.web.is_some() && !self.write && matches!(object.without_parentheses(),Expression::Identifier(i) if matches!(i.name.as_str(),"globalThis"|"self") || i.reference_id.get().and_then(|r|self.scoping.get_reference(r).symbol_id()).is_some_and(|s|self.web_aliases.contains(&s))) && (crate::web_platform::name_mask(name)==0 || usage==Use::Value) {self.web=Some(crate::web_platform::ALL);}
                if self.web.is_some() && self.web_receiver && (matches!(name, "globalThis" | "self") || self.web_aliases.iter().any(|s|self.scoping.symbol_name(*s)==name)) { self.web = Some(crate::web_platform::ALL); }
            } else if let Some(key) = key {
                self.key(key);
            }
            self.web_receiver = receiver;
        }
        if let Some(key) = key {
            let write = std::mem::replace(&mut self.write, false);
            self.visit_expression(key);
            self.write = write;
        }
    }
    fn invoke(&mut self, callee: &Expression<'a>, arguments: &[Argument<'a>], optional: bool) {
        // Single primitive print arguments cannot enter inspection or formatting.
        // Do not treat its direct callee as an escaping reference to print.
        if self.web.is_some() && matches!(callee.without_parentheses(), Expression::Identifier(id) if id.name == "print")
            && arguments.len() <= 1 && arguments.iter().all(|a| a.as_expression().is_some_and(|e| primitive(e, &mut |_| false, 0)
                || matches!(e.without_parentheses(), Expression::StringLiteral(_) | Expression::TemplateLiteral(_)) || matches!(e.without_parentheses(),Expression::UnaryExpression(u) if u.operator==UnaryOperator::Typeof))) {
            for a in arguments { self.visit_argument(a); }
            return;
        }
        if self.web.is_some() && matches!(callee.without_parentheses(),Expression::Identifier(i) if matches!(i.name.as_str(),"Object"|"Array"|"Date") || crate::web_platform::name_mask(i.name.as_str())!=0) {
            let old=std::mem::replace(&mut self.web_receiver,true);self.visit_expression(callee);self.web_receiver=old;
            for a in arguments {self.visit_argument(a);}return;
        }
        if let Some((target, name)) = member(callee) {
            let usage = if name != "constructor" && (optional || optional_member(callee)) { Use::Value } else { Use::Callee };
            self.access(target, Some(name), None, usage);
            if name == "getOwnPropertyDescriptor" || (reflect(target) && name == "get") {
                self.key_argument(arguments, 1);
            }
            if name == "stringify" {
                self.stringify(arguments);
            }
            if matches!(name, "call" | "apply" | "bind")
                && member(target).is_some_and(|(_, name)| name == "constructor")
            {
                self.dynamic("call of a constructor property");
            }
        } else {
            self.visit_expression(callee);
        }
        for argument in arguments {
            self.visit_argument(argument);
        }
    }
    fn key_argument(&mut self, arguments: &[Argument<'_>], index: usize) {
        if self.web.is_some() {
            if let Some(key)=arguments.get(index).and_then(Argument::as_expression){if constant(key).is_none(){self.web=Some(crate::web_platform::ALL);}}
        }
        if arguments
            .iter()
            .take(index + 1)
            .any(|a| matches!(a, Argument::SpreadElement(_)))
        {
            self.engines(Reason::ComputedRead);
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
            self.engines(Reason::Reflection("JSON.stringify property list"));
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
            self.engines(Reason::Reflection("JSON.stringify property list"));
        }
    }
}
impl<'a, const REPORT: bool> Visit<'a> for Uses<'_, 'a, REPORT> {
    fn visit_update_expression(&mut self, expression: &UpdateExpression<'a>) {
        if REPORT {
            walk::walk_simple_assignment_target(self, &expression.argument);
        } else {
            walk::walk_update_expression(self, expression);
        }
    }
    fn visit_assignment_expression(&mut self, expression: &AssignmentExpression<'a>) {
        if self.web.is_some() {
            if let AssignmentTarget::StaticMemberExpression(m)=&expression.left {
                if matches!(m.object.without_parentheses(),Expression::Identifier(i) if matches!(i.name.as_str(),"Math"|"Date")) && !matches!(expression.right.without_parentheses(),Expression::FunctionExpression(_)|Expression::ArrowFunctionExpression(_)) {self.web=Some(crate::web_platform::ALL);}
            }
        }
        if self.web.is_some() && matches!(&expression.left, AssignmentTarget::AssignmentTargetIdentifier(_)) && self.alias_value(&expression.right) {
            self.visit_assignment_target(&expression.left);self.alias_expression(&expression.right);return;
        }
        if REPORT && expression.operator != AssignmentOperator::Assign {
            // Compound assignments read the old value before writing it.
            if let Some(target) = expression.left.as_simple_assignment_target() {
                walk::walk_simple_assignment_target(self, target);
            } else {
                self.visit_assignment_target(&expression.left);
            }
            self.visit_expression(&expression.right);
        } else {
            walk::walk_assignment_expression(self, expression);
        }
    }
    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        let write = std::mem::replace(&mut self.write, true);
        walk::walk_simple_assignment_target(self, target);
        self.write = write;
    }
    fn visit_unary_expression(&mut self, expression: &UnaryExpression<'a>) {
        let write = std::mem::replace(&mut self.write, expression.operator == UnaryOperator::Delete);
        let receiver = self.web_receiver;
        if expression.operator == UnaryOperator::Typeof && global_root(&expression.argument) { self.web_receiver = true; }
        walk::walk_unary_expression(self, expression);
        self.web_receiver = receiver;
        self.write = write;
    }
    fn visit_expression(&mut self, expression: &Expression<'a>) {
        if REPORT || !self.found.iter().all(|&f| f) || self.web.is_some_and(|m| m != crate::web_platform::ALL) {
            walk::walk_expression(self, expression);
        }
    }
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        // Plain identifiers only treat Reflect as a conditional trigger.
        self.string(id.name.as_str());
        if self.web.is_some() && !self.web_receiver && ((matches!(id.name.as_str(), "globalThis" | "self" | "Object" | "Array" | "JSON" | "Reflect" | "Math" | "Date" | "console") || crate::web_platform::name_mask(id.name.as_str()) != 0) || id.reference_id.get().and_then(|r| self.scoping.get_reference(r).symbol_id()).is_some_and(|s| self.web_aliases.contains(&s))) {
            self.web = Some(crate::web_platform::ALL);
        }
        if id.name == "Reflect" {
            self.engines(Reason::Reflection("Reflect"));
        }
    }
    fn visit_function(&mut self, f: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
        self.function_depth += 1; walk::walk_function(self, f, flags); self.function_depth -= 1;
    }
    fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
        walk::walk_arrow_function_expression(self, f);
    }
    fn visit_variable_declarator(&mut self, d: &VariableDeclarator<'a>) {
        if self.web.is_some() {
            if let Some(e)=&d.init { if self.alias_value(e) {self.visit_binding_pattern(&d.id);self.alias_expression(e);return;} }
        }
        walk::walk_variable_declarator(self,d);
    }
    fn visit_this_expression(&mut self, _: &ThisExpression) {
        if self.web.is_some() { self.web = Some(crate::web_platform::ALL); }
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
            if self.web.is_some() && matches!(text,"constructor"|"__proto__"|"getPrototypeOf"|"getOwnPropertyNames"|"getOwnPropertyDescriptors"|"ownKeys"|"Proxy"|"defineProperty"|"defineProperties"|"create"|"assign"|"__lookupGetter__"|"__lookupSetter__"|"caller"|"callee") {self.web=Some(crate::web_platform::ALL);}
        }
    }
    fn visit_template_element(&mut self, element: &TemplateElement<'a>) {
        if let Some(text) = element.value.cooked.as_ref().and_then(|s| s.as_str()) {
            self.string(text);
        }
        self.string(element.value.raw.as_str());
    }
    fn visit_reg_exp_literal(&mut self, _: &RegExpLiteral<'a>) {
        self.reason(0, Reason::Literal);
    }
    fn visit_import_expression(&mut self, _: &ImportExpression<'a>) {
        self.dynamic("import()");
    }
    fn visit_with_statement(&mut self, _: &WithStatement<'a>) {
        self.dynamic("with");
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
        self.invoke(&call.callee, &call.arguments, call.optional);
    }
    fn visit_new_expression(&mut self, call: &NewExpression<'a>) {
        self.invoke(&call.callee, &call.arguments, false);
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
