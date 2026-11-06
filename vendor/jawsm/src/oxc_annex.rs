//! Compile-only Annex B plans. No syntax or name sets survive native emission.
use super::*;
use oxc_ast_visit::{Visit, walk};
use std::collections::{HashMap, HashSet};

fn lexical_names<'a, 'b>(statements: impl Iterator<Item = &'b Statement<'a>>, functions: bool) -> HashSet<&'a str>
where 'a: 'b {
    let mut names = HashSet::new();
    for s in statements {
        match s {
            Statement::VariableDeclaration(v) if v.kind != VariableDeclarationKind::Var => {
                for d in &v.declarations { let mut bound = Vec::new(); bound_names(&d.id, &mut bound); names.extend(bound.into_iter().map(|id| id.name.as_str())); }
            }
            Statement::ClassDeclaration(c) => { names.insert(c.id.as_ref().unwrap().name.as_str()); }
            Statement::FunctionDeclaration(f) if functions => { names.insert(f.id.as_ref().unwrap().name.as_str()); }
            _ => {}
        }
    }
    names
}

struct Collect<'a> { scopes: Vec<HashSet<&'a str>>, copies: Vec<(u32, &'a str)> }
impl<'a> Collect<'a> {
    fn declaration(&mut self, f: &oxc_ast::ast::Function<'a>, own: &HashSet<&str>) {
        let name = f.id.as_ref().unwrap().name.as_str();
        if !f.r#async && !f.generator && !own.contains(name) && !self.scopes.iter().any(|s| s.contains(name)) {
            self.copies.push((f.span.start, name));
        }
    }
    fn block<'b>(&mut self, statements: impl Iterator<Item = &'b Statement<'a>> + Clone) where 'a: 'b {
        let own = lexical_names(statements.clone(), false);
        for s in statements.clone() { if let Statement::FunctionDeclaration(f) = s { self.declaration(f, &own); } }
        self.scopes.push(lexical_names(statements.clone(), true));
        for s in statements { self.visit_statement(s); }
        self.scopes.pop();
    }
    fn head(&mut self, v: Option<&VariableDeclaration<'a>>) {
        let mut names = HashSet::new();
        if let Some(v) = v.filter(|v| v.kind != VariableDeclarationKind::Var) {
            for d in &v.declarations { let mut bound = Vec::new(); bound_names(&d.id, &mut bound); names.extend(bound.into_iter().map(|id| id.name.as_str())); }
        }
        self.scopes.push(names);
    }
}
impl<'a> Visit<'a> for Collect<'a> {
    fn visit_function(&mut self, _: &oxc_ast::ast::Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
    fn visit_class(&mut self, _: &Class<'a>) {}
    fn visit_block_statement(&mut self, b: &BlockStatement<'a>) { self.block(b.body.iter()); }
    fn visit_switch_statement(&mut self, s: &SwitchStatement<'a>) { self.block(s.cases.iter().flat_map(|c| c.consequent.iter())); }
    fn visit_if_statement(&mut self, s: &IfStatement<'a>) {
        for branch in std::iter::once(&s.consequent).chain(s.alternate.iter()) {
            if let Statement::FunctionDeclaration(f) = branch { self.declaration(f, &HashSet::new()); }
            else { self.visit_statement(branch); }
        }
    }
    fn visit_labeled_statement(&mut self, s: &LabeledStatement<'a>) {
        if let Statement::FunctionDeclaration(f) = &s.body { self.declaration(f, &HashSet::new()); }
        else { self.visit_statement(&s.body); }
    }
    fn visit_for_statement(&mut self, s: &ForStatement<'a>) {
        self.head(match &s.init { Some(ForStatementInit::VariableDeclaration(v)) => Some(v), _ => None });
        self.visit_statement(&s.body); self.scopes.pop();
    }
    fn visit_for_in_statement(&mut self, s: &ForInStatement<'a>) {
        self.head(match &s.left { ForStatementLeft::VariableDeclaration(v) => Some(v), _ => None });
        self.visit_statement(&s.body); self.scopes.pop();
    }
    fn visit_for_of_statement(&mut self, s: &ForOfStatement<'a>) {
        self.head(match &s.left { ForStatementLeft::VariableDeclaration(v) => Some(v), _ => None });
        self.visit_statement(&s.body); self.scopes.pop();
    }
    fn visit_catch_clause(&mut self, c: &CatchClause<'a>) {
        let mut names = HashSet::new();
        if let Some(p) = c.param.as_ref().filter(|p| !matches!(p.pattern, BindingPattern::BindingIdentifier(_))) {
            let mut bound = Vec::new(); bound_names(&p.pattern, &mut bound); names.extend(bound.into_iter().map(|id| id.name.as_str()));
        }
        self.scopes.push(names); self.visit_block_statement(&c.body); self.scopes.pop();
    }
}

pub(super) fn plan(translator: &mut WasmTranslator, f: &Function<'_, '_>, strict: bool, arguments: bool) -> HashMap<u32, boa_interner::Sym> {
    if strict { return HashMap::new(); }
    struct Detect(bool);
    impl<'a> Visit<'a> for Detect {
        fn visit_function(&mut self, _: &oxc_ast::ast::Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
        fn visit_class(&mut self, _: &Class<'a>) {}
        fn visit_statement(&mut self, s: &Statement<'a>) {
            if matches!(s, Statement::FunctionDeclaration(_)) { self.0 = true; }
            else { walk::walk_statement(self, s); }
        }
    }
    let Some(body) = f.body else { return HashMap::new(); };
    let mut detect = Detect(false);
    for s in &body.statements { if !matches!(s, Statement::FunctionDeclaration(_)) { detect.visit_statement(s); } }
    if !detect.0 { return HashMap::new(); }
    let mut root = lexical_names(body.statements.iter(), false);
    let mut parameters = Vec::new();
    for p in &f.params.items { bound_names(&p.pattern, &mut parameters); }
    if let Some(rest) = &f.params.rest { bound_names(&rest.rest.argument, &mut parameters); }
    root.extend(parameters.into_iter().map(|id| id.name.as_str()));
    if arguments { root.insert("arguments"); }
    let mut collect = Collect { scopes: vec![root], copies: Vec::new() };
    for s in &body.statements { collect.visit_statement(s); }
    collect.copies.into_iter().map(|(start, name)| (start, translator.interner.get_or_intern(name))).collect()
}

impl WasmTranslator {
    pub(super) fn oxc_block_entries<'a, 'b>(&mut self, statements: impl Iterator<Item = &'b Statement<'a>> + DoubleEndedIterator) -> InstructionsList where 'a: 'b {
        let mut seen = HashSet::new();
        let mut functions = Vec::new();
        for s in statements.rev() {
            if let Statement::FunctionDeclaration(f) = s {
                if seen.insert(f.id.as_ref().unwrap().name.as_str()) { functions.push(s); }
            }
        }
        let mut code = Vec::new();
        for s in functions.into_iter().rev() {
            let mut creation = self.oxc_statement_inner(s);
            let end = creation.len();
            creation[end - 2] = W::i32_const(VarType::Let.to_i32());
            code.extend(creation);
        }
        code
    }
    pub(super) fn oxc_block_item(&mut self, s: &Statement<'_>) -> InstructionsList {
        let Statement::FunctionDeclaration(f) = s else { return self.oxc_statement(s); };
        let Some(sym) = self.oxc_annex.get(&f.span.start).copied() else { return vec![]; };
        let key = self.add_symbol(sym);
        vec![W::local_get("$annex_b_var_scope"), self.module.data_address(key),
            W::local_get("$scope"), self.module.data_address(key), W::call("$get_variable"), W::call("$assign_variable")]
    }
    pub(super) fn oxc_branch(&mut self, s: &Statement<'_>) -> InstructionsList {
        if !matches!(s, Statement::FunctionDeclaration(_)) { return self.oxc_statement(s); }
        let (mut code, scope) = self.oxc_lexicals(std::iter::once(s), true);
        code.extend(self.oxc_block_entries(std::iter::once(s)));
        code.extend(self.oxc_block_item(s));
        self.pop_lexical_renames();
        if scope { code.extend([W::local_get("$scope"), W::call("$extract_parent_scope"), W::local_set("$scope")]); }
        code
    }
}
