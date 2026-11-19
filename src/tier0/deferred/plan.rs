//! Immutable creation/layout input for a deferred body. No executable AST,
//! semantic IDs, name lookup maps or symbolic bytecode are retained here.
use super::*;
use oxc_span::Span;
use oxc_syntax::{scope::ScopeId, symbol::SymbolId};

struct Binding {
    name: compact_str::CompactString,
    flags: u8,
    release: bool,
    /// A parameter's position (its last, when repeated), which the emitted
    /// body keeps in the binding's flags above bit 9 (`8 | position * 512`).
    position: u32,
}

pub(crate) struct CreationPlan {
    pub leaf: Leaf,
    end: u32,
    parameters: u32,
    arguments: bool,
    release_arguments: bool,
    bindings: Box<[Binding]>,
    pub children: Box<[Span]>,
    /// No child is created inside a lexical environment of the body's
    /// first-call emission: each one's environment is the body's own Scope
    /// (`flat_environments`).
    pub flat: bool,
}

/// Whether a plan body's first-call emission opens no lexical environment
/// around any closure it creates: no block-level or loop-head `let`/`const`,
/// class, catch parameter or function declaration below the top level (which
/// all enter a layout, src/tier0.rs `enter_block`/`enter_lexicals`), and
/// simple parameters. Body-level `let`/`const` and function declarations
/// are bindings of the body's own Scope. Children are then created with
/// `environments` empty, and so a promoted child can read its captures from
/// the plan's Scope layout (docs/tier0-capture-slots.md). A preparsed body
/// (`preparsed`) is a synthetic fragment: the preparser keeps each lexical
/// region holding a child as a block and drops its declarations, so any
/// block there counts as an environment.
fn flat_environments<'a>(params: &'a FormalParameters<'a>, body: Option<&'a FunctionBody<'a>>, expression: Option<&'a Expression<'a>>, preparsed: bool) -> bool {
    struct Flat(bool, bool);
    impl<'a> Visit<'a> for Flat {
        fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
            if self.1 { self.0 = false; }
            walk::walk_block_statement(self, block);
        }
        fn visit_function(&mut self, f: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {
            if f.is_declaration() { self.0 = false; }
        }
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
        fn visit_class(&mut self, _: &Class<'a>) { self.0 = false; }
        fn visit_variable_declaration(&mut self, v: &VariableDeclaration<'a>) {
            if v.kind != VariableDeclarationKind::Var { self.0 = false; }
            walk::walk_variable_declaration(self, v);
        }
        fn visit_catch_clause(&mut self, c: &CatchClause<'a>) {
            if c.param.is_some() { self.0 = false; }
            walk::walk_catch_clause(self, c);
        }
    }
    if params.rest.is_some() || params.items.iter().any(|p| !matches!(p.pattern, BindingPattern::BindingIdentifier(_))) {
        return false;
    }
    let mut flat = Flat(true, preparsed);
    if let Some(body) = body {
        for statement in &body.statements {
            match statement {
                Statement::FunctionDeclaration(_) => {}
                Statement::VariableDeclaration(v) => {
                    for d in &v.declarations { if let Some(init) = &d.init { flat.visit_expression(init); } }
                }
                _ => flat.visit_statement(statement),
            }
        }
    }
    if let Some(expression) = expression { flat.visit_expression(expression); }
    flat.0
}

impl CreationPlan {
    pub fn capacity_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + std::mem::size_of_val(self.bindings.as_ref())
            + std::mem::size_of_val(self.children.as_ref())
            + self.bindings.iter().filter(|b| b.name.is_heap_allocated()).map(|b| b.name.capacity()).sum::<usize>()
    }
    /// The syntax adapter is temporary: packed preparser summaries can supply
    /// these same ordered layout entries and explicit children directly.
    pub(in crate::tier0) fn from_scopes<'a>(
        leaf: Leaf, span: Span, params: &'a FormalParameters<'a>,
        body: Option<&'a FunctionBody<'a>>, expression: Option<&'a Expression<'a>>,
        root: ScopeId, scopes: &super::super::EmissionScopes<'_>, fields: &islands::Captures,
        packet: Option<&oxc_ast::preparse::ScopeSummary<'_>>,
    ) -> Option<Self> {
        struct Layout {
            symbols: Vec<(SymbolId, u8)>,
            seen: FastSet<SymbolId>,
            children: Vec<Span>,
        }
        impl Layout {
            fn binding(&mut self, id: &BindingIdentifier<'_>, flags: u8) -> Option<()> {
                if matches!(id.name.as_str(), "arguments" | "eval") { return None; }
                let symbol = id.symbol_id.get()?;
                if self.seen.insert(symbol) { self.symbols.push((symbol, flags)); }
                Some(())
            }
            fn packet(&mut self, packet: &oxc_ast::preparse::ScopeSummary<'_>, lexical: bool,
                root: ScopeId, scopes: &super::super::EmissionScopes<'_>) -> Option<()> {
                for &(_, name, flags) in &packet.declarations {
                    if flags.is_block_scoped() != lexical { continue; }
                    let symbol = scopes.binding(root, name.as_str())?;
                    let flags = if !lexical { 4 } else if flags.is_const_variable() { 1 } else { 2 };
                    if self.seen.insert(symbol) { self.symbols.push((symbol, flags)); }
                }
                Some(())
            }
        }
        impl<'a> Visit<'a> for Layout {
            fn visit_function(&mut self, f: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {
                self.children.push(f.span);
            }
            fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
                self.children.push(f.span);
            }
            fn visit_variable_declaration(&mut self, v: &VariableDeclaration<'a>) {
                if v.kind == VariableDeclarationKind::Var {
                    for d in &v.declarations {
                        if let BindingPattern::BindingIdentifier(id) = &d.id {
                            // Eligibility has already rejected special names
                            // and patterns, so this cannot fail.
                            self.binding(id, 4).expect("validated plan binding");
                        }
                    }
                }
                walk::walk_variable_declaration(self, v);
            }
        }
        let mut layout = Layout { symbols: Vec::new(), seen: FastSet::new(), children: Vec::new() };
        let mut positions = FastMap::default();
        for (position, parameter) in params.items.iter().enumerate() {
            let BindingPattern::BindingIdentifier(id) = &parameter.pattern else { return None; };
            layout.binding(id, 8)?;
            positions.insert(id.symbol_id.get()?, u32::try_from(position).ok()?);
        }
        // Preserve the storage ABI: parameters, root function declarations,
        // hoisted vars in source order, then body-level lexical declarations.
        if let Some(body) = body {
            for statement in &body.statements {
                if let Statement::FunctionDeclaration(f) = statement { layout.binding(f.id.as_ref()?, 4)?; }
            }
            if let Some(packet) = packet { layout.packet(packet, false, root, scopes)?; }
            layout.visit_function_body(body);
            for statement in &body.statements {
                if let Statement::VariableDeclaration(v) = statement {
                    let flags = match v.kind {
                        VariableDeclarationKind::Let => 2,
                        VariableDeclarationKind::Const => 1,
                        VariableDeclarationKind::Var => continue,
                        _ => return None,
                    };
                    for d in &v.declarations {
                        let BindingPattern::BindingIdentifier(id) = &d.id else { return None; };
                        layout.binding(id, flags)?;
                    }
                }
            }
            if let Some(packet) = packet { layout.packet(packet, true, root, scopes)?; }
        }
        if let Some(expression) = expression { layout.visit_expression(expression); }
        let function = &fields.functions[fields.scopes[root.index()].function as usize];
        let arguments = !leaf.arrow && function.needs_arguments;
        let parameters = params.items.len() as u32;
        let bindings = layout.symbols.into_iter().enumerate().map(|(slot, (symbol, flags))| Binding {
            name: scopes.symbol_name(symbol).into(), flags,
            release: !(arguments && slot < parameters as usize) && !scopes.captured(symbol),
            position: if flags == 8 { positions.get(&symbol).copied().unwrap_or(0) } else { 0 },
        }).collect();
        let flat = flat_environments(params, body, expression, packet.is_some());
        Some(Self { leaf, end: span.end, parameters, arguments,
            release_arguments: arguments && !function.captured_arguments,
            bindings, children: layout.children.into_boxed_slice(), flat })
    }

    /// The own Scope's bindings in slot order, with their flags, and
    /// whether an implicit `arguments` follows them (as `into_body` lays
    /// them out).
    pub fn scope_layout(&self) -> (impl Iterator<Item = (&str, u32)>, bool) {
        (self.bindings.iter().map(|binding| (binding.name.as_str(), u32::from(binding.flags))),
            self.arguments && !self.bindings.iter().any(|binding| binding.name == "arguments"))
    }

    pub fn into_body(self) -> Body {
        let count = self.children.len();
        let mut code = Vec::with_capacity(40 + count * 9);
        code.resize(36, 0);
        code[32..36].fill(255);
        code.extend((count as u32).to_le_bytes());
        let creations = self.children.into_vec().into_iter().map(|span| {
            code.extend((self.end - span.end).to_le_bytes());
            code.push(Op::Closure.primary());
            let at = code.len();
            code.extend(0u32.to_le_bytes());
            Creation { at, start: span.start, end: span.end, environments: Vec::new() }
        }).collect();
        let length = self.bindings.len();
        let mut names = super::super::body_names::Names::with_capacity(length);
        let mut binding_flags = Vec::with_capacity(length);
        let mut release = Vec::with_capacity(length);
        for binding in self.bindings {
            names.push_owned(binding.name);
            binding_flags.push(u32::from(binding.flags) | binding.position.checked_mul(512).unwrap_or(0));
            release.push(binding.release);
        }
        Body { deferred: Some(self.leaf.estimated), flat_plan: self.flat, source_end: self.end,
            code, creations, names, binding_flags, release,
            scope_keys: (0..length as u32).collect(), own_scope: true,
            arrow: self.leaf.arrow, suspension: self.leaf.suspension,
            constructor: self.leaf.constructor, parameters: self.parameters,
            arguments: self.arguments, release_arguments: self.release_arguments,
            ..Body::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_creation_plan_matches_syntax_plan() {
        struct Compare<'s> { scopes: &'s oxc_semantic::Scoping, fields: &'s islands::Captures, count: usize, flat: usize, layered: usize }
        impl Compare<'_> {
            /// A flat plan promises that its first-call emission creates every
            /// child in the own Scope it lays out (CaptureSlots reads promoted
            /// children's captures from it); a plan that is not flat must have
            /// a child inside some lexical environment, or none at all.
            fn environments(&mut self, plan: &PreparedBody, full: Option<Body>) {
                let (PreparedBody::Plan(plan), Some(full)) = (plan, full) else { return; };
                let children: Vec<_> = plan.children.iter().map(|span| (span.start, span.end)).collect();
                let nested = full.creations.iter().any(|c| !c.environments.is_empty() && children.contains(&(c.start, c.end)));
                if plan.flat {
                    assert!(!nested, "flat plan child created inside a lexical environment");
                    let (names, arguments) = plan.scope_layout();
                    let names: Vec<_> = names.map(|(name, _)| name.to_owned()).collect();
                    let emitted: Vec<_> = full.scope_keys.iter().map(|&key| full.names[key as usize].to_owned()).collect();
                    assert_eq!(names, emitted, "flat plan Scope layout differs from its emission");
                    assert_eq!(arguments, full.arguments && !emitted.iter().any(|name| name == "arguments"));
                    self.flat += 1;
                } else if nested {
                    self.layered += 1;
                }
            }
            fn compare(&mut self, plan: PreparedBody, expected: Body) {
                let PreparedBody::Plan(plan) = plan else { return; };
                let actual = plan.into_body();
                assert_eq!(actual.code, expected.code);
                assert!(actual.names.iter().eq(expected.names.iter()), "creation plan names differ");
                assert_eq!(actual.scope_keys, expected.scope_keys);
                assert_eq!(actual.binding_flags, expected.binding_flags);
                assert_eq!(actual.release, expected.release);
                assert_eq!(actual.parameters, expected.parameters);
                assert_eq!(actual.arguments, expected.arguments);
                assert_eq!(actual.release_arguments, expected.release_arguments);
                assert_eq!(actual.registers, expected.registers);
                assert_eq!(actual.own_scope, expected.own_scope);
                assert_eq!(actual.arrow, expected.arrow);
                assert_eq!(actual.suspension, expected.suspension);
                assert_eq!(actual.constructor, expected.constructor);
                assert_eq!(actual.dynamic_bindings, expected.dynamic_bindings);
                assert_eq!(actual.non_simple, expected.non_simple);
                assert_eq!(actual.creations.iter().map(|c| (c.at, c.start, c.end)).collect::<Vec<_>>(),
                    expected.creations.iter().map(|c| (c.at, c.start, c.end)).collect::<Vec<_>>());
                self.count += 1;
            }
        }
        impl<'a> Visit<'a> for Compare<'_> {
            fn visit_function(&mut self, f: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
                if let Ok(plan @ PreparedBody::Plan(_)) = function_plan(f, self.scopes, self.fields, 0, false) {
                    self.environments(&plan, emit_function(f, !f.is_declaration(), self.scopes, self.fields, 0, false).ok());
                    self.compare(plan, emit_function(f, !f.is_declaration(), self.scopes, self.fields, 0, true).unwrap());
                }
                walk::walk_function(self, f, flags);
            }
            fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
                if let Ok(plan @ PreparedBody::Plan(_)) = arrow_plan(f, self.scopes, self.fields) {
                    self.environments(&plan, emit_arrow(f, self.scopes, self.fields, false).ok());
                    self.compare(plan, emit_arrow(f, self.scopes, self.fields, true).unwrap());
                }
                walk::walk_arrow_function_expression(self, f);
            }
        }
        let mut sources: Vec<String> = [
            include_str!("../../../tests/js/tier0-preparse-scratch.js"),
            include_str!("../../../tests/js/tier0-direct-lazy-emission.js"),
            "function factory(a) { var a; var x; function f() { return x + a; } const c = 1; let b = 2; return () => f() + b + c; }",
            "var factory = (x) => { let y = x; return () => y++; }; function args(a) { return () => arguments[0] + a; }",
            // Children inside and outside lexical environments.
            "function loops(n) { var fs = []; for (let i = 0; i < n; i++) fs.push(() => i); return fs; }
             function blocks(a) { var r; { let b = a; r = function () { return b; }; } return r; }
             function caught() { try { throw 1; } catch (e) { return () => e; } }
             function nested(a) { if (a) { function inner() { return a; } return inner; } return null; }
             function flat(a, b) { var c = a + b; let d = c; const e = d; function f() { return a + c + d + e; } return [f, () => b, function () { return c; }]; }
             var arrow = (x) => { var y = x * 2; return { get: () => y, set: function (v) { y = v; } }; };",
        ].into_iter().map(str::to_owned).collect();
        if let Some(path) = std::env::var_os("FERROSCRIPT_CREATION_PLAN_ORACLE_SOURCE") {
            sources.push(std::fs::read_to_string(path).unwrap());
        }
        for source in &sources {
            let arena = oxc_allocator::Allocator::default();
            let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::script()).parse();
            assert!(parsed.diagnostics.is_empty());
            let checked = crate::early_errors::semantics(Default::default()).build(&parsed.program);
            assert!(checked.diagnostics.is_empty());
            let scopes = checked.semantic.scoping();
            let mut fields = crate::function_catalog::FunctionCatalog::build(source, &parsed.program, scopes);
            fields.compact_creation_plans = true;
            let mut compare = Compare { scopes, fields: &fields, count: 0, flat: 0, layered: 0 };
            compare.visit_program(&parsed.program);
            assert!(compare.count != 0, "no packed plans compared");
            if source.contains("function loops(") {
                assert!(compare.flat >= 2, "flat {} layered {}", compare.flat, compare.layered);
            }
            eprintln!("creation-plan environments: {} flat, {} with a child in an environment", compare.flat, compare.layered);
            eprintln!("creation-plan oracle: {} source bytes, {} plans", source.len(), compare.count);
        }
    }
}
