//! Compile-local global-object alias graph. No syntax survives compilation.
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_semantic::Scoping;
use oxc_syntax::{scope::ScopeFlags, symbol::SymbolId};
use std::collections::{HashMap, HashSet, VecDeque};

/// Aliases of the global object are permitted only while every use is a known
/// member receiver or another tracked alias. An argument/return/store escapes
/// and the selector then retains every row. Reverse edges make chains linear.
pub(super) fn global_aliases(program: &Program<'_>, scoping: &Scoping) -> HashSet<SymbolId> {
    struct Aliases<'s> {
        scoping: &'s Scoping,
        edges: HashMap<SymbolId, Vec<SymbolId>>,
        roots: HashSet<SymbolId>,
        depth: usize,
    }
    impl Aliases<'_> {
        fn from(&mut self, to: SymbolId, e: &Expression<'_>) {
            match e.without_parentheses() {
                Expression::Identifier(i) => {
                    if matches!(i.name.as_str(), "globalThis" | "self") {
                        self.roots.insert(to);
                    } else if let Some(s) = i
                        .reference_id
                        .get()
                        .and_then(|r| self.scoping.get_reference(r).symbol_id())
                    {
                        self.edges.entry(s).or_default().push(to);
                    }
                }
                Expression::ThisExpression(_) if self.depth == 0 => {
                    self.roots.insert(to);
                }
                Expression::ConditionalExpression(e) => {
                    self.from(to, &e.consequent);
                    self.from(to, &e.alternate);
                }
                Expression::LogicalExpression(e) => {
                    self.from(to, &e.left);
                    self.from(to, &e.right);
                }
                Expression::SequenceExpression(e) => {
                    if let Some(e) = e.expressions.last() {
                        self.from(to, e);
                    }
                }
                Expression::AssignmentExpression(e) => self.from(to, &e.right),
                _ => {}
            }
        }
    }
    impl<'a> Visit<'a> for Aliases<'_> {
        fn visit_function(&mut self, f: &Function<'a>, flags: ScopeFlags) {
            self.depth += 1;
            walk::walk_function(self, f, flags);
            self.depth -= 1;
        }
        fn visit_variable_declarator(&mut self, d: &VariableDeclarator<'a>) {
            if let (BindingPattern::BindingIdentifier(i), Some(e)) = (&d.id, &d.init) {
                if let Some(s) = i.symbol_id.get() {
                    self.from(s, e);
                }
            }
            walk::walk_variable_declarator(self, d);
        }
        fn visit_assignment_expression(&mut self, a: &AssignmentExpression<'a>) {
            if let AssignmentTarget::AssignmentTargetIdentifier(i) = &a.left {
                if let Some(s) = i
                    .reference_id
                    .get()
                    .and_then(|r| self.scoping.get_reference(r).symbol_id())
                {
                    self.from(s, &a.right);
                }
            }
            walk::walk_assignment_expression(self, a);
        }
    }
    let mut aliases = Aliases {
        scoping,
        edges: HashMap::new(),
        roots: HashSet::new(),
        depth: 0,
    };
    aliases.visit_program(program);
    let mut queue: VecDeque<_> = aliases.roots.iter().copied().collect();
    while let Some(s) = queue.pop_front() {
        if let Some(users) = aliases.edges.remove(&s) {
            for to in users {
                if aliases.roots.insert(to) {
                    queue.push_back(to);
                }
            }
        }
    }
    aliases.roots
}
