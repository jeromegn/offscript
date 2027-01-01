//! Capability checks over already validated syntax. No AST or names are copied.
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;

pub(crate) fn check(program: &Program<'_>, units: bool) -> anyhow::Result<()> {
    check_node(program, units, units)
}

pub(crate) fn check_module(program: &Program<'_>, units: bool) -> anyhow::Result<()> {
    check_node(program, units, true)
}

fn check_node(program: &Program<'_>, units: bool, modules: bool) -> anyhow::Result<()> {
    let mut check = Check {
        units,
        modules,
        missing: None,
        derived_class: false,
        derived_constructor: false,
        arrow_super: false,
    };
    check.visit_program(program);
    if let Some(feature) = check.missing {
        anyhow::bail!("unsupported JavaScript lowering: {feature}");
    }
    Ok(())
}

/// Whether dynamic code, parsed as a function body, may contain a tagged
/// template. Each evaluation of such code is a new Parse Node with its own
/// template objects, so a compiled unit of it runs for one evaluation only.
/// Code without a backtick is decided without parsing; code that does not
/// parse this way, or is too large to parse twice, counts as tagged.
pub(crate) fn may_tag_templates(source: &str) -> bool {
    struct Tagged(bool);
    impl<'a> Visit<'a> for Tagged {
        fn visit_expression(&mut self, expression: &Expression<'a>) {
            if !self.0 { walk::walk_expression(self, expression); }
        }
        fn visit_tagged_template_expression(&mut self, _: &TaggedTemplateExpression<'a>) { self.0 = true; }
    }
    if !source.as_bytes().contains(&b'`') { return false; }
    if source.len() > 64 << 10 { return true; }
    let arena = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::script())
        .with_options(oxc_parser::ParseOptions { allow_return_outside_function: true, ..Default::default() })
        .parse();
    if !parsed.diagnostics.is_empty() { return true; }
    let mut tagged = Tagged(false);
    tagged.visit_program(&parsed.program);
    tagged.0
}

struct Check {
    units: bool,
    modules: bool,
    missing: Option<&'static str>,
    derived_class: bool,
    derived_constructor: bool,
    arrow_super: bool,
}

impl<'a> Visit<'a> for Check {
    fn visit_statement(&mut self, statement: &Statement<'a>) {
        if self.missing.is_none() {
            walk::walk_statement(self, statement);
        }
    }

    fn visit_expression(&mut self, expression: &Expression<'a>) {
        if self.missing.is_some() {
            return;
        }
        match expression {
            Expression::ImportExpression(_) if !self.modules => {
                self.missing = Some("dynamic import()")
            }
            Expression::ImportMeta(_) if !self.modules => {
                self.missing = Some("import.meta");
            }
            _ => walk::walk_expression(self, expression),
        }
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // Match the legacy capability boundary: optional chains unwrap their
        // target, while an ordinary parenthesized callee is checked by lowering.
        let callee = if call.optional {
            call.callee.without_parentheses()
        } else {
            &call.callee
        };
        match callee {
            Expression::Identifier(id) if id.name == "eval" && !self.units => {
                self.missing = Some("eval");
            }
            Expression::Super(_) if !self.derived_constructor => {
                self.missing =
                    Some("super constructor calls outside supported derived constructors");
            }
            _ => walk::walk_call_expression(self, call),
        }
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if !self.units
            && member.optional
            && matches!(member.object.without_parentheses(), Expression::Identifier(id) if id.name == "eval")
        {
            self.missing = Some("eval");
        } else {
            walk::walk_static_member_expression(self, member);
        }
    }

    fn visit_computed_member_expression(&mut self, member: &ComputedMemberExpression<'a>) {
        if !self.units
            && member.optional
            && matches!(member.object.without_parentheses(), Expression::Identifier(id) if id.name == "eval")
        {
            self.missing = Some("eval");
        } else {
            walk::walk_computed_member_expression(self, member);
        }
    }

    fn visit_private_field_expression(&mut self, member: &PrivateFieldExpression<'a>) {
        if !self.units
            && member.optional
            && matches!(member.object.without_parentheses(), Expression::Identifier(id) if id.name == "eval")
        {
            self.missing = Some("eval");
        } else {
            walk::walk_private_field_expression(self, member);
        }
    }

    fn visit_tagged_template_expression(&mut self, template: &TaggedTemplateExpression<'a>) {
        let quasi = &template.quasi;
        let limit = i32::MAX as usize;
        // UTF-16 cannot exceed the UTF-8 byte length. Ordinary templates need
        // only their element counts checked, without decoding/copying strings.
        let too_long = |value: &str| value.len() > limit && value.encode_utf16().count() > limit;
        if quasi.quasis.len() > limit
            || quasi.expressions.len().checked_add(1) != Some(quasi.quasis.len())
            || quasi.quasis.iter().any(|element| {
                too_long(element.value.raw.as_str())
                    || element.value.cooked.as_ref().is_some_and(|value| {
                        value.as_bytes().len() > limit && value.len_utf16() > limit
                    })
            })
        {
            self.missing = Some("tagged template representation limit");
        } else {
            walk::walk_tagged_template_expression(self, template);
        }
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        let outer = std::mem::replace(&mut self.derived_constructor, false);
        walk::walk_function(self, function, flags);
        self.derived_constructor = outer;
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        let outer = std::mem::replace(&mut self.derived_constructor, self.arrow_super);
        walk::walk_arrow_function_expression(self, arrow);
        self.derived_constructor = outer;
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        // The heritage and computed keys evaluate in the enclosing context.
        if let Some(heritage) = &class.heritage {
            self.visit_class_heritage(heritage);
        }
        let outer = std::mem::replace(&mut self.derived_class, class.heritage.is_some());
        self.visit_class_body(&class.body);
        self.derived_class = outer;
    }

    fn visit_method_definition(&mut self, method: &MethodDefinition<'a>) {
        self.visit_property_key(&method.key);
        let outer = (self.derived_constructor, self.arrow_super);
        if method.kind == MethodDefinitionKind::Constructor {
            self.derived_constructor = self.derived_class;
            self.arrow_super = self.derived_class;
        } else {
            self.derived_constructor = false;
        }
        self.visit_formal_parameters(&method.value.params);
        if let Some(body) = &method.value.body {
            self.visit_function_body(body);
        }
        (self.derived_constructor, self.arrow_super) = outer;
    }

    fn visit_property_definition(&mut self, field: &PropertyDefinition<'a>) {
        self.visit_property_key(&field.key);
        let outer = std::mem::replace(&mut self.derived_constructor, false);
        if let Some(value) = &field.value {
            self.visit_expression(value);
        }
        self.derived_constructor = outer;
    }

    fn visit_static_block(&mut self, block: &StaticBlock<'a>) {
        let outer = std::mem::replace(&mut self.derived_constructor, false);
        walk::walk_static_block(self, block);
        self.derived_constructor = outer;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tagged_templates_in_dynamic_code() {
        use super::may_tag_templates;
        for source in ["", "x", "'a'", "`a`", "`a${b}c`", "'`'", "return `a`", "// `\n1", "f(`a`)"] {
            assert!(!may_tag_templates(source), "{source}");
        }
        for source in ["t`a`", "`${t`a`}`", "return t`a`", "(() => class { m() { return this.t`a`; } })", "a.b`c`;"] {
            assert!(may_tag_templates(source), "{source}");
        }
        // Undecided counts as tagged: code that only parses with its caller's
        // context, and code too large to parse twice.
        assert!(may_tag_templates("new.target; `a`") && may_tag_templates("`"));
        assert!(may_tag_templates(&format!("`{}`", "a".repeat(64 << 10))));
    }

    #[test]
    fn capability_checks_preserve_native_boundaries() {
        for source in [
            "let x = 1; with ({x: 2}) x;",
            "eval('1');",
            "(eval)('1');",
            "eval?.('1');",
            "(eval)?.('1');",
            "eval?.x;",
            "(eval)?.['x'];",
            "eval.x?.();",
            "eval?.x();",
            "(0, eval)('1');",
            "obj.eval('1');",
            "import('x');",
            "class A extends Object { constructor() { super(); } }",
            "class A extends Object { constructor() { (() => super())(); } }",
            "class A extends Object { x; constructor() { (() => super())(); } }",
            "class A extends Object { #x; constructor() { (() => super())(); } }",
            "class A extends Object { #x() {} constructor() { (() => super())(); } }",
            "class A extends Object { static x; constructor() { (() => super())(); } }",
            "class A extends Object { static #x() {} constructor() { (() => super())(); } }",
            "class A extends Object { x; constructor() { class B extends Object { constructor() { (() => super())(); } } super(); } }",
            "class A extends Object { constructor() { (() => (class B extends super() {}))(); } }",
            "class A { #x; method(obj) { return obj.#x; } }",
            "class A { #x; method() { return eval?.#x; } }",
            "function f() { return [...arguments]; } f(...[1]);",
            "new f(...[1]); ({...obj});",
            "tag`a${1}b`; tag`\\u{invalid}`;",
            "async function* f() { yield 1; }",
        ] {
            let arena = oxc_allocator::Allocator::default();
            let program =
                crate::early_errors::checked(&arena, source, false, Default::default()).unwrap();
            // These results were checked against the compatibility checker
            // before its removal. Keep explicit boundary expectations rather
            // than retaining a second parser and capability implementation.
            for units in [false, true] {
                let feature = match source {
                    "eval('1');" | "eval?.('1');" | "(eval)?.('1');" | "eval?.x;"
                    | "(eval)?.['x'];" | "eval?.x();"
                    | "class A { #x; method() { return eval?.#x; } }" if !units => Some("eval"),
                    "import('x');" if !units => Some("dynamic import()"),
                    _ => None,
                };
                let expected = feature.map(|feature| format!("unsupported JavaScript lowering: {feature}"));
                let actual = check(&program, units).err().map(|error| error.to_string());
                assert_eq!(actual, expected, "units={units}: {source}");
            }
        }
    }

    #[test]
    fn adapter_preflight_uses_script_and_module_early_errors() {
        use crate::conformance::{Request, compile, preflight_batch};
        for source in [
            "return 1;",
            "new.target;",
            "using x = null;",
            "await 1;",
            "let x; let x;",
            "function f() { let x; var x; }",
            "function f(a = 0) { 'use strict'; }",
            "break missing;",
            "class C { f() { return this.#missing; } }",
            "/[/;",
        ] {
            let request = Request {
                source: source.into(),
                ..Default::default()
            };
            let batch = preflight_batch(std::slice::from_ref(&request)).unwrap();
            let single = compile(&request).unwrap().err().expect("syntax error");
            assert_eq!(batch[0].phase, "parse", "{source}");
            assert_eq!(
                batch[0].error_type.as_deref(),
                Some("SyntaxError"),
                "{source}"
            );
            assert_eq!(batch[0].diagnostic, single.diagnostic, "{source}");
        }
        // A harness is always a sloppy classic script. A strict test's module
        // grammar must not leak into it, and raw skips strict-prefix insertion.
        let requests = [
            Request {
                source: "with ({}) {}".into(),
                strict: true,
                raw: true,
                ..Default::default()
            },
            Request {
                source: "with ({}) {}".into(),
                strict: true,
                ..Default::default()
            },
            Request {
                source: "export const x = 1; await 1;".into(),
                module: true,
                ..Default::default()
            },
            Request {
                source: "export {};".into(),
                ..Default::default()
            },
            Request {
                source: "export {};".into(),
                module: true,
                harness: "return 1;".into(),
                ..Default::default()
            },
            Request {
                source: "let x;".into(),
                strict: true,
                harness: "with ({}) {}".into(),
                ..Default::default()
            },
        ];
        let results = preflight_batch(&requests).unwrap();
        assert_eq!(
            results
                .iter()
                .map(|result| result.phase.as_str())
                .collect::<Vec<_>>(),
            ["compile", "parse", "compile", "parse", "harness", "compile"]
        );
        for index in [0, 2, 5] {
            assert_eq!(results[index].status, "pass");
        }
    }
}

/// Async generators and for-await loops anywhere in a checked script need the
/// shared driver, including when they occur inside an otherwise cold body.
pub(crate) fn uses_async_iteration(program: &Program<'_>) -> bool {
    struct Detect(bool);
    impl<'a> oxc_ast_visit::Visit<'a> for Detect {
        fn visit_function(&mut self, f: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            self.0 |= f.r#async && f.generator;
            if !self.0 { oxc_ast_visit::walk::walk_function(self, f, flags); }
        }
        fn visit_for_of_statement(&mut self, s: &ForOfStatement<'a>) {
            self.0 |= s.r#await;
            if !self.0 { oxc_ast_visit::walk::walk_for_of_statement(self, s); }
        }
    }
    use oxc_ast_visit::Visit;
    let mut detect = Detect(false);
    detect.visit_program(program);
    detect.0
}
