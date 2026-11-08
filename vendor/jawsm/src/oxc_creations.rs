//! Native closure and literal recipes borrowed from an eval's checked Oxc owner.
use super::{Function, arrow_function};
use crate::{WasmTranslator, lazy::Tier0Creator};
use oxc_ast::ast::{ArrowFunctionExpression, Function as AstFunction, FunctionType, RegExpLiteral, TaggedTemplateExpression};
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

impl WasmTranslator {
    /// Only immediate creation sites belong to this interpreter frame. Their
    /// children reuse the checked metadata and their own tiering candidates.
    #[inline(never)]
    pub(super) fn outline_oxc_creations<'a>(&mut self, owner: u32, f: &Function<'a, '_>, strict: bool, requests: &[(u8, u32)]) {
        struct Outline<'t> {
            translator: &'t mut WasmTranslator, owner: u32, strict: bool,
            requests: &'t [(u8, u32)], regexps: u32, templates: u32,
        }
        impl<'a> Visit<'a> for Outline<'_> {
            fn visit_reg_exp_literal(&mut self, literal: &oxc_ast::ast::RegExpLiteral<'a>) {
                let site = (0, self.regexps);
                self.regexps += 1;
                if self.requests.binary_search(&site).is_ok() {
                    self.translator.outline_oxc_literal(self.owner, Literal::RegExp(literal), site);
                }
            }
            fn visit_tagged_template_expression(&mut self, template: &oxc_ast::ast::TaggedTemplateExpression<'a>) {
                let site = (14, self.templates);
                self.templates += 1;
                if self.requests.binary_search(&site).is_ok() {
                    self.translator.outline_oxc_literal(self.owner, Literal::Template(template), site);
                }
                oxc_ast_visit::walk::walk_tagged_template_expression(self, template);
            }
            fn visit_function(&mut self, f: &AstFunction<'a>, _: oxc_syntax::scope::ScopeFlags) {
                let f = self.alloc(f);
                self.translator.outline_oxc_child(self.owner, Child::Function(f), self.strict);
            }
            fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
                let f = self.alloc(f);
                self.translator.outline_oxc_child(self.owner, Child::Arrow(f), self.strict);
            }
        }
        let mut collect = Outline { translator: self, owner, strict, requests, regexps: 0, templates: 0 };
        collect.visit_formal_parameters(f.params);
        if let Some(body) = f.body { collect.visit_function_body(body); }
        if let Some(expression) = f.expression { collect.visit_expression(expression); }
    }

    // Literal helpers do not observe the borrowed frame. Their ABI still
    // matches every other interpreter island; globals cache immutable regexp
    // records and template objects, never a mutable RegExp instance.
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
                let (global, mut code) = self.oxc_template_object(template);
                code.push(W::global_get(global));
                code
            }
        };
        self.current_function().add_instructions(code);
        self.exit_function();
        self.tier0_creators.push(Tier0Creator { owner, start: 0, end: 0,
            helper, child: String::new(), private_name: None, declaration: None,
            island: Some(site), derived_context: false });
    }

    #[inline(never)]
    fn outline_oxc_child(&mut self, owner: u32, child: Child<'_>, strict: bool) {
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
        self.enter_function(function);
        self.enter_lexical_function(false);
        self.derived_constructor_frames.push(false);
        self.derived_lexical_context_frames.push(false);
        let previous_strict = std::mem::replace(&mut self.strict, strict);
        let pending = self.pending_body_scope.take();
        let mut code = self.oxc_closure(&native, span.start, named);
        // Oxc appends a child body/stub after outlining its own creations.
        let child = self.translated_functions.last().unwrap().clone();
        if let Some(id) = declaration {
            let name = crate::Identifier::new(self.interner.get_or_intern(id.name.as_str()));
            code = self.with_declared_function_name(code, &name);
        }
        self.current_function().add_instructions(code);
        self.pending_body_scope = pending;
        self.strict = previous_strict;
        self.derived_lexical_context_frames.pop();
        self.derived_constructor_frames.pop();
        self.exit_lexical_function();
        self.exit_function();
        self.tier0_creators.push(Tier0Creator { owner, start: span.start, end: span.end,
            helper, child, private_name, declaration: None, island: None, derived_context: false });
    }
}
