//! Opt-in execution counters; absent from ordinary runtime helpers.
use super::*;
pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FERROSCRIPT_TIER0_SCOPE_STATS").is_some_and(|v| v != "0"))
}
#[derive(Default)]
pub(super) struct Probe { first: FastMap<oxc_syntax::symbol::SymbolId, u32> }
impl Probe {
    pub(super) fn scan<'a>(params: Option<&FormalParameters<'a>>, statements: &[Statement<'a>], expression: Option<&Expression<'a>>, scopes: &EmissionScopes<'_>) -> Self {
        use oxc_ast_visit::Visit;
        struct Uses<'s> { probe: Probe, scopes: &'s EmissionScopes<'s>, rhs: Vec<(oxc_syntax::symbol::SymbolId, u32)> }
        impl Uses<'_> {
            fn rhs_head(&mut self, head: &ForStatementLeft<'_>, end: u32) {
                if let ForStatementLeft::VariableDeclaration(declaration) = head {
                    if declaration.kind != VariableDeclarationKind::Var {
                        for declarator in &declaration.declarations {
                            for id in pattern_names(&declarator.id) {
                                if let Some(symbol) = id.symbol_id.get() { self.rhs.push((symbol, end)); }
                            }
                        }
                    }
                }
            }
        }
        impl<'a> Visit<'a> for Uses<'_> {
            fn visit_for_of_statement(&mut self, statement: &ForOfStatement<'a>) {
                self.rhs_head(&statement.left, oxc_span::GetSpan::span(&statement.right).end);
                oxc_ast_visit::walk::walk_for_of_statement(self, statement);
            }
            fn visit_for_in_statement(&mut self, statement: &ForInStatement<'a>) {
                self.rhs_head(&statement.left, oxc_span::GetSpan::span(&statement.right).end);
                oxc_ast_visit::walk::walk_for_in_statement(self, statement);
            }
            fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
                if let Some(symbol) = id.reference_id.get().and_then(|id| self.scopes.get_reference(id).symbol_id()) {
                    self.probe.first.entry(symbol).and_modify(|at| *at = (*at).min(id.span.start)).or_insert(id.span.start);
                }
            }
        }
        let mut uses = Uses { probe: Self::default(), scopes, rhs: Vec::new() };
        if let Some(params) = params { uses.visit_formal_parameters(params); }
        for statement in statements { uses.visit_statement(statement); }
        if let Some(expression) = expression { uses.visit_expression(expression); }
        // The head declaration's span ends before its RHS, but its cells
        // remain TDZ during that RHS. Conservatively reject a source-order
        // proof for such symbols, including the later iteration layout.
        for (symbol, end) in uses.rhs {
            if let Some(first) = uses.probe.first.get_mut(&symbol) {
                if *first < end { *first = 0; }
            }
        }
        uses.probe
    }
    pub(super) fn initialized_before_uses(&self, symbol: oxc_syntax::symbol::SymbolId, end: u32) -> bool {
        self.first.get(&symbol).is_none_or(|&at| at >= end)
    }
}
pub(crate) const NAMES: [&str; 8] = ["enter", "eligible", "static_tdz", "bytes", "eligible_bytes", "static_tdz_bytes", "hops", "leave"];
pub(super) fn add(name: &str, value: &str) -> String {
    if !enabled() { return String::new(); }
    format!("global.get $fs_scope_stat_{name} {value} i64.add global.set $fs_scope_stat_{name} ")
}
