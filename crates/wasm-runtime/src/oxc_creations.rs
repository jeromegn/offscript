//! Native creation recipes borrowed from an eval's checked Oxc owner.
use super::{Function, arrow_function};
use crate::{WasmTranslator, lazy::Tier0Creator};
use oxc_ast::ast::{ArrowFunctionExpression, Function as AstFunction, FunctionType, RegExpLiteral, TaggedTemplateExpression, Expression, Statement, VariableDeclaration, BindingPattern};
use oxc_ast_visit::Visit;
use oxc_span::GetSpan;
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W};

#[derive(Clone, Copy)]
enum Child<'a> {
    Function(&'a AstFunction<'a>),
    Arrow(&'a ArrowFunctionExpression<'a>),
}

enum Literal<'a, 'b> {
    RegExp(&'b RegExpLiteral<'a>),
    Template(&'b TaggedTemplateExpression<'a>),
}

enum ClassIsland<'a, 'b> {
    Expression(&'b Expression<'a>),
    Declaration(&'b Statement<'a>),
    Variables(&'b VariableDeclaration<'a>),
}

fn anonymous_class(expression: &Expression<'_>) -> bool {
    matches!(expression.get_inner_expression(), Expression::ClassExpression(class) if class.id.is_none())
}

impl WasmTranslator {
    /// Only immediate creation sites belong to this interpreter frame. Their
    /// children reuse the checked metadata and their own tiering candidates.
    #[inline(never)]
    pub(super) fn outline_oxc_creations<'a>(&mut self, owner: u32, f: &Function<'a, '_>, strict: bool, requests: &[(u8, u32)], lexical_cell: bool, new_target: bool) {
        struct Outline<'t> {
            translator: &'t mut WasmTranslator, owner: u32, strict: bool,
            requests: &'t [(u8, u32)], counts: [u32; 15], lexical_cell: bool, new_target: bool,
        }
        impl Outline<'_> {
            fn site(&mut self, kind: u8) -> Option<(u8, u32)> {
                let ordinal = &mut self.counts[kind as usize];
                let site = (kind, *ordinal);
                *ordinal += 1;
                self.requests.binary_search(&site).is_ok().then_some(site)
            }
        }
        impl<'a> Visit<'a> for Outline<'_> {
            fn visit_statement(&mut self, statement: &Statement<'a>) {
                if matches!(statement, Statement::ClassDeclaration(_)) {
                    if let Some(site) = self.site(7) {
                        self.translator.outline_oxc_class(self.owner, ClassIsland::Declaration(statement), site, self.strict, self.new_target);
                    }
                } else { oxc_ast_visit::walk::walk_statement(self, statement); }
            }
            fn visit_variable_declaration(&mut self, variables: &VariableDeclaration<'a>) {
                if variables.declarations.iter().all(|d| matches!(d.id, BindingPattern::BindingIdentifier(_)))
                    && variables.declarations.iter().any(|d| d.init.as_ref().is_some_and(anonymous_class)) {
                    if let Some(site) = self.site(12) {
                        self.translator.outline_oxc_class(self.owner, ClassIsland::Variables(variables), site, self.strict, self.new_target);
                    }
                } else { oxc_ast_visit::walk::walk_variable_declaration(self, variables); }
            }
            fn visit_expression(&mut self, expression: &Expression<'a>) {
                let kind = match expression {
                    Expression::ClassExpression(_) => 1,
                    Expression::AssignmentExpression(assignment) if anonymous_class(&assignment.right) => 13,
                    _ => { oxc_ast_visit::walk::walk_expression(self, expression); return; }
                };
                if let Some(site) = self.site(kind) {
                    self.translator.outline_oxc_class(self.owner, ClassIsland::Expression(expression), site, self.strict, self.new_target);
                }
            }
            fn visit_reg_exp_literal(&mut self, literal: &oxc_ast::ast::RegExpLiteral<'a>) {
                if let Some(site) = self.site(0) {
                    self.translator.outline_oxc_literal(self.owner, Literal::RegExp(literal), site);
                }
            }
            fn visit_tagged_template_expression(&mut self, template: &oxc_ast::ast::TaggedTemplateExpression<'a>) {
                if let Some(site) = self.site(14) {
                    self.translator.outline_oxc_literal(self.owner, Literal::Template(template), site);
                }
                oxc_ast_visit::walk::walk_tagged_template_expression(self, template);
            }
            fn visit_function(&mut self, f: &AstFunction<'a>, _: oxc_syntax::scope::ScopeFlags) {
                let f = self.alloc(f);
                self.translator.outline_oxc_child(self.owner, Child::Function(f), self.strict, self.lexical_cell);
            }
            fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
                let f = self.alloc(f);
                self.translator.outline_oxc_child(self.owner, Child::Arrow(f), self.strict, self.lexical_cell);
            }
        }
        let mut collect = Outline { translator: self, owner, strict, requests, counts: [0; 15], lexical_cell, new_target };
        collect.visit_formal_parameters(f.params);
        if let Some(body) = f.body { collect.visit_function_body(body); }
        if let Some(expression) = f.expression { collect.visit_expression(expression); }
    }

    /// Class islands borrow the interpreter scope, while their methods retain
    /// their own lazy candidates. No reparse or compatibility AST is needed.
    #[inline(never)]
    fn outline_oxc_class(&mut self, owner: u32, island: ClassIsland<'_, '_>, site: (u8, u32), strict: bool, new_target: bool) {
        let helper = self.gen_function_name(Some("tier0_class".into()));
        self.translated_functions.push(helper.clone());
        let mut function = WatFunction::new(helper.clone());
        function.add_param("$parentScope", &T::r#ref("$Scope"));
        function.add_param("$this", &T::Anyref);
        function.add_param("$arguments", &T::r#ref("$JSArgs"));
        function.add_param("$meta", &T::Anyref);
        function.set_results(vec![T::Anyref]);
        function.locals.insert("$scope".into(), T::r#ref("$Scope"));
        function.add_instruction(W::Identifier("local.get $parentScope local.set $scope \n".into()));
        if new_target {
            // Heritage and computed keys run in the owning invocation.
            // Declaration-pattern helpers use this argument for their var
            // scope instead and are excluded from tiered eval in that case.
            debug_assert_ne!(site.0, 12);
            borrow_new_target(&mut function);
        }
        self.enter_function(function);
        self.enter_lexical_function(false);
        self.derived_constructor_frames.push(false);
        self.derived_lexical_context_frames.push(false);
        let previous_strict = std::mem::replace(&mut self.strict, strict);
        let code = match island {
            ClassIsland::Expression(expression) => self.oxc_expression(expression),
            ClassIsland::Declaration(statement) => {
                let mut code = self.oxc_statement(statement);
                code.push(W::ref_null_any());
                code
            }
            ClassIsland::Variables(variables) => {
                let mut code = self.oxc_variable(variables);
                code.push(W::ref_null_any());
                code
            }
        };
        self.current_function().add_instructions(code);
        self.strict = previous_strict;
        self.derived_lexical_context_frames.pop();
        self.derived_constructor_frames.pop();
        self.exit_lexical_function();
        self.exit_function();
        // Interpreter frames have already predeclared these bindings. Use the
        // same initialization protocol as the general native island bridge.
        if site.0 == 12 {
            let mut cursor = self.module.cursor();
            cursor.set_current_function(&helper).unwrap();
            super::initialize_island_bindings(&mut cursor);
        }
        self.tier0_creators.push(Tier0Creator { owner, start: 0, end: 0,
            helper, child: String::new(), private_name: None,
            island: Some(site), derived_context: false });
    }

    // Literal helpers do not observe the borrowed frame. Their ABI still
    // matches every other interpreter island; regexp globals cache immutable
    // records, while template values follow the running realm's map.
    #[inline(never)]
    fn outline_oxc_literal(&mut self, owner: u32, literal: Literal<'_, '_>, site: (u8, u32)) {
        let helper = self.gen_function_name(Some("tier0_literal".into()));
        self.translated_functions.push(helper.clone());
        let mut function = WatFunction::new(helper.clone());
        function.add_param("$parentScope", &T::r#ref("$Scope"));
        function.add_param("$this", &T::Anyref);
        function.add_param("$arguments", &T::r#ref("$JSArgs"));
        function.add_param("$meta", &T::Anyref);
        function.set_results(vec![T::Anyref]);
        function.locals.insert("$scope".into(), T::r#ref("$Scope"));
        // Keep this interpreter ABI opaque to ordinary Function adapters.
        function.add_instruction(W::Identifier("local.get $parentScope local.set $scope \n".into()));
        self.enter_function(function);
        let code = match literal {
            Literal::RegExp(literal) => self.emit_regexp_literal(&super::regexp(literal)),
            Literal::Template(template) => {
                let (value, mut code) = self.oxc_template_object(template);
                code.push(W::local_get(value));
                code
            }
        };
        self.current_function().add_instructions(code);
        self.exit_function();
        self.tier0_creators.push(Tier0Creator { owner, start: 0, end: 0,
            helper, child: String::new(), private_name: None,
            island: Some(site), derived_context: false });
    }

    #[inline(never)]
    fn outline_oxc_child(&mut self, owner: u32, child: Child<'_>, strict: bool, lexical_cell: bool) {
        let (native, span, named, declaration) = match child {
            Child::Function(f) => (Function {
                params: &f.params, body: f.body.as_deref(), expression: None,
                arrow: false, suspension: u8::from(f.generator) | (u8::from(f.r#async) << 1),
            }, f.span, f.r#type != FunctionType::FunctionDeclaration,
                (f.r#type == FunctionType::FunctionDeclaration).then(|| f.id.as_ref().unwrap())),
            Child::Arrow(f) => (arrow_function(f), f.span(), false, None),
        };
        let private_name = match child {
            Child::Function(f) if named => f.id.as_ref().map(|id| self.interner.get_or_intern(id.name.as_str())),
            _ => None,
        };
        let plan = self.oxc_plans[self.oxc_plans.binary_search_by_key(&span.start, |p| p.start).expect("child plan")];
        let derived_context = native.arrow && lexical_cell && plan.captures_lexical;
        let helper = self.gen_function_name(Some("tier0_create".into()));
        self.translated_functions.push(helper.clone());
        let mut function = WatFunction::new(helper.clone());
        function.add_param("$parentScope", &T::r#ref("$Scope"));
        function.add_param("$this", &T::Anyref);
        function.add_param("$arguments", &T::r#ref("$JSArgs"));
        function.add_param("$meta", &T::Anyref);
        function.set_results(vec![T::Anyref]);
        function.locals.insert("$scope".into(), T::r#ref("$Scope"));
        // Borrowing an interpreter frame must remain opaque to scalar/wide
        // Function adapters. The separator also preserves text encoding.
        function.add_instruction(W::Identifier("local.get $parentScope local.set $scope \n".into()));
        // An ordinary owner's metadata carries new.target. A lexical owner
        // instead passes its existing cell through the contextual creator ABI.
        if native.arrow && plan.new_target && !derived_context {
            borrow_new_target(&mut function);
        }
        self.enter_function(function);
        self.enter_lexical_function(false);
        self.derived_constructor_frames.push(false);
        self.derived_lexical_context_frames.push(derived_context);
        let previous_strict = std::mem::replace(&mut self.strict, strict);
        let mut code = self.oxc_closure_with_plan(&native, span.start, named, plan);
        // Oxc appends a child body/stub after outlining its own creations.
        let child = self.translated_functions.last().unwrap().clone();
        if let Some(id) = declaration {
            let name = crate::Identifier::new(self.interner.get_or_intern(id.name.as_str()));
            code = self.with_declared_function_name(code, &name);
        }
        self.current_function().add_instructions(code);
        self.strict = previous_strict;
        self.derived_lexical_context_frames.pop();
        self.derived_constructor_frames.pop();
        self.exit_lexical_function();
        self.exit_function();
        self.tier0_creators.push(Tier0Creator { owner, start: span.start, end: span.end,
            helper, child, private_name, island: None, derived_context });
    }
}

fn borrow_new_target(function: &mut WatFunction) {
    function.locals.insert("$new_target".into(), T::Anyref);
    function.add_instructions(vec![W::local_get("$meta"), W::RefTest(T::NullRef), W::I32Eqz,
        W::r#if(vec![W::local_get("$meta"), W::ref_cast(T::r#ref("$FunctionMetadata")),
            W::struct_get("$FunctionMetadata", "$new_target"), W::local_set("$new_target")], None)]);
}
