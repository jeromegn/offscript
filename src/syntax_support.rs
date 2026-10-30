//! Reject known missing lowering before entering the legacy panic sites.
//! This is capability reporting, never a substitute for frontend syntax errors.
use boa_ast::{
    expression::{
        access::PropertyAccess, Call, Expression, OptionalOperationKind,
    },
    function::ClassElement,
    try_break,
    visitor::{VisitWith, Visitor},
    Script, Statement,
};
use boa_interner::{Interner, Sym, ToInternedString};
use std::ops::ControlFlow;

pub(crate) fn check(script: &Script, interner: &Interner) -> anyhow::Result<()> {
    check_with(script, interner, false)
}

/// `direct_eval`: the separately compiled runtime lowers direct `eval(...)`
/// calls; whole modules reject them.
/// A module: units lower direct eval too (`units`); a statically bundled
/// whole module has no compiler, but lowers `import()` and `import.meta`.
pub(crate) fn check_module(module: &boa_ast::Module, interner: &Interner, units: bool) -> anyhow::Result<()> {
    check_node(module, interner, units, true)
}

pub(crate) fn check_with<N: boa_ast::visitor::VisitWith>(
    script: &N,
    interner: &Interner,
    direct_eval: bool,
) -> anyhow::Result<()> {
    check_node(script, interner, direct_eval, direct_eval)
}

fn check_node<N: boa_ast::visitor::VisitWith>(
    script: &N,
    interner: &Interner,
    direct_eval: bool,
    modules: bool,
) -> anyhow::Result<()> {
    struct Check<'i> {
        direct_eval: bool,
        /// `import()` and `import.meta` lower (units and bundled modules).
        modules: bool,
        interner: &'i Interner,
        derived_constructor: bool,
        /// Arrow functions in the current derived constructor may call
        /// super(): the class has no instance elements to initialize when
        /// the binding happens outside the constructor's own frame.
        arrow_super: bool,
        private_names: Vec<Vec<Sym>>,
    }
    impl Check<'_> {
        fn initializes_instance_elements(elements: &[ClassElement]) -> bool {
            elements.iter().any(|element| match element {
                ClassElement::FieldDefinition(_) | ClassElement::PrivateFieldDefinition(_) => true,
                ClassElement::MethodDefinition(method) => {
                    !method.is_static()
                        && matches!(
                            method.name(),
                            boa_ast::function::ClassElementName::PrivateName(_)
                        )
                }
                _ => false,
            })
        }

        fn push_class_private_names(&mut self, elements: &[ClassElement]) {
            let mut names = Vec::new();
            for element in elements {
                match element {
                    ClassElement::PrivateFieldDefinition(field) => {
                        names.push(field.name().description());
                    }
                    ClassElement::PrivateStaticFieldDefinition(name, _) => {
                        names.push(name.description());
                    }
                    ClassElement::MethodDefinition(method) => {
                        if let boa_ast::function::ClassElementName::PrivateName(name) =
                            method.name()
                        {
                            names.push(name.description());
                        }
                    }
                    _ => {}
                }
            }
            self.private_names.push(names);
        }
    }
    impl<'ast> Visitor<'ast> for Check<'_> {
        type BreakTy = &'static str;
        fn visit_expression(&mut self, value: &'ast Expression) -> ControlFlow<Self::BreakTy> {
            if let Expression::PropertyAccess(PropertyAccess::Private(access)) = value {
                let name = access.field().description();
                if !self
                    .private_names
                    .iter()
                    .rev()
                    .any(|names| names.contains(&name))
                {
                    return ControlFlow::Break("unresolved private names");
                }
            }
            if let Expression::BinaryInPrivate(binary) = value {
                let name = binary.lhs().description();
                if !self
                    .private_names
                    .iter()
                    .rev()
                    .any(|names| names.contains(&name))
                {
                    return ControlFlow::Break("unresolved private names");
                }
            }
            let missing = match value {
                Expression::Spread(_) => Some("spread expressions outside supported positions"),
                Expression::SuperCall(_) if !self.derived_constructor => {
                    Some("super constructor calls outside supported derived constructors")
                }
                Expression::ImportCall(_) if !self.modules => Some("dynamic import()"),
                Expression::Optional(optional) => {
                    let mut target = optional.target();
                    while let Expression::Parenthesized(inner) = target {
                        target = inner.expression();
                    }
                    if !self.direct_eval && target.to_interned_string(self.interner) == "eval" {
                        Some("eval")
                    } else {
                        None
                    }
                }
                Expression::TaggedTemplate(template)
                    if template.raws().len() > i32::MAX as usize
                        || template.cookeds().len() != template.raws().len()
                        || template.exprs().len().checked_add(1) != Some(template.raws().len())
                        || template.raws().iter().any(|s| {
                            self.interner.resolve_expect(*s).utf16().len() > i32::MAX as usize
                        })
                        || template.cookeds().iter().flatten().any(|s| {
                            self.interner.resolve_expect(*s).utf16().len() > i32::MAX as usize
                        }) =>
                {
                    Some("tagged template representation limit")
                }
                Expression::ImportMeta if !self.modules => Some("import.meta"),
                _ => None,
            };
            if let Some(feature) = missing {
                return ControlFlow::Break(feature);
            }
            value.visit_with(self)
        }

        fn visit_super_call(
            &mut self,
            call: &'ast boa_ast::expression::SuperCall,
        ) -> ControlFlow<Self::BreakTy> {
            for argument in call.arguments() {
                let result = match argument {
                    Expression::Spread(spread) => spread.target().visit_with(self),
                    _ => argument.visit_with(self),
                };
                try_break!(result);
            }
            ControlFlow::Continue(())
        }
        fn visit_class_declaration(
            &mut self,
            value: &'ast boa_ast::function::ClassDeclaration,
        ) -> ControlFlow<Self::BreakTy> {
            let outer_constructor = self.derived_constructor;
            let outer_arrow_super = self.arrow_super;
            try_break!(self.visit_identifier(&value.name()));
            self.derived_constructor = outer_constructor;
            if let Some(super_ref) = value.super_ref() {
                try_break!(self.visit_expression(super_ref));
            }
            self.push_class_private_names(value.elements());
            if let Some(constructor) = value.constructor() {
                self.derived_constructor = value.super_ref().is_some();
                self.arrow_super =
                    self.derived_constructor && !Self::initializes_instance_elements(value.elements());
                try_break!(constructor.parameters().visit_with(self));
                try_break!(constructor.body().visit_with(self));
            }
            self.arrow_super = outer_arrow_super;
            self.derived_constructor = outer_constructor;
            for element in value.elements() {
                try_break!(self.visit_class_element(element));
            }
            self.private_names.pop();
            self.derived_constructor = outer_constructor;
            let result = ControlFlow::Continue(());
            result
        }
        fn visit_class_expression(
            &mut self,
            value: &'ast boa_ast::function::ClassExpression,
        ) -> ControlFlow<Self::BreakTy> {
            let outer_constructor = self.derived_constructor;
            let outer_arrow_super = self.arrow_super;
            if let Some(name) = value.name() {
                try_break!(self.visit_identifier(&name));
            }
            self.derived_constructor = outer_constructor;
            if let Some(super_ref) = value.super_ref() {
                try_break!(self.visit_expression(super_ref));
            }
            self.push_class_private_names(value.elements());
            if let Some(constructor) = value.constructor() {
                self.derived_constructor = value.super_ref().is_some();
                self.arrow_super =
                    self.derived_constructor && !Self::initializes_instance_elements(value.elements());
                try_break!(constructor.parameters().visit_with(self));
                try_break!(constructor.body().visit_with(self));
            }
            self.arrow_super = outer_arrow_super;
            self.derived_constructor = outer_constructor;
            for element in value.elements() {
                try_break!(self.visit_class_element(element));
            }
            self.private_names.pop();
            self.derived_constructor = outer_constructor;
            let result = ControlFlow::Continue(());
            result
        }
        fn visit_class_element(&mut self, value: &'ast ClassElement) -> ControlFlow<Self::BreakTy> {
            let outer_constructor = self.derived_constructor;
            let result = match value {
                ClassElement::MethodDefinition(method) => {
                    match method.name() {
                        boa_ast::function::ClassElementName::PropertyName(name) => {
                            try_break!(self.visit_property_name(name));
                        }
                        boa_ast::function::ClassElementName::PrivateName(name) => {
                            try_break!(self.visit_private_name(name));
                        }
                    }
                    self.derived_constructor = false;
                    try_break!(method.parameters().visit_with(self));
                    method.body().visit_with(self)
                }
                ClassElement::FieldDefinition(field)
                | ClassElement::StaticFieldDefinition(field) => {
                    try_break!(field.name().visit_with(self));
                    self.derived_constructor = false;
                    if let Some(initializer) = field.field() {
                        self.visit_expression(initializer)
                    } else {
                        ControlFlow::Continue(())
                    }
                }
                ClassElement::PrivateFieldDefinition(field) => {
                    try_break!(self.visit_private_name(field.name()));
                    self.derived_constructor = false;
                    if let Some(initializer) = field.field() {
                        self.visit_expression(initializer)
                    } else {
                        ControlFlow::Continue(())
                    }
                }
                ClassElement::PrivateStaticFieldDefinition(name, initializer) => {
                    try_break!(self.visit_private_name(name));
                    self.derived_constructor = false;
                    if let Some(initializer) = initializer {
                        self.visit_expression(initializer)
                    } else {
                        ControlFlow::Continue(())
                    }
                }
                ClassElement::StaticBlock(body) => {
                    self.derived_constructor = false;
                    self.visit_function_body(body.statements())
                }
            };
            self.derived_constructor = outer_constructor;
            result
        }
        fn visit_statement(&mut self, value: &'ast Statement) -> ControlFlow<Self::BreakTy> {
            match value {
                Statement::With(_) => ControlFlow::Break("with statements"),
                _ => value.visit_with(self),
            }
        }
        fn visit_function_expression(
            &mut self,
            value: &'ast boa_ast::function::FunctionExpression,
        ) -> ControlFlow<Self::BreakTy> {
            let outer = std::mem::replace(&mut self.derived_constructor, false);
            let result = value.visit_with(self);
            self.derived_constructor = outer;
            result
        }
        fn visit_arrow_function(
            &mut self,
            value: &'ast boa_ast::function::ArrowFunction,
        ) -> ControlFlow<Self::BreakTy> {
            // Lexical this/super/new.target are lowered through a shared
            // derived-constructor context. An arrow function may call super()
            // when its class has no instance elements to initialize.
            let outer = std::mem::replace(&mut self.derived_constructor, self.arrow_super);
            let result = value.visit_with(self);
            self.derived_constructor = outer;
            result
        }
        fn visit_async_arrow_function(
            &mut self,
            value: &'ast boa_ast::function::AsyncArrowFunction,
        ) -> ControlFlow<Self::BreakTy> {
            let outer = std::mem::replace(&mut self.derived_constructor, self.arrow_super);
            let result = value.visit_with(self);
            self.derived_constructor = outer;
            result
        }
        fn visit_function_declaration(
            &mut self,
            value: &'ast boa_ast::function::FunctionDeclaration,
        ) -> ControlFlow<Self::BreakTy> {
            let outer = std::mem::replace(&mut self.derived_constructor, false);
            let result = value.visit_with(self);
            self.derived_constructor = outer;
            result
        }
        fn visit_generator_expression(
            &mut self,
            value: &'ast boa_ast::function::GeneratorExpression,
        ) -> ControlFlow<Self::BreakTy> {
            let outer = std::mem::replace(&mut self.derived_constructor, false);
            let result = value.visit_with(self);
            self.derived_constructor = outer;
            result
        }
        fn visit_generator_declaration(
            &mut self,
            value: &'ast boa_ast::function::GeneratorDeclaration,
        ) -> ControlFlow<Self::BreakTy> {
            let outer = std::mem::replace(&mut self.derived_constructor, false);
            let result = value.visit_with(self);
            self.derived_constructor = outer;
            result
        }
        fn visit_async_function_expression(
            &mut self,
            value: &'ast boa_ast::function::AsyncFunctionExpression,
        ) -> ControlFlow<Self::BreakTy> {
            let outer = std::mem::replace(&mut self.derived_constructor, false);
            let result = value.visit_with(self);
            self.derived_constructor = outer;
            result
        }
        fn visit_async_function_declaration(
            &mut self,
            value: &'ast boa_ast::function::AsyncFunctionDeclaration,
        ) -> ControlFlow<Self::BreakTy> {
            let outer = std::mem::replace(&mut self.derived_constructor, false);
            let result = value.visit_with(self);
            self.derived_constructor = outer;
            result
        }
        fn visit_async_generator_expression(
            &mut self,
            value: &'ast boa_ast::function::AsyncGeneratorExpression,
        ) -> ControlFlow<Self::BreakTy> {
            let outer = std::mem::replace(&mut self.derived_constructor, false);
            let result = value.visit_with(self);
            self.derived_constructor = outer;
            result
        }
        fn visit_async_generator_declaration(
            &mut self,
            value: &'ast boa_ast::function::AsyncGeneratorDeclaration,
        ) -> ControlFlow<Self::BreakTy> {
            let outer = std::mem::replace(&mut self.derived_constructor, false);
            let result = value.visit_with(self);
            self.derived_constructor = outer;
            result
        }
        fn visit_new(&mut self, value: &'ast boa_ast::expression::New) -> ControlFlow<Self::BreakTy> {
            // `new eval(...)` is an ordinary construction, never a direct eval.
            try_break!(self.visit_expression(value.constructor()));
            for argument in value.arguments() {
                if let Expression::Spread(spread) = argument {
                    try_break!(self.visit_expression(spread.target()));
                } else {
                    try_break!(self.visit_expression(argument));
                }
            }
            ControlFlow::Continue(())
        }
        fn visit_call(&mut self, value: &'ast Call) -> ControlFlow<Self::BreakTy> {
            if !self.direct_eval && value.function().to_interned_string(self.interner) == "eval" {
                return ControlFlow::Break("eval");
            }
            try_break!(self.visit_expression(value.function()));
            for argument in value.args() {
                if let Expression::Spread(spread) = argument {
                    try_break!(self.visit_expression(spread.target()));
                } else {
                    try_break!(self.visit_expression(argument));
                }
            }
            ControlFlow::Continue(())
        }
        fn visit_array_literal(
            &mut self,
            value: &'ast boa_ast::expression::literal::ArrayLiteral,
        ) -> ControlFlow<Self::BreakTy> {
            for element in value.as_ref() {
                match element {
                    Some(Expression::Spread(spread)) => {
                        try_break!(self.visit_expression(spread.target()))
                    }
                    Some(expression) => try_break!(self.visit_expression(expression)),
                    None => (),
                }
            }
            ControlFlow::Continue(())
        }
        fn visit_optional_operation_kind(
            &mut self,
            value: &'ast boa_ast::expression::OptionalOperationKind,
        ) -> ControlFlow<Self::BreakTy> {
            if let OptionalOperationKind::Call { args } = value {
                for argument in args {
                    if let Expression::Spread(spread) = argument {
                        try_break!(self.visit_expression(spread.target()));
                    } else {
                        try_break!(self.visit_expression(argument));
                    }
                }
                ControlFlow::Continue(())
            } else {
                value.visit_with(self)
            }
        }
    }
    if let ControlFlow::Break(feature) = script.visit_with(&mut Check {
        direct_eval,
        modules,
        interner,
        derived_constructor: false,
        arrow_super: false,
        private_names: Vec::new(),
    }) {
        anyhow::bail!("unsupported JavaScript lowering: {feature}");
    }
    Ok(())
}

/// Whether code may run with an object environment on its scope chain: it
/// contains a `with` statement. Programs without one do not carry the
/// object environment runtime (jawsm::object_environments).
pub(crate) fn uses_with<N: boa_ast::visitor::VisitWith>(script: &N) -> bool {
    struct Detect;
    impl<'ast> Visitor<'ast> for Detect {
        type BreakTy = ();
        fn visit_statement(&mut self, value: &'ast Statement) -> ControlFlow<()> {
            if matches!(value, Statement::With(_)) {
                return ControlFlow::Break(());
            }
            value.visit_with(self)
        }
    }
    script.visit_with(&mut Detect).is_break()
}

/// Whether a script contains an async generator function or method, or a
/// `for await` loop. Only such programs compile the async generator driver.
pub(crate) fn uses_async_iteration<N: boa_ast::visitor::VisitWith>(script: &N) -> bool {
    struct Detect;
    impl<'ast> Visitor<'ast> for Detect {
        type BreakTy = ();
        fn visit_async_generator_declaration(
            &mut self,
            _: &'ast boa_ast::function::AsyncGeneratorDeclaration,
        ) -> ControlFlow<()> {
            ControlFlow::Break(())
        }
        fn visit_async_generator_expression(
            &mut self,
            _: &'ast boa_ast::function::AsyncGeneratorExpression,
        ) -> ControlFlow<()> {
            ControlFlow::Break(())
        }
        fn visit_object_method_definition(
            &mut self,
            method: &'ast boa_ast::expression::literal::ObjectMethodDefinition,
        ) -> ControlFlow<()> {
            if method.kind() == boa_ast::property::MethodDefinitionKind::AsyncGenerator {
                return ControlFlow::Break(());
            }
            method.visit_with(self)
        }
        fn visit_class_element(&mut self, element: &'ast ClassElement) -> ControlFlow<()> {
            if let ClassElement::MethodDefinition(method) = element {
                if method.kind() == boa_ast::property::MethodDefinitionKind::AsyncGenerator {
                    return ControlFlow::Break(());
                }
            }
            element.visit_with(self)
        }
        fn visit_for_of_loop(
            &mut self,
            value: &'ast boa_ast::statement::iteration::ForOfLoop,
        ) -> ControlFlow<()> {
            if value.r#await() {
                return ControlFlow::Break(());
            }
            value.visit_with(self)
        }
    }
    script.visit_with(&mut Detect).is_break()
}

#[cfg(test)]
mod tests {
    use super::check;
    use boa_ast::scope::Scope;
    use boa_interner::Interner;
    use boa_parser::{Parser, Source};

    fn parses(source: &str) -> bool {
        Parser::new(Source::from_bytes(source))
            .parse_script(&Scope::default(), &mut Interner::default())
            .is_ok()
    }

    #[test]
    fn hashbang_comment_only_at_start_of_source() {
        assert!(parses("#!Comment Here\nvar x;"));
        assert!(!parses(" #!Comment Here\nvar x;"));
        assert!(!parses("\n#!Comment Here\nvar x;"));
        assert!(!parses("/* c */ #!Comment Here\nvar x;"));
    }

    #[test]
    fn rest_property_cannot_be_followed_by_a_comma_in_a_pattern() {
        assert!(!parses("var rest; 0, {...rest,} = {};"));
        assert!(!parses("var rest; for ({...rest,} in [{}]) ;"));
        assert!(!parses("var rest; for ({...rest,} of [{}]) ;"));
        // Valid in an object literal, and only the final comma matters.
        assert!(parses("var rest; ({...rest,});"));
        assert!(parses("var a, b; ({...a, b,});"));
        assert!(parses("var a, b; ({b, ...a} = {});"));
    }

    #[test]
    fn for_of_using_declaration_conflicts_with_var_in_body() {
        assert!(!parses("function f() { for (using x of []) { var x; } }"));
        assert!(!parses("async function f() { for (await using x of []) { var x; } }"));
        assert!(parses("function f() { for (using x of []) { let y; } }"));
    }

    #[test]
    fn nested_class_method_does_not_inherit_constructor_this_state() {
        let source = "class Base {} class Outer extends Base { constructor() { class Inner { method() { delete super.value; } } } }";
        let mut interner = Interner::default();
        let script = Parser::new(Source::from_bytes(source))
            .parse_script(&Scope::default(), &mut interner)
            .unwrap();
        check(&script, &interner).unwrap();
    }
}
